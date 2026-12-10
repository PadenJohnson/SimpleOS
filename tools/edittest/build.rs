// The few things Writer and Spreadsheets take from kernel files that aren't compiled here
// (the document shell, printing, Photos, the Text Editor), cut out of those files, so the
// editors are tested against exactly what the kernel has.
use std::fs;

fn cut(path: &str, from: &str, to: &str) -> String {
    println!("cargo:rerun-if-changed={}", path);
    let src = fs::read_to_string(path).unwrap();
    let a = src.find(from).unwrap_or_else(|| panic!("{}: no {:?}", path, from));
    let b = src[a..].find(to).map(|k| a + k).unwrap_or_else(|| panic!("{}: no {:?} after {:?}", path, to, from));
    src[a..b].to_string()
}

fn main() {
    let root = "../../src";
    let out = std::env::var("OUT_DIR").unwrap();
    let mut s = String::new();
    s.push_str("pub mod docshell {\n    use alloc::string::String;\n    use alloc::vec::Vec;\n    use crate::gfx::{rgb, Canvas, Rect};\n    use crate::print::Paper;\n");
    s.push_str(&cut(&format!("{}/docshell.rs", root), "pub const INK", "const ROW_H"));
    s.push_str(&cut(&format!("{}/docshell.rs", root), "/// What an editor wants from the shell.", "struct Item"));
    s.push_str("}\n");
    s.push_str("pub mod print {\n");
    s.push_str(&cut(&format!("{}/print.rs", root), "#[derive(Clone, Copy, PartialEq, Eq, Debug)]\npub enum Paper", "    /// IPP / PWG media name."));
    s.push_str("}\n}\n");
    // (Cutting text to a width is `gfx`'s now, compiled here whole; Photos only passes it on.)
    s.push_str("pub mod photos {\n    pub use crate::gfx::{ellipsize, ellipsize_left};\n}\n");
    // (Which files Writer opens: the kernel's list, as the docs program has it.)
    s.push_str("pub mod docapps {\n");
    s.push_str(&cut(&format!("{}/docapps.rs", root), "pub const WRITER", "pub const PDF"));
    s.push_str("}\n");
    s.push_str("pub mod textedit {\n    use alloc::string::String;\n    use alloc::vec::Vec;\n");
    // (The Text Editor runs separately now: its source is in apps/docs.)
    s.push_str(&cut("../../apps/docs/src/textedit.rs", "/// Windows-1252 bytes", "pub fn load("));
    s.push_str("}\n");
    fs::write(format!("{}/lifted.rs", out), s).unwrap();
}
