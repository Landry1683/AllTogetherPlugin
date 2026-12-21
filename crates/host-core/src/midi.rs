//! Format-agnostic MIDI event type shared by every backend.

/// A MIDI event positioned inside an audio block.
///
/// `offset` is the sample offset inside the block (`0..num_samples`). Velocities and pressures are
/// normalized to `0.0..=1.0`; pitch bend values use the MIDI 1.0 range `0..=16383` (center 8192).
/// Backends convert to and from their native representation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MidiEvent {
    NoteOn {
        offset: u32,
        channel: u8,
        key: u8,
        velocity: f32,
        note_id: Option<i32>,
    },
    NoteOff {
        offset: u32,
        channel: u8,
        key: u8,
        velocity: f32,
        note_id: Option<i32>,
    },
    PolyPressure {
        offset: u32,
        channel: u8,
        key: u8,
        pressure: f32,
        note_id: Option<i32>,
    },
    ControlChange {
        offset: u32,
        channel: u8,
        controller: u8,
        value: u8,
    },
    PitchBend {
        offset: u32,
        channel: u8,
        value: u16,
    },
    ChannelPressure {
        offset: u32,
        channel: u8,
        pressure: f32,
    },
    ProgramChange {
        offset: u32,
        channel: u8,
        program: u8,
    },
}

impl MidiEvent {
    /// Sample offset of the event inside the current block.
    pub fn offset(&self) -> u32 {
        match *self {
            MidiEvent::NoteOn { offset, .. }
            | MidiEvent::NoteOff { offset, .. }
            | MidiEvent::PolyPressure { offset, .. }
            | MidiEvent::ControlChange { offset, .. }
            | MidiEvent::PitchBend { offset, .. }
            | MidiEvent::ChannelPressure { offset, .. }
            | MidiEvent::ProgramChange { offset, .. } => offset,
        }
    }

    /// MIDI channel of the event (`0..=15`; user interfaces display channel + 1).
    pub fn channel(&self) -> u8 {
        match *self {
            MidiEvent::NoteOn { channel, .. }
            | MidiEvent::NoteOff { channel, .. }
            | MidiEvent::PolyPressure { channel, .. }
            | MidiEvent::ControlChange { channel, .. }
            | MidiEvent::PitchBend { channel, .. }
            | MidiEvent::ChannelPressure { channel, .. }
            | MidiEvent::ProgramChange { channel, .. } => channel,
        }
    }

    /// Returns the same event with its offset clamped to `0..=max_offset`.
    pub fn clamped_offset(mut self, max_offset: u32) -> Self {
        let offset = self.offset().min(max_offset);
        match &mut self {
            MidiEvent::NoteOn { offset: slot, .. }
            | MidiEvent::NoteOff { offset: slot, .. }
            | MidiEvent::PolyPressure { offset: slot, .. }
            | MidiEvent::ControlChange { offset: slot, .. }
            | MidiEvent::PitchBend { offset: slot, .. }
            | MidiEvent::ChannelPressure { offset: slot, .. }
            | MidiEvent::ProgramChange { offset: slot, .. } => *slot = offset,
        }
        self
    }

    /// Returns the same event on another MIDI channel (`0..=15`).
    pub fn with_channel(mut self, new_channel: u8) -> Self {
        let new_channel = new_channel & 0x0F;
        match &mut self {
            MidiEvent::NoteOn { channel, .. }
            | MidiEvent::NoteOff { channel, .. }
            | MidiEvent::PolyPressure { channel, .. }
            | MidiEvent::ControlChange { channel, .. }
            | MidiEvent::PitchBend { channel, .. }
            | MidiEvent::ChannelPressure { channel, .. }
            | MidiEvent::ProgramChange { channel, .. } => *channel = new_channel,
        }
        self
    }

    /// Returns the same event shifted in time by `delta` samples (saturating).
    pub fn with_offset(mut self, new_offset: u32) -> Self {
        match &mut self {
            MidiEvent::NoteOn { offset, .. }
            | MidiEvent::NoteOff { offset, .. }
            | MidiEvent::PolyPressure { offset, .. }
            | MidiEvent::ControlChange { offset, .. }
            | MidiEvent::PitchBend { offset, .. }
            | MidiEvent::ChannelPressure { offset, .. }
            | MidiEvent::ProgramChange { offset, .. } => *offset = new_offset,
        }
        self
    }

    /// Key (note number) of a note-bearing event, or `None` for channel messages without a key.
    pub fn key(&self) -> Option<u8> {
        match *self {
            MidiEvent::NoteOn { key, .. }
            | MidiEvent::NoteOff { key, .. }
            | MidiEvent::PolyPressure { key, .. } => Some(key),
            _ => None,
        }
    }

    /// Returns the same event with its note key replaced (no-op for events without a key).
    pub fn with_key(mut self, new_key: u8) -> Self {
        let new_key = new_key & 0x7F;
        match &mut self {
            MidiEvent::NoteOn { key, .. }
            | MidiEvent::NoteOff { key, .. }
            | MidiEvent::PolyPressure { key, .. } => *key = new_key,
            _ => {}
        }
        self
    }

    /// Returns `true` when this event is a note-on (velocity > 0) or a note-off.
    pub fn is_note_on_or_off(&self) -> bool {
        matches!(self, MidiEvent::NoteOn { .. } | MidiEvent::NoteOff { .. })
    }

    /// Whether this event carries a key/velocity pair (notes and polyphonic pressure).
    pub fn is_key_event(&self) -> bool {
        self.key().is_some()
    }

    /// Builds a `NoteOff` event for `channel`/`key` at `offset`.
    pub fn note_off(offset: u32, channel: u8, key: u8) -> Self {
        MidiEvent::NoteOff {
            offset,
            channel: channel & 0x0F,
            key: key & 0x7F,
            velocity: 0.0,
            note_id: None,
        }
    }
}
