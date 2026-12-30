# T93 – iOS-Machbarkeitsbewertung (Spike)

Stand: 2026-12-30 · Status: abgeschlossen (Bewertung)

## Fragestellung

Kann OxiSync als vollwertiger Syncthing-Client auf iOS betrieben werden, analog zur Google-Play-Android-App?

## Technische Bewertung

1. **Rust-Kern:** Die Crates `oxisync-log`, `oxisync-identity`, `oxisync-config`, `oxisync-proto`, `oxisync-crypto`, `oxisync-db`, `oxisync-net` und `oxisync-engine` kompilieren als reine Rust-`staticlib` (`aarch64-apple-ios`) via C-ABI/Swift-Bridge problemlos.
2. **Größtes Hindernis – Hintergrundausführung:**
   - Apple erlaubt **keine dauerhaft laufenden Foreground-Services** wie Android (`FOREGROUND_SERVICE_DATA_SYNC`).
   - Synchronisation im Hintergrund ist nur über **`BGProcessingTask`** (unregelmäßig, OS-gesteuert, typischerweise nur am Ladegerät/WLAN) oder **Silent Push** möglich.
3. **Dateisystem-Integration:**
   - Kein direkter systemweiter Dateisystemzugriff (`MANAGE_EXTERNAL_STORAGE` existiert nicht).
   - Der idiomatische Weg ist eine **`NSFileProviderReplicatedExtension`** (wie iCloud/Nextcloud). Diese Extension unterliegt jedoch einem strengen Speicherlimit (~50–60 MB RSS), das mit OxiSync (Rust + SQLite, ohne Go-GC) realistisch einhaltbar ist – deutlich besser als mit Go-Syncthing.

## Empfehlung

- **Phase 1:** On-Demand-Sync in der Haupt-App + `BGProcessingTask` (WLAN + Laden) mit WebView/SwiftUI.
- **Phase 2 (optional):** `NSFileProviderReplicatedExtension` für nahtlose Integration in die iOS-Dateien-App.
- **Aufwand:** Erst starten, wenn Android (M7) und Desktop (M8/M9) produktiv im Alltag laufen.
