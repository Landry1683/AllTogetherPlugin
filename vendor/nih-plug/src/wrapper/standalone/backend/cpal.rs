//! Runtime-configurable CPAL audio + midir MIDI backend for the AllTogetherPlugin standalone app.
//!
//! Compared to the upstream nih-plug backend this version supports:
//! - selecting the output engine (WASAPI or ASIO on Windows, ALSA on Linux) and output device;
//! - selecting the sample rate, bit depth and buffer size;
//! - selecting MIDI input and output ports at runtime;
//! - switching any of the above from the UI through [`standalone_control::StandaloneController`]
//!   without restarting the application.
//!
//! Audio blocks are always processed in preallocated buffers; the data callback never allocates,
//! locks or logs. Streams are rebuilt on the backend control loop after the previous stream has
//! been dropped, so the control operations never run concurrently with the audio callback.

use std::borrow::Borrow;
use std::cell::UnsafeCell;
use std::num::NonZeroU32;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use crossbeam::channel::{self, Receiver, RecvTimeoutError, Sender};
use midir::{MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use parking_lot::Mutex;
use standalone_control::{
    AudioEngine, BitDepth, EngineDeviceList, StandaloneAudioSettings, StandaloneController,
    StandaloneSnapshot,
};

use super::super::config::{BackendType, WrapperConfig};
use super::Backend;
use crate::midi::MidiResult;
use crate::prelude::{
    AudioIOLayout, AuxiliaryBuffers, Buffer, MidiConfig, NoteEvent, Plugin, PluginNoteEvent,
    Transport,
};
use crate::wrapper::util::buffer_management::{BufferManager, ChannelPointers};

const MIDI_EVENT_QUEUE_CAPACITY: usize = 2048;
/// Maximum number of frames the plugin is prepared to process in a single callback chunk. WASAPI
/// shared mode may deliver more frames than the requested period size; larger callbacks are split.
const MAX_PLUGIN_BLOCK_SIZE: usize = 8192;

/// Internal control events processed by the backend loop. Also used by the stream error callback.
enum BackendEvent {
    Apply(StandaloneAudioSettings),
    RefreshDevices,
    StreamError(String),
    ProcessStopped,
}

/// Commands/messages handled by the dedicated MIDI output worker thread.
enum MidiOutputMessage<P: Plugin> {
    /// Replaces the set of open MIDI output connections (one per selected hardware port).
    SetConnections(Vec<MidiOutputConnection>),
    Event(PluginNoteEvent<P>),
}

/// State shared between the Settings UI and the backend control loop.
struct ControllerState {
    active: StandaloneAudioSettings,
    requested: StandaloneAudioSettings,
    pending: bool,
    running: bool,
    error: Option<String>,
    notice: Option<String>,
    device_lists: Vec<EngineDeviceList>,
    midi_inputs: Vec<String>,
    midi_outputs: Vec<String>,
    revision: u64,
}

struct Controller {
    state: Mutex<ControllerState>,
    events: Sender<BackendEvent>,
    /// Live transport tempo shared with the audio callbacks (f32 bits, atomic, lock-free).
    tempo: Arc<AtomicU32>,
}

impl StandaloneController for Controller {
    fn snapshot(&self) -> StandaloneSnapshot {
        let state = self.state.lock();
        StandaloneSnapshot {
            active: state.active.clone(),
            requested: state.requested.clone(),
            pending: state.pending,
            running: state.running,
            error: state.error.clone(),
            notice: state.notice.clone(),
            device_lists: state.device_lists.clone(),
            midi_inputs: state.midi_inputs.clone(),
            midi_outputs: state.midi_outputs.clone(),
            revision: state.revision,
        }
    }

    fn apply(&self, settings: StandaloneAudioSettings) {
        let mut settings = settings;
        settings.bpm = standalone_control::sanitize_bpm(settings.bpm);
        self.tempo.store(settings.bpm.to_bits(), Ordering::Release);
        {
            let mut state = self.state.lock();
            state.requested = settings.clone();
            state.pending = true;
            state.revision = state.revision.wrapping_add(1);
        }
        let _ = self.events.send(BackendEvent::Apply(settings));
    }

    fn refresh_devices(&self) {
        let _ = self.events.send(BackendEvent::RefreshDevices);
    }
}

impl Controller {
    fn publish_devices(&self, lists: Vec<EngineDeviceList>, midi_inputs: Vec<String>, midi_outputs: Vec<String>) {
        let mut state = self.state.lock();
        state.device_lists = lists;
        state.midi_inputs = midi_inputs;
        state.midi_outputs = midi_outputs;
        state.revision = state.revision.wrapping_add(1);
    }

    fn set_pending_finished(&self, active: StandaloneAudioSettings, running: bool, error: Option<String>) {
        self.tempo.store(active.bpm.to_bits(), Ordering::Release);
        let mut state = self.state.lock();
        state.active = active.clone();
        state.requested = active;
        state.running = running;
        state.pending = false;
        state.error = error;
        state.revision = state.revision.wrapping_add(1);
    }

    /// Publishes a failed apply request while keeping the previous configuration active.
    fn set_apply_failed(
        &self,
        active: StandaloneAudioSettings,
        running: bool,
        error: String,
        notice: Option<String>,
    ) {
        self.tempo.store(active.bpm.to_bits(), Ordering::Release);
        let mut state = self.state.lock();
        state.active = active;
        state.running = running;
        state.pending = false;
        state.error = Some(error);
        state.notice = notice;
        state.revision = state.revision.wrapping_add(1);
    }

    fn set_notice(&self, notice: Option<String>) {
        let mut state = self.state.lock();
        if state.notice != notice {
            state.notice = notice;
            state.revision = state.revision.wrapping_add(1);
        }
    }

    fn set_running(&self, active: StandaloneAudioSettings, running: bool) {
        self.tempo.store(active.bpm.to_bits(), Ordering::Release);
        let mut state = self.state.lock();
        state.active = active;
        state.running = running;
        state.revision = state.revision.wrapping_add(1);
    }

    fn current_active(&self) -> StandaloneAudioSettings {
        self.state.lock().active.clone()
    }
}

/// Holds the wrapper's process callback so it can be called from successive stream callbacks.
struct ProcessCallback<P: Plugin> {
    callback: UnsafeCell<Box<dyn FnMut(&mut Buffer, &mut AuxiliaryBuffers, Transport, &[PluginNoteEvent<P>], &mut Vec<PluginNoteEvent<P>>) -> bool + Send>>,
}

// SAFETY: only one CPAL stream exists at a time and the backend drops the previous stream before
// creating a new one, so the callback is never called concurrently or reentrantly.
unsafe impl<P: Plugin> Send for ProcessCallback<P> {}
unsafe impl<P: Plugin> Sync for ProcessCallback<P> {}

impl<P: Plugin> ProcessCallback<P> {
    fn new(
        callback: impl FnMut(
                &mut Buffer,
                &mut AuxiliaryBuffers,
                Transport,
                &[PluginNoteEvent<P>],
                &mut Vec<PluginNoteEvent<P>>,
            ) -> bool
            + 'static
            + Send,
    ) -> Self {
        Self {
            callback: UnsafeCell::new(Box::new(callback)),
        }
    }

    fn call(
        &self,
        buffer: &mut Buffer,
        aux: &mut AuxiliaryBuffers,
        transport: Transport,
        input: &[PluginNoteEvent<P>],
        output: &mut Vec<PluginNoteEvent<P>>,
    ) -> bool {
        // SAFETY: guaranteed by the `Send`/`Sync` impl above (single active stream callback).
        let callback = unsafe { &mut *self.callback.get() };
        callback(buffer, aux, transport, input, output)
    }
}

/// Send+Sync wrapper for `Vec<*mut f32>` so we can preallocate channel pointer vectors for use with
/// the `BufferManager` API.
struct ChannelPointerVec(Vec<*mut f32>);

unsafe impl Send for ChannelPointerVec {}
unsafe impl Sync for ChannelPointerVec {}

impl ChannelPointerVec {
    fn get(&mut self) -> &mut Vec<*mut f32> {
        &mut self.0
    }
}

/// Active audio output stream, either managed by CPAL (WASAPI/ALSA) or directly by the ASIO SDK.
enum OutputStream {
    Cpal(Stream),
    #[cfg(target_os = "windows")]
    Asio(#[allow(dead_code)] AsioOutput),
}

impl OutputStream {
    fn play(&self) -> Result<(), String> {
        match self {
            OutputStream::Cpal(stream) => stream.play().map_err(|error| error.to_string()),
            #[cfg(target_os = "windows")]
            OutputStream::Asio(_) => Ok(()),
        }
    }
}

/// An active output stream together with the settings it was built for.
struct ActiveStream {
    _stream: OutputStream,
    settings: StandaloneAudioSettings,
}

/// Uses CPAL for audio and midir for MIDI, with runtime reconfiguration from the Settings UI.
pub struct CpalMidir {
    config: WrapperConfig,
    audio_io_layout: AudioIOLayout,
    controller: Arc<Controller>,
    events: Receiver<BackendEvent>,
    reconfigure: Option<Box<dyn Fn(f32, u32) + Send + Sync>>,
    terminate: Arc<AtomicBool>,
}

impl<P: Plugin> Backend<P> for CpalMidir {
    fn run(
        &mut self,
        cb: impl FnMut(
                &mut Buffer,
                &mut AuxiliaryBuffers,
                Transport,
                &[PluginNoteEvent<P>],
                &mut Vec<PluginNoteEvent<P>>,
            ) -> bool
            + 'static
            + Send,
    ) {
        let process = Arc::new(ProcessCallback::<P>::new(cb));
        let (midi_in_tx, midi_in_rx) = channel::bounded::<PluginNoteEvent<P>>(MIDI_EVENT_QUEUE_CAPACITY);
        let (midi_out_tx, midi_out_rx) = channel::bounded::<MidiOutputMessage<P>>(MIDI_EVENT_QUEUE_CAPACITY);

        let midi_out_thread = std::thread::Builder::new()
            .name("alltogether-midi-out".to_string())
            .spawn(move || midi_output_worker::<P>(midi_out_rx))
            .ok();

        // Several MIDI input ports can be opened simultaneously; their events are merged into
        // the same lock-free queue consumed by the audio callback.
        let mut midi_input_connections: Vec<MidiInputConnection<()>> = Vec::new();
        let mut midi_input_requested: Vec<String> = Vec::new();
        let mut midi_output_requested: Vec<String> = Vec::new();

        let mut active_audio: Option<ActiveStream> = None;
        let mut last_good = self.controller.current_active();
        let mut last_initialized_sample_rate = self.config.sample_rate;

        // Apply the initial requested settings before entering the event loop.
        let mut pending_apply: Option<StandaloneAudioSettings> = Some(last_good.clone());

        loop {
            if self.terminate.load(Ordering::Acquire) {
                break;
            }

            if pending_apply.is_none() {
                match self.events.recv_timeout(Duration::from_millis(20)) {
                    Ok(BackendEvent::Apply(settings)) => pending_apply = Some(settings),
                    Ok(BackendEvent::RefreshDevices) => {
                        let (lists, midi_inputs, midi_outputs) = enumerate_devices();
                        self.controller.publish_devices(lists, midi_inputs, midi_outputs);
                    }
                    Ok(BackendEvent::StreamError(error)) => {
                        active_audio = None;
                        self.controller.set_running(last_good.clone(), false);
                        // Try reconnecting the last working configuration after a stream error.
                        pending_apply = Some(last_good.clone());
                        self.controller
                            .set_notice(Some(format!("Audio stream error: {error}")));
                    }
                    Ok(BackendEvent::ProcessStopped) => {
                        active_audio = None;
                        self.controller.set_running(last_good.clone(), false);
                        if !self.terminate.load(Ordering::Acquire) {
                            self.controller.set_notice(Some(
                                "Audio processing stopped because the plugin returned an error."
                                    .to_string(),
                            ));
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }

            // Drain any newer commands so rapid changes only rebuild the stream once, with the
            // latest requested settings.
            while let Ok(event) = self.events.try_recv() {
                match event {
                    BackendEvent::Apply(settings) => pending_apply = Some(settings),
                    BackendEvent::RefreshDevices => {
                        let (lists, midi_inputs, midi_outputs) = enumerate_devices();
                        self.controller.publish_devices(lists, midi_inputs, midi_outputs);
                    }
                    BackendEvent::StreamError(error) => {
                        active_audio = None;
                        self.controller.set_running(last_good.clone(), false);
                        pending_apply = Some(last_good.clone());
                        self.controller
                            .set_notice(Some(format!("Audio stream error: {error}")));
                    }
                    BackendEvent::ProcessStopped => {
                        active_audio = None;
                        self.controller.set_running(last_good.clone(), false);
                        if !self.terminate.load(Ordering::Acquire) {
                            self.controller.set_notice(Some(
                                "Audio processing stopped because the plugin returned an error."
                                    .to_string(),
                            ));
                        }
                    }
                }
            }

            let Some(settings) = pending_apply.take() else {
                continue;
            };

            // MIDI changes do not require rebuilding the audio stream: update them independently.
            let mut midi_notice: Option<String> = None;
            let wanted_inputs = standalone_control::normalize_port_list(settings.midi_inputs.clone());
            if wanted_inputs != midi_input_requested {
                midi_input_requested = wanted_inputs.clone();
                midi_input_connections.clear();
                let mut notices = Vec::new();
                for name in &wanted_inputs {
                    match open_midi_input::<P>(name, midi_in_tx.clone()) {
                        Ok(connection) => midi_input_connections.push(connection),
                        Err(error) => notices.push(error),
                    }
                }
                if !notices.is_empty() {
                    midi_notice = Some(notices.join("; "));
                }
            }
            let wanted_outputs = standalone_control::normalize_port_list(settings.midi_outputs.clone());
            if wanted_outputs != midi_output_requested {
                midi_output_requested = wanted_outputs.clone();
                let mut connections = Vec::new();
                let mut notices = Vec::new();
                for name in &wanted_outputs {
                    match open_midi_output(name) {
                        Ok(connection) => connections.push(connection),
                        Err(error) => notices.push(error),
                    }
                }
                if !notices.is_empty() && midi_notice.is_none() {
                    midi_notice = Some(notices.join("; "));
                }
                let _ = midi_out_tx.send(MidiOutputMessage::SetConnections(connections));
            }

            let audio_changed = active_audio
                .as_ref()
                .map(|active| audio_key(&active.settings) != audio_key(&settings))
                .unwrap_or(true);

            if !audio_changed {
                // Only MIDI (or notice) changed: keep the current stream running.
                if let Some(active) = active_audio.as_mut() {
                    active.settings = settings.clone();
                }
                last_good = settings.clone();
                self.controller.set_notice(midi_notice.take());
                self.controller.set_pending_finished(settings.clone(), true, None);
                save_settings_best_effort(&settings);
                continue;
            }

            if settings.sample_rate == 0 || !(settings.sample_rate as f32).is_finite() {
                let error = "Invalid sample rate".to_string();
                // Keep the currently running stream alive when the requested rate is invalid.
                let running = active_audio.is_some();
                self.controller
                    .set_apply_failed(last_good.clone(), running, error, midi_notice.take());
                continue;
            }

            // Stop the current stream before reconfiguring the plugin / opening a new stream.
            active_audio = None;

            let requested_rate = settings.sample_rate as f32;
            if (requested_rate - last_initialized_sample_rate).abs() > f32::EPSILON {
                if let Some(reconfigure) = &self.reconfigure {
                    reconfigure(requested_rate, MAX_PLUGIN_BLOCK_SIZE as u32);
                }
                last_initialized_sample_rate = requested_rate;
            }

            match build_output_stream::<P>(
                &self.config,
                &self.audio_io_layout,
                &settings,
                Arc::clone(&process),
                midi_in_rx.clone(),
                midi_out_tx.clone(),
                self.controller.events.clone(),
                Arc::clone(&self.controller.tempo),
            ) {
                Ok((stream, effective_settings)) => {
                    if let Err(error) = stream.play() {
                        let error_text = format!("Could not start audio output: {error}");
                        let mut restored = false;
                        if last_good != settings {
                            let restore_rate = last_good.sample_rate as f32;
                            if (restore_rate - last_initialized_sample_rate).abs() > f32::EPSILON {
                                if let Some(reconfigure) = &self.reconfigure {
                                    reconfigure(restore_rate, MAX_PLUGIN_BLOCK_SIZE as u32);
                                }
                                last_initialized_sample_rate = restore_rate;
                            }
                            if let Ok((restored_stream, _)) = build_output_stream::<P>(
                                &self.config,
                                &self.audio_io_layout,
                                &last_good,
                                Arc::clone(&process),
                                midi_in_rx.clone(),
                                midi_out_tx.clone(),
                                self.controller.events.clone(),
                                Arc::clone(&self.controller.tempo),
                            ) {
                                if restored_stream.play().is_ok() {
                                    restored = true;
                                    active_audio = Some(ActiveStream {
                                        _stream: restored_stream,
                                        settings: last_good.clone(),
                                    });
                                }
                            }
                        }
                        nih_error!("{error_text}");
                        self.controller.set_apply_failed(
                            last_good.clone(),
                            restored,
                            error_text,
                            midi_notice.take(),
                        );
                        continue;
                    }
                    nih_log!(
                        "Audio output: {} - {} - {} Hz - {} - {} samples",
                        effective_settings.engine.label(),
                        effective_settings
                            .output_device
                            .as_deref()
                            .unwrap_or("default"),
                        effective_settings.sample_rate,
                        effective_settings.bit_depth.label(),
                        effective_settings.buffer_size
                    );
                    last_good = effective_settings.clone();
                    active_audio = Some(ActiveStream {
                        _stream: stream,
                        settings: effective_settings.clone(),
                    });
                    self.controller.set_notice(midi_notice.take());
                    self.controller
                        .set_pending_finished(effective_settings.clone(), true, None);
                    save_settings_best_effort(&effective_settings);
                }
                Err(error) => {
                    let error_text = format!(
                        "Could not open {} ({}): {error}",
                        settings.engine.label(),
                        settings
                            .output_device
                            .as_deref()
                            .unwrap_or("default output")
                    );
                    // Try to restore the last working configuration so audio keeps running.
                    let mut restored = false;
                    if last_good != settings {
                        let restore_rate = last_good.sample_rate as f32;
                        if (restore_rate - last_initialized_sample_rate).abs() > f32::EPSILON {
                            if let Some(reconfigure) = &self.reconfigure {
                                reconfigure(restore_rate, MAX_PLUGIN_BLOCK_SIZE as u32);
                            }
                            last_initialized_sample_rate = restore_rate;
                        }
                        if let Ok((stream, _)) = build_output_stream::<P>(
                            &self.config,
                            &self.audio_io_layout,
                            &last_good,
                            Arc::clone(&process),
                            midi_in_rx.clone(),
                            midi_out_tx.clone(),
                            self.controller.events.clone(),
                            Arc::clone(&self.controller.tempo),
                        ) {
                            if stream.play().is_ok() {
                                restored = true;
                                active_audio = Some(ActiveStream {
                                    _stream: stream,
                                    settings: last_good.clone(),
                                });
                            }
                        }
                    }
                    nih_error!("{error_text}");
                    self.controller.set_apply_failed(
                        last_good.clone(),
                        restored,
                        error_text,
                        midi_notice.take(),
                    );
                }
            }
        }

        drop(active_audio);
        drop(midi_input_connections);
        drop(midi_out_tx);
        if let Some(thread) = midi_out_thread {
            let _ = thread.join();
        }
    }

    fn set_reconfigure_callback(&mut self, callback: Box<dyn Fn(f32, u32) + Send + Sync>) {
        self.reconfigure = Some(callback);
    }

    fn set_terminate_flag(&mut self, flag: Arc<AtomicBool>) {
        self.terminate = flag;
    }
}

/// Fields that require rebuilding the audio stream when they change.
fn audio_key(settings: &StandaloneAudioSettings) -> (AudioEngine, Option<String>, u32, BitDepth, u32) {
    (
        settings.engine,
        settings.output_device.clone(),
        settings.sample_rate,
        settings.bit_depth,
        settings.buffer_size,
    )
}

fn save_settings_best_effort(settings: &StandaloneAudioSettings) {
    if let Err(error) = standalone_control::save_settings(settings) {
        nih_error!("Could not save standalone audio settings: {error}");
    }
}

impl CpalMidir {
    /// Initializes the backend without opening any audio stream. The stream is opened in `run()`
    /// using the persisted settings (or the CLI defaults on first launch).
    pub fn new<P: Plugin>(config: WrapperConfig) -> Result<Self> {
        let audio_io_layout = config.audio_io_layout_or_exit::<P>();
        if audio_io_layout.main_input_channels.is_some() {
            nih_warn!("Audio input devices are not connected in this standalone build");
        }
        if config.midi_input.is_some() && P::MIDI_INPUT < MidiConfig::Basic {
            nih_warn!("This plugin does not accept MIDI input");
        }
        if config.midi_output.is_some() && P::MIDI_OUTPUT < MidiConfig::Basic {
            nih_warn!("This plugin does not produce MIDI output");
        }

        let mut initial = standalone_control::load_saved_settings().unwrap_or_else(|| {
            StandaloneAudioSettings {
                engine: engine_from_cli(&config.backend),
                output_device: config.output_device.clone(),
                sample_rate: sanitize_sample_rate(config.sample_rate),
                bit_depth: BitDepth::default(),
                buffer_size: sanitize_buffer_size(config.period_size),
                midi_inputs: config.midi_input.clone().into_iter().collect(),
                midi_outputs: config.midi_output.clone().into_iter().collect(),
                bpm: standalone_control::sanitize_bpm(config.tempo),
            }
        });
        initial.midi_inputs = standalone_control::normalize_port_list(initial.midi_inputs);
        initial.midi_outputs = standalone_control::normalize_port_list(initial.midi_outputs);
        // Explicit `--backend wasapi|asio|alsa` on the command line overrides the persisted
        // engine for this launch so the CLI remains predictable.
        if let Some(engine) = explicit_cli_engine(&config.backend) {
            if initial.engine != engine {
                initial.output_device = None;
            }
            initial.engine = engine;
        }
        initial.sample_rate = sanitize_sample_rate(initial.sample_rate as f32);
        initial.buffer_size = sanitize_buffer_size(initial.buffer_size);
        initial.bpm = standalone_control::sanitize_bpm(initial.bpm);

        let (events_tx, events_rx) = channel::unbounded::<BackendEvent>();
        let (device_lists, midi_inputs, midi_outputs) = enumerate_devices();
        let controller = Arc::new(Controller {
            state: Mutex::new(ControllerState {
                active: initial.clone(),
                requested: initial.clone(),
                pending: true,
                running: false,
                error: None,
                notice: None,
                device_lists,
                midi_inputs,
                midi_outputs,
                revision: 1,
            }),
            events: events_tx,
            tempo: Arc::new(AtomicU32::new(initial.bpm.to_bits())),
        });
        standalone_control::register_controller(controller.clone() as Arc<dyn StandaloneController>);

        Ok(Self {
            config,
            audio_io_layout,
            controller,
            events: events_rx,
            reconfigure: None,
            terminate: Arc::new(AtomicBool::new(false)),
        })
    }
}

fn sanitize_sample_rate(rate: f32) -> u32 {
    if rate.is_finite() && rate >= 8_000.0 && rate <= 384_000.0 {
        rate.round() as u32
    } else {
        48_000
    }
}

fn sanitize_buffer_size(size: u32) -> u32 {
    if (16..=MAX_PLUGIN_BLOCK_SIZE as u32).contains(&size) {
        size
    } else {
        512
    }
}

fn engine_from_cli(backend: &BackendType) -> AudioEngine {
    match backend {
        #[cfg(target_os = "windows")]
        BackendType::Asio => AudioEngine::Asio,
        #[cfg(target_os = "windows")]
        BackendType::Wasapi => AudioEngine::Wasapi,
        #[cfg(target_os = "linux")]
        BackendType::Alsa => AudioEngine::Alsa,
        _ => AudioEngine::default(),
    }
}

fn explicit_cli_engine(backend: &BackendType) -> Option<AudioEngine> {
    match backend {
        BackendType::Auto => None,
        _ => Some(engine_from_cli(backend)),
    }
}

fn host_id_for(engine: AudioEngine) -> Option<cpal::HostId> {
    match engine {
        #[cfg(target_os = "windows")]
        AudioEngine::Wasapi => Some(cpal::HostId::Wasapi),
        #[cfg(target_os = "windows")]
        AudioEngine::Asio => Some(cpal::HostId::Asio),
        #[cfg(target_os = "linux")]
        AudioEngine::Alsa => Some(cpal::HostId::Alsa),
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

/// Enumerates output devices for every available engine and all MIDI ports.
fn enumerate_devices() -> (Vec<EngineDeviceList>, Vec<String>, Vec<String>) {
    let mut lists = Vec::new();
    for &engine in AudioEngine::available() {
        match output_device_names(engine) {
            Ok(names) => lists.push(EngineDeviceList {
                engine: Some(engine),
                names,
                error: None,
            }),
            Err(error) => lists.push(EngineDeviceList {
                engine: Some(engine),
                names: Vec::new(),
                error: Some(error),
            }),
        }
    }
    let (midi_inputs, midi_outputs) = enumerate_midi_ports();
    (lists, midi_inputs, midi_outputs)
}

fn output_device_names(engine: AudioEngine) -> Result<Vec<String>, String> {
    #[cfg(target_os = "windows")]
    if engine == AudioEngine::Asio {
        // Creating the CPAL ASIO host initializes COM; `driver_names()` lists the registered
        // drivers from the registry without loading/opening each one.
        cpal::host_from_id(cpal::HostId::Asio)
            .map_err(|error| format!("ASIO is unavailable: {error}"))?;
        return Ok(asio_sys::Asio::new().driver_names());
    }
    let host_id = host_id_for(engine).ok_or_else(|| format!("{} is not supported here", engine.label()))?;
    let host = cpal::host_from_id(host_id).map_err(|error| format!("{}: {error}", engine.label()))?;
    let devices = host
        .output_devices()
        .map_err(|error| format!("{}: {error}", engine.label()))?;
    Ok(devices.map(|device| device.to_string()).collect())
}

fn enumerate_midi_ports() -> (Vec<String>, Vec<String>) {
    let inputs = MidiInput::new("AllTogetherPlugin").map(|backend| {
        let ports = backend.ports();
        ports
            .iter()
            .filter_map(|port| backend.port_name(port).ok())
            .collect()
    });
    let outputs = MidiOutput::new("AllTogetherPlugin").map(|backend| {
        let ports = backend.ports();
        ports
            .iter()
            .filter_map(|port| backend.port_name(port).ok())
            .collect()
    });
    (inputs.unwrap_or_default(), outputs.unwrap_or_default())
}

fn open_midi_input<P: Plugin>(
    name: &str,
    sender: Sender<PluginNoteEvent<P>>,
) -> Result<MidiInputConnection<()>, String> {
    let backend = MidiInput::new("AllTogetherPlugin")
        .map_err(|error| format!("Could not open MIDI input backend: {error}"))?;
    let ports = backend.ports();
    let port = ports
        .iter()
        .find(|port| backend.port_name(port).ok().as_deref() == Some(name))
        .cloned()
        .ok_or_else(|| format!("MIDI input device '{name}' not found"))?;
    let client_name = format!("AllTogetherPlugin input ({name})");
    backend
        .connect(
            &port,
            &client_name,
            move |_timing, midi_data, _| {
                if let Ok(event) = NoteEvent::from_midi(0, midi_data) {
                    let _ = sender.try_send(event);
                }
            },
            (),
        )
        .map_err(|error| format!("Could not connect MIDI input '{name}': {error}"))
}

fn open_midi_output(name: &str) -> Result<MidiOutputConnection, String> {
    let backend = MidiOutput::new("AllTogetherPlugin")
        .map_err(|error| format!("Could not open MIDI output backend: {error}"))?;
    let ports = backend.ports();
    let port = ports
        .iter()
        .find(|port| backend.port_name(port).ok().as_deref() == Some(name))
        .cloned()
        .ok_or_else(|| format!("MIDI output device '{name}' not found"))?;
    backend
        .connect(&port, "AllTogetherPlugin output")
        .map_err(|error| format!("Could not connect MIDI output '{name}': {error}"))
}

fn midi_output_worker<P: Plugin>(receiver: Receiver<MidiOutputMessage<P>>) {
    let mut connections: Vec<MidiOutputConnection> = Vec::new();
    while let Ok(message) = receiver.recv() {
        match message {
            MidiOutputMessage::SetConnections(new_connections) => {
                connections = new_connections;
            }
            MidiOutputMessage::Event(event) => {
                if connections.is_empty() {
                    continue;
                }
                let Some(midi) = event.as_midi() else {
                    continue;
                };
                let mut index = 0;
                while index < connections.len() {
                    let send_result = match &midi {
                        MidiResult::Basic(midi_data) => connections[index]
                            .send(midi_data)
                            .map_err(|error| format!("Could not send MIDI event: {error}")),
                        MidiResult::SysEx(padded_sysex_buffer, length) => {
                            let padded_sysex_buffer = padded_sysex_buffer.borrow();
                            let length = (*length).min(padded_sysex_buffer.len());
                            connections[index]
                                .send(&padded_sysex_buffer[..length])
                                .map_err(|error| format!("Could not send MIDI event: {error}"))
                        }
                    };
                    match send_result {
                        Ok(()) => index += 1,
                        Err(error) => {
                            nih_error!("{error}");
                            connections.swap_remove(index);
                        }
                    }
                }
            }
        }
    }
}

/// Format/channel configuration chosen for one output stream.
struct ChosenOutputConfig {
    stream_config: StreamConfig,
    sample_format: SampleFormat,
    quantize_bits: Option<BitDepth>,
    effective_buffer_size: u32,
}

fn choose_output_config(
    device: &cpal::Device,
    engine: AudioEngine,
    settings: &StandaloneAudioSettings,
) -> Result<ChosenOutputConfig> {
    #[cfg(not(target_os = "windows"))]
    let _ = engine;
    let default_config = device
        .default_output_config()
        .map_err(|error| anyhow!("could not query output formats: {error}"))?;
    let requested_rate = settings.sample_rate;
    let requested_format = match settings.bit_depth {
        BitDepth::Sixteen => SampleFormat::I16,
        BitDepth::TwentyFour => SampleFormat::I24,
        BitDepth::ThirtyTwo => SampleFormat::F32,
    };

    #[cfg(target_os = "windows")]
    if engine == AudioEngine::Wasapi {
        // WASAPI shared mode uses AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM (cpal 0.18), so any sample
        // rate is accepted and converted by Windows. The 16-bit stream format is rejected by
        // IAudioClient::Initialize on some Windows versions, so 16-bit output uses a 24-bit PCM
        // stream with 16-bit quantized samples instead (the device mix format is 32-bit float
        // anyway in shared mode).
        let (sample_format, quantize_bits) = match settings.bit_depth {
            BitDepth::Sixteen => (SampleFormat::I24, Some(BitDepth::Sixteen)),
            BitDepth::TwentyFour => (SampleFormat::I24, None),
            BitDepth::ThirtyTwo => (SampleFormat::F32, None),
        };
        return Ok(ChosenOutputConfig {
            stream_config: StreamConfig {
                channels: default_config.channels(),
                sample_rate: requested_rate,
                buffer_size: fixed_buffer_size(settings.buffer_size),
            },
            sample_format,
            quantize_bits,
            effective_buffer_size: settings.buffer_size,
        });
    }

    // ALSA (Linux): pick the supported configuration matching the requested rate/bit depth,
    // preferring stereo F32/I24/I16 as requested.
    let configs: Vec<_> = device
        .supported_output_configs()
        .map_err(|error| anyhow!("could not query supported output formats: {error}"))?
        .collect();
    let matches_rate = |config: &&cpal::SupportedStreamConfigRange| {
        (config.min_sample_rate()..=config.max_sample_rate()).contains(&requested_rate)
    };
    let selected = configs
        .iter()
        .filter(matches_rate)
        .filter(|config| config.channels() == 2)
        .find(|config| config.sample_format() == requested_format)
        .or_else(|| {
            configs
                .iter()
                .filter(matches_rate)
                .filter(|config| config.channels() == 2)
                .find(|config| config.sample_format() == SampleFormat::F32)
        })
        .or_else(|| configs.iter().filter(matches_rate).find(|config| config.channels() == 2))
        .or_else(|| configs.iter().filter(matches_rate).find(|config| config.channels() == default_config.channels()))
        .cloned()
        .ok_or_else(|| {
            anyhow!(
                "no supported output configuration for {} Hz / {} channels",
                settings.sample_rate,
                default_config.channels()
            )
        })?;
    let effective_buffer_size = clamp_buffer_size(settings.buffer_size, selected.buffer_size());
    Ok(ChosenOutputConfig {
        stream_config: StreamConfig {
            channels: selected.channels(),
            sample_rate: requested_rate,
            buffer_size: fixed_buffer_size(effective_buffer_size),
        },
        sample_format: selected.sample_format(),
        quantize_bits: Some(settings.bit_depth),
        effective_buffer_size,
    })
}

fn clamp_buffer_size(requested: u32, supported: &cpal::SupportedBufferSize) -> u32 {
    match supported {
        cpal::SupportedBufferSize::Range { min, max } if *min > 0 && *max >= *min => {
            requested.clamp(*min, *max)
        }
        _ => requested,
    }
}

fn fixed_buffer_size(frames: u32) -> BufferSize {
    if frames == 0 {
        BufferSize::Default
    } else {
        BufferSize::Fixed(frames)
    }
}

fn build_output_stream<P: Plugin>(
    config: &WrapperConfig,
    layout: &AudioIOLayout,
    settings: &StandaloneAudioSettings,
    process: Arc<ProcessCallback<P>>,
    midi_in_rx: Receiver<PluginNoteEvent<P>>,
    midi_out_tx: Sender<MidiOutputMessage<P>>,
    events: Sender<BackendEvent>,
    tempo: Arc<AtomicU32>,
) -> Result<(OutputStream, StandaloneAudioSettings)> {
    #[cfg(target_os = "windows")]
    if settings.engine == AudioEngine::Asio {
        let (output, effective) = build_asio_stream::<P>(
            config,
            layout,
            settings,
            process,
            midi_in_rx,
            midi_out_tx,
            events,
            tempo,
        )?;
        return Ok((OutputStream::Asio(output), effective));
    }

    let host_id = host_id_for(settings.engine)
        .ok_or_else(|| anyhow!("engine {} is not available", settings.engine.label()))?;
    let host = cpal::host_from_id(host_id)
        .map_err(|error| anyhow!("{} is unavailable: {error}", settings.engine.label()))?;

    let device = match &settings.output_device {
        Some(name) => host
            .output_devices()
            .map_err(|error| anyhow!("could not list output devices: {error}"))?
            .find(|device| device.to_string() == *name)
            .ok_or_else(|| anyhow!("output device '{name}' not found"))?,
        None => host
            .default_output_device()
            .ok_or_else(|| anyhow!("no default output device"))?,
    };

    let chosen = choose_output_config(&device, settings.engine, settings)?;
    let stream_config = chosen.stream_config;
    let stream_channels = stream_config.channels as usize;
    let stream_sample_rate = stream_config.sample_rate as f32;
    let mut effective_settings = settings.clone();
    effective_settings.buffer_size = chosen.effective_buffer_size;

    let error_events = events.clone();
    let error_callback = move |error: cpal::Error| {
        let _ = error_events.try_send(BackendEvent::StreamError(error.to_string()));
    };

    let stream = match chosen.sample_format {
        SampleFormat::I16 => build_typed_stream::<P, i16>(
            &device,
            stream_config,
            stream_channels,
            stream_sample_rate,
            config,
            layout,
            Arc::clone(&process),
            midi_in_rx,
            midi_out_tx,
            events,
            Arc::clone(&tempo),
            chosen.quantize_bits,
            error_callback,
        )?,
        SampleFormat::I24 => build_typed_stream::<P, cpal::I24>(
            &device,
            stream_config,
            stream_channels,
            stream_sample_rate,
            config,
            layout,
            Arc::clone(&process),
            midi_in_rx,
            midi_out_tx,
            events,
            Arc::clone(&tempo),
            chosen.quantize_bits,
            error_callback,
        )?,
        SampleFormat::I32 => build_typed_stream::<P, i32>(
            &device,
            stream_config,
            stream_channels,
            stream_sample_rate,
            config,
            layout,
            Arc::clone(&process),
            midi_in_rx,
            midi_out_tx,
            events,
            Arc::clone(&tempo),
            chosen.quantize_bits,
            error_callback,
        )?,
        SampleFormat::F32 => build_typed_stream::<P, f32>(
            &device,
            stream_config,
            stream_channels,
            stream_sample_rate,
            config,
            layout,
            Arc::clone(&process),
            midi_in_rx,
            midi_out_tx,
            events,
            Arc::clone(&tempo),
            chosen.quantize_bits,
            error_callback,
        )?,
        SampleFormat::F64 => build_typed_stream::<P, f64>(
            &device,
            stream_config,
            stream_channels,
            stream_sample_rate,
            config,
            layout,
            Arc::clone(&process),
            midi_in_rx,
            midi_out_tx,
            events,
            Arc::clone(&tempo),
            chosen.quantize_bits,
            error_callback,
        )?,
        SampleFormat::I8 => build_typed_stream::<P, i8>(
            &device,
            stream_config,
            stream_channels,
            stream_sample_rate,
            config,
            layout,
            Arc::clone(&process),
            midi_in_rx,
            midi_out_tx,
            events,
            Arc::clone(&tempo),
            chosen.quantize_bits,
            error_callback,
        )?,
        SampleFormat::I64 => build_typed_stream::<P, i64>(
            &device,
            stream_config,
            stream_channels,
            stream_sample_rate,
            config,
            layout,
            Arc::clone(&process),
            midi_in_rx,
            midi_out_tx,
            events,
            Arc::clone(&tempo),
            chosen.quantize_bits,
            error_callback,
        )?,
        SampleFormat::U8 => build_typed_stream::<P, u8>(
            &device,
            stream_config,
            stream_channels,
            stream_sample_rate,
            config,
            layout,
            Arc::clone(&process),
            midi_in_rx,
            midi_out_tx,
            events,
            Arc::clone(&tempo),
            chosen.quantize_bits,
            error_callback,
        )?,
        SampleFormat::U16 => build_typed_stream::<P, u16>(
            &device,
            stream_config,
            stream_channels,
            stream_sample_rate,
            config,
            layout,
            Arc::clone(&process),
            midi_in_rx,
            midi_out_tx,
            events,
            Arc::clone(&tempo),
            chosen.quantize_bits,
            error_callback,
        )?,
        SampleFormat::U32 => build_typed_stream::<P, u32>(
            &device,
            stream_config,
            stream_channels,
            stream_sample_rate,
            config,
            layout,
            Arc::clone(&process),
            midi_in_rx,
            midi_out_tx,
            events,
            Arc::clone(&tempo),
            chosen.quantize_bits,
            error_callback,
        )?,
        SampleFormat::U64 => build_typed_stream::<P, u64>(
            &device,
            stream_config,
            stream_channels,
            stream_sample_rate,
            config,
            layout,
            Arc::clone(&process),
            midi_in_rx,
            midi_out_tx,
            events,
            Arc::clone(&tempo),
            chosen.quantize_bits,
            error_callback,
        )?,
        other => return Err(anyhow!("unsupported output sample format {other:?}")),
    };

    Ok((OutputStream::Cpal(stream), effective_settings))
}

/// Preallocated per-stream state shared by the CPAL and ASIO callbacks.
struct BlockProcessor<P: Plugin> {
    process: Arc<ProcessCallback<P>>,
    midi_in_rx: Receiver<PluginNoteEvent<P>>,
    midi_out_tx: Sender<MidiOutputMessage<P>>,
    events: Sender<BackendEvent>,
    plugin_channels: usize,
    buffer_size: usize,
    main_io_storage: Vec<Vec<f32>>,
    aux_input_storage: Vec<Vec<Vec<f32>>>,
    aux_output_storage: Vec<Vec<Vec<f32>>>,
    buffer_manager: BufferManager,
    main_io_channel_pointers: ChannelPointerVec,
    aux_input_channel_pointers: Vec<ChannelPointerVec>,
    aux_output_channel_pointers: Vec<ChannelPointerVec>,
    midi_input_events: Vec<PluginNoteEvent<P>>,
    midi_output_events: Vec<PluginNoteEvent<P>>,
    tempo_bits: Arc<AtomicU32>,
    time_sig_numerator: i32,
    time_sig_denominator: i32,
    num_processed_samples: u64,
    quantize_bits: Option<BitDepth>,
}

impl<P: Plugin> BlockProcessor<P> {
    fn new(
        process: Arc<ProcessCallback<P>>,
        midi_in_rx: Receiver<PluginNoteEvent<P>>,
        midi_out_tx: Sender<MidiOutputMessage<P>>,
        events: Sender<BackendEvent>,
        config: &WrapperConfig,
        layout: AudioIOLayout,
        tempo_bits: Arc<AtomicU32>,
        quantize_bits: Option<BitDepth>,
    ) -> Self {
        let plugin_channels = layout
            .main_output_channels
            .map(NonZeroU32::get)
            .unwrap_or(0) as usize;
        let plugin_channels = plugin_channels.max(1);
        let buffer_size = MAX_PLUGIN_BLOCK_SIZE;
        let aux_input_ports: Vec<usize> = layout
            .aux_input_ports
            .iter()
            .map(|count| count.get() as usize)
            .collect();
        let aux_output_ports: Vec<usize> = layout
            .aux_output_ports
            .iter()
            .map(|count| count.get() as usize)
            .collect();

        Self {
            process,
            midi_in_rx,
            midi_out_tx,
            events,
            plugin_channels,
            buffer_size,
            main_io_storage: vec![vec![0.0f32; buffer_size]; plugin_channels],
            aux_input_storage: aux_input_ports
                .iter()
                .map(|&channels| vec![vec![0.0f32; buffer_size]; channels])
                .collect(),
            aux_output_storage: aux_output_ports
                .iter()
                .map(|&channels| vec![vec![0.0f32; buffer_size]; channels])
                .collect(),
            buffer_manager: BufferManager::for_audio_io_layout(buffer_size, layout),
            main_io_channel_pointers: ChannelPointerVec(Vec::with_capacity(plugin_channels)),
            aux_input_channel_pointers: aux_input_ports
                .iter()
                .map(|&channels| ChannelPointerVec(Vec::with_capacity(channels)))
                .collect(),
            aux_output_channel_pointers: aux_output_ports
                .iter()
                .map(|&channels| ChannelPointerVec(Vec::with_capacity(channels)))
                .collect(),
            midi_input_events: Vec::with_capacity(MIDI_EVENT_QUEUE_CAPACITY),
            midi_output_events: Vec::with_capacity(MIDI_EVENT_QUEUE_CAPACITY),
            tempo_bits,
            time_sig_numerator: config.timesig_num as i32,
            time_sig_denominator: config.timesig_denom as i32,
            num_processed_samples: 0,
            quantize_bits,
        }
    }

    /// Processes `total_frames` in chunks of at most `MAX_PLUGIN_BLOCK_SIZE`, calling `write_chunk`
    /// with the chunk start offset, chunk length and the (already quantized) output storage.
    fn run<F>(&mut self, total_frames: usize, sample_rate: f32, mut write_chunk: F)
    where
        F: FnMut(usize, usize, &[Vec<f32>]),
    {
        let mut frame_offset = 0usize;
        while frame_offset < total_frames {
            let chunk_frames = (total_frames - frame_offset).min(self.buffer_size);

            for channel in self.main_io_storage.iter_mut() {
                channel[..chunk_frames].fill(0.0);
            }

            collect_channel_pointers(&mut self.main_io_channel_pointers, &mut self.main_io_storage);
            for (pointers, storage) in self
                .aux_input_channel_pointers
                .iter_mut()
                .zip(self.aux_input_storage.iter_mut())
            {
                collect_channel_pointers(pointers, storage);
            }
            for (pointers, storage) in self
                .aux_output_channel_pointers
                .iter_mut()
                .zip(self.aux_output_storage.iter_mut())
            {
                collect_channel_pointers(pointers, storage);
            }

            self.midi_input_events.clear();
            while let Ok(event) = self.midi_in_rx.try_recv() {
                if self.midi_input_events.len() < MIDI_EVENT_QUEUE_CAPACITY {
                    self.midi_input_events.push(event);
                }
            }
            self.midi_output_events.clear();

            let mut transport = Transport::new(sample_rate);
            transport.pos_samples = Some(self.num_processed_samples as i64);
            let live_tempo = f32::from_bits(self.tempo_bits.load(Ordering::Relaxed));
            transport.tempo = Some(if live_tempo.is_finite() && live_tempo > 0.0 {
                live_tempo as f64
            } else {
                120.0
            });
            transport.time_sig_numerator = Some(self.time_sig_numerator);
            transport.time_sig_denominator = Some(self.time_sig_denominator);
            transport.playing = true;

            let plugin_channels = self.plugin_channels;
            let keep_running;
            {
                // SAFETY: `create_buffers` only exposes the preallocated channel storage for the
                // duration of the call; all channel pointer vectors were filled above and have
                // the channel counts required by `audio_io_layout`, and their backing Vecs are
                // never emptied while the buffers are alive. The `write_chunk` callback only runs
                // after the buffers have been dropped.
                let buffers = unsafe {
                    self.buffer_manager
                        .create_buffers(0, chunk_frames, |buffer_sources| {
                            ptrs_from_vec(&mut self.main_io_channel_pointers, |ptrs, num_channels| {
                                *buffer_sources.main_output_channel_pointers = Some(ChannelPointers {
                                    ptrs,
                                    num_channels,
                                });
                                *buffer_sources.main_input_channel_pointers = Some(ChannelPointers {
                                    ptrs,
                                    num_channels: num_channels.min(plugin_channels),
                                });
                            });
                            for (input_source, input_pointers) in buffer_sources
                                .aux_input_channel_pointers
                                .iter_mut()
                                .zip(self.aux_input_channel_pointers.iter_mut())
                            {
                                ptrs_from_vec(input_pointers, |ptrs, num_channels| {
                                    *input_source = Some(ChannelPointers { ptrs, num_channels });
                                });
                            }
                            for (output_source, output_pointers) in buffer_sources
                                .aux_output_channel_pointers
                                .iter_mut()
                                .zip(self.aux_output_channel_pointers.iter_mut())
                            {
                                ptrs_from_vec(output_pointers, |ptrs, num_channels| {
                                    *output_source = Some(ChannelPointers { ptrs, num_channels });
                                });
                            }
                        })
                };
                let mut aux = AuxiliaryBuffers {
                    inputs: buffers.aux_inputs,
                    outputs: buffers.aux_outputs,
                };
                keep_running = self.process.call(
                    buffers.main_buffer,
                    &mut aux,
                    transport,
                    &self.midi_input_events,
                    &mut self.midi_output_events,
                );
            }

            if !keep_running {
                let _ = self.events.try_send(BackendEvent::ProcessStopped);
                return;
            }

            write_chunk(frame_offset, chunk_frames, &self.main_io_storage);

            for event in self.midi_output_events.drain(..) {
                if self.midi_out_tx.try_send(MidiOutputMessage::Event(event)).is_err() {
                    break;
                }
            }

            self.num_processed_samples += chunk_frames as u64;
            frame_offset += chunk_frames;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_typed_stream<P, T>(
    device: &cpal::Device,
    stream_config: StreamConfig,
    stream_channels: usize,
    sample_rate: f32,
    config: &WrapperConfig,
    layout: &AudioIOLayout,
    process: Arc<ProcessCallback<P>>,
    midi_in_rx: Receiver<PluginNoteEvent<P>>,
    midi_out_tx: Sender<MidiOutputMessage<P>>,
    events: Sender<BackendEvent>,
    tempo: Arc<AtomicU32>,
    quantize_bits: Option<BitDepth>,
    error_callback: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<Stream>
where
    P: Plugin,
    T: SizedSample + FromSample<f32>,
{
    let mut processor = BlockProcessor::<P>::new(
        process,
        midi_in_rx,
        midi_out_tx,
        events,
        config,
        *layout,
        tempo,
        quantize_bits,
    );
    let quantize_bits = processor.quantize_bits;

    let data_callback = move |data: &mut [T], _info: &cpal::OutputCallbackInfo| {
        if stream_channels == 0 {
            return;
        }
        let total_frames = data.len() / stream_channels;
        processor.run(total_frames, sample_rate, |frame_offset, chunk_frames, storage| {
            let plugin_channels = storage.len();
            let base = frame_offset * stream_channels;
            if stream_channels == 1 {
                for frame in 0..chunk_frames {
                    let sample = if plugin_channels >= 2 {
                        0.5 * (sanitize_sample(storage[0][frame])
                            + sanitize_sample(storage[1][frame]))
                    } else {
                        sanitize_sample(storage[0][frame])
                    };
                    data[base + frame] = T::from_sample(quantize(sample, quantize_bits));
                }
            } else {
                for frame in 0..chunk_frames {
                    let out_index = base + frame * stream_channels;
                    for channel in 0..stream_channels {
                        let value = if channel < plugin_channels {
                            sanitize_sample(storage[channel][frame])
                        } else {
                            0.0
                        };
                        data[out_index + channel] = T::from_sample(quantize(value, quantize_bits));
                    }
                }
            }
        });
    };

    device
        .build_output_stream::<T, _, _>(stream_config, data_callback, error_callback, None)
        .map_err(|error| anyhow!("{error}"))
}

#[cfg(target_os = "windows")]
struct AsioOutput {
    driver: asio_sys::Driver,
    callback_id: asio_sys::BufferCallbackId,
}

#[cfg(target_os = "windows")]
impl Drop for AsioOutput {
    fn drop(&mut self) {
        let _ = self.driver.stop();
        self.driver.remove_callback(self.callback_id);
    }
}

#[cfg(target_os = "windows")]
fn choose_asio_buffer_size(requested: u32, range: &asio_sys::BufferSizeRange) -> u32 {
    use asio_sys::BufferPreference;

    let min = range.min.max(1) as u32;
    let max = range.max.max(range.min).max(1) as u32;
    let within = |size: u32| size >= min && size <= max;
    match range.preferred {
        BufferPreference::Only(preferred) => {
            // asio-sys maps ASIO granularity -1 to `Only`, but the ASIO SDK defines -1 as
            // "sizes starting from minSize, increased in powers of two up to maxSize". Honour
            // the requested power-of-two size instead of always falling back to preferred 512.
            standalone_control::choose_power_of_two_buffer_size(
                requested, min, max, preferred,
            )
        }
        BufferPreference::Preferred(preferred) => {
            if within(requested) {
                requested
            } else if within(preferred) {
                preferred
            } else {
                requested.clamp(min, max)
            }
        }
        BufferPreference::Stepped { preferred, step } => {
            let step = step.max(1);
            if within(requested) && (requested - min) % step == 0 {
                return requested;
            }
            let clamped = requested.clamp(min, max);
            let steps = ((clamped - min) + step / 2) / step;
            let rounded = min.saturating_add(steps.saturating_mul(step));
            if within(rounded) {
                rounded
            } else if within(preferred) {
                preferred
            } else {
                clamped
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn asio_sample_type_supported(data_type: &asio_sys::AsioSampleType) -> bool {
    use asio_sys::AsioSampleType::*;
    matches!(
        data_type,
        ASIOSTInt16MSB
            | ASIOSTInt16LSB
            | ASIOSTInt24MSB
            | ASIOSTInt24LSB
            | ASIOSTInt32MSB
            | ASIOSTInt32LSB
            | ASIOSTFloat32MSB
            | ASIOSTFloat32LSB
            | ASIOSTFloat64MSB
            | ASIOSTFloat64LSB
    )
}

#[cfg(target_os = "windows")]
#[allow(clippy::too_many_arguments)]
fn write_asio_buffers(
    channel_buffers: &[[usize; 2]],
    buffer_index: usize,
    frame_offset: usize,
    frames: usize,
    storage: &[Vec<f32>],
    data_type: &asio_sys::AsioSampleType,
    bit_depth: BitDepth,
) {
    use asio_sys::AsioSampleType::*;

    let plugin_channels = storage.len();
    let stream_channels = channel_buffers.len();
    let sample_at = |stream_channel: usize, frame: usize| -> f32 {
        if stream_channels == 1 {
            if plugin_channels >= 2 {
                0.5 * (sanitize_sample(storage[0][frame]) + sanitize_sample(storage[1][frame]))
            } else {
                sanitize_sample(storage[0][frame])
            }
        } else if stream_channel < plugin_channels {
            sanitize_sample(storage[stream_channel][frame])
        } else {
            0.0
        }
    };

    for (channel, channel_buffer) in channel_buffers.iter().enumerate() {
        let base = channel_buffer[buffer_index] as *mut u8;
        if base.is_null() {
            continue;
        }
        for frame in 0..frames {
            let sample = quantize(sample_at(channel, frame), Some(bit_depth));
            let out_frame = frame_offset + frame;
            // SAFETY: the ASIO driver allocated this channel buffer for `buffer_size` frames and
            // `out_frame` is within the buffer being processed; unaligned writes are used because
            // 24-bit samples are packed in 3 bytes.
            unsafe {
                match data_type {
                    ASIOSTInt16MSB | ASIOSTInt16LSB => {
                        let value = (sample * 32_767.0).round().clamp(-32_768.0, 32_767.0) as i16;
                        let bytes = if matches!(data_type, ASIOSTInt16LSB) {
                            value.to_le().to_ne_bytes()
                        } else {
                            value.to_be().to_ne_bytes()
                        };
                        base.add(out_frame * 2).copy_from_nonoverlapping(bytes.as_ptr(), 2);
                    }
                    ASIOSTInt24MSB | ASIOSTInt24LSB => {
                        let value = (sample * 8_388_607.0).round().clamp(-8_388_608.0, 8_388_607.0)
                            as i32;
                        let raw = value as u32;
                        let bytes = if matches!(data_type, ASIOSTInt24LSB) {
                            [raw as u8, (raw >> 8) as u8, (raw >> 16) as u8]
                        } else {
                            [(raw >> 16) as u8, (raw >> 8) as u8, raw as u8]
                        };
                        base.add(out_frame * 3).copy_from_nonoverlapping(bytes.as_ptr(), 3);
                    }
                    ASIOSTInt32MSB | ASIOSTInt32LSB => {
                        let value = (sample * 2_147_483_647.0)
                            .round()
                            .clamp(-2_147_483_648.0, 2_147_483_647.0)
                            as i32;
                        let bytes = if matches!(data_type, ASIOSTInt32LSB) {
                            value.to_le().to_ne_bytes()
                        } else {
                            value.to_be().to_ne_bytes()
                        };
                        base.add(out_frame * 4).copy_from_nonoverlapping(bytes.as_ptr(), 4);
                    }
                    ASIOSTFloat32MSB | ASIOSTFloat32LSB => {
                        let value = sample as f32;
                        let bytes = if matches!(data_type, ASIOSTFloat32LSB) {
                            value.to_bits().to_le().to_ne_bytes()
                        } else {
                            value.to_bits().to_be().to_ne_bytes()
                        };
                        base.add(out_frame * 4).copy_from_nonoverlapping(bytes.as_ptr(), 4);
                    }
                    ASIOSTFloat64MSB | ASIOSTFloat64LSB => {
                        let value = sample as f64;
                        let bytes = if matches!(data_type, ASIOSTFloat64LSB) {
                            value.to_bits().to_le().to_ne_bytes()
                        } else {
                            value.to_bits().to_be().to_ne_bytes()
                        };
                        base.add(out_frame * 8).copy_from_nonoverlapping(bytes.as_ptr(), 8);
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn build_asio_stream<P: Plugin>(
    config: &WrapperConfig,
    layout: &AudioIOLayout,
    settings: &StandaloneAudioSettings,
    process: Arc<ProcessCallback<P>>,
    midi_in_rx: Receiver<PluginNoteEvent<P>>,
    midi_out_tx: Sender<MidiOutputMessage<P>>,
    events: Sender<BackendEvent>,
    tempo: Arc<AtomicU32>,
) -> Result<(AsioOutput, StandaloneAudioSettings)> {
    // Initialise COM on this thread (cpal's ASIO host does this without loading a driver).
    let _ = cpal::host_from_id(cpal::HostId::Asio);
    let asio = asio_sys::Asio::new();
    let candidate_names: Vec<String> = match &settings.output_device {
        Some(name) => vec![name.clone()],
        None => asio.driver_names(),
    };
    if candidate_names.is_empty() {
        return Err(anyhow!("no ASIO driver is installed"));
    }
    let mut last_error = String::from("no usable ASIO driver found");
    let mut selected: Option<(String, asio_sys::Driver, usize)> = None;
    for name in candidate_names {
        let driver = match asio.load_driver(&name) {
            Ok(driver) => driver,
            Err(error) => {
                last_error = format!("could not load ASIO driver '{name}': {error}");
                continue;
            }
        };
        let channels = match driver.channels() {
            Ok(channels) => channels,
            Err(error) => {
                last_error = format!("ASIO driver '{name}': {error}");
                continue;
            }
        };
        if channels.outs <= 0 {
            last_error = format!("ASIO driver '{name}' has no output channels");
            continue;
        }
        let stream_channels = (channels.outs as usize).min(2);
        selected = Some((name, driver, stream_channels));
        break;
    }
    let (device_name, driver, stream_channels) = selected
        .ok_or_else(|| anyhow!("{last_error}"))?;

    let requested_rate = settings.sample_rate as f64;
    if !(8_000.0..=384_000.0).contains(&requested_rate) {
        return Err(anyhow!("invalid sample rate {}", settings.sample_rate));
    }
    let current_rate = driver
        .sample_rate()
        .map_err(|error| anyhow!("ASIO driver '{device_name}': {error}"))?;
    if (current_rate - requested_rate).abs() >= 1.0 || current_rate < 1.0 {
        let can_rate = driver
            .can_sample_rate(requested_rate)
            .map_err(|error| anyhow!("ASIO driver '{device_name}': {error}"))?;
        if !can_rate {
            return Err(anyhow!(
                "sample rate {} Hz is not supported by ASIO driver '{device_name}'",
                settings.sample_rate
            ));
        }
        driver
            .set_sample_rate(requested_rate)
            .map_err(|error| anyhow!("ASIO driver '{device_name}': {error}"))?;
    }

    let buffer_range = driver
        .buffersize_range()
        .map_err(|error| anyhow!("ASIO driver '{device_name}': {error}"))?;
    let effective_buffer = choose_asio_buffer_size(settings.buffer_size, &buffer_range);
    let data_type = driver
        .output_data_type()
        .map_err(|error| anyhow!("ASIO driver '{device_name}': {error}"))?;
    if !asio_sample_type_supported(&data_type) {
        return Err(anyhow!(
            "ASIO driver '{device_name}' uses an unsupported sample type ({data_type:?})"
        ));
    }
    let streams = driver
        .prepare_output_stream(None, stream_channels, Some(effective_buffer as i32))
        .map_err(|error| anyhow!("ASIO driver '{device_name}': {error}"))?;
    let output = streams
        .output
        .ok_or_else(|| anyhow!("ASIO driver '{device_name}' did not create an output stream"))?;
    let buffer_size = output.buffer_size.max(1) as usize;
    let channel_buffers: Vec<[usize; 2]> = output
        .buffer_infos
        .iter()
        .map(|info| [info.buffers[0] as usize, info.buffers[1] as usize])
        .collect();

    let mut effective_settings = settings.clone();
    effective_settings.output_device = Some(device_name.clone());
    effective_settings.buffer_size = buffer_size as u32;

    let mut processor = BlockProcessor::<P>::new(
        process,
        midi_in_rx,
        midi_out_tx,
        events,
        config,
        *layout,
        tempo,
        Some(settings.bit_depth),
    );
    let sample_rate = requested_rate as f32;
    let bit_depth = settings.bit_depth;
    let callback_id = driver.add_callback(move |info: &asio_sys::CallbackInfo| {
        let buffer_index = match info.buffer_index {
            0 => 0,
            1 => 1,
            _ => return,
        };
        processor.run(buffer_size, sample_rate, |frame_offset, frames, storage| {
            write_asio_buffers(
                &channel_buffers,
                buffer_index,
                frame_offset,
                frames,
                storage,
                &data_type,
                bit_depth,
            );
        });
    });
    driver
        .start()
        .map_err(|error| anyhow!("ASIO driver '{device_name}': {error}"))?;

    Ok((
        AsioOutput {
            driver,
            callback_id,
        },
        effective_settings,
    ))
}

fn collect_channel_pointers(pointers: &mut ChannelPointerVec, storage: &mut [Vec<f32>]) {
    pointers.get().clear();
    for channel in storage.iter_mut() {
        pointers.get().push(channel.as_mut_ptr());
    }
}

fn ptrs_from_vec(pointers: &mut ChannelPointerVec, f: impl FnOnce(NonNull<*mut f32>, usize)) {
    let vec = pointers.get();
    let num_channels = vec.len();
    // SAFETY: a vector of pointers is non-empty and its buffer pointer is never null.
    let ptr = unsafe { NonNull::new_unchecked(vec.as_mut_ptr()) };
    f(ptr, num_channels);
}

#[inline]
fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
fn quantize(sample: f32, bits: Option<BitDepth>) -> f32 {
    let sample = sanitize_sample(sample);
    match bits {
        Some(BitDepth::Sixteen) => (sample * 32_768.0).round() / 32_768.0,
        Some(BitDepth::TwentyFour) => (sample * 8_388_608.0).round() / 8_388_608.0,
        _ => sample,
    }
}
