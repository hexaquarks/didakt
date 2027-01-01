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
    "mergeable_state": "clean",
    "commits": 1,
    "changed_files": 1,
}
MESSAGE = """Update packages

---
updated-dependencies:
- dependency-name: mio
  dependency-version: 1.2.6
  dependency-type: direct:production
  update-type: version-update:semver-patch
  dependency-group: cargo-minor-and-patch
...

Signed-off-by: dependabot[bot] <support@github.com>"""
COMMIT = {
    "sha": "head",
    "parents": [{"sha": "base"}],
    "author": BOT,
    "committer": {"id": 19864447},
    "commit": {"message": MESSAGE, "verification": {"verified": True, "reason": "valid"}},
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
        self.assertEqual(deps.identify(PR, COMMIT)[0], "cargo")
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
        updates = deps.metadata(MESSAGE, "cargo")
        deps.validate_files("cargo", updates, before, after)
        after["Cargo.toml"] += 'other = "1"\n'
        with self.assertRaises(deps.ManualReview):
            deps.validate_files("cargo", updates, before, after)

    def test_every_member(self):
        entry = MESSAGE.split("updated-dependencies:\n")[1].split("...")[0]
        message = MESSAGE.replace(entry, entry.replace("mio", '"@org/pkg"') + entry.replace("mio", "other"))
        message = message.replace("cargo-minor-and-patch", "website-minor-and-patch")
        updates = deps.metadata(message, "npm")
        before = npm("1.2.5", "a")
        after = npm("1.2.6", "b")
        deps.validate_files("npm", updates, before, after)

        for name in deps.EXCLUDED:
            with self.assertRaises(deps.ManualReview):
                deps.metadata(message.replace("other", name), "npm")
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


class Gate(unittest.TestCase):
    def setUp(self):
        self.pr = deepcopy(PR)
        self.reviews = []
        self.writes = []
        self.trigger = {"event": "pull_request", "head_sha": "head", "workflow_id": 454415441, "conclusion": "success"}
        self.runs = []
        self.jobs = {}
        self.active = True
        self.checks = []
        self.open_pulls = [self.pr]
        self.timeline = []
        self.reads = 0
        self.swap = None
        self.files = COMMIT["files"]
        for name in ("release", "tests", "windows"):
            workflow_id, expected = policy.WORKFLOWS[name]
            self.runs.append({
                **self.trigger,
                "id": name,
                "workflow_id": workflow_id,
                "path": f".github/workflows/{name}.yml",
                "head_repository": REPO,
                "head_branch": PR["head"]["ref"],
                "pull_requests": [{"number": 17, "base": self.pr["base"], "head": self.pr["head"]}],
                "actor": BOT,
                "status": "completed",
                "run_attempt": 1,
                "run_number": 2,
            })
            self.jobs[name] = [{"name": key, "conclusion": "success"} for key in expected]

        self.enterContext(patch.object(policy, "api", self.api))
        self.enterContext(patch.object(policy, "read_files", side_effect=[cargo("1.2.5", "a"), cargo("1.2.6", "b")]))

    def api(self, route, method="GET", **data):
        if method != "GET":
            self.writes.append((route, method, data))
            return {"merged": True}
        if route.startswith(policy.OPEN_PULLS):
            return self.open_pulls
        if route.startswith("issues/17/timeline"):
            return self.timeline
        if route == "pulls/17":
            self.reads += 1
            if self.reads == self.swap:
                return dict(self.pr, head=dict(self.pr["head"], sha="replacement"))
            return self.pr
        if route.startswith("pulls/17/reviews?"):
            return self.reviews
        if route.startswith("pulls/17/files?"):
            return self.files
        if route == "commits/head":
            return COMMIT
        if route.startswith("actions/runs?"):
            return {"workflow_runs": self.runs, "total_count": len(self.runs)}
        if route.startswith("actions/runs/"):
            jobs = self.jobs[route.split("/")[2]]
            return {"jobs": jobs, "total_count": len(jobs)}
        if route == "rules/branches/main":
            checks = [{"integration_id": 15368, "context": key} for key in ("plan", policy.GATE)]
            params = {"strict_required_status_checks_policy": self.active, "required_status_checks": checks}
            return [{"type": "required_status_checks", "parameters": params}]
        if route == "commits/main":
            return {"sha": "base"}
        if route.startswith("commits/head/check-runs"):
            return {"total_count": len(self.checks), "check_runs": self.checks}
        if route.startswith("commits/head/status"):
            return {"total_count": 1, "statuses": [{"context": policy.GATE, "state": "pending"}]}
        self.fail(route)

    def manual(self, state):
        self.writes.clear()
        policy.evaluate(17, self.trigger, "head")
        self.assertTrue(all(route == "statuses/head" and method == "POST" for route, method, _ in self.writes))
        self.assertEqual(self.writes[-1][2]["state"], state)

    def assert_squash(self):
        policy.evaluate(17, self.trigger, "head")
        route, method, data = self.writes[-1]
        self.assertEqual((route, method), ("pulls/17/merge", "PUT"))
        self.assertEqual(data["sha"], "head")
        self.assertEqual(data["merge_method"], "squash")
        self.assertTrue(data["commit_title"].endswith("(#17)"))

    def test_squash(self):
        self.assert_squash()

    def test_activation(self):
        self.active = False
        self.manual("success")

    def test_changed_head(self):
        self.swap = 3
        self.manual("success")

    def test_review_lifecycle(self):
        self.pr["user"] = OTHER
        self.trigger = {"event": "pull_request_review"}
        self.manual("failure")
        self.reviews.append({"user": OWNER, "commit_id": "old", "state": "APPROVED"})
        self.manual("failure")
        self.reviews.append({"user": OWNER, "commit_id": "head", "state": "APPROVED"})
        self.manual("success")
        self.reviews[-1]["state"] = "DISMISSED"
        self.manual("failure")

    def test_owner_docs_only(self):
        self.pr["user"] = OWNER
        self.files = [{"filename": "docs/help.md"}]
        self.runs = self.runs[:1]
        self.manual("success")
        self.files = [{"filename": "Cargo.lock"}]
        self.manual("failure")

    def test_spoofed_workflow(self):
        self.runs[1]["workflow_id"] = 1
        self.manual("failure")

    def test_skipped_coverage(self):
        for job in self.jobs["tests"]:
            if job["name"] == "coverage":
                job["conclusion"] = "skipped"
        self.manual("failure")

    def test_conflict(self):
        self.pr["mergeable_state"] = "dirty"
        self.manual("success")

    def test_previous_cancelled_run(self):
        self.runs.append(dict(self.runs[1], run_number=1, conclusion="cancelled"))
        self.assert_squash()

    def test_reopened(self):
        self.runs.insert(0, dict(self.runs[1], run_number=1))
        self.assert_squash()

    def test_current_failure(self):
        self.runs.append(dict(self.runs[1], run_number=3, conclusion="failure"))
        self.manual("failure")

    def test_auxiliary_failure(self):
        self.checks.append({"name": "preview", "conclusion": "failure"})
        self.manual("failure")

    def test_refresh(self):
        with patch.dict("os.environ", GITHUB_EVENT_NAME="workflow_dispatch", GITHUB_EVENT_PATH="event"):
            with patch.object(Path, "read_text", return_value="{}"), patch.object(policy, "pages") as pages:
                pages.side_effect = [[PR], [], self.files, [], [PR]]
                policy.main()
        self.assertEqual([data["state"] for _, _, data in self.writes], ["pending", "success"])

    def test_shared_head(self):
        with patch.dict("os.environ", GITHUB_EVENT_NAME="workflow_dispatch", GITHUB_EVENT_PATH="event"):
            with patch.object(Path, "read_text", return_value="{}"), patch.object(policy, "pages") as pages:
                pages.return_value = [PR, dict(PR, number=18, user=OTHER)]
                policy.main()
        self.assertEqual([data["state"] for _, _, data in self.writes], ["failure", "failure"])

    def test_head_moves_before_evaluation(self):
        self.pr["user"] = OWNER
        self.swap = 1
        policy.evaluate(17, self.trigger, "head")
        self.assertEqual(self.writes, [])

    def test_new_shared_head_during_evaluation(self):
        self.open_pulls.append(dict(PR, number=18, user=OTHER))
        self.manual("pending")

    def test_wrong_target(self):
        self.pr["user"] = OWNER
        self.runs[0]["pull_requests"][0]["base"] = {"ref": "release", "sha": "old"}
        self.manual("failure")

    def test_fork_retarget(self):
        fork = dict(PR["head"], repo={"id": 1})
        pr = dict(PR, head=fork, created_at="2026-01-01")
        run = {"pull_requests": [], "created_at": "2026-01-02"}
        self.assertTrue(policy.matches_target(pr, run))
        self.timeline.append({"event": "base_ref_changed", "created_at": "2026-01-03"})
        self.assertFalse(policy.matches_target(pr, run))

    def test_permissions(self):
        workflow = (Path(__file__).parents[1] / "workflows/merge.yml").read_text()
        for scope in ("checks: read", "actions: read", "statuses: write", "contents: write", "pull-requests: read"):
            self.assertIn("      " + scope + "\n", workflow)
        self.assertNotIn("actions/checkout", workflow)

    def test_paths(self):
        self.assertEqual(policy.required_workflows(["website/package-lock.json"]), {"release", "tests", "website"})
        self.assertEqual(policy.required_workflows(["Cargo.toml"]), set(policy.WORKFLOWS))


class Transport(unittest.TestCase):
    def test_retry_read_only(self):
        failed = subprocess.CompletedProcess([], 1, stderr=b"gh: unavailable (HTTP 503)")
        passed = subprocess.CompletedProcess([], 0, stdout=b"[]")
        with patch("subprocess.run", side_effect=[failed, passed, failed]) as run, patch("time.sleep"):
            self.assertEqual(policy.api("pulls"), [])
            with self.assertRaises(subprocess.CalledProcessError):
                policy.api("pulls", "PUT", sha="head")
            self.assertEqual(run.call_count, 3)
