//! mailtest: runs Theos's offline email reader (src/mail.rs) over .eml and .mbox files and
//! prints what it made of each message, for checking against the originals.
//!
//! Usage: mailtest <file.eml|file.mbox> [...]   (also writes each attachment to /tmp for CRC)

extern crate alloc;

#[path = "../../../src/html.rs"]
#[allow(dead_code)]
mod html;
#[path = "../../../src/mail.rs"]
#[allow(dead_code)]
mod mail;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let save = std::env::var("SAVE_DIR").ok();
    for path in &args[1..] {
        let raw = std::fs::read(path).expect("file");
        let msgs = mail::messages(&raw);
        println!("== {} : {} message(s) ==", path, msgs.len());
        for (i, m) in msgs.iter().enumerate() {
            let preview: String = m.text.chars().take(100).collect();
            let preview = preview.replace('\n', " / ");
            println!(
                "[{i}] FROM={} | WHO={} | SUBJ={} | EPOCH={} | HTML={} | ATT={} | TEXTLEN={}",
                m.from, m.who(), m.subject, m.epoch, m.html.is_some(), m.attachments.len(), m.text.len()
            );
            println!("     TEXT: {preview}");
            for a in &m.attachments {
                let crc = crc32(&a.data);
                println!("     ATTACH: {} ({} bytes, {}, crc {:08x})", a.name, a.data.len(), a.mime, crc);
                if let Some(dir) = &save {
                    let _ = std::fs::write(format!("{dir}/{}", a.name), &a.data);
                }
            }
        }
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (!(crc & 1)).wrapping_add(1));
        }
    }
    !crc
}
