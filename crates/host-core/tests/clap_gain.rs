//! Integration tests of the CLAP backend using the locally built nih-plug `gain` example
//! (`target/bundled/gain.clap`, produced by `cargo xtask bundle ... --release`).
//!
//! The tests are skipped (with a message) when the plugin has not been built yet.

#![cfg(feature = "clap")]

use std::path::{Path, PathBuf};

use host_core::{
    list_clap_classes, AudioInputBus, AudioOutputBus, ClapInstance, ParamChange, PluginFormat,
    PluginInstance, ProcessBuffers,
};

fn gain_clap() -> Option<PathBuf> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join("bundled")
        .join("gain.clap");
    if path.exists() {
        Some(path)
    } else {
        eprintln!("skipping CLAP integration test: '{}' not built", path.display());
        None
    }
}

const BLOCK: usize = 256;

struct IoBuffers {
    in_l: Vec<f32>,
    in_r: Vec<f32>,
    out_l: Vec<f32>,
    out_r: Vec<f32>,
    midi_out: Vec<host_core::MidiEvent>,
}

impl IoBuffers {
    fn new() -> Self {
        Self {
            in_l: vec![0.0; BLOCK],
            in_r: vec![0.0; BLOCK],
            out_l: vec![0.0; BLOCK],
            out_r: vec![0.0; BLOCK],
            midi_out: Vec::new(),
        }
    }

    fn fill_sine(&mut self, start_index: u64) {
        let amplitude = 0.5f64;
        for index in 0..BLOCK {
            let n = start_index + index as u64;
            let sample =
                (std::f64::consts::TAU * 1000.0 * n as f64 / 48_000.0).sin() * amplitude;
            self.in_l[index] = sample as f32;
            self.in_r[index] = sample as f32;
        }
        self.out_l.fill(0.0);
        self.out_r.fill(0.0);
    }

    fn process(&mut self, plugin: &mut dyn PluginInstance) {
        self.process_with_changes(plugin, &[]);
    }

    fn process_with_changes(&mut self, plugin: &mut dyn PluginInstance, changes: &[ParamChange]) {
        let input_channels: [&[f32]; 2] = [&self.in_l, &self.in_r];
        let inputs = [AudioInputBus {
            channels: &input_channels,
        }];
        let mut output_channels: [&mut [f32]; 2] = [&mut self.out_l, &mut self.out_r];
        let mut outputs = [AudioOutputBus {
            channels: &mut output_channels,
        }];
        let mut buffers = ProcessBuffers {
            num_samples: BLOCK,
            inputs: &inputs,
            outputs: &mut outputs,
            midi_in: &[],
            midi_out: &mut self.midi_out,
            param_changes: changes,
            transport: Default::default(),
        };
        plugin.process(&mut buffers).expect("process block");
    }
}

#[test]
fn lists_gain_classes() {
    let Some(path) = gain_clap() else {
        return;
    };
    let classes = list_clap_classes(&path).expect("list classes");
    let gain = classes.iter().find(|class| class.name == "Gain").expect("Gain class");
    assert_eq!(gain.id, "com.moist-plugins-gmbh.gain");
    assert_eq!(gain.vendor, "Moist Plugins GmbH");
    assert!(gain.features.iter().any(|feature| feature == "audio-effect"));
    assert!(!gain.is_instrument());
}

#[test]
fn loads_clap_plugin_selected_by_id() {
    let Some(path) = gain_clap() else {
        return;
    };
    let classes = list_clap_classes(&path).expect("list classes");
    let gain = classes
        .iter()
        .find(|class| class.id == "com.moist-plugins-gmbh.gain")
        .expect("Gain class");
    let plugin = ClapInstance::load_with_id(&path, &gain.id).expect("load gain by id");
    assert_eq!(plugin.info().name, "Gain");
    assert_eq!(plugin.info().plugin_id, gain.id);
    drop(plugin);
    let err = match ClapInstance::load_with_id(&path, "com.example.missing") {
        Ok(_) => panic!("unknown CLAP id must fail"),
        Err(err) => err,
    };
    assert!(
        err.to_string().contains("not found"),
        "unknown CLAP id error should be explicit: {err}"
    );
}

#[test]
fn gain_parameter_state_and_processing() {
    let Some(path) = gain_clap() else {
        return;
    };
    let mut plugin = ClapInstance::load(&path).expect("load gain");
    assert_eq!(plugin.info().name, "Gain");
    assert_eq!(plugin.info().format, PluginFormat::Clap);
    assert_eq!(plugin.audio_input_buses().len(), 1);
    assert_eq!(plugin.audio_input_buses()[0].channel_count, 2);
    assert_eq!(plugin.audio_output_buses().len(), 1);
    assert_eq!(plugin.audio_output_buses()[0].channel_count, 2);
    assert_eq!(plugin.latency_samples(), 0);

    let gain_info = (0..plugin.parameter_count())
        .map(|index| plugin.parameter_info(index).expect("parameter info"))
        .find(|info| info.title == "Gain")
        .expect("Gain parameter");
    assert!(plugin.parameter_count() >= 5);

    plugin.set_parameter(gain_info.id, 0.75).expect("set gain");
    assert!((plugin.parameter_value(gain_info.id).unwrap() - 0.75).abs() < 1e-9);
    let plain = plugin
        .parameter_normalized_to_plain(gain_info.id, 0.75)
        .expect("normalized to plain");
    // CLAP exposes plain values: nih-plug's CLAP wrapper treats continuous parameters as
    // `[0, 1]` plain values, so plain == normalized here. The linear gain for normalized 0.75 is
    // the same as for gain.vst3 (+17.46 dB).
    assert!((plain - 0.75).abs() < 1e-9);
    let display = plugin
        .parameter_display(gain_info.id, 0.75)
        .expect("parameter display");
    assert!(display.contains("17.46"), "unexpected display string '{display}'");

    // State round-trip: change the parameter, restore the captured state.
    let state = plugin.state().expect("get state");
    assert!(!state.is_empty(), "state blob should not be empty");
    plugin.set_parameter(gain_info.id, 0.25).expect("set gain 0.25");
    assert!((plugin.parameter_value(gain_info.id).unwrap() - 0.25).abs() < 1e-9);
    plugin.set_state(&state).expect("restore state");
    assert!(
        (plugin.parameter_value(gain_info.id).unwrap() - 0.75).abs() < 1e-6,
        "state restore should bring the gain back to 0.75"
    );

    plugin.configure(48_000.0, BLOCK).expect("configure");
    plugin.start().expect("start");

    let mut io = IoBuffers::new();
    io.fill_sine(0);
    io.process(&mut plugin);

    let mut max_error = 0.0f32;
    let expected_gain = 7.468_619f32;
    for index in 0..BLOCK {
        let expected = io.in_l[index] * expected_gain;
        max_error = max_error.max((io.out_l[index] - expected).abs());
        max_error = max_error.max((io.out_r[index] - expected).abs());
    }
    assert!(
        max_error < 1e-4,
        "output should be input * {expected_gain} (max error {max_error}, output peak {} / input peak {})",
        io.out_l.iter().fold(0.0f32, |a, &b| a.max(b.abs())),
        io.in_l.iter().fold(0.0f32, |a, &b| a.max(b.abs()))
    );
    assert!(io.out_l.iter().any(|&sample| sample.abs() > 0.01));

    plugin.stop();
    // Idempotent stop and methods after stop return an error rather than crashing.
    plugin.stop();
    assert!(plugin.parameter_value(gain_info.id).is_err());
}

#[test]
fn gain_applies_input_parameter_changes_during_audio_blocks() {
    let Some(path) = gain_clap() else {
        return;
    };
    let mut plugin = ClapInstance::load(&path).expect("load gain");
    let gain_info = (0..plugin.parameter_count())
        .map(|index| plugin.parameter_info(index).expect("parameter info"))
        .find(|info| info.title == "Gain")
        .expect("Gain parameter");

    // Start at the default (0.5 normalized = 1.0x gain).
    plugin.configure(48_000.0, BLOCK).expect("configure");
    plugin.start().expect("start");

    let mut io = IoBuffers::new();
    io.fill_sine(0);
    io.process(&mut plugin);
    let expected_gain = 7.468_619f32;

    let changes = [ParamChange {
        id: gain_info.id,
        normalized: 0.75,
        sample_offset: 0,
    }];
    io.fill_sine(BLOCK as u64);
    io.process_with_changes(&mut plugin, &changes);
    let updated = plugin.parameter_value(gain_info.id).expect("parameter value");
    assert!(
        (updated - 0.75).abs() < 1e-6,
        "plugin should report the new value, got {updated}"
    );

    // Let the 50 ms smoother settle over more than 50 ms of audio.
    for block in 2..20u64 {
        io.fill_sine(block * BLOCK as u64);
        io.process(&mut plugin);
    }
    let mut max_error = 0.0f32;
    for index in 0..BLOCK {
        let expected = io.in_l[index] * expected_gain;
        max_error = max_error.max((io.out_l[index] - expected).abs());
        max_error = max_error.max((io.out_r[index] - expected).abs());
    }
    assert!(
        max_error < 5e-4,
        "after smoothing the gain should be {expected_gain} (max error {max_error})"
    );

    plugin.stop();
}

#[test]
fn repeated_load_process_and_unload_does_not_crash() {
    let Some(path) = gain_clap() else {
        return;
    };
    for cycle in 0..5 {
        let mut plugin = ClapInstance::load(&path).expect("load gain");
        plugin.configure(48_000.0, BLOCK).expect("configure");
        plugin.start().expect("start");
        let mut io = IoBuffers::new();
        io.fill_sine(cycle as u64 * BLOCK as u64);
        io.process(&mut plugin);
        assert!(io.out_l.iter().any(|&sample| sample.abs() > 0.01));
        plugin.stop();
        drop(plugin);
    }
}
