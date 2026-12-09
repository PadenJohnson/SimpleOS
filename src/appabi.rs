//! What Solon and an app that runs separately agree on: the calls the app makes, what it's
//! told, and how it says what to draw. This one file is part of both sides (the kernel's
//! `user.rs` and the apps' `apps/sdk`), so they can't drift apart.
//!
//! A call: its number in the first register and up to three values after it; the answer
//! comes back in the first two.
//!
//! | | number | values | answers |
//! |---|---|---|---|
//! | PCs (`int 0x80`) | rax | rdi, rsi, rdx | rax, rdx |
//! | 64-bit ARM (`svc 0`) | x8 | x0, x1, x2 | x0, x1 |

#![allow(dead_code)]

pub mod call {
    /// (code): the app is done. Doesn't come back.
    pub const EXIT: u64 = 0;
    /// (text, bytes): a line for Solon's log.
    pub const LOG: u64 = 1;
    /// (bytes) -> where the new memory starts, 0 if the app has had its share.
    pub const GROW: u64 = 2;
    /// (where to put an `Event`): waits until there is one.
    pub const EVENT: u64 = 3;
    /// (list, words) -> what the list's last step answered: drawing steps (`op`) done on the
    /// app's picture, which nobody sees until `PRESENT`.
    pub const DRAW: u64 = 4;
    /// The picture drawn so far goes into the app's window. What the next picture starts
    /// with is unsaid: draw all of it again.
    pub const PRESENT: u64 = 5;
    /// (text, bytes, how) -> width in pixels. `how`: a face and a size as in `op::TEXT_FACE`,
    /// or `STYLE` | a size and bold as in `op::TEXT`.
    pub const MEASURE: u64 = 6;
    /// (scancode, the keyboard's state) -> the key it makes (`key`), the state after: what
    /// a key types goes by the keyboard layout chosen in Settings, which Solon knows.
    pub const KEY: u64 = 7;
    /// (text, bytes): onto the clipboard.
    pub const COPY: u64 = 8;
    /// (buffer, room) -> the clipboard's length in bytes; as much of it as fits is copied
    /// (whole characters).
    pub const PASTE: u64 = 9;
    /// -> hundredths of a second since Solon started.
    pub const TICKS: u64 = 10;
    /// (scancode): a key the app has no use for; the desktop does what it does with it
    /// (Esc closes the window).
    pub const PASS: u64 = 11;

    /// In `MEASURE`'s `how`: the desktop's own text (a size and bold), not a face.
    pub const STYLE: u64 = 1 << 31;
}

/// Drawing steps, as 32-bit words: the step, then its values. Positions are in the app's
/// picture, (0, 0) its top left; colours 0x00RRGGBB. Text: its length in bytes, then the
/// bytes (UTF-8) filled up to whole words.
pub mod op {
    /// x, y, w, h, colour.
    pub const FILL: u32 = 1;
    /// x, y, w, h, corner radius, colour.
    pub const ROUND: u32 = 2;
    /// x, y, w, h, corner radius, blur, alpha: a soft shadow round that shape.
    pub const SHADOW: u32 = 3;
    /// x, y, colour, alpha: one pixel.
    pub const BLEND: u32 = 4;
    /// x, y (top left), size (0 small, 1 medium, 2 large) | bold << 8, colour, text.
    /// Answers the width drawn.
    pub const TEXT: u32 = 5;
    /// x (in 64ths of a pixel), baseline, face | pixel size << 8, colour, text. Answers how
    /// far the text went (64ths).
    pub const TEXT_FACE: u32 = 6;
}

/// What an app is told.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Event {
    pub kind: u32,
    pub a: i32,
    pub b: i32,
}

pub mod event {
    /// The window's inside is `a` by `b` pixels (first thing, and whenever it changes):
    /// draw the picture at that size.
    pub const SIZE: u32 = 1;
    /// The button went down at (`a`, `b`).
    pub const PRESS: u32 = 2;
    /// The button came up.
    pub const RELEASE: u32 = 3;
    /// A key: scancode `a` (set 1, as keyboards send them; `call::KEY` says what it types).
    pub const KEY: u32 = 4;
    /// For trying the layer itself (boot option "failtest"): go wrong on purpose, the way
    /// `a` says. 0: a panic; 1: read where nothing is; 2: a loop that never ends; 3: write
    /// into Solon's own memory; 4: ask for memory without end; 5: an instruction only
    /// Solon may use; 6: run out of stack; 7: a call with values that make no sense.
    pub const TEST: u32 = 99;
}

/// A key as `call::KEY` answers it: `kind << 32 | value` (a character, or F's number).
pub mod key {
    pub const NONE: u64 = 0;
    pub const CHAR: u64 = 1;
    pub const ENTER: u64 = 2;
    pub const BACKSPACE: u64 = 3;
    pub const DELETE: u64 = 4;
    pub const TAB: u64 = 5;
    pub const ESC: u64 = 6;
    pub const LEFT: u64 = 7;
    pub const RIGHT: u64 = 8;
    pub const UP: u64 = 9;
    pub const DOWN: u64 = 10;
    pub const HOME: u64 = 11;
    pub const END: u64 = 12;
    pub const PAGE_UP: u64 = 13;
    pub const PAGE_DOWN: u64 = 14;
    pub const CTRL: u64 = 15;
    pub const F: u64 = 16;
    pub const MENU: u64 = 17;

    /// The keyboard's state between keys, as `call::KEY` takes and gives it: these bits,
    /// and an accent waiting for its letter from bit 8 up.
    pub const SHIFT: u64 = 1;
    pub const CTRL_HELD: u64 = 2;
    pub const ALT: u64 = 4;
    pub const CAPS: u64 = 8;
    pub const ALTGR: u64 = 16;
    pub const E0: u64 = 32;
    pub const AS_LABELLED: u64 = 64;
}

/// Where an app's memory is (the same on every computer): its program, the memory it asks
/// for as it goes, and its stack (which ends where nothing is, so running out of it is
/// caught).
pub mod layout {
    pub const IMAGE: u64 = 0x0040_0000;
    pub const IMAGE_END: u64 = 0x1000_0000;
    pub const HEAP: u64 = 0x1000_0000;
    pub const HEAP_END: u64 = 0x7000_0000;
    pub const STACK_TOP: u64 = 0x8000_0000;
    pub const STACK: u64 = 256 * 1024;
    /// One page of Solon's own, for stopping an app that has had its turn.
    pub const TURN: u64 = 0x8001_0000;
}
