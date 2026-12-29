//! Platform-independent Option A phone selector for CatPlay.
//!
//! Includes:
//! - MRU paired-device list persistence (`catplay_devices.txt`)
//! - Standard USB HID report descriptor parser & decoder (touch + rotary knob)
//! - Option A countdown/picker state machine
//! - Responsive `catplay_fb` layout & hit-testing

pub mod devices;
pub mod hid_parser;
pub mod layout;
pub mod state;

pub use devices::{PairedPhone, merge_paired_devices, parse_mru, serialize_mru, upsert_mru};
pub use hid_parser::{HidInputDecoder, HidReportLayout, PickerInput};
pub use layout::{HitTarget, PickerScreenView, hit_test, render_ops};
pub use state::{AUTO_CONNECT_SECS, PickerAction, PickerMachine, PickerState};
