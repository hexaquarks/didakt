"""Wait for the default registry to offer the new stable version before compiling."""

import json
import os

from public import Pending, fetch, retry


def available(version):
    index = fetch("https://index.crates.io/di/da/didakt")
    for line in index.splitlines():
        entry = json.loads(line)
        if entry["vers"] == version:
            if entry["yanked"]:
                raise ValueError(f"Yanked release {version}")
            return

    raise Pending(f"Waiting for crates.io to index {version}")


if __name__ == "__main__":
    retry(lambda: available(os.environ["VERSION"]))
