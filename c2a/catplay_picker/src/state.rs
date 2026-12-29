//! Option A Phone Selector state machine.
//!
//! - Starts with a 5-second auto-connect countdown on the most recently used phone.
//! - Tapping any phone immediately connects to it.
//! - Turning a rotary knob moves selection and pauses the countdown.
//! - Tapping "+ Pair New Phone" enters pairing mode.
//! - During `Connecting`, tapping "Switch Phone" cancels paging and returns to the picker.

use crate::devices::PairedPhone;
use crate::hid_parser::PickerInput;
use crate::layout::{HitTarget, PickerScreenView, hit_test};

pub const AUTO_CONNECT_SECS: u8 = 5;
pub const MAX_VISIBLE_PHONES: usize = 4;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PickerState {
    Picking {
        phones: Vec<PairedPhone>,
        selected_idx: usize,
        countdown_secs: Option<u8>,
    },
    Connecting {
        phone: PairedPhone,
        ticks: usize,
    },
    WaitingForPairing {
        has_phones: bool,
    },
    Pairing {
        device: String,
        pin: String,
    },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PickerAction {
    Connect(PairedPhone),
    CancelConnect,
    EnterPairingMode,
    AcceptPairing,
}

#[derive(Debug)]
pub struct PickerMachine {
    state: PickerState,
    phones: Vec<PairedPhone>,
    bt_name: String,
    initialized: bool,
    explicit_pairing: bool,
}

impl PickerMachine {
    pub fn new(bt_name: impl Into<String>, initial_phones: Vec<PairedPhone>) -> Self {
        let bt_name = bt_name.into();
        let state = if initial_phones.is_empty() {
            PickerState::WaitingForPairing { has_phones: false }
        } else {
            PickerState::Picking {
                phones: visible_slice(&initial_phones),
                selected_idx: 0,
                countdown_secs: Some(AUTO_CONNECT_SECS),
            }
        };
        Self {
            state,
            phones: initial_phones,
            bt_name,
            initialized: false,
            explicit_pairing: false,
        }
    }

    pub fn state(&self) -> &PickerState {
        &self.state
    }

    pub fn bt_name(&self) -> &str {
        &self.bt_name
    }

    pub fn set_bt_name(&mut self, bt_name: impl Into<String>) {
        self.bt_name = bt_name.into();
    }

    pub fn view(&self) -> PickerScreenView {
        match &self.state {
            PickerState::Picking {
                phones,
                selected_idx,
                countdown_secs,
            } => PickerScreenView::PhonePicker {
                phones: phones.clone(),
                selected_idx: *selected_idx,
                countdown_secs: *countdown_secs,
            },
            PickerState::Connecting { phone, ticks } => PickerScreenView::Connecting {
                device: phone.name.clone(),
                ticks: *ticks,
                can_switch: !self.phones.is_empty(),
            },
            PickerState::WaitingForPairing { has_phones } => PickerScreenView::WaitingForPairing {
                bt_name: self.bt_name.clone(),
                has_phones: *has_phones,
            },
            PickerState::Pairing { device, pin } => PickerScreenView::Pairing {
                device: device.clone(),
                pin: pin.clone(),
            },
        }
    }

    /// True if a 1-second timer should keep firing.
    pub fn needs_tick(&self) -> bool {
        matches!(
            self.state,
            PickerState::Picking {
                countdown_secs: Some(_),
                ..
            } | PickerState::Connecting { .. }
        )
    }

    /// Update the known paired-phone list (e.g., from BlueZ + MRU merge).
    pub fn update_phones(&mut self, phones: Vec<PairedPhone>) {
        if self.phones == phones && self.initialized {
            return;
        }
        self.initialized = true;
        self.phones = phones;
        let visible = visible_slice(&self.phones);

        match &mut self.state {
            PickerState::Picking {
                phones: cur,
                selected_idx,
                countdown_secs,
            } => {
                if visible.is_empty() {
                    self.state = PickerState::WaitingForPairing { has_phones: false };
                } else {
                    *cur = visible;
                    let max_idx = cur.len(); // index cur.len() is "+ Pair New Phone"
                    if *selected_idx > max_idx {
                        *selected_idx = 0;
                    }
                    if countdown_secs.is_none() && cur.is_empty() {
                        *countdown_secs = Some(AUTO_CONNECT_SECS);
                    }
                }
            }
            PickerState::WaitingForPairing { has_phones } => {
                if !visible.is_empty() && !self.explicit_pairing {
                    self.state = PickerState::Picking {
                        phones: visible,
                        selected_idx: 0,
                        countdown_secs: Some(AUTO_CONNECT_SECS),
                    };
                } else {
                    *has_phones = !visible.is_empty();
                }
            }
            PickerState::Connecting { .. } | PickerState::Pairing { .. } => {}
        }
    }

    pub fn set_pairing_request(&mut self, req: Option<(String, String)>) {
        match req {
            Some((device, pin)) => {
                self.state = PickerState::Pairing { device, pin };
            }
            None => {
                if matches!(self.state, PickerState::Pairing { .. }) {
                    self.state = if self.phones.is_empty() {
                        PickerState::WaitingForPairing { has_phones: false }
                    } else {
                        PickerState::Picking {
                            phones: visible_slice(&self.phones),
                            selected_idx: 0,
                            countdown_secs: None,
                        }
                    };
                }
            }
        }
    }

    /// Advance countdown / connecting dots by 1 second.
    pub fn on_tick(&mut self) -> Option<PickerAction> {
        match &mut self.state {
            PickerState::Picking {
                phones,
                selected_idx,
                countdown_secs,
            } => {
                let secs = (*countdown_secs)?;
                if secs <= 1 {
                    let target = phones
                        .get(*selected_idx)
                        .or_else(|| phones.first())
                        .cloned()?;
                    self.state = PickerState::Connecting {
                        phone: target.clone(),
                        ticks: 0,
                    };
                    return Some(PickerAction::Connect(target));
                }
                *countdown_secs = Some(secs - 1);
                None
            }
            PickerState::Connecting { ticks, .. } => {
                *ticks = ticks.wrapping_add(1);
                None
            }
            _ => None,
        }
    }

    /// Handle decoded touch / rotary knob input.
    pub fn on_input(&mut self, input: PickerInput) -> Option<PickerAction> {
        let view = self.view();
        match input {
            PickerInput::TouchDown { x, y } => {
                let target = hit_test(&view, x, y)?;
                self.activate_target(target)
            }
            PickerInput::TouchMove { .. } | PickerInput::TouchUp { .. } => None,
            PickerInput::Navigate(delta) => {
                if let PickerState::Picking {
                    phones,
                    selected_idx,
                    countdown_secs,
                } = &mut self.state
                {
                    let total = phones.len() + 1; // phones + "+ Pair New Phone"
                    let cur = *selected_idx as isize;
                    let step = if delta >= 0 { 1isize } else { -1isize };
                    *selected_idx = (cur + step).rem_euclid(total as isize) as usize;
                    // Pause auto-connect once the user starts browsing.
                    *countdown_secs = None;
                }
                None
            }
            PickerInput::Select => match &self.state {
                PickerState::Picking {
                    phones,
                    selected_idx,
                    ..
                } => {
                    if *selected_idx < phones.len() {
                        self.activate_target(HitTarget::Phone(*selected_idx))
                    } else {
                        self.activate_target(HitTarget::PairNew)
                    }
                }
                PickerState::Connecting { .. } => self.activate_target(HitTarget::SwitchPhone),
                PickerState::WaitingForPairing { has_phones: true } => self.activate_target(HitTarget::Back),
                PickerState::Pairing { .. } => Some(PickerAction::AcceptPairing),
                _ => None,
            },
            PickerInput::GenericInteract => {
                if matches!(self.state, PickerState::Pairing { .. }) {
                    return Some(PickerAction::AcceptPairing);
                }
                // Any generic press during countdown pauses it so the user isn't raced.
                if let PickerState::Picking { countdown_secs, .. } = &mut self.state {
                    *countdown_secs = None;
                }
                None
            }
        }
    }

    fn activate_target(&mut self, target: HitTarget) -> Option<PickerAction> {
        match (&self.state, target) {
            (PickerState::Picking { phones, .. }, HitTarget::Phone(idx)) => {
                let phone = phones.get(idx)?.clone();
                self.state = PickerState::Connecting {
                    phone: phone.clone(),
                    ticks: 0,
                };
                Some(PickerAction::Connect(phone))
            }
            (PickerState::Picking { .. }, HitTarget::PairNew) => {
                self.explicit_pairing = true;
                self.state = PickerState::WaitingForPairing {
                    has_phones: !self.phones.is_empty(),
                };
                Some(PickerAction::EnterPairingMode)
            }
            (PickerState::Connecting { .. }, HitTarget::SwitchPhone) => {
                self.state = PickerState::Picking {
                    phones: visible_slice(&self.phones),
                    selected_idx: 0,
                    countdown_secs: None,
                };
                Some(PickerAction::CancelConnect)
            }
            (PickerState::WaitingForPairing { has_phones: true }, HitTarget::Back) => {
                self.explicit_pairing = false;
                self.state = PickerState::Picking {
                    phones: visible_slice(&self.phones),
                    selected_idx: 0,
                    countdown_secs: None,
                };
                None
            }
            (PickerState::Pairing { .. }, HitTarget::AcceptPairing) => Some(PickerAction::AcceptPairing),
            _ => None,
        }
    }
}

fn visible_slice(phones: &[PairedPhone]) -> Vec<PairedPhone> {
    phones.iter().take(MAX_VISIBLE_PHONES).cloned().collect()
}
