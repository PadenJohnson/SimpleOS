//! Host tests for Writer and Spreadsheets: the real editors (src/writer, src/sheetui.rs,
//! src/doc) driven by key presses and clicks on their own buttons, what they do checked in
//! the document, and their Word and Excel files saved and read back.
//!
//!   edittest [out-folder]    every check; pictures of the pages and the files go in the folder

extern crate alloc;

macro_rules! kprintln {
    ($($t:tt)*) => { println!($($t)*) };
}

#[path = "../../../src/video/bits.rs"]
#[allow(dead_code)]
pub mod bits;
#[path = "../../../src/video/tables.rs"]
#[allow(dead_code)]
pub mod tables;
#[path = "../../../src/video/h264d.rs"]
#[allow(dead_code)]
pub mod h264d;
#[path = "../../../src/video/h264cavlc.rs"]
#[allow(dead_code)]
pub mod h264cavlc;
#[path = "../../../src/video/h264cabac.rs"]
#[allow(dead_code)]
pub mod h264cabac;
#[path = "../../../src/video/h264.rs"]
#[allow(dead_code)]
pub mod h264;
#[path = "../../../src/video/aac.rs"]
#[allow(dead_code)]
pub mod aac;
#[path = "../../../src/video/mp4src.rs"]
#[allow(dead_code)]
pub mod mp4src;
#[path = "../../../src/video/mp4read.rs"]
#[allow(dead_code)]
pub mod mp4read;
#[path = "../../../src/video/avi.rs"]
#[allow(dead_code)]
pub mod avi;
/// The kernel's module layout, for `crate::video::...` paths.
mod video {
    pub use super::{aac, avi, bits, h264d, mp4read, mp4src, tables};
}
#[path = "../../../src/math/mod.rs"]
#[allow(dead_code)]
mod math;
#[path = "../../../src/raster.rs"]
#[allow(dead_code)]
mod raster;
#[path = "../../../src/font.rs"]
#[allow(dead_code)]
mod font;
#[path = "../../../src/gfx.rs"]
#[allow(dead_code)]
mod gfx;
#[path = "../../../src/image.rs"]
#[allow(dead_code)]
pub mod image;
#[path = "../../../src/media/mod.rs"]
#[allow(dead_code, unused_imports)]
mod media;
#[path = "../../../src/imgfmt/mod.rs"]
#[allow(dead_code)]
mod imgfmt;
#[path = "../../../src/pdf/mod.rs"]
#[allow(dead_code)]
mod pdf;
#[path = "../../../src/keymaps.rs"]
#[allow(dead_code)]
mod keymaps;
#[path = "../../../src/keys.rs"]
#[allow(dead_code)]
mod keys;
#[path = "../../../src/spell.rs"]
#[allow(dead_code)]
mod spell;
#[path = "../../../src/textfield.rs"]
#[allow(dead_code)]
mod textfield;
#[path = "../../../src/doc/mod.rs"]
#[allow(dead_code)]
mod doc;
#[path = "../../../apps/docs/src/writer/mod.rs"]
#[allow(dead_code)]
mod writer;
#[path = "../../../apps/docs/src/sheetui.rs"]
#[allow(dead_code)]
mod sheetui;
#[path = "../../../apps/docs/src/chartdraw.rs"]
#[allow(dead_code)]
mod chartdraw;

include!(concat!(env!("OUT_DIR"), "/lifted.rs"));

/// Stand-ins for the kernel's clock, cores and clicks.
#[allow(dead_code)]
mod rtc {
    pub fn fat_timestamp() -> u32 {
        (46 << 25) | (11 << 21) | (20 << 16) | (12 << 11)
    }
    pub fn date() -> (u16, u8, u8) {
        (2026, 12, 8)
    }
}
#[allow(dead_code)]
mod smp {
    pub fn can_spawn() -> bool {
        false
    }
    pub fn spawn(t: Box<dyn FnOnce() + Send>) -> Result<(), Box<dyn FnOnce() + Send>> {
        Err(t)
    }
    pub fn sleep_on(_w: &core::sync::atomic::AtomicU64, _seen: u64) {}
    pub fn threads() -> usize {
        1
    }
    pub fn run(n: usize, f: &(dyn Fn(usize) + Sync)) {
        (0..n).for_each(f)
    }
}
mod cpu {
    pub fn now_us() -> u64 {
        static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        T0.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64
    }
}
mod clicks {
    pub fn double(last: u64, now: u64) -> bool {
        now.saturating_sub(last) <= 40
    }
}

#[allow(dead_code)]
mod drive;
mod writer_checks;
mod key_checks;
mod sheet_checks;
mod zip_checks;

mod layout_demo;

fn main() {
    if std::env::args().nth(1).as_deref() == Some("glyphcheck") {
        let mut f = font::FONTS.lock();
        for face in [font::Face::Sans, font::Face::Serif, font::Face::SerifItalic] {
            let mut g = |c: char| f.face_for(face, c);
            let _ = &mut g;
            let missing: String = "±√∑∫∏≤≥≠×÷∞→←↔⇒∂∇∈∉⊂∪∩∀∃αβγδεζηθικλμνξοπρστυφχψωΓΔΘΛΞΠΣΦΨΩ·…′″∘⋅−∓≈≡∝°ℝℕ∮∬⟨⟩⌊⌋⌈⌉".chars().filter(|&c| f.glyph_index(face, c) == 0 && f.face_for(face, c) == face).collect();
            println!("{:?} missing: {}", face, missing);
        }
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("layout") {
        layout_demo::run(&std::env::args().nth(2).unwrap_or_else(|| String::from(".")));
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("showcase") {
        let out = std::env::args().nth(2).unwrap_or_else(|| String::from("."));
        writer_checks::showcase(&out);
        sheet_checks::showcase(&out);
        return;
    }
    let out = std::env::args().nth(1).unwrap_or_else(|| String::from("edittest-out"));
    std::fs::create_dir_all(&out).unwrap();
    let mut t = drive::Tally::new(&out);
    writer_checks::run(&mut t);
    sheet_checks::run(&mut t);
    key_checks::run(&mut t);
    zip_checks::run(&mut t);
    t.finish();
}
