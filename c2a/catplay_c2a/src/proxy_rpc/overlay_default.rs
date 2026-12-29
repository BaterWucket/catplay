use crate::{
    proxy_rpc::{OverlayPeerState, OverlayPolicy},
    ui::UiState,
};
use catplay_bt::BluezManager;
use catplay_carplay::msg::{CommandHidSendReport, HidDevice};
use catplay_carplay_rx_gadget::WirelessControlCmd;
use catplay_picker::{
    HidInputDecoder, PairedPhone, PickerAction, PickerInput, PickerMachine, PickerScreenView, devices, merge_paired_devices,
};
use catplay_util::{Deadline, EventReconciler, EventSleeper, EventToken, LazyAsync, deadline_after, event_select, mpsc};
use log::{debug, info, warn};
use macaddr::MacAddr6;
use std::{
    path::PathBuf,
    str::FromStr,
    time::{Duration, Instant},
};

const TICK_INTERVAL: Duration = Duration::from_secs(1);
const BLUEZ_POLL_INTERVAL: Duration = Duration::from_secs(3);
const DEVICES_FILE: &str = "catplay_devices.txt";

pub struct OverlayPolicyDefault {
    bluez: LazyAsync<BluezManager>,
    peer: OverlayPeerState,
    overlay: Option<UiState>,
    picker: PickerMachine,
    hid_decoder: HidInputDecoder,
    persist_dir: Option<PathBuf>,
    bt_name: String,
    bt_control_tx: Option<mpsc::UnboundedSender<WirelessControlCmd>>,
    mru: Vec<PairedPhone>,
    next_tick: Deadline,
    next_bluez_poll: Deadline,
    bluez_poll_task: Option<LazyAsync<Vec<PairedPhone>>>,
    last_bt_poll_done: bool,
    connected_mac: Option<String>,
}

impl OverlayPolicyDefault {
    pub fn new(
        persist_dir: Option<PathBuf>,
        bt_name: String,
        bt_control_tx: Option<mpsc::UnboundedSender<WirelessControlCmd>>,
    ) -> Self {
        let mru = persist_dir
            .as_ref()
            .map(|dir| devices::load_mru_file(&dir.join(DEVICES_FILE)))
            .unwrap_or_default();
        let picker = PickerMachine::new(bt_name.clone(), mru.clone());
        let next_tick = if picker.needs_tick() {
            deadline_after(TICK_INTERVAL)
        } else {
            Deadline::Never
        };
        Self {
            bluez: LazyAsync::new(Self::start_pin_agent),
            peer: OverlayPeerState::Unconnected,
            overlay: None,
            picker,
            hid_decoder: HidInputDecoder::new(),
            persist_dir,
            bt_name,
            bt_control_tx,
            mru,
            next_tick,
            next_bluez_poll: deadline_after(Duration::from_millis(250)),
            bluez_poll_task: None,
            last_bt_poll_done: false,
            connected_mac: None,
        }
    }

    async fn start_pin_agent() -> BluezManager {
        loop {
            let mut mgr = BluezManager::new();
            match mgr.register_pin_agent().await {
                Ok(()) => {
                    if let Err(err) = mgr.set_discoverable("hci0", true).await {
                        warn!("Failed to set BlueZ adapter discoverable: {err}");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        continue;
                    }
                    if let Err(err) = mgr.set_pairable("hci0", true).await {
                        warn!("Failed to set BlueZ adapter pairable: {err}");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        continue;
                    }
                    return mgr;
                }
                Err(err) => {
                    debug!("BlueZ agent not available: {err}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    }

    fn dispatch_action(&mut self, action: PickerAction) {
        match action {
            PickerAction::Connect(phone) => {
                if let Ok(mac) = MacAddr6::from_str(&phone.mac) {
                    info!("Phone picker connecting to {} ({})", phone.name, phone.mac);
                    self.connected_mac = Some(phone.mac.clone());
                    if let Some(tx) = self.bt_control_tx.as_ref() {
                        let _ = tx.unbounded_send(WirelessControlCmd::Connect(mac));
                    }
                } else {
                    warn!("Phone picker invalid MAC: {}", phone.mac);
                }
            }
            PickerAction::CancelConnect => {
                info!("Phone picker cancelled connect");
                if let Some(tx) = self.bt_control_tx.as_ref() {
                    let _ = tx.unbounded_send(WirelessControlCmd::CancelConnect);
                }
            }
            PickerAction::EnterPairingMode => {
                info!("Phone picker entering pairing mode ({})", self.bt_name);
                if let Some(tx) = self.bt_control_tx.as_ref() {
                    let _ = tx.unbounded_send(WirelessControlCmd::EnterPairingMode);
                }
            }
            PickerAction::AcceptPairing => {
                if let Some(req) = self
                    .bluez
                    .as_ref()
                    .as_ref()
                    .and_then(|bluez| bluez.get_pairing_request())
                {
                    req.accept();
                }
            }
        }
    }

    fn record_connected_mru(&mut self) {
        let mac = self.connected_mac.clone().or_else(|| {
            self.persist_dir
                .as_ref()
                .and_then(|d| std::fs::read_to_string(d.join("catplay_last_connect.txt")).ok())
                .map(|s| s.trim().to_ascii_uppercase())
                .filter(|s| s.len() == 17)
        });
        let Some(mac) = mac else {
            return;
        };
        let existing_name = self
            .mru
            .iter()
            .find(|p| p.mac.eq_ignore_ascii_case(&mac))
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "iPhone".to_string());
        self.mru = devices::upsert_mru(&self.mru, PairedPhone::new(mac, existing_name));
        if let Some(dir) = self.persist_dir.as_ref()
            && let Err(err) = devices::save_mru_file(&dir.join(DEVICES_FILE), &self.mru)
        {
            warn!("Failed to save MRU devices list: {err}");
        }
        self.picker.update_phones(self.mru.clone());
    }

    fn poll_bluez_paired(&mut self) {
        if let Some(task) = self.bluez_poll_task.as_mut()
            && let Some(live) = task.as_ref().clone()
        {
            self.bluez_poll_task = None;
            self.last_bt_poll_done = true;
            let merged = merge_paired_devices(&self.mru, &live);
            self.mru = merged.clone();
            if let Some(dir) = self.persist_dir.as_ref()
                && !merged.is_empty()
            {
                let _ = devices::save_mru_file(&dir.join(DEVICES_FILE), &merged);
            }
            self.picker.update_phones(merged);
            self.next_bluez_poll = deadline_after(BLUEZ_POLL_INTERVAL);
            return;
        }

        let due = matches!(self.next_bluez_poll, Deadline::SleepUntil(t) if t <= Instant::now());
        if due && self.bluez_poll_task.is_none() {
            self.bluez_poll_task = Some(LazyAsync::new(|| async move {
                match BluezManager::new().list_paired_devices("hci0").await {
                    Ok(list) => list
                        .into_iter()
                        .map(|d| PairedPhone::new(d.mac.to_string(), d.name))
                        .collect(),
                    Err(err) => {
                        debug!("Failed to list BlueZ paired devices: {err}");
                        Vec::new()
                    }
                }
            }));
        }
    }

    fn view_to_ui_state(view: PickerScreenView) -> UiState {
        match view {
            PickerScreenView::PhonePicker {
                phones,
                selected_idx,
                countdown_secs,
            } => UiState::PhonePicker {
                phones,
                selected_idx,
                countdown_secs,
            },
            PickerScreenView::Connecting {
                device,
                ticks,
                can_switch,
            } => UiState::Connecting {
                device,
                ticks,
                can_switch,
            },
            PickerScreenView::WaitingForPairing { bt_name, has_phones } => UiState::WaitingForPairing { bt_name, has_phones },
            PickerScreenView::Pairing { device, pin } => UiState::Pairing { device, pin },
        }
    }

    fn sync_tick_deadline(&mut self) {
        if self.peer == OverlayPeerState::Unconnected && self.picker.needs_tick() {
            if matches!(self.next_tick, Deadline::Never) {
                self.next_tick = deadline_after(TICK_INTERVAL);
            }
        } else {
            self.next_tick = Deadline::Never;
        }
    }
}

impl OverlayPolicy for OverlayPolicyDefault {
    fn overlay(&mut self) -> Option<UiState> {
        if self.peer != OverlayPeerState::Unconnected {
            return None;
        }
        Some(Self::view_to_ui_state(self.picker.view()))
    }

    fn on_hid_interact(&mut self) -> bool {
        if let Some(action) = self.picker.on_input(PickerInput::GenericInteract) {
            self.dispatch_action(action);
            self.sync_tick_deadline();
            return false;
        }
        self.sync_tick_deadline();
        true
    }

    fn on_hid_report(&mut self, report: &CommandHidSendReport) -> bool {
        let input = self
            .hid_decoder
            .decode(&report.uuid, report.hid_report.as_ref())
            .unwrap_or(PickerInput::GenericInteract);
        if let Some(action) = self.picker.on_input(input) {
            self.dispatch_action(action);
            self.sync_tick_deadline();
            return false;
        }
        self.sync_tick_deadline();
        true
    }

    fn set_hid_devices(&mut self, devices: &[HidDevice]) {
        self.hid_decoder.clear();
        for dev in devices {
            self.hid_decoder
                .register_device(dev.uuid.clone(), dev.hid_descriptor.as_ref());
        }
    }

    fn set_peer_state(&mut self, state: OverlayPeerState) {
        let prev = self.peer;
        self.peer = state;
        if prev == OverlayPeerState::Unconnected && state != OverlayPeerState::Unconnected {
            self.record_connected_mru();
        }
    }
}

impl EventReconciler for OverlayPolicyDefault {
    type Error = ();

    async fn reconcile(&mut self) -> Result<(), Self::Error> {
        if self.peer == OverlayPeerState::Unconnected {
            self.poll_bluez_paired();

            if let Some(req) = self
                .bluez
                .as_ref()
                .as_ref()
                .and_then(|bluez| bluez.get_pairing_request())
            {
                self.picker
                    .set_pairing_request(Some((req.remote_name.unwrap_or_else(|| "iPhone".into()), format!("{}", req.passkey))));
            } else {
                self.picker.set_pairing_request(None);
            }

            if matches!(self.next_tick, Deadline::SleepUntil(t) if t <= Instant::now()) {
                self.next_tick = Deadline::Never;
                if let Some(action) = self.picker.on_tick() {
                    self.dispatch_action(action);
                }
            }
            self.sync_tick_deadline();
        }

        self.overlay = self.overlay();
        Ok(())
    }
}

impl EventSleeper for OverlayPolicyDefault {
    async fn sleep(&mut self) -> Option<EventToken> {
        event_select!(
            self.bluez,
            self.bluez_poll_task,
            self.next_tick,
            self.next_bluez_poll
        )
    }
}
