<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="apps/desktop/frontend/brand/plume-logo-dark.svg">
  <img src="apps/desktop/frontend/brand/plume-logo.svg" alt="Plume Narrative Studio" width="520">
</picture>

**A writing studio for novelists.**

[![Checks](https://github.com/fveilly/plume/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/fveilly/plume/actions/workflows/ci.yml)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache_2.0-blue)](LICENSE)
[![Windows 10 and 11](https://img.shields.io/badge/Windows-10_%7C_11-0078D4)](#install)
[![Rust 1.92 or later](https://img.shields.io/badge/Rust-1.92%2B-B7410E)](#build-from-the-source)

[Website](https://fveilly.github.io/plume) · [Install](#install) · [User guide](docs/user-guide.md) · [Privacy](docs/privacy.md) · [Contributing](CONTRIBUTING.md)

</div>

Plume Narrative Studio is a desktop app for writing novels and sagas. It keeps track of your characters, places and events, checks new scenes against what you already wrote, and can work with an AI model of your choice, or with none.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/assistant-dark.png">
  <img src="docs/images/assistant.png" alt="A scene on the left with a passage selected, and on the right the answer of the AI with a corrected version of the passage">
</picture>

*The author asks whether their new version of a passage is better. In it, Jeanne whispers in Soazig's right ear. The AI answers that Soazig has been deaf in that ear since chapter 2, and offers a corrected version.*

> [!WARNING]
> Plume is young (version 0.5). It is used on real books, but formats can still change. Keep a copy of your book elsewhere.

## What it does

- **Write.** A quiet page as wide as you like, with your chapters beside it, or nothing else in Focus. The text stays in plain Markdown files, and every saved version is kept. Spelling, repetitions and typography are checked on your computer.
- **Keep notes.** Write an idea from anywhere, or a doubt beside the sentence it is about, with the AI on or off. The notebook keeps them in folders, and has room for long texts. Notes are never part of the exported book, and the AI reads one only if you attach it.
- **Bring a book in, take it out.** Import Word, EPUB, PDF and Markdown. Export a volume or a whole saga to Word or EPUB.
- **Know your story.** The Story Bible opens on an overview of the book, and has a page for each character, place and object, and a timeline. Every fact leads to the sentence it comes from.
- **Get help, if you want it.** Ask about the book, have a passage rewritten, get a review, or check a chapter against the Story Bible. You see each change as a diff, and nothing enters your text before you accept it.
- **Choose the model.** A model server on your own computer, your ChatGPT plan, or the OpenAI API. AI is off until you turn it on.
- **Translate.** Work on a translation beside the source, with an approved glossary and checks.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/write-dark.png">
  <img src="docs/images/write.png" alt="The writing page, with the chapters of the book in a column on the left, and a small window to write a note beside the sentence it is about">
</picture>

*The writing page. The author leaves a note on a sentence: the key hidden in the flour comes out again in chapter 6. Plume has light and dark themes.*

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/notebook-dark.png">
  <img src="docs/images/notebook.png" alt="The notebook, with folders and tags on the left, a long note in the middle and its properties on the right">
</picture>

*The notebook, with ideas for the second volume.*

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/story-bible-dark.png">
  <img src="docs/images/story-bible.png" alt="The overview of the Story Bible, with a card for each main character and a row of marks for the chapters that name them">
</picture>

*The Story Bible opens on the whole book. The marks on each card show the chapters that name the character, and the last lines say who is in the chapter you are writing.*

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/story-page-dark.png">
  <img src="docs/images/story-page.png" alt="The Story Bible page of Phileas Fogg, with numbered sources and a fact sheet">
</picture>

*A character page of the Story Bible, written by the AI from the book. Each number leads to the sentence it comes from.*

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/timeline-dark.png">
  <img src="docs/images/timeline.png" alt="The timeline of a book, with one row for each character and one column for each chapter">
</picture>

*The timeline of the same book: who is where, chapter by chapter.*

## Install

**Windows 10 and 11.** Download the installer from the [releases](https://github.com/fveilly/plume/releases). It is not signed yet, so Windows shows "Windows protected your PC": click **More info**, then **Run anyway**. Each release gives the SHA-256 of its installer. Plume can then tell you about new versions, and installs one when you click.

**Linux (experimental).** Releases after 0.2.1 have a `.deb` package for Ubuntu 24.04, Debian 13, Linux Mint 22 and later, on x86-64. Nobody has used Plume there for real work yet, so keep a copy of your book. In the folder of the download:

```sh
sudo apt install ./Plume-Narrative-Studio-*-amd64.deb
```

**macOS.** The code builds and its tests run, but there is no package.

Then follow the [first steps](docs/user-guide.md#first-steps).

## Build from the source

You need [Rust](https://rustup.rs) 1.92 or later and the [prerequisites of Tauri](https://v2.tauri.app/start/prerequisites/).

```sh
git clone https://github.com/fveilly/plume.git
cd plume
cargo run --release --locked --manifest-path apps/desktop/src-tauri/Cargo.toml
```

To make the installer or the package, see [Releases](docs/releasing.md).

## Documentation

- [User guide](docs/user-guide.md): the desktop app
- [Privacy](docs/privacy.md): what leaves your computer
- [Command-line reference](docs/cli.md): the `plume` command and MCP servers
- [AI connections](docs/ai-connections.md): how Plume reaches each provider
- [Design notes](docs/design-notes.md): formats, rules and reasons, for developers

## Take part

Report a problem or suggest something in the [issues](https://github.com/fveilly/plume/issues). To change the code, read [CONTRIBUTING.md](CONTRIBUTING.md) first. For a security problem, see [SECURITY.md](SECURITY.md).

Do not post your unpublished text in an issue. **Help → Report a problem…** makes a report without it.

## Code signing policy

The [code signing policy](docs/code-signing.md) says who builds and approves the releases, and what a signature on them means. They are not signed for Windows yet.

## License

Plume's code and documentation are under the [Apache License 2.0](LICENSE). The name and the logo are not part of it. [Details and components of other people](docs/licensing.md)

Plume Narrative Studio is not related to other products named Plume.
