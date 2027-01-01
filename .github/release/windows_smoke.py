"""Use a private console on the disposable Windows hosted runner."""

import json
import os
from pathlib import Path
import shutil
import subprocess


def seed_reader(profile, pdf):
    # Resume a saved tab so the console check needs no desktop input.
    paper_id = {"arxiv_id": "2501.01234", "version": 1}
    position = {"page": 1, "pdf_scroll_row": 0}
    paper = {
        "id": paper_id,
        "title": "Offline PDF",
        "authors": ["Fixture author"],
        "summary": "Sample",
        "categories": ["astro-ph.GA"],
        "pdf_url": "offline",
        "published_at": [1970, 1, 0, 0, 0, 0, 0, 0, 0],
    }
    saved = {"id": paper_id, "save_id": "00000000-0000-0000-0000-000000000000"}
    tab = {
        "source": {"Saved": saved},
        "position": position,
        "original_page": False,
        "pinned": False,
        "side": "Chat",
        "incoming": False,
        "focus": "Content",
    }
    session = {
        "tabs": [tab],
        "active": paper_id,
        "view": "Saved",
        "focus": "Content",
        "last_work_pane": "Content",
        "tree_visible": False,
    }

    library = profile / "data/library"
    workspace = library / "workspace"
    cache = profile / "cache/pdf"
    workspace.mkdir(parents=True)
    cache.mkdir(parents=True)
    record = {"paper": paper, "position": position}
    (library / "2501.01234v1.json").write_text(json.dumps(record))
    (workspace / "session.json").write_text(json.dumps(session))
    shutil.copyfile(pdf, cache / "2501.01234v1.pdf")


def check_console(binary, pdf):
    if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
        raise RuntimeError("Windows startup needs a clean GitHub-hosted profile")
    profile = Path(os.environ["LOCALAPPDATA"]) / "didakt"
    if profile.exists():
        raise RuntimeError("Expected a fresh Windows profile")

    seed_reader(profile, pdf)
    system = Path(os.environ["SystemRoot"]) / "System32"
    environment = dict(os.environ, PATH=str(system), DIDAKT_EXE=str(binary), TERM_PROGRAM="vscode")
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
