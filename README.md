<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/didakt-dark.svg" />
    <img width="600" alt="Didakt" src="assets/didakt-light.svg" />
  </picture>
</h1>

<p align="center">
  <a href="https://github.com/hexaquarks/didakt/actions/workflows/tests.yml"><img alt="Tests" src="https://img.shields.io/github/actions/workflow/status/hexaquarks/didakt/tests.yml?branch=main&amp;label=tests" /></a>
  <a href="https://app.codecov.io/gh/hexaquarks/didakt"><img alt="Coverage" src="https://img.shields.io/codecov/c/github/hexaquarks/didakt/main" /></a>
  <a href="Cargo.toml"><img alt="Version" src="https://img.shields.io/badge/version-0.2.0-blue" /></a>
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-blue" /></a>
</p>

A terminal workspace for finding, reading and organizing research papers from multiple providers.

<p align="center">
  <img src="assets/didakt-demo.png" width="1000" alt="Didakt showing the reading queue, new editions, followed subjects and projects, three paper tabs, and a highlighted page of The Harness Effect beside a sample chat with PDF citations and an unsent question." />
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

| Provider | What you'll find |
| --- | --- |
| [arXiv](https://arxiv.org/) | Preprints in physics, math, computer science and related fields |
| [OpenAlex](https://openalex.org/) | Research papers across all disciplines |
| [Europe PMC](https://europepmc.org/) | Articles and preprints in medicine and the life sciences |
| [DOAJ](https://doaj.org/) | Articles from open access journals |
| [HAL](https://hal.science/) | Journal articles in the humanities, social sciences and STEM |
| [PsyArXiv](https://osf.io/preprints/psyarxiv) | Preprints in psychology and behavioral science |
| [OSTI](https://www.osti.gov/) | U.S. Department of Energy research papers and technical reports |
| [World Bank](https://www.worldbank.org/en/research/brief/world-bank-policy-research-working-papers) | Working papers on economics and international development |
| [eLife](https://elifesciences.org/) | Research articles in biology and medicine |
| [USGS](https://pubs.usgs.gov/) | Scientific reports on geology, water and the environment |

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
