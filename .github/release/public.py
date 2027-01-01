"""Check public downloads without credentials or build artifacts."""

import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time
from urllib.error import HTTPError, URLError
from urllib.request import urlopen

from smoke import smoke

REPO = "hexaquarks/didakt"
RELEASES = f"https://api.github.com/repos/{REPO}/releases"
DOWNLOAD = f"https://github.com/{REPO}/releases/download"
UNIX = [
    f"didakt-{arch}-{system}.tar.gz"
    for system in ("apple-darwin", "unknown-linux-gnu")
    for arch in ("aarch64", "x86_64")
]
WINDOWS = "didakt-x86_64-pc-windows-msvc.zip"
INSTALLER = "didakt-installer.sh"
BACKOFF_SECONDS = (2, 5, 10, 20)


class Pending(Exception):
    """A public endpoint has not caught up with the release."""


def retry(check):
    for delay in BACKOFF_SECONDS:
        try:
            return check()
        except HTTPError as error:
            if error.code not in (404, 429, 500, 502, 503, 504):
                raise
            print(error)
        except (Pending, URLError, TimeoutError) as error:
            print(error)

        time.sleep(delay)
    return check()


def fetch(url):
    with urlopen(url, timeout=60) as response:
        return response.read()


def latest(version):
    release = json.loads(fetch(f"{RELEASES}/latest"))
    tag = release["tag_name"]
    if release["draft"] or release["prerelease"] or tag != f"v{version}":
        raise Pending(f"Expected public stable v{version}, got {tag}")

    assets = {item["name"]: item["digest"] for item in release["assets"]}
    if not {*UNIX, WINDOWS, INSTALLER}.issubset(assets):
        raise Pending("Missing release assets")
    return assets


def checksum(version, name, assets):
    digest = assets[name]
    if not digest or not re.fullmatch("sha256:[a-f0-9]{64}", digest):
        raise ValueError(f"Missing SHA-256 digest for {name}")

    expected = digest.removeprefix("sha256:")
    if name != INSTALLER:
        sidecar = fetch(f"{DOWNLOAD}/v{version}/{name}.sha256").decode().split()
        if sidecar not in ([expected, name], [expected, "*" + name]):
            raise ValueError(f"Incorrect checksum file for {name}")
    return expected


def download(directory, version, name, assets):
    expected = retry(lambda: checksum(version, name, assets))
    url = f"{DOWNLOAD}/v{version}/{name}"
    if name == INSTALLER:
        url = f"https://github.com/{REPO}/releases/latest/download/{name}"
    data = retry(lambda: fetch(url))
    if hashlib.sha256(data).hexdigest() != expected:
        raise ValueError(f"Corrupt download: {name}")

    path = directory / name
    path.write_bytes(data)
    return path


def archive_name():
    if sys.platform == "win32":
        if platform.machine().lower() != "amd64":
            raise RuntimeError("Expected x64 Windows")
        return WINDOWS

    machine = platform.machine().replace("arm64", "aarch64")
    system = "apple-darwin" if sys.platform == "darwin" else "unknown-linux-gnu"
    return f"didakt-{machine}-{system}.tar.gz"


def archive(directory, version, target):
    name = archive_name()
    if name != target:
        raise RuntimeError(f"Runner supports {name}, expected {target}")

    assets = retry(lambda: latest(version))
    path = download(directory, version, name, assets)
    shutil.unpack_archive(path, directory)
    executable = "didakt.exe" if name == WINDOWS else "didakt"
    binary, = directory.rglob(executable)

    if name == "didakt-aarch64-apple-darwin.tar.gz":
        installer = download(directory, version, INSTALLER, assets)
        home = directory / "shell"
        home.mkdir()
        env = dict(os.environ, HOME=str(home), DIDAKT_NO_MODIFY_PATH="1")
        subprocess.run(["sh", installer], check=True, env=env)
        installed = home / ".local/bin/didakt"
        if installed.read_bytes() != binary.read_bytes():
            raise ValueError("Shell installation differs from verified archive")
        script = Path(__file__).with_name("smoke.py")
        subprocess.run([sys.executable, "-B", script, installed], check=True)

    smoke(binary, version)


def docs(version):
    site = "https://didakt.vercel.app/"
    tag = f"https://github.com/{REPO}/releases/tag/v{version}"
    brew = "brew install hexaquarks/tap/didakt"
    cargo = "cargo install didakt"
    pages = {
        site: [brew, 'href="/docs/#install"'],
        site + "docs/": ['id="install"', brew, cargo, tag],
        f"https://raw.githubusercontent.com/{REPO}/main/README.md": [
            brew, cargo, tag, site + "docs/#install",
        ],
    }
    for url, required in pages.items():
        content = re.sub(r"<!--.*?-->|<wbr\s*/?>", "", fetch(url).decode())
        for value in required:
            if value not in content:
                raise Pending(f"Missing {value} at {url}")
    with urlopen(tag, timeout=30) as response:
        if response.url != tag:
            raise ValueError(f"Wrong release link: {response.url}")


if __name__ == "__main__":
    version = os.environ["VERSION"]
    if sys.argv[1] == "latest":
        retry(lambda: latest(version))
    elif sys.argv[1] == "docs":
        retry(lambda: docs(version))
    else:
        with tempfile.TemporaryDirectory() as directory:
            archive(Path(directory), version, sys.argv[1])
