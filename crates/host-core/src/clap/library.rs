//! CLAP library loading and class listing.

use std::path::{Path, PathBuf};

use clack_host::prelude::PluginEntry;

use crate::error::{HostError, Result};
use crate::i18n::tr;
use crate::tr_fmt;

/// Resolves a user-supplied CLAP path to the canonical `.clap` dynamic library file.
pub(crate) fn resolve_clap_binary(path: &Path) -> Result<PathBuf> {
    if !path.exists() {
        return Err(HostError::PathNotFound(path.to_path_buf()));
    }
    let binary = std::fs::canonicalize(path).map_err(|source| HostError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let is_clap_extension = binary
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("clap"));
    if !binary.is_file() || !is_clap_extension {
        return Err(HostError::Other(tr_fmt!(
            "invalid CLAP plugin '{}': expected a .clap file",
            "plugin CLAP invalide '{}' : un fichier .clap est attendu",
            path.display()
        )));
    }
    Ok(binary)
}

/// Loads and initializes the CLAP entry point exported by `binary` (`clap_entry` symbol).
///
/// The entry is reference-counted by `clack-host`: `init` runs once, and `deinit` plus library
/// unloading happen when the last `PluginEntry` clone is dropped.
pub(crate) fn load_entry(binary: &Path) -> Result<PluginEntry> {
    // SAFETY: loading a CLAP dynamic library executes its entry point (`init`) via libloading.
    // This is the documented way to host CLAP plugins and only runs on a non-audio thread for a
    // path chosen by the user.
    unsafe { PluginEntry::load(binary) }.map_err(|err| HostError::Library {
        path: binary.to_path_buf(),
        detail: format!("CLAP: {err}"),
    })
}

/// One plugin class exposed by a CLAP library.
#[derive(Debug, Clone)]
pub struct ClapClassInfo {
    /// Unique CLAP plugin identifier (`com.vendor.plugin`).
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub description: String,
    /// CLAP feature strings (e.g. `instrument`, `audio-effect`, `stereo`).
    pub features: Vec<String>,
}

impl ClapClassInfo {
    /// Whether the plugin declares itself as an instrument/synthesizer (or a note effect).
    pub fn is_instrument(&self) -> bool {
        self.features.iter().any(|feature| {
            matches!(
                feature.as_str(),
                "instrument" | "synthesizer" | "sampler" | "drum" | "drum-machine"
            )
        })
    }
}

/// Lists the plugins exposed by the CLAP library at `path`.
pub fn list_clap_classes(path: &Path) -> Result<Vec<ClapClassInfo>> {
    let binary = resolve_clap_binary(path)?;
    let entry = load_entry(&binary)?;
    let factory = entry
        .get_plugin_factory()
        .ok_or_else(|| HostError::Other(tr("the CLAP file exposes no plugin factory", "le fichier CLAP n'expose pas de fabrique de plugins").into()))?;
    let mut classes = Vec::new();
    for descriptor in factory.plugin_descriptors() {
        classes.push(ClapClassInfo {
            id: descriptor
                .id()
                .map(|id| id.to_string_lossy().into_owned())
                .unwrap_or_default(),
            name: descriptor
                .name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            vendor: descriptor
                .vendor()
                .map(|vendor| vendor.to_string_lossy().into_owned())
                .unwrap_or_default(),
            version: descriptor
                .version()
                .map(|version| version.to_string_lossy().into_owned())
                .unwrap_or_default(),
            description: descriptor
                .description()
                .map(|description| description.to_string_lossy().into_owned())
                .unwrap_or_default(),
            features: descriptor
                .features()
                .map(|feature| feature.to_string_lossy().into_owned())
                .collect(),
        });
    }
    Ok(classes)
}
