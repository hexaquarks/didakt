<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/didakt-dark.svg" />
    <img width="600" alt="Didakt" src="docs/assets/didakt-light.svg" />
  </picture>
</h1>

<p align="center">
  <a href="https://github.com/hexaquarks/didakt/actions/workflows/tests.yml"><img alt="Tests" src="https://img.shields.io/github/actions/workflow/status/hexaquarks/didakt/tests.yml?branch=main&amp;label=tests" /></a>
  <a href="https://app.codecov.io/gh/hexaquarks/didakt"><img alt="Coverage" src="https://img.shields.io/codecov/c/github/hexaquarks/didakt/main" /></a>
  <a href="https://github.com/hexaquarks/didakt/releases/tag/v0.5.0"><img alt="Stable release" src="https://img.shields.io/badge/version-0.5.0-blue" /></a>
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-blue" /></a>
</p>

A terminal workspace for finding, reading and organizing research papers from multiple providers.

**[Visit web playground ↗](https://didakt.vercel.app/#playground)**

<p align="center">
  <img src="docs/assets/didakt-demo.png" width="1000" alt="Didakt showing black hole images from the M87 paper alongside an AI Chat explanation of Figure 4 with page citations." />
</p>

<details>
<summary>Watch a 30-second demo</summary>

https://github.com/user-attachments/assets/da90c47b-781a-4a9c-9338-b08377b881bf

</details>

## Features

- Search millions of papers from 10 providers across 26 research fields and 250 subfields.
- Explore trending papers on arXiv.
- Star subjects to see recent papers from all of them in your What’s new feed.
- Read saved PDFs offline, track your progress and organize papers into a reading queue and projects. Import a Zotero RDF library and export project bibliographies as RIS.
- Follow references and citing papers from the reader and see citation counts where available.
- Ask AI Chat about a paper and jump straight to cited pages.
- Write and export Markdown notes and project notebooks with optional Vim controls.
- Navigate Didakt’s main workflows with the keyboard or mouse.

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

### Homebrew (macOS and Linux)

Homebrew installs Didakt and its dependencies, including D-Bus on Linux.

```sh
brew install hexaquarks/tap/didakt
```

### Build with Cargo

For either a tagged release or a local checkout, install the stable Rust toolchain with
[rustup](https://rustup.rs/), which includes Cargo. You’ll also need the build tools for your platform.

- **Linux** requires C build tools, `pkg-config`, and the D-Bus and OpenSSL development headers.
  On Debian and Ubuntu, install `build-essential`, `pkg-config`, `libdbus-1-dev` and `libssl-dev`.
- **macOS** requires the Xcode Command Line Tools. Install them with `xcode-select --install`.
- **Windows** requires [Microsoft C++ Build Tools](https://learn.microsoft.com/en-us/cpp/overview/acquire-msvc)
  with the **Desktop development with C++** workload.

```sh
cargo install --locked --git https://github.com/hexaquarks/didakt --tag v0.5.0
```

### Run from source

To try the latest changes on `main` before the next release, install [Git](https://git-scm.com/install)
and follow the [Cargo build requirements](#build-with-cargo). Then clone and run Didakt.

```sh
git clone https://github.com/hexaquarks/didakt.git
cd didakt
cargo run --locked
```

To install Didakt from your checkout, run `cargo install --locked --path .`.

### Release binaries (macOS, Linux and Windows x64)

The [release archives](https://github.com/hexaquarks/didakt/releases/tag/v0.5.0) contain prebuilt executables.
On macOS and Linux, extract the archive and run `./didakt`.
On Windows x64, extract all of `didakt-x86_64-pc-windows-msvc.zip` and run `.\didakt.exe` in PowerShell.
Windows Smart App Control may block the unsigned executable.

If a Linux release binary reports a missing `libdbus-1.so.3`, install your D-Bus runtime package
(`libdbus-1-3` on Debian and Ubuntu). For the ARM64 release, install the OpenSSL 3 runtime libraries if
`libssl.so.3` or `libcrypto.so.3` is missing.

### PDF tools

Didakt uses MuPDF’s `mutool` to open PDFs. Homebrew installs `mupdf-tools` automatically.
The Windows release ZIP includes `mutool.exe`, which should stay beside `didakt.exe`.

If you install with Cargo, run from source, or use a standalone macOS or Linux archive, run
`mutool -v` to check whether you already have it. If it’s missing, install it with
`brew install mupdf-tools` on macOS or `sudo apt install mupdf-tools` on Debian and Ubuntu.

### Secure API key storage

On Linux, secure API key storage uses a Secret Service provider.
See the [installation guide](https://didakt.vercel.app/docs/#install) for more details.

## Terminal compatibility

| Terminal | Protocol | Support |
| --- | --- | --- |
| <img src="docs/assets/terminals/ghostty.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://ghostty.org/">Ghostty</a> | [Kitty Unicode placeholders](https://sw.kovidgoyal.net/kitty/graphics-protocol/#unicode-placeholders) | ✅ Built-in |
| <img src="docs/assets/terminals/kitty.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://sw.kovidgoyal.net/kitty/">Kitty</a> (≥ 0.28.0) | [Kitty Unicode placeholders](https://sw.kovidgoyal.net/kitty/graphics-protocol/#unicode-placeholders) | ✅ Built-in |
| <img src="docs/assets/terminals/wezterm.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://wezterm.org/">WezTerm</a> | [Inline images protocol](https://iterm2.com/documentation-images.html) | ✅ Built-in |
| <img src="docs/assets/terminals/iterm2.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://iterm2.com/">iTerm2</a> | [Inline images protocol](https://iterm2.com/documentation-images.html) | ✅ Built-in |
| <img src="docs/assets/terminals/windows-terminal.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://github.com/microsoft/terminal">Windows Terminal</a> (≥ 1.22.10352.0) | [Sixel graphics format](https://vt100.net/docs/vt3xx-gp/chapter14.html) | ✅ Built-in |
| <img src="docs/assets/terminals/rio.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://rioterm.com/">Rio</a> | [Kitty Unicode placeholders](https://sw.kovidgoyal.net/kitty/graphics-protocol/#unicode-placeholders) | ✅ Built-in |
| <img src="docs/assets/terminals/foot.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://codeberg.org/dnkl/foot">foot</a> | [Sixel graphics format](https://vt100.net/docs/vt3xx-gp/chapter14.html) | ✅ Built-in |
| <img src="docs/assets/terminals/mlterm.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://mlterm.sourceforge.net/">mlterm</a> | [Sixel graphics format](https://vt100.net/docs/vt3xx-gp/chapter14.html) | ✅ Built-in |
| <img src="docs/assets/terminals/konsole.png" width="16" height="16" align="absmiddle" alt="">&nbsp;<a href="https://apps.kde.org/konsole/">Konsole</a> | [Sixel graphics format](https://vt100.net/docs/vt3xx-gp/chapter14.html) | 🟠 Limited |
| Terminals without graphics support | Plain text | 🟡 Fallback |

Without graphics support, Didakt automatically falls back to searchable PDF text.
Graphics support may vary inside terminal multiplexers.
