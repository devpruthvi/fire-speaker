//! Windows and macOS backend: cpal loopback capture of an output device.
//!
//! cpal opens an input stream on an output device as loopback: WASAPI loopback
//! on Windows, and a Core Audio process tap in an aggregate device on macOS
//! (14.6 or later). The stream asks for 48 kHz; when the device can't run at
//! that rate it captures at the device rate and resamples linearly.

use super::resample::Linear;
use super::{AudioSink, CHANNELS, OutputDevice, SAMPLE_RATE, Source, to_stereo};
use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

/// Samples converted per sink call.
const SCRATCH: usize = 4096;

pub struct Handle {
    _stream: cpal::Stream,
}

fn device_for(host: &cpal::Host, source: &Source) -> Result<cpal::Device> {
    match source {
        Source::SystemOutput => host.default_output_device().context("there is no default output device"),
        Source::Device(id) => {
            let parsed = id.parse().map_err(|e| anyhow!("bad device id \"{id}\": {e}"))?;
            host.device_by_id(&parsed).with_context(|| format!("output device \"{id}\" not found"))
        }
    }
}

pub fn output_devices() -> Result<Vec<OutputDevice>> {
    let host = cpal::default_host();
    let default = host.default_output_device().and_then(|d| d.id().ok());
    let mut devices = vec![];
    for device in host.output_devices()? {
        let Ok(id) = device.id() else { continue };
        let name = device.description().map(|d| d.name().to_owned()).unwrap_or_else(|_| id.to_string());
        devices.push(OutputDevice { id: id.to_string(), name, is_default: default.as_ref() == Some(&id) });
    }
    Ok(devices)
}

pub fn start(source: &Source, sink: Box<dyn AudioSink>, failed: Arc<AtomicBool>) -> Result<Handle> {
    let host = cpal::default_host();
    let device = device_for(&host, source)?;
    let label = device.description().map(|d| d.name().to_owned()).unwrap_or_else(|_| "output".into());
    let default = device.default_output_config().context("cannot read the output device's format")?;
    let channels = default.channels();

    // The sink reaches the callback only once a stream was built, so a failed
    // attempt doesn't take it along.
    let mut sink = Some(sink);
    let mut last_error = None;
    let mut rates = vec![SAMPLE_RATE];
    if default.sample_rate() != SAMPLE_RATE {
        rates.push(default.sample_rate());
    }
    for rate in rates {
        let config = cpal::StreamConfig { channels, sample_rate: rate, buffer_size: cpal::BufferSize::Default };
        let (sink_tx, sink_rx) = mpsc::sync_channel(1);
        let mut state = State::new(sink_rx, channels as usize, rate);
        let failed = failed.clone();
        let label_cb = label.clone();
        let result = device.build_input_stream::<f32, _, _>(
            config,
            move |data, _| state.process(data),
            move |e| {
                log::error!("capture of {label_cb} failed: {e}");
                if matches!(e.kind(), cpal::ErrorKind::DeviceNotAvailable) {
                    failed.store(true, Ordering::SeqCst);
                }
            },
            None,
        );
        match result {
            Ok(stream) => {
                let _ = sink_tx.send(sink.take().expect("only sent once"));
                stream.play().context("cannot start capture")?;
                log::info!("capturing {label} at {rate} Hz, {channels} channels");
                return Ok(Handle { _stream: stream });
            }
            Err(e) => {
                log::debug!("capture of {label} at {rate} Hz failed: {e}");
                last_error = Some(e);
            }
        }
    }
    bail!("cannot capture {label}: {}", last_error.map(|e| e.to_string()).unwrap_or_default())
}

/// Real-time state: downmix to stereo, resample to 48 kHz if needed, hand on.
struct State {
    incoming: mpsc::Receiver<Box<dyn AudioSink>>,
    sink: Option<Box<dyn AudioSink>>,
    channels: usize,
    stereo: Box<[f32; SCRATCH]>,
    out: Box<[f32; SCRATCH]>,
    resampler: Option<Linear>,
}

impl State {
    fn new(incoming: mpsc::Receiver<Box<dyn AudioSink>>, channels: usize, rate: u32) -> Self {
        Self {
            incoming,
            sink: None,
            channels,
            stereo: Box::new([0.0; SCRATCH]),
            out: Box::new([0.0; SCRATCH]),
            resampler: (rate != SAMPLE_RATE).then(|| Linear::new(rate, SAMPLE_RATE)),
        }
    }

    fn process(&mut self, data: &[f32]) {
        if self.sink.is_none() {
            self.sink = self.incoming.try_recv().ok();
        }
        let Some(sink) = self.sink.as_mut() else { return };
        let c = self.channels.max(1);
        // Pieces small enough that resampling up to 2x still fits in `out`.
        let frames_per_piece = SCRATCH / CHANNELS / 2;
        for piece in data.chunks(frames_per_piece * c) {
            let n = to_stereo(piece, c, &mut self.stereo[..]);
            match &mut self.resampler {
                None => sink.process(&self.stereo[..n]),
                Some(r) => {
                    let m = r.process(&self.stereo[..n], &mut self.out[..]);
                    sink.process(&self.out[..m]);
                }
            }
        }
    }
}
