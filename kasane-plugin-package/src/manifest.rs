//! Plugin manifest — static KDL declaration for plugin metadata.
//!
//! This schema is the source-of-truth input for package building. It remains
//! separate from the runtime package header, which is generated from this
//! manifest in canonical form.
//!
//! As of manifest version 3, the on-disk format is **KDL** (kasane-plugin.kdl).
//! TOML is no longer accepted. Plugin authors declaring typed settings can
//! also include an `enum { ... }` constraint child node so that downstream
//! tooling (LSP completion, validators) can offer per-key value pickers.

use std::collections::HashMap;

use compact_str::CompactString;
use kasane_core::plugin::{
    CapabilityDescriptor, PluginAuthorities, PluginCapabilities, SettingValue, TopicId,
    TransformTarget,
};
use kasane_core::state::DirtyFlags;
use serde::{Deserialize, Serialize};

mod kdl_parse;
pub mod schema;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PluginManifest {
    #[serde(default)]
    pub manifest_version: Option<u32>,
    pub plugin: PluginSection,
    #[serde(default)]
    pub capabilities: CapabilitiesSection,
    #[serde(default)]
    pub authorities: AuthoritiesSection,
    #[serde(default)]
    pub handlers: HandlersSection,
    #[serde(default)]
    pub view: ViewSection,
    #[serde(default)]
    pub settings: HashMap<String, SettingSchema>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PluginSection {
    pub id: String,
    pub abi_version: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct CapabilitiesSection {
    #[serde(default)]
    pub wasi: Vec<String>,
    /// Additional environment variables to expose beyond the safe default set.
    ///
    /// Only effective when `wasi` includes `"environment"`. Each entry is a
    /// variable name (e.g. `"RUST_LOG"`). The host resolves values from the
    /// process environment at load time.
    #[serde(default)]
    pub env_vars: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct AuthoritiesSection {
    #[serde(default)]
    pub host: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct HandlersSection {
    #[serde(default)]
    pub flags: Vec<String>,
    #[serde(default)]
    pub transform_targets: Vec<String>,
    #[serde(default)]
    pub publish_topics: Vec<String>,
    #[serde(default)]
    pub subscribe_topics: Vec<String>,
    /// ADR-042 Phase B Step 3: when `true`, the host wraps every
    /// plugin-originated `Command::EvalCommand` with a Kakoune
    /// `try…catch` pattern that fires `info_show` on failure with a
    /// reserved title (`__kasane_plugin_error__`). The host's
    /// `state/apply.rs` recognises the marker and dispatches a
    /// `PluginErrorEvent` to the plugin's `on-command-error-effects`
    /// export. Default `false` (zero overhead for plugins that don't
    /// need command-error observability).
    #[serde(default)]
    pub command_error_observability: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct ViewSection {
    #[serde(default)]
    pub deps: Vec<String>,
}

/// Default value for a typed plugin setting. Mirrors the four
/// `SettingValue` runtime variants but lives in the manifest layer
/// without a dependency on the `toml` crate.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(untagged)]
pub enum SettingDefault {
    Bool(bool),
    Integer(i64),
    Float(f64),
    Str(String),
}

impl SettingDefault {
    pub fn type_name(&self) -> &'static str {
        match self {
            SettingDefault::Bool(_) => "bool",
            SettingDefault::Integer(_) => "integer",
            SettingDefault::Float(_) => "float",
            SettingDefault::Str(_) => "string",
        }
    }

    pub fn to_setting_value(&self) -> SettingValue {
        match self {
            SettingDefault::Bool(b) => SettingValue::Bool(*b),
            SettingDefault::Integer(n) => SettingValue::Integer(*n),
            SettingDefault::Float(f) => SettingValue::Float(*f),
            SettingDefault::Str(s) => SettingValue::Str(CompactString::new(s)),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct SettingSchema {
    #[serde(rename = "type")]
    pub setting_type: String,
    pub default: SettingDefault,
    #[serde(default)]
    pub description: Option<String>,
    /// Optional whitelist of legal values. Each variant is the
    /// stringified form of the value (so for integer or bool settings
    /// the parser converts as needed). LSP completion + diagnostics
    /// can use this directly.
    #[serde(default)]
    pub enum_values: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("KDL parse error: {0}")]
    KdlParse(String),

    #[error("ABI version mismatch: manifest declares {manifest}, host is {host}")]
    AbiMismatch { manifest: String, host: String },

    #[error("unknown capability name: {0}")]
    UnknownCapability(String),

    #[error("unknown authority name: {0}")]
    UnknownAuthority(String),

    #[error("unknown handler flag: {0}")]
    UnknownHandlerFlag(String),

    #[error("unknown view dep: {0}")]
    UnknownViewDep(String),

    #[error("duplicate entry in [{section}]: {name}")]
    DuplicateEntry { section: &'static str, name: String },

    #[error("unsupported manifest_version: {found} (max supported: {max_supported})")]
    UnsupportedManifestVersion { found: u32, max_supported: u32 },

    #[error(
        "invalid setting type for key `{key}`: `{found}` (expected bool, integer, float, or string)"
    )]
    InvalidSettingType { key: String, found: String },

    #[error("invalid default value for setting `{key}`: expected {expected_type}")]
    InvalidSettingDefault { key: String, expected_type: String },

    #[error("multiple validation errors:\n{}", .0.iter().map(|e| format!("  - {e}")).collect::<Vec<_>>().join("\n"))]
    Multiple(Vec<ManifestError>),
}

pub const CURRENT_MANIFEST_VERSION: u32 = 3;
pub const HOST_ABI_VERSION: &str = "6.4.0";

impl PluginManifest {
    /// Parse a `kasane-plugin.kdl` manifest.
    pub fn parse(kdl_str: &str) -> Result<Self, ManifestError> {
        kdl_parse::parse_manifest(kdl_str)
    }

    pub fn validate(&self) -> Result<(), ManifestError> {
        if !abi_compatible(&self.plugin.abi_version, HOST_ABI_VERSION) {
            return Err(ManifestError::AbiMismatch {
                manifest: self.plugin.abi_version.clone(),
                host: HOST_ABI_VERSION.to_string(),
            });
        }

        let mut errors = Vec::new();

        if let Some(v) = self.manifest_version
            && v > CURRENT_MANIFEST_VERSION
        {
            errors.push(ManifestError::UnsupportedManifestVersion {
                found: v,
                max_supported: CURRENT_MANIFEST_VERSION,
            });
        }

        {
            let mut seen = std::collections::HashSet::new();
            for name in &self.capabilities.wasi {
                if !seen.insert(name.as_str()) {
                    errors.push(ManifestError::DuplicateEntry {
                        section: "capabilities.wasi",
                        name: name.clone(),
                    });
                } else if capability_from_name(name).is_none() {
                    errors.push(ManifestError::UnknownCapability(name.clone()));
                }
            }
        }

        {
            let mut seen = std::collections::HashSet::new();
            for name in &self.authorities.host {
                if !seen.insert(name.as_str()) {
                    errors.push(ManifestError::DuplicateEntry {
                        section: "authorities.host",
                        name: name.clone(),
                    });
                } else if authority_from_name(name).is_none() {
                    errors.push(ManifestError::UnknownAuthority(name.clone()));
                }
            }
        }

        {
            let mut seen = std::collections::HashSet::new();
            for name in &self.handlers.flags {
                if !seen.insert(name.as_str()) {
                    errors.push(ManifestError::DuplicateEntry {
                        section: "handlers.flags",
                        name: name.clone(),
                    });
                } else if handler_flag_bit(name).is_none() {
                    errors.push(ManifestError::UnknownHandlerFlag(name.clone()));
                }
            }
        }

        {
            let mut seen = std::collections::HashSet::new();
            for name in &self.view.deps {
                if !seen.insert(name.as_str()) {
                    errors.push(ManifestError::DuplicateEntry {
                        section: "view.deps",
                        name: name.clone(),
                    });
                } else if view_dep_bit(name).is_none() {
                    errors.push(ManifestError::UnknownViewDep(name.clone()));
                }
            }
        }

        macro_rules! check_duplicates {
            ($field:expr, $section:expr) => {{
                let mut seen = std::collections::HashSet::new();
                for name in $field {
                    if !seen.insert(name.as_str()) {
                        errors.push(ManifestError::DuplicateEntry {
                            section: $section,
                            name: name.clone(),
                        });
                    }
                }
            }};
        }

        check_duplicates!(
            &self.handlers.transform_targets,
            "handlers.transform_targets"
        );
        check_duplicates!(&self.handlers.publish_topics, "handlers.publish_topics");
        check_duplicates!(&self.handlers.subscribe_topics, "handlers.subscribe_topics");

        for (key, schema) in &self.settings {
            if !matches!(
                schema.setting_type.as_str(),
                "bool" | "integer" | "float" | "string"
            ) {
                errors.push(ManifestError::InvalidSettingType {
                    key: key.clone(),
                    found: schema.setting_type.clone(),
                });
                continue;
            }
            let type_ok = match schema.setting_type.as_str() {
                "bool" => matches!(schema.default, SettingDefault::Bool(_)),
                "integer" => matches!(schema.default, SettingDefault::Integer(_)),
                "float" => matches!(schema.default, SettingDefault::Float(_)),
                "string" => matches!(schema.default, SettingDefault::Str(_)),
                _ => false,
            };
            if !type_ok {
                errors.push(ManifestError::InvalidSettingDefault {
                    key: key.clone(),
                    expected_type: schema.setting_type.clone(),
                });
            }
        }

        match errors.len() {
            0 => Ok(()),
            1 => Err(errors.into_iter().next().unwrap()),
            _ => Err(ManifestError::Multiple(errors)),
        }
    }

    pub fn plugin_capabilities(&self) -> PluginCapabilities {
        if self.handlers.flags.is_empty() {
            return PluginCapabilities::empty();
        }
        let mut bits: u32 = 0;
        for name in &self.handlers.flags {
            if let Some(bit) = handler_flag_bit(name) {
                bits |= bit;
            }
        }
        PluginCapabilities::from_bits_truncate(bits)
    }

    pub fn dirty_flags(&self) -> DirtyFlags {
        if self.view.deps.is_empty() {
            return DirtyFlags::ALL;
        }
        let mut bits: u16 = 0;
        for name in &self.view.deps {
            if let Some(bit) = view_dep_bit(name) {
                bits |= bit;
            }
        }
        DirtyFlags::from_bits_truncate(bits)
    }

    pub fn wasi_capabilities(&self) -> &[String] {
        &self.capabilities.wasi
    }

    pub fn host_authorities(&self) -> &[String] {
        &self.authorities.host
    }

    pub fn resolve_setting_defaults(&self) -> HashMap<String, SettingValue> {
        self.settings
            .iter()
            .map(|(key, schema)| (key.clone(), schema.default.to_setting_value()))
            .collect()
    }

    pub fn validate_config_settings(
        &self,
        config: &HashMap<String, SettingValue>,
    ) -> (HashMap<String, SettingValue>, Vec<String>) {
        let mut valid = HashMap::new();
        let mut warnings = Vec::new();

        for (key, value) in config {
            let Some(schema) = self.settings.get(key) else {
                warnings.push(format!("unknown setting key `{key}`"));
                continue;
            };
            if setting_type_matches(&schema.setting_type, value) {
                valid.insert(key.clone(), value.clone());
            } else {
                warnings.push(format!(
                    "setting `{key}`: expected {}, got {}",
                    schema.setting_type,
                    setting_value_type_name(value)
                ));
            }
        }

        for (key, default) in self.resolve_setting_defaults() {
            valid.entry(key).or_insert(default);
        }

        (valid, warnings)
    }

    pub fn capability_descriptor(&self) -> CapabilityDescriptor {
        CapabilityDescriptor {
            transform_targets: self
                .handlers
                .transform_targets
                .iter()
                .map(|s| TransformTarget::new(s.clone()))
                .collect(),
            contribution_slots: Vec::new(),
            annotation_scopes: Vec::new(),
            publish_topics: self
                .handlers
                .publish_topics
                .iter()
                .map(|s| TopicId::new(s.clone()))
                .collect(),
            subscribe_topics: self
                .handlers
                .subscribe_topics
                .iter()
                .map(|s| TopicId::new(s.clone()))
                .collect(),
        }
    }
}

pub fn abi_compatible(manifest_version: &str, host_version: &str) -> bool {
    let manifest_mm = major_minor(manifest_version);
    let host_mm = major_minor(host_version);
    manifest_mm == host_mm
}

fn major_minor(version: &str) -> Option<(&str, &str)> {
    let mut parts = version.split('.');
    let major = parts.next()?;
    let minor = parts.next()?;
    Some((major, minor))
}

pub fn capability_from_name(name: &str) -> Option<&'static str> {
    match name {
        "filesystem" => Some("filesystem"),
        "environment" => Some("environment"),
        "monotonic-clock" => Some("monotonic-clock"),
        "process" => Some("process"),
        _ => None,
    }
}

pub fn authority_from_name(name: &str) -> Option<PluginAuthorities> {
    match name {
        "dynamic-surface" => Some(PluginAuthorities::DYNAMIC_SURFACE),
        "pty-process" => Some(PluginAuthorities::PTY_PROCESS),
        "workspace-management" => Some(PluginAuthorities::WORKSPACE),
        _ => None,
    }
}

pub fn handler_flag_bit(name: &str) -> Option<u32> {
    match name {
        "overlay" => Some(1 << 2),
        "menu-transform" => Some(1 << 5),
        "cursor-style" => Some(1 << 6),
        "input-handler" => Some(1 << 7),
        "surface-provider" => Some(1 << 11),
        "workspace-observer" => Some(1 << 12),
        "contributor" => Some(1 << 14),
        "transformer" => Some(1 << 15),
        "annotator" => Some(1 << 16),
        "io-handler" => Some(1 << 17),
        "display-transform" => Some(1 << 18),
        "scroll-policy" => Some(1 << 19),
        "cell-decoration" => Some(1 << 20),
        "navigation-policy" => Some(1 << 21),
        "navigation-action" => Some(1 << 22),
        "content-annotator" => Some(1 << 25),
        _ => None,
    }
}

fn setting_type_matches(expected_type: &str, value: &SettingValue) -> bool {
    matches!(
        (expected_type, value),
        ("bool", SettingValue::Bool(_))
            | ("integer", SettingValue::Integer(_))
            | ("float", SettingValue::Float(_))
            | ("string", SettingValue::Str(_))
    )
}

fn setting_value_type_name(value: &SettingValue) -> &'static str {
    match value {
        SettingValue::Bool(_) => "bool",
        SettingValue::Integer(_) => "integer",
        SettingValue::Float(_) => "float",
        SettingValue::Str(_) => "string",
    }
}

pub fn view_dep_bit(name: &str) -> Option<u16> {
    match name {
        "buffer-content" => Some(1 << 0),
        "status" => Some(1 << 1),
        "menu-structure" => Some(1 << 2),
        "menu-selection" => Some(1 << 3),
        "info" => Some(1 << 4),
        "options" => Some(1 << 5),
        "buffer-cursor" => Some(1 << 6),
        "plugin-state" => Some(1 << 7),
        "session" => Some(1 << 8),
        "settings" => Some(1 << 9),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL_MANIFEST: &str = r#"
plugin "test_plugin" abi_version="6.4.0"
"#;

    #[test]
    fn parse_and_validate_minimal_manifest() {
        let manifest = PluginManifest::parse(MINIMAL_MANIFEST).unwrap();
        assert_eq!(manifest.plugin.id, "test_plugin");
        assert!(manifest.validate().is_ok());
    }

    #[test]
    fn validate_accumulates_multiple_errors() {
        let kdl = r#"
plugin "test" abi_version="6.4.0"

capabilities {
    wasi "teleportation"
}

handlers {
    flags "time-travel"
}

view {
    deps "magic-data"
}
"#;

        let manifest = PluginManifest::parse(kdl).unwrap();
        let err = manifest.validate().unwrap_err();
        match err {
            ManifestError::Multiple(errors) => assert_eq!(errors.len(), 3),
            _ => panic!("expected multiple validation errors, got: {err}"),
        }
    }

    #[test]
    fn parse_full_manifest_with_settings() {
        let kdl = r#"
manifest_version 3

plugin "demo" abi_version="3.0.0"

capabilities {
    wasi "filesystem" "process"
    env_vars "RUST_LOG"
}

authorities {
    host "dynamic-surface"
}

handlers {
    flags "annotator" "input-handler"
    publish_topics "demo.events"
}

view {
    deps "buffer-content" "options"
}

settings {
    placement type="string" default="split-vertical" description="Surface placement" {
        enum "split-vertical" "split-horizontal" "tab" "float"
    }
    enabled type="bool" default=#true
    width type="integer" default=80
    threshold type="float" default=0.75
}
"#;
        let m = PluginManifest::parse(kdl).unwrap();
        assert_eq!(m.manifest_version, Some(3));
        assert_eq!(m.plugin.id, "demo");
        assert_eq!(m.capabilities.wasi, vec!["filesystem", "process"]);
        assert_eq!(m.capabilities.env_vars, vec!["RUST_LOG"]);
        assert_eq!(m.authorities.host, vec!["dynamic-surface"]);
        assert_eq!(m.handlers.publish_topics, vec!["demo.events"]);
        assert_eq!(m.view.deps, vec!["buffer-content", "options"]);

        let placement = m.settings.get("placement").unwrap();
        assert_eq!(placement.setting_type, "string");
        assert!(matches!(&placement.default, SettingDefault::Str(s) if s == "split-vertical"));
        assert_eq!(placement.enum_values.len(), 4);
        assert_eq!(
            placement.description.as_deref(),
            Some("Surface placement")
        );

        let enabled = m.settings.get("enabled").unwrap();
        assert!(matches!(enabled.default, SettingDefault::Bool(true)));

        let width = m.settings.get("width").unwrap();
        assert!(matches!(width.default, SettingDefault::Integer(80)));

        let threshold = m.settings.get("threshold").unwrap();
        match threshold.default {
            SettingDefault::Float(f) => assert!((f - 0.75).abs() < 1e-9),
            _ => panic!("expected float default"),
        }

        let resolved = m.resolve_setting_defaults();
        assert!(resolved.contains_key("placement"));
        assert!(resolved.contains_key("enabled"));
    }

    #[test]
    fn parse_rejects_unknown_top_level() {
        let kdl = "garbage \"foo\"\n";
        assert!(PluginManifest::parse(kdl).is_err());
    }
}
