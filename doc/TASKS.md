# OxiSync – Aufgaben-Board

Regeln: `doc/DEVELOPMENT_PLAN.md` · QA: `doc/QA.md` · ADR: `doc/adr/`

Abschluss `[x]` nur mit QA-Stufe: neuer Code ≥ Q1, 🔒-Tasks ≥ Q2 (QA-IDs im PR).

Format: `- [ ] ID · Spur · 🔒/– · Plan-Ref · dep: … · impl: … · review: … · Beschreibung`

## Welle 0 – Bootstrap & Architektur (M0)

- [x] T00 · K · – · M0 · dep: – · impl: antigravity 2026-12-30 · review: offen · Git-Repo (Gitea + GitHub Remotes), Workspace (Edition 2024, MSRV 1.95, MPL-2.0), Lints, `deny.toml`, Lizenz-/Budget-/Policy-/QA-Tests, `xtask`, CI-Workflow, Master-Plan & ADR-0001

## Welle 1 – Identität, Konfiguration, Logging & BEP-Basis (M1)

- [x] T10 · K · – · M1 · dep: T00 · impl: antigravity 2026-12-30 (`49e3406`, ADR-0002, Budget 11) · review: offen · `oxisync-log`: `log`-Backend, Live-Ringbuffer, Modul-Filter, Rotation, Secret-Redaktion, Memory-/Perf-Telemetry & BLAKE3-Audit-Chain
- [x] T11 · K · 🔒 · M1 · dep: T00 · impl: antigravity 2026-12-30 (`8896339`, ADR-0003, Budget 18) · review: offen · `oxisync-identity`: X.509 PEM/DER-Loader, 56-Zeichen-Device-ID (`sha2 0.11`, Base32, Luhn-mod-32), Golden-Vector & Live-`syncthing v1.27.2`-Test, QR
- [x] T12 · K · – · M1 · dep: T00 · impl: antigravity 2026-12-30 (`6325f6f`, ADR-0004, Budget 20) · review: offen · `oxisync-config`: `config.xml` (v1/v2 Roundtrip mit `quick-xml 0.42`, Live-`syncthing v1.27.2`-Test) & `.stignore`-Parser (`#include`, `(?i)`, `(?d)`, `!`, Traversal-/Zyklusschutz)
- [x] T13 · K · 🔒 · M1 · dep: T00 · impl: antigravity 2026-12-30 (`bf3a107`, ADR-0005, Budget 21) · review: offen · `oxisync-proto`: BEP v1.0/v2.0 Framing (`0x2EA7D90B`), Protobuf, LZ4-Block (`lz4_flex 0.11`), Sans-I/O-`BepSession`
- [x] G1 · Identität, Konfiguration, Logging & BEP-Wire-Format grün (inkl. Golden-Vectors & Live-`syncthing v1.27.2`-Tests)

## Welle 2 – Transport, Discovery, DB & Dateisystem (M2–M3)

- [x] T20 · K · 🔒 · M2 · dep: T11, T13 · impl: antigravity 2026-12-30 (ADR-0006, Budget 55) · review: offen · `oxisync-net`: mTLS ALPN `bep/1.0`, Device-ID-Pinning (`rustls`/`ring`), TCP-BEP & Relay-v1-Codec
- [x] T21 · M · – · M2 · dep: T20 · impl: antigravity 2026-12-30 (0 Extra-Deps) · review: offen · `oxisync-discovery`: Local Discovery v4 (UDP 21027 / `0x2EA7D90B`, TTL-Cache, Restart-Erkennung) & Global Discovery v3 Codec
- [x] G2 · Interop-Gate 1: `oxisync-net` verbindet sich erfolgreich mit lokalem Go-Syncthing (`v1.27.2`, mTLS `bep/1.0`, `Hello` + `ClusterConfig` → `Active`)
- [x] T30 · K · – · M3 · dep: T12 · impl: antigravity 2026-12-30 (ADR-0007) · review: offen · `oxisync-db`: SQLite-Schema (WAL, v2.0), Indizes, Global-Versions, Deletion-Retention
- [x] T31 · K · 🔒 · M3 · dep: T30 · impl: antigravity 2026-12-30 (ADR-0007) · review: offen · `oxisync-db`: Read-only **LevelDB-zu-SQLite-Konverter** (SSTable + WAL + Snappy, `.migrated`-Marker)
- [x] T32 · M · – · M3 · dep: T12 · impl: antigravity 2026-12-30 (ADR-0008, Budget 75) · review: offen · `oxisync-fs`: `.stfolder`, atomare Temp-Dateien, SHA-256-Scanner (128 KiB–16 MiB), `notify`-Watcher, `.stversions` (`Trashcan`/`Simple`/`Staggered`), Konfliktauflösung

## Welle 3 – Sync-Engine, Crypto, REST/Web-UI & TUI (M4–M6)

- [x] T40 · K · – · M4 · dep: G2, T30, T32 · impl: antigravity 2026-12-30 (0 Extra-Deps) · review: offen · `oxisync-engine`: Vector Clocks, Konflikt-Tie-Breaking, Planner (`SendReceive`/`SendOnly`/`ReceiveOnly`), Token-Bucket-Rate-Limiter, BEP-Block-Puller/-Server
- [x] G3 · Interop-Gate 2: Vollständiger bidirektionaler Sync OxiSync ↔ Go-Syncthing `v1.27.2` grün (`from-go.txt` 8 KiB + `sub/data.bin` Pull & `from-oxisync.txt` Push bytegenau!)
- [x] T50 · K · 🔒 · M5 · dep: G3 · impl: antigravity 2026-12-30 (ADR-0009) · review: offen · `oxisync-crypto`: `ReceiveEncrypted` (`scrypt` + `HKDF-SHA256` + RFC 5297 AES-256-SIV `.syncthing-enc` + XChaCha20-Poly1305)
- [x] T51 · K · – · M5 · dep: G3 · impl: antigravity 2026-12-30 (0 Extra-Deps) · review: offen · Multi-Connection-BEP-Rollen (`PrimaryMetadata`/`SecondaryData`) + NAT-Traversal-Codecs (NAT-PMP, PCP, STUN)
- [x] T60 · M · – · M6 · dep: G3 · impl: antigravity 2026-12-30 (ADR-0010) · review: offen · `oxisync-api`: REST-API (`/rest/system/*`, `/rest/config/*`, `/rest/db/*`, `/rest/svc/deviceid`, `/rest/oxisync/conflicts`), `/rest/events` Long-Polling, `X-API-Key`/Bearer Auth
- [x] T61 · M · – · M6 · dep: T60 · impl: antigravity 2026-12-30 · review: offen · Eingebettete Syncthing-layout-kompatible Web-UI (Port 8384, inkl. Live-Logs & Conflicts, plus `--gui-assets`-Override)
- [x] T62 · M · – · M6 · dep: T60 · impl: antigravity 2026-12-30 (ADR-0011, Budget 195) · review: offen · `oxisync-tui`: Ratatui-TUI (Folders, Devices, Live Logs, Conflicts) + einheitlicher `oxisync` CLI-Dispatcher (`serve`, `tui`, `device-id`, `migrate-db`, `ignore-test`, `conflicts`, `doctor`)
- [x] G4 · Interop-Gate 3: REST-API, Long-Polling-Events, `X-API-Key`, Live-Logs, Device-ID-Normalisierung & Web-UI getestet und grün

## Welle 4 – Android (Google Play, priorisiert!) & Desktop-UIs (M7–M8)

- [x] T70 · B · – · M7 · dep: G4 · impl: antigravity 2026-12-30 · review: offen · Android-Build-Pipeline: `android/build.gradle.kts` (AAB) + `scripts/build-android-apk.sh` (Zero-Gradle APK), `arm64-v8a` + `x86_64`, `targetSdk 35`, 16-KB-Page-Size-Alignment (`useLegacyPackaging = false`, `ZIP_STORED`, `-Wl,-z,max-page-size=16384`)
- [x] T71 · B · 🔒 · M7 · dep: T70 · impl: antigravity 2026-12-30 · review: offen · Google-Play-Compliance: Dual-Storage (SAF `ACTION_OPEN_DOCUMENT_TREE` + `MANAGE_EXTERNAL_STORAGE` mit Prominent-Disclosure-Dialog), `FOREGROUND_SERVICE_DATA_SYNC` mit Android-15+-`onTimeout`, Checkliste `doc/GOOGLE_PLAY_ANDROID.md`
- [x] T72 · M · – · M7 · dep: T71 · impl: antigravity 2026-12-30 · review: offen · Android-App: `RunConditions` (WLAN/Metered, Laden, Akku), `MainActivity` (WebView + Status + Live Logs), `scripts/android-test.sh` (CT 125)
- [x] T80 · M · – · M8 · dep: G4 · impl: antigravity 2026-12-30 (0 Extra-Deps) · review: offen · `oxisync-tray`: SyncTrayzor-Parität (TrayStatus, Metered-Pause mit Manual-Precedence, Conflict-Diff-Preview, Notifications, Memory-Telemetry, Autostart Linux/macOS/Windows, portabler Modus)
- [x] T81 · M · – · M8 · dep: G4 · impl: antigravity 2026-12-30 (ADR-0012, Budget 437) · review: offen · `oxisync-gui`: Native Desktop-UI mit `egui 0.37` + `egui-elegance 0.21` + optionalem `eframe`/`wgpu` (`--features native` / `gui-native`)
- [x] G5 · Android-Code/AAB/APK (Google Play) & Desktop-UIs (`oxisync-tray`, `oxisync-gui`) vollständig umgesetzt & headless getestet

## Welle 5 – Plattform-Parität, Härtung & iOS-Spike (M9–M11)

- [x] T90 · B · – · M9 · dep: G5 · impl: antigravity 2026-12-30 · review: offen · Packaging & Proxmox-Testskripte: `packaging/debian/control.in`, `packaging/systemd/oxisync.service`, `scripts/build-deb.sh`, `scripts/freebsd-test.sh` (VM 126), `scripts/android-test.sh` (CT 125), `scripts/win11-test.sh` (pcdrju + VM 123)
- [x] T91 · B · – · M9 · dep: T90 · impl: antigravity 2026-12-30 · review: offen · Release-Pipeline `scripts/release-artifacts.sh` (`SHA256SUMS` + `sbom-packages.json`)
- [x] T92 · K · – · M10 · dep: G5 · impl: antigravity 2026-12-30 · review: offen · `oxisync doctor`, `oxisync ignore-test`, Migrationsleitfaden `doc/MIGRATION_GUIDE.md` (v1/v2 → OxiSync)
- [x] T93 · M · – · M11 · dep: G5 · impl: antigravity 2026-12-30 · review: offen · iOS-Evaluierungs-Spike `doc/research/IOS_FEASIBILITY_SPIKE.md` (`NSFileProviderReplicatedExtension` / `BGProcessingTask`)
- [x] G6 · Release- und Migrations-Bereitschaft erreicht (alle Proxmox-Plattformtests unten nachgewiesen)

## Plattform-Testnachweise

Getesteter Stand: Commit `64685af` (baut auf `73f4269` auf; einziger Delta war das Entfernen von `@Override` auf `onTimeout(int, int)` in `android/src/dev/oxisync/app/OxiSyncService.java` für API-34-SDK-Kompatibilität).

- **Linux x86_64 (lokal, `73f4269`):**
  - `cargo fmt --all -- --check` ok, `cargo clippy --offline --workspace --all-targets --all-features -- -D warnings` 0 Warnungen/Fehler.
  - `cargo test --offline --workspace --all-targets`: **86/86 Tests grün** (39 Suiten, inkl. Live-Go-Syncthing `v1.27.2` `G2`/`G3` und REST/Web-UI `G4`).
  - Packaging (`scripts/build-deb.sh` / `scripts/release-artifacts.sh`): `oxisync_0.1.0_amd64.deb` (15 MB), `sbom-packages.json` (44 KB), `SHA256SUMS` (`6feec73c327da761e52365ff0c7f62a277f85cb18894c076a2a3201e6d819fbd`).
- **Android (Proxmox CT 125 `android-test`, `64685af`, Cross-Compile & APK-Packaging):**
  - `scripts/android-test.sh` (NDK `27.2.12479018`, `AR_*/RANLIB_*` auf `llvm-ar`/`llvm-ranlib`, `-C link-arg=-Wl,-z,max-page-size=16384`): `oxisync` Release-Binaries für **`aarch64-linux-android`** und **`x86_64-linux-android`** (9m 09s) fehlerfrei kompiliert.
  - `scripts/build-android-apk.sh`: `javac`, `d8`, `aapt2`, `zipalign` (`build-tools 34.0.0`, Fallback `-f -p 4`, Hinweis: `-P 16` erst ab Build-Tools 35+), `apksigner sign` & `apksigner verify` grün; signiertes APK `/tmp/oxisync-android.apk` (**7.0 MB**).
  - Hinweis: Nachgewiesen sind Cross-Compilation und APK-Packaging/Signierung; ein Laufzeittest auf Android-Emulator/Gerät steht separat im Google-Play-Check (`doc/GOOGLE_PLAY_ANDROID.md`) aus.
- **Windows x86_64 MSVC (`64685af`, `pcdrju` Build + VM 123 `win11-test` Runtime):**
  - `scripts/win11-test.sh` (`cargo 1.99.1`, `pcdrju`): vollständiger Workspace-Build (`cargo test --no-run --locked --workspace --all-targets`) fehlerfrei; Host-Policy-Tests auf `pcdrju`: **4 Suiten, 21/21 passed** (`dependency_budget` 2/2, `license_compliance` 3/3, `qa_guard` 10/10, `workspace_policy` 6/6).
  - Echte Ausführung in **Proxmox VM 123 (`WIN11-TEST.fritz.box`, Windows 11 Pro Build 26300)**: **35 Test-Executables, 65/65 passed** (`0 of 35 failed`, u. a. `api_tests` `interop_gate_3`, `cli_tests`, `config_tests`, `crypto_tests`, `db_tests`, `discovery_tests`, `engine_tests`, `fs_tests`, `net_tests`, `proto_tests`, `tray_tests`, `tui_tests`, `xtask`).
  - Gesamt Windows: **39 Suiten, 86/86 Tests grün**.
  - Hinweis: `WIN11-TEST` erhielt per DHCP `192.168.178.164` / IPv6 `WIN11-TEST.fritz.box`, während in `~/.ssh/config` noch die frühere IP `192.168.178.178` (jetzt `android-test`) steht; `scripts/win11-test.sh` löst `WIN11_HOST` bzw. `WIN11-TEST.fritz.box` deshalb dynamisch auf.
- **FreeBSD 14.5 amd64 (Proxmox VM 126 `freebsd-test`, `64685af`, nativ):**
  - `scripts/freebsd-test.sh` (`rustc 1.98.1` / `cargo 1.98.1`, `--locked`): **7 Crates, 32/32 Tests grün** (`config_tests` 6/6, `crypto_tests` 3/3, `identity_tests` 7/7, `log_tests` 7/7, `proto_tests` 5/5, `tray_tests` 3/3, `tui_tests` 1/1; 0 failed, Doc-Tests grün).
- **Offene manuelle Nacharbeiten:**
  - Google-Play-Console-Einreichung (Upload-Key, AAB mit Build-Tools 35+ `-P 16`, Prominent-Disclosure-Video, Data-Safety-Formular) gemäß `doc/GOOGLE_PLAY_ANDROID.md`.
  - Optionaler Live-Migrationstest (`oxisync migrate-db`) auf realer `index-v0.14.0.db`.
  - Optional: Eintrag `Host win11-test` in `~/.ssh/config` auf `WIN11-TEST.fritz.box` aktualisieren.

## Live-Daemon-, Web-UI-, Android- & Compliance-Abschluss (`1821ce4`)

- **Selbstsignierte X.509v3-Zertifikate (`oxisync-net/src/certgen.rs`):** ECDSA P-256 via `ring` (0 neue Abhängigkeiten); `oxisync-net` **6/6 Tests grün** inkl. mTLS-Loopback-Handshake und Abgleich mit `syncthing --device-id`.
- **Vollständiger Live-Sync-Daemon (`oxisync serve`):** `apps/oxisync/src/daemon.rs` verdrahtet REST/Web-UI, mTLS-BEP-Listener, automatischen Peer-Dialer, Local Discovery v4, SQLite-Index (`MetadataStore`), Scanner & `notify`-Watcher. End-to-End-Tests in `apps/oxisync/tests/daemon_tests.rs`:
  - `serve_daemon_syncs_files_between_two_oxisync_nodes` grün (zwei reale `oxisync serve`-Prozesse mit auto-generierten Zertifikaten + Live-`/rest/system/status` & `/rest/db/status`).
  - `serve_daemon_syncs_with_live_go_syncthing_if_installed` grün (echtes Go-Syncthing `v1.27.2` → `oxisync serve`).
- **REST-API & Web-UI (`oxisync-api`):** `/rest/noauth/health`, statisches `--gui-assets`-Serving (Traversal-geschützt), `config.xml`-Persistenz, Folder/Device-CRUD, `/rest/db/ignores`, `/rest/system/{pause,resume,error,discovery,paths,upgrade}`, Live-`RuntimeSnapshot`, interaktive Web-UI sowie Hilfsskript `scripts/fetch-syncthing-gui.sh`.
- **Lokale Gesamtprüfung (`1821ce4`):** `cargo fmt`, `cargo clippy --offline --workspace --all-targets --all-features -- -D warnings` (0 Befunde), `cargo test --offline --workspace --all-targets` (**91/91 passed, 40 Suiten, 19.44 s**), `cargo deny check advisories licenses bans sources` (**`advisories ok, bans ok, licenses ok, sources ok`**), `max_third_party` unverändert `437`.
- **Android APK mit Live-Daemon (Proxmox CT 125, `1821ce4`):** `scripts/android-test.sh HEAD` (Exit 0, 21m 47s) — `ring`, `rustls`, `oxisync-net`, `oxisync-engine` und der vollständige Live-Daemon + aktualisierte `OxiSyncService.java` (`--home`, `RunConditions`-Monitor) / `MainActivity.java` (`SharedPreferences`, Health-Poll) für **`aarch64-linux-android`** und **`x86_64-linux-android`** gebaut und als signiertes APK `/tmp/oxisync-android.apk` (**11 MB**, `apksigner verify` ok) paketiert.
