//! UDP socket for RTP media.

use anyhow::Result;
use socket2::{Domain, Protocol, Socket, Type};
use std::net::{SocketAddr, UdpSocket};

/// DSCP EF (46): Wi-Fi WMM maps it to the voice access category.
const TOS_EF: u32 = 46 << 2;

/// Creates a UDP socket for sending media to `dest`, marked for low-latency delivery.
pub fn socket_for(dest: SocketAddr) -> Result<UdpSocket> {
    let socket = Socket::new(Domain::for_address(dest), Type::DGRAM, Some(Protocol::UDP))?;
    if dest.is_ipv4()
        && let Err(e) = socket.set_tos_v4(TOS_EF)
    {
        log::debug!("cannot set DSCP: {e}");
    }
    socket.set_send_buffer_size(256 * 1024)?;
    let any: SocketAddr = if dest.is_ipv4() { "0.0.0.0:0".parse()? } else { "[::]:0".parse()? };
    socket.bind(&any.into())?;
    socket.connect(&dest.into())?;
    // Sent from the real-time audio thread: never block it.
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}
