//! bttest: Solon's Bluetooth stack (src/bt.rs) against a pretend adapter and keyboard: start,
//! search, pair (with a number typed on the keyboard), open the HID channels, a key press;
//! then the keyboard reconnecting by itself after being switched off and on.
//!
//! Usage: cargo run --release --target <this computer>

extern crate alloc;

#[path = "../../../src/bt.rs"]
#[allow(dead_code)]
mod bt;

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

fn main() {
    let mut s = Stack::new(None);
    // Start: every set-up command, each sent when the one before is answered.
    let mut a = s.start();
    let mut sent = Vec::new();
    while let Some(op) = cmds(&a).first().copied() {
        sent.push(op);
        a = s.on_event(&done(op));
    }
    check("start-up commands, then ready", s.status.ready && sent.first() == Some(&0x0C03) && sent.len() == 9, &sent);
    let a = s.on_event(&ev(0x0E, &[1, 0x01, 0x10, 0, 6, 0, 0, 6, 15, 0, 0, 0]));
    let _ = a;
    // Search; the keyboard answers with its name in the extended inquiry data.
    let a = s.search();
    check("search: an inquiry", cmds(&a) == vec![0x0401], cmds(&a));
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
    let bad = unsafe { BAD };
    println!("{}", if bad == 0 { String::from("all passed") } else { format!("{bad} failed") });
    std::process::exit(if bad == 0 { 0 } else { 1 });
}
