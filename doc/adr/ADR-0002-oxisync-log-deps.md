# ADR-0002: Abhängigkeiten für `oxisync-log`

- **Status:** Angenommen (2026-12-30)

## Kontext

`oxisync-log` stellt das zentrale Logging-Backend (hinter der `log`-Fassade), den Live-Ringpuffer (inkl. Memory-Telemetry), die Secret-Redaktion, Größenrotation und das fälschungssichere Audit-Log bereit.

## Entscheidung

Übernahme der minimalen Lösung aus `OxiDesk` (`oxidesk-log`):

- `log = { version = "0.4", default-features = false, features = ["std"] }` – Standard-Logging-Fassade aller Bibliotheks-Crates.
- `blake3 = { version = "1.8", default-features = false, features = ["pure"] }` – Hash-Kette für das Audit-Log ohne C-/Assembler-Build-Abhängigkeiten (`cc`).

## Alternativen

- `tracing` / `log4rs`: deutlich größerer transitiver Abhängigkeitsbaum, widerspricht dem schlanken Budget-Ziel.

## Konsequenzen

Erhöht das Produkt-Abhängigkeitsbudget in `dependency-budget.toml` von `0` auf `11` (gemessen via `tests/dependency_budget.rs`, da `--all-features`/target-übergreifend auch die Build-Abhängigkeiten von `blake3` gezählt werden).
