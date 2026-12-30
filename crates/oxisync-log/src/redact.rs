//! Secret redaction wrapper and pattern/registered-secret scrubber.

use std::fmt;

/// Placeholder constant for redacted sensitive values.
pub const REDACTED_PLACEHOLDER: &str = "[REDACTED]";

const SENSITIVE_KEYS: &[&str] = &[
    "password",
    "passwd",
    "secret",
    "token",
    "pin",
    "key",
    "authorization",
    "passphrase",
];

/// Wrapper type that guarantees sensitive values are never printed via `Debug`
/// or `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct Redacted<T>(T);

impl<T> Redacted<T> {
    /// Wraps a sensitive value.
    #[must_use]
    pub const fn new(value: T) -> Self {
        Self(value)
    }

    /// Explicitly exposes the inner value when required by business logic.
    #[must_use]
    pub const fn expose(&self) -> &T {
        &self.0
    }
}

impl<T> fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_PLACEHOLDER)
    }
}

impl<T> fmt::Display for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED_PLACEHOLDER)
    }
}

/// Redacts registered secrets and common secret key-value patterns from text.
#[derive(Default, Clone)]
pub struct Redactor {
    secrets: Vec<String>,
}

impl fmt::Debug for Redactor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Redactor")
            .field("secret_count", &self.secrets.len())
            .field("secrets", &REDACTED_PLACEHOLDER)
            .finish()
    }
}

impl Redactor {
    /// Creates a new redactor with built-in key-value pattern redaction.
    #[must_use]
    pub fn new() -> Self {
        Self {
            secrets: Vec::new(),
        }
    }

    /// Registers an exact secret string that must never appear in logs.
    pub fn register_secret(&mut self, secret: impl Into<String>) {
        let value = secret.into();
        if value.is_empty() || self.secrets.iter().any(|existing| existing == &value) {
            return;
        }
        self.secrets.push(value);
        // Replace longer secrets first to avoid partial-match artifacts.
        self.secrets.sort_by_key(|a| std::cmp::Reverse(a.len()));
    }

    /// Redacts all registered secrets and recognized secret patterns in `input`.
    #[must_use]
    pub fn redact(&self, input: &str) -> String {
        let mut out = input.to_owned();
        for secret in &self.secrets {
            if !secret.is_empty() && out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), REDACTED_PLACEHOLDER);
            }
        }
        redact_key_value_patterns(&out)
    }
}

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'
}

fn is_value_delimiter(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, ',' | ';' | ')' | ']' | '}' | '"' | '\'')
}

fn redact_key_value_patterns(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(sep_idx) = rest.find(['=', ':']) {
        let Some((before, after_including_sep)) = rest.split_at_checked(sep_idx) else {
            break;
        };
        let mut after_chars = after_including_sep.chars();
        let Some(sep_char) = after_chars.next() else {
            break;
        };
        let after_sep = after_chars.as_str();

        // Extract the trailing identifier token before `=` or `:`.
        let key_token = before
            .rsplit(|ch: char| !is_ident_char(ch))
            .next()
            .unwrap_or("");
        let lower_key = key_token.to_ascii_lowercase();
        let is_sensitive = SENSITIVE_KEYS.iter().any(|k| {
            lower_key == *k
                || lower_key.ends_with(&format!("_{k}"))
                || lower_key.ends_with(&format!("-{k}"))
        });

        out.push_str(before);
        out.push(sep_char);

        if is_sensitive {
            let trimmed_ws_len = after_sep
                .chars()
                .take_while(|ch| *ch == ' ' || *ch == '\t')
                .map(char::len_utf8)
                .sum::<usize>();
            let Some((ws, val_start)) = after_sep.split_at_checked(trimmed_ws_len) else {
                rest = "";
                break;
            };
            out.push_str(ws);

            if val_start.starts_with(REDACTED_PLACEHOLDER) {
                rest = val_start;
                continue;
            }

            let val_len = val_start
                .chars()
                .take_while(|ch| !is_value_delimiter(*ch))
                .map(char::len_utf8)
                .sum::<usize>();

            if val_len > 0 {
                out.push_str(REDACTED_PLACEHOLDER);
                rest = val_start.get(val_len..).unwrap_or("");
            } else {
                rest = val_start;
            }
        } else {
            rest = after_sep;
        }
    }

    out.push_str(rest);
    out
}
