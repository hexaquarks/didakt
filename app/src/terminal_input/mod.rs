//! Event input shared by the application and the isolated terminal runner.

#[cfg(unix)]
mod parse;
#[cfg(unix)]
mod unix;

#[cfg(unix)]
pub use unix::{discard_pending_paste, poll, read};

#[cfg(windows)]
pub use crossterm::event::{poll, read};

// Windows console input does not buffer Unix bracketed paste sequences.
#[cfg(windows)]
pub fn discard_pending_paste() {}

#[cfg(unix)]
#[derive(Debug, PartialEq, Eq)]
enum InternalEvent {
    Event(crossterm::event::Event),
    CursorPosition(u16, u16),
    KeyboardEnhancementFlags(crossterm::event::KeyboardEnhancementFlags),
    PrimaryDeviceAttributes,
}
