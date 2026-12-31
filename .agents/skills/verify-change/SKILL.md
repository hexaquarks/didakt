---
name: verify-change
description: Verify a Didakt change before review. Use to select focused checks, replay a bug reproduction, and check related terminal or website behavior.
---

# Verify a Didakt change

Start with the user action the change affects. For a bug fix, replay the
original failure with the same inputs and check the corrected result. Choose
one nearby case that should still work. Use a disposable profile for manual
checks as described in [terminal UI review](../terminal-ui-review/SKILL.md).
The profile isolates saved files. Network access is still possible, even
when the terminal fixture supplies a sample Browse feed.

## Select checks by behavior

Run the Rust commands from the repository root. Pick the relevant examples
below and confirm the intended tests ran. If a filter matches zero tests,
list the target's tests with `cargo test --locked --test integration -- --list`
or substitute the relevant target and correct the filter.

| Area | What to verify |
| --- | --- |
| Reader | Cross a page boundary, scroll back, resize, then reopen the paper. Check the page and scroll position. For graphics changes, inspect the actual page pixels after dismissing a dialog. |
| Notes | Edit a note, wait for it to save, then restart with the same profile. Verify the text on that edition and check that a different paper kept its own notes. |
| Shortcuts and dialogs | Try the key in its intended pane and while typing. Check shortcut help, cancel the dialog, and confirm focus returns without applying the pending change. |
| Discovery | Use the [offline discovery tests](../../../app/tests/discovery.rs) to capture requests and supply results, an empty feed, and a failure. Retry and check that filters still apply and disabled sources receive no requests. |
| Citations | Compare the Cite dialog with `format_set` in [citation.rs](../../../app/src/citation.rs) for the same papers and style. Check missing metadata and the corresponding [playground samples](../../../website/src/lib/playground/citations.ts) when affected. |

For example, these two regressions cover reader restoration and shortcut handling.

```sh
cargo test --locked --test integration saved_reader::dashboard_reopens_the_saved_version_offline_with_page_and_scroll_position
cargo test --locked --test paper_notes queue_shortcut_does_not_capture_text_in_chat_notes_or_notebook
```

Find other targets in [Cargo.toml](../../../Cargo.toml). Use `just ci` for the
full Rust checks. For website changes, follow the [website checks](../../../website/DEVELOPMENT.md)
from `website/`. For a guide or skill, follow its edited steps from a clean
checkout and verify the paths, commands, and expected results.

Report what you checked, what failed, and what you could not exercise. Follow
the [project guide](../../../AGENTS.md) for pull request screenshots and videos.
