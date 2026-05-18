//! KDL → `PluginManifest` decoder.
//!
//! Schema (mirrors the existing TOML shape, but in KDL):
//!
//! ```kdl
//! manifest_version 3
//!
//! plugin "indent_guides" abi_version="3.0.0"
//!
//! capabilities {
//!     wasi "filesystem" "process"
//!     env_vars "RUST_LOG"
//! }
//!
//! authorities {
//!     host "dynamic-surface"
//! }
//!
//! handlers {
//!     flags "annotator" "input-handler"
//!     transform_targets
//!     publish_topics "git.diff.marks"
//!     subscribe_topics
//!     extensions_defined
//!     extensions_consumed
//! }
//!
//! view {
//!     deps "buffer-content" "options"
//! }
//!
//! settings {
//!     placement type="string" default="split-vertical" description="Initial placement" {
//!         enum "split-vertical" "split-horizontal" "tab" "float"
//!     }
//!     show_file type="bool" default=#true
//! }
//! ```
//!
//! Unrecognised top-level nodes are rejected (better an error today than
//! silent drift); unrecognised properties on known sections are rejected
//! likewise.

use kdl::{KdlDocument, KdlEntry, KdlNode, KdlValue};
use std::collections::HashMap;

use crate::manifest::{
    AuthoritiesSection, CapabilitiesSection, HandlersSection, ManifestError, PluginManifest,
    PluginSection, SettingDefault, SettingSchema, ViewSection,
};

pub fn parse_manifest(input: &str) -> Result<PluginManifest, ManifestError> {
    let doc: KdlDocument = KdlDocument::parse(input)
        .map_err(|e| ManifestError::KdlParse(format!("{e}")))?;

    let mut manifest_version: Option<u32> = None;
    let mut plugin: Option<PluginSection> = None;
    let mut capabilities = CapabilitiesSection::default();
    let mut authorities = AuthoritiesSection::default();
    let mut handlers = HandlersSection::default();
    let mut view = ViewSection::default();
    let mut settings: HashMap<String, SettingSchema> = HashMap::new();

    for node in doc.nodes() {
        match node.name().value() {
            "manifest_version" => {
                let n = first_int(node)?;
                manifest_version = Some(n as u32);
            }
            "plugin" => {
                plugin = Some(parse_plugin_section(node)?);
            }
            "capabilities" => {
                capabilities = parse_capabilities_section(node)?;
            }
            "authorities" => {
                authorities = parse_authorities_section(node)?;
            }
            "handlers" => {
                handlers = parse_handlers_section(node)?;
            }
            "view" => {
                view = parse_view_section(node)?;
            }
            "settings" => {
                settings = parse_settings_section(node)?;
            }
            other => {
                return Err(ManifestError::KdlParse(format!(
                    "unknown top-level node `{other}`"
                )));
            }
        }
    }

    let plugin = plugin.ok_or_else(|| {
        ManifestError::KdlParse("missing required top-level `plugin` node".into())
    })?;

    Ok(PluginManifest {
        manifest_version,
        plugin,
        capabilities,
        authorities,
        handlers,
        view,
        settings,
    })
}

fn parse_plugin_section(node: &KdlNode) -> Result<PluginSection, ManifestError> {
    let mut id: Option<String> = None;
    let mut abi_version: Option<String> = None;
    for entry in node.entries() {
        match entry.name() {
            None => {
                if id.is_none() {
                    id = Some(entry_string(entry, "plugin id")?.to_string());
                } else {
                    return Err(err("`plugin` accepts a single positional id argument"));
                }
            }
            Some(ident) => match ident.value() {
                "id" => id = Some(entry_string(entry, "plugin.id")?.to_string()),
                "abi_version" => {
                    abi_version = Some(entry_string(entry, "plugin.abi_version")?.to_string())
                }
                other => return Err(err(&format!("unknown property on `plugin`: {other}"))),
            },
        }
    }
    if node.children().is_some() {
        return Err(err("`plugin` does not accept a child block"));
    }
    let id = id.ok_or_else(|| err("`plugin` requires an id (positional or id=...)"))?;
    let abi_version = abi_version
        .ok_or_else(|| err("`plugin` requires an `abi_version` property"))?;
    Ok(PluginSection { id, abi_version })
}

fn parse_capabilities_section(node: &KdlNode) -> Result<CapabilitiesSection, ManifestError> {
    let mut wasi = Vec::new();
    let mut env_vars = Vec::new();
    let Some(children) = node.children() else {
        return Ok(CapabilitiesSection::default());
    };
    for child in children.nodes() {
        match child.name().value() {
            "wasi" => wasi = collect_string_args(child, "capabilities.wasi")?,
            "env_vars" => env_vars = collect_string_args(child, "capabilities.env_vars")?,
            other => {
                return Err(err(&format!(
                    "unknown child of `capabilities`: {other}"
                )));
            }
        }
    }
    Ok(CapabilitiesSection { wasi, env_vars })
}

fn parse_authorities_section(node: &KdlNode) -> Result<AuthoritiesSection, ManifestError> {
    let mut host = Vec::new();
    let Some(children) = node.children() else {
        return Ok(AuthoritiesSection::default());
    };
    for child in children.nodes() {
        match child.name().value() {
            "host" => host = collect_string_args(child, "authorities.host")?,
            other => {
                return Err(err(&format!(
                    "unknown child of `authorities`: {other}"
                )));
            }
        }
    }
    Ok(AuthoritiesSection { host })
}

fn parse_handlers_section(node: &KdlNode) -> Result<HandlersSection, ManifestError> {
    let mut h = HandlersSection::default();
    let Some(children) = node.children() else { return Ok(h); };
    for child in children.nodes() {
        match child.name().value() {
            "flags" => h.flags = collect_string_args(child, "handlers.flags")?,
            "transform_targets" => {
                h.transform_targets = collect_string_args(child, "handlers.transform_targets")?
            }
            "publish_topics" => {
                h.publish_topics = collect_string_args(child, "handlers.publish_topics")?
            }
            "subscribe_topics" => {
                h.subscribe_topics = collect_string_args(child, "handlers.subscribe_topics")?
            }
            "extensions_defined" => {
                h.extensions_defined =
                    collect_string_args(child, "handlers.extensions_defined")?
            }
            "extensions_consumed" => {
                h.extensions_consumed =
                    collect_string_args(child, "handlers.extensions_consumed")?
            }
            other => {
                return Err(err(&format!(
                    "unknown child of `handlers`: {other}"
                )));
            }
        }
    }
    Ok(h)
}

fn parse_view_section(node: &KdlNode) -> Result<ViewSection, ManifestError> {
    let mut deps = Vec::new();
    let Some(children) = node.children() else {
        return Ok(ViewSection::default());
    };
    for child in children.nodes() {
        match child.name().value() {
            "deps" => deps = collect_string_args(child, "view.deps")?,
            other => return Err(err(&format!("unknown child of `view`: {other}"))),
        }
    }
    Ok(ViewSection { deps })
}

fn parse_settings_section(
    node: &KdlNode,
) -> Result<HashMap<String, SettingSchema>, ManifestError> {
    let mut out = HashMap::new();
    let Some(children) = node.children() else { return Ok(out); };
    for child in children.nodes() {
        let key = child.name().value().to_string();
        let mut setting_type: Option<String> = None;
        let mut default: Option<KdlValue> = None;
        let mut description: Option<String> = None;
        for entry in child.entries() {
            let Some(name) = entry.name() else {
                return Err(err(&format!(
                    "settings.`{key}`: positional values not supported (use type=… default=…)"
                )));
            };
            match name.value() {
                "type" => {
                    setting_type =
                        Some(entry_string(entry, &format!("settings.{key}.type"))?.to_string())
                }
                "default" => default = Some(entry.value().clone()),
                "description" => {
                    description = Some(
                        entry_string(entry, &format!("settings.{key}.description"))?.to_string(),
                    )
                }
                other => {
                    return Err(err(&format!(
                        "settings.`{key}`: unknown property `{other}`"
                    )));
                }
            }
        }
        let setting_type = setting_type.ok_or_else(|| {
            err(&format!("settings.`{key}` requires a `type` property"))
        })?;
        let default = default
            .ok_or_else(|| err(&format!("settings.`{key}` requires a `default` property")))?;
        let default = match setting_type.as_str() {
            "bool" => default
                .as_bool()
                .map(SettingDefault::Bool)
                .ok_or_else(|| err(&format!("settings.`{key}`.default must be a bool")))?,
            "integer" => {
                let n = default
                    .as_integer()
                    .ok_or_else(|| err(&format!("settings.`{key}`.default must be an integer")))?;
                SettingDefault::Integer(n as i64)
            }
            "float" => default
                .as_float()
                .map(SettingDefault::Float)
                .ok_or_else(|| err(&format!("settings.`{key}`.default must be a float")))?,
            "string" => default
                .as_string()
                .map(|s| SettingDefault::Str(s.to_string()))
                .ok_or_else(|| err(&format!("settings.`{key}`.default must be a string")))?,
            other => {
                return Err(err(&format!(
                    "settings.`{key}`: invalid type `{other}` (expected bool/integer/float/string)"
                )));
            }
        };

        let mut enum_values = Vec::new();
        if let Some(children) = child.children() {
            for c in children.nodes() {
                match c.name().value() {
                    "enum" => enum_values = collect_string_args(c, &format!("settings.{key}.enum"))?,
                    other => {
                        return Err(err(&format!(
                            "settings.`{key}`: unknown child `{other}`"
                        )));
                    }
                }
            }
        }

        out.insert(
            key,
            SettingSchema {
                setting_type,
                default,
                description,
                enum_values,
            },
        );
    }
    Ok(out)
}

// ----- helpers -----

fn err(msg: &str) -> ManifestError {
    ManifestError::KdlParse(msg.to_string())
}

fn first_int(node: &KdlNode) -> Result<i128, ManifestError> {
    let entry = node.entries().first().ok_or_else(|| {
        err(&format!("`{}` requires an integer argument", node.name().value()))
    })?;
    entry.value().as_integer().ok_or_else(|| {
        err(&format!(
            "`{}` argument must be an integer",
            node.name().value()
        ))
    })
}

fn entry_string<'a>(entry: &'a KdlEntry, ctx: &str) -> Result<&'a str, ManifestError> {
    entry
        .value()
        .as_string()
        .ok_or_else(|| err(&format!("{ctx}: expected string")))
}

fn collect_string_args(node: &KdlNode, ctx: &str) -> Result<Vec<String>, ManifestError> {
    let mut out = Vec::new();
    for entry in node.entries() {
        if entry.name().is_some() {
            return Err(err(&format!("{ctx}: properties not allowed (use positional strings)")));
        }
        let s = entry_string(entry, ctx)?;
        out.push(s.to_string());
    }
    Ok(out)
}
