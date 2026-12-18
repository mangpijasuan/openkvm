//! Windows native hook integration point (`WH_MOUSE_LL` / `WH_KEYBOARD_LL` + `ClipCursor`).
//!
//! Milestone 2 target: implement `SetWindowsHookExW` via `windows-sys` so events return
//! `1` (swallowed) while `grabbed == true`, and run an optional Windows Service for
//! UAC / Secure Desktop support.

use anyhow::Result;
use super::NativeInputGrabber;

#[derive(Default)]
pub struct WindowsGrabber {
    grabbed: bool,
}

impl NativeInputGrabber for WindowsGrabber {
    fn set_grabbed(&mut self, grabbed: bool) -> Result<()> {
        self.grabbed = grabbed;
        Ok(())
    }

    fn is_grabbed(&self) -> bool {
        self.grabbed
    }
}
