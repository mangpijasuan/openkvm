use anyhow::{anyhow, Result};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use openkvm_proto::{MouseButton, ScreenEdge};
use tracing::warn;

use crate::backend::InputInjector;

/// Tracks held modifier HID codes so paired modifiers mapped to the same OS `Key`
/// (e.g., `Alt` + `AltGr` -> `Key::Alt`) are only released once both sides are up.
#[derive(Default)]
struct ModifierTracker {
    held_codes: Vec<u32>,
}

impl ModifierTracker {
    /// Records a modifier press/release and returns `Some(key)` when an OS key transition should be emitted.
    fn update(&mut self, code: u32, pressed: bool) -> Option<Key> {
        let key = DesktopInjector::map_modifier(code)?;
        if pressed {
            let already_held = self
                .held_codes
                .iter()
                .any(|&c| DesktopInjector::map_modifier(c) == Some(key));
            if !self.held_codes.contains(&code) {
                self.held_codes.push(code);
            }
            if already_held {
                None
            } else {
                Some(key)
            }
        } else {
            let was_present = self.held_codes.contains(&code);
            self.held_codes.retain(|&c| c != code);
            let still_held = self
                .held_codes
                .iter()
                .any(|&c| DesktopInjector::map_modifier(c) == Some(key));
            if was_present && !still_held {
                Some(key)
            } else {
                None
            }
        }
    }

    /// Drains all held modifier keys, returning each distinct OS `Key` to release.
    fn drain_keys(&mut self) -> Vec<Key> {
        let mut keys = Vec::new();
        for code in self.held_codes.drain(..) {
            if let Some(key) = DesktopInjector::map_modifier(code) {
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
        keys
    }
}

fn compute_edge_warp(w: i32, h: i32, edge: ScreenEdge, pos_norm: u16) -> Result<(i32, i32)> {
    if w <= 0 || h <= 0 {
        return Err(anyhow!("invalid display geometry: {w}x{h}"));
    }
    let ratio = f64::from(pos_norm) / f64::from(u16::MAX);
    let max_x = w.saturating_sub(1);
    let max_y = h.saturating_sub(1);
    let x_pos = (ratio * f64::from(max_x)).round() as i32;
    let y_pos = (ratio * f64::from(max_y)).round() as i32;
    let coords = match edge {
        ScreenEdge::Left => (2.min(max_x), y_pos),
        ScreenEdge::Right => (w.saturating_sub(2).max(0), y_pos),
        ScreenEdge::Top => (x_pos, 2.min(max_y)),
        ScreenEdge::Bottom => (x_pos, h.saturating_sub(2).max(0)),
    };
    Ok(coords)
}

/// Cross-platform desktop input injector backed by `enigo` (Windows, macOS, Linux X11).
///
/// Tracks pressed modifier keys so `release_all_modifiers` cleanly clears any held
/// Ctrl/Alt/Shift/Meta keys when switching screens or on disconnect.
pub struct DesktopInjector {
    enigo: Enigo,
    modifiers: ModifierTracker,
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
            modifiers: ModifierTracker::default(),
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
            0xE0 => Some(Key::LControl),
            0xE4 => Some(Key::RControl),
            0xE1 => Some(Key::LShift),
            0xE5 => Some(Key::RShift),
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

        if Self::map_modifier(code).is_some() {
            if let Some(mod_key) = self.modifiers.update(code, pressed) {
                return self
                    .enigo
                    .key(mod_key, dir)
                    .map_err(|e| anyhow!("modifier key event failed: {e}"));
            }
            return Ok(());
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
        let (x, y) = compute_edge_warp(w, h, edge, pos_norm)?;
        self.enigo
            .move_mouse(x, y, Coordinate::Abs)
            .map_err(|e| anyhow!("cursor edge warp failed: {e}"))
    }

    fn release_all_modifiers(&mut self) -> Result<()> {
        for key in self.modifiers.drain_keys() {
            if let Err(e) = self.enigo.key(key, Direction::Release) {
                warn!(?key, error = %e, "failed to release modifier key");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifier_tracker_handles_shared_and_distinct_modifiers() {
        let mut tracker = ModifierTracker::default();
        assert_eq!(tracker.update(0xE2, true), Some(Key::Alt));
        // Second Alt (AltGr) sharing Key::Alt should not emit duplicate press.
        assert_eq!(tracker.update(0xE6, true), None);
        // Releasing first Alt while AltGr is still held must not release Key::Alt.
        assert_eq!(tracker.update(0xE2, false), None);
        assert_eq!(tracker.update(0xE6, false), Some(Key::Alt));

        // Left/Right Control are distinct keys.
        assert_eq!(tracker.update(0xE0, true), Some(Key::LControl));
        assert_eq!(tracker.update(0xE4, true), Some(Key::RControl));
        assert_eq!(tracker.drain_keys(), vec![Key::LControl, Key::RControl]);
        assert!(tracker.drain_keys().is_empty());
    }

    #[test]
    fn compute_edge_warp_stays_in_bounds() {
        assert_eq!(
            compute_edge_warp(1920, 1080, ScreenEdge::Left, 0).unwrap(),
            (2, 0)
        );
        assert_eq!(
            compute_edge_warp(1920, 1080, ScreenEdge::Left, u16::MAX).unwrap(),
            (2, 1079)
        );
        assert_eq!(
            compute_edge_warp(1920, 1080, ScreenEdge::Right, u16::MAX).unwrap(),
            (1918, 1079)
        );
        assert_eq!(
            compute_edge_warp(1920, 1080, ScreenEdge::Top, u16::MAX).unwrap(),
            (1919, 2)
        );
        assert_eq!(
            compute_edge_warp(1920, 1080, ScreenEdge::Bottom, 0).unwrap(),
            (0, 1078)
        );
        assert!(compute_edge_warp(0, 1080, ScreenEdge::Left, 0).is_err());
    }
}
