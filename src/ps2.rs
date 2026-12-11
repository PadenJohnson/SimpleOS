//! PS/2 keyboard + mouse. Interrupt handlers push events into a queue;
//! the main loop pops them and does the drawing.
// A PC thing: on 64-bit ARM computers only the pointer position bookkeeping is used.
#![cfg_attr(target_arch = "aarch64", allow(dead_code))]

use core::sync::atomic::{AtomicI32, AtomicU8, Ordering::*};
use spin::Mutex;
use crate::interrupts::without_interrupts;
use crate::port::Port;
use alloc::vec::Vec;

const DATA: u16 = 0x60;
const CMD: u16 = 0x64; // status register when read, command register when written

#[derive(Clone, Copy, Debug)]
pub enum Event {
    /// Raw scancode (set 1). Bit 7 set = key released.
    Key(u8),
    /// Absolute position after this packet, button bits (bit0 left, bit1 right, bit2 middle),
    /// and wheel movement (positive = scroll down / toward the user).
    Mouse { x: i32, y: i32, buttons: u8, wheel: i8 },
    /// A keyboard's volume or play key (USB keyboards).
    Media(crate::hid::Media),
    /// A laptop touchpad's packet in its own mode (`pstouch.rs`), and when it came (ms):
    /// turned into `Mouse` events by `pop`, outside the interrupt handler.
    Pad { bytes: [u8; 6], len: u8, ms: u32 },
    /// A touch screen's fingers (hid::Out::Touch) and when (ms): turned into pointer, wheel
    /// and key events by `pop` (touch.rs).
    Touch { n: u8, pts: [(u16, u16); 2], ms: u32 },
}

const QLEN: usize = 256;
struct Queue {
    buf: [Event; QLEN],
    head: usize,
    len: usize,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue { buf: [Event::Key(0); QLEN], head: 0, len: 0 });

/// Called from interrupt handlers only (interrupts are already off there).
fn push(e: Event) {
    let mut q = QUEUE.lock();
    if q.len == QLEN {
        return; // drop when full
    }
    let i = (q.head + q.len) % QLEN;
    q.buf[i] = e;
    q.len += 1;
}

/// Add an event from outside an interrupt handler (USB input).
pub fn inject(e: Event) {
    without_interrupts(|| push(e));
}

/// An absolute position from a tablet or touch screen: 0..=65535 across the whole desktop.
pub fn inject_point(fx: u32, fy: u32, buttons: u8) {
    without_interrupts(|| {
        let x = (fx.min(65535) as i64 * (BOUND_W.load(Relaxed) - 1).max(0) as i64 / 65535) as i32;
        let y = (fy.min(65535) as i64 * (BOUND_H.load(Relaxed) - 1).max(0) as i64 / 65535) as i32;
        let (x, y) = keep(x, y);
        MOUSE_X.store(x, Relaxed);
        MOUSE_Y.store(y, Relaxed);
        push(Event::Mouse { x, y, buttons, wheel: 0 });
    });
}

/// Relative mouse movement from a USB mouse (dy positive = down, wheel positive = scroll down).
pub fn inject_mouse(dx: i32, dy: i32, buttons: u8, wheel: i8) {
    without_interrupts(|| {
        let pct = mouse_pct(dx, dy);
        let (x, y) = keep(MOUSE_X.load(Relaxed) + speed(dx, pct, &REM_X), MOUSE_Y.load(Relaxed) + speed(dy, pct, &REM_Y));
        MOUSE_X.store(x, Relaxed);
        MOUSE_Y.store(y, Relaxed);
        push(Event::Mouse { x, y, buttons, wheel: notches(wheel) });
    });
}

/// Relative movement from a touchpad's fingers (`hid::Out::Pad`): the touchpad's own speed
/// (its gestures already make a quick finger go further).
pub fn inject_pad(dx: i32, dy: i32, buttons: u8, wheel: i8) {
    without_interrupts(|| {
        let pct = PAD_SPEED.load(Relaxed);
        let (x, y) = keep(MOUSE_X.load(Relaxed) + speed(dx, pct, &REM_X), MOUSE_Y.load(Relaxed) + speed(dy, pct, &REM_Y));
        MOUSE_X.store(x, Relaxed);
        MOUSE_Y.store(y, Relaxed);
        push(Event::Mouse { x, y, buttons, wheel: notches(wheel) });
    });
}

/// Called from the main loop.
pub fn pop() -> Option<Event> {
    loop {
        let e = without_interrupts(|| {
            let mut q = QUEUE.lock();
            if q.len == 0 {
                return None;
            }
            let e = q.buf[q.head];
            q.head = (q.head + 1) % QLEN;
            q.len -= 1;
            Some(e)
        })?;
        match e {
            // A touchpad's packet: its movement, clicks and scrolling join the queue.
            Event::Pad { bytes, len, ms } => {
                let outs = PAD.lock().as_mut().map(|d| d.packet(&bytes[..len as usize], ms)).unwrap_or_default();
                for o in outs {
                    match o {
                        crate::hid::Out::Move { dx, dy, buttons, wheel } => inject_mouse(dx, dy, buttons, wheel),
                        crate::hid::Out::Pad { dx, dy, buttons, wheel } => inject_pad(dx, dy, buttons, wheel),
                        _ => {}
                    }
                }
            }
            Event::Touch { n, pts, ms } => {
                crate::touch::set_seen();
                let p = [touch_place(pts[0]), touch_place(pts[1])];
                let acts = TOUCH.lock().feed(n as usize, p, ms, &crate::touch::kind_at);
                touch_do(acts);
            }
            e => return Some(e),
        }
    }
}

/// The touch screen's gestures in progress.
static TOUCH: Mutex<crate::touch::Touch> = Mutex::new(crate::touch::Touch::INIT);

/// A touch screen's point (0..=65535 each way) on the desktop: on the first screen (the
/// laptop's own, where its touch screen is), else across the whole desktop.
fn touch_place(p: (u16, u16)) -> (i32, i32) {
    let (rx, ry, rw, rh) = (AREAS[0].load(Relaxed), AREAS[1].load(Relaxed), AREAS[2].load(Relaxed), AREAS[3].load(Relaxed));
    let (x, y, w, h) = if rw > 0 && rh > 0 { (rx, ry, rw, rh) } else { (0, 0, BOUND_W.load(Relaxed), BOUND_H.load(Relaxed)) };
    (x + (p.0 as i64 * (w - 1).max(0) as i64 / 65535) as i32, y + (p.1 as i64 * (h - 1).max(0) as i64 / 65535) as i32)
}

/// What touches do: the pointer placed and pressed, the wheel, keys.
fn touch_do(acts: Vec<crate::touch::Act>) {
    use crate::touch::Act;
    for a in acts {
        match a {
            Act::Point { x, y, buttons } => without_interrupts(|| {
                let (x, y) = keep(x, y);
                MOUSE_X.store(x, Relaxed);
                MOUSE_Y.store(y, Relaxed);
                push(Event::Mouse { x, y, buttons, wheel: 0 });
            }),
            Act::Wheel { x, y, notches } => without_interrupts(|| {
                let (x, y) = keep(x, y);
                push(Event::Mouse { x, y, buttons: 0, wheel: notches });
            }),
            Act::Key(sc) => without_interrupts(|| {
                push(Event::Key(sc));
                push(Event::Key(sc | 0x80));
            }),
            // Ctrl and = (zoom in) or - (out).
            Act::Zoom(inward) => without_interrupts(|| {
                let k = if inward { 0x0D } else { 0x0C };
                for sc in [0x1D, k, k | 0x80, 0x9D] {
                    push(Event::Key(sc));
                }
            }),
        }
    }
}

/// A touch screen's report (from USB or I2C).
pub fn inject_touch(n: u8, pts: [(u16, u16); 2]) {
    let ms = (crate::interrupts::TICKS.load(Relaxed) * 1000 / crate::interrupts::HZ) as u32;
    inject(Event::Touch { n, pts, ms });
}

/// Called every loop: a finger held still becomes a right click.
pub fn touch_tick() {
    let ms = (crate::interrupts::TICKS.load(Relaxed) * 1000 / crate::interrupts::HZ) as u32;
    let acts = TOUCH.lock().tick(ms);
    touch_do(acts);
}

/// Must be called with interrupts disabled (used right before `hlt`).
pub fn pending() -> bool {
    QUEUE.lock().len > 0
}

static MOUSE_X: AtomicI32 = AtomicI32::new(0);
static MOUSE_Y: AtomicI32 = AtomicI32::new(0);
static BOUND_W: AtomicI32 = AtomicI32::new(1);
static BOUND_H: AtomicI32 = AtomicI32::new(1);
/// The screens of an extended desktop, x, y, w, h each (w = 0: none): the pointer stays on
/// them, out of the corners of the rectangle around them.
static AREAS: [AtomicI32; 8] = [const { AtomicI32::new(0) }; 8];

static PKT: [AtomicU8; 4] = [AtomicU8::new(0), AtomicU8::new(0), AtomicU8::new(0), AtomicU8::new(0)];
static PKT_IDX: AtomicU8 = AtomicU8::new(0);
/// The controller's configuration as the firmware left it at start (0: not read yet). After
/// deep sleep the firmware may not set the controller up again (translation to scan code set
/// 1 off, the keyboard's clock stopped), so it's written back, as Linux does.
static START_CFG: AtomicU8 = AtomicU8::new(0);
/// 3 for a plain mouse, 4 once the scroll wheel (IntelliMouse mode) is enabled.
static PKT_LEN: AtomicU8 = AtomicU8::new(3);

/// A laptop's touchpad in its own mode (`pstouch.rs`): which kind (0: none, a plain mouse;
/// 1 ALPS; 2 Synaptics), the packet being gathered by the interrupt handler, and the decoder
/// the main loop turns the packets into pointer movement with.
static PAD_KIND: AtomicU8 = AtomicU8::new(0);
static PAD_BUF: [AtomicU8; 6] = [const { AtomicU8::new(0) }; 6];
static PAD_IDX: AtomicU8 = AtomicU8::new(0);
static PAD_LEN: AtomicU8 = AtomicU8::new(6);
static PAD: Mutex<Option<crate::pstouch::Decoder>> = Mutex::new(None);

fn pad_kind() -> Option<crate::pstouch::Kind> {
    match PAD_KIND.load(Relaxed) {
        1 => Some(crate::pstouch::Kind::Alps),
        2 => Some(crate::pstouch::Kind::Synaptics),
        _ => None,
    }
}

/// The touchpad in its own mode, for the log and Settings (None: a plain mouse, or none).
pub fn touchpad() -> Option<&'static str> {
    match pad_kind()? {
        crate::pstouch::Kind::Alps => Some("ALPS touchpad"),
        crate::pstouch::Kind::Synaptics => Some("Synaptics touchpad"),
    }
}

/// One screen, w x h: the pointer goes to its middle.
pub fn set_bounds(w: usize, h: usize) {
    without_interrupts(|| {
        BOUND_W.store(w as i32, Relaxed);
        BOUND_H.store(h as i32, Relaxed);
        for a in &AREAS {
            a.store(0, Relaxed);
        }
        MOUSE_X.store(w as i32 / 2, Relaxed);
        MOUSE_Y.store(h as i32 / 2, Relaxed);
    });
}

/// A desktop of w x h with screens (x, y, w, h each, at most two) in it. The pointer stays
/// where it is if it's on one, or else goes to the nearest point on one.
pub fn set_area(w: usize, h: usize, screens: &[(i32, i32, i32, i32)]) {
    without_interrupts(|| {
        BOUND_W.store(w.max(1) as i32, Relaxed);
        BOUND_H.store(h.max(1) as i32, Relaxed);
        for k in 0..2 {
            let r = screens.get(k).copied().unwrap_or((0, 0, 0, 0));
            for (i, v) in [r.0, r.1, r.2, r.3].into_iter().enumerate() {
                AREAS[k * 4 + i].store(v, Relaxed);
            }
        }
        let (x, y) = keep(MOUSE_X.load(Relaxed), MOUSE_Y.load(Relaxed));
        MOUSE_X.store(x, Relaxed);
        MOUSE_Y.store(y, Relaxed);
    });
}

/// Put the pointer at (x, y), or the nearest point on a screen.
pub fn warp(x: i32, y: i32) {
    without_interrupts(|| {
        let (x, y) = keep(x, y);
        MOUSE_X.store(x, Relaxed);
        MOUSE_Y.store(y, Relaxed);
    });
}

/// The nearest point to (x, y) inside the desktop and on a screen.
fn keep(x: i32, y: i32) -> (i32, i32) {
    let x = x.clamp(0, BOUND_W.load(Relaxed) - 1);
    let y = y.clamp(0, BOUND_H.load(Relaxed) - 1);
    let mut best: Option<(i64, i32, i32)> = None;
    for k in 0..2 {
        let a = |i: usize| AREAS[k * 4 + i].load(Relaxed);
        let (rx, ry, rw, rh) = (a(0), a(1), a(2), a(3));
        if rw <= 0 || rh <= 0 {
            continue;
        }
        let (cx, cy) = (x.clamp(rx, rx + rw - 1), y.clamp(ry, ry + rh - 1));
        let d = (cx - x) as i64 * (cx - x) as i64 + (cy - y) as i64 * (cy - y) as i64;
        if best.is_none_or(|b| d < b.0) {
            best = Some((d, cx, cy));
        }
    }
    best.map_or((x, y), |b| (b.1, b.2))
}

pub fn mouse_pos() -> (i32, i32) {
    (MOUSE_X.load(Relaxed), MOUSE_Y.load(Relaxed))
}

/// Settings > Mouse: the mouse's speed and a touchpad's (percent, 100 = normal), whether a
/// quicker move of the mouse goes further than a slow one, and how far a notch of the wheel
/// (or a touchpad's two-finger notch) scrolls (percent of one).
static SPEED: AtomicI32 = AtomicI32::new(100);
static PAD_SPEED: AtomicI32 = AtomicI32::new(100);
static ACCEL: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static SCROLL: AtomicI32 = AtomicI32::new(100);
static REM_X: AtomicI32 = AtomicI32::new(0);
static REM_Y: AtomicI32 = AtomicI32::new(0);
static REM_WHEEL: AtomicI32 = AtomicI32::new(0);

/// From Settings > Mouse (see the statics above).
pub fn set_pointer(mouse: i32, pad: i32, accel: bool, scroll: i32) {
    SPEED.store(mouse.clamp(10, 500), Relaxed);
    PAD_SPEED.store(pad.clamp(10, 500), Relaxed);
    ACCEL.store(accel, Relaxed);
    SCROLL.store(scroll.clamp(25, 1000), Relaxed);
}

/// Scale a movement by `pct` percent, keeping the leftover fraction for next time.
fn speed(d: i32, pct: i32, rem: &AtomicI32) -> i32 {
    let v = d * pct + rem.load(Relaxed);
    let out = v / 100;
    rem.store(v - out * 100, Relaxed);
    out
}

/// The mouse's percent for this report's move: the speed, and with acceleration on, a slow
/// move (fine work) taken at as little as 60% of it and a quick one (across the screen) at
/// up to 250%, a move of about five counts a report as it is.
fn mouse_pct(dx: i32, dy: i32) -> i32 {
    let s = SPEED.load(Relaxed);
    if !ACCEL.load(Relaxed) {
        return s;
    }
    let m = dx.abs() + dy.abs();
    s * (60 + m * 8).clamp(60, 250) / 100
}

/// A wheel's notches, scaled by the scrolling setting (the fraction kept for next time).
fn notches(w: i8) -> i8 {
    if w == 0 {
        return 0;
    }
    speed(w as i32, SCROLL.load(Relaxed), &REM_WHEEL).clamp(-127, 127) as i8
}

pub fn has_wheel() -> bool {
    PKT_LEN.load(Relaxed) == 4
}

unsafe fn wait_write() -> bool {
    for _ in 0..100_000 {
        if Port::<u8>::new(CMD).read() & 0b10 == 0 {
            return true;
        }
    }
    false
}

unsafe fn wait_read() -> bool {
    for _ in 0..100_000 {
        if Port::<u8>::new(CMD).read() & 0b01 != 0 {
            return true;
        }
    }
    false
}

unsafe fn controller_cmd(c: u8) {
    wait_write();
    Port::<u8>::new(CMD).write(c);
}

/// The keyboard's lights (bit 0 Scroll Lock, 1 Num Lock, 2 Caps Lock), with interrupts off
/// (the keyboard's acknowledgements are dropped, not taken for keys). Deep sleep shows how far
/// waking got with them, where nothing else can be seen.
pub fn set_leds(mask: u8) {
    crate::interrupts::without_interrupts(|| unsafe {
        for b in [0xED, mask & 7] {
            write_data(b);
            if wait_read() {
                Port::<u8>::new(DATA).read();
            }
        }
    });
}

unsafe fn write_data(d: u8) {
    wait_write();
    Port::<u8>::new(DATA).write(d);
}

unsafe fn read_data() -> Option<u8> {
    if wait_read() {
        Some(Port::<u8>::new(DATA).read())
    } else {
        None
    }
}

/// Send a byte to the mouse (not the keyboard) and wait for its ACK (0xFA).
unsafe fn mouse_write(b: u8) -> bool {
    controller_cmd(0xD4);
    write_data(b);
    read_data() == Some(0xFA)
}

/// Enable the PS/2 mouse and its IRQ. Returns false if the mouse didn't respond.
/// Call before interrupts are enabled, so the ACK bytes aren't eaten by the IRQ handlers.
pub fn init() -> bool {
    PKT_IDX.store(0, Relaxed);
    PAD_IDX.store(0, Relaxed);
    PAD_KIND.store(0, Relaxed);
    *PAD.lock() = None;
    unsafe {
        // Drain anything stale in the output buffer.
        for _ in 0..16 {
            if Port::<u8>::new(CMD).read() & 1 == 0 {
                break;
            }
            Port::<u8>::new(DATA).read();
        }

        controller_cmd(0xA8); // enable the auxiliary (mouse) port
        controller_cmd(0x20); // read controller config byte
        let now = read_data().unwrap_or(0x47);
        let mut cfg = match START_CFG.load(Relaxed) {
            0 => {
                START_CFG.store(now | 1, Relaxed);
                now
            }
            saved => saved,
        };
        cfg |= 0b11; // enable IRQ1 (keyboard) and IRQ12 (mouse)
        cfg |= 1 << 6; // translate the keyboard's scan codes to set 1 (what Theos reads)
        cfg &= !(1 << 5 | 1 << 4); // make sure the mouse's and the keyboard's clocks run
        controller_cmd(0xAE); // the keyboard port on
        controller_cmd(0x60); // write controller config byte
        write_data(cfg);
        // The keyboard scanning (after deep sleep it may wait to be told), with its ACK dropped.
        write_data(0xF4);
        let _ = read_data();

        let mut ok = mouse_write(0xF6); // defaults

        // A laptop's touchpad that can be switched to its own mode (two-finger scrolling,
        // taps) is; anything else is a mouse.
        let pad = if ok { find_touchpad() } else { None };
        if let Some(kind) = pad {
            let mut d = crate::pstouch::Decoder::new(kind);
            d.rushmore = RUSHMORE.load(Relaxed);
            *PAD.lock() = Some(d);
            PAD_KIND.store(kind as u8 + 1, Relaxed);
            PKT_LEN.store(3, Relaxed);
        } else {
            // Back to the defaults after the touchpad questions.
            ok &= mouse_write(0xF6);
            // Unlock the scroll wheel: the magic sample-rate sequence 200, 100, 80,
            // after which a wheel mouse reports device ID 3 and sends 4-byte packets.
            for rate in [200u8, 100, 80] {
                ok &= mouse_write(0xF3) && mouse_write(rate);
            }
            if mouse_write(0xF2) && read_data() == Some(3) {
                PKT_LEN.store(4, Relaxed);
            }

            // 8 counts per millimetre and 1:1 scaling, as Linux sets (the firmware may have
            // left other values at start, and after deep sleep the mouse is back at its defaults).
            ok &= mouse_write(0xE8) && mouse_write(3);
            ok &= mouse_write(0xE6);
        }
        ok &= mouse_write(0xF4); // start streaming packets

        // Drop any late replies so the first IRQ starts on a packet boundary.
        for _ in 0..16 {
            if !wait_read() {
                break;
            }
            Port::<u8>::new(DATA).read();
        }
        ok
    }
}

/// The keyboard sent 0xE0: the next byte is one of the "extended" keys.
static EXTENDED: AtomicU8 = AtomicU8::new(0);

pub fn on_key_byte(scancode: u8) {
    if scancode == 0xFA {
        return; // stray ACK, not a key
    }
    if scancode == 0xE0 {
        EXTENDED.store(1, Relaxed);
        push(Event::Key(scancode));
        return;
    }
    if EXTENDED.swap(0, Relaxed) == 1 {
        // Laptop and multimedia keyboards' extra keys share their second byte with letters
        // (E0 30 is Volume Up, 30 alone is B): turn them into what they mean, or drop them.
        use crate::hid::Media;
        let media = match scancode {
            0x30 => Some(Media::VolumeUp),
            0x2E => Some(Media::VolumeDown),
            0x20 => Some(Media::Mute),
            0x22 => Some(Media::PlayPause),
            0x24 => Some(Media::Stop),
            0x19 => Some(Media::Next),
            0x10 => Some(Media::Previous),
            0x5F => Some(Media::Sleep),
            _ => None,
        };
        if let Some(m) = media {
            push(Event::Media(m));
            return;
        }
        // Print Screen (E0 37; with Alt the keyboard sends 54 alone): Theos's code for it is 54.
        if scancode & 0x7F == 0x37 {
            push(Event::Key(0x54 | (scancode & 0x80)));
            return;
        }
        // Arrows, Home/End and the like (also in the keypad's places), right Ctrl and Alt,
        // keypad Enter and /, the Windows and Menu keys mean the same as without the prefix.
        let same = matches!(scancode & 0x7F, 0x1C | 0x1D | 0x35 | 0x38 | 0x47..=0x53 | 0x5B..=0x5D);
        if !same {
            return; // other extra keys (web, mail, calculator, sleep...): nothing here
        }
    }
    push(Event::Key(scancode));
}

/// Called from the IRQ12 handler with one byte; every 3 bytes make a packet.
pub fn on_mouse_byte(b: u8) {
    if let Some(kind) = pad_kind() {
        return on_pad_byte(kind, b);
    }
    let i = PKT_IDX.load(Relaxed) as usize;
    // Bit 3 is always set in byte 0. Both overflow bits set is really a late
    // ACK (0xFA) or similar reply, not a packet start; skip it to stay in sync.
    if i == 0 && (b & 0x08 == 0 || b & 0xC0 == 0xC0) {
        return;
    }
    PKT[i].store(b, Relaxed);
    if i + 1 < PKT_LEN.load(Relaxed) as usize {
        PKT_IDX.store(i as u8 + 1, Relaxed);
        return;
    }
    PKT_IDX.store(0, Relaxed);

    let flags = PKT[0].load(Relaxed);
    if flags & 0xC0 != 0 {
        return; // overflow, discard
    }
    let mut dx = PKT[1].load(Relaxed) as i32;
    let mut dy = PKT[2].load(Relaxed) as i32;
    if flags & 0x10 != 0 {
        dx -= 256;
    }
    if flags & 0x20 != 0 {
        dy -= 256;
    }

    // PS/2 reports "up" as positive Y; screen Y grows downward.
    let pct = mouse_pct(dx, dy);
    let (x, y) = keep(MOUSE_X.load(Relaxed) + speed(dx, pct, &REM_X), MOUSE_Y.load(Relaxed) - speed(dy, pct, &REM_Y));
    MOUSE_X.store(x, Relaxed);
    MOUSE_Y.store(y, Relaxed);
    // Wheel is the low 4 bits of byte 3, as a signed nibble.
    let wheel = if PKT_LEN.load(Relaxed) == 4 { ((PKT[3].load(Relaxed) << 4) as i8) >> 4 } else { 0 };
    push(Event::Mouse { x, y, buttons: flags & 0b111, wheel: notches(wheel) });
}

/// A touchpad's byte (in the interrupt handler): whole packets go into the queue as they are.
fn on_pad_byte(kind: crate::pstouch::Kind, b: u8) {
    use crate::pstouch::Decoder;
    let i = PAD_IDX.load(Relaxed) as usize;
    let begin = |b: u8| {
        if let Some(n) = Decoder::starts(kind, b) {
            PAD_LEN.store(n as u8, Relaxed);
            PAD_BUF[0].store(b, Relaxed);
            PAD_IDX.store(1, Relaxed);
        }
    };
    if i == 0 {
        return begin(b);
    }
    if !Decoder::fits(kind, PAD_BUF[0].load(Relaxed), i, b) {
        // Out of step (a byte lost): this one may begin the next packet.
        PAD_IDX.store(0, Relaxed);
        return begin(b);
    }
    PAD_BUF[i].store(b, Relaxed);
    let len = PAD_LEN.load(Relaxed) as usize;
    if i + 1 < len {
        PAD_IDX.store(i as u8 + 1, Relaxed);
        return;
    }
    PAD_IDX.store(0, Relaxed);
    let mut bytes = [0u8; 6];
    for (k, v) in bytes.iter_mut().enumerate().take(len) {
        *v = PAD_BUF[k].load(Relaxed);
    }
    let ms = (crate::interrupts::TICKS.load(Relaxed) * 1000 / crate::interrupts::HZ) as u32;
    push(Event::Pad { bytes, len: len as u8, ms });
}

/// Send a command to the mouse and read the three bytes it answers with (after the ACK).
unsafe fn mouse_query(cmd: u8) -> Option<[u8; 3]> {
    if !mouse_write(cmd) {
        return None;
    }
    let mut r = [0u8; 3];
    for b in &mut r {
        *b = read_data()?;
    }
    Some(r)
}

/// Which touchpad is on the mouse port, switched to its own mode (with interrupts off, from
/// `init`). Each one's answers go in the log, whatever they are, so a touchpad Theos doesn't
/// know yet can be added from a log.
unsafe fn find_touchpad() -> Option<crate::pstouch::Kind> {
    use crate::pstouch::Kind;
    // Synaptics: "identify" answers 0x47 in the middle.
    let id = synaptics_query(0);
    if let Some(id) = id.filter(|id| id[1] == 0x47) {
        let caps = synaptics_query(2).unwrap_or([0; 3]);
        kprintln!(
            "touchpad: Synaptics, version {}.{}, model {:02x}, capabilities {:02x} {:02x} {:02x}",
            id[2] & 0x0f,
            id[0],
            id[2] >> 4,
            caps[0],
            caps[1],
            caps[2]
        );
        // Absolute mode, 80 packets a second, and W (how many fingers) when it can say so.
        let extended = caps[0] & 0x80 != 0;
        if extended && synaptics_special(0xC1) && mouse_write(0xF3) && mouse_write(0x14) {
            kprintln!("touchpad: Synaptics in its own mode (two fingers scroll{})", if caps[2] & 2 != 0 { "" } else { ": if it can count them" });
            return Some(Kind::Synaptics);
        }
        kprintln!("touchpad: Synaptics couldn't be switched to its own mode; it works as a mouse");
        return None;
    }
    // ALPS: the "E6 report" says whether it's one, the "E7" and "EC" reports which kind.
    let e6 = alps_report(true, 0xE6);
    let e7 = alps_report(true, 0xE7);
    let ec = alps_report(false, 0xEC);
    mouse_write(0xEA); // out of "command mode", which the EC report enters
    let b = |r: Option<[u8; 3]>| r.unwrap_or([0xff; 3]);
    let (e6, e7, ec) = (b(e6), b(e7), b(ec));
    kprintln!(
        "touchpad: id {:02x} {:02x} {:02x}, E6 {:02x} {:02x} {:02x}, E7 {:02x} {:02x} {:02x}, EC {:02x} {:02x} {:02x}",
        id.map_or(0xff, |i| i[0]), id.map_or(0xff, |i| i[1]), id.map_or(0xff, |i| i[2]),
        e6[0], e6[1], e6[2], e7[0], e7[1], e7[2], ec[0], ec[1], ec[2]
    );
    let alps = e6[0] & 0xf8 == 0 && e6[1] == 0 && (e6[2] == 10 || e6[2] == 100);
    // (A plain mouse answers the E6 report the same; the E7 report tells them apart.)
    let pinnacle = e7 == [0x73, 0x02, 0x64] && ec[0] == 0x88 && ec[1] == 0x07 && (0x90..=0x9d).contains(&ec[2]);
    // Rushmore (Dell Latitude E6230/E6430/E6530: EC 88 08): the same protocol, other registers.
    let rushmore = ec[0] == 0x88 && ec[1] == 0x08;
    if !alps || !(pinnacle || rushmore) {
        if alps && e7[0] == 0x73 {
            kprintln!("touchpad: an ALPS touchpad of a kind Theos doesn't know yet; it works as a mouse");
        }
        return None;
    }
    RUSHMORE.store(rushmore, Relaxed);
    match if rushmore { alps_rushmore_start() } else { alps_v3_start() } {
        Some(stick) => {
            kprintln!("touchpad: ALPS (version 3, {}) in its own mode, two fingers scroll{}", if rushmore { "Rushmore" } else { "Pinnacle" }, if stick { "; the pointing stick works too" } else { "" });
            Some(Kind::Alps)
        }
        None => {
            mouse_write(0xEA);
            kprintln!("touchpad: ALPS couldn't be switched to its own mode; it works as a mouse");
            None
        }
    }
}

/// Synaptics' way of giving a number with a command: 1:1 scaling, then its four 2-bit pieces
/// as "set resolution" commands.
unsafe fn synaptics_special(arg: u8) -> bool {
    mouse_write(0xE6) && (0..4).rev().all(|i| mouse_write(0xE8) && mouse_write((arg >> (2 * i)) & 3))
}

unsafe fn synaptics_query(arg: u8) -> Option<[u8; 3]> {
    if !synaptics_special(arg) {
        return None;
    }
    mouse_query(0xE9)
}

/// An ALPS "report": (set resolution 0,) a command three times, then status.
unsafe fn alps_report(set_res: bool, cmd: u8) -> Option<[u8; 3]> {
    if set_res && !(mouse_write(0xE8) && mouse_write(0)) {
        return None;
    }
    for _ in 0..3 {
        if !mouse_write(cmd) {
            return None;
        }
    }
    mouse_query(0xE9)
}

/// ALPS v3's "command mode": numbers are sent a nibble at a time, each as a mouse command.
const ALPS_NIBBLES: [(u8, Option<u8>); 16] = [
    (0xF0, None),
    (0xF6, None),
    (0xE7, None),
    (0xF3, Some(0x0A)),
    (0xF3, Some(0x14)),
    (0xF3, Some(0x28)),
    (0xF3, Some(0x3C)),
    (0xF3, Some(0x50)),
    (0xF3, Some(0x64)),
    (0xF3, Some(0xC8)),
    (0xF2, None),
    (0xE8, Some(0)),
    (0xE8, Some(1)),
    (0xE8, Some(2)),
    (0xE8, Some(3)),
    (0xE6, None),
];

unsafe fn alps_nibble(n: u8) -> bool {
    let (cmd, arg) = ALPS_NIBBLES[n as usize & 15];
    if !mouse_write(cmd) {
        return false;
    }
    match (cmd, arg) {
        (_, Some(a)) => mouse_write(a),
        (0xF2, _) => read_data().is_some(),
        _ => true,
    }
}

unsafe fn alps_enter() -> bool {
    alps_report(false, 0xEC).is_some_and(|r| r[0] == 0x88 && (r[1] == 0x07 || r[1] == 0x08))
}

/// Read a register (in command mode); a write straight after goes to the same register.
unsafe fn alps_read(addr: u16) -> Option<u8> {
    if !(mouse_write(0xEC) && (0..4).rev().all(|i| alps_nibble((addr >> (4 * i)) as u8 & 15))) {
        return None;
    }
    let r = mouse_query(0xE9)?;
    ((r[0] as u16) << 8 | r[1] as u16 == addr).then_some(r[2])
}

/// Write the register just read.
unsafe fn alps_write(v: u8) -> bool {
    alps_nibble(v >> 4) && alps_nibble(v & 15)
}

/// Set a register's bits (in command mode).
unsafe fn alps_set(addr: u16, bits: u8) -> bool {
    alps_read(addr).is_some_and(|v| alps_write(v | bits))
}

/// Passing commands through to the pointing stick, on or off (its register at `base` + 8).
unsafe fn alps_passthrough(base: u16, on: bool) -> bool {
    let ok = alps_enter() && alps_read(base + 8).is_some_and(|v| alps_write(if on { v | 1 } else { v & !1 }));
    mouse_write(0xEA) && ok
}

/// The pointing stick given its packet format (alps_setup_trackstick_v3, registers from
/// `base`): passthrough on, its E7 report, then a sequence without which the touchpad doesn't
/// work at all (Linux's words) and the stick sends plain mouse packets.
unsafe fn alps_stick_setup(base: u16) {
    if !alps_passthrough(base, true) {
        kprintln!("touchpad: the ALPS pointing stick didn't answer");
        return;
    }
    let fine = alps_report(false, 0xE7).is_some()
        && (0..3).all(|_| mouse_write(0xE6))
        && alps_nibble(9)
        && alps_nibble(4)
        && alps_enter()
        && alps_read(base + 8).is_some()
        && alps_write(0x82);
    mouse_write(0xEA);
    if !alps_passthrough(base, false) || !fine {
        kprintln!("touchpad: the ALPS pointing stick didn't take its settings");
    }
}

/// Which ALPS kind was started (its finger-count packets are marked differently).
static RUSHMORE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// An ALPS Rushmore touchpad to absolute mode (Linux's alps_hw_init_rushmore_v3, registers
/// from 0xC2C0), its pointing stick first. Some(whether there's a stick).
unsafe fn alps_rushmore_start() -> Option<bool> {
    const BASE: u16 = 0xC2C0;
    let stick = alps_enter() && alps_read(BASE + 8).is_some_and(|v| v & 0x80 != 0);
    if !mouse_write(0xEA) {
        return None;
    }
    if stick {
        alps_stick_setup(BASE);
    }
    // (Each step is counted, so a log from a touchpad that refuses says where.)
    let mut step = 0;
    let mut did = |ok: bool| {
        step += ok as u32;
        ok
    };
    let fine = did(alps_enter())
        && did(alps_read(0xC2D9).is_some())
        && did(alps_read(0xC2CB).is_some() && alps_write(0x00))
        && did(alps_read(0xC2C6).is_some_and(|v| alps_write(v & 0xFD)))
        && did(alps_read(0xC2C9).is_some() && alps_write(0x64))
        && did(alps_set(0xC2C4, 0x02)); // absolute mode
    mouse_write(0xEA);
    if !fine {
        kprintln!("touchpad: ALPS Rushmore stopped answering at step {} of 6", step + 1);
    }
    fine.then_some(stick)
}

/// Switch an ALPS v3 Pinnacle touchpad to absolute mode with finger counts, as Linux does
/// (alps_hw_init_v3), and its pointing stick, if there is one, to the packets that go with it.
/// Some(whether there's a stick), or None if the touchpad didn't answer as it should.
unsafe fn alps_v3_start() -> Option<bool> {
    let stick = alps_enter() && alps_read(0x0008).is_some_and(|v| v & 0x80 != 0);
    if !mouse_write(0xEA) {
        return None;
    }
    if stick {
        alps_stick_setup(0x0000);
    }
    let fine = alps_enter()
        && alps_set(0x0004, 0x06) // absolute mode
        && alps_set(0x0006, 0x01)
        && alps_set(0x0007, 0x01)
        && alps_read(0x0144).is_some()
        && alps_write(0x04)
        && alps_read(0x0159).is_some()
        && alps_write(0x03)
        && alps_read(0x0163).is_some()
        && alps_write(0x03)
        && alps_read(0x0162).is_some()
        && alps_write(0x04);
    mouse_write(0xEA);
    // 100 packets a second.
    (fine && mouse_write(0xF3) && mouse_write(0x64)).then_some(stick)
}

/// Boot option "testtouchpad" (QEMU has no PS/2 touchpad): a pretend ALPS touchpad's packets
/// go through the same queue and decoder as a real one's. One finger moves the pointer 300
/// pixels or so right, a tap clicks, then two fingers scroll down five notches and the pointing stick nudges it right. QEMU's mouse
/// stays a mouse: only the queued packets are decoded.
pub fn test_touchpad() {
    use crate::pstouch::{alps_count, alps_position, alps_stick, Decoder, Kind};
    let mut pad = PAD.lock();
    if pad.is_none() {
        *pad = Some(Decoder::new(Kind::Alps));
    }
    drop(pad);
    let mut ms = (crate::interrupts::TICKS.load(Relaxed) * 1000 / crate::interrupts::HZ) as u32;
    let mut q: Vec<[u8; 6]> = Vec::new();
    for k in 0..8 {
        q.push(alps_position(600 + k * 70, 700, 40, 0, false));
    }
    q.push(alps_position(0, 0, 0, 0, false));
    for k in 0..6 {
        q.push(alps_position(1000, 900 - k * 140, 50, 0, true));
        q.push(alps_count(2));
    }
    q.push(alps_position(0, 0, 0, 0, false));
    // The pointing stick: a little further right.
    q.push(alps_stick(64, 0, 0));
    q.push(alps_stick(64, 0, 0));
    let n = q.len();
    without_interrupts(|| {
        for p in q {
            // (Each finger-count packet comes with its position packet, at the same time.)
            if p[0] & 0x40 == 0 {
                ms += 12;
            }
            push(Event::Pad { bytes: p, len: 6, ms });
        }
    });
    kprintln!("testtouchpad: {} pretend ALPS packets queued (move right, two fingers scroll down, the stick)", n);
}

/// A pretend touch at desktop pixels (boot option "testtouch"): queued like a touch screen's
/// report, `ms` its time.
pub fn queue_touch(n: u8, pts: [(i32, i32); 2], ms: u32) {
    let (w, h) = (AREAS[2].load(Relaxed), AREAS[3].load(Relaxed));
    let (ax, ay, aw, ah) = if w > 0 && h > 0 { (AREAS[0].load(Relaxed), AREAS[1].load(Relaxed), w, h) } else { (0, 0, BOUND_W.load(Relaxed), BOUND_H.load(Relaxed)) };
    let norm = |p: (i32, i32)| -> (u16, u16) { (((p.0 - ax).clamp(0, aw - 1) as i64 * 65535 / (aw - 1).max(1) as i64) as u16, ((p.1 - ay).clamp(0, ah - 1) as i64 * 65535 / (ah - 1).max(1) as i64) as u16) };
    inject(Event::Touch { n, pts: [norm(pts[0]), norm(pts[1])], ms });
}
