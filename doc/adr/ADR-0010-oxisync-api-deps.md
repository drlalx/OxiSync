# ADR-0010: Abhängigkeiten für `oxisync-api`

- **Status:** Angenommen (2026-12-30)

## Kontext

`oxisync-api` stellt die 100 % Syncthing-kompatible REST-API (`/rest/...`), den Long-Polling-Event-Stream (`/rest/events`) sowie die eingebettete Web-UI (inkl. optionalem `--gui-assets`-Override für Upstream-Syncthing `gui/default/`) bereit.

## Entscheidung

- `axum = { version = "0.8", default-features = false, features = ["http1", "tokio", "query", "json"] }`
- `serde = { version = "1.0", default-features = false, features = ["derive", "std"] }`
- `serde_json = { version = "1.0", default-features = false, features = ["std"] }`

## Konsequenzen

Das Abhängigkeitsbudget in `dependency-budget.toml` wächst über Welle 3 (`ADR-0009`, `ADR-0010`, `ADR-0011`) insgesamt von `75` auf `195` transitive Produkt-Crates.
