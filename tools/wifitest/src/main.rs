//! wifitest: Theos's Wi-Fi station (src/wifi), on another computer.
//!
//! First the cryptography against the standards' own test vectors (SHA-1, HMAC, WPA's
//! password-to-key, 802.11's PRF, AES, key wrap, CCMP); then, with `house`, the whole thing
//! against a real access point: hostapd on Linux's simulated radio in the house's virtual
//! machine (tools/nettest/house.py wifi), reached through tools/wifitest/medium.py. There
//! the station looks for networks, is turned away with a wrong password, joins with the
//! right one, gets an address by DHCP and finds the printer over the encrypted network
//! (Theos's own local network, src/net, on top), prints to it, and lives through the access
//! point changing its group key.
//!
//! Usage: cargo run --release --target <this computer> [-- house [port]]

extern crate alloc;

#[path = "../../../src/math/aes.rs"]
#[allow(dead_code)]
pub mod math_aes;
/// (What the Wi-Fi code reaches as `crate::math::aes`.)
mod math {
    pub use super::math_aes as aes;
}
#[path = "../../../src/net/mod.rs"]
#[allow(dead_code)]
mod net;
#[path = "../../../src/wifi/mod.rs"]
#[allow(dead_code)]
mod wifi;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::OnceLock;
use std::time::Instant;

use wifi::crypto;
use wifi::frame::{self, Bss, Mac, Security};
use wifi::{Phase, Problem, Radio};

static mut BAD: u32 = 0;
static mut CHECKS: u32 = 0;

fn check(name: &str, ok: bool, detail: impl std::fmt::Debug) {
    unsafe { CHECKS += 1 };
    if ok {
        println!("ok    {}", name);
    } else {
        unsafe { BAD += 1 };
        println!("FAIL  {}: {:?}", name, detail);
    }
}

fn hex(s: &str) -> Vec<u8> {
    let s: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    (0..s.len() / 2).map(|k| u8::from_str_radix(&s[k * 2..k * 2 + 2], 16).unwrap()).collect()
}

fn vectors() {
    check("SHA-1 of \"abc\" (FIPS 180)", crypto::sha1(b"abc").to_vec() == hex("a9993e36 4706816a ba3e2571 7850c26c 9cd0d89d"), ());
    let long = vec![b'a'; 1_000_000];
    check("SHA-1 of a million a's", crypto::sha1(&long).to_vec() == hex("34aa973c d4c4daa4 f61eeb2b dbad2731 6534016f"), ());
    check("HMAC-SHA-1 (RFC 2202, case 1)", crypto::hmac_sha1(&[0x0b; 20], &[b"Hi There"]).to_vec() == hex("b617318655057264e28bc0b6fb378c8ef146be00"), ());
    check("HMAC-SHA-1 with a key longer than a block (RFC 2202, case 6)", crypto::hmac_sha1(&[0xaa; 80], &[b"Test Using Larger Than Block-Size Key - Hash Key First"]).to_vec() == hex("aa4ae5e15272d00e95705637ce8a3b55ed402112"), ());
    check("WPA key from \"password\" on \"IEEE\" (802.11i)", crypto::wpa_psk("password", b"IEEE").to_vec() == hex("f42c6fc52df0ebef9ebb4b90b38a5f902e83fe1b135a70e23aed762e9710a12e"), ());
    check("WPA key from \"ThisIsAPassword\" on \"ThisIsASSID\" (802.11i)", crypto::wpa_psk("ThisIsAPassword", b"ThisIsASSID").to_vec() == hex("0dc0d6eb90555ed6419756b9a15ec3e3209b63df707dd508d14581f8982721af"), ());
    check("802.11's PRF-512 (802.11i)", crypto::prf(&[0x0b; 20], b"prefix", b"Hi There", 64) == hex("bcd4c650b30b9684951829e0d75f9d54b862175ed9f00606e17d8da35402ffee75df78c3d31e0f889f012120c0862beb67753e7439ae242edb8373698356cf5a"), ());
    let aes = crypto::Aes::new(&hex("000102030405060708090a0b0c0d0e0f"));
    let mut b: [u8; 16] = hex("00112233445566778899aabbccddeeff").try_into().unwrap();
    aes.encrypt(&mut b);
    let enc = b;
    aes.decrypt(&mut b);
    check("AES-128 one block there and back (FIPS 197)", enc.to_vec() == hex("69c4e0d86a7b0430d8cdb78070b4c55a") && b.to_vec() == hex("00112233445566778899aabbccddeeff"), enc);
    let kek: [u8; 16] = hex("000102030405060708090A0B0C0D0E0F").try_into().unwrap();
    let wrapped = crypto::aes_wrap(&kek, &hex("00112233445566778899AABBCCDDEEFF"));
    check("AES key wrap and unwrap (RFC 3394, 4.1)", wrapped == hex("1FA68B0A8112B447AEF34BD8FB5A7B829D3E862371D2CFE5") && crypto::aes_unwrap(&kek, &wrapped) == Some(hex("00112233445566778899AABBCCDDEEFF")), &wrapped);
    let mut bad = wrapped.clone();
    bad[10] ^= 1;
    check("a damaged wrapping is refused", crypto::aes_unwrap(&kek, &bad).is_none(), ());
    // CCMP (IEEE 802.11-2012, M.6.4).
    let tk = crypto::Aes::new(&hex("c97c1f67ce371185514a8a19f2bdd52f"));
    let hdr = hex("0848c32c0fd2e128a57c5030f1844408abaea5b8fcba8033");
    let plain = hex("f8ba1a55d02f85ae967bb62fb6cda8eb7e78a050");
    let out = crypto::ccmp_encrypt(&tk, &hdr, &plain, 0xB5039776E70C, 0);
    let want = hex("0848c32c0fd2e128a57c5030f1844408abaea5b8fcba80330ce7002076 9703b5f3d0a2fe9a3dbf2342a643e43246e80c3c04d01978 45ce0b16f97623");
    check("CCMP encrypts a frame as the standard's example does", out == want, (out.len(), &out[24..]));
    check("CCMP decrypts it back, and its packet number", crypto::ccmp_decrypt(&tk, &want, 24) == Some(plain.clone()) && crypto::ccmp_pn(&want, 24) == Some((0xB5039776E70C, 0)), ());
    let mut tampered = want.clone();
    tampered[30] ^= 0x80;
    check("CCMP refuses a frame changed on the way", crypto::ccmp_decrypt(&tk, &tampered, 24).is_none(), ());
    // A QoS data frame with a priority: there and back.
    let qhdr = hex("88410001 0200000000aa 020000000bbb 020000000ccc 1000 0500");
    let body = b"hello printer".to_vec();
    let q = crypto::ccmp_encrypt(&tk, &qhdr, &body, 77, 1);
    check("CCMP with a QoS header and key index 1, there and back", crypto::ccmp_decrypt(&tk, &q, 26) == Some(body) && crypto::ccmp_pn(&q, 26) == Some((77, 1)), ());
}

/// A beacon as an access point would send it.
fn beacon(bssid: Mac, ssid: &[u8], channel: u8, rsn: Option<&[u8]>, privacy: bool) -> Vec<u8> {
    let mut f = vec![0x80, 0, 0, 0];
    f.extend_from_slice(&[0xFF; 6]);
    f.extend_from_slice(&bssid);
    f.extend_from_slice(&bssid);
    f.extend_from_slice(&[0x10, 0]);
    f.extend_from_slice(&123456789u64.to_le_bytes());
    f.extend_from_slice(&100u16.to_le_bytes());
    f.extend_from_slice(&(0x0401u16 | if privacy { 0x10 } else { 0 }).to_le_bytes());
    f.extend_from_slice(&[0, ssid.len() as u8]);
    f.extend_from_slice(ssid);
    f.extend_from_slice(&[1, 4, 0x82, 0x84, 0x8b, 0x96, 3, 1, channel, 5, 4, 0, 3, 0, 0]);
    if let Some(r) = rsn {
        f.extend_from_slice(&[48, r.len() as u8]);
        f.extend_from_slice(r);
    }
    f
}

fn frames() {
    let ap: Mac = [0x60, 0x29, 0xd5, 1, 2, 3];
    let wpa2 = &frame::our_rsn(false)[2..];
    let b = frame::parse_bss(&beacon(ap, b"Home Wi-Fi", 6, Some(wpa2), true), 1, -55, 0).unwrap();
    check("a WPA2 network's beacon: name, channel, security, DTIM", b.name() == "Home Wi-Fi" && b.channel == 6 && b.security == Security::Wpa2Psk { group_tkip: false } && b.dtim_period == 3 && b.tsf == 123456789 && b.beacon_interval == 100, &b);
    let sae = hex("0100 000fac04 0100 000fac04 0100 000fac08 c000");
    let ent = hex("0100 000fac04 0100 000fac04 0100 000fac01 0000");
    let mixed = hex("0100 000fac02 0200 000fac04 000fac02 0100 000fac02 0000");
    let kinds: Vec<Security> = [Some(&sae[..]), Some(&ent[..]), Some(&mixed[..]), None].iter().map(|r| frame::parse_bss(&beacon(ap, b"x", 1, *r, true), 1, -50, 0).unwrap().security).collect();
    check("WPA3-only, enterprise, mixed WPA/WPA2 and WEP networks are told apart", matches!(kinds[0], Security::Unsupported(w) if w.contains("WPA3")) && matches!(kinds[1], Security::Unsupported(w) if w.contains("enterprise")) && kinds[2] == Security::Wpa2Psk { group_tkip: true } && matches!(kinds[3], Security::Unsupported(w) if w.contains("WEP")), &kinds);
    // The handshake's copy of the RSN IE: the same lists (other capabilities don't matter), or
    // a downgrade.
    let caps = hex("0100 000fac04 0100 000fac04 0100 000fac02 0c00");
    let weaker = hex("0100 000fac02 0100 000fac02 0100 000fac02 0000");
    let mut kd = vec![48, wpa2.len() as u8];
    kd.extend_from_slice(wpa2);
    kd.extend_from_slice(&[0xdd, 0x00]);
    let same = frame::rsn_in(&kd).is_some_and(|r| frame::rsn_same(r, wpa2)) && frame::rsn_same(&caps, wpa2);
    check("the handshake's security matches the beacon's, and a weaker one is refused", same && !frame::rsn_same(&weaker, wpa2) && !frame::rsn_same(&sae, wpa2) && frame::rsn_in(&[0xdd, 0]).is_none(), ());
    check("an open network", frame::parse_bss(&beacon(ap, b"Cafe", 11, None, false), 11, -70, 0).unwrap().security == Security::Open, ());
    let me: Mac = [2, 0x53, 0x4f, 0x4c, 0, 1];
    let mut eth = vec![0xFF; 6];
    eth.extend_from_slice(&me);
    eth.extend_from_slice(&[0x08, 0x00]);
    eth.extend_from_slice(b"an IPv4 packet");
    let (h, body) = frame::data_to_ap(me, ap, &eth, 5).unwrap();
    // As the access point sends it on: from the distribution system, source in address 3.
    let mut back = h.clone();
    back[1] = 0x02;
    back[4..10].copy_from_slice(&[0xFF; 6]);
    back[10..16].copy_from_slice(&ap);
    back[16..22].copy_from_slice(&me);
    check("an Ethernet frame to a data frame and back", h[1] == 0x01 && frame::addr(&h, 0) == ap && frame::addr(&h, 2) == [0xFF; 6] && frame::ethernet_of(&back, &body) == Some(eth.clone()), ());
}

// ---- against a real access point ---------------------------------------------------------------

fn ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn freq(ch: u8) -> u16 {
    if ch <= 13 { 2407 + 5 * ch as u16 } else if ch == 14 { 2484 } else { 5000 + 5 * ch as u16 }
}

/// The air in the house's virtual machine, over TCP.
struct Air {
    s: TcpStream,
    buf: Vec<u8>,
    mac: Mac,
    tuned: u8,
    sent: usize,
    heard: usize,
}

impl Air {
    fn msg(&mut self, kind: u8, payload: &[u8]) {
        let mut m = ((payload.len() + 1) as u32).to_be_bytes().to_vec();
        m.push(kind);
        m.extend_from_slice(payload);
        let _ = self.s.write_all(&m);
    }
}

impl Radio for Air {
    fn mac(&self) -> Mac {
        self.mac
    }
    fn channels(&self) -> Vec<(u8, bool)> {
        (1..=11).map(|c| (c, true)).chain([12, 13].map(|c| (c, false))).chain([36, 40, 44, 48].map(|c| (c, true))).collect()
    }
    fn tune(&mut self, channel: u8) -> bool {
        self.tuned = channel;
        self.msg(3, &freq(channel).to_be_bytes());
        true
    }
    fn join(&mut self, bss: &Bss) -> bool {
        self.tune(bss.channel)
    }
    fn associated(&mut self, _bss: &Bss, _aid: u16) -> bool {
        true
    }
    fn leave(&mut self) {}
    fn send(&mut self, f: &[u8]) -> bool {
        let mut p = freq(self.tuned).to_be_bytes().to_vec();
        p.extend_from_slice(f);
        self.msg(2, &p);
        self.sent += 1;
        true
    }
    fn receive(&mut self, out: &mut [u8]) -> Option<(usize, i8)> {
        let mut tmp = [0u8; 65536];
        if let Ok(n) = self.s.read(&mut tmp) {
            self.buf.extend_from_slice(&tmp[..n]);
        }
        loop {
            if self.buf.len() < 4 {
                return None;
            }
            let n = u32::from_be_bytes(self.buf[..4].try_into().unwrap()) as usize;
            if self.buf.len() < 4 + n {
                return None;
            }
            let m: Vec<u8> = self.buf.drain(..4 + n).collect();
            if m[4] == 1 && n >= 4 {
                let f = &m[8..];
                let len = f.len().min(out.len());
                out[..len].copy_from_slice(&f[..len]);
                self.heard += 1;
                return Some((len, m[7] as i8));
            }
        }
    }
}

type Wifi = wifi::Wifi<Air>;

/// Let the station (and the network above it) run until `done` or `limit` ms have passed.
fn run_until(w: &mut Wifi, lan: Option<&mut net::Lan>, limit: u64, done: impl Fn(&Wifi, Option<&net::Lan>) -> bool) -> bool {
    let end = ms() + limit;
    let mut lan = lan;
    while ms() < end {
        match lan.as_deref_mut() {
            Some(l) => l.poll(w, ms()),
            None => w.tick(),
        }
        for s in w.sta.said.drain(..) {
            println!("      {}", s);
        }
        if done(w, lan.as_deref()) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    false
}

/// An IPP request (Get-Printer-Attributes or Print-Job) as a printer takes it.
fn ipp(op: u16, uri: &str, doc: Option<&[u8]>) -> Vec<u8> {
    let mut v = vec![2, 0];
    v.extend_from_slice(&op.to_be_bytes());
    v.extend_from_slice(&1u32.to_be_bytes());
    v.push(1);
    let mut attr = |tag: u8, name: &str, value: &[u8]| {
        v.push(tag);
        v.extend_from_slice(&(name.len() as u16).to_be_bytes());
        v.extend_from_slice(name.as_bytes());
        v.extend_from_slice(&(value.len() as u16).to_be_bytes());
        v.extend_from_slice(value);
    };
    attr(0x47, "attributes-charset", b"utf-8");
    attr(0x48, "attributes-natural-language", b"en");
    attr(0x45, "printer-uri", uri.as_bytes());
    if doc.is_some() {
        attr(0x42, "requesting-user-name", b"theos");
        attr(0x42, "job-name", b"Wi-Fi test page");
        attr(0x49, "document-format", b"image/pwg-raster");
    }
    v.push(3);
    if let Some(d) = doc {
        v.extend_from_slice(d);
    }
    v
}

/// One HTTP exchange over Theos's TCP: the status and body.
fn http(w: &mut Wifi, lan: &mut net::Lan, to: net::Ip, port: u16, path: &str, body: &[u8]) -> Result<(u32, Vec<u8>), String> {
    let k = lan.connect(to, port, ms()).ok_or("refused")?;
    let mut req = format!("POST {} HTTP/1.1\r\nHost: {}.{}.{}.{}:{}\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", path, to[0], to[1], to[2], to[3], port, body.len()).into_bytes();
    req.extend_from_slice(body);
    let (mut at, mut got) = (0, Vec::new());
    let end = ms() + 60_000;
    while ms() < end {
        lan.poll(w, ms());
        let c = &mut lan.conns[k];
        if let Some(e) = c.error {
            return Err(e.into());
        }
        if c.is_open() && at < req.len() {
            at += c.write(&req[at..]);
        }
        got.extend(c.take());
        if let Some(h) = got.windows(4).position(|x| x == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&got[..h]).to_lowercase();
            let len: usize = head.split("content-length:").nth(1).and_then(|v| v.lines().next()?.trim().parse().ok()).unwrap_or(0);
            if got.len() >= h + 4 + len {
                let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
                c.close();
                return Ok((status, got[h + 4..h + 4 + len].to_vec()));
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    Err("it took too long".into())
}

fn house(port: u16) {
    let s = match TcpStream::connect(("127.0.0.1", port)) {
        Ok(s) => s,
        Err(e) => return check("the house's air is reachable (tools/nettest/house.py wifi)", false, e),
    };
    s.set_nonblocking(true).unwrap();
    s.set_nodelay(true).unwrap();
    let mac: Mac = [0x02, 0x53, 0x4f, 0x4c, 0x57, 0x46];
    let mut air = Air { s, buf: Vec::new(), mac, tuned: 1, sent: 0, heard: 0 };
    air.msg(4, &mac);
    let mut w = Wifi::new(air, b"wifitest", ms);
    // Looking round.
    w.scan();
    let t0 = ms();
    run_until(&mut w, None, 20_000, |w, _| w.sta.phase == Phase::Idle);
    let home = w.sta.found.iter().find(|b| b.ssid == b"Spare Room").cloned();
    println!("      heard: {:?} in {} ms", w.sta.found.iter().map(|b| (b.name(), b.channel, b.signal)).collect::<Vec<_>>(), ms() - t0);
    check("the house's network is found by looking round: channel 6, WPA2", home.as_ref().is_some_and(|b| b.channel == 6 && b.security == Security::Wpa2Psk { group_tkip: false }), &home);
    // A wrong password.
    w.connect(b"Spare Room", Some(crypto::wpa_psk("not the password", b"Spare Room")));
    run_until(&mut w, None, 25_000, |w, _| w.sta.problem.is_some() && w.sta.phase == Phase::Idle);
    check("with a wrong password: turned away, and told why", w.sta.problem == Some(Problem::WrongPassword) && !w.sta.connected(), w.sta.problem);
    // The right one.
    let t0 = ms();
    w.connect(b"Spare Room", Some(crypto::wpa_psk("correct horse battery", b"Spare Room")));
    let joined = run_until(&mut w, None, 20_000, |w, _| w.sta.connected());
    check("with the right password: joined, the four-way handshake done", joined, w.sta.problem);
    println!("      (joining took {} ms)", ms() - t0);
    if !joined {
        return;
    }
    // Theos's local network on top: an address, and the printer.
    let mut lan = net::Lan::new(mac, 99);
    lan.up(ms());
    let got = run_until(&mut w, Some(&mut lan), 20_000, |_, l| l.unwrap().ready());
    check("an address by DHCP over the encrypted network", got && lan.ip[..3] == [192, 168, 60], lan.ip);
    let is_printer = |s: &&net::mdns::Service| s.complete() && s.kind == net::mdns::Kind::Ipp;
    let found = run_until(&mut w, Some(&mut lan), 20_000, |_, l| l.unwrap().browser.services.iter().any(|s| s.complete() && s.kind == net::mdns::Kind::Ipp));
    let printer = lan.browser.services.iter().find(is_printer).cloned();
    check("the printer found by asking the network (multicast, decrypted with the group key)", found && printer.as_ref().is_some_and(|p| p.name == "Spare room printer" && p.ip == Some([192, 168, 60, 1])), printer.as_ref().map(|p| (&p.name, p.ip, p.port)));
    let Some(p) = printer else { return };
    let ip = p.ip.unwrap();
    let uri = format!("ipp://192.168.60.1:{}/ipp/print", p.port);
    let r = http(&mut w, &mut lan, ip, p.port, "/ipp/print", &ipp(0x000B, &uri, None));
    check("the printer answers what it can do (IPP), over Wi-Fi", r.as_ref().is_ok_and(|(s, b)| *s == 200 && b.len() > 100 && b[2..4] == [0, 0]), r.as_ref().map(|(s, b)| (*s, b.len())));
    let page: Vec<u8> = b"RaS2".iter().copied().chain(std::iter::repeat(0x5A).take(60_000)).collect();
    let r = http(&mut w, &mut lan, ip, p.port, "/ipp/print", &ipp(0x0002, &uri, Some(&page)));
    check("a 60 KB print job taken by the printer, over Wi-Fi", r.as_ref().is_ok_and(|(s, b)| *s == 200 && b.len() >= 8 && b[2..4] == [0, 0]), r.as_ref().map(|(s, b)| (*s, b.get(2..4).map(|x| x.to_vec()))));
    // The access point changes its group key every 30 seconds: still hearing broadcasts after.
    println!("      (waiting for the access point to change its group key...)");
    let before = lan.browser.services.len();
    let rekeyed = std::cell::Cell::new(false);
    let end = ms() + 45_000;
    while ms() < end && !rekeyed.get() {
        lan.poll(&mut w, ms());
        for s in w.sta.said.drain(..) {
            println!("      {}", s);
            if s.contains("new group key") {
                rekeyed.set(true);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    lan.browser.restart(ms());
    let again = run_until(&mut w, Some(&mut lan), 15_000, |_, l| l.unwrap().browser.services.iter().any(|s| s.complete() && s.kind == net::mdns::Kind::Ipp));
    check("after the group key changes: still joined, and the printer still found", rekeyed.get() && w.sta.connected() && again && before > 0, (rekeyed.get(), w.sta.connected(), again));
    println!("      ({} frames sent and {} heard; {:?})", w.radio.sent, w.radio.heard, lan.counts);
    w.disconnect();
    run_until(&mut w, Some(&mut lan), 500, |_, _| false);
}

fn main() {
    vectors();
    frames();
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("house") {
        house(args.get(2).and_then(|p| p.parse().ok()).unwrap_or(9200));
    }
    let (bad, checks) = unsafe { (BAD, CHECKS) };
    println!("{} checks, {} failed", checks, bad);
    std::process::exit(if bad > 0 { 1 } else { 0 });
}
