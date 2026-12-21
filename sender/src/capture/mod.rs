//! Audio capture.
//!
//! A backend calls an [`AudioSink`] on its real-time audio thread with
//! interleaved stereo `f32` samples at [`SAMPLE_RATE`], and reports the volume
//! of the captured output device. Only the PipeWire backend exists today;
//! macOS (Core Audio) and Windows (WASAPI loopback) backends plug in here.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

#[cfg(target_os = "linux")]
mod pipewire;

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;

/// Receives captured audio on the backend's real-time thread.
///
/// Implementations must not allocate, lock or block: they run inside the
/// audio graph's cycle.
pub trait AudioSink: Send + 'static {
    /// Interleaved stereo samples; the length is always a multiple of [`CHANNELS`].
    fn process(&mut self, samples: &[f32]);
}

/// Volume of the captured output device, as set in the desktop's volume control.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeviceVolume {
    /// Linear gain; 1.0 is 100 %.
    pub gain: f32,
    pub muted: bool,
}

impl DeviceVolume {
    /// The value desktop volume sliders show: PipeWire maps the slider cubically.
    pub fn slider_percent(&self) -> f32 {
        self.gain.max(0.0).cbrt() * 100.0
    }
}

impl Default for DeviceVolume {
    fn default() -> Self {
        Self { gain: 1.0, muted: false }
    }
}

pub struct CaptureOptions {
    /// Name of the output device (PipeWire sink) whose audio is captured.
    pub device: String,
}

/// A running capture. Dropping it stops the backend.
pub struct Capture {
    /// Volume changes of the captured device.
    pub volume: mpsc::Receiver<DeviceVolume>,
    failed: Arc<AtomicBool>,
    _backend: Backend,
}

impl Capture {
    /// True once capture has stopped for good, for example because the device was removed.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::SeqCst)
    }
}

#[cfg(target_os = "linux")]
type Backend = pipewire::Handle;
#[cfg(not(target_os = "linux"))]
type Backend = ();

pub fn start(options: &CaptureOptions, sink: Box<dyn AudioSink>) -> anyhow::Result<Capture> {
    let (volume_tx, volume) = mpsc::channel();
    let failed = Arc::new(AtomicBool::new(false));

    #[cfg(target_os = "linux")]
    let backend = pipewire::start(&options.device, sink, volume_tx, failed.clone())?;
    #[cfg(not(target_os = "linux"))]
    let backend = {
        let _ = (options, sink, volume_tx, &failed);
        anyhow::bail!("no capture backend for this platform yet");
    };

    Ok(Capture { volume, failed, _backend: backend })
}
