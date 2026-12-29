<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/didakt-dark.svg" />
    <img width="600" alt="Didakt" src="docs/assets/didakt-light.svg" />
  </picture>
</h1>

<p align="center">
  <a href="https://github.com/hexaquarks/didakt/actions/workflows/tests.yml"><img alt="Tests" src="https://img.shields.io/github/actions/workflow/status/hexaquarks/didakt/tests.yml?branch=main&amp;label=tests" /></a>
  <a href="https://app.codecov.io/gh/hexaquarks/didakt"><img alt="Coverage" src="https://img.shields.io/codecov/c/github/hexaquarks/didakt/main" /></a>
  <a href="https://github.com/hexaquarks/didakt/releases/tag/v0.4.0"><img alt="Stable release" src="https://img.shields.io/badge/version-0.4.0-blue" /></a>
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-blue" /></a>
</p>

A terminal workspace for finding, reading and organizing research papers from multiple providers. Didakt supports both keyboard and mouse navigation across its main workflows.

**[Visit web playground ↗](https://didakt.vercel.app/#playground)**

<p align="center">
  <img src="docs/assets/didakt-demo.png" width="1000" alt="Didakt showing the reading queue, new editions, followed subjects and projects, three paper tabs, and a highlighted page of The Harness Effect beside a sample chat with PDF citations and an unsent question." />
</p>

The screenshot shows sample papers, a scripted chat, and sample weekly quota data.

## Features

- Search millions of papers from 10 providers across 26 research fields and 250 subfields.
- Explore trending papers on arXiv.
- Star subjects to see recent papers from all of them in your What’s new feed.
- Read saved PDFs offline, track your progress and organize papers into a reading queue and projects. Import a Zotero RDF library and export project bibliographies as RIS.
- Follow references and citing papers from the reader and see citation counts where available.
- Ask AI Chat about a paper and jump straight to cited pages.
- Write and export Markdown notes and project notebooks with optional Vim controls.

## Supported providers

| Provider | Papers covered |
| --- | --- |
| <img src="docs/assets/providers/openalex.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://openalex.org/">OpenAlex</a> | Research papers across all disciplines |
| <img src="docs/assets/providers/arxiv.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://arxiv.org/">arXiv</a> | Preprints in physics, math, computer science and other quantitative fields |
| <img src="docs/assets/providers/doaj.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://doaj.org/">DOAJ</a> | Open access journal articles across all disciplines |
| <img src="docs/assets/providers/hal.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://hal.science/">HAL</a> | Journal articles across the sciences and humanities |
| <img src="docs/assets/providers/osti.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://www.osti.gov/">OSTI</a> | Papers and technical reports on energy research |
| <img src="docs/assets/providers/usgs.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://pubs.usgs.gov/">USGS</a> | Scientific reports on geology, water and ecosystems |
| <img src="docs/assets/providers/europe-pmc.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://europepmc.org/">Europe PMC</a> | Articles and preprints in medicine and life sciences |
| <img src="docs/assets/providers/elife.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://elifesciences.org/">eLife</a> | Research articles in biology and medicine |
| <img src="docs/assets/providers/psyarxiv.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://www.psyarxiv.org/">PsyArXiv</a> | Preprints in psychology and behavioral science |
| <img src="docs/assets/providers/world-bank.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://www.worldbank.org/en/research/brief/world-bank-policy-research-working-papers">World Bank</a> | Policy Research Working Papers on economics and development |

## Install

**Homebrew**

```sh
brew install hexaquarks/tap/didakt
```

**Prebuilt binaries**

[Download Didakt for macOS or Linux from GitHub Releases](https://github.com/hexaquarks/didakt/releases/latest). Choose the archive for your processor, extract it and run `./didakt`.

**Cargo**

Install the stable v0.4.0 release with Rust and Cargo.

```sh
cargo install --locked --git https://github.com/hexaquarks/didakt --tag v0.4.0
```

To build from source, run this from the repository root. This installs the checked-out revision, which may include unreleased changes on `main`.

```sh
cargo install --locked --path .
```

> [!IMPORTANT]
> PDF reading requires MuPDF’s `mutool` on your PATH (`mupdf-tools` in Homebrew).
> Linux requires the D-Bus runtime (`libdbus-1`). Building with Cargo on Linux also requires `pkg-config` and the D-Bus development headers.
> In v0.4.0, saving API keys on Linux requires a Secret Service provider on the session bus.

## Terminal compatibility

> [!NOTE]
> The table describes terminals running Didakt directly. Graphics support can differ inside a terminal multiplexer.
> Didakt works best with terminal graphics, but they’re optional. Without them, you can read and search the PDF’s text or choose **Open in PDF viewer** for figures and scans.
> If a paper has no accessible PDF, you can still read its abstract when available.

| Terminal | PDF graphics | What you see in Didakt |
| --- | --- | --- |
| <img src="docs/assets/terminals/ghostty.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://ghostty.org/">Ghostty</a> | ✅ Full | Original PDF with images and figures |
| <img src="docs/assets/terminals/kitty.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://sw.kovidgoyal.net/kitty/">Kitty</a> | ✅ Full | Original PDF with images and figures |
| <img src="docs/assets/terminals/wezterm.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://wezterm.org/">WezTerm</a> | ✅ Full | Original PDF with images and figures |
| <img src="docs/assets/terminals/iterm2.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://iterm2.com/">iTerm2</a> | ✅ Full | Original PDF with images and figures |
| <img src="docs/assets/terminals/alacritty.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://alacritty.org/">Alacritty</a> | ⚠️ Limited | Readable text without images |
| <img src="docs/assets/terminals/gnome-terminal.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://help.gnome.org/gnome-terminal/">GNOME Terminal</a> | ⚠️ Limited | Readable text without images |
| <img src="docs/assets/terminals/apple-terminal.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://support.apple.com/guide/terminal/welcome/mac">Apple Terminal</a> | ⚠️ Limited | Readable text without images |
