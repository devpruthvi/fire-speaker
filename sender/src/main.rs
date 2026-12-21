//! Fire Speaker sender: captures computer audio and streams it to a Fire TV.

mod capture;
mod discovery;
mod encode;
mod meter;
mod stream;
mod transport;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use std::io::Write;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

/// Default output device to capture: the sink named `fire-speaker`.
const DEFAULT_DEVICE: &str = "fire-speaker";

#[derive(Parser)]
#[command(name = "fire-speaker", version, about)]
struct Cli {
    /// Show debug logging.
    #[arg(short, long, global = true)]
    verbose: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List Fire Speaker receivers on the local network.
    List,
    /// Capture the Fire Speaker output and stream it to a receiver.
    Stream {
        /// Receiver address; skips mDNS discovery.
        #[arg(long)]
        host: Option<IpAddr>,
        /// Receiver name (mDNS instance) to connect to; default: the last one used.
        #[arg(long, conflicts_with = "host")]
        name: Option<String>,
        /// Audio codec on the wire.
        #[arg(long, value_enum, default_value_t = Codec::L16)]
        codec: Codec,
        /// Receiver jitter-buffer target in milliseconds (20-150).
        /// Default: the receiver's own setting.
        #[arg(long, value_parser = clap::value_parser!(u32).range(20..=150))]
        latency_ms: Option<u32>,
        /// Output device (PipeWire sink name) to capture.
        #[arg(long, default_value = DEFAULT_DEVICE)]
        device: String,
    },
    /// Show live levels of the captured output, without streaming.
    Monitor {
        /// Output device (PipeWire sink name) to capture.
        #[arg(long, default_value = DEFAULT_DEVICE)]
        device: String,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Codec {
    /// Uncompressed 16-bit PCM (RFC 3551). Best on Ethernet.
    L16,
    /// Opus (RFC 7587). Best on Wi-Fi.
    Opus,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(if cli.verbose {
        "fire_speaker=debug"
    } else {
        "fire_speaker=info"
    }))
    .format_target(false)
    .init();

    match cli.command {
        Command::List => discovery::list(),
        Command::Monitor { device } => monitor(&device),
        Command::Stream { host, name, codec, latency_ms, device } => stream::run(
            stream::StreamOptions {
                host,
                name,
                codec: match codec {
                    Codec::L16 => encode::Codec::L16,
                    Codec::Opus => encode::Codec::Opus,
                },
                latency_ms,
                device,
            },
            stop_flag()?,
        ),
    }
}

/// Sets a flag and wakes the current thread on Ctrl-C or SIGTERM.
fn stop_flag() -> Result<Arc<AtomicBool>> {
    let stop = Arc::new(AtomicBool::new(false));
    let main = std::thread::current();
    let flag = stop.clone();
    ctrlc::set_handler(move || {
        flag.store(true, Ordering::SeqCst);
        main.unpark();
    })?;
    Ok(stop)
}

/// Meter for `monitor`: per-channel peaks, updated lock-free from the audio thread.
#[derive(Default)]
struct Meter {
    peaks: [AtomicU32; capture::CHANNELS],
    frames: AtomicU64,
}

struct MeterSink(Arc<Meter>);

impl capture::AudioSink for MeterSink {
    fn process(&mut self, samples: &[f32]) {
        for frame in samples.as_chunks::<{ capture::CHANNELS }>().0 {
            for (peak, s) in self.0.peaks.iter().zip(frame) {
                peak.fetch_max(s.abs().to_bits(), Ordering::Relaxed);
            }
        }
        self.0.frames.fetch_add((samples.len() / capture::CHANNELS) as u64, Ordering::Relaxed);
    }
}

fn monitor(device: &str) -> Result<()> {
    let stop = stop_flag()?;
    let meter = Arc::new(Meter::default());
    let capture =
        capture::start(&capture::CaptureOptions { device: device.to_owned() }, Box::new(MeterSink(meter.clone())))?;
    eprintln!("Capturing the monitor of \"{device}\". Play something to Fire Speaker; Ctrl-C to quit.");

    let mut volume = capture::DeviceVolume::default();
    let mut out = std::io::stderr();
    while !stop.load(Ordering::SeqCst) {
        std::thread::park_timeout(Duration::from_millis(100));
        if capture.failed() {
            anyhow::bail!("capture stopped: the output device is gone");
        }
        while let Ok(v) = capture.volume.try_recv() {
            volume = v;
        }
        let peaks = meter.peaks.each_ref().map(|p| f32::from_bits(p.swap(0, Ordering::Relaxed)));
        let frames = meter.frames.swap(0, Ordering::Relaxed);
        let vol = if volume.muted { "muted".to_string() } else { format!("{:3.0}%", volume.slider_percent()) };
        if frames == 0 {
            write!(out, "\r  idle: nothing is playing to this device{:30}vol {vol}  ", "")?;
        } else {
            let (l, r) = (meter::dbfs(peaks[0]), meter::dbfs(peaks[1]));
            write!(
                out,
                "\r  L {} {:6.1} dB   R {} {:6.1} dB   vol {vol}  ",
                meter::bar(l, 20),
                l.max(-99.9),
                meter::bar(r, 20),
                r.max(-99.9),
            )?;
        }
        out.flush()?;
    }
    eprintln!();
    Ok(())
}
