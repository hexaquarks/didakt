"""Recognize a narrow subset of signed Dependabot updates."""

import json
import re
import tomllib

BOT = 49699333
REPOSITORY = 1475990973
GROUPS = {"cargo": "cargo-minor-and-patch", "npm": "website-minor-and-patch"}
FILES = {
    "cargo": ("Cargo.lock", "Cargo.toml"),
    "npm": ("website/package-lock.json", "website/package.json"),
}
EXCLUDED = {"crossterm", "ratatui-textarea", "ratatui-image", "typescript"}


class ManualReview(Exception):
    """The change needs an owner decision."""


def require(condition):
    if not condition:
        raise ManualReview


def dependabot(user):
    return user and user["id"] == BOT and user["login"] == "dependabot[bot]" and user["type"] == "Bot"


def version(value):
    require(re.fullmatch(r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)", value))
    return tuple(map(int, value.split(".")))


def check_version(old, new, kind):
    before = version(old)
    after = version(new)
    require(before < after and before[0] == after[0])
    if before[0] == 0:
        require(before[1] != 0 and before[1] == after[1])

    change = "patch" if before[1] == after[1] else "minor"
    require(kind == "version-update:semver-" + change)


def metadata(message, ecosystem):
    # Only accept the simple scalar format in Dependabot's signed commit trailer.
    require(message.count("\n---\nupdated-dependencies:\n") == 1)
    block = message.split("\n---\nupdated-dependencies:\n")[1]
    entries, end, signature = block.partition("\n...\n")
    require(end and signature.strip() == "Signed-off-by: dependabot[bot] <support@github.com>")
    require(entries.startswith("- dependency-name: "))

    updates = {}
    for entry in entries[2:].split("\n- "):
        fields = {}
        for line in entry.split("\n  "):
            key, separator, value = line.partition(": ")
            require(separator and key not in fields and "\n" not in value)
            fields[key] = value

        group = fields.pop("dependency-group", None)
        require(group is None or group == GROUPS[ecosystem])
        require(set(fields) == {"dependency-name", "dependency-version", "dependency-type", "update-type"})
        require(fields["dependency-type"] in {"direct:production", "direct:development"})

        name = fields["dependency-name"]
        if name.startswith('"'):
            name = json.loads(name)
        require(re.fullmatch(r"(?:@[a-z0-9._-]+/)?[a-zA-Z0-9._-]+", name))
        require(name not in EXCLUDED and name not in updates)
        updates[name] = (fields["dependency-version"], fields["update-type"])

    return updates


def cargo_update(lock, manifest, name, new, kind):
    packages = [package for package in lock["package"] if package["name"] == name]
    require(len(packages) == 1)
    package = packages[0]
    require(package["source"] == "registry+https://github.com/rust-lang/crates.io-index")
    old = package["version"]
    check_version(old, new["version"], kind)
    require(re.fullmatch("[0-9a-f]{64}", new["checksum"]) and new["checksum"] != package["checksum"])
    package.update(version=new["version"], checksum=new["checksum"])

    for table in [manifest, *manifest.get("target", {}).values()]:
        for section in ("dependencies", "dev-dependencies", "build-dependencies"):
            if name in table.get(section, {}):
                return table[section], old
    raise ManualReview


def npm_update(lock, manifest, name, new, kind):
    packages = lock["packages"]
    package = packages["node_modules/" + name]
    old = package["version"]
    check_version(old, new["version"], kind)
    prefix = f"https://registry.npmjs.org/{name}/-/{name.split('/')[-1]}-"
    require(package["resolved"] == prefix + old + ".tgz")
    require(re.fullmatch(r"sha512-[A-Za-z0-9+/]{86}==", new["integrity"]))
    require(package["integrity"] != new["integrity"])
    package.update(version=new["version"], resolved=prefix + new["version"] + ".tgz", integrity=new["integrity"])

    for section in ("dependencies", "devDependencies"):
        if manifest.get(section, {}).get(name) == old:
            require(packages[""][section][name] == old)
            packages[""][section][name] = new["version"]
            return manifest[section], old
    raise ManualReview


def validate_files(ecosystem, updates, before, after):
    lock_path, manifest_path = FILES[ecosystem]
    parse = tomllib.loads if ecosystem == "cargo" else json.loads
    lock = parse(before[lock_path])
    manifest = parse(before[manifest_path])
    actual = parse(after[lock_path])
    proposed = parse(after[manifest_path])

    # Reconstruct just the permitted edits. Extra packages, scripts, sources,
    # feature changes and unrelated lockfile churn all require manual review.
    for name, (target, kind) in updates.items():
        if ecosystem == "cargo":
            matches = [item for item in actual["package"] if item["name"] == name]
            require(len(matches) == 1 and matches[0]["version"] == target)
            dependencies, old = cargo_update(lock, manifest, name, matches[0], kind)
        else:
            new = actual["packages"]["node_modules/" + name]
            require(new["version"] == target)
            dependencies, old = npm_update(lock, manifest, name, new, kind)

        current = dependencies[name]
        if ecosystem == "cargo" and before[manifest_path] == after[manifest_path]:
            continue
        if isinstance(current, dict):
            require(current["version"] == old)
            current["version"] = target
        else:
            require(current == old)
            dependencies[name] = target

    # Preserve JSON types as well as values (Python considers True equal to 1).
    require(json.dumps(lock, sort_keys=True) == json.dumps(actual, sort_keys=True))
    require(json.dumps(manifest, sort_keys=True) == json.dumps(proposed, sort_keys=True))


def identify(pr, commit):
    require(dependabot(pr["user"]) and pr["head"]["repo"]["id"] == REPOSITORY)
    require(pr["commits"] == 1 and commit["sha"] == pr["head"]["sha"])
    require([parent["sha"] for parent in commit["parents"]] == [pr["base"]["sha"]])
    require(dependabot(commit["author"]) and commit["committer"]["id"] == 19864447)  # GitHub web-flow
    verification = commit["commit"]["verification"]
    require(verification["verified"] is True and verification["reason"] == "valid")

    prefix, ecosystem, branch = pr["head"]["ref"].split("/", 2)
    if ecosystem == "npm_and_yarn" and branch.startswith("website/"):
        ecosystem = "npm"
    else:
        require(ecosystem == "cargo")
    require(prefix == "dependabot" and ecosystem in FILES and branch)
    paths = {file["filename"] for file in commit["files"] if file["status"] == "modified"}
    require(len(paths) == pr["changed_files"] == len(commit["files"]))
    require(FILES[ecosystem][0] in paths and paths <= set(FILES[ecosystem]))
    return ecosystem, metadata(commit["commit"]["message"], ecosystem)
