// Solon's font file is built here for an app: it reads the fonts where Solon shows them
// instead of carrying its own copy (src/font.rs, `solon_app`).
fn main() {
    println!("cargo::rustc-check-cfg=cfg(solon_app)");
    println!("cargo:rustc-cfg=solon_app");
    println!("cargo:rerun-if-changed=../../src");
}
