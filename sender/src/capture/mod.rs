//! Audio capture.
//!
//! Every backend delivers interleaved stereo `f32` samples at [`SAMPLE_RATE`] into a
//! lock-free ring buffer, and reports the volume of the captured output device.
//! Only the PipeWire backend exists today; macOS and Windows backends plug in here.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::mpsc;
use std::thread::Thread;

#[cfg(target_os = "linux")]
mod pipewire;

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;

/// Ring buffer length: plenty of slack for a stalled consumer.
const RING_SECONDS: usize = 1;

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
        Self {
            gain: 1.0,
            muted: false,
        }
    }
}

pub struct CaptureOptions {
    /// Name of the output device (PipeWire sink) whose audio is captured.
    pub device: String,
}

/// A running capture. Dropping it stops the backend.
pub struct Capture {
    /// Interleaved stereo samples.
    pub samples: rtrb::Consumer<f32>,
    /// Volume changes of the captured device.
    pub volume: mpsc::Receiver<DeviceVolume>,
    /// Samples discarded because the consumer fell behind.
    pub overruns: Arc<AtomicU64>,
    _backend: Backend,
}

impl Capture {
    /// Splits the capture so its parts can move to different threads. Capture
    /// stops when the returned guard is dropped.
    pub fn split(
        self,
    ) -> (
        rtrb::Consumer<f32>,
        mpsc::Receiver<DeviceVolume>,
        Arc<AtomicU64>,
        CaptureGuard,
    ) {
        (
            self.samples,
            self.volume,
            self.overruns,
            CaptureGuard(self._backend),
        )
    }
}

/// Keeps the capture backend running.
pub struct CaptureGuard(#[allow(dead_code)] Backend);

#[cfg(target_os = "linux")]
type Backend = pipewire::Handle;
#[cfg(not(target_os = "linux"))]
type Backend = ();

/// Starts capturing. `waker` is unparked whenever new samples are available.
pub fn start(options: &CaptureOptions, waker: Thread) -> anyhow::Result<Capture> {
    let (producer, samples) = rtrb::RingBuffer::new(SAMPLE_RATE as usize * CHANNELS * RING_SECONDS);
    let (volume_tx, volume) = mpsc::channel();
    let overruns = Arc::new(AtomicU64::new(0));

    #[cfg(target_os = "linux")]
    let backend = pipewire::start(
        &options.device,
        producer,
        waker,
        overruns.clone(),
        volume_tx,
    )?;
    #[cfg(not(target_os = "linux"))]
    let backend = {
        let _ = (options, producer, waker, volume_tx);
        anyhow::bail!("no capture backend for this platform yet");
    };

    Ok(Capture {
        samples,
        volume,
        overruns,
        _backend: backend,
    })
}
