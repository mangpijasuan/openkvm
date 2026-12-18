use bytes::{Buf, BufMut, Bytes, BytesMut};
use thiserror::Error;

use crate::{Message, MouseButton, ScreenEdge, MAX_CLIPBOARD_BYTES};

const TAG_HELLO: u8 = 0x01;
const TAG_MOUSE_DELTA: u8 = 0x02;
const TAG_MOUSE_BUTTON: u8 = 0x03;
const TAG_MOUSE_WHEEL: u8 = 0x04;
const TAG_KEY_EVENT: u8 = 0x05;
const TAG_EDGE_SWITCH: u8 = 0x06;
const TAG_RELEASE_MODIFIERS: u8 = 0x07;
const TAG_CLIPBOARD_TEXT: u8 = 0x08;
const TAG_HEARTBEAT_PING: u8 = 0x09;
const TAG_HEARTBEAT_PONG: u8 = 0x0A;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProtoError {
    #[error("packet truncated: expected at least {expected} bytes, got {actual}")]
    Truncated { expected: usize, actual: usize },
    #[error("unknown message tag: 0x{0:02x}")]
    UnknownTag(u8),
    #[error("invalid enum value for {0}: {1}")]
    InvalidEnumValue(&'static str, u8),
    #[error("invalid UTF-8 string payload")]
    InvalidUtf8,
    #[error("payload exceeds maximum allowed size ({size} > {max})")]
    PayloadTooLarge { size: usize, max: usize },
}

fn ensure_remaining(buf: &[u8], expected: usize) -> Result<(), ProtoError> {
    if buf.len() < expected {
        return Err(ProtoError::Truncated {
            expected,
            actual: buf.len(),
        });
    }
    Ok(())
}

/// Encodes a [`Message`] into a compact little-endian byte buffer.
pub fn encode_message(msg: &Message) -> Result<Bytes, ProtoError> {
    let mut buf = BytesMut::with_capacity(32);
    match msg {
        Message::Hello { version, name } => {
            let name_bytes = name.as_bytes();
            if name_bytes.len() > 255 {
                return Err(ProtoError::PayloadTooLarge {
                    size: name_bytes.len(),
                    max: 255,
                });
            }
            buf.put_u8(TAG_HELLO);
            buf.put_u16_le(*version);
            buf.put_u8(name_bytes.len() as u8);
            buf.put_slice(name_bytes);
        }
        Message::MouseDelta { seq, dx, dy } => {
            buf.put_u8(TAG_MOUSE_DELTA);
            buf.put_u32_le(*seq);
            buf.put_i16_le(*dx);
            buf.put_i16_le(*dy);
        }
        Message::MouseButton { button, pressed } => {
            buf.put_u8(TAG_MOUSE_BUTTON);
            buf.put_u8(*button as u8);
            buf.put_u8(u8::from(*pressed));
        }
        Message::MouseWheel { dx, dy } => {
            buf.put_u8(TAG_MOUSE_WHEEL);
            buf.put_i16_le(*dx);
            buf.put_i16_le(*dy);
        }
        Message::KeyEvent { code, pressed } => {
            buf.put_u8(TAG_KEY_EVENT);
            buf.put_u32_le(*code);
            buf.put_u8(u8::from(*pressed));
        }
        Message::EdgeSwitch {
            enter,
            edge,
            pos_norm,
        } => {
            buf.put_u8(TAG_EDGE_SWITCH);
            buf.put_u8(u8::from(*enter));
            buf.put_u8(*edge as u8);
            buf.put_u16_le(*pos_norm);
        }
        Message::ReleaseAllModifiers => {
            buf.put_u8(TAG_RELEASE_MODIFIERS);
        }
        Message::ClipboardText { text } => {
            let bytes = text.as_bytes();
            if bytes.len() > MAX_CLIPBOARD_BYTES {
                return Err(ProtoError::PayloadTooLarge {
                    size: bytes.len(),
                    max: MAX_CLIPBOARD_BYTES,
                });
            }
            buf.put_u8(TAG_CLIPBOARD_TEXT);
            buf.put_u32_le(bytes.len() as u32);
            buf.put_slice(bytes);
        }
        Message::HeartbeatPing { seq, sent_ns } => {
            buf.put_u8(TAG_HEARTBEAT_PING);
            buf.put_u32_le(*seq);
            buf.put_u64_le(*sent_ns);
        }
        Message::HeartbeatPong { seq, sent_ns } => {
            buf.put_u8(TAG_HEARTBEAT_PONG);
            buf.put_u32_le(*seq);
            buf.put_u64_le(*sent_ns);
        }
    }
    Ok(buf.freeze())
}

/// Decodes a [`Message`] from a byte slice.
pub fn decode_message(mut src: &[u8]) -> Result<Message, ProtoError> {
    ensure_remaining(src, 1)?;
    let tag = src.get_u8();
    match tag {
        TAG_HELLO => {
            ensure_remaining(src, 3)?;
            let version = src.get_u16_le();
            let name_len = src.get_u8() as usize;
            ensure_remaining(src, name_len)?;
            let name =
                std::str::from_utf8(&src[..name_len]).map_err(|_| ProtoError::InvalidUtf8)?;
            Ok(Message::Hello {
                version,
                name: name.to_owned(),
            })
        }
        TAG_MOUSE_DELTA => {
            ensure_remaining(src, 8)?;
            let seq = src.get_u32_le();
            let dx = src.get_i16_le();
            let dy = src.get_i16_le();
            Ok(Message::MouseDelta { seq, dx, dy })
        }
        TAG_MOUSE_BUTTON => {
            ensure_remaining(src, 2)?;
            let button = MouseButton::from_u8(src.get_u8())?;
            let pressed = src.get_u8() != 0;
            Ok(Message::MouseButton { button, pressed })
        }
        TAG_MOUSE_WHEEL => {
            ensure_remaining(src, 4)?;
            let dx = src.get_i16_le();
            let dy = src.get_i16_le();
            Ok(Message::MouseWheel { dx, dy })
        }
        TAG_KEY_EVENT => {
            ensure_remaining(src, 5)?;
            let code = src.get_u32_le();
            let pressed = src.get_u8() != 0;
            Ok(Message::KeyEvent { code, pressed })
        }
        TAG_EDGE_SWITCH => {
            ensure_remaining(src, 4)?;
            let enter = src.get_u8() != 0;
            let edge = ScreenEdge::from_u8(src.get_u8())?;
            let pos_norm = src.get_u16_le();
            Ok(Message::EdgeSwitch {
                enter,
                edge,
                pos_norm,
            })
        }
        TAG_RELEASE_MODIFIERS => Ok(Message::ReleaseAllModifiers),
        TAG_CLIPBOARD_TEXT => {
            ensure_remaining(src, 4)?;
            let len = src.get_u32_le() as usize;
            if len > MAX_CLIPBOARD_BYTES {
                return Err(ProtoError::PayloadTooLarge {
                    size: len,
                    max: MAX_CLIPBOARD_BYTES,
                });
            }
            ensure_remaining(src, len)?;
            let text = std::str::from_utf8(&src[..len]).map_err(|_| ProtoError::InvalidUtf8)?;
            Ok(Message::ClipboardText {
                text: text.to_owned(),
            })
        }
        TAG_HEARTBEAT_PING => {
            ensure_remaining(src, 12)?;
            let seq = src.get_u32_le();
            let sent_ns = src.get_u64_le();
            Ok(Message::HeartbeatPing { seq, sent_ns })
        }
        TAG_HEARTBEAT_PONG => {
            ensure_remaining(src, 12)?;
            let seq = src.get_u32_le();
            let sent_ns = src.get_u64_le();
            Ok(Message::HeartbeatPong { seq, sent_ns })
        }
        other => Err(ProtoError::UnknownTag(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_all_messages() {
        let samples = vec![
            Message::Hello {
                version: 1,
                name: "desktop-main".into(),
            },
            Message::MouseDelta {
                seq: 42,
                dx: -12,
                dy: 7,
            },
            Message::MouseButton {
                button: MouseButton::Left,
                pressed: true,
            },
            Message::MouseWheel { dx: 0, dy: -120 },
            Message::KeyEvent {
                code: 0x04,
                pressed: true,
            },
            Message::EdgeSwitch {
                enter: true,
                edge: ScreenEdge::Right,
                pos_norm: 32768,
            },
            Message::ReleaseAllModifiers,
            Message::ClipboardText {
                text: "Hello from OpenKVM!".into(),
            },
            Message::HeartbeatPing {
                seq: 9,
                sent_ns: 123_456_789,
            },
            Message::HeartbeatPong {
                seq: 9,
                sent_ns: 123_456_789,
            },
        ];

        for msg in samples {
            let encoded = encode_message(&msg).expect("encode should succeed");
            if matches!(msg, Message::MouseDelta { .. }) {
                assert_eq!(encoded.len(), 9, "MouseDelta must stay 9 bytes");
            }
            let decoded = decode_message(&encoded).expect("decode should succeed");
            assert_eq!(msg, decoded);
        }
    }
}
