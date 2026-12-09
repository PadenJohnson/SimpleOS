//! Build script: links the kernel with `linker.ld`, builds the separate apps (`apps/`) that
//! go inside it, and stamps it with the commit it was built from and that commit's time
//! (shown on the crash screen and used to tell which of two Solon versions is newer when
//! updating from a USB drive).

use std::env;
use std::process::Command;

fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    // PCs (x86-64) and 64-bit ARM computers (the Raspberry Pi) have a linker script each.
    let script = if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64") { "linker-aarch64.ld" } else { "linker.ld" };
    println!("cargo:rustc-link-arg=-T{dir}/{script}");
    println!("cargo:rerun-if-changed={script}");
    // The separate apps (apps/): programs of their own for the same kind of computer,
    // built here and kept inside the kernel's file (`user.rs` starts them). Their own build
    // directory, and none of this build's settings handed down.
    let arm = env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64");
    let (target, built) = if arm { (String::from("aarch64-unknown-none"), "aarch64-unknown-none") } else { (format!("{dir}/apps/x86_64-solon-app.json"), "x86_64-solon-app") };
    let out = format!("{dir}/target/apps");
    let mut cargo = Command::new(env::var("CARGO").unwrap_or_else(|_| String::from("cargo")));
    cargo.current_dir(format!("{dir}/apps")).args(["build", "--release", "--target", &target, "--target-dir", &out]);
    for v in ["CARGO_ENCODED_RUSTFLAGS", "RUSTFLAGS", "CARGO_TARGET_DIR", "CARGO_BUILD_TARGET", "CARGO_BUILD_RUSTFLAGS", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER"] {
        cargo.env_remove(v);
    }
    match cargo.status() {
        Ok(s) if s.success() => {}
        other => panic!("building the separate apps (apps/) failed: {other:?}"),
    }
    println!("cargo:rustc-env=SOLON_APPS={out}/{built}/release");
    println!("cargo:rerun-if-changed=apps");
    // Which commit this kernel was built from (shown on the crash screen, so a photo of it
    // can be matched to the right kernel to look up addresses with `mkimg sym`).
    let commit = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| String::from("unknown"));
    let dirty = Command::new("git").args(["status", "--porcelain", "--untracked-files=no"]).output().map(|o| !o.stdout.is_empty()).unwrap_or(false);
    println!("cargo:rustc-env=SOLON_BUILD={}{}", commit, if dirty { "+" } else { "" });
    let time = Command::new("git").args(["log", "-1", "--format=%ct"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| String::from("0"));
    println!("cargo:rustc-env=SOLON_BUILD_TIME={}", time);
    // A new commit moves HEAD or the branch it's on. (Not .git/index: `git status` rewrites it
    // just to refresh its timestamps, which made every build after one start from scratch.)
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=.git/refs/heads");
    println!("cargo:rerun-if-changed=.git/packed-refs");
    println!("cargo:rerun-if-changed=src");
    // (`solon_app` is set when kernel files are built into an app that runs separately.)
    println!("cargo::rustc-check-cfg=cfg(solon_app)");
}
