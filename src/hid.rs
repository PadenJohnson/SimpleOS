//! USB HID devices beyond the simple "boot" keyboard and mouse: anything that describes its
//! reports with a report descriptor. That covers drawing tablets and touchscreens (absolute
//! pointers), keyboards' volume and play keys (the consumer page), keyboards and mice that
//! only speak their full report format, gamepads and joysticks; and Xbox 360-style
//! controllers (XInput), which aren't HID but send a fixed report.
//!
//! A gamepad drives Theos as a keyboard: the d-pad and left stick are the arrow keys, A is
//! Space, B Esc, X Ctrl, Y and Start Enter, and the shoulder buttons the Shift keys (the
//! pinball flippers). Games and menus already use those keys.
//!
//! This file only reads descriptors and turns reports into input; `usb.rs` talks to the
//! devices. It uses nothing from the kernel but `alloc`, so `tools/hidtest` checks it on the
//! host.

use alloc::vec::Vec;

/// What a report asks Theos to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    /// A set 1 scancode (bit 7: released), as a PS/2 keyboard sends.
    Key(u8),
    /// Relative movement (y down), buttons (bit 0 left, 1 right, 2 middle), wheel (down).
    Move { dx: i32, dy: i32, buttons: u8, wheel: i8 },
    /// The same from a touchpad's fingers (Settings > Mouse gives touchpads their own speed).
    Pad { dx: i32, dy: i32, buttons: u8, wheel: i8 },
    /// An absolute position, 0..=65535 across the whole desktop each way.
    Point { x: u32, y: u32, buttons: u8 },
    /// A touch screen's fingers: how many touch it, and where the first two are (0..=65535
    /// across the screen each way). touch.rs turns them into taps, scrolling and drags.
    Touch { n: u8, pts: [(u16, u16); 2] },
    Media(Media),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Media {
    VolumeUp,
    VolumeDown,
    Mute,
    PlayPause,
    Next,
    Previous,
    Stop,
    /// A laptop's brightness keys, and a Sleep key.
    BrightnessUp,
    BrightnessDown,
    Sleep,
}

// Usage pages and usages (HID Usage Tables).
const DESKTOP: u16 = 0x01;
const KEYBOARD: u16 = 0x07;
const BUTTON: u16 = 0x09;
const CONSUMER: u16 = 0x0C;
const DIGITIZER: u16 = 0x0D;
const U_POINTER: u16 = 0x01;
const U_MOUSE: u16 = 0x02;
const U_JOYSTICK: u16 = 0x04;
const U_GAMEPAD: u16 = 0x05;
const U_KEYBOARD: u16 = 0x06;
const U_X: u16 = 0x30;
const U_Y: u16 = 0x31;
const U_WHEEL: u16 = 0x38;
const U_HAT: u16 = 0x39;
/// A precision touchpad's application collection (digitizer page, Touch Pad).
const TOUCHPAD: u32 = (DIGITIZER as u32) << 16 | 0x05;
const TOUCH_SCREEN: u32 = (DIGITIZER as u32) << 16 | 0x04;
const U_CONFIDENCE: u16 = 0x47;
const U_CONTACT_ID: u16 = 0x51;
const U_INPUT_MODE: u16 = 0x52;
const U_CONTACT_COUNT: u16 = 0x54;
const U_SCAN_TIME: u16 = 0x56;
const U_TIP: u16 = 0x42;

#[derive(Clone, Debug)]
pub struct Field {
    pub report_id: u8,
    /// Bit position in the report (after the ID byte, if the device uses IDs).
    pub bit: usize,
    pub size: u8,
    pub count: u16,
    /// Usages as page << 16 | id: one per element for variables, the choices for arrays.
    pub usages: Vec<u32>,
    pub min: i32,
    pub max: i32,
    pub variable: bool,
    pub relative: bool,
    /// The application collection around it (page << 16 | usage).
    pub app: u32,
}

/// A parsed report descriptor: input reports, and feature reports (settings a device keeps,
/// such as a touchpad's mode).
#[derive(Clone, Debug, Default)]
pub struct Descriptor {
    pub fields: Vec<Field>,
    pub features: Vec<Field>,
    pub uses_ids: bool,
    /// The application collections, in order (page << 16 | usage).
    pub apps: Vec<u32>,
}

#[derive(Clone, Copy, Default)]
struct Globals {
    page: u16,
    min: i32,
    /// The maximum read unsigned and signed (which applies depends on the minimum).
    max_u: u32,
    max_s: i32,
    size: u8,
    count: u16,
    id: u8,
}

fn data(b: &[u8]) -> u32 {
    b.iter().rev().fold(0u32, |a, &x| a << 8 | x as u32)
}

fn signed(v: u32, bytes: usize) -> i32 {
    match bytes {
        1 => v as u8 as i8 as i32,
        2 => v as u16 as i16 as i32,
        _ => v as i32,
    }
}

/// Parse a report descriptor. Unknown items are skipped; a broken descriptor gives what was
/// understood before the break.
pub fn parse(d: &[u8]) -> Descriptor {
    let mut out = Descriptor::default();
    let mut g = Globals::default();
    let mut stack: Vec<Globals> = Vec::new();
    let mut usages: Vec<u32> = Vec::new();
    let (mut umin, mut umax): (Option<u32>, Option<u32>) = (None, None);
    let mut colls: Vec<u32> = Vec::new(); // application usage of each open collection (0: not one)
    let mut bits: Vec<(u8, usize)> = Vec::new(); // bit position per report ID
    let mut fbits: Vec<(u8, usize)> = Vec::new(); // the same for feature reports
    let mut i = 0;
    while i < d.len() {
        let prefix = d[i];
        if prefix == 0xFE {
            // Long item: skip it.
            let n = *d.get(i + 1).unwrap_or(&0) as usize;
            i += 3 + n;
            continue;
        }
        let n = [0, 1, 2, 4][(prefix & 3) as usize];
        let Some(b) = d.get(i + 1..i + 1 + n) else { break };
        let v = data(b);
        i += 1 + n;
        let full = |v: u32, page: u16| if n == 4 { v } else { (page as u32) << 16 | (v & 0xFFFF) };
        match (prefix >> 2) & 3 {
            0 => {
                // Main items.
                match prefix >> 4 {
                    0x8 => {
                        // Input.
                        let variable = v & 2 != 0;
                        let mut list = core::mem::take(&mut usages);
                        if let (Some(a), Some(z)) = (umin, umax) {
                            if z >= a && z - a < 1024 {
                                list.extend(a..=z);
                            }
                        }
                        let pos = match bits.iter_mut().find(|(id, _)| *id == g.id) {
                            Some((_, p)) => p,
                            None => {
                                bits.push((g.id, 0));
                                &mut bits.last_mut().unwrap().1
                            }
                        };
                        let len = g.size as usize * g.count as usize;
                        if v & 1 == 0 && g.size > 0 && g.size <= 32 && g.count > 0 {
                            let max = if g.min >= 0 { g.max_u.min(i32::MAX as u32) as i32 } else { g.max_s.max(g.min) };
                            out.fields.push(Field {
                                report_id: g.id,
                                bit: *pos,
                                size: g.size,
                                count: g.count,
                                usages: list,
                                min: g.min,
                                max,
                                variable,
                                relative: v & 4 != 0,
                                app: colls.iter().rev().copied().find(|&a| a != 0).unwrap_or(0),
                            });
                        }
                        *pos += len;
                    }
                    0xB => {
                        // Feature.
                        let mut list = core::mem::take(&mut usages);
                        if let (Some(a), Some(z)) = (umin, umax) {
                            if z >= a && z - a < 1024 {
                                list.extend(a..=z);
                            }
                        }
                        let pos = match fbits.iter_mut().find(|(id, _)| *id == g.id) {
                            Some((_, p)) => p,
                            None => {
                                fbits.push((g.id, 0));
                                &mut fbits.last_mut().unwrap().1
                            }
                        };
                        if g.size > 0 && g.size <= 32 && g.count > 0 {
                            out.features.push(Field {
                                report_id: g.id,
                                bit: *pos,
                                size: g.size,
                                count: g.count,
                                usages: list,
                                min: g.min,
                                max: g.max_u.min(i32::MAX as u32) as i32,
                                variable: v & 2 != 0,
                                relative: false,
                                app: colls.iter().rev().copied().find(|&a| a != 0).unwrap_or(0),
                            });
                        }
                        *pos += g.size as usize * g.count as usize;
                    }
                    0x9 => {} // output
                    0xA => {
                        // Collection: application (1) ones say what the device is.
                        let usage = usages.first().copied().or(umin).unwrap_or(0);
                        if v & 0xFF == 1 {
                            out.apps.push(usage);
                            colls.push(usage);
                        } else {
                            colls.push(0);
                        }
                    }
                    0xC => {
                        colls.pop();
                    }
                    _ => {}
                }
                usages.clear();
                umin = None;
                umax = None;
            }
            1 => match prefix >> 4 {
                0x0 => g.page = v as u16,
                0x1 => g.min = signed(v, n),
                0x2 => {
                    g.max_u = v;
                    g.max_s = signed(v, n);
                }
                0x7 => g.size = v as u8,
                0x8 => {
                    g.id = v as u8;
                    out.uses_ids = true;
                }
                0x9 => g.count = v as u16,
                0xA => stack.push(g),
                0xB => g = stack.pop().unwrap_or(g),
                _ => {}
            },
            2 => match prefix >> 4 {
                0x0 => usages.push(full(v, g.page)),
                0x1 => umin = Some(full(v, g.page)),
                0x2 => umax = Some(full(v, g.page)),
                _ => {}
            },
            _ => {}
        }
    }
    out
}

fn get_bits(r: &[u8], bit: usize, size: u8) -> Option<u32> {
    if size == 0 || size > 32 || bit + size as usize > r.len() * 8 {
        return None;
    }
    let mut v: u64 = 0;
    for k in 0..size as usize {
        let b = bit + k;
        v |= ((r[b / 8] >> (b % 8)) & 1) as u64 * (1 << k);
    }
    Some(v as u32)
}

/// A value read as the field's logical range says (signed if its minimum is negative).
fn value(f: &Field, raw: u32) -> i32 {
    if f.min < 0 && f.size < 32 && raw & (1 << (f.size - 1)) != 0 {
        (raw | !((1u32 << f.size) - 1)) as i32
    } else {
        raw as i32
    }
}

fn page(u: u32) -> u16 {
    (u >> 16) as u16
}
fn id(u: u32) -> u16 {
    u as u16
}

/// A device's state between reports: what's held, so presses and releases come out once.
#[derive(Default)]
pub struct Device {
    pub desc: Descriptor,
    keys: Vec<u8>,
    media: Vec<u16>,
    pad: Vec<u8>,
    buttons: u8,
    touch: Gestures,
}

/// A touchpad's gesture in progress.
#[derive(Default)]
pub struct Gestures {
    /// The fingers in the last report: (contact ID, x, y).
    fingers: Vec<(i32, i32, i32)>,
    /// Milliseconds, counted from the reports' scan times (or 8 ms a report).
    time: u32,
    last_scan: Option<i32>,
    /// The gesture: when the first finger touched, the most fingers, how far they moved
    /// (logical units), whether the pad was pressed down (a click).
    since: u32,
    most: usize,
    moved: i32,
    clicked: bool,
    /// Scrolling left over below one notch, and movement below one pixel.
    scroll: i32,
    rest: (i32, i32),
    /// The pad's own button (bit 0 left, 1 right).
    button: u8,
    /// One finger moving the pointer: its place smoothed (the 1€ filter, `math::smooth`),
    /// which finger that is, and the movement below one unit left over.
    smooth: crate::math::smooth::OneEuro,
    margin: crate::math::smooth::Margin,
    smooth_id: Option<i32>,
    frac: (f32, f32),
}

impl Gestures {
    /// One report of the fingers on the pad: (contact ID, x, y) each, in the pad's own units
    /// (`xr` across), y growing downward; whether the pad itself is pressed down (a clickpad's
    /// click); and how many milliseconds since the last report. One finger moves the pointer,
    /// two scroll, a quick tap clicks (two fingers: a right click). The pointer movement,
    /// buttons and scrolling go into `out`. (I2C touchpads and the laptops' PS/2 ones, `pstouch.rs`.)
    pub fn feed(&mut self, fingers: Vec<(i32, i32, i32)>, button: u8, dt: u32, xr: i32, out: &mut Vec<Out>) {
        let t = self;
        let xr = xr.max(1);
        t.time = t.time.wrapping_add(dt);
        let n = fingers.len();
        // Pixels per logical unit: the pad's width is about 1100 pixels of pointer travel.
        let scale = |d: i32| d * 1100;
        let mut dx = 0;
        let mut dy = 0;
        let mut wheel = 0i32;
        if n > 0 && t.fingers.is_empty() {
            t.since = t.time;
            t.most = n;
            t.moved = 0;
            t.clicked = false;
            t.scroll = 0;
            t.rest = (0, 0);
        }
        t.most = t.most.max(n);
        // How the matching fingers moved since the last report.
        let moves: Vec<(i32, i32)> = fingers.iter().filter_map(|(id, x, y)| t.fingers.iter().find(|p| p.0 == *id).map(|p| (x - p.1, y - p.2))).collect();
        // One finger: where it is, smoothed, and a margin of a 400th of the pad it can
        // wobble in. Resting, the pointer stays still (a finger wobbles by a few units); quick,
        // it follows closely. (1.5 Hz still; a pad's width a second adds 30 Hz.)
        let steady = match fingers.as_slice() {
            [(id, x, y)] => {
                if t.smooth_id != Some(*id) || t.fingers.len() != 1 {
                    t.smooth = crate::math::smooth::OneEuro::new(1.5, 30.0 / xr as f32);
                    t.margin = crate::math::smooth::Margin::new(xr as f32 / 400.0);
                    t.smooth_id = Some(*id);
                    t.frac = (0.0, 0.0);
                }
                let before = t.margin.value();
                let f = t.smooth.filter(*x as f32, *y as f32, dt.clamp(1, 200) as f32 / 1000.0);
                let after = t.margin.follow(f.0, f.1);
                before.map(|b| {
                    let (fx, fy) = (after.0 - b.0 + t.frac.0, after.1 - b.1 + t.frac.1);
                    let (ix, iy) = (fx as i32, fy as i32);
                    t.frac = (fx - ix as f32, fy - iy as f32);
                    (ix, iy)
                })
            }
            _ => {
                t.smooth_id = None;
                None
            }
        };
        if !moves.is_empty() && n == t.fingers.len() {
            let (mx, my) = (moves.iter().map(|m| m.0).sum::<i32>() / moves.len() as i32, moves.iter().map(|m| m.1).sum::<i32>() / moves.len() as i32);
            t.moved += mx.abs() + my.abs();
            match n {
                1 => {
                    let (mx, my) = steady.unwrap_or((mx, my));
                    // Quicker movements go further (simple acceleration).
                    let fast = if mx.abs() + my.abs() > xr / 60 { 3 } else { 2 };
                    let (ax, ay) = (scale(mx) * fast / 2 + t.rest.0, scale(my) * fast / 2 + t.rest.1);
                    dx = ax / xr;
                    dy = ay / xr;
                    t.rest = (ax % xr, ay % xr);
                }
                2 => {
                    // The page follows the fingers: up scrolls down. A notch every 1/15 of the pad.
                    t.scroll += my;
                    let notch = (xr / 15).max(1);
                    while t.scroll <= -notch {
                        wheel += 1;
                        t.scroll += notch;
                    }
                    while t.scroll >= notch {
                        wheel -= 1;
                        t.scroll -= notch;
                    }
                }
                _ => {}
            }
        }
        // The pad pressed down: a right click with two fingers on it.
        let pressed = if button != 0 { if n >= 2 { 2 } else { 1 } } else { 0 };
        if pressed != 0 {
            t.clicked = true;
        }
        if dx != 0 || dy != 0 || wheel != 0 || pressed != t.button {
            out.push(Out::Pad { dx, dy, buttons: pressed, wheel: wheel.clamp(-127, 127) as i8 });
            t.button = pressed;
        }
        // All fingers up: a short touch that didn't move is a tap.
        if n == 0 && !t.fingers.is_empty() {
            let quick = t.time.wrapping_sub(t.since) < 250;
            if quick && t.moved < xr / 40 && !t.clicked && t.most <= 2 {
                let b = if t.most == 2 { 2 } else { 1 };
                out.push(Out::Pad { dx: 0, dy: 0, buttons: b, wheel: 0 });
                out.push(Out::Pad { dx: 0, dy: 0, buttons: 0, wheel: 0 });
            }
        }
        t.fingers = fingers;
    }
}

/// What a descriptor makes a device, for the log.
pub fn describe(d: &Descriptor) -> &'static str {
    let has = |u: u16| d.apps.iter().any(|&a| a == (DESKTOP as u32) << 16 | u as u32);
    if has(U_GAMEPAD) || has(U_JOYSTICK) {
        "gamepad"
    } else if d.apps.iter().any(|&a| a == TOUCHPAD) {
        "touchpad"
    } else if d.apps.iter().any(|&a| a == TOUCH_SCREEN) {
        "touch screen"
    } else if d.apps.iter().any(|&a| page(a) == DIGITIZER) {
        "touch screen or drawing tablet"
    } else if has(U_KEYBOARD) {
        if d.apps.iter().any(|&a| page(a) == CONSUMER) { "keyboard with media keys" } else { "keyboard" }
    } else if has(U_MOUSE) || has(U_POINTER) {
        if d.fields.iter().any(|f| f.usages.iter().any(|&u| u == (DESKTOP as u32) << 16 | U_X as u32) && !f.relative) {
            "tablet (absolute pointer)"
        } else {
            "mouse"
        }
    } else if d.apps.iter().any(|&a| page(a) == CONSUMER) {
        "media keys"
    } else {
        "unknown"
    }
}

/// Whether Theos can use anything a descriptor describes.
pub fn useful(d: &Descriptor) -> bool {
    describe(d) != "unknown"
}

impl Device {
    pub fn new(desc: Descriptor) -> Device {
        Device { desc, ..Device::default() }
    }

    /// The bytes one input report can take at most (with its ID byte).
    pub fn report_len(&self) -> usize {
        let bits = self.desc.fields.iter().map(|f| f.bit + f.size as usize * f.count as usize).max().unwrap_or(0);
        bits.div_ceil(8) + self.desc.uses_ids as usize
    }

    /// Turn one input report into input for Theos.
    pub fn report(&mut self, rep: &[u8]) -> Vec<Out> {
        let desc = core::mem::take(&mut self.desc);
        let out = self.interpret(&desc, rep);
        self.desc = desc;
        out
    }

    fn interpret(&mut self, desc: &Descriptor, rep: &[u8]) -> Vec<Out> {
        let mut out = Vec::new();
        let (rid, data) = if desc.uses_ids {
            match rep.split_first() {
                Some((&id, rest)) => (id, rest),
                None => return out,
            }
        } else {
            (0, rep)
        };
        let fields: Vec<&Field> = desc.fields.iter().filter(|f| f.report_id == rid).collect();
        if fields.is_empty() {
            return out;
        }
        // Everything this report says, element by element: (usage, value, field).
        let mut items: Vec<(u32, i32, &Field)> = Vec::new();
        for f in &fields {
            for k in 0..f.count as usize {
                let Some(raw) = get_bits(data, f.bit + k * f.size as usize, f.size) else { break };
                let v = value(f, raw);
                if f.variable {
                    let u = f.usages.get(k).or(f.usages.last()).copied().unwrap_or(0);
                    items.push((u, v, f));
                } else if v >= f.min && v <= f.max {
                    // An array: the value picks one of its usages (0 or below the range: none).
                    if let Some(&u) = f.usages.get((v - f.min) as usize) {
                        if id(u) != 0 {
                            items.push((u, 1, f));
                        }
                    }
                }
            }
        }
        let app_of = |f: &Field| f.app;
        let is_pad = |f: &Field| app_of(f) == (DESKTOP as u32) << 16 | U_GAMEPAD as u32 || app_of(f) == (DESKTOP as u32) << 16 | U_JOYSTICK as u32;

        // A touch screen's fingers.
        if items.iter().any(|(_, _, f)| f.app == TOUCH_SCREEN) {
            let touch: Vec<(u32, i32, &Field)> = items.iter().filter(|(_, _, f)| f.app == TOUCH_SCREEN).map(|&(u, v, f)| (u, v, f)).collect();
            self.touchscreen(&touch, &mut out);
            items.retain(|(_, _, f)| f.app != TOUCH_SCREEN);
        }

        // A precision touchpad's fingers: gestures.
        if items.iter().any(|(_, _, f)| f.app == TOUCHPAD) {
            let touch: Vec<(u32, i32, &Field)> = items.iter().filter(|(_, _, f)| f.app == TOUCHPAD).map(|&(u, v, f)| (u, v, f)).collect();
            self.touchpad(&touch, &mut out);
            items.retain(|(_, _, f)| f.app != TOUCHPAD);
        }

        // Keyboard keys (modifiers are usages E0-E7, like the rest).
        if items.iter().any(|(u, _, _)| page(*u) == KEYBOARD) {
            let mut now: Vec<u8> = items.iter().filter(|(u, v, _)| page(*u) == KEYBOARD && *v != 0 && id(*u) > 3).map(|(u, _, _)| id(*u) as u8).collect();
            if now.contains(&1) {
                now = self.keys.clone(); // "too many keys": keep what we had
            }
            // (The right Alt, usage E6, with the prefix a PS/2 keyboard gives it: it's AltGr
            // on most layouts, which the left one isn't.)
            for &k in &self.keys {
                if !now.contains(&k) {
                    if let Some(sc) = key_scancode(k) {
                        if k == 0xE6 {
                            out.push(Out::Key(0xE0));
                        }
                        out.push(Out::Key(sc | 0x80));
                    }
                }
            }
            for &k in &now {
                if !self.keys.contains(&k) {
                    if let Some(sc) = key_scancode(k) {
                        if k == 0xE6 {
                            out.push(Out::Key(0xE0));
                        }
                        out.push(Out::Key(sc));
                    }
                }
            }
            self.keys = now;
        }

        // Media keys.
        if items.iter().any(|(u, _, _)| page(*u) == CONSUMER) {
            let now: Vec<u16> = items.iter().filter(|(u, v, _)| page(*u) == CONSUMER && *v != 0).map(|(u, _, _)| id(*u)).collect();
            for &m in &now {
                if !self.media.contains(&m) {
                    let what = match m {
                        0xE9 => Some(Media::VolumeUp),
                        0xEA => Some(Media::VolumeDown),
                        0xE2 => Some(Media::Mute),
                        0xCD => Some(Media::PlayPause),
                        0xB5 => Some(Media::Next),
                        0xB6 => Some(Media::Previous),
                        0xB7 => Some(Media::Stop),
                        0x6F => Some(Media::BrightnessUp),
                        0x70 => Some(Media::BrightnessDown),
                        0x32 | 0x34 => Some(Media::Sleep),
                        _ => None,
                    };
                    if let Some(w) = what {
                        out.push(Out::Media(w));
                    }
                }
            }
            self.media = now;
        }

        // Gamepads and joysticks: as keys.
        if items.iter().any(|(_, _, f)| is_pad(f)) {
            let mut now: Vec<u8> = Vec::new();
            for &(u, v, f) in items.iter().filter(|(_, _, f)| is_pad(f)) {
                match (page(u), id(u)) {
                    (BUTTON, b) if v != 0 => {
                        if let Some(sc) = pad_button(b) {
                            now.push(sc);
                        }
                    }
                    (DESKTOP, U_X) | (DESKTOP, U_Y) => {
                        // Outside the middle 60% of the stick's travel counts as pushed.
                        let span = (f.max - f.min).max(1) as i64;
                        let pos = (v as i64 - f.min as i64) * 200 / span - 100; // -100..100
                        let (neg, posk) = if id(u) == U_X { (0x4B, 0x4D) } else { (0x48, 0x50) };
                        if pos < -60 {
                            now.push(neg);
                        } else if pos > 60 {
                            now.push(posk);
                        }
                    }
                    (DESKTOP, U_HAT) => {
                        let dir = v - f.min;
                        if (0..8).contains(&dir) {
                            // 0 up, then clockwise in eighths.
                            if matches!(dir, 7 | 0 | 1) {
                                now.push(0x48);
                            }
                            if matches!(dir, 1..=3) {
                                now.push(0x4D);
                            }
                            if matches!(dir, 3..=5) {
                                now.push(0x50);
                            }
                            if matches!(dir, 5..=7) {
                                now.push(0x4B);
                            }
                        }
                    }
                    _ => {}
                }
            }
            self.pad_keys(now, &mut out);
        }

        // Pointers: relative (mice) or absolute (tablets, touch screens).
        let pointer: Vec<&(u32, i32, &Field)> = items.iter().filter(|(_, _, f)| !is_pad(f)).collect();
        let mut buttons = 0u8;
        let mut any_button = false;
        let (mut dx, mut dy, mut wheel) = (0i32, 0i32, 0i32);
        let (mut ax, mut ay) = (None, None);
        for &&(u, v, f) in &pointer {
            match (page(u), id(u)) {
                (BUTTON, b @ 1..=3) => {
                    any_button = true;
                    if v != 0 {
                        buttons |= 1 << (b - 1);
                    }
                }
                (DIGITIZER, U_TIP) => {
                    any_button = true;
                    if v != 0 {
                        buttons |= 1;
                    }
                }
                (DESKTOP, U_X) | (DESKTOP, U_Y) => {
                    if f.relative {
                        if id(u) == U_X { dx += v } else { dy += v }
                    } else {
                        // First contact only (multi-touch screens repeat X and Y).
                        let span = (f.max - f.min).max(1) as i64;
                        let s = ((v.clamp(f.min, f.max) as i64 - f.min as i64) * 65535 / span) as u32;
                        if id(u) == U_X {
                            ax.get_or_insert(s);
                        } else {
                            ay.get_or_insert(s);
                        }
                    }
                }
                (DESKTOP, U_WHEEL) if f.relative || f.min < 0 => wheel += v,
                _ => {}
            }
        }
        if !any_button {
            buttons = self.buttons;
        }
        if let (Some(x), Some(y)) = (ax, ay) {
            out.push(Out::Point { x, y, buttons });
            self.buttons = buttons;
        } else if dx != 0 || dy != 0 || wheel != 0 || (any_button && buttons != self.buttons) {
            out.push(Out::Move { dx, dy, buttons, wheel: (-wheel).clamp(-127, 127) as i8 });
            self.buttons = buttons;
        }
        out
    }

    /// A precision touchpad's report: one finger moves the pointer, two scroll, a tap clicks
    /// (two fingers: a right click), pressing the pad clicks (with two fingers on it: right).
    fn touchpad(&mut self, items: &[(u32, i32, &Field)], out: &mut Vec<Out>) {
        let t = &mut self.touch;
        // The fingers: a new contact starts where one of its fields comes round again.
        #[derive(Default, Clone, Copy)]
        struct C {
            tip: Option<bool>,
            sure: Option<bool>,
            id: Option<i32>,
            x: Option<i32>,
            y: Option<i32>,
        }
        let mut fingers: Vec<(i32, i32, i32)> = Vec::new();
        let mut cur = C::default();
        let (mut count, mut scan, mut button) = (None, None, 0u8);
        let (mut xr, mut yr) = (1000, 1000);
        let push = |c: &C, fingers: &mut Vec<(i32, i32, i32)>| {
            if c.tip == Some(true) && c.sure != Some(false) {
                if let (Some(x), Some(y)) = (c.x, c.y) {
                    fingers.push((c.id.unwrap_or(0), x, y));
                }
            }
        };
        for &(u, v, f) in items {
            let slot = match (page(u), id(u)) {
                (DIGITIZER, U_TIP) => 0,
                (DIGITIZER, U_CONFIDENCE) => 1,
                (DIGITIZER, U_CONTACT_ID) => 2,
                (DESKTOP, U_X) => 3,
                (DESKTOP, U_Y) => 4,
                (DIGITIZER, U_CONTACT_COUNT) => {
                    count = Some(v);
                    continue;
                }
                (DIGITIZER, U_SCAN_TIME) => {
                    scan = Some((v, f.max));
                    continue;
                }
                (BUTTON, 1) => {
                    if v != 0 {
                        button = 1;
                    }
                    continue;
                }
                _ => continue,
            };
            let taken = [cur.tip.is_some(), cur.sure.is_some(), cur.id.is_some(), cur.x.is_some(), cur.y.is_some()][slot];
            if taken {
                push(&cur, &mut fingers);
                cur = C::default();
            }
            match slot {
                0 => cur.tip = Some(v != 0),
                1 => cur.sure = Some(v != 0),
                2 => cur.id = Some(v),
                3 => {
                    xr = (f.max - f.min).max(1);
                    cur.x = Some(v);
                }
                _ => {
                    yr = (f.max - f.min).max(1);
                    cur.y = Some(v);
                }
            }
        }
        push(&cur, &mut fingers);
        let _ = yr;
        // A report that only continues the one before (more fingers than fit in one: its
        // contact count is 0): skip it.
        if count == Some(0) && !fingers.is_empty() {
            return;
        }
        // Time: scan time counts 100 us and wraps.
        let dt = match (scan, t.last_scan) {
            (Some((s, max)), Some(last)) => ((s - last).rem_euclid(max.max(1) + 1) / 10).clamp(1, 200) as u32,
            _ => 8,
        };
        t.last_scan = scan.map(|s| s.0);
        self.touch.feed(fingers, button, dt, xr, out);
    }

    /// A touch screen's report: every finger touching (tip, and confidence where given), in
    /// contact ID order, scaled to 0..=65535 across the screen.
    fn touchscreen(&mut self, items: &[(u32, i32, &Field)], out: &mut Vec<Out>) {
        #[derive(Default, Clone, Copy)]
        struct C {
            tip: Option<bool>,
            sure: Option<bool>,
            id: Option<i32>,
            x: Option<u16>,
            y: Option<u16>,
        }
        let scale = |v: i32, f: &Field| -> u16 {
            let span = (f.max - f.min).max(1) as i64;
            ((v.clamp(f.min, f.max) as i64 - f.min as i64) * 65535 / span) as u16
        };
        let mut fingers: Vec<(i32, u16, u16)> = Vec::new();
        let mut cur = C::default();
        let mut count = None;
        let push = |c: &C, fingers: &mut Vec<(i32, u16, u16)>| {
            if c.tip == Some(true) && c.sure != Some(false) {
                if let (Some(x), Some(y)) = (c.x, c.y) {
                    fingers.push((c.id.unwrap_or(fingers.len() as i32), x, y));
                }
            }
        };
        for &(u, v, f) in items {
            let slot = match (page(u), id(u)) {
                (DIGITIZER, U_TIP) => 0,
                (DIGITIZER, U_CONFIDENCE) => 1,
                (DIGITIZER, U_CONTACT_ID) => 2,
                (DESKTOP, U_X) => 3,
                (DESKTOP, U_Y) => 4,
                (DIGITIZER, U_CONTACT_COUNT) => {
                    count = Some(v);
                    continue;
                }
                _ => continue,
            };
            let taken = [cur.tip.is_some(), cur.sure.is_some(), cur.id.is_some(), cur.x.is_some(), cur.y.is_some()][slot];
            if taken {
                push(&cur, &mut fingers);
                cur = C::default();
            }
            match slot {
                0 => cur.tip = Some(v != 0),
                1 => cur.sure = Some(v != 0),
                2 => cur.id = Some(v),
                3 => cur.x = Some(scale(v, f)),
                _ => cur.y = Some(scale(v, f)),
            }
        }
        push(&cur, &mut fingers);
        // A report that only continues the one before (its contact count 0): skip it.
        if count == Some(0) && !fingers.is_empty() {
            return;
        }
        fingers.sort_by_key(|f| f.0);
        let mut pts = [(0u16, 0u16); 2];
        for (k, f) in fingers.iter().take(2).enumerate() {
            pts[k] = (f.1, f.2);
        }
        let n = fingers.len().min(10) as u8;
        out.push(Out::Touch { n, pts });
    }

    /// Key presses and releases for a gamepad's new set of held keys.
    fn pad_keys(&mut self, mut now: Vec<u8>, out: &mut Vec<Out>) {
        now.sort_unstable();
        now.dedup();
        for &k in &self.pad {
            if !now.contains(&k) {
                out.push(Out::Key(k | 0x80));
            }
        }
        for &k in &now {
            if !self.pad.contains(&k) {
                out.push(Out::Key(k));
            }
        }
        self.pad = now;
    }
}

/// Gamepad button (1-based, as the HID button page numbers them) -> key.
fn pad_button(b: u16) -> Option<u8> {
    Some(match b {
        1 => 0x39,      // A / cross: Space
        2 => 0x01,      // B / circle: Esc
        3 => 0x1D,      // X / square: Ctrl
        4 => 0x1C,      // Y / triangle: Enter
        5 | 7 => 0x2A,  // left shoulder and trigger: left Shift
        6 | 8 => 0x36,  // right: right Shift
        9 => 0x01,      // Back / Select: Esc
        10 => 0x1C,     // Start: Enter
        _ => return None,
    })
}

/// An Xbox 360 controller (and the many made like it), which isn't HID: a fixed 20-byte
/// report on its interrupt endpoint.
#[derive(Default)]
pub struct XInput {
    pad: Device,
}

impl XInput {
    pub fn report(&mut self, r: &[u8]) -> Vec<Out> {
        let mut out = Vec::new();
        if r.len() < 14 || r[0] != 0x00 || r[1] < 0x14 {
            return out; // not a button report (LED and rumble status come here too)
        }
        let (b0, b1) = (r[2], r[3]);
        let lx = i16::from_le_bytes([r[6], r[7]]) as i32;
        let ly = i16::from_le_bytes([r[8], r[9]]) as i32;
        let mut now = Vec::new();
        let dz = 20000;
        if b0 & 1 != 0 || ly > dz {
            now.push(0x48);
        }
        if b0 & 2 != 0 || ly < -dz {
            now.push(0x50);
        }
        if b0 & 4 != 0 || lx < -dz {
            now.push(0x4B);
        }
        if b0 & 8 != 0 || lx > dz {
            now.push(0x4D);
        }
        let held = [(b0 & 0x10, 0x1C), (b0 & 0x20, 0x01), (b1 & 0x01, 0x2A), (b1 & 0x02, 0x36), (b1 & 0x10, 0x39), (b1 & 0x20, 0x01), (b1 & 0x40, 0x1D), (b1 & 0x80, 0x1C)];
        for (on, sc) in held {
            if on != 0 {
                now.push(sc);
            }
        }
        // Triggers as the shoulder buttons.
        if r[4] > 128 {
            now.push(0x2A);
        }
        if r[5] > 128 {
            now.push(0x36);
        }
        self.pad.pad_keys(now, &mut out);
        out
    }
}

/// USB keyboard usage -> PS/2 set 1 scancode (what the rest of Theos speaks). Modifiers
/// (E0-E7) included.
pub fn key_scancode(u: u8) -> Option<u8> {
    const MODS: [u8; 8] = [0x1D, 0x2A, 0x38, 0x5B, 0x1D, 0x36, 0x38, 0x5C];
    match u {
        0xE0..=0xE7 => Some(MODS[(u - 0xE0) as usize]),
        _ => match usage_to_set1(u) {
            0 => None,
            sc => Some(sc),
        },
    }
}

/// USB HID keyboard usage -> PS/2 set 1 scancode.
pub fn usage_to_set1(u: u8) -> u8 {
    const LETTERS: [u8; 26] = [
        0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18, 0x19, 0x10, 0x13,
        0x1F, 0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C,
    ];
    match u {
        0x04..=0x1D => LETTERS[(u - 0x04) as usize],
        0x1E..=0x27 => u - 0x1E + 0x02, // 1..9, 0
        0x28 => 0x1C,                   // Enter
        0x29 => 0x01,                   // Esc
        0x2A => 0x0E,                   // Backspace
        0x2B => 0x0F,                   // Tab
        0x2C => 0x39,                   // Space
        0x2D => 0x0C,
        0x2E => 0x0D,
        0x2F => 0x1A, // [
        0x30 => 0x1B, // ]
        0x31 | 0x32 => 0x2B, // \ (and the non-US # key)
        0x33 => 0x27, // ;
        0x34 => 0x28, // '
        0x35 => 0x29, // `
        0x36 => 0x33, // ,
        0x37 => 0x34, // .
        0x38 => 0x35, // /
        0x39 => 0x3A, // Caps Lock
        0x46 => 0x54, // Print Screen (as Theos reads it: set 1's SysRq code)
        0x49 => 0x52, // Insert
        0x54 => 0x35, // keypad /
        0x55 => 0x37, // keypad *
        0x56 => 0x4A, // keypad -
        0x57 => 0x4E, // keypad +
        0x58 => 0x1C, // keypad Enter
        0x59..=0x61 => u - 0x59 + 0x02, // keypad 1..9 (as digits)
        0x62 => 0x0B, // keypad 0
        0x63 => 0x34, // keypad .
        0x64 => 0x56, // the extra \ key on some keyboards
        0x3A..=0x43 => u - 0x3A + 0x3B, // F1..F10
        0x44 => 0x57,
        0x45 => 0x58,
        0x4A => 0x47, // Home
        0x4B => 0x49, // PageUp
        0x4C => 0x53, // Delete
        0x4D => 0x4F, // End
        0x4E => 0x51, // PageDown
        0x4F => 0x4D, // Right
        0x50 => 0x4B, // Left
        0x51 => 0x50, // Down
        0x52 => 0x48, // Up
        _ => 0,
    }
}

impl Descriptor {
    /// A touchpad's "input mode" setting (Windows precision touchpads start as a mouse; mode 3
    /// reports the fingers): the feature report to send, with the mode set to 3.
    pub fn touchpad_mode_report(&self) -> Option<Vec<u8>> {
        let f = self.features.iter().find(|f| f.usages.iter().any(|&u| u == (DIGITIZER as u32) << 16 | U_INPUT_MODE as u32))?;
        let rid = f.report_id;
        let bits = self.features.iter().filter(|g| g.report_id == rid).map(|g| g.bit + g.size as usize * g.count as usize).max()?;
        let mut rep = alloc::vec![0u8; bits.div_ceil(8)];
        for k in 0..f.size as usize {
            if (3u32 >> k) & 1 != 0 {
                rep[(f.bit + k) / 8] |= 1 << ((f.bit + k) % 8);
            }
        }
        let mut out = Vec::new();
        if self.uses_ids {
            out.push(rid);
        }
        out.extend(rep);
        Some(out)
    }
}
