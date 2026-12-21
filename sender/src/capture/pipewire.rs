//! PipeWire backend: captures the monitor of a sink (by default `fire-speaker`).
//!
//! The PipeWire main loop runs on its own thread. The stream's process callback
//! runs on PipeWire's real-time data thread and only copies samples into a
//! pre-allocated ring buffer, so it never allocates or blocks.

use super::{CHANNELS, DeviceVolume, SAMPLE_RATE};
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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::{JoinHandle, Thread};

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
    producer: rtrb::Producer<f32>,
    waker: Thread,
    overruns: Arc<AtomicU64>,
    volume_tx: mpsc::Sender<DeviceVolume>,
) -> Result<Handle> {
    let (quit, quit_rx) = pw::channel::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
    let device = device.to_owned();
    let thread = std::thread::Builder::new()
        .name("pipewire".into())
        .spawn(move || {
            let result = run(
                &device, producer, waker, overruns, volume_tx, quit_rx, &ready_tx,
            );
            if let Err(e) = result {
                let _ = ready_tx.send(Err(format!("{e:#}")));
            }
        })?;
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(Handle {
            quit,
            thread: Some(thread),
        }),
        Ok(Err(e)) => Err(anyhow!(e)),
        Err(_) => Err(anyhow!("PipeWire thread exited during startup")),
    }
}

/// State owned by the real-time process callback.
struct ProcessState {
    producer: rtrb::Producer<f32>,
    waker: Thread,
    overruns: Arc<AtomicU64>,
}

fn run(
    device: &str,
    producer: rtrb::Producer<f32>,
    waker: Thread,
    overruns: Arc<AtomicU64>,
    volume_tx: mpsc::Sender<DeviceVolume>,
    quit_rx: pw::channel::Receiver<()>,
    ready_tx: &mpsc::SyncSender<Result<(), String>>,
) -> Result<()> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context
        .connect_rc(None)
        .context("cannot connect to PipeWire; is it running?")?;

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
            move |id| {
                let mut bound = bound.borrow_mut();
                if bound
                    .as_ref()
                    .is_some_and(|(bound_id, _, _)| *bound_id == id)
                {
                    log::warn!("output device was removed");
                    *bound = None;
                }
            }
        })
        .register();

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
    // Never fall back to the default sink: that would send all desktop audio to the TV.
    props.insert("node.dont-fallback", "true");

    let stream = pw::stream::StreamBox::new(&core, "fire-speaker-capture", props)?;
    let state = ProcessState {
        producer,
        waker,
        overruns,
    };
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

/// Real-time callback: copy the buffer into the ring. No allocation, no locks.
fn process(stream: &pw::stream::Stream, state: &mut ProcessState) {
    let Some(mut buffer) = stream.dequeue_buffer() else {
        return;
    };
    let datas = buffer.datas_mut();
    let Some(data) = datas.first_mut() else {
        return;
    };
    let chunk = data.chunk();
    let (offset, size) = (chunk.offset() as usize, chunk.size() as usize);
    let Some(bytes) = data.data() else { return };
    let Some(bytes) = bytes.get(offset..offset + size) else {
        return;
    };

    let n = bytes.len() / 4;
    let writable = n.min(state.producer.slots());
    if writable < n {
        state
            .overruns
            .fetch_add((n - writable) as u64, Ordering::Relaxed);
    }
    if writable > 0
        && let Ok(chunk) = state.producer.write_chunk_uninit(writable)
    {
        let samples = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b));
        chunk.fill_from_iter(samples);
        state.waker.unpark();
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
    Ok(spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &Value::Object(object),
    )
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
            (spa::sys::SPA_PROP_channelVolumes, Value::ValueArray(ValueArray::Float(v)))
                if !v.is_empty() =>
            {
                gain = Some(v.iter().sum::<f32>() / v.len() as f32);
            }
            (spa::sys::SPA_PROP_mute, Value::Bool(m)) => muted = *m,
            _ => {}
        }
    }
    Some(DeviceVolume { gain: gain?, muted })
}
