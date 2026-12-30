//! QA guard (doc/QA.md §5): a unit at QA level Q2 or higher may only change
//! together with evidence bound to its new fingerprint.

use std::collections::BTreeMap;

/// QA level as defined in doc/QA.md §2. Unknown strings are rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Not verified.
    Q0,
    /// Tested in CI.
    Q1,
    /// QA-secured: guarded.
    Q2,
    /// Function-verified: guarded.
    Q3,
}

impl Level {
    /// Parses exactly `Q0`..`Q3`; typos such as `q2` or `Q2 ` are errors.
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "Q0" => Ok(Self::Q0),
            "Q1" => Ok(Self::Q1),
            "Q2" => Ok(Self::Q2),
            "Q3" => Ok(Self::Q3),
            other => Err(format!("unknown QA level {other:?} (expected Q0..Q3)")),
        }
    }

    /// Ordering for downgrade checks: Q0 < Q1 < Q2 < Q3.
    pub fn rank(self) -> u8 {
        match self {
            Self::Q0 => 0,
            Self::Q1 => 1,
            Self::Q2 => 2,
            Self::Q3 => 3,
        }
    }

    /// Levels at which the guard applies.
    pub fn is_guarded(self) -> bool {
        matches!(self, Self::Q2 | Self::Q3)
    }
}

/// One QA unit as recorded in `qa/ledger.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// Ledger id, e.g. `QA-0007`.
    pub id: String,
    /// QA level of the unit.
    pub level: Level,
    /// Files whose content the fingerprint covers, relative to the repository root.
    pub paths: Vec<String>,
    /// Fingerprint recorded with the last evidence.
    pub fingerprint: String,
}

/// Paths must be repository-relative, use `/`, contain no empty, `.` or `..`
/// segments, no NUL, no drive prefix (`:`), and be unique.
pub fn validate_paths(paths: &[String]) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for path in paths {
        let invalid = path.is_empty()
            || path.starts_with('/')
            || path.contains('\\')
            || path.contains('\0')
            || path.contains(':')
            || path
                .split('/')
                .any(|c| c.is_empty() || c == "." || c == "..");
        if invalid {
            return Err(format!(
                "invalid path {path:?}: must be relative, use '/', no empty, '.' or '..' segments, no NUL, no ':' drive prefix"
            ));
        }
        if !seen.insert(path.as_str()) {
            return Err(format!("duplicate path {path:?}"));
        }
    }
    Ok(())
}

/// BLAKE3 over all files in path order. Each entry is length-prefixed, so
/// names and contents cannot blur into each other. Line endings are normalized
/// to LF so that checkouts on different platforms agree.
pub fn fingerprint(files: &BTreeMap<String, String>) -> String {
    let mut hasher = blake3::Hasher::new();
    for (path, content) in files {
        let content = content.replace("\r\n", "\n");
        hasher.update(&(path.len() as u64).to_le_bytes());
        hasher.update(path.as_bytes());
        hasher.update(&(content.len() as u64).to_le_bytes());
        hasher.update(content.as_bytes());
    }
    format!("blake3:{}", hasher.finalize().to_hex())
}

/// Returns one message per violation. `has_evidence(id, fingerprint)` reports
/// whether evidence exists for exactly this fingerprint of this unit.
pub fn check<F: Fn(&str, &str) -> bool>(
    units: &[Unit],
    files: &BTreeMap<String, String>,
    has_evidence: &F,
) -> Vec<String> {
    let mut violations = Vec::new();
    for unit in units {
        if !unit.level.is_guarded() {
            continue;
        }
        if unit.paths.is_empty() {
            violations.push(format!("{}: guarded unit has no paths", unit.id));
            continue;
        }
        if let Err(err) = validate_paths(&unit.paths) {
            violations.push(format!("{}: {err}", unit.id));
            continue;
        }
        let mut current = BTreeMap::new();
        for path in &unit.paths {
            match files.get(path) {
                Some(content) => {
                    current.insert(path.clone(), content.clone());
                }
                None => violations.push(format!("{}: guarded file missing: {path}", unit.id)),
            }
        }
        if current.len() != unit.paths.len() {
            continue;
        }
        let now = fingerprint(&current);
        if now != unit.fingerprint && !has_evidence(&unit.id, &now) {
            violations.push(format!(
                "{}: changed without evidence for fingerprint {now}",
                unit.id
            ));
        }
    }
    violations
}
