//! Syncthing-compatible `.stignore` parser and matcher (Sans-I/O core with
//! optional filesystem loader).
//!
//! Supported features:
//! - Blank lines and `//` comments
//! - Prefix flags in any order: `!` (negation), `(?i)` (case-insensitive), `(?d)` (deletable)
//! - `#include <relative-path>` with cycle detection, depth limit, and traversal guard
//! - Leading `/` root anchor, `*`, `**`, `?`, `[a-z]`/`[!a-z]`/`[^a-z]` classes, `\` escape
//! - Matching descendants of ignored directories
//! - First-match-wins evaluation semantics

use std::collections::BTreeSet;
use std::path::Path;

use crate::ConfigError;

/// Maximum `#include` nesting depth to guard against abusive recursion.
pub const MAX_INCLUDE_DEPTH: usize = 16;

/// Result of evaluating a path against an [`IgnoreMatcher`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IgnoreMatch {
    /// Whether the path is ignored.
    pub ignored: bool,
    /// Whether the ignored path may be deleted when removing a parent directory (`(?d)`).
    pub deletable: bool,
}

#[derive(Debug, Clone)]
struct Pattern {
    negated: bool,
    deletable: bool,
    case_insensitive: bool,
    anchored: bool,
    tokens: Vec<GlobToken>,
    /// True when the pattern came with a trailing slash (directory-oriented).
    dir_only: bool,
}

#[derive(Debug, Clone)]
enum GlobToken {
    Literal(char),
    AnyChar,
    Star,
    DoubleStar,
    CharClass {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

/// Compiled `.stignore` rule list.
#[derive(Debug, Clone, Default)]
pub struct IgnoreMatcher {
    patterns: Vec<Pattern>,
}

impl IgnoreMatcher {
    /// Compiles `.stignore` text without `#include` support.
    ///
    /// # Errors
    /// Returns [`ConfigError::IgnorePattern`] if a pattern or `#include` is invalid.
    pub fn parse(content: &str) -> Result<Self, ConfigError> {
        Self::parse_with_loader(content, |name| {
            Err(ConfigError::IgnorePattern(format!(
                "#include '{name}' is not permitted without a loader"
            )))
        })
    }

    /// Compiles `.stignore` text using `loader` to resolve `#include` directives.
    ///
    /// # Errors
    /// Returns [`ConfigError::IgnorePattern`] on cycles, excessive depth,
    /// path traversal, or malformed patterns.
    pub fn parse_with_loader<F>(content: &str, mut loader: F) -> Result<Self, ConfigError>
    where
        F: FnMut(&str) -> Result<String, ConfigError>,
    {
        let mut patterns = Vec::new();
        let mut stack = BTreeSet::new();
        stack.insert(".stignore".to_owned());
        compile_lines(content, 0, &mut stack, &mut loader, &mut patterns)?;
        Ok(Self { patterns })
    }

    /// Loads and compiles a `.stignore` file from disk, resolving `#include`
    /// directives strictly inside its parent directory.
    ///
    /// # Errors
    /// Returns [`ConfigError`] on I/O or pattern errors.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
        let content = std::fs::read_to_string(path).map_err(ConfigError::Io)?;
        Self::parse_with_loader(&content, |rel| {
            validate_include_path(rel)?;
            let target = base_dir.join(rel);
            std::fs::read_to_string(target).map_err(ConfigError::Io)
        })
    }

    /// Returns the number of compiled rules (excluding comments and blank lines).
    #[must_use]
    pub fn rule_count(&self) -> usize {
        self.patterns.len()
    }

    /// Evaluates a folder-relative path using Syncthing's first-match-wins semantics.
    #[must_use]
    pub fn matches(&self, raw_path: &str) -> IgnoreMatch {
        let path = normalize_rel_path(raw_path);
        if path.is_empty() {
            return IgnoreMatch::default();
        }

        for pat in &self.patterns {
            if pattern_matches_path(pat, &path) {
                return IgnoreMatch {
                    ignored: !pat.negated,
                    deletable: !pat.negated && pat.deletable,
                };
            }
        }
        IgnoreMatch::default()
    }
}

fn validate_include_path(raw: &str) -> Result<(), ConfigError> {
    let invalid = raw.is_empty()
        || raw.starts_with('/')
        || raw.contains('\\')
        || raw.contains('\0')
        || raw.contains(':')
        || raw
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..");
    if invalid {
        return Err(ConfigError::IgnorePattern(format!(
            "invalid #include path '{raw}'"
        )));
    }
    Ok(())
}

fn compile_lines<F>(
    content: &str,
    depth: usize,
    stack: &mut BTreeSet<String>,
    loader: &mut F,
    out: &mut Vec<Pattern>,
) -> Result<(), ConfigError>
where
    F: FnMut(&str) -> Result<String, ConfigError>,
{
    for raw_line in content.lines() {
        let line = raw_line.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#include") {
            let target = rest.trim();
            validate_include_path(target)?;
            if depth >= MAX_INCLUDE_DEPTH {
                return Err(ConfigError::IgnorePattern(format!(
                    "#include depth exceeds maximum ({MAX_INCLUDE_DEPTH})"
                )));
            }
            if !stack.insert(target.to_owned()) {
                return Err(ConfigError::IgnorePattern(format!(
                    "#include cycle detected for '{target}'"
                )));
            }
            let included = loader(target)?;
            compile_lines(&included, depth + 1, stack, loader, out)?;
            stack.remove(target);
            continue;
        }

        out.push(compile_pattern(line)?);
    }
    Ok(())
}

fn compile_pattern(line: &str) -> Result<Pattern, ConfigError> {
    let mut rest = line;
    let mut negated = false;
    let mut deletable = false;
    let mut case_insensitive = false;

    loop {
        if let Some(after) = rest.strip_prefix('!') {
            negated = true;
            rest = after;
        } else if let Some(after) = rest.strip_prefix("(?i)") {
            case_insensitive = true;
            rest = after;
        } else if let Some(after) = rest.strip_prefix("(?d)") {
            deletable = true;
            rest = after;
        } else {
            break;
        }
    }

    if rest.is_empty() {
        return Err(ConfigError::IgnorePattern(format!(
            "empty pattern after flags in '{line}'"
        )));
    }

    let (anchored, body) = match rest.strip_prefix('/') {
        Some(after) => (true, after),
        None => (false, rest),
    };

    let (dir_only, body) = match body.strip_suffix('/') {
        Some(before) if !before.is_empty() => (true, before),
        _ => (false, body),
    };

    let tokens = tokenize_glob(body, case_insensitive)?;
    Ok(Pattern {
        negated,
        deletable,
        case_insensitive,
        anchored,
        tokens,
        dir_only,
    })
}

fn tokenize_glob(body: &str, case_insensitive: bool) -> Result<Vec<GlobToken>, ConfigError> {
    let mut tokens = Vec::new();
    let mut chars = body.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                let escaped = chars.next().ok_or_else(|| {
                    ConfigError::IgnorePattern(format!("dangling escape in '{body}'"))
                })?;
                let norm = if case_insensitive {
                    escaped.to_ascii_lowercase()
                } else {
                    escaped
                };
                tokens.push(GlobToken::Literal(norm));
            }
            '?' => tokens.push(GlobToken::AnyChar),
            '*' => {
                if chars.peek() == Some(&'*') {
                    let _ = chars.next();
                    tokens.push(GlobToken::DoubleStar);
                } else {
                    tokens.push(GlobToken::Star);
                }
            }
            '[' => {
                let mut negated = false;
                if matches!(chars.peek(), Some('!' | '^')) {
                    negated = true;
                    let _ = chars.next();
                }
                let mut ranges = Vec::new();
                let mut closed = false;
                while let Some(c) = chars.next() {
                    if c == ']' {
                        closed = true;
                        break;
                    }
                    let start = if c == '\\' {
                        chars.next().ok_or_else(|| {
                            ConfigError::IgnorePattern(format!("dangling escape in '{body}'"))
                        })?
                    } else {
                        c
                    };
                    let start = normalize_char(start, case_insensitive);
                    if chars.peek() == Some(&'-') {
                        let _ = chars.next();
                        let end_raw = chars.next().ok_or_else(|| {
                            ConfigError::IgnorePattern(format!(
                                "unclosed character class in '{body}'"
                            ))
                        })?;
                        if end_raw == ']' {
                            ranges.push((start, start));
                            ranges.push(('-', '-'));
                            closed = true;
                            break;
                        }
                        let end = normalize_char(end_raw, case_insensitive);
                        ranges.push((start, end));
                    } else {
                        ranges.push((start, start));
                    }
                }
                if !closed {
                    return Err(ConfigError::IgnorePattern(format!(
                        "unclosed character class in '{body}'"
                    )));
                }
                tokens.push(GlobToken::CharClass { negated, ranges });
            }
            other => {
                tokens.push(GlobToken::Literal(normalize_char(other, case_insensitive)));
            }
        }
    }
    Ok(tokens)
}

const fn normalize_char(ch: char, case_insensitive: bool) -> char {
    if case_insensitive {
        ch.to_ascii_lowercase()
    } else {
        ch
    }
}

fn normalize_rel_path(raw: &str) -> String {
    let trimmed = raw.trim_start_matches('/').trim_end_matches('/');
    trimmed.replace('\\', "/")
}

fn pattern_matches_path(pat: &Pattern, path: &str) -> bool {
    let candidate = if pat.case_insensitive {
        path.to_ascii_lowercase()
    } else {
        path.to_owned()
    };
    let chars: Vec<char> = candidate.chars().collect();

    // Direct match (or prefix match when a parent directory is ignored).
    if pat.anchored {
        return match_anchored(pat, &chars);
    }

    // Unanchored pattern without `/` matches any single path component
    // (or any directory ancestor component).
    let has_slash = pat
        .tokens
        .iter()
        .any(|t| matches!(t, GlobToken::Literal('/')));
    if !has_slash
        && !pat
            .tokens
            .iter()
            .any(|t| matches!(t, GlobToken::DoubleStar))
    {
        for segment in candidate.split('/') {
            let seg_chars: Vec<char> = segment.chars().collect();
            if glob_match(&pat.tokens, &seg_chars) {
                return true;
            }
        }
        return false;
    }

    // Unanchored pattern with `/` or `**`: match full path, any ancestor
    // directory prefix, or starting at any segment boundary.
    if match_anchored(pat, &chars) {
        return true;
    }
    for (idx, &ch) in chars.iter().enumerate() {
        if ch == '/'
            && let Some(tail) = chars.get(idx + 1..)
            && match_anchored(pat, tail)
        {
            return true;
        }
    }
    false
}

fn match_anchored(pat: &Pattern, chars: &[char]) -> bool {
    if !pat.dir_only && glob_match(&pat.tokens, chars) {
        return true;
    }
    // Descendant matching: if an ancestor directory matches `pat.tokens`, ignore children too.
    for (idx, &ch) in chars.iter().enumerate() {
        if ch == '/'
            && let Some(prefix) = chars.get(..idx)
            && glob_match(&pat.tokens, prefix)
        {
            return true;
        }
    }
    false
}

fn glob_match(tokens: &[GlobToken], chars: &[char]) -> bool {
    let mut ti = 0usize;
    let mut ci = 0usize;
    let mut star_ti: Option<usize> = None;
    let mut star_ci = 0usize;
    let mut star_crosses_slash = false;

    while ci < chars.len() {
        let Some(&ch) = chars.get(ci) else {
            break;
        };
        match tokens.get(ti) {
            Some(GlobToken::Literal(lit)) if *lit == ch => {
                ti += 1;
                ci += 1;
            }
            Some(GlobToken::AnyChar) if ch != '/' => {
                ti += 1;
                ci += 1;
            }
            Some(GlobToken::CharClass { negated, ranges }) if ch != '/' => {
                let matched = ranges.iter().any(|(lo, hi)| ch >= *lo && ch <= *hi);
                if matched != *negated {
                    ti += 1;
                    ci += 1;
                } else if let Some(saved_ti) = star_ti
                    && (star_crosses_slash || chars.get(star_ci).copied() != Some('/'))
                {
                    star_ci += 1;
                    ci = star_ci;
                    ti = saved_ti + 1;
                } else {
                    return false;
                }
            }
            Some(GlobToken::Star) => {
                star_ti = Some(ti);
                star_ci = ci;
                star_crosses_slash = false;
                ti += 1;
            }
            Some(GlobToken::DoubleStar) => {
                star_ti = Some(ti);
                star_ci = ci;
                star_crosses_slash = true;
                ti += 1;
            }
            _ => {
                if let Some(saved_ti) = star_ti
                    && (star_crosses_slash || chars.get(star_ci).copied() != Some('/'))
                {
                    star_ci += 1;
                    ci = star_ci;
                    ti = saved_ti + 1;
                } else {
                    return false;
                }
            }
        }
    }

    while matches!(
        tokens.get(ti),
        Some(GlobToken::Star | GlobToken::DoubleStar)
    ) {
        ti += 1;
    }
    ti == tokens.len()
}
