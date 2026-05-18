//! Validate a parsed kasane.kdl document against the aggregated plugin
//! settings JSON Schema. Returns a list of diagnostic spans the LSP
//! converts to `lsp_types::Diagnostic`.
//!
//! The schema we consume is exactly what
//! `kasane_plugin_package::manifest::schema::aggregate_settings_schema`
//! emits — a fixed shape rooted at `properties.settings.properties.<plugin>`.
//! Validation rules (in this order):
//!
//! 1. The top-level KDL document may contain a `settings` node. Within
//!    `settings`, each child node must be a registered plugin id; unknown
//!    plugin ids produce a "no such plugin" diagnostic.
//! 2. Within a plugin block, each child node must be a known setting
//!    key for that plugin; unknown keys produce a diagnostic.
//! 3. The setting's value (first positional KDL entry) must match the
//!    declared type (bool/integer/float/string).
//! 4. If the schema declares an enum constraint, the value must be one
//!    of the allowed strings.
//!
//! This is a deliberately small validator. Phase 3.5 can extend it for
//! keybindings, theme tokens, and the `plugins` enable/disable list.

use kdl::{KdlDocument, KdlNode};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: usize,
    pub col: usize,
    pub len: usize,
    pub message: String,
    pub severity: Severity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Warning,
    Error,
}

/// Top-level entry. Returns `Err` when the document does not parse.
pub fn validate(doc_text: &str, schema: &Value) -> Result<Vec<Diagnostic>, String> {
    let doc = KdlDocument::parse(doc_text).map_err(|e| format!("{e}"))?;
    let mut diags = Vec::new();

    let plugins_props = schema
        .pointer("/properties/settings/properties")
        .and_then(Value::as_object);

    for node in doc.nodes() {
        if node.name().value() == "settings" {
            if let Some(children) = node.children() {
                validate_settings_block(children, plugins_props, &mut diags);
            }
        }
    }

    Ok(diags)
}

fn validate_settings_block(
    block: &KdlDocument,
    plugins_props: Option<&serde_json::Map<String, Value>>,
    diags: &mut Vec<Diagnostic>,
) {
    for plugin_node in block.nodes() {
        let plugin_id = plugin_node.name().value();
        let plugin_schema = match plugins_props.and_then(|p| p.get(plugin_id)) {
            Some(s) => s,
            None => {
                diags.push(diag_for_node(
                    plugin_node,
                    format!("unknown plugin id `{plugin_id}` (not installed or has no settings)"),
                    Severity::Warning,
                ));
                continue;
            }
        };
        let key_props = plugin_schema
            .pointer("/properties")
            .and_then(Value::as_object);
        if let Some(children) = plugin_node.children() {
            for setting_node in children.nodes() {
                validate_setting_node(setting_node, plugin_id, key_props, diags);
            }
        }
    }
}

fn validate_setting_node(
    node: &KdlNode,
    plugin_id: &str,
    key_props: Option<&serde_json::Map<String, Value>>,
    diags: &mut Vec<Diagnostic>,
) {
    let key = node.name().value();
    let key_schema = match key_props.and_then(|p| p.get(key)) {
        Some(s) => s,
        None => {
            diags.push(diag_for_node(
                node,
                format!("plugin `{plugin_id}`: unknown setting `{key}`"),
                Severity::Warning,
            ));
            return;
        }
    };

    let expected_type = key_schema.get("type").and_then(Value::as_str);
    let entry = match node.entries().first() {
        Some(e) => e,
        None => {
            diags.push(diag_for_node(
                node,
                format!("`{plugin_id}.{key}` requires a value"),
                Severity::Error,
            ));
            return;
        }
    };
    let value = entry.value();

    // Type check.
    let type_ok = match expected_type {
        Some("bool") => value.is_bool(),
        Some("integer") => value.is_integer(),
        Some("float") => value.is_float() || value.is_integer(), // permit `0` for `0.0`
        Some("string") => value.is_string(),
        _ => true,
    };
    if !type_ok {
        diags.push(diag_for_node(
            node,
            format!(
                "`{plugin_id}.{key}` expects a {} value",
                expected_type.unwrap_or("?")
            ),
            Severity::Error,
        ));
        return;
    }

    // Enum check (string-only for now).
    if expected_type == Some("string") {
        if let Some(allowed) = key_schema.get("enum").and_then(Value::as_array) {
            if let Some(s) = value.as_string() {
                let in_set = allowed
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|a| a == s);
                if !in_set {
                    let allowed_list: Vec<String> = allowed
                        .iter()
                        .filter_map(|v| v.as_str().map(|s| format!("\"{s}\"")))
                        .collect();
                    diags.push(diag_for_node(
                        node,
                        format!(
                            "`{plugin_id}.{key}` must be one of: {}",
                            allowed_list.join(", ")
                        ),
                        Severity::Error,
                    ));
                }
            }
        }
    }
}

fn diag_for_node(node: &KdlNode, message: String, severity: Severity) -> Diagnostic {
    let span = node.span();
    Diagnostic {
        line: 0,           // refined to a line/col by the LSP layer using offset → position
        col: span.offset(),
        len: span.len(),
        message,
        severity,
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
                                    "default": "split-vertical"
                                },
                                "show_hidden": { "type": "bool", "default": false },
                                "indent": { "type": "integer", "default": 2 }
                            }
                        }
                    }
                }
            }
        })
    }

    #[test]
    fn empty_document_no_diagnostics() {
        let diags = validate("", &schema()).unwrap();
        assert!(diags.is_empty());
    }

    #[test]
    fn unknown_plugin_warns() {
        let kdl = r#"
settings {
    nope { foo "bar" }
}
"#;
        let diags = validate(kdl, &schema()).unwrap();
        assert_eq!(diags.len(), 1);
        assert!(diags[0].message.contains("unknown plugin id `nope`"));
    }

    #[test]
    fn known_plugin_no_diags() {
        let kdl = r#"
settings {
    tree {
        placement "tab"
        show_hidden #true
        indent 4
    }
}
"#;
        let diags = validate(kdl, &schema()).unwrap();
        assert!(diags.is_empty(), "got: {diags:?}");
    }

    #[test]
    fn unknown_setting_warns() {
        let kdl = r#"
settings {
    tree {
        bogus "x"
    }
}
"#;
        let diags = validate(kdl, &schema()).unwrap();
        assert_eq!(diags.len(), 1);
        assert!(diags[0].message.contains("unknown setting `bogus`"));
    }

    #[test]
    fn type_mismatch_errors() {
        let kdl = r#"
settings {
    tree {
        show_hidden "yes"
    }
}
"#;
        let diags = validate(kdl, &schema()).unwrap();
        assert_eq!(diags.len(), 1);
        assert!(diags[0].message.contains("expects a bool"));
        assert_eq!(diags[0].severity, Severity::Error);
    }

    #[test]
    fn enum_violation_errors() {
        let kdl = r#"
settings {
    tree {
        placement "diagonal"
    }
}
"#;
        let diags = validate(kdl, &schema()).unwrap();
        assert_eq!(diags.len(), 1);
        assert!(diags[0].message.contains("must be one of"));
        assert!(diags[0].message.contains("split-vertical"));
    }

    #[test]
    fn integer_for_float_is_accepted() {
        let mut s = schema();
        s["properties"]["settings"]["properties"]["tree"]["properties"]["ratio"] = json!({
            "type": "float", "default": 0.5
        });
        let kdl = r#"
settings {
    tree {
        ratio 1
    }
}
"#;
        let diags = validate(kdl, &s).unwrap();
        assert!(diags.is_empty());
    }

    #[test]
    fn missing_value_errors() {
        let kdl = r#"
settings {
    tree {
        placement
    }
}
"#;
        let diags = validate(kdl, &schema()).unwrap();
        assert_eq!(diags.len(), 1);
        assert!(diags[0].message.contains("requires a value"));
    }
}
