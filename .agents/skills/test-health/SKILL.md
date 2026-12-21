---
name: test-health
description: Audit test suites for redundant cases, weak assertions, false passes, flakiness and missing coverage. Use for test health reviews, safe test removal, jscpd scans and structural cleanup across tests and production code. Skip routine individual test changes.
---

# Test Health

Default to an audit when the user asks for findings. Apply fixes when cleanup is requested.
For a full test health audit, run both passes. Respect narrower requests.

- **Behavioral review** asks which failures each test detects and which tests can safely go.
- **Structural review** finds repeated code and simplifies setup while preserving scenarios and assertions.

## Establish the baseline

Read the current project rules. Record the base revision, local edits, scope and any shared files.
Agree on hunk ownership with concurrent contributors before editing. Separate structural cleanup from
changes to expected behavior, missing regressions and flaky test fixes. Report these separately when found.

## Review behavior and challenge retention

Reconcile source inventory with runner discovery and build recipes on the pinned revision. Include inline,
generated, integration, script, terminal and native checks. Account for ignored, conditional and unavailable
cases separately. For an exhaustive audit, keep a local row per test with its location, behavior, observable
outcome, disposition and supporting evidence. Track unreviewed cases explicitly. Scripts can enumerate and
group candidates. Read the tests, helpers and relevant product paths before assigning a verdict.

Actively seek removals. Group tests by starting state, action and observable result, even across files with
different wording. Ask what plausible defect would escape if each candidate disappeared.

- Map every guarantee of a proposed deletion to a surviving test and assertion. Keep distinct boundaries,
  failure and recovery paths, persistence checks and real terminal or pixel evidence. If nothing can go,
  explain the strongest candidates and the specific protection each adds. Avoid removal quotas.
- Combine input variants when they share one contract. Preserve each input and expected result, identify
  failing rows and consider whether an early failure would hide independent results.
- Trace expected values to an independent source. Challenge tautologies, mocks that bypass the action,
  assertions tied to internals and checks that pass on empty or unevaluated results. For asynchronous
  absence checks, prove the operation had a chance to produce the forbidden effect before asserting absence.
- For missing coverage, name the defect and add the smallest regression at the layer that observes it
  when fixes are in scope. Wait for the requested state or document identity before checking the result.
- Verify that the harness actually runs the intended fixture. Check for shared output paths across
  concurrent builds, stale embedded data and assertions disabled in optimized runs where relevant.
- When practical, run a passing control, deliberately break one behavior in isolation and confirm the
  surviving or rewritten check fails for the intended reason. Restore and rerun. Record the fault and
  observed failure. A build error or unrelated timeout provides no evidence for the assertion.

## Scan for structural duplication

Use a local, pinned jscpd executable. Check its version and help against the matching release or commit
in the [official repository](https://github.com/kucherenko/jscpd). Save the documentation link and invocation.
Keep source, reports and snippets local. Use temporary tooling if necessary and leave project dependencies unchanged.

Build two sorted manifests from the same tracked snapshot. Use safe path handling and keep original locations.

- **All code** includes tests, support code, scripts, extensionless tools and executable fixtures.
  Inspect file types and build recipes for sources the scanner could miss. Map extensions only in a scratch copy.
- **Test files and hosts** includes unit, integration, terminal and end-to-end suites, helpers and inline tests.
  Cross-check test discovery against the manifests. For Rust, inspect module declarations, conditional test
  modules, test attributes and framework macros. Keep whole host files for line numbers. Classify matches
  manually because these files can also contain production code.

Compare submitted paths with paths counted by the scanner. Explain exclusions, ignored files, unsupported
languages and size or token cutoffs. If discovery missed a suite, correct it and repeat the baseline.

### Run four scans per revision

Run exact and near matching separately on each manifest. Save distinct JSON reports, command logs and counts.
Use the same scanner, configuration, path mappings and selection rules throughout. Include comparisons across
files and within files. Avoid splitting a scope into batches that miss cross-file matches.

The [jscpd 5.4.4 procedure](https://github.com/kucherenko/jscpd/blob/e4d519b77fd3eac54a0167cf908c0afa317b85d7/docs/rust.md)
used these settings. Verify equivalents for other versions.

| Pass | Settings | Rationale |
| --- | --- | --- |
| Both | `--min-lines 8 --min-tokens 80 --max-lines 50000 --max-size 5mb` | Favor reusable blocks over short idioms. Check large files against the caps. |
| Exact | Default mild mode | Compare tokens ignoring whitespace. |
| Near | Add `--ignore-identifiers=consistent --ignore-literals --max-gap-lines 3 --similarity=0.90` | Detect consistent renaming, changed fixture values, small insertions and similar syntax trees. |

Keep token detection active for tests. This version skips recognized tests in syntax-tree similarity.
Justify threshold changes using representative matches and missed cases. Rerun both sides if settings change.

### Decide what to share

Read meaningful matches in context, including callers, setup, assertions and teardown. Group overlapping
pairs by responsibility. Record representative paths and reasons for extracting or retaining each group.

- Extract repeated arrangements or actions when a descriptive helper makes the scenario easier to read.
  Keep important inputs, expected outcomes and distinguishing failures visible at the call site.
- Preserve independent expected values. Avoid computing them with the production logic under test.
  Keep separate cases when a shared helper would hide different recovery paths or require mode switches.
- Check resource lifetimes, locks, isolation, event order, readiness conditions and cleanup on failure.
  Moving a temporary directory or server into a helper can drop it before the test uses it.
- For shared production logic, compare each caller's boundary behavior, early returns, side effects and
  error propagation. For example, scrolling can move the viewport without changing selection.
- Leave intentional repetition when it documents an independent contract or keeps data tables legible.
  Never weaken assertions, remove cases or replace readiness checks with sleeps to lower the count.

## Verify cleanup and report

For audit-only work, finish with prioritized findings, risks and baseline evidence.

Exercise affected callers, boundaries, failures and recovery in isolation. Compare test discovery and
assertions before and after. Reproduce unexpected failures on the unchanged base before attributing them.
Record any separately supplied prerequisite and keep it out of the structural picks.

Separate contention, fixture collisions, readiness failures and product defects using isolated and concurrent
reproductions as needed. Keep failed attempts and retries visible. Report behavioral totals before and after
by runner, distinguishing registered tests from scenarios. List deletions, consolidations, rewrites and
additions separately so a net count cannot hide lost or newly covered behavior.

For structural work, repeat all four scans on the final checked revision. Explain manifest changes and
separate prerequisite changes. Report before and after clone pairs and duplicated lines for each
scope and mode. Never sum overlapping modes or scopes. Include representative retained matches, reasons,
unscanned paths, exact revisions, commands, evidence locations and remaining gaps.

Follow current project gates on that revision. Distinguish focused coverage from full-suite coverage.
Keep test data isolated and clean only owned idle resources. Preserve reports needed for review.

### Didakt passes

Read the parent AGENTS.md, MVP.md and BACKLOG.md. Check disk, use the checkout's absolute Cargo target
and wrap each heavy job once with `~/.local/bin/didakt-queue`. Put private clipboard shims first in PATH
for the entire suite. Use headless temporary library and PDF paths, isolated profiles and local fixtures.
Protect drafts and focus. Avoid personal data and external services.

For a Thorough cleanup, run focused edge and recovery checks, `just ci` with one default locked suite,
strict lint, machete, targeted coverage, release shortcuts, native PDF pixel inspection and relevant
performance checks. Keep Project Questions retired. Follow current review rules after checks pass.
Send the driver the exact checked revision, separate behavioral and structural picks, dependencies,
overlap notes and isolated reproduction. Record combined verification, Product and both live preview
receipts separately.
Respect publication holds.
