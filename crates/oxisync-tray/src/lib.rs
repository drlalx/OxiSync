//! SyncTrayzor-compatible desktop tray controller, metered-network auto-pause,
//! conflict diff preview, native notification queue, memory telemetry logger,
//! and cross-platform autostart descriptors.

#![forbid(unsafe_code)]

use oxisync_log::{LiveLogBuffer, MemoryTelemetrySnapshot};

/// Visual and operational state reflected by the system tray icon and tooltip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayStatus {
    /// All folders up to date.
    Idle,
    /// Active transfer in progress.
    Syncing {
        /// Overall completion percentage (`0..=100`).
        progress_pct: u8,
    },
    /// Manually paused by the user.
    PausedManual,
    /// Automatically paused because the active network is metered.
    PausedMetered,
    /// One or more `.sync-conflict-` files need attention.
    ConflictWarning {
        /// Number of unresolved conflicts.
        count: usize,
    },
    /// Error condition requiring attention.
    Error(String),
}

impl TrayStatus {
    /// Concise status tooltip string for tray menus and desktop badges.
    #[must_use]
    pub fn tooltip(&self) -> String {
        match self {
            Self::Idle => "OxiSync — Up to date".to_owned(),
            Self::Syncing { progress_pct } => format!("OxiSync — Syncing ({progress_pct}%)"),
            Self::PausedManual => "OxiSync — Paused (manual)".to_owned(),
            Self::PausedMetered => "OxiSync — Paused (metered network)".to_owned(),
            Self::ConflictWarning { count } => {
                format!("OxiSync — {count} conflict(s) detected")
            }
            Self::Error(msg) => format!("OxiSync — Error: {msg}"),
        }
    }
}

/// SyncTrayzor-compatible desktop wrapper preferences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayConfig {
    /// Start hidden in the system tray.
    pub start_minimized: bool,
    /// Closing the main window minimizes to tray instead of exiting.
    pub close_to_tray: bool,
    /// Automatically pause synchronization on metered connections (e.g. cellular hotspot).
    pub pause_on_metered_network: bool,
    /// Launch automatically on user login.
    pub autostart: bool,
    /// Store config, database, and logs next to the executable.
    pub portable_mode: bool,
    /// Emit native desktop notifications for sync events and conflicts.
    pub notifications_enabled: bool,
    /// Periodic interval in seconds for [`MemoryTelemetrySnapshot`] logging (`0` disables).
    pub memory_log_interval_s: u32,
}

impl Default for TrayConfig {
    fn default() -> Self {
        Self {
            start_minimized: false,
            close_to_tray: true,
            pause_on_metered_network: true,
            autostart: false,
            portable_mode: false,
            notifications_enabled: true,
            memory_log_interval_s: 60,
        }
    }
}

/// Desktop notification event emitted by [`TrayController`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayNotification {
    /// A new sync conflict was detected.
    ConflictDetected {
        /// Folder ID.
        folder: String,
        /// Relative conflict path.
        path: String,
    },
    /// A folder finished synchronizing.
    FolderSynced {
        /// Folder ID.
        folder: String,
    },
    /// A remote peer connected.
    DeviceConnected {
        /// Device name or short ID.
        name: String,
    },
    /// Sync paused automatically due to a metered network.
    MeteredPaused,
    /// Sync resumed automatically after returning to an unmetered network.
    MeteredResumed,
}

/// Compact line-based diff preview comparing an original file against a conflict copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictPreview {
    /// Relative path of the conflict copy.
    pub rel_path: String,
    /// Byte length of the original file.
    pub orig_bytes: usize,
    /// Byte length of the conflict copy.
    pub conflict_bytes: usize,
    /// Compact unified-style diff lines (`-`, `+`, ` `).
    pub diff_lines: Vec<String>,
}

impl ConflictPreview {
    /// Computes a bounded line diff preview (`max_lines`) between `orig` and `conflict`.
    #[must_use]
    pub fn build(rel_path: &str, orig: &str, conflict: &str, max_lines: usize) -> Self {
        let orig_lines: Vec<&str> = orig.lines().collect();
        let conf_lines: Vec<&str> = conflict.lines().collect();
        let total = orig_lines.len().max(conf_lines.len());
        let mut diff_lines = Vec::new();

        for idx in 0..total {
            if diff_lines.len() >= max_lines {
                break;
            }
            match (orig_lines.get(idx), conf_lines.get(idx)) {
                (Some(a), Some(b)) if a == b => diff_lines.push(format!("  {a}")),
                (Some(a), Some(b)) => {
                    diff_lines.push(format!("- {a}"));
                    if diff_lines.len() < max_lines {
                        diff_lines.push(format!("+ {b}"));
                    }
                }
                (Some(a), None) => diff_lines.push(format!("- {a}")),
                (None, Some(b)) => diff_lines.push(format!("+ {b}")),
                (None, None) => {}
            }
        }

        Self {
            rel_path: rel_path.to_owned(),
            orig_bytes: orig.len(),
            conflict_bytes: conflict.len(),
            diff_lines,
        }
    }
}

/// Sans-I/O desktop tray controller managing pause precedence, notifications,
/// and memory telemetry logging.
#[derive(Debug, Clone)]
pub struct TrayController {
    /// Active tray preferences.
    pub config: TrayConfig,
    /// Current tray status.
    pub status: TrayStatus,
    manual_pause: bool,
    metered_pause: bool,
    pending_notifications: Vec<TrayNotification>,
}

impl TrayController {
    /// Creates a new [`TrayController`] with `config`.
    #[must_use]
    pub const fn new(config: TrayConfig) -> Self {
        Self {
            config,
            status: TrayStatus::Idle,
            manual_pause: false,
            metered_pause: false,
            pending_notifications: Vec::new(),
        }
    }

    /// Returns `true` when synchronization should be paused for any reason.
    #[must_use]
    pub const fn is_paused(&self) -> bool {
        self.manual_pause || self.metered_pause
    }

    /// Toggles user-initiated pause (always takes precedence over metered auto-resume).
    pub fn set_manual_pause(&mut self, paused: bool) {
        self.manual_pause = paused;
        self.recompute_status();
    }

    /// Updates metered network state and triggers automatic pause/resume if enabled.
    pub fn on_network_metered(&mut self, metered: bool) {
        if !self.config.pause_on_metered_network {
            if self.metered_pause {
                self.metered_pause = false;
                self.recompute_status();
            }
            return;
        }
        if metered && !self.metered_pause {
            self.metered_pause = true;
            if !self.manual_pause {
                self.push_notification(TrayNotification::MeteredPaused);
            }
            self.recompute_status();
        } else if !metered && self.metered_pause {
            self.metered_pause = false;
            if !self.manual_pause {
                self.push_notification(TrayNotification::MeteredResumed);
            }
            self.recompute_status();
        }
    }

    /// Queues a notification if notifications are enabled.
    pub fn push_notification(&mut self, notif: TrayNotification) {
        if self.config.notifications_enabled {
            self.pending_notifications.push(notif);
        }
    }

    /// Drains all queued desktop notifications.
    pub fn drain_notifications(&mut self) -> Vec<TrayNotification> {
        std::mem::take(&mut self.pending_notifications)
    }

    /// Records a [`MemoryTelemetrySnapshot`] into `live_logs` when telemetry logging is enabled.
    pub fn log_memory_telemetry(
        &self,
        live_logs: &LiveLogBuffer,
        snapshot: MemoryTelemetrySnapshot,
    ) {
        if self.config.memory_log_interval_s > 0 {
            live_logs.record_telemetry(snapshot);
        }
    }

    fn recompute_status(&mut self) {
        self.status = if self.manual_pause {
            TrayStatus::PausedManual
        } else if self.metered_pause {
            TrayStatus::PausedMetered
        } else {
            TrayStatus::Idle
        };
    }
}

/// Cross-platform login autostart entry generators.
pub struct AutostartSpec;

impl AutostartSpec {
    /// Generates an XDG `.desktop` autostart entry for Linux/FreeBSD.
    #[must_use]
    pub fn linux_desktop(exec_path: &str, minimized: bool) -> String {
        let flag = if minimized { " --minimized" } else { "" };
        format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=OxiSync\n\
             Comment=Continuous peer-to-peer file synchronization\n\
             Exec={exec_path}{flag}\n\
             Terminal=false\n\
             X-GNOME-Autostart-enabled=true\n"
        )
    }

    /// Generates a macOS `launchd` LaunchAgent plist.
    #[must_use]
    pub fn macos_launch_agent(exec_path: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <plist version=\"1.0\"><dict>\n\
             <key>Label</key><string>dev.oxisync.agent</string>\n\
             <key>ProgramArguments</key><array><string>{exec_path}</string><string>serve</string></array>\n\
             <key>RunAtLoad</key><true/>\n\
             </dict></plist>\n"
        )
    }

    /// Generates the Windows `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` command value.
    #[must_use]
    pub fn windows_run_value(exec_path: &str, minimized: bool) -> String {
        if minimized {
            format!("\"{exec_path}\" gui --minimized")
        } else {
            format!("\"{exec_path}\" gui")
        }
    }
}
