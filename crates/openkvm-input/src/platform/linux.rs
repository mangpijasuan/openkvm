//! Linux native hook integration point (X11 `XGrabPointer`/`XGrabKeyboard` and Wayland `libei` / XDG InputCapture portal).

use super::NativeInputGrabber;
use anyhow::Result;

#[derive(Default)]
pub struct LinuxGrabber {
    grabbed: bool,
}

impl NativeInputGrabber for LinuxGrabber {
    fn set_grabbed(&mut self, grabbed: bool) -> Result<()> {
        self.grabbed = grabbed;
        Ok(())
    }

    fn is_grabbed(&self) -> bool {
        self.grabbed
    }
}
