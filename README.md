<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/didakt-dark.svg" />
    <img width="600" alt="Didakt" src="docs/assets/didakt-light.svg" />
  </picture>
</h1>

<p align="center">
  <a href="https://github.com/hexaquarks/didakt/actions/workflows/tests.yml"><img alt="Tests" src="https://img.shields.io/github/actions/workflow/status/hexaquarks/didakt/tests.yml?branch=main&amp;label=tests" /></a>
  <a href="https://app.codecov.io/gh/hexaquarks/didakt"><img alt="Coverage" src="https://img.shields.io/codecov/c/github/hexaquarks/didakt/main" /></a>
  <a href="Cargo.toml"><img alt="Version" src="https://img.shields.io/badge/version-0.2.0-blue" /></a>
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-blue" /></a>
</p>

A terminal workspace for finding, reading and organizing research papers from multiple providers. Didakt supports both keyboard and mouse navigation across its main workflows.

<p align="center">
  <img src="docs/assets/didakt-demo.png" width="1000" alt="Didakt showing the reading queue, new editions, followed subjects and projects, three paper tabs, and a highlighted page of The Harness Effect beside a sample chat with PDF citations and an unsent question." />
</p>

The screenshot shows sample papers, a scripted chat, and sample weekly quota data.

## Features

- Search millions of papers across 26 research fields and 250 subfields.
- Explore trending papers on arXiv.
- Star subjects and combine them in a personalized What’s New feed.
- Read PDFs offline, track your progress and organize papers into queues and projects.
- Ask AI Chat about a paper and jump straight to cited pages.
- Write Markdown notes and project notebooks with optional Vim controls.

## Supported providers

| Provider | Papers covered |
| --- | --- |
| <a href="https://openalex.org/"><img src="docs/assets/providers/openalex.png" width="16" height="16" alt=""> OpenAlex</a> | Research papers across all disciplines |
| <a href="https://arxiv.org/"><img src="docs/assets/providers/arxiv.png" width="16" height="16" alt=""> arXiv</a> | Preprints in physics, math and computer science |
| <a href="https://doaj.org/"><img src="docs/assets/providers/doaj.png" width="16" height="16" alt=""> DOAJ</a> | Open access journal articles across all disciplines |
| <a href="https://hal.science/"><img src="docs/assets/providers/hal.png" width="16" height="16" alt=""> HAL</a> | Journal articles across the sciences and humanities |
| <a href="https://www.osti.gov/"><img src="docs/assets/providers/osti.png" width="16" height="16" alt=""> OSTI</a> | Papers and technical reports on energy research |
| <a href="https://pubs.usgs.gov/"><img src="docs/assets/providers/usgs.png" width="16" height="16" alt=""> USGS</a> | Scientific reports on geology, water and ecosystems |
| <a href="https://europepmc.org/"><img src="docs/assets/providers/europe-pmc.png" width="16" height="16" alt=""> Europe PMC</a> | Articles and preprints in medicine and life sciences |
| <a href="https://elifesciences.org/"><img src="docs/assets/providers/elife.png" width="16" height="16" alt=""> eLife</a> | Research articles in biology and medicine |
| <a href="https://osf.io/preprints/psyarxiv"><img src="docs/assets/providers/psyarxiv.png" width="16" height="16" alt=""> PsyArXiv</a> | Preprints in psychology and behavioral science |
| <a href="https://www.worldbank.org/en/research/brief/world-bank-policy-research-working-papers"><img src="docs/assets/providers/world-bank.png" width="16" height="16" alt=""> World Bank</a> | Working papers on economics and development |

## Install

**Homebrew**

```sh
brew install hexaquarks/tap/didakt
```

**Cargo**

```sh
cargo install --locked --git https://github.com/hexaquarks/didakt --tag v0.2.0
```

With Rust and Cargo installed, run this from the repository root.

```sh
cargo install --locked --path .
```

> [!IMPORTANT]
> PDF reading requires MuPDF’s `mutool` on your PATH (`mupdf-tools` in Homebrew).
> Linux requires the D-Bus runtime. Source builds also need `pkg-config` and the D-Bus development headers.
> Saving API keys on Linux requires a Secret Service provider on the session bus.

## Terminal compatibility

> [!NOTE]
> Didakt works best with terminal graphics, but they’re optional. Without them, you can read and search the PDF’s text or choose **Open in PDF viewer** for figures and scans.
> If a paper has no accessible PDF, you can still read its abstract when available.

| Terminal | PDF graphics | What you see in Didakt |
| --- | --- | --- |
| [Ghostty](https://ghostty.org/) | ✅ Full | Original PDF with images and figures |
| [Kitty](https://sw.kovidgoyal.net/kitty/) | ✅ Full | Original PDF with images and figures |
| [WezTerm](https://wezterm.org/) | ✅ Full | Original PDF with images and figures |
| [iTerm2](https://iterm2.com/) | ✅ Full | Original PDF with images and figures |
| [Alacritty](https://alacritty.org/) | ⚠️ Limited | Readable text without images |
| [GNOME Terminal](https://help.gnome.org/gnome-terminal/) | ⚠️ Limited | Readable text without images |
| [Apple Terminal](https://support.apple.com/guide/terminal/welcome/mac) | ⚠️ Limited | Readable text without images |
