import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { createPageWidth, pageWidths } from "../frontend/page-width.mjs";

function setup(entries = []) {
  const kept = new Map(entries);
  const styles = new Map();
  let changes = 0;
  const width = createPageWidth({
    root: { style: { setProperty: (name, value) => styles.set(name, value) } },
    storage: { getItem: key => kept.get(key) ?? null, setItem: (key, value) => kept.set(key, value) },
    changing: change => { changes += 1; change(); },
  });
  return { width, kept, styles, changes: () => changes };
}

test("the page and the page beside its preview keep a width each", () => {
  const { width, kept, styles, changes } = setup();
  assert.deepEqual([width.current("page"), width.current("split")], ["comfortable", "wide"]);
  assert.deepEqual([...styles], [["--page-measure", "44"], ["--split-measure", "52"]]);
  width.choose("page", "compact");
  assert.deepEqual([...kept], [["plume.page-text-width", "compact"]]);
  assert.deepEqual([...styles], [["--page-measure", "32"], ["--split-measure", "52"]]);
  // The width in use and an unknown one change nothing.
  width.choose("page", "compact");
  width.choose("page", "huge");
  width.choose("page", "toString");
  assert.equal(changes(), 1);
  assert.deepEqual([...setup(kept).styles], [["--page-measure", "32"], ["--split-measure", "52"]]);
});

test("a kept width that Plume does not know falls back", () => {
  for (const wrong of ["huge", "constructor", ""]) assert.equal(setup([["plume.page-text-width", wrong]]).width.current("page"), "comfortable");
});

test("the settings offer every width, and the styles start from the usual ones", () => {
  const html = readFileSync(new URL("../frontend/index.html", import.meta.url), "utf8");
  const css = readFileSync(new URL("../frontend/studio.css", import.meta.url), "utf8");
  for (const id of ["settings-page-width", "settings-split-width"]) {
    // A name would send the width to the settings file.
    const select = new RegExp(`<select id="${id}">(.*?)</select>`).exec(html)[1];
    assert.deepEqual([...select.matchAll(/value="([^"]+)"/g)].map(([, value]) => value), Object.keys(pageWidths));
  }
  assert.match(css, new RegExp(`var\\(--page-measure, ${pageWidths.comfortable}\\)`));
  assert.match(css, new RegExp(`var\\(--split-measure, ${pageWidths.wide}\\)`));
});
