import test from "node:test";
import assert from "node:assert/strict";
import { opinionCard, shownVersions } from "../frontend/opinion-card.mjs";

const version = (kind, text) => ({ kind, text, note: "" });

test("a corrected version stands for the author's, whose exact words stay one click away", () => {
  const { shown, asWritten } = shownVersions([version("corrected", "Il se tut."), version("other", "Il fit silence."), version("yours", "Il se tue.")]);
  assert.deepEqual(shown.map(({ index, title }) => [index, title]), [[0, "opinion-version-corrected"], [1, "opinion-version-other"]]);
  assert.equal(asWritten.index, 2);
});

test("a version without a mistake is shown once, and several others are numbered", () => {
  const { shown, asWritten } = shownVersions([version("yours", "Un."), version("other", "Deux."), version("other", "Trois.")]);
  assert.equal(asWritten, undefined);
  assert.deepEqual(shown.map(({ title }) => title), ["opinion-version-yours", "opinion-version-other 1", "opinion-version-other 2"]);
});

const element = (tag, text, className) => ({ tag, text, className, dataset: {}, children: [], setAttribute() {}, append(...nodes) { this.children.push(...nodes); } });
const within = nodes => nodes.flatMap(node => [node, ...within(node.children ?? [])]);

test("the correction is named as one of the author's draft, apart from the changes to the manuscript", () => {
  const draft = "Jeanne se pencha à l’oreille droite de Soazig.\n\n— Cache-la, souffla-t-elle.";
  const versions = [version("corrected", draft.replace("droite", "gauche")), version("yours", draft), version("other", "Trois.")];
  const draw = statusOf => within(opinionCard(element, { opinion: { opinion: "Un avis.", gains: [], losses: [], conflicts: [], versions }, statusOf,
    preview: ({ kind }) => [element("button", kind)], tools: () => [] }));
  const nodes = draw(() => undefined);
  assert.equal(nodes.filter(node => node.className === "opinion-compared").length, 1);
  assert.deepEqual(nodes.filter(node => ["del", "ins"].includes(node.tag)).map(node => node.text), ["droite", "gauche"]);
  assert.deepEqual(nodes.filter(node => node.tag === "button").map(node => node.text), ["yours", "corrected", "other"]);
  // A refused version can be looked at again, an applied one cannot.
  const settled = draw(index => ["rejected", "applied"][index]);
  assert.deepEqual(settled.filter(node => node.className === "opinion-status").map(node => node.text), ["opinion-as-written-applied", "opinion-rejected"]);
  assert.deepEqual(settled.filter(node => node.tag === "button").map(node => node.text), ["corrected", "other"]);
});
