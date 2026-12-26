//! Regression test for loading several host-plugin VST3 modules in the same process.
//!
//! The instrument and FX VST3 bundles are separate DLLs. Each embeds nih-plug, so each has its own
//! static state. Loading the FX module alongside instrument instances used to collide on a Win32
//! hidden-window class name and abort inside `RegisterClassExA`, taking the DAW down with it.

#![cfg(feature = "vst3")]

use std::path::{Path, PathBuf};

use host_core::load_plugin;

fn bundled(name: &str) -> Option<PathBuf> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join("bundled")
        .join(name);
    if path.exists() {
        Some(path)
    } else {
        eprintln!(
            "skipping multi-instance VST3 test: '{}' not built",
            path.display()
        );
        None
    }
}

#[test]
fn instrument_and_fx_vst3_modules_coexist_in_one_process() {
    let Some(instrument_path) = bundled("AllTogetherPlugin.vst3") else {
        return;
    };
    let Some(fx_path) = bundled("AllTogetherPluginFX.vst3") else {
        return;
    };

    let instrument_a = load_plugin(&instrument_path).expect("load first instrument instance");
    let instrument_b = load_plugin(&instrument_path).expect("load second instrument instance");
    let fx = load_plugin(&fx_path).expect("load FX instance alongside instruments");

    assert_eq!(instrument_a.info().name, "AllTogetherPlugin");
    assert_eq!(instrument_b.info().name, "AllTogetherPlugin");
    assert_eq!(fx.info().name, "AllTogetherPlugin FX");
    assert_ne!(instrument_a.info().plugin_id, fx.info().plugin_id);

    // Unloading and reloading the second module must also cleanly release its Win32 window class.
    drop(fx);
    let fx_reloaded = load_plugin(&fx_path).expect("reload FX instance");
    assert_eq!(fx_reloaded.info().name, "AllTogetherPlugin FX");

    drop(fx_reloaded);
    drop(instrument_b);
    drop(instrument_a);
}
