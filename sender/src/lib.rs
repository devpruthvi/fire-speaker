//! Fire Speaker sender: captures computer audio and streams it to a TV running
//! the Fire Speaker receiver. Used by the `fire-speaker` command line tool and
//! the desktop app.

pub mod capture;
pub mod discovery;
pub mod encode;
pub mod meter;
pub mod stream;
pub mod transport;
