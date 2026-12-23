//! Shared audio/MIDI settings for the standalone application.
//!
//! The standalone backend (vendored nih-plug) registers a [`StandaloneController`] at startup.
//! The plugin UI queries it from the Settings tab to list output engines, devices and MIDI ports
//! and to request setting changes. The VST3/CLAP builds never register a controller, so the
//! standalone section stays hidden there.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Deserializer, Serialize};

/// Audio output API used by the standalone engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum AudioEngine {
    /// Windows Audio Session API (shared mode with system format conversion).
    #[cfg_attr(target_os = "windows", default)]
    Wasapi,
    /// Steinberg ASIO driver (Windows only).
    Asio,
    /// Advanced Linux Sound Architecture.
    #[cfg_attr(not(target_os = "windows"), default)]
    Alsa,
}

impl AudioEngine {
    /// Engines offered on the current platform, in display order.
    pub const fn available() -> &'static [AudioEngine] {
        #[cfg(target_os = "windows")]
        {
            &[AudioEngine::Wasapi, AudioEngine::Asio]
        }
        #[cfg(not(target_os = "windows"))]
        {
            &[AudioEngine::Alsa]
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            AudioEngine::Wasapi => "WASAPI",
            AudioEngine::Asio => "ASIO",
            AudioEngine::Alsa => "ALSA",
        }
    }
}

/// Output sample resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum BitDepth {
    Sixteen,
    TwentyFour,
    #[default]
    ThirtyTwo,
}

impl BitDepth {
    pub const ALL: [BitDepth; 3] = [BitDepth::Sixteen, BitDepth::TwentyFour, BitDepth::ThirtyTwo];

    pub const fn bits(self) -> u32 {
        match self {
            BitDepth::Sixteen => 16,
            BitDepth::TwentyFour => 24,
            BitDepth::ThirtyTwo => 32,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            BitDepth::Sixteen => "16-bit",
            BitDepth::TwentyFour => "24-bit",
            BitDepth::ThirtyTwo => "32-bit float",
        }
    }
}

/// Sample rates offered in the Settings view.
pub const SAMPLE_RATES: &[u32] = &[44_100, 48_000, 88_200, 96_000, 176_400, 192_000];

/// Buffer sizes offered in the Settings view.
pub const BUFFER_SIZES: &[u32] = &[64, 128, 256, 512, 1024, 2048];

/// Complete standalone audio/MIDI configuration.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StandaloneAudioSettings {
    pub engine: AudioEngine,
    /// `None` selects the system default output device.
    pub output_device: Option<String>,
    pub sample_rate: u32,
    pub bit_depth: BitDepth,
    pub buffer_size: u32,
    /// Selected MIDI input ports. Every listed device is opened simultaneously.
    pub midi_inputs: Vec<String>,
    /// Selected MIDI output ports. MIDI output is sent to every listed device.
    pub midi_outputs: Vec<String>,
    /// Standalone transport tempo in BPM (`20..=300`, default `120`).
    pub bpm: f32,
}

/// Clamps a BPM value to the supported standalone transport range.
pub fn sanitize_bpm(bpm: f32) -> f32 {
    if bpm.is_finite() {
        bpm.clamp(20.0, 300.0)
    } else {
        120.0
    }
}

fn default_bpm() -> f32 {
    120.0
}

/// Older settings files stored a single `midi_input` / `midi_output` string. The custom
/// deserializer below migrates them to the multi-device vectors.
#[derive(Deserialize)]
#[serde(default)]
struct StandaloneAudioSettingsWire {
    engine: AudioEngine,
    output_device: Option<String>,
    sample_rate: u32,
    bit_depth: BitDepth,
    buffer_size: u32,
    midi_input: Option<String>,
    midi_inputs: Option<Vec<String>>,
    midi_output: Option<String>,
    midi_outputs: Option<Vec<String>>,
    #[serde(default = "default_bpm")]
    bpm: f32,
}

impl Default for StandaloneAudioSettingsWire {
    fn default() -> Self {
        let defaults = StandaloneAudioSettings::default();
        Self {
            engine: defaults.engine,
            output_device: defaults.output_device,
            sample_rate: defaults.sample_rate,
            bit_depth: defaults.bit_depth,
            buffer_size: defaults.buffer_size,
            midi_input: None,
            midi_inputs: None,
            midi_output: None,
            midi_outputs: None,
            bpm: defaults.bpm,
        }
    }
}

impl<'de> Deserialize<'de> for StandaloneAudioSettings {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = StandaloneAudioSettingsWire::deserialize(deserializer)?;
        let midi_inputs = match wire.midi_inputs {
            Some(inputs) if !inputs.is_empty() => inputs,
            _ => wire.midi_input.into_iter().collect(),
        };
        let midi_outputs = match wire.midi_outputs {
            Some(outputs) if !outputs.is_empty() => outputs,
            _ => wire.midi_output.into_iter().collect(),
        };
        Ok(Self {
            engine: wire.engine,
            output_device: wire.output_device,
            sample_rate: wire.sample_rate,
            bit_depth: wire.bit_depth,
            buffer_size: wire.buffer_size,
            midi_inputs: normalize_port_list(midi_inputs),
            midi_outputs: normalize_port_list(midi_outputs),
            bpm: sanitize_bpm(wire.bpm),
        })
    }
}

/// Removes duplicates while preserving the selection order.
pub fn normalize_port_list(ports: Vec<String>) -> Vec<String> {
    let mut normalized = Vec::with_capacity(ports.len());
    for port in ports {
        if !normalized.contains(&port) {
            normalized.push(port);
        }
    }
    normalized
}

/// ASIO SDK rule for `granularity == -1` (mapped to `BufferPreference::Only` by asio-sys):
/// valid buffer sizes start at `min` and double up to `max`. Returns `requested` when it is one
/// of those sizes, otherwise the closest valid size, falling back to `fallback` if the range is
/// unusable. This keeps e.g. 128/256/1024 instead of resetting every driver to its preferred 512.
pub fn choose_power_of_two_buffer_size(
    requested: u32,
    min: u32,
    max: u32,
    fallback: u32,
) -> u32 {
    let min = min.max(1);
    let max = max.max(min);
    let mut best: Option<u32> = None;
    let mut best_distance = u32::MAX;
    let mut size = min;
    loop {
        if size >= min && size <= max {
            let distance = requested.abs_diff(size);
            if distance == 0 {
                return size;
            }
            if distance < best_distance {
                best_distance = distance;
                best = Some(size);
            }
        }
        if size > max / 2 {
            break;
        }
        size = size.saturating_mul(2);
    }
    best.unwrap_or_else(|| fallback.max(1))
}

impl Default for StandaloneAudioSettings {
    fn default() -> Self {
        Self {
            engine: AudioEngine::default(),
            output_device: None,
            sample_rate: 48_000,
            bit_depth: BitDepth::default(),
            buffer_size: 512,
            midi_inputs: Vec::new(),
            midi_outputs: Vec::new(),
            bpm: 120.0,
        }
    }
}

/// Output devices known for one engine.
#[derive(Debug, Clone, Default)]
pub struct EngineDeviceList {
    pub engine: Option<AudioEngine>,
    pub names: Vec<String>,
    pub error: Option<String>,
}

/// Current state published by the standalone backend for the Settings view.
#[derive(Debug, Clone, Default)]
pub struct StandaloneSnapshot {
    /// Settings currently driving audio output (last successfully applied configuration).
    pub active: StandaloneAudioSettings,
    /// Last settings requested by the UI.
    pub requested: StandaloneAudioSettings,
    /// True while an apply request is being processed.
    pub pending: bool,
    /// True when an output stream is running with `active`.
    pub running: bool,
    /// Last audio apply error (cleared on the next successful apply).
    pub error: Option<String>,
    /// Non-fatal message (for example a missing MIDI port or a device fallback).
    pub notice: Option<String>,
    /// Output device names for each engine.
    pub device_lists: Vec<EngineDeviceList>,
    /// Available MIDI input ports.
    pub midi_inputs: Vec<String>,
    /// Available MIDI output ports.
    pub midi_outputs: Vec<String>,
    /// Monotonic revision increased on every published change.
    pub revision: u64,
}

impl StandaloneSnapshot {
    /// Device names for `engine`.
    pub fn devices_for(&self, engine: AudioEngine) -> &[String] {
        self.device_lists
            .iter()
            .find(|list| list.engine == Some(engine))
            .map(|list| list.names.as_slice())
            .unwrap_or(&[])
    }

    /// Error reported while enumerating devices for `engine`.
    pub fn device_error_for(&self, engine: AudioEngine) -> Option<&str> {
        self.device_lists
            .iter()
            .find(|list| list.engine == Some(engine))
            .and_then(|list| list.error.as_deref())
    }

    /// Human readable summary of the running output configuration.
    pub fn active_summary(&self) -> String {
        let mut summary = format!(
            "{} - {} - {} Hz - {} - {} samples - {:.1} BPM",
            self.active.engine.label(),
            self.active
                .output_device
                .as_deref()
                .unwrap_or("Default output"),
            self.active.sample_rate,
            self.active.bit_depth.label(),
            self.active.buffer_size,
            self.active.bpm,
        );
        if !self.running {
            summary.push_str(" (stopped)");
        }
        summary
    }
}

/// Runtime controller implemented by the standalone backend.
pub trait StandaloneController: Send + Sync {
    /// Returns the latest published snapshot. Cheap enough for the UI thread.
    fn snapshot(&self) -> StandaloneSnapshot;
    /// Requests applying `settings`. Progress and errors are published in the snapshot.
    fn apply(&self, settings: StandaloneAudioSettings);
    /// Re-enumerates output and MIDI devices in the background.
    fn refresh_devices(&self);
}

static CONTROLLER: OnceLock<Arc<dyn StandaloneController>> = OnceLock::new();

/// Registers the standalone controller (called once by the standalone backend).
pub fn register_controller(controller: Arc<dyn StandaloneController>) {
    let _ = CONTROLLER.set(controller);
}

/// Returns the registered standalone controller, if this is the standalone app.
pub fn controller() -> Option<Arc<dyn StandaloneController>> {
    CONTROLLER.get().cloned()
}

/// Directory holding the standalone settings file (same folder as the other app data).
pub fn settings_dir() -> PathBuf {
    #[cfg(windows)]
    let root = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(|profile| PathBuf::from(profile).join("AppData").join("Roaming"))
        })
        .unwrap_or_else(std::env::temp_dir);
    #[cfg(not(windows))]
    let root = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(std::env::temp_dir);
    root.join("AllTogetherPlugin")
}

/// Path of the persisted standalone audio/MIDI settings file.
pub fn settings_file_path() -> PathBuf {
    settings_dir().join("standalone-audio-settings.json")
}

/// Loads the persisted settings. Returns `None` when the file is missing or invalid.
pub fn load_saved_settings() -> Option<StandaloneAudioSettings> {
    let path = settings_file_path();
    let data = std::fs::read_to_string(&path).ok()?;
    serde_json::from_str(&data).ok()
}

/// Persists `settings` to the settings file (best effort, atomic rename).
pub fn save_settings(settings: &StandaloneAudioSettings) -> Result<(), String> {
    let path = settings_file_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("could not create '{}': {err}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(settings)
        .map_err(|err| format!("could not serialize settings: {err}"))?;
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, json).map_err(|err| format!("could not write '{}': {err}", temp.display()))?;
    std::fs::rename(&temp, &path)
        .map_err(|err| format!("could not replace '{}': {err}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_defaults_are_resilient() {
        let settings = StandaloneAudioSettings {
            engine: AudioEngine::Asio,
            output_device: Some("FL Studio ASIO".to_string()),
            sample_rate: 96_000,
            bit_depth: BitDepth::TwentyFour,
            buffer_size: 256,
            midi_inputs: vec!["Keyboard".to_string(), "MPD218".to_string()],
            midi_outputs: vec!["IAC Bus".to_string()],
            bpm: 128.0,
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: StandaloneAudioSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(settings, restored);

        // Missing fields fall back to defaults so older files keep loading.
        let partial: StandaloneAudioSettings =
            serde_json::from_str(r#"{"sample_rate": 44100}"#).unwrap();
        assert_eq!(partial.sample_rate, 44_100);
        assert_eq!(partial.bit_depth, BitDepth::default());
        assert_eq!(partial.buffer_size, StandaloneAudioSettings::default().buffer_size);
        assert!(partial.midi_inputs.is_empty());
        assert!(partial.midi_outputs.is_empty());
        assert_eq!(partial.bpm, 120.0);
        assert_eq!(sanitize_bpm(f32::NAN), 120.0);
        assert_eq!(sanitize_bpm(5.0), 20.0);
        assert_eq!(sanitize_bpm(400.0), 300.0);
        let custom_bpm: StandaloneAudioSettings =
            serde_json::from_str(r#"{"bpm": 137.5}"#).unwrap();
        assert_eq!(custom_bpm.bpm, 137.5);

        // Legacy single-device fields migrate to the multi-device lists.
        let legacy: StandaloneAudioSettings = serde_json::from_str(
            r#"{"midi_input":"MPD218","midi_output":"LoopBe1"}"#,
        )
        .unwrap();
        assert_eq!(legacy.midi_inputs, vec!["MPD218"]);
        assert_eq!(legacy.midi_outputs, vec!["LoopBe1"]);

        // Duplicate selections are collapsed on load.
        let duplicates: StandaloneAudioSettings = serde_json::from_str(
            r#"{"midi_inputs":["A","B","A"]}"#,
        )
        .unwrap();
        assert_eq!(duplicates.midi_inputs, vec!["A", "B"]);
    }

    #[test]
    fn asio_power_of_two_buffer_sizes_are_honoured() {
        // Typical driver range: min=16, max=2048, preferred=512, granularity=-1.
        for size in [64, 128, 256, 512, 1024, 2048] {
            assert_eq!(choose_power_of_two_buffer_size(size, 16, 2048, 512), size);
        }
        // min=64 still accepts 64..2048.
        for size in [64, 128, 256, 1024, 2048] {
            assert_eq!(choose_power_of_two_buffer_size(size, 64, 2048, 512), size);
        }
        // Below the minimum falls back to the minimum power-of-two size.
        assert_eq!(choose_power_of_two_buffer_size(32, 64, 2048, 512), 64);
        // Non power-of-two requests round to the nearest valid size.
        assert_eq!(choose_power_of_two_buffer_size(300, 64, 2048, 512), 256);
        assert_eq!(choose_power_of_two_buffer_size(400, 64, 2048, 512), 512);
        // Degenerate range still returns a safe value.
        assert_eq!(choose_power_of_two_buffer_size(128, 0, 0, 512), 1);
    }

    #[test]
    fn snapshot_reports_running_summary() {
        let snapshot = StandaloneSnapshot {
            active: StandaloneAudioSettings {
                engine: AudioEngine::Asio,
                output_device: Some("FL Studio ASIO".to_string()),
                sample_rate: 48_000,
                bit_depth: BitDepth::TwentyFour,
                buffer_size: 256,
                ..Default::default()
            },
            running: true,
            ..Default::default()
        };
        let summary = snapshot.active_summary();
        assert!(summary.contains("ASIO"));
        assert!(summary.contains("FL Studio ASIO"));
        assert!(summary.contains("48000 Hz"));
        assert!(summary.contains("24-bit"));
        assert!(summary.contains("256 samples"));
        assert!(summary.contains("120.0 BPM"));
    }
}
