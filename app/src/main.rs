use std::io;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use crossterm::{
    cursor::SetCursorStyle,
    event::{
        self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
        EnableFocusChange, EnableMouseCapture, Event, MouseButton, MouseEvent, MouseEventKind,
    },
    execute,
    style::Colored,
};
use didakt::terminal_input;
use didakt::{
    arxiv::{CoverageCompletion, CoverageResult},
    discovery::{ArrivalCompletion, Client},
    workspace::Workspace,
};
use ratatui::{Terminal, backend::CrosstermBackend, layout::Rect};
use zeroize::Zeroize;

const EVENT_POLL_INTERVAL: Duration = Duration::from_millis(50);
const GRAPHICS_POLL_INTERVAL: Duration = Duration::from_millis(8);
const ASSISTANT_REPLY_POLL_INTERVAL: Duration = Duration::from_millis(16);
const MAX_TOOLBAR_EVENTS: usize = 16;
const MAX_MOUSE_MOVE_BATCH: usize = 32;
// Resolve the destination of a swipe and any queued reversal together.
const MAX_WHEEL_BATCH: usize = 512;
const WHEEL_BATCH_BUDGET: Duration = Duration::from_millis(4);
const READER_BURST_GAP: Duration = Duration::from_millis(1);
const RAPID_TICK_INTERVAL: Duration = Duration::from_millis(30);
const RAPID_TICKS_PER_EXTRA_STEP: usize = 4;

type AppTerminal = Terminal<CrosstermBackend<FrameWriter<io::Stdout>>>;

// Keep Kitty placeholder rows together until Ratatui flushes the draw.
// Unlike BufWriter, a failed frame must never retry on drop after terminal cleanup.
struct FrameWriter<W> {
    output: W,
    pending: Vec<u8>,
}

impl<W> FrameWriter<W> {
    fn new(output: W) -> Self {
        Self {
            output,
            pending: Vec::new(),
        }
    }
}

impl<W: io::Write> io::Write for FrameWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.pending.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let result = self.output.write_all(&self.pending);
        self.pending.clear();
        result?;
        self.output.flush()
    }
}

fn main() -> io::Result<()> {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--version")) {
        println!("didakt {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let shutdown_requested = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        signal_hook::flag::register(signal, Arc::clone(&shutdown_requested))?;
    }

    let mut workspace = Workspace::local()?;
    // Crossterm's Windows cleanup assumes cooked input. Preserve the caller's exact modes.
    #[cfg(windows)]
    let modes = (
        winapi_util::console::mode(io::stdin())?,
        winapi_util::console::mode(io::stdout())?,
    );

    let session = ratatui::try_init().and_then(|_| {
        let backend = CrosstermBackend::new(FrameWriter::new(io::stdout()));
        let terminal = Terminal::new(backend)?;

        // Preserve the original terminal mode before a graphics probe can time out.
        workspace.detect_pdf_graphics();
        run(terminal, &mut workspace, &shutdown_requested)
    });
    let restored = ratatui::try_restore();

    #[cfg(windows)]
    let restored = restored
        .and(winapi_util::console::set_mode(io::stdin(), modes.0))
        .and(winapi_util::console::set_mode(io::stdout(), modes.1));

    session.and(restored)
}

fn run(
    mut terminal: AppTerminal,
    workspace: &mut Workspace,
    shutdown_requested: &AtomicBool,
) -> io::Result<()> {
    let mut input_mode = InputMode::default();
    let session = execute!(
        terminal.backend_mut(),
        EnableMouseCapture,
        EnableFocusChange
    )
    .and_then(|_| {
        run_events(
            &mut terminal,
            workspace,
            shutdown_requested,
            &mut input_mode,
        )
    });
    let session = session.and_then(|()| workspace.save_session());
    drop(input_mode);
    let cleanup = workspace.stop_pdf_graphics(&mut io::stdout());

    workspace.finish_notes().and(session).and(cleanup)
}

fn run_events(
    terminal: &mut AppTerminal,
    workspace: &mut Workspace,
    shutdown_requested: &AtomicBool,
    input_mode: &mut InputMode,
) -> io::Result<()> {
    let discovery = workspace.discovery_client()?;
    let monochrome = Colored::ansi_color_disabled_memoized();
    let mut redraw = true;
    let mut bracketed_paste = false;
    let mut provider_paste_active = false;
    let mut discard_buffered_paste = false;
    let mut pending_event = None;
    let mut wheel = WheelSpeed::default();

    loop {
        if shutdown_requested.swap(false, Ordering::Relaxed) {
            if workspace.flush_notes_before_quitting() {
                break;
            }

            redraw = true;
        }

        let frame_start = Instant::now();
        let discovery_changed = update_discovery(workspace, &discovery);
        let inbox_changed = update_inbox(workspace, &discovery);
        redraw |= workspace.poll() || discovery_changed || inbox_changed;
        if workspace.quit_confirmed() {
            break;
        }
        let accepts_provider_paste = workspace.accepts_provider_paste();
        let provider_paste_ended = provider_paste_active && !accepts_provider_paste;
        provider_paste_active = accepts_provider_paste;

        if provider_paste_ended || discard_buffered_paste {
            use terminal_input::{discard_pending_paste, poll};

            let queued = pending_event.is_some();
            discard_buffered_paste = poll_buffered_paste(queued, poll, discard_pending_paste)?;
        }

        if !discard_buffered_paste {
            update_bracketed_paste(terminal, workspace.accepts_paste(), &mut bracketed_paste)?;

            if redraw {
                workspace.draw_synchronized(&mut io::stdout(), |workspace, writer| {
                    // Vim navigation also needs Ctrl-i to differ from Tab.
                    let modified_keys =
                        workspace.pdf_selection_active() || workspace.vim_navigation();
                    input_mode.update_selection_keys(writer, modified_keys)?;
                    input_mode.update_cursor(writer, workspace.vim_insert_cursor())?;
                    terminal.draw(|frame| {
                        if monochrome {
                            workspace.draw_monochrome(frame);
                        } else {
                            workspace.draw(frame);
                        }
                    })?;
                    workspace.flush_pdf_graphics(writer)
                })?;
                workspace.record_pdf_presentation();
                redraw = false;
            }

            if workspace.recover_pdf_uploads(&mut io::stdout())? {
                redraw = true;
                continue;
            }

            let poll_interval = if workspace.tmux_scroll_pending() {
                // Placement and redraw time already count toward this wheel frame.
                GRAPHICS_POLL_INTERVAL.saturating_sub(frame_start.elapsed())
            } else if workspace.pdf_graphics_pending() {
                GRAPHICS_POLL_INTERVAL
            } else if workspace.assistant_reply_pending() {
                // Reply deltas arrive independently of terminal input.
                ASSISTANT_REPLY_POLL_INTERVAL
            } else {
                EVENT_POLL_INTERVAL
            };

            // Leave typeahead in the terminal until the save returns to chat or shows an error.
            if workspace.saving_chat_model() {
                std::thread::sleep(poll_interval);
                continue;
            }

            if pending_event.is_none() && !terminal_input::poll(poll_interval)? {
                continue;
            }
        }

        let input = read_input(&mut pending_event, workspace.dragging_pdf_text())?;
        if let Event::Mouse(mouse) = input
            && plain_wheel(mouse)
        {
            let screen = terminal.get_frame().area();
            redraw |= wheel.scroll_batch(workspace, screen, mouse, &mut pending_event)?;
            continue;
        }

        if !matches!(input, Event::Mouse(mouse) if mouse.kind == MouseEventKind::Moved)
            && workspace.finish_reader_scroll_before(&input)
        {
            pending_event = Some(input);
            redraw = true;
            continue;
        }

        wheel = WheelSpeed::default();
        match input {
            Event::Key(key) => {
                if workspace.handle_key(key).is_break() {
                    break;
                }

                redraw = true;
            }
            Event::Mouse(mouse) => {
                let screen = terminal.get_frame().area();
                let repeatable = workspace.repeatable_toolbar_press(mouse, screen);
                redraw |= workspace.handle_mouse(mouse, screen);
                if repeatable {
                    redraw |=
                        drain_toolbar_clicks(mouse, &mut pending_event, ready_event, |next| {
                            workspace.handle_mouse(next, screen)
                        })?;
                }

                if workspace.quit_confirmed() {
                    break;
                }
            }
            Event::FocusGained => workspace.set_terminal_focus(true),
            Event::FocusLost => {
                workspace.set_terminal_focus(false);
                workspace.cancel_pending_input();
                redraw = true;
            }
            Event::Paste(mut text) if discard_buffered_paste => text.zeroize(),
            Event::Paste(text) => redraw |= workspace.handle_paste(text),
            Event::Resize(_, _) => redraw = true,
        }
    }

    Ok(())
}

fn poll_buffered_paste(
    has_pending_event: bool,
    poll: impl FnOnce(Duration) -> io::Result<bool>,
    mut discard_pending_paste: impl FnMut(),
) -> io::Result<bool> {
    // Claim a split Escape before polling for its continuation.
    discard_pending_paste();
    if has_pending_event || poll(EVENT_POLL_INTERVAL)? {
        return Ok(true);
    }

    // An idle poll can still have consumed part of a paste. Let the parser
    // discard its remaining bytes so we can redraw the new focus now.
    discard_pending_paste();
    Ok(false)
}

fn read_input(pending: &mut Option<Event>, dragging_pdf_text: bool) -> io::Result<Event> {
    let input = match pending.take() {
        Some(input) => input,
        None => terminal_input::read()?,
    };
    let Event::Mouse(mouse) = input else {
        return Ok(input);
    };

    latest_motion(mouse, dragging_pdf_text, pending, ready_event).map(Event::Mouse)
}

fn latest_motion(
    mut mouse: MouseEvent,
    dragging_pdf_text: bool,
    pending: &mut Option<Event>,
    mut read_ready: impl FnMut() -> io::Result<Option<Event>>,
) -> io::Result<MouseEvent> {
    let selecting = dragging_pdf_text && mouse.kind == MouseEventKind::Drag(MouseButton::Left);
    if mouse.kind != MouseEventKind::Moved && !selecting {
        return Ok(mouse);
    }

    // Only an established text drag is endpoint-based. Preserve its first
    // movement (even if it returns to a link), release, and all other input.
    for _ in 1..MAX_MOUSE_MOVE_BATCH {
        match read_ready()? {
            Some(Event::Mouse(next))
                if next.kind == mouse.kind && (!selecting || next.modifiers == mouse.modifiers) =>
            {
                mouse = next;
            }
            boundary => {
                *pending = boundary;
                break;
            }
        }
    }

    Ok(mouse)
}

fn ready_event() -> io::Result<Option<Event>> {
    if terminal_input::poll(Duration::ZERO)? {
        return terminal_input::read().map(Some);
    }

    Ok(None)
}

fn drain_toolbar_clicks(
    mouse: MouseEvent,
    pending: &mut Option<Event>,
    mut read_ready: impl FnMut() -> io::Result<Option<Event>>,
    mut handle: impl FnMut(MouseEvent) -> bool,
) -> io::Result<bool> {
    let mut redraw = false;

    // Apply queued clicks before asking the renderer for another page or scale.
    // Never wait for a second click or read past a drag, key or different target.
    let release = MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        ..mouse
    };

    for _ in 1..MAX_TOOLBAR_EVENTS {
        let Some(event) = read_ready()? else {
            break;
        };

        match event {
            Event::Mouse(next) if next == mouse || next == release => {
                redraw |= handle(next);
            }
            other => {
                *pending = Some(other);
                break;
            }
        }
    }

    Ok(redraw)
}

fn plain_wheel(mouse: MouseEvent) -> bool {
    mouse.modifiers.is_empty()
        && matches!(
            mouse.kind,
            MouseEventKind::ScrollUp
                | MouseEventKind::ScrollDown
                | MouseEventKind::ScrollLeft
                | MouseEventKind::ScrollRight
        )
}

fn shares_wheel_frame(mouse: MouseEvent) -> bool {
    // Keep hover current while the pointer drifts during a swipe. A click or
    // drag needs the refreshed hit areas, so it must start a new frame.
    plain_wheel(mouse) || (mouse.kind == MouseEventKind::Moved && mouse.modifiers.is_empty())
}

#[derive(Default)]
struct WheelSpeed {
    previous: Option<(MouseEvent, Instant)>,
    rapid_ticks: usize,
}

impl WheelSpeed {
    fn extra_step(&mut self, mouse: MouseEvent, now: Instant) -> bool {
        // A matching cell and direction keep speed from carrying across panes or reversals.
        let sustained = self.previous.is_some_and(|(previous, time)| {
            previous == mouse && now.duration_since(time) <= RAPID_TICK_INTERVAL
        });
        self.previous = Some((mouse, now));

        if !sustained {
            self.rapid_ticks = 0;
            return false;
        }

        self.rapid_ticks += 1;
        if self.rapid_ticks == RAPID_TICKS_PER_EXTRA_STEP {
            self.rapid_ticks = 0;
            return true;
        }

        false
    }

    fn scroll_batch(
        &mut self,
        workspace: &mut Workspace,
        screen: Rect,
        mouse: MouseEvent,
        pending: &mut Option<Event>,
    ) -> io::Result<bool> {
        let start = Instant::now();
        let mut reader_burst = workspace.over_reader(mouse, screen);
        let mut redraw = workspace.handle_mouse(mouse, screen);

        // Crossterm has no arrival timestamps. Draining queued reports quickly says
        // nothing about swipe speed, so only time individually delivered ticks.
        if !terminal_input::poll(Duration::ZERO)? {
            // Each reader report moves one step, whether delivered alone or in a burst.
            if reader_burst {
                *self = Self::default();
            } else if self.extra_step(mouse, start) {
                redraw |= workspace.handle_mouse(mouse, screen);
            }

            return Ok(redraw);
        }

        *self = Self::default();
        for _ in 1..MAX_WHEEL_BATCH {
            // Reader ticks use the drawn pane and can drain the bounded queue
            // even if this thread was briefly descheduled. Other routes rebuild layout.
            if !reader_burst && start.elapsed() >= WHEEL_BATCH_BUDGET {
                break;
            }

            let next = match terminal_input::read()? {
                Event::Mouse(next) if shares_wheel_frame(next) => next,
                next => {
                    // Refresh hit targets before processing a click, drag or other input.
                    redraw |= workspace.finish_reader_scroll_before(&next);
                    *pending = Some(next);
                    break;
                }
            };
            reader_burst = reader_burst && workspace.over_reader(next, screen);
            redraw |= workspace.handle_mouse(next, screen);

            // A terminal can split a single swipe across writes. Only bridge short
            // gaps once a burst is underway, within the existing frame budget.
            let wait = if reader_burst {
                READER_BURST_GAP.min(WHEEL_BATCH_BUDGET.saturating_sub(start.elapsed()))
            } else {
                Duration::ZERO
            };

            if !terminal_input::poll(wait)? {
                break;
            }
        }

        Ok(redraw)
    }
}

fn update_bracketed_paste(
    terminal: &mut AppTerminal,
    enable: bool,
    enabled: &mut bool,
) -> io::Result<()> {
    if enable == *enabled {
        return Ok(());
    }

    if enable {
        execute!(terminal.backend_mut(), EnableBracketedPaste)?;
    } else {
        execute!(terminal.backend_mut(), DisableBracketedPaste)?;
    }
    *enabled = enable;

    Ok(())
}

fn update_discovery(workspace: &mut Workspace, client: &Client) -> bool {
    // Filling a newly exposed tail can start between frames without user input.
    let request = workspace.take_discovery_update();
    let mut changed = request.is_some();
    if let Some(request) = request
        && let Err(completion) = client.submit(request)
    {
        workspace.finish_discovery(completion);
    }

    while let Some(completion) = client.try_completion() {
        changed |= workspace.finish_discovery(completion);
    }

    changed
}

fn update_inbox(workspace: &mut Workspace, client: &Client) -> bool {
    let arrivals = update_arrivals(workspace, client);
    update_coverage(workspace, client.arxiv()) || arrivals
}

fn update_arrivals(workspace: &mut Workspace, client: &Client) -> bool {
    if workspace.take_arrival_cancellation() {
        client.cancel_arrivals();
    }

    let mut changed = workspace.update_inbox_quota(client.openalex_quota());
    while let Some(completion) = client.try_arrivals() {
        changed |= workspace.finish_arrivals(completion);
    }

    if let Some(request) = workspace.take_arrival_request() {
        let generation = request.generation;
        if let Err(error) = client.submit_arrivals(request) {
            changed |= workspace.finish_arrivals(ArrivalCompletion {
                generation,
                result: Err(error),
            });
        }
    }

    changed
}

fn update_coverage(workspace: &mut Workspace, arxiv: &didakt::arxiv::Client) -> bool {
    let mut changed = false;
    while let Some(request) = workspace.take_inbox_cancellation() {
        let _ = arxiv.cancel_coverage(request);
    }

    while let Some(request) = workspace.take_inbox_request() {
        if let Err(error) = arxiv.submit_coverage(request.clone()) {
            changed |= workspace.finish_inbox_coverage(CoverageCompletion {
                request,
                result: CoverageResult::Failed(error.to_string()),
            });
        }
    }

    while let Some(completion) = arxiv.try_coverage_completion() {
        changed |= workspace.finish_inbox_coverage(completion);
    }

    changed
}

// Match Texo's terminal guard so signal shutdown, errors and unwinding restore input.
#[derive(Default)]
struct InputMode {
    insert_cursor: bool,
    selection_keys: bool,
}

impl InputMode {
    // Legacy terminal input cannot distinguish Command+C from an ordinary key.
    // Ask for modified keys only while the reader can handle a copy shortcut.
    fn update_selection_keys(
        &mut self,
        writer: &mut impl io::Write,
        active: bool,
    ) -> io::Result<()> {
        if active == self.selection_keys {
            return Ok(());
        }

        if active {
            let flags = event::KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES;
            execute!(writer, event::PushKeyboardEnhancementFlags(flags))?;
        } else {
            execute!(writer, event::PopKeyboardEnhancementFlags)?;
        }

        self.selection_keys = active;
        Ok(())
    }

    fn update_cursor(&mut self, writer: &mut impl io::Write, insert: bool) -> io::Result<()> {
        if insert == self.insert_cursor {
            return Ok(());
        }

        let shape = if insert {
            SetCursorStyle::SteadyBar
        } else {
            SetCursorStyle::DefaultUserShape
        };
        execute!(writer, shape)?;
        self.insert_cursor = insert;
        Ok(())
    }
}

impl Drop for InputMode {
    fn drop(&mut self) {
        let mut stdout = io::stdout();
        let _ = self.update_selection_keys(&mut stdout, false);
        let _ = self.update_cursor(&mut stdout, false);
        let _ = disable_workspace_input(&mut stdout);
    }
}

fn disable_workspace_input(writer: &mut impl io::Write) -> io::Result<()> {
    execute!(
        writer,
        DisableMouseCapture,
        DisableFocusChange,
        DisableBracketedPaste,
        crossterm::cursor::Show
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    #[test]
    fn page_rows_reach_stdout_together_at_the_draw_boundary() {
        use std::io::Write;

        let mut frame = FrameWriter::new(Vec::new());
        let row = [b'X'; 150];
        for _ in 0..58 {
            frame.write_all(&row).unwrap();
        }

        assert!(frame.output.is_empty());
        frame.flush().unwrap();
        assert_eq!(frame.output.len(), 58 * row.len());
    }

    #[test]
    fn failed_frame_is_discarded_before_cursor_cleanup() {
        use std::io::Write;

        #[derive(Default)]
        struct FailOnce {
            bytes: Vec<u8>,
            failed: bool,
        }

        impl Write for FailOnce {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if !self.failed && bytes.len() > 1024 {
                    self.failed = true;
                    return Err(io::ErrorKind::WouldBlock.into());
                }

                self.bytes.write(bytes)
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let mut output = FailOnce::default();
        let mut frame = FrameWriter::new(&mut output);
        frame.write_all(&[b'X'; 4096]).unwrap();
        let error = execute!(frame, crossterm::cursor::Hide).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);

        disable_workspace_input(frame.output).unwrap();
        frame.flush().unwrap();
        drop(frame);
        assert!(output.bytes.ends_with(b"\x1b[?25h"));
        assert!(!output.bytes.contains(&b'X'));
    }

    #[test]
    fn buffered_paste_claims_partial_frames_before_polling_and_after_idle() {
        use std::cell::Cell;

        for ready in [true, false] {
            let claims = Cell::new(0);
            let buffered = poll_buffered_paste(
                false,
                |interval| {
                    assert_eq!(claims.get(), 1);
                    assert_eq!(interval, EVENT_POLL_INTERVAL);
                    Ok(ready)
                },
                || claims.set(claims.get() + 1),
            )
            .unwrap();

            assert_eq!(buffered, ready);
            assert_eq!(claims.get(), if ready { 1 } else { 2 });
        }
    }

    #[test]
    fn buffered_paste_drains_queued_input_before_propagating_poll_errors() {
        let mut claims = 0;
        let failed_poll = |_: Duration| Err(io::Error::from(io::ErrorKind::BrokenPipe));

        let buffered = poll_buffered_paste(true, failed_poll, || claims += 1).unwrap();
        assert!(buffered);
        assert_eq!(claims, 1);

        let error = poll_buffered_paste(false, failed_poll, || claims += 1).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(claims, 2);
    }

    #[test]
    fn pending_release_and_escape_are_delivered_once_without_reading_more_input() {
        let release = MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            ..wheel_down()
        };

        for boundary in [
            Event::Mouse(release),
            Event::Key(event::KeyCode::Esc.into()),
        ] {
            let mut pending = Some(boundary.clone());
            assert_eq!(read_input(&mut pending, true).unwrap(), boundary);
            assert!(pending.is_none());
        }
    }

    #[test]
    fn only_established_text_drags_skip_stale_positions_before_release_or_cancel() {
        let drag = MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            ..wheel_down()
        };
        let latest = MouseEvent { column: 2, ..drag };
        let release = MouseEvent {
            column: 5,
            kind: MouseEventKind::Up(MouseButton::Left),
            ..drag
        };

        let mut pending = None;
        let first = latest_motion(drag, false, &mut pending, || panic!("first movement")).unwrap();
        assert_eq!(first, drag);

        for boundary in [
            Event::Mouse(release),
            Event::Key(event::KeyCode::Esc.into()),
            Event::Resize(60, 20),
            Event::Mouse(MouseEvent {
                modifiers: KeyModifiers::SHIFT,
                ..drag
            }),
        ] {
            let mut queued =
                [Event::Mouse(latest), boundary.clone(), Event::Mouse(drag)].into_iter();
            let motion = latest_motion(drag, true, &mut pending, || Ok(queued.next())).unwrap();

            assert_eq!(motion, latest);
            assert_eq!(pending.take(), Some(boundary));
            assert_eq!(queued.next(), Some(Event::Mouse(drag)));
        }
    }

    fn wheel_down() -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 20,
            row: 8,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn repeated_toolbar_clicks_leave_the_next_input_in_order() {
        let press = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 20,
            row: 3,
            modifiers: KeyModifiers::NONE,
        };
        let release = MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            ..press
        };
        let drag = MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            ..press
        };
        let other_target = MouseEvent {
            column: press.column + 1,
            ..press
        };
        let minus = Event::Key(event::KeyCode::Char('-').into());

        for boundary in [minus, Event::Mouse(drag), Event::Mouse(other_target)] {
            let mut queued = [
                Event::Mouse(release),
                Event::Mouse(press),
                Event::Mouse(release),
                boundary.clone(),
                Event::Mouse(other_target),
            ]
            .into_iter();
            let mut pending = None;
            let mut handled = Vec::new();

            let redraw = drain_toolbar_clicks(
                press,
                &mut pending,
                || Ok(queued.next()),
                |mouse| {
                    handled.push(mouse);
                    mouse == press
                },
            )
            .unwrap();

            assert!(redraw);
            assert_eq!(handled, [release, press, release]);
            assert_eq!(pending, Some(boundary));
            assert_eq!(queued.next(), Some(Event::Mouse(other_target)));
        }
    }

    #[test]
    fn rapid_wheel_adds_one_step_per_four_intervals_without_ramping_further() {
        let mut speed = WheelSpeed::default();
        let mut now = Instant::now();
        let mouse = wheel_down();

        assert!(!speed.extra_step(mouse, now));
        for tick in 1..=40 {
            now += Duration::from_millis(10);
            assert_eq!(speed.extra_step(mouse, now), tick % 4 == 0);
        }
    }

    #[test]
    fn a_pause_reversal_or_new_cell_starts_at_normal_speed() {
        let mouse = wheel_down();
        let reverse = MouseEvent {
            kind: MouseEventKind::ScrollUp,
            ..mouse
        };
        let other_pane = MouseEvent {
            column: 80,
            ..mouse
        };

        for next in [mouse, reverse, other_pane] {
            let mut speed = WheelSpeed::default();
            let now = Instant::now();
            for _ in 0..RAPID_TICKS_PER_EXTRA_STEP {
                assert!(!speed.extra_step(mouse, now));
            }

            let pause = if next == mouse {
                Duration::from_millis(100)
            } else {
                Duration::ZERO
            };
            assert!(!speed.extra_step(next, now + pause));
        }
    }

    #[test]
    fn pointer_drift_can_share_a_wheel_frame_but_button_events_cannot() {
        let mut mouse = wheel_down();
        mouse.kind = MouseEventKind::Moved;
        assert!(shares_wheel_frame(mouse));

        let button = MouseButton::Left;
        for kind in [
            MouseEventKind::Down(button),
            MouseEventKind::Drag(button),
            MouseEventKind::Up(button),
        ] {
            mouse.kind = kind;
            assert!(!shares_wheel_frame(mouse));
        }
    }

    #[test]
    fn both_pan_directions_share_a_frame_with_vertical_scroll() {
        for kind in [MouseEventKind::ScrollLeft, MouseEventKind::ScrollRight] {
            let pan = MouseEvent {
                kind,
                ..wheel_down()
            };

            assert!(plain_wheel(pan));
            assert!(shares_wheel_frame(pan));
        }
    }

    #[test]
    fn control_wheel_zoom_is_never_batched() {
        let zoom = MouseEvent {
            modifiers: KeyModifiers::CONTROL,
            ..wheel_down()
        };

        assert!(!plain_wheel(zoom));
        assert!(!shares_wheel_frame(zoom));
    }
}
