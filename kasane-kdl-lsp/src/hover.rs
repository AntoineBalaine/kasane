//! Hover support: given a cursor offset, find the setting key under
//! the cursor and return the schema's description plus type/default
//! info. The LSP layer wraps the result in `lsp_types::Hover`.

use serde_json::Value;

#[derive(Debug, PartialEq, Eq)]
pub struct HoverResult {
    pub markdown: String,
}

/// Compute hover content. Returns None when the cursor is not on a
/// recognized setting key inside a known plugin block.
pub fn hover_at_offset(text: &str, offset: usize, schema: &Value) -> Option<HoverResult> {
    let plugins_props = schema
        .pointer("/properties/settings/properties")
        .and_then(Value::as_object)?;

    let (word, _word_offset) = word_at_offset(text, offset)?;
    let (plugin_id, kind) = locate_block(text, offset)?;
    if kind != BlockKind::Plugin {
        return None;
    }

    let key_schema = plugins_props
        .get(&plugin_id)
        .and_then(|p| p.pointer("/properties"))
        .and_then(Value::as_object)
        .and_then(|m| m.get(&word))?;

    let mut md = String::new();
    md.push_str(&format!(
        "**{plugin_id}:{word}**  _({})_\n\n",
        key_schema
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("?")
    ));
    if let Some(desc) = key_schema.get("description").and_then(Value::as_str) {
        md.push_str(desc);
        md.push_str("\n\n");
    }
    if let Some(d) = key_schema.get("default") {
        md.push_str(&format!("Default: `{d}`\n\n"));
    }
    if let Some(allowed) = key_schema.get("enum").and_then(Value::as_array) {
        md.push_str("Allowed values:\n");
        for v in allowed.iter().filter_map(Value::as_str) {
            md.push_str(&format!("- `\"{v}\"`\n"));
        }
    }
    Some(HoverResult { markdown: md })
}

#[derive(Debug, PartialEq, Eq)]
enum BlockKind {
    Plugin,
    Other,
}

/// Walk backward from the offset to determine which named block we are
/// inside. Returns `(block-name, kind)` where `kind` is `Plugin` only
/// when the cursor is at depth 2 (`settings { <plugin> { ... } }`).
fn locate_block(text: &str, offset: usize) -> Option<(String, BlockKind)> {
    let bytes = text.as_bytes();
    let offset = offset.min(bytes.len());
    let mut stack: Vec<String> = Vec::new();
    let mut current_word: Option<String> = None;
    let mut at_line_start = true;
    let mut in_string = false;
    let mut i = 0;
    while i < offset {
        let b = bytes[i];
        match b {
            b'"' => {
                in_string = !in_string;
                at_line_start = false;
            }
            b'\\' if in_string => i += 1,
            b'\n' => {
                at_line_start = true;
                current_word = None;
            }
            b'{' if !in_string => {
                stack.push(current_word.take().unwrap_or_default());
                at_line_start = true;
            }
            b'}' if !in_string => {
                stack.pop();
                at_line_start = true;
            }
            _ => {
                if !in_string && b != b' ' && b != b'\t' && at_line_start && current_word.is_none() {
                    let mut end = i;
                    while end < offset
                        && !bytes[end].is_ascii_whitespace()
                        && bytes[end] != b'{'
                        && bytes[end] != b'"'
                    {
                        end += 1;
                    }
                    if end > i {
                        let name = std::str::from_utf8(&bytes[i..end]).unwrap_or("").to_string();
                        if !name.is_empty() {
                            current_word = Some(name);
                        }
                    }
                    i = end;
                    at_line_start = false;
                    continue;
                }
                if !in_string && !b.is_ascii_whitespace() {
                    at_line_start = false;
                }
            }
        }
        i += 1;
    }

    match stack.as_slice() {
        [first, plugin] if first == "settings" => Some((plugin.clone(), BlockKind::Plugin)),
        [first] if first == "settings" => Some(("".into(), BlockKind::Other)),
        _ => None,
    }
}

/// Extract the identifier-shaped word containing the cursor. KDL bare
/// node names are `[A-Za-z_][A-Za-z0-9_-]*` and we treat that as the
/// "word" boundary for hover. Returns the word plus its starting byte
/// offset.
fn word_at_offset(text: &str, offset: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    if offset > bytes.len() {
        return None;
    }
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    let mut start = offset;
    while start > 0 && is_word(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = offset;
    while end < bytes.len() && is_word(bytes[end]) {
        end += 1;
    }
    if start == end {
        return None;
    }
    let word = std::str::from_utf8(&bytes[start..end]).ok()?.to_string();
    if !word.chars().next().map(|c| c.is_ascii_alphabetic() || c == '_').unwrap_or(false) {
        return None;
    }
    Some((word, start))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({
            "properties": {
                "settings": {
                    "properties": {
                        "tree": {
                            "properties": {
                                "placement": {
                                    "type": "string",
                                    "default": "split-vertical",
                                    "description": "Initial pane placement.",
                                    "enum": ["split-vertical", "tab"]
                                },
                                "show_hidden": { "type": "bool", "default": false }
                            }
                        }
                    }
                }
            }
        })
    }

    #[test]
    fn hovers_known_setting_key() {
        let text = "settings {\n  tree {\n    placement \"tab\"\n  }\n}\n";
        let offset = text.find("placement").unwrap() + 3;
        let h = hover_at_offset(text, offset, &schema()).expect("must hover");
        assert!(h.markdown.contains("tree:placement"));
        assert!(h.markdown.contains("Initial pane placement"));
        assert!(h.markdown.contains("Default: `\"split-vertical\"`"));
        assert!(h.markdown.contains("- `\"tab\"`"));
    }

    #[test]
    fn no_hover_outside_plugin_block() {
        let text = "plugin \"x\"\n";
        let offset = 4;
        assert!(hover_at_offset(text, offset, &schema()).is_none());
    }

    #[test]
    fn no_hover_for_unknown_key() {
        let text = "settings {\n  tree {\n    bogus \"x\"\n  }\n}\n";
        let offset = text.find("bogus").unwrap() + 2;
        assert!(hover_at_offset(text, offset, &schema()).is_none());
    }

    #[test]
    fn no_hover_for_unknown_plugin() {
        let text = "settings {\n  nope {\n    placement \"tab\"\n  }\n}\n";
        let offset = text.find("placement").unwrap() + 3;
        assert!(hover_at_offset(text, offset, &schema()).is_none());
    }

    #[test]
    fn word_at_offset_handles_kdl_identifiers() {
        let text = "show_hidden \"yes\"";
        assert_eq!(word_at_offset(text, 5).unwrap().0, "show_hidden");
        assert_eq!(word_at_offset(text, 0).unwrap().0, "show_hidden");
    }
}
