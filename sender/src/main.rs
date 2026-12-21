//! Fire Speaker sender: captures computer audio and streams it to a Fire TV.

mod capture;
mod discovery;
mod encode;
mod transport;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use std::net::IpAddr;

#[derive(Parser)]
#[command(name = "fire-speaker", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List Fire Speaker receivers on the local network.
    List,
    /// Capture the Fire Speaker output and stream it to a receiver.
    Stream {
        /// Receiver address; skips mDNS discovery.
        #[arg(long)]
        host: Option<IpAddr>,
        /// Audio codec on the wire.
        #[arg(long, value_enum, default_value_t = Codec::L16)]
        codec: Codec,
        /// Receiver jitter-buffer target, in milliseconds (20-150).
        #[arg(long, default_value_t = 40, value_parser = clap::value_parser!(u32).range(20..=150))]
        latency_ms: u32,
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
    match Cli::parse().command {
        Command::List => discovery::list(),
        Command::Stream {
            host,
            codec,
            latency_ms,
        } => {
            capture::check_backend()?;
            anyhow::bail!(
                "streaming is not implemented yet (host={host:?}, codec={codec:?}, latency={latency_ms} ms)"
            )
        }
    }
}
