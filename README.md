# OxiSync

100 % kompatible, ressourcensparende **Syncthing-Alternative in Rust** (Edition 2024, MSRV 1.95, `MPL-2.0`) mit:

- vollständiger **Syncthing-Kompatibilität** (BEP v1/v2, `cert.pem`/`key.pem`, `config.xml`, `.stignore`, `.stfolder`, `.stversions`, `ReceiveEncrypted`, REST-/Event-API & Web-UI auf Port 8384),
- **SQLite-Index** (Syncthing v2.0) + eingebautem **read-only LevelDB-zu-SQLite-Konverter** (`oxisync migrate-db`),
- **Multi-UI:** Syncthing-Web-UI, schlanker Desktop-Tray mit OS-WebView & SyncTrayzor-Features (Live-Logs, Memory-Logger, Konflikt-Diff-Resolver, Metered-Pause, Benachrichtigungen, Autostart), native **`egui`-Desktop-UI** und **Ratatui-TUI**,
- **Google-Play-konformer Android-App** (AAB + APK, `targetSdk >= 35`, 16-KB-Alignment, Dual-Storage SAF + `MANAGE_EXTERNAL_STORAGE`, Android-15+-FGS-Timeout-Handling, Run-Conditions).

> Status: Bootstrap (M0). Noch keine Produktfunktion.

## Dokumentation

| Dokument | Inhalt |
| --- | --- |
| [`doc/DEVELOPMENT_PLAN.md`](doc/DEVELOPMENT_PLAN.md) | Master-Plan: Architektur, Meilensteine M0–M11, Interop-Gates, Risiken |
| [`doc/TASKS.md`](doc/TASKS.md) | Aufgaben-Board (Wellen 0–5) |
| [`doc/QA.md`](doc/QA.md) | QA-Stufen, Ledger, QA-Guard |
| [`doc/QA_STATUS.md`](doc/QA_STATUS.md) | QA-Status (generiert von `cargo xtask qa status`) |
| [`doc/adr/`](doc/adr/) | Architekturentscheidungen (ADRs) |

## Build & Prüfungen

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-targets
cargo xtask qa guard --base origin/main
cargo deny check advisories licenses bans sources
cargo build --release
```

Die Workspace-Policy-Tests in `tests/` prüfen automatisch:

- `workspace_policy` – Edition 2024, MSRV 1.95, `MPL-2.0`, No-Panic-Lints, `#![forbid(unsafe_code)]` außerhalb der FFI-Crates, strikte `deny.toml`
- `license_compliance` – nur Lizenzen aus `deny.toml` (`licenses.allow`)
- `dependency_budget` – Anzahl der Fremd-Crates im Produkt ≤ `dependency-budget.toml`
- `qa_guard` – QA-Ledger- und Fingerprint-Regeln

## Lizenz

Lizenziert unter der [Mozilla Public License Version 2.0 (MPL-2.0)](LICENSE).
