# Didakt

Didakt is a Rust terminal app for discovering, reading, and organizing research
papers. Start with [CONTRIBUTING.md](CONTRIBUTING.md) for contribution and pull
request conventions.

## Where to work

| Path | What lives there |
| --- | --- |
| `app/src/` | Terminal app. Start in `workspace/` for navigation and keyboard behavior, `pdf/` and `page_graphics/` for PDF rendering, and `discovery/` for finding papers. |
| `app/tests/` | Integration tests, terminal test drivers, and fixtures. Unit tests also live alongside Rust modules. |
| `website/` | SvelteKit site and browser playground. See the [website development guide](website/DEVELOPMENT.md). |
| `data/` and `tools/taxonomy/` | Subject and provider catalog data and the tools that check and generate it. |

Follow nearby code and tests, reuse shared behavior, and keep changes focused.
Use disposable library and PDF paths and offline fixtures for tests that touch
user data or external services. Keep credentials and personal data out of
fixtures and pull request assets.

## Checks

Run terminal app commands from the repo root. The [justfile](justfile) is the
source for the full recipe list.

- `just --list` lists available recipes. `just run` starts the app with your normal local profile.
- `cargo test --locked --test paper_notes` is an example of checking a single
  integration test target. Select the target or test filter that covers your change.
- `cargo fmt --all -- --check` checks Rust formatting. `just ci` runs formatting,
  compilation checks, Clippy, and the test suite.

## Task guides

- For terminal UI changes, follow the [terminal UI guidelines](docs/ui/guidelines.md).
  If the website playground demonstrates the changed workflow, update the affected
  simulation, shortcuts, or examples and run the relevant website checks.
- For PDF rendering or caching changes, see the [PDF performance skill](.agents/skills/pdf-performance/SKILL.md).
- For subject catalog changes, see the [subject taxonomy skill](.agents/skills/check-subject-taxonomy/SKILL.md).

For a static visual change, include a clear screenshot in the pull request. For
an interaction, motion, or timing change, include a short video showing the
action and result. Use safe sample data and verify the attachment on GitHub.
For changes with no visible result, use a short text summary.
