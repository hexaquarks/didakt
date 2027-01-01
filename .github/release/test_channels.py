import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

import brew
import public
import registry
import tap


def formula(version):
    blocks = []
    for system in ("macos", "linux"):
        blocks.append(f"  on_{system} do")
        if system == "linux":
            blocks.append('    depends_on "dbus"')
        archives = public.UNIX[:2] if system == "macos" else public.UNIX[2:]
        for arch, name in zip(("arm", "intel"), archives):
            blocks.extend([
                f"    on_{arch} do",
                f'      url "{public.DOWNLOAD}/v{version}/{name}"',
                f'      sha256 "{"0" * 64}"',
                "    end",
            ])
        blocks.append("  end")

    return "\n".join([
        "class Didakt < Formula",
        f'  version "{version}"',
        '  depends_on "mupdf-tools"',
        *blocks,
        "end",
    ])


class FormulaTests(unittest.TestCase):
    def setUp(self):
        self.old = formula("0.5.0")
        self.hashes = {name: str(i) * 64 for i, name in enumerate(public.UNIX, 1)}
        self.updated = tap.update(self.old, "0.5.1", self.hashes)

    def test_preserves_formula_and_resumes(self):
        expected = formula("0.5.1")
        for digest in self.hashes.values():
            expected = expected.replace("0" * 64, digest, 1)
        self.assertEqual(self.updated, expected)
        self.assertEqual(tap.update(expected, "0.5.1", self.hashes), expected)

    def test_no_downgrade_or_checksum_repair(self):
        with self.assertRaisesRegex(ValueError, "downgrade"):
            tap.update(self.updated, "0.4.10", self.hashes)
        with self.assertRaisesRegex(ValueError, "checksums"):
            tap.update(formula("0.5.1"), "0.5.1", self.hashes)

    def test_rejects_missing_dependencies_and_unexpected_urls(self):
        for missing in ("dbus", "mupdf-tools", public.UNIX[0]):
            with self.subTest(missing=missing), self.assertRaises(ValueError):
                tap.update(self.old.replace(missing, ""), "0.5.1", self.hashes)

    @patch("tap.propose")
    @patch("tap.latest", return_value={})
    def test_publication_requires_credentials_and_merge(self, latest, propose):
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ, GH_TOKEN=""):
            path = Path(folder) / tap.FORMULA
            path.parent.mkdir()
            path.write_text(self.old)
            with patch("tap.checksum", side_effect=lambda _, name, assets: self.hashes[name]):
                with self.assertRaisesRegex(RuntimeError, "HOMEBREW_TAP_TOKEN"):
                    tap.check(Path(folder), "0.5.1", publish=True)
                with self.assertRaises(public.Pending):
                    tap.check(Path(folder), "0.5.1", publish=False)

                path.write_text(self.updated)
                with patch("tap.require_merge") as merge:
                    tap.check(Path(folder), "0.5.1", publish=True)
                    merge.assert_called_once()
            propose.assert_not_called()

    @patch("tap.fetch", return_value=b'{"protection_rules":[]}')
    def test_unprotected_environment_blocks_publication(self, fetch):
        with self.assertRaisesRegex(ValueError, "required reviewers"):
            tap.require_approvals()

    @patch("tap.require_approvals")
    @patch("tap.fetch")
    def test_catch_up_before_publishing_next_version(self, fetch, approvals):
        fetch.side_effect = [b'{"tag_name":"v0.5.1"}', self.old.encode()]
        with self.assertRaisesRegex(ValueError, "previous Homebrew release 0.5.1"):
            tap.preflight("0.5.2")

    @patch("tap.git", return_value="direct")
    @patch("tap.fetch", return_value=b"[]")
    def test_direct_write_is_not_a_merge(self, fetch, git):
        with self.assertRaises(public.Pending):
            tap.require_merge(Path.cwd())

    @patch("tap.git")
    def test_concurrent_main_change_blocks_proposal(self, git):
        git.side_effect = ["new refs/heads/main", "old"]
        with self.assertRaisesRegex(ValueError, "Tap changed"):
            tap.current_heads("didakt-v0.5.1")

    @patch("tap.subprocess.run")
    @patch("tap.subprocess.check_output")
    @patch("tap.git", return_value="same")
    @patch("tap.current_heads", return_value="same")
    @patch("tap.Path.write_text")
    def test_resume_existing_branch_and_pr(self, write, heads, git, output, run):
        output.return_value = b"[]"
        tap.propose("0.5.1", self.updated)
        self.assertEqual(run.call_args.args[0][:3], ["gh", "pr", "create"])

        output.return_value = json.dumps([{
            "state": "open", "head": {"sha": "same"}, "html_url": "fixture",
        }])
        tap.propose("0.5.1", self.updated)
        run.assert_called_once()
        git.return_value = "conflict"
        with self.assertRaisesRegex(ValueError, "conflicting"):
            tap.propose("0.5.1", self.updated)


class PublicTests(unittest.TestCase):
    @patch("public.time.sleep")
    def test_retry_is_bounded(self, sleep):
        check = Mock(side_effect=[public.Pending("index"), "ready"])
        self.assertEqual(public.retry(check), "ready")
        sleep.assert_called_once()

        missing = Mock(side_effect=public.Pending("missing"))
        with self.assertRaises(public.Pending):
            public.retry(missing)
        self.assertEqual(missing.call_count, len(public.BACKOFF_SECONDS) + 1)

    @patch("public.fetch")
    def test_rejects_mismatch_and_bad_download(self, fetch):
        name = public.WINDOWS
        digest = "a" * 64
        assets = {name: "sha256:" + digest}
        fetch.return_value = f"{digest} *wrong.zip".encode()
        with self.assertRaisesRegex(ValueError, "checksum"):
            public.checksum("0.5.1", name, assets)

        fetch.side_effect = [f"{digest} *{name}".encode(), b"wrong"]
        with self.assertRaisesRegex(ValueError, "Corrupt"):
            public.download(Path.cwd(), "0.5.1", name, assets)

    @patch("public.fetch", return_value=b"stale installer")
    def test_latest_installer_must_match_tag(self, fetch):
        assets = {public.INSTALLER: "sha256:" + "a" * 64}
        with self.assertRaisesRegex(ValueError, "Corrupt"):
            public.download(Path.cwd(), "0.5.1", public.INSTALLER, assets)
        fetch.assert_called_once_with(
            "https://github.com/hexaquarks/didakt/releases/latest/download/didakt-installer.sh"
        )

    @patch("brew.shutil.which")
    @patch("brew.subprocess.check_output")
    def test_brew_rejects_shadowed_renderer(self, prefix, which):
        with tempfile.TemporaryDirectory() as directory:
            prefix.return_value = directory
            binary = Path(directory) / "bin/mutool"
            binary.parent.mkdir()
            binary.touch()
            which.return_value = __file__
            with self.assertRaisesRegex(RuntimeError, "active mupdf-tools"):
                brew.linked_binary("mupdf-tools", "mutool")

            which.return_value = str(binary)
            self.assertEqual(brew.linked_binary("mupdf-tools", "mutool"), binary)

    @patch("registry.fetch")
    def test_registry_propagation_and_yank(self, fetch):
        fetch.return_value = b'{"vers":"0.5.0"}'
        with self.assertRaises(public.Pending):
            registry.available("0.5.1")
        fetch.return_value = b'{"vers":"0.5.1","yanked":true}'
        with self.assertRaises(ValueError):
            registry.available("0.5.1")

    @patch("brew.git")
    def test_upgrade_uses_last_version_actually_in_the_tap(self, git):
        git.side_effect = [
            "current\ninitial\nprevious",
            formula("0.5.3"),
            formula("0.5.3"),
            formula("0.5.1"),
        ]
        self.assertEqual(brew.previous_formula("tap", "0.5.3"), ("previous", "0.5.1"))

    @patch("brew.git")
    def test_missing_upgrade_baseline_fails(self, git):
        git.side_effect = ["current", formula("0.5.3")]
        with self.assertRaisesRegex(ValueError, "no earlier"):
            brew.previous_formula("tap", "0.5.3")
