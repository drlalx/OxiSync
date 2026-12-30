# ADR-0007: Abhängigkeiten für `oxisync-db`

- **Status:** Angenommen (2026-12-30)

## Kontext

`oxisync-db` speichert den lokalen Metadaten-Index in SQLite (wie Syncthing v2.0) und bietet zusätzlich einen rein lesenden LevelDB-zu-SQLite-Konverter für die Migration von Syncthing v1 (`index-v0.14.0.db`).

## Entscheidung

- `rusqlite = { version = "0.43", default-features = false, features = ["bundled"] }` – statisch eingebettetes SQLite für reproduzierbare Builds auf Linux, Android, Windows, FreeBSD und macOS.
- Snappy-Dekompressor (`src/snappy.rs`) und LevelDB-SSTable-/WAL-Reader (`src/leveldb.rs`) sind schlank, Panic-frei und ohne Zusatz-Abhängigkeiten umgesetzt.

## Konsequenzen

Das Abhängigkeitsbudget in `dependency-budget.toml` wächst mit `rusqlite 0.43` (`bundled`) und `notify 9.0` (ADR-0008) gemeinsam von `55` auf `75` (+20 Crates inkl. Plattform-Backends).
