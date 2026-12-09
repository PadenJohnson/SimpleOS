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
    /// -> the date (`year << 16 | month << 8 | day`) and the time (`hour << 16 | minute << 8 |
    /// second`), as the clock on the screen shows them.
    pub const TIME: u64 = 19;
    /// (flags): what the app is doing that the desktop should know: `status::BUSY` (closing
    /// its window only hides it), `status::RECORDING` (a red dot on its icon).
    pub const STATUS: u64 = 20;

    // What only a program with the right may ask for (`Program::rights` in the kernel).

    /// (on): `event::SCREEN` after each picture of the desktop's that changed (the screen
    /// right).
    pub const SCREEN_ON: u64 = 21;
    /// (picture, room, rects, room for rects) -> how many rectangles changed, and the main
    /// screen's size (`width << 32 | height`): the picture (a whole screen, a row after
    /// another) brought up to date where it changed since the last call, and each such
    /// rectangle as four 32-bit numbers (x, y, width, height). Too many: one, the whole
    /// screen.
    pub const SCREEN: u64 = 22;
    /// (buffer, room) -> bytes: the windows on the screen, back to front, the app's own left
    /// out, a line each: "id x y width height name", tabs between.
    pub const WINDOWS: u64 = 23;
    /// (size 1-3, buffer, room in pixels) -> `width << 32 | height`, and `hot x << 40 | hot
    /// y << 20 | box`: the pointer's picture as the screen shows it at that size.
    pub const POINTER_PICTURE: u64 = 24;
    /// (on): the computer's own sound kept for `TAKE_DESK` (the sound-in right).
    pub const DESK_ON: u64 = 25;
    /// (buffer, room) -> bytes: what the computer played since the last call, in pieces:
    /// when it's heard (`cpu::now_us`, 64 bits), how many 16-bit numbers follow (32 bits),
    /// then the left-and-right sound. A piece that doesn't fit waits for the next call.
    pub const TAKE_DESK: u64 = 26;
    /// (which input, buffer, room) -> its name's length (the name in the buffer), or
    /// `NONE` and why in the buffer: the microphone (`hda::AUTO`: the best one) listened to.
    pub const MIC_ON: u64 = 27;
    /// The microphone isn't listened to any more.
    pub const MIC_OFF: u64 = 28;
    /// (buffer, room in samples) -> samples: what the microphone heard since the last call
    /// (one 16-bit number a sample, 48,000 a second).
    pub const TAKE_MIC: u64 = 29;
    /// (buffer, room) -> bytes: the inputs there are, a line each: "key plugged name place"
    /// (plugged: 1, 0, or 2 for not known), tabs between.
    pub const INPUTS: u64 = 30;
    /// (on): the camera's pictures wanted (the camera right).
    pub const CAMERA_ON: u64 = 31;
    /// (picture, room in pixels) -> `width << 32 | height` of the camera's newest picture if
    /// it's new and fits (0xAARRGGBB), 0 if there's no new one, `NONE` if it doesn't fit
    /// (and how many pixels it needs).
    pub const TAKE_CAMERA: u64 = 32;
    /// (name, bytes, total size, room for the name) -> a handle, and the name's length: a
    /// file of that size begun in Videos > Recordings in Solon storage (the videos right);
    /// the name it was given (another if that one's taken) written back. `NONE`: it couldn't.
    pub const SAVE_BEGIN: u64 = 33;
    /// (handle, where, data, bytes) -> 0, or `NONE`: part of the file written.
    pub const SAVE_PART: u64 = 34;
    /// (handle, keep) -> 0, or `NONE`: the file finished (`keep` 1) or given up.
    pub const SAVE_END: u64 = 35;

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
    /// The desktop's picture changed (`call::SCREEN_ON`): the pointer at (`a`, `b`) on the
    /// main screen (-1 if it's elsewhere), `c` 1 if the app's own window is showing.
    pub const SCREEN: u32 = 9;
    /// A click on the desktop at (`a`, `b`) on the main screen (the screen right).
    pub const CLICK: u32 = 10;
    /// A key pressed for the app from anywhere (the hotkeys right): `a` 1 Ctrl+Alt+R, 2
    /// Ctrl+Alt+P.
    pub const HOTKEY: u32 = 11;
    /// For trying the layer itself (boot option "failtest"): go wrong on purpose, the way
    /// `a` says. 0: a panic; 1: read where nothing is; 2: a loop that never ends; 3: write
    /// into Solon's own memory; 4: ask for memory without end; 5: an instruction only
    /// Solon may use; 6: run out of stack; 7: a call with values that make no sense; 8: a
    /// loop that never ends in a part of shared work; 9: a fault in one.
    pub const TEST: u32 = 99;
}

/// `call::STATUS`'s flags.
pub mod status {
    pub const BUSY: u64 = 1;
    pub const RECORDING: u64 = 2;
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
    pub const HEAP_END: u64 = 0x40_0000_0000;
    pub const STACK_TOP: u64 = 0x40_8000_0000;
    pub const STACK: u64 = 1024 * 1024;
    /// One page of Solon's own, for stopping an app that has had its turn (PCs).
    pub const TURN: u64 = 0x40_8001_0000;
    /// Stacks for parts of shared work: one for each core, `PART_STACK` long, a gap of
    /// nothing below each.
    pub const PARTS: u64 = 0x40_8100_0000;
    pub const PART_STACK: u64 = 512 * 1024;
    pub const PART_GAP: u64 = 1024 * 1024;
    pub const MAX_CORES: u64 = 64;
    /// Solon's fonts, read-only: a page saying where each is (`FONT_COUNT` pairs of
    /// address and length, as 64-bit numbers), then the fonts.
    pub const FONTS: u64 = 0x41_0000_0000;
    pub const FONT_COUNT: usize = 9;
    /// The end of what an app may use.
    pub const END: u64 = 0x42_0000_0000;
}
