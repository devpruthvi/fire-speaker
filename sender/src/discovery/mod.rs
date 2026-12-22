//! Finding receivers on the local network via mDNS (`_firespeaker._udp`).
//!
//! The sender connects to the receiver it used last time when that one is
//! around, otherwise to the only one found; `--name` picks one by name and
//! `--host` skips discovery entirely.

mod state;

use crate::transport::{CONTROL_PORT, control::Welcome};
use anyhow::{Context, Result, bail};
use mdns_sd::{ResolvedService, ServiceDaemon, ServiceEvent};
use serde::Serialize;
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const SERVICE_TYPE: &str = "_firespeaker._udp.local.";

/// How long to listen for answers before deciding.
const BROWSE_TIME: Duration = Duration::from_secs(3);

/// A receiver's control endpoint and what we know about it.
#[derive(Clone, Debug, Serialize)]
pub struct Receiver {
    pub control: SocketAddr,
    /// mDNS instance name, if discovered.
    pub name: Option<String>,
    pub model: Option<String>,
    pub platform: Option<String>,
    pub codecs: Vec<String>,
}

impl Receiver {
    fn direct(ip: IpAddr, port: u16) -> Self {
        Self { control: SocketAddr::new(ip, port), name: None, model: None, platform: None, codecs: vec![] }
    }

    pub fn label(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.control.ip().to_string())
    }
}

/// Browses for [`BROWSE_TIME`] (or until `done` says enough) and returns receivers by name.
fn browse(
    stop: &AtomicBool,
    mut done: impl FnMut(&BTreeMap<String, Receiver>) -> bool,
) -> Result<BTreeMap<String, Receiver>> {
    let daemon = ServiceDaemon::new().context("cannot start mDNS")?;
    let events = daemon.browse(SERVICE_TYPE).context("cannot browse mDNS")?;
    let mut found = BTreeMap::new();
    let deadline = Instant::now() + BROWSE_TIME;
    while Instant::now() < deadline && !stop.load(Ordering::SeqCst) && !done(&found) {
        let Ok(event) = events.recv_timeout(Duration::from_millis(100)) else {
            continue;
        };
        if let ServiceEvent::ServiceResolved(service) = event
            && let Some(receiver) = from_service(&service)
        {
            log::debug!("found {} at {}", receiver.label(), receiver.control);
            found.insert(receiver.label(), receiver);
        }
    }
    let _ = daemon.shutdown();
    Ok(found)
}

fn from_service(service: &ResolvedService) -> Option<Receiver> {
    let ip = service.get_addresses_v4().into_iter().min()?;
    let name = mdns_sd::instance_name_unescaped(&service.fullname);
    let txt = |key| service.get_property_val_str(key).map(str::to_owned);
    let codecs = txt("codecs").map(|c| c.split(',').map(str::to_owned).collect()).unwrap_or_default();
    Some(Receiver {
        control: SocketAddr::new(IpAddr::V4(ip), service.port),
        name: Some(name),
        model: txt("model"),
        platform: txt("platform"),
        codecs,
    })
}

/// Keeps browsing in the background and reports the receivers on the network
/// whenever that list changes. Dropping it stops browsing.
pub struct Watcher {
    daemon: ServiceDaemon,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.daemon.stop_browse(SERVICE_TYPE);
        let _ = self.daemon.shutdown();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub fn watch(on_change: impl Fn(Vec<Receiver>) + Send + 'static) -> Result<Watcher> {
    let daemon = ServiceDaemon::new().context("cannot start mDNS")?;
    let events = daemon.browse(SERVICE_TYPE).context("cannot browse mDNS")?;
    let thread = std::thread::Builder::new().name("mdns-watch".into()).spawn(move || {
        // Keyed by the escaped full name, which removals carry.
        let mut found: BTreeMap<String, Receiver> = BTreeMap::new();
        on_change(vec![]);
        while let Ok(event) = events.recv() {
            let changed = match event {
                ServiceEvent::ServiceResolved(service) => match from_service(&service) {
                    Some(r) => {
                        let old = found.insert(service.fullname.clone(), r.clone());
                        old.is_none_or(|o| o.control != r.control || o.codecs != r.codecs)
                    }
                    None => false,
                },
                ServiceEvent::ServiceRemoved(_, fullname) => found.remove(&fullname).is_some(),
                ServiceEvent::SearchStopped(_) => break,
                _ => false,
            };
            if changed {
                on_change(found.values().cloned().collect());
            }
        }
    })?;
    Ok(Watcher { daemon, thread: Some(thread) })
}

/// `fire-speaker list`.
pub fn list() -> Result<()> {
    eprintln!("Looking for Fire Speaker receivers for {} s…", BROWSE_TIME.as_secs());
    let found = browse(&AtomicBool::new(false), |_| false)?;
    let last = state::load();
    if found.is_empty() {
        println!("No receivers found. Is the Fire Speaker app running on the TV, and is mDNS (UDP 5353) allowed?");
        if let Some(last) = last {
            println!("Last used: {} at {}", last.name.as_deref().unwrap_or("?"), last.address);
        }
        return Ok(());
    }
    for r in found.values() {
        let mark =
            if last.as_ref().and_then(|l| l.name.as_deref()) == r.name.as_deref() { "  (last used)" } else { "" };
        println!(
            "{:<32} {:<21} {:<22} {:<9} {}{mark}",
            r.label(),
            r.control.to_string(),
            r.model.as_deref().unwrap_or("-"),
            r.platform.as_deref().unwrap_or("-"),
            r.codecs.join(","),
        );
    }
    Ok(())
}

/// Finds the receiver to stream to. Returns `Ok(None)` if asked to stop while searching.
pub fn resolve(host: Option<IpAddr>, name: Option<&str>, stop: &AtomicBool) -> Result<Option<Receiver>> {
    if let Some(ip) = host {
        return Ok(Some(Receiver::direct(ip, CONTROL_PORT)));
    }
    let last = state::load();
    let wanted = name.map(str::to_owned).or_else(|| last.as_ref().and_then(|l| l.name.clone()));
    let found = browse(stop, |found| wanted.as_ref().is_some_and(|w| found.contains_key(w)))?;
    if stop.load(Ordering::SeqCst) {
        return Ok(None);
    }

    if let Some(w) = &wanted
        && let Some(r) = found.get(w)
    {
        return Ok(Some(r.clone()));
    }
    if let Some(name) = name {
        bail!("receiver \"{name}\" not found (found: {})", names(&found));
    }
    match found.len() {
        1 => return Ok(found.into_values().next()),
        0 => {}
        _ => {
            let first = found.values().next().cloned();
            log::warn!("several receivers found ({}); using the first. Pick one with --name.", names(&found));
            return Ok(first);
        }
    }
    // mDNS may be filtered: fall back to the last address that worked.
    if let Some(last) = last {
        log::info!("no mDNS answer; trying the last used receiver at {}", last.address);
        let mut r = Receiver::direct(last.address.ip(), last.address.port());
        r.name = last.name;
        return Ok(Some(r));
    }
    bail!("no Fire Speaker receiver found on the network; start the app on the TV, or pass --host")
}

fn names(found: &BTreeMap<String, Receiver>) -> String {
    if found.is_empty() { "none".into() } else { found.keys().cloned().collect::<Vec<_>>().join(", ") }
}

/// Records a successful connection so the next run picks the same receiver.
pub fn remember(receiver: &Receiver, welcome: &Welcome) {
    let saved = state::LastReceiver {
        name: receiver.name.clone().or_else(|| Some(welcome.receiver.clone())),
        address: receiver.control,
    };
    if let Err(e) = state::save(&saved) {
        log::debug!("cannot save the last receiver: {e:#}");
    }
}
