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

impl DesktopInjector {
    pub fn new() -> Result<Self> {
        let enigo = Enigo::new(&Settings::default())
            .map_err(|e| anyhow!("failed to initialize OS input injector: {e}"))?;
        Ok(Self {
            enigo,
            held_modifiers: Vec::new(),
        })
    }

    fn map_button(button: MouseButton) -> Button {
        match button {
            MouseButton::Left => Button::Left,
            MouseButton::Right => Button::Right,
            MouseButton::Middle => Button::Middle,
            MouseButton::Back => Button::Back,
            MouseButton::Forward => Button::Forward,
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
        self.enigo
            .button(Self::map_button(button), dir)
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

        // Fallback raw keycode injection for platform-neutral keycodes.
        self.enigo
            .key(Key::Other(code), dir)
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
