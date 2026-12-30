# Migrationsleitfaden: Von Go-Syncthing (v1.x / v2.x) zu OxiSync

Stand: 2026-12-30

OxiSync nutzt dieselben Identitäts-, Konfigurations- und Ordnerformate wie Syncthing. Ein Wechsel ist daher ohne erneutes Pairen deiner Remote-Geräte möglich.

## 1. Vorbereitung & Backup

1. Go-Syncthing sauber beenden (`systemctl --user stop syncthing` oder über die Web-UI).
2. Konfigurationsverzeichnis sichern (z. B. `~/.config/syncthing` bzw. `~/.local/state/syncthing`):
   ```bash
   cp -a ~/.config/syncthing ~/.config/syncthing.backup
   ```

## 2. Identität & Konfiguration übernehmen

OxiSync liest direkt deine vorhandenen Dateien:
- **`cert.pem` & `key.pem`:** Deine **56-Zeichen-Device-ID bleibt identisch**! Prüfen mit:
  ```bash
  oxisync device-id --cert ~/.config/syncthing/cert.pem
  ```
- **`config.xml`:** Vollständig kompatibel (v1.x wie v37 und v2.x; unbekannte Felder werden übersprungen). Prüfen mit:
  ```bash
  oxisync doctor --config ~/.config/syncthing/config.xml
  ```
- **`.stignore`, `.stfolder`, `.stversions`:** Werden unverändert weiterverwendet. Regeln testen mit:
  ```bash
  oxisync ignore-test --ignore-file /pfad/zum/ordner/.stignore beispiel/pfad.tmp
  ```

## 3. LevelDB-Datenbank migrieren (Syncthing v1 → SQLite)

Der eingebaute Konverter liest `index-v0.14.0.db` **strikt schreibgeschützt** und schreibt auf Wunsch einen `.migrated`-Marker:

```bash
oxisync migrate-db \
  --from ~/.config/syncthing/index-v0.14.0.db \
  --to ~/.local/share/oxisync/index.sqlite \
  --mark
```

Die Originaldatenbank bleibt dabei vollständig unangetastet.

## 4. Start & Oberfläche wählen

- **Web-UI (Port 8384, optional originale Syncthing-GUI):**
  ```bash
  oxisync serve --config ~/.config/syncthing/config.xml --cert ~/.config/syncthing/cert.pem
  # Optional mit originalen Syncthing-Assets:
  oxisync serve --config ... --gui-assets /pfad/zu/syncthing/gui/default
  ```
- **Terminal-UI (Server / SSH):** `oxisync tui --config ~/.config/syncthing/config.xml`
- **Native `egui`-Desktop-UI:** `oxisync gui --config ~/.config/syncthing/config.xml` (gebaut mit `--features gui-native`)

## 5. Rollback

Da `cert.pem`, `key.pem`, `config.xml`, `.stfolder`, `.stversions` und `index-v0.14.0.db` unverändert bleiben, kannst du jederzeit sofort wieder Go-Syncthing starten.
