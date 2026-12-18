//! macOS native hook integration point (`CGEventTapCreate` + `CGAssociateMouseAndMouseCursorPosition`).
//!
//! Milestone 2 target: create an active `CGEventTap` returning `NULL` to swallow host events
//! while `grabbed == true` and hide/pin the cursor using CoreGraphics. Requires Accessibility
//! and Input Monitoring permissions.

use anyhow::Result;
use super::NativeInputGrabber;

#[derive(Default)]
pub struct MacOsGrabber {
    grabbed: bool,
}

impl NativeInputGrabber for MacOsGrabber {
    fn set_grabbed(&mut self, grabbed: bool) -> Result<()> {
        self.grabbed = grabbed;
        Ok(())
    }

    fn is_grabbed(&self) -> bool {
        self.grabbed
    }
}
