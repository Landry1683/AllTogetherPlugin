//! CLAP hosting backend.
//!
//! Uses `clack-host` + `clack-extensions` (MIT OR Apache-2.0) for the CLAP ABI, `clack-host`'s
//! `libloading` feature to load `.clap` libraries, and the same floating Win32 editor window and
//! capture code as the VST3 backend. The plugin is loaded, configured and stopped on non-audio
//! threads; [`ClapInstance::process`] is allocation-free and lock-free.

#[cfg(windows)]
mod editor;
#[cfg(not(windows))]
#[path = "editor_stub.rs"]
mod editor;
mod host;
mod instance;
mod library;

pub use instance::ClapInstance;
pub use library::{list_clap_classes, ClapClassInfo};
