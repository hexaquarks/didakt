"""Check the integration tests Cargo cannot discover outside its default tests directory."""

from pathlib import Path
import tomllib
import unittest


class LayoutTests(unittest.TestCase):
    def test_every_integration_suite_is_registered(self):
        tests = Path(__file__).resolve().parent
        root = tests.parents[1]
        manifest = tomllib.loads((root / "Cargo.toml").read_text())

        suites = set(tests.glob("*.rs"))
        suites.update(tests.glob("*/main.rs"))
        registered = {root / target["path"] for target in manifest["test"]}

        self.assertSetEqual(registered, suites)
