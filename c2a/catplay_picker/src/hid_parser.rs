//! Standard USB HID report descriptor parser and report decoder for CarPlay
//! touchscreens and rotary knobs.

use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PickerInput {
    TouchDown { x: f32, y: f32 },
    TouchMove { x: f32, y: f32 },
    TouchUp { x: f32, y: f32 },
    Navigate(i8),
    Select,
    GenericInteract,
}

#[derive(Clone, Copy, Debug)]
struct BitField {
    bit_offset: usize,
    bit_size: usize,
    logical_min: i32,
    logical_max: i32,
}

impl BitField {
    fn read_unsigned(&self, data: &[u8]) -> Option<u32> {
        if self.bit_size == 0 || self.bit_size > 32 {
            return None;
        }
        let end_bit = self.bit_offset + self.bit_size;
        if end_bit > data.len() * 8 {
            return None;
        }
        let mut val = 0u32;
        for i in 0..self.bit_size {
            let bit_idx = self.bit_offset + i;
            let byte = data[bit_idx / 8];
            let bit = (byte >> (bit_idx % 8)) & 1;
            val |= (bit as u32) << i;
        }
        Some(val)
    }

    fn read_signed(&self, data: &[u8]) -> Option<i32> {
        let raw = self.read_unsigned(data)?;
        if self.logical_min < 0 && self.bit_size < 32 {
            let sign_bit = 1u32 << (self.bit_size - 1);
            if raw & sign_bit != 0 {
                let mask = !((1u32 << self.bit_size) - 1);
                return Some((raw | mask) as i32);
            }
        }
        Some(raw as i32)
    }

    fn read_normalized(&self, data: &[u8]) -> Option<f32> {
        let v = self.read_signed(data)? as f32;
        let lo = self.logical_min as f32;
        let hi = self.logical_max as f32;
        if hi <= lo {
            return None;
        }
        Some(((v - lo) / (hi - lo)).clamp(0.0, 1.0))
    }
}

#[derive(Clone, Debug, Default)]
pub struct HidReportLayout {
    pub report_id: Option<u8>,
    touch_tip: Option<BitField>,
    touch_x: Option<BitField>,
    touch_y: Option<BitField>,
    knob_wheel: Option<BitField>,
    knob_select: Option<BitField>,
    knob_x: Option<BitField>,
    knob_y: Option<BitField>,
}

impl HidReportLayout {
    pub fn is_touchscreen(&self) -> bool {
        self.touch_x.is_some() && self.touch_y.is_some() && self.touch_tip.is_some()
    }

    pub fn is_knob(&self) -> bool {
        self.knob_wheel.is_some() || self.knob_select.is_some()
    }
}

#[derive(Clone, Debug)]
struct GlobalState {
    usage_page: u32,
    logical_min: i32,
    logical_max: i32,
    report_size: usize,
    report_count: usize,
    report_id: Option<u8>,
}

impl Default for GlobalState {
    fn default() -> Self {
        Self {
            usage_page: 0,
            logical_min: 0,
            logical_max: 1,
            report_size: 0,
            report_count: 0,
            report_id: None,
        }
    }
}

fn read_item_uint(bytes: &[u8]) -> u32 {
    let mut v = 0u32;
    for (i, &b) in bytes.iter().take(4).enumerate() {
        v |= (b as u32) << (i * 8);
    }
    v
}

fn read_item_sint(bytes: &[u8]) -> i32 {
    match bytes.len() {
        0 => 0,
        1 => bytes[0] as i8 as i32,
        2 => i16::from_le_bytes([bytes[0], bytes[1]]) as i32,
        4 => i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        _ => read_item_uint(bytes) as i32,
    }
}

/// Parse a USB HID report descriptor into one layout per Report ID.
pub fn parse_descriptor(desc: &[u8]) -> Vec<HidReportLayout> {
    let mut global = GlobalState::default();
    let mut stack: Vec<GlobalState> = Vec::new();
    let mut usages: Vec<u32> = Vec::new();
    let mut usage_min: Option<u32> = None;
    let mut usage_max: Option<u32> = None;
    let mut bit_offsets: HashMap<Option<u8>, usize> = HashMap::new();
    let mut layouts: HashMap<Option<u8>, HidReportLayout> = HashMap::new();
    let mut order: Vec<Option<u8>> = Vec::new();
    let mut in_touch_collection = false;
    let mut collection_depth = 0usize;
    let mut touch_depth = usize::MAX;

    let mut idx = 0;
    while idx < desc.len() {
        let prefix = desc[idx];
        idx += 1;
        if prefix == 0xFE {
            // Long item
            if idx + 2 > desc.len() {
                break;
            }
            let len = desc[idx] as usize;
            idx += 2 + len;
            continue;
        }
        let size = match prefix & 0x03 {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 4,
        };
        let item_type = (prefix >> 2) & 0x03;
        let tag = (prefix >> 4) & 0x0F;
        if idx + size > desc.len() {
            break;
        }
        let data = &desc[idx..idx + size];
        idx += size;

        match (item_type, tag) {
            // Global items
            (1, 0x0) => global.usage_page = read_item_uint(data),
            (1, 0x1) => global.logical_min = read_item_sint(data),
            (1, 0x2) => global.logical_max = read_item_sint(data),
            (1, 0x7) => global.report_size = read_item_uint(data) as usize,
            (1, 0x8) => global.report_id = Some(read_item_uint(data) as u8),
            (1, 0x9) => global.report_count = read_item_uint(data) as usize,
            (1, 0xA) => stack.push(global.clone()),
            (1, 0xB) => {
                if let Some(prev) = stack.pop() {
                    global = prev;
                }
            }
            // Local items
            (2, 0x0) => {
                let u = read_item_uint(data);
                let full = if size <= 2 {
                    (global.usage_page << 16) | u
                } else {
                    u
                };
                usages.push(full);
            }
            (2, 0x1) => {
                let u = read_item_uint(data);
                usage_min = Some(if size <= 2 { (global.usage_page << 16) | u } else { u });
            }
            (2, 0x2) => {
                let u = read_item_uint(data);
                usage_max = Some(if size <= 2 { (global.usage_page << 16) | u } else { u });
            }
            // Main items
            (0, 0xA) => {
                // Collection
                collection_depth += 1;
                if usages
                    .iter()
                    .any(|&u| u == 0x000D_0004 || u == 0x000D_0022 || u == 0x000D_0002)
                {
                    in_touch_collection = true;
                    touch_depth = touch_depth.min(collection_depth);
                }
                usages.clear();
                usage_min = None;
                usage_max = None;
            }
            (0, 0xC) => {
                // End Collection
                if collection_depth == touch_depth {
                    in_touch_collection = false;
                    touch_depth = usize::MAX;
                }
                collection_depth = collection_depth.saturating_sub(1);
                usages.clear();
                usage_min = None;
                usage_max = None;
            }
            (0, 0x8) => {
                // Input
                let flags = read_item_uint(data);
                let is_constant = (flags & 0x01) != 0;
                let rid = global.report_id;
                if !layouts.contains_key(&rid) {
                    order.push(rid);
                    layouts.insert(
                        rid,
                        HidReportLayout {
                            report_id: rid,
                            ..Default::default()
                        },
                    );
                }
                let bit_pos = bit_offsets.entry(rid).or_insert(0);
                let layout = layouts.get_mut(&rid).unwrap();

                let expanded_usages: Vec<u32> = if !usages.is_empty() {
                    usages.clone()
                } else if let (Some(lo), Some(hi)) = (usage_min, usage_max)
                    && hi >= lo
                {
                    (lo..=hi.min(lo.saturating_add(64))).collect()
                } else {
                    Vec::new()
                };

                if !is_constant && global.report_size > 0 {
                    for i in 0..global.report_count {
                        let offset = *bit_pos + i * global.report_size;
                        let usage = expanded_usages
                            .get(i)
                            .or_else(|| expanded_usages.last())
                            .copied()
                            .unwrap_or(0);
                        let field = BitField {
                            bit_offset: offset,
                            bit_size: global.report_size,
                            logical_min: global.logical_min,
                            logical_max: global.logical_max,
                        };
                        match usage {
                            // Digitizer Touch (0x33) or Tip Switch (0x42)
                            0x000D_0033 | 0x000D_0042 if layout.touch_tip.is_none() => {
                                layout.touch_tip = Some(field);
                            }
                            // Generic Desktop X / Y
                            0x0001_0030 if in_touch_collection && layout.touch_x.is_none() => {
                                layout.touch_x = Some(field);
                            }
                            0x0001_0031 if in_touch_collection && layout.touch_y.is_none() => {
                                layout.touch_y = Some(field);
                            }
                            0x0001_0030 if !in_touch_collection && layout.knob_x.is_none() => {
                                layout.knob_x = Some(field);
                            }
                            0x0001_0031 if !in_touch_collection && layout.knob_y.is_none() => {
                                layout.knob_y = Some(field);
                            }
                            // Generic Desktop Dial (0x37) or Wheel (0x38)
                            0x0001_0037 | 0x0001_0038 if layout.knob_wheel.is_none() => {
                                layout.knob_wheel = Some(field);
                            }
                            // Button 1 (Primary/Select)
                            0x0009_0001 if layout.knob_select.is_none() => {
                                layout.knob_select = Some(field);
                            }
                            _ => {}
                        }
                    }
                }
                *bit_pos += global.report_size * global.report_count;
                usages.clear();
                usage_min = None;
                usage_max = None;
            }
            (0, 0x9) | (0, 0xB) => {
                // Output / Feature
                usages.clear();
                usage_min = None;
                usage_max = None;
            }
            _ => {}
        }
    }

    order
        .into_iter()
        .filter_map(|k| layouts.remove(&k))
        .collect()
}

/// Stateful decoder mapping raw CarPlay HID reports into `PickerInput` events.
#[derive(Default, Debug)]
pub struct HidInputDecoder {
    devices: HashMap<String, Vec<HidReportLayout>>,
    was_touched: bool,
    last_xy: (f32, f32),
    last_select: bool,
    last_knob_x: i32,
}

impl HidInputDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_device(&mut self, uuid: impl Into<String>, descriptor: &[u8]) {
        let layouts = parse_descriptor(descriptor);
        if !layouts.is_empty() {
            self.devices.insert(uuid.into(), layouts);
        }
    }

    pub fn clear(&mut self) {
        self.devices.clear();
        self.was_touched = false;
        self.last_select = false;
        self.last_knob_x = 0;
    }

    pub fn decode(&mut self, uuid: &str, report: &[u8]) -> Option<PickerInput> {
        let layouts = self.devices.get(uuid)?;
        if report.is_empty() {
            return None;
        }
        let (layout, payload) = match layouts.iter().find(|l| l.report_id == Some(report[0])) {
            Some(l) => (l, &report[1..]),
            None => (layouts.iter().find(|l| l.report_id.is_none())?, report),
        };

        if layout.is_touchscreen() {
            let tip = layout.touch_tip?.read_unsigned(payload)? != 0;
            let x = layout.touch_x?.read_normalized(payload)?;
            let y = layout.touch_y?.read_normalized(payload)?;
            self.last_xy = (x, y);
            return match (self.was_touched, tip) {
                (false, true) => {
                    self.was_touched = true;
                    Some(PickerInput::TouchDown { x, y })
                }
                (true, true) => Some(PickerInput::TouchMove { x, y }),
                (true, false) => {
                    self.was_touched = false;
                    Some(PickerInput::TouchUp { x, y })
                }
                (false, false) => None,
            };
        }

        if layout.is_knob() {
            if let Some(wheel_f) = layout.knob_wheel
                && let Some(delta) = wheel_f.read_signed(payload)
                && delta != 0
            {
                return Some(PickerInput::Navigate(if delta > 0 { 1 } else { -1 }));
            }
            if let Some(kx_f) = layout.knob_x
                && let Some(kx) = kx_f.read_signed(payload)
            {
                let prev = self.last_knob_x;
                self.last_knob_x = kx;
                if prev == 0 && kx != 0 {
                    return Some(PickerInput::Navigate(if kx > 0 { 1 } else { -1 }));
                }
            }
            if let Some(sel_f) = layout.knob_select
                && let Some(raw) = sel_f.read_unsigned(payload)
            {
                let pressed = raw != 0;
                let rising = pressed && !self.last_select;
                self.last_select = pressed;
                if rising {
                    return Some(PickerInput::Select);
                }
            }
            return None;
        }

        Some(PickerInput::GenericInteract)
    }
}
