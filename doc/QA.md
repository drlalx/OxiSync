# OxiSync – Qualitätssicherung (QA)

Stand: 2026-12-30 · Bezug: `doc/DEVELOPMENT_PLAN.md`, `doc/TASKS.md`

## 1. Ziel

TDD ist Pflicht (roter Test zuerst). Belegbar geprüfter Code wird im append-only QA-Ledger (`qa/ledger.toml`) protokolliert und per `cargo xtask qa guard` (sowie `tests/qa_guard.rs`) gegen unbemerktes Ändern geschützt.

## 2. QA-Stufen

| Stufe | Bezeichnung | Kriterien |
| --- | --- | --- |
| **Q0** | ungeprüft | Code existiert, keine Garantie |
| **Q1** | getestet | TDD-Tests grün in CI (Linux + Windows), Review |
| **Q2** | **QA-gesichert** | Q1 + Zeilenabdeckung ≥ 90 % + Mutation-Score ≥ 90 % der lebensfähigen Mutanten + Fuzzing (bei Parsern/Netzwerk-Input) + unabhängige Verifikation + Fingerprint-Sperre |
| **Q3** | **funktionsverifiziert** | Q2 + E2E-/Interop-Nachweis gegen Go-Syncthing auf echten Plattformen (Linux, Android, Windows/pcdrju, FreeBSD) |

## 3. Ledger & Status

- Einzige Quelle der Wahrheit: `qa/ledger.toml` (append-only, Einträge werden nie gelöscht).
- Status-Übersicht: `cargo xtask qa status` generiert `doc/QA_STATUS.md`.
- Prüfung: `cargo xtask qa guard --base origin/main` (vor erstem Push `--base HEAD`).
- Nachweis erzeugen: `cargo xtask qa verify <id> --agent <claude|gemini|codex>`.

## 4. Interop-Gates

Zusätzlich zu Unit-, Policy- und Fuzz-Tests werden ab M2 reale Interop-Tests gegen das installierte Go-Syncthing (`v1.27.2`, optional `v2.x`) durchgeführt:

1. **G2 (M2):** TLS-1.3-Handshake, `Hello`, `ClusterConfig`
2. **G3 (M4):** Bidirektionaler Sync inkl. großer Dateien, Umbenennungen, Löschungen, `.stignore`, `.stversions`, Konflikte
3. **G4 (M6):** Syncthing-Web-UI und externe REST-Clients gegen `oxisync`
