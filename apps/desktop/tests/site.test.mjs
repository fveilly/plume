import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { anchorOf, releaseOf, sitePages, SOURCES } from "../../../tools/site.mjs";

const files = {
  "docs/guide.md": "# Guide\n\n- [Write](#write)\n\n## Write\n\nSee [notes](#take-notes), [terms](terms.md#the-words) and [the code](../src/a.rs).\n\n### Take notes\n\n```sh\n# not a heading, [not a link](#nowhere)\n```\n\n## Read, then rest\n\nBack to [writing](#write).\n",
  "docs/terms.md": "# Terms\n\n## The words\n\nA **short** [text](https://example.org).\n",
};
const sources = [{ file: "docs/guide.md", group: "guide", split: true }, { file: "docs/terms.md", group: "about" }];
const page = (pages, name) => pages.find(page => page.name === name)?.text;

test("each part of the guide is a page, and its links follow", () => {
  const pages = sitePages(sources, file => files[file]);
  assert.deepEqual(pages.map(({ name }) => name), ["write.md", "read-then-rest.md", "terms.md"]);
  const write = page(pages, "write.md");
  assert.match(write, /\[notes\]\(@\/docs\/write\.md#take-notes\), \[terms\]\(@\/docs\/terms\.md#the-words\)/u);
  assert.match(write, /\[the code\]\(https:\/\/github\.com\/fveilly\/plume\/blob\/main\/src\/a\.rs\)/u);
  assert.match(write, /^## Take notes \{#take-notes\}$/mu);
  assert.match(write, /^# not a heading, \[not a link\]\(#nowhere\)$/mu);
  assert.match(page(pages, "read-then-rest.md"), /\[writing\]\(@\/docs\/write\.md\)/u);
  assert.match(page(pages, "terms.md"), /^description = "A short text\."$/mu);
});

test("a link that leads nowhere stops the site", () => {
  assert.throws(() => sitePages(sources, file => files[file].replace("#take-notes", "#take-note")), /links to #take-note/u);
});

test("the documents of Plume make a site, without changes that are not published", () => {
  const pages = sitePages(SOURCES, file => readFileSync(new URL(`../../../${file}`, import.meta.url), "utf8"));
  assert.equal(new Set(pages.map(({ name }) => name)).size, pages.length);
  assert.ok(page(pages, "first-steps.md"));
  assert.doesNotMatch(page(pages, "changelog.md"), /Unreleased/u);
  assert.equal(anchorOf("Bring a book in, take it out"), "bring-a-book-in-take-it-out");
});

test("the download buttons only lead to a release of Plume", async () => {
  const latest = url => ({ version: "1.2.3", platforms: { "windows-x86_64": { url } } });
  const url = "https://github.com/fveilly/plume/releases/download/v1.2.3/setup.exe";
  const release = { version: "1.2.3", url, megabytes: 15, linux: false, notes: "https://github.com/fveilly/plume/releases/tag/v1.2.3" };
  assert.deepEqual(await releaseOf(latest(url), async () => 14_595_141), release);
  const both = latest(url), linux = "https://github.com/fveilly/plume/releases/download/v1.2.3/plume.deb";
  both.platforms["linux-x86_64-deb"] = { url: linux };
  assert.deepEqual(await releaseOf(both, async file => file === url ? 14_595_141 : 17_200_000), { ...release, linux: { url: linux, megabytes: 17 } });
  await assert.rejects(releaseOf(latest("https://example.org/setup.exe"), async () => 1));
});
