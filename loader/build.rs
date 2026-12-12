// The old BIOS's two stages are linked at fixed addresses (src/bios/*.ld); the UEFI programs
// need nothing here.
fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("theos-bios") {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo:rustc-link-arg-bin=theosboot-bios=-T{}/src/bios/stage2.ld", dir);
        println!("cargo:rustc-link-arg-bin=theosboot-mbr=-T{}/src/bios/mbr.ld", dir);
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/bios/stage2.ld");
    println!("cargo:rerun-if-changed=src/bios/mbr.ld");
}
