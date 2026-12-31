// Adapted from Crossterm 0.29.0's Unix event source, MIT. See LICENSE.
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, IsTerminal, Read};
use std::os::fd::{AsFd, AsRawFd};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crossterm::event::Event;
use mio::{Events, Interest, Poll, Token, unix::SourceFd};
use signal_hook_mio::v1_0::Signals;

use super::{InternalEvent, parse::parse_event};

const TTY_BUFFER_SIZE: usize = 1024;
const TTY: Token = Token(0);
const RESIZE: Token = Token(1);
static INPUT: Mutex<Option<Input>> = Mutex::new(None);

pub fn discard_pending_paste() {
    if let Some(input) = INPUT.lock().unwrap().as_mut() {
        let parser = &mut input.parser;
        parser.paste_guard.discard_pending(&parser.buffer);
    }
}

pub fn poll(timeout: Duration) -> io::Result<bool> {
    with_input(|input| input.wait(Some(timeout)))
}

pub fn read() -> io::Result<Event> {
    with_input(|input| {
        input.wait(None)?;
        Ok(input.events.pop_front().expect("wait queued an event"))
    })
}

fn with_input<T>(run: impl FnOnce(&mut Input) -> io::Result<T>) -> io::Result<T> {
    let mut slot = INPUT.lock().unwrap();
    if slot.is_none() {
        *slot = Some(Input::new()?);
    }
    run(slot.as_mut().unwrap())
}

struct Input {
    tty: File,
    signals: Signals,
    poll: Poll,
    ready: Events,
    parser: Parser,
    events: VecDeque<Event>,
}

impl Input {
    fn new() -> io::Result<Self> {
        let tty = if io::stdin().is_terminal() {
            File::from(io::stdin().as_fd().try_clone_to_owned()?)
        } else {
            File::options().read(true).write(true).open("/dev/tty")?
        };

        let poll = Poll::new()?;
        let mut signals = Signals::new([signal_hook::consts::SIGWINCH])?;
        poll.registry()
            .register(&mut signals, RESIZE, Interest::READABLE)?;
        poll.registry()
            .register(&mut SourceFd(&tty.as_raw_fd()), TTY, Interest::READABLE)?;

        Ok(Self {
            tty,
            signals,
            poll,
            ready: Events::with_capacity(2),
            parser: Parser::default(),
            events: VecDeque::new(),
        })
    }

    fn wait(&mut self, timeout: Option<Duration>) -> io::Result<bool> {
        let start = Instant::now();
        while self.events.is_empty() {
            let remaining = timeout.map(|limit| limit.saturating_sub(start.elapsed()));
            if let Err(error) = self.poll.poll(&mut self.ready, remaining) {
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }

            if self.ready.is_empty() && timeout.is_some() {
                return Ok(false);
            }

            for event in &self.ready {
                match event.token() {
                    TTY => self
                        .parser
                        .read_available(&mut self.tty, &mut self.events)?,
                    RESIZE if self.signals.pending().next().is_some() => {
                        let (width, height) = crossterm::terminal::size()?;
                        self.events.push_back(Event::Resize(width, height));
                    }
                    _ => {}
                }
            }

            if timeout.is_some_and(|limit| start.elapsed() >= limit) {
                break;
            }
        }
        Ok(!self.events.is_empty())
    }
}

#[derive(Default)]
struct Parser {
    paste_guard: PasteGuard,
    buffer: Vec<u8>,
    internal_events: VecDeque<InternalEvent>,
}

impl Parser {
    fn read_available(&mut self, tty: &mut File, events: &mut VecDeque<Event>) -> io::Result<()> {
        let mut bytes = [0; TTY_BUFFER_SIZE];
        loop {
            let count = match tty.read(&mut bytes) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => return Err(error),
            };

            let input = &bytes[..count];
            self.advance(input, read_continues(tty, input, bytes.len()));
            self.paste_guard.finish_read(&self.buffer, tty);
            for event in self.internal_events.drain(..) {
                if let InternalEvent::Event(event) = event {
                    events.push_back(event);
                }
            }

            // Mio is edge-triggered. Drain queued bytes without blocking on a partial frame.
            if rustix::io::ioctl_fionread(&*tty)? == 0 {
                break;
            }
        }
        Ok(())
    }
}

// Didakt patch for Crossterm 0.29.0. A macOS raw PTY can fill up two
// bytes before our read buffer. A wheel report split there may leave
// just its Escape prefix, which would otherwise close the reader.
fn read_continues(_tty: &impl std::os::fd::AsFd, input: &[u8], capacity: usize) -> bool {
    if input.len() == capacity {
        return true;
    }

    #[cfg(target_os = "macos")]
    if input.len() == 1_022 && input.ends_with(b"\x1b") {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};

        // Give the blocked writer time to resume. Never defer a genuine
        // Escape indefinitely or add latency to ordinary short reads.
        let mut descriptors = [PollFd::new(_tty, PollFlags::IN)];
        let wait = Timespec {
            tv_sec: 0,
            tv_nsec: 8_000_000,
        };
        return matches!(poll(&mut descriptors, Some(&wait)), Ok(1))
            && descriptors[0].revents().contains(PollFlags::IN);
    }

    false
}

const PASTE_START: &[u8] = b"\x1b[200~";

const PASTE_END: &[u8] = b"\x1b[201~";

// Didakt patch for Crossterm 0.29.0. An isolated Escape can mean cancel
// or the first byte of a paste. Deliver cancel immediately, but recognize
// a continuation even if it arrives after the application changes focus.
#[derive(Debug, Default)]
struct PasteGuard {
    after_escape: bool,
    discard: bool,
}

impl PasteGuard {
    fn begin_read(&mut self, buffer: &[u8]) {
        // Only carry an isolated Escape into the next read when leaving a
        // sensitive field. Otherwise a literal '[' must work immediately.
        if !self.discard && buffer.is_empty() {
            self.after_escape = false;
        }
    }

    fn finish_read(&mut self, buffer: &[u8], tty: &impl std::os::fd::AsFd) {
        if !self.discard || !buffer.is_empty() || self.after_escape {
            return;
        }

        // The terminal can block instead of reporting WouldBlock. Check for
        // queued bytes now, even when the terminator just filled the read.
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
        events: &mut std::collections::VecDeque<InternalEvent>,
        more: bool,
    ) -> bool {
        use crossterm::event::KeyCode;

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

impl Parser {
    fn advance(&mut self, buffer: &[u8], more: bool) {
        self.paste_guard.begin_read(&self.buffer);

        for (idx, byte) in buffer.iter().enumerate() {
            let more = idx + 1 < buffer.len() || more;

            self.buffer.push(*byte);

            if self
                .paste_guard
                .consume(&mut self.buffer, &mut self.internal_events, more)
            {
                continue;
            }

            match parse_event(&self.buffer, more) {
                Ok(Some(ie)) => {
                    self.internal_events.push_back(ie);
                    self.buffer.clear();
                }
                Ok(None) => {
                    // Event can't be parsed, because we don't have enough bytes for
                    // the current sequence. Keep the buffer and process next bytes.
                }
                Err(_) => {
                    // Event can't be parsed (not enough parameters, parameter is not a number, ...).
                    // Clear the buffer and continue with another sequence.
                    self.buffer.clear();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, MouseEventKind};

    #[test]
    fn leaving_a_sensitive_field_discards_every_split_of_a_paste() {
        let paste = b"\x1b[200~example\x1b[201~";
        for split in 1..paste.len() {
            let mut parser = Parser::default();
            parser.advance(&paste[..split], false);
            parser.paste_guard.discard_pending(&parser.buffer);
            parser.advance(&paste[split..], false);
            parser.advance(b"x", false);

            if split == 1 {
                let cancel = InternalEvent::Event(Event::Key(KeyCode::Esc.into()));
                assert_eq!(parser.internal_events.pop_front(), Some(cancel));
            }

            let key = InternalEvent::Event(Event::Key(KeyCode::Char('x').into()));
            assert_eq!(parser.internal_events, [key], "split at byte {split}");
        }
    }

    #[test]
    fn split_wheel_report_and_ordinary_paste_survive() {
        let mut parser = Parser::default();
        parser.advance(b"\x1b", true);
        parser.advance(b"[<64;3;4M\x1b[200~ok\x1b[201~", false);

        let Some(InternalEvent::Event(Event::Mouse(mouse))) = parser.internal_events.pop_front()
        else {
            panic!("expected a wheel report");
        };
        assert_eq!(mouse.kind, MouseEventKind::ScrollUp);
        assert_eq!(
            parser.internal_events,
            [InternalEvent::Event(Event::Paste("ok".into()))]
        );
    }
}
