//! Workspace policy checks: edition, MSRV, license, lint and unsafe-code rules.
//!
//! These tests enforce `doc/DEVELOPMENT_PLAN.md` §2 and §2.1 mechanically so
//! that no agent can silently weaken the project-wide rules.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const EDITION: &str = "2024";
const MSRV: &str = "1.95";
const LICENSE: &str = "MPL-2.0";

/// Crates that may contain `unsafe` code (OS/FFI boundaries such as platform
/// filesystem/SAF bridges or native tray/WebView bindings). Every other crate
/// root must declare `#![forbid(unsafe_code)]`.
const FFI_CRATES: &[&str] = &["oxisync-fs", "oxisync-tray"];

/// Clippy lints that must be `deny` workspace-wide (No-Panic policy).
const REQUIRED_CLIPPY_DENY: &[&str] = &[
    "panic",
    "unwrap_used",
    "expect_used",
    "panic_in_result_fn",
    "unimplemented",
    "todo",
    "unreachable",
    "indexing_slicing",
    "undocumented_unsafe_blocks",
    "dbg_macro",
];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read_toml(path: &Path) -> toml::Table {
    let text =
        fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    text.parse::<toml::Table>()
        .unwrap_or_else(|e| panic!("cannot parse {}: {e}", path.display()))
}

fn lookup<'a>(table: &'a toml::Table, path: &[&str]) -> Option<&'a toml::Value> {
    let (first, rest) = path.split_first()?;
    let mut value = table.get(*first)?;
    for key in rest {
        value = value.as_table()?.get(*key)?;
    }
    Some(value)
}

fn lookup_str<'a>(table: &'a toml::Table, path: &[&str]) -> Option<&'a str> {
    lookup(table, path).and_then(toml::Value::as_str)
}

/// True if the crate root contains a real `#![forbid(unsafe_code)]` attribute,
/// ignoring line and block comments.
fn has_crate_forbid_unsafe(src: &str) -> bool {
    let mut code = String::new();
    let mut rest = src;
    while let Some(start) = rest.find("/*") {
        code.push_str(&rest[..start]);
        rest = match rest[start..].find("*/") {
            Some(end) => &rest[start + end + 2..],
            None => "",
        };
    }
    code.push_str(rest);
    let without_line_comments: String = code
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    without_line_comments.contains("#![forbid(unsafe_code)]")
}

/// Lint level, accepting both `lint = "deny"` and `lint = { level = "deny", .. }`.
fn lint_level<'a>(table: &'a toml::Table, path: &[&str]) -> Option<&'a str> {
    match lookup(table, path)? {
        toml::Value::String(level) => Some(level),
        toml::Value::Table(t) => t.get("level").and_then(toml::Value::as_str),
        _ => None,
    }
}

fn workspace_members() -> Vec<serde_json::Value> {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(root())
        .output()
        .expect("cargo metadata must run");
    assert!(output.status.success(), "cargo metadata failed");
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid cargo metadata JSON");
    json["packages"].as_array().expect("packages array").clone()
}

#[test]
fn root_manifest_defines_workspace_defaults() {
    let manifest = read_toml(&root().join("Cargo.toml"));
    assert_eq!(
        lookup_str(&manifest, &["workspace", "resolver"]),
        Some("3"),
        "workspace.resolver must be \"3\""
    );
    assert_eq!(
        lookup_str(&manifest, &["workspace", "package", "edition"]),
        Some(EDITION)
    );
    assert_eq!(
        lookup_str(&manifest, &["workspace", "package", "rust-version"]),
        Some(MSRV)
    );
    assert_eq!(
        lookup_str(&manifest, &["workspace", "package", "license"]),
        Some(LICENSE)
    );
}

#[test]
fn root_manifest_enforces_safety_and_no_panic_lints() {
    let manifest = read_toml(&root().join("Cargo.toml"));
    assert!(
        lint_level(&manifest, &["workspace", "lints", "rust", "unsafe_code"])
            .is_some_and(|l| l == "deny" || l == "forbid"),
        "unsafe_code must be `deny` workspace-wide; non-FFI crates add #![forbid(unsafe_code)]"
    );
    assert_eq!(
        lint_level(&manifest, &["workspace", "lints", "rust", "missing_docs"]),
        Some("warn")
    );
    let missing: Vec<&str> = REQUIRED_CLIPPY_DENY
        .iter()
        .copied()
        .filter(|lint| {
            !lint_level(&manifest, &["workspace", "lints", "clippy", lint])
                .is_some_and(|l| l == "deny" || l == "forbid")
        })
        .collect();
    assert!(
        missing.is_empty(),
        "clippy lints not set to deny: {missing:?}"
    );
}

#[test]
fn every_member_inherits_workspace_settings() {
    let mut violations = Vec::new();
    for pkg in workspace_members() {
        let name = pkg["name"].as_str().unwrap_or("?");
        if pkg["edition"].as_str() != Some(EDITION) {
            violations.push(format!("{name}: edition must be {EDITION}"));
        }
        if !pkg["rust_version"]
            .as_str()
            .is_some_and(|v| v == MSRV || v.starts_with(&format!("{MSRV}.")))
        {
            violations.push(format!("{name}: rust-version must be {MSRV}"));
        }
        if pkg["license"].as_str() != Some(LICENSE) {
            violations.push(format!("{name}: license must be {LICENSE}"));
        }
        let manifest_path = PathBuf::from(pkg["manifest_path"].as_str().expect("manifest_path"));
        let manifest = read_toml(&manifest_path);
        if lookup(&manifest, &["lints", "workspace"]).and_then(toml::Value::as_bool) != Some(true) {
            violations.push(format!("{name}: [lints] workspace = true missing"));
        }
    }
    assert!(
        violations.is_empty(),
        "policy violations:\n- {}",
        violations.join("\n- ")
    );
}

#[test]
fn non_ffi_crate_roots_forbid_unsafe_code() {
    let mut violations = Vec::new();
    for pkg in workspace_members() {
        let name = pkg["name"].as_str().unwrap_or("?");
        if FFI_CRATES.contains(&name) {
            continue;
        }
        for target in pkg["targets"].as_array().expect("targets") {
            let kinds: Vec<&str> = target["kind"]
                .as_array()
                .expect("kind")
                .iter()
                .filter_map(serde_json::Value::as_str)
                .collect();
            if kinds
                .iter()
                .all(|k| matches!(*k, "test" | "bench" | "example" | "custom-build"))
            {
                continue;
            }
            let src = target["src_path"].as_str().expect("src_path");
            let text = fs::read_to_string(src).expect("readable crate root");
            if !has_crate_forbid_unsafe(&text) {
                violations.push(format!("{name}: {src} lacks #![forbid(unsafe_code)]"));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "unsafe policy violations:\n- {}",
        violations.join("\n- ")
    );
}

#[test]
fn deny_toml_is_strict() {
    let deny = read_toml(&root().join("deny.toml"));
    let expected = [
        (&["advisories", "yanked"][..], "deny"),
        (&["bans", "multiple-versions"][..], "deny"),
        (&["bans", "wildcards"][..], "deny"),
        (&["sources", "unknown-registry"][..], "deny"),
        (&["sources", "unknown-git"][..], "deny"),
    ];
    for (path, value) in expected {
        assert_eq!(
            lookup_str(&deny, path),
            Some(value),
            "deny.toml: {} must be \"{value}\"",
            path.join(".")
        );
    }
    let allow = lookup(&deny, &["licenses", "allow"])
        .and_then(toml::Value::as_array)
        .expect("deny.toml: licenses.allow list");
    assert!(
        allow
            .iter()
            .filter_map(toml::Value::as_str)
            .any(|l| l == "MPL-2.0"),
        "deny.toml must explicitly allow MPL-2.0 for OxiSync and Syncthing assets"
    );
    for forbidden in ["GPL-2.0", "GPL-3.0", "AGPL-3.0", "LGPL-2.1", "LGPL-3.0"] {
        assert!(
            !allow
                .iter()
                .filter_map(toml::Value::as_str)
                .any(|l| l.starts_with(forbidden)),
            "deny.toml must not allow strong copyleft license {forbidden}"
        );
    }
}

#[test]
fn forbid_attribute_in_comment_does_not_count() {
    assert!(has_crate_forbid_unsafe(
        "#![forbid(unsafe_code)]\nfn main() {}"
    ));
    assert!(has_crate_forbid_unsafe(
        "//! docs\n#![forbid(unsafe_code)]\n"
    ));
    assert!(!has_crate_forbid_unsafe("// #![forbid(unsafe_code)]\n"));
    assert!(!has_crate_forbid_unsafe("//! #![forbid(unsafe_code)]\n"));
    assert!(!has_crate_forbid_unsafe("/* #![forbid(unsafe_code)] */\n"));
    assert!(!has_crate_forbid_unsafe("fn main() {}\n"));
}
