//! OxiSync unified binary dispatcher.
//!
//! Subcommands: `version`, `device-id`, `migrate-db`, `ignore-test`,
//! `conflicts`, `doctor`, `serve`, and `tui`.

#![forbid(unsafe_code)]

mod daemon;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use oxisync_config::{Config, IgnoreMatcher};
use oxisync_db::{MetadataStore, migrate_leveldb_dir};
use oxisync_fs::find_conflicts;
use oxisync_identity::DeviceId;
use oxisync_log::{LiveLogBuffer, now_unix_ms};
use oxisync_tui::{TuiApp, run_terminal_tui};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("oxisync error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let Some(cmd) = args.first().map(String::as_str) else {
        print_usage();
        return Ok(());
    };
    let rest = args.get(1..).unwrap_or(&[]);
    match cmd {
        "version" | "--version" | "-V" => {
            println!(
                "oxisync v{} ({} {})",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH
            );
            Ok(())
        }
        "help" | "--help" | "-h" => {
            print_usage();
            Ok(())
        }
        "device-id" => cmd_device_id(rest),
        "migrate-db" => cmd_migrate_db(rest),
        "ignore-test" => cmd_ignore_test(rest),
        "conflicts" => cmd_conflicts(rest),
        "doctor" => cmd_doctor(rest),
        "serve" => cmd_serve(rest),
        "gui" => cmd_gui(rest),
        "tui" => cmd_tui(rest),
        other => Err(format!("unknown subcommand '{other}' (run `oxisync help`)")),
    }
}

fn print_usage() {
    println!(
        "oxisync v{} — Syncthing-compatible sync engine in Rust (MPL-2.0)\n\
         \n\
         Usage:\n\
         \toxisync version\n\
         \toxisync device-id --cert <cert.pem>\n\
         \toxisync migrate-db --from <leveldb-dir> --to <sqlite.db> [--mark]\n\
         \toxisync ignore-test --ignore-file <.stignore> <rel-path>\n\
         \toxisync conflicts --folder <dir>\n\
         \toxisync doctor [--config <config.xml>]\n\
         \toxisync serve [--home <dir>] [--config <config.xml>] [--cert <cert.pem>] [--key <key.pem>] [--db <index.sqlite>] [--gui-addr <addr>] [--bep-addr <addr>] [--gui-assets <dir>] [--no-discovery]\n\
         \toxisync gui [--config <config.xml>] [--cert <cert.pem>]\n\
         \toxisync tui [--config <config.xml>] [--cert <cert.pem>]",
        env!("CARGO_PKG_VERSION")
    );
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == flag {
            return iter.next().cloned();
        }
    }
    None
}

fn cmd_device_id(args: &[String]) -> Result<(), String> {
    let cert_path = flag_value(args, "--cert").ok_or("missing --cert <cert.pem>")?;
    let pem =
        std::fs::read_to_string(&cert_path).map_err(|e| format!("cannot read {cert_path}: {e}"))?;
    let id = DeviceId::from_cert_pem(&pem).map_err(|e| e.to_string())?;
    println!("{id}");
    Ok(())
}

fn cmd_migrate_db(args: &[String]) -> Result<(), String> {
    let from = flag_value(args, "--from").ok_or("missing --from <leveldb-dir>")?;
    let to = flag_value(args, "--to").ok_or("missing --to <sqlite.db>")?;
    let write_marker = args.iter().any(|a| a == "--mark");
    let mut store = MetadataStore::open(&to).map_err(|e| e.to_string())?;
    let now_s = i64::try_from(now_unix_ms() / 1000).unwrap_or(0);
    let report =
        migrate_leveldb_dir(&from, &mut store, now_s, write_marker).map_err(|e| e.to_string())?;
    println!(
        "migrated folders={} devices={} files={} skipped={}",
        report.folders, report.devices, report.files, report.skipped_keys
    );
    Ok(())
}

fn cmd_ignore_test(args: &[String]) -> Result<(), String> {
    let ignore_file =
        flag_value(args, "--ignore-file").ok_or("missing --ignore-file <.stignore>")?;
    let rel_path = args
        .last()
        .filter(|a| !a.starts_with("--") && a.as_str() != ignore_file.as_str())
        .ok_or("missing <rel-path>")?;
    let matcher = IgnoreMatcher::from_file(&ignore_file).map_err(|e| e.to_string())?;
    let res = matcher.matches(rel_path);
    println!(
        "path={} ignored={} deletable={}",
        rel_path, res.ignored, res.deletable
    );
    Ok(())
}

fn cmd_conflicts(args: &[String]) -> Result<(), String> {
    let folder = flag_value(args, "--folder").ok_or("missing --folder <dir>")?;
    let found = find_conflicts(Path::new(&folder)).map_err(|e| e.to_string())?;
    if found.is_empty() {
        println!("no conflicts found");
    } else {
        for c in found {
            println!("{c}");
        }
    }
    Ok(())
}

fn cmd_doctor(args: &[String]) -> Result<(), String> {
    println!("oxisync doctor v{}", env!("CARGO_PKG_VERSION"));
    println!(
        "os={} arch={}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    if let Some(cfg_path) = flag_value(args, "--config") {
        let raw = std::fs::read_to_string(&cfg_path)
            .map_err(|e| format!("cannot read {cfg_path}: {e}"))?;
        let cfg = Config::from_xml(&raw).map_err(|e| e.to_string())?;
        println!(
            "config=ok version={} folders={} devices={} gui={}",
            cfg.version,
            cfg.folders.len(),
            cfg.devices.len(),
            cfg.gui.address
        );
    } else {
        println!("config=skipped (pass --config <config.xml>)");
    }
    Ok(())
}

fn load_config_and_id(args: &[String]) -> Result<(Config, DeviceId), String> {
    let cfg = if let Some(cfg_path) = flag_value(args, "--config") {
        let raw = std::fs::read_to_string(&cfg_path)
            .map_err(|e| format!("cannot read {cfg_path}: {e}"))?;
        Config::from_xml(&raw).map_err(|e| e.to_string())?
    } else {
        Config::default()
    };
    let my_id = if let Some(cert_path) = flag_value(args, "--cert") {
        let pem = std::fs::read_to_string(&cert_path)
            .map_err(|e| format!("cannot read {cert_path}: {e}"))?;
        DeviceId::from_cert_pem(&pem).map_err(|e| e.to_string())?
    } else {
        cfg.devices
            .first()
            .map_or_else(|| DeviceId::from_bytes([0u8; 32]), |d| d.id)
    };
    Ok((cfg, my_id))
}

fn cmd_serve(args: &[String]) -> Result<(), String> {
    let config_opt = flag_value(args, "--config").map(PathBuf::from);
    let home_dir = flag_value(args, "--home")
        .map(PathBuf::from)
        .or_else(|| {
            config_opt
                .as_ref()
                .and_then(|p| p.parent())
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf)
        })
        .unwrap_or_else(default_home_dir);
    let config_path = config_opt.unwrap_or_else(|| home_dir.join("config.xml"));
    let cert_path = flag_value(args, "--cert")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir.join("cert.pem"));
    let key_path = flag_value(args, "--key")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir.join("key.pem"));
    let db_path = flag_value(args, "--db")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir.join("index.sqlite"));

    daemon::run_daemon(daemon::DaemonOptions {
        home_dir,
        config_path,
        cert_path,
        key_path,
        db_path,
        gui_addr_override: flag_value(args, "--gui-addr"),
        bep_addr_override: flag_value(args, "--bep-addr"),
        gui_assets: flag_value(args, "--gui-assets").map(PathBuf::from),
        disable_discovery: args.iter().any(|a| a == "--no-discovery"),
    })
}

fn default_home_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_STATE_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("oxisync");
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home).join(".local/state/oxisync");
    }
    PathBuf::from(".")
}

#[cfg(feature = "gui-native")]
fn cmd_gui(args: &[String]) -> Result<(), String> {
    let (cfg, my_id) = load_config_and_id(args)?;
    let tray = oxisync_tray::TrayController::new(oxisync_tray::TrayConfig::default());
    let app = oxisync_gui::OxiSyncGuiApp::new(my_id, cfg, LiveLogBuffer::new(2048), tray);
    oxisync_gui::run_native_gui(app)
}

#[cfg(not(feature = "gui-native"))]
fn cmd_gui(_args: &[String]) -> Result<(), String> {
    Err("native egui GUI not enabled in this build (rebuild with --features gui-native)".to_owned())
}

fn cmd_tui(args: &[String]) -> Result<(), String> {
    let (cfg, my_id) = load_config_and_id(args)?;
    let mut conflicts = Vec::new();
    for f in &cfg.folders {
        if let Ok(found) = find_conflicts(Path::new(&f.path)) {
            for rel in found {
                conflicts.push(format!("{}: {rel}", f.id));
            }
        }
    }
    let app = TuiApp::new(my_id, cfg, LiveLogBuffer::new(1024), conflicts);
    run_terminal_tui(app).map_err(|e| e.to_string())
}
