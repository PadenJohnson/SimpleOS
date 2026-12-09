//! The local network in the kernel: the card it runs on (by cable, or the computer's Wi-Fi),
//! switching it on and off, and the printers and scanners found on it.
//!
//! `net` is the part that decides what may be sent (only ever to the same link: see there);
//! this is the part that touches hardware and the rest of Solon. Nothing here runs until the
//! local network is switched on in Printers: the card isn't even woken.
//!
//! A printer found on the link is asked what it can do the same way a USB one is (IPP's
//! Get-Printer-Attributes), prints with the same job data (PWG or Apple raster inside an
//! IPP Print-Job, over HTTP), and scans the same way (eSCL): only the wire underneath is a
//! TCP connection instead of USB pipes. Older network printers that only take print data
//! straight on a port (9100) get PCL or PostScript there.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::e1000::{self, E1000};
use crate::iwl::{self, Iwl};
use crate::wifi::{self, Wifi};
use crate::rtl8169::{self, Rtl};
use crate::net::mdns::Kind;
use crate::net::{Ip, Lan, Nic};
use crate::pci;
use crate::print::{self, IppInfo, Lang, Paper};
use crate::scan;

fn ms() -> u64 {
    crate::cpu::now_us() / 1000
}

pub fn ip_text(ip: Ip) -> String {
    format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3])
}

/// A printer (or scanner, or both) on the link: everything one machine offers.
pub struct NetPrinter {
    pub id: u32,
    pub name: String,
    pub make: String,
    pub ip: Ip,
    /// Printing by IPP: the port, and where on it jobs go ("/ipp/print").
    ipp: Option<(u16, String)>,
    /// Print data straight to a port, in which languages (as a USB printer's device ID says).
    raw: Option<(u16, Vec<String>)>,
    /// Scanning by eSCL: the port.
    escl: Option<u16>,
    pub info: Option<IppInfo>,
    pub lang: Option<Lang>,
    pub problem: Option<&'static str>,
    pub scanner: Option<scan::Caps>,
    /// It has been asked what it can do (once; again if that failed and it's looked at).
    asked: bool,
}

impl NetPrinter {
    pub fn usable(&self) -> bool {
        self.lang.is_some()
    }

    /// Jobs go by IPP (else straight to its port).
    pub fn by_ipp(&self) -> bool {
        self.lang.is_some_and(|l| l.ipp())
    }

    pub fn color(&self) -> bool {
        match &self.info {
            Some(i) if self.by_ipp() => i.color_modes.iter().any(|m| m == "color"),
            _ => self.name.to_ascii_lowercase().contains("color") || self.raw.as_ref().is_some_and(|r| r.1.iter().any(|l| l == "PCL5C")),
        }
    }

    pub fn dpi(&self) -> u32 {
        match &self.info {
            Some(i) if self.lang == Some(Lang::Urf) => i.urf.iter().find_map(|u| u.strip_prefix("RS")).and_then(|r| r.split('-').next()?.parse::<u32>().ok()).unwrap_or(300).clamp(150, 600),
            Some(i) if self.by_ipp() && !i.resolutions.is_empty() => if i.resolutions.contains(&300) { 300 } else { i.resolutions[0].clamp(150, 600) },
            _ => print::DPI,
        }
    }

    pub fn papers(&self) -> Vec<Paper> {
        Paper::ALL
            .iter()
            .copied()
            .filter(|p| match &self.info {
                Some(i) if self.by_ipp() => i.media.is_empty() || i.media.iter().any(|m| m == p.pwg()),
                _ => self.lang == Some(Lang::PostScript) || p.pcl_ok(),
            })
            .collect()
    }
}

/// Network hardware noticed at start.
pub struct Hardware {
    pub name: String,
    pub wireless: bool,
    /// Solon can use it.
    pub usable: bool,
}

/// Which driver a wired card takes (and what that driver needs to know of it).
#[derive(Clone, Copy)]
enum Wired {
    /// Intel (in the chipset, or not).
    Intel(bool),
    /// Realtek (the 2.5 Gbit kind, or not).
    Realtek(bool),
}

/// The card in use.
enum Card {
    Intel(E1000),
    Realtek(Rtl),
    Wifi(Box<Wifi<Iwl>>),
}

impl Card {
    fn stop(&mut self) {
        match self {
            Card::Intel(c) => c.stop(),
            Card::Realtek(c) => c.stop(),
            Card::Wifi(w) => {
                w.disconnect();
                w.radio.stop_radio();
            }
        }
    }
    fn speed(&self) -> String {
        match self {
            Card::Intel(c) => c.speed().join(", "),
            Card::Realtek(c) => String::from(c.speed()),
            Card::Wifi(w) => match &w.sta.bss {
                Some(b) => format!("Wi-Fi \"{}\", channel {}, signal {} dBm", b.name(), b.channel, b.signal),
                None => String::from("Wi-Fi"),
            },
        }
    }
    /// What the card counted (for the log, when something doesn't work).
    fn diag(&mut self) -> String {
        match self {
            Card::Intel(c) => c.diag(),
            Card::Realtek(c) => c.diag(),
            Card::Wifi(w) => format!("{:?}; {}", w.sta.phase, w.radio.diag()),
        }
    }
}

impl Nic for Card {
    fn mac(&self) -> crate::net::Mac {
        match self {
            Card::Intel(c) => c.mac(),
            Card::Realtek(c) => c.mac(),
            Card::Wifi(w) => Nic::mac(w.as_ref()),
        }
    }
    fn link(&mut self) -> bool {
        match self {
            Card::Intel(c) => c.link(),
            Card::Realtek(c) => c.link(),
            Card::Wifi(w) => w.link(),
        }
    }
    fn send(&mut self, frame: &[u8]) -> bool {
        match self {
            Card::Intel(c) => c.send(frame),
            Card::Realtek(c) => c.send(frame),
            Card::Wifi(w) => Nic::send(w.as_mut(), frame),
        }
    }
    fn receive(&mut self, buf: &mut [u8]) -> Option<usize> {
        match self {
            Card::Intel(c) => c.receive(buf),
            Card::Realtek(c) => c.receive(buf),
            Card::Wifi(w) => w.receive(buf),
        }
    }
}

/// A Wi-Fi network heard, for the Printers app.
#[derive(Clone)]
pub struct WifiNet {
    pub ssid: Vec<u8>,
    pub name: String,
    /// dBm.
    pub signal: i8,
    pub locked: bool,
    /// Why Solon can't join it, if it can't.
    pub unusable: Option<&'static str>,
    pub connected: bool,
    pub saved: bool,
}

/// The Wi-Fi, for the Printers app.
pub struct WifiView {
    /// The local network is running over the Wi-Fi (or trying to).
    pub active: bool,
    /// There's a cable card to go back to.
    pub cable: bool,
    /// Where it stands, in words; and whether that's something gone wrong.
    pub state: String,
    pub trouble: bool,
    pub looking: bool,
    pub networks: Vec<WifiNet>,
}

/// Where the Wi-Fi's start-up has got to.
enum Radio {
    /// Not wanted (the cable is in use, or the network is off).
    Off,
    /// Its firmware has been asked for.
    WantsFirmware,
    Running,
    /// It couldn't be started: why.
    Failed(String),
}

pub struct Net {
    /// The local network is switched on (the setting).
    pub on: bool,
    /// The wired card Solon can use, if there is one. Not touched while the network is off.
    wired: Option<(pci::Device, Wired)>,
    /// The Wi-Fi chip Solon can use, if there is one (not touched while the network is off),
    /// whether the network runs on it rather than the cable, and how its start went.
    wifi_chip: Option<pci::Device>,
    use_wifi: bool,
    radio: Radio,
    /// Wi-Fi networks joined before (name, key), the last joined first; and that the list
    /// has changed since it was last saved (`WiFi.txt`).
    pub saved: Vec<(Vec<u8>, [u8; 32])>,
    pub saved_changed: bool,
    /// A network being joined that isn't saved yet (it is once joined).
    joining: Option<(Vec<u8>, [u8; 32])>,
    /// Boot option "testwifi": the Printers app shows a Wi-Fi panel with made-up networks
    /// (to see it in an emulator, which has no Wi-Fi chip).
    pub pretend_wifi: bool,
    card: Option<Card>,
    pub lan: Option<Lan>,
    link: bool,
    pub printers: Vec<NetPrinter>,
    next_id: u32,
    seen: u32,
    pub hardware: Vec<Hardware>,
    said: Ip,
}

/// What a network card is called, from its PCI numbers: (name, wireless).
fn card_name(d: &pci::Device) -> (String, bool) {
    let wifi = d.subclass == 0x80 || matches!(d.vendor, 0x168C | 0x14C3 | 0x1814);
    let maker = match d.vendor {
        0x8086 => "Intel",
        0x10EC => "Realtek",
        0x14E4 => "Broadcom",
        0x168C | 0x1969 | 0x17CB => "Qualcomm Atheros",
        0x14C3 => "MediaTek",
        0x1814 => "Ralink",
        0x11AB | 0x1B4B => "Marvell",
        0x1AF4 => "QEMU",
        _ => "",
    };
    let model = match (d.vendor, d.device, wifi) {
        (0x8086, 0x0082 | 0x0085, true) => " Centrino Advanced-N 6205",
        (0x8086, 0x422B | 0x4238, true) => " Centrino Ultimate-N 6300",
        (0x8086, 0x0087 | 0x0089, true) => " Centrino Advanced-N 6250",
        (0x8086, 0x008A | 0x008B, true) => " Centrino Wireless-N 1030",
        (0x8086, 0x0090 | 0x0091, true) => " Centrino Advanced-N 6230",
        (0x8086, 0x0887 | 0x0888, true) => " Centrino Wireless-N 2230",
        (0x8086, 0x0890 | 0x0891, true) => " Centrino Wireless-N 2200",
        (0x8086, 0x4232 | 0x4237, true) => " WiFi Link 5100",
        (0x8086, 0x4235 | 0x4236, true) => " Ultimate N WiFi Link 5300",
        (0x8086, 0x08B1 | 0x08B2, true) => " Wireless-AC 7260",
        (0x8086, 0x08B3 | 0x08B4, true) => " Wireless-AC 3160",
        (0x8086, 0x095A | 0x095B, true) => " Wireless-AC 7265",
        (0x8086, 0x3165 | 0x3166, true) => " Wireless-AC 3165",
        (0x8086, 0x24F3 | 0x24F4, true) => " Wireless-AC 8260",
        (0x8086, 0x24FD, true) => " Wireless-AC 8265",
        (0x8086, 0x2526, true) => " Wireless-AC 9260",
        (0x8086, 0x2723, true) => " Wi-Fi 6 AX200",
        (0x8086, 0x2725, true) => " Wi-Fi 6E AX210",
        (0x10EC, 0x8168 | 0x8161, false) => " RTL8111/8168",
        (0x10EC, 0x8169 | 0x8167, false) => " RTL8169",
        (0x10EC, 0x8136, false) => " RTL810x",
        (0x10EC, 0x8125 | 0x3000, false) => " RTL8125 (2.5 Gbit)",
        _ => "",
    };
    let what = if wifi { "Wi-Fi" } else { "network card" };
    (format!("{}{} {} ({:04x}:{:04x})", maker, model, what, d.vendor, d.device).trim().into(), wifi)
}

impl Net {
    /// Look at what network hardware there is (nothing is switched on).
    pub fn new() -> Net {
        let mut n = Net { on: false, wired: None, wifi_chip: None, use_wifi: false, radio: Radio::Off, saved: Vec::new(), saved_changed: false, joining: None, pretend_wifi: false, card: None, lan: None, link: false, printers: Vec::new(), next_id: 1, seen: 0, hardware: Vec::new(), said: [0; 4] };
        for d in pci::scan().into_iter().filter(|d| d.class == 0x02 || (d.class == 0x0D && d.subclass == 0x80)) {
            let (name, wireless) = card_name(&d);
            let kind = if wireless { None } else { e1000::kind(d.vendor, d.device).map(Wired::Intel).or(rtl8169::kind(d.vendor, d.device).map(Wired::Realtek)) };
            let radio = wireless && iwl::model(d.vendor, d.device).is_some() && n.wifi_chip.is_none();
            let usable = (kind.is_some() && n.wired.is_none()) || radio;
            if radio {
                n.wifi_chip = Some(d);
            } else if usable {
                n.wired = Some((d, kind.unwrap()));
            }
            kprintln!(
                "net: {}: {}",
                name,
                if radio {
                    format!("Solon can use it, with Intel's firmware file {} (it's off until the local network is switched on)", iwl::firmware_name(d.device))
                } else if usable {
                    String::from("Solon can use it (it's off until the local network is switched on)")
                } else if wireless {
                    String::from("no driver in Solon yet (a cable to the router reaches wireless printers too)")
                } else {
                    String::from("no driver in Solon yet")
                }
            );
            n.hardware.push(Hardware { name, wireless, usable });
        }
        // Wi-Fi when there's no cable card; else the cable, until a Wi-Fi network is joined.
        n.use_wifi = n.wifi_chip.is_some() && n.wired.is_none();
        if n.hardware.is_empty() {
            kprintln!("net: no network card found");
        }
        n
    }

    /// There's a card the local network can run on.
    pub fn possible(&self) -> bool {
        self.wired.is_some() || self.wifi_chip.is_some()
    }

    /// The Wi-Fi networks saved, as `WiFi.txt` holds them: one a line, the name and the key
    /// in hex. (The key is worked out from the password and the name; the password itself
    /// isn't kept.)
    pub fn load_saved(&mut self, text: &str) {
        let hex = |s: &str| -> Option<Vec<u8>> { (s.len() % 2 == 0).then(|| (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect::<Option<Vec<u8>>>()).flatten() };
        self.saved.clear();
        for line in text.lines() {
            let mut it = line.split_whitespace();
            let (Some(name), Some(key)) = (it.next().and_then(hex), it.next().and_then(hex)) else { continue };
            if key.len() == 32 && !name.is_empty() && name.len() <= 32 {
                let mut k = [0u8; 32];
                k.copy_from_slice(&key);
                self.saved.push((name, k));
            }
        }
        if !self.saved.is_empty() {
            self.choose_wifi(true);
        }
        kprintln!("net: {} Wi-Fi network(s) saved", self.saved.len());
    }

    pub fn saved_text(&self) -> String {
        let hex = |b: &[u8]| b.iter().map(|x| format!("{:02x}", x)).collect::<String>();
        self.saved.iter().map(|(n, k)| format!("{} {}\n", hex(n), hex(k))).collect()
    }

    /// The Wi-Fi's firmware is wanted: the name of its file (in linux-firmware, under the
    /// stick's "firmware" folder).
    pub fn wants_firmware(&self) -> Option<&'static str> {
        match (&self.radio, self.wifi_chip) {
            (Radio::WantsFirmware, Some(d)) if self.on => Some(iwl::firmware_name(d.device)),
            _ => None,
        }
    }

    /// The firmware file (None: not found): start the Wi-Fi with it.
    pub fn firmware(&mut self, data: Option<Vec<u8>>) {
        let Some(dev) = self.wifi_chip else { return };
        let name = iwl::firmware_name(dev.device);
        let Some(data) = data else {
            let file = name.rsplit('/').next().unwrap_or(name);
            kprintln!("net: the Wi-Fi's firmware ({}) isn't in the \"firmware\" folder of any drive", name);
            self.radio = Radio::Failed(format!("The Wi-Fi needs Intel's firmware file {} in the \"firmware\" folder of the Solon stick", file));
            return;
        };
        let t = crate::cpu::now_us();
        match Iwl::start(&dev, &data) {
            Ok(radio) => {
                let mac = wifi::Radio::mac(&radio);
                kprintln!("net: the Wi-Fi started in {} ms; only this link is ever talked to", (crate::cpu::now_us() - t) / 1000);
                let seed = (crate::cpu::now_us() ^ crate::rtc::fat_timestamp() as u64).to_le_bytes();
                let mut w = Wifi::new(radio, &seed, ms);
                // The network joined last time, or a look round.
                match self.saved.first() {
                    Some((ssid, key)) => w.connect(ssid, Some(*key)),
                    None => w.scan(),
                }
                self.lan = Some(Lan::new(mac, crate::cpu::now_us() as u32 ^ crate::rtc::fat_timestamp()));
                self.card = Some(Card::Wifi(Box::new(w)));
                self.link = false;
                self.radio = Radio::Running;
            }
            Err(e) => {
                kprintln!("net: the Wi-Fi didn't start: {}", e);
                self.radio = Radio::Failed(format!("The Wi-Fi didn't start: {}", e));
            }
        }
    }

    fn pretend_view() -> WifiView {
        let net = |name: &str, signal: i8, locked: bool, unusable: Option<&'static str>, saved: bool| WifiNet { ssid: name.as_bytes().to_vec(), name: String::from(name), signal, locked, unusable, connected: false, saved };
        WifiView {
            active: true,
            cable: true,
            state: String::from("Choose a network to join"),
            trouble: false,
            looking: false,
            networks: Vec::from([
                net("Spare Room", -45, true, None, true),
                net("DIRECT-5C-OfficeJet 8020", -58, true, None, false),
                net("Garden Office", -71, false, None, false),
                net("Neighbours 5G", -83, true, Some("WPA3 only (set the router to WPA2/WPA3)"), false),
            ]),
        }
    }

    fn wifi_mut(&mut self) -> Option<&mut Wifi<Iwl>> {
        match &mut self.card {
            Some(Card::Wifi(w)) => Some(w),
            _ => None,
        }
    }

    /// Use the Wi-Fi (true) or the cable (false) for the local network.
    pub fn choose_wifi(&mut self, wifi: bool) {
        let wifi = wifi && self.wifi_chip.is_some();
        if wifi == self.use_wifi || (!wifi && self.wired.is_none()) {
            return;
        }
        kprintln!("net: the local network goes over {}", if wifi { "the Wi-Fi" } else { "the cable" });
        self.use_wifi = wifi;
        if self.on {
            self.set_on(false);
            self.set_on(true);
        }
    }

    /// Look round for Wi-Fi networks.
    pub fn wifi_look(&mut self) {
        if !self.use_wifi {
            self.choose_wifi(true);
        }
        if let Some(w) = self.wifi_mut() {
            if !w.sta.connected() {
                w.scan();
            }
        }
    }

    /// Join a Wi-Fi network, with its password (None: an open network). Err: why not.
    pub fn wifi_join(&mut self, ssid: &[u8], password: Option<&str>) -> Result<(), &'static str> {
        let key = match password {
            None => None,
            // 64 hex digits: the key itself.
            Some(p) if p.len() == 64 && p.bytes().all(|b| b.is_ascii_hexdigit()) => {
                let mut k = [0u8; 32];
                for i in 0..32 {
                    k[i] = u8::from_str_radix(&p[2 * i..2 * i + 2], 16).unwrap_or(0);
                }
                Some(k)
            }
            Some(p) if p.len() < 8 => return Err("A Wi-Fi password has at least 8 letters, numbers or signs"),
            Some(p) if p.len() > 63 => return Err("That password is too long for a Wi-Fi password (63 at most)"),
            Some(p) => Some(wifi::crypto::wpa_psk(p, ssid)),
        };
        // (A saved network's key is used again.)
        let key = key.or_else(|| self.saved.iter().find(|s| s.0 == ssid).map(|s| s.1));
        let Some(w) = self.wifi_mut() else { return Err("The Wi-Fi isn't running") };
        w.connect(ssid, key);
        self.joining = key.map(|k| (ssid.to_vec(), k));
        Ok(())
    }

    /// Forget a saved network (and leave it, if joined).
    pub fn wifi_forget(&mut self, ssid: &[u8]) {
        self.saved.retain(|s| s.0 != ssid);
        self.saved_changed = true;
        if let Some(w) = self.wifi_mut() {
            if w.sta.bss.as_ref().is_some_and(|b| b.ssid == ssid) || w.sta.phase != wifi::Phase::Connected {
                w.disconnect();
                w.scan();
            }
        }
    }

    pub fn wifi_view(&self) -> Option<WifiView> {
        if self.wifi_chip.is_none() && self.pretend_wifi {
            return Some(Self::pretend_view());
        }
        self.wifi_chip?;
        let w = match &self.card {
            Some(Card::Wifi(w)) => Some(w.as_ref()),
            _ => None,
        };
        let state = if !self.on {
            String::from("Off")
        } else if !self.use_wifi {
            String::from("The local network is using the cable")
        } else {
            match (&self.radio, w) {
                (Radio::Failed(why), _) => why.clone(),
                (Radio::WantsFirmware, _) | (Radio::Off, _) => String::from("Starting the Wi-Fi..."),
                (Radio::Running, Some(w)) => match (&w.sta.phase, &w.sta.bss, &w.sta.problem) {
                    (wifi::Phase::Connected, Some(b), _) => format!("Joined \"{}\"", b.name()),
                    (wifi::Phase::Scanning { .. }, _, _) => String::from("Looking for Wi-Fi networks..."),
                    (wifi::Phase::Idle, _, Some(p)) => p.text(),
                    (wifi::Phase::Idle, _, None) => String::from("Choose a network to join"),
                    (_, Some(b), _) => format!("Joining \"{}\"...", b.name()),
                    _ => String::from("Joining..."),
                },
                _ => String::from("Starting the Wi-Fi..."),
            }
        };
        let mut networks: Vec<WifiNet> = Vec::new();
        if let Some(w) = w {
            for b in &w.sta.found {
                if b.ssid.is_empty() || networks.iter().any(|n| n.ssid == b.ssid) {
                    continue;
                }
                let unusable = match b.security {
                    wifi::frame::Security::Unsupported(why) => Some(why),
                    wifi::frame::Security::Wpa2Psk { group_tkip: true } => Some("older mixed WPA/WPA2 security"),
                    _ => None,
                };
                networks.push(WifiNet {
                    ssid: b.ssid.clone(),
                    name: b.name(),
                    signal: b.signal,
                    locked: !matches!(b.security, wifi::frame::Security::Open),
                    unusable,
                    connected: w.sta.connected() && w.sta.bss.as_ref().is_some_and(|x| x.ssid == b.ssid),
                    saved: self.saved.iter().any(|s| s.0 == b.ssid),
                });
            }
        }
        let looking = w.is_some_and(|w| matches!(w.sta.phase, wifi::Phase::Scanning { .. }));
        let trouble = self.use_wifi && (matches!(self.radio, Radio::Failed(_)) || w.is_some_and(|w| w.sta.phase == wifi::Phase::Idle && w.sta.problem.is_some()));
        Some(WifiView { active: self.on && self.use_wifi, cable: self.wired.is_some(), state, trouble, looking, networks })
    }

    /// Switch the local network on or off.
    pub fn set_on(&mut self, on: bool) {
        if on == self.on {
            return;
        }
        self.on = on;
        if !on {
            if let Some(c) = &mut self.card {
                c.stop();
            }
            self.card = None;
            self.lan = None;
            self.link = false;
            self.radio = Radio::Off;
            self.joining = None;
            self.printers.clear();
            kprintln!("net: the local network is off");
            return;
        }
        if self.use_wifi && self.wifi_chip.is_some() {
            // (The firmware comes from a drive: `wants_firmware`, then `firmware`.)
            kprintln!("net: the local network is on, over the Wi-Fi; asking for its firmware");
            self.radio = Radio::WantsFirmware;
            return;
        }
        let Some((dev, kind)) = self.wired else {
            kprintln!("net: switched on, but there's no network card Solon can use");
            return;
        };
        let card = match kind {
            Wired::Intel(in_chipset) => E1000::new(&dev, in_chipset).map(Card::Intel),
            Wired::Realtek(fast) => Rtl::new(&dev, fast).map(Card::Realtek),
        };
        match card {
            Some(card) => {
                let m = card.mac();
                kprintln!("net: the local network is on: card {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}; only this link is ever talked to", m[0], m[1], m[2], m[3], m[4], m[5]);
                self.lan = Some(Lan::new(m, crate::cpu::now_us() as u32 ^ crate::rtc::fat_timestamp()));
                self.card = Some(card);
                self.link = false;
            }
            None => kprintln!("net: the network card didn't start"),
        }
    }

    /// The card lost its power (deep sleep): start it again, if the network is on.
    pub fn restart(&mut self) {
        if self.on {
            self.set_on(false);
            self.set_on(true);
        }
    }

    /// Keep the network going: call often. True when something to show has changed.
    pub fn tick(&mut self) -> bool {
        let (Some(lan), Some(card)) = (self.lan.as_mut(), self.card.as_mut()) else { return false };
        let now = ms();
        let mut changed = false;
        let mut joined = None;
        if let Card::Wifi(w) = card {
            let before = (core::mem::discriminant(&w.sta.phase), w.sta.found.len(), w.sta.problem);
            w.sta.stir(crate::cpu::now_us());
            w.tick();
            for l in w.sta.said.drain(..) {
                kprintln!("{}", l);
            }
            changed |= before != (core::mem::discriminant(&w.sta.phase), w.sta.found.len(), w.sta.problem);
            if w.sta.connected() {
                joined = w.sta.bss.as_ref().map(|b| b.ssid.clone());
            }
        }
        let wifi = matches!(card, Card::Wifi(_));
        let link = card.link();
        if link != self.link {
            self.link = link;
            changed = true;
            if link {
                kprintln!("net: {} ({})", if wifi { "joined the Wi-Fi network" } else { "cable in" }, card.speed());
                lan.up(now);
            } else {
                kprintln!("net: {}", if wifi { "off the Wi-Fi network" } else { "cable out" });
                lan.down();
                self.said = [0; 4];
            }
        }
        lan.poll(card, now);
        if lan.ready() && lan.ip != self.said {
            self.said = lan.ip;
            changed = true;
            // No DHCP server answered: what went over the cable, in case one should have.
            if matches!(lan.addressing, crate::net::Addressing::Own { .. }) {
                kprintln!("net: no DHCP server answered: {} frames sent and {} received by Solon, {} dropped as from beyond the link; the card: {}", lan.counts.sent, lan.counts.received, lan.counts.dropped_far, card.diag());
            }
            kprintln!("net: address {} (mask {}), {}", ip_text(lan.ip), ip_text(lan.mask), if matches!(lan.addressing, crate::net::Addressing::Own { .. }) { "taken from the link-local range: nothing here hands addresses out" } else { "from the network's DHCP server" });
        }
        if lan.browser.changes != self.seen {
            self.seen = lan.browser.changes;
            self.sync();
            changed = true;
        }
        // One printer at a time is asked what it can do.
        if let Some(k) = self.printers.iter().position(|p| !p.asked) {
            self.ask(k);
            changed = true;
        }
        // A Wi-Fi network joined: saved (the last joined first), so it's joined by itself next
        // time.
        if let Some(ssid) = joined {
            let key = match self.joining.take() {
                Some((s, k)) if s == ssid => Some(k),
                Some(other) => {
                    self.joining = Some(other);
                    None
                }
                None => None,
            };
            let key = key.or_else(|| self.saved.iter().find(|s| s.0 == ssid).map(|s| s.1));
            if let Some(k) = key {
                if self.saved.first().map(|s| (&s.0, s.1)) != Some((&ssid, k)) {
                    self.saved.retain(|s| s.0 != ssid);
                    self.saved.insert(0, (ssid, k));
                    self.saved.truncate(8);
                    self.saved_changed = true;
                }
            }
        }
        changed
    }

    /// On, joined, with an address, and nothing under way (no connection open, no printer
    /// still to be asked what it can do): the link then only needs looking at now and then
    /// for what arrives, not every tick.
    pub fn settled(&self) -> bool {
        let (Some(lan), Some(card)) = (self.lan.as_ref(), self.card.as_ref()) else { return false };
        let joined = match card {
            Card::Wifi(w) => w.sta.connected(),
            _ => true,
        };
        self.on && self.link && joined && lan.ready() && lan.conns.iter().all(|c| c.gone()) && self.printers.iter().all(|p| p.asked) && !lan.browser.watched
    }

    /// The Printers app is open (ask the link more often), or not.
    pub fn watch(&mut self, watched: bool) {
        if let Some(lan) = &mut self.lan {
            if watched && !lan.browser.watched {
                lan.browser.look_now(ms());
            }
            lan.browser.watched = watched;
        }
    }

    /// "Look again".
    pub fn look_now(&mut self) {
        if let (Some(lan), Some(card)) = (self.lan.as_ref(), self.card.as_mut()) {
            kprintln!("net: looking again ({:?}): {} frames sent, {} received; the card: {}", lan.addressing, lan.counts.sent, lan.counts.received, card.diag());
        }
        if let Some(lan) = &mut self.lan {
            lan.browser.look_now(ms());
        }
        for p in self.printers.iter_mut().filter(|p| !p.usable() && p.scanner.is_none()) {
            p.asked = false;
        }
    }

    /// Where things stand, in a line for the Printers app; and whether that's "working".
    pub fn status(&self) -> (String, bool) {
        if !self.on {
            return (String::from("Off"), false);
        }
        let Some(lan) = &self.lan else {
            if self.use_wifi {
                return (self.wifi_view().map_or(String::new(), |v| v.state), false);
            }
            return (String::from(if self.hardware.iter().any(|h| h.wireless) { "This computer's Wi-Fi isn't supported yet, and there's no cable network card Solon can use" } else { "No network card Solon can use was found" }), false);
        };
        let wifi = matches!(self.card, Some(Card::Wifi(_)));
        if !self.link {
            if wifi {
                return (self.wifi_view().map_or(String::new(), |v| v.state), false);
            }
            return (String::from("No cable: plug a network cable into the router (or straight into the printer)"), false);
        }
        if !lan.ready() {
            return (String::from("Getting an address..."), false);
        }
        let n = self.printers.len();
        let by = match &self.card {
            Some(Card::Wifi(w)) => format!("by Wi-Fi, \"{}\"", w.sta.bss.as_ref().map_or(String::new(), |b| b.name())),
            _ => String::from("by cable"),
        };
        (format!("On, {} ({})  \u{b7}  {}", by, ip_text(lan.ip), match n { 0 => String::from("nothing found yet"), 1 => String::from("1 printer or scanner found"), n => format!("{} printers and scanners found", n) }), true)
    }

    /// Make the list of printers match what's been heard on the link: one for each machine.
    fn sync(&mut self) {
        let Some(lan) = &self.lan else { return };
        let services: Vec<_> = lan.browser.services.iter().filter(|s| s.complete()).cloned().collect();
        self.printers.retain(|p| services.iter().any(|s| s.ip == Some(p.ip)));
        for s in &services {
            let ip = s.ip.unwrap();
            if !self.printers.iter().any(|p| p.ip == ip) {
                self.printers.push(NetPrinter { id: self.next_id, name: s.name.clone(), make: String::new(), ip, ipp: None, raw: None, escl: None, info: None, lang: None, problem: None, scanner: None, asked: false });
                self.next_id += 1;
                kprintln!("net: found \"{}\" at {}", s.name, ip_text(ip));
            }
            let p = self.printers.iter_mut().find(|p| p.ip == ip).unwrap();
            match s.kind {
                Kind::Ipp => {
                    let path = format!("/{}", s.txt("rp").unwrap_or("ipp/print").trim_start_matches('/'));
                    if p.ipp.as_ref() != Some(&(s.port, path.clone())) {
                        p.ipp = Some((s.port, path));
                        p.asked = false;
                    }
                    // (The printing service's name is the one people know it by.)
                    p.name = s.name.clone();
                }
                Kind::Raw => {
                    // "application/vnd.hp-PCL,application/postscript" as a USB printer's "PCL,POSTSCRIPT".
                    let langs: Vec<String> = s.txt("pdl").unwrap_or("").split(',').map(|m| match m.trim().to_ascii_lowercase().as_str() {
                        "application/vnd.hp-pcl" => String::from("PCL"),
                        "application/vnd.hp-pclxl" => String::from("PCLXL"),
                        "application/postscript" => String::from("POSTSCRIPT"),
                        other => other.to_ascii_uppercase(),
                    }).collect();
                    if p.raw.as_ref().map(|r| r.0) != Some(s.port) {
                        p.raw = Some((s.port, langs));
                        p.asked = false;
                    }
                }
                Kind::Scan => {
                    if p.escl != Some(s.port) {
                        p.escl = Some(s.port);
                        p.asked = false;
                    }
                }
            }
            if p.make.is_empty() {
                p.make = String::from(s.txt("usb_MFG").or(s.txt("mfg")).unwrap_or(""));
            }
        }
    }

    /// Ask printer `k` what it can do (a short conversation; the screen waits for it).
    fn ask(&mut self, k: usize) {
        self.printers[k].asked = true;
        let (ip, ipp, raw, escl) = { let p = &self.printers[k]; (p.ip, p.ipp.clone(), p.raw.clone(), p.escl) };
        let (mut info, mut lang, mut problem) = (None, None, None);
        if let Some((port, path)) = &ipp {
            let request = with_uri(&print::ipp_get_attributes(), ip, *port, path);
            match self.http(ip, *port, "POST", path, Some("application/ipp"), &request, 6000) {
                Ok(r) if r.status == 200 => {
                    if let Some(i) = print::ipp_parse(&r.body) {
                        kprintln!("net:   {} takes {:?}; {} paper sizes; colour modes {:?}", ip_text(ip), i.formats, i.media.len(), i.color_modes);
                        if i.formats.iter().any(|f| f == "image/pwg-raster") {
                            lang = Some(Lang::Pwg);
                        } else if i.formats.iter().any(|f| f == "image/urf") {
                            lang = Some(Lang::Urf);
                        }
                        info = Some(i);
                    }
                }
                Ok(r) => kprintln!("net:   {} answered the question with HTTP status {}", ip_text(ip), r.status),
                Err(e) => {
                    kprintln!("net:   {} couldn't be asked what it can do: {}", ip_text(ip), e);
                    problem = Some("It was found on the network but didn't answer. If it's asleep, wake it and choose Look again.");
                }
            }
        }
        // No driverless printing: data straight to its port, if it takes a language Solon has.
        if lang.is_none() {
            if let Some((_, langs)) = &raw {
                let has = |f: &dyn Fn(&str) -> bool| langs.iter().any(|l| f(l));
                lang = if has(&|l| l == "PCL" || l.starts_with("PCL5")) {
                    Some(Lang::Pcl)
                } else if has(&|l| l.starts_with("PCLXL") || l == "PCL6") {
                    Some(Lang::PclXl)
                } else if has(&|l| l.contains("POSTSCRIPT")) {
                    Some(Lang::PostScript)
                } else {
                    None
                };
            }
        }
        let mut scanner = None;
        if let Some(port) = escl {
            scanner = scan::capabilities(&mut Link { net: self, ip, port });
            kprintln!("net:   {} {}", ip_text(ip), if scanner.is_some() { "scans (eSCL)" } else { "says it scans, but didn't say how" });
        }
        if lang.is_none() && problem.is_none() && scanner.is_none() {
            problem = Some("This printer doesn't offer a kind of printing Solon has (AirPrint, Mopria, PCL or PostScript over the network).");
        }
        let p = &mut self.printers[k];
        if let Some(i) = &info {
            if !i.model.is_empty() && p.make.is_empty() {
                p.make = i.model.split(' ').next().unwrap_or("").into();
            }
        }
        (p.info, p.lang, p.problem, p.scanner) = (info, lang, problem, scanner);
    }

    /// One HTTP exchange with something on the link.
    pub fn http(&mut self, to: Ip, port: u16, method: &str, path: &str, content_type: Option<&str>, body: &[u8], patience_ms: u64) -> Result<scan::Response, &'static str> {
        let (Some(lan), Some(card)) = (self.lan.as_mut(), self.card.as_mut()) else { return Err("the local network is off") };
        let mut head = format!("{} {} HTTP/1.1\r\nHost: {}:{}\r\nUser-Agent: Solon\r\nConnection: close\r\n", method, path, ip_text(to), port).into_bytes();
        if let Some(ct) = content_type {
            head.extend_from_slice(format!("Content-Type: {}\r\n", ct).as_bytes());
        }
        if method == "POST" || !body.is_empty() {
            head.extend_from_slice(format!("Content-Length: {}\r\n", body.len()).as_bytes());
        }
        head.extend_from_slice(b"\r\n");
        exchange(lan, card, to, port, &[&head, body], true, patience_ms)
    }

    /// An IPP request to a printer found on the link: the reply's IPP part.
    pub fn ipp(&mut self, id: u32, request: &[u8]) -> Result<Vec<u8>, &'static str> {
        let p = self.printers.iter().find(|p| p.id == id).ok_or("That printer isn't on the network any more")?;
        let (ip, (port, path)) = (p.ip, p.ipp.clone().ok_or("That printer doesn't take jobs this way")?);
        let r = self.http(ip, port, "POST", &path, Some("application/ipp"), &with_uri(request, ip, port, &path), 60_000)?;
        if r.status != 200 {
            kprintln!("net: printer HTTP status {}", r.status);
            return Err("the printer refused the request");
        }
        Ok(r.body)
    }

    /// Print data straight to a printer's port (9100), as to a USB printer's pipe.
    pub fn send_raw(&mut self, id: u32, data: &[u8]) -> Result<(), &'static str> {
        let p = self.printers.iter().find(|p| p.id == id).ok_or("That printer isn't on the network any more")?;
        let (ip, port) = (p.ip, p.raw.as_ref().ok_or("That printer doesn't take jobs this way")?.0);
        let (Some(lan), Some(card)) = (self.lan.as_mut(), self.card.as_mut()) else { return Err("the local network is off") };
        exchange(lan, card, ip, port, &[data], false, 60_000).map(|_| ())
    }

    /// Run `f` with a way to send HTTP requests to a network scanner.
    pub fn with_scanner<R>(&mut self, id: u32, f: impl FnOnce(&mut dyn scan::Http) -> R) -> Option<R> {
        let p = self.printers.iter().find(|p| p.id == id)?;
        let (ip, port) = (p.ip, p.escl?);
        Some(f(&mut Link { net: self, ip, port }))
    }
}

/// A scanner's HTTP connection across the link.
struct Link<'a> {
    net: &'a mut Net,
    ip: Ip,
    port: u16,
}

impl scan::Http for Link<'_> {
    fn request(&mut self, method: &str, path: &str, content_type: Option<&str>, body: &[u8]) -> Result<scan::Response, &'static str> {
        // (A page being scanned can take a while to start coming.)
        self.net.http(self.ip, self.port, method, path, content_type, body, 90_000)
    }
}

/// The same IPP request with the printer's own address in it (USB ones are all "localhost").
fn with_uri(request: &[u8], ip: Ip, port: u16, path: &str) -> Vec<u8> {
    let old = b"ipp://localhost/ipp/print";
    let Some(at) = request.windows(old.len()).position(|w| w == old) else { return request.to_vec() };
    let new = format!("ipp://{}:{}{}", ip_text(ip), port, path);
    let mut out = request[..at - 2].to_vec();
    out.extend_from_slice(&(new.len() as u16).to_be_bytes());
    out.extend_from_slice(new.as_bytes());
    out.extend_from_slice(&request[at + old.len()..]);
    out
}

/// Open a connection, send `parts` one after another, and (with `reply`) read an HTTP
/// answer; else just see everything delivered. `patience_ms`: how long nothing may happen.
fn exchange(lan: &mut Lan, card: &mut dyn Nic, to: Ip, port: u16, parts: &[&[u8]], reply: bool, patience_ms: u64) -> Result<scan::Response, &'static str> {
    let k = lan.connect(to, port, ms()).ok_or("it isn't on this network")?;
    let (mut part, mut at) = (0, 0);
    let mut got: Vec<u8> = Vec::new();
    let mut last = ms();
    let result = loop {
        let now = ms();
        lan.poll(card, now);
        let c = &mut lan.conns[k];
        if let Some(e) = c.error {
            break Err(e);
        }
        if c.is_open() {
            // As much as it has room for, a part at a time.
            while part < parts.len() {
                let n = c.write(&parts[part][at..]);
                at += n;
                if n > 0 {
                    last = now;
                }
                if at < parts[part].len() {
                    break;
                }
                part += 1;
                at = 0;
            }
            if part == parts.len() && !reply {
                c.close();
                if c.all_sent() {
                    break Ok(scan::Response { status: 200, location: None, body: Vec::new() });
                }
            }
        }
        let more = c.take();
        if !more.is_empty() {
            last = now;
            got.extend_from_slice(&more);
            // (No scan or reply is this big: something is wrong at the other end.)
            if got.len() > 256 << 20 {
                break Err("it sent more than Solon can take");
            }
        }
        if reply {
            // ("100 Continue" is only a nod: the real answer follows.)
            while got.starts_with(b"HTTP/1.1 100") {
                match got.windows(4).position(|w| w == b"\r\n\r\n") {
                    Some(e) => { got.drain(..e + 4); }
                    None => break,
                }
            }
            let whole = print::http_response(&got).is_some();
            if whole || c.ended() {
                break parse(&got, c.ended());
            }
        }
        if now > last + patience_ms {
            break Err("it stopped answering");
        }
        core::hint::spin_loop();
    };
    // Say goodbye properly, briefly; then the slot is free again.
    lan.conns[k].close();
    let until = ms() + 200;
    while ms() < until && !lan.conns[k].gone() {
        lan.poll(card, ms());
    }
    lan.conns[k].abort();
    result
}

/// An HTTP answer taken apart (`closed`: the other side has finished, so what's there is all).
fn parse(got: &[u8], closed: bool) -> Result<scan::Response, &'static str> {
    let head_end = got.windows(4).position(|w| w == b"\r\n\r\n").ok_or("it answered with something that isn't HTTP")?;
    let head = core::str::from_utf8(&got[..head_end]).unwrap_or("");
    let lower = head.to_ascii_lowercase();
    let chunked = lower.contains("transfer-encoding: chunked");
    let location = head.split("\r\n").find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case("location").then(|| String::from(v.trim()))
    });
    let (status, body) = match print::http_response(got) {
        Some((status, body)) => (status, body),
        // No length given: everything up to the close.
        None if closed => (head.split(' ').nth(1).and_then(|s| s.parse().ok()).ok_or("it answered with something that isn't HTTP")?, &got[head_end + 4..]),
        None => return Err("its answer was cut short"),
    };
    Ok(scan::Response { status, location, body: if chunked { print::dechunk(body) } else { body.to_vec() } })
}
