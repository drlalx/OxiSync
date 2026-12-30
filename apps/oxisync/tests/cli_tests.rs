//! CLI smoke tests for the unified `oxisync` binary.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::process::Command;

#[test]
fn cli_version_ignore_test_conflicts_and_doctor() {
    let bin = env!("CARGO_BIN_EXE_oxisync");

    let ver = Command::new(bin).arg("version").output().unwrap();
    assert!(ver.status.success());
    assert!(String::from_utf8(ver.stdout).unwrap().contains("oxisync v"));

    let dir = std::env::temp_dir().join(format!("oxisync-cli-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ignore_path = dir.join(".stignore");
    std::fs::write(&ignore_path, "(?d)*.tmp\n").unwrap();

    let ig = Command::new(bin)
        .args(["ignore-test", "--ignore-file"])
        .arg(&ignore_path)
        .arg("notes.tmp")
        .output()
        .unwrap();
    assert!(ig.status.success());
    let ig_out = String::from_utf8(ig.stdout).unwrap();
    assert!(ig_out.contains("ignored=true"));
    assert!(ig_out.contains("deletable=true"));

    let conf = Command::new(bin)
        .args(["conflicts", "--folder"])
        .arg(&dir)
        .output()
        .unwrap();
    assert!(conf.status.success());

    let doc = Command::new(bin).arg("doctor").output().unwrap();
    assert!(doc.status.success());
    assert!(
        String::from_utf8(doc.stdout)
            .unwrap()
            .contains("oxisync doctor")
    );

    let _ = std::fs::remove_dir_all(&dir);
}
