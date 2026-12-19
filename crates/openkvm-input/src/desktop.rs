use anyhow::{anyhow, Result};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use openkvm_proto::{MouseButton, ScreenEdge};

use crate::backend::InputInjector;

/// Cross-platform desktop input injector backed by `enigo` (Windows, macOS, Linux X11).
///
/// Tracks pressed modifier keys so `release_all_modifiers` cleanly clears any held
/// Ctrl/Alt/Shift/Meta keys when switching screens or on disconnect.
pub struct DesktopInjector {
    enigo: Enigo,
    held_modifiers: Vec<Key>,
}

// SAFETY: on macOS enigo holds a `CGEventSource`, which is a plain CoreFoundation handle
// without thread affinity. The injector is only ever used behind a `Mutex`, so access is
// serialized and it is never used from two threads at once.
#[cfg(target_os = "macos")]
unsafe impl Send for DesktopInjector {}

impl DesktopInjector {
    pub fn new() -> Result<Self> {
        let enigo = Enigo::new(&Settings::default())
            .map_err(|e| anyhow!("failed to initialize OS input injector: {e}"))?;
        Ok(Self {
            enigo,
            held_modifiers: Vec::new(),
        })
    }

    /// Maps a protocol button to enigo's. Returns `None` for buttons the platform lacks
    /// (enigo has no Back/Forward button on macOS).
    fn map_button(button: MouseButton) -> Option<Button> {
        match button {
            MouseButton::Left => Some(Button::Left),
            MouseButton::Right => Some(Button::Right),
            MouseButton::Middle => Some(Button::Middle),
            #[cfg(not(target_os = "macos"))]
            MouseButton::Back => Some(Button::Back),
            #[cfg(not(target_os = "macos"))]
            MouseButton::Forward => Some(Button::Forward),
            #[cfg(target_os = "macos")]
            MouseButton::Back | MouseButton::Forward => None,
        }
    }

    fn map_modifier(code: u32) -> Option<Key> {
        match code {
            0xE0 | 0xE4 => Some(Key::Control),
            0xE1 | 0xE5 => Some(Key::Shift),
            0xE2 | 0xE6 => Some(Key::Alt),
            0xE3 | 0xE7 => Some(Key::Meta),
            _ => None,
        }
    }

    /// Maps a USB HID usage code (the wire format for non-modifier keys) to an enigo key.
    fn map_hid(code: u32) -> Option<Key> {
        Some(match code {
            0x04..=0x1D => Key::Unicode((b'a' + (code - 0x04) as u8) as char),
            0x1E..=0x26 => Key::Unicode((b'1' + (code - 0x1E) as u8) as char),
            0x27 => Key::Unicode('0'),
            0x28 => Key::Return,
            0x29 => Key::Escape,
            0x2A => Key::Backspace,
            0x2B => Key::Tab,
            0x2C => Key::Space,
            0x2D => Key::Unicode('-'),
            0x2E => Key::Unicode('='),
            0x2F => Key::Unicode('['),
            0x30 => Key::Unicode(']'),
            0x31 => Key::Unicode('\\'),
            0x33 => Key::Unicode(';'),
            0x34 => Key::Unicode('\''),
            0x35 => Key::Unicode('`'),
            0x36 => Key::Unicode(','),
            0x37 => Key::Unicode('.'),
            0x38 => Key::Unicode('/'),
            0x39 => Key::CapsLock,
            0x3A => Key::F1,
            0x3B => Key::F2,
            0x3C => Key::F3,
            0x3D => Key::F4,
            0x3E => Key::F5,
            0x3F => Key::F6,
            0x40 => Key::F7,
            0x41 => Key::F8,
            0x42 => Key::F9,
            0x43 => Key::F10,
            0x44 => Key::F11,
            0x45 => Key::F12,
            0x4A => Key::Home,
            0x4B => Key::PageUp,
            0x4C => Key::Delete,
            0x4D => Key::End,
            0x4E => Key::PageDown,
            0x4F => Key::RightArrow,
            0x50 => Key::LeftArrow,
            0x51 => Key::DownArrow,
            0x52 => Key::UpArrow,
            _ => return None,
        })
    }
}

impl InputInjector for DesktopInjector {
    fn move_mouse_relative(&mut self, dx: i16, dy: i16) -> Result<()> {
        self.enigo
            .move_mouse(i32::from(dx), i32::from(dy), Coordinate::Rel)
            .map_err(|e| anyhow!("mouse move failed: {e}"))
    }

    fn mouse_button(&mut self, button: MouseButton, pressed: bool) -> Result<()> {
        let dir = if pressed {
            Direction::Press
        } else {
            Direction::Release
        };
        let Some(button) = Self::map_button(button) else {
            return Ok(());
        };
        self.enigo
            .button(button, dir)
            .map_err(|e| anyhow!("mouse button failed: {e}"))
    }

    fn mouse_wheel(&mut self, dx: i16, dy: i16) -> Result<()> {
        if dy != 0 {
            self.enigo
                .scroll(i32::from(dy), Axis::Vertical)
                .map_err(|e| anyhow!("vertical scroll failed: {e}"))?;
        }
        if dx != 0 {
            self.enigo
                .scroll(i32::from(dx), Axis::Horizontal)
                .map_err(|e| anyhow!("horizontal scroll failed: {e}"))?;
        }
        Ok(())
    }

    fn key_event(&mut self, code: u32, pressed: bool) -> Result<()> {
        let dir = if pressed {
            Direction::Press
        } else {
            Direction::Release
        };

        if let Some(mod_key) = Self::map_modifier(code) {
            if pressed {
                if !self.held_modifiers.contains(&mod_key) {
                    self.held_modifiers.push(mod_key);
                }
            } else {
                self.held_modifiers.retain(|k| k != &mod_key);
            }
            return self
                .enigo
                .key(mod_key, dir)
                .map_err(|e| anyhow!("modifier key event failed: {e}"));
        }

        let key = Self::map_hid(code).ok_or_else(|| anyhow!("unmapped key code {code:#x}"))?;
        self.enigo
            .key(key, dir)
            .map_err(|e| anyhow!("key event failed: {e}"))
    }

    fn warp_to_edge(&mut self, edge: ScreenEdge, pos_norm: u16) -> Result<()> {
        let (w, h) = self
            .enigo
            .main_display()
            .map_err(|e| anyhow!("failed to query display geometry: {e}"))?;
        let ratio = f64::from(pos_norm) / f64::from(u16::MAX);
        let (x, y) = match edge {
            ScreenEdge::Left => (2, (ratio * f64::from(h)) as i32),
            ScreenEdge::Right => ((w - 2).max(0), (ratio * f64::from(h)) as i32),
            ScreenEdge::Top => ((ratio * f64::from(w)) as i32, 2),
            ScreenEdge::Bottom => ((ratio * f64::from(w)) as i32, (h - 2).max(0)),
        };
        self.enigo
            .move_mouse(x, y, Coordinate::Abs)
            .map_err(|e| anyhow!("cursor edge warp failed: {e}"))
    }

    fn release_all_modifiers(&mut self) -> Result<()> {
        for key in self.held_modifiers.drain(..) {
            let _ = self.enigo.key(key, Direction::Release);
        }
        Ok(())
    }
}
