"""Verify multiline chat paste against a mock App Server in detached tmux."""

import argparse
import json
import os
from pathlib import Path
import secrets
import shlex
import signal
import subprocess
import tempfile
import time

from assistant_stream_terminal import CITATION, SCREEN_POLL_SECONDS, codex_fixture
from pdf_terminal import PAPER_ID, TIMEOUT, build_fixture_runner, create_profile, terminal_environment


# Keep the full draft on one line so paste assertions can distinguish it from a wrapped prefix.
WIDTH = 180
HEIGHT = 24
DRAFT_PREFIX = "Compare café: "
DRAFT_SUFFIX = " in the study."
CARET_CHARACTER = "ø"
PASTED_TEXT = "α peaks\nβ fades"
CARET_EDIT = " slowly"
EXIT_MARKER = "Fixture app exited"
BUFFERED_KEY = "buffered-fixture-key"
SHORT_PAUSE_SECONDS = 0.18
LONG_PAUSE_SECONDS = 0.65
ESCAPE_AND_OPENER = b"\x1b\x1b[200~"
FOCUS_GAINED = b"\x1b[I"
PARTIAL_OPENER = b"\x1b\x1b[2"
PASTE_END = b"\x1b[201~"


def exercise(binary, directory, capture_directory):
    profile = directory / "profile"
    create_profile(profile)
    codex_fixture(directory)
    socket = directory / "terminal.sock"
    app_pid = directory / "didakt.pid"
    prompt = directory / "prompt"
    transcript = profile / "library" / "conversations" / f"{PAPER_ID}.json"

    environment = terminal_environment("xterm-256color")
    for name in ("OPENAI_API_KEY", "ANTHROPIC_API_KEY", "CODEX_API_KEY"):
        environment.pop(name, None)
    for name in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"):
        environment[name] = "http://127.0.0.1:9"
    environment.pop("NO_PROXY", None)
    environment.pop("no_proxy", None)
    environment["HOME"] = str(directory)
    environment["CODEX_HOME"] = str(directory / "codex-home")
    environment["PATH"] = os.pathsep.join([str(directory), environment["PATH"]])

    def tmux(*arguments, check=True, stdin=None):
        return subprocess.run(
            ["tmux", "-S", socket, "-f", "/dev/null", *arguments],
            env=environment,
            input=stdin,
            text=True,
            capture_output=True,
            check=check,
        ).stdout

    def press(*keys):
        tmux("send-keys", "-t", "paste", *keys)

    def type_text(text):
        tmux("send-keys", "-t", "paste", "-l", text)

    def send_input_bytes(data):
        # Keep synthetic credentials out of command arguments.
        tmux("source-file", "-", stdin=f"send-keys -Ht paste {data.hex(' ')}\n")

    def open_key_field():
        type_text("/login")
        press("Enter", "Enter", "Down", "Enter")
        expect("Enter an API key")
        assert bracketed_paste_enabled()

    def check_escape_before_paste(
        *,
        first_fragment=None,
        delay_seconds=0,
        queued_text="",
        extra_paste=False,
        between_pastes=b"",
    ):
        open_key_field()
        marker = secrets.token_hex(8)
        packet = ESCAPE_AND_OPENER + marker.encode("ascii") + PASTE_END + queued_text.encode("ascii")

        if extra_paste:
            # The first paste can finish while the next opener is still buffered.
            packet = ESCAPE_AND_OPENER + PASTE_END + between_pastes + packet[1:]

        # A pause inside the opener or before the payload must not end the paste.
        if first_fragment is not None:
            assert packet.startswith(first_fragment)
            send_input_bytes(first_fragment)
            time.sleep(delay_seconds)
            packet = packet.removeprefix(first_fragment)

        send_input_bytes(packet)

        expect(
            f"› {queued_text}" if queued_text else "Type a question",
            absent=("Enter an API key", marker, "[200~"),
            before_enter=True,
            sensitive=True,
        )

        fresh_paste = "fresh draft"
        tmux("set-buffer", fresh_paste)
        tmux("paste-buffer", "-dpt", "paste")
        draft = queued_text + fresh_paste
        expect(f"› {draft}", before_enter=True, sensitive=True)
        press(*["BSpace"] * len(draft))
        expect("Type a question", before_enter=True, sensitive=True)

    def expect(*visible, absent=(), before_enter=False, sensitive=False):
        deadline = time.monotonic() + TIMEOUT
        while time.monotonic() < deadline:
            screen = tmux("capture-pane", "-pt", "paste")
            if before_enter:
                assert not prompt.exists(), "Clipboard paste submitted before explicit Enter"
            if all(text in screen for text in visible) and all(text not in screen for text in absent):
                return

            time.sleep(SCREEN_POLL_SECONDS)

        if sensitive:
            raise AssertionError("Escape with queued paste did not preserve the expected chat draft")

        raise AssertionError(f"Expected {visible!r}. Screen:\n{screen}")

    def bracketed_paste_enabled():
        return tmux("display-message", "-pt", "paste", "#{bracket_paste_flag}").strip() == "1"

    def capture(name):
        if capture_directory is not None:
            frame = tmux("capture-pane", "-eNpt", "paste")
            (capture_directory / f"{name}.ansi").write_text(frame)

    try:
        app = shlex.join([str(binary), str(profile)])
        record_pid = f'echo "$$" > {shlex.quote(str(app_pid))}'
        runner = shlex.join(["sh", "-c", f"{record_pid} && exec {app}"])
        launch = f"{runner} && printf '%s\\n' {shlex.quote(EXIT_MARKER)} && exec cat"
        tmux("new-session", "-d", "-s", "paste", "-x", str(WIDTH), "-y", str(HEIGHT), launch)
        expect("PDF terminal fixture")
        assert not bracketed_paste_enabled()
        press("C-x", "p", "Enter")
        expect("1 / 2")
        press("C-j")
        press("Left")
        expect("Novice")

        # Dismissing Help must not make a literal bracket wait for another key.
        press("C-x", "?")
        expect("Keybindings", "Ctrl+x H/J/K/L", before_enter=True)
        press("Escape")
        expect("Type a question", absent=("Ctrl+x H/J/K/L",), before_enter=True)
        type_text("[")
        expect("› [", before_enter=True)
        press("BSpace")
        expect("Type a question", before_enter=True)

        check_escape_before_paste()
        check_escape_before_paste(first_fragment=ESCAPE_AND_OPENER, delay_seconds=SHORT_PAUSE_SECONDS)
        check_escape_before_paste(first_fragment=PARTIAL_OPENER, delay_seconds=SHORT_PAUSE_SECONDS)
        check_escape_before_paste(
            first_fragment=ESCAPE_AND_OPENER,
            delay_seconds=LONG_PAUSE_SECONDS,
            queued_text="typed",
        )
        check_escape_before_paste(
            first_fragment=ESCAPE_AND_OPENER + PASTE_END + b"\x1b[2",
            delay_seconds=LONG_PAUSE_SECONDS,
            extra_paste=True,
        )

        # A focus report between queued frames must not release the second paste.
        for between_pastes in (b"", FOCUS_GAINED):
            check_escape_before_paste(
                first_fragment=ESCAPE_AND_OPENER,
                delay_seconds=LONG_PAUSE_SECONDS,
                queued_text="typed",
                extra_paste=True,
                between_pastes=between_pastes,
            )

        for cancel in (b"\x1b", b"\x1b\x1b"):
            open_key_field()
            send_input_bytes(cancel)
            expect("Type a question", absent=("Enter an API key",), before_enter=True, sensitive=True)

            # A lone Escape could have been the first byte of the opener.
            time.sleep(LONG_PAUSE_SECONDS)
            marker = secrets.token_hex(8)
            send_input_bytes(b"[200~" + marker.encode("ascii") + PASTE_END + b"typed")
            expect("› typed", absent=(marker, "[200~"), before_enter=True, sensitive=True)
            press(*["BSpace"] * len("typed"))

        open_key_field()

        # Queue Ctrl+C and split the old field's paste over two writes before typing the draft.
        queued_draft = "Compare "
        key_prefix, key_suffix = BUFFERED_KEY.split("-", maxsplit=1)
        send_input_bytes(f"\x03\x1b[200~{key_prefix}".encode("ascii"))
        time.sleep(LONG_PAUSE_SECONDS)
        send_input_bytes(f"-{key_suffix}\x1b[201~{queued_draft}".encode("ascii"))
        type_text(DRAFT_PREFIX.removeprefix(queued_draft) + DRAFT_SUFFIX)
        expect(f"› {DRAFT_PREFIX}{DRAFT_SUFFIX}", absent=(BUFFERED_KEY,), before_enter=True)
        press(*["Left"] * len(DRAFT_SUFFIX))
        capture("before-level-change")

        press("C-x", "i")
        expect("Intermediate", DRAFT_PREFIX + DRAFT_SUFFIX, before_enter=True)
        capture("after-level-change")
        type_text(CARET_CHARACTER)
        edited_prefix = DRAFT_PREFIX + CARET_CHARACTER
        expect("Intermediate", edited_prefix + DRAFT_SUFFIX, before_enter=True)
        capture("after-unicode-input")

        tmux("set-buffer", PASTED_TEXT)
        tmux("paste-buffer", "-pt", "paste")
        first_line, last_line = PASTED_TEXT.splitlines()
        expect(edited_prefix + first_line, last_line + DRAFT_SUFFIX, before_enter=True)
        assert bracketed_paste_enabled()

        type_text(CARET_EDIT)
        last_line += CARET_EDIT + DRAFT_SUFFIX
        expect(edited_prefix + first_line, last_line, before_enter=True)
        capture("before-enter")

        press("C-x", "?")
        expect("Keybindings", "Ctrl+x H/J/K/L", before_enter=True)

        # Help brackets clipboard input so pasted keys cannot trigger shortcuts.
        assert bracketed_paste_enabled()
        tmux("set-buffer", "ignored clipboard")
        tmux("paste-buffer", "-pt", "paste")
        press("Escape")
        expect(
            edited_prefix + first_line,
            last_line,
            absent=("Ctrl+x H/J/K/L", "ignored clipboard"),
            before_enter=True,
        )
        assert bracketed_paste_enabled()

        assert not (directory / "thread").exists()
        press("Enter")
        expect(CITATION)
        question = json.loads(prompt.read_text())["question"]
        assert question == edited_prefix + first_line + "\n" + last_line, repr(question)
        capture("after-enter")

        deadline = time.monotonic() + TIMEOUT
        while not transcript.exists() and time.monotonic() < deadline:
            time.sleep(SCREEN_POLL_SECONDS)

        assert transcript.exists(), "The saved paper did not checkpoint its multiline question"
        saved_turn, = json.loads(transcript.read_text())["turns"]
        assert saved_turn["question"] == question

        assert bracketed_paste_enabled()
        os.kill(int(app_pid.read_text()), signal.SIGTERM)
        expect(EXIT_MARKER)
        assert not bracketed_paste_enabled()
    finally:
        tmux("kill-server", check=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture-dir", type=Path)
    args = parser.parse_args()
    if args.capture_dir is not None:
        args.capture_dir.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix="didakt-paste-", dir="/tmp") as temporary:
        directory = Path(temporary)
        exercise(build_fixture_runner(directory), directory, args.capture_dir)

    print("Detached PTY verified Ctrl+x i changed the level and preserved the Unicode draft and caret.")
    print("Both pasted Unicode lines remained editable, with no request before explicit Enter.")
    print("The mock App Server and saved transcript both contain the exact question.")
    print("A buffered fixture key was discarded when its masked dialog closed.")
    print("Help ignored pasted keys and bracketed paste cleared on exit.")
