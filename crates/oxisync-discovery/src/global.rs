//! Sans-I/O Global Discovery v3 URL and JSON payload codec (zero extra dependencies).

use oxisync_identity::DeviceId;

use crate::DiscoveryError;

/// Default Syncthing global discovery endpoint.
pub const DEFAULT_GLOBAL_DISCOVERY_URL: &str = "https://discovery.syncthing.net/v2/";

/// Builds a validated HTTPS lookup URL for `device_id`.
///
/// # Errors
/// Returns [`DiscoveryError::InvalidUrl`] if `base_url` is not `http://` or `https://`.
pub fn build_lookup_url(base_url: &str, device_id: DeviceId) -> Result<String, DiscoveryError> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return Err(DiscoveryError::InvalidUrl(trimmed.to_owned()));
    }
    Ok(format!("{trimmed}/?device={device_id}"))
}

/// Encodes a Global Discovery announcement JSON body (`{"addresses":[...]}`).
#[must_use]
pub fn encode_announce_json(addresses: &[String]) -> String {
    let mut out = String::from("{\"addresses\":[");
    for (idx, addr) in addresses.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        push_json_string(&mut out, addr);
    }
    out.push_str("]}");
    out
}

/// Extracts the `"addresses"` string array from a Global Discovery JSON response.
///
/// # Errors
/// Returns [`DiscoveryError::InvalidJson`] if the JSON structure is malformed.
pub fn decode_lookup_json(json: &str) -> Result<Vec<String>, DiscoveryError> {
    let Some(idx) = json.find("\"addresses\"") else {
        return Err(DiscoveryError::InvalidJson("missing 'addresses' field"));
    };
    let rest = json
        .get(idx + "\"addresses\"".len()..)
        .ok_or(DiscoveryError::InvalidJson("truncated JSON"))?;
    let rest = rest.trim_start();
    let rest = rest
        .strip_prefix(':')
        .ok_or(DiscoveryError::InvalidJson("expected ':' after addresses"))?
        .trim_start();
    let mut rest = rest
        .strip_prefix('[')
        .ok_or(DiscoveryError::InvalidJson("expected '[' for addresses"))?;

    let mut out = Vec::new();
    loop {
        rest = rest.trim_start();
        if rest.starts_with(']') {
            break;
        }
        if !out.is_empty() {
            rest = rest
                .strip_prefix(',')
                .ok_or(DiscoveryError::InvalidJson(
                    "expected ',' in addresses array",
                ))?
                .trim_start();
        }
        let (addr, tail) = parse_json_string(rest)?;
        out.push(addr);
        rest = tail;
    }
    Ok(out)
}

fn push_json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn parse_json_string(input: &str) -> Result<(String, &str), DiscoveryError> {
    let rest = input
        .strip_prefix('"')
        .ok_or(DiscoveryError::InvalidJson("expected opening quote"))?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Ok((out, chars.as_str())),
            '\\' => {
                let esc = chars
                    .next()
                    .ok_or(DiscoveryError::InvalidJson("truncated escape"))?;
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    _ => return Err(DiscoveryError::InvalidJson("unsupported escape")),
                }
            }
            c => out.push(c),
        }
    }
    Err(DiscoveryError::InvalidJson("unterminated string"))
}
