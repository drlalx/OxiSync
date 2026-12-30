# ADR-0003: Abhängigkeiten für `oxisync-identity`

- **Status:** Angenommen (2026-12-30)

## Kontext

`oxisync-identity` berechnet und validiert 56-Zeichen-Syncthing-Device-IDs (SHA-256 + RFC-4648-Base32 + Luhn-mod-32), liest DER/PEM-Zertifikate und erzeugt QR-Codes für die Geräte-Kopplung.

## Entscheidung

- `sha2 = { version = "0.11", default-features = false }` – etablierte, auditierte SHA-256-Implementierung (teilt `cpufeatures 0.3` mit `blake3`, kein Versionsduplikat in `deny.toml`).
- `qrcodegen = { version = "1.8", default-features = false }` – winzige Pure-Rust-QR-Bibliothek ohne eigene Abhängigkeiten.
- Base32, Luhn-mod-32, RFC-7468-PEM-Extraktion und Base64 werden klein, testbar und ohne Zusatz-Crates direkt in `oxisync-identity` umgesetzt.

## Konsequenzen

Das Abhängigkeitsbudget in `dependency-budget.toml` steigt von `11` auf `18` (+7 Crates, keine Versionsduplikate).
