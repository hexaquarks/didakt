---
name: check-subject-taxonomy
description: Audit Didakt's entire subject taxonomy when adding providers, changing provider filters or feeds, refreshing source data, or editing subject labels, aliases and routing.
---

# Check subject coherence

Run `python3 -B -m unittest discover -s tests -p test_catalog.py` and `just ci` using the checkout's build rules. Confirm the catalog and discovery tests actually ran.

1. Walk every root, descendant and folded topic in `data/catalog/`. Reconcile native keys against each provider's taxonomy snapshot in `data/` and check changed meanings against official sources. Account for missing, retired, duplicate and unreachable entries. Check names, parentage, local prefixes and suffix collisions within each group. Keep legitimate cross-listings.
2. Trace display code, aliases, stable ID and native request separately. For example, Signal Processing displays as `cs.SP` and routes to `eess.SP`. Verify both searches, picker labels, headings, paper tags and What's New. Never derive request or saved keys from a display label.
3. Extend `app/src/catalog/tests.rs` for every provider and feed. For each subject and enabled subset (including none), assert the exact native route or no route. Allow fallback only for reviewed equivalents. With provider filtering, inspect captured requests on load, refresh and retry. Disabled sources must receive none, and unavailable subjects must never broaden to all papers.
4. In an isolated temporary library and PDF directory, follow both `stat.ML` and `cs.LG`, then both `math-ph` and `math.MP`. Also follow `subfield:1711` before `eess.SP` and check the startup star targets the loaded provider. In wide and compact Browse Favorites, filter, activate, clear and toggle one by keyboard and mouse. Restart and verify the exact survivor. Disable and re-enable each source where supported. Check saved filters, history and subscriptions retain their identities.

Report per-group totals, uncovered routes and justified exceptions. Add a failing regression for each defect before fixing it.
