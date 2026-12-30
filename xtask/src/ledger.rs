//! QA ledger (`qa/ledger.toml`, doc/QA.md §3) and transition rules between a
//! base and a head ledger (doc/QA.md §5).

use crate::guard::{Level, Unit, validate_paths};
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Deserialize)]
struct Document {
    #[serde(default)]
    unit: Vec<RawUnit>,
}

#[derive(Deserialize)]
struct RawUnit {
    id: String,
    level: String,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    fingerprint: String,
}

/// Ids are used in file paths (`qa/evidence/<id>/`), so only a safe subset is allowed.
pub fn validate_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "invalid unit id {id:?}: use letters, digits, '-' or '_'"
        ))
    }
}

/// Empty (not yet computed) or `blake3:` followed by hex digits only.
pub fn validate_fingerprint(fp: &str) -> Result<(), String> {
    let hex = fp.strip_prefix("blake3:");
    let ok = fp.is_empty()
        || hex.is_some_and(|h| !h.is_empty() && h.chars().all(|c| c.is_ascii_hexdigit()));
    if ok {
        Ok(())
    } else {
        Err(format!("invalid fingerprint {fp:?}: expected blake3:<hex>"))
    }
}

/// Evidence counts only if it names the full fingerprint and the level it proves.
pub fn evidence_matches(content: &str, fingerprint: &str, level: Level) -> bool {
    let lines: Vec<&str> = content.lines().map(str::trim).collect();
    let has_line = |wanted: &str| lines.contains(&wanted);
    !fingerprint.is_empty()
        && content.contains(fingerprint)
        && has_line(&format!("level: {level:?}"))
        && has_line("result: PASSED")
        && !has_line("result: FAILED")
}

/// The `implemented_by` value of a unit in the ledger text, if recorded.
pub fn implemented_by(text: &str, id: &str) -> Option<String> {
    unit_field(text, id, "implemented_by")
}

/// A string field of one unit in the ledger text, if recorded.
pub fn unit_field(text: &str, id: &str, key: &str) -> Option<String> {
    let table: toml::Table = text.parse().ok()?;
    table
        .get("unit")?
        .as_array()?
        .iter()
        .filter_map(toml::Value::as_table)
        .find(|u| u.get("id").and_then(toml::Value::as_str) == Some(id))?
        .get(key)?
        .as_str()
        .map(str::to_owned)
}

/// Parses and validates a ledger. Unknown levels, duplicate ids and invalid
/// paths are errors, never silently skipped.
pub fn parse(text: &str) -> Result<Vec<Unit>, String> {
    let doc: Document = toml::from_str(text).map_err(|e| format!("ledger parse error: {e}"))?;
    let mut ids = BTreeSet::new();
    let mut units = Vec::new();
    for raw in doc.unit {
        validate_id(&raw.id)?;
        validate_fingerprint(&raw.fingerprint).map_err(|e| format!("{}: {e}", raw.id))?;
        if !ids.insert(raw.id.clone()) {
            return Err(format!("duplicate unit id {}", raw.id));
        }
        let level = Level::parse(&raw.level).map_err(|e| format!("{}: {e}", raw.id))?;
        validate_paths(&raw.paths).map_err(|e| format!("{}: {e}", raw.id))?;
        units.push(Unit {
            id: raw.id,
            level,
            paths: raw.paths,
            fingerprint: raw.fingerprint,
        });
    }
    Ok(units)
}

/// Rules between base (e.g. `origin/main`) and head (working tree):
/// - no unit may be removed (append-only, doc/QA.md §3),
/// - a guarded unit must not lose a guarded path,
/// - a guarded unit must not be downgraded unless `approved_downgrades` names it.
pub fn check_transition(
    base: &[Unit],
    head: &[Unit],
    approved_downgrades: &[String],
) -> Vec<String> {
    let mut violations = Vec::new();
    for old in base {
        match head.iter().find(|u| u.id == old.id) {
            None => violations.push(format!("{}: unit removed (append-only)", old.id)),
            Some(new) => {
                if !old.level.is_guarded() {
                    continue;
                }
                if new.level.rank() < old.level.rank() && !approved_downgrades.contains(&old.id) {
                    violations.push(format!(
                        "{}: downgraded from {:?} to {:?} without approval",
                        old.id, old.level, new.level
                    ));
                }
                for path in &old.paths {
                    if !new.paths.contains(path) {
                        violations.push(format!("{}: guarded path removed: {path}", old.id));
                    }
                }
            }
        }
    }
    violations
}

/// Markdown status table for `doc/QA_STATUS.md` and the terminal.
pub fn status_table(units: &[Unit]) -> String {
    let mut out =
        String::from("| Einheit | Stufe | Pfade | Fingerprint |\n| --- | --- | ---: | --- |\n");
    for unit in units {
        out.push_str(&format!(
            "| {} | {:?} | {} | {} |\n",
            unit.id,
            unit.level,
            unit.paths.len(),
            unit.fingerprint
        ));
    }
    out
}

/// Fingerprint of a unit over the working-tree files, or `None` if a file is missing.
fn unit_fingerprint(
    unit: &Unit,
    files: &std::collections::BTreeMap<String, String>,
) -> Option<String> {
    let mut current = std::collections::BTreeMap::new();
    for path in &unit.paths {
        current.insert(path.clone(), files.get(path)?.clone());
    }
    if current.is_empty() {
        return None;
    }
    Some(crate::guard::fingerprint(&current))
}

/// One complete guard run over the head ledger text, its base (if any), and the
/// working-tree files. Returns all violations, or an error for an invalid ledger.
pub fn run_guard<F: Fn(&str, &str, Level) -> bool>(
    head_text: &str,
    base_text: Option<&str>,
    files: &std::collections::BTreeMap<String, String>,
    has_evidence: &F,
    approved_downgrades: &[String],
) -> Result<Vec<String>, String> {
    let head = parse(head_text)?;
    let base = match base_text {
        Some(text) => parse(text)?,
        None => Vec::new(),
    };
    // Evidence is checked against the level the unit claims in the head ledger.
    let levels: std::collections::BTreeMap<String, Level> =
        head.iter().map(|u| (u.id.clone(), u.level)).collect();
    let evidence = |id: &str, fp: &str| levels.get(id).is_some_and(|l| has_evidence(id, fp, *l));
    let mut violations = crate::guard::check(&head, files, &evidence);
    for unit in head.iter().filter(|u| u.level.is_guarded()) {
        // Unchanged only if fingerprint AND level match the base ledger.
        let unchanged = base
            .iter()
            .any(|b| b.id == unit.id && b.fingerprint == unit.fingerprint && b.level == unit.level);
        if unchanged {
            continue;
        }
        // Changed or new unit: evidence for the current code is required, even if
        // the ledger already carries the matching hash (no self-certification).
        let current = unit_fingerprint(unit, files);
        let covered = match &current {
            Some(now) => evidence(&unit.id, now),
            None => false,
        };
        let already_reported = violations
            .iter()
            .any(|v| v.starts_with(&format!("{}:", unit.id)));
        if !covered && !already_reported {
            violations.push(format!("{}: new or changed unit without evidence", unit.id));
        }
    }
    violations.extend(check_transition(&base, &head, approved_downgrades));
    Ok(violations)
}
