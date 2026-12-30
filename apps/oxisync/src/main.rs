//! OxiSync unified binary dispatcher.
//!
//! Planned subcommands: `serve`, `gui`, `tray`, `tui`, `cli`, `generate`,
//! `decrypt`, `migrate-db`, `ignore-test`, and `doctor`.

#![forbid(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    ExitCode::SUCCESS
}
