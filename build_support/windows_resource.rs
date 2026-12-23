//! Shared Windows resource embedding for the standalone executable and the VST3/CLAP plugin.
//!
//! Build scripts include this file and call [`embed_logo_and_version`] so the Windows PE files
//! carry the AllTogetherPlugin icon (resource ID 1) and version metadata. On non-Windows targets
//! the function is a no-op.

use std::env;
use std::fs;
use std::path::PathBuf;

/// Kind of PE artifact receiving the resource (drives `VERSIONINFO` `FILETYPE` and the link arg
/// used by `embed-resource`).
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub enum ResourceKind {
    /// Standalone executable (`AllTogetherPlugin.exe`).
    Executable,
    /// Plugin library (`AllTogetherPlugin.vst3` / `.clap` DLL).
    Cdylib,
}

/// Embeds the multi-resolution icon from `assets/AllTogetherPlugin.ico` and a `VERSIONINFO`
/// resource carrying the crate version into the built artifact.
pub fn embed_logo_and_version(
    kind: ResourceKind,
    file_description: &str,
    original_filename: &str,
) {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../build_support/windows_resource.rs");
    println!("cargo:rerun-if-changed=../assets/AllTogetherPlugin.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let icon_source = manifest_dir
        .join("..")
        .join("assets")
        .join("AllTogetherPlugin.ico");
    let icon_copy = out_dir.join("AllTogetherPlugin.ico");
    fs::copy(&icon_source, &icon_copy).unwrap_or_else(|error| {
        panic!(
            "failed to copy icon '{}' to '{}': {error}",
            icon_source.display(),
            icon_copy.display()
        )
    });

    let version = env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let components: Vec<u32> = version
        .split('.')
        .map(|part| {
            part.chars()
                .take_while(|ch| ch.is_ascii_digit())
                .collect::<String>()
                .parse()
                .unwrap_or(0)
        })
        .collect();
    let major = components.first().copied().unwrap_or(0);
    let minor = components.get(1).copied().unwrap_or(0);
    let patch = components.get(2).copied().unwrap_or(0);
    let file_type = match kind {
        ResourceKind::Executable => "0x1L",
        ResourceKind::Cdylib => "0x2L",
    };

    let resource_script = format!(
        "1 ICON \"AllTogetherPlugin.ico\"\n\
         \n\
         1 VERSIONINFO\n\
         FILEVERSION {major},{minor},{patch},0\n\
         PRODUCTVERSION {major},{minor},{patch},0\n\
         FILEFLAGSMASK 0x3fL\n\
         FILEFLAGS 0x0L\n\
         FILEOS 0x40004L\n\
         FILETYPE {file_type}\n\
         FILESUBTYPE 0x0L\n\
         BEGIN\n\
             BLOCK \"StringFileInfo\"\n\
             BEGIN\n\
                 BLOCK \"040904b0\"\n\
                 BEGIN\n\
                     VALUE \"CompanyName\", \"Together\"\n\
                     VALUE \"FileDescription\", \"{file_description}\"\n\
                     VALUE \"FileVersion\", \"{version}\"\n\
                     VALUE \"InternalName\", \"AllTogetherPlugin\"\n\
                     VALUE \"LegalCopyright\", \"ISC License\"\n\
                     VALUE \"OriginalFilename\", \"{original_filename}\"\n\
                     VALUE \"ProductName\", \"AllTogetherPlugin\"\n\
                     VALUE \"ProductVersion\", \"{version}\"\n\
                 END\n\
             END\n\
             BLOCK \"VarFileInfo\"\n\
             BEGIN\n\
                 VALUE \"Translation\", 0x0409, 1200\n\
             END\n\
         END\n"
    );
    let script_path = out_dir.join("AllTogetherPlugin.rc");
    fs::write(&script_path, resource_script)
        .unwrap_or_else(|error| panic!("failed to write '{}': {error}", script_path.display()));

    let result = match kind {
        ResourceKind::Executable => embed_resource::compile(&script_path, embed_resource::NONE),
        ResourceKind::Cdylib => {
            embed_resource::compile_for_cdylib(&script_path, embed_resource::NONE)
        }
    };
    if let Err(error) = result.manifest_optional() {
        panic!("failed to embed Windows resources: {error}");
    }
}
