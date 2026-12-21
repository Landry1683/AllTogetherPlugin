//! Error type shared by the hosting core and its backends.

use std::fmt;
use std::path::PathBuf;

/// Convenience result alias used throughout `host-core`.
pub type Result<T> = std::result::Result<T, HostError>;

/// Errors that can happen while loading or driving a hosted plugin.
#[derive(Debug)]
pub enum HostError {
    /// A file system operation failed.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The given plugin path does not exist.
    PathNotFound(PathBuf),
    /// The `.vst3` bundle does not contain a usable 64-bit Windows binary.
    InvalidBundle { path: PathBuf, detail: String },
    /// The dynamic library could not be loaded or a symbol is missing.
    Library { path: PathBuf, detail: String },
    /// A VST3 call returned an error code.
    Vst3Call { call: &'static str, result: i32 },
    /// A CLAP operation failed (the CLAP API only reports success or failure).
    ClapCall(&'static str),
    /// The module does not export any audio module class.
    NoAudioModuleClass(PathBuf),
    /// The requested parameter does not exist.
    UnknownParameter(u32),
    /// A parameter value is not a finite number in `0..=1`.
    InvalidParameterValue(f64),
    /// The instance is not in the state required by the operation (or was stopped).
    InvalidState(&'static str),
    /// The provided audio buffers do not match the configured bus layout (static description so
    /// that `process()` never allocates, even on error).
    BufferMismatch(&'static str),
    /// The operation is not supported by this backend (yet).
    Unsupported(String),
    /// A generic error with context.
    Other(String),
}

impl HostError {
    /// Builds a [`HostError::Vst3Call`] from a VST3 `tresult`.
    pub fn vst3(call: &'static str, result: i32) -> Self {
        HostError::Vst3Call { call, result }
    }
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HostError::Io { path, source } => write!(
                f,
                "{}",
                crate::tr_fmt!(
                    "I/O error on '{}': {source}",
                    "erreur d'E/S sur '{}' : {source}",
                    path.display()
                )
            ),
            HostError::PathNotFound(path) => write!(
                f,
                "{}",
                crate::tr_fmt!(
                    "plugin path not found: '{}'",
                    "chemin de plugin introuvable : '{}'",
                    path.display()
                )
            ),
            HostError::InvalidBundle { path, detail } => write!(
                f,
                "{}",
                crate::tr_fmt!(
                    "invalid VST3 bundle '{}': {detail}",
                    "bundle VST3 invalide '{}' : {detail}",
                    path.display()
                )
            ),
            HostError::Library { path, detail } => write!(
                f,
                "{}",
                crate::tr_fmt!(
                    "could not load library '{}': {detail}",
                    "chargement de la bibliothèque '{}' impossible : {detail}",
                    path.display()
                )
            ),
            HostError::Vst3Call { call, result } => write!(
                f,
                "{}",
                crate::tr_fmt!(
                    "VST3 call {call} failed (0x{:08X})",
                    "appel VST3 {call} échoué (0x{:08X})",
                    *result as u32
                )
            ),
            HostError::ClapCall(call) => write!(
                f,
                "{}",
                crate::tr_fmt!(
                    "CLAP call {call} failed",
                    "appel CLAP {call} échoué"
                )
            ),
            HostError::NoAudioModuleClass(path) => write!(
                f,
                "{}",
                crate::tr_fmt!(
                    "no 'Audio Module Class' found in '{}'",
                    "aucune 'Audio Module Class' trouvée dans '{}'",
                    path.display()
                )
            ),
            HostError::UnknownParameter(id) => write!(
                f,
                "{}",
                crate::tr_fmt!(
                    "unknown parameter id {id}",
                    "identifiant de paramètre inconnu {id}"
                )
            ),
            HostError::InvalidParameterValue(value) => write!(
                f,
                "{}",
                crate::tr_fmt!(
                    "invalid parameter value {value} (expected a finite number in 0..=1)",
                    "valeur de paramètre invalide {value} (nombre fini attendu dans 0..=1)"
                )
            ),
            HostError::InvalidState(what) => write!(
                f,
                "{}",
                crate::tr_fmt!(
                    "invalid plugin state: {what}",
                    "état de plugin invalide : {what}"
                )
            ),
            HostError::BufferMismatch(detail) => write!(
                f,
                "{}",
                crate::tr_fmt!(
                    "audio buffer mismatch: {detail}",
                    "tampon audio incompatible : {detail}"
                )
            ),
            HostError::Unsupported(detail) => {
                write!(f, "{}", crate::tr_fmt!("unsupported: {detail}", "non pris en charge : {detail}"))
            }
            HostError::Other(detail) => write!(f, "{detail}"),
        }
    }
}

impl std::error::Error for HostError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            HostError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
