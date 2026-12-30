# ADR-0011: Abhängigkeiten für `oxisync-tui`

- **Status:** Angenommen (2026-12-30)

## Kontext

`oxisync-tui` stellt eine ressourcensparende Terminal-Oberfläche (Ordner, Geräte, Live-Logs, Konflikte) für Headless-Server, SSH-Sitzungen und schlanke ARM-Hosts (z. B. Cubietruck) bereit.

## Entscheidung

- `ratatui = { version = "0.30", default-features = false, features = ["crossterm"] }`
- `crossterm = { version = "0.29", default-features = false, features = ["events"] }`

## Konsequenzen

Das Abhängigkeitsbudget in `dependency-budget.toml` wächst über Welle 3 (`ADR-0009`, `ADR-0010`, `ADR-0011`) insgesamt von `75` auf `195` transitive Produkt-Crates.
