import assert from "node:assert/strict";
import test from "node:test";
import { alignDiffLines, rebaseRewritePassage, refinesProposal, regenerateInstruction, remarkInstruction, rewriteDiff, rewritePassageForView, rewriteShortcutAttaches, rewriteSpans, wordDiff } from "../frontend/rewrite.mjs";

test("a council finding is sent as the remark to address, after the author's own words", () => {
  assert.equal(remarkInstruction("", "Trop lent."), "Revise this passage to address this editorial finding: Trop lent.");
  assert.equal(remarkInstruction("Garde la fin.", "Trop lent."), "Garde la fin.\n\nEditorial finding to address: Trop lent.");
});

test("plain words adjust the open proposal; commands, a new passage or an applied proposal go to the chat", () => {
  const open = { proposal: { changes: [[]] }, accepted: null, passage: null };
  assert.equal(refinesProposal("Garde « replia ».", open), true);
  assert.equal(refinesProposal("/ask Pourquoi ?", open), false);
  assert.equal(refinesProposal("", open), false);
  assert.equal(refinesProposal("Plus sec.", { ...open, passage: {} }), false);
  assert.equal(refinesProposal("Plus sec.", { ...open, accepted: {} }), false);
  assert.equal(refinesProposal("Plus sec.", { ...open, proposal: { changes: [] } }), false);
  assert.equal(refinesProposal("Plus sec.", { ...open, proposal: null }), false);
  assert.equal(refinesProposal("Et comme ça ?", { ...open, version: "Votre version" }), false);
});

test("a new version restarts from the first request with the author's comment and the version not kept", () => {
  const plain = regenerateInstruction("Plus sec.", "", "");
  assert.ok(plain.startsWith("Plus sec.\n\nWrite a new version from the original text."));
  assert.ok(!plain.includes("comment") && !plain.includes("do differently"));
  const commented = regenerateInstruction("Plus sec.", "Garde « replia ».", "Le garde plia.");
  assert.ok(commented.includes("comment on the earlier version: Garde « replia »."));
  assert.ok(commented.endsWith("to do differently:\nLe garde plia."));
  assert.ok(!regenerateInstruction("Plus sec.", "", "x".repeat(1501)).includes("xxx"));
});

test("distant blank line changes leave a long manuscript aligned", () => {
  const before = Array.from({ length: 700 }, (_, i) => [`Paragraphe ${i}.`, ""]).flat();
  const after = before.slice();
  after.splice(19, 0, "");
  after.splice(1200, 1);
  const rows = alignDiffLines(before, after);
  assert.deepEqual(rows.filter(row => !row.same).map(({ before, after }) => [before?.text, after?.text]), [
    [undefined, ""], ["", undefined],
  ]);
  assert.deepEqual(rows.flatMap(row => row.before ? [row.before.text] : []), before);
  assert.deepEqual(rows.flatMap(row => row.after ? [row.after.text] : []), after);
});

test("a reworded line stands beside its new wording, whatever is added before it", () => {
  const before = ["— Cache-la, dit-elle. Ne dis à personne que tu l’as.", "", "Soazig regarda autour d’elle, souleva le couvercle de la huche et enfonça la clé dans la farine."];
  const after = ["Jeanne se pencha à l’oreille gauche de Soazig.", "", "— Cache-la, souffla-t-elle. Ne dis à personne que tu l’as.", "", "Soazig hocha la tête et enfonça la clé dans la farine."];
  const rows = alignDiffLines(before, after);
  assert.deepEqual(rows.map(row => [row.before?.text, row.after?.text]), [
    [undefined, after[0]], [undefined, ""], [before[0], after[2]], ["", ""], [before[2], after[4]],
  ]);
  assert.deepEqual(rows.map(row => [row.before?.number, row.after?.number]), [[undefined, 1], [undefined, 2], [1, 3], [2, 4], [3, 5]]);
  // Lines that are repeated keep their order, and one replaced whole keeps its place.
  assert.deepEqual(alignDiffLines(["Oui.", "Oui.", "Non."], ["Oui.", "Peut-être bien."]).map(row => [row.before?.text, row.after?.text, row.same]),
    [["Oui.", "Oui.", true], ["Oui.", "Peut-être bien.", false], ["Non.", undefined, false]]);
});

test("the chat shortcut attaches a new selection and toggles for the same passage or an empty selection", () => {
  const source = "Train. Train.";
  const first = { source, range: { start: 0, end: 6 }, text: "Train." };
  const second = { ...first, range: { start: 7, end: 13 } };
  const caret = { source, range: { start: 0, end: 0 }, insert: true };

  assert.equal(rewriteShortcutAttaches(false, first, first), true);
  assert.equal(rewriteShortcutAttaches(true, null, first), true);
  assert.equal(rewriteShortcutAttaches(true, caret, first), true);
  assert.equal(rewriteShortcutAttaches(true, first, second), true);
  assert.equal(rewriteShortcutAttaches(true, first, { ...first }), false);
  assert.equal(rewriteShortcutAttaches(true, first, null), false);
});

test("an attached passage survives edits before and after it and detaches when its text changes", () => {
  const prefix = "🐱\nMaëlle ";
  const text = "attend.";
  const source = `\uFEFF🐱\r\nMaëlle ${text}\r\nElle lit.`;
  const passage = { source, range: { start: prefix.length, end: prefix.length + text.length }, text };
  const appended = `${source}\r\nIl fait froid.`;
  const first = rebaseRewritePassage(passage, appended);
  assert.deepEqual(first, { ...passage, source: appended });
  const inserted = appended.replace("Maëlle", "Madame Maëlle");
  const second = rebaseRewritePassage(first, inserted);
  assert.deepEqual(second.range, { start: prefix.length + 7, end: prefix.length + text.length + 7 });
  assert.equal(rebaseRewritePassage(second, inserted.replace("attend", "relit")), null);
});

test("native edit coordinates distinguish identical occurrences without guessing an external change", () => {
  const source = "train train";
  const first = { source, range: { start: 0, end: 5 }, text: "train" };
  const second = { ...first, range: { start: 6, end: 11 } };
  assert.equal(rebaseRewritePassage(first, "train"), null);
  assert.equal(rebaseRewritePassage(second, "train"), null);
  const edit = { start: 0, end: 6, type: "deleteByCut" };
  assert.equal(rebaseRewritePassage(first, "train", edit), null);
  assert.deepEqual(rebaseRewritePassage(second, "train", edit).range, { start: 0, end: 5 });
});

test("an insertion follows edits within its view, and a view change only carries a visible exact selection", () => {
  const intro = "\uFEFF🐱\r\n***\r\n";
  const scene = "Maëlle attend.\r\n";
  const source = intro + scene;
  const binding = { document_id: "book", revision_id: "a", revision_sha256: "exact" };
  const chapter = { binding, source, chapterText: source };
  const view = { ...chapter, source: scene, sceneRange: { start: Buffer.byteLength(intro), end: Buffer.byteLength(source) } };
  const text = "attend.";
  const start = "🐱\n***\nMaëlle ".length;
  const selection = { source, text, range: { start, end: start + text.length } };
  const narrowed = rewritePassageForView(selection, chapter, view);
  assert.deepEqual(narrowed.range, { start: 7, end: 14 });
  assert.deepEqual(rewritePassageForView(narrowed, view, chapter), selection);
  assert.equal(rewritePassageForView(selection, chapter, { ...view, binding: { ...binding, revision_id: "b" } }), null);
  const insertion = { source: scene, insert: true, range: { start: 7, end: 7 } };
  assert.equal(rewritePassageForView(insertion, view, chapter), null);
  assert.deepEqual(rebaseRewritePassage(insertion, `Mme ${scene}`), {
    ...insertion, source: `Mme ${scene}`, range: { start: 11, end: 11 }, excerpt: { before: "Mme Maëlle ", after: "attend." },
  });
  assert.equal(rebaseRewritePassage(insertion, "Maëlle."), null);
});

test("the inline diff locates exact UTF-8 ranges inside the open chapter or scene", () => {
  const prefix = "\uFEFF# Quai\r\n\r\n😀\r\n\r\n***\r\n";
  const scene = "\r\nMaëlle lit.\r\n\r\nMaëlle lit.\n";
  const offset = Buffer.byteLength(prefix);
  const last = Buffer.byteLength(scene.slice(0, scene.lastIndexOf("Maëlle")));
  const before = "Maëlle lit.";
  const hunk = { byte_range: { start: offset + last, end: offset + last + Buffer.byteLength(before) },
    before, after: "Maëlle écrit." };
  assert.deepEqual(rewriteSpans(scene, offset, [[hunk]]), ["\nMaëlle lit.\n\n", { ...hunk, index: 0 }, "\n"]);
  const chapter = rewriteSpans(prefix + scene, 0, [[hunk]]);
  assert.equal(chapter[0], "# Quai\n\n😀\n\n***\n\nMaëlle lit.\n\n");
  assert.throws(() => rewriteSpans(scene.replace("Maëlle", "Zoé"), offset, [[hunk]]));
});

test("one word diff reconstructs the original and the proposed text", () => {
  const original = "Maëlle attend.\r\nJules lit.";
  const proposal = "Maëlle écrit.\nJules lit la lettre.";
  const parts = wordDiff(original, proposal);
  const side = omit => parts.filter(part => part.kind !== omit).map(part => part.text).join("");
  assert.equal(side("ins"), original.replace("\r\n", "\n"));
  assert.equal(side("del"), proposal);
  assert.deepEqual(parts.filter(part => part.kind === "del"), [{ kind: "del", text: "attend" }]);
});

test("the comparison aligns unchanged context across added and removed lines", () => {
  const source = "Opening\nMaëlle lit.\nJules part.\nConclusion\n";
  const hunk = (before, after) => {
    const start = Buffer.byteLength(source.slice(0, source.indexOf(before)));
    return { before, after, byte_range: { start, end: start + Buffer.byteLength(before) } };
  };
  const blocks = rewriteDiff(source, 0, [
    [hunk("Maëlle lit.", "Maëlle lit.\nLa pluie tombe.")],
    [hunk("Jules part.", "")],
  ]);
  assert.deepEqual(blocks.map(block => block.groups), [[], [0], [1], []]);
  assert.deepEqual(blocks[1].rows[1], { before: null, after: { number: 3, text: "La pluie tombe." }, same: false });
  assert.equal(blocks[2].rows[0].before.number, 3);
  assert.equal(blocks[2].rows[0].after.number, 4);
  assert.deepEqual(blocks[3].rows[0], {
    before: { number: 4, text: "Conclusion" }, after: { number: 5, text: "Conclusion" }, same: true,
  });
});

test("edits on the same line share aligned rows and keep separate groups", () => {
  const source = "Jules prend le ferry.";
  const blocks = rewriteDiff(source, 0, [
    [{ before: "Jules", after: "Mara", byte_range: { start: 0, end: 5 } }],
    [{ before: "prend", after: "attend", byte_range: { start: 6, end: 11 } }],
  ]);
  assert.equal(blocks.length, 1);
  assert.deepEqual(blocks[0].groups, [0, 1]);
  assert.deepEqual(blocks[0].rows[0], {
    before: { number: 1, text: source },
    after: { number: 1, text: "Mara attend le ferry." },
    same: false,
  });
});

test("a caret proposal inserts at an exact UTF-8 boundary without removing source text", () => {
  const source = "\uFEFFMaëlle 💡 attend.\r\n";
  const caret = Buffer.byteLength("\uFEFFMaëlle 💡");
  const edit = { before: "", after: " regarde puis", byte_range: { start: caret, end: caret } };
  const [block] = rewriteDiff(source, 0, [[edit]]);
  assert.deepEqual(block.groups, [0]);
  assert.deepEqual(block.rows[0], {
    before: { number: 1, text: "Maëlle 💡 attend." },
    after: { number: 1, text: "Maëlle 💡 regarde puis attend." },
    same: false,
  });
  assert.throws(() => rewriteDiff(source, 0, [[{ ...edit, byte_range: { start: caret - 1, end: caret - 1 } }]]));
  assert.deepEqual(rewriteDiff("", 0, [[{ ...edit, byte_range: { start: 0, end: 0 } }]])[0].rows[0], {
    before: null, after: { number: 1, text: edit.after }, same: false,
  });
});

test("a corrected draft shows every change to the manuscript, not only its correction", () => {
  const saved = "— Cache-la, dit-elle. Ne dis à personne que tu l’as.\r\n\r\nSoazig regarda autour d’elle, souleva le couvercle de la huche et enfonça la clé dans la farine.";
  const draft = "Jeanne se pencha à l’oreille droite de Soazig.\r\n\r\n— Cache-la, souffla-t-elle. Ne dis à personne que tu l’as.\r\n\r\nSoazig hocha la tête et enfonça la clé dans la farine.";
  const corrected = draft.replace("droite", "gauche");
  const shown = (before, after) => {
    const source = `\uFEFF# La farine\r\n\r\n${before}\r\n\r\nFin.\r\n`;
    const start = Buffer.byteLength(source.slice(0, source.indexOf(before)));
    const rows = rewriteDiff(source, 0, [[{ before, after, byte_range: { start, end: start + Buffer.byteLength(before) } }]]).flatMap(block => block.rows);
    const side = name => rows.filter(row => !row.same && row[name]).map(row => row[name].text).join("\n");
    return [side("before"), side("after")];
  };
  const [removed, added] = shown(saved, corrected);
  assert.ok(removed.includes("souleva le couvercle") && removed.includes("dit-elle"));
  assert.ok(added.includes("oreille gauche") && added.includes("souffla-t-elle") && added.includes("hocha la tête"));
  assert.deepEqual(shown(draft, corrected), ["Jeanne se pencha à l’oreille droite de Soazig.", "Jeanne se pencha à l’oreille gauche de Soazig."]);
});
