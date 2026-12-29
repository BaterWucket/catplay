use std::path::PathBuf;

use catplay_fb::Renderer;
use catplay_hid::{KnobReport, TouchScreenSingleReport};
use catplay_picker::{
    AUTO_CONNECT_SECS, HidInputDecoder, HitTarget, PairedPhone, PickerAction, PickerInput, PickerMachine, PickerScreenView, PickerState,
    hit_test, merge_paired_devices, parse_mru, render_ops, serialize_mru, upsert_mru,
};

const ASSET_LOGO: &[u8] = include_bytes!("../../catplay_c2a/assets/logo.jpg");
const ASSET_FONT: &[u8] = include_bytes!("../../catplay_c2a/assets/Exo2-Light.otf");

fn sample_phones() -> Vec<PairedPhone> {
    vec![
        PairedPhone::new("AA:BB:CC:DD:EE:01", "Antoni's iPhone"),
        PairedPhone::new("AA:BB:CC:DD:EE:02", "Anna's iPhone"),
        PairedPhone::new("AA:BB:CC:DD:EE:03", "Work Phone"),
    ]
}

#[test]
fn mru_roundtrip_and_merge() {
    let initial = vec![
        PairedPhone::new("aa:bb:cc:dd:ee:02", "Anna's iPhone"),
        PairedPhone::new("AA:BB:CC:DD:EE:01", "iPhone"),
    ];
    let text = serialize_mru(&initial);
    let parsed = parse_mru(&text);
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].mac, "AA:BB:CC:DD:EE:02");

    let bumped = upsert_mru(&parsed, PairedPhone::new("aa:bb:cc:dd:ee:01", "Antoni's iPhone"));
    assert_eq!(bumped[0].mac, "AA:BB:CC:DD:EE:01");
    assert_eq!(bumped[0].name, "Antoni's iPhone");
    assert_eq!(bumped[1].mac, "AA:BB:CC:DD:EE:02");

    let live = vec![
        PairedPhone::new("AA:BB:CC:DD:EE:03", "Guest iPhone"),
        PairedPhone::new("AA:BB:CC:DD:EE:02", "Anna's iPhone"),
        PairedPhone::new("AA:BB:CC:DD:EE:01", "AA:BB:CC:DD:EE:01"),
    ];
    let merged = merge_paired_devices(&bumped, &live);
    assert_eq!(merged.len(), 3);
    assert_eq!(merged[0].name, "Antoni's iPhone"); // fallback keeps friendly name
    assert_eq!(merged[1].name, "Anna's iPhone");
    assert_eq!(merged[2].name, "Guest iPhone");
}

#[test]
fn countdown_auto_connects_after_five_seconds() {
    let mut m = PickerMachine::new("CatPlay", sample_phones());
    assert_eq!(
        m.state(),
        &PickerState::Picking {
            phones: sample_phones(),
            selected_idx: 0,
            countdown_secs: Some(AUTO_CONNECT_SECS),
        }
    );
    for expected in (1..AUTO_CONNECT_SECS).rev() {
        assert_eq!(m.on_tick(), None);
        match m.state() {
            PickerState::Picking { countdown_secs, .. } => assert_eq!(*countdown_secs, Some(expected)),
            other => panic!("expected Picking, got {other:?}"),
        }
    }
    let action = m.on_tick();
    assert_eq!(action, Some(PickerAction::Connect(sample_phones()[0].clone())));
    assert!(matches!(m.state(), PickerState::Connecting { .. }));
}

#[test]
fn knob_navigation_pauses_countdown_and_selects() {
    let mut m = PickerMachine::new("CatPlay", sample_phones());
    assert_eq!(m.on_input(PickerInput::Navigate(1)), None);
    match m.state() {
        PickerState::Picking {
            selected_idx,
            countdown_secs,
            ..
        } => {
            assert_eq!(*selected_idx, 1);
            assert_eq!(*countdown_secs, None);
        }
        other => panic!("unexpected state: {other:?}"),
    }
    // Tick must NOT auto-connect while paused.
    assert_eq!(m.on_tick(), None);

    let act = m.on_input(PickerInput::Select);
    assert_eq!(act, Some(PickerAction::Connect(sample_phones()[1].clone())));

    // Switching back during Connecting cancels paging and pauses countdown.
    let cancel = m.on_input(PickerInput::Select);
    assert_eq!(cancel, Some(PickerAction::CancelConnect));
    assert!(matches!(
        m.state(),
        PickerState::Picking {
            countdown_secs: None,
            ..
        }
    ));
}

#[test]
fn touch_selects_phone_and_pair_new() {
    let phones = sample_phones();
    let mut m = PickerMachine::new("CatPlay", phones.clone());
    let view = m.view();
    assert_eq!(hit_test(&view, 0.5, 0.49), Some(HitTarget::Phone(1)));
    assert_eq!(hit_test(&view, 0.5, 0.82), Some(HitTarget::PairNew));

    assert_eq!(
        m.on_input(PickerInput::TouchDown { x: 0.5, y: 0.82 }),
        Some(PickerAction::EnterPairingMode)
    );
    assert!(matches!(
        m.state(),
        PickerState::WaitingForPairing { has_phones: true }
    ));
    // Back returns to picker
    assert_eq!(m.on_input(PickerInput::TouchDown { x: 0.14, y: 0.14 }), None);
    assert!(matches!(m.state(), PickerState::Picking { .. }));

    // Tap third card directly
    assert_eq!(
        m.on_input(PickerInput::TouchDown { x: 0.80, y: 0.49 }),
        Some(PickerAction::Connect(phones[2].clone()))
    );
}

#[test]
fn hid_decoder_parses_touchscreen_and_knob() {
    let mut dec = HidInputDecoder::new();
    let touch_desc = TouchScreenSingleReport::descriptor(1920, 720);
    let knob_desc = KnobReport::descriptor();
    dec.register_device("touch-1", &touch_desc);
    dec.register_device("knob-1", &knob_desc);

    let down = TouchScreenSingleReport::new(true, 960, 360).to_bytes();
    match dec.decode("touch-1", &down) {
        Some(PickerInput::TouchDown { x, y }) => {
            assert!((x - 0.5).abs() < 0.01, "x={x}");
            assert!((y - 0.5).abs() < 0.01, "y={y}");
        }
        other => panic!("expected TouchDown, got {other:?}"),
    }
    let up = TouchScreenSingleReport::new(false, 960, 360).to_bytes();
    assert!(matches!(dec.decode("touch-1", &up), Some(PickerInput::TouchUp { .. })));

    let turn = KnobReport::new(false, false, false, 0, 0, 1).to_bytes();
    assert_eq!(dec.decode("knob-1", &turn), Some(PickerInput::Navigate(1)));
    let press = KnobReport::new(true, false, false, 0, 0, 0).to_bytes();
    assert_eq!(dec.decode("knob-1", &press), Some(PickerInput::Select));
    let release = KnobReport::new(false, false, false, 0, 0, 0).to_bytes();
    assert_eq!(dec.decode("knob-1", &release), None);
}

#[test]
fn render_preview_pngs() {
    let out_dir = std::env::var_os("CATPLAY_PREVIEW_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("catplay-picker-preview"));
    std::fs::create_dir_all(&out_dir).unwrap();

    let phones = sample_phones();
    let cases = [
        (
            "picker_1920x720.png",
            1920,
            720,
            168.0,
            PickerScreenView::PhonePicker {
                phones: phones.clone(),
                selected_idx: 0,
                countdown_secs: Some(4),
            },
        ),
        (
            "picker_800x480.png",
            800,
            480,
            110.0,
            PickerScreenView::PhonePicker {
                phones: phones.into_iter().take(2).collect(),
                selected_idx: 1,
                countdown_secs: None,
            },
        ),
        (
            "connecting_1920x720.png",
            1920,
            720,
            168.0,
            PickerScreenView::Connecting {
                device: "Antoni's iPhone".into(),
                ticks: 2,
                can_switch: true,
            },
        ),
    ];

    for (name, w, h, dpi, view) in cases {
        let mut r = Renderer::new(w, h, dpi);
        let ops = render_ops(&view, ASSET_LOGO, ASSET_FONT);
        r.execute(&ops).unwrap();
        let path = out_dir.join(name);
        r.framebuffer().save_surface(&path).unwrap();
        assert!(path.exists());
    }
}

#[test]
fn bluez_discovery_transitions_from_waiting_to_picking() {
    let mut m = PickerMachine::new("CatPlay", vec![]);
    assert_eq!(m.state(), &PickerState::WaitingForPairing { has_phones: false });

    // Late BlueZ discovery when user did NOT tap "+ Pair New Phone" enters Picking with countdown.
    let phones = sample_phones();
    m.update_phones(phones.clone());
    assert_eq!(
        m.state(),
        &PickerState::Picking {
            phones: phones.clone(),
            selected_idx: 0,
            countdown_secs: Some(AUTO_CONNECT_SECS),
        }
    );

    // Explicit "+ Pair New Phone" stays in WaitingForPairing even across subsequent BlueZ polls.
    assert_eq!(
        m.on_input(PickerInput::TouchDown { x: 0.5, y: 0.82 }),
        Some(PickerAction::EnterPairingMode)
    );
    assert_eq!(m.state(), &PickerState::WaitingForPairing { has_phones: true });
    m.update_phones(phones.clone());
    assert_eq!(m.state(), &PickerState::WaitingForPairing { has_phones: true });
}
