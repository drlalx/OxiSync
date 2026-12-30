# ADR-0008: Abhängigkeiten für `oxisync-fs`

- **Status:** Angenommen (2026-12-30)

## Kontext

`oxisync-fs` stellt den plattformübergreifenden Dateisystem-Watcher, den SHA-256-Block-Scanner, `.stfolder`-Prüfung, atomare Writes, `.stversions`-Versionierung und Konfliktauflösung bereit.

## Entscheidung

- `notify = { version = "9.0", default-features = false, features = ["macos_fsevent"] }` – etablierte, CC0-lizenzierte Watcher-Bibliothek für Linux (inotify), Windows (`ReadDirectoryChangesW`), FreeBSD und macOS (FSEvents).
- Block-Hashing (`sha2 0.11`), `.stignore` (`oxisync-config`) und Protobuf-Typen (`oxisync-proto`) nutzen ausschließlich bereits budgetierte Crates.

## Konsequenzen

Das Abhängigkeitsbudget in `dependency-budget.toml` liegt nach `oxisync-db` (ADR-0007) und `oxisync-fs` bei insgesamt `75` transitiven Produkt-Crates.
