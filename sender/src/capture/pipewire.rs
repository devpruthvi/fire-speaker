//! PipeWire backend: captures the monitor of a sink: the default output, or
//! one sink by name (by default the `fire-speaker` virtual output).
//!
//! The PipeWire main loop runs on its own thread. The stream's process callback
//! runs on PipeWire's real-time data thread (made real-time through rtkit) and
//! hands samples to the [`AudioSink`] without allocating.

use super::{AudioSink, CHANNELS, DeviceVolume, OutputDevice, SAMPLE_RATE, Source};
use anyhow::{Context, Result, anyhow};
use pipewire as pw;
use pw::metadata::{Metadata, MetadataListener};
use pw::node::{Node, NodeListener};
use pw::spa;
use pw::spa::param::ParamType;
use pw::spa::pod::{Pod, Value, ValueArray};
use pw::types::ObjectType;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

/// Requested graph quantum: ~5 ms, matching the L16 packet size.
const NODE_LATENCY: &str = "256/48000";

/// A PipeWire main loop on its own thread; dropping it quits the loop and joins.
pub struct Handle {
    quit: pw::channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.quit.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Runs `body` on a new thread with a PipeWire main loop and returns once it reports ready.
fn spawn<F>(name: &str, body: F) -> Result<Handle>
where
    F: FnOnce(&Session, pw::channel::Receiver<()>, &dyn Fn()) -> Result<()> + Send + 'static,
{
    let (quit, quit_rx) = pw::channel::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
    let thread = std::thread::Builder::new().name(name.into()).spawn(move || {
        let ready = || {
            let _ = ready_tx.send(Ok(()));
        };
        let result = Session::connect().and_then(|session| body(&session, quit_rx, &ready));
        if let Err(e) = result {
            let _ = ready_tx.send(Err(format!("{e:#}")));
        }
    })?;
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(Handle { quit, thread: Some(thread) }),
        Ok(Err(e)) => Err(anyhow!(e)),
        Err(_) => Err(anyhow!("PipeWire thread exited during startup")),
    }
}

/// A connection to the PipeWire daemon with its main loop.
struct Session {
    mainloop: pw::main_loop::MainLoopRc,
    _context: pw::context::ContextRc,
    core: pw::core::CoreRc,
}

impl Session {
    fn connect() -> Result<Self> {
        pw::init();
        let mainloop = pw::main_loop::MainLoopRc::new(None)?;
        let context = pw::context::ContextRc::new(&mainloop, None)?;
        let core = context.connect_rc(None).context("cannot connect to PipeWire; is it running?")?;
        Ok(Self { mainloop, _context: context, core })
    }

    /// Waits until the server has handled everything sent so far.
    fn roundtrip(&self) -> Result<()> {
        let pending = self.core.sync(0)?;
        let _listener = self
            .core
            .add_listener_local()
            .done({
                let mainloop = self.mainloop.clone();
                move |id, seq| {
                    if id == pw::core::PW_ID_CORE && seq == pending {
                        mainloop.quit();
                    }
                }
            })
            .register();
        self.mainloop.run();
        Ok(())
    }

    /// The sinks in the graph and the name of the default one.
    fn probe(&self) -> Result<Probe> {
        let registry = self.core.get_registry_rc()?;
        let registry_weak = registry.downgrade();
        let sinks: Rc<RefCell<Vec<OutputDevice>>> = Rc::default();
        let default: Rc<RefCell<Option<String>>> = Rc::default();
        let metadata: Rc<RefCell<Option<(Metadata, MetadataListener)>>> = Rc::default();
        let _listener = registry
            .add_listener_local()
            .global({
                let (sinks, default, metadata) = (sinks.clone(), default.clone(), metadata.clone());
                move |global| {
                    let props = global.props;
                    let prop = |key| props.and_then(|p| p.get(key));
                    match global.type_ {
                        ObjectType::Node if prop("media.class") == Some("Audio/Sink") => {
                            let Some(name) = prop("node.name") else { return };
                            sinks.borrow_mut().push(OutputDevice {
                                id: name.to_owned(),
                                name: prop("node.description").or(prop("node.nick")).unwrap_or(name).to_owned(),
                                is_default: false,
                            });
                        }
                        ObjectType::Metadata if prop("metadata.name") == Some("default") => {
                            let Some(registry) = registry_weak.upgrade() else { return };
                            let Ok(meta) = registry.bind::<Metadata, _>(global) else { return };
                            let default = default.clone();
                            let listener = meta
                                .add_listener_local()
                                .property(move |_, key, _, value| {
                                    if key == Some("default.audio.sink") {
                                        *default.borrow_mut() = value.and_then(default_name);
                                    }
                                    0
                                })
                                .register();
                            *metadata.borrow_mut() = Some((meta, listener));
                        }
                        _ => {}
                    }
                }
            })
            .register();
        // First for the globals, then for the metadata properties of the bound object.
        self.roundtrip()?;
        self.roundtrip()?;
        let default = default.borrow().clone();
        let mut sinks = std::mem::take(&mut *sinks.borrow_mut());
        for sink in &mut sinks {
            sink.is_default = default.as_deref() == Some(sink.id.as_str());
        }
        Ok(Probe { sinks, default })
    }
}

struct Probe {
    sinks: Vec<OutputDevice>,
    default: Option<String>,
}

/// `default.audio.sink` holds `{"name": "<node.name>"}`.
fn default_name(value: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(value).ok()?.get("name")?.as_str().map(str::to_owned)
}

pub fn output_devices() -> Result<Vec<OutputDevice>> {
    Ok(Session::connect()?.probe()?.sinks)
}

/// The Fire Speaker null sink, alive while this is.
pub struct VirtualSink(#[allow(dead_code)] Handle);

impl VirtualSink {
    /// Creates the sink, or returns `None` if one with that name already exists.
    pub fn create(name: &str, description: &str) -> Result<Option<Self>> {
        let probe = Session::connect()?.probe()?;
        if probe.sinks.iter().any(|s| s.id == name) {
            log::info!("using the existing \"{name}\" output device");
            return Ok(None);
        }
        let (name, description) = (name.to_owned(), description.to_owned());
        let handle = spawn("pipewire-sink", move |session, quit_rx, ready| {
            let props = pw::properties::properties! {
                "factory.name" => "support.null-audio-sink",
                "node.name" => name.as_str(),
                "node.description" => description.as_str(),
                "media.class" => "Audio/Sink",
                "audio.position" => "FL,FR",
                "audio.rate" => "48000",
                "object.linger" => "false",
            };
            let _node: Node =
                session.core.create_object("adapter", &props).context("cannot create the output device")?;
            session.roundtrip()?;
            if !session.probe()?.sinks.iter().any(|s| s.id == name) {
                anyhow::bail!("PipeWire did not create the \"{name}\" output device");
            }
            log::info!("created the \"{description}\" output device");
            let _quit = quit_rx.attach(session.mainloop.loop_(), {
                let mainloop = session.mainloop.clone();
                move |_| mainloop.quit()
            });
            ready();
            session.mainloop.run();
            Ok(())
        })?;
        Ok(Some(Self(handle)))
    }
}

pub fn start(
    source: &Source,
    sink: Box<dyn AudioSink>,
    volume_tx: mpsc::Sender<DeviceVolume>,
    failed: Arc<AtomicBool>,
) -> Result<Handle> {
    let source = source.clone();
    spawn("pipewire", move |session, quit_rx, ready| run(session, &source, sink, volume_tx, failed, quit_rx, ready))
}

/// Converted samples per sink call.
const SCRATCH: usize = 4096;

/// State owned by the real-time process callback.
struct ProcessState {
    sink: Box<dyn AudioSink>,
    scratch: Box<[f32; SCRATCH]>,
}

fn run(
    session: &Session,
    source: &Source,
    sink: Box<dyn AudioSink>,
    volume_tx: mpsc::Sender<DeviceVolume>,
    failed: Arc<AtomicBool>,
    quit_rx: pw::channel::Receiver<()>,
    ready: &dyn Fn(),
) -> Result<()> {
    let Session { mainloop, core, .. } = session;
    let _quit = quit_rx.attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        move |_| mainloop.quit()
    });

    // The sink to follow: the named one, or whichever is the default output now.
    let (device, follow_default) = match source {
        Source::Device(name) => (name.clone(), false),
        Source::SystemOutput => {
            let probe = session.probe()?;
            (probe.default.context("PipeWire has no default output device")?, true)
        }
    };

    // Follow the sink's volume and mute. The sink's monitor carries audio from
    // before the volume is applied, so the receiver applies it instead.
    let registry = core.get_registry_rc()?;
    let registry_weak = registry.downgrade();
    let bound: Rc<RefCell<Option<(u32, Node, NodeListener)>>> = Rc::default();
    let _registry_listener = registry
        .add_listener_local()
        .global({
            let bound = bound.clone();
            let device = device.clone();
            move |global| {
                if global.type_ != ObjectType::Node
                    || global.props.and_then(|p| p.get("node.name")) != Some(device.as_str())
                {
                    return;
                }
                let Some(registry) = registry_weak.upgrade() else {
                    return;
                };
                let Ok(node) = registry.bind::<Node, _>(global) else {
                    return;
                };
                let tx = volume_tx.clone();
                let listener = node
                    .add_listener_local()
                    .param(move |_, id, _, _, param| {
                        if id == ParamType::Props
                            && let Some(volume) = param.and_then(parse_volume)
                        {
                            let _ = tx.send(volume);
                        }
                    })
                    .register();
                node.subscribe_params(&[ParamType::Props]);
                log::debug!("following volume of sink {device} (id {})", global.id);
                *bound.borrow_mut() = Some((global.id, node, listener));
            }
        })
        .global_remove({
            let bound = bound.clone();
            let mainloop = mainloop.clone();
            move |id| {
                let mut bound = bound.borrow_mut();
                if bound.as_ref().is_some_and(|(bound_id, _, _)| *bound_id == id) {
                    *bound = None;
                    if follow_default {
                        // The session manager moves the capture to the new default.
                        log::info!("the default output device changed");
                    } else {
                        log::error!("the output device was removed");
                        failed.store(true, Ordering::SeqCst);
                        mainloop.quit();
                    }
                }
            }
        })
        .register();

    // Wait for the registry's initial contents, then make sure the device exists.
    // Capturing without it would let the session manager pick another source.
    session.roundtrip()?;
    if bound.borrow().is_none() {
        anyhow::bail!("output device \"{device}\" not found in PipeWire");
    }

    let mut props = pw::properties::PropertiesBox::new();
    props.insert(*pw::keys::MEDIA_TYPE, "Audio");
    props.insert(*pw::keys::MEDIA_CATEGORY, "Capture");
    props.insert(*pw::keys::MEDIA_ROLE, "Music");
    props.insert(*pw::keys::APP_NAME, "Fire Speaker");
    props.insert(*pw::keys::NODE_NAME, "fire-speaker-sender");
    props.insert(*pw::keys::NODE_DESCRIPTION, "Fire Speaker sender");
    if !follow_default {
        // Without a target, WirePlumber links to the default output and follows it.
        props.insert("target.object", device.as_str());
    }
    props.insert(*pw::keys::STREAM_CAPTURE_SINK, "true");
    props.insert(*pw::keys::NODE_LATENCY, NODE_LATENCY);
    // Don't keep the sink running when nothing plays to it.
    props.insert(*pw::keys::NODE_PASSIVE, "true");
    // No node.dont-fallback: WirePlumber then refuses to link a sink's monitor
    // when that sink is the default output. The device check above (and the
    // removal handler) keep audio from falling back to another output.

    let stream = pw::stream::StreamBox::new(core, "fire-speaker-capture", props)?;
    let state = ProcessState { sink, scratch: Box::new([0.0; SCRATCH]) };
    let _stream_listener = stream
        .add_local_listener_with_user_data(state)
        .state_changed(|_, _, old, new| {
            log::debug!("capture stream: {old:?} -> {new:?}");
            if let pw::stream::StreamState::Error(e) = new {
                log::error!("capture stream error: {e}");
            }
        })
        .process(process)
        .register()?;

    let format = format_pod()?;
    let mut params = [Pod::from_bytes(&format).ok_or_else(|| anyhow!("invalid format pod"))?];
    stream.connect(
        spa::utils::Direction::Input,
        None,
        pw::stream::StreamFlags::AUTOCONNECT
            | pw::stream::StreamFlags::MAP_BUFFERS
            | pw::stream::StreamFlags::RT_PROCESS,
        &mut params,
    )?;

    ready();
    mainloop.run();
    Ok(())
}

/// Real-time callback: convert the buffer and pass it on. No allocation, no locks.
fn process(stream: &pw::stream::Stream, state: &mut ProcessState) {
    let Some(mut buffer) = stream.dequeue_buffer() else { return };
    let datas = buffer.datas_mut();
    let Some(data) = datas.first_mut() else { return };
    let chunk = data.chunk();
    let (offset, size) = (chunk.offset() as usize, chunk.size() as usize);
    let Some(bytes) = data.data() else { return };
    let Some(bytes) = bytes.get(offset..offset + size) else { return };

    // Whole frames only, in scratch-sized pieces.
    let frame_bytes = 4 * CHANNELS;
    let bytes = &bytes[..bytes.len() / frame_bytes * frame_bytes];
    for piece in bytes.chunks(SCRATCH * 4) {
        let samples = piece.len() / 4;
        for (dst, src) in state.scratch.iter_mut().zip(piece.as_chunks::<4>().0) {
            *dst = f32::from_le_bytes(*src);
        }
        state.sink.process(&state.scratch[..samples]);
    }
}

/// F32LE, 48 kHz, stereo; PipeWire converts whatever the sink runs at.
fn format_pod() -> Result<Vec<u8>> {
    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::F32LE);
    info.set_rate(SAMPLE_RATE);
    info.set_channels(CHANNELS as u32);
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
    info.set_position(position);
    let object = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties: info.into(),
    };
    Ok(spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(object))
        .map_err(|e| anyhow!("serialize format: {e:?}"))?
        .0
        .into_inner())
}

/// Extracts `channelVolumes` and `mute` from a node's Props param.
fn parse_volume(pod: &Pod) -> Option<DeviceVolume> {
    let (_, Value::Object(object)) =
        spa::pod::deserialize::PodDeserializer::deserialize_any_from(pod.as_bytes()).ok()?
    else {
        return None;
    };
    let mut gain = None;
    let mut muted = false;
    for prop in &object.properties {
        match (prop.key, &prop.value) {
            (spa::sys::SPA_PROP_channelVolumes, Value::ValueArray(ValueArray::Float(v))) if !v.is_empty() => {
                gain = Some(v.iter().sum::<f32>() / v.len() as f32);
            }
            (spa::sys::SPA_PROP_mute, Value::Bool(m)) => muted = *m,
            _ => {}
        }
    }
    Some(DeviceVolume { gain: gain?, muted })
}
