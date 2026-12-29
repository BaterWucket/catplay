//! Responsive layout, hit-testing, and `catplay_fb::RenderOp` generation.

use catplay_fb::{Anchor, AssetType, RenderOp, TextAlign, UiRect, Unit};

use crate::devices::PairedPhone;

// Dark automotive palette (0xRRGGBBAA)
pub const COLOR_BG: u32 = 0x0B1220FF;
pub const COLOR_CARD: u32 = 0x162238FF;
pub const COLOR_CARD_SELECTED: u32 = 0x1E3356FF;
pub const COLOR_ACCENT: u32 = 0x3B82F6FF;
pub const COLOR_BORDER_IDLE: u32 = 0x2B3D5FFF;
pub const COLOR_PAIR_BG: u32 = 0x132620FF;
pub const COLOR_PAIR_BORDER: u32 = 0x22C55EFF;
pub const COLOR_TEXT_PRIMARY: u32 = 0xF8FAFCFF;
pub const COLOR_TEXT_SECONDARY: u32 = 0x94A3B8FF;
pub const COLOR_TEXT_ACCENT: u32 = 0x60A5FAFF;
pub const COLOR_TEXT_GREEN: u32 = 0x4ADE80FF;
pub const COLOR_BADGE_BG: u32 = 0x2563EBFF;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PickerScreenView {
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HitTarget {
    Phone(usize),
    PairNew,
    SwitchPhone,
    Back,
    AcceptPairing,
}

#[derive(Clone, Copy, Debug)]
struct NormRect {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl NormRect {
    fn from_center(cx: f32, cy: f32, w: f32, h: f32) -> Self {
        Self {
            x0: cx - w * 0.5,
            y0: cy - h * 0.5,
            x1: cx + w * 0.5,
            y1: cy + h * 0.5,
        }
    }

    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }

    fn to_ui_rect(self) -> UiRect {
        UiRect {
            x: Unit::Percent((self.x0 + self.x1) * 0.5),
            y: Unit::Percent((self.y0 + self.y1) * 0.5),
            w: Unit::Percent(self.x1 - self.x0),
            h: Unit::Percent(self.y1 - self.y0),
            anchor: Anchor::Center,
        }
    }

    fn cx(&self) -> f32 {
        (self.x0 + self.x1) * 0.5
    }

    fn cy(&self) -> f32 {
        (self.y0 + self.y1) * 0.5
    }
}

/// Compute normalized card rects for the phone picker view.
fn picker_card_rects(count: usize) -> Vec<NormRect> {
    let n = count.max(1);
    let total_w = 0.88_f32;
    let gap = 0.025_f32;
    let card_w = (total_w - gap * (n as f32 - 1.0)) / n as f32;
    let start_x = 0.5 - total_w * 0.5;
    let cy = 0.49_f32;
    let card_h = 0.36_f32;
    (0..n)
        .map(|i| {
            let cx = start_x + card_w * (i as f32 + 0.5) + gap * i as f32;
            NormRect::from_center(cx, cy, card_w, card_h)
        })
        .collect()
}

fn pair_new_rect() -> NormRect {
    NormRect::from_center(0.5, 0.82, 0.36, 0.14)
}

fn switch_phone_rect() -> NormRect {
    NormRect::from_center(0.5, 0.80, 0.30, 0.14)
}

fn back_rect() -> NormRect {
    NormRect::from_center(0.14, 0.14, 0.16, 0.12)
}

fn accept_pairing_rect() -> NormRect {
    NormRect::from_center(0.5, 0.80, 0.32, 0.14)
}

pub fn hit_test(view: &PickerScreenView, x: f32, y: f32) -> Option<HitTarget> {
    match view {
        PickerScreenView::PhonePicker { phones, .. } => {
            for (i, rect) in picker_card_rects(phones.len()).into_iter().enumerate() {
                if i < phones.len() && rect.contains(x, y) {
                    return Some(HitTarget::Phone(i));
                }
            }
            if pair_new_rect().contains(x, y) {
                return Some(HitTarget::PairNew);
            }
            None
        }
        PickerScreenView::Connecting { can_switch: true, .. } => {
            if switch_phone_rect().contains(x, y) {
                Some(HitTarget::SwitchPhone)
            } else {
                None
            }
        }
        PickerScreenView::WaitingForPairing { has_phones: true, .. } => {
            if back_rect().contains(x, y) {
                Some(HitTarget::Back)
            } else {
                None
            }
        }
        PickerScreenView::Pairing { .. } => {
            if accept_pairing_rect().contains(x, y) {
                Some(HitTarget::AcceptPairing)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Approximate half-glyph-height offset in normalized screen height so text
/// sits visually centered inside boxes when `FontRenderer::draw_text` treats
/// `y` as the top of the ascent box (`baseline_y = y + ascent`).
fn text_y_centered(cy: f32, font_size_pt: f32) -> f32 {
    cy - font_size_pt * 0.0019
}

/// Produce `catplay_fb::RenderOp` commands for any picker screen state.
pub fn render_ops(
    view: &PickerScreenView,
    logo_bytes: &'static [u8],
    font_bytes: &'static [u8],
) -> Vec<RenderOp> {
    let mut ops = vec![
        RenderOp::LoadAssetConst {
            id: "logo",
            buf: logo_bytes,
            asset_type: AssetType::Image,
        },
        RenderOp::LoadAssetConst {
            id: "font",
            buf: font_bytes,
            asset_type: AssetType::Font,
        },
        RenderOp::SetBackground { rgba: COLOR_BG },
    ];

    match view {
        PickerScreenView::PhonePicker {
            phones,
            selected_idx,
            countdown_secs,
        } => {
            // Header title
            ops.push(RenderOp::DrawText {
                text: "Select iPhone".into(),
                rect: UiRect {
                    x: Unit::Percent(0.5),
                    y: Unit::Percent(text_y_centered(0.11, 28.0)),
                    w: Unit::Percent(0.8),
                    h: Unit::Px(0.0),
                    anchor: Anchor::BaselineCenter,
                },
                align: TextAlign::Center,
                font_id: "font".into(),
                font_size_pt: 28.0,
                color: COLOR_TEXT_PRIMARY,
            });

            // Subtitle (countdown or instruction)
            let subtitle = match countdown_secs {
                Some(secs) => {
                    let target = phones
                        .get(*selected_idx)
                        .or_else(|| phones.first())
                        .map(|p| truncate_chars(&p.name, 22))
                        .unwrap_or_else(|| "iPhone".into());
                    format!("Auto-connecting to {target} in {secs}s — tap to switch")
                }
                None => "Tap a phone to connect".into(),
            };
            let subtitle_color = if countdown_secs.is_some() {
                COLOR_TEXT_ACCENT
            } else {
                COLOR_TEXT_SECONDARY
            };
            ops.push(RenderOp::DrawText {
                text: subtitle,
                rect: UiRect {
                    x: Unit::Percent(0.5),
                    y: Unit::Percent(text_y_centered(0.215, 15.0)),
                    w: Unit::Percent(0.9),
                    h: Unit::Px(0.0),
                    anchor: Anchor::BaselineCenter,
                },
                align: TextAlign::Center,
                font_id: "font".into(),
                font_size_pt: 15.0,
                color: subtitle_color,
            });

            // Phone cards
            let cards = picker_card_rects(phones.len());
            let max_name_chars = match phones.len() {
                1 => 26,
                2 => 20,
                3 => 16,
                _ => 13,
            };
            for (i, phone) in phones.iter().enumerate() {
                let card = cards[i];
                let selected = i == *selected_idx;
                ops.push(RenderOp::FillRoundedRect {
                    rect: card.to_ui_rect(),
                    radius_dp: 16.0,
                    rgba: if selected { COLOR_CARD_SELECTED } else { COLOR_CARD },
                    border_rgba: Some(if selected { COLOR_ACCENT } else { COLOR_BORDER_IDLE }),
                    border_dp: if selected { 3.5 } else { 1.5 },
                });

                // Top pill badge for selected / countdown
                if selected {
                    let pill = NormRect::from_center(card.cx(), card.y0 + 0.068, (card.x1 - card.x0) * 0.56, 0.068);
                    ops.push(RenderOp::FillRoundedRect {
                        rect: pill.to_ui_rect(),
                        radius_dp: 10.0,
                        rgba: COLOR_BADGE_BG,
                        border_rgba: None,
                        border_dp: 0.0,
                    });
                    let badge_txt = match countdown_secs {
                        Some(s) => format!("NEXT · {s}s"),
                        None => "SELECTED".into(),
                    };
                    ops.push(RenderOp::DrawText {
                        text: badge_txt,
                        rect: UiRect {
                            x: Unit::Percent(pill.cx()),
                            y: Unit::Percent(text_y_centered(pill.cy(), 11.0)),
                            w: Unit::Percent(pill.x1 - pill.x0),
                            h: Unit::Px(0.0),
                            anchor: Anchor::BaselineCenter,
                        },
                        align: TextAlign::Center,
                        font_id: "font".into(),
                        font_size_pt: 11.0,
                        color: COLOR_TEXT_PRIMARY,
                    });
                }

                // Friendly phone name
                let name_pt = if phones.len() <= 2 { 21.0 } else { 18.0 };
                ops.push(RenderOp::DrawText {
                    text: truncate_chars(&phone.name, max_name_chars),
                    rect: UiRect {
                        x: Unit::Percent(card.cx()),
                        y: Unit::Percent(text_y_centered(card.cy() + 0.015, name_pt)),
                        w: Unit::Percent((card.x1 - card.x0) * 0.9),
                        h: Unit::Px(0.0),
                        anchor: Anchor::BaselineCenter,
                    },
                    align: TextAlign::Center,
                    font_id: "font".into(),
                    font_size_pt: name_pt,
                    color: COLOR_TEXT_PRIMARY,
                });

                // Short MAC suffix caption
                let suffix = if phone.mac.len() >= 8 {
                    &phone.mac[phone.mac.len() - 8..]
                } else {
                    &phone.mac
                };
                ops.push(RenderOp::DrawText {
                    text: format!("BT · {suffix}"),
                    rect: UiRect {
                        x: Unit::Percent(card.cx()),
                        y: Unit::Percent(text_y_centered(card.y1 - 0.065, 12.0)),
                        w: Unit::Percent((card.x1 - card.x0) * 0.9),
                        h: Unit::Px(0.0),
                        anchor: Anchor::BaselineCenter,
                    },
                    align: TextAlign::Center,
                    font_id: "font".into(),
                    font_size_pt: 12.0,
                    color: COLOR_TEXT_SECONDARY,
                });
            }

            // "+ Pair New Phone" bottom button
            let pair_btn = pair_new_rect();
            let pair_selected = *selected_idx == phones.len();
            ops.push(RenderOp::FillRoundedRect {
                rect: pair_btn.to_ui_rect(),
                radius_dp: 14.0,
                rgba: COLOR_PAIR_BG,
                border_rgba: Some(COLOR_PAIR_BORDER),
                border_dp: if pair_selected { 3.5 } else { 1.5 },
            });
            ops.push(RenderOp::DrawText {
                text: "+ Pair New Phone".into(),
                rect: UiRect {
                    x: Unit::Percent(pair_btn.cx()),
                    y: Unit::Percent(text_y_centered(pair_btn.cy(), 17.0)),
                    w: Unit::Percent(pair_btn.x1 - pair_btn.x0),
                    h: Unit::Px(0.0),
                    anchor: Anchor::BaselineCenter,
                },
                align: TextAlign::Center,
                font_id: "font".into(),
                font_size_pt: 17.0,
                color: COLOR_TEXT_GREEN,
            });
        }

        PickerScreenView::Connecting {
            device,
            ticks,
            can_switch,
        } => {
            ops.push(RenderOp::BlitAsset {
                id: "logo".into(),
                rect: UiRect {
                    x: Unit::Percent(0.5),
                    y: Unit::Percent(0.36),
                    w: Unit::Dp(160.0),
                    h: Unit::Dp(160.0),
                    anchor: Anchor::Center,
                },
            });
            ops.push(RenderOp::DrawText {
                text: format!(
                    "Connecting to {}{}",
                    truncate_chars(device, 24),
                    ".".repeat(ticks % 3 + 1)
                ),
                rect: UiRect {
                    x: Unit::Percent(0.5),
                    y: Unit::Percent(text_y_centered(0.61, 24.0)),
                    w: Unit::Percent(0.85),
                    h: Unit::Px(0.0),
                    anchor: Anchor::BaselineCenter,
                },
                align: TextAlign::Center,
                font_id: "font".into(),
                font_size_pt: 24.0,
                color: COLOR_TEXT_PRIMARY,
            });

            if *can_switch {
                let btn = switch_phone_rect();
                ops.push(RenderOp::FillRoundedRect {
                    rect: btn.to_ui_rect(),
                    radius_dp: 14.0,
                    rgba: COLOR_CARD_SELECTED,
                    border_rgba: Some(COLOR_ACCENT),
                    border_dp: 2.0,
                });
                ops.push(RenderOp::DrawText {
                    text: "Switch Phone".into(),
                    rect: UiRect {
                        x: Unit::Percent(btn.cx()),
                        y: Unit::Percent(text_y_centered(btn.cy(), 18.0)),
                        w: Unit::Percent(btn.x1 - btn.x0),
                        h: Unit::Px(0.0),
                        anchor: Anchor::BaselineCenter,
                    },
                    align: TextAlign::Center,
                    font_id: "font".into(),
                    font_size_pt: 18.0,
                    color: COLOR_TEXT_PRIMARY,
                });
            }
        }

        PickerScreenView::WaitingForPairing { bt_name, has_phones } => {
            if *has_phones {
                let btn = back_rect();
                ops.push(RenderOp::FillRoundedRect {
                    rect: btn.to_ui_rect(),
                    radius_dp: 12.0,
                    rgba: COLOR_CARD,
                    border_rgba: Some(COLOR_BORDER_IDLE),
                    border_dp: 1.5,
                });
                ops.push(RenderOp::DrawText {
                    text: "← Back".into(),
                    rect: UiRect {
                        x: Unit::Percent(btn.cx()),
                        y: Unit::Percent(text_y_centered(btn.cy(), 16.0)),
                        w: Unit::Percent(btn.x1 - btn.x0),
                        h: Unit::Px(0.0),
                        anchor: Anchor::BaselineCenter,
                    },
                    align: TextAlign::Center,
                    font_id: "font".into(),
                    font_size_pt: 16.0,
                    color: COLOR_TEXT_PRIMARY,
                });
            }
            ops.push(RenderOp::BlitAsset {
                id: "logo".into(),
                rect: UiRect {
                    x: Unit::Percent(0.5),
                    y: Unit::Percent(0.36),
                    w: Unit::Dp(150.0),
                    h: Unit::Dp(150.0),
                    anchor: Anchor::Center,
                },
            });
            ops.push(RenderOp::DrawText {
                text: "Pair a new iPhone".into(),
                rect: UiRect {
                    x: Unit::Percent(0.5),
                    y: Unit::Percent(text_y_centered(0.62, 24.0)),
                    w: Unit::Percent(0.85),
                    h: Unit::Px(0.0),
                    anchor: Anchor::BaselineCenter,
                },
                align: TextAlign::Center,
                font_id: "font".into(),
                font_size_pt: 24.0,
                color: COLOR_TEXT_PRIMARY,
            });
            ops.push(RenderOp::DrawText {
                text: format!("Open Bluetooth Settings → select \"{bt_name}\""),
                rect: UiRect {
                    x: Unit::Percent(0.5),
                    y: Unit::Percent(text_y_centered(0.74, 16.0)),
                    w: Unit::Percent(0.9),
                    h: Unit::Px(0.0),
                    anchor: Anchor::BaselineCenter,
                },
                align: TextAlign::Center,
                font_id: "font".into(),
                font_size_pt: 16.0,
                color: COLOR_TEXT_ACCENT,
            });
        }

        PickerScreenView::Pairing { device, pin } => {
            ops.push(RenderOp::DrawText {
                text: format!("Pairing with {}", truncate_chars(device, 24)),
                rect: UiRect {
                    x: Unit::Percent(0.5),
                    y: Unit::Percent(text_y_centered(0.28, 24.0)),
                    w: Unit::Percent(0.85),
                    h: Unit::Px(0.0),
                    anchor: Anchor::BaselineCenter,
                },
                align: TextAlign::Center,
                font_id: "font".into(),
                font_size_pt: 24.0,
                color: COLOR_TEXT_PRIMARY,
            });
            ops.push(RenderOp::DrawText {
                text: format!("PIN: {pin}"),
                rect: UiRect {
                    x: Unit::Percent(0.5),
                    y: Unit::Percent(text_y_centered(0.50, 38.0)),
                    w: Unit::Percent(0.8),
                    h: Unit::Px(0.0),
                    anchor: Anchor::BaselineCenter,
                },
                align: TextAlign::Center,
                font_id: "font".into(),
                font_size_pt: 38.0,
                color: COLOR_TEXT_ACCENT,
            });
            let btn = accept_pairing_rect();
            ops.push(RenderOp::FillRoundedRect {
                rect: btn.to_ui_rect(),
                radius_dp: 14.0,
                rgba: COLOR_PAIR_BG,
                border_rgba: Some(COLOR_PAIR_BORDER),
                border_dp: 2.5,
            });
            ops.push(RenderOp::DrawText {
                text: "Confirm Pairing".into(),
                rect: UiRect {
                    x: Unit::Percent(btn.cx()),
                    y: Unit::Percent(text_y_centered(btn.cy(), 18.0)),
                    w: Unit::Percent(btn.x1 - btn.x0),
                    h: Unit::Px(0.0),
                    anchor: Anchor::BaselineCenter,
                },
                align: TextAlign::Center,
                font_id: "font".into(),
                font_size_pt: 18.0,
                color: COLOR_TEXT_GREEN,
            });
        }
    }

    ops.push(RenderOp::ReleaseAsset { id: "logo".into() });
    ops.push(RenderOp::ReleaseFont { id: "font".into() });
    ops
}
