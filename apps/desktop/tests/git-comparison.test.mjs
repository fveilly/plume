import assert from "node:assert/strict";
import test from "node:test";
import { defaultCommitMessage, gitComparisons, gitDiffSide } from "../frontend/git-comparison.mjs";
import { compactDiff } from "../frontend/git-diff-preview.mjs";
import { localize } from "../frontend/localization.mjs";

test("the hover diff keeps exact line numbers and one line of context per change", () => {
  const before = Array.from({ length: 14 }, (_, index) => `Line ${index + 1}`);
  const after = before.slice();
  after[3] = "First edit";
  after.splice(10, 0, "New line");
  const { visible, truncated } = compactDiff(before.join("\n"), after.join("\n"));
  assert.equal(truncated, false);
  assert.deepEqual(visible.map(({ row, gap }) => [row.before?.number, row.after?.number, gap]), [
    [3, 3, false], [4, 4, false], [5, 5, false],
    [10, 10, true], [undefined, 11, false], [11, 12, false],
  ]);
  assert.deepEqual(compactDiff("same\r\ntext", "same\ntext").visible, []);
  const longDiff = compactDiff(null, Array.from({ length: 60 }, () => "New").join("\n"));
  assert.equal(longDiff.visible.length, 24);
  assert.equal(longDiff.truncated, true);
});

test("the commit form has a useful default without an AI response", () => {
  localize({ locale: "fr", messages: { "git-update-chapter": "Mettre à jour", "git-update-chapters": "Mettre à jour %count% chapitres" } },
    { documentElement: {}, querySelectorAll: () => [] });
  assert.equal(defaultCommitMessage([]), "");
  assert.equal(defaultCommitMessage([{ file_name: "Écluse.md" }]), "Mettre à jour Écluse");
  assert.equal(defaultCommitMessage([{ file_name: "Écluse.md" }, { file_name: "Signal.md" }]), "Mettre à jour 2 chapitres");
});

test("staged changes and newer edits on disk keep separate baselines", () => {
  const sections = gitComparisons({ committed: "Before", staged: "Staged", disk: "Disk" });
  assert.deepEqual(sections, [
    ["git-staged", "git-committed", "git-index", "Before", "Staged"],
    ["git-unstaged", "git-index", "git-on-disk", "Staged", "Disk"],
  ]);
});

test("one-sided changes use a single column, including an empty added file", () => {
  assert.equal(gitDiffSide(null, "New"), "new");
  assert.equal(gitDiffSide("Old", null), "old");
  assert.equal(gitDiffSide("", "New"), undefined);
  assert.equal(gitDiffSide("Old", ""), undefined);
  assert.deepEqual(gitComparisons({ committed: null, staged: null, disk: "" }), [
    ["git-unstaged", "git-index", "git-on-disk", null, ""],
  ]);
});

test("new chapters, deleted chapters and conflicts keep the right text sides", () => {
  assert.deepEqual(gitComparisons({ committed: null, staged: null, disk: "New" }), [
    ["git-unstaged", "git-index", "git-on-disk", null, "New"],
  ]);
  assert.deepEqual(gitComparisons({ committed: "Old", staged: "Old", disk: null }), [
    ["git-unstaged", "git-index", "git-on-disk", "Old", null],
  ]);
  assert.deepEqual(gitComparisons({ committed: "Old", conflicted: true, disk: "Conflict" }), [
    ["git-conflicted", "git-committed", "git-on-disk", "Old", "Conflict"],
  ]);
});
