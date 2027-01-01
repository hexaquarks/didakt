"""Propose a change to the maintained formula without writing to the default branch."""

import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from public import DOWNLOAD, UNIX, Pending, checksum, latest, retry

TAP = "hexaquarks/homebrew-tap"
FORMULA = "Formula/didakt.rb"
VERSION = re.compile(r'^  version "(\d+\.\d+\.\d+)"$', re.M)


def number(version):
    return tuple(map(int, version.split(".")))


def update(source, version, hashes):
    old, = VERSION.findall(source)
    if number(old) > number(version):
        raise ValueError(f"Refusing to downgrade {old} to {version}")

    if '  depends_on "mupdf-tools"' not in source or (
        '  on_linux do\n    depends_on "dbus"' not in source
    ):
        raise ValueError("Expected mupdf-tools and Linux dbus in the tap")

    result = VERSION.sub(f'  version "{version}"', source)
    for name in UNIX:
        url = re.escape(f"{DOWNLOAD}/v{old}/{name}")
        pattern = rf'^      url "{url}"\n      sha256 "[a-f0-9]{{64}}"$'
        replacement = f'      url "{DOWNLOAD}/v{version}/{name}"\n      sha256 "{hashes[name]}"'
        result, count = re.subn(pattern, replacement, result, flags=re.M)
        if count != 1:
            raise ValueError(f"Unexpected tap URL or checksum for {name}")

    if old == version and result != source:
        raise ValueError("Existing formula disagrees with published checksums")
    return result


def git(*args):
    return subprocess.check_output(["git", *args], text=True).strip()


def current_heads(branch):
    refs = git("ls-remote", "origin", "refs/heads/main", f"refs/heads/{branch}")
    heads = {}
    for line in refs.splitlines():
        commit, ref = line.split()
        heads[ref.removeprefix("refs/heads/")] = commit

    if heads["main"] != git("rev-parse", "origin/main"):
        raise ValueError("Tap changed during preparation. Review the current formula.")
    return heads.get(branch)


def propose(version, content):
    branch = f"didakt-v{version}"
    title = f"Update Didakt to {version}"
    remote = f"origin/{branch}"
    endpoint = f"repos/{TAP}/pulls?state=all&head=hexaquarks:{branch}&base=main"
    pulls = json.loads(subprocess.check_output(["gh", "api", endpoint]))

    Path(FORMULA).write_text(content)
    git("add", "--", FORMULA)
    head = current_heads(branch)
    if head:
        tree = git("rev-parse", f"{remote}^{{tree}}")
        if git("rev-parse", remote) != head or tree != git("write-tree"):
            raise ValueError(f"Review conflicting branch {remote} before resuming")

    if pulls:
        pull, = pulls
        if pull["state"] != "open" or pull["head"]["sha"] != head:
            raise ValueError("Review the existing tap PR before resuming")
        print(pull["html_url"])
        return

    if not head:
        git(
            "-c", "user.name=github-actions[bot]",
            "-c", "user.email=41898282+github-actions[bot]@users.noreply.github.com",
            "commit", "-m", title,
        )
        # An empty lease allows only creation, even if another run won the race.
        git(
            "-c", "credential.helper=!gh auth git-credential", "push",
            f"--force-with-lease=refs/heads/{branch}:", "origin", f"HEAD:refs/heads/{branch}",
        )
        head = git("rev-parse", "HEAD")

    if current_heads(branch) != head:
        raise ValueError("The proposed branch changed. Review it before resuming.")
    subprocess.run([
        "gh", "pr", "create", "--repo", TAP, "--base", "main", "--head", branch,
        "--title", title, "--body", f"Homebrew installs Didakt {version} from the verified archives.",
    ], check=True)


def check(directory, version, publish):
    assets = latest(version)
    hashes = {name: checksum(version, name, assets) for name in UNIX}
    source = (directory / FORMULA).read_text()
    expected = update(source, version, hashes)
    if source == expected:
        print(f"Tap already matches {version}")
        return

    if not publish:
        raise Pending(f"Merge the reviewed tap PR for {version} before verification")
    if not os.environ.get("GH_TOKEN"):
        raise RuntimeError("Set HOMEBREW_TAP_TOKEN with tap Contents and Pull requests write access")

    original = Path.cwd()
    try:
        os.chdir(directory)
        propose(version, expected)
    except subprocess.CalledProcessError:
        raise RuntimeError(
            "Check tap Contents and Pull requests write permissions and branch state"
        ) from None
    finally:
        os.chdir(original)


def verify(version):
    with tempfile.TemporaryDirectory() as directory:
        git("clone", "--depth=1", f"https://github.com/{TAP}.git", directory)
        check(Path(directory), version, publish=False)


if __name__ == "__main__":
    version = os.environ["VERSION"]
    if sys.argv[1:] == ["--verify"]:
        retry(lambda: verify(version))
    elif not sys.argv[1:]:
        with tempfile.TemporaryDirectory() as directory:
            git("clone", f"https://github.com/{TAP}.git", directory)
            check(Path(directory), version, publish=True)
    else:
        raise SystemExit("Expected no arguments or --verify")
