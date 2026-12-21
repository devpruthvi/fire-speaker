//! Audio capture. One backend per OS; each delivers interleaved 48 kHz stereo frames.

#[cfg(target_os = "linux")]
mod pipewire;

/// Verifies that the platform audio backend can be initialised.
pub fn check_backend() -> anyhow::Result<()> {
    #[cfg(target_os = "linux")]
    {
        pipewire::check()
    }
    #[cfg(not(target_os = "linux"))]
    {
        anyhow::bail!("no capture backend for this platform yet")
    }
}
