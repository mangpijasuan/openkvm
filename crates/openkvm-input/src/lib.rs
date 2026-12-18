//! Cross-platform input capture, screen-edge state machine, injection, and clipboard sync.

pub mod backend;
pub mod capture;
pub mod clipboard;
#[cfg(feature = "desktop-hooks")]
pub mod desktop;
pub mod edge;
pub mod platform;

pub use backend::{create_injector, InputInjector, MockInjector};
pub use capture::spawn_input_capture;
pub use clipboard::ClipboardSync;
pub use edge::{EdgeStateMachine, FocusTarget, ScreenBounds};
