//! VST3 hosting backend.
//!
//! Uses raw VST3 COM bindings (`vst3` crate, MIT OR Apache-2.0) and dynamic loading
//! (`libloading`, ISC). The plugin is loaded, configured and stopped on a non-audio thread;
//! [`Vst3Instance::process`] is allocation-free and lock-free.

// The `vst3` bindings type enum constants as `c_int` on Windows and `c_uint` elsewhere; explicit
// casts to `i32` keep the calls type-correct on every target.
#![allow(clippy::unnecessary_cast)]

#[cfg(windows)]
mod editor;
#[cfg(not(windows))]
#[path = "editor_stub.rs"]
mod editor;
mod host;
mod instance;
mod library;
mod util;

pub use instance::Vst3Instance;
pub use library::{list_vst3_classes, Vst3ClassInfo};
