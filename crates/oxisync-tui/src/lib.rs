//! Terminal user interface (Ratatui) for headless, server, and SSH operation.

#![forbid(unsafe_code)]

use std::io;
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use oxisync_config::Config;
use oxisync_identity::DeviceId;
use oxisync_log::{LevelFilter, LiveLogBuffer, LiveLogFilter};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph, Tabs};
use ratatui::{Frame, Terminal};

/// Active view tab inside [`TuiApp`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuiTab {
    /// Configured synchronized folders.
    Folders,
    /// Local and remote devices.
    Devices,
    /// Live ring-buffer logs (SyncTrayzor diagnostics).
    Logs,
    /// Detected `.sync-conflict-` files.
    Conflicts,
}

impl TuiTab {
    const ALL: [Self; 4] = [Self::Folders, Self::Devices, Self::Logs, Self::Conflicts];

    /// Short display title for the tab bar.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Folders => "Folders",
            Self::Devices => "Devices",
            Self::Logs => "Logs",
            Self::Conflicts => "Conflicts",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Folders => 0,
            Self::Devices => 1,
            Self::Logs => 2,
            Self::Conflicts => 3,
        }
    }

    /// Cycles to the next tab.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Folders => Self::Devices,
            Self::Devices => Self::Logs,
            Self::Logs => Self::Conflicts,
            Self::Conflicts => Self::Folders,
        }
    }
}

/// Pure, testable UI state for the OxiSync TUI.
#[derive(Debug, Clone)]
pub struct TuiApp {
    /// Local Device ID.
    pub my_id: DeviceId,
    /// Active configuration snapshot.
    pub config: Config,
    /// Shared live log ring buffer.
    pub logs: LiveLogBuffer,
    /// Detected conflict paths (`"<folder>: <rel_path>"`).
    pub conflicts: Vec<String>,
    /// Currently selected tab.
    pub active_tab: TuiTab,
    /// Minimum log level displayed in the Logs tab.
    pub log_level: LevelFilter,
    /// Selected list row index.
    pub selected: usize,
    /// Set to `true` when the user quits (`q` / `Esc`).
    pub should_quit: bool,
}

impl TuiApp {
    /// Creates a new [`TuiApp`] state.
    #[must_use]
    pub const fn new(
        my_id: DeviceId,
        config: Config,
        logs: LiveLogBuffer,
        conflicts: Vec<String>,
    ) -> Self {
        Self {
            my_id,
            config,
            logs,
            conflicts,
            active_tab: TuiTab::Folders,
            log_level: LevelFilter::Info,
            selected: 0,
            should_quit: false,
        }
    }

    /// Handles a single keyboard input key.
    pub fn handle_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('q') | KeyCode::Esc => self.should_quit = true,
            KeyCode::Tab => {
                self.active_tab = self.active_tab.next();
                self.selected = 0;
            }
            KeyCode::Down | KeyCode::Char('j') => self.selected = self.selected.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') => self.selected = self.selected.saturating_sub(1),
            KeyCode::Char('f') => {
                self.log_level = match self.log_level {
                    LevelFilter::Error => LevelFilter::Warn,
                    LevelFilter::Warn => LevelFilter::Info,
                    LevelFilter::Info => LevelFilter::Debug,
                    LevelFilter::Debug => LevelFilter::Trace,
                    _ => LevelFilter::Error,
                };
            }
            _ => {}
        }
    }
}

/// Renders one frame of [`TuiApp`] into `frame` (pure, testable with `TestBackend`).
pub fn render(frame: &mut Frame<'_>, app: &TuiApp) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(5),
            Constraint::Length(2),
        ])
        .split(frame.area());

    let titles: Vec<Line<'_>> = TuiTab::ALL.iter().map(|t| Line::from(t.title())).collect();
    let header_title = format!(" OxiSync TUI — {} ", app.my_id.short_id());
    let tabs = Tabs::new(titles)
        .select(app.active_tab.index())
        .block(Block::default().borders(Borders::ALL).title(header_title))
        .highlight_style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        );
    if let Some(&area) = chunks.first() {
        frame.render_widget(tabs, area);
    }

    let body_area = chunks.get(1).copied().unwrap_or(frame.area());
    match app.active_tab {
        TuiTab::Folders => {
            let items: Vec<ListItem<'_>> = if app.config.folders.is_empty() {
                vec![ListItem::new("No folders configured.")]
            } else {
                app.config
                    .folders
                    .iter()
                    .map(|f| {
                        ListItem::new(format!(
                            "{} ({:?}) — {}",
                            if f.label.is_empty() { &f.id } else { &f.label },
                            f.folder_type,
                            f.path
                        ))
                    })
                    .collect()
            };
            let list =
                List::new(items).block(Block::default().borders(Borders::ALL).title("Folders"));
            frame.render_widget(list, body_area);
        }
        TuiTab::Devices => {
            let items: Vec<ListItem<'_>> = if app.config.devices.is_empty() {
                vec![ListItem::new("No remote devices configured.")]
            } else {
                app.config
                    .devices
                    .iter()
                    .map(|d| {
                        ListItem::new(format!(
                            "{} — {}",
                            if d.name.is_empty() {
                                d.id.short_id()
                            } else {
                                d.name.clone()
                            },
                            d.id
                        ))
                    })
                    .collect()
            };
            let list =
                List::new(items).block(Block::default().borders(Borders::ALL).title("Devices"));
            frame.render_widget(list, body_area);
        }
        TuiTab::Logs => {
            let filtered = app.logs.query(&LiveLogFilter {
                min_level: app.log_level,
                target_prefix: None,
                contains: None,
            });
            let items: Vec<ListItem<'_>> = if filtered.is_empty() {
                vec![ListItem::new("No log entries matching filter.")]
            } else {
                filtered
                    .into_iter()
                    .rev()
                    .map(|e| ListItem::new(format!("[{:?}] {} — {}", e.level, e.target, e.message)))
                    .collect()
            };
            let list = List::new(items).block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!("Live Logs (min level: {:?})", app.log_level)),
            );
            frame.render_widget(list, body_area);
        }
        TuiTab::Conflicts => {
            let items: Vec<ListItem<'_>> = if app.conflicts.is_empty() {
                vec![ListItem::new("No sync conflicts detected.")]
            } else {
                app.conflicts
                    .iter()
                    .map(|c| ListItem::new(c.as_str()))
                    .collect()
            };
            let list =
                List::new(items).block(Block::default().borders(Borders::ALL).title("Conflicts"));
            frame.render_widget(list, body_area);
        }
    }

    let footer = Paragraph::new(Line::from(vec![
        Span::styled("Tab", Style::default().fg(Color::Cyan)),
        Span::raw(": switch view  "),
        Span::styled("f", Style::default().fg(Color::Cyan)),
        Span::raw(": log level  "),
        Span::styled("q", Style::default().fg(Color::Cyan)),
        Span::raw(": quit"),
    ]));
    if let Some(&area) = chunks.get(2) {
        frame.render_widget(footer, area);
    }
}

/// Runs the interactive terminal TUI loop until the user quits.
///
/// # Errors
/// Returns [`io::Error`] if terminal setup or drawing fails.
pub fn run_terminal_tui(mut app: TuiApp) -> io::Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let res = (|| -> io::Result<()> {
        while !app.should_quit {
            terminal.draw(|f| render(f, &app))?;
            if event::poll(Duration::from_millis(200))?
                && let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                app.handle_key(key.code);
            }
        }
        Ok(())
    })();

    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();
    res
}
