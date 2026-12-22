#[cfg(feature = "use-dev-tty")]
pub(crate) mod tty;

#[cfg(not(feature = "use-dev-tty"))]
pub(crate) mod mio;

#[cfg(feature = "use-dev-tty")]
pub(crate) use self::tty::UnixInternalEventSource;

#[cfg(not(feature = "use-dev-tty"))]
pub(crate) use self::mio::UnixInternalEventSource;

#[cfg(feature = "bracketed-paste")]
const PASTE_START: &[u8] = b"\x1b[200~";

#[cfg(feature = "bracketed-paste")]
const PASTE_END: &[u8] = b"\x1b[201~";

// Didakt patch for Crossterm 0.29.0. An isolated Escape can mean cancel
// or the first byte of a paste. Deliver cancel immediately, but recognize
// a continuation even if it arrives after the application changes focus.
#[cfg(feature = "bracketed-paste")]
#[derive(Debug, Default)]
struct PasteGuard {
    after_escape: bool,
    discard: bool,
}

#[cfg(feature = "bracketed-paste")]
impl PasteGuard {
    fn begin_read(&mut self, buffer: &[u8]) {
        // Only carry an isolated Escape into the next read when leaving a
        // sensitive field. Otherwise a literal '[' must work immediately.
        if !self.discard && buffer.is_empty() {
            self.after_escape = false;
        }
    }

    fn finish_read(
        &mut self,
        buffer: &[u8],
        tty: &crate::terminal::sys::file_descriptor::FileDesc<'_>,
    ) {
        if !self.discard || !buffer.is_empty() || self.after_escape {
            return;
        }

        // The terminal can block instead of reporting WouldBlock. Check for
        // queued bytes now, even when the terminator just filled the read.
        #[cfg(feature = "libc")]
        // SAFETY: the terminal source keeps its descriptor open for this call.
        let tty = unsafe { std::os::fd::BorrowedFd::borrow_raw(tty.raw_fd()) };

        if matches!(rustix::io::ioctl_fionread(tty), Ok(0)) {
            self.discard = false;
        }
    }

    fn discard_pending(&mut self, buffer: &[u8]) {
        self.discard = self.after_escape
            || (!buffer.is_empty()
                && (PASTE_START.starts_with(buffer) || buffer.starts_with(PASTE_START)));
    }

    fn consume(
        &mut self,
        buffer: &mut Vec<u8>,
        events: &mut std::collections::VecDeque<crate::event::InternalEvent>,
        more: bool,
    ) -> bool {
        use crate::event::{Event, InternalEvent, KeyCode};

        if self.after_escape {
            let continuation = &PASTE_START[1..];
            if buffer == continuation {
                buffer.insert(0, PASTE_START[0]);
            } else if continuation.starts_with(buffer) {
                return true;
            } else {
                // Replay the literal ASCII prefix. The unmatched byte can
                // start a new paste, a key sequence or a Unicode character.
                for byte in &buffer[..buffer.len() - 1] {
                    let key = KeyCode::Char(char::from(*byte)).into();
                    events.push_back(InternalEvent::Event(Event::Key(key)));
                }
                buffer.drain(..buffer.len() - 1);
                self.discard = false;
            }
            self.after_escape = false;
        }

        // Preserve Crossterm's single cancel event for two adjacent Escapes.
        if buffer == b"\x1b\x1b" || (buffer == b"\x1b" && !more) {
            events.push_back(InternalEvent::Event(Event::Key(KeyCode::Esc.into())));
            buffer.clear();
            self.after_escape = true;
            return true;
        }

        // Focus reports and ordinary keys can occur between queued pastes.
        // Parse those events normally without releasing the next frame.
        if !self.discard || !buffer.starts_with(PASTE_START) {
            return false;
        }

        if buffer.ends_with(PASTE_END) {
            // Keep discarding adjacent frames until the terminal is drained.
            buffer.fill(0);
            buffer.clear();
        }
        true
    }
}
