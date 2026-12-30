import assert from "node:assert/strict";
import test from "node:test";
import { changesOf, manifest } from "../../../tools/update-manifest.mjs";

const changelog = "# Changelog\r\n\r\n## 0.2.0\r\n\r\n- Export to EPUB\r\n- Updates\r\n\r\n## 0.1.0 (first public version)\r\n\r\n- Editor\r\n";
const signedBy = (key, letters = "ED") => Buffer.from(`untrusted comment: test\n${Buffer.from(`${letters}${key}the rest`).toString("base64")}\n`).toString("base64");
const given = { version: "0.2.0", built: "0.2.0", installers: [["Plume-0.2.0-x64-setup.exe", `${signedBy("key-0001")}\n`]], pubkey: signedBy("key-0001", "Ed"), changelog, date: new Date(0) };

test("the changes of one version are taken from the changelog", () => {
  assert.equal(changesOf(changelog, "0.2.0"), "- Export to EPUB\n- Updates");
  assert.equal(changesOf(changelog, "0.1.0"), "- Editor");
  for (const version of ["0.2", "0.3.0"]) assert.throws(() => changesOf(changelog, version), /says nothing/u);
});

test("the file names the installer of its own release and its signature", () => {
  assert.deepEqual(manifest(given), {
    version: "0.2.0", notes: "- Export to EPUB\n- Updates", pub_date: "1970-01-01T00:00:00.000Z",
    platforms: { "windows-x86_64": { signature: signedBy("key-0001"), url: "https://github.com/fveilly/plume/releases/download/v0.2.0/Plume-0.2.0-x64-setup.exe" } },
  });
});

test("the package for Linux stands beside the installer for Windows", () => {
  const { platforms } = manifest({ ...given, installers: [["Plume-0.2.0-amd64.deb", signedBy("key-0001")], ...given.installers] });
  assert.deepEqual(Object.keys(platforms).sort(), ["linux-x86_64-deb", "windows-x86_64"]);
  assert.equal(platforms["linux-x86_64-deb"].url, "https://github.com/fveilly/plume/releases/download/v0.2.0/Plume-0.2.0-amd64.deb");
});

test("a release that no Plume could install is not made", () => {
  assert.throws(() => manifest({ ...given, installers: [["Plume.rpm", signedBy("key-0001")]] }), /No Plume installs/u);
  assert.throws(() => manifest({ ...given, installers: [["Plume.deb", signedBy("key-0001")]] }), /for Windows is missing/u);
  assert.throws(() => manifest({ ...given, built: "0.1.0" }), /tauri\.conf\.json says 0\.1\.0/u);
  assert.throws(() => manifest({ ...given, installers: [["Plume.exe", "\n"]] }), /no signature/u);
  assert.throws(() => manifest({ ...given, installers: [["Plume.exe", signedBy("key-0002")]] }), /not the key/u);
});
