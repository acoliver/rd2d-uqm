//! Strict JSON parsing into the script document.

use super::RootDocument;
use crate::automation::error::AutomationError;
use serde_json::Value;
use std::path::Path;

/// Parse UTF-8 bytes as JSON into the closed root DTO.
///
/// Performs strict UTF-8 decoding and strict JSON deserialization with
/// `deny_unknown_fields` at every level. Does not run budget/ordering
/// validation — use [`validate_script`] for the complete contract.
///
/// @plan PLAN-20260723-RUNTIME-AUTOMATION.P01
/// @requirement REQ-SCRIPT-001, REQ-SCRIPT-002
pub fn parse_script(bytes: &[u8], path: impl AsRef<Path>) -> Result<RootDocument, AutomationError> {
    let path_str = path.as_ref().to_string_lossy().into_owned();
    let text = std::str::from_utf8(bytes).map_err(|e| AutomationError::NotUtf8 {
        path: path_str.clone(),
        reason: e.to_string(),
    })?;
    parse_text(text, &path_str)
}

fn parse_text(text: &str, path: &str) -> Result<RootDocument, AutomationError> {
    // First deserialize into a serde_json::Value to detect duplicate keys
    // (serde_json preserves last-wins by default in typed deserialization, but
    // reports duplicates only in Value mode via the `preserve_order` off path
    // is last-wins; we additionally enforce explicit duplicate detection
    // below). serde_json by default does NOT error on duplicate keys in typed
    // deserialization, so we detect duplicates structurally.
    let value: Value = serde_json::from_str(text).map_err(|e| AutomationError::InvalidJson {
        path: path.to_string(),
        reason: e.to_string(),
    })?;

    // Reject duplicate keys by re-checking the raw text against the value
    // structure. serde_json with default features uses BTreeMap (last-wins),
    // so we detect duplicates by counting key occurrences in object scopes.
    detect_duplicate_keys(text, path)?;

    // Now deserialize the validated value tree into the typed DTO. Because the
    // JSON was already parsed, this is infallible for shape but still enforces
    // deny_unknown_fields and type constraints.
    serde_json::from_value::<RootDocument>(value).map_err(|e| {
        // Classify the serde error into a precise AutomationError variant.
        classify_serde_error(&e.to_string(), path)
    })
}

/// Map a serde_json error string into the most precise [`AutomationError`]
/// variant, preserving the path.
fn classify_serde_error(msg: &str, path: &str) -> AutomationError {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("unknown field") {
        // Extract the field name if quoted.
        let field = extract_quoted(msg).unwrap_or_else(|| msg.to_string());
        AutomationError::UnknownField {
            path: path.to_string(),
            field,
        }
    } else if lower.contains("missing field") {
        let field = extract_quoted(msg).unwrap_or_default();
        let field_static = match field.as_str() {
            "version" => "version",
            "name" => "name",
            "budgets" => "budgets",
            "steps" => "steps",
            "max_input_ticks" => "max_input_ticks",
            "max_presentations" => "max_presentations",
            "max_wallclock_seconds" => "max_wallclock_seconds",
            "count" => "count",
            "key" => "key",
            "value" => "value",
            "hold" => "hold",
            "settle" => "settle",
            "label" => "label",
            "mask" => "mask",
            "equals" => "equals",
            "from" => "from",
            "to" => "to",
            "action" => "action",
            _ => "field",
        };
        AutomationError::MissingField {
            path: path.to_string(),
            field: field_static,
        }
    } else {
        AutomationError::InvalidJson {
            path: path.to_string(),
            reason: msg.to_string(),
        }
    }
}

/// Extract the first single- or double-quoted substring from `msg`.
fn extract_quoted(msg: &str) -> Option<String> {
    let mut chars = msg.char_indices();
    while let Some((_, c)) = chars.next() {
        if c == '\'' || c == '"' {
            let quote = c;
            let start = chars.clone().next().map(|(i, _)| i)?;
            let mut end = start;
            for (i, cc) in chars.by_ref() {
                if cc == quote {
                    return Some(msg[start..end].to_string());
                }
                end = i + cc.len_utf8();
            }
        }
    }
    None
}

/// Detect object-level duplicate keys in raw JSON text by tokenizing the
/// JSON structure. This is necessary because serde_json's default
/// deserializer uses last-wins semantics and does not reject duplicates.
///
/// The tokenizer walks the JSON token stream, distinguishing object keys
/// (strings appearing in key position) from string values, and flags any key
/// that repeats within the same object.
fn detect_duplicate_keys(text: &str, path: &str) -> Result<(), AutomationError> {
    let tokens = match json_tokenize(text) {
        Ok(t) => t,
        // If our tokenizer can't parse it, defer to serde_json's real error.
        Err(()) => return Ok(()),
    };

    // State machine over the token stream: track object scopes and their keys.
    let mut object_scopes: Vec<Vec<String>> = Vec::new();
    // Within an object, keys and values alternate. `expecting_key` is true
    // when the next token must be a key (or `}`).
    let mut expecting_key = false;

    for tok in &tokens {
        match tok {
            JsonToken::ObjectStart => {
                object_scopes.push(Vec::new());
                expecting_key = true;
            }
            JsonToken::ObjectEnd => {
                object_scopes.pop();
                expecting_key = false;
            }
            JsonToken::ArrayStart | JsonToken::ArrayEnd => {
                expecting_key = false;
            }
            JsonToken::Colon => {
                // The token after a key is its value; after the value we expect
                // either a comma (then another key) or `}`.
                expecting_key = false;
            }
            JsonToken::Comma => {
                // Inside an object, a comma is followed by the next key.
                if !object_scopes.is_empty() {
                    expecting_key = true;
                }
            }
            JsonToken::String(s) => {
                if expecting_key {
                    if let Some(scope) = object_scopes.last_mut() {
                        if scope.contains(s) {
                            return Err(AutomationError::UnknownField {
                                path: path.to_string(),
                                field: s.clone(),
                            });
                        }
                        scope.push(s.clone());
                    }
                    // After a key, expect ':' then value.
                    expecting_key = false;
                }
                // String values don't change expecting_key (it stays false
                // until a comma inside an object).
            }
            JsonToken::Other => {
                // Numbers, booleans, null — treated as values.
                if expecting_key {
                    // A non-string key is invalid JSON; defer to serde.
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

#[derive(Debug)]
enum JsonToken {
    ObjectStart,
    ObjectEnd,
    ArrayStart,
    ArrayEnd,
    Colon,
    Comma,
    String(String),
    Other,
}

/// A minimal JSON tokenizer that recognizes structural punctuation and string
/// literals (with escape handling). Non-string scalars are collapsed into
/// `Other`. Returns `Err(())` if the input is not structurally JSON-like.
fn json_tokenize(text: &str) -> Result<Vec<JsonToken>, ()> {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let token = match bytes[i] {
            b' ' | b'\t' | b'\n' | b'\r' => {
                i += 1;
                continue;
            }
            b'{' => JsonToken::ObjectStart,
            b'}' => JsonToken::ObjectEnd,
            b'[' => JsonToken::ArrayStart,
            b']' => JsonToken::ArrayEnd,
            b':' => JsonToken::Colon,
            b',' => JsonToken::Comma,
            b'"' => {
                let (string, next) = json_string(text, i + 1)?;
                tokens.push(JsonToken::String(string));
                i = next;
                continue;
            }
            _ => {
                i = scalar_end(bytes, i);
                tokens.push(JsonToken::Other);
                continue;
            }
        };
        tokens.push(token);
        i += 1;
    }
    Ok(tokens)
}

/// Read a string literal whose first character is at `i`. Returns its text and
/// the index after the closing quote.
fn json_string(text: &str, mut i: usize) -> Result<(String, usize), ()> {
    let bytes = text.as_bytes();
    let mut string = String::new();
    while let Some(&byte) = bytes.get(i) {
        match byte {
            b'"' => return Ok((string, i + 1)),
            b'\\' => i = json_escape(text, i + 1, &mut string)?,
            _ => {
                string.push(byte as char);
                i += 1;
            }
        }
    }
    Err(())
}

/// Append the escape whose letter is at `i` and return the index after it.
fn json_escape(text: &str, i: usize, string: &mut String) -> Result<usize, ()> {
    let bytes = text.as_bytes();
    let unescaped = match bytes.get(i).ok_or(())? {
        b'"' => '"',
        b'\\' => '\\',
        b'/' => '/',
        b'n' => '\n',
        b't' => '\t',
        b'r' => '\r',
        b'b' => '\u{0008}',
        b'f' => '\u{000C}',
        b'u' => {
            if i + 4 >= bytes.len() {
                return Err(());
            }
            let hex = &text[i + 1..i + 5];
            u32::from_str_radix(hex, 16).map_err(|_| ())?;
            string.push_str(hex);
            return Ok(i + 5);
        }
        _ => return Err(()),
    };
    string.push(unescaped);
    Ok(i + 1)
}

/// The index after the number, boolean or null that starts at `start`.
fn scalar_end(bytes: &[u8], start: usize) -> usize {
    bytes[start..]
        .iter()
        .position(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | b',' | b'}' | b']'))
        .map_or(bytes.len(), |length| start + length)
}
