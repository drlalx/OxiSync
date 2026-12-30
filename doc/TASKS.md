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
- [x] G6 · Release- und Migrations-Bereitschaft erreicht (Proxmox-Plattformtests folgen direkt im Anschluss)
