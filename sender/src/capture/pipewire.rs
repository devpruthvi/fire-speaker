//! PipeWire capture from the `fire-speaker` sink's monitor.

pub fn check() -> anyhow::Result<()> {
    ::pipewire::init();
    let mainloop = ::pipewire::main_loop::MainLoopRc::new(None)?;
    let context = ::pipewire::context::ContextRc::new(&mainloop, None)?;
    let _core = context.connect_rc(None)?;
    Ok(())
}
