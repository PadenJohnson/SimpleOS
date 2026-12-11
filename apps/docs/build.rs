// Linked at the address every Theos app starts at (../app.ld).
fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{}/../app.ld", dir);
    println!("cargo:rerun-if-changed=../app.ld");
}
