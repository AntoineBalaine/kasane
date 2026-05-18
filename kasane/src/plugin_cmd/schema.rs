//! `kasane plugin schema` — emit the aggregated plugin-settings JSON
//! Schema for the kasane.kdl LSP to consume.
//!
//! Walks the installed plugin store, collects each package's settings
//! schema, and writes the aggregate to `--output PATH` (or stdout).
//! Default output path when invoked without `--output`:
//! `~/.config/kasane/.schemas/plugins.json`.

use anyhow::{Context, Result};
use kasane_core::config::Config;
use kasane_plugin_package::manifest::SettingSchema;
use kasane_plugin_package::manifest::schema::aggregate_from_settings;
use std::collections::BTreeMap;
use std::path::PathBuf;

use super::package_artifact::DiscoveredPackage;

pub fn run(output: Option<&str>) -> Result<()> {
    let config = Config::try_load()?;
    let plugins_dir = config.plugins.plugins_dir();
    let packages = super::package_artifact::discover_installed_packages(&plugins_dir)?;

    let mut entries: Vec<(String, BTreeMap<String, SettingSchema>)> = Vec::new();
    for pkg in &packages {
        let DiscoveredPackage::Valid { inspected, .. } = pkg else {
            continue;
        };
        let id = inspected.header.plugin.id.clone();
        let settings = inspected.header.runtime.settings.clone();
        entries.push((id, settings));
    }

    let schema = aggregate_from_settings(&entries);
    let json = serde_json::to_string_pretty(&schema)?;

    let output_path = match output {
        Some(p) => PathBuf::from(p),
        None => default_output_path()?,
    };

    if output_path.as_os_str() == "-" {
        println!("{json}");
        return Ok(());
    }

    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    std::fs::write(&output_path, &json)
        .with_context(|| format!("failed to write {}", output_path.display()))?;

    eprintln!(
        "wrote schema for {} plugin(s) to {}",
        entries.len(),
        output_path.display()
    );
    Ok(())
}

fn default_output_path() -> Result<PathBuf> {
    if let Ok(p) = std::env::var("XDG_CONFIG_HOME") {
        return Ok(PathBuf::from(p)
            .join("kasane")
            .join(".schemas")
            .join("plugins.json"));
    }
    let home = std::env::var("HOME").context("HOME is not set")?;
    Ok(PathBuf::from(home)
        .join(".config")
        .join("kasane")
        .join(".schemas")
        .join("plugins.json"))
}
