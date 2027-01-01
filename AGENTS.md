# Didakt

Didakt is a Rust terminal app for discovering, reading, and organizing research
papers. Start with [CONTRIBUTING.md](CONTRIBUTING.md) for contribution and pull
request conventions.

## Trace a change through Didakt

In `app/src/`, the `workspace/` modules handle terminal input and views.
Follow the action from the screen to the code that handles the paper.
Reuse nearby controls and tests, and keep each change focused.

| Task | Files to check under `app/src/` |
| --- | --- |
| Change a shortcut | Trace the key through `workspace/input.rs` and the active view. Check shared bindings in `workspace/keybindings.rs` and help in `workspace/shortcut_help.rs`. |
| Fix a reader issue | Check `workspace/reader.rs` for navigation, `pdf/` for page rendering, and `page_graphics/` for terminal images. |
| Edit paper notes | Follow the editor in `workspace/notes.rs` into `paper_notes.rs`. Reopen the paper to verify saved text. |
| Change a citation format | Check `format_set` in `citation.rs` and its output in the `workspace/cite.rs` dialog. |
| Investigate missing papers | Check the subject in `catalog.rs` and follow the query through `discovery/query.rs` and `discovery/sources.rs`. |

The [website playground](website/DEVELOPMENT.md) simulates the terminal in
TypeScript. Contributors can leave playground updates and checks to maintainers.
Before each release, maintainers review merged changes, update affected examples
and run the relevant website checks. For example, they compare citation output
with the sample entries in `website/src/lib/playground/citations.ts`.

## Checks

Run terminal app commands from the repo root. The [justfile](justfile) is the
source for the full recipe list.

- `just --list` lists available recipes. `just run` uses your normal library.
- For manual testing, use the [terminal fixture](app/tests/pdf_terminal.py).
  Its `build_fixture_runner` and `create_profile` helpers let you run the app
  with a disposable library and PDF cache. Use offline fixtures for external
  services and keep personal data and credentials out of test cases and captures.
- `cargo test --locked --test paper_notes` is an example of checking a single
  integration test target. Find the targets for `app/tests/` in [Cargo.toml](Cargo.toml).
  Unit tests also live alongside Rust modules.
- `cargo fmt --all -- --check` checks Rust formatting. `just ci` runs formatting,
  compilation checks, Clippy, and the test suite.

## Task guides

- To diagnose a bug or slowdown, use [investigate-problem](.agents/skills/investigate-problem/SKILL.md).
- To check a change before review, use [verify-change](.agents/skills/verify-change/SKILL.md).
- For terminal changes, follow the [UI guidelines](docs/ui/guidelines.md) and
  use the [terminal review skill](.agents/skills/terminal-ui-review/SKILL.md)
  for fixture setup and keyboard checks.
- For PDF rendering or caching changes, see the [PDF performance skill](.agents/skills/pdf-performance/SKILL.md).
- For changes to `data/catalog/` or `tools/taxonomy/`, use the
  [subject taxonomy skill](.agents/skills/check-subject-taxonomy/SKILL.md).

For a static visual change, include a clear screenshot in the pull request. For
an interaction, motion, or timing change, include a short video showing the
action and result. Use safe sample data and verify the attachment on GitHub.
For changes with no visible result, use a short text summary.
