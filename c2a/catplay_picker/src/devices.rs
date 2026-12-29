//! Persistent MRU ordering for paired iPhones (`MAC\tName` per line).

use std::{fs, io, path::Path};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PairedPhone {
    pub mac: String,
    pub name: String,
}

impl PairedPhone {
    pub fn new(mac: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            mac: normalize_mac(&mac.into()),
            name: sanitize_name(&name.into()),
        }
    }
}

pub fn normalize_mac(mac: &str) -> String {
    mac.trim().to_ascii_uppercase()
}

fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c == '\t' || c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "iPhone".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn parse_mru(contents: &str) -> Vec<PairedPhone> {
    let mut out = Vec::new();
    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (mac, name) = match line.split_once('\t') {
            Some((m, n)) => (m, n),
            None => (line, "iPhone"),
        };
        let mac = normalize_mac(mac);
        if mac.len() != 17 {
            continue;
        }
        if !out.iter().any(|p: &PairedPhone| p.mac == mac) {
            out.push(PairedPhone::new(mac, name));
        }
    }
    out
}

pub fn serialize_mru(phones: &[PairedPhone]) -> String {
    let mut out = String::new();
    for p in phones {
        out.push_str(&normalize_mac(&p.mac));
        out.push('\t');
        out.push_str(&sanitize_name(&p.name));
        out.push('\n');
    }
    out
}

/// Move `phone` to the front of `mru` (index 0 = most recently connected).
pub fn upsert_mru(mru: &[PairedPhone], phone: PairedPhone) -> Vec<PairedPhone> {
    let mac = normalize_mac(&phone.mac);
    let mut out = Vec::with_capacity(mru.len() + 1);
    let name = if phone.name.trim().is_empty() {
        mru.iter()
            .find(|p| normalize_mac(&p.mac) == mac)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "iPhone".to_string())
    } else {
        sanitize_name(&phone.name)
    };
    out.push(PairedPhone::new(mac.clone(), name));
    for existing in mru {
        if normalize_mac(&existing.mac) != mac {
            out.push(PairedPhone::new(&existing.mac, &existing.name));
        }
    }
    out
}

/// Merge persisted MRU order with live BlueZ paired devices.
///
/// - Preserves MRU order for devices present in both lists.
/// - Prefers live BlueZ name when non-empty and not just a raw MAC address.
/// - Appends any newly paired BlueZ devices not yet in MRU.
/// - If `bluez_live` is non-empty, only includes devices still paired in BlueZ.
///   If `bluez_live` is empty, falls back to `mru` so temporary DBus hiccups
///   don't blank out the picker UI.
pub fn merge_paired_devices(mru: &[PairedPhone], bluez_live: &[PairedPhone]) -> Vec<PairedPhone> {
    if bluez_live.is_empty() {
        return mru.to_vec();
    }

    let mut out = Vec::with_capacity(bluez_live.len());
    for entry in mru {
        let mac = normalize_mac(&entry.mac);
        if let Some(live) = bluez_live.iter().find(|b| normalize_mac(&b.mac) == mac) {
            let preferred = pick_name(&live.name, &entry.name, &mac);
            out.push(PairedPhone::new(mac, preferred));
        }
    }
    for live in bluez_live {
        let mac = normalize_mac(&live.mac);
        if !out.iter().any(|p| p.mac == mac) {
            let preferred = pick_name(&live.name, "iPhone", &mac);
            out.push(PairedPhone::new(mac, preferred));
        }
    }
    out
}

fn pick_name(live: &str, fallback: &str, mac: &str) -> String {
    let live_t = live.trim();
    if !live_t.is_empty()
        && !live_t.eq_ignore_ascii_case(mac)
        && !live_t.eq_ignore_ascii_case(&mac.replace(':', "-"))
        && live_t != "iPhone"
    {
        return sanitize_name(live_t);
    }
    let fb_t = fallback.trim();
    if !fb_t.is_empty() {
        return sanitize_name(fb_t);
    }
    if !live_t.is_empty() {
        sanitize_name(live_t)
    } else {
        "iPhone".to_string()
    }
}

pub fn load_mru_file(path: &Path) -> Vec<PairedPhone> {
    match fs::read_to_string(path) {
        Ok(s) => parse_mru(&s),
        Err(_) => Vec::new(),
    }
}

pub fn save_mru_file(path: &Path, phones: &[PairedPhone]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(path, serialize_mru(phones))
}
