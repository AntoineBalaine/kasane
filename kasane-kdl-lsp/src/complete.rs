//! Completion suggestions for a `kasane.kdl` document. The LSP layer
//! converts a (line, character) cursor position into a byte offset
//! and asks `complete_at_offset` what to suggest. We resolve which
//! KDL container the offset falls inside, then look up the matching
//! schema sub-tree and emit completion items.
//!
//! Three places we offer completion:
//!
//! 1. Inside the top-level `settings { … }` block — suggest plugin ids.
//! 2. Inside a known plugin's block — suggest setting keys.
//! 3. As a value position on a setting whose schema declares an enum —
//!    suggest each allowed value (string-typed only for now).

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    /// Optional documentation pulled from the schema's `description`.
    pub detail: Option<String>,
    pub kind: CompletionKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    PluginId,
    SettingKey,
    EnumValue,
}

/// Suggest completions at a byte offset in the document text.
pub fn complete_at_offset(text: &str, offset: usize, schema: &Value) -> Vec<Completion> {
    let ctx = locate_context(text, offset);
    let plugins_props = match schema
        .pointer("/properties/settings/properties")
        .and_then(Value::as_object)
    {
        Some(p) => p,
        None => return Vec::new(),
    };

    match ctx {
        Context::TopLevel | Context::OutsideSettings => Vec::new(),
        Context::SettingsBody => plugins_props
            .iter()
            .map(|(id, schema)| Completion {
                label: id.clone(),
                detail: schema
                    .get("description")
                    .and_then(Value::as_str)
                    .map(String::from),
                kind: CompletionKind::PluginId,
            })
            .collect(),
        Context::PluginBody(plugin_id) => {
            let Some(props) = plugins_props
                .get(&plugin_id)
                .and_then(|s| s.pointer("/properties"))
                .and_then(Value::as_object)
            else {
                return Vec::new();
            };
            props
                .iter()
                .map(|(key, key_schema)| {
                    let detail = key_schema
                        .get("description")
                        .and_then(Value::as_str)
                        .map(String::from)
                        .or_else(|| {
                            key_schema
                                .get("type")
                                .and_then(Value::as_str)
                                .map(|t| format!("type: {t}"))
                        });
                    Completion {
                        label: key.clone(),
                        detail,
                        kind: CompletionKind::SettingKey,
                    }
                })
                .collect()
        }
        Context::SettingValue { plugin_id, key } => {
            let key_schema = match plugins_props
                .get(&plugin_id)
                .and_then(|s| s.pointer("/properties"))
                .and_then(Value::as_object)
                .and_then(|m| m.get(&key))
            {
                Some(s) => s,
                None => return Vec::new(),
            };
            let Some(allowed) = key_schema.get("enum").and_then(Value::as_array) else {
                return Vec::new();
            };
            allowed
                .iter()
                .filter_map(Value::as_str)
                .map(|v| Completion {
                    label: format!("\"{v}\""),
                    detail: None,
                    kind: CompletionKind::EnumValue,
                })
                .collect()
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Context {
    TopLevel,
    OutsideSettings,
    SettingsBody,
    PluginBody(String),
    SettingValue { plugin_id: String, key: String },
}

/// Walk the text up to `offset` tracking brace depth + which container
/// we're inside. This is a deliberately simple scanner — KDL is brace-
/// delimited and we only need to know whether we're inside `settings { }`,
/// inside a plugin block, or in value position on a setting.
fn locate_context(text: &str, offset: usize) -> Context {
    let bytes = text.as_bytes();
    let offset = offset.min(bytes.len());

    let mut stack: Vec<String> = Vec::new();
    let mut current_line_first_word: Option<String> = None;
    let mut in_string = false;
    let mut at_line_start = true;
    let mut i = 0;
    let mut last_node_name_on_line: Option<String> = None;

    while i < offset {
        let b = bytes[i];
        match b {
            b'"' => {
                in_string = !in_string;
                at_line_start = false;
            }
            b'\\' if in_string => {
                i += 1;
            }
            b'\n' => {
                at_line_start = true;
                current_line_first_word = None;
                last_node_name_on_line = None;
            }
            b'{' if !in_string => {
                let opener = current_line_first_word.take().unwrap_or_default();
                stack.push(opener);
                at_line_start = true;
                last_node_name_on_line = None;
            }
            b'}' if !in_string => {
                stack.pop();
                at_line_start = true;
                last_node_name_on_line = None;
            }
            _ => {
                if !in_string && b != b' ' && b != b'\t' {
                    if at_line_start && current_line_first_word.is_none() {
                        // Start collecting the node name (until whitespace).
                        let mut end = i;
                        while end < offset && !bytes[end].is_ascii_whitespace() && bytes[end] != b'{'
                            && bytes[end] != b'"'
                        {
                            end += 1;
                        }
                        let name = std::str::from_utf8(&bytes[i..end]).unwrap_or("").to_string();
                        if !name.is_empty() {
                            current_line_first_word = Some(name.clone());
                            last_node_name_on_line = Some(name);
                        }
                        i = end;
                        at_line_start = false;
                        continue;
                    }
                    at_line_start = false;
                }
            }
        }
        i += 1;
    }

    // Determine context based on the brace stack.
    match stack.as_slice() {
        [] => Context::TopLevel,
        [first] if first == "settings" => Context::SettingsBody,
        [first, plugin] if first == "settings" => {
            // If we're on a line that already typed a setting name and the
            // cursor is past the name, suggest enum values for that setting.
            if let Some(name) = last_node_name_on_line {
                if !name.is_empty() && current_line_first_word.is_some() {
                    return Context::SettingValue {
                        plugin_id: plugin.clone(),
                        key: name,
                    };
                }
            }
            Context::PluginBody(plugin.clone())
        }
        _ => Context::OutsideSettings,
    }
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
                                    "enum": ["split-vertical", "tab", "float"],
                                    "default": "split-vertical",
                                    "description": "Surface placement"
                                },
                                "show_hidden": {
                                    "type": "bool",
                                    "default": false
                                }
                            }
                        },
                        "search_replace": {
                            "properties": {
                                "fixed_strings": { "type": "bool", "default": true }
                            }
                        }
                    }
                }
            }
        })
    }

    fn labels(c: Vec<Completion>) -> Vec<String> {
        let mut l: Vec<String> = c.into_iter().map(|c| c.label).collect();
        l.sort();
        l
    }

    #[test]
    fn outside_settings_offers_nothing() {
        let text = "plugin \"foo\"\n";
        let comps = complete_at_offset(text, 5, &schema());
        assert!(comps.is_empty());
    }

    #[test]
    fn inside_settings_suggests_plugin_ids() {
        let text = "settings {\n  \n}\n";
        // Cursor at the indented blank inside settings body.
        let offset = text.find("  ").unwrap() + 2;
        let comps = complete_at_offset(text, offset, &schema());
        assert_eq!(labels(comps), vec!["search_replace", "tree"]);
    }

    #[test]
    fn inside_plugin_block_suggests_setting_keys() {
        let text = "settings {\n  tree {\n    \n  }\n}\n";
        let offset = text.find("    ").unwrap() + 4;
        let comps = complete_at_offset(text, offset, &schema());
        assert_eq!(labels(comps), vec!["placement", "show_hidden"]);
    }

    #[test]
    fn enum_value_position_suggests_allowed_strings() {
        let text = "settings {\n  tree {\n    placement \n  }\n}\n";
        let offset = text.find("placement ").unwrap() + "placement ".len();
        let comps = complete_at_offset(text, offset, &schema());
        let lbls = labels(comps);
        assert!(lbls.contains(&"\"split-vertical\"".to_string()));
        assert!(lbls.contains(&"\"tab\"".to_string()));
        assert!(lbls.contains(&"\"float\"".to_string()));
    }

    #[test]
    fn unknown_plugin_block_offers_nothing() {
        let text = "settings {\n  bogus {\n    \n  }\n}\n";
        let offset = text.find("    ").unwrap() + 4;
        let comps = complete_at_offset(text, offset, &schema());
        assert!(comps.is_empty());
    }

    #[test]
    fn description_propagates_to_completion_detail() {
        let text = "settings {\n  tree {\n    \n  }\n}\n";
        let offset = text.find("    ").unwrap() + 4;
        let comps = complete_at_offset(text, offset, &schema());
        let placement = comps.iter().find(|c| c.label == "placement").unwrap();
        assert_eq!(placement.detail.as_deref(), Some("Surface placement"));
    }
}
