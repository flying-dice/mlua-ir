//! The macros through a re-export: tests/reexport/user uses every macro with mlua-ir and mlua reached only as
//! `neoc_module::{mlua_ir, mlua}`, and its own test runs the module it declares.

use std::path::Path;
use std::process::Command;

#[test]
fn the_macros_work_through_a_reexport() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/reexport/Cargo.toml");
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("reexport");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args(["test", "-q", "-p", "user", "--manifest-path"])
        .arg(&manifest)
        .arg("--target-dir")
        .arg(&target)
        .env_remove("RUSTFLAGS")
        .status()
        .expect("cargo runs");
    assert!(status.success(), "the re-exporting crate does not build or its test fails");
}
