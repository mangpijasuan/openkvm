//! Compact binary wire protocol for OpenKVM.
//!
//! Design goals:
//! - Mouse deltas fit in 9 bytes so they travel inside single QUIC datagrams.
//! - Edge transitions use normalized 0..=65535 coordinates for mixed-DPI screens.
//! - Explicit `ReleaseAllModifiers` safety message prevents stuck modifier keys.

pub mod codec;

pub use codec::{decode_message, encode_message, ProtoError};

/// Wire protocol version negotiated on connection startup.
pub const PROTOCOL_VERSION: u16 = 1;

/// Maximum allowed clipboard text payload (4 MiB).
pub const MAX_CLIPBOARD_BYTES: usize = 4 * 1024 * 1024;

/// Screen edge where the cursor crosses between machines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ScreenEdge {
    Left = 0,
    Right = 1,
    Top = 2,
    Bottom = 3,
}

impl ScreenEdge {
    pub fn from_u8(v: u8) -> Result<Self, ProtoError> {
        match v {
            0 => Ok(Self::Left),
            1 => Ok(Self::Right),
            2 => Ok(Self::Top),
            3 => Ok(Self::Bottom),
            other => Err(ProtoError::InvalidEnumValue("ScreenEdge", other)),
        }
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
        }
    }
}

/// Mouse button identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MouseButton {
    Left = 0,
    Right = 1,
    Middle = 2,
    Back = 3,
    Forward = 4,
}

impl MouseButton {
    pub fn from_u8(v: u8) -> Result<Self, ProtoError> {
        match v {
            0 => Ok(Self::Left),
            1 => Ok(Self::Right),
            2 => Ok(Self::Middle),
            3 => Ok(Self::Back),
            4 => Ok(Self::Forward),
            other => Err(ProtoError::InvalidEnumValue("MouseButton", other)),
        }
    }
}

/// All messages exchanged between an OpenKVM server and client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// Initial handshake exchanging protocol version and host display name.
    Hello {
        version: u16,
        name: String,
    },
    /// High-frequency relative mouse motion (sent over unreliable QUIC datagrams).
    /// Monotonic `seq` lets the receiver drop stale out-of-order datagrams.
    MouseDelta {
        seq: u32,
        dx: i16,
        dy: i16,
    },
    /// Mouse button press or release (sent over reliable stream).
    MouseButton {
        button: MouseButton,
        pressed: bool,
    },
    /// Mouse scroll wheel delta (sent over reliable stream).
    MouseWheel {
        dx: i16,
        dy: i16,
    },
    /// Keyboard event using platform-neutral keycode/scancode (sent over reliable stream).
    KeyEvent {
        code: u32,
        pressed: bool,
    },
    /// Cursor entered or left the client screen along `edge` at normalized position `pos_norm` (0..=65535).
    EdgeSwitch {
        enter: bool,
        edge: ScreenEdge,
        pos_norm: u16,
    },
    /// Releases all held modifier keys on the receiver (prevents stuck Ctrl/Alt/Shift/Meta).
    ReleaseAllModifiers,
    /// UTF-8 clipboard synchronization payload.
    ClipboardText {
        text: String,
    },
    /// Latency measurement ping carrying sender monotonic timestamp (nanoseconds).
    HeartbeatPing {
        seq: u32,
        sent_ns: u64,
    },
    /// Latency measurement echo response.
    HeartbeatPong {
        seq: u32,
        sent_ns: u64,
    },
}
