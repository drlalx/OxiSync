# AGENTS Memory – OxiSync

Verbindliche Leitplanke für alle Agenten im Projekt **OxiSync**.

## 1. Projekt-Grundlagen

- **Master-Plan:** `doc/DEVELOPMENT_PLAN.md` (Architektur, Abhängigkeitsregeln §2.1, Meilensteine M0–M11, Google-Play-Anforderungen)
- **Aufgaben-Board:** `doc/TASKS.md`
- **QA & Ledger:** `doc/QA.md`, `doc/QA_STATUS.md`, `qa/ledger.toml`
- **ADRs:** `doc/adr/` (`ADR-0001-license-and-platform-architecture.md`)
- **Remotes:** `origin` = `gitea@192.168.178.45:adrichel/OxiSync.git`, `github` = `https://github.com/drlalx/OxiSync.git`

## 2. Arbeitsweise & Sicherheitsregeln

- **Sprache:** Kommunikation auf Deutsch; Code, Kommentare, Rustdoc und Commit-Messages auf Englisch. Keine `Co-Authored-By`- oder Attribution-Zeilen in Commits.
- **TDD Pflicht:** Zuerst roter Test, dann Umsetzung. Ab M2 Interop-Gates gegen echtes Go-Syncthing.
- **Lizenz (`MPL-2.0`):** OxiSync nutzt MPL-2.0 (wie Syncthing). Starkes Copyleft (GPL/AGPL/LGPL) bleibt in `deny.toml` gesperrt.
- **No-Panic & `unsafe`-Isolation:**
  - Alle Nicht-FFI-Crates deklarieren `#![forbid(unsafe_code)]` (geprüft durch `tests/workspace_policy.rs`).
  - Nur `oxisync-fs` und `oxisync-tray` dürfen später `unsafe` mit `// SAFETY:`-Nachweis enthalten (`unsafe_code = "deny"`).
- **Abhängigkeitsbudget:** Jede neue Abhängigkeit mit `default-features = false`, Begründungskommentar und kurzem ADR in `doc/adr/`. `dependency-budget.toml` anpassen.
- **Token-Optimierung:** Shell-Befehle mit `rtk` präfixen (`rtk cargo test`, `rtk git status`).

## 3. Build-, Test- & Compliance-Befehle

```bash
rtk cargo fmt --all -- --check
rtk cargo clippy --workspace --all-targets --all-features -- -D warnings
rtk cargo test --locked --workspace --all-targets
rtk cargo xtask qa guard --base origin/main   # vor erstem Push: --base HEAD
rtk cargo xtask qa status
rtk cargo deny check advisories licenses bans sources
```
