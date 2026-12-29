use catplay_fb::RenderOp;
use catplay_picker::{PairedPhone, PickerScreenView, render_ops};
use std::fmt::{Display, Formatter};

const ASSET_LOGO: &[u8] = include_bytes!("../../assets/logo.jpg");
const ASSET_FONT: &[u8] = include_bytes!("../../assets/Exo2-Light.otf");
const CACHE_VERSION: &str = "ui-v2-picker";

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum UiState {
    Hidden,
    WaitingForConnection,
    PhonePicker {
        phones: Vec<PairedPhone>,
        selected_idx: usize,
        countdown_secs: Option<u8>,
    },
    Connecting {
        device: String,
        ticks: usize,
        can_switch: bool,
    },
    WaitingForPairing {
        bt_name: String,
        has_phones: bool,
    },
    Pairing {
        device: String,
        pin: String,
    },
}

impl UiState {
    pub fn cache_file_name(&self) -> Option<String> {
        match self {
            UiState::WaitingForConnection => Some("catplay_welcome.h264".to_string()),
            _ => None,
        }
    }

    pub fn cache_hash(&self) -> String {
        format!("{CACHE_VERSION}:{self}")
    }

    pub fn as_ops(&self) -> Vec<RenderOp> {
        let view = match self {
            UiState::Hidden => return vec![],
            UiState::WaitingForConnection => PickerScreenView::WaitingForPairing {
                bt_name: "CatPlay".into(),
                has_phones: false,
            },
            UiState::PhonePicker {
                phones,
                selected_idx,
                countdown_secs,
            } => PickerScreenView::PhonePicker {
                phones: phones.clone(),
                selected_idx: *selected_idx,
                countdown_secs: *countdown_secs,
            },
            UiState::Connecting {
                device,
                ticks,
                can_switch,
            } => PickerScreenView::Connecting {
                device: device.clone(),
                ticks: *ticks,
                can_switch: *can_switch,
            },
            UiState::WaitingForPairing { bt_name, has_phones } => PickerScreenView::WaitingForPairing {
                bt_name: bt_name.clone(),
                has_phones: *has_phones,
            },
            UiState::Pairing { device, pin } => PickerScreenView::Pairing {
                device: device.clone(),
                pin: pin.clone(),
            },
        };
        render_ops(&view, ASSET_LOGO, ASSET_FONT)
    }
}

impl Display for UiState {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
