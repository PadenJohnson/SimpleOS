# The local network: printers in the house, and never the internet

*Started 2026-12-05. Source: [`src/net`](../src/net) (the rules), [`src/lan.rs`](../src/lan.rs)
(the kernel's side), [`src/e1000.rs`](../src/e1000.rs), [`src/rtl8169.rs`](../src/rtl8169.rs)
(the cards); tests: [`tools/nettest`](../tools/nettest).*

## The question

Could SimpleOS use wireless devices, a Wi-Fi printer above all, without becoming an
operating system that's on the internet?

Yes, because those are two different things. A network printer needs the computer to
exchange packets with it across the cable or the radio the two share. The internet is
everything on the far side of the router. SimpleOS now does the first and is built so that
it cannot do the second.

## What keeps it local

Not a setting, and not a filter in front of something that could otherwise reach out: the
parts that reaching out needs aren't there.

- **No way out is ever learnt.** The computer's address comes from the network's DHCP
  server. Such a server also offers the router's address and name servers; SimpleOS doesn't
  ask for them and doesn't read them if they're sent. There is no routing table at all,
  only one question: *is this address on my own link?*
- **Nothing is sent further than the link.** Every packet passes one test (`Lan::near`): the
  destination is in this network's own range, in the link-local range, or is the link's
  broadcast or printer-finding group address. Anything else is refused before it reaches
  the card, and counted. What is sent carries a hop limit of 1, so a router handed such a
  packet by mistake would have to drop it. (The printer-finding questions carry 255, which
  their standard asks for, to an address routers never pass on.)
- **Nothing from further away is heard.** A packet whose sender isn't on the link is
  dropped before anything looks inside.
- **No names from outside.** Printers are found by asking the link itself. There is no DNS
  client.
- **Nothing listens.** Connections are only opened from SimpleOS, to a printer or scanner it
  found. A connection attempt from another machine gets no answer at all, and neither does
  a ping.
- **No IPv6**, whose addresses are world-wide by design. IPv4 only.
- **It says nothing about itself.** No computer name is given to the DHCP server, and
  SimpleOS announces no services; it only asks who prints and scans.
- **Off until you turn it on.** "Find network printers" in Printers switches it on (and off
  again). Until then the network card isn't even started.

So the worst a wrong click, a strange file or a mistake in a program could do is talk to
the printer.

## What it does

**Finds printers and scanners** the way AirPrint does: a question to the link's group
address (multicast DNS with DNS service discovery) for who offers printing by IPP, scanning
by eSCL, or takes print data straight on a port; each answers with its name, port, what it
can do and its address. Asked after 1, 2, 4 and 8 seconds, then once a minute while Printers
is open and every five otherwise. One that says goodbye, or stops answering, leaves the
list.

**Prints and scans** exactly as over USB: the printer is asked what it can do (IPP's
Get-Printer-Attributes), jobs go as PWG or Apple raster inside an IPP Print-Job, scans come
by eSCL. Only the wire underneath differs: a TCP connection instead of USB pipes. Older
network printers that only take data on port 9100 get PCL, PCL 6 or PostScript there. A
printer and its scanner are shown as one device, as a USB printer-scanner is.

**Gets an address** from the house's router (DHCP), renewed halfway through its time. With
nothing handing addresses out (a cable straight from the computer to a printer) it takes
one from the link-local range after checking nobody has it, as the printer does too.

**TCP** is the part SimpleOS needs: connections it opens, data in order with nothing lost
(sent again when not confirmed in time, or when the other side says three times that
something is missing), respect for the room the other side has, a gentle start.

## Which connections work

| | |
|---|---|
| **A cable to the router** | Works. A Wi-Fi printer on that router is then on the same network as the computer, and is found. This is how a desktop PC is usually connected anyway. |
| **A cable straight to the printer** | Works (both pick link-local addresses). |
| **The computer's own Wi-Fi** | Intel's Centrino Advanced-N 6205 (joined a WPA2 network and got an address on a Latitude E6530), and the 6200 and Ultimate-N 6300; WPA2 or an open network: see below. Other Wi-Fi is named in Printers and the log, with the cable suggested. |

Network cards: Intel's wired ones (82540EM "e1000", 82574L and the rest of the "e1000e"
family, and the ones built into Intel chipsets: 82567, 82577/8/9, I217, I218, I219), and
Realtek's RTL8111/8168/8169/810x and RTL8125. A card that isn't one of these is named in
the log (`net: ...`) with "no driver in Solon yet".

## Wi-Fi

A Wi-Fi network is just another link: everything above runs on it unchanged, with the same
rules. Joining one takes two parts.

**The station** (`src/wifi`), the same for every chip, all in software: looking round for
networks (each channel in turn, asking "who's there?" where that's allowed and only
listening where it isn't), joining (authentication and association), and **WPA2**: the
password and the network's name make the key (PBKDF2), the four-way handshake proves it and
sets up the encryption, the group key handshake keeps up with the router changing its key
for broadcasts, and every frame is encrypted and checked with CCMP (AES), refusing old
frames played again. The router's description of its security in the handshake must match
its beacons, or the station leaves (someone may be trying to make it use weaker security).
Open networks work too. Not supported, and said so in plain words: WPA3-only networks,
company networks that sign in with a user name (802.1X), mixed WPA/WPA2 routers that still
send broadcasts with TKIP, and WEP.

**The radio driver**, one per family of chips. The first (`src/iwl.rs`) is for Intel's
Centrino Advanced-N 6205, the Wi-Fi in Dell's Latitude E6530 the tests run on and in many
laptops from 2011 to 2013, and the 6200 and Ultimate-N 6300 before it. The chip runs
Intel's firmware (linux-firmware's `iwlwifi-6000g2a-6.ucode`, or `iwlwifi-6000-4.ucode` for
the older two), which the Solon stick carries in its `firmware` folder
(`tools/get-bt-firmware.sh` fetches it with the Bluetooth firmware). At each start the
driver loads the firmware's first image, which measures the radio, keeps the results, then
loads the image that runs it and hands it the results; after that it tunes the radio and
carries frames. Its relations that share their aerials with Bluetooth (6230, 1030, 2200,
2230) need more than this, and other makers' chips need drivers of their own.

**In Printers**, the Wi-Fi button lists the networks heard (with their signal, a padlock
when they need a password, and why when Solon can't join one); pick the house's network,
type its password (Show shows it), Join. A network joined is joined by itself the next time
the local network goes on. What's kept, in `WiFi.txt` in the library, is each network's
name and the key worked out from its password, not the password itself. A laptop with a
network socket too uses the cable until a Wi-Fi network is joined; "Use the cable" goes
back. The Wi-Fi direct networks some printers make for themselves (a printer's own little
network, with no router and no internet on it at all) are joined the same way.

## How it's checked

`tools/nettest` runs the same source against a pretend house on another computer: 27
checks. The address from a DHCP server, without asking for a router or name servers and
without giving a name; the rule for near and far; renewal; a link-local address after three
questions when nobody hands addresses out, another when someone has the one tried, and the
server's when one appears later; the printer found by asking the link, its name kept whole
with dots and accents in it, gone when it says goodbye or falls silent; three thousand
damaged answers survived. A 300 KB job arrives whole, also through a cable that loses one
frame in nine each way, and through a printer whose buffer is full for a while; a closed
port, a machine that isn't there and a printer switched off mid-job are each given up on
with the reason. And: connecting or sending beyond the link is refused with nothing going
out; strangers get no answer (packets from the internet through the router, a neighbour
trying seven ports, pings); every packet sent in the whole run stayed on the link with a
hop limit of 1 (255 to the group address), none of them IPv6; switched off, nothing is
sent at all.

`tools/nettest/house.py` is a real house in a virtual machine: Debian as the router
(dnsmasq) and as a network printer (CUPS' ippeveprinter, the IPP Everywhere reference
printer, announced by Avahi) that also scans, on a cable SimpleOS's emulator plugs into.
There SimpleOS got its address, found "Spare room printer" by itself, showed what it can
do, printed a test page (the printer's copy is a whole Letter page at 300 dpi, the same as
a USB printer gets) and scanned a page into Photos (byte for byte the one served). The
same with no DHCP server, on link-local addresses. Everything on the cable was recorded
there: every packet from SimpleOS had a hop limit of 1 or (to the group address) 255, none
went to or came from an address off the link, and none was IPv6.

`tools/wifitest` runs the Wi-Fi station's source on a computer: 19 checks of its parts
(the standards' own examples for SHA-1, HMAC, PBKDF2, the key expansion, AES key wrap and
CCMP; reading beacons; frames), then, with `house.py wifi`, against a real router: Linux's
hostapd on a simulated radio in the virtual house, with its DHCP server, printer and
scanner. There the station found the network by looking round (channel 6, WPA2), was turned
away with a wrong password and said so, joined with the right one (the four-way handshake
in 58 ms), got an address, found the printer by asking the network (multicast, decrypted
with the group key), asked it what it can do and sent it a 60 KB print job, all encrypted,
then kept going when the router changed its group key: 26 checks. hostapd's own log agrees
("pairwise key handshake completed", "group key handshake completed").

*Waiting for a try on a real PC*: the Intel cards built into chipsets and the Realtek ones
were written from their descriptions (QEMU has the two plain Intel ones); the log says how
starting the card went. On the Latitude E6530 the built-in 82579LM started and saw the
cable at 1000 Mbit/s, but no address came from the router; the card now says more in the log
(what it counted, received and sent), tells the computer's management engine that a driver
has it, turns off receive features the firmware may have left on, and asks for an address
for longer before taking a link-local one.

**The Wi-Fi on a real laptop** (the Latitude E6530's Centrino Advanced-N 6205, its first
try, 2026-12-05): its firmware (18.168.6.1) loaded and said it was alive, the radio
calibrated (6 results), the runtime firmware started, the whole start took 412 ms; looking
round all 37 channels the chip's memory allows found 9 networks; the house's WPA2 network
was joined (associated, the four-way handshake done) and the router's DHCP server gave an
address over it. No emulator pretends to be a Wi-Fi chip, so that was the driver's first run
anywhere. It says in the log how each step went (the chip's memory, the firmware's two
images, the calibration, each channel, and why a frame wasn't delivered), and the boot
option `testwifi` shows the Printers Wi-Fi panel with made-up networks, to look at it in an
emulator.
