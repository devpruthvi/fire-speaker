//! Finding receivers. `--host` skips discovery.

use crate::transport::{CONTROL_PORT, control::Welcome};
use anyhow::{Result, bail};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::AtomicBool;

/// A receiver's control endpoint and what we know about it.
#[derive(Clone, Debug)]
pub struct Receiver {
    pub control: SocketAddr,
    /// mDNS instance name, if discovered.
    pub name: Option<String>,
}

impl Receiver {
    pub fn label(&self) -> String {
        self.name
            .clone()
            .unwrap_or_else(|| self.control.ip().to_string())
    }
}

pub fn list() -> Result<()> {
    bail!("discovery is not implemented yet")
}

/// Finds the receiver to stream to. Returns `Ok(None)` if asked to stop while searching.
pub fn resolve(
    host: Option<IpAddr>,
    _name: Option<&str>,
    _stop: &AtomicBool,
) -> Result<Option<Receiver>> {
    match host {
        Some(ip) => Ok(Some(Receiver {
            control: SocketAddr::new(ip, CONTROL_PORT),
            name: None,
        })),
        None => bail!("no receiver given; use --host"),
    }
}

/// Records a successful connection so the next run picks the same receiver.
pub fn remember(_receiver: &Receiver, _welcome: &Welcome) {}
