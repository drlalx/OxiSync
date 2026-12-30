# Google-Play-Compliance-Checkliste für OxiSync Android

Stand: 2026-12-30 · Paket: `dev.oxisync.app`

## 1. Technische Anforderungen (erfüllt)

- **Target SDK:** `targetSdkVersion = 35` (Android 15), `minSdkVersion = 28` (Android 9).
- **64-Bit-ABIs:** `arm64-v8a` und `x86_64` (konfiguriert in `android/build.gradle.kts` und `scripts/android-test.sh`).
- **16-KB-Page-Size-Alignment:**
  - `android:extractNativeLibs="false"` + `useLegacyPackaging = false` in Gradle.
  - Unkomprimierte `.so`-Speicherung (`ZIP_STORED`) + `zipalign -P 16 4` in `scripts/build-android-apk.sh`.
  - Rust-Linker-Flag `-C link-arg=-Wl,-z,max-page-size=16384`.
- **Kein Nachladen ausführbarer Binaries:** `OxiSyncService` startet ausschließlich das im AAB/APK signiert ausgelieferte `liboxisync.so` aus `getApplicationInfo().nativeLibraryDir`.
- **Foreground Service (Android 14/15+):** `FOREGROUND_SERVICE_DATA_SYNC` inkl. `onTimeout(int, int)`-Handler zum sauberen Herunterfahren.

## 2. Play-Console-Deklarationen (vor Store-Upload)

1. **`MANAGE_EXTERNAL_STORAGE` (All Files Access):**
   - Kernfunktion: bidirektionale Peer-to-Peer-Dateisynchronisation beliebiger Nutzerordner (1:1 Syncthing-Kompatibilität).
   - **Prominent Disclosure:** in `MainActivity.showAllFilesDisclosure()` vor Öffnen der Systemeinstellungen implementiert.
   - **SAF-Fallback:** Vollwertiger Ordner-Picker (`ACTION_OPEN_DOCUMENT_TREE` + persistente URI-Rechte) für Nutzer ohne All-Files-Access.
2. **Foreground Service (`dataSync`):**
   - Kurzes Demo-Video im Play Console Formular bereitstellen (Start des Sync-Dienstes, sichtbare Notification, Stop/Restart).
3. **App Signing & AAB-Build:**
   - Release-Bundle erzeugen mit `gradle bundleRelease` (nach Ablegen von `liboxisync.so` unter `android/jniLibs/<abi>/`).
   - Upload-Key im Play Console App Signing hinterlegen.
4. **Data Safety:**
   - Keine Telemetrie an Dritte, keine Werbung, keine Accounts, Ende-zu-Ende-verschlüsselte Peer-to-Peer-Übertragung (mTLS `bep/1.0`).
