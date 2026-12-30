//! Building blocks of `cargo xtask qa verify` (doc/QA.md §4): the evidence
//! must come from a clean checkout and name commit, fingerprint, level and verifier.

use crate::guard::Level;

/// One executed command with its exit code.
#[derive(Debug, Clone)]
pub struct Run {
    /// The command as it was run.
    pub command: String,
    /// Process exit code (-1 if the process was killed by a signal).
    pub exit_code: i32,
}

/// Evidence is only valid for a clean tree: `git status --porcelain` must be empty.
pub fn ensure_clean(porcelain: &str) -> Result<(), String> {
    if porcelain.trim().is_empty() {
        Ok(())
    } else {
        Err("working tree is not clean; commit or stash changes before qa verify".into())
    }
}

/// Markdown evidence document. Contains the lines the guard checks: the full
/// fingerprint and `level: Qn`.
#[allow(clippy::too_many_arguments)]
pub fn evidence_document(
    id: &str,
    fingerprint: &str,
    level: Level,
    commit: &str,
    verifier: &str,
    date_utc: &str,
    rustc: &str,
    runs: &[Run],
) -> String {
    let passed = !runs.is_empty() && runs.iter().all(|r| r.exit_code == 0);
    let mut doc = format!(
        "# Evidence {id}\n\nfingerprint: {fingerprint}\nlevel: {level:?}\ncommit: {commit}\nverifier: {verifier}\ndate_utc: {date_utc}\nrustc: {rustc}\n\n## Commands\n\n"
    );
    for run in runs {
        doc.push_str(&format!("- `{}`: exit {}\n", run.command, run.exit_code));
    }
    if runs.is_empty() {
        doc.push_str("- (no commands were run)\n");
    }
    doc.push_str(&format!(
        "\nresult: {}\n",
        if passed { "PASSED" } else { "FAILED" }
    ));
    doc
}

/// Minimum line coverage in percent for guarded units (doc/QA.md §2, 🔒 level).
pub const LINE_COVERAGE_MIN: f64 = 90.0;
/// Minimum mutation score (caught / viable) for guarded units.
pub const MUTATION_SCORE_MIN: f64 = 0.90;

/// Line coverage from `cargo llvm-cov --summary-only`: the third percentage on the
/// TOTAL row is the Lines column (regions, functions, lines, branches).
pub fn line_coverage_percent(output: &str) -> Option<f64> {
    let total = output
        .lines()
        .find(|l| l.trim_start().starts_with("TOTAL"))?;
    let percents: Vec<f64> = total
        .split_whitespace()
        .filter_map(|t| t.strip_suffix('%')?.parse().ok())
        .collect();
    percents.get(2).copied()
}

/// `(caught, missed)` from the `cargo mutants` summary line, e.g.
/// `79 mutants tested in 60s: 17 missed, 57 caught, 5 unviable` or
/// `4 mutants tested in 5s: 2 caught, 2 unviable` (`cargo-mutants` omits categories whose count
/// is zero).
///
/// Every listed category must be one of the known `cargo-mutants` categories (`caught`, `missed`,
/// `unviable`, `timeout`/`timeouts`) stated at most once, the category counts must add up to the
/// stated total, and any non-zero timeout makes the summary unusable.
pub fn mutation_counts(output: &str) -> Option<(u32, u32)> {
    let line = output.lines().find(|l| l.contains("mutants tested in"))?;
    // The duration may contain colons (`0:08`); the category list starts after `: `.
    let (head, tail) = line.split_once(": ")?;
    let total: u32 = head.split_whitespace().next()?.parse().ok()?;
    let mut caught = None;
    let mut missed = None;
    let mut unviable = None;
    let mut timeouts = None;
    let mut sum: u32 = 0;
    for part in tail.split(',') {
        let mut words = part.split_whitespace();
        let n: u32 = words.next()?.parse().ok()?;
        let kind = words.next()?;
        if words.next().is_some() {
            return None;
        }
        sum = sum.checked_add(n)?;
        match kind {
            // A repeated count is contradictory, not an override.
            "caught" if caught.is_none() => caught = Some(n),
            "missed" if missed.is_none() => missed = Some(n),
            "unviable" if unviable.is_none() => unviable = Some(n),
            "timeout" | "timeouts" if timeouts.is_none() => {
                if n > 0 {
                    return None;
                }
                timeouts = Some(n);
            }
            _ => return None,
        }
    }
    if sum != total {
        return None;
    }
    Some((caught.unwrap_or(0), missed.unwrap_or(0)))
}

/// Mutation score over viable mutants; `None` when nothing was viable.
pub fn mutation_score(caught: u32, missed: u32) -> Option<f64> {
    let viable = caught.checked_add(missed)?;
    if viable == 0 {
        return None;
    }
    Some(f64::from(caught) / f64::from(viable))
}

#[cfg(test)]
mod metric_tests {
    use super::*;

    #[test]
    fn coverage_is_read_from_the_lines_column_of_the_total_row() {
        let out = "Filename  Regions\nfoo.rs  1\nTOTAL  446  52  88.34%  35  9  74.29%  322  23  92.86%  0  0  -\n";
        assert_eq!(line_coverage_percent(out), Some(92.86));
    }

    #[test]
    fn missing_total_row_yields_no_coverage() {
        assert_eq!(line_coverage_percent("no table here"), None);
    }

    #[test]
    fn mutation_counts_are_parsed_regardless_of_order() {
        let out = "x\n79 mutants tested in 60s: 17 missed, 57 caught, 5 unviable\n";
        assert_eq!(mutation_counts(out), Some((57, 17)));
        let reordered = "4 mutants tested in 49s: 2 unviable, 1 caught, 1 missed\n";
        assert_eq!(mutation_counts(reordered), Some((1, 1)));
    }

    #[test]
    fn omitted_zero_categories_from_cargo_mutants_default_to_zero() {
        // cargo-mutants 27.1 omits categories whose count is zero (`4 mutants tested in 5s: 2 caught, 2 unviable`).
        let all_caught = "4 mutants tested in 5s: 2 caught, 2 unviable\n";
        assert_eq!(mutation_counts(all_caught), Some((2, 0)));
        let only_caught = "3 mutants tested in 5s: 3 caught\n";
        assert_eq!(mutation_counts(only_caught), Some((3, 0)));
        let only_missed = "2 mutants tested in 5s: 2 missed\n";
        assert_eq!(mutation_counts(only_missed), Some((0, 2)));
        let explicit_zero = "3 mutants tested in 5s: 3 caught, 0 missed\n";
        assert_eq!(mutation_counts(explicit_zero), Some((3, 0)));
        // Repeated or unknown categories must never silently hide missed mutants.
        let repeated = "3 mutants tested in 5s: 2 caught, 1 caught\n";
        assert_eq!(mutation_counts(repeated), None);
        let repeated_unviable = "3 mutants tested in 5s: 1 caught, 1 unviable, 1 unviable\n";
        assert_eq!(mutation_counts(repeated_unviable), None);
        let unknown_cat = "3 mutants tested in 5s: 2 caught, 1 mysterious\n";
        assert_eq!(mutation_counts(unknown_cat), None);
    }

    #[test]
    fn durations_with_colons_do_not_break_parsing() {
        let out = "14 mutants tested in 0:08: 2 missed, 9 caught, 3 unviable\n";
        assert_eq!(mutation_counts(out), Some((9, 2)));
    }

    #[test]
    fn category_counts_must_add_up_to_the_total() {
        let inconsistent = "4 mutants tested in 5s: 100 caught, 0 missed\n";
        assert_eq!(mutation_counts(inconsistent), None);
    }

    #[test]
    fn timeouts_make_the_summary_unusable() {
        let timed_out = "4 mutants tested in 5s: 3 caught, 1 timeout\n";
        assert_eq!(mutation_counts(timed_out), None);
    }

    #[test]
    fn score_is_caught_over_viable() {
        assert_eq!(mutation_score(9, 1), Some(0.9));
        assert_eq!(mutation_score(0, 0), None);
    }
}
