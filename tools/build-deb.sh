#!/usr/bin/env bash
# Builds the Linux package of Plume in target/plume-release/release/bundle/deb.
# Needs the prerequisites of Tauri and its command-line tool:
#   npm install --prefix target/installer-tools @tauri-apps/cli@2.13.1
# "tools/build-deb.sh --test" builds "Plume Test", with its own settings folder.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
tauri=$root/target/installer-tools/node_modules/@tauri-apps/cli/tauri.js
[ -f "$tauri" ] || { echo "The Tauri command-line tool is missing: see the top of $0" >&2; exit 1; }

# Error messages carry the paths of the sources. Without this they would name the person who
# builds, as the home folder does.
flags=("--remap-path-prefix=$HOME=home" "--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo"
  "--remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=rustup" "--remap-path-prefix=$root=plume")
CARGO_ENCODED_RUSTFLAGS=$(IFS=$'\x1f'; echo "${flags[*]}")
export CARGO_ENCODED_RUSTFLAGS CARGO_TARGET_DIR=$root/target/plume-release

node tools/third-party-notices.mjs target/installer-tools/licences
node - "${1:-}" > target/installer-tools/config.json <<'JS'
const pages = ["third-party-notices.html", "rust-library-notices.html"];
const resources = Object.fromEntries(pages.map(page => [`../../../target/installer-tools/licences/${page}`, `licences/${page}`]));
const test = process.argv[2] === "--test" && { productName: "Plume Test", identifier: "io.github.fveilly.plume.test" };
console.log(JSON.stringify({ bundle: { resources }, ...test }));
JS
(cd apps/desktop && node "$tauri" build --ci --bundles deb --config "$root/target/installer-tools/config.json" -- --locked)

if grep -qaF "$HOME/" target/plume-release/release/plume-desktop; then
  echo "The app names the folder $HOME" >&2
  exit 1
fi
(cd target/plume-release/release/bundle/deb && sha256sum ./*.deb)
