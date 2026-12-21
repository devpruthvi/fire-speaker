//! Remembers the last receiver in the user's state directory
//! (`$XDG_STATE_HOME/fire-speaker/last-receiver.json` on Linux).

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct LastReceiver {
    pub name: Option<String>,
    pub address: SocketAddr,
}

fn path() -> Option<PathBuf> {
    let base = dirs::state_dir().or_else(dirs::data_local_dir)?;
    Some(base.join("fire-speaker").join("last-receiver.json"))
}

pub fn load() -> Option<LastReceiver> {
    let data = std::fs::read(path()?).ok()?;
    serde_json::from_slice(&data).ok()
}

pub fn save(last: &LastReceiver) -> Result<()> {
    if load().is_some_and(|old| old.name == last.name && old.address == last.address) {
        return Ok(());
    }
    let path = path().context("no state directory")?;
    std::fs::create_dir_all(path.parent().context("bad state path")?)?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(last)?)?;
    std::fs::rename(tmp, &path)?;
    Ok(())
}
