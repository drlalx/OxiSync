//! `cargo xtask qa guard|status` – QA tooling for OxiSync (not shipped).

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, ExitCode};
use xtask::guard::Level;
use xtask::ledger::{evidence_matches, implemented_by, parse, run_guard, status_table};
use xtask::verify::{
    LINE_COVERAGE_MIN, MUTATION_SCORE_MIN, Run, ensure_clean, evidence_document,
    line_coverage_percent, mutation_counts, mutation_score,
};

const LEDGER: &str = "qa/ledger.toml";
const DEFAULT_BASE: &str = "origin/main";

fn read_text(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))
}

/// Git ref must exist as a commit; refs starting with '-' would be read as options.
fn resolve_base(reference: &str) -> Result<(), String> {
    if reference.starts_with('-') {
        return Err(format!("invalid base ref {reference:?}"));
    }
    let ok = Command::new("git")
        .args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{reference}^{{commit}}"),
        ])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if ok {
        Ok(())
    } else {
        Err(format!("base ref {reference:?} not found (use --base REF)"))
    }
}

/// `Ok(None)` only if the ref has no ledger file (a new ledger). Presence is
/// checked with `ls-tree` (locale independent); a failing read is an error.
fn ledger_at(reference: &str) -> Result<Option<String>, String> {
    let listed = Command::new("git")
        .args(["ls-tree", "--name-only", reference, "--", LEDGER])
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !listed.status.success() {
        return Err(format!("cannot list {LEDGER} at {reference}"));
    }
    if listed.stdout.is_empty() {
        return Ok(None);
    }
    let output = Command::new("git")
        .args(["show", &format!("{reference}:{LEDGER}")])
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if output.status.success() {
        Ok(Some(String::from_utf8_lossy(&output.stdout).into_owned()))
    } else {
        Err(format!("cannot read {LEDGER} at {reference}"))
    }
}

fn evidence_exists(id: &str, fingerprint: &str, level: Level) -> bool {
    let hex = fingerprint.strip_prefix("blake3:").unwrap_or(fingerprint);
    let prefix: String = hex.chars().take(12).collect();
    let path = format!("qa/evidence/{id}/{prefix}.md");
    Path::new(&path).is_file()
        && std::fs::read_to_string(&path)
            .map(|content| evidence_matches(&content, fingerprint, level))
            .unwrap_or(false)
}

fn guard(args: &[String]) -> Result<ExitCode, String> {
    let mut base = DEFAULT_BASE.to_owned();
    let mut approved = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--base" => base = iter.next().ok_or("--base needs a value")?.clone(),
            "--approve-downgrade" => {
                approved.push(
                    iter.next()
                        .ok_or("--approve-downgrade needs a unit id")?
                        .clone(),
                );
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    resolve_base(&base)?;
    let head_text = read_text(LEDGER)?;
    let head = parse(&head_text)?;
    let mut files = BTreeMap::new();
    for unit in &head {
        for path in &unit.paths {
            // Unreadable files are reported by the guard as missing.
            if let Ok(content) = read_text(path) {
                files.insert(path.clone(), content);
            }
        }
    }
    let base_text = ledger_at(&base)?;
    let violations = run_guard(
        &head_text,
        base_text.as_deref(),
        &files,
        &evidence_exists,
        &approved,
    )?;
    if violations.is_empty() {
        println!("QA guard: ok ({} units, base {base})", head.len());
        if !approved.is_empty() {
            println!("note: downgrade approvals used: {}", approved.join(", "));
        }
        Ok(ExitCode::SUCCESS)
    } else {
        for violation in &violations {
            eprintln!("QA guard violation: {violation}");
        }
        Ok(ExitCode::FAILURE)
    }
}

fn status() -> Result<ExitCode, String> {
    let head_text = read_text(LEDGER)?;
    let table = status_table(&parse(&head_text)?);
    let doc = format!(
        "# QA-Status\n\nGeneriert von `cargo xtask qa status` aus `{LEDGER}` – nicht von Hand bearbeiten.\n\n{table}"
    );
    std::fs::write("doc/QA_STATUS.md", &doc)
        .map_err(|e| format!("cannot write doc/QA_STATUS.md: {e}"))?;
    print!("{table}");
    Ok(ExitCode::SUCCESS)
}

fn git_output(args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(format!("git {} failed", args.join(" ")));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Runs the test suite on a clean checkout and writes evidence for the unit's
/// claimed level and its current fingerprint (doc/QA.md §4).
fn verify(args: &[String]) -> Result<ExitCode, String> {
    let id = args
        .first()
        .ok_or("usage: qa verify <id> --agent <claude|gemini|codex>")?
        .clone();
    let mut agent = None;
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--agent" => agent = Some(iter.next().ok_or("--agent needs a value")?.clone()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let agent = agent.ok_or("--agent is required (who verifies, not who implemented)")?;
    if !matches!(agent.as_str(), "claude" | "gemini" | "codex") {
        return Err(format!("unknown agent {agent:?}"));
    }
    ensure_clean(&git_output(&["status", "--porcelain"])?)?;
    let commit = git_output(&["rev-parse", "--short=12", "HEAD"])?;
    let head_text = read_text(LEDGER)?;
    let units = parse(&head_text)?;
    let unit = units
        .iter()
        .find(|u| u.id == id)
        .ok_or_else(|| format!("unit {id} not in {LEDGER}"))?;
    if unit.paths.is_empty() {
        return Err(format!("unit {id} has no paths; nothing to verify"));
    }
    if implemented_by(&head_text, &id).as_deref() == Some(agent.as_str()) {
        return Err(format!(
            "verifier {agent} implemented {id}; a different agent must verify"
        ));
    }
    let mut files = BTreeMap::new();
    for path in &unit.paths {
        files.insert(path.clone(), read_text(path)?);
    }
    let fingerprint = xtask::guard::fingerprint(&files);
    let rustc = Command::new("rustc")
        .arg("-V")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|_| "unknown".into());
    let date = git_output(&["log", "-1", "--format=%cI", "HEAD"])?;

    let status = Command::new("cargo")
        .args(["test", "--workspace", "--all-targets"])
        .status()
        .map_err(|e| format!("cannot run cargo test: {e}"))?;
    let exit_code = status.code().unwrap_or(-1);
    let mut runs = vec![Run {
        command: "cargo test --workspace --all-targets".into(),
        exit_code,
    }];
    if exit_code != 0 {
        eprintln!("qa verify {id}: tests FAILED (exit {exit_code}); no evidence written");
        return Ok(ExitCode::FAILURE);
    }
    // Guarded units (Q2/Q3) additionally need line coverage and a mutation score
    // over the crate named by the ledger field `crate` (doc/QA.md §2).
    let mut metrics = String::new();
    if unit.level.is_guarded() {
        let krate = xtask::ledger::unit_field(&head_text, &id, "crate")
            .ok_or_else(|| format!("unit {id} is guarded and needs a `crate` field"))?;
        let cov = Command::new("cargo")
            .args(["llvm-cov", "-p", &krate, "--summary-only"])
            .output()
            .map_err(|e| format!("cannot run cargo llvm-cov: {e}"))?;
        let cov_text = format!(
            "{}{}",
            String::from_utf8_lossy(&cov.stdout),
            String::from_utf8_lossy(&cov.stderr)
        );
        let lines = line_coverage_percent(&cov_text);
        let cov_ok = cov.status.success() && lines.is_some_and(|c| c >= LINE_COVERAGE_MIN);
        runs.push(Run {
            command: format!("cargo llvm-cov -p {krate} --summary-only"),
            exit_code: if cov_ok { 0 } else { 1 },
        });
        metrics.push_str(&format!(
            "- line coverage {krate}: {} (minimum {LINE_COVERAGE_MIN}%)\n",
            lines.map_or("unknown".to_owned(), |c| format!("{c:.2}%"))
        ));

        let mutants = Command::new("cargo")
            .args(["mutants", "-p", &krate, "--timeout", "180"])
            .output()
            .map_err(|e| format!("cannot run cargo mutants: {e}"))?;
        let mut_text = format!(
            "{}{}",
            String::from_utf8_lossy(&mutants.stdout),
            String::from_utf8_lossy(&mutants.stderr)
        );
        let counts = mutation_counts(&mut_text);
        let score = counts.and_then(|(caught, missed)| mutation_score(caught, missed));
        // cargo-mutants exits 0 when all mutants are caught and 2 when some survive;
        // any other exit (baseline failure, timeouts, bad arguments) is a failed run,
        // even if a partial summary looks good.
        let mut_exit = mutants.status.code();
        // Exit 0 must come with no survivors, exit 2 with at least one.
        let exit_matches_summary = match (mut_exit, counts) {
            (Some(0), Some((_, missed))) => missed == 0,
            (Some(2), Some((_, missed))) => missed > 0,
            _ => false,
        };
        let mut_ok = exit_matches_summary && score.is_some_and(|s| s >= MUTATION_SCORE_MIN);
        runs.push(Run {
            command: format!(
                "cargo mutants -p {krate} --timeout 180 (cargo exit {})",
                mut_exit.map_or("signal".to_owned(), |c| c.to_string())
            ),
            exit_code: if mut_ok { 0 } else { 1 },
        });
        let (caught, missed) = counts.unwrap_or((0, 0));
        metrics.push_str(&format!(
            "- mutation score {krate}: {} (caught {caught}, missed {missed}; minimum {:.0}%)\n",
            score.map_or("unknown".to_owned(), |s| format!("{:.2}%", s * 100.0)),
            MUTATION_SCORE_MIN * 100.0
        ));
    }
    if let Some(failed) = runs.iter().find(|r| r.exit_code != 0) {
        eprintln!(
            "qa verify {id}: {} FAILED (exit {}); no evidence written",
            failed.command, failed.exit_code
        );
        eprintln!("{metrics}");
        return Ok(ExitCode::FAILURE);
    }
    let mut doc = evidence_document(
        &id,
        &fingerprint,
        unit.level,
        &commit,
        &agent,
        &date,
        &rustc,
        &runs,
    );
    if !metrics.is_empty() {
        doc.push_str("\n## Metrics\n\n");
        doc.push_str(&metrics);
    }
    let hex = fingerprint.strip_prefix("blake3:").unwrap_or(&fingerprint);
    let prefix: String = hex.chars().take(12).collect();
    let dir = format!("qa/evidence/{id}");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {dir}: {e}"))?;
    let path = format!("{dir}/{prefix}.md");
    std::fs::write(&path, &doc).map_err(|e| format!("cannot write {path}: {e}"))?;
    println!("evidence written: {path} (PASSED)");
    println!("ledger must record: fingerprint = {fingerprint}");
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [qa, cmd, rest @ ..] if qa == "qa" && cmd == "guard" => guard(rest),
        [qa, cmd] if qa == "qa" && cmd == "status" => status(),
        [qa, cmd, rest @ ..] if qa == "qa" && cmd == "verify" => verify(rest),
        _ => Err(
            "usage: cargo xtask qa guard [--base REF] [--approve-downgrade ID]... | qa status | qa verify <id> --agent NAME"
                .into(),
        ),
    };
    match result {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
