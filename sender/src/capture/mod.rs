//! Audio capture.
//!
//! A backend calls an [`AudioSink`] on its real-time audio thread with
//! interleaved stereo `f32` samples at [`SAMPLE_RATE`], and reports the volume
//! of the captured output device where the platform exposes it.
//!
//! - Linux: PipeWire. Captures the monitor of a sink: the default output, any
//!   named sink, or the Fire Speaker virtual output ([`VirtualOutput`]).
//! - Windows and macOS: cpal loopback (WASAPI loopback; a Core Audio tap on
//!   macOS 14.6 and later) of the default or a chosen output device.

use serde::Serialize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

#[cfg(any(target_os = "windows", target_os = "macos"))]
mod loopback;
#[cfg(target_os = "linux")]
mod pipewire;
#[cfg_attr(target_os = "linux", allow(dead_code))]
mod resample;

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;

/// Name of the Fire Speaker virtual output device (a PipeWire sink on Linux).
pub const VIRTUAL_OUTPUT: &str = "fire-speaker";

/// Receives captured audio on the backend's real-time thread.
///
/// Implementations must not allocate, lock or block: they run inside the
/// audio graph's cycle.
pub trait AudioSink: Send + 'static {
    /// Interleaved stereo samples; the length is always a multiple of [`CHANNELS`].
    fn process(&mut self, samples: &[f32]);
}

/// Volume of the captured output device, as set in the desktop's volume control.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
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

/// What to capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Everything the computer plays on its default output device.
    SystemOutput,
    /// One output device, by its [`OutputDevice::id`].
    Device(String),
}

/// An output device that can be captured.
#[derive(Debug, Clone, Serialize)]
pub struct OutputDevice {
    /// Stable identifier: the PipeWire node name, or cpal's device id.
    pub id: String,
    /// Name for people.
    pub name: String,
    pub is_default: bool,
}

pub struct CaptureOptions {
    pub source: Source,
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
#[cfg(any(target_os = "windows", target_os = "macos"))]
type Backend = loopback::Handle;
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
type Backend = ();

pub fn start(options: &CaptureOptions, sink: Box<dyn AudioSink>) -> anyhow::Result<Capture> {
    let (volume_tx, volume) = mpsc::channel();
    let failed = Arc::new(AtomicBool::new(false));

    #[cfg(target_os = "linux")]
    let backend = pipewire::start(&options.source, sink, volume_tx, failed.clone())?;
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let backend = {
        drop(volume_tx);
        loopback::start(&options.source, sink, failed.clone())?
    };
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    let backend = {
        let _ = (options, sink, volume_tx, &failed);
        anyhow::bail!("no capture backend for this platform");
    };

    Ok(Capture { volume, failed, _backend: backend })
}

/// Output devices that can be captured, default first.
pub fn output_devices() -> anyhow::Result<Vec<OutputDevice>> {
    #[cfg(target_os = "linux")]
    let mut devices = pipewire::output_devices()?;
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let mut devices = loopback::output_devices()?;
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    let mut devices: Vec<OutputDevice> = vec![];
    devices.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| a.name.cmp(&b.name)));
    Ok(devices)
}

/// The Fire Speaker output device, created by the app while it runs.
///
/// Only Linux can create one without a driver (a PipeWire null sink). If a sink
/// with that name already exists (for example from the NixOS module), it is used
/// as is and left alone.
pub struct VirtualOutput {
    #[cfg(target_os = "linux")]
    _handle: Option<pipewire::VirtualSink>,
}

impl VirtualOutput {
    /// Whether this platform can create the virtual output.
    pub const SUPPORTED: bool = cfg!(target_os = "linux");

    pub fn create() -> anyhow::Result<Self> {
        #[cfg(target_os = "linux")]
        return Ok(Self { _handle: pipewire::VirtualSink::create(VIRTUAL_OUTPUT, "Fire Speaker")? });
        #[cfg(not(target_os = "linux"))]
        anyhow::bail!("this platform needs an audio driver for a Fire Speaker output device")
    }
}

/// Downmixes interleaved frames of `channels` channels to stereo, writing into `out`.
/// Returns the number of samples written (always even). Allocation-free.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(crate) fn to_stereo(input: &[f32], channels: usize, out: &mut [f32]) -> usize {
    match channels {
        0 => 0,
        1 => {
            let n = input.len().min(out.len() / 2);
            for (i, s) in input[..n].iter().enumerate() {
                out[2 * i] = *s;
                out[2 * i + 1] = *s;
            }
            n * 2
        }
        2 => {
            let n = input.len().min(out.len()) & !1;
            out[..n].copy_from_slice(&input[..n]);
            n
        }
        c => {
            // Keep front left/right; that is what WASAPI and Core Audio put first.
            let frames = (input.len() / c).min(out.len() / 2);
            for f in 0..frames {
                out[2 * f] = input[f * c];
                out[2 * f + 1] = input[f * c + 1];
            }
            frames * 2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmix_keeps_front_pair() {
        let mut out = [0.0; 8];
        assert_eq!(to_stereo(&[0.5, -0.5], 1, &mut out), 4);
        assert_eq!(out[..4], [0.5, 0.5, -0.5, -0.5]);
        assert_eq!(to_stereo(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 3, &mut out), 4);
        assert_eq!(out[..4], [1.0, 2.0, 4.0, 5.0]);
        assert_eq!(to_stereo(&[1.0, 2.0, 3.0, 4.0], 2, &mut out), 4);
    }
}
