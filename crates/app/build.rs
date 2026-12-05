//! Links the Linux binary non-PIE: no startup relocations (184 KB of `.rela.dyn` gone), about
//! 170 KB smaller, a little less work before `main`. Only for the binary (`-bins`), so proc-macros
//! and test harnesses are untouched, and only for Linux targets (not Windows, not macOS).
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-arg-bins=-no-pie");
    }
}
