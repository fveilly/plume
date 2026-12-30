import assert from "node:assert/strict";
import test from "node:test";
import { page, problems, terms } from "../../../tools/third-party-notices.mjs";

const item = (name, license, texts) => ({ name, version: "1.0.0", license, texts, link: `https://crates.io/crates/${name}/1.0.0` });

test("only terms that have been looked at are taken", () => {
  assert.equal(terms("(MIT OR Apache-2.0) AND Unicode-3.0"), "(MIT OR Apache-2.0) AND Unicode-3.0");
  assert.equal(terms("MIT/Apache-2.0"), "MIT/Apache-2.0");
  assert.equal(terms("Apache-2.0 OR GPL-2.0-only"), "Apache-2.0");
  assert.equal(terms("GPL-3.0-only"), null);
  assert.equal(terms(null), null);
});

test("a component without its licence text or with unknown terms stops the installer", () => {
  assert.deepEqual(problems([item("fine", "MIT", ["MIT"]), item("bare", "MIT", [" \n"]), item("strict", "GPL-3.0-only", ["GPL"])]),
    ["bare 1.0.0: no licence text", "strict 1.0.0: terms to look at: GPL-3.0-only"]);
});

test("a text shared by components appears once, and signs stay readable", () => {
  const html = page([item("one", "MIT", ["Copyright <me@example.org>\nPermission"]), item("two", "MPL-2.0", ["Copyright <me@example.org>\r\n  Permission", "Other"])]);
  assert.equal(html.split("<pre>").length - 1, 2);
  assert.match(html, /<p>one 1\.0\.0, two 1\.0\.0<\/p>/);
  assert.match(html, /&lt;me@example\.org&gt;/);
  assert.match(html, /Mozilla Public License 2\.0[\s\S]*<li><a href="https:\/\/crates\.io\/crates\/two\/1\.0\.0">/);
});
