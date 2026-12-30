# Licensing and provenance

Plume's own code and documentation are under the [Apache License, Version 2.0](../LICENSE). Contributions are accepted under the same terms.

## Name and logo

The licence covers the code, not the name or the logo. Do not present a modified version as the official Plume, and give a public fork its own name and icon. You may say that something is based on Plume or works with it.

The project is not related to other products that use the word "Plume".

The logo and the icons derived from it were made with an AI image tool for this project. No statement is made here about their copyright status. They are in [brand](../apps/desktop/frontend/brand), [icons](../apps/desktop/src-tauri/icons) and the favicons of the [frontend](../apps/desktop/frontend).

## Components of other people

[tools/third-party-notices.mjs](../tools/third-party-notices.mjs) writes the notices of every component compiled into the app, for the system it runs on. The Windows installer and the Linux package carry them. Procedural macros and packages that only help to build or test are left out. The script stops on a package without a licence text and on terms that are not in its list.

- Some packages are published without their licence text. The script supplies it from their repository or from another package with the same text, for that exact version.
- `option-ext` is under MPL-2.0 and used unchanged. The notices give the address of its source. `krilla` states that it includes a function of `resvg`, which was under MPL-2.0, and the notices say so.
- `self_cell` is taken under Apache-2.0. `webpki-roots` comes with the CDLA-Permissive-2.0 text.
- The WebView2 loader of Microsoft is linked into the app. The installer downloads Microsoft's bootstrapper when WebView2 is missing.
- The Linux package does not contain WebKitGTK, GTK or the other libraries of the system. It asks the package manager for them.
- [vendor/muda](../apps/desktop/src-tauri/vendor/muda) is a copy of the `muda` crate with one [change](../apps/desktop/src-tauri/vendor/muda/PLUME-PATCH.md), under its own MIT and Apache-2.0 licences.

The idea of an editorial council was inspired by [Azel Banks' Plume](https://github.com/azelbanks/plume), a separate project. No code was copied from it.

## Test material

The manuscripts, characters and records in [fixtures](../fixtures) and in the tests are made up for this project. Some of the texts and replies there were written by models. Do not add texts that belong to someone else, and never private manuscripts.

This page is an inventory, not legal advice.
