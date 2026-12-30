import test from "node:test";
import assert from "node:assert/strict";
import { cardTitle, describeChange, proposalCard, shownChanges, shownWhole } from "../frontend/proposal-card.mjs";

const change = (before, after, approved = false) => ({ approved, changes: [{ before, after }] });

test("a change counts words and names the first paragraph it touches", () => {
  const added = describeChange(change("Le garde se tut.", "Le garde se tut.\r\n\r\nLa pluie tomba enfin."));
  assert.deepEqual([added.added, added.removed, added.excerpt], [4, 0, "La pluie tomba enfin."]);
  const removed = describeChange(change("\uFEFF# Le quai\n\nRien ne bougeait.", "# Le quai"));
  assert.deepEqual([removed.added, removed.removed, removed.excerpt], [0, 3, "Rien ne bougeait."]);
  const reworded = describeChange(change("Maëlle attend.", "Lucie attend."));
  assert.deepEqual([reworded.added, reworded.removed], [1, 1]);
});

test("an applied proposal shows only the changes the author kept", () => {
  const groups = [change("Un.", "Deux.", true), change("Trois.", "Quatre.")];
  assert.equal(shownChanges(groups, "ready").changes.length, 2);
  const kept = shownChanges(groups, "applied");
  assert.deepEqual([kept.changes.length, kept.total], [1, 2]);
  assert.equal(cardTitle("applied", 1, 2), "1 proposal-of 2 proposal-applied-many");
  assert.equal(cardTitle("applied", 2, 2), "2 proposal-applied-many");
  assert.equal(cardTitle("ready", 1, 1), "1 proposal-ready-one");
  assert.equal(cardTitle("earlier", 3, 3), "proposal-earlier");
});

class NodeStub {
  constructor(tag, text, className) { Object.assign(this, { tag, className, children: text === undefined ? [] : [text], dataset: {}, style: {} }); }
  append(...children) { this.children.push(...children); }
  all(className) { return this.children.flatMap(child => child instanceof NodeStub ? [...(child.className?.split(" ").includes(className) ? [child] : []), ...child.all(className)] : []); }
}
const element = (tag, text, className) => new NodeStub(tag, text, className);
const draw = (count, state) => proposalCard({ element, button: (label, action, kind) => new NodeStub("button", label, kind),
  remember: (_key, className) => new NodeStub("details", undefined, className) },
{ groups: Array.from({ length: count }, (_, index) => change(`Phrase ${index}.`, `Phrase ${index} plus longue.`, true)), state, open() {} });

test("the card lists three changes and folds the others", () => {
  assert.equal(draw(3, "ready").all("proposal-more").length, 0);
  const card = draw(5, "ready");
  assert.equal(card.all("proposal-change").length, 5);
  assert.equal(card.all("proposal-more")[0].all("proposal-change").length, 2);
  assert.equal(card.all("proposal-folded").length, 0);
});

test("a proposal that was refused or replaced takes one line", () => {
  for (const state of ["rejected", "undone", "earlier"]) {
    const card = draw(2, state);
    assert.equal(card.children.length, 1);
    assert.equal(card.all("proposal-folded")[0].all("proposal-change").length, 2);
  }
});

test("only a short proposal is shown whole on its card", () => {
  const short = change("Un.", "Deux.");
  assert.equal(shownWhole([short, short, short]), true);
  assert.equal(shownWhole([short, short, short, short]), false);
  assert.equal(shownWhole([change("mot ".repeat(400), "")]), false);
});
