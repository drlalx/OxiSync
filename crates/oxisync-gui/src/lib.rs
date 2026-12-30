//! Native desktop GUI built with `egui` and `egui-elegance`.
//!
//! Layout mirrors Syncthing's two-column Dashboard (Folders left, This Device
//! & Remote Devices right) and adds SyncTrayzor-style Live Logs, Conflict Diff
//! previews, and desktop Tray/Metered/Portable settings tabs.

#![forbid(unsafe_code)]

use egui::{CentralPanel, ScrollArea, Ui};
use elegance::{Badge, BadgeTone};
use oxisync_config::Config;
use oxisync_identity::DeviceId;
use oxisync_log::{LevelFilter, LiveLogBuffer, LiveLogFilter};
use oxisync_tray::{ConflictPreview, TrayController};

/// Active tab inside [`OxiSyncGuiApp`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiTab {
    /// Two-column Syncthing-layout Dashboard.
    Dashboard,
    /// Filterable Live Log viewer with memory telemetry.
    LiveLogs,
    /// Detected conflicts with inline diff preview.
    Conflicts,
    /// SyncTrayzor-style desktop wrapper settings.
    Settings,
}

/// Theme choices mapped onto `egui-elegance`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiTheme {
    /// Dark slate theme.
    Slate,
    /// High-contrast dark charcoal theme.
    Charcoal,
    /// Clean light frost theme.
    Frost,
    /// Soft paper light theme.
    Paper,
}

impl GuiTheme {
    /// Display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Slate => "Slate",
            Self::Charcoal => "Charcoal",
            Self::Frost => "Frost",
            Self::Paper => "Paper",
        }
    }
}

/// View-model and immediate-mode renderer for the native OxiSync desktop UI.
#[derive(Debug, Clone)]
pub struct OxiSyncGuiApp {
    /// Local device ID.
    pub my_id: DeviceId,
    /// Active Syncthing-compatible configuration snapshot.
    pub config: Config,
    /// Shared live log ring buffer.
    pub logs: LiveLogBuffer,
    /// SyncTrayzor-compatible tray controller.
    pub tray: TrayController,
    /// Detected conflict diff previews.
    pub conflicts: Vec<ConflictPreview>,
    /// Selected tab.
    pub active_tab: GuiTab,
    /// Active theme.
    pub theme: GuiTheme,
    /// Live log substring search query.
    pub log_search: String,
    /// Live log minimum severity filter.
    pub log_level: LevelFilter,
    /// Selected conflict preview index.
    pub selected_conflict: usize,
}

impl OxiSyncGuiApp {
    /// Creates a new [`OxiSyncGuiApp`] view-model.
    #[must_use]
    pub fn new(my_id: DeviceId, config: Config, logs: LiveLogBuffer, tray: TrayController) -> Self {
        Self {
            my_id,
            config,
            logs,
            tray,
            conflicts: Vec::new(),
            active_tab: GuiTab::Dashboard,
            theme: GuiTheme::Slate,
            log_search: String::new(),
            log_level: LevelFilter::Info,
            selected_conflict: 0,
        }
    }

    /// Renders one frame of the desktop GUI (fully testable without a GPU window).
    pub fn render_ui(&mut self, ui: &mut Ui) {
        CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("OxiSync");
                let tone = if self.tray.is_paused() {
                    BadgeTone::Warning
                } else {
                    BadgeTone::Ok
                };
                ui.add(Badge::new(self.tray.status.tooltip(), tone));
                ui.separator();
                for (tab, label) in [
                    (GuiTab::Dashboard, "Dashboard"),
                    (GuiTab::LiveLogs, "Live Logs"),
                    (GuiTab::Conflicts, "Conflicts"),
                    (GuiTab::Settings, "Settings"),
                ] {
                    if ui.selectable_label(self.active_tab == tab, label).clicked() {
                        self.active_tab = tab;
                    }
                }
            });
            ui.separator();

            match self.active_tab {
                GuiTab::Dashboard => self.render_dashboard(ui),
                GuiTab::LiveLogs => self.render_logs(ui),
                GuiTab::Conflicts => self.render_conflicts(ui),
                GuiTab::Settings => self.render_settings(ui),
            }
        });
    }

    fn render_dashboard(&self, ui: &mut Ui) {
        ui.columns(2, |cols| {
            if let Some(left) = cols.first_mut() {
                left.heading("Folders");
                left.separator();
                if self.config.folders.is_empty() {
                    left.label("No folders configured.");
                } else {
                    for f in &self.config.folders {
                        left.group(|ui| {
                            let title = if f.label.is_empty() { &f.id } else { &f.label };
                            ui.strong(title);
                            ui.label(format!("{:?} — {}", f.folder_type, f.path));
                        });
                    }
                }
            }
            if let Some(right) = cols.get_mut(1) {
                right.heading("This Device");
                right.separator();
                right.monospace(self.my_id.to_canonical_string());
                right.add_space(10.0);
                right.heading("Remote Devices");
                right.separator();
                if self.config.devices.is_empty() {
                    right.label("No remote devices configured.");
                } else {
                    for d in &self.config.devices {
                        right.group(|ui| {
                            let name = if d.name.is_empty() {
                                d.id.short_id()
                            } else {
                                d.name.clone()
                            };
                            ui.strong(name);
                            ui.monospace(d.id.to_canonical_string());
                        });
                    }
                }
            }
        });
    }

    fn render_logs(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Search:");
            ui.text_edit_singleline(&mut self.log_search);
            ui.separator();
            for (lvl, name) in [
                (LevelFilter::Error, "Error"),
                (LevelFilter::Warn, "Warn"),
                (LevelFilter::Info, "Info"),
                (LevelFilter::Debug, "Debug"),
                (LevelFilter::Trace, "Trace"),
            ] {
                if ui.selectable_label(self.log_level == lvl, name).clicked() {
                    self.log_level = lvl;
                }
            }
        });
        ui.separator();

        let entries = self.logs.query(&LiveLogFilter {
            min_level: self.log_level,
            target_prefix: None,
            contains: (!self.log_search.is_empty()).then(|| self.log_search.clone()),
        });
        ScrollArea::vertical().show(ui, |ui| {
            for e in entries.into_iter().rev() {
                ui.monospace(format!("[{:?}] {} — {}", e.level, e.target, e.message));
            }
        });
    }

    fn render_conflicts(&mut self, ui: &mut Ui) {
        if self.conflicts.is_empty() {
            ui.label("No sync conflicts detected.");
            return;
        }
        ui.columns(2, |cols| {
            if let Some(left) = cols.first_mut() {
                left.heading("Conflicts");
                for (idx, c) in self.conflicts.iter().enumerate() {
                    if left
                        .selectable_label(self.selected_conflict == idx, &c.rel_path)
                        .clicked()
                    {
                        self.selected_conflict = idx;
                    }
                }
            }
            if let Some(right) = cols.get_mut(1) {
                right.heading("Diff Preview");
                if let Some(c) = self.conflicts.get(self.selected_conflict) {
                    right.label(format!(
                        "original: {} B | conflict: {} B",
                        c.orig_bytes, c.conflict_bytes
                    ));
                    right.separator();
                    ScrollArea::vertical().show(right, |ui| {
                        for line in &c.diff_lines {
                            ui.monospace(line);
                        }
                    });
                }
            }
        });
    }

    fn render_settings(&mut self, ui: &mut Ui) {
        ui.heading("Desktop & Tray Settings (SyncTrayzor parity)");
        ui.separator();
        ui.checkbox(
            &mut self.tray.config.start_minimized,
            "Start minimized to tray",
        );
        ui.checkbox(&mut self.tray.config.close_to_tray, "Close window to tray");
        ui.checkbox(
            &mut self.tray.config.pause_on_metered_network,
            "Pause sync on metered networks",
        );
        ui.checkbox(&mut self.tray.config.autostart, "Start on login");
        ui.checkbox(&mut self.tray.config.portable_mode, "Portable mode");
        ui.checkbox(
            &mut self.tray.config.notifications_enabled,
            "Desktop notifications",
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.label("Theme:");
            for t in [
                GuiTheme::Slate,
                GuiTheme::Charcoal,
                GuiTheme::Frost,
                GuiTheme::Paper,
            ] {
                if ui.selectable_label(self.theme == t, t.label()).clicked() {
                    self.theme = t;
                }
            }
        });
    }
}

#[cfg(feature = "native")]
impl eframe::App for OxiSyncGuiApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.render_ui(ui);
    }
}

/// Launches the native `eframe` desktop window when compiled with `--features native`.
///
/// # Errors
/// Returns an error string if the windowing or GPU backend fails to initialize.
#[cfg(feature = "native")]
pub fn run_native_gui(app: OxiSyncGuiApp) -> Result<(), String> {
    let options = eframe::NativeOptions::default();
    eframe::run_native("OxiSync", options, Box::new(|_cc| Ok(Box::new(app))))
        .map_err(|e| e.to_string())
}
