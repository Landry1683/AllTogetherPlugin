//! Standalone plugin scanner child process.
//!
//! Usage: `together-plugin-scan --plugin <path.vst3|path.clap> [--output <result.json>]`
//!
//! Scans exactly one plugin module and writes the JSON metadata list to `--output` (or stdout).
//! The host runs this binary once per plugin with a timeout, so a crash or hang only affects this
//! short-lived process.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use host_core::i18n::tr;
use host_core::tr_fmt;
use host_core::{list_clap_classes, list_vst3_classes, plugin_format_from_path, PluginFormat};
use plugin_scan::{classify_clap_features, classify_vst3_subcategories, ScannedPlugin};

fn main() -> ExitCode {
    #[cfg(windows)]
    {
        // Never show a modal Windows crash dialog if a plugin crashes during DLL load or factory
        // enumeration; the parent process detects the non-zero exit code instead.
        use windows::Win32::System::Diagnostics::Debug::{
            SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
        };
        let mode = windows::Win32::System::Diagnostics::Debug::THREAD_ERROR_MODE(
            SEM_FAILCRITICALERRORS.0 | SEM_NOGPFAULTERRORBOX.0,
        );
        // SAFETY: SetErrorMode only changes the current process's error mode.
        unsafe {
            SetErrorMode(mode);
        }
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let (plugin_path, output_path) = parse_args()?;
    let plugins = scan_plugin(&plugin_path)?;
    let json = serde_json::to_vec_pretty(&plugins)
        .map_err(|err| tr_fmt!("could not serialize result: {err}", "sérialisation du résultat impossible : {err}"))?;
    if let Some(output_path) = output_path {
        if let Some(parent) = output_path.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                tr_fmt!(
                    "could not create folder '{}': {err}", "création du dossier '{}' impossible : {err}",
                    parent.display()
                )
            })?;
        }
        fs::write(&output_path, &json).map_err(|err| {
            tr_fmt!(
                "could not write result '{}': {err}", "écriture du résultat '{}' impossible : {err}",
                output_path.display()
            )
        })?;
    } else {
        println!("{}", String::from_utf8_lossy(&json));
    }
    Ok(())
}

fn parse_args() -> Result<(PathBuf, Option<PathBuf>), String> {
    let mut args = std::env::args_os().skip(1);
    let mut plugin: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        if arg == "--plugin" {
            let value = args
                .next()
                .ok_or_else(|| tr("missing argument after --plugin", "argument manquant après --plugin").to_string())?;
            plugin = Some(PathBuf::from(value));
        } else if arg == "--output" {
            let value = args
                .next()
                .ok_or_else(|| tr("missing argument after --output", "argument manquant après --output").to_string())?;
            output = Some(PathBuf::from(value));
        } else if arg == "--help" || arg == "-h" {
            println!(
                "{}",
                tr(
                    "together-plugin-scan --plugin <path.vst3|path.clap> [--output <result.json>]",
                    "together-plugin-scan --plugin <chemin.vst3|chemin.clap> [--output <resultat.json>]"
                )
            );
            std::process::exit(0);
        } else {
            return Err(tr_fmt!(
                "unknown argument: {} (use --plugin <path> [--output <file>])", "argument inconnu : {} (utilisez --plugin <chemin> [--output <fichier>])",
                arg.to_string_lossy()
            ));
        }
    }
    let plugin = plugin.ok_or_else(|| tr("--plugin <path> is required", "--plugin <chemin> est requis").to_string())?;
    Ok((plugin, output))
}

fn non_empty_or(value: String, fallback: &str) -> String {
    if value.trim().is_empty() {
        fallback.to_string()
    } else {
        value
    }
}

fn scan_plugin(path: &Path) -> Result<Vec<ScannedPlugin>, String> {
    if !path.exists() {
        return Err(tr_fmt!("path not found: '{}'", "chemin introuvable : '{}'", path.display()));
    }
    let format = plugin_format_from_path(path).ok_or_else(|| {
        tr_fmt!(
            "unknown plugin format for '{}' (expected .vst3 or .clap)", "format de plugin inconnu pour '{}' (attendu .vst3 ou .clap)",
            path.display()
        )
    })?;
    let fallback_name = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let display_path = path.display().to_string();
    let mut plugins = Vec::new();
    match format {
        PluginFormat::Vst3 => {
            let classes = list_vst3_classes(path).map_err(|err| err.to_string())?;
            if classes.is_empty() {
                // Empty shell (for example a Waves WaveShell whose plugins are installed in
                // another shell version): nothing to expose, not a scan failure.
                return Ok(Vec::new());
            }
            for class in classes.into_iter().filter(|class| class.is_audio_module()) {
                let plugin_id = class.cid_hex();
                plugins.push(ScannedPlugin {
                    name: non_empty_or(class.name, &fallback_name),
                    vendor: class.vendor,
                    version: class.version,
                    format: "VST3".to_string(),
                    path: display_path.clone(),
                    plugin_id,
                    category: classify_vst3_subcategories(&class.sub_categories),
                });
            }
            if plugins.is_empty() {
                return Err(tr("no VST3 Audio Module class found in this module", "aucune classe Audio Module VST3 trouvée dans ce module").to_string());
            }
        }
        PluginFormat::Clap => {
            let classes = list_clap_classes(path).map_err(|err| err.to_string())?;
            for class in classes {
                if class.id.trim().is_empty() {
                    continue;
                }
                plugins.push(ScannedPlugin {
                    name: non_empty_or(class.name, &fallback_name),
                    vendor: class.vendor,
                    version: class.version,
                    format: "CLAP".to_string(),
                    path: display_path.clone(),
                    plugin_id: class.id,
                    category: classify_clap_features(&class.features),
                });
            }
            if plugins.is_empty() {
                return Err(tr("no valid CLAP plugin exposed by this file", "aucun plugin CLAP valide exposé par ce fichier").to_string());
            }
        }
    }
    Ok(plugins)
}
