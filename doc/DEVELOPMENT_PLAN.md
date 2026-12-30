# OxiSync – Master-Entwicklungsplan

Stand: 2026-12-30 · Status: verbindlicher Plan (M0 Bootstrap abgeschlossen)

Aufgaben-Board: `doc/TASKS.md` · Qualitätssicherung: `doc/QA.md` · Architekturentscheidung: `doc/adr/ADR-0001-license-and-platform-architecture.md`.

## 1. Ziel

OxiSync ist eine vollständige, ressourcensparende **Syncthing-Alternative in Rust (Edition 2024)** mit **100 % Protokoll-, Konfigurations-, Dateisystem- und UI-Kompatibilität** zu Syncthing (v1.x & v2.x) – ergänzt um die Komfort- und Diagnose-Funktionen von `GermanCoding/SyncTrayzor`, eine native `egui`-Desktop-UI, eine Ratatui-TUI und eine aktiv gepflegte, **Google-Play-konforme Android-App**.

## 2. Grundsatzentscheidungen

| Thema | Entscheidung |
| --- | --- |
| Sprache | Eigener Code 100 % Rust, Edition 2024, `resolver = "3"` |
| MSRV | **1.95** (übernommen von OxiDesk wegen `egui-elegance` 0.18) |
| Lizenz | **`MPL-2.0`** (identisch zu Syncthing; erlaubt 1:1-Einbettung der Syncthing-Web-UI und direkte Portierung gegen Syncthing-Referenzcode). Starkes Copyleft (GPL/AGPL/LGPL) bleibt in `deny.toml` gesperrt |
| Kompatibilität | 100 % kompatibel zu Syncthing: BEP v1.0 & v2.0 Multi-Connection, `cert.pem`/`key.pem`, 56-Zeichen-Device-ID, `config.xml` (v1/v2), `.stignore`, `.stfolder`, `.stversions`, `ReceiveEncrypted`, REST-/Event-API auf Port 8384 |
| Datenbank | **SQLite** (wie Syncthing v2.0) **mit eingebautem LevelDB-zu-SQLite-Konverter** (`oxisync migrate-db`, read-only auf bestehender `index-v0.14.0.db` mit Backup/Marker) |
| Frontends | 1. **Syncthing-kompatible Web-UI** (Port 8384, 1:1-Layout)<br/>2. **Desktop-Tray/WebView** (`oxisync-tray`, SyncTrayzor-Features: Live-Logs, Memory-Logger, Konflikt-Resolver, Metered-Pause, Notifications, Autostart)<br/>3. **Native `egui`-Desktop-UI** (`oxisync-gui` mit `egui-elegance`)<br/>4. **Ratatui-TUI** (`oxisync-tui` für Server/SSH/Headless)<br/>5. **Android-App** (WebView + native Run-Conditions/Logs/Status) |
| Plattformen | Linux (`x86_64` + `aarch64`, glibc & musl), **Android** (`arm64-v8a` + `x86_64`, Google Play + APK/F-Droid, priorisiert in M7), Windows (`x86_64` + `aarch64`, `+crt-static`), FreeBSD (`amd64`), macOS (`aarch64` + `x86_64`), iOS (späterer Spike M11) |
| Android / Google Play | Vollständig Google-Play-konform: AAB + APK, `targetSdkVersion >= 35`, 16-KB-Page-Size-Alignment nativer `.so`-Libs, 64-Bit-ABIs, Dual-Storage (SAF + `MANAGE_EXTERNAL_STORAGE` mit Prominent Disclosure & Play-Console-Deklaration), `FOREGROUND_SERVICE_DATA_SYNC` inkl. Android-15+-Timeout-Handling, kein Nachladen ausführbarer Binaries |
| FFI / `unsafe` | Alle Nicht-FFI-Crates deklarieren `#![forbid(unsafe_code)]`; nur `oxisync-fs` und `oxisync-tray` dürfen `unsafe` mit `// SAFETY:` nutzen (`unsafe_code = "deny"`). Mechanisch geprüft durch `tests/workspace_policy.rs` |
| No-Panic-Policy | `panic`, `unwrap_used`, `expect_used`, `panic_in_result_fn`, `unimplemented`, `todo`, `unreachable`, `indexing_slicing`, `undocumented_unsafe_blocks`, `dbg_macro` = `deny` |
| Repositories | `origin`: `gitea@192.168.178.45:adrichel/OxiSync.git` · `github`: `https://github.com/drlalx/OxiSync.git` (Branch `main`) |
| Test-Infrastruktur | Lokal: Go-Syncthing `v1.27.2` (+ optional `v2.x`) · Android: Proxmox CT 125 (`android-test`, API-34+-Emulator) · Windows: `pcdrju` & Proxmox VM 123 (`win11-test`) · FreeBSD: Proxmox VM 126 (`freebsd-test`) |

### 2.1 Abhängigkeitsregeln (übernommen von OxiDesk)

1. Keine Eigenbau-Kryptografie, keine eigenen TLS-/QUIC-/SQLite-Implementierungen – etablierte Crates nutzen.
2. Jede neue Abhängigkeit mit `default-features = false`, minimalen Features und Begründungskommentar in `Cargo.toml` sowie kurzem ADR in `doc/adr/`.
3. `dependency-budget.toml` + `tests/dependency_budget.rs` überwachen die Anzahl transitiver Produkt-Crates (Startwert M0: `0`).
4. `[bans] multiple-versions = "deny"` und `wildcards = "deny"` in `deny.toml`.
5. Richtwert-Crates für spätere Meilensteine:
   - **Krypto & TLS:** `rustls`, `rcgen`, `x509-parser`, `sha2`, `aes-siv`, `chacha20poly1305`, `hkdf`, `scrypt`
   - **Netzwerk:** `tokio` (minimal), `quinn`, `hyper` / `axum` (REST & Web-UI), `ureq`/`reqwest` (Global Discovery)
   - **Protokoll & Daten:** `prost` (BEP Protobuf), `lz4_flex`, `rusqlite` (bundled), `quick-xml` (`config.xml`), `serde`/`serde_json`, `qrcodegen`
   - **Dateisystem:** `notify` (plattformübergreifender Watcher), `walkdir` / eigene Traversal-Logik
   - **UI:** `eframe` + `egui-elegance` (`oxisync-gui`), `ratatui` + `crossterm` (`oxisync-tui`), `tray-icon` + `wry` (`oxisync-tray`)
   - **Logging:** `log`-Fassade + eigenes `oxisync-log` (Live-Ringbuffer, Modul-Filter, Rotation, Redaktion, Memory-/Perf-Telemetry)

## 3. Sans-I/O-Architektur & Workspace-Layout

```mermaid
flowchart TB
    subgraph UI["Frontends"]
        WEB["Syncthing Web-UI<br/>(Port 8384, MPL-2.0)"]
        TRAY["oxisync-tray (deny)<br/>Tray + WebView + Logs + Konflikte"]
        GUI["oxisync-gui (forbid)<br/>egui + egui-elegance"]
        TUI["oxisync-tui (forbid)<br/>Ratatui"]
        AND["Android-App<br/>AAB/APK + SAF + Run-Conditions"]
        CLI["apps/oxisync<br/>serve | gui | tray | tui | migrate-db | doctor"]
    end
    subgraph Core["Sans-I/O-Kern (forbid)"]
        ENG["oxisync-engine"]
        PROTO["oxisync-proto"]
        ID["oxisync-identity"]
        CFG["oxisync-config"]
        CRY["oxisync-crypto"]
        LOG["oxisync-log"]
    end
    subgraph IO["I/O-Ränder"]
        API["oxisync-api (forbid)"]
        DB["oxisync-db (forbid)<br/>SQLite + LevelDB-Konverter"]
        FS["oxisync-fs (deny)<br/>Scanner, Watcher, .stversions, SAF"]
        NET["oxisync-net (forbid)<br/>TLS 1.3, TCP, QUIC, Relay, NAT"]
        DISC["oxisync-discovery (forbid)<br/>Local + Global"]
    end
    WEB --> API
    TRAY & GUI & TUI & AND & CLI --> API
    TRAY & GUI & TUI & CLI --> ENG
    API --> ENG & CFG & DB & LOG
    ENG --> PROTO & ID & CFG & CRY & DB & FS & NET & DISC & LOG
```

### Workspace-Layout

```text
OxiSync/
├── Cargo.toml                  # Workspace, Lints, Profile (MSRV 1.95, Edition 2024, MPL-2.0)
├── LICENSE                     # Mozilla Public License 2.0
├── deny.toml                   # Lizenz- (inkl. MPL-2.0, ohne GPL/AGPL/LGPL), Advisory-, Ban-Regeln
├── dependency-budget.toml      # Budget transitiver Produkt-Crates
├── .cargo/config.toml          # xtask-Alias, Windows +crt-static
├── crates/
│   ├── oxisync-log/            # Logging, Live-Ringbuffer, Modul-Filter, Memory/Perf-Logger
│   ├── oxisync-identity/       # X.509 cert.pem/key.pem, 56-Zeichen Device-ID, QR
│   ├── oxisync-config/         # config.xml (v1/v2), .stignore (#include, (?i), (?d), !)
│   ├── oxisync-proto/          # BEP v1.0/v2.0 (Protobuf, LZ4, Framing, Sans-I/O)
│   ├── oxisync-crypto/         # ReceiveEncrypted (AES-SIV + XChaCha20-Poly1305)
│   ├── oxisync-db/             # SQLite-Index (v2.0) + LevelDB→SQLite-Konverter (migrate-db)
│   ├── oxisync-fs/             # .stfolder, SHA-256-Scanner, Watcher, .stversions, Konflikte, SAF
│   ├── oxisync-net/            # TLS 1.3 ALPN bep/1.0, TCP, QUIC, Relay v1, STUN, UPnP/NAT-PMP/PCP
│   ├── oxisync-discovery/      # Local Discovery (UDP 21027 / ff12::8384) + Global HTTPS
│   ├── oxisync-engine/         # Vector Clocks, Global State, Puller, Multi-Conn, Rate-Limits
│   ├── oxisync-api/            # REST-API (/rest/*), Event-Stream, Web-UI-Server (8384)
│   ├── oxisync-gui/            # Native egui/egui-elegance Desktop-UI
│   ├── oxisync-tray/           # Tray-Wrapper, OS-WebView, SyncTrayzor-Features
│   └── oxisync-tui/            # Ratatui-TUI für Server/SSH
├── apps/oxisync/               # Einheitlicher Binary-Dispatcher
├── android/                    # Google-Play-konforme Android-Hülle (AAB/APK)
├── packaging/                  # debian/, systemd/, windows/, macos/, freebsd/
├── scripts/                    # Build- und Test-Skripte (analog OxiDesk)
├── xtask/                      # QA-Guard, Ledger, Verify, Status
├── qa/                         # ledger.toml + evidence/
├── fuzz/                       # cargo-fuzz Targets
├── tests/                      # workspace_policy, license_compliance, dependency_budget, qa_guard, Interop
└── doc/                        # Master-Plan, TASKS, QA, QA_STATUS, ADRs, Threat-Model
```

## 4. Komponenten & besondere Anforderungen

### 4.1 Datenbank & LevelDB-Konverter (`oxisync-db`)
- **Primärspeicher:** SQLite mit explizitem Schema und Indizes (analog Syncthing v2.0), automatischer Retention für gelöschte Einträge (konfigurierbar, Standard 6 Monate).
- **Konverter (`oxisync migrate-db`):** Liest bestehende Syncthing-v1-LevelDB-Indizes (`index-v0.14.0.db`) **strikt schreibgeschützt** (kein Datenverlustrisiko), konvertiert Folder-/File-/Block-/Sequence-Einträge atomar in SQLite, verifiziert Stichproben-/Zählwerte und legt optional ein `.migrated`-Backup an.

### 4.2 Desktop-UI: Web-UI + SyncTrayzor-Features + `egui`
- **Web-UI (`oxisync-api`):** 100 % Syncthing-kompatibel unter Port `8384` (REST `/rest/*`, `/rest/events`, CSRF/`X-API-Key`, HTTP/HTTPS). Dank `MPL-2.0` kann die originale Syncthing-Web-UI 1:1 eingebettet werden.
- **Tray-Wrapper (`oxisync-tray`):** Nutzt das OS-eigene WebView (WebView2 / WebKitGTK / WKWebView) statt Chromium/CEF – drastisch geringerer RAM-Verbrauch – und integriert SyncTrayzor-Funktionen:
  - animiertes Tray-Status-Icon, Autostart, Pause auf getakteten Netzwerken, native OS-Benachrichtigungen, portabler Modus
  - erweitertes **Live-Log- & Telemetrie-Panel** (Modul-/Ordner-/Peer-Filter, Suche, Export mit Secret-Redaktion, Memory-/Traffic-Logger wie `GermanCoding/SyncTrayzor` v2)
  - **Konflikt-Resolver-UI** mit Diff-Vorschau
- **Native `egui`-UI (`oxisync-gui`):** Kompakte, touch-/keyboard-freundliche native Alternative mit `egui-elegance`-Themes (ohne Browser-Engine), direkt an die lokale Engine/REST-API angebunden.
- **TUI (`oxisync-tui`):** Ratatui-Oberfläche für Server, SSH-Sitzungen und schlanke Linux-/ARM-Hosts (z. B. Cubietruck).

### 4.3 Google-Play-konforme Android-App (priorisiert in M7)
- **Packaging:** Signiertes **AAB** (Google Play) + **APK** (Sideloading / F-Droid / GitHub), 64-Bit-ABIs (`arm64-v8a`, `x86_64`), **16-KB-Page-Size-Alignment** für alle nativen `.so`-Bibliotheken.
- **API-Level & Richtlinien:** `targetSdkVersion >= 35`, `minSdkVersion >= 28`, kein dynamisches Nachladen ausführbarer Binaries.
- **Dateizugriff (Dual-Storage):**
  - `MANAGE_EXTERNAL_STORAGE` mit In-App **Prominent Disclosure** und Play-Console-Berechtigungsbegründung (Dateisynchronisation als Kernfunktion),
  - **SAF-Fallback** (Storage Access Framework) für SD-Karten und Nutzer/Kontexte ohne All-Files-Access.
- **Hintergrundbetrieb:** `FOREGROUND_SERVICE_DATA_SYNC` mit explizitem Android-15+-`onTimeout`-Handling, sauberem Stop/Resume, Doze-/Akku-Optimierungs-Hinweis, Run-Conditions (WLAN-SSID, Laden, Akkustand, Metered).
- **UI auf Android:** WebView mit gewohnter Syncthing-Web-UI + nativer Status-, Log- & Run-Conditions-Tab.

## 5. Meilensteine & Interop-Gates

| Meilenstein | Inhalt | Exit-Kriterium / Gate |
| --- | --- | --- |
| **M0** | Bootstrap, Git-Remotes, Workspace, MPL-2.0, Lints, Policy-/Lizenz-/Budget-/QA-Tests, CI, Doku | `fmt`, `clippy`, `test`, `xtask qa guard/status` grün |
| **M1** | `oxisync-log`, `oxisync-identity`, `oxisync-config` (`config.xml`, `.stignore`), `oxisync-proto` (BEP + Fuzz) | Golden-Vector-Tests gegen echte Syncthing-Certs, IDs, Configs & Ignores |
| **M2** | `oxisync-net` (TLS 1.3, TCP, QUIC, Relay v1), `oxisync-discovery` (Local + Global) | **Interop-Gate 1:** Verbindung zu lokalem Go-Syncthing mit `Hello` + `ClusterConfig` |
| **M3** | `oxisync-db` (SQLite + **LevelDB-Konverter `migrate-db`**), `oxisync-fs` (`.stfolder`, Scanner, Watcher, `.stversions`, Konflikte) | Echte `index-v0.14.0.db`-Migration verifiziert; Scanner/Watcher/Versionierung grün |
| **M4** | `oxisync-engine` (Vector Clocks, Global State, Puller, Send/Receive-Modi, Renames, Rate-Limits) | **Interop-Gate 2:** bidirektionaler Sync OxiSync ↔ Go-Syncthing (Linux + Windows `pcdrju`) |
| **M5** | `oxisync-crypto` (`ReceiveEncrypted` + `oxisync decrypt`), Multi-Connection-BEP (v2), NAT (UPnP/NAT-PMP/PCP/STUN) | Untrusted-Peer-Sync kompatibel zu Go-Syncthing |
| **M6** | `oxisync-api` (komplette REST-/Event-API + eingebettete MPL-2.0-Web-UI) & `oxisync-tui` | **Interop-Gate 3:** Syncthing-UI & externe REST-Clients laufen gegen `oxisync` |
| **M7** | **Android-App (priorisiert!)**: AAB+APK, Google-Play-Compliance (`targetSdk >= 35`, 16-KB-Alignment, SAF + `MANAGE_EXTERNAL_STORAGE`, FGS-Timeout, Run-Conditions) | Läuft stabil auf Proxmox CT 125 (`android-test`) + echtem Gerät + Play Internal Testing |
| **M8** | `oxisync-tray` (SyncTrayzor-Parität: OS-WebView, Live-Log-/Memory-Panel, Konflikt-Diff, Metered-Pause, Notifications, Autostart) & `oxisync-gui` (native `egui`-UI) | Desktop-Alltagsbetrieb inkl. Live-Logs & beider UI-Modi |
| **M9** | Plattform-Parität & Packaging: Windows (MSI, Portable ZIP, Service, `pcdrju` + VM 123), Linux (`.deb`, `systemd`, musl), FreeBSD (VM 126), macOS (`.app`/`.dmg`, `launchd`), `SHA256SUMS` + SBOM | Alle Zielplattformen bauen & testen grün |
| **M10** | Härtung, Dauer-Fuzzing, Netem-Stresstests, `oxisync doctor`/`ignore-test`, RAM/CPU/Akku-Benchmarks & Migrationsleitfaden | Stabiler Dauerbetrieb + dokumentierter Wechsel von Go-Syncthing |
| **M11** | (Optional) iOS-Evaluierungs-Spike (FileProvider / BGProcessingTask) | Schriftliche Machbarkeitsbewertung |

## 6. Verifikation

```bash
rtk cargo fmt --all -- --check
rtk cargo clippy --workspace --all-targets --all-features -- -D warnings
rtk cargo test --locked --workspace --all-targets
rtk cargo xtask qa guard --base origin/main
rtk cargo xtask qa status
rtk cargo deny check advisories licenses bans sources
```

## 7. Risiken & Gegenmaßnahmen

| Risiko | Gegenmaßnahme |
| --- | --- |
| Google-Play-Prüfung bei `MANAGE_EXTERNAL_STORAGE` / FGS | Prominent Disclosure, vollständige Play-Console-Deklaration, SAF-Fallback, Android-15+-FGS-Timeout-Handling; parallele APK-/F-Droid-Verteilung |
| LevelDB-Formatvarianten beim `migrate-db`-Konverter | Strikter Read-Only-Zugriff, Backup vor Umschaltung, Validierung gegen echte Go-Syncthing-v1-Indizes, Fallback auf frischen Rescan |
| Protokoll-Subtilitäten zwischen Syncthing v1.x und v2.x | Frühe, automatisierte Interop-Gates gegen echtes Go-Syncthing (`v1.27.2` + `v2.x`) |
| 16-KB-Page-Size-Anforderung auf Android 15+ | NDK-Linker-Flags (`-Wl,-z,max-page-size=16384`) und automatische Prüfung im Build-Skript |
| `deny.toml` / Abhängigkeitswachstum durch `egui`, `rusqlite`, `quinn`, `wry` | Feature-Gating, Budget-Erhöhung nur über dokumentierte ADRs, `multiple-versions = "deny"` |
| Große Angriffsfläche (BEP, HTTP, XML, `.stignore`, LevelDB) | `#![forbid(unsafe_code)]` in allen Kern-Crates, No-Panic-Policy, `cargo-fuzz` ab M1 |
