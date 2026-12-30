# Releases

## Make a release

1. Set the version in `Cargo.toml`, `apps/desktop/src-tauri/Cargo.toml` and `apps/desktop/src-tauri/tauri.conf.json`, run the checks so that both lock files follow, and complete the [changelog](../CHANGELOG.md).
2. Push a tag such as `v0.2.0`. The [release workflow](../.github/workflows/release.yml) builds the Windows installer, signs it with the update key, and puts it in a **draft** release with its SHA-256 and `latest.json`.
3. Install that file on a computer without Rust, open a project, then publish the draft with the release label **None**. From then on, each installed Plume that looks for a new version finds it, and the [website](../.github/workflows/site.yml) publishes itself again with the new download button.

Do not mark a release that authors should get as a pre-release: `latest.json` is read from the latest full release. Every full release needs that file.

## The update key

Plume installs an update only if it is signed with the update key. This key is free and has nothing to do with the code signing of Windows, below. Make it once, with a password:

```powershell
node target/installer-tools/node_modules/@tauri-apps/cli/tauri.js signer generate -w "$HOME\plume-update.key"
```

- `plume-update.key.pub` is public. Its content is the `pubkey` in `apps/desktop/src-tauri/tauri.conf.json`.
- `plume-update.key` is secret. In the settings of the GitHub repository, under **Secrets and variables → Actions**, save its content as `TAURI_SIGNING_PRIVATE_KEY` and its password as `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.
- Keep a copy of the key and of the password in a safe place, outside the repository. **If you lose them, no installed Plume can update again**: each author has to download the next version by hand. If someone else gets them, that person can sign a false update.

The workflow signs the installer in a step of its own, so the code of the libraries never runs with the key.

## Build the installer yourself

This needs Windows, Node.js and the Tauri command-line tool. The first run also downloads NSIS, which makes the installer.

```powershell
npm install --prefix target/installer-tools @tauri-apps/cli@2.13.1
powershell -ExecutionPolicy Bypass -File tools/build-installer.ps1
```

The installer is in `target/plume-release/release/bundle/nsis`. It installs for the current user, and carries Plume's licence and the [notices](licensing.md#components-of-other-people) of its components. Add `-Test` to build **Plume Test**, which has its own settings.

## Code signing

Installers are not signed yet. Windows therefore warns before it runs them, and the SHA-256 in the release is the only way to check a download. Even a signed installer can show the warning until enough people have downloaded it.

The plan is to ask the [SignPath Foundation](https://signpath.org), which signs open-source projects for free, in its own name. Its [conditions](https://signpath.org/terms) and Plume:

| Condition | State |
|---|---|
| Open-source licence, public repository, a release in the form to sign | Done |
| Built from the source by a public workflow on GitHub's computers | Done |
| A [code signing policy](code-signing.md), named on the home page and the download page | Done |
| Privacy statement, and a way to uninstall | Done |
| Product name and version in the app and the installer | Done |
| Multi-factor authentication for each member | To confirm before asking |
| Public signs that people use and trust the project | **Missing**: articles, discussions, downloads |

Ask with the [form](https://signpath.org/apply) once the last line has something to show.

After a yes, the release workflow changes. SignPath does not list NSIS among the installers it can open, so the app and the installer need one request each: sign the app, build the installer around it, sign the installer. A person approves both. The update key signs last, because a Windows signature changes the file.
