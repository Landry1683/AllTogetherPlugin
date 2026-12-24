//! Core of the plugin host. This crate must not depend on nih-plug.
//!
//! Defines the format-agnostic [`PluginInstance`] trait, the internal MIDI event type and the
//! VST3 and CLAP backends (node graph and MIDI routing come in later milestones).

// The `vst3` bindings and their COM trait methods use the VST3 SDK's C++ naming.
#![allow(non_upper_case_globals, non_camel_case_types, non_snake_case)]

#[cfg(feature = "clap")]
pub mod clap;
#[cfg(all(feature = "editor", windows))]
pub mod editor;
pub mod error;
pub mod graph;
pub mod i18n;
pub mod instance;
pub mod macros;
pub mod midi;
pub mod modules;
pub mod paths;
pub mod sample;
pub mod wavetable;
#[cfg(feature = "vst3")]
pub mod vst3;

pub use error::{HostError, Result};
pub use instance::{
    AudioBusInfo, AudioInputBus, AudioOutputBus, InstanceInfo, MidiPortInfo, ParamChange, ParamId,
    ParameterEditCallback, PluginEditor, PluginFormat, PluginInstance, PluginParamInfo,
    ProcessBuffers,
};
pub use midi::MidiEvent;
pub use paths::resolve_vst3_binary;
#[cfg(feature = "clap")]
pub use clap::{list_clap_classes, ClapClassInfo, ClapInstance};
#[cfg(feature = "vst3")]
pub use vst3::{list_vst3_classes, Vst3ClassInfo, Vst3Instance};
#[cfg(all(feature = "editor", windows))]
pub use editor::{
    install_editor_host_thread, install_editor_ui_thread, service_editor_host_thread,
    service_editor_ui_thread, set_host_editor_owner_window, uninstall_editor_host_thread,
    uninstall_editor_ui_thread,
};
#[cfg(not(all(feature = "editor", windows)))]
pub fn install_editor_host_thread() {}
#[cfg(not(all(feature = "editor", windows)))]
pub fn service_editor_host_thread() {}
#[cfg(not(all(feature = "editor", windows)))]
pub fn set_host_editor_owner_window(_hwnd: isize) {}
#[cfg(not(all(feature = "editor", windows)))]
pub fn uninstall_editor_host_thread() {}
#[cfg(not(all(feature = "editor", windows)))]
pub fn install_editor_ui_thread() {}
#[cfg(not(all(feature = "editor", windows)))]
pub fn service_editor_ui_thread() {}
#[cfg(not(all(feature = "editor", windows)))]
pub fn uninstall_editor_ui_thread() {}

use std::path::Path;

/// Detects the plugin format from the file extension (`.vst3` or `.clap`, case-insensitive).
pub fn plugin_format_from_path(path: &Path) -> Option<PluginFormat> {
    let extension = path.extension()?.to_string_lossy();
    if extension.eq_ignore_ascii_case("vst3") {
        Some(PluginFormat::Vst3)
    } else if extension.eq_ignore_ascii_case("clap") {
        Some(PluginFormat::Clap)
    } else {
        None
    }
}

/// Loads a plugin from `path` using the backend matching its extension (`.vst3` or `.clap`).
///
/// This is the backend selection point used by the host plugin and `host-cli`; callers only see
/// the format-agnostic [`PluginInstance`] trait. Must not be called from the audio thread.
///
/// When the module exposes several plugin classes (VST3 shells such as Waves WaveShell, CLAP
/// libraries with multiple descriptors), the first one is selected. Use [`load_plugin_with_id`]
/// to select a specific class by its scanned `plugin_id`.
pub fn load_plugin(path: &Path) -> Result<Box<dyn PluginInstance>> {
    load_plugin_with_id(path, "")
}

/// Loads the plugin class identified by `plugin_id` from `path` (extension-selected backend).
///
/// `plugin_id` is the identifier recorded by the scanner: the 16-byte VST3 class id (formatted
/// as `XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX`, case-insensitive, hyphens optional) or the exact
/// CLAP plugin id. An empty id selects the first plugin class of the module.
pub fn load_plugin_with_id(path: &Path, plugin_id: &str) -> Result<Box<dyn PluginInstance>> {
    match plugin_format_from_path(path) {
        Some(PluginFormat::Vst3) => load_vst3(path, plugin_id),
        Some(PluginFormat::Clap) => load_clap(path, plugin_id),
        None => Err(HostError::Unsupported(crate::tr_fmt!(
            "unsupported plugin format for '{}' (expected .vst3 or .clap)",
            "format de plugin non pris en charge pour '{}' (attendu .vst3 ou .clap)",
            path.display()
        ))),
    }
}

#[cfg(feature = "vst3")]
fn load_vst3(path: &Path, plugin_id: &str) -> Result<Box<dyn PluginInstance>> {
    Ok(Box::new(Vst3Instance::load_with_id(path, plugin_id)?))
}

#[cfg(not(feature = "vst3"))]
fn load_vst3(path: &Path, _plugin_id: &str) -> Result<Box<dyn PluginInstance>> {
    Err(HostError::Unsupported(crate::tr_fmt!(
        "VST3 support is not compiled into host-core (path '{}')",
        "le support VST3 n'est pas compilé dans host-core (chemin '{}')",
        path.display()
    )))
}

#[cfg(feature = "clap")]
fn load_clap(path: &Path, plugin_id: &str) -> Result<Box<dyn PluginInstance>> {
    Ok(Box::new(ClapInstance::load_with_id(path, plugin_id)?))
}

#[cfg(not(feature = "clap"))]
fn load_clap(path: &Path, _plugin_id: &str) -> Result<Box<dyn PluginInstance>> {
    Err(HostError::Unsupported(crate::tr_fmt!(
        "CLAP support is not compiled into host-core (path '{}')",
        "le support CLAP n'est pas compilé dans host-core (chemin '{}')",
        path.display()
    )))
}
