//! Non-Windows placeholder for the VST3 editor handle.
//!
//! Hosted plugin editor windows are currently only implemented with Win32. On Linux/macOS the
//! host plugin still loads and processes VST3 plugins, but it reports that they have no editor;
//! this stub keeps the VST3 backend compiling and satisfies the handle type stored by
//! `Vst3Instance`.

use std::path::Path;
use std::sync::atomic::AtomicIsize;
use std::sync::Arc;

use vst3::{ComPtr, Steinberg::Vst::IEditController, Steinberg::IPlugFrame};

use crate::error::{HostError, Result};
use crate::i18n::tr;
use crate::instance::PluginEditor;

use super::library::LoadedLibrary;

pub(crate) struct Vst3Editor;

impl Vst3Editor {
    pub(crate) fn new(
        _controller: ComPtr<IEditController>,
        _plug_frame: ComPtr<IPlugFrame>,
        _hwnd: Arc<AtomicIsize>,
        _library: Arc<LoadedLibrary>,
        _name: String,
        _preloaded_externally: bool,
    ) -> Self {
        Self
    }

    pub(crate) fn shutdown(&self) {}
}

impl PluginEditor for Vst3Editor {
    fn is_open(&self) -> bool {
        false
    }

    fn open(&self) -> Result<()> {
        Err(HostError::Unsupported(
            tr(
                "hosted plugin editor windows are not available on this platform",
                "les fenêtres d'interface des plugins hébergés ne sont pas disponibles sur cette plateforme",
            )
            .to_string(),
        ))
    }

    fn close(&self) {}

    fn wait_closed(&self) {}

    fn capture(&self, _path: &Path) -> Result<()> {
        Err(HostError::Unsupported(
            tr(
                "hosted plugin editor capture is not available on this platform",
                "la capture de l'interface des plugins hébergés n'est pas disponible sur cette plateforme",
            )
            .to_string(),
        ))
    }

    fn take_error(&self) -> Option<String> {
        None
    }
}
