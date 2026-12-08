//! Linux: links the binary non-PIE: no startup relocations (184 KB of `.rela.dyn` gone), about
//! 170 KB smaller, a little less work before `main`. Only for the binary (`-bins`), so proc-macros
//! and test harnesses are untouched, and only for Linux targets (not Windows, not macOS).
//!
//! Windows: embeds `icon/tana.ico` as icon resource 1, which Explorer, the taskbar and the Start
//! Menu shortcut show, and which the window loads as its own icon.

#![expect(clippy::panic, reason = "a build that cannot embed the icon must stop")]

use std::path::PathBuf;
use std::{env, fs};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let icon = manifest_dir.join("icon").join("tana.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => println!("cargo:rustc-link-arg-bins=-no-pie"),
        Ok("windows") => embed_icon(&icon),
        _ => {}
    }
}

fn embed_icon(icon: &std::path::Path) {
    let path = fs::canonicalize(icon)
        .unwrap_or_else(|error| panic!("cannot find {}: {error}", icon.display()))
        .display()
        .to_string()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap_or_default()).join("tana.rc");
    fs::write(&out, format!("1 ICON \"{path}\"\n"))
        .unwrap_or_else(|error| panic!("cannot write {}: {error}", out.display()));
    if let Err(error) = embed_resource::compile(&out, embed_resource::NONE).manifest_required() {
        panic!("cannot embed the icon: {error}");
    }
}
