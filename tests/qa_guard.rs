//! QA guard: code at QA level Q2 or higher may only change together with
//! new evidence bound to the new fingerprint (doc/QA.md §5).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;
use xtask::guard::{Level, Unit, check, fingerprint, validate_paths};

fn unit(id: &str, level: Level, paths: &[&str], fp: &str) -> Unit {
    Unit {
        id: id.into(),
        level,
        paths: paths.iter().map(|p| (*p).to_owned()).collect(),
        fingerprint: fp.into(),
    }
}

fn files(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(p, c)| ((*p).to_owned(), (*c).to_owned()))
        .collect()
}

#[test]
fn level_parsing_rejects_typos_and_unknown_levels() {
    assert_eq!(Level::parse("Q2").unwrap(), Level::Q2);
    assert_eq!(Level::parse("Q3").unwrap(), Level::Q3);
    assert_eq!(Level::parse("Q0").unwrap(), Level::Q0);
    assert_eq!(Level::parse("Q1").unwrap(), Level::Q1);
    for bad in ["q2", "Q2 ", "Q4", ""] {
        assert!(Level::parse(bad).is_err(), "must reject {bad:?}");
    }
}

#[test]
fn paths_must_be_relative_unique_and_normal() {
    assert!(validate_paths(&["a.rs".into(), "b/c.rs".into()]).is_ok());
    assert!(validate_paths(&["a.rs".into(), "a.rs".into()]).is_err());
    assert!(validate_paths(&["/etc/x".into()]).is_err());
    assert!(validate_paths(&["../x".into()]).is_err());
    assert!(validate_paths(&["a\\b.rs".into()]).is_err());
    for bad in [
        "",
        ".",
        "./a.rs",
        "a/./b.rs",
        "a//b.rs",
        "a/",
        "a\0b.rs",
        "C:/outside.rs",
        "a:b",
    ] {
        assert!(
            validate_paths(&[bad.into()]).is_err(),
            "must reject {bad:?}"
        );
    }
}

#[test]
fn invalid_paths_of_a_guarded_unit_are_violations() {
    let now = files(&[("a.rs", "x")]);
    let units = vec![unit("QA-5", Level::Q2, &["a//b.rs"], "blake3:0")];
    assert_eq!(check(&units, &now, &|_: &str, _: &str| false).len(), 1);
}

#[test]
fn fingerprint_is_unambiguous_for_nul_bytes_in_names_and_content() {
    let a = files(&[("a\0b", "c")]);
    let b = files(&[("a", "b\0c")]);
    assert_ne!(fingerprint(&a), fingerprint(&b));
}

#[test]
fn fingerprint_ignores_line_ending_style_but_not_content() {
    assert_eq!(
        fingerprint(&files(&[("x.rs", "fn a()\r\n{}")])),
        fingerprint(&files(&[("x.rs", "fn a()\n{}")]))
    );
    assert_ne!(
        fingerprint(&files(&[("x.rs", "fn a() {}")])),
        fingerprint(&files(&[("x.rs", "fn b() {}")]))
    );
}

#[test]
fn unchanged_q2_unit_passes() {
    let src = files(&[("x.rs", "fn a() {}")]);
    let fp = fingerprint(&src);
    let units = vec![unit("QA-1", Level::Q2, &["x.rs"], &fp)];
    assert!(check(&units, &src, &|_: &str, _: &str| false).is_empty());
}

#[test]
fn changed_q2_unit_without_evidence_fails() {
    let old = files(&[("x.rs", "fn a() {}")]);
    let fp = fingerprint(&old);
    let now = files(&[("x.rs", "fn a() { 1 }")]);
    let units = vec![unit("QA-1", Level::Q2, &["x.rs"], &fp)];
    let violations = check(&units, &now, &|_: &str, _: &str| false);
    assert_eq!(violations.len(), 1);
    assert!(violations[0].contains("QA-1"));
}

#[test]
fn evidence_must_match_the_new_fingerprint() {
    let old = files(&[("x.rs", "fn a() {}")]);
    let fp_old = fingerprint(&old);
    let now = files(&[("x.rs", "fn a() { 1 }")]);
    let fp_new = fingerprint(&now);
    let units = vec![unit("QA-1", Level::Q2, &["x.rs"], &fp_old)];

    // Evidence for the new fingerprint: accepted.
    let for_new = |id: &str, fp: &str| id == "QA-1" && fp == fp_new;
    assert!(check(&units, &now, &for_new).is_empty());

    // Old evidence (or evidence for any other fingerprint): rejected.
    let for_old = |id: &str, fp: &str| id == "QA-1" && fp == fp_old;
    assert_eq!(check(&units, &now, &for_old).len(), 1);
}

#[test]
fn units_below_q2_are_not_guarded() {
    let old = files(&[("x.rs", "fn a() {}")]);
    let fp = fingerprint(&old);
    let now = files(&[("x.rs", "changed")]);
    let units = vec![unit("QA-2", Level::Q1, &["x.rs"], &fp)];
    assert!(check(&units, &now, &|_: &str, _: &str| false).is_empty());
}

#[test]
fn guarded_unit_with_missing_or_no_paths_is_a_violation() {
    let now = files(&[]);
    let missing = vec![unit("QA-3", Level::Q3, &["gone.rs"], "blake3:0")];
    assert_eq!(check(&missing, &now, &|_: &str, _: &str| false).len(), 1);

    let empty = vec![unit("QA-4", Level::Q2, &[], "blake3:0")];
    assert_eq!(check(&empty, &now, &|_: &str, _: &str| false).len(), 1);
}
