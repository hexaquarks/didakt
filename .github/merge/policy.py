"""Evaluate GitHub's current state using only code from the default branch."""

import base64
import json
import os
import re
import subprocess
import time
from collections import Counter
from pathlib import Path

from dependencies import FILES, REPOSITORY, ManualReview, dependabot, identify, validate_files

REPO = "hexaquarks/didakt"
OPEN_PULLS = "pulls?state=open&base=main"
OWNER = 25794626
ACTIONS = 15368
GATE = "Didakt merge policy"
WORKFLOWS = {
    "release": (454415441, {"plan"}),
    "tests": (452459202, {"lint", "test (default)", "coverage"}),
    "windows": (473497870, {"windows"}),
    "website": (474588264, {"website"}),
}


def api(route, method="GET", **data):
    command = ["gh", "api", "--method", method, f"repos/{REPO}/{route}"]
    if data:
        command.extend(["--input", "-"])
    payload = json.dumps(data).encode() if data else None
    result = subprocess.run(command, input=payload, capture_output=True)
    if result.returncode and method == "GET" and re.search(rb"\(HTTP (502|503|504)\)", result.stderr):
        time.sleep(2)
        result = subprocess.run(command, capture_output=True)
    result.check_returncode()
    return json.loads(result.stdout)


def pages(route):
    separator = "&" if "?" in route else "?"
    page = 1
    while True:
        items = api(f"{route}{separator}per_page=100&page={page}")
        yield from items
        if len(items) < 100:
            return
        page += 1


def owner(user):
    return user["id"] == OWNER and user["login"] == "hexaquarks" and user["type"] == "User"


def review_state(pr):
    decision = None
    for review in pages(f"pulls/{pr['number']}/reviews"):
        if owner(review["user"]) and review["state"] not in {"COMMENTED", "PENDING"}:
            decision = review["state"]
            if decision == "APPROVED" and review["commit_id"] != pr["head"]["sha"]:
                decision = "STALE"
    return decision


def read_files(sha, ecosystem):
    result = {}
    for path in FILES[ecosystem]:
        blob = api(f"contents/{path}?ref={sha}")
        if blob["type"] != "file" or blob["encoding"] != "base64":
            raise ManualReview
        result[path] = base64.b64decode(blob["content"]).decode()
    return result


def eligible(pr):
    if not dependabot(pr["user"]) or pr["draft"] or pr["auto_merge"] is not None:
        return False

    try:
        head = pr["head"]["sha"]
        base = pr["base"]["sha"]
        ecosystem, updates = identify(pr, api(f"commits/{head}"))
        validate_files(ecosystem, updates, read_files(base, ecosystem), read_files(head, ecosystem))
        return True
    except (ManualReview, KeyError, ValueError, TypeError):
        return False


def required_workflows(paths):
    required = {"release"}
    for path in paths:
        if path == "README.md" or re.fullmatch(r"docs/.*\.md|\.agents/skills/(?:.*/)?SKILL\.md", path):
            continue
        required.add("tests")
        if not path.startswith(("website/", "docs/assets/")):
            required.add("windows")
        if path.startswith(("website/", "app/assets/empty/", "data/catalog/")) or path in {
            "Cargo.toml", "LICENSE", ".github/workflows/website.yml", "docs/assets/didakt-dark.svg"
        }:
            required.add("website")
    return required


def matches_target(pr, run):
    associations = run["pull_requests"]
    if associations:
        return any(
            item["number"] == pr["number"]
            and item["base"]["ref"] == "main"
            and item["base"]["sha"] == pr["base"]["sha"]
            and item["head"]["sha"] == pr["head"]["sha"]
            for item in associations
        )

    # Fork runs omit PR associations. Require a run created after the latest retarget.
    if pr["head"]["repo"]["id"] == REPOSITORY or run["created_at"] < pr["created_at"]:
        return False
    for item in pages(f"issues/{pr['number']}/timeline"):
        if item["event"] == "base_ref_changed" and item["created_at"] >= run["created_at"]:
            return False
    return True


def passing_run(pr, name, run, automatic):
    workflow_id, expected = WORKFLOWS[name]
    head = pr["head"]
    if (
        run["workflow_id"] != workflow_id
        or run["event"] != "pull_request"
        or run["path"] != f".github/workflows/{name}.yml"
        or run["head_sha"] != head["sha"]
        or run["head_repository"]["id"] != head["repo"]["id"]
        or run["head_branch"] != head["ref"]
        or run["status"] != "completed"
        or run["conclusion"] != "success"
    ):
        return False

    if not matches_target(pr, run):
        return False
    if automatic and not dependabot(run["actor"]):
        return False

    result = api(f"actions/runs/{run['id']}/attempts/{run['run_attempt']}/jobs?per_page=100")
    jobs = result["jobs"]
    if len(jobs) != result["total_count"]:
        return False
    for key in expected:
        conclusions = [job["conclusion"] for job in jobs if job["name"] == key]
        if conclusions != ["success"]:
            return False
    return True


def green(pr, automatic):
    files = list(pages(f"pulls/{pr['number']}/files"))
    if not files or len(files) != pr["changed_files"]:
        return False
    paths = {file["filename"] for file in files}
    paths.update(file["previous_filename"] for file in files if "previous_filename" in file)

    result = api(f"actions/runs?head_sha={pr['head']['sha']}&event=pull_request&per_page=100")
    runs = result["workflow_runs"]
    if len(runs) != result["total_count"]:
        return False

    # Reopening can create a new run for the same head. A rerun keeps its run number.
    latest = {}
    for run in runs:
        if run["pull_requests"] and not any(item["number"] == pr["number"] for item in run["pull_requests"]):
            continue
        previous = latest.get(run["workflow_id"])
        if not previous or run["run_number"] > previous["run_number"]:
            latest[run["workflow_id"]] = run

    if any(run["conclusion"] != "success" for run in latest.values()):
        return False
    for name in required_workflows(paths):
        run = latest.get(WORKFLOWS[name][0])
        if not run or not passing_run(pr, name, run, automatic):
            return False
    return True


def other_checks_passed(sha):
    checks = api(f"commits/{sha}/check-runs?per_page=100")
    if len(checks["check_runs"]) != checks["total_count"]:
        return False
    for check in checks["check_runs"]:
        if check["name"] == GATE or check["conclusion"] not in {"success", "skipped"}:
            return False

    statuses = api(f"commits/{sha}/status?per_page=100")
    if len(statuses["statuses"]) != statuses["total_count"]:
        return False
    return all(item["state"] == "success" for item in statuses["statuses"] if item["context"] != GATE)


def protected():
    for rule in api("rules/branches/main"):
        if rule["type"] != "required_status_checks":
            continue
        params = rule["parameters"]
        checks = {item["context"] for item in params["required_status_checks"] if item["integration_id"] == ACTIONS}
        if params["strict_required_status_checks_policy"] and {GATE, "plan"} <= checks:
            return True
    return False


def report(sha, state, description):
    api(f"statuses/{sha}", "POST", context=GATE, state=state, description=description)


def unique_head(number, sha):
    matches = [pr["number"] for pr in pages(OPEN_PULLS) if pr["head"]["sha"] == sha]
    return matches == [number]


def evaluate(number, trigger, expected_sha):
    route = f"pulls/{number}"
    pr = api(route)
    if pr["state"] != "open" or pr["base"]["ref"] != "main" or pr["base"]["repo"]["id"] != REPOSITORY:
        return

    sha = pr["head"]["sha"]
    if sha != expected_sha:
        return
    report(sha, "pending", "Checking the current head, owner review and CI")
    review = review_state(pr)
    automatic = review in {None, "APPROVED"} and eligible(pr)
    manual = owner(pr["user"]) and pr["head"]["repo"]["id"] == REPOSITORY
    if not automatic and not manual and review != "APPROVED":
        report(sha, "failure", "Needs hexaquarks approval on this head")
        return
    if not green(pr, automatic) or not other_checks_passed(sha):
        report(sha, "failure", "Waiting for all applicable CI jobs to pass")
        return

    current = api(route)
    if current["head"]["sha"] != sha or current["state"] != "open":
        return
    if current["base"]["sha"] != pr["base"]["sha"] or current["base"]["ref"] != "main":
        return
    if review_state(current) != review or not unique_head(number, sha):
        return
    report(sha, "success", "Review policy and applicable CI passed")

    # Never enqueue a future merge. Only a matching CI completion can request a squash.
    if not automatic or trigger["event"] != "pull_request" or trigger["head_sha"] != sha:
        return
    if trigger["workflow_id"] not in {item[0] for item in WORKFLOWS.values()} or trigger["conclusion"] != "success":
        return
    if not protected() or api("commits/main")["sha"] != pr["base"]["sha"]:
        return
    if not green(current, True) or not other_checks_passed(sha) or review_state(current) != review:
        return
    latest = api(route)
    if latest["head"]["sha"] != sha or latest["state"] != "open" or latest["base"]["ref"] != "main":
        return
    if latest["base"]["sha"] != pr["base"]["sha"] or not dependabot(latest["user"]):
        return
    if latest["draft"] or latest["auto_merge"] is not None or latest["mergeable_state"] != "clean":
        return

    if not unique_head(number, sha):
        return

    title = f"Update compatible dependencies (#{number})"
    result = api(f"{route}/merge", "PUT", sha=sha, merge_method="squash", commit_title=title, commit_message="")
    if not result["merged"]:
        raise RuntimeError("GitHub declined the protected squash")


def main():
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    trigger = event.get("workflow_run", {"event": os.environ["GITHUB_EVENT_NAME"]})
    pulls = list(pages(OPEN_PULLS))
    counts = Counter(pr["head"]["sha"] for pr in pulls)
    for pr in pulls:
        sha = pr["head"]["sha"]
        if trigger["event"] == "pull_request" and sha != trigger["head_sha"]:
            continue
        if trigger["event"] == "pull_request_target" and event["number"] != pr["number"]:
            continue

        # A commit status is shared across PRs. Never grant ambiguous heads a pass.
        if counts[sha] > 1:
            report(sha, "failure", "Multiple pull requests share this head")
            continue
        evaluate(pr["number"], trigger, sha)


if __name__ == "__main__":
    main()
