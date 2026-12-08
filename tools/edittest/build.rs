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
    s.push_str("pub mod photos {\n    use alloc::string::String;\n    use alloc::vec::Vec;\n    use crate::gfx::{text_width, Size};\n");
    s.push_str(&cut(&format!("{}/photos.rs", root), "pub fn ellipsize_left", "\n}\n"));
    s.push_str("\n}\n");
    s.push_str(&cut(&format!("{}/photos.rs", root), "pub fn ellipsize(", "\n}\n"));
    s.push_str("\n}\n}\n");
    s.push_str("pub mod textedit {\n    use alloc::string::String;\n    use alloc::vec::Vec;\n");
    s.push_str(&cut(&format!("{}/textedit.rs", root), "/// Windows-1252 bytes", "pub fn load("));
    s.push_str("}\n");
    fs::write(format!("{}/lifted.rs", out), s).unwrap();
}
