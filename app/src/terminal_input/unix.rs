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
    tty_ready: bool,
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

        Self::from_tty(tty)
    }

    fn from_tty(tty: File) -> io::Result<Self> {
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
            tty_ready: false,
            parser: Parser::default(),
            events: VecDeque::new(),
        })
    }

    fn wait(&mut self, timeout: Option<Duration>) -> io::Result<bool> {
        let start = Instant::now();
        while self.events.is_empty() {
            if !self.tty_ready {
                let remaining = timeout.map(|limit| limit.saturating_sub(start.elapsed()));
                if let Err(error) = self.poll.poll(&mut self.ready, remaining) {
                    if error.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    return Err(error);
                }

                for event in &self.ready {
                    match event.token() {
                        TTY => self.tty_ready = true,
                        RESIZE if self.signals.pending().next().is_some() => {
                            let (width, height) = crossterm::terminal::size()?;
                            self.events.push_back(Event::Resize(width, height));
                        }
                        _ => {}
                    }
                }
            }

            if self.tty_ready {
                self.read_chunk()?;
            }

            if timeout.is_some_and(|limit| start.elapsed() >= limit) {
                break;
            }
        }
        Ok(!self.events.is_empty())
    }

    fn read_chunk(&mut self) -> io::Result<()> {
        let mut bytes = [0; TTY_BUFFER_SIZE];
        let count = match self.tty.read(&mut bytes) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                self.tty_ready = false;
                return Ok(());
            }
            Err(error) => return Err(error),
        };

        let input = &bytes[..count];
        self.parser
            .advance(input, read_continues(&self.tty, input, bytes.len()));
        self.parser
            .paste_guard
            .finish_read(&self.parser.buffer, &self.tty);

        for event in self.parser.internal_events.drain(..) {
            if let InternalEvent::Event(event) = event {
                self.events.push_back(event);
            }
        }

        // Deliver Cancel before parsing another chunk so the old field can claim a split paste.
        // Mio may not send a second readiness notification for bytes already in the terminal.
        self.tty_ready = rustix::io::ioctl_fionread(&self.tty)? > 0;
        Ok(())
    }
}

#[derive(Default)]
struct Parser {
    paste_guard: PasteGuard,
    buffer: Vec<u8>,
    internal_events: VecDeque<InternalEvent>,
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
    fn a_false_paste_prefix_after_cancel_replays_literal_keys_and_unicode() {
        let mut parser = Parser::default();
        parser.advance(b"\x1b", false);
        parser.paste_guard.discard_pending(&parser.buffer);
        parser.advance(b"[20", false);
        parser.advance("é".as_bytes(), false);

        let expected = [
            KeyCode::Esc,
            KeyCode::Char('['),
            KeyCode::Char('2'),
            KeyCode::Char('0'),
            KeyCode::Char('é'),
        ]
        .map(|code| InternalEvent::Event(Event::Key(code.into())));
        assert_eq!(parser.internal_events, expected);
    }

    #[test]
    fn a_temporary_gap_in_input_is_not_a_disconnect() {
        use std::os::fd::OwnedFd;
        use std::os::unix::net::UnixStream;

        let (writer, reader) = UnixStream::pair().unwrap();
        reader.set_nonblocking(true).unwrap();
        let mut input = Input::from_tty(File::from(OwnedFd::from(reader))).unwrap();

        input.tty_ready = true;
        assert!(!input.wait(Some(Duration::ZERO)).unwrap());
        assert!(!input.tty_ready);

        drop(writer);
        let error = input.wait(Some(Duration::from_secs(1))).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn cancel_reaches_the_application_before_the_next_buffered_paste_fragment() {
        use std::io::Write;
        use std::os::fd::OwnedFd;
        use std::os::unix::net::UnixStream;

        let (mut writer, reader) = UnixStream::pair().unwrap();
        reader.set_nonblocking(true).unwrap();
        let mut input = Input::from_tty(File::from(OwnedFd::from(reader))).unwrap();

        // End the first read with Cancel and the Escape byte of a paste opener.
        let mut packet = vec![b'a'; TTY_BUFFER_SIZE - 2];
        packet.extend_from_slice(b"\x1b\x1b[200~example\x1b[201~typed");
        writer.write_all(&packet).unwrap();

        assert!(input.wait(Some(Duration::from_secs(1))).unwrap());
        for _ in 0..TTY_BUFFER_SIZE - 2 {
            assert_eq!(
                input.events.pop_front(),
                Some(Event::Key(KeyCode::Char('a').into()))
            );
        }
        assert_eq!(
            input.events.pop_front(),
            Some(Event::Key(KeyCode::Esc.into()))
        );
        assert!(input.events.is_empty());

        let parser = &mut input.parser;
        parser.paste_guard.discard_pending(&parser.buffer);
        assert!(input.wait(Some(Duration::ZERO)).unwrap());
        let expected: Vec<_> = "typed"
            .chars()
            .map(|ch| Event::Key(KeyCode::Char(ch).into()))
            .collect();
        assert_eq!(input.events, expected);
    }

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
