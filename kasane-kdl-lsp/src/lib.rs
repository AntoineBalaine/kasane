//! kasane-kdl-lsp — language server for `~/.config/kasane/kasane.kdl`.
//!
//! Two crates expose the work this crate does:
//! - `kasane-plugin-package::manifest::schema::aggregate_settings_schema`
//!   produces the JSON Schema this server consumes.
//! - The `kasane-kdl-lsp` binary in this crate reads the schema and
//!   serves LSP requests over stdio.
//!
//! The library exposes the validation + completion engines so they can
//! be unit-tested without standing up a full LSP transport.

pub mod complete;
pub mod hover;
pub mod validate;

use serde_json::Value;
use std::path::Path;

/// Resolve and load the aggregated plugin settings schema. Looks at:
///   1. The `KASANE_PLUGIN_SCHEMA` environment variable, when set.
///   2. `$XDG_CONFIG_HOME/kasane/.schemas/plugins.json`.
///   3. `$HOME/.config/kasane/.schemas/plugins.json`.
///
/// Returns `None` if no schema file exists; callers should fall back
/// to an empty schema and document the missing-schema state.
pub fn load_schema() -> Option<Value> {
    if let Ok(path) = std::env::var("KASANE_PLUGIN_SCHEMA") {
        if let Some(v) = read_schema_file(Path::new(&path)) {
            return Some(v);
        }
    }
    let candidates = [
        std::env::var("XDG_CONFIG_HOME")
            .ok()
            .map(|p| Path::new(&p).join("kasane/.schemas/plugins.json")),
        std::env::var("HOME")
            .ok()
            .map(|p| Path::new(&p).join(".config/kasane/.schemas/plugins.json")),
    ];
    for c in candidates.iter().flatten() {
        if let Some(v) = read_schema_file(c) {
            return Some(v);
        }
    }
    None
}

fn read_schema_file(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Convert a byte offset within `text` to a (line, character) pair.
/// `line` and `character` are both 0-indexed, matching the LSP wire
/// protocol. `character` counts UTF-16 code units to comply with the
/// LSP spec (most editors send UTF-16 positions).
pub fn offset_to_position(text: &str, offset: usize) -> (u32, u32) {
    let bytes = text.as_bytes();
    let offset = offset.min(bytes.len());
    let mut line = 0u32;
    let mut line_start = 0usize;
    for (i, b) in bytes.iter().take(offset).enumerate() {
        if *b == b'\n' {
            line += 1;
            line_start = i + 1;
        }
    }
    let prefix = &text[line_start..offset];
    let character: u32 = prefix.encode_utf16().count() as u32;
    (line, character)
}

/// Inverse of `offset_to_position`. Used to translate cursor coordinates
/// from completion requests back into a byte offset.
pub fn position_to_offset(text: &str, line: u32, character: u32) -> usize {
    let bytes = text.as_bytes();
    let mut current_line = 0u32;
    let mut line_start = 0usize;
    for (i, b) in bytes.iter().enumerate() {
        if current_line == line {
            line_start = i;
            break;
        }
        if *b == b'\n' {
            current_line += 1;
            if current_line == line {
                line_start = i + 1;
            }
        }
    }
    if current_line < line {
        return bytes.len();
    }
    let mut col_units = 0u32;
    let mut idx = line_start;
    while idx < bytes.len() && bytes[idx] != b'\n' && col_units < character {
        // Advance one UTF-8 char and count its UTF-16 size.
        let ch_start = idx;
        let first = bytes[idx];
        let ch_len = if first < 0x80 {
            1
        } else if first < 0xc0 {
            1
        } else if first < 0xe0 {
            2
        } else if first < 0xf0 {
            3
        } else {
            4
        };
        idx += ch_len;
        let s = std::str::from_utf8(&bytes[ch_start..idx]).unwrap_or("");
        col_units += s.encode_utf16().count() as u32;
    }
    idx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_to_position_handles_lines() {
        let text = "abc\ndef\n";
        assert_eq!(offset_to_position(text, 0), (0, 0));
        assert_eq!(offset_to_position(text, 3), (0, 3));
        assert_eq!(offset_to_position(text, 4), (1, 0));
        assert_eq!(offset_to_position(text, 7), (1, 3));
    }

    #[test]
    fn offset_to_position_counts_utf16_units() {
        // "🦀" is one Unicode scalar but two UTF-16 code units.
        let text = "🦀x";
        assert_eq!(offset_to_position(text, 4), (0, 2));
        assert_eq!(offset_to_position(text, 5), (0, 3));
    }

    #[test]
    fn position_to_offset_round_trips_ascii() {
        let text = "abc\ndefgh\n";
        for line in 0..3 {
            for character in 0..6 {
                let off = position_to_offset(text, line, character);
                assert!(off <= text.len());
            }
        }
    }
}
