//! Aggregate plugin settings schemas into a single JSON Schema document.
//!
//! Each plugin manifest declares typed settings via the `settings { … }`
//! block. The host collects every installed plugin's manifest and asks
//! this module to emit a JSON Schema describing the legal shape of the
//! `settings` table inside `~/.config/kasane/kasane.kdl`. Editor LSPs
//! (KDL or JSON-Schema-aware) consume that schema for autocomplete and
//! diagnostics.
//!
//! The shape we describe:
//!
//! ```jsonc
//! {
//!   "$schema": "https://json-schema.org/draft/2020-12/schema",
//!   "title": "kasane.kdl plugin settings",
//!   "type": "object",
//!   "properties": {
//!     "settings": {
//!       "type": "object",
//!       "properties": {
//!         "<plugin-id>": {
//!           "type": "object",
//!           "properties": {
//!             "<setting-key>": { "type": "string", "enum": [...], "default": ... }
//!           }
//!         }
//!       }
//!     }
//!   }
//! }
//! ```

use crate::manifest::{PluginManifest, SettingDefault, SettingSchema};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

const SCHEMA_URI: &str = "https://json-schema.org/draft/2020-12/schema";

/// Build a JSON Schema document covering every plugin's settings.
pub fn aggregate_settings_schema(manifests: &[PluginManifest]) -> Value {
    let mut plugin_props = Map::new();
    for m in manifests {
        if m.settings.is_empty() {
            continue;
        }
        plugin_props.insert(m.plugin.id.clone(), plugin_settings_schema(m));
    }

    json!({
        "$schema": SCHEMA_URI,
        "title": "kasane.kdl plugin settings",
        "type": "object",
        "properties": {
            "settings": {
                "type": "object",
                "additionalProperties": false,
                "properties": Value::Object(plugin_props),
            }
        }
    })
}

/// Build the aggregate schema from raw `(plugin_id, settings)` tuples
/// rather than full `PluginManifest`s. Useful for the
/// `kasane plugin schema` CLI which reads installed-package headers
/// rather than re-parsing source manifests.
pub fn aggregate_from_settings(
    plugins: &[(String, BTreeMap<String, SettingSchema>)],
) -> Value {
    let mut plugin_props = Map::new();
    for (id, settings) in plugins {
        if settings.is_empty() {
            continue;
        }
        let mut props = Map::new();
        for (key, s) in settings {
            props.insert(key.clone(), setting_schema(s));
        }
        plugin_props.insert(
            id.clone(),
            json!({
                "type": "object",
                "additionalProperties": false,
                "description": format!("Settings for plugin `{}`.", id),
                "properties": Value::Object(props),
            }),
        );
    }
    json!({
        "$schema": SCHEMA_URI,
        "title": "kasane.kdl plugin settings",
        "type": "object",
        "properties": {
            "settings": {
                "type": "object",
                "additionalProperties": false,
                "properties": Value::Object(plugin_props),
            }
        }
    })
}

/// Schema for a single plugin's settings block.
fn plugin_settings_schema(m: &PluginManifest) -> Value {
    let mut keys: Vec<&String> = m.settings.keys().collect();
    keys.sort();
    let mut props = Map::new();
    for key in keys {
        let s = &m.settings[key];
        props.insert(key.clone(), setting_schema(s));
    }
    json!({
        "type": "object",
        "additionalProperties": false,
        "description": format!("Settings for plugin `{}`.", m.plugin.id),
        "properties": Value::Object(props),
    })
}

fn setting_schema(s: &SettingSchema) -> Value {
    let mut obj = Map::new();
    obj.insert("type".into(), Value::String(s.setting_type.clone()));
    obj.insert("default".into(), default_to_json(&s.default));
    if let Some(d) = &s.description {
        obj.insert("description".into(), Value::String(d.clone()));
    }
    if !s.enum_values.is_empty() {
        let values: Vec<Value> = s
            .enum_values
            .iter()
            .map(|v| Value::String(v.clone()))
            .collect();
        obj.insert("enum".into(), Value::Array(values));
    }
    Value::Object(obj)
}

fn default_to_json(d: &SettingDefault) -> Value {
    match d {
        SettingDefault::Bool(b) => Value::Bool(*b),
        SettingDefault::Integer(n) => json!(*n),
        SettingDefault::Float(f) => json!(*f),
        SettingDefault::Str(s) => Value::String(s.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::PluginManifest;

    fn parse(kdl: &str) -> PluginManifest {
        PluginManifest::parse(kdl).expect("parse")
    }

    #[test]
    fn empty_input_produces_empty_settings() {
        let schema = aggregate_settings_schema(&[]);
        let s = schema
            .pointer("/properties/settings/properties")
            .unwrap()
            .as_object()
            .unwrap();
        assert!(s.is_empty());
    }

    #[test]
    fn plugin_with_no_settings_is_omitted() {
        let m = parse(r#"plugin "naked" abi_version="3.0.0""#);
        let schema = aggregate_settings_schema(&[m]);
        let s = schema
            .pointer("/properties/settings/properties")
            .unwrap()
            .as_object()
            .unwrap();
        assert!(!s.contains_key("naked"));
    }

    #[test]
    fn full_plugin_schema_round_trips() {
        let m = parse(
            r#"
plugin "tree" abi_version="3.0.0"

settings {
    placement type="string" default="split-vertical" description="Surface placement" {
        enum "split-vertical" "split-horizontal" "tab" "float"
    }
    show_hidden type="bool" default=#false
    indent type="integer" default=2
    ratio type="float" default=0.5
}
"#,
        );
        let schema = aggregate_settings_schema(&[m]);

        let placement = schema
            .pointer("/properties/settings/properties/tree/properties/placement")
            .unwrap();
        assert_eq!(placement["type"], "string");
        assert_eq!(placement["default"], "split-vertical");
        assert_eq!(
            placement["enum"],
            json!(["split-vertical", "split-horizontal", "tab", "float"])
        );
        assert_eq!(placement["description"], "Surface placement");

        let show_hidden = schema
            .pointer("/properties/settings/properties/tree/properties/show_hidden")
            .unwrap();
        assert_eq!(show_hidden["type"], "bool");
        assert_eq!(show_hidden["default"], false);

        let indent = schema
            .pointer("/properties/settings/properties/tree/properties/indent")
            .unwrap();
        assert_eq!(indent["type"], "integer");
        assert_eq!(indent["default"], 2);

        let ratio = schema
            .pointer("/properties/settings/properties/tree/properties/ratio")
            .unwrap();
        assert_eq!(ratio["type"], "float");
        // floats compare via approximate equality through serde_json::Number
        assert!((ratio["default"].as_f64().unwrap() - 0.5).abs() < 1e-9);

        // Top-level shape sanity.
        assert_eq!(schema["$schema"], SCHEMA_URI);
        assert_eq!(schema["type"], "object");
    }

    #[test]
    fn multiple_plugins_each_get_their_own_block() {
        let a = parse(
            r#"plugin "a" abi_version="3.0.0"
settings { x type="integer" default=1 }"#,
        );
        let b = parse(
            r#"plugin "b" abi_version="3.0.0"
settings { y type="bool" default=#true }"#,
        );
        let schema = aggregate_settings_schema(&[a, b]);
        assert!(
            schema
                .pointer("/properties/settings/properties/a/properties/x")
                .is_some()
        );
        assert!(
            schema
                .pointer("/properties/settings/properties/b/properties/y")
                .is_some()
        );
    }
}
