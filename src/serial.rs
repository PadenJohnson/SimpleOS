//! Kernel log: COM1 serial output (QEMU `-serial`), plus an in-memory copy so the log
//! can be shown on screen (F12, and on the crash screen) on real PCs without a serial port.

use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, Ordering::{Acquire, Relaxed, Release}};
use spin::Mutex;
use crate::interrupts::without_interrupts;
use crate::port::Port;

const COM1: u16 = 0x3F8;

/// A memory-mapped serial port (64-bit ARM computers have no COM1): its virtual address and
/// kind (3: an ARM PL011, 0x10: the Broadcom "mini UART"); 0 until found.
static UART: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static UART_KIND: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

/// 64-bit ARM: the serial port from the firmware's SPCR table, and the log so far sent to it.
#[cfg(target_arch = "aarch64")]
pub fn find_uart() {
    let Some((phys, kind)) = crate::firmware::uart() else { return };
    if kind != 3 && kind != 0x10 {
        return;
    }
    UART.store(crate::memory::map_mmio(phys, 0x1000), Relaxed);
    UART_KIND.store(kind, Relaxed);
    let lines = LOG.lock().lines();
    for l in lines {
        Serial.write_bytes(&l);
        Serial.write_bytes(b"\n");
    }
}
const LOG_SIZE: usize = 128 * 1024;

pub struct LogBuf {
    buf: [u8; LOG_SIZE],
    /// Total bytes ever written; the ring holds the last LOG_SIZE of them.
    written: usize,
}

pub static LOG: Mutex<LogBuf> = Mutex::new(LogBuf { buf: [0; LOG_SIZE], written: 0 });

impl LogBuf {
    fn push(&mut self, b: u8) {
        self.buf[self.written % LOG_SIZE] = b;
        self.written += 1;
    }

    /// Call `f` with each of the last `max` lines, oldest first.
    /// Every line still in the log, oldest first.
    pub fn lines(&self) -> alloc::vec::Vec<alloc::vec::Vec<u8>> {
        let len = self.written.min(LOG_SIZE);
        let mut out = alloc::vec::Vec::new();
        let mut cur = alloc::vec::Vec::new();
        for k in self.written - len..self.written {
            let b = self.buf[k % LOG_SIZE];
            if b == b'\n' {
                out.push(core::mem::take(&mut cur));
            } else if cur.len() < 1000 {
                cur.push(b);
            }
        }
        if len == LOG_SIZE && !out.is_empty() {
            out.remove(0); // probably cut off at the start
        }
        out
    }

    pub fn last_lines(&self, max: usize, mut f: impl FnMut(&[u8])) {
        let len = self.written.min(LOG_SIZE);
        let start = self.written - len;
        // Walk back to find where the last `max` lines begin.
        let mut lines = 0;
        let mut from = start;
        let mut i = self.written;
        while i > start {
            i -= 1;
            if self.buf[i % LOG_SIZE] == b'\n' && i + 1 != self.written {
                lines += 1;
                if lines == max {
                    from = i + 1;
                    break;
                }
            }
        }
        let mut line = [0u8; 160];
        let mut n = 0;
        for k in from..self.written {
            let b = self.buf[k % LOG_SIZE];
            if b == b'\n' {
                f(&line[..n]);
                n = 0;
            } else if n < line.len() {
                line[n] = b;
                n += 1;
            }
        }
        if n > 0 {
            f(&line[..n]);
        }
    }
}

pub fn init() {
    unsafe {
        Port::<u8>::new(COM1 + 1).write(0x00); // no serial interrupts
        Port::<u8>::new(COM1 + 3).write(0x80); // enable divisor latch
        Port::<u8>::new(COM1).write(0x03); // 38400 baud (low byte)
        Port::<u8>::new(COM1 + 1).write(0x00); // (high byte)
        Port::<u8>::new(COM1 + 3).write(0x03); // 8 bits, no parity, 1 stop
        Port::<u8>::new(COM1 + 2).write(0xC7); // enable FIFO
        Port::<u8>::new(COM1 + 4).write(0x0B); // RTS/DSR set
    }
}

const COM2: u16 = 0x2F8;

/// COM2 carries raw bytes for the hidden test printer (QEMU's second `-serial`).
pub fn com2_init() {
    unsafe {
        Port::<u8>::new(COM2 + 1).write(0x00);
        Port::<u8>::new(COM2 + 3).write(0x80);
        Port::<u8>::new(COM2).write(0x01); // 115200 baud
        Port::<u8>::new(COM2 + 1).write(0x00);
        Port::<u8>::new(COM2 + 3).write(0x03);
        Port::<u8>::new(COM2 + 2).write(0xC7);
        Port::<u8>::new(COM2 + 4).write(0x0B);
    }
}

pub fn com2_write(data: &[u8]) {
    for &b in data {
        unsafe {
            for _ in 0..10_000 {
                if Port::<u8>::new(COM2 + 5).read() & 0x20 != 0 {
                    break;
                }
            }
            Port::<u8>::new(COM2).write(b);
        }
    }
}

struct Serial;

impl Serial {
    fn write_bytes(&mut self, bytes: &[u8]) {
        let uart = UART.load(Relaxed);
        if uart != 0 {
            // PL011: wait while the transmit FIFO is full (FR bit 5), then the data register.
            // Mini UART: wait for room (LSR bit 5, at +0x14 from its data register).
            let pl011 = UART_KIND.load(Relaxed) == 3;
            for &b in bytes {
                unsafe {
                    for _ in 0..100_000 {
                        let room = if pl011 { core::ptr::read_volatile((uart + 0x18) as *const u32) & (1 << 5) == 0 } else { core::ptr::read_volatile((uart + 0x14) as *const u32) & (1 << 5) != 0 };
                        if room {
                            break;
                        }
                    }
                    core::ptr::write_volatile(uart as *mut u32, b as u32);
                }
            }
            return;
        }
        for &b in bytes {
            unsafe {
                // Wait (briefly) for the transmit buffer; a PC without COM1 must not hang here.
                for _ in 0..10_000 {
                    if Port::<u8>::new(COM1 + 5).read() & 0x20 != 0 {
                        break;
                    }
                }
                Port::<u8>::new(COM1).write(b);
            }
        }
    }
}

/// One line, formatted before anything is locked (formatting can take a while, and can
/// panic).
struct Line {
    buf: [u8; 2048],
    n: usize,
}

impl Write for Line {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let take = s.len().min(self.buf.len() - self.n);
        self.buf[self.n..self.n + take].copy_from_slice(&s.as_bytes()[..take]);
        self.n += take;
        Ok(())
    }
}

/// Taken while a line goes out, so lines from different cores don't mix (a worker core logs
/// too: the battery). Waited for only briefly: the panic handler must always get through.
static PRINTING: AtomicBool = AtomicBool::new(false);

/// Lines that keep coming: (their shape, how many in this minute, when the minute started).
static FLOOD: Mutex<[(u32, u32, u64); 8]> = Mutex::new([(0, 0, 0); 8]);
const FLOOD_FREE: u32 = 40;
const FLOOD_EVERY: u32 = 100;

/// Exactly the same line over and over, as a device that keeps failing sends: after 40 in a
/// minute, only every 100th goes out, saying so, so one stuck device can't push everything else
/// out of the log. (Lines that differ, if only in a number, all go out: a driver's table dump,
/// the clicks.) None: leave this one out.
fn flood_check(text: &[u8]) -> Option<u32> {
    let shape = text.iter().fold(0x811c_9dc5u32, |h, &b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    let now = crate::interrupts::TICKS.load(Relaxed);
    let minute = 60 * crate::interrupts::HZ;
    // (Another core is checking a line: let this one through.)
    let Some(mut f) = FLOOD.try_lock() else { return Some(0) };
    let k = match f.iter().position(|e| e.0 == shape) {
        Some(k) => k,
        None => {
            // A new shape takes the place of the one seen least recently.
            let k = (0..f.len()).min_by_key(|&i| f[i].2).unwrap_or(0);
            f[k] = (shape, 0, now);
            k
        }
    };
    if now.saturating_sub(f[k].2) > minute {
        f[k] = (shape, 0, now);
    }
    f[k].1 += 1;
    let n = f[k].1;
    if n <= FLOOD_FREE {
        Some(0)
    } else if (n - FLOOD_FREE) % FLOOD_EVERY == 0 {
        Some(FLOOD_EVERY - 1)
    } else {
        None
    }
}

pub fn _print(args: fmt::Arguments) {
    let mut line = Line { buf: [0; 2048], n: 0 };
    let _ = line.write_fmt(args);
    if line.n == line.buf.len() {
        line.buf[line.n - 1] = b'\n'; // cut short: still a whole line
    }
    match flood_check(&line.buf[..line.n]) {
        None => return,
        Some(0) => {}
        Some(left_out) => {
            // "(and 99 more like it)" before the line's end.
            let note = alloc::format!(" (and {} more like it, left out of the log)\n", left_out);
            if line.n > 0 && line.buf[line.n - 1] == b'\n' && line.n + note.len() < line.buf.len() {
                line.n -= 1;
                line.buf[line.n..line.n + note.len()].copy_from_slice(note.as_bytes());
                line.n += note.len();
            }
        }
    }
    let text = &line.buf[..line.n];
    without_interrupts(|| {
        let mut ours = false;
        for _ in 0..5_000_000 {
            if PRINTING.compare_exchange(false, true, Acquire, Relaxed).is_ok() {
                ours = true;
                break;
            }
            core::hint::spin_loop();
        }
        Serial.write_bytes(text);
        // The on-screen copy: whoever is reading it (F12, saving) is quick.
        for _ in 0..1000 {
            if let Some(mut log) = LOG.try_lock() {
                for &b in text {
                    log.push(b);
                }
                break;
            }
            core::hint::spin_loop();
        }
        if ours {
            PRINTING.store(false, Release);
        }
    });
}

macro_rules! kprintln {
    () => ($crate::serial::_print(format_args!("\n")));
    ($($arg:tt)*) => ($crate::serial::_print(format_args!("{}\n", format_args!($($arg)*))));
}
