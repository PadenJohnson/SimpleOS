//! Wi-Fi: joining the house's wireless network, so the local network (`net`) can reach
//! the printers and scanners on it, with all of `net`'s rules unchanged: a Wi-Fi network is
//! just another link, and nothing beyond it is ever talked to.
//!
//! Two parts: the station (`sta`: finding networks, joining, WPA2, encryption, all in
//! software) over a `Radio`, which only has to tune to a channel and send and receive
//! 802.11 frames: Intel's chips (`iwl.rs` in the kernel), and in `tools/wifitest` a real
//! access point (hostapd on Linux's simulated radio). `Wifi` puts the two together as a
//! network card (`net::Nic`).

pub mod crypto;
pub mod frame;
pub mod sta;

use alloc::vec::Vec;

pub use frame::{Bss, Mac};
#[allow(unused_imports)]
pub use sta::{Phase, Problem, Station};

/// A radio, as the station needs it.
pub trait Radio {
    fn mac(&self) -> Mac;
    /// The channels this computer may use, and whether "who's there?" may be sent on each
    /// (else only listening).
    fn channels(&self) -> Vec<(u8, bool)>;
    /// Listen (and send) on a channel, with no network joined.
    fn tune(&mut self, channel: u8) -> bool;
    /// Get ready to talk to one access point (before authenticating).
    fn join(&mut self, bss: &Bss) -> bool;
    /// The access point has accepted the station with this association ID.
    fn associated(&mut self, bss: &Bss, aid: u16) -> bool;
    /// Not joined any more.
    fn leave(&mut self);
    /// Send an 802.11 frame (without its checksum).
    fn send(&mut self, frame: &[u8]) -> bool;
    /// The next 802.11 frame received (without its checksum): its length, and the signal
    /// in dBm.
    fn receive(&mut self, buf: &mut [u8]) -> Option<(usize, i8)>;
}

/// A station and its radio, as a network card.
pub struct Wifi<R: Radio> {
    pub radio: R,
    pub sta: Station,
    clock: fn() -> u64,
}

impl<R: Radio> Wifi<R> {
    /// `clock`: milliseconds, from anywhere.
    pub fn new(radio: R, seed: &[u8], clock: fn() -> u64) -> Wifi<R> {
        let mac = radio.mac();
        Wifi { radio, sta: Station::new(mac, seed), clock }
    }

    pub fn tick(&mut self) {
        let now = (self.clock)();
        self.sta.tick(&mut self.radio, now);
    }

    pub fn scan(&mut self) {
        let now = (self.clock)();
        self.sta.scan(&mut self.radio, now);
    }

    pub fn connect(&mut self, ssid: &[u8], key: Option<[u8; 32]>) {
        let now = (self.clock)();
        self.sta.connect(&mut self.radio, ssid, key, now);
    }

    pub fn disconnect(&mut self) {
        self.sta.disconnect(&mut self.radio);
    }
}

impl<R: Radio> crate::net::Nic for Wifi<R> {
    fn mac(&self) -> Mac {
        self.sta.mac
    }
    fn link(&mut self) -> bool {
        self.sta.connected()
    }
    fn send(&mut self, frame: &[u8]) -> bool {
        self.sta.send(&mut self.radio, frame)
    }
    fn receive(&mut self, buf: &mut [u8]) -> Option<usize> {
        if self.sta.inbox.is_empty() {
            self.tick();
        }
        let f = self.sta.inbox.pop_front()?;
        let n = f.len().min(buf.len());
        buf[..n].copy_from_slice(&f[..n]);
        Some(n)
    }
}
