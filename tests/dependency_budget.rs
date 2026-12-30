//! Dependency budget: limits the number of third-party crates in the product.
//!
//! Counts every non-workspace package reachable through normal or build
//! dependencies of the shipped workspace members (all features, all targets)
//! and compares it with `dependency-budget.toml`. Raising the budget requires
//! an ADR entry (`doc/DEVELOPMENT_PLAN.md` §2.1, rule 7).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

struct Budget {
    max_third_party: usize,
    exclude: Vec<String>,
}

fn load_budget() -> Budget {
    let path = root().join("dependency-budget.toml");
    let text = fs::read_to_string(&path).expect("dependency-budget.toml must exist");
    let table: toml::Table = text.parse().expect("valid dependency-budget.toml");
    let budget = table["budget"].as_table().expect("[budget] table");
    Budget {
        max_third_party: usize::try_from(
            budget["max_third_party"]
                .as_integer()
                .expect("max_third_party"),
        )
        .expect("non-negative max_third_party"),
        exclude: budget["exclude"]
            .as_array()
            .expect("exclude list")
            .iter()
            .filter_map(toml::Value::as_str)
            .map(str::to_owned)
            .collect(),
    }
}

/// Returns `name@version` of all third-party packages reachable via normal or
/// build dependencies from the non-excluded workspace members.
fn third_party_closure(meta: &serde_json::Value, exclude: &[String]) -> BTreeSet<String> {
    let packages: HashMap<&str, &serde_json::Value> = meta["packages"]
        .as_array()
        .expect("packages")
        .iter()
        .map(|p| (p["id"].as_str().expect("id"), p))
        .collect();
    let members: HashSet<&str> = meta["workspace_members"]
        .as_array()
        .expect("workspace_members")
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    let nodes: HashMap<&str, &serde_json::Value> = meta["resolve"]["nodes"]
        .as_array()
        .expect("resolve.nodes")
        .iter()
        .map(|n| (n["id"].as_str().expect("node id"), n))
        .collect();

    let mut queue: VecDeque<&str> = members
        .iter()
        .copied()
        .filter(|id| {
            let name = packages[id]["name"].as_str().unwrap_or_default();
            !exclude.iter().any(|e| e == name)
        })
        .collect();
    let mut seen: HashSet<&str> = queue.iter().copied().collect();
    let mut third_party = BTreeSet::new();

    while let Some(id) = queue.pop_front() {
        let Some(node) = nodes.get(id) else { continue };
        for dep in node["deps"].as_array().into_iter().flatten() {
            let shipped = dep["dep_kinds"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|k| matches!(k["kind"].as_str(), None | Some("build")));
            let dep_id = dep["pkg"].as_str().expect("dep pkg");
            if shipped && seen.insert(dep_id) {
                if !members.contains(dep_id) {
                    let pkg = packages[dep_id];
                    third_party.insert(format!(
                        "{}@{}",
                        pkg["name"].as_str().unwrap_or("?"),
                        pkg["version"].as_str().unwrap_or("?")
                    ));
                }
                queue.push_back(dep_id);
            }
        }
    }
    third_party
}

#[test]
fn closure_counts_only_shipped_dependencies() {
    let meta = serde_json::json!({
        "packages": [
            {"id": "app", "name": "app", "version": "0.1.0"},
            {"id": "tool", "name": "tool", "version": "0.1.0"},
            {"id": "x", "name": "x", "version": "1.0.0"},
            {"id": "y", "name": "y", "version": "1.0.0"},
            {"id": "z", "name": "z", "version": "1.0.0"},
            {"id": "t", "name": "t", "version": "1.0.0"}
        ],
        "workspace_members": ["app", "tool"],
        "resolve": {"nodes": [
            {"id": "app", "deps": [
                {"pkg": "x", "dep_kinds": [{"kind": null}]},
                {"pkg": "y", "dep_kinds": [{"kind": "dev"}]}
            ]},
            {"id": "x", "deps": [{"pkg": "z", "dep_kinds": [{"kind": "build"}]}]},
            {"id": "tool", "deps": [{"pkg": "t", "dep_kinds": [{"kind": null}]}]},
            {"id": "y", "deps": []}, {"id": "z", "deps": []}, {"id": "t", "deps": []}
        ]}
    });
    let closure = third_party_closure(&meta, &["tool".to_owned()]);
    let expected: BTreeSet<String> = ["x@1.0.0", "z@1.0.0"].map(str::to_owned).into();
    assert_eq!(closure, expected);
}

#[test]
fn product_dependencies_stay_within_budget() {
    let budget = load_budget();
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--all-features"])
        .current_dir(root())
        .output()
        .expect("cargo metadata must run");
    assert!(output.status.success(), "cargo metadata failed");
    let meta: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid cargo metadata JSON");

    let closure = third_party_closure(&meta, &budget.exclude);
    println!(
        "third-party crates in product graph: {} (budget {})",
        closure.len(),
        budget.max_third_party
    );
    assert!(
        closure.len() <= budget.max_third_party,
        "dependency budget exceeded: {} > {} (raise only via ADR)\n- {}",
        closure.len(),
        budget.max_third_party,
        closure.into_iter().collect::<Vec<_>>().join("\n- ")
    );
}
