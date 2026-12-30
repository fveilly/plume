import assert from "node:assert/strict";
import test from "node:test";
import { changesOf, manifest } from "../../../tools/update-manifest.mjs";

const changelog = "# Changelog\r\n\r\n## 0.2.0\r\n\r\n- Export to EPUB\r\n- Updates\r\n\r\n## 0.1.0 (first public version)\r\n\r\n- Editor\r\n";
const given = { version: "0.2.0", built: "0.2.0", installer: "Plume-0.2.0-x64-setup.exe", signature: "c2lnbmVk\n", changelog, date: new Date(0) };

test("the changes of one version are taken from the changelog", () => {
  assert.equal(changesOf(changelog, "0.2.0"), "- Export to EPUB\n- Updates");
  assert.equal(changesOf(changelog, "0.1.0"), "- Editor");
  for (const version of ["0.2", "0.3.0"]) assert.throws(() => changesOf(changelog, version), /says nothing/u);
});

test("the file names the installer of its own release and its signature", () => {
  assert.deepEqual(manifest(given), {
    version: "0.2.0", notes: "- Export to EPUB\n- Updates", pub_date: "1970-01-01T00:00:00.000Z",
    platforms: { "windows-x86_64": { signature: "c2lnbmVk", url: "https://github.com/fveilly/plume/releases/download/v0.2.0/Plume-0.2.0-x64-setup.exe" } },
  });
});

test("a release that no Plume could install is not made", () => {
  assert.throws(() => manifest({ ...given, built: "0.1.0" }), /tauri\.conf\.json says 0\.1\.0/u);
  assert.throws(() => manifest({ ...given, signature: "\n" }), /no signature/u);
});
