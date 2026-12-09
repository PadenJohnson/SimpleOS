//! Touchpads and touch screens on I2C ("HID over I2C", Microsoft's protocol, as nearly every
//! laptop since about 2016 connects them). The firmware's tables say which controller, which
//! address and which register holds the device's HID descriptor (`laptop.rs`); from there it's
//! the same reports as a USB mouse or touch screen, read by `hid.rs`.
//!
//! The device asks to be read by pulling a pin low; Solon doesn't follow that pin (every
//! chipset wires its GPIO controller differently) but asks the device ~100 times a second.
//! A device with nothing to say answers with a zero length, as the protocol requires.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use spin::Mutex;

use crate::hid::{self, Out};
use crate::i2c::Bus;
use crate::laptop::{I2cController, I2cHid};

struct Dev {
    bus: Bus,
    name: String,
    input_reg: u16,
    max_input: usize,
    hid: hid::Device,
    errors: u32,
    last: Vec<u8>,
}

static DEVICES: Mutex<Vec<Dev>> = Mutex::new(Vec::new());

fn delay_us(us: u64) {
    let end = crate::cpu::now_us() + us;
    while crate::cpu::now_us() < end {
        core::hint::spin_loop();
    }
}

fn le16(b: &[u8], p: usize) -> u16 {
    u16::from_le_bytes([b[p], b[p + 1]])
}

/// Set up each touch device the firmware describes (once its tables have been read).
pub fn start(devs: Vec<I2cHid>, controllers: Vec<I2cController>) {
    for d in devs {
        let Some(c) = controllers.iter().find(|c| c.path == d.controller) else { continue };
        match open(&d, c) {
            Ok(dev) => {
                kprintln!("i2c-hid: {} ready", dev.name);
                DEVICES.lock().push(dev);
            }
            Err(e) => kprintln!("i2c-hid: {} {}: {}", d.dev.as_string(), d.hid, e),
        }
    }
}

fn open(d: &I2cHid, c: &I2cController) -> Result<Dev, String> {
    let desc_reg = d.descriptor.ok_or("the firmware doesn't say where its descriptor is")?;
    let mut bus = Bus::open(c, d.address)?;
    // The HID descriptor: 30 bytes.
    let mut hd = [0u8; 30];
    bus.xfer(&desc_reg.to_le_bytes(), &mut hd).map_err(|e| format!("no answer at {:#x} ({:#x})", d.address, e))?;
    if le16(&hd, 0) != 30 || le16(&hd, 2) != 0x0100 {
        return Err(format!("its descriptor doesn't look right ({:02x?})", &hd[..4]));
    }
    let (rd_len, rd_reg, input_reg, max_input, cmd_reg, data_reg) = (le16(&hd, 4) as usize, le16(&hd, 6), le16(&hd, 8), le16(&hd, 10) as usize, le16(&hd, 16), le16(&hd, 18));
    let (vid, pid) = (le16(&hd, 20), le16(&hd, 22));
    let command = |bus: &mut Bus, op: u8, arg: u8| -> Result<(), u32> {
        let c = cmd_reg.to_le_bytes();
        bus.xfer(&[c[0], c[1], arg, op], &mut [])
    };
    // Power on, then reset; a reset device says so with an empty report.
    let _ = command(&mut bus, 0x08, 0x00);
    delay_us(2_000);
    command(&mut bus, 0x01, 0x00).map_err(|e| format!("reset failed ({:#x})", e))?;
    let start = crate::cpu::now_us();
    loop {
        let mut len = [0u8; 2];
        if bus.xfer(&[], &mut len).is_ok() && le16(&len, 0) == 0 {
            break;
        }
        if crate::cpu::now_us() > start + 1_000_000 {
            break; // go on anyway: some devices skip it
        }
        delay_us(5_000);
    }
    // The report descriptor.
    if rd_len == 0 || rd_len > 8192 {
        return Err(format!("report descriptor length {}", rd_len));
    }
    let mut rd = vec![0u8; rd_len];
    bus.xfer(&rd_reg.to_le_bytes(), &mut rd).map_err(|e| format!("report descriptor unreadable ({:#x})", e))?;
    let desc = hid::parse(&rd);
    let what = hid::describe(&desc);
    // A precision touchpad starts as a mouse: ask for its fingers (input mode 3) for taps and
    // two-finger scrolling.
    if let Some(rep) = desc.touchpad_mode_report() {
        let c = cmd_reg.to_le_bytes();
        let dr = data_reg.to_le_bytes();
        let id = if desc.uses_ids { rep[0] } else { 0 };
        let mut msg = vec![c[0], c[1]];
        if id < 15 {
            msg.push(0x30 | id);
            msg.push(0x03);
        } else {
            msg.push(0x3F);
            msg.push(0x03);
            msg.push(id);
        }
        msg.extend_from_slice(&dr);
        let len = (rep.len() + 2) as u16;
        msg.extend_from_slice(&len.to_le_bytes());
        msg.extend_from_slice(&rep);
        if let Err(e) = bus.xfer(&msg, &mut []) {
            kprintln!("i2c-hid: the touchpad stays in mouse mode ({:#x})", e);
        }
    }
    let name = format!("{} {} {:04x}:{:04x} ({})", d.dev.as_string(), d.hid, vid, pid, what);
    Ok(Dev { bus, name, input_reg, max_input: max_input.clamp(4, 512), hid: hid::Device::new(desc), errors: 0, last: Vec::new() })
}

/// Ask each device for a report (call often: ~100 times a second).
/// There are touchpads or touch screens here (asked for their reports by `poll`).
pub fn any() -> bool {
    !DEVICES.lock().is_empty()
}

pub fn poll() {
    let Some(mut devs) = DEVICES.try_lock() else { return };
    for d in devs.iter_mut().filter(|d| d.errors < 50) {
        let _ = d.input_reg;
        let mut buf = vec![0u8; d.max_input];
        match d.bus.xfer(&[], &mut buf) {
            Ok(()) => {
                let len = le16(&buf, 0) as usize;
                if len <= 2 || len > d.max_input {
                    continue; // nothing new
                }
                let rep = &buf[2..len];
                d.last = rep.to_vec();
                for o in d.hid.report(rep) {
                    match o {
                        Out::Move { dx, dy, buttons, wheel } => crate::ps2::inject_mouse(dx, dy, buttons, wheel),
                        Out::Pad { dx, dy, buttons, wheel } => crate::ps2::inject_pad(dx, dy, buttons, wheel),
                        Out::Point { x, y, buttons } => crate::ps2::inject_point(x, y, buttons),
                        Out::Touch { n, pts } => crate::ps2::inject_touch(n, pts),
                        Out::Key(sc) => crate::ps2::inject(crate::ps2::Event::Key(sc)),
                        Out::Media(m) => crate::ps2::inject(crate::ps2::Event::Media(m)),
                    }
                }
            }
            Err(_) => {
                d.errors += 1;
                if d.errors == 50 {
                    kprintln!("i2c-hid: {} stopped answering", d.name);
                }
            }
        }
    }
}
