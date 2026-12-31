---
name: release-verification
description: Verify an exact Didakt release candidate with Rust checks and native PDF pixels in Saved papers, Browse, and the reader.
---

# Release verification

Use a clean checkout of the exact candidate. Record its full commit SHA and run the formatting check, strict lint and release tests from that checkout.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --release
```

Before tagging, match the approved version in Cargo.toml to the draft release and its new `vX.Y.Z` tag.
Never move a released tag. Check the publishing account and the Actions secret `CARGO_REGISTRY_TOKEN`.
The first release needs an available name and permission to create a crate. Afterward, restrict the
token to publishing `didakt`. Keep credentials out of pull requests and local test commands.

Run the package checks from the clean candidate. Use a fresh temporary directory outside the checkout.
The second build checks the dependencies that a default installation resolves without the lockfile.

```sh
cargo publish --locked --dry-run
cargo package --locked --no-verify
version=$(cargo metadata --locked --no-deps --format-version 1 | jq -er '.packages[] | select(.name == "didakt").version')
tmp=$(mktemp -d)
tar -xzf "target/package/didakt-$version.crate" -C "$tmp"
(cd "$tmp" && cargo install --path "didakt-$version" --root "$tmp/install")
test "$("$tmp/install/bin/didakt" --version)" = "didakt $version"
```

Only an approved stable release publishes after the GitHub release succeeds. If publication fails,
check the registry owner and version before rerunning the failed job. A retry skips an identical
published archive and stops on a different or yanked archive. Investigate any mismatch before proceeding.

Only after publication, confirm the workflow’s clean `cargo install didakt` succeeds and the installed
`didakt --version` matches the tag. Remove the temporary install directory after verification.
After the first verified install, make `cargo install didakt` the primary Cargo command in README.md,
the website’s shared installer and guide, and the copy tests. Retain the tagged Git option.

Run the native pixel smoke from the same checkout on macOS. It needs Python 3.11+, MuPDF tools, FFmpeg, the Xcode command-line tools, cached Cargo dependencies, Ghostty resources and the Ghostty 1.3.1 macOS SDK slice containing `Headers` and `libghostty.a`. Set `ghostty_kit` to that slice and `evidence_dir` to a path the runner can create. See `--help` for a resources override or pinned binaries with SHA-256 digests.

```sh
python3 -B app/tests/pdf_pixel_smoke.py \
    --candidate-checkout . \
    --sha "$(git rev-parse HEAD)" \
    --ghostty-kit "$ghostty_kit" \
    --evidence "$evidence_dir"
```

The windowless runner creates isolated profile and PDF data and uses a bundled PDF with distinct colored contours on each page. The production build checks Saved covers, reader page turns, and the redraw when returning to Saved. The same-revision offline fixture runner checks Browse selection changes and the return from the reader. Inspect the PNGs at normal size for the actual contours in those surfaces, including the restored covers. Keep the captures and logs with the candidate SHA. If native prerequisites are missing, report the pixel check as pending. Inspect any candidate demo at normal playback size and confirm that the action and rendered result are visible.
