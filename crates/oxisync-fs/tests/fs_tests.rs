//! Integration tests for `oxisync-fs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::time::Duration;

use oxisync_config::IgnoreMatcher;
use oxisync_fs::{
    ConflictResolution, FolderWatcher, MAX_BLOCK_SIZE, MIN_BLOCK_SIZE, VersioningPolicy,
    archive_file, atomic_write_file, block_size_for_file, cleanup_versions, conflict_name,
    find_conflicts, original_path_for_conflict, resolve_conflict, safe_join, scan_folder,
    temp_name_for, versioned_file_name,
};

#[test]
fn block_size_scales_according_to_syncthing_spec() {
    assert_eq!(block_size_for_file(0), MIN_BLOCK_SIZE);
    assert_eq!(block_size_for_file(2000 * 128 * 1024), MIN_BLOCK_SIZE);
    assert_eq!(block_size_for_file(2000 * 128 * 1024 + 1), 256 * 1024);
    assert_eq!(
        block_size_for_file(100 * 1024 * 1024 * 1024),
        MAX_BLOCK_SIZE
    );
}

#[test]
fn safe_join_blocks_traversal_and_atomic_write_succeeds() {
    let dir = std::env::temp_dir().join(format!("oxisync-fs-atomic-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    assert!(safe_join(&dir, "../escape").is_err());
    assert!(safe_join(&dir, "/abs").is_err());
    assert!(safe_join(&dir, "a\\b").is_err());
    assert_eq!(temp_name_for("doc.pdf"), ".syncthing.doc.pdf.tmp");

    let dest = atomic_write_file(&dir, "sub/doc.txt", b"hello atomic").unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), b"hello atomic");
    assert!(!dir.join("sub/.syncthing.doc.txt.tmp").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn scanner_requires_marker_and_respects_stignore() {
    let dir = std::env::temp_dir().join(format!("oxisync-fs-scan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ignores = IgnoreMatcher::parse("*.log\n").unwrap();

    // Missing marker must error.
    assert!(scan_folder(&dir, ".stfolder", &ignores).is_err());

    std::fs::create_dir_all(dir.join(".stfolder")).unwrap();
    std::fs::write(dir.join("keep.txt"), b"abc").unwrap();
    std::fs::write(dir.join("skip.log"), b"ignored").unwrap();
    std::fs::write(dir.join(".syncthing.partial.tmp"), b"tmp").unwrap();

    let entries = scan_folder(&dir, ".stfolder", &ignores).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "keep.txt");
    assert_eq!(entries[0].size, 3);
    assert_eq!(entries[0].blocks.len(), 1);
    assert_eq!(entries[0].blocks[0].hash.len(), 32);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn versioning_archives_and_simple_cleanup_keeps_latest() {
    let dir = std::env::temp_dir().join(format!("oxisync-fs-ver-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    assert_eq!(
        versioned_file_name("report.pdf", "20261230-050000"),
        "report~20261230-050000.pdf"
    );

    for ts in ["20261230-050001", "20261230-050002", "20261230-050003"] {
        std::fs::write(dir.join("notes.txt"), ts.as_bytes()).unwrap();
        let _ = archive_file(&dir, "notes.txt", ts).unwrap();
    }

    let removed = cleanup_versions(&dir, VersioningPolicy::Simple { keep: 1 }, 0).unwrap();
    assert_eq!(removed, 2);
    assert!(dir.join(".stversions/notes~20261230-050003.txt").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn conflict_naming_detection_and_resolution() {
    let cname = conflict_name("dir/a.txt", "20261230-050000", "VZYTH7D-EXTRA");
    assert_eq!(cname, "dir/a.sync-conflict-20261230-050000-VZYTH7D.txt");
    assert_eq!(
        original_path_for_conflict(&cname).as_deref(),
        Some("dir/a.txt")
    );

    let dir = std::env::temp_dir().join(format!("oxisync-fs-conf-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("dir")).unwrap();
    std::fs::write(dir.join("dir/a.txt"), b"orig").unwrap();
    std::fs::write(dir.join(&cname), b"conflict").unwrap();

    let found = find_conflicts(&dir).unwrap();
    assert_eq!(found, vec![cname.clone()]);

    resolve_conflict(&dir, &cname, ConflictResolution::KeepConflict).unwrap();
    assert_eq!(std::fs::read(dir.join("dir/a.txt")).unwrap(), b"conflict");
    assert!(!dir.join(&cname).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn watcher_reports_non_ignored_file_creation() {
    let dir = std::env::temp_dir().join(format!("oxisync-fs-watch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let ignores = IgnoreMatcher::parse("*.tmp\n").unwrap();
    let watcher = FolderWatcher::start(&dir, ignores).unwrap();
    std::fs::write(dir.join("ignored.tmp"), b"x").unwrap();
    std::fs::write(dir.join("hello.txt"), b"world").unwrap();

    let changed = watcher.recv_changed_path(Duration::from_secs(3));
    assert_eq!(changed.as_deref(), Some("hello.txt"));
    let _ = std::fs::remove_dir_all(&dir);
}
