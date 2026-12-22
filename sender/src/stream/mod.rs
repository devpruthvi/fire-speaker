//! Streaming session: capture → encode → RTP, plus the control channel.
//!
//! - [`StreamSink`] runs on the capture backend's real-time thread: it regroups
//!   audio into packet-sized blocks, encodes, packs RTP and sends it on a
//!   non-blocking socket. It never allocates, locks or blocks.
//! - The control thread finds the receiver, negotiates the session, sends
//!   keepalives and volume changes, reconnects when needed, and hands the sink
//!   ready-made pipelines over a bounded channel. Replaced pipelines come back to
//!   the control thread, so nothing is freed on the real-time thread.

mod gate;
mod pipeline;

use crate::capture::{self, AudioSink, CHANNELS, DeviceVolume, Source};
use crate::discovery::{self, Receiver};
use crate::encode::{self, Codec, MAX_PAYLOAD};
use crate::meter;
use crate::transport::control::{self, FromReceiver, PROTOCOL_VERSION, Status, ToReceiver, Welcome};
use crate::transport::{media, rtp::HEADER_LEN};
use anyhow::{Context, Result, bail};
use pipeline::PacketPipeline;
use std::hash::{BuildHasher, RandomState};
use serde::Serialize;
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
/// Largest block: 20 ms of stereo audio.
const MAX_BLOCK: usize = 48 * 20 * CHANNELS;

pub struct StreamOptions {
    pub host: Option<std::net::IpAddr>,
    pub name: Option<String>,
    pub codec: Codec,
    pub latency_ms: Option<u32>,
    pub source: Source,
}

/// What the stream is doing, for a user interface.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Event {
    /// Looking for the receiver on the network.
    Searching,
    /// Found it; handshaking.
    Connecting { receiver: String, address: String },
    /// Audio is flowing (or ready to, once something plays).
    Streaming { receiver: String, model: String, platform: String, codec: String, address: String },
    /// Periodic statistics while streaming.
    Report(Report),
    /// Something went wrong; retrying shortly.
    Waiting { message: String },
    /// The stream has ended.
    Stopped,
}

/// Statistics, sent every [`REPORT_INTERVAL`] while streaming.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    /// The receiver's own view: buffer, loss, underruns.
    pub status: Status,
    /// Peak level of the captured audio since the last report, in dBFS (at least -120).
    pub peak_db: f32,
    pub packet_rate: f64,
    /// False while silence suppression holds packets back.
    pub sending: bool,
    pub volume: DeviceVolume,
}

pub const REPORT_INTERVAL: Duration = Duration::from_millis(250);

/// Receives [`Event`]s from the control thread.
pub trait Observer: Send + Sync {
    fn event(&self, event: Event);
}

impl<F: Fn(Event) + Send + Sync> Observer for F {
    fn event(&self, event: Event) {
        self(event)
    }
}

/// A connected media path: where to send and how to encode.
struct Active {
    socket: UdpSocket,
    pipeline: PacketPipeline,
}

/// Commands from the control thread to the real-time sink.
enum Command {
    Start(Box<Active>),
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

/// Real-time half of the stream. See the module docs.
struct StreamSink {
    commands: mpsc::Receiver<Command>,
    retired: mpsc::SyncSender<Box<Active>>,
    active: Option<Box<Active>>,
    block: Box<[f32; MAX_BLOCK]>,
    filled: usize,
    packet: Box<[u8; HEADER_LEN + MAX_PAYLOAD]>,
    shared: Arc<Shared>,
}

impl StreamSink {
    fn retire(&mut self) {
        if let Some(old) = self.active.take() {
            // Normally goes back to the control thread; if that queue is full, drop here.
            let _ = self.retired.try_send(old);
        }
    }

    fn block_samples(&self) -> usize {
        self.active.as_ref().map_or(Codec::L16.frames_per_packet() * CHANNELS, |a| a.pipeline.block_samples())
    }

    fn flush(&mut self, len: usize) {
        let pcm = &self.block[..len];
        let peak = pipeline::peak(pcm);
        // Positive floats order like their bit patterns.
        self.shared.peak.fetch_max(peak.to_bits(), Ordering::Relaxed);
        let Some(active) = self.active.as_mut() else { return };
        match active.pipeline.process(pcm, peak, &mut self.packet[..]) {
            Ok(Some(n)) => match active.socket.send(&self.packet[..n]) {
                Ok(_) => _ = self.shared.packets.fetch_add(1, Ordering::Relaxed),
                Err(_) => _ = self.shared.send_errors.fetch_add(1, Ordering::Relaxed),
            },
            Ok(None) => {}
            Err(_) => _ = self.shared.send_errors.fetch_add(1, Ordering::Relaxed),
        }
        self.shared.sending.store(active.pipeline.is_sending(), Ordering::Relaxed);
    }
}

impl AudioSink for StreamSink {
    fn process(&mut self, mut samples: &[f32]) {
        while let Ok(command) = self.commands.try_recv() {
            self.retire();
            if let Command::Start(active) = command {
                self.active = Some(active);
            }
            self.filled = 0;
        }
        let block = self.block_samples();
        while !samples.is_empty() {
            let n = (block - self.filled).min(samples.len());
            self.block[self.filled..self.filled + n].copy_from_slice(&samples[..n]);
            self.filled += n;
            samples = &samples[n..];
            if self.filled == block {
                self.flush(block);
                self.filled = 0;
            }
        }
    }
}

/// Streams until `stop` is set or an error that reconnecting can't fix.
pub fn run(options: StreamOptions, stop: Arc<AtomicBool>, observer: &dyn Observer) -> Result<()> {
    let shared = Arc::new(Shared::default());
    let (commands, command_rx) = mpsc::sync_channel(4);
    let (retired_tx, retired) = mpsc::sync_channel(4);
    let sink = StreamSink {
        commands: command_rx,
        retired: retired_tx,
        active: None,
        block: Box::new([0.0; MAX_BLOCK]),
        filled: 0,
        packet: Box::new([0; HEADER_LEN + MAX_PAYLOAD]),
        shared: shared.clone(),
    };
    let capture = capture::start(&capture::CaptureOptions { source: options.source.clone() }, Box::new(sink))?;
    let links = Links {
        capture: &capture,
        volume_rx: &capture.volume,
        commands: &commands,
        retired: &retired,
        shared: &shared,
        stop: &stop,
        observer,
    };
    let result = control_loop(&options, &links);
    observer.event(Event::Stopped);
    drop(capture);
    let errors = shared.send_errors.load(Ordering::Relaxed);
    if errors > 0 {
        log::debug!("{errors} packets could not be sent");
    }
    result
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

/// The control thread's links to the capture and the real-time sink.
struct Links<'a> {
    capture: &'a capture::Capture,
    volume_rx: &'a mpsc::Receiver<DeviceVolume>,
    commands: &'a mpsc::SyncSender<Command>,
    retired: &'a mpsc::Receiver<Box<Active>>,
    shared: &'a Shared,
    stop: &'a AtomicBool,
    observer: &'a dyn Observer,
}

fn control_loop(options: &StreamOptions, links: &Links) -> Result<()> {
    let Links { volume_rx, commands, stop, observer, .. } = *links;
    let session = random_u32();
    let sender = gethostname::gethostname().to_string_lossy().into_owned();
    let mut volume = DeviceVolume::default();
    let mut announced_wait = false;

    while !stop.load(Ordering::SeqCst) {
        observer.event(Event::Searching);
        let receiver = match discovery::resolve(options.host, options.name.as_deref(), stop) {
            Ok(Some(r)) => r,
            Ok(None) => break, // stopped
            Err(e) => {
                if !announced_wait {
                    log::warn!("{e:#}; retrying");
                    announced_wait = true;
                }
                observer.event(Event::Waiting { message: format!("{e:#}") });
                sleep_unless_stopped(stop, RETRY_DELAY);
                continue;
            }
        };
        observer.event(Event::Connecting { receiver: receiver.label(), address: receiver.control.to_string() });
        let connection = match connect(&receiver, session, &sender, stop) {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(e) => {
                if !announced_wait {
                    log::warn!("{e:#}; retrying");
                    announced_wait = true;
                }
                observer.event(Event::Waiting { message: format!("{e:#}") });
                sleep_unless_stopped(stop, RETRY_DELAY);
                continue;
            }
        };
        announced_wait = false;
        while let Ok(v) = volume_rx.try_recv() {
            volume = v;
        }
        match stream_to(&connection, options, links, &mut volume) {
            Ok(()) => {}
            Err(e) => {
                if e.downcast_ref::<Fatal>().is_some() {
                    return Err(e);
                }
                log::warn!("{e:#}; reconnecting");
                observer.event(Event::Waiting { message: format!("{e:#}") });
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

fn connect(receiver: &Receiver, session: u32, sender: &str, stop: &AtomicBool) -> Result<Option<Connection>> {
    let any: SocketAddr = if receiver.control.is_ipv4() { "0.0.0.0:0".parse()? } else { "[::]:0".parse()? };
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
        connection.send(&ToReceiver::Hello { v: PROTOCOL_VERSION, session, sender });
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

fn stream_to(connection: &Connection, options: &StreamOptions, links: &Links, volume: &mut DeviceVolume) -> Result<()> {
    let Links { volume_rx, commands, retired, shared, stop, observer, .. } = *links;
    let w = &connection.welcome;
    let session = connection.session;
    if w.v > PROTOCOL_VERSION {
        log::warn!("{} speaks protocol v{}, we speak v{PROTOCOL_VERSION}; consider updating", w.receiver, w.v);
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
    let pipeline = PacketPipeline::new(encode::new(codec)?, session, random_u32() as u16, random_u32());
    let socket = media::socket_for(media_addr).context("media socket")?;
    commands
        .send(Command::Start(Box::new(Active { socket, pipeline })))
        .map_err(|_| anyhow::anyhow!("capture has stopped"))?;
    discovery::remember(&connection.receiver, w);
    log::info!(
        "streaming {} to {} ({}, {}) at {}",
        codec.name().to_uppercase(),
        w.receiver,
        w.model,
        w.platform,
        media_addr
    );
    observer.event(Event::Streaming {
        receiver: w.receiver.clone(),
        model: w.model.clone(),
        platform: w.platform.clone(),
        codec: codec.name().to_owned(),
        address: media_addr.to_string(),
    });

    let mut status = Status::default();
    let mut last_reply = Instant::now();
    let mut last_keepalive = Instant::now() - KEEPALIVE_INTERVAL;
    let mut last_report = Instant::now();
    let mut last_packets = 0;

    loop {
        while retired.try_recv().is_ok() {}
        if links.capture.failed() {
            return Err(Fatal("capture stopped: the output device is gone".into()).into());
        }
        if stop.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut changed = false;
        while let Ok(v) = volume_rx.try_recv() {
            changed |= v != *volume;
            *volume = v;
        }
        if changed {
            connection.send(&ToReceiver::Volume { session, volume: volume.gain, muted: volume.muted });
        }
        if last_keepalive.elapsed() >= KEEPALIVE_INTERVAL {
            connection.send(&ToReceiver::Keepalive { session, volume: volume.gain, muted: volume.muted });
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
            Some(FromReceiver::FormatOk { session: s }) if s == session => last_reply = Instant::now(),
            Some(FromReceiver::Error { session: s, message }) if s.is_none_or(|s| s == session as i64) => {
                if message.contains("codec") || message.contains("supported") {
                    return Err(Fatal(format!("{} refused the stream: {message}", w.receiver)).into());
                }
                bail!("{} reported: {message}", w.receiver);
            }
            Some(FromReceiver::Stop { session: s, reason }) if s == session => {
                bail!("{} ended the session: {}", w.receiver, reason.unwrap_or_default());
            }
            _ => {}
        }
        if last_reply.elapsed() > RECEIVER_TIMEOUT {
            bail!("{} stopped responding", w.receiver);
        }

        if last_report.elapsed() >= REPORT_INTERVAL {
            let packets = shared.packets.load(Ordering::Relaxed);
            let packet_rate = (packets - last_packets) as f64 / last_report.elapsed().as_secs_f64();
            last_packets = packets;
            last_report = Instant::now();
            let peak = f32::from_bits(shared.peak.swap(0, Ordering::Relaxed));
            observer.event(Event::Report(Report {
                status: status.clone(),
                peak_db: meter::dbfs(peak).max(-120.0),
                packet_rate,
                sending: shared.sending.load(Ordering::Relaxed),
                volume: *volume,
            }));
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
    Err(Fatal(format!("receiver supports none of our codecs (offers {offered:?})")).into())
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
