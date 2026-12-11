//! zimtest: Theos's ZIM reader (src/zim.rs) and xz decoder (src/xz.rs) on the host PC.
//!
//!   cargo run --release --target <this computer> -- file.zim [search words]
//!       the file's metadata, main page, a title search, and every article and picture read
//!   cargo run --release --target <this computer> -- xz file.xz original
//!       an xz file decoded and compared with the original
//!   cargo run --release --target <this computer> -- file.zim --dump C/Paris
//!       one entry's content, to standard output

extern crate alloc;

macro_rules! kprintln {
    ($($t:tt)*) => { println!($($t)*) };
}

#[path = "../../../src/math/rand.rs"]
pub mod math_rand;
/// (What the shared files reach as `crate::math::rand`.)
mod math {
    pub use super::math_rand as rand;
}
#[path = "../../../src/xz.rs"]
mod xz;
#[path = "../../../src/zim.rs"]
#[allow(dead_code)]
mod zim;

use std::io::{Read, Seek, SeekFrom};

struct File(std::fs::File);

impl zim::At for File {
    fn at(&mut self, off: u64, len: usize) -> Option<Vec<u8>> {
        if std::env::var("ZIMTEST_TRACE").is_ok() && len > 4096 {
            eprintln!("read {off} {len}");
        }
        self.0.seek(SeekFrom::Start(off)).ok()?;
        let mut v = Vec::new();
        (&mut self.0).take(len as u64).read_to_end(&mut v).ok()?;
        Some(v)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("xz") {
        let packed = std::fs::read(&args[2]).unwrap();
        let want = std::fs::read(&args[3]).unwrap();
        let t = std::time::Instant::now();
        match xz::decompress(&packed, want.len()) {
            Some(got) if got == want => println!("ok    {} ({} bytes, {:?})", args[2], got.len(), t.elapsed()),
            Some(got) => {
                let at = got.iter().zip(&want).position(|(a, b)| a != b).unwrap_or(got.len().min(want.len()));
                println!("FAIL  {}: {} bytes, want {}, first difference at {}", args[2], got.len(), want.len(), at);
                std::process::exit(1);
            }
            None => {
                println!("FAIL  {}: couldn't be decoded", args[2]);
                std::process::exit(1);
            }
        }
        return;
    }
    let mut f = File(std::fs::File::open(&args[1]).unwrap());
    let mut z = zim::Zim::open(&mut f).unwrap();
    if args.get(2).map(|s| s.as_str()) == Some("--dump") {
        // One entry's content to standard output: --dump C/Paris
        let (ns, url) = args[3].split_once('/').unwrap();
        let i = z.find(&mut f, ns.as_bytes()[0], url).expect("not found");
        let (_, d) = z.content(&mut f, i).unwrap();
        use std::io::Write;
        std::io::stdout().write_all(&d).unwrap();
        return;
    }
    for m in ["Title", "Description", "Language", "Date", "Creator"] {
        println!("{m}: {:?}", z.meta(&mut f, m));
    }
    let main = z.main_page(&mut f).expect("no main page");
    let e = z.entry(&mut f, main).unwrap();
    let (mime, html) = z.content(&mut f, main).unwrap();
    println!("main page: {} {:?} ({}, {} bytes)", e.ns as char, e.url, mime, html.len());
    let q = args.get(2).cloned().unwrap_or_else(|| String::from("ra"));
    let t = std::time::Instant::now();
    let found = z.search(&mut f, &q, 12);
    println!("search {:?} ({:?}):", q, t.elapsed());
    for (i, title) in &found {
        let e = z.entry(&mut f, *i).unwrap();
        println!("    {title}  ->  {}", e.url);
    }
    // Everything readable? (Big files only with --all: it takes a while.)
    if z.entries > 20000 && !args.iter().any(|a| a == "--all") {
        return;
    }
    let (mut articles, mut pictures, mut bytes, mut bad) = (0, 0, 0usize, 0);
    let t = std::time::Instant::now();
    for i in 0..z.entries {
        let e = z.entry(&mut f, i).unwrap();
        if let zim::Kind::Blob { mime, .. } = e.kind {
            let m = String::from(z.mime(mime));
            match z.content(&mut f, i) {
                Some((_, d)) => {
                    bytes += d.len();
                    if m.starts_with("text/html") {
                        articles += 1;
                        if !String::from_utf8_lossy(&d[..d.len().min(400)]).to_lowercase().contains("<html") {
                            println!("odd article {}: {:?}", e.url, String::from_utf8_lossy(&d[..d.len().min(80)]));
                        }
                    } else if m.starts_with("image/") {
                        pictures += 1;
                    }
                }
                None => {
                    println!("FAIL  can't read {} {:?}", e.ns as char, e.url);
                    bad += 1;
                }
            }
        }
        // Every path must be found by binary search.
        if z.find(&mut f, e.ns, &e.url) != Some(i) {
            println!("FAIL  {} {:?} not found by path", e.ns as char, e.url);
            bad += 1;
        }
    }
    println!("{articles} articles, {pictures} pictures, {bytes} bytes read in {:?}; {bad} problems", t.elapsed());
    if bad > 0 {
        std::process::exit(1);
    }
}
