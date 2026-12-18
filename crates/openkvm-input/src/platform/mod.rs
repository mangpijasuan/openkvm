//! OS-native grab/trap hook boundaries.
//!
//! v0.1 uses `rdev::listen` (passive observation). To hide and lock the local cursor
//! while controlling a remote machine, implement `NativeInputGrabber` per OS below.

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;

use anyhow::Result;

/// Trait for OS-native exclusive input grabbing (blocks local host events while Remote is active).
pub trait NativeInputGrabber: Send {
    fn set_grabbed(&mut self, grabbed: bool) -> Result<()>;
    fn is_grabbed(&self) -> bool;
}
