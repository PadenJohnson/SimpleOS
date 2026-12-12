//! The boot settings: `boot/theos.conf` (or, on sticks made before Theos had its own loader,
//! `boot/limine.conf`, which has the same form). Only the first entry is used:
//!
//! ```text
//! timeout: 0
//! /Theos
//!     path: boot():/boot/kernel
//!     cmdline: crashtest
//!     resolution: 1600x900
//!     module_path: boot():/photos/autumn.jpg
//! ```

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Default)]
pub struct Conf {
    pub kernel: String,
    pub cmdline: String,
    pub resolution: Option<(u32, u32)>,
    pub modules: Vec<String>,
}

/// "boot():/boot/kernel" -> "/boot/kernel" (the volume the loader started from).
fn path(v: &str) -> String {
    let v = v.trim();
    let v = v.strip_prefix("boot():").unwrap_or(v);
    let mut s = String::from(v);
    if !s.starts_with('/') {
        s.insert(0, '/');
    }
    s
}

pub fn parse(text: &str) -> Conf {
    let mut c = Conf::default();
    let mut entries = 0;
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if t.starts_with('/') {
            entries += 1;
            continue;
        }
        // Settings of a second entry and beyond are someone else's.
        if entries > 1 {
            break;
        }
        let Some((k, v)) = t.split_once(':') else { continue };
        let v = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "path" | "kernel_path" => c.kernel = path(v),
            "cmdline" | "kernel_cmdline" => c.cmdline = String::from(v),
            "module_path" => c.modules.push(path(v)),
            "resolution" => {
                let mut it = v.split('x');
                if let (Some(w), Some(h)) = (it.next().and_then(|w| w.trim().parse().ok()), it.next().and_then(|h| h.trim().split(|c: char| !c.is_ascii_digit()).next()?.parse().ok())) {
                    c.resolution = Some((w, h));
                }
            }
            _ => {}
        }
    }
    if c.kernel.is_empty() {
        c.kernel = String::from("/boot/kernel");
    }
    c
}
