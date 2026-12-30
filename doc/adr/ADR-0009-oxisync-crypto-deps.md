# ADR-0009: Abhängigkeiten für `oxisync-crypto`

- **Status:** Angenommen (2026-12-30)

## Kontext

`oxisync-crypto` setzt die Syncthing-`ReceiveEncrypted`-Kryptografie um: `scrypt` + `HKDF-SHA256` Schlüsselableitung, RFC 5297 AES-256-SIV Dateinamen-/Pfadverschlüsselung und XChaCha20-Poly1305 Block-AEAD.

## Entscheidung

- `chacha20poly1305 = { version = "0.11", default-features = false, features = ["alloc", "getrandom"] }`
- `aes = { version = "0.9", default-features = false }`
- `hkdf = { version = "0.13", default-features = false }`
- `scrypt = { version = "0.12", default-features = false }`
- `sha2 = { version = "0.11", default-features = false }` (bereits im Budget)
- `zeroize = { version = "1.9", default-features = false, features = ["derive"] }` (bereits im Budget)

## Konsequenzen

Das Abhängigkeitsbudget in `dependency-budget.toml` wächst über Welle 3 (`ADR-0009`, `ADR-0010`, `ADR-0011`) insgesamt von `75` auf `195` transitive Produkt-Crates.
