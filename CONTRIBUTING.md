# Contributing

Thank you for helping. For anything larger than a small fix, open an issue first, so that we agree on what to do before you spend time on it.

## Set up

You need [Rust](https://rustup.rs) 1.92 or later, the [prerequisites of Tauri](https://v2.tauri.app/start/prerequisites/) and [Node.js](https://nodejs.org) 24 for the interface tests. The interface itself has no build step and no packages.

```sh
cargo fetch --locked
cargo fetch --locked --manifest-path apps/desktop/src-tauri/Cargo.toml
cargo run --locked --offline --manifest-path apps/desktop/src-tauri/Cargo.toml
```

To open a project at once, add `-- <folder>`. To try the app, import the chapters of [fixtures/manuscript](fixtures/manuscript).

On Windows, `powershell -ExecutionPolicy Bypass -File tools/try.ps1 -Shortcut` puts **Plume (dev)** on the desktop. It builds the latest changes and opens the app, without an installer.

## Where things are

| Folder | Content |
|---|---|
| `apps/desktop/frontend` | The interface, in plain JavaScript modules, HTML and CSS |
| `apps/desktop/src-tauri` | The Tauri app: windows, menus, settings, commands |
| `crates/narrative-core` | Identities, hashes and text of a manuscript |
| `crates/narrative-project` | The project folder: chapters, versions, Story Bible, reviews |
| `crates/narrative-index` | The SQLite search index, which can always be rebuilt |
| `crates/narrative-context` | What goes in a request to a model, within a budget |
| `crates/narrative-providers` | Connections to local servers and OpenAI |
| `crates/narrative-workflows` | Requests that can be paused, resumed and counted |
| `crates/narrative-translation` | Translations, glossaries and their checks |
| `crates/narrative-editor` | What the desktop app does, without its windows |
| `crates/plume-cli` | The `plume` command and its MCP servers |
| `site` | The website, made with [Zola](https://www.getzola.org) from this folder and `docs` |
| `fixtures` | Made-up manuscripts and records for the tests |

[Design notes](docs/design-notes.md) explains the formats and the rules.

## Rules

- **The author's text is never lost.** Original bytes and earlier versions stay as they are. A change applies to one exact version, and is refused if the text has moved on.
- **The author decides.** A model proposes. Nothing enters the manuscript without a yes, and no model runs before the author asks.
- **Doubt is shown.** When two names or passages could match, Plume says so and does not guess.
- **Tests use made-up text.** Never add a private or copyrighted manuscript, a key, or a call to a real provider.
- **Money needs a separate yes.** Metered requests ask each time, and one kind of connection never replaces another by itself.
- Words of the interface go in `apps/desktop/frontend/locales`, in all three languages.
- A change to a saved format is described in the design notes.

## Change the website

The site shows the pages of `docs`, so edit them there. The welcome page has one text for each language, in `site/content`. To see the result, install [Zola](https://www.getzola.org/documentation/getting-started/installation/) 0.23, then:

```sh
node tools/site.mjs
cd site
zola serve
```

The script also asks GitHub for the latest release. A push to `main` publishes the site.

## Before a pull request

None of these needs a model, or the network once the dependencies are fetched.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline
node --test apps/desktop/tests/*.test.mjs
```

The desktop app is a separate package. Run the Cargo commands again with `--manifest-path apps/desktop/src-tauri/Cargo.toml` (without `--workspace` and `--all`).

Each format is a feature: `import-docx`, `import-epub`, `import-pdf`, `export-docx` and `export-epub`. All are on. To build without the others, name those you want:

```sh
cargo run --locked --offline --manifest-path apps/desktop/src-tauri/Cargo.toml --no-default-features --features import-docx,export-docx
```

Contributions are under the [Apache License 2.0](LICENSE), like the rest. If you used an AI tool, you are still responsible for what you send: read it, test it, and make sure that you may share it.
