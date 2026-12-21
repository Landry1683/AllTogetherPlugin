//! Non-Windows placeholder for the CLAP editor handle.
//!
//! Hosted plugin editor windows are currently only implemented with Win32. On Linux/macOS the
//! host plugin still loads and processes CLAP plugins, but it reports that they have no editor;
//! this stub keeps the CLAP backend compiling and satisfies the handle type stored by
//! `ClapInstance`.

use std::path::Path;
use std::sync::atomic::AtomicIsize;
use std::sync::Arc;

use crate::error::{HostError, Result};
use crate::i18n::tr;
use crate::instance::PluginEditor;

use super::host::ClapMain;

pub(crate) struct ClapEditor;

impl ClapEditor {
    pub(crate) fn new(_main: Arc<ClapMain>, _hwnd: Arc<AtomicIsize>, _name: String) -> Self {
        Self
    }

    pub(crate) fn shutdown(&self) {}
}

impl PluginEditor for ClapEditor {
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
