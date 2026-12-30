# ADR-0006: Abhängigkeiten für `oxisync-net`

- **Status:** Angenommen (2026-12-30)

## Kontext

`oxisync-net` stellt gegenseitig authentifizierte TLS-1.2/1.3-Verbindungen mit ALPN `bep/1.0` und Device-ID-Pinning über TCP sowie den Syncthing-Relay-v1-Codec bereit.

## Entscheidung

- `tokio = { version = "1", default-features = false, features = ["rt", "rt-multi-thread", "net", "time", "io-util", "sync", "macros"] }` – keine `full`-Features.
- `rustls = { version = "0.23", default-features = false, features = ["ring", "std", "tls12"] }` + `tokio-rustls = { version = "0.26", default-features = false, features = ["ring", "tls12"] }` + `rustls-pki-types = { version = "1", default-features = false, features = ["std"] }` – bewährter, reiner Rust-/ring-TLS-Stack ohne OpenSSL-Systemabhängigkeit.
- Das Relay-v1-Protokoll (`0x9E79BC40`) wird ohne Zusatz-Abhängigkeiten direkt in `src/relay.rs` umgesetzt.

## Konsequenzen

Das Abhängigkeitsbudget in `dependency-budget.toml` steigt von `21` auf `55` (+34 Crates inkl. plattformspezifischer Windows-Targets von `mio`/`socket2` vs. `tokio`). Hinweis: Für `cargo deny bans` müssen ggf. `windows-link` (`0.2`/`0.101`) und `windows-sys` (`0.52`/`0.61`) als unvermeidliche transitive Upstream-Duplikate beobachtet bzw. mit Skip-Kommentar dokumentiert werden.
