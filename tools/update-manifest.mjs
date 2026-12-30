// Writes latest.json, which an installed Plume reads to learn that a newer version exists.
// node tools/update-manifest.mjs <version> <installer> <latest.json>, with the signature in <installer>.sig
import { readFileSync, writeFileSync } from "node:fs";
import { basename } from "node:path";
import { pathToFileURL } from "node:url";

/** The changes of a version, as the changelog lists them. */
export function changesOf(changelog, version) {
  const [, ...sections] = changelog.replaceAll("\r\n", "\n").split(/^## /mu);
  const section = sections.find(text => text.split(/\s/u, 1)[0] === version);
  const changes = section?.slice(section.indexOf("\n")).trim();
  if (!changes) throw new Error(`CHANGELOG.md says nothing of version ${version}`);
  return changes;
}

export function manifest({ version, built, installer, signature, changelog, date = new Date() }) {
  // An update is refused when its signature names another version than this file.
  if (version !== built) throw new Error(`The tag says version ${version}, and tauri.conf.json says ${built}`);
  if (!signature.trim()) throw new Error("The installer has no signature");
  return {
    version, notes: changesOf(changelog, version), pub_date: date.toISOString(),
    platforms: { "windows-x86_64": {
      signature: signature.trim(),
      url: `https://github.com/fveilly/plume/releases/download/v${version}/${encodeURIComponent(installer)}`,
    } },
  };
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const [version, installer, output] = process.argv.slice(2);
  const read = name => readFileSync(new URL(name, import.meta.url), "utf8");
  const settings = JSON.parse(read("../apps/desktop/src-tauri/tauri.conf.json"));
  if (!settings.plugins.updater.pubkey) throw new Error("tauri.conf.json has no public key for updates: see docs/releasing.md");
  writeFileSync(output, `${JSON.stringify(manifest({
    version, built: settings.version, installer: basename(installer),
    signature: readFileSync(`${installer}.sig`, "utf8"), changelog: read("../CHANGELOG.md"),
  }), null, 2)}\n`);
}
