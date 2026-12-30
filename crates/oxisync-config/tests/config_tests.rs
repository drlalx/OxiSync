//! Integration tests for `oxisync-config` (`config.xml` and `.stignore`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::process::Command;

use oxisync_config::{
    Compression, Config, FolderConfig, FolderDeviceConfig, FolderType, IgnoreMatch, IgnoreMatcher,
    VersioningConfig,
};
use oxisync_identity::DeviceId;

const GOLDEN_ID: &str = "VZYTH7D-PTMW5PH-TQUZHAH-OJYF3TS-TVSVKMY-3APGPPD-OHW6Z65-WI2KIQK";

const GOLDEN_CONFIG_V37: &str = r#"<configuration version="37">
    <folder id="docs-1" label="Documents" path="/srv/docs" type="sendreceive" rescanIntervalS="60" fsWatcherEnabled="true" fsWatcherDelayS="5" ignorePerms="true">
        <device id="VZYTH7D-PTMW5PH-TQUZHAH-OJYF3TS-TVSVKMY-3APGPPD-OHW6Z65-WI2KIQK" introducedBy="">
            <encryptionPassword>secret-pw</encryptionPassword>
        </device>
        <versioning type="staggered">
            <param key="maxAge" val="31536000"/>
            <cleanupIntervalS>1800</cleanupIntervalS>
        </versioning>
        <paused>false</paused>
        <maxConflicts>5</maxConflicts>
        <markerName>.stfolder</markerName>
    </folder>
    <device id="VZYTH7D-PTMW5PH-TQUZHAH-OJYF3TS-TVSVKMY-3APGPPD-OHW6Z65-WI2KIQK" name="sandbox" compression="always" introducer="true">
        <address>dynamic</address>
        <address>tcp://192.168.178.10:22000</address>
        <paused>false</paused>
        <autoAcceptFolders>true</autoAcceptFolders>
        <maxSendKbps>5000</maxSendKbps>
        <maxRecvKbps>0</maxRecvKbps>
        <untrusted>false</untrusted>
        <numConnections>3</numConnections>
    </device>
    <gui enabled="true" tls="false" debugging="false">
        <address>127.0.0.1:8384</address>
        <apikey>X3xsqGt9wR5o3HpGvVUo9uwuwRf3LWdS</apikey>
        <theme>dark</theme>
    </gui>
    <options>
        <listenAddress>tcp://0.0.0.0:22000</listenAddress>
        <listenAddress>quic://0.0.0.0:22000</listenAddress>
        <globalAnnounceServer>default</globalAnnounceServer>
        <globalAnnounceEnabled>true</globalAnnounceEnabled>
        <localAnnounceEnabled>true</localAnnounceEnabled>
        <localAnnouncePort>21027</localAnnouncePort>
        <localAnnounceMCAddr>[ff12::8384]:21027</localAnnounceMCAddr>
        <relaysEnabled>true</relaysEnabled>
        <natEnabled>true</natEnabled>
        <maxSendKbps>1000</maxSendKbps>
        <maxRecvKbps>2000</maxRecvKbps>
        <reconnectionIntervalS>45</reconnectionIntervalS>
        <unknownFutureOption>ignored</unknownFutureOption>
    </options>
    <defaults>
        <folder id="" label="" path="~" type="sendonly"/>
        <device id="" compression="never"/>
    </defaults>
</configuration>"#;

#[test]
fn parses_and_roundtrips_syncthing_v37_config_xml() {
    let parsed = Config::from_xml(GOLDEN_CONFIG_V37).unwrap();
    assert_eq!(parsed.version, 37);
    assert_eq!(parsed.folders.len(), 1);
    assert_eq!(parsed.devices.len(), 1);

    let folder = &parsed.folders[0];
    assert_eq!(folder.id, "docs-1");
    assert_eq!(folder.label, "Documents");
    assert_eq!(folder.folder_type, FolderType::SendReceive);
    assert_eq!(folder.rescan_interval_s, 60);
    assert!(folder.ignore_perms);
    assert_eq!(folder.max_conflicts, 5);
    assert_eq!(folder.versioning.kind, "staggered");
    assert_eq!(folder.versioning.cleanup_interval_s, 1800);
    assert_eq!(
        folder.versioning.params,
        vec![("maxAge".to_owned(), "31536000".to_owned())]
    );
    assert_eq!(folder.devices[0].encryption_password, "secret-pw");

    let dev = &parsed.devices[0];
    assert_eq!(dev.id, DeviceId::parse(GOLDEN_ID).unwrap());
    assert_eq!(dev.name, "sandbox");
    assert_eq!(dev.compression, Compression::Always);
    assert!(dev.introducer);
    assert!(dev.auto_accept_folders);
    assert_eq!(dev.max_send_kbps, 5000);
    assert_eq!(dev.num_connections, 3);
    assert_eq!(dev.addresses.len(), 2);

    assert_eq!(parsed.gui.address, "127.0.0.1:8384");
    assert_eq!(parsed.gui.apikey, "X3xsqGt9wR5o3HpGvVUo9uwuwRf3LWdS");
    assert_eq!(parsed.gui.theme, "dark");

    assert_eq!(
        parsed.options.listen_addresses,
        vec!["tcp://0.0.0.0:22000", "quic://0.0.0.0:22000"]
    );
    assert_eq!(parsed.options.max_send_kbps, 1000);
    assert_eq!(parsed.options.max_recv_kbps, 2000);
    assert_eq!(parsed.options.reconnection_interval_s, 45);

    let xml = parsed.to_xml().unwrap();
    let reparsed = Config::from_xml(&xml).unwrap();
    assert_eq!(reparsed, parsed);
}

#[test]
fn parses_live_syncthing_generated_config_xml_if_installed() {
    let has_syncthing = Command::new("syncthing")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !has_syncthing {
        return;
    }

    let dir = std::env::temp_dir().join(format!("oxisync-cfg-interop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let out = Command::new("syncthing")
        .args(["generate", "--home"])
        .arg(&dir)
        .arg("--no-default-folder")
        .output()
        .unwrap();
    assert!(out.status.success());

    let raw = std::fs::read_to_string(dir.join("config.xml")).unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    let parsed = Config::from_xml(&raw).unwrap();
    assert_eq!(parsed.version, 37);
    assert_eq!(parsed.devices.len(), 1);
    assert!(parsed.gui.enabled);
    assert!(!parsed.gui.apikey.is_empty());
}

#[test]
fn rejects_invalid_device_id_in_config() {
    let bad = r#"<configuration version="37"><device id="BAD-ID" name="x"/></configuration>"#;
    assert!(Config::from_xml(bad).is_err());
}

#[test]
fn stignore_matrix_covers_flags_globs_and_first_match_wins() {
    let rules = r#"
// Comment line
!important.tmp
(?i)(?d)*.TMP
/build
**/cache
docs/[a-z]*.txt
secret\?file
*.log
"#;
    let matcher = IgnoreMatcher::parse(rules).unwrap();
    assert_eq!(matcher.rule_count(), 7);

    // First-match-wins: negation overrides later *.TMP
    assert_eq!(
        matcher.matches("important.tmp"),
        IgnoreMatch {
            ignored: false,
            deletable: false
        }
    );
    assert_eq!(
        matcher.matches("foo/bar.TmP"),
        IgnoreMatch {
            ignored: true,
            deletable: true
        }
    );
    // Root-anchored directory ignores descendants
    assert!(matcher.matches("build").ignored);
    assert!(matcher.matches("build/out/app").ignored);
    assert!(!matcher.matches("pkg/build/out").ignored);
    // Double-star directory anywhere
    assert!(matcher.matches("a/b/cache").ignored);
    assert!(matcher.matches("a/b/cache/entry").ignored);
    // Character class
    assert!(matcher.matches("docs/alpha.txt").ignored);
    assert!(!matcher.matches("docs/123.txt").ignored);
    // Escaped wildcard
    assert!(matcher.matches("sub/secret?file").ignored);
    assert!(!matcher.matches("sub/secretXfile").ignored);
}

#[test]
fn stignore_supports_includes_and_blocks_cycles_and_traversal() {
    let matcher = IgnoreMatcher::parse_with_loader("#include extra.ignore\n*.bak", |name| {
        assert_eq!(name, "extra.ignore");
        Ok("(?d)temp\n".to_owned())
    })
    .unwrap();
    assert!(matcher.matches("temp").deletable);
    assert!(matcher.matches("a.bak").ignored);

    assert!(
        IgnoreMatcher::parse_with_loader("#include loop.ignore", |_| {
            Ok("#include loop.ignore\n".to_owned())
        })
        .is_err()
    );
    assert!(
        IgnoreMatcher::parse_with_loader("#include ../outside.ignore", |_| Ok(String::new()))
            .is_err()
    );
}

#[test]
fn folder_defaults_roundtrip_cleanly() {
    let id = DeviceId::parse(GOLDEN_ID).unwrap();
    let cfg = Config {
        folders: vec![FolderConfig {
            id: "f1".to_owned(),
            label: "F1".to_owned(),
            path: "/tmp/f1".to_owned(),
            folder_type: FolderType::ReceiveEncrypted,
            devices: vec![FolderDeviceConfig {
                id,
                encryption_password: "pw".to_owned(),
                introduced_by: String::new(),
            }],
            versioning: VersioningConfig::default(),
            ..FolderConfig::default()
        }],
        ..Config::default()
    };
    let xml = cfg.to_xml().unwrap();
    assert_eq!(Config::from_xml(&xml).unwrap(), cfg);
}
