// ---------------------------------------------------------------------------
// Compile-time manifest types (subset of kasane-wasm's PluginManifest)
// ---------------------------------------------------------------------------

use kdl::{KdlDocument, KdlNode};

/// Manifest schema for compile-time validation in `define_plugin!`.
/// Built from the on-disk KDL manifest at proc-macro time.
#[derive(Debug, Default)]
pub(crate) struct CompileTimeManifest {
    pub(crate) plugin: ManifestPlugin,
    pub(crate) capabilities: ManifestCapabilities,
    pub(crate) authorities: ManifestAuthorities,
    pub(crate) handlers: ManifestHandlers,
    pub(crate) view: ManifestView,
    /// Settings declared in the manifest, key → type string.
    pub(crate) settings: std::collections::HashMap<String, String>,
}

#[derive(Debug, Default)]
pub(crate) struct ManifestPlugin {
    pub(crate) id: String,
}

#[derive(Debug, Default)]
pub(crate) struct ManifestCapabilities {
    pub(crate) wasi: Vec<String>,
}

#[derive(Debug, Default)]
pub(crate) struct ManifestAuthorities {
    pub(crate) host: Vec<String>,
}

#[derive(Debug, Default)]
pub(crate) struct ManifestHandlers {
    pub(crate) flags: Vec<String>,
}

#[derive(Debug, Default)]
pub(crate) struct ManifestView {
    pub(crate) deps: Vec<String>,
}

/// Lightweight KDL → CompileTimeManifest decoder. The proc macro only
/// needs the subset of fields that drive code generation; everything
/// else (settings.default, descriptions, enum constraints) is parsed
/// by kasane-plugin-package at runtime/build-package time.
fn parse_manifest_kdl(input: &str) -> Result<CompileTimeManifest, String> {
    let doc: KdlDocument = KdlDocument::parse(input).map_err(|e| format!("{e}"))?;
    let mut out = CompileTimeManifest::default();

    fn collect_strings(node: &KdlNode) -> Vec<String> {
        node.entries()
            .iter()
            .filter(|e| e.name().is_none())
            .filter_map(|e| e.value().as_string().map(|s| s.to_string()))
            .collect()
    }

    for node in doc.nodes() {
        match node.name().value() {
            "manifest_version" => { /* ignored at macro time */ }
            "plugin" => {
                // First positional or id="…" property gives the id.
                for entry in node.entries() {
                    let is_id = entry.name().map(|n| n.value() == "id").unwrap_or(true);
                    if is_id {
                        if let Some(s) = entry.value().as_string() {
                            out.plugin.id = s.to_string();
                            break;
                        }
                    }
                }
            }
            "capabilities" => {
                if let Some(children) = node.children() {
                    for c in children.nodes() {
                        if c.name().value() == "wasi" {
                            out.capabilities.wasi = collect_strings(c);
                        }
                    }
                }
            }
            "authorities" => {
                if let Some(children) = node.children() {
                    for c in children.nodes() {
                        if c.name().value() == "host" {
                            out.authorities.host = collect_strings(c);
                        }
                    }
                }
            }
            "handlers" => {
                if let Some(children) = node.children() {
                    for c in children.nodes() {
                        if c.name().value() == "flags" {
                            out.handlers.flags = collect_strings(c);
                        }
                    }
                }
            }
            "view" => {
                if let Some(children) = node.children() {
                    for c in children.nodes() {
                        if c.name().value() == "deps" {
                            out.view.deps = collect_strings(c);
                        }
                    }
                }
            }
            "settings" => {
                if let Some(children) = node.children() {
                    for setting in children.nodes() {
                        let key = setting.name().value().to_string();
                        for entry in setting.entries() {
                            if entry.name().map(|n| n.value() == "type").unwrap_or(false) {
                                if let Some(t) = entry.value().as_string() {
                                    out.settings.insert(key.clone(), t.to_string());
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    if out.plugin.id.is_empty() {
        return Err("manifest is missing `plugin` id".into());
    }
    Ok(out)
}

/// Map WASI capability name to the WIT enum variant path for codegen.
pub(crate) fn wasi_capability_variant(name: &str) -> Option<&'static str> {
    match name {
        "filesystem" => Some("Capability::Filesystem"),
        "environment" => Some("Capability::Environment"),
        "monotonic-clock" => Some("Capability::MonotonicClock"),
        "process" => Some("Capability::Process"),
        _ => None,
    }
}

/// Map host authority name to the WIT enum variant path for codegen.
pub(crate) fn host_authority_variant(name: &str) -> Option<&'static str> {
    match name {
        "dynamic-surface" => Some("PluginAuthority::DynamicSurface"),
        "pty-process" => Some("PluginAuthority::PtyProcess"),
        "workspace-management" => Some("PluginAuthority::WorkspaceManagement"),
        _ => None,
    }
}

/// Map view dep name to its bit value.
// NOTE: kasane-wasm/src/manifest.rs has a `view_dep_bit` function that must stay in sync.
// proc-macro crates cannot share code with runtime crates.
pub(crate) fn compile_time_view_dep_bit(name: &str) -> Option<u16> {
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

/// Map handler flag name to its bit value.
// NOTE: kasane-wasm/src/manifest.rs has a `handler_flag_bit` function that must stay in sync.
// proc-macro crates cannot share code with runtime crates.
pub(crate) fn compile_time_handler_flag_bit(name: &str) -> Option<u32> {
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

/// Resolved manifest data from compile-time TOML parsing.
pub(crate) struct ManifestDef {
    /// The plugin ID from `[plugin].id`.
    pub(crate) id: String,
    /// Capability variant tokens (e.g. `Capability::Process`).
    pub(crate) capability_variants: Vec<proc_macro2::TokenStream>,
    /// Authority variant tokens (e.g. `PluginAuthority::PtyProcess`).
    pub(crate) authority_variants: Vec<proc_macro2::TokenStream>,
    /// Pre-computed view_deps bitmask.
    pub(crate) view_deps_mask: u16,
    /// Whether view.deps was non-empty (use mask) vs empty (use ALL default).
    pub(crate) has_view_deps: bool,
    /// Pre-computed handler capabilities bitmask from `[handlers].flags`.
    /// None if `[handlers]` is absent or flags is empty.
    pub(crate) handler_caps_mask: Option<u32>,
    /// Settings declared in manifest `[settings.*]` sections, keyed by name.
    /// Each value is the `type` string ("bool", "integer", "float", "string").
    pub(crate) settings_schema: std::collections::HashMap<String, String>,
}

/// Read and parse a manifest TOML file at compile time.
///
/// The path is resolved relative to `CARGO_MANIFEST_DIR` (the consuming crate's root).
pub(crate) fn parse_manifest_at_compile_time(path_lit: &syn::LitStr) -> syn::Result<ManifestDef> {
    let rel_path = path_lit.value();
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").map_err(|_| {
        syn::Error::new(
            path_lit.span(),
            "CARGO_MANIFEST_DIR not set — cannot resolve manifest path",
        )
    })?;
    let full_path = std::path::Path::new(&manifest_dir).join(&rel_path);

    let kdl_str = std::fs::read_to_string(&full_path).map_err(|e| {
        syn::Error::new(
            path_lit.span(),
            format!("failed to read manifest at {}: {e}", full_path.display()),
        )
    })?;

    let manifest: CompileTimeManifest = parse_manifest_kdl(&kdl_str).map_err(|e| {
        syn::Error::new(
            path_lit.span(),
            format!("failed to parse manifest KDL: {e}"),
        )
    })?;

    // Convert capability names to WIT variant tokens
    let mut capability_variants = Vec::new();
    for name in &manifest.capabilities.wasi {
        let variant = wasi_capability_variant(name).ok_or_else(|| {
            syn::Error::new(
                path_lit.span(),
                format!("unknown WASI capability in manifest: `{name}`"),
            )
        })?;
        let tokens: proc_macro2::TokenStream = variant.parse().unwrap();
        capability_variants.push(tokens);
    }

    // Convert authority names to WIT variant tokens
    let mut authority_variants = Vec::new();
    for name in &manifest.authorities.host {
        let variant = host_authority_variant(name).ok_or_else(|| {
            syn::Error::new(
                path_lit.span(),
                format!("unknown host authority in manifest: `{name}`"),
            )
        })?;
        let tokens: proc_macro2::TokenStream = variant.parse().unwrap();
        authority_variants.push(tokens);
    }

    // Compute view_deps bitmask
    let has_view_deps = !manifest.view.deps.is_empty();
    let mut view_deps_mask: u16 = 0;
    for name in &manifest.view.deps {
        let bit = compile_time_view_dep_bit(name).ok_or_else(|| {
            syn::Error::new(
                path_lit.span(),
                format!("unknown view dep in manifest: `{name}`"),
            )
        })?;
        view_deps_mask |= bit;
    }

    // Compute handler capabilities bitmask
    let handler_caps_mask = if manifest.handlers.flags.is_empty() {
        None
    } else {
        let mut mask: u32 = 0;
        for name in &manifest.handlers.flags {
            let bit = compile_time_handler_flag_bit(name).ok_or_else(|| {
                syn::Error::new(
                    path_lit.span(),
                    format!("unknown handler flag in manifest: `{name}`"),
                )
            })?;
            mask |= bit;
        }
        Some(mask)
    };

    // Settings schema is already (key → type-string) at parse time.
    let settings_schema = manifest.settings.clone();

    Ok(ManifestDef {
        id: manifest.plugin.id,
        capability_variants,
        authority_variants,
        view_deps_mask,
        has_view_deps,
        handler_caps_mask,
        settings_schema,
    })
}
