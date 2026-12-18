use openkvm_proto::{Message, ScreenEdge};
use tokio::sync::mpsc;

#[cfg(feature = "desktop-hooks")]
fn map_key(k: rdev::Key) -> u32 {
    use rdev::Key;

    // Preserve the named-key discriminants without casting the enum with `Unknown(u32)`.
    match k {
        Key::Alt => 0xE2,
        Key::AltGr => 0xE6,
        Key::Backspace => 2,
        Key::CapsLock => 3,
        Key::ControlLeft => 0xE0,
        Key::ControlRight => 0xE4,
        Key::Delete => 6,
        Key::DownArrow => 7,
        Key::End => 8,
        Key::Escape => 9,
        Key::F1 => 10,
        Key::F10 => 11,
        Key::F11 => 12,
        Key::F12 => 13,
        Key::F2 => 14,
        Key::F3 => 15,
        Key::F4 => 16,
        Key::F5 => 17,
        Key::F6 => 18,
        Key::F7 => 19,
        Key::F8 => 20,
        Key::F9 => 21,
        Key::Home => 22,
        Key::LeftArrow => 23,
        Key::MetaLeft => 0xE3,
        Key::MetaRight => 0xE7,
        Key::PageDown => 26,
        Key::PageUp => 27,
        Key::Return => 28,
        Key::RightArrow => 29,
        Key::ShiftLeft => 0xE1,
        Key::ShiftRight => 0xE5,
        Key::Space => 32,
        Key::Tab => 33,
        Key::UpArrow => 34,
        Key::PrintScreen => 35,
        Key::ScrollLock => 36,
        Key::Pause => 37,
        Key::NumLock => 38,
        Key::BackQuote => 39,
        Key::Num1 => 40,
        Key::Num2 => 41,
        Key::Num3 => 42,
        Key::Num4 => 43,
        Key::Num5 => 44,
        Key::Num6 => 45,
        Key::Num7 => 46,
        Key::Num8 => 47,
        Key::Num9 => 48,
        Key::Num0 => 49,
        Key::Minus => 50,
        Key::Equal => 51,
        Key::KeyQ => 52,
        Key::KeyW => 53,
        Key::KeyE => 54,
        Key::KeyR => 55,
        Key::KeyT => 56,
        Key::KeyY => 57,
        Key::KeyU => 58,
        Key::KeyI => 59,
        Key::KeyO => 60,
        Key::KeyP => 61,
        Key::LeftBracket => 62,
        Key::RightBracket => 63,
        Key::KeyA => 64,
        Key::KeyS => 65,
        Key::KeyD => 66,
        Key::KeyF => 67,
        Key::KeyG => 68,
        Key::KeyH => 69,
        Key::KeyJ => 70,
        Key::KeyK => 71,
        Key::KeyL => 72,
        Key::SemiColon => 73,
        Key::Quote => 74,
        Key::BackSlash => 75,
        Key::IntlBackslash => 76,
        Key::KeyZ => 77,
        Key::KeyX => 78,
        Key::KeyC => 79,
        Key::KeyV => 80,
        Key::KeyB => 81,
        Key::KeyN => 82,
        Key::KeyM => 83,
        Key::Comma => 84,
        Key::Dot => 85,
        Key::Slash => 86,
        Key::Insert => 87,
        Key::KpReturn => 88,
        Key::KpMinus => 89,
        Key::KpPlus => 90,
        Key::KpMultiply => 91,
        Key::KpDivide => 92,
        Key::Kp0 => 93,
        Key::Kp1 => 94,
        Key::Kp2 => 95,
        Key::Kp3 => 96,
        Key::Kp4 => 97,
        Key::Kp5 => 98,
        Key::Kp6 => 99,
        Key::Kp7 => 100,
        Key::Kp8 => 101,
        Key::Kp9 => 102,
        Key::KpDelete => 103,
        Key::Function => 104,
        Key::Unknown(code) => code,
    }
}

/// Spawns a background OS input listener and returns a receiver of protocol [`Message`]s.
///
/// When `desktop-hooks` is enabled, uses `rdev::listen` on a dedicated OS thread to stream
/// relative mouse deltas, mouse clicks, wheel scrolls, and key events.
pub fn spawn_input_capture(_edge: ScreenEdge) -> mpsc::Receiver<Message> {
    let (tx, rx) = mpsc::channel::<Message>(2048);

    #[cfg(feature = "desktop-hooks")]
    {
        use openkvm_proto::MouseButton;
        use rdev::{Button, Event, EventType};
        use tracing::warn;

        std::thread::spawn(move || {
            let mut last_pos: Option<(f64, f64)> = None;
            let mut seq: u32 = 0;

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

            let callback = move |event: Event| {
                let msg = match event.event_type {
                    EventType::MouseMove { x, y } => {
                        let delta = if let Some((lx, ly)) = last_pos {
                            let dx =
                                (x - lx).round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
                            let dy =
                                (y - ly).round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
                            if dx == 0 && dy == 0 {
                                None
                            } else {
                                seq = seq.wrapping_add(1);
                                Some(Message::MouseDelta { seq, dx, dy })
                            }
                        } else {
                            None
                        };
                        last_pos = Some((x, y));
                        delta
                    }
                    EventType::ButtonPress(b) => map_btn(b).map(|button| Message::MouseButton {
                        button,
                        pressed: true,
                    }),
                    EventType::ButtonRelease(b) => map_btn(b).map(|button| Message::MouseButton {
                        button,
                        pressed: false,
                    }),
                    EventType::Wheel { delta_x, delta_y } => Some(Message::MouseWheel {
                        dx: delta_x.clamp(i16::MIN as i64, i16::MAX as i64) as i16,
                        dy: delta_y.clamp(i16::MIN as i64, i16::MAX as i64) as i16,
                    }),
                    EventType::KeyPress(k) => Some(Message::KeyEvent {
                        code: map_key(k),
                        pressed: true,
                    }),
                    EventType::KeyRelease(k) => Some(Message::KeyEvent {
                        code: map_key(k),
                        pressed: false,
                    }),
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

#[cfg(all(test, feature = "desktop-hooks"))]
mod tests {
    use super::map_key;
    use rdev::Key;

    #[test]
    fn maps_named_keys_without_changing_their_wire_codes() {
        assert_eq!(map_key(Key::Escape), 9);
        assert_eq!(map_key(Key::F12), 13);
        assert_eq!(map_key(Key::KeyA), 64);
        assert_eq!(map_key(Key::KpDelete), 103);
    }

    #[test]
    fn preserves_modifier_and_unknown_key_codes() {
        assert_eq!(map_key(Key::ControlLeft), 0xE0);
        assert_eq!(map_key(Key::MetaRight), 0xE7);
        assert_eq!(map_key(Key::Unknown(0x1234)), 0x1234);
    }
}
