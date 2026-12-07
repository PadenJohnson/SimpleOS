//! Laptops' PS/2 touchpads in their own (absolute) mode, where the pad says where each finger
//! is and how many there are: two fingers scroll, a tap clicks, as on USB and I2C touchpads.
//! In plain mouse mode, which every touchpad starts in, none of that is possible.
//!
//! Two kinds are understood:
//! - ALPS, protocol version 3 ("Pinnacle"): Dell Latitude E6x30 and E5x30 laptops and
//!   alike, with a pointing stick in the keyboard (DualPoint), whose movement comes in the
//!   same stream of packets.
//! - Synaptics, in absolute mode with W (finger count) reports: most other laptops of the
//!   2000s and early 2010s.
//!
//! `ps2.rs` finds out which kind is there and switches it on; the interrupt handler only
//! gathers the packets' bytes. This file turns whole packets into pointer movement, clicks
//! and scrolling, in the main loop. It uses nothing from the kernel but `alloc` and `hid.rs`
//! (whose gesture code all touchpads share), so `tools/hidtest` checks it on the host.

use crate::hid::{Gestures, Out};
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// ALPS v3 Pinnacle: 6-byte packets, plus 3-byte plain mouse packets from an external
    /// mouse or the stick passed through.
    Alps,
    /// Synaptics absolute mode with W reports: 6-byte packets.
    Synaptics,
}

/// The pad's width in its own units, for the gestures' distances.
fn width(kind: Kind) -> i32 {
    match kind {
        Kind::Alps => 2000,
        Kind::Synaptics => 4000,
    }
}

pub struct Decoder {
    pub kind: Kind,
    /// ALPS Rushmore (Dell Latitude E6230/E6430/E6530): finger-count packets are marked in
    /// byte 5 (bit 6), which also holds the count.
    pub rushmore: bool,
    /// The pointing stick's own packets carry its buttons (seen once).
    stick_buttons: bool,
    gestures: Gestures,
    /// When the last packet came (milliseconds).
    last_ms: Option<u32>,
    /// ALPS: a position packet that said a finger-count packet follows.
    waiting: Option<(i32, i32, i32)>,
    /// The physical buttons under the pad and the stick's (bit 0 left, 1 right, 2 middle).
    buttons: u8,
    /// The buttons last sent.
    sent: u8,
}

impl Decoder {
    pub fn new(kind: Kind) -> Decoder {
        Decoder { kind, rushmore: false, stick_buttons: false, gestures: Gestures::default(), last_ms: None, waiting: None, buttons: 0, sent: 0 }
    }

    /// Whether byte `b` can begin a packet of this kind, and how long the packet will be. Called by the interrupt handler on each first byte.
    pub fn starts(kind: Kind, b: u8) -> Option<usize> {
        match kind {
            Kind::Alps if b & 0x8f == 0x8f => Some(6),
            // A plain 3-byte mouse packet (bit 3 set, bit 7 clear: ALPS packets have bit 7 set).
            Kind::Alps if b & 0xc8 == 0x08 => Some(3),
            Kind::Synaptics if b & 0xc8 == 0x80 => Some(6),
            _ => None,
        }
    }

    /// Whether byte `i` (1..) of a packet that began with `first` fits; if not, the stream
    /// is out of step and the packet is dropped.
    pub fn fits(kind: Kind, first: u8, i: usize, b: u8) -> bool {
        match kind {
            Kind::Alps if first & 0x8f == 0x8f => b & 0x80 == 0,
            Kind::Alps => true,
            Kind::Synaptics => i != 3 || b & 0xc8 == 0xc0,
        }
    }

    /// One whole packet, which came at `ms` milliseconds: the pointer movement, buttons and
    /// scrolling it makes (`Out::Move` only).
    pub fn packet(&mut self, p: &[u8], ms: u32) -> Vec<Out> {
        let mut out = Vec::new();
        let dt = self.last_ms.map_or(10, |l| ms.wrapping_sub(l).min(1000));
        if p.len() == 3 {
            // A plain mouse packet: a mouse on the laptop's own PS/2 socket, or the stick.
            let (dx, dy) = plain(p);
            self.buttons = p[0] & 7;
            self.relative(dx, dy, &mut out);
            return out;
        }
        if p.len() < 6 {
            return out;
        }
        match self.kind {
            Kind::Alps => self.alps(p, ms, dt, &mut out),
            Kind::Synaptics => self.synaptics(p, ms, dt, &mut out),
        }
        out
    }

    fn alps(&mut self, p: &[u8], ms: u32, dt: u32, out: &mut Vec<Out>) {
        // The stick: its packets always end in 0x3f.
        if p[5] == 0x3f {
            if p[1] == 0x7f && p[2] == 0x7f && p[4] == 0x7f {
                return; // "the stick is being touched", no movement
            }
            let x = ((p[0] & 0x20) << 2 | (p[1] & 0x7f)) as i8 as i32;
            let y = ((p[0] & 0x10) << 3 | (p[2] & 0x7f)) as i8 as i32;
            // Most models say the stick's buttons in the touchpad's packets and none here;
            // a few say them here. Once one has, these packets are believed (as Linux
            // does); until then they'd let go of a button held while the stick moves.
            if p[3] & 7 != 0 {
                self.stick_buttons = true;
            }
            if self.stick_buttons {
                self.buttons = p[3] & 7;
            }
            // Its numbers are big for small pushes: an eighth, as Linux does.
            self.relative(x / 8, -y / 8, out);
            return;
        }
        let counts = if self.rushmore { p[5] & 0x40 != 0 } else { p[0] & 0x40 != 0 };
        if counts {
            // A finger-count packet, after a position packet that said one would follow.
            if let Some(pos) = self.waiting.take() {
                let fingers = if self.rushmore { (p[5] & 3).max((p[5] >> 2) & 3) as usize + 1 } else { (p[5] & 3) as usize + 1 };
                self.fingers(pos, fingers, ms, dt, out);
            }
            return;
        }
        let x = ((p[1] & 0x7f) as i32) << 4 | ((p[4] & 0x30) >> 2) as i32 | ((p[0] & 0x30) >> 4) as i32;
        let y = ((p[2] & 0x7f) as i32) << 4 | (p[4] & 0x0f) as i32;
        let z = (p[5] & 0x7f) as i32;
        self.buttons = p[3] & 7 | (p[3] >> 4) & 7;
        if p[4] & 0x40 != 0 {
            // More than one finger: how many comes in the next packet.
            self.waiting = Some((x, y, z));
            return;
        }
        self.waiting = None;
        if x != 0 && y != 0 && z == 0 {
            return; // a stray packet in the middle of a touch (lifting sends x = y = z = 0)
        }
        self.fingers((x, y, z), (z > 0) as usize, ms, dt, out);
    }

    fn synaptics(&mut self, p: &[u8], ms: u32, dt: u32, out: &mut Vec<Out>) {
        let w = (p[0] & 0x30) >> 2 | (p[0] & 0x04) >> 1 | (p[3] & 0x04) >> 2;
        if w == 3 {
            // A packet from a stick (or mouse) passed through the pad: a plain mouse packet in
            // bytes 1, 4 and 5.
            let q = [p[1], p[4], p[5]];
            let (dx, dy) = plain(&q);
            self.buttons = q[0] & 7;
            self.relative(dx, dy, out);
            return;
        }
        let x = ((p[3] & 0x10) as i32) << 8 | ((p[1] & 0x0f) as i32) << 8 | p[4] as i32;
        let y = ((p[3] & 0x20) as i32) << 7 | ((p[1] & 0xf0) as i32) << 4 | p[5] as i32;
        let z = p[2] as i32;
        self.buttons = p[0] & 3;
        let fingers = if z < 30 {
            0
        } else {
            match w {
                0 => 2,
                1 => 3,
                _ => 1,
            }
        };
        // Synaptics' y grows upward.
        self.fingers((x, -y, z), fingers, ms, dt, out);
    }

    /// `n` fingers on the pad at about `pos`; the gestures work on how the fingers move, so
    /// they're all given the one position the pad reports.
    fn fingers(&mut self, pos: (i32, i32, i32), n: usize, ms: u32, dt: u32, out: &mut Vec<Out>) {
        self.last_ms = Some(ms);
        let list = (0..n as i32).map(|id| (id, pos.0, pos.1)).collect();
        let mut moves = Vec::new();
        self.gestures.feed(list, 0, dt, width(self.kind), &mut moves);
        let mut any = false;
        for m in moves {
            if let Out::Pad { dx, dy, buttons, wheel } | Out::Move { dx, dy, buttons, wheel } = m {
                out.push(Out::Pad { dx, dy, buttons: buttons | self.buttons, wheel });
                self.sent = buttons | self.buttons;
                any = true;
            }
        }
        if !any && self.sent != self.buttons {
            out.push(Out::Pad { dx: 0, dy: 0, buttons: self.buttons, wheel: 0 });
            self.sent = self.buttons;
        }
    }

    fn relative(&mut self, dx: i32, dy: i32, out: &mut Vec<Out>) {
        if dx != 0 || dy != 0 || self.sent != self.buttons {
            out.push(Out::Move { dx, dy, buttons: self.buttons, wheel: 0 });
            self.sent = self.buttons;
        }
    }
}

/// A plain PS/2 mouse packet's movement, y down.
fn plain(p: &[u8]) -> (i32, i32) {
    let mut dx = p[1] as i32;
    let mut dy = p[2] as i32;
    if p[0] & 0x10 != 0 {
        dx -= 256;
    }
    if p[0] & 0x20 != 0 {
        dy -= 256;
    }
    if p[0] & 0xc0 != 0 {
        return (0, 0); // overflow
    }
    (dx, -dy)
}

/// ALPS packets for tests (`tools/hidtest`, and the boot option "testtouchpad"): a position
/// packet, x 0..2047, y 0..1023 (down), z pressure, with `more` saying a finger-count packet
/// follows; and that packet.
pub fn alps_position(x: i32, y: i32, z: i32, buttons: u8, more: bool) -> [u8; 6] {
    [
        0x8f | ((x & 3) << 4) as u8,
        ((x >> 4) & 0x7f) as u8,
        ((y >> 4) & 0x7f) as u8,
        buttons & 7,
        (((x >> 2) & 3) << 4) as u8 | (y & 0x0f) as u8 | if more { 0x40 } else { 0 },
        (z & 0x7f) as u8,
    ]
}

pub fn alps_count(fingers: u8) -> [u8; 6] {
    [0xcf, 0, 0, 0, 0, (fingers.clamp(1, 4) - 1) & 3]
}

/// An ALPS stick packet: dx, dy (up) -128..127 before the eighth.
pub fn alps_stick(dx: i32, dy: i32, buttons: u8) -> [u8; 6] {
    let (x, y) = (dx as i8 as u8, dy as i8 as u8);
    [0xcf | (x & 0x80) >> 2 | (y & 0x80) >> 3, x & 0x7f, y & 0x7f, buttons & 7, 0x10, 0x3f]
}
