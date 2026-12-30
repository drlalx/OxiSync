# ADR-0005: Abhängigkeiten für `oxisync-proto`

- **Status:** Angenommen (2026-12-30)

## Kontext

`oxisync-proto` implementiert das Syncthing Block Exchange Protocol (BEP v1.0/v2.0) inklusive Framing, Protobuf-Nachrichten, optionaler LZ4-Block-Kompression und Sans-I/O-Zustandsmaschine.

## Entscheidung

- `lz4_flex = { version = "0.11", default-features = false }` – reine Rust-Implementierung der LZ4-Block-Kompression (kein `frame`, kein C-Code).
- Der Protobuf-Wire-Codec wird schlank, sicher und ohne Codegen-/Build-Abhängigkeiten (`prost-build`/`protoc`) direkt in `src/wire.rs` umgesetzt.

## Konsequenzen

Das Abhängigkeitsbudget in `dependency-budget.toml` steigt von `20` auf `21` (`lz4_flex 0.11.7`, keine weiteren transitiven Crates, keine Versionsduplikate).
