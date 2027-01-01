"""Install through Homebrew using a fresh public tap on a disposable runner."""

import os
from pathlib import Path
import shutil
import subprocess
import sys

from smoke import smoke
from tap import FORMULA, VERSION, check, git, number

FORMULA_NAME = "hexaquarks/tap/didakt"


def previous_formula(tap, version):
    # Overlapping GitHub releases may never have been available through Homebrew.
    history = git("-C", tap, "log", "--first-parent", "--format=%H", "--", FORMULA)
    for commit in history.splitlines():
        source = git("-C", tap, "show", f"{commit}:{FORMULA}")
        previous, = VERSION.findall(source)
        if number(previous) > number(version):
            raise ValueError(f"Unexpected newer formula {previous} in tap history")
        if previous != version:
            return commit, previous

    raise ValueError("The tap has no earlier Didakt formula to upgrade")


def upgrade(tap, version):
    commit, previous = previous_formula(tap, version)
    checkout = ["git", "-C", tap, "checkout"]
    subprocess.run([*checkout, "--detach", commit], check=True)
    subprocess.run(["brew", "install", FORMULA_NAME], check=True)
    binary = linked_binary(FORMULA_NAME, "didakt")
    if subprocess.check_output([binary, "--version"], text=True).strip() != f"didakt {previous}":
        raise ValueError(f"Expected to upgrade from {previous}")

    subprocess.run([*checkout, "main"], check=True)
    subprocess.run(["brew", "upgrade", FORMULA_NAME], check=True)


def linked_binary(formula, name):
    prefix = subprocess.check_output(["brew", "--prefix", formula], text=True).strip()
    selected = shutil.which(name)
    if not selected or not (Path(prefix) / "bin" / name).samefile(selected):
        raise RuntimeError(f"Expected {name} from the active {formula} keg")
    return Path(selected)


def install(version, method):
    if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted" or shutil.which("didakt"):
        raise RuntimeError("Homebrew checks require a fresh hosted runner")

    if shutil.which("mutool"):
        raise RuntimeError("Start without MuPDF to verify Homebrew dependency installation")

    os.environ["HOMEBREW_NO_AUTO_UPDATE"] = "1"
    subprocess.run(["brew", "tap", "hexaquarks/tap"], check=True)
    tap = Path(subprocess.check_output(["brew", "--repo", "hexaquarks/tap"], text=True).strip())
    check(tap, version, publish=False)

    if method == "upgrade":
        upgrade(tap, version)
    else:
        subprocess.run(["brew", "install", FORMULA_NAME], check=True)

    subprocess.run(["brew", "missing", FORMULA_NAME], check=True)
    renderer = linked_binary("mupdf-tools", "mutool")
    subprocess.run([renderer, "-v"], check=True)
    if sys.platform == "linux":
        subprocess.run(["brew", "list", "--versions", "dbus"], check=True)
    smoke(linked_binary(FORMULA_NAME, "didakt"), version)


if __name__ == "__main__":
    install(os.environ["VERSION"], sys.argv[1])
