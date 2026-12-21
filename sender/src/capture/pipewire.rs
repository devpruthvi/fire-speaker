//! PipeWire backend: captures the monitor of a sink (by default `fire-speaker`).
//!
//! The PipeWire main loop runs on its own thread. The stream's process callback
//! runs on PipeWire's real-time data thread (made real-time through rtkit) and
//! hands samples to the [`AudioSink`] without allocating.

use super::{AudioSink, CHANNELS, DeviceVolume, SAMPLE_RATE};
use anyhow::{Context, Result, anyhow};
use pipewire as pw;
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

pub fn start(
    device: &str,
    sink: Box<dyn AudioSink>,
    volume_tx: mpsc::Sender<DeviceVolume>,
    failed: Arc<AtomicBool>,
) -> Result<Handle> {
    let (quit, quit_rx) = pw::channel::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
    let device = device.to_owned();
    let thread = std::thread::Builder::new().name("pipewire".into()).spawn(move || {
        let result = run(&device, sink, volume_tx, failed, quit_rx, &ready_tx);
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

/// Converted samples per sink call.
const SCRATCH: usize = 4096;

/// State owned by the real-time process callback.
struct ProcessState {
    sink: Box<dyn AudioSink>,
    scratch: Box<[f32; SCRATCH]>,
}

fn run(
    device: &str,
    sink: Box<dyn AudioSink>,
    volume_tx: mpsc::Sender<DeviceVolume>,
    failed: Arc<AtomicBool>,
    quit_rx: pw::channel::Receiver<()>,
    ready_tx: &mpsc::SyncSender<Result<(), String>>,
) -> Result<()> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None).context("cannot connect to PipeWire; is it running?")?;

    let _quit = quit_rx.attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        move |_| mainloop.quit()
    });

    // Follow the sink's volume and mute. The sink's monitor carries audio from
    // before the volume is applied, so the receiver applies it instead.
    let registry = core.get_registry_rc()?;
    let registry_weak = registry.downgrade();
    let bound: Rc<RefCell<Option<(u32, Node, NodeListener)>>> = Rc::default();
    let _registry_listener = registry
        .add_listener_local()
        .global({
            let bound = bound.clone();
            let device = device.to_owned();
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
                    log::error!("the output device was removed");
                    *bound = None;
                    failed.store(true, Ordering::SeqCst);
                    mainloop.quit();
                }
            }
        })
        .register();

    // Wait for the registry's initial contents, then make sure the device exists.
    // Capturing without it would let the session manager pick another source.
    let pending = core.sync(0)?;
    let _core_listener = core
        .add_listener_local()
        .done({
            let mainloop = mainloop.clone();
            move |id, seq| {
                if id == pw::core::PW_ID_CORE && seq == pending {
                    mainloop.quit();
                }
            }
        })
        .register();
    mainloop.run();
    if bound.borrow().is_none() {
        anyhow::bail!("output device \"{device}\" not found in PipeWire (is the Fire Speaker sink configured?)");
    }

    let mut props = pw::properties::PropertiesBox::new();
    props.insert(*pw::keys::MEDIA_TYPE, "Audio");
    props.insert(*pw::keys::MEDIA_CATEGORY, "Capture");
    props.insert(*pw::keys::MEDIA_ROLE, "Music");
    props.insert(*pw::keys::APP_NAME, "Fire Speaker");
    props.insert(*pw::keys::NODE_NAME, "fire-speaker-sender");
    props.insert(*pw::keys::NODE_DESCRIPTION, "Fire Speaker sender");
    props.insert("target.object", device);
    props.insert(*pw::keys::STREAM_CAPTURE_SINK, "true");
    props.insert(*pw::keys::NODE_LATENCY, NODE_LATENCY);
    // Don't keep the sink running when nothing plays to it.
    props.insert(*pw::keys::NODE_PASSIVE, "true");
    // No node.dont-fallback: WirePlumber then refuses to link a sink's monitor
    // when that sink is the default output. The device check above (and the
    // removal handler) keep audio from falling back to another output.

    let stream = pw::stream::StreamBox::new(&core, "fire-speaker-capture", props)?;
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

    let _ = ready_tx.send(Ok(()));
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
