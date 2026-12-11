// Theos's font file is built here for an app: it reads the fonts where Theos shows them
// instead of carrying its own copy (src/font.rs, `theos_app`).
fn main() {
    println!("cargo::rustc-check-cfg=cfg(theos_app)");
    println!("cargo:rustc-cfg=theos_app");
    // (Only this script decides the setting. The kernel's files the library builds in are
    // followed by Cargo itself, each one, as for any module; "rerun if anything in src
    // changes" here made every change anywhere in the kernel rebuild all eight apps.)
    println!("cargo:rerun-if-changed=build.rs");
}
