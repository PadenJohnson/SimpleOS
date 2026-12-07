//! hidtest: Solon's HID report parser (src/hid.rs) against report descriptors of the kinds of
//! device it should understand, with the input each report must turn into.
//!
//! Usage: cargo run --release --target <this computer>   (e.g. aarch64-unknown-linux-gnu)

extern crate alloc;

#[path = "../../../src/math/smooth.rs"]
#[allow(dead_code)]
pub mod math_smooth;
/// (What the shared files reach as `crate::math::smooth`.)
mod math {
    pub use super::math_smooth as smooth;
}
#[path = "../../../src/hid.rs"]
#[allow(dead_code)]
mod hid;
#[path = "../../../src/pstouch.rs"]
#[allow(dead_code)]
mod pstouch;
#[path = "../../../src/touch.rs"]
#[allow(dead_code)]
mod touch;

use hid::{Media, Out};

fn check(name: &str, got: Vec<Out>, want: &[Out], bad: &mut u32) {
    if got == want {
        println!("ok    {name}");
    } else {
        println!("FAIL  {name}\n      got  {got:?}\n      want {want:?}");
        *bad += 1;
    }
}

fn check_b(name: &str, ok: bool, detail: impl std::fmt::Debug, bad: &mut u32) {
    if ok {
        println!("ok    {name}");
    } else {
        println!("FAIL  {name}\n      {detail:?}");
        *bad += 1;
    }
}

fn main() {
    let mut bad = 0;

    // QEMU's usb-tablet: 3 buttons, absolute X and Y 0..32767, a wheel.
    let tablet = [
        0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x09, 0x01, 0xa1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01,
        0x95, 0x03, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x01, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x00,
        0x26, 0xff, 0x7f, 0x35, 0x00, 0x46, 0xff, 0x7f, 0x75, 0x10, 0x95, 0x02, 0x81, 0x02, 0x05, 0x01, 0x09, 0x38, 0x15, 0x81,
        0x25, 0x7f, 0x35, 0x00, 0x45, 0x00, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06, 0xc0, 0xc0,
    ];
    let mut d = hid::Device::new(hid::parse(&tablet));
    println!("      tablet is a {}, {} bytes a report", hid::describe(&d.desc), d.report_len());
    check("tablet: middle of the screen, left button", d.report(&[1, 0xff, 0x3f, 0xff, 0x3f, 0]), &[Out::Point { x: 32766, y: 32766, buttons: 1 }], &mut bad);
    check("tablet: bottom right, released", d.report(&[0, 0xff, 0x7f, 0xff, 0x7f, 0]), &[Out::Point { x: 65535, y: 65535, buttons: 0 }], &mut bad);

    // A wheel mouse in its full report format (the HID spec's example, with a wheel).
    let mouse = [
        0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01,
        0x95, 0x03, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x03, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x38,
        0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x03, 0x81, 0x06, 0xC0, 0xC0,
    ];
    let mut d = hid::Device::new(hid::parse(&mouse));
    println!("      mouse is a {}", hid::describe(&d.desc));
    check("mouse: left 5, down 3, right button", d.report(&[2, 0xFB, 3, 0]), &[Out::Move { dx: -5, dy: 3, buttons: 2, wheel: 0 }], &mut bad);
    check("mouse: wheel up one", d.report(&[2, 0, 0, 1]), &[Out::Move { dx: 0, dy: 0, buttons: 2, wheel: -1 }], &mut bad);
    check("mouse: still, button let go", d.report(&[0, 0, 0, 0]), &[Out::Move { dx: 0, dy: 0, buttons: 0, wheel: 0 }], &mut bad);

    // Media keys as a keyboard's second interface: report ID 2, one 16-bit consumer usage.
    let consumer = [
        0x05, 0x0C, 0x09, 0x01, 0xA1, 0x01, 0x85, 0x02, 0x15, 0x00, 0x26, 0xFF, 0x03, 0x19, 0x00, 0x2A, 0xFF, 0x03, 0x75, 0x10,
        0x95, 0x01, 0x81, 0x00, 0xC0,
    ];
    let mut d = hid::Device::new(hid::parse(&consumer));
    println!("      consumer control is {}", hid::describe(&d.desc));
    check("media: volume up pressed", d.report(&[2, 0xE9, 0]), &[Out::Media(Media::VolumeUp)], &mut bad);
    check("media: still held (nothing new)", d.report(&[2, 0xE9, 0]), &[], &mut bad);
    check("media: released", d.report(&[2, 0, 0]), &[], &mut bad);
    check("media: play/pause", d.report(&[2, 0xCD, 0]), &[Out::Media(Media::PlayPause)], &mut bad);
    check("media: another report ID is ignored", d.report(&[3, 0xE2, 0]), &[], &mut bad);

    // A gamepad: 12 buttons, a hat switch, 8-bit X and Y sticks.
    let pad = [
        0x05, 0x01, 0x09, 0x05, 0xA1, 0x01, 0x15, 0x00, 0x25, 0x01, 0x35, 0x00, 0x45, 0x01, 0x75, 0x01, 0x95, 0x0C, 0x05, 0x09,
        0x19, 0x01, 0x29, 0x0C, 0x81, 0x02, 0x95, 0x04, 0x81, 0x01, 0x05, 0x01, 0x25, 0x07, 0x46, 0x3B, 0x01, 0x75, 0x04, 0x95,
        0x01, 0x65, 0x14, 0x09, 0x39, 0x81, 0x42, 0x65, 0x00, 0x95, 0x01, 0x81, 0x01, 0x26, 0xFF, 0x00, 0x46, 0xFF, 0x00, 0x09,
        0x30, 0x09, 0x31, 0x75, 0x08, 0x95, 0x02, 0x81, 0x02, 0xC0,
    ];
    let mut d = hid::Device::new(hid::parse(&pad));
    println!("      gamepad is a {}", hid::describe(&d.desc));
    check("pad: centred, nothing", d.report(&[0, 0, 0x08, 0x80, 0x80]), &[], &mut bad);
    check("pad: A pressed (Space)", d.report(&[1, 0, 0x08, 0x80, 0x80]), &[Out::Key(0x39)], &mut bad);
    check("pad: A let go, hat up-right", d.report(&[0, 0, 0x01, 0x80, 0x80]), &[Out::Key(0xB9), Out::Key(0x48), Out::Key(0x4D)], &mut bad);
    check("pad: hat back, stick far left", d.report(&[0, 0, 0x08, 0x00, 0x80]), &[Out::Key(0xC8), Out::Key(0xCD), Out::Key(0x4B)], &mut bad);
    check("pad: Start (Enter), stick back", d.report(&[0, 0x02, 0x08, 0x80, 0x80]), &[Out::Key(0xCB), Out::Key(0x1C)], &mut bad);

    // A keyboard in report format: report ID 1, modifiers, then a bitmap of 104 keys.
    let kbd = [
        0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x85, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01,
        0x95, 0x08, 0x81, 0x02, 0x19, 0x00, 0x29, 0x67, 0x95, 0x68, 0x81, 0x02, 0xC0,
    ];
    let mut d = hid::Device::new(hid::parse(&kbd));
    println!("      bitmap keyboard is a {}", hid::describe(&d.desc));
    let mut r = [0u8; 15];
    r[0] = 1;
    r[1] = 0x02; // left shift
    r[2 + 4 / 8] |= 1 << (4 % 8); // usage 4: A
    check("keyboard: Shift+A", d.report(&r), &[Out::Key(0x2A), Out::Key(0x1E)], &mut bad);
    let mut r2 = [0u8; 15];
    r2[0] = 1;
    check("keyboard: all up", d.report(&r2), &[Out::Key(0xAA), Out::Key(0x9E)], &mut bad);

    // An Xbox 360 controller's report.
    let mut x = hid::XInput::default();
    let mut rep = [0u8; 20];
    rep[1] = 0x14;
    rep[3] = 0x10; // A
    check("xbox: A (Space)", x.report(&rep), &[Out::Key(0x39)], &mut bad);
    rep[3] = 0;
    rep[8..10].copy_from_slice(&30000i16.to_le_bytes()); // stick up
    check("xbox: A up, stick up", x.report(&rep), &[Out::Key(0xB9), Out::Key(0x48)], &mut bad);

    // A precision touchpad (Microsoft's layout, two fingers): report ID 1 with per finger
    // confidence and tip bits, contact ID, X and Y (0..1000); scan time, contact count and the
    // pad's button; feature report 3 is the input mode.
    let finger: &[u8] = &[
        0x09, 0x22, 0xa1, 0x02, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x01, 0x09, 0x47, 0x81, 0x02, 0x09, 0x42, 0x81, 0x02,
        0x95, 0x06, 0x81, 0x03, 0x75, 0x08, 0x25, 0x0f, 0x95, 0x01, 0x09, 0x51, 0x81, 0x02, 0x05, 0x01, 0x26, 0xe8, 0x03, 0x75,
        0x10, 0x09, 0x30, 0x81, 0x02, 0x09, 0x31, 0x81, 0x02, 0x05, 0x0d, 0xc0,
    ];
    let mut ptp: Vec<u8> = vec![0x05, 0x0d, 0x09, 0x05, 0xa1, 0x01, 0x85, 0x01];
    ptp.extend_from_slice(finger);
    ptp.extend_from_slice(finger);
    ptp.extend_from_slice(&[
        0x27, 0xff, 0xff, 0x00, 0x00, 0x75, 0x10, 0x95, 0x01, 0x09, 0x56, 0x81, 0x02, 0x25, 0x05, 0x75, 0x08, 0x09, 0x54, 0x81,
        0x02, 0x05, 0x09, 0x09, 0x01, 0x25, 0x01, 0x75, 0x01, 0x95, 0x01, 0x81, 0x02, 0x95, 0x07, 0x81, 0x03, 0xc0,
        0x05, 0x0d, 0x09, 0x0e, 0xa1, 0x01, 0x85, 0x03, 0x09, 0x22, 0xa1, 0x02, 0x09, 0x52, 0x15, 0x00, 0x25, 0x0a, 0x75, 0x08,
        0x95, 0x01, 0xb1, 0x02, 0xc0, 0xc0,
    ]);
    let desc = hid::parse(&ptp);
    println!("      touchpad: {} ({} input fields, mode report {:?})", hid::describe(&desc), desc.fields.len(), desc.touchpad_mode_report());
    if desc.touchpad_mode_report() != Some(vec![3, 3]) {
        println!("FAIL  touchpad: input mode report {:?}", desc.touchpad_mode_report());
        bad += 1;
    }
    let mut d = hid::Device::new(desc);
    // fingers: (id, x, y) or None; scan time (100 us); the pad pressed.
    let rep = |f1: Option<(u8, u16, u16)>, f2: Option<(u8, u16, u16)>, scan: u16, button: bool| -> Vec<u8> {
        let mut r = vec![1u8];
        for f in [f1, f2] {
            match f {
                Some((id, x, y)) => {
                    r.push(0b11);
                    r.push(id);
                    r.extend_from_slice(&x.to_le_bytes());
                    r.extend_from_slice(&y.to_le_bytes());
                }
                None => r.extend_from_slice(&[0; 6]),
            }
        }
        r.extend_from_slice(&scan.to_le_bytes());
        r.push(f1.is_some() as u8 + f2.is_some() as u8);
        r.push(button as u8);
        r
    };
    check("touchpad: a finger lands", d.report(&rep(Some((0, 100, 100)), None, 0, false)), &[], &mut bad);
    // A sudden jump: most of it at once, the rest while the finger rests there (the 1€
    // filter, math::smooth); 165 and 82 pixels all at once without it.
    let pads = |outs: &[Out]| outs.iter().fold((0, 0), |a, o| if let Out::Pad { dx, dy, .. } = o { (a.0 + dx, a.1 + dy) } else { a });
    let first = pads(&d.report(&rep(Some((0, 200, 150)), None, 80, false)));
    let mut total = first;
    for k in 1..=12u16 {
        let m = pads(&d.report(&rep(Some((0, 200, 150)), None, 80 + 80 * k, false)));
        total = (total.0 + m.0, total.1 + m.1);
    }
    check_b("touchpad: it moves right and down (half or more at once, the rest as the finger rests)", first.0 * 2 >= total.0 && (110..=165).contains(&total.0) && (54..=82).contains(&total.1), (first, total), &mut bad);
    check("touchpad: lifted after moving (no tap)", d.report(&rep(None, None, 1200, false)), &[], &mut bad);
    // A finger resting, wobbling by up to 3 units each way for two seconds (125 reports): the
    // pointer stays put. And a long swipe (10 units a report, 100 reports) goes as far as
    // without smoothing (1,100 pixels), but for a few at the end.
    let mut wob = 0x1234_5678u32;
    let mut moved = 0;
    for k in 0..125u16 {
        wob = wob.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let (wx, wy) = (500 + (wob >> 16) as u16 % 7 - 3, 500 + (wob >> 8) as u16 % 7 - 3);
        let m = pads(&d.report(&rep(Some((9, wx, wy)), None, 1500 + 160 * k, false)));
        moved += m.0.abs() + m.1.abs();
    }
    d.report(&rep(None, None, 22000, false));
    let mut swipe = 0;
    for k in 0..=100u16 {
        swipe += pads(&d.report(&rep(Some((10, 100 + 10 * k, 500)), None, 25000 + 80 * k, false))).0;
    }
    d.report(&rep(None, None, 34000, false));
    check_b(&format!("touchpad: a resting finger's wobble moves the pointer {} pixels in 2 s; a long swipe {} of 1,100", moved, swipe), moved <= 6 && (1080..=1100).contains(&swipe), (moved, swipe), &mut bad);
    d.report(&rep(Some((1, 500, 500)), None, 2000, false));
    check("touchpad: a quick tap is a click", d.report(&rep(None, None, 3000, false)), &[Out::Pad { dx: 0, dy: 0, buttons: 1, wheel: 0 }, Out::Pad { dx: 0, dy: 0, buttons: 0, wheel: 0 }], &mut bad);
    d.report(&rep(Some((2, 400, 600)), Some((3, 600, 600)), 5000, false));
    check("touchpad: two fingers up scroll down", d.report(&rep(Some((2, 400, 400)), Some((3, 600, 400)), 5080, false)), &[Out::Pad { dx: 0, dy: 0, buttons: 0, wheel: 3 }], &mut bad);
    check("touchpad: no click after scrolling", d.report(&rep(None, None, 5160, false)), &[], &mut bad);
    d.report(&rep(Some((4, 400, 600)), Some((5, 600, 600)), 7000, false));
    check("touchpad: a two-finger tap is a right click", d.report(&rep(None, None, 8000, false)), &[Out::Pad { dx: 0, dy: 0, buttons: 2, wheel: 0 }, Out::Pad { dx: 0, dy: 0, buttons: 0, wheel: 0 }], &mut bad);
    check("touchpad: pressing the pad clicks", d.report(&rep(Some((6, 300, 300)), None, 9000, true)), &[Out::Pad { dx: 0, dy: 0, buttons: 1, wheel: 0 }], &mut bad);
    check("touchpad: and letting go", d.report(&rep(Some((6, 300, 300)), None, 9080, false)), &[Out::Pad { dx: 0, dy: 0, buttons: 0, wheel: 0 }], &mut bad);
    check("touchpad: no tap after a press", d.report(&rep(None, None, 9500, false)), &[], &mut bad);

    // Laptops' PS/2 touchpads in their own mode (src/pstouch.rs).
    use pstouch::{alps_count, alps_position, alps_stick, Decoder, Kind};
    let mv = |dx, dy, buttons, wheel| Out::Move { dx, dy, buttons, wheel };
    let pd = |dx, dy, buttons, wheel| Out::Pad { dx, dy, buttons, wheel };
    assert_eq!(Decoder::starts(Kind::Alps, 0x8f), Some(6));
    assert_eq!(Decoder::starts(Kind::Alps, 0x09), Some(3));
    assert_eq!(Decoder::starts(Kind::Alps, 0x00), None);
    assert!(!Decoder::fits(Kind::Alps, 0x8f, 2, 0x80));
    assert!(!Decoder::fits(Kind::Synaptics, 0x80, 3, 0x80));
    let mut a = Decoder::new(Kind::Alps);
    check("ALPS: a finger lands", a.packet(&alps_position(1000, 700, 40, 0, false), 0), &[], &mut bad);
    let sum = |outs: Vec<Out>| outs.iter().fold((0, 0), |a, o| if let Out::Pad { dx, dy, .. } = o { (a.0 + dx, a.1 + dy) } else { a });
    let mut moved = sum(a.packet(&alps_position(1100, 700, 40, 0, false), 10));
    for k in 2..10 {
        let m = sum(a.packet(&alps_position(1100, 700, 40, 0, false), 10 * k));
        moved = (moved.0 + m.0, moved.1 + m.1);
    }
    check_b("ALPS: and moves right (82 pixels without smoothing)", (55..=82).contains(&moved.0) && moved.1 == 0, moved, &mut bad);
    check("ALPS: no tap after moving", a.packet(&alps_position(0, 0, 0, 0, false), 100), &[], &mut bad);
    a.packet(&alps_position(800, 500, 30, 0, false), 1000);
    check("ALPS: a tap is a click", a.packet(&alps_position(0, 0, 0, 0, false), 1100), &[pd(0, 0, 1, 0), pd(0, 0, 0, 0)], &mut bad);
    check("ALPS: two fingers land (position, then count)", a.packet(&alps_position(1000, 700, 50, 0, true), 2000), &[], &mut bad);
    check("ALPS: ...the count packet", a.packet(&alps_count(2), 2000), &[], &mut bad);
    a.packet(&alps_position(1000, 560, 50, 0, true), 2010);
    check("ALPS: two fingers up scroll down", a.packet(&alps_count(2), 2010), &[pd(0, 0, 0, 1)], &mut bad);
    a.packet(&alps_position(1000, 700, 50, 0, true), 2020);
    check("ALPS: and down scroll up", a.packet(&alps_count(2), 2020), &[pd(0, 0, 0, -1)], &mut bad);
    check("ALPS: no tap after scrolling", a.packet(&alps_position(0, 0, 0, 0, false), 2030), &[], &mut bad);
    a.packet(&alps_position(700, 700, 50, 0, true), 3000);
    a.packet(&alps_count(2), 3000);
    check("ALPS: a two-finger tap is a right click", a.packet(&alps_position(0, 0, 0, 0, false), 3100), &[pd(0, 0, 2, 0), pd(0, 0, 0, 0)], &mut bad);
    check("ALPS: a stray packet with no pressure is ignored", a.packet(&alps_position(900, 600, 0, 0, false), 4000), &[], &mut bad);
    check("ALPS: the left button", a.packet(&alps_position(0, 0, 0, 1, false), 4010), &[pd(0, 0, 1, 0)], &mut bad);
    check("ALPS: let go", a.packet(&alps_position(0, 0, 0, 0, false), 4020), &[pd(0, 0, 0, 0)], &mut bad);
    check("ALPS: the pointing stick (right and up, an eighth)", a.packet(&alps_stick(40, 16, 0), 4030), &[mv(5, -2, 0, 0)], &mut bad);
    check("ALPS: the stick's right button", a.packet(&alps_stick(0, 0, 2), 4040), &[mv(0, 0, 2, 0)], &mut bad);
    check("ALPS: a plain mouse packet passed through", a.packet(&[0x28, 10, 0xfb], 4050), &[mv(10, 5, 0, 0)], &mut bad);

    // ALPS Rushmore (the Latitude E6530's): the finger-count packet marked in byte 5.
    let mut a = Decoder::new(Kind::Alps);
    a.rushmore = true;
    let count2 = [0x8f, 0, 0, 0, 0, 0x40 | 0x01];
    a.packet(&alps_position(1000, 700, 50, 0, true), 0);
    a.packet(&count2, 0);
    a.packet(&alps_position(1000, 560, 50, 0, true), 10);
    check("ALPS Rushmore: two fingers up scroll down", a.packet(&count2, 10), &[pd(0, 0, 0, 1)], &mut bad);

    // Synaptics absolute packets: x, y (up), z, w (0 two fingers, 4+ one), buttons.
    let syn = |x: i32, y: i32, z: u8, w: u8, b: u8| -> [u8; 6] {
        [
            0x80 | ((w >> 2) & 3) << 4 | ((w >> 1) & 1) << 2 | (b & 3),
            (((y >> 8) & 0xf) << 4) as u8 | ((x >> 8) & 0xf) as u8,
            z,
            0xc0 | (((x >> 12) & 1) << 4) as u8 | (((y >> 12) & 1) << 5) as u8 | (w & 1) << 2,
            x as u8,
            y as u8,
        ]
    };
    let mut s = Decoder::new(Kind::Synaptics);
    check("Synaptics: a finger lands", s.packet(&syn(3000, 3000, 60, 4, 0), 0), &[], &mut bad);
    let mut moved = sum(s.packet(&syn(2900, 3100, 60, 4, 0), 12));
    for k in 2..10 {
        let m = sum(s.packet(&syn(2900, 3100, 60, 4, 0), 12 * k));
        moved = (moved.0 + m.0, moved.1 + m.1);
    }
    check_b("Synaptics: and moves left and up (41 each without smoothing, a jump this sudden)", (-41..=-22).contains(&moved.0) && moved.0 == moved.1, moved, &mut bad);
    s.packet(&syn(1, 1, 0, 4, 0), 124);
    s.packet(&syn(3000, 3000, 60, 0, 0), 1000);
    check("Synaptics: two fingers up scroll down", s.packet(&syn(3000, 3300, 60, 0, 0), 1012), &[pd(0, 0, 0, 1)], &mut bad);
    check("Synaptics: the left button", s.packet(&syn(1, 1, 0, 4, 1), 2000), &[pd(0, 0, 1, 0)], &mut bad);

    // A touch screen (Windows' multi-touch kind): two finger collections (tip, contact ID, X and
    // Y 0..4095), then the contact count; report ID 1.
    let finger: Vec<u8> = vec![
        0x05, 0x0D, 0x09, 0x22, 0xA1, 0x02, 0x09, 0x42, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x01, 0x81, 0x02, 0x95, 0x07, 0x81,
        0x03, 0x09, 0x51, 0x75, 0x08, 0x95, 0x01, 0x26, 0xFF, 0x00, 0x81, 0x02, 0x05, 0x01, 0x09, 0x30, 0x26, 0xFF, 0x0F, 0x75, 0x10,
        0x81, 0x02, 0x09, 0x31, 0x81, 0x02, 0xC0,
    ];
    let mut ts = vec![0x05, 0x0D, 0x09, 0x04, 0xA1, 0x01, 0x85, 0x01];
    ts.extend_from_slice(&finger);
    ts.extend_from_slice(&finger);
    ts.extend_from_slice(&[0x05, 0x0D, 0x09, 0x54, 0x25, 0x0A, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02, 0xC0]);
    let desc = hid::parse(&ts);
    println!("      touch screen is a {}", hid::describe(&desc));
    let mut d = hid::Device::new(desc);
    let f = |tip: u8, id: u8, x: u16, y: u16| -> Vec<u8> { let mut v = vec![tip, id]; v.extend_from_slice(&x.to_le_bytes()); v.extend_from_slice(&y.to_le_bytes()); v };
    let mut r = vec![1u8];
    r.extend(f(1, 3, 2048, 1024));
    r.extend(f(0, 0, 0, 0));
    r.push(1);
    check("touch screen: one finger, scaled", d.report(&r), &[Out::Touch { n: 1, pts: [(32775, 16387), (0, 0)] }], &mut bad);
    let mut r = vec![1u8];
    r.extend(f(1, 5, 4095, 4095));
    r.extend(f(1, 3, 0, 0));
    r.push(2);
    check("touch screen: two fingers, by contact ID", d.report(&r), &[Out::Touch { n: 2, pts: [(0, 0), (65535, 65535)] }], &mut bad);
    let mut r = vec![1u8];
    r.extend(f(0, 5, 0, 0));
    r.extend(f(0, 3, 0, 0));
    r.push(0);
    check("touch screen: lifted", d.report(&r), &[Out::Touch { n: 0, pts: [(0, 0), (0, 0)] }], &mut bad);

    // The gestures (touch.rs), in desktop pixels.
    use touch::{Act, Kind as TKind, Touch};
    let pt = |x, y, buttons| Act::Point { x, y, buttons };
    let none = [(0, 0), (0, 0)];
    let drag = |_: i32, _: i32| TKind::Drag;
    let list = |_: i32, _: i32| TKind::Scroll;
    let pages = |_: i32, _: i32| TKind::Pages;
    let mut t = Touch::new();
    check_b("touch: a finger down moves the pointer there", t.feed(1, [(100, 100), (0, 0)], 1000, &drag) == vec![pt(100, 100, 0)], "", &mut bad);
    let a = t.feed(0, none, 1100, &drag);
    check_b("touch: a tap is a click", a == vec![pt(100, 100, 1), pt(100, 100, 0)], "", &mut bad);
    t.feed(1, [(200, 200), (0, 0)], 2000, &drag);
    let a = t.tick(2700);
    check_b("touch: a long press is a right click", a == vec![pt(200, 200, 2), pt(200, 200, 0)], "", &mut bad);
    check_b("touch: and nothing when it lifts", t.feed(0, none, 2800, &drag).is_empty(), "", &mut bad);
    t.feed(1, [(100, 100), (0, 0)], 3000, &drag);
    let a = t.feed(1, [(130, 100), (0, 0)], 3050, &drag);
    // (Smoothed: toward the finger, not all the way at once.)
    let to = match a.get(1) {
        Some(Act::Point { x, y: 100, buttons: 1 }) => *x,
        _ => 0,
    };
    check_b("touch: moving where things drag: a mouse drag", a.len() == 2 && a[0] == pt(100, 100, 1) && (110..=130).contains(&to), a.clone(), &mut bad);
    let b = t.feed(1, [(130, 100), (0, 0)], 3100, &drag);
    let at = match b.last() {
        Some(Act::Point { x, .. }) => *x,
        None => to,
        _ => 0,
    };
    check_b("touch: and it lets go where the drag got to", at >= to && t.feed(0, none, 3150, &drag) == vec![pt(at, 100, 0)], (b, at), &mut bad);
    // A slow drag (a line drawn in Paint) with the screen's jitter of a pixel or two: the
    // pointer's path wobbles less than the finger's.
    t.feed(1, [(100, 400), (0, 0)], 3500, &drag);
    t.feed(1, [(100, 400), (0, 0)], 4000, &drag);
    let (mut raw_wobble, mut out_wobble, mut last_y) = (0, 0, 400);
    for k in 1..=100 {
        wob = wob.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let y = 400 + (wob >> 16) as i32 % 5 - 2;
        raw_wobble += (y - 400).abs();
        for act in t.feed(1, [(100 + k, y), (0, 0)], 4000 + 16 * k as u32, &drag) {
            if let Act::Point { y, .. } = act {
                out_wobble += (y - last_y).abs();
                last_y = y;
            }
        }
    }
    t.feed(0, none, 6000, &drag);
    check_b(&format!("touch: a slow drag's jitter: the finger off its line by {} pixels in all, the pointer's path by {}", raw_wobble, out_wobble), out_wobble * 3 <= raw_wobble, (raw_wobble, out_wobble), &mut bad);
    t.feed(1, [(100, 300), (0, 0)], 4000, &list);
    let a1 = t.feed(1, [(100, 280), (0, 0)], 4050, &list);
    let a2 = t.feed(1, [(100, 250), (0, 0)], 4100, &list);
    check_b("touch: a finger moving up in a list scrolls it down", a1.is_empty() && a2 == vec![Act::Wheel { x: 100, y: 300, notches: 1 }], (a1, a2.clone()), &mut bad);
    check_b("touch: no click after scrolling", t.feed(0, none, 4200, &list).is_empty(), "", &mut bad);
    t.feed(1, [(100, 100), (0, 0)], 5000, &list);
    t.feed(1, [(102, 100), (0, 0)], 5400, &list);
    let a = t.feed(1, [(140, 100), (0, 0)], 5450, &list);
    check_b("touch: holding first, then moving in a list: a drag", a.len() == 2 && a[0] == pt(100, 100, 1) && matches!(a[1], Act::Point { x: 110..=140, y: 100, buttons: 1 }), a.clone(), &mut bad);
    t.feed(0, none, 5500, &list);
    t.feed(2, [(300, 300), (340, 300)], 6000, &drag);
    let a = t.feed(0, none, 6100, &drag);
    check_b("touch: a two-finger tap is a right click", a == vec![pt(320, 300, 2), pt(320, 300, 0)], "", &mut bad);
    t.feed(2, [(300, 300), (340, 300)], 7000, &drag);
    t.feed(2, [(300, 360), (340, 360)], 7050, &drag);
    let a = t.feed(2, [(300, 400), (340, 400)], 7100, &drag);
    check_b("touch: two fingers moving down scroll up, anywhere", a == vec![Act::Wheel { x: 320, y: 400, notches: -1 }], "", &mut bad);
    t.feed(0, none, 7200, &drag);
    t.feed(1, [(500, 300), (0, 0)], 8000, &pages);
    t.feed(1, [(420, 305), (0, 0)], 8050, &pages);
    let a = t.feed(0, none, 8100, &pages);
    check_b("touch: a swipe left on a photo shows the next one", a == vec![Act::Key(0x4D)], "", &mut bad);
    t.feed(2, [(400, 300), (440, 300)], 9000, &drag);
    let mut a = t.feed(2, [(380, 300), (460, 300)], 9050, &drag);
    a.extend(t.feed(2, [(350, 300), (490, 300)], 9100, &drag));
    check_b("touch: fingers apart zoom in (no scrolling)", a == vec![Act::Zoom(true), Act::Zoom(true)], format!("{:?}", a), &mut bad);
    let a = t.feed(2, [(400, 300), (440, 300)], 9150, &drag);
    check_b("touch: and together zoom out", a.iter().all(|x| *x == Act::Zoom(false)) && a.len() == 2, format!("{:?}", a), &mut bad);
    check_b("touch: no right click after a pinch", t.feed(0, none, 9200, &drag).is_empty(), "", &mut bad);

    println!("{}", if bad == 0 { String::from("all passed") } else { format!("{bad} failed") });
    std::process::exit(if bad == 0 { 0 } else { 1 });
}
