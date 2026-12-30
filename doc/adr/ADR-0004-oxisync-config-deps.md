# ADR-0004: Abhängigkeiten für `oxisync-config`

- **Status:** Angenommen (2026-12-30)

## Kontext

`oxisync-config` liest und schreibt Syncthing-`config.xml`-Dateien (v1.x & v2.x) und wertet `.stignore`-Regelwerke aus.

## Entscheidung

- `quick-xml = { version = "0.42", default-features = false }` – schlanker, sicherer Streaming-XML-Parser/-Writer ohne `serde`-Apparat.
- Der `.stignore`-Parser (inkl. `#include`, `(?i)`, `(?d)`, `!`, Globbing, Zyklus- und Traversal-Schutz) wird ohne Zusatz-Abhängigkeiten direkt in Rust umgesetzt.

## Konsequenzen

Das Abhängigkeitsbudget in `dependency-budget.toml` steigt von `18` auf `20` (`quick-xml 0.42.0` + `memchr 2.8.4`, keine Versionsduplikate).
