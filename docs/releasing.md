# Releases

## Make a release

1. Set the version in `Cargo.toml`, `apps/desktop/src-tauri/Cargo.toml` and `apps/desktop/src-tauri/tauri.conf.json`, run the checks so that both lock files follow, and complete the [changelog](../CHANGELOG.md).
2. Push a tag such as `v0.1.0`. The [release workflow](../.github/workflows/release.yml) builds the Windows installer and puts it in a **draft** release with its SHA-256.
3. Install that file on a computer without Rust, open a project, then publish the draft.

## Build the installer yourself

This needs Windows, Node.js and the Tauri command-line tool. The first run also downloads NSIS, which makes the installer.

```powershell
npm install --prefix target/installer-tools @tauri-apps/cli@2.13.1
powershell -ExecutionPolicy Bypass -File tools/build-installer.ps1
```

The installer is in `target/plume-release/release/bundle/nsis`. It installs for the current user, and carries Plume's licence and the [notices](licensing.md#components-of-other-people) of its components. Add `-Test` to build **Plume Test**, which has its own settings.

## Code signing

Installers are not signed yet. Windows therefore warns before it runs them, and the SHA-256 in the release is the only way to check a download.

The plan is to ask the [SignPath Foundation](https://signpath.org), which signs open-source projects for free. It asks for a public repository under an open-source licence, builds made by a public workflow, and a published signing policy. Its certificate would name the foundation as the publisher. Even a signed installer can show the warning until enough people have downloaded it.
