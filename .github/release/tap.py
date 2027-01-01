"""Propose a change to the maintained formula without writing to the default branch."""

import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from urllib.error import HTTPError

from public import DOWNLOAD, RELEASES, REPO, UNIX, Pending, checksum, fetch, latest, retry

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


def require_merge(directory):
    commit = git("-C", directory, "log", "--first-parent", "-1", "--format=%H", "--", FORMULA)
    pulls = json.loads(fetch(f"https://api.github.com/repos/{TAP}/commits/{commit}/pulls"))
    for pull in pulls:
        if (
            pull["merged_at"]
            and pull["base"]["ref"] == "main"
            and pull["base"]["repo"]["full_name"] == TAP
            and pull["merge_commit_sha"] == commit
        ):
            print(f"Verified merged tap change {pull['html_url']}")
            return

    raise Pending("No merged tap PR for the current formula commit")


def require_approvals():
    # GitHub may create an unprotected environment when a name is first used.
    for name in ("release-publication", "homebrew-proposal", "homebrew-merged"):
        url = f"https://api.github.com/repos/{REPO}/environments/{name}"
        try:
            rules = json.loads(fetch(url))["protection_rules"]
        except HTTPError as error:
            raise RuntimeError(f"Cannot verify release environment {name}: {error}") from error

        if not any(rule["type"] == "required_reviewers" and rule["reviewers"] for rule in rules):
            raise ValueError(f"Configure required reviewers for {name} before publication")


def preflight(version):
    require_approvals()
    previous = json.loads(fetch(f"{RELEASES}/latest"))["tag_name"].removeprefix("v")
    if number(previous) >= number(version):
        raise ValueError(f"Expected a newer release than {previous}")

    source = fetch(f"https://raw.githubusercontent.com/{TAP}/main/{FORMULA}").decode()
    if VERSION.findall(source) != [previous]:
        raise ValueError(f"Finish the previous Homebrew release {previous} before publishing")


def check(directory, version, publish):
    assets = latest(version)
    hashes = {name: checksum(version, name, assets) for name in UNIX}
    source = (directory / FORMULA).read_text()
    expected = update(source, version, hashes)
    if source == expected:
        require_merge(directory)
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
        git("clone", f"https://github.com/{TAP}.git", directory)
        check(Path(directory), version, publish=False)


if __name__ == "__main__":
    version = os.environ["VERSION"]
    if sys.argv[1:] == ["--preflight"]:
        preflight(version)
    elif sys.argv[1:] == ["--verify"]:
        retry(lambda: verify(version))
    elif not sys.argv[1:]:
        with tempfile.TemporaryDirectory() as directory:
            git("clone", f"https://github.com/{TAP}.git", directory)
            check(Path(directory), version, publish=True)
    else:
        raise SystemExit("Expected no arguments, --preflight or --verify")
