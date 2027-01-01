import json
import subprocess
import unittest
from copy import deepcopy
from pathlib import Path
from unittest.mock import patch

import dependencies as deps
import policy

BOT = {"login": "dependabot[bot]", "id": 49699333, "type": "Bot"}
OWNER = {"login": "hexaquarks", "id": 25794626, "type": "User"}
OTHER = {"login": "contributor", "id": 1, "type": "User"}
REPO = {"id": 1475990973}
PR = {
    "number": 17,
    "user": BOT,
    "head": {"ref": "dependabot/cargo/group", "sha": "head", "repo": REPO},
    "base": {"ref": "main", "sha": "base", "repo": REPO},
    "state": "open",
    "auto_merge": None,
    "draft": False,
    "node_id": "pull-id",
    "commits": 1,
    "changed_files": 1,
}
MEMBER = {
    "dependencyName": "mio",
    "dependencyType": "direct:production",
    "packageEcosystem": "cargo",
    "dependencyGroup": "cargo-minor-and-patch",
    "newVersion": "1.2.6",
    "updateType": "version-update:semver-patch",
}
COMMIT = {
    "sha": "head",
    "parents": [{"sha": "base"}],
    "author": BOT,
    "committer": {"id": 19864447},
    "commit": {"verification": {"verified": True, "reason": "valid"}},
    "files": [{"status": "modified", "filename": "Cargo.lock"}],
}


def cargo(version, checksum):
    return {
        "Cargo.toml": """[target.'cfg(unix)'.dependencies]
mio = { version = "1", features = ["os-poll"] }
""",
        "Cargo.lock": f"""[[package]]
name = "mio"
version = "{version}"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{checksum * 64}"
""",
    }


def npm(version, digest):
    root = {"dependencies": {"@org/pkg": version, "other": version}}
    packages = {"": root}
    for name in root["dependencies"]:
        packages["node_modules/" + name] = {
            "version": version,
            "resolved": f"https://registry.npmjs.org/{name}/-/{name.split('/')[-1]}-{version}.tgz",
            "integrity": "sha512-" + digest * 86 + "==",
        }
    return {
        "website/package.json": json.dumps(root),
        "website/package-lock.json": json.dumps({"packages": packages}),
    }


class Dependencies(unittest.TestCase):
    def test_identity_and_files(self):
        self.assertEqual(deps.identify(PR, COMMIT), "cargo")
        for change in [
            {"user": dict(BOT, id=1)},
            {"head": dict(PR["head"], repo={"id": 1})},
            {"head": dict(PR["head"], ref="dependabot/github_actions/checkout")},
            {"commits": 2},
            {"changed_files": 2},
        ]:
            with self.assertRaises(deps.ManualReview):
                deps.identify(dict(PR, **change), COMMIT)

        for change in [
            {"author": OTHER},
            {"committer": OTHER},
            {"parents": [{"sha": "old"}]},
            {"commit": dict(COMMIT["commit"], verification={"verified": False})},
            {"files": [{"status": "modified", "filename": ".github/workflows/tests.yml"}]},
            {"files": [{"status": "renamed", "filename": "Cargo.lock"}]},
        ]:
            with self.assertRaises(deps.ManualReview):
                deps.identify(PR, dict(COMMIT, **change))

    def test_cargo(self):
        before = cargo("1.2.5", "a")
        after = cargo("1.2.6", "b")
        updates = deps.metadata([MEMBER], "cargo")
        deps.validate_files("cargo", updates, before, after)
        after["Cargo.toml"] += 'other = "1"\n'
        with self.assertRaises(deps.ManualReview):
            deps.validate_files("cargo", updates, before, after)

    def test_every_member(self):
        npm_member = dict(MEMBER, packageEcosystem="npm_and_yarn", dependencyGroup="website-minor-and-patch")
        first = dict(npm_member, dependencyName="@org/pkg")
        second = dict(npm_member, dependencyName="other")
        updates = deps.metadata([first, second], "npm")
        before = npm("1.2.5", "a")
        after = npm("1.2.6", "b")
        deps.validate_files("npm", updates, before, after)

        for name in deps.EXCLUDED:
            with self.assertRaises(deps.ManualReview):
                deps.metadata([first, dict(second, dependencyName=name)], "npm")
        with self.assertRaises(deps.ManualReview):
            deps.validate_files("npm", {"other": updates["other"]}, before, after)
        updates["other"] = ("1.2.6", "version-update:semver-minor")
        with self.assertRaises(deps.ManualReview):
            deps.validate_files("npm", updates, before, after)

    def test_compatibility(self):
        minor = "version-update:semver-minor"
        patch_kind = "version-update:semver-patch"
        deps.check_version("1.0.0", "1.1.0", minor)
        deps.check_version("0.2.1", "0.2.2", patch_kind)
        for old, new in [
            ("0.2.1", "0.3.0"),
            ("0.0.1", "0.0.2"),
            ("1.0.0", "2.0.0"),
            ("1.1.0", "1.0.0"),
            ("1.1.0", "1.2.0-beta"),
        ]:
            for kind in (minor, patch_kind):
                with self.assertRaises(deps.ManualReview):
                    deps.check_version(old, new, kind)


class Transport(unittest.TestCase):
    def test_retry_read_only(self):
        failed = subprocess.CompletedProcess([], 1, stderr=b"gh: unavailable (HTTP 503)")
        passed = subprocess.CompletedProcess([], 0, stdout=b"[]")
        with patch("subprocess.run", side_effect=[failed, passed, failed]) as run, patch("time.sleep"):
            self.assertEqual(policy.api("pulls"), [])
            with self.assertRaises(subprocess.CalledProcessError):
                policy.api("pulls", "PUT", sha="head")
            self.assertEqual(run.call_count, 3)


class Gate(unittest.TestCase):
    def setUp(self):
        self.pr = deepcopy(PR)
        self.reviews = []
        self.pulls = [self.pr]
        self.statuses = []
        self.checks = [{"integration_id": 15368, "context": name} for name in policy.REQUIRED]
        self.enterContext(patch.object(policy, "api", self.api))
        self.enterContext(patch.object(policy, "read_files", side_effect=[cargo("1.2.5", "a"), cargo("1.2.6", "b")]))
        self.run_gh = self.enterContext(patch("subprocess.run"))

    def api(self, route, method="GET", **data):
        if route == "statuses/head" and method == "POST":
            self.statuses.append(data["state"])
            return
        self.assertEqual(method, "GET")
        if route.startswith(policy.OPEN_PULLS):
            return self.pulls
        if route == "pulls/17":
            return self.pr
        if route.startswith("pulls/17/reviews?"):
            return self.reviews
        if route == "commits/head":
            return COMMIT
        if route == "rules/branches/main":
            params = {"strict_required_status_checks_policy": True, "required_status_checks": self.checks}
            return [{"type": "required_status_checks", "parameters": params}]
        self.fail(route)

    def test_native_enrollment(self):
        policy.evaluate(self.pr, [MEMBER])
        self.assertEqual(self.statuses, ["pending", "success"])
        self.run_gh.assert_called_once()
        payload = json.loads(self.run_gh.call_args.kwargs["input"])
        self.assertIn("enablePullRequestAutoMerge", payload["query"])
        self.assertIn("expectedHeadOid: $head", payload["query"])
        self.assertIn("mergeMethod: SQUASH", payload["query"])
        self.assertEqual(payload["variables"]["head"], "head")
        self.assertTrue(payload["variables"]["title"].endswith("(#17)"))

    def test_plan_alone(self):
        self.checks = [{"integration_id": 15368, "context": "plan"}]
        policy.evaluate(self.pr, [MEMBER])
        self.run_gh.assert_not_called()

    def test_wrong_source(self):
        self.checks[0]["integration_id"] = 1
        policy.evaluate(self.pr, [MEMBER])
        self.run_gh.assert_not_called()

    def test_existing_auto_merge(self):
        self.pr["auto_merge"] = {"merge_method": "squash", "commit_title": "Old title"}
        policy.evaluate(self.pr, [MEMBER])
        self.assertEqual(self.statuses[-1], "failure")
        self.run_gh.assert_not_called()

    def test_existing_request_lost_required_ci(self):
        self.pr["auto_merge"] = {"merge_method": "squash", "commit_title": policy.squash_title(self.pr)}
        self.checks = [check for check in self.checks if check["context"] != "Required CI"]
        policy.evaluate(self.pr, [MEMBER])
        self.assertEqual(self.statuses[-1], "failure")
        self.run_gh.assert_not_called()

    def test_refresh_preserves_enrollment_until_dismissal(self):
        self.pr["auto_merge"] = {"merge_method": "squash", "commit_title": policy.squash_title(self.pr)}
        self.reviews.append({"user": OWNER, "commit_id": "head", "state": "APPROVED"})
        with patch.dict("os.environ", GITHUB_EVENT_PATH="event"), patch.object(Path, "read_text", return_value="{}"):
            policy.main()
            self.assertEqual(self.statuses, [])
            self.reviews[-1]["state"] = "DISMISSED"
            policy.main()
        self.assertEqual(self.statuses[-1], "failure")
        self.run_gh.assert_not_called()

    def test_duplicate_head(self):
        self.pulls.append(dict(PR, number=18))
        policy.evaluate(self.pr, [MEMBER])
        self.assertEqual(self.statuses, ["pending"])
        self.run_gh.assert_not_called()

    def test_manual(self):
        self.pr["user"] = OWNER
        policy.evaluate(self.pr, [MEMBER])
        self.assertEqual(self.statuses[-1], "success")

        self.pr["user"] = OTHER
        self.pr["head"]["repo"] = {"id": 1}
        self.reviews.append({"user": OWNER, "commit_id": "old", "state": "APPROVED"})
        policy.evaluate(self.pr, [MEMBER])
        self.assertEqual(self.statuses[-1], "failure")

        self.reviews.append({"user": OWNER, "commit_id": "head", "state": "APPROVED"})
        policy.evaluate(self.pr, [])
        self.assertEqual(self.statuses[-1], "success")
        self.reviews[-1]["state"] = "DISMISSED"
        policy.evaluate(self.pr, [])
        self.assertEqual(self.statuses[-1], "failure")
        self.run_gh.assert_not_called()

    def test_updated_head(self):
        event = json.dumps({"pull_request": PR})
        self.pr["head"]["sha"] = "replacement"
        with patch.dict("os.environ", GITHUB_EVENT_PATH="event"), patch.object(Path, "read_text", return_value=event):
            policy.main()
        self.assertEqual(self.statuses, [])
        self.run_gh.assert_not_called()

    def test_missing_metadata_requires_manual_merge(self):
        policy.evaluate(self.pr, [])
        self.assertEqual(self.statuses[-1], "failure")
        self.pr["auto_merge"] = {"merge_method": "squash"}
        self.reviews.append({"user": OWNER, "commit_id": "head", "state": "APPROVED"})
        policy.evaluate(self.pr, [])
        self.assertEqual(self.statuses[-1], "failure")
        self.pr["auto_merge"] = None
        policy.evaluate(self.pr, [])
        self.assertEqual(self.statuses[-1], "success")
        self.run_gh.assert_not_called()
