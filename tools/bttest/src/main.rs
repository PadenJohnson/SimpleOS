//! bttest: Solon's Bluetooth stack (src/bt.rs) against a pretend adapter and keyboard: start,
//! search, pair (with a number typed on the keyboard), open the HID channels, a key press;
//! then the keyboard reconnecting by itself after being switched off and on.
//!
//! Usage: cargo run --release --target <this computer>

extern crate alloc;

#[path = "../../../src/math/aes.rs"]
#[allow(dead_code)]
pub mod math_aes;
/// (What btle.rs reaches as `crate::math::aes`.)
mod math {
    pub use super::math_aes as aes;
}
#[path = "../../../src/bt.rs"]
#[allow(dead_code)]
mod bt;
#[path = "../../../src/btfw.rs"]
#[allow(dead_code)]
mod btfw;
#[path = "../../../src/btle.rs"]
#[allow(dead_code)]
mod btle;
#[path = "../../../src/bta2dp.rs"]
#[allow(dead_code)]
mod bta2dp;
#[path = "../../../src/sbc.rs"]
#[allow(dead_code)]
mod sbc;

use bt::{Action, Stack};

const KB: [u8; 6] = [0x66, 0x55, 0x44, 0x33, 0x22, 0x11];
static mut BAD: u32 = 0;

fn check(name: &str, ok: bool, detail: impl std::fmt::Debug) {
    if ok {
        println!("ok    {name}");
    } else {
        println!("FAIL  {name}\n      {detail:?}");
        unsafe { BAD += 1 };
    }
}

fn ev(code: u8, p: &[u8]) -> Vec<u8> {
    let mut v = vec![code, p.len() as u8];
    v.extend_from_slice(p);
    v
}
fn done(op: u16) -> Vec<u8> {
    ev(0x0E, &[1, op as u8, (op >> 8) as u8, 0])
}
fn cmds(a: &[Action]) -> Vec<u16> {
    a.iter().filter_map(|x| if let Action::Command(c) = x { Some(u16::from_le_bytes([c[0], c[1]])) } else { None }).collect()
}
/// The L2CAP signalling commands in the ACL packets: (code, id, data).
fn sigs(a: &[Action]) -> Vec<(u8, u8, Vec<u8>)> {
    a.iter()
        .filter_map(|x| if let Action::Acl(d) = x { Some(d.clone()) } else { None })
        .filter(|d| u16::from_le_bytes([d[6], d[7]]) == 1)
        .map(|d| (d[8], d[9], d[12..].to_vec()))
        .collect()
}
/// A signalling packet from the keyboard on handle 0x0B.
fn from_kb(code: u8, id: u8, data: &[u8]) -> Vec<u8> {
    let mut l2 = ((data.len() + 4) as u16).to_le_bytes().to_vec();
    l2.extend_from_slice(&1u16.to_le_bytes());
    l2.extend_from_slice(&[code, id]);
    l2.extend_from_slice(&(data.len() as u16).to_le_bytes());
    l2.extend_from_slice(data);
    let mut a = (0x000Bu16 | 0x2000).to_le_bytes().to_vec();
    a.extend_from_slice(&(l2.len() as u16).to_le_bytes());
    a.extend_from_slice(&l2);
    a
}
fn le(v: &[u16]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// Open both HID channels, as the side that asked (we) or the keyboard.
fn channels(s: &mut Stack, we_connect: bool) -> Vec<Action> {
    let mut all = Vec::new();
    if we_connect {
        for (psm, theirs) in [(0x11u16, 0x0070u16), (0x13, 0x0071)] {
            let _ = psm;
            // Our request is the last signal sent; answer it.
            let ours = 0x40 + (theirs - 0x70);
            let a = s.on_acl(&from_kb(0x03, 1, &le(&[theirs, ours, 0, 0])));
            all.extend(a.clone());
            check(&format!("our configuration request on {:#x}", ours), sigs(&a).iter().any(|g| g.0 == 0x04), sigs(&a));
            let a = s.on_acl(&from_kb(0x04, 2, &le(&[ours, 0])));
            all.extend(a.clone());
            let a = s.on_acl(&from_kb(0x05, 3, &le(&[ours, 0, 0])));
            all.extend(a);
        }
    } else {
        for (psm, theirs) in [(0x11u16, 0x0080u16), (0x13, 0x0081)] {
            let a = s.on_acl(&from_kb(0x02, 4, &le(&[psm, theirs])));
            all.extend(a.clone());
            let r = sigs(&a).into_iter().find(|g| g.0 == 0x03).expect("connection response");
            let ours = u16::from_le_bytes([r.2[0], r.2[1]]);
            check(&format!("accepted the keyboard's channel {:#x}", psm), r.2[4] == 0 && r.2[5] == 0, &r);
            all.extend(s.on_acl(&from_kb(0x04, 5, &le(&[ours, 0]))));
            all.extend(s.on_acl(&from_kb(0x05, 6, &le(&[ours, 0, 0]))));
        }
    }
    all
}

const SPK: [u8; 6] = [0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F];

/// A frame from the speaker (handle 0x0C) on our channel `cid`.
fn from_spk(cid: u16, d: &[u8]) -> Vec<u8> {
    let mut l2 = (d.len() as u16).to_le_bytes().to_vec();
    l2.extend_from_slice(&cid.to_le_bytes());
    l2.extend_from_slice(d);
    let mut a = (0x000Cu16 | 0x2000).to_le_bytes().to_vec();
    a.extend_from_slice(&(l2.len() as u16).to_le_bytes());
    a.extend_from_slice(&l2);
    a
}
/// An L2CAP signalling packet from the speaker.
fn spk_sig(code: u8, id: u8, data: &[u8]) -> Vec<u8> {
    let mut s = vec![code, id];
    s.extend_from_slice(&(data.len() as u16).to_le_bytes());
    s.extend_from_slice(data);
    from_spk(1, &s)
}
/// What we sent on the speaker's channel `theirs`: each frame's payload.
fn to_chan(a: &[Action], theirs: u16) -> Vec<Vec<u8>> {
    a.iter().filter_map(|x| if let Action::Acl(d) = x { Some(d.clone()) } else { None }).filter(|d| u16::from_le_bytes([d[6], d[7]]) == theirs).map(|d| d[8..].to_vec()).collect()
}

/// Bluetooth sound, against a pretend speaker: pairing, the arrangement led by us and by
/// the speaker, packets of sound, an adapter with no room, a speaker that waits to be asked.
fn sound_tests() {
    let mut s = Stack::new(None);
    let mut a = s.start();
    while let Some(op) = cmds(&a).first().copied() {
        // Read Buffer Size answers: packets of up to 1021 bytes, room for 8.
        a = if op == 0x1005 { s.on_event(&ev(0x0E, &[1, 0x05, 0x10, 0, 0xFD, 0x03, 64, 8, 0, 1, 0])) } else { s.on_event(&done(op)) };
    }
    s.search();
    let mut r = vec![1u8];
    r.extend_from_slice(&SPK);
    r.extend_from_slice(&[1, 0, 0x04, 0x04, 0x24, 0x34, 0x12, 0xC0]); // class 0x240404: headphones
    r.extend_from_slice(&[13, 0x09]);
    r.extend_from_slice(b"Test Speaker");
    r.resize(255, 0);
    s.on_event(&ev(0x2F, &r));
    s.on_event(&ev(0x01, &[0]));
    check("sound: the speaker found as one", s.status.found.len() == 1 && bt::is_audio(s.status.found[0].class) && bt::kind(s.status.found[0].class) == "Headphones or speaker", &s.status.found);
    s.pair(SPK);
    let mut cc = vec![0u8, 0x0C, 0x00];
    cc.extend_from_slice(&SPK);
    cc.extend_from_slice(&[1, 0]);
    s.on_event(&ev(0x03, &cc));
    s.on_event(&ev(0x17, &SPK));
    s.on_event(&ev(0x31, &SPK));
    let a = s.on_event(&ev(0x33, &[SPK.to_vec(), vec![0, 0, 0, 0]].concat()));
    check("sound: \"just works\" pairing confirmed", cmds(&a) == vec![0x042C], cmds(&a));
    let mut lk = SPK.to_vec();
    lk.extend_from_slice(&[0xCD; 16]);
    lk.push(4);
    s.on_event(&ev(0x18, &lk));
    s.on_event(&ev(0x06, &[0, 0x0C, 0]));
    let a = s.on_event(&ev(0x08, &[0, 0x0C, 0, 1]));
    let g = sigs(&a);
    check("sound: the arranging channel asked for (PSM 25), not a keyboard's", g.len() == 1 && g[0].0 == 0x02 && g[0].2[..2] == [0x19, 0], &g);
    let ours_sig = u16::from_le_bytes([g[0].2[2], g[0].2[3]]);
    // The speaker accepts (its channel 0x50), both sides configure (it takes 672 bytes).
    s.on_acl(&spk_sig(0x03, g[0].1, &le(&[0x50, ours_sig, 0, 0])));
    s.on_acl(&spk_sig(0x04, 1, &[le(&[ours_sig, 0]), vec![1, 2, 0xA0, 0x02]].concat()));
    let a = s.on_acl(&spk_sig(0x05, 2, &le(&[ours_sig, 0, 0])));
    let d = to_chan(&a, 0x50);
    check("sound: we ask what it has (DISCOVER)", d.len() == 1 && d[0] == vec![0x10, 0x01], &d);
    // It has an end point that's a source (not for us) and an audio sink, number 5.
    let a = s.on_acl(&from_spk(ours_sig, &[0x12, 0x01, 3 << 2, 0x00, 5 << 2, 0x08]));
    let d = to_chan(&a, 0x50);
    check("sound: its sink's capabilities asked for", d.len() == 1 && d[0] == vec![0x20, 0x02, 5 << 2], &d);
    // Capabilities: its own channel for sound, SBC (every rate and mode, bit budget 2 to 53).
    let a = s.on_acl(&from_spk(ours_sig, &[0x22, 0x02, 1, 0, 7, 6, 0, 0, 0xFF, 0xFF, 2, 53]));
    let d = to_chan(&a, 0x50);
    check("sound: 48 kHz joint stereo chosen, budget 51", d.len() == 1 && d[0] == vec![0x30, 0x03, 5 << 2, 1 << 2, 1, 0, 7, 6, 0, 0, 0x11, 0x15, 2, 51], &d);
    let a = s.on_acl(&from_spk(ours_sig, &[0x32, 0x03]));
    let d = to_chan(&a, 0x50);
    check("sound: OPEN", d.len() == 1 && d[0] == vec![0x40, 0x06, 5 << 2], &d);
    let a = s.on_acl(&from_spk(ours_sig, &[0x42, 0x06]));
    let g = sigs(&a);
    check("sound: the channel for the sound asked for", g.len() == 1 && g[0].0 == 0x02 && g[0].2[..2] == [0x19, 0], &g);
    let ours_media = u16::from_le_bytes([g[0].2[2], g[0].2[3]]);
    check("sound: not offered before its channel is open", s.status.audio.is_empty() && s.audio_format().is_none(), &s.status.audio);
    s.on_acl(&spk_sig(0x03, g[0].1, &le(&[0x51, ours_media, 0, 0])));
    s.on_acl(&spk_sig(0x04, 3, &[le(&[ours_media, 0]), vec![1, 2, 0x7F, 0x03]].concat())); // it takes 895 bytes
    s.on_acl(&spk_sig(0x05, 4, &le(&[ours_media, 0, 0])));
    check("sound: set up, listed for Settings > Sound, pairing over", s.status.audio == vec![(SPK, String::from("Test Speaker"))] && s.status.pairing.is_none() && s.status.known.iter().any(|k| k.0 == SPK && k.2), &s.status);
    // 895 bytes a packet: 13 of headers and seven 115-byte frames (896 frames of sound).
    check("sound: 48 kHz, seven frames a packet", s.audio_format() == Some((48_000, 896)), s.audio_format());
    check("sound: nothing sent before it starts", s.audio_packet(&vec![0i16; 896 * 2]).is_empty(), ());
    let a = s.audio_run(true);
    let d = to_chan(&a, 0x50);
    check("sound: START", d.len() == 1 && d[0] == vec![0x50, 0x07, 5 << 2], &d);
    s.on_acl(&from_spk(ours_sig, &[0x52, 0x07]));
    check("sound: streaming", s.audio_streaming(), ());
    // A packet: a tone on the left, silence on the right.
    let pcm: Vec<i16> = (0..896).flat_map(|i| [((i as f32 * 0.13).sin() * 12000.0) as i16, 0]).collect();
    let a = s.audio_packet(&pcm);
    let d = to_chan(&a, 0x51);
    let ok = d.len() == 1 && d[0].len() == 13 + 7 * 115 && d[0][..2] == [0x80, 0x60] && d[0][2..4] == [0, 0] && d[0][4..8] == [0, 0, 0, 0] && d[0][12] == 7 && (0..7).all(|k| d[0][13 + k * 115] == 0x9C && d[0][14 + k * 115] == 0xFD && d[0][15 + k * 115] == 51);
    check("sound: a packet of seven SBC frames behind an RTP header", ok, d.first().map(|x| (x.len(), x[..16].to_vec())));
    let a = s.audio_packet(&pcm);
    let d = to_chan(&a, 0x51);
    check("sound: the next packet counts on (number 1, time 896)", d.len() == 1 && d[0][2..4] == [0, 1] && d[0][4..8] == [0, 0, 0x03, 0x80], d.first().map(|x| x[..12].to_vec()));
    // The adapter had room for 8; one slot is kept for other traffic.
    let mut sent = 2;
    while !s.audio_packet(&pcm).is_empty() {
        sent += 1;
    }
    check("sound: an adapter with no room gets no more (sound is skipped)", sent == 7, sent);
    s.on_event(&ev(0x13, &[1, 0x0C, 0, 5, 0]));
    check("sound: room again when the adapter says packets went", !s.audio_packet(&pcm).is_empty(), ());
    let a = s.audio_run(false);
    let d = to_chan(&a, 0x50);
    check("sound: SUSPEND when nothing plays", d.len() == 1 && d[0] == vec![0x60, 0x09, 5 << 2] && !s.audio_streaming(), &d);
    // Switched off.
    s.on_event(&ev(0x05, &[0, 0x0C, 0, 0x13]));
    check("sound: gone when the speaker is switched off", s.status.audio.is_empty() && s.audio_format().is_none(), &s.status.audio);

    // Switched on again: it connects, opens the arranging channel, and leads: 44.1 kHz.
    let mut cr = SPK.to_vec();
    cr.extend_from_slice(&[0x04, 0x04, 0x24, 1]);
    let a = s.on_event(&ev(0x04, &cr));
    check("sound: the known speaker's connection accepted", cmds(&a) == vec![0x0409], cmds(&a));
    s.on_event(&ev(0x03, &cc));
    let a = s.on_event(&ev(0x17, &SPK));
    check("sound: our key given", cmds(&a) == vec![0x040B], cmds(&a));
    let a = s.on_acl(&spk_sig(0x02, 7, &le(&[0x19, 0x60])));
    let rsp = sigs(&a).into_iter().find(|g| g.0 == 0x03).expect("connection response");
    let ours_sig = u16::from_le_bytes([rsp.2[0], rsp.2[1]]);
    check("sound: its arranging channel accepted", rsp.2[4] == 0 && rsp.2[5] == 0, &rsp);
    s.on_acl(&spk_sig(0x04, 8, &le(&[ours_sig, 0])));
    s.on_acl(&spk_sig(0x05, 9, &le(&[ours_sig, 0, 0])));
    let a = s.on_acl(&from_spk(ours_sig, &[0x70, 0x01]));
    let d = to_chan(&a, 0x60);
    check("sound: asked, we say what we are (one audio source)", d.len() == 1 && d[0] == vec![0x72, 0x01, 1 << 2, 0x00], &d);
    let a = s.on_acl(&from_spk(ours_sig, &[0x80, 0x0C, 1 << 2]));
    let d = to_chan(&a, 0x60);
    check("sound: our capabilities (SBC at 44.1 and 48 kHz)", d.len() == 1 && d[0] == vec![0x82, 0x0C, 1, 0, 7, 6, 0, 0, 0x31, 0x15, 2, 53], &d);
    // It chooses for us: 44.1 kHz joint stereo, budget up to 40.
    let a = s.on_acl(&from_spk(ours_sig, &[0x90, 0x03, 1 << 2, 6 << 2, 1, 0, 7, 6, 0, 0, 0x21, 0x15, 2, 40]));
    let d = to_chan(&a, 0x60);
    check("sound: its choice accepted", d.len() == 1 && d[0] == vec![0x92, 0x03], &d);
    let a = s.on_acl(&from_spk(ours_sig, &[0xA0, 0x06, 1 << 2]));
    check("sound: its OPEN accepted", to_chan(&a, 0x60) == vec![vec![0xA2, 0x06]], &a);
    let a = s.on_acl(&spk_sig(0x02, 10, &le(&[0x19, 0x61])));
    let rsp = sigs(&a).into_iter().find(|g| g.0 == 0x03).expect("connection response");
    let ours_media = u16::from_le_bytes([rsp.2[0], rsp.2[1]]);
    s.on_acl(&spk_sig(0x04, 11, &le(&[ours_media, 0])));
    s.on_acl(&spk_sig(0x05, 12, &le(&[ours_media, 0, 0])));
    // 672 bytes a packet (it didn't say): 13 + 7 frames of 4 + 1 + 8 + 16 * 40 / 8 = 93.
    check("sound: set up at 44.1 kHz with its budget", s.status.audio.len() == 1 && s.audio_format() == Some((44_100, 896)), (s.audio_format(), &s.status.audio));
    let a = s.audio_run(true);
    let d = to_chan(&a, 0x60);
    check("sound: we ask to start (its end point 6)", d.len() == 1 && d[0][1] == 0x07 && d[0][2] == 6 << 2, &d);
    s.on_acl(&from_spk(ours_sig, &[d[0][0] | 2, 0x07]));
    let a = s.audio_packet(&pcm);
    let d = to_chan(&a, 0x61);
    check("sound: frames at 44.1 kHz with a budget of 40", d.len() == 1 && d[0].len() == 13 + 7 * 93 && d[0][14] == 0xBD && d[0][15] == 40, d.first().map(|x| (x.len(), x[12..16].to_vec())));
    s.on_event(&ev(0x05, &[0, 0x0C, 0, 0x13]));

    // A speaker that connects, opens the channel and then waits: asked after a second.
    s.on_event(&ev(0x04, &cr));
    s.on_event(&ev(0x03, &cc));
    let a = s.on_acl(&spk_sig(0x02, 13, &le(&[0x19, 0x70])));
    let rsp = sigs(&a).into_iter().find(|g| g.0 == 0x03).expect("connection response");
    let ours_sig = u16::from_le_bytes([rsp.2[0], rsp.2[1]]);
    s.on_acl(&spk_sig(0x04, 14, &le(&[ours_sig, 0])));
    s.on_acl(&spk_sig(0x05, 15, &le(&[ours_sig, 0, 0])));
    let quiet = (0..99).all(|_| s.tick(10).is_empty());
    let a = s.tick(10);
    let d = to_chan(&a, 0x70);
    check("sound: a speaker that waits is asked after a second", quiet && d.len() == 1 && d[0][1] == 0x01 && d[0][0] & 3 == 0, &d);
    // It has no audio sink: said plainly.
    let a = s.on_acl(&from_spk(ours_sig, &[d[0][0] | 2, 0x01, 3 << 2, 0x00]));
    check("sound: a device with nothing to play through is refused kindly", a.is_empty() && s.status.message.as_deref() == Some("Test Speaker can't play Solon's sound: it has nothing to play sound through"), &s.status.message);

    // 48 kHz made 44.1 kHz: a steady tone stays a steady tone, with the right count of frames.
    let mut conv = bta2dp::To44::default();
    let mut at = 0usize;
    let mut out = Vec::new();
    for _ in 0..50 {
        out.extend(conv.convert(128, &mut |k| {
            let v: Vec<i16> = (at..at + k).flat_map(|i| { let x = ((i as f64) * 2.0 * std::f64::consts::PI * 1000.0 / 48000.0).sin() * 10000.0; [x as i16, x as i16] }).collect();
            at += k;
            v
        }));
    }
    let worst = out.chunks_exact(2).enumerate().skip(4).map(|(i, f)| (f[0] as f64 - ((i as f64) * 2.0 * std::f64::consts::PI * 1000.0 / 44100.0).sin() * 10000.0).abs()).fold(0.0, f64::max);
    check("48 kHz to 44.1 kHz: 6400 frames from 6966, a 1 kHz tone within 1%", out.len() == 12800 && (6964..=6968).contains(&at) && worst < 100.0, (out.len(), at, worst));
}

fn main() {
    // `bttest sbc <in.raw> <out.sbc> <rate> <bitpool>`: encode 16-bit stereo sound, to be
    // decoded by another SBC decoder (FFmpeg's) and compared.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("sbc") {
        let raw = std::fs::read(&args[2]).expect("input");
        let pcm: Vec<i16> = raw.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        let mut e = sbc::Encoder::new(args[4].parse().unwrap(), args[5].parse().unwrap());
        let mut out = Vec::new();
        for f in pcm.chunks_exact(sbc::FRAME * 2) {
            e.encode(f, &mut out);
        }
        std::fs::write(&args[3], &out).expect("output");
        println!("{} frames of {} bytes", pcm.len() / (sbc::FRAME * 2), e.frame_bytes());
        return;
    }
    sound_tests();
    let mut s = Stack::new(None);
    // Start: every set-up command, each sent when the one before is answered.
    let mut a = s.start();
    let mut sent = Vec::new();
    while let Some(op) = cmds(&a).first().copied() {
        sent.push(op);
        a = s.on_event(&done(op));
    }
    check("start-up commands (the last: LE events), then ready", s.status.ready && sent.first() == Some(&0x0C03) && sent.len() == 11 && sent[10] == 0x2001, &sent);
    let a = s.on_event(&ev(0x0E, &[1, 0x01, 0x10, 0, 6, 0, 0, 6, 15, 0, 0, 0]));
    let _ = a;
    // Search; the keyboard answers with its name in the extended inquiry data.
    let a = s.search();
    check("search: an inquiry, and LE scanning", cmds(&a) == vec![0x0401, 0x200B, 0x200C], cmds(&a));
    let mut r = vec![1u8];
    r.extend_from_slice(&KB);
    r.extend_from_slice(&[1, 0, 0x40, 0x25, 0x00, 0x34, 0x12, 0xC0]);
    r.extend_from_slice(&[14, 0x09]);
    r.extend_from_slice(b"Test Keyboard");
    r.resize(255, 0);
    s.on_event(&ev(0x2F, &r));
    s.on_event(&ev(0x01, &[0]));
    check("search: the keyboard found, by name", s.status.found.len() == 1 && s.status.found[0].name == "Test Keyboard" && bt::kind(s.status.found[0].class) == "Keyboard", &s.status.found);
    // Pair.
    let a = s.pair(KB);
    check("pair: connect", cmds(&a) == vec![0x0405], cmds(&a));
    let mut cc = vec![0u8, 0x0B, 0x00];
    cc.extend_from_slice(&KB);
    cc.extend_from_slice(&[1, 0]);
    let a = s.on_event(&ev(0x03, &cc));
    check("pair: connected, ask to authenticate", cmds(&a) == vec![0x0411], cmds(&a));
    let a = s.on_event(&ev(0x17, &KB));
    check("pair: no key yet", cmds(&a) == vec![0x040C], cmds(&a));
    let a = s.on_event(&ev(0x31, &KB));
    check("pair: our input and output (shows a number)", cmds(&a) == vec![0x042B], cmds(&a));
    let mut pk = KB.to_vec();
    pk.extend_from_slice(&123456u32.to_le_bytes());
    s.on_event(&ev(0x3B, &pk));
    check("pair: the number to type", s.status.pairing == Some((KB, Some(123456))) && s.status.message.as_deref() == Some("On Test Keyboard, type 123456 and press Enter"), &s.status);
    let mut lk = KB.to_vec();
    lk.extend_from_slice(&[0xAB; 16]);
    lk.push(4);
    let a = s.on_event(&ev(0x18, &lk));
    let saved = a.iter().find_map(|x| if let Action::Save(t) = x { Some(t.clone()) } else { None });
    check("pair: the key kept", saved.as_deref() == Some("11:22:33:44:55:66|002540|ABABABABABABABABABABABABABABABAB|Test Keyboard\n"), &saved);
    let a = s.on_event(&ev(0x06, &[0, 0x0B, 0]));
    check("pair: encrypt", cmds(&a) == vec![0x0413], cmds(&a));
    let a = s.on_event(&ev(0x08, &[0, 0x0B, 0, 1]));
    let g = sigs(&a);
    check("pair: open the control channel", g.len() == 1 && g[0].0 == 0x02 && g[0].2[..2] == [0x11, 0], &g);
    let all = channels(&mut s, true);
    let boot = all.iter().any(|x| matches!(x, Action::Acl(d) if d.len() == 9 && d[8] == 0x70));
    check("pair: both channels, then boot reports asked for", boot, &all);
    check("pair: connected", s.status.known == vec![(KB, String::from("Test Keyboard"), true)] && s.status.pairing.is_none(), &s.status);
    // A key: report 1 on the interrupt channel (ours is 0x41): Shift+A.
    let mut l2 = 10u16.to_le_bytes().to_vec();
    l2.extend_from_slice(&0x0041u16.to_le_bytes());
    l2.extend_from_slice(&[0xA1, 1, 0x02, 0, 4, 0, 0, 0, 0, 0]);
    let mut pkt = 0x200Bu16.to_le_bytes().to_vec();
    pkt.extend_from_slice(&(l2.len() as u16).to_le_bytes());
    pkt.extend_from_slice(&l2);
    let a = s.on_acl(&pkt);
    check("a key press arrives", a == vec![Action::Keys([0x02, 0, 4, 0, 0, 0, 0, 0])], &a);
    // Switched off, then on: it connects to us; we give the key; it opens the channels.
    s.on_event(&ev(0x05, &[0, 0x0B, 0, 0x13]));
    check("switched off: not connected", s.status.known[0].2 == false, &s.status.known);
    let mut cr = KB.to_vec();
    cr.extend_from_slice(&[0x40, 0x25, 0, 1]);
    let a = s.on_event(&ev(0x04, &cr));
    check("switched on: its connection accepted", cmds(&a) == vec![0x0409], cmds(&a));
    let a = s.on_event(&ev(0x03, &cc));
    check("reconnected: it authenticates, not us", cmds(&a).is_empty(), cmds(&a));
    let a = s.on_event(&ev(0x17, &KB));
    check("reconnected: our key given", cmds(&a) == vec![0x040B], cmds(&a));
    let all = channels(&mut s, false);
    let boot = all.iter().any(|x| matches!(x, Action::Acl(d) if d.len() == 9 && d[8] == 0x70));
    check("reconnected: channels open, boot reports asked for", boot && s.status.known[0].2, &s.status.known);
    // A stranger can't connect.
    let mut st = [9u8, 9, 9, 9, 9, 9].to_vec();
    st.extend_from_slice(&[0, 0, 0, 1]);
    let a = s.on_event(&ev(0x04, &st));
    check("an unknown device is turned away", cmds(&a) == vec![0x040A], cmds(&a));
    // Saved and read again.
    let s2 = Stack::new(saved.as_deref());
    check("the saved key reads back", s2.status.known.len() == 1 && s2.status.known[0].1 == "Test Keyboard", &s2.status.known);
    firmware_tests();
    le_tests();
    le_stack_tests();
    let bad = unsafe { BAD };
    println!("{}", if bad == 0 { String::from("all passed") } else { format!("{bad} failed") });
    std::process::exit(if bad == 0 { 0 } else { 1 });
}

/// A Command Complete event for `op` with these return parameters.
fn cc(op: u16, r: &[u8]) -> Vec<u8> {
    let mut p = vec![1, op as u8, (op >> 8) as u8];
    p.extend_from_slice(r);
    ev(0x0e, &p)
}

fn firmware_tests() {
    use btfw::{FwAction, Loader};
    let opcodes = |a: &[FwAction]| -> Vec<(u16, bool)> {
        a.iter().filter_map(|x| match x {
            FwAction::Command(c) => Some((u16::from_le_bytes([c[0], c[1]]), false)),
            FwAction::BulkCommand(c) => Some((u16::from_le_bytes([c[0], c[1]]), true)),
            _ => None,
        }).collect()
    };
    // Intel, the new (TLV) form: an AX210 in its bootloader.
    let mut l = Loader::new(0x8087);
    let a = l.start();
    check("intel: read version (with 0xff)", a == vec![FwAction::Command(vec![0x05, 0xfc, 1, 0xff])], &a);
    let mut tlv = vec![0u8];
    for (t, v) in [(0x10u8, 0x0041_0410u32.to_le_bytes().to_vec()), (0x11, 0x0041_0410u32.to_le_bytes().to_vec()), (0x12, 0x0017_0000u32.to_le_bytes().to_vec()), (0x1c, vec![1]), (0x2f, vec![0])] {
        tlv.push(t);
        tlv.push(v.len() as u8);
        tlv.extend_from_slice(&v);
    }
    let a = l.on_event(&cc(0xfc05, &tlv));
    // CNVi top: type 0x410, step 0 -> 0x4100 swapped = 0x0041.
    check("intel: the firmware's name from CNVi and CNVr", a == vec![FwAction::NeedFile("intel/ibt-0041-0041.sfi".into())], &a);
    // A pretend .sfi: RSA header (CSS version 1.0), ECDSA header (0x06, version 2.0), then
    // commands: Write Boot Params (boot address 0x12345678) and a NOP padding to 4 bytes.
    let mut sfi = vec![0u8; 644 + 320];
    sfi[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    sfi[644] = 0x06;
    sfi[652..656].copy_from_slice(&0x0002_0000u32.to_le_bytes());
    sfi.extend_from_slice(&[0x0e, 0xfc, 7, 0x78, 0x56, 0x34, 0x12, 1, 2, 3]); // 10 bytes
    sfi.extend_from_slice(&[0x3f, 0xfc, 3, 0, 0, 0]); // 6 bytes: 16 in all
    let mut big = vec![0x00, 0xfc, 249]; // a 252-byte command (3 + 249)
    big.extend(std::iter::repeat(0xAB).take(249));
    sfi.extend_from_slice(&big);
    let a = l.on_file("intel/ibt-0041-0041.sfi", Some(sfi));
    check("intel: the first secure-send piece goes on the bulk endpoint", opcodes(&a) == vec![(0xfc09, true)], &a);
    // RSA header: 128 + 256 + 256 bytes in 252-byte pieces = 1 + 2 + 2; then 16 bytes, 252 bytes.
    let mut n = 1;
    let mut boot = Vec::new();
    loop {
        let a = l.on_event(&cc(0xfc09, &[0]));
        if a.is_empty() { break; }
        n += a.len();
        boot = a;
    }
    check("intel: every piece sent, one at a time", n == 7, n);
    let _ = boot;
    let a = l.on_event(&ev(0xff, &[0x06, 0x00, 0x09, 0xfc, 0x00]));
    check("intel: download complete -> Intel reset with the boot address", a == vec![FwAction::Command(vec![0x01, 0xfc, 8, 0, 1, 0, 1, 0x78, 0x56, 0x34, 0x12])], &a);
    let a = l.on_event(&ev(0xff, &[0x02, 0x00]));
    check("intel: booted -> asks for the .ddc", a == vec![FwAction::NeedFile("intel/ibt-0041-0041.ddc".into())], &a);
    let a = l.on_file("intel/ibt-0041-0041.ddc", Some(vec![3, 0x01, 0x02, 0xAA, 2, 0x05, 0x06]));
    check("intel: the first DDC entry", a == vec![FwAction::Command(vec![0x8b, 0xfc, 4, 3, 0x01, 0x02, 0xAA])], &a);
    let a = l.on_event(&cc(0xfc8b, &[0]));
    check("intel: the second DDC entry", opcodes(&a) == vec![(0xfc8b, false)], &a);
    let a = l.on_event(&cc(0xfc8b, &[0]));
    check("intel: done", matches!(a.as_slice(), [FwAction::Done(_)]) && l.finished(), &a);

    // Intel, the old form: a 9560 (variant 0x11, revision 16, firmware revision 1).
    let mut l = Loader::new(0x8087);
    l.start();
    let a = l.on_event(&cc(0xfc05, &[0, 0x37, 0x11, 16, 0x06, 1, 0, 0, 0, 0]));
    check("intel 9560: ibt-17-16-1.sfi", a == vec![FwAction::NeedFile("intel/ibt-17-16-1.sfi".into())], &a);
    let mut l = Loader::new(0x8087);
    l.start();
    let a = l.on_event(&cc(0xfc05, &[0, 0x37, 0x11, 16, 0x23, 1, 0, 0, 0, 0]));
    check("intel: already running -> done", matches!(a.as_slice(), [FwAction::Done(_)]), &a);

    // Realtek RTL8761BU, ROM version 1: a version 1 patch file with two patches.
    let mut l = Loader::new(0x0bda);
    let a = l.start();
    check("realtek: read local version", opcodes(&a) == vec![(0x1001, false)], &a);
    let a = l.on_event(&cc(0x1001, &[0, 0x0a, 0x0b, 0x00, 0x0a, 0x5d, 0x00, 0x61, 0x87]));
    check("realtek: read ROM version", opcodes(&a) == vec![(0xfc6d, false)], &a);
    let a = l.on_event(&cc(0xfc6d, &[0, 1]));
    check("realtek: asks for rtl8761bu_fw.bin", a == vec![FwAction::NeedFile("rtl_bt/rtl8761bu_fw.bin".into())], &a);
    let mut fw = b"Realtech".to_vec();
    fw.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]); // firmware version
    fw.extend_from_slice(&2u16.to_le_bytes());
    fw.extend_from_slice(&1u16.to_le_bytes()); // chip ids 1, 2
    fw.extend_from_slice(&2u16.to_le_bytes());
    fw.extend_from_slice(&10u16.to_le_bytes()); // lengths
    fw.extend_from_slice(&300u16.to_le_bytes());
    let base = fw.len() + 8;
    fw.extend_from_slice(&(base as u32).to_le_bytes()); // offsets
    fw.extend_from_slice(&((base + 10) as u32).to_le_bytes());
    fw.extend(std::iter::repeat(0x11).take(10));
    fw.extend(std::iter::repeat(0x22).take(300));
    fw.extend_from_slice(&[0x01, 0x01, 0x00, 0xff, 0x51, 0x04, 0xfd, 0x77]); // project id, EOF, signature
    let patch = btfw::rtk_patch(&fw, 1).unwrap();
    check("realtek: the patch for ROM version 1 (chip id 2), its last 4 bytes the version", patch.len() == 300 && patch[0] == 0x22 && patch[296..] == [0xDE, 0xAD, 0xBE, 0xEF], patch.len());
    let a = l.on_file("rtl_bt/rtl8761bu_fw.bin", Some(fw));
    check("realtek: asks for the config", a == vec![FwAction::NeedFile("rtl_bt/rtl8761bu_config.bin".into())], &a);
    let a = l.on_file("rtl_bt/rtl8761bu_config.bin", Some(vec![0x55; 30]));
    check("realtek: the first piece (index 0, 252 bytes)", matches!(a.as_slice(), [FwAction::Command(c)] if c[0] == 0x20 && c[1] == 0xfc && c[2] == 253 && c[3] == 0), &a);
    let a = l.on_event(&cc(0xfc20, &[0, 0]));
    check("realtek: the last piece is marked (index 0x81), 78 bytes", matches!(a.as_slice(), [FwAction::Command(c)] if c[3] == 0x81 && c[2] == 79), &a);
    let a = l.on_event(&cc(0xfc20, &[0, 0x81]));
    check("realtek: done", matches!(a.as_slice(), [FwAction::Done(_)]), &a);
    let mut l = Loader::new(0x0bda);
    l.start();
    let a = l.on_event(&cc(0x1001, &[0, 0x0a, 0x0b, 0x00, 0x0a, 0x0f, 0x00, 0x61, 0x87]));
    check("realtek ids, but a Broadcom chip: nothing to do", matches!(a.as_slice(), [FwAction::Done(_)]), &a);
}

/// A value written most significant byte first (as the specification prints them), as sent.
fn hex_le(h: &str) -> Vec<u8> {
    let mut v: Vec<u8> = (0..h.len() / 2).map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap()).collect();
    v.reverse();
    v
}

fn le_tests() {
    use btle::*;
    // FIPS 197, appendix C.1.
    let key: [u8; 16] = core::array::from_fn(|i| i as u8);
    let pt: [u8; 16] = core::array::from_fn(|i| (i * 0x11) as u8);
    let ct = aes128(&key, &pt);
    check("AES-128 (FIPS 197 example)", ct == [0x69, 0xc4, 0xe0, 0xd8, 0x6a, 0x7b, 0x04, 0x30, 0xd8, 0xcd, 0xb7, 0x80, 0x70, 0xb4, 0xc5, 0x5a], ct);
    // Bluetooth core specification, Vol 3 Part H, the c1 and s1 examples.
    let a16 = |h: &str| -> [u8; 16] { hex_le(h).try_into().unwrap() };
    let a7 = |h: &str| -> [u8; 7] { hex_le(h).try_into().unwrap() };
    let a6 = |h: &str| -> [u8; 6] { hex_le(h).try_into().unwrap() };
    let k = [0u8; 16];
    let r = a16("5783D52156AD6F0E6388274EC6702EE0");
    let c = c1(&k, &r, &a7("07071000000101"), &a7("05000800000302"), 1, &a6("A1A2A3A4A5A6"), 0, &a6("B1B2B3B4B5B6"));
    check("c1 (the specification's example)", c.to_vec() == hex_le("1E1E3FEF878988EAD2A74DC5BEF13B86"), c);
    let st = s1(&k, &a16("000F0E0D0C0B0A091122334455667788"), &a16("010203040506070899AABBCCDDEEFF00"));
    check("s1 (the specification's example)", st.to_vec() == hex_le("9A1FE1F0E8B0F49B5B4216AE796DA062"), st);

    // An advertisement: flags, the HID service, appearance mouse, a name.
    let adv = [2, 0x01, 0x06, 3, 0x03, 0x12, 0x18, 3, 0x19, 0xC2, 0x03, 9, 0x09, b'B', b'L', b'E', b' ', b'M', b'o', b'u', b's'];
    let (name, look, hid) = parse_adv(&adv);
    check("advertisement: name, mouse, HID service", name.as_deref() == Some("BLE Mous") && look == Some(0x03C2) && hid, (name, look, hid));

    // Pairing with a pretend mouse (no input or output: Just Works), the device's side worked
    // out with the same functions.
    let ours = [1, 2, 3, 4, 5, 6];
    let peer = [0x10, 0x20, 0x30, 0x40, 0x50, 0x60];
    let mut n = 7u64;
    let mut rnd = || { n = n.wrapping_mul(6364136223846793005).wrapping_add(1); n };
    let (mut p, req) = Pairing::new(ours, 0, peer, &mut rnd);
    check("pairing request: display only, bonding with MITM", req == vec![0x01, 0x00, 0x00, 0x05, 16, 0x00, 0x01], &req);
    let pres = [0x02, 0x03, 0x00, 0x01, 16, 0x00, 0x01];
    let out = p.on_smp(&pres, &mut rnd);
    let mconfirm = match out.as_slice() { [SmpOut::Send(c)] if c[0] == 0x03 => c[1..].to_vec(), o => { check("pairing: Just Works confirm", false, o); return; } };
    // The device: its random and confirm (TK 0).
    let srand = [0x5Au8; 16];
    let preq7: [u8; 7] = req.clone().try_into().unwrap();
    let sconfirm = c1(&[0; 16], &srand, &preq7, &pres, 0, &ours, 0, &peer);
    let mut sc = vec![0x03];
    sc.extend_from_slice(&sconfirm);
    let out = p.on_smp(&sc, &mut rnd);
    let mrand = match out.as_slice() { [SmpOut::Send(r)] if r[0] == 0x04 => r[1..].to_vec(), o => { check("pairing: our random", false, o); return; } };
    let mrand16: [u8; 16] = mrand.clone().try_into().unwrap();
    check("pairing: our confirm checks out on the device's side", c1(&[0; 16], &mrand16, &preq7, &pres, 0, &ours, 0, &peer).to_vec() == mconfirm, &mconfirm);
    let mut sr = vec![0x04];
    sr.extend_from_slice(&srand);
    let out = p.on_smp(&sr, &mut rnd);
    let stk = s1(&[0; 16], &srand, &mrand16);
    check("pairing: encryption with the short-term key", out == vec![SmpOut::Encrypt(stk)], &out);
    let mut ei = vec![0x06];
    ei.extend_from_slice(&[0xAB; 16]);
    p.on_smp(&ei, &mut rnd);
    let out = p.on_smp(&[0x07, 0x34, 0x12, 1, 2, 3, 4, 5, 6, 7, 8], &mut rnd);
    check("pairing: the long-term key kept", out == vec![SmpOut::Keys([0xAB; 16], 0x1234, [1, 2, 3, 4, 5, 6, 7, 8])], &out);
    // A keyboard (keyboard only, MITM): a passkey to type.
    let (mut p, _) = Pairing::new(ours, 0, peer, &mut rnd);
    let out = p.on_smp(&[0x02, 0x02, 0x00, 0x05, 16, 0x00, 0x01], &mut rnd);
    check("pairing a keyboard: a passkey to type", matches!(out.as_slice(), [SmpOut::Passkey(pk), SmpOut::Send(_)] if *pk < 1_000_000), &out);

    // HID over GATT with a pretend mouse: service 0x0010-0x0020; Protocol Mode at 0x0012 (value
    // 0x0013), Boot Mouse Input at 0x0014 (value 0x0015, CCCD 0x0016), Report Map at 0x0017.
    let (mut g, first) = Gatt::new();
    check("gatt: find the HID service", first == vec![0x06, 0x01, 0x00, 0xFF, 0xFF, 0x00, 0x28, 0x12, 0x18], &first);
    let out = g.on_att(&[0x07, 0x10, 0x00, 0x20, 0x00]);
    check("gatt: read its characteristics", out == vec![GattOut::Send(vec![0x08, 0x10, 0x00, 0x20, 0x00, 0x03, 0x28])], &out);
    let out = g.on_att(&[0x09, 7, 0x12, 0x00, 0x06, 0x13, 0x00, 0x4E, 0x2A, 0x14, 0x00, 0x12, 0x15, 0x00, 0x33, 0x2A, 0x17, 0x00, 0x02, 0x18, 0x00, 0x4B, 0x2A]);
    check("gatt: on to the rest", out == vec![GattOut::Send(vec![0x08, 0x18, 0x00, 0x20, 0x00, 0x03, 0x28])], &out);
    let out = g.on_att(&[0x01, 0x08, 0x18, 0x00, 0x0A]);
    check("gatt: boot protocol, then look for the mouse report's switch", out == vec![GattOut::Send(vec![0x52, 0x13, 0x00, 0x00]), GattOut::Send(vec![0x04, 0x16, 0x00, 0x16, 0x00])], &out);
    let out = g.on_att(&[0x05, 0x01, 0x16, 0x00, 0x02, 0x29]);
    check("gatt: notifications on", out == vec![GattOut::Send(vec![0x12, 0x16, 0x00, 0x01, 0x00])], &out);
    let out = g.on_att(&[0x13]);
    check("gatt: ready", out == vec![GattOut::Ready], &out);
    let out = g.on_att(&[0x1B, 0x15, 0x00, 0x01, 0x05, 0xFD, 0x01]);
    check("gatt: a mouse report (left button, right 5, up 3, wheel 1)", out == vec![GattOut::Mouse(1, 5, -3, 1)], &out);
}

/// The fixed-channel payloads (cid, data) in the ACL packets.
fn le_pdus(a: &[Action]) -> Vec<(u16, Vec<u8>)> {
    a.iter().filter_map(|x| if let Action::Acl(d) = x { Some((u16::from_le_bytes([d[6], d[7]]), d[8..].to_vec())) } else { None }).collect()
}

/// An ACL packet from the device on handle 0x40, fixed channel `cid`.
fn le_in(cid: u16, d: &[u8]) -> Vec<u8> {
    let mut v = vec![0x40, 0x20];
    v.extend_from_slice(&((d.len() + 4) as u16).to_le_bytes());
    v.extend_from_slice(&(d.len() as u16).to_le_bytes());
    v.extend_from_slice(&cid.to_le_bytes());
    v.extend_from_slice(d);
    v
}

fn le_stack_tests() {
    use btle::c1;
    let mouse: [u8; 6] = [0x10, 0x20, 0x30, 0x40, 0x50, 0x60];
    let mut s = Stack::new(None);
    let mut a = s.start();
    while let Some(op) = cmds(&a).first().copied() {
        a = s.on_event(&done(op));
    }
    s.search();
    // An advertisement: the HID service, appearance mouse, a name.
    let adv = [2u8, 0x01, 0x06, 3, 0x03, 0x12, 0x18, 3, 0x19, 0xC2, 0x03, 6, 0x09, b'M', b'o', b'u', b's', b'e'];
    let mut rep = vec![0x02, 1, 0x00, 0x00];
    rep.extend_from_slice(&mouse);
    rep.push(adv.len() as u8);
    rep.extend_from_slice(&adv);
    rep.push(0xC0); // RSSI
    s.on_event(&ev(0x3E, &rep));
    check("LE: the mouse found by its advertisement", s.status.found.iter().any(|f| f.addr == mouse && f.le == Some(0) && f.name == "Mouse" && bt::kind(f.class) == "Mouse"), &s.status.found);
    let a = s.pair(mouse);
    check("LE: pair -> scanning off, LE Create Connection", cmds(&a).ends_with(&[0x200C, 0x200D]), cmds(&a));
    let mut cc = vec![0x01, 0x00, 0x40, 0x00, 0x00, 0x00];
    cc.extend_from_slice(&mouse);
    cc.extend_from_slice(&[0x18, 0, 0, 0, 0xF4, 0x01, 0]);
    let a = s.on_event(&ev(0x3E, &cc));
    let pdus = le_pdus(&a);
    check("LE: connected -> Pairing Request on channel 6", pdus.len() == 1 && pdus[0].0 == 6 && pdus[0].1[0] == 0x01, &pdus);
    let preq: [u8; 7] = pdus[0].1.clone().try_into().unwrap();
    // The mouse: no input or output (Just Works).
    let pres = [0x02, 0x03, 0x00, 0x01, 16, 0x00, 0x01];
    let a = s.on_acl(&le_in(6, &pres));
    let mconfirm = le_pdus(&a)[0].1[1..].to_vec();
    let srand = [0x77u8; 16];
    let ours = [0u8; 6];
    let mut sc = vec![0x03];
    sc.extend_from_slice(&c1(&[0; 16], &srand, &preq, &pres, 0, &ours, 0, &mouse));
    let a = s.on_acl(&le_in(6, &sc));
    let mrand: [u8; 16] = le_pdus(&a)[0].1[1..].try_into().unwrap();
    check("LE: our confirm is right", c1(&[0; 16], &mrand, &preq, &pres, 0, &ours, 0, &mouse).to_vec() == mconfirm, &mconfirm);
    let mut sr = vec![0x04];
    sr.extend_from_slice(&srand);
    let a = s.on_acl(&le_in(6, &sr));
    check("LE: encryption started with the short-term key", cmds(&a) == vec![0x2019], cmds(&a));
    s.on_event(&ev(0x08, &[0, 0x40, 0x00, 1]));
    let mut ei = vec![0x06];
    ei.extend_from_slice(&[0xCD; 16]);
    s.on_acl(&le_in(6, &ei));
    let a = s.on_acl(&le_in(6, &[0x07, 0x22, 0x11, 1, 2, 3, 4, 5, 6, 7, 8]));
    let saved = a.iter().find_map(|x| if let Action::Save(t) = x { Some(t.clone()) } else { None });
    check("LE: the keys kept (saved)", saved.as_deref().is_some_and(|t| t.starts_with("LE|60:50:40:30:20:10|000580|0|CDCD")), &saved);
    let pdus = le_pdus(&a);
    check("LE: then the HID service looked for", pdus.iter().any(|p| p.0 == 4 && p.1[0] == 0x06), &pdus);
    // The service and its boot mouse report, as in le_tests.
    s.on_acl(&le_in(4, &[0x07, 0x10, 0x00, 0x20, 0x00]));
    s.on_acl(&le_in(4, &[0x09, 7, 0x12, 0x00, 0x06, 0x13, 0x00, 0x4E, 0x2A, 0x14, 0x00, 0x12, 0x15, 0x00, 0x33, 0x2A]));
    s.on_acl(&le_in(4, &[0x01, 0x08, 0x15, 0x00, 0x0A]));
    s.on_acl(&le_in(4, &[0x05, 0x01, 0x16, 0x00, 0x02, 0x29]));
    s.on_acl(&le_in(4, &[0x13]));
    check("LE: ready, shown as connected", s.status.known.iter().any(|k| k.0 == mouse && k.2) && s.status.pairing.is_none(), (&s.status.known, &s.status.message));
    let a = s.on_acl(&le_in(4, &[0x1B, 0x15, 0x00, 0x02, 0x00, 0x04]));
    check("LE: a report moves the pointer (right button, down 4)", a == vec![Action::Mouse(2, 0, 4, 0)], &a);
    // Switched off and on again: from the saved keys.
    let mut s = Stack::new(saved.as_deref());
    let mut a = s.start();
    let mut last = Vec::new();
    while let Some(op) = cmds(&a).first().copied() {
        a = s.on_event(&done(op));
        if !a.is_empty() { last = a.clone(); }
    }
    check("LE reconnecting: the filter list, then LE Create Connection from it", cmds(&last) == vec![0x2010, 0x2011, 0x200D], cmds(&last));
    let a = s.on_event(&ev(0x3E, &cc));
    check("LE reconnecting: encryption with the long-term key", cmds(&a) == vec![0x2019], cmds(&a));
    let a = s.on_event(&ev(0x08, &[0, 0x40, 0x00, 1]));
    check("LE reconnecting: then the HID service again", le_pdus(&a).iter().any(|p| p.0 == 4), &a);
}
