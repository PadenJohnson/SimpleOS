// Theos's font file is built here for an app: it reads the fonts where Theos shows them
// instead of carrying its own copy (src/font.rs, `theos_app`).
fn main() {
    println!("cargo::rustc-check-cfg=cfg(theos_app)");
    println!("cargo:rustc-cfg=theos_app");
    println!("cargo:rerun-if-changed=../../src");
}
