//! Fire Speaker sender: captures computer audio and streams it to a Fire TV.

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use fire_speaker::capture::{self, DeviceVolume, Source};
use fire_speaker::stream::{self, Event, Report};
use fire_speaker::{discovery, encode, meter};
use std::io::{IsTerminal, Write};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What to capture: `--system-audio`, `--device <id>`, or by default the Fire
/// Speaker output device on Linux and the system audio elsewhere.
#[derive(clap::Args)]
struct SourceArgs {
    /// Output device to capture (see `fire-speaker devices`).
    #[arg(long, conflicts_with = "system_audio")]
    device: Option<String>,
    /// Capture everything the computer plays on its default output.
    #[arg(long)]
    system_audio: bool,
}

impl SourceArgs {
    fn source(&self) -> Source {
        match (&self.device, self.system_audio) {
            (Some(d), _) => Source::Device(d.clone()),
            (None, true) => Source::SystemOutput,
            (None, false) if cfg!(target_os = "linux") => Source::Device(capture::VIRTUAL_OUTPUT.into()),
            (None, false) => Source::SystemOutput,
        }
    }
}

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
    /// List the output devices that can be captured.
    Devices,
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
        #[command(flatten)]
        source: SourceArgs,
    },
    /// Show live levels of the captured output, without streaming.
    Monitor {
        #[command(flatten)]
        source: SourceArgs,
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
        Command::Devices => devices(),
        Command::Monitor { source } => monitor(&source.source()),
        Command::Stream { host, name, codec, latency_ms, source } => stream::run(
            stream::StreamOptions {
                host,
                name,
                codec: match codec {
                    Codec::L16 => encode::Codec::L16,
                    Codec::Opus => encode::Codec::Opus,
                },
                latency_ms,
                source: source.source(),
            },
            stop_flag()?,
            &StatusPrinter::default(),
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

fn devices() -> Result<()> {
    for d in capture::output_devices()? {
        let mark = if d.is_default { "  (default)" } else { "" };
        println!("{:<40} {}{mark}", d.name, d.id);
    }
    Ok(())
}

fn monitor(source: &Source) -> Result<()> {
    let stop = stop_flag()?;
    let meter = Arc::new(Meter::default());
    let capture =
        capture::start(&capture::CaptureOptions { source: source.clone() }, Box::new(MeterSink(meter.clone())))?;
    let what = match source {
        Source::SystemOutput => "the system audio".to_owned(),
        Source::Device(d) => format!("\"{d}\""),
    };
    eprintln!("Capturing {what}. Play something; Ctrl-C to quit.");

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
        let vol = volume_text(&volume);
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

/// Prints stream reports: a live line on a terminal, a log line a minute otherwise.
struct StatusPrinter {
    tty: bool,
    last_log: Mutex<Option<Instant>>,
}

impl Default for StatusPrinter {
    fn default() -> Self {
        Self { tty: std::io::stderr().is_terminal(), last_log: Mutex::new(None) }
    }
}

impl stream::Observer for StatusPrinter {
    fn event(&self, event: Event) {
        match event {
            Event::Report(report) => {
                let line = status_line(&report);
                if self.tty {
                    let mut err = std::io::stderr();
                    let _ = write!(err, "\r{line:<110}");
                    let _ = err.flush();
                } else {
                    let mut last = self.last_log.lock().unwrap();
                    if last.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
                        *last = Some(Instant::now());
                        log::info!("{line}");
                    }
                }
            }
            Event::Stopped | Event::Waiting { .. } if self.tty => eprintln!(),
            _ => {}
        }
    }
}

fn status_line(r: &Report) -> String {
    let s = &r.status;
    let level = if r.sending && r.packet_rate > 0.0 {
        format!("{:>6.1} dB {}", r.peak_db.max(-99.9), meter::bar(r.peak_db, 12))
    } else {
        format!("{:<22}", "silent (not sending)")
    };
    let vol = volume_text(&r.volume);
    format!(
        "{level}  {:>3.0} pkt/s  buffer {:>3.0}/{:.0} ms  output {:>3.0} ms  loss {:.1}%  underruns {}  vol {vol}",
        r.packet_rate, s.buffer_ms, s.target_ms, s.output_ms, s.loss_pct, s.underruns
    )
}

fn volume_text(v: &DeviceVolume) -> String {
    if v.muted { "muted".into() } else { format!("{:.0}%", v.slider_percent()) }
}
