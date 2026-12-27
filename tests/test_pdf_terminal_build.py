"""Exercise the terminal fixture's Cargo handoff without building during unit tests."""

from contextlib import redirect_stderr
from io import StringIO
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import unittest
from unittest.mock import patch

import pdf_terminal


class FixtureBuildTests(unittest.TestCase):
    def setUp(self):
        temporary = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(temporary).resolve()

        (self.root / "src").mkdir()
        self.main = self.root / "src/main.rs"
        shutil.copyfile(pdf_terminal.ROOT / "src/main.rs", self.main)
        (self.root / "Cargo.lock").write_text("original lock")

        self.target = self.root / "target"
        self.session = self.root / "run"
        self.session.mkdir()
        self.packages = []

        self.enterContext(patch.dict(os.environ))
        os.environ.pop("CARGO_BUILD_TARGET", None)

        self.cargo = self.enterContext(patch.object(pdf_terminal.subprocess, "run", side_effect=self.fake_cargo))

    def fake_cargo(self, command, *, check):
        self.assertTrue(check)
        self.assertEqual(command[:2], ["cargo", "build"])
        self.assertIn("--offline", command)
        self.assertEqual(Path(command[command.index("--target-dir") + 1]), self.target)

        manifest = Path(command[command.index("--manifest-path") + 1])
        package = manifest.parent
        self.packages.append(package)
        config = tomllib.loads(manifest.read_text())
        self.assertEqual(config["dependencies"]["didakt"]["path"], str(self.root))

        profile = "release" if "--release" in command else "debug"
        binary = self.target / profile / config["package"]["name"]
        binary.parent.mkdir(parents=True, exist_ok=True)

        feed = package / "discovery.xml"
        source = feed if feed.exists() else package / "main.rs"
        binary.write_bytes(source.read_bytes())

    def build_dev(self, *, feed=None, directory=None):
        return pdf_terminal.build_fixture_runner(
            directory or self.session, feed, source_root=self.root, target=self.target, dev=True,
        )

    def test_default_stays_optimized_and_uses_the_callers_directory(self):
        binary = pdf_terminal.build_fixture_runner(self.session, source_root=self.root, target=self.target)
        self.assertEqual(binary, self.target / "release/didakt-pdf-terminal-fixture")
        self.assertEqual(self.packages, [self.session])
        self.assertIn("--release", self.cargo.call_args.args[0])
        self.assertIn("Workspace::with_profile", binary.read_text())
        self.assertNotIn("Workspace::local()", binary.read_text())

    def test_dev_keeps_unchanged_source_times_but_always_checks_with_cargo(self):
        self.build_dev()
        package = self.packages[-1]
        main = package / "main.rs"
        original = main.read_bytes()

        old_timestamp = 1
        os.utime(main, (old_timestamp, old_timestamp))
        (package / "Cargo.lock").write_text("previous generated lock")

        binary = self.build_dev()
        self.assertEqual(self.packages, [package, package])
        self.assertEqual(main.stat().st_mtime, old_timestamp)
        self.assertEqual(binary.read_bytes(), original)
        self.assertEqual((package / "Cargo.lock").read_text(), "original lock")
        self.assertNotIn("--release", self.cargo.call_args.args[0])

        self.main.write_text(self.main.read_text() + "\n// changed event loop\n")
        self.build_dev()
        self.assertIn("changed event loop", main.read_text())

    def test_dev_uses_the_checkouts_debug_setting_and_a_distinct_package(self):
        binary = self.build_dev()
        manifest = tomllib.loads((self.packages[-1] / "Cargo.toml").read_text())
        project = tomllib.loads((pdf_terminal.ROOT / "Cargo.toml").read_text())

        self.assertEqual(manifest["profile"]["dev"]["debug"], project["profile"]["dev"]["debug"])
        self.assertNotEqual(manifest["package"]["name"], "didakt-pdf-terminal-fixture")
        self.assertEqual(binary.parent, self.session)

    def test_feed_reversal_updates_the_input_and_preserves_previous_runs(self):
        second_run = self.root / "second"
        second_run.mkdir()

        first = self.build_dev(feed="<feed>A</feed>")
        second = self.build_dev(feed="<feed>B</feed>", directory=second_run)
        self.assertEqual(first.read_text(), "<feed>A</feed>")
        self.assertEqual(second.read_text(), "<feed>B</feed>")

        self.build_dev(feed="<feed>A</feed>")
        self.assertEqual(first.read_text(), "<feed>A</feed>")
        self.assertEqual(second.read_text(), "<feed>B</feed>")
        self.assertEqual(len(set(self.packages)), 1)

        plain = self.build_dev()
        self.assertNotEqual(self.packages[0], self.packages[-1])
        self.assertNotIn("discovery.xml", plain.read_text())

    def test_failed_build_does_not_return_a_previous_binary_and_can_be_retried(self):
        self.build_dev()
        self.cargo.side_effect = subprocess.CalledProcessError(1, "cargo")
        with self.assertRaises(subprocess.CalledProcessError):
            self.build_dev()

        self.cargo.side_effect = self.fake_cargo
        self.assertTrue(self.build_dev().is_file())

    def test_dev_rejects_a_foreign_target_before_writing(self):
        other_target = self.root / "other"
        with patch.dict(os.environ, CARGO_TARGET_DIR=str(other_target)):
            with self.assertRaises(ValueError):
                pdf_terminal.build_fixture_runner(self.session, source_root=self.root, dev=True)

        self.cargo.assert_not_called()
        self.assertFalse(other_target.exists())

    def test_dev_rejects_a_package_link_to_another_checkout(self):
        other = self.root / "other"
        other.mkdir()
        self.target.mkdir()
        (self.target / "didakt-pdf-terminal-fixture-dev").symlink_to(other, target_is_directory=True)

        with self.assertRaises(ValueError):
            self.build_dev()

        self.cargo.assert_not_called()
        self.assertEqual(list(other.iterdir()), [])

    def test_target_override_cannot_pick_up_an_old_native_executable(self):
        self.build_dev()
        with patch.dict(os.environ, CARGO_BUILD_TARGET="other-target"):
            with self.assertRaises(ValueError):
                self.build_dev()

        self.cargo.assert_called_once()

    def test_source_drift_fails_before_cargo_can_build_an_unisolated_runner(self):
        self.main.write_text("fn main() {}")
        with self.assertRaises(ValueError):
            self.build_dev()
        self.cargo.assert_not_called()


class TerminalArgumentsTests(unittest.TestCase):
    def test_development_is_opt_in_and_keeps_the_requested_test(self):
        tests = [pdf_terminal.test_resume, pdf_terminal.test_retry]
        ordinary = pdf_terminal.terminal_arguments(["test_resume"], tests)
        dev = pdf_terminal.terminal_arguments(["--dev", "test_resume"], tests)

        self.assertFalse(ordinary.dev)
        self.assertTrue(dev.dev)
        self.assertEqual(ordinary.tests, ["test_resume"])
        self.assertEqual(dev.tests, ordinary.tests)

    def test_typos_and_mixed_profiles_cannot_silently_run_zero_tests(self):
        for arguments in (["--dev", "test_typo"], ["--dev", "--release"]):
            with self.subTest(arguments=arguments), redirect_stderr(StringIO()):
                with self.assertRaises(SystemExit) as exit_status:
                    pdf_terminal.terminal_arguments(arguments, [pdf_terminal.test_resume])
                self.assertNotEqual(exit_status.exception.code, 0)


if __name__ == "__main__":
    unittest.main()
