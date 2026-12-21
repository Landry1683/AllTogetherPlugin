//! Resolution of plugin bundle paths to the actual 64-bit binary to load.

use std::path::{Path, PathBuf};

use crate::error::{HostError, Result};

/// Directory inside a VST3 bundle that holds the 64-bit binary for the target platform.
#[cfg(target_os = "windows")]
const VST3_ARCH_DIR: &str = "x86_64-win";
#[cfg(target_os = "linux")]
const VST3_ARCH_DIR: &str = "x86_64-linux";
#[cfg(target_os = "macos")]
const VST3_ARCH_DIR: &str = "MacOS";
#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
const VST3_ARCH_DIR: &str = "x86_64-linux";

/// Extension of the VST3 binary inside the bundle on this platform.
#[cfg(target_os = "windows")]
const VST3_BINARY_EXTENSION: &str = "vst3";
#[cfg(not(target_os = "windows"))]
const VST3_BINARY_EXTENSION: &str = "so";

fn canonical_file(path: &Path) -> Result<PathBuf> {
    std::fs::canonicalize(path).map_err(|source| HostError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Resolves a user-supplied VST3 path to the shared library to load.
///
/// Accepted inputs:
/// - a direct binary path (an existing file);
/// - a bundle directory `Name.vst3`, resolved to
///   `Name.vst3/Contents/<arch>/Name.<ext>` (for example `Contents/x86_64-win/Name.vst3` on
///   Windows or `Contents/x86_64-linux/Name.so` on Linux);
/// - if that exact file does not exist but the architecture directory holds exactly one
///   matching binary, that file is used.
pub fn resolve_vst3_binary(path: &Path) -> Result<PathBuf> {
    if path.is_file() {
        return canonical_file(path);
    }
    if !path.exists() {
        return Err(HostError::PathNotFound(path.to_path_buf()));
    }
    if !path.is_dir() {
        return Err(HostError::InvalidBundle {
            path: path.to_path_buf(),
            detail: "path is neither a file nor a directory".into(),
        });
    }

    let is_bundle_name = path
        .extension()
        .map(|ext| ext.to_string_lossy().eq_ignore_ascii_case("vst3"))
        .unwrap_or(false);
    if !is_bundle_name {
        return Err(HostError::InvalidBundle {
            path: path.to_path_buf(),
            detail: "directory is not named *.vst3".into(),
        });
    }

    let arch_dir = path.join("Contents").join(VST3_ARCH_DIR);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let expected = arch_dir.join(format!("{stem}.{VST3_BINARY_EXTENSION}"));
    if expected.is_file() {
        return canonical_file(&expected);
    }

    // Fallback: accept a single matching binary whose name differs from the bundle directory name.
    if let Ok(entries) = std::fs::read_dir(&arch_dir) {
        let mut candidates: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|candidate| {
                candidate.is_file()
                    && candidate
                        .extension()
                        .map(|ext| {
                            ext.to_string_lossy()
                                .eq_ignore_ascii_case(VST3_BINARY_EXTENSION)
                        })
                        .unwrap_or(false)
            })
            .collect();
        candidates.sort();
        if candidates.len() == 1 {
            return canonical_file(&candidates[0]);
        }
        if candidates.len() > 1 {
            return Err(HostError::InvalidBundle {
                path: path.to_path_buf(),
                detail: format!(
                    "multiple *.{VST3_BINARY_EXTENSION} binaries in '{}' and none matches '{stem}.{VST3_BINARY_EXTENSION}'",
                    arch_dir.display()
                ),
            });
        }
    }

    Err(HostError::InvalidBundle {
        path: path.to_path_buf(),
        detail: format!("expected binary '{}' was not found", expected.display()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    /// Small temporary directory that removes itself on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "together-host-core-test-{}-{label}-{n}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp dir");
            TempDir(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn make_bundle(root: &Path, bundle_name: &str, binary_name: &str) -> PathBuf {
        let bundle = root.join(bundle_name);
        let arch_dir = bundle.join("Contents").join(VST3_ARCH_DIR);
        std::fs::create_dir_all(&arch_dir).expect("create bundle dirs");
        let binary = arch_dir.join(binary_name);
        std::fs::write(&binary, b"not-a-real-dll").expect("write dummy binary");
        binary
    }

    #[test]
    fn resolves_bundle_to_inner_binary() {
        let tmp = TempDir::new("bundle");
        let binary = make_bundle(
            tmp.path(),
            "Gain.vst3",
            &format!("Gain.{VST3_BINARY_EXTENSION}"),
        );
        let resolved = resolve_vst3_binary(&tmp.path().join("Gain.vst3")).expect("resolve bundle");
        assert_eq!(resolved, canonical_file(&binary).unwrap());
    }

    #[test]
    fn resolves_direct_binary_file() {
        let tmp = TempDir::new("direct");
        let binary = make_bundle(
            tmp.path(),
            "Gain.vst3",
            &format!("Gain.{VST3_BINARY_EXTENSION}"),
        );
        let resolved = resolve_vst3_binary(&binary).expect("resolve direct file");
        assert_eq!(resolved, canonical_file(&binary).unwrap());
    }

    #[test]
    fn reports_missing_inner_binary() {
        let tmp = TempDir::new("missing-inner");
        let bundle = tmp.path().join("Empty.vst3");
        std::fs::create_dir_all(bundle.join("Contents").join(VST3_ARCH_DIR)).unwrap();
        let err = resolve_vst3_binary(&bundle).expect_err("expected invalid bundle");
        assert!(matches!(err, HostError::InvalidBundle { .. }), "{err}");
    }

    #[test]
    fn reports_missing_path() {
        let tmp = TempDir::new("missing");
        let missing = tmp.path().join("Nope.vst3");
        let err = resolve_vst3_binary(&missing).expect_err("expected path not found");
        assert!(matches!(err, HostError::PathNotFound(_)), "{err}");
    }

    #[test]
    fn rejects_non_vst3_directory() {
        let tmp = TempDir::new("not-bundle");
        let dir = tmp.path().join("SomeDir");
        std::fs::create_dir_all(&dir).unwrap();
        let err = resolve_vst3_binary(&dir).expect_err("expected invalid bundle");
        assert!(matches!(err, HostError::InvalidBundle { .. }), "{err}");
    }
}
