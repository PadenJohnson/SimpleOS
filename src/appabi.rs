//! What Solon and an app that runs separately agree on: the calls the app makes, what it's
//! told, and where its memory is. This one file is part of both sides (the kernel's
//! `user.rs` and the apps' `apps/sdk`), so they can't drift apart.
//!
//! A call: its number in one register and up to four values after it; the answer comes back
//! in the first two.
//!
//! | | number | values | answers |
//! |---|---|---|---|
//! | PCs (`int 0x80`) | rax | rdi, rsi, rdx, r10 | rax, rdx |
//! | 64-bit ARM (`svc 0`) | x8 | x0, x1, x2, x3 | x0, x1 |
//!
//! An app starts with three values in the first three of those registers: what it was
//! started for (`Start::arg`: which game, say), the processor's counter ticks a microsecond
//! (its clock can then be read without a call), and how many cores Solon will share work
//! over (`call::PARALLEL`).

#![allow(dead_code)]

pub mod call {
    /// (code, text, bytes): the app is done; `code` 0 if all went well, else the text says
    /// what went wrong. Doesn't come back.
    pub const EXIT: u64 = 0;
    /// (text, bytes): a line for Solon's log.
    pub const LOG: u64 = 1;
    /// (bytes) -> where the new memory starts, 0 if the app has had its share.
    pub const GROW: u64 = 2;
    /// (where to put an `Event`): waits until there is one.
    pub const EVENT: u64 = 3;
    /// (pixels, width, height): the app's picture (0x00RRGGBB, a row after another) goes
    /// into its window. Solon copies it, so the app may draw the next straight away.
    pub const PIXELS: u64 = 4;
    /// (ticks): a `FRAME` event that many of Solon's ticks from now (100 a second), and then
    /// none until asked again; 0: none. An app that's animating asks for 1 after each frame.
    pub const FRAMES: u64 = 5;
    /// -> the accent colour chosen in Settings, and 1 if all text is to be bold.
    pub const LOOK: u64 = 6;
    /// (scancode, the keyboard's state) -> the key it makes (`key`), the state after: what
    /// a key types goes by the keyboard layout chosen in Settings, which Solon knows.
    pub const KEY: u64 = 7;
    /// (text, bytes): onto the clipboard.
    pub const COPY: u64 = 8;
    /// (buffer, room) -> the clipboard's length in bytes; as much of it as fits is copied
    /// (whole characters).
    pub const PASTE: u64 = 9;
    /// -> Solon's ticks since it started (100 a second; the ticks events speak in).
    pub const TICKS: u64 = 10;
    /// (scancode): a key the app has no use for; the desktop does what it does with it
    /// (Esc closes the window).
    pub const PASS: u64 = 11;
    /// -> how many sound frames the app may queue now (stereo, 48,000 a second): none
    /// unless its window is the one in front and nothing else (music, a video) is playing.
    pub const SOUND_ROOM: u64 = 12;
    /// (frames, how many): queued to play after what's queued (16-bit, left and right).
    pub const SOUND: u64 = 13;
    /// The app's sound stops.
    pub const SOUND_OFF: u64 = 14;
    /// (name, bytes, buffer, room) -> the file's length (`NONE` if there's no such file or
    /// the app may not read it); as much as fits is copied. Only the files its program may
    /// use, in Solon storage.
    pub const READ: u64 = 15;
    /// (name, bytes, data, length) -> 0, or `NONE` if it couldn't be saved. The whole file.
    pub const WRITE: u64 = 16;
    /// (function, value, parts): `function(value, part)` for every part from 0 to parts - 1,
    /// spread over the processor's cores; comes back when all are done. Each part runs on a
    /// stack of its own; the only calls a part may make are `LOG`, `TICKS`, `GROW` and
    /// `PART_DONE`.
    pub const PARALLEL: u64 = 17;
    /// A part of a `PARALLEL` is done (the last thing a part does).
    pub const PART_DONE: u64 = 18;

    /// What `READ` and `WRITE` answer when they can't.
    pub const NONE: u64 = u64::MAX;
}

/// What an app is told.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Event {
    pub kind: u32,
    pub a: i32,
    pub b: i32,
    pub c: i32,
}

pub mod event {
    /// The window's inside is `a` by `b` pixels (first thing, and whenever it changes):
    /// draw the picture at that size.
    pub const SIZE: u32 = 1;
    /// A button went down at (`a`, `b`); `c`: 1 the left button, 2 the right.
    pub const PRESS: u32 = 2;
    /// The button came up at (`a`, `b`).
    pub const RELEASE: u32 = 3;
    /// A key went down or came up: scancode `a` (set 1, as keyboards send them, 0x80 added
    /// when it comes up; `call::KEY` says what it types).
    pub const KEY: u32 = 4;
    /// The pointer moved to (`a`, `b`) with the button held (a drag).
    pub const MOVE: u32 = 5;
    /// The wheel turned over the window: `a` steps, down positive.
    pub const WHEEL: u32 = 6;
    /// The frame asked for with `call::FRAMES`: `a` is Solon's ticks now.
    pub const FRAME: u32 = 7;
    /// The window came to the front (`a` 1) or another did (`a` 0). Only the app in front
    /// has the keyboard and the sound.
    pub const FOCUS: u32 = 8;
    /// For trying the layer itself (boot option "failtest"): go wrong on purpose, the way
    /// `a` says. 0: a panic; 1: read where nothing is; 2: a loop that never ends; 3: write
    /// into Solon's own memory; 4: ask for memory without end; 5: an instruction only
    /// Solon may use; 6: run out of stack; 7: a call with values that make no sense; 8: a
    /// loop that never ends in a part of shared work; 9: a fault in one.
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
/// for as it goes, its stack (which ends where nothing is, so running out of it is caught),
/// the stacks its parts of shared work run on, and Solon's fonts, which every app reads
/// where they are instead of carrying its own copy.
pub mod layout {
    pub const IMAGE: u64 = 0x0040_0000;
    pub const IMAGE_END: u64 = 0x1000_0000;
    pub const HEAP: u64 = 0x1000_0000;
    pub const HEAP_END: u64 = 0x7000_0000;
    pub const STACK_TOP: u64 = 0x8000_0000;
    pub const STACK: u64 = 1024 * 1024;
    /// One page of Solon's own, for stopping an app that has had its turn (PCs).
    pub const TURN: u64 = 0x8001_0000;
    /// Stacks for parts of shared work: one for each core, `PART_STACK` long, a gap of
    /// nothing below each.
    pub const PARTS: u64 = 0x8100_0000;
    pub const PART_STACK: u64 = 512 * 1024;
    pub const PART_GAP: u64 = 1024 * 1024;
    pub const MAX_CORES: u64 = 64;
    /// Solon's fonts, read-only: a page saying where each is (`FONT_COUNT` pairs of
    /// address and length, as 64-bit numbers), then the fonts.
    pub const FONTS: u64 = 0xC000_0000;
    pub const FONT_COUNT: usize = 9;
    /// The end of what an app may use.
    pub const END: u64 = 0x1_0000_0000;
}
