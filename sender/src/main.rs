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
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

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
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or(if cli.verbose {
            "fire_speaker=debug"
        } else {
            "fire_speaker=info"
        }),
    )
    .format_target(false)
    .init();

    match cli.command {
        Command::List => discovery::list(),
        Command::Monitor { device } => monitor(&device),
        Command::Stream {
            host,
            name,
            codec,
            latency_ms,
            device,
        } => stream::run(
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

fn monitor(device: &str) -> Result<()> {
    let stop = stop_flag()?;
    let mut capture = capture::start(
        &capture::CaptureOptions {
            device: device.to_owned(),
        },
        std::thread::current(),
    )?;
    eprintln!(
        "Capturing the monitor of \"{device}\". Play something to Fire Speaker; Ctrl-C to quit."
    );

    let mut volume = capture::DeviceVolume::default();
    let mut peaks = [0f32; capture::CHANNELS];
    let mut channel = 0;
    let mut frames = 0usize;
    let mut last_print = Instant::now();
    let mut out = std::io::stderr();

    while !stop.load(Ordering::SeqCst) {
        let available = capture.samples.slots();
        if available > 0
            && let Ok(chunk) = capture.samples.read_chunk(available)
        {
            let (a, b) = chunk.as_slices();
            for &s in a.iter().chain(b) {
                peaks[channel] = peaks[channel].max(s.abs());
                channel = (channel + 1) % capture::CHANNELS;
            }
            frames += available / capture::CHANNELS;
            chunk.commit_all();
        }
        while let Ok(v) = capture.volume.try_recv() {
            volume = v;
        }

        if last_print.elapsed() >= Duration::from_millis(100) {
            let vol = if volume.muted {
                "muted".to_string()
            } else {
                format!("{:3.0}%", volume.slider_percent())
            };
            if frames == 0 {
                write!(
                    out,
                    "\r  idle: nothing is playing to this device{:30}vol {vol}  ",
                    ""
                )?;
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
            peaks = [0.0; capture::CHANNELS];
            frames = 0;
            last_print = Instant::now();
        }
        std::thread::park_timeout(Duration::from_millis(20));
    }
    eprintln!();
    let overruns = capture.overruns.load(Ordering::Relaxed);
    if overruns > 0 {
        log::warn!("{overruns} samples were dropped because the reader fell behind");
    }
    Ok(())
}
