"""Install through Homebrew using a fresh public tap on a disposable runner."""

import json
import os
from pathlib import Path
import re
import subprocess
import sys

from public import RELEASES, fetch
from smoke import smoke
from tap import FORMULA, VERSION, check, number

FORMULA_NAME = "hexaquarks/tap/didakt"


def previous_version(version):
    releases = json.loads(fetch(f"{RELEASES}?per_page=100"))
    versions = [
        item["tag_name"][1:] for item in releases
        if not item["draft"] and not item["prerelease"]
        and re.fullmatch(r"v\d+\.\d+\.\d+", item["tag_name"])
    ]
    return max((v for v in versions if number(v) < number(version)), key=number)


def upgrade(tap, version):
    previous = previous_version(version)
    git = ["git", "-C", tap]
    history = subprocess.check_output(
        [*git, "log", "--format=%H", "-S", f'version "{previous}"', "--", FORMULA],
        text=True,
    )
    for commit in history.splitlines():
        source = subprocess.check_output([*git, "show", f"{commit}:{FORMULA}"], text=True)
        if VERSION.findall(source) == [previous]:
            break
    else:
        raise ValueError(f"Previous release {previous} missing from public tap history")

    subprocess.run([*git, "checkout", "--detach", commit], check=True)
    subprocess.run(["brew", "install", FORMULA_NAME], check=True)
    binary = installed_binary()
    if subprocess.check_output([binary, "--version"], text=True).strip() != f"didakt {previous}":
        raise ValueError(f"Expected to upgrade from {previous}")

    subprocess.run([*git, "checkout", "main"], check=True)
    subprocess.run(["brew", "upgrade", FORMULA_NAME], check=True)


def installed_binary():
    prefix = subprocess.check_output(["brew", "--prefix"], text=True).strip()
    return Path(prefix) / "bin/didakt"


def install(version, method):
    if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted" or installed_binary().exists():
        raise RuntimeError("Homebrew checks require a fresh hosted runner")

    os.environ["HOMEBREW_NO_AUTO_UPDATE"] = "1"
    subprocess.run(["brew", "tap", "hexaquarks/tap"], check=True)
    tap = Path(subprocess.check_output(["brew", "--repo", "hexaquarks/tap"], text=True).strip())
    check(tap, version, publish=False)

    if method == "upgrade":
        upgrade(tap, version)
    else:
        subprocess.run(["brew", "install", FORMULA_NAME], check=True)

    subprocess.run(["brew", "missing", FORMULA_NAME], check=True)
    smoke(installed_binary(), version)


if __name__ == "__main__":
    install(os.environ["VERSION"], sys.argv[1])
