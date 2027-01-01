"""Evaluate GitHub's current state using only code from the default branch."""

import base64
import json
import os
import re
import subprocess
import time
from pathlib import Path

from dependencies import FILES, REPOSITORY, ManualReview, dependabot, identify, metadata, validate_files

REPO = "hexaquarks/didakt"
OPEN_PULLS = "pulls?state=open&base=main"
OWNER = 25794626
ACTIONS = 15368
GATE = "Didakt merge policy"
REQUIRED = {"plan", "Required CI", GATE}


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


def eligible(pr, members):
    if not members or not dependabot(pr["user"]) or pr["draft"]:
        return False

    try:
        head = pr["head"]["sha"]
        base = pr["base"]["sha"]
        ecosystem = identify(pr, api(f"commits/{head}"))
        updates = metadata(members, ecosystem)
        validate_files(ecosystem, updates, read_files(base, ecosystem), read_files(head, ecosystem))
        return True
    except (ManualReview, KeyError, ValueError, TypeError):
        return False


def protected():
    for rule in api("rules/branches/main"):
        if rule["type"] != "required_status_checks":
            continue
        params = rule["parameters"]
        checks = {item["context"] for item in params["required_status_checks"] if item["integration_id"] == ACTIONS}
        if params["strict_required_status_checks_policy"] and REQUIRED <= checks:
            return True
    return False


def report(sha, state, description):
    api(f"statuses/{sha}", "POST", context=GATE, state=state, description=description)


def squash_title(pr):
    return f"Update compatible dependencies (#{pr['number']})"


def enable_auto_merge(pr):
    # Unlike gh pr merge --auto, this mutation cannot perform an immediate manual merge.
    query = """
        mutation($id: ID!, $head: GitObjectID!, $title: String!) {
          enablePullRequestAutoMerge(input: {
            pullRequestId: $id, expectedHeadOid: $head, mergeMethod: SQUASH, commitHeadline: $title
          }) { pullRequest { number } }
        }
    """
    variables = {
        "id": pr["node_id"],
        "head": pr["head"]["sha"],
        "title": squash_title(pr),
    }
    payload = json.dumps({"query": query, "variables": variables})
    subprocess.run(["gh", "api", "graphql", "--input", "-"], input=payload, text=True, check=True)


def valid_request(pr):
    request = pr["auto_merge"]
    return request["merge_method"] == "squash" and request["commit_title"] == squash_title(pr) and protected()


def evaluate(pr, members):
    number = pr["number"]
    sha = pr["head"]["sha"]
    report(sha, "pending", "Checking dependency eligibility or owner approval")
    review = review_state(pr)
    automatic = review in {None, "APPROVED"} and eligible(pr, members)
    manual = owner(pr["user"]) and pr["head"]["repo"]["id"] == REPOSITORY

    if not automatic and not manual:
        if review != "APPROVED":
            report(sha, "failure", "Needs hexaquarks approval on this head")
            return
        if pr["auto_merge"] is not None:
            report(sha, "failure", "Disable auto-merge before manual approval")
            return

    # Status contexts belong to a commit, so do not share approval between PRs.
    matches = [item["number"] for item in pages(OPEN_PULLS) if item["head"]["sha"] == sha]
    if matches != [number] or review_state(pr) != review:
        return

    if automatic:
        request = pr["auto_merge"]
        if request is None:
            if protected():
                enable_auto_merge(pr)
        elif not valid_request(pr):
            report(sha, "failure", "Check required protections and disable the previous auto-merge request")
            return

    report(sha, "success", "Dependency or review policy passed. GitHub checks CI separately.")


def main():
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    if "pull_request" in event:
        expected = event["pull_request"]
        pr = api(f"pulls/{expected['number']}")
        if pr["state"] != "open" or pr["base"]["ref"] != "main":
            return
        if pr["head"]["sha"] != expected["head"]["sha"]:
            return
        evaluate(pr, json.loads(os.environ.get("MEMBERS") or "[]"))
        return

    # Fork review notifications can omit the PR number. Only refresh manual decisions.
    for pr in pages(OPEN_PULLS):
        if dependabot(pr["user"]):
            review = review_state(pr)
            # A review notification cannot establish eligibility for a new head.
            if pr["auto_merge"] is not None and review in {None, "APPROVED"}:
                if not valid_request(pr):
                    report(pr["head"]["sha"], "failure", "Check auto-merge settings and branch protections")
                continue
            if review is None:
                continue
        evaluate(pr, [])


if __name__ == "__main__":
    main()
