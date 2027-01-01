"""Exercise the installed production executable using an offline paper."""

import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
PDF = ROOT / "app/tests/fixtures/physical-pages.pdf"


def unix_reader(binary, home):
    sys.path.insert(0, str(ROOT / "app/tests"))
    import pdf_terminal as fixture

    os.environ.update(
        HOME=str(home),
        CFFIXED_USER_HOME=str(home),
        XDG_DATA_HOME=str(home / "data"),
        XDG_CACHE_HOME=str(home / "cache"),
        XDG_CONFIG_HOME=str(home / "config"),
    )
    if sys.platform == "darwin":
        data = home / "Library/Application Support/didakt"
        cache = home / "Library/Caches/didakt"
    else:
        data = home / "data/didakt"
        cache = home / "cache/didakt"

    fixture.create_profile(data, source=PDF.name)
    cache.mkdir(parents=True)
    (data / "pdf").rename(cache / "pdf")

    environment = fixture.terminal_environment("xterm-256color")
    environment["TERM_PROGRAM"] = "vscode"
    with fixture.run_in_pty([binary], environment, 24, 110) as (terminal, process):
        terminal.wait(fixture.PROBE)
        terminal.send(b"\x1b[?1;2c\x1b[6;17;8t" + fixture.STATUS_REPLY)
        terminal.wait(b"Saved papers")
        terminal.send(fixture.FOCUS_PDF)
        terminal.wait_frame(lambda frame: b"Open" in frame or b"Resume" in frame)
        terminal.send(b"\r")
        terminal.wait_frame(lambda frame: b"Reading-order" in frame)
        terminal.quit()
        if process.wait(timeout=fixture.TIMEOUT):
            raise RuntimeError("Reader did not exit cleanly")


def smoke(binary, version):
    binary = binary.resolve(strict=True)
    output = subprocess.check_output([binary, "--version"], text=True, timeout=15)
    if output.strip() != f"didakt {version}":
        raise ValueError(f"Unexpected version from {binary}: {output!r}")

    if sys.platform == "win32":
        from windows_smoke import check_console

        check_console(binary, PDF)
    else:
        if not shutil.which("mutool"):
            raise RuntimeError("Install MuPDF tools before checking PDF reading")
        with tempfile.TemporaryDirectory() as home:
            unix_reader(binary, Path(home))

    print(f"Verified startup and PDF reading with {binary} ({version})")


if __name__ == "__main__":
    smoke(Path(sys.argv[1]), os.environ["VERSION"])
