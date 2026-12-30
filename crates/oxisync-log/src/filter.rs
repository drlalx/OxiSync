//! Module-level log filtering parsed from `OXISYNC_LOG`-style specifications.

use log::{Level, LevelFilter};

use crate::LogError;

/// Module-aware log level filter parsed from `OXISYNC_LOG`-style directives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFilter {
    default_level: LevelFilter,
    directives: Vec<(String, LevelFilter)>,
}

fn parse_level(raw: &str) -> Result<LevelFilter, LogError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" => Ok(LevelFilter::Off),
        "error" => Ok(LevelFilter::Error),
        "warn" | "warning" => Ok(LevelFilter::Warn),
        "info" => Ok(LevelFilter::Info),
        "debug" => Ok(LevelFilter::Debug),
        "trace" => Ok(LevelFilter::Trace),
        other => Err(LogError::InvalidFilter(format!("unknown level '{other}'"))),
    }
}

impl LogFilter {
    /// Parses a comma-separated filter spec such as
    /// `"info,oxisync_transport=debug,oxisync_proto::frame=trace"`.
    ///
    /// # Errors
    /// Returns [`LogError::InvalidFilter`] if any directive or level is malformed.
    pub fn parse(spec: &str) -> Result<Self, LogError> {
        let mut default_level = LevelFilter::Info;
        let mut directives: Vec<(String, LevelFilter)> = Vec::new();

        for part in spec.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((target_raw, level_raw)) = trimmed.split_once('=') {
                let target = target_raw.trim();
                if target.is_empty() {
                    return Err(LogError::InvalidFilter(format!(
                        "missing module target in '{trimmed}'"
                    )));
                }
                let level = parse_level(level_raw)?;
                if let Some(existing) = directives.iter_mut().find(|(t, _)| t == target) {
                    existing.1 = level;
                } else {
                    directives.push((target.to_owned(), level));
                }
            } else {
                default_level = parse_level(trimmed)?;
            }
        }

        // Sort longest target prefix first for deterministic longest-match lookup.
        directives.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));

        Ok(Self {
            default_level,
            directives,
        })
    }

    /// Returns the maximum enabled level across all directives.
    #[must_use]
    pub fn max_level(&self) -> LevelFilter {
        self.directives
            .iter()
            .map(|(_, lvl)| *lvl)
            .fold(self.default_level, Ord::max)
    }

    /// Returns `true` if a record with `target` and `level` passes this filter.
    #[must_use]
    pub fn enabled(&self, target: &str, level: Level) -> bool {
        let effective = self
            .directives
            .iter()
            .find(|(prefix, _)| target_matches_prefix(target, prefix))
            .map_or(self.default_level, |(_, lvl)| *lvl);

        level <= effective
    }
}

fn target_matches_prefix(target: &str, prefix: &str) -> bool {
    if target == prefix {
        return true;
    }
    target
        .strip_prefix(prefix)
        .is_some_and(|rest| rest.starts_with("::"))
}
