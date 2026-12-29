#!/usr/bin/env bash
set -euo pipefail

# Keep the allowlist focused on paper identity, persistence, remote data and PDF handling.
core=(
    app/src/paper.rs
    app/src/paper_files.rs
    app/src/paper_source.rs
    app/src/library.rs
    app/src/projects.rs
    app/src/conversation_storage.rs
    app/src/paper_notes.rs
    app/src/paper_notes/transfer.rs
    app/src/workspace/reading_progress.rs
    app/src/workspace/workspace_state.rs
    app/src/arxiv.rs
    ':(glob)app/src/arxiv/**/*.rs'
    app/src/openalex.rs
    ':(glob)app/src/openalex/**/*.rs'
    app/src/assistant/provider_api.rs
    ':(glob)app/src/assistant/provider_api/**/*.rs'
    app/src/pdf.rs
    ':(glob)app/src/pdf/**/*.rs'
    ':(exclude,glob)app/src/**/tests.rs'
    ':(exclude,glob)app/src/**/*_tests.rs'
)

base=$(git rev-parse --verify --end-of-options "$1^{commit}") || {
    echo "Cannot resolve the mutation base. Fetch the missing history and retry." >&2
    exit 1
}

scratch=$(mktemp -d)
patch="$scratch/changes.patch"
paths="$scratch/core.paths"
trap 'rm -f "$patch" "$paths"; rmdir "$scratch"' EXIT

# Let Git see both sides of renames before filtering by the destination path.
git ls-files -- "${core[@]}" > "$paths"

# cargo-mutants includes the line before a deletion, even in a replacement.
# Keep only insertions at their new line numbers so untouched neighbors stay out.
added_lines() {
    awk '
        FILENAME != "-" {
            allowed["+++ b/" $0] = 1
            next
        }

        /^\+\+\+ / {
            selected = ($0 in allowed)
            destination = $0
            next
        }

        !selected { next }

        /^@@ / && $3 !~ /,0$/ {
            if (destination) {
                print "--- /dev/null"
                print destination
                destination = ""
            }

            print "@@ -0,0 " $3 " @@"
        }

        /^>/ { print "+" substr($0, 2) }
    ' "$paths" -
}

git diff --no-ext-diff --no-textconv --no-color --src-prefix=a/ --dst-prefix=b/ \
    --unified=0 --inter-hunk-context=0 --output-indicator-new='>' \
    --diff-filter=AMR --find-renames "$base" |
    added_lines > "$patch"

# Deletions and mode changes leave no new lines to exercise.
if [[ ! -s $patch ]]; then
    echo "No changed core lines since $base. Skipping mutation testing."
    exit 0
fi

# Absolute links in a scratch copy could still point into the active checkout.
if [[ -n $(find app/src -type l -print -quit) ]]; then
    echo "Cannot isolate mutations while app/src contains symbolic links." >&2
    exit 1
fi

echo "Testing changed core lines since $base. Add a test or explain each MISSED mutation."

# Ignore local in-place settings and build in the disposable copy.
# Only mutation reports belong in the checkout's target directory.
env -u CARGO_TARGET_DIR -u CARGO_BUILD_TARGET_DIR -u CARGO_BUILD_BUILD_DIR \
    cargo mutants --no-config --in-diff "$patch" --test-tool nextest \
        --cargo-arg=--locked --jobs 1 --output target
