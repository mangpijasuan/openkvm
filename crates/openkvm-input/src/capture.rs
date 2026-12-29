use openkvm_proto::{Message, ScreenEdge};
use tokio::sync::mpsc;

/// Converts absolute cursor coordinates into integer `i16` relative deltas without dropping
/// slow sub-pixel motion or clamped overflow.
#[cfg(any(feature = "desktop-hooks", test))]
#[derive(Default)]
struct MouseDeltaAccumulator {
    last_pos: Option<(f64, f64)>,
    seq: u32,
}

#[cfg(any(feature = "desktop-hooks", test))]
impl MouseDeltaAccumulator {
    fn push(&mut self, x: f64, y: f64) -> Option<Message> {
        let Some((lx, ly)) = self.last_pos else {
            self.last_pos = Some((x, y));
            return None;
        };
        let dx = (x - lx).round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        let dy = (y - ly).round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        if dx == 0 && dy == 0 {
            return None;
        }
        self.last_pos = Some((lx + f64::from(dx), ly + f64::from(dy)));
        self.seq = self.seq.wrapping_add(1);
        Some(Message::MouseDelta {
            seq: self.seq,
            dx,
            dy,
        })
    }
}

/// Spawns a background OS input listener and returns a receiver of protocol [`Message`]s.
///
/// When `desktop-hooks` is enabled, uses `rdev::listen` on a dedicated OS thread to stream
/// relative mouse deltas, mouse clicks, wheel scrolls, and key events.
///
/// Note: `rdev::listen` is passive observation and cannot swallow local host input, so `_edge`
/// is reserved for Milestone 2's OS-native grabbers in `platform::*`.
pub fn spawn_input_capture(_edge: ScreenEdge) -> mpsc::Receiver<Message> {
    let (tx, rx) = mpsc::channel::<Message>(2048);

    #[cfg(feature = "desktop-hooks")]
    {
        use openkvm_proto::MouseButton;
        use rdev::{Button, Event, EventType, Key};
        use tracing::warn;

        std::thread::spawn(move || {
            let mut mouse_acc = MouseDeltaAccumulator::default();

            let map_btn = |b: Button| -> Option<MouseButton> {
                match b {
                    Button::Left => Some(MouseButton::Left),
                    Button::Right => Some(MouseButton::Right),
                    Button::Middle => Some(MouseButton::Middle),
                    Button::Unknown(8) => Some(MouseButton::Back),
                    Button::Unknown(9) => Some(MouseButton::Forward),
                    _ => None,
                }
            };

            const HID_KEYS: &[(Key, u32)] = &[
                (Key::KeyA, 0x04),
                (Key::KeyB, 0x05),
                (Key::KeyC, 0x06),
                (Key::KeyD, 0x07),
                (Key::KeyE, 0x08),
                (Key::KeyF, 0x09),
                (Key::KeyG, 0x0A),
                (Key::KeyH, 0x0B),
                (Key::KeyI, 0x0C),
                (Key::KeyJ, 0x0D),
                (Key::KeyK, 0x0E),
                (Key::KeyL, 0x0F),
                (Key::KeyM, 0x10),
                (Key::KeyN, 0x11),
                (Key::KeyO, 0x12),
                (Key::KeyP, 0x13),
                (Key::KeyQ, 0x14),
                (Key::KeyR, 0x15),
                (Key::KeyS, 0x16),
                (Key::KeyT, 0x17),
                (Key::KeyU, 0x18),
                (Key::KeyV, 0x19),
                (Key::KeyW, 0x1A),
                (Key::KeyX, 0x1B),
                (Key::KeyY, 0x1C),
                (Key::KeyZ, 0x1D),
                (Key::Num1, 0x1E),
                (Key::Num2, 0x1F),
                (Key::Num3, 0x20),
                (Key::Num4, 0x21),
                (Key::Num5, 0x22),
                (Key::Num6, 0x23),
                (Key::Num7, 0x24),
                (Key::Num8, 0x25),
                (Key::Num9, 0x26),
                (Key::Num0, 0x27),
                (Key::Return, 0x28),
                (Key::Escape, 0x29),
                (Key::Backspace, 0x2A),
                (Key::Tab, 0x2B),
                (Key::Space, 0x2C),
                (Key::Minus, 0x2D),
                (Key::Equal, 0x2E),
                (Key::LeftBracket, 0x2F),
                (Key::RightBracket, 0x30),
                (Key::BackSlash, 0x31),
                (Key::SemiColon, 0x33),
                (Key::Quote, 0x34),
                (Key::BackQuote, 0x35),
                (Key::Comma, 0x36),
                (Key::Dot, 0x37),
                (Key::Slash, 0x38),
                (Key::CapsLock, 0x39),
                (Key::Home, 0x4A),
                (Key::PageUp, 0x4B),
                (Key::Delete, 0x4C),
                (Key::End, 0x4D),
                (Key::PageDown, 0x4E),
                (Key::RightArrow, 0x4F),
                (Key::LeftArrow, 0x50),
                (Key::DownArrow, 0x51),
                (Key::UpArrow, 0x52),
                (Key::F1, 0x3A),
                (Key::F2, 0x3B),
                (Key::F3, 0x3C),
                (Key::F4, 0x3D),
                (Key::F5, 0x3E),
                (Key::F6, 0x3F),
                (Key::F7, 0x40),
                (Key::F8, 0x41),
                (Key::F9, 0x42),
                (Key::F10, 0x43),
                (Key::F11, 0x44),
                (Key::F12, 0x45),
            ];

            let map_key = |k: Key| -> u32 {
                match k {
                    Key::ControlLeft => 0xE0,
                    Key::ShiftLeft => 0xE1,
                    Key::Alt => 0xE2,
                    Key::MetaLeft => 0xE3,
                    Key::ControlRight => 0xE4,
                    Key::ShiftRight => 0xE5,
                    Key::AltGr => 0xE6,
                    Key::MetaRight => 0xE7,
                    // Everything else travels as a USB HID usage code (0 = unmapped, not sent).
                    other => HID_KEYS
                        .iter()
                        .find(|(key, _)| *key == other)
                        .map_or(0, |(_, code)| *code),
                }
            };

            let callback = move |event: Event| {
                if tx.is_closed() {
                    return;
                }
                let msg = match event.event_type {
                    EventType::MouseMove { x, y } => mouse_acc.push(x, y),
                    EventType::ButtonPress(b) => map_btn(b).map(|button| Message::MouseButton {
                        button,
                        pressed: true,
                    }),
                    EventType::ButtonRelease(b) => map_btn(b).map(|button| Message::MouseButton {
                        button,
                        pressed: false,
                    }),
                    EventType::Wheel { delta_x, delta_y } => {
                        let dx = delta_x.clamp(i16::MIN as i64, i16::MAX as i64) as i16;
                        let dy = delta_y.clamp(i16::MIN as i64, i16::MAX as i64) as i16;
                        if dx == 0 && dy == 0 {
                            None
                        } else {
                            Some(Message::MouseWheel { dx, dy })
                        }
                    }
                    EventType::KeyPress(k) => match map_key(k) {
                        0 => None,
                        code => Some(Message::KeyEvent {
                            code,
                            pressed: true,
                        }),
                    },
                    EventType::KeyRelease(k) => match map_key(k) {
                        0 => None,
                        code => Some(Message::KeyEvent {
                            code,
                            pressed: false,
                        }),
                    },
                };

                if let Some(m) = msg {
                    let _ = tx.try_send(m);
                }
            };

            if let Err(err) = rdev::listen(callback) {
                warn!("global input capture stopped: {err:?}");
            }
        });
    }

    #[cfg(not(feature = "desktop-hooks"))]
    {
        let _ = tx;
    }

    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_delta_accumulator_preserves_subpixel_motion() {
        let mut acc = MouseDeltaAccumulator::default();
        assert_eq!(acc.push(100.0, 100.0), None);
        assert_eq!(acc.push(100.4, 100.0), None);
        assert_eq!(
            acc.push(100.8, 100.0),
            Some(Message::MouseDelta {
                seq: 1,
                dx: 1,
                dy: 0,
            })
        );
        // Residual -0.2 kept: moving +0.2 returns to 101.0 (0 delta).
        assert_eq!(acc.push(101.0, 100.0), None);
    }

    #[test]
    fn mouse_delta_accumulator_carries_clamped_overflow() {
        let mut acc = MouseDeltaAccumulator::default();
        assert_eq!(acc.push(0.0, 0.0), None);
        assert_eq!(
            acc.push(40_000.0, 0.0),
            Some(Message::MouseDelta {
                seq: 1,
                dx: i16::MAX,
                dy: 0,
            })
        );
        assert_eq!(
            acc.push(40_000.0, 0.0),
            Some(Message::MouseDelta {
                seq: 2,
                dx: (40_000_i32 - i32::from(i16::MAX)) as i16,
                dy: 0,
            })
        );
    }
}
