use openkvm_proto::{Message, ScreenEdge};
use tokio::sync::mpsc;

/// Spawns a background OS input listener and returns a receiver of protocol [`Message`]s.
///
/// When `desktop-hooks` is enabled, uses `rdev::listen` on a dedicated OS thread to stream
/// relative mouse deltas, mouse clicks, wheel scrolls, and key events.
pub fn spawn_input_capture(_edge: ScreenEdge) -> mpsc::Receiver<Message> {
    let (tx, rx) = mpsc::channel::<Message>(2048);

    #[cfg(feature = "desktop-hooks")]
    {
        use openkvm_proto::MouseButton;
        use rdev::{Button, Event, EventType, Key};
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
                    Key::Unknown(code) => code,
                    other => other as u32,
                }
            };

            let callback = move |event: Event| {
                let msg = match event.event_type {
                    EventType::MouseMove { x, y } => {
                        let delta = if let Some((lx, ly)) = last_pos {
                            let dx = (x - lx).round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
                            let dy = (y - ly).round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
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
