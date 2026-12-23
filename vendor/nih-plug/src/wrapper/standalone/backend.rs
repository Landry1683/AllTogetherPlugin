use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use crate::prelude::{AuxiliaryBuffers, PluginNoteEvent, Transport};

mod cpal;
mod dummy;
mod jack;

pub use self::cpal::CpalMidir;
pub use self::dummy::Dummy;
pub use self::jack::Jack;
pub use crate::buffer::Buffer;
pub use crate::plugin::Plugin;

/// An audio+MIDI backend for the standalone wrapper.
pub trait Backend<P: Plugin>: 'static + Send + Sync {
    /// Start processing audio and MIDI on this thread. The process callback will be called whenever
    /// there's a new block of audio to be processed. The process callback receives the audio
    /// buffers for the wrapped plugin's outputs. Any inputs will have already been copied to this
    /// buffer. This will block until the process callback returns `false`.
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
    );

    /// Called by the wrapper before processing starts. Backends that can reconfigure the audio
    /// stream at runtime invoke `callback(sample_rate, max_buffer_size)` while no audio callback is
    /// running so the wrapped plugin can be reinitialized for the new sample rate.
    fn set_reconfigure_callback(&mut self, _callback: Box<dyn Fn(f32, u32) + Send + Sync>) {}

    /// Called by the wrapper with the flag that becomes `true` when the window closes and the
    /// audio thread must terminate. Backends that keep their own control loop can poll it.
    fn set_terminate_flag(&mut self, _flag: Arc<AtomicBool>) {}
}
