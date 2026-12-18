use anyhow::Result;
use openkvm_proto::{MouseButton, ScreenEdge};
use tracing::debug;

/// Abstraction for injecting remote keyboard and mouse events into the local OS.
pub trait InputInjector: Send {
    fn move_mouse_relative(&mut self, dx: i16, dy: i16) -> Result<()>;
    fn mouse_button(&mut self, button: MouseButton, pressed: bool) -> Result<()>;
    fn mouse_wheel(&mut self, dx: i16, dy: i16) -> Result<()>;
    fn key_event(&mut self, code: u32, pressed: bool) -> Result<()>;
    fn warp_to_edge(&mut self, edge: ScreenEdge, pos_norm: u16) -> Result<()>;
    fn release_all_modifiers(&mut self) -> Result<()>;
}

/// No-op / logging injector used for headless testing and CI environments.
#[derive(Default)]
pub struct MockInjector {
    pub events_received: u64,
}

impl InputInjector for MockInjector {
    fn move_mouse_relative(&mut self, dx: i16, dy: i16) -> Result<()> {
        self.events_received += 1;
        debug!(dx, dy, "mock mouse delta");
        Ok(())
    }

    fn mouse_button(&mut self, button: MouseButton, pressed: bool) -> Result<()> {
        self.events_received += 1;
        debug!(?button, pressed, "mock mouse button");
        Ok(())
    }

    fn mouse_wheel(&mut self, dx: i16, dy: i16) -> Result<()> {
        self.events_received += 1;
        debug!(dx, dy, "mock mouse wheel");
        Ok(())
    }

    fn key_event(&mut self, code: u32, pressed: bool) -> Result<()> {
        self.events_received += 1;
        debug!(code, pressed, "mock key event");
        Ok(())
    }

    fn warp_to_edge(&mut self, edge: ScreenEdge, pos_norm: u16) -> Result<()> {
        self.events_received += 1;
        debug!(?edge, pos_norm, "mock edge warp");
        Ok(())
    }

    fn release_all_modifiers(&mut self) -> Result<()> {
        debug!("mock release all modifiers");
        Ok(())
    }
}

/// Creates the platform-appropriate injector (`DesktopInjector` when `desktop-hooks` is enabled).
pub fn create_injector(mock_only: bool) -> Result<Box<dyn InputInjector>> {
    if mock_only {
        return Ok(Box::new(MockInjector::default()));
    }
    #[cfg(feature = "desktop-hooks")]
    {
        Ok(Box::new(crate::desktop::DesktopInjector::new()?))
    }
    #[cfg(not(feature = "desktop-hooks"))]
    {
        Ok(Box::new(MockInjector::default()))
    }
}
