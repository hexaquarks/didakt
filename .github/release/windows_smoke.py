"""Use a private console on the disposable Windows hosted runner."""

import os
from pathlib import Path
import subprocess


def check_console(binary, pdf):
    if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
        raise RuntimeError("Windows startup needs a clean GitHub-hosted profile")
    if (Path(os.environ["LOCALAPPDATA"]) / "didakt").exists():
        raise RuntimeError("Expected a fresh Windows profile")

    system = Path(os.environ["SystemRoot"]) / "System32"
    environment = dict(os.environ, PATH=str(system), DIDAKT_EXE=str(binary))
    renderer = binary.with_name("mutool.exe")
    text = subprocess.check_output(
        [renderer, "draw", "-F", "txt", pdf, "1"], env=environment, timeout=30
    )
    if b"Reading-order" not in text:
        raise RuntimeError("Bundled mutool did not extract the fixture text")

    # The runner redirects standard handles. Give the TUI its own console buffer.
    startup = subprocess.STARTUPINFO()
    startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    startup.wShowWindow = subprocess.SW_HIDE
    subprocess.run(
        [
            system / "WindowsPowerShell/v1.0/powershell.exe",
            "-NoProfile",
            "-File",
            Path(__file__).with_suffix(".ps1"),
        ],
        startupinfo=startup,
        creationflags=subprocess.CREATE_NEW_CONSOLE,
        env=environment,
        check=True,
        timeout=45,
    )
