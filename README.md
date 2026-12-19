<h1 align="center">
  <img width="600" alt="Didakt" src="assets/didakt.svg" />
</h1>

<p align="center">
  <a href="https://github.com/hexaquarks/didakt/actions/workflows/tests.yml"><img alt="Tests" src="https://img.shields.io/github/actions/workflow/status/hexaquarks/didakt/tests.yml?branch=main&amp;label=tests" /></a>
  <a href="https://app.codecov.io/gh/hexaquarks/didakt"><img alt="Coverage" src="https://img.shields.io/codecov/c/github/hexaquarks/didakt/main" /></a>
  <a href="Cargo.toml"><img alt="Version" src="https://img.shields.io/badge/version-0.2.0-blue" /></a>
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-blue" /></a>
</p>

A terminal workspace for finding, reading and organizing research papers from multiple providers.

<p align="center">
  <img src="assets/didakt-demo.png" width="1000" alt="Didakt showing followed subjects and projects, page one of The Harness Effect, and a sample chat comparing results with PDF citations." />
</p>

The screenshot shows a sample paper and a scripted chat with Open questions enabled.

## Features

- Search millions of papers across 26 research fields and 250 subfields.
- Explore trending papers on arXiv.
- Star subjects and combine them in a personalized What’s New feed.
- Read PDFs offline, track your progress and organize papers into queues and projects.
- Ask AI Chat about a paper and jump straight to cited pages.
- Write Markdown notes and project notebooks with optional Vim controls.

## Currently supported providers

- [arXiv](https://arxiv.org/)
- [OpenAlex](https://openalex.org/)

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
