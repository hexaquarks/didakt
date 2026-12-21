#!/usr/bin/env bash
set -euo pipefail

# Keep the allowlist focused on paper identity, persistence, remote data and PDF handling.
core=(
    src/paper.rs
    src/paper_files.rs
    src/paper_source.rs
    src/library.rs
    src/projects.rs
    src/conversation_storage.rs
    src/paper_notes.rs
    src/paper_notes/transfer.rs
    src/workspace/reading_progress.rs
    src/workspace/workspace_state.rs
    src/arxiv.rs
    ':(glob)src/arxiv/**/*.rs'
    src/openalex.rs
    ':(glob)src/openalex/**/*.rs'
    src/assistant/provider_api.rs
    ':(glob)src/assistant/provider_api/**/*.rs'
    src/pdf.rs
    ':(glob)src/pdf/**/*.rs'
    ':(exclude,glob)src/**/tests.rs'
    ':(exclude,glob)src/**/*_tests.rs'
)

base=$(git rev-parse --verify --end-of-options "$1^{commit}") || {
    echo "Cannot resolve the mutation base. Fetch the missing history and retry." >&2
    exit 1
}

patch=$(mktemp)
trap 'rm -f "$patch"' EXIT

git diff --no-ext-diff --no-textconv --no-color --src-prefix=a/ --dst-prefix=b/ \
    --unified=0 --diff-filter=AMR --find-renames "$base" -- "${core[@]}" > "$patch"

# Deletions and mode changes leave no new lines to exercise.
if ! grep -Eq '^@@ .* \+[0-9]+(,[1-9][0-9]*)? @@' "$patch"; then
    echo "No changed core lines since $base. Skipping mutation testing."
    exit 0
fi

# Absolute links in a scratch copy could still point into the active checkout.
if [[ -n $(find src -type l -print -quit) ]]; then
    echo "Cannot isolate mutations while src contains symbolic links." >&2
    exit 1
fi

# Use the tool's scratch copy even if a local configuration requests in-place edits.
echo "Testing changed core lines since $base. Add a test or explain each MISSED mutation."
cargo mutants --no-config --in-diff "$patch" --test-tool nextest \
    --cargo-arg=--locked --jobs 1 --output target
