# ADR-0001: Lizenzwahl (MPL-2.0), Kompatibilitätsstrategie & Plattform-Architektur

- **Status:** Angenommen (2026-12-30)
- **Entscheider:** Alexander Drichel

## Kontext

Die offizielle Syncthing-Android-App wurde im Dezember 2024 eingestellt. Ziel von **OxiSync** ist eine ressourcensparende, plattformübergreifende Syncthing-Alternative in Rust (Edition 2024, MSRV 1.95) nach den Workspace- und Qualitätsstandards von `OxiDesk`.

Zu klären waren:
1. Lizenz und Einbindung der Syncthing-Web-UI (Upstream `MPL-2.0`),
2. UI-Umfang (Web-UI, SyncTrayzor-Features, native `egui`-UI, TUI),
3. Datenbank-Strategie (Syncthing v2 SQLite vs. v1 LevelDB),
4. Android-Verteilung inkl. Google-Play-Unterstützung.

## Entscheidung

1. **Lizenz `MPL-2.0`:** Das gesamte OxiSync-Projekt steht unter **Mozilla Public License 2.0** (identisch zu Syncthing). Dies erlaubt sowohl die 1:1-Einbettung der Syncthing-Web-UI als auch direkte Referenz-Portierungen aus Syncthing. Starke Copyleft-Lizenzen (`GPL-2.0`, `GPL-3.0`, `AGPL-3.0`, `LGPL-2.1`, `LGPL-3.0`) bleiben in `deny.toml` ausdrücklich verboten (`tests/workspace_policy.rs`).
2. **Multi-UI-Konzept:**
   - 100 % Syncthing-kompatible Web-UI auf Port `8384` (`oxisync-api`),
   - schlanker Desktop-Tray-Wrapper mit OS-WebView und SyncTrayzor-Features (`oxisync-tray`: Live-Logs, Memory-Logger, Konflikt-Diff-Resolver, Metered-Pause, Notifications, Autostart, portabler Modus),
   - native `egui`/`egui-elegance`-Desktop-UI (`oxisync-gui`),
   - Ratatui-TUI (`oxisync-tui`) für Headless-/SSH-Betrieb.
3. **Datenbank: SQLite + LevelDB-Konverter:** Intern wird wie bei Syncthing v2.0 SQLite genutzt. Zusätzlich liefert `oxisync-db` einen **read-only LevelDB-zu-SQLite-Konverter** (`oxisync migrate-db`) mit Backup-/`.migrated`-Marker für reibungslose Migrationen von Syncthing v1.
4. **Google-Play-konformes Android (priorisiert in M7):** Auslieferung als signiertes AAB (Google Play) und APK (F-Droid / GitHub), `targetSdkVersion >= 35`, 64-Bit-ABIs (`arm64-v8a`, `x86_64`), **16-KB-Page-Size-Alignment** für alle `.so`-Libs, Dual-Storage (`MANAGE_EXTERNAL_STORAGE` mit Prominent Disclosure + SAF-Fallback), `FOREGROUND_SERVICE_DATA_SYNC` mit Android-15+-`onTimeout`-Handling, kein Nachladen ausführbarer Binaries.
5. **Sicherheits- & Code-Standards (aus OxiDesk übernommen):** Edition 2024, `resolver = "3"`, MSRV 1.95, No-Panic-Clippy-Lints (`deny`), `#![forbid(unsafe_code)]` in allen Kern-Crates (nur `oxisync-fs` und `oxisync-tray` dürfen später `unsafe` mit `// SAFETY:` verwenden), `deny.toml` (`multiple-versions = "deny"`), `dependency-budget.toml`, `xtask` QA-Guard.

## Konsequenzen

- Positiv: Maximale Kompatibilität zur Syncthing-Web-UI und zu Go-Syncthing; keine unnötige Neuimplementierung der AngularJS-UI als Voraussetzung für den ersten Release; verlustfreie Migration bestehender v1-Indizes; einheitlicher Code-Standard wie in OxiDesk.
- Zu beachten: Google-Play-Konformität erfordert Sorgfalt bei `MANAGE_EXTERNAL_STORAGE`-Deklaration, Prominent Disclosure, FGS-Timeout und 16-KB-ELF-Alignment. Das Abhängigkeitsbudget (M0: `0`) wird ab M1 gezielt per ADR pro Crate erweitert.
