//! Shared audio/MIDI settings for the standalone application.
//!
//! The standalone backend (vendored nih-plug) registers a [`StandaloneController`] at startup.
//! The plugin UI queries it from the Settings tab to list output engines, devices and MIDI ports
//! and to request setting changes. The VST3/CLAP builds never register a controller, so the
//! standalone section stays hidden there.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};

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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StandaloneAudioSettings {
    pub engine: AudioEngine,
    /// `None` selects the system default output device.
    pub output_device: Option<String>,
    pub sample_rate: u32,
    pub bit_depth: BitDepth,
    pub buffer_size: u32,
    /// `None` means no MIDI input is connected.
    pub midi_input: Option<String>,
    /// `None` means no MIDI output is opened.
    pub midi_output: Option<String>,
}

impl Default for StandaloneAudioSettings {
    fn default() -> Self {
        Self {
            engine: AudioEngine::default(),
            output_device: None,
            sample_rate: 48_000,
            bit_depth: BitDepth::default(),
            buffer_size: 512,
            midi_input: None,
            midi_output: None,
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
            "{} - {} - {} Hz - {} - {} samples",
            self.active.engine.label(),
            self.active
                .output_device
                .as_deref()
                .unwrap_or("Default output"),
            self.active.sample_rate,
            self.active.bit_depth.label(),
            self.active.buffer_size,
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
            midi_input: Some("Keyboard".to_string()),
            midi_output: None,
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
    }
}
