<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="apps/desktop/frontend/brand/plume-logo-dark.svg">
  <img src="apps/desktop/frontend/brand/plume-logo.svg" alt="Plume Narrative Studio" width="520">
</picture>

**A writing studio for novelists that keeps your book on your computer.**

[![Checks](https://github.com/fveilly/plume/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/fveilly/plume/actions/workflows/ci.yml)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache_2.0-blue)](LICENSE)
[![Windows 10 and 11](https://img.shields.io/badge/Windows-10_%7C_11-0078D4)](#install)
[![Rust 1.92 or later](https://img.shields.io/badge/Rust-1.92%2B-B7410E)](#build-from-the-source)

[Install](#install) · [User guide](docs/user-guide.md) · [Privacy](docs/privacy.md) · [Contributing](CONTRIBUTING.md)

</div>

Plume Narrative Studio is a desktop app for writing novels and sagas. It keeps track of your characters, places and events, checks new scenes against what you already wrote, and can work with an AI model of your choice, or with none.

![The editor, with the chapters on the left and a scene open](docs/images/editor.png)

> [!WARNING]
> This is a first public version (0.1). It is used on real books, but formats can still change. Keep a copy of your book elsewhere.

## What it does

- **Write.** Chapters and scenes in plain Markdown files, with every saved version kept. Spelling, repetitions and typography are checked on your computer.
- **Bring a book in, take it out.** Import Word, EPUB, PDF and Markdown. Export a volume or a whole saga to Word.
- **Know your story.** The Story Bible has a page for each character, place and object, and a timeline. Every fact leads to the sentence it comes from.
- **Get help, if you want it.** Ask about the book, have a passage rewritten, get a review, or check a chapter against the Story Bible. You see each change as a diff, and nothing enters your text before you accept it.
- **Choose the model.** A model server on your own computer, your ChatGPT plan, or the OpenAI API. AI is off until you turn it on.
- **Translate.** Work on a translation beside the source, with an approved glossary and checks.

The interface is in English, French and Spanish.

![The timeline of a book, with one row for each character](docs/images/timeline.png)

## Your text stays yours

Plume has no server, no account and no telemetry. A project is a folder that you can open without Plume. With a remote model, the passages it needs are sent to its provider, and only when you ask for something. [What is sent, and when](docs/privacy.md)

## Install

**Windows 10 and 11.** Download the installer from the [releases](https://github.com/fveilly/plume/releases). It is not signed yet, so Windows shows "Windows protected your PC": click **More info**, then **Run anyway**. Each release gives the SHA-256 of its installer. If the page has no installer yet, build Plume from the source.

**macOS and Linux.** The code builds and its tests run on both, but nobody has used the app there for real work yet. There is no package.

Then follow the [first steps](docs/user-guide.md#first-steps).

## Build from the source

You need [Rust](https://rustup.rs) 1.92 or later and the [prerequisites of Tauri](https://v2.tauri.app/start/prerequisites/).

```sh
git clone https://github.com/fveilly/plume.git
cd plume
cargo run --release --locked --manifest-path apps/desktop/src-tauri/Cargo.toml
```

To make the installer, see [Releases](docs/releasing.md).

## Documentation

- [User guide](docs/user-guide.md): the desktop app
- [Privacy](docs/privacy.md): what leaves your computer
- [Command-line reference](docs/cli.md): the `plume` command and MCP servers
- [AI connections](docs/ai-connections.md): how Plume reaches each provider
- [Design notes](docs/design-notes.md): formats, rules and reasons, for developers

## Take part

Report a problem or suggest something in the [issues](https://github.com/fveilly/plume/issues). To change the code, read [CONTRIBUTING.md](CONTRIBUTING.md) first. For a security problem, see [SECURITY.md](SECURITY.md).

Do not post your unpublished text in an issue. **Help → Report a problem…** makes a report without it.

## License

Plume's code and documentation are under the [Apache License 2.0](LICENSE). The name and the logo are not part of it. [Details and components of other people](docs/licensing.md)

Plume Narrative Studio is not related to other products named Plume.
