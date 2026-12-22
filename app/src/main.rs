//! Fire Speaker desktop app: a window and a tray icon around the sender library.
//!
//! The Rust side owns all state: settings (a JSON file in the app's config
//! directory), the receivers found on the network, and the running stream. The
//! web UI calls the commands below and listens for three events:
//! `receivers` (the list changed), `stream` (a [`stream::Event`]) and `engine`
//! (streaming started or stopped, with the error that stopped it).

// No console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::{Context, Result};
use fire_speaker::capture::{self, OutputDevice, Source, VirtualOutput};
use fire_speaker::discovery::{self, Receiver, Watcher};
use fire_speaker::encode::Codec;
use fire_speaker::stream::{self, Event, StreamOptions};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent, Wry};
use tauri_plugin_autostart::ManagerExt as _;

/// Passed when started at login: stay in the tray.
const HIDDEN_ARG: &str = "--hidden";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
struct Settings {
    /// Receiver (mDNS name) to stream to; none means automatic: the last one
    /// used, or the only one on the network.
    receiver: Option<String>,
    /// `l16` or `opus`.
    codec: String,
    /// Receiver jitter-buffer target; none means the receiver's own setting.
    latency_ms: Option<u32>,
    source: SourceSetting,
    /// Start streaming as soon as the app starts.
    stream_on_launch: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SourceSetting {
    /// The Fire Speaker output device (Linux).
    Virtual,
    /// Everything the computer plays.
    System,
    /// One output device.
    Device { id: String },
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            receiver: None,
            codec: "opus".into(),
            latency_ms: None,
            source: if VirtualOutput::SUPPORTED {
                SourceSetting::Virtual
            } else {
                SourceSetting::System
            },
            stream_on_launch: false,
        }
    }
}

impl Settings {
    fn source(&self) -> Source {
        match &self.source {
            SourceSetting::Virtual => Source::Device(capture::VIRTUAL_OUTPUT.into()),
            SourceSetting::System => Source::SystemOutput,
            SourceSetting::Device { id } => Source::Device(id.clone()),
        }
    }

    fn codec(&self) -> Codec {
        if self.codec == "l16" {
            Codec::L16
        } else {
            Codec::Opus
        }
    }
}

struct Engine {
    id: u64,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

#[derive(Default)]
struct Inner {
    settings: Settings,
    receivers: Vec<Receiver>,
    engine: Option<Engine>,
    next_engine_id: u64,
    /// Latest stream event other than reports, for a window opened later.
    last_event: Option<Event>,
    /// Why streaming stopped on its own, if it did.
    error: Option<String>,
    virtual_output: Option<VirtualOutput>,
    _watcher: Option<Watcher>,
    tray_toggle: Option<MenuItem<Wry>>,
}

#[derive(Default)]
struct AppState(Mutex<Inner>);

impl AppState {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Serialize)]
struct Platform {
    os: &'static str,
    /// Whether the app can create the Fire Speaker output device here.
    virtual_output: bool,
}

#[derive(Serialize)]
struct Snapshot {
    settings: Settings,
    receivers: Vec<Receiver>,
    running: bool,
    last_event: Option<Event>,
    error: Option<String>,
    platform: Platform,
    launch_at_login: bool,
    version: &'static str,
}

#[derive(Serialize, Clone)]
struct EngineState {
    running: bool,
    error: Option<String>,
}

fn settings_path(app: &AppHandle) -> Result<PathBuf> {
    Ok(app
        .path()
        .app_config_dir()
        .context("no config directory")?
        .join("settings.json"))
}

fn load_settings(app: &AppHandle) -> Settings {
    settings_path(app)
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save_settings(app: &AppHandle, settings: &Settings) -> Result<()> {
    let path = settings_path(app)?;
    std::fs::create_dir_all(path.parent().context("bad settings path")?)?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(settings)?)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// Creates the Fire Speaker output device if the settings need it and it isn't there yet.
fn ensure_virtual_output(inner: &mut Inner) -> Result<()> {
    if inner.settings.source == SourceSetting::Virtual && inner.virtual_output.is_none() {
        inner.virtual_output = Some(VirtualOutput::create()?);
    }
    Ok(())
}

fn start_engine(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let mut inner = state.lock();
    if inner.engine.is_some() {
        return Ok(());
    }
    ensure_virtual_output(&mut inner).map_err(|e| format!("{e:#}"))?;
    let s = &inner.settings;
    let options = StreamOptions {
        host: None,
        name: s.receiver.clone(),
        codec: s.codec(),
        latency_ms: s.latency_ms,
        source: s.source(),
    };
    let id = inner.next_engine_id;
    inner.next_engine_id += 1;
    let stop = Arc::new(AtomicBool::new(false));
    let thread = std::thread::Builder::new()
        .name("stream".into())
        .spawn({
            let app = app.clone();
            let stop = stop.clone();
            move || {
                let observer = {
                    let app = app.clone();
                    move |event: Event| {
                        if !matches!(event, Event::Report(_)) {
                            app.state::<AppState>().lock().last_event = Some(event.clone());
                        }
                        let _ = app.emit("stream", &event);
                    }
                };
                let result = stream::run(options, stop, &observer);
                let state = app.state::<AppState>();
                let mut inner = state.lock();
                if inner.engine.as_ref().is_some_and(|e| e.id == id) {
                    inner.engine = None;
                    inner.error = result.err().map(|e| format!("{e:#}"));
                    if let Some(e) = &inner.error {
                        log::error!("streaming stopped: {e}");
                    }
                    let state = EngineState {
                        running: false,
                        error: inner.error.clone(),
                    };
                    drop(inner);
                    engine_changed(&app, state);
                }
            }
        })
        .map_err(|e| e.to_string())?;
    inner.engine = Some(Engine { id, stop, thread });
    inner.error = None;
    drop(inner);
    engine_changed(
        app,
        EngineState {
            running: true,
            error: None,
        },
    );
    Ok(())
}

/// Stops streaming; the thread winds down in the background.
fn stop_engine(app: &AppHandle) -> Option<JoinHandle<()>> {
    let state = app.state::<AppState>();
    let mut inner = state.lock();
    let engine = inner.engine.take()?;
    engine.stop.store(true, Ordering::SeqCst);
    inner.error = None;
    drop(inner);
    engine_changed(
        app,
        EngineState {
            running: false,
            error: None,
        },
    );
    Some(engine.thread)
}

/// Tells the window and updates the tray menu.
fn engine_changed(app: &AppHandle, state: EngineState) {
    if let Some(item) = app.state::<AppState>().lock().tray_toggle.as_ref() {
        let _ = item.set_text(if state.running {
            "Stop streaming"
        } else {
            "Start streaming"
        });
    }
    let _ = app.emit("engine", state);
}

fn toggle(app: &AppHandle) {
    if app.state::<AppState>().lock().engine.is_some() {
        stop_engine(app);
    } else if let Err(e) = start_engine(app) {
        log::error!("cannot start streaming: {e}");
        app.state::<AppState>().lock().error = Some(e.clone());
        engine_changed(
            app,
            EngineState {
                running: false,
                error: Some(e),
            },
        );
    }
}

fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

#[tauri::command]
fn snapshot(app: AppHandle, state: State<'_, AppState>) -> Snapshot {
    let launch_at_login = app.autolaunch().is_enabled().unwrap_or(false);
    let inner = state.lock();
    Snapshot {
        settings: inner.settings.clone(),
        receivers: inner.receivers.clone(),
        running: inner.engine.is_some(),
        last_event: inner.last_event.clone(),
        error: inner.error.clone(),
        platform: Platform {
            os: std::env::consts::OS,
            virtual_output: VirtualOutput::SUPPORTED,
        },
        launch_at_login,
        version: env!("CARGO_PKG_VERSION"),
    }
}

#[tauri::command]
async fn devices() -> Result<Vec<OutputDevice>, String> {
    // Device enumeration can take a moment; async commands run off the main thread.
    capture::output_devices().map_err(|e| format!("{e:#}"))
}

/// Saves new settings; restarts the stream if it is running and they changed.
#[tauri::command]
fn update_settings(app: AppHandle, settings: Settings) -> Result<(), String> {
    let state = app.state::<AppState>();
    let mut inner = state.lock();
    let changed = inner.settings != settings;
    let restart = changed
        && inner.engine.is_some()
        && (inner.settings.receiver != settings.receiver
            || inner.settings.codec != settings.codec
            || inner.settings.latency_ms != settings.latency_ms
            || inner.settings.source != settings.source);
    inner.settings = settings.clone();
    drop(inner);
    save_settings(&app, &settings).map_err(|e| format!("cannot save settings: {e:#}"))?;
    if restart {
        let old = stop_engine(&app);
        let app = app.clone();
        std::thread::spawn(move || {
            if let Some(thread) = old {
                let _ = thread.join();
            }
            if let Err(e) = start_engine(&app) {
                app.state::<AppState>().lock().error = Some(e.clone());
                engine_changed(
                    &app,
                    EngineState {
                        running: false,
                        error: Some(e),
                    },
                );
            }
        });
    }
    Ok(())
}

#[tauri::command]
fn start(app: AppHandle) -> Result<(), String> {
    start_engine(&app)
}

#[tauri::command]
fn stop(app: AppHandle) {
    stop_engine(&app);
}

#[tauri::command]
fn set_launch_at_login(app: AppHandle, enabled: bool) -> Result<(), String> {
    let autostart = app.autolaunch();
    if enabled {
        autostart.enable()
    } else {
        autostart.disable()
    }
    .map_err(|e| e.to_string())
}

fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Fire Speaker", true, None::<&str>)?;
    let toggle_item = MenuItem::with_id(app, "toggle", "Start streaming", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &open,
            &toggle_item,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;
    app.state::<AppState>().lock().tray_toggle = Some(toggle_item);

    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("Fire Speaker")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_window(app),
            "toggle" => toggle(app),
            "quit" => {
                if let Some(thread) = stop_engine(app) {
                    let _ = thread.join();
                }
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

fn main() {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("fire_speaker=info,fire_speaker_app=info"),
    )
    .format_target(false)
    .init();

    tauri::Builder::default()
        // First: a second launch just shows the running app's window.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_window(app)
        }))
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .args([HIDDEN_ARG])
                .build(),
        )
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            snapshot,
            devices,
            update_settings,
            start,
            stop,
            set_launch_at_login
        ])
        .on_window_event(|window, event| {
            // Closing the window keeps streaming in the tray; Quit is in the tray menu.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .setup(|app| {
            let handle = app.handle().clone();
            let settings = load_settings(&handle);
            let stream_on_launch = settings.stream_on_launch;
            app.state::<AppState>().lock().settings = settings;

            setup_tray(app)?;

            let watcher = discovery::watch({
                let app = handle.clone();
                move |receivers| {
                    app.state::<AppState>().lock().receivers = receivers.clone();
                    let _ = app.emit("receivers", receivers);
                }
            });
            match watcher {
                Ok(w) => app.state::<AppState>().lock()._watcher = Some(w),
                Err(e) => log::error!("cannot look for receivers: {e:#}"),
            }

            if let Err(e) = ensure_virtual_output(&mut app.state::<AppState>().lock()) {
                log::error!("{e:#}");
            }
            if stream_on_launch && let Err(e) = start_engine(&handle) {
                log::error!("cannot start streaming: {e}");
            }
            if !std::env::args().any(|a| a == HIDDEN_ARG) {
                show_window(&handle);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building the app")
        .run(|app, event| {
            // macOS: clicking the Dock icon brings the window back.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event {
                show_window(app);
            }
            let _ = (app, event);
        });
}
