# ADR-0012: Abhängigkeiten für `oxisync-gui`

- **Status:** Angenommen (2026-12-30)

## Kontext

Zusätzlich zur 100 % Syncthing-kompatiblen Web-UI (Port 8384) und zur Ratatui-TUI liefert OxiSync eine native Desktop-UI (`oxisync-gui`) auf Basis derselben `egui`/`egui-elegance`-Version wie `OxiDesk`.

## Entscheidung

- `egui = { version = "0.37", default-features = false }`
- `egui-elegance = { version = "0.21", default-features = false }`
- `eframe = { version = "0.37", default-features = false, features = ["default_fonts", "wgpu", "x11", "wayland"], optional = true }` (hinter Feature `native`)

## Konsequenzen

Das Abhängigkeitsbudget in `dependency-budget.toml` steigt durch `egui 0.37`, `egui-elegance 0.21` und das optionale `eframe`/`wgpu`-Feature (`native`) von `195` auf `437` transitive Produkt-Crates.
