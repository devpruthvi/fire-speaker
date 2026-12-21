//! Streaming session: capture → encode → RTP, plus the control channel.
//!
//! Two threads:
//! - the caller's thread runs the real-time media loop: it drains the capture
//!   ring in packet-sized blocks and sends RTP, using only pre-allocated buffers;
//! - a control thread finds the receiver, negotiates the session, sends
//!   keepalives and volume changes, reconnects when needed, and hands the media
//!   loop a ready-made pipeline over a channel.

mod gate;
mod pipeline;

use crate::capture::{self, CHANNELS, DeviceVolume};
use crate::discovery::{self, Receiver};
use crate::encode::{self, Codec, MAX_PAYLOAD};
use crate::meter;
use crate::transport::control::{
    self, FromReceiver, PROTOCOL_VERSION, Status, ToReceiver, Welcome,
};
use crate::transport::{media, rtp::HEADER_LEN};
use anyhow::{Context, Result, bail};
use pipeline::PacketPipeline;
use std::hash::{BuildHasher, RandomState};
use std::io::{IsTerminal, Write};
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(1);
/// Reconnect when the receiver has not answered for this long.
const RECEIVER_TIMEOUT: Duration = Duration::from_secs(5);
const RETRY_DELAY: Duration = Duration::from_secs(3);
const HANDSHAKE_ATTEMPTS: u32 = 6;
const HANDSHAKE_WAIT: Duration = Duration::from_millis(500);

pub struct StreamOptions {
    pub host: Option<std::net::IpAddr>,
    pub name: Option<String>,
    pub codec: Codec,
    pub latency_ms: Option<u32>,
    pub device: String,
}

/// Commands from the control thread to the media loop.
enum Command {
    Start {
        socket: UdpSocket,
        pipeline: Box<PacketPipeline>,
    },
    Stop,
}

/// Counters shared lock-free between the threads.
#[derive(Default)]
struct Shared {
    packets: AtomicU64,
    send_errors: AtomicU64,
    /// Peak level since the last status line, as f32 bits.
    peak: AtomicU32,
    sending: AtomicBool,
}

pub fn run(options: StreamOptions, stop: Arc<AtomicBool>) -> Result<()> {
    let capture = capture::start(
        &capture::CaptureOptions {
            device: options.device.clone(),
        },
        thread::current(),
    )?;
    let (samples, volume_rx, overruns, _capture_guard) = capture.split();
    let shared = Arc::new(Shared::default());
    let (commands, command_rx) = mpsc::channel();

    let control = thread::Builder::new().name("control".into()).spawn({
        let shared = shared.clone();
        let stop = stop.clone();
        let media_thread = thread::current();
        move || {
            let result = control_loop(&options, volume_rx, &commands, &shared, &stop);
            stop.store(true, Ordering::SeqCst);
            media_thread.unpark();
            result
        }
    })?;

    media_loop(samples, command_rx, &shared, &stop);
    let result = control
        .join()
        .unwrap_or_else(|_| bail!("control thread panicked"));
    let overruns = overruns.load(Ordering::Relaxed);
    if overruns > 0 {
        log::warn!("{overruns} captured samples were dropped because sending fell behind");
    }
    result
}

/// Real-time loop: no allocation, no locks, no blocking except waiting for audio.
fn media_loop(
    mut samples: rtrb::Consumer<f32>,
    commands: mpsc::Receiver<Command>,
    shared: &Shared,
    stop: &AtomicBool,
) {
    let mut active: Option<(UdpSocket, Box<PacketPipeline>)> = None;
    let mut pcm = [0f32; 48 * 20 * CHANNELS]; // up to 20 ms blocks
    let mut packet = [0u8; HEADER_LEN + MAX_PAYLOAD];
    let idle_block = encode::Codec::L16.frames_per_packet() * CHANNELS;

    while !stop.load(Ordering::Relaxed) {
        while let Ok(command) = commands.try_recv() {
            active = match command {
                Command::Start { socket, pipeline } => Some((socket, pipeline)),
                Command::Stop => None,
            };
        }
        let block = active
            .as_ref()
            .map_or(idle_block, |(_, p)| p.block_samples());
        if samples.slots() < block {
            thread::park_timeout(Duration::from_millis(5));
            continue;
        }
        let Ok(chunk) = samples.read_chunk(block) else {
            continue;
        };
        let (a, b) = chunk.as_slices();
        pcm[..a.len()].copy_from_slice(a);
        pcm[a.len()..block].copy_from_slice(b);
        chunk.commit_all();

        let pcm = &pcm[..block];
        let peak = pipeline::peak(pcm);
        shared.peak.fetch_max(peak.to_bits(), Ordering::Relaxed); // positive floats order like their bits
        let Some((socket, pipeline)) = active.as_mut() else {
            continue;
        };
        match pipeline.process(pcm, peak, &mut packet) {
            Ok(Some(len)) => match socket.send(&packet[..len]) {
                Ok(_) => _ = shared.packets.fetch_add(1, Ordering::Relaxed),
                Err(_) => _ = shared.send_errors.fetch_add(1, Ordering::Relaxed),
            },
            Ok(None) => {}
            Err(_) => _ = shared.send_errors.fetch_add(1, Ordering::Relaxed),
        }
        shared
            .sending
            .store(pipeline.is_sending(), Ordering::Relaxed);
    }
}

fn random_u32() -> u32 {
    RandomState::new().hash_one(Instant::now()) as u32
}

/// Sleeps up to `duration`, returning early (false) when asked to stop.
fn sleep_unless_stopped(stop: &AtomicBool, duration: Duration) -> bool {
    let end = Instant::now() + duration;
    while Instant::now() < end {
        if stop.load(Ordering::SeqCst) {
            return false;
        }
        thread::sleep(Duration::from_millis(100));
    }
    !stop.load(Ordering::SeqCst)
}

struct Connection {
    socket: UdpSocket,
    receiver: Receiver,
    welcome: Welcome,
    session: u32,
}

impl Connection {
    fn send(&self, message: &ToReceiver) {
        if let Err(e) = self.socket.send(&control::encode(message)) {
            log::debug!("control send failed: {e}");
        }
    }

    fn recv(&self) -> Option<FromReceiver> {
        let mut buf = [0u8; 4096];
        let n = self.socket.recv(&mut buf).ok()?;
        control::decode(&buf[..n])
    }
}

fn control_loop(
    options: &StreamOptions,
    volume_rx: mpsc::Receiver<DeviceVolume>,
    commands: &mpsc::Sender<Command>,
    shared: &Shared,
    stop: &AtomicBool,
) -> Result<()> {
    let session = random_u32();
    let sender = gethostname::gethostname().to_string_lossy().into_owned();
    let mut volume = DeviceVolume::default();
    let mut announced_wait = false;

    while !stop.load(Ordering::SeqCst) {
        let receiver = match discovery::resolve(options.host, options.name.as_deref(), stop) {
            Ok(Some(r)) => r,
            Ok(None) => break, // stopped
            Err(e) => {
                if !announced_wait {
                    log::warn!("{e:#}; retrying");
                    announced_wait = true;
                }
                sleep_unless_stopped(stop, RETRY_DELAY);
                continue;
            }
        };
        let connection = match connect(&receiver, session, &sender, stop) {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(e) => {
                if !announced_wait {
                    log::warn!("{e:#}; retrying");
                    announced_wait = true;
                }
                sleep_unless_stopped(stop, RETRY_DELAY);
                continue;
            }
        };
        announced_wait = false;
        while let Ok(v) = volume_rx.try_recv() {
            volume = v;
        }
        match stream_to(
            &connection,
            options,
            &volume_rx,
            &mut volume,
            commands,
            shared,
            stop,
        ) {
            Ok(()) => {}
            Err(e) => {
                if e.downcast_ref::<Fatal>().is_some() {
                    return Err(e);
                }
                log::warn!("{e:#}; reconnecting");
            }
        }
        let _ = commands.send(Command::Stop);
        if stop.load(Ordering::SeqCst) {
            connection.send(&ToReceiver::Stop { session });
            log::info!("stopped streaming to {}", connection.welcome.receiver);
            break;
        }
        sleep_unless_stopped(stop, Duration::from_secs(1));
    }
    Ok(())
}

/// An error that reconnecting can't fix.
#[derive(Debug)]
struct Fatal(String);
impl std::fmt::Display for Fatal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Fatal {}

fn connect(
    receiver: &Receiver,
    session: u32,
    sender: &str,
    stop: &AtomicBool,
) -> Result<Option<Connection>> {
    let any: SocketAddr = if receiver.control.is_ipv4() {
        "0.0.0.0:0".parse()?
    } else {
        "[::]:0".parse()?
    };
    let socket = UdpSocket::bind(any)?;
    socket.connect(receiver.control)?;
    socket.set_read_timeout(Some(Duration::from_millis(200)))?;
    let mut connection = Connection {
        socket,
        receiver: receiver.clone(),
        welcome: Welcome {
            v: 0,
            session,
            receiver: String::new(),
            model: String::new(),
            platform: String::new(),
            codecs: vec![],
            media_port: 0,
        },
        session,
    };
    for _ in 0..HANDSHAKE_ATTEMPTS {
        if stop.load(Ordering::SeqCst) {
            return Ok(None);
        }
        connection.send(&ToReceiver::Hello {
            v: PROTOCOL_VERSION,
            session,
            sender,
        });
        let deadline = Instant::now() + HANDSHAKE_WAIT;
        while Instant::now() < deadline {
            match connection.recv() {
                Some(FromReceiver::Welcome(w)) if w.session == session => {
                    connection.welcome = w;
                    return Ok(Some(connection));
                }
                Some(FromReceiver::Error { message, .. }) => {
                    bail!("{} refused: {message}", receiver.label())
                }
                _ => {}
            }
        }
    }
    bail!(
        "no answer from {} on {}; is the Fire Speaker app installed and running there?",
        receiver.label(),
        receiver.control
    )
}

fn stream_to(
    connection: &Connection,
    options: &StreamOptions,
    volume_rx: &mpsc::Receiver<DeviceVolume>,
    volume: &mut DeviceVolume,
    commands: &mpsc::Sender<Command>,
    shared: &Shared,
    stop: &AtomicBool,
) -> Result<()> {
    let w = &connection.welcome;
    let session = connection.session;
    if w.v > PROTOCOL_VERSION {
        log::warn!(
            "{} speaks protocol v{}, we speak v{PROTOCOL_VERSION}; consider updating",
            w.receiver,
            w.v
        );
    }
    let codec = negotiate(options.codec, &w.codecs)?;
    let format = ToReceiver::Format {
        session,
        codec: codec.name(),
        rate: capture::SAMPLE_RATE,
        channels: CHANNELS as u32,
        ptime_ms: codec.ptime_ms(),
        payload_type: codec.payload_type(),
        latency_ms: options.latency_ms,
    };
    connection.send(&format);

    let media_addr = SocketAddr::new(connection.receiver.control.ip(), w.media_port);
    let pipeline = PacketPipeline::new(
        encode::new(codec)?,
        session,
        random_u32() as u16,
        random_u32(),
    );
    commands
        .send(Command::Start {
            socket: media::socket_for(media_addr).context("media socket")?,
            pipeline: Box::new(pipeline),
        })
        .map_err(|_| anyhow::anyhow!("media loop has exited"))?;
    discovery::remember(&connection.receiver, w);
    log::info!(
        "streaming {} to {} ({}, {}) at {}",
        codec.name().to_uppercase(),
        w.receiver,
        w.model,
        w.platform,
        media_addr
    );

    let mut status = Status::default();
    let mut last_reply = Instant::now();
    let mut last_keepalive = Instant::now() - KEEPALIVE_INTERVAL;
    let mut last_report = Instant::now();
    let mut last_packets = 0;
    let tty = std::io::stderr().is_terminal();

    loop {
        if stop.load(Ordering::SeqCst) {
            if tty {
                eprintln!();
            }
            return Ok(());
        }
        let mut changed = false;
        while let Ok(v) = volume_rx.try_recv() {
            changed |= v != *volume;
            *volume = v;
        }
        if changed {
            connection.send(&ToReceiver::Volume {
                session,
                volume: volume.gain,
                muted: volume.muted,
            });
        }
        if last_keepalive.elapsed() >= KEEPALIVE_INTERVAL {
            connection.send(&ToReceiver::Keepalive {
                session,
                volume: volume.gain,
                muted: volume.muted,
            });
            last_keepalive = Instant::now();
        }
        match connection.recv() {
            Some(FromReceiver::Status(s)) if s.session == session => {
                last_reply = Instant::now();
                if !s.format {
                    connection.send(&format);
                }
                status = s;
            }
            Some(FromReceiver::FormatOk { session: s }) if s == session => {
                last_reply = Instant::now()
            }
            Some(FromReceiver::Error {
                session: s,
                message,
            }) if s.is_none_or(|s| s == session as i64) => {
                if message.contains("codec") || message.contains("supported") {
                    return Err(
                        Fatal(format!("{} refused the stream: {message}", w.receiver)).into(),
                    );
                }
                bail!("{} reported: {message}", w.receiver);
            }
            Some(FromReceiver::Stop { session: s, reason }) if s == session => {
                bail!(
                    "{} ended the session: {}",
                    w.receiver,
                    reason.unwrap_or_default()
                );
            }
            _ => {}
        }
        if last_reply.elapsed() > RECEIVER_TIMEOUT {
            bail!("{} stopped responding", w.receiver);
        }

        let report_every = if tty {
            Duration::from_millis(500)
        } else {
            Duration::from_secs(60)
        };
        if last_report.elapsed() >= report_every {
            let packets = shared.packets.load(Ordering::Relaxed);
            let rate = (packets - last_packets) as f64 / last_report.elapsed().as_secs_f64();
            last_packets = packets;
            last_report = Instant::now();
            let peak = f32::from_bits(shared.peak.swap(0, Ordering::Relaxed));
            let line = status_line(
                &status,
                peak,
                rate,
                shared.sending.load(Ordering::Relaxed),
                volume,
            );
            if tty {
                let mut err = std::io::stderr();
                let _ = write!(err, "\r{line:<110}");
                let _ = err.flush();
            } else {
                log::info!("{line}");
            }
        }
    }
}

fn negotiate(requested: Codec, offered: &[String]) -> Result<Codec> {
    if offered.iter().any(|c| c == requested.name()) {
        return Ok(requested);
    }
    if offered.iter().any(|c| c == Codec::L16.name()) {
        log::warn!("receiver doesn't support {}; using L16", requested.name());
        return Ok(Codec::L16);
    }
    Err(Fatal(format!(
        "receiver supports none of our codecs (offers {offered:?})"
    ))
    .into())
}

fn status_line(
    s: &Status,
    peak: f32,
    packet_rate: f64,
    sending: bool,
    volume: &DeviceVolume,
) -> String {
    let level = if sending && packet_rate > 0.0 {
        format!(
            "{:>6.1} dB {}",
            meter::dbfs(peak).max(-99.9),
            meter::bar(meter::dbfs(peak), 12)
        )
    } else {
        format!("{:<22}", "silent (not sending)")
    };
    let vol = if volume.muted {
        "muted".into()
    } else {
        format!("{:.0}%", volume.slider_percent())
    };
    format!(
        "{level}  {packet_rate:>3.0} pkt/s  buffer {:>3.0}/{:.0} ms  output {:>3.0} ms  loss {:.1}%  underruns {}  vol {vol}",
        s.buffer_ms, s.target_ms, s.output_ms, s.loss_pct, s.underruns
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiation_prefers_requested_then_l16() {
        let both = vec!["l16".to_string(), "opus".to_string()];
        assert_eq!(negotiate(Codec::Opus, &both).unwrap(), Codec::Opus);
        assert_eq!(negotiate(Codec::Opus, &both[..1]).unwrap(), Codec::L16);
        assert!(negotiate(Codec::L16, &["opus".to_string()]).is_err());
    }
}
