import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { aboutChoices, besidePassage, nearGroups, notebookMarkdown, sentenceAt, shownSpans, trimmedRange } from "../frontend/notebook.mjs";
import { folded, listNotes, noteDocument, noteDraft, noteWords, shownWords } from "../frontend/note-parts.mjs";
import { marksByLine, nextNote } from "../frontend/note-marks.mjs";

let made = 0;
const note = (body, extra = {}) => ({
  id: String(++made).padStart(3, "0"), created_at_unix_ms: made, title: null, body, kind: "idea", state: "open", reveal: false,
  ai: "on_request", scope: { kind: "free" }, place: { state: "here" }, ...extra,
});
const passage = (document_id, quote) => ({ kind: "passage", anchor: { saved: { document_id }, quote } });
const bodies = notes => notes.map(({ body }) => body);

test("the first line names a note without a title, and nothing of its text is hidden", () => {
  assert.deepEqual(noteWords({ body: "\n## Le *bouton*\n\nIl est bleu.\n" }), { title: "Le bouton", rest: "Il est bleu.", isCut: false });
  assert.deepEqual(noteWords({ body: "Vérifier" }), { title: "Vérifier", rest: "", isCut: false });
  assert.deepEqual(noteWords({ title: "Le bouton", body: "Il est bleu." }), { title: "Le bouton", rest: "Il est bleu.", isCut: false });
  assert.deepEqual(noteWords({ body: "- \nla suite" }), { title: "-", rest: "la suite", isCut: false });
  const long = "mot ".repeat(60).trim();
  const { title, rest } = noteWords({ body: long });
  assert.ok(title.length <= 92 && title.endsWith("…"));
  assert.equal(rest, long);
});

test("a search ignores accents and capitals, and reads the passage too", () => {
  assert.equal(folded("Œuvre ÉTÉ"), "oeuvre ete");
  const notes = [note("Rappeler l’Été"), note("Autre", { title: "La boîte" }), note("Doute", { scope: passage("a", "Le bouton bleu roula.") })];
  assert.deepEqual(bodies(listNotes(notes, { query: "ete" })), ["Rappeler l’Été"]);
  assert.deepEqual(bodies(listNotes(notes, { query: "BOITE autre" })), ["Autre"]);
  assert.deepEqual(bodies(listNotes(notes, { query: "bouton" })), ["Doute"]);
  assert.deepEqual(listNotes(notes, { query: "boite absent" }), []);
});

test("the filters keep to the chapter, to what is left to do, and to the archives", () => {
  const notes = [
    note("chapitre", { scope: { kind: "chapter", document_id: "a" } }),
    note("scène", { scope: { kind: "scene", document_id: "a", scene_id: "s" }, kind: "todo" }),
    note("passage", { scope: passage("a", "x"), place: { state: "candidates", passages: [], total: 2 } }),
    note("ailleurs", { scope: { kind: "chapter", document_id: "b" }, place: { state: "removed" } }),
    note("faite", { kind: "todo", state: "done" }),
    note("rangée", { state: "archived", scope: { kind: "chapter", document_id: "a" } }),
    note("libre"),
  ];
  assert.deepEqual(bodies(listNotes(notes, {})), ["libre", "faite", "ailleurs", "passage", "scène", "chapitre"]);
  assert.deepEqual(bodies(listNotes(notes, { filter: "chapter", document: "a" })), ["passage", "scène", "chapitre"]);
  assert.deepEqual(listNotes(notes, { filter: "chapter" }), []);
  assert.deepEqual(bodies(listNotes(notes, { filter: "todo" })), ["ailleurs", "passage", "scène"]);
  assert.deepEqual(bodies(listNotes(notes, { filter: "chapter", document: "b", archives: true })), ["rangée"]);
  assert.deepEqual(notes.map(noteDocument), ["a", "a", "a", "b", null, "a", null]);
});

test("a change writes the whole note, and its place only when the author gives one", () => {
  const own = note("Le bouton", { ai: "later" });
  assert.deepEqual(noteDraft(own, { state: "done" }), { title: null, body: "Le bouton", kind: "idea", state: "done", reveal: false, ai: "later" });
  assert.deepEqual(noteDraft(own, { scope: { kind: "free" } }).scope, { kind: "free" });
});

test("the passages follow what is typed until the program looks them up again", () => {
  const places = {
    one: { state: "attached", passage: { selection_utf16: { start: 4, end: 8 } } },
    two: { state: "candidates", passages: [] },
    hidden: { state: "attached", passage: {} },
  };
  assert.deepEqual(shownSpans(places, "abc def. fin", "abc def. fin"), [{ id: "one", start: 4, end: 8 }]);
  assert.deepEqual(shownSpans(places, "abc def. fin", "🗝️ abc def. fin"), [{ id: "one", start: 8, end: 12 }]);
  assert.deepEqual(shownSpans(places, "abc def. fin", "abc  fin"), []);
});

test("a note without a selection is about the sentence of the cursor", () => {
  const text = "La clé brille. 🗝️ Le bouton roule ! Il pleut.\n\n***\n\n— Qui est là ?\n";
  const at = cursor => { const found = sentenceAt(text, cursor); return found && text.slice(found.start, found.end); };
  assert.equal(at(0), "La clé brille.");
  assert.match(at(text.indexOf("bouton")), /Le bouton roule !$/u);
  assert.equal(at(text.indexOf("\n")), "Il pleut.");
  assert.equal(at(text.indexOf("***") + 1), "Il pleut.");
  assert.equal(at(text.indexOf("Qui")), "— Qui est là ?");
  assert.equal(at(text.length), "— Qui est là ?");
  assert.deepEqual(sentenceAt("\n\nUn.", 0), { start: 2, end: 5 });
  assert.deepEqual(sentenceAt("Un.", 0), { start: 0, end: 3 });
  assert.deepEqual(["", "\n ***\n"].map(empty => sentenceAt(empty, 0)), [null, null]);
});

test("a selection begins at its first word, not at the end of the line before", () => {
  const text = "Un.\n\nDeux mots.\n\nTrois.";
  assert.deepEqual(trimmedRange(text, { start: 3, end: 16 }), { start: 5, end: 15 });
  assert.deepEqual(trimmedRange(text, { start: 5, end: 9 }), { start: 5, end: 9 });
  assert.deepEqual(trimmedRange(text, { start: 3, end: 5 }), { start: 3, end: 5 });
});

test("the notes on one line share one mark, which goes through them", () => {
  const marks = [{ id: "a", top: 40, height: 20 }, { id: "b", top: 12, height: 20 }, { id: "c", top: 40, height: 20 }, { id: "d" }];
  assert.deepEqual(marksByLine(marks), [{ top: 12, height: 20, ids: ["b"] }, { top: 40, height: 20, ids: ["a", "c"] }]);
  assert.deepEqual([null, "a", "c", "z"].map(open => nextNote(["a", "c"], open)), ["a", "c", "a", "a"]);
});

test("the export is a Markdown text apart, with the passage as a quotation", () => {
  const text = notebookMarkdown([note("Rappeler le bouton.\n\nAu dernier chapitre.", { scope: passage("a", "Le bouton\r\nbleu") }), note("Libre")],
    { heading: "Carnet", notice: "Notes de travail.", facts: ({ kind }) => kind });
  assert.equal(text, "# Carnet\n\nNotes de travail.\n\n## Rappeler le bouton.\n\n*idea*\n\n> Le bouton\n> bleu\n\nAu dernier chapitre.\n\n## Libre\n\n*idea*\n");
});

test("the text of a note is only shown through the renderer that escapes it", () => {
  const read = name => readFileSync(new URL(`../frontend/${name}.mjs`, import.meta.url), "utf8");
  const written = name => [...read(name).matchAll(/(?:innerHTML = |insertAdjacentHTML\()([^;]+);/gu)].map(([, value]) => value);
  assert.deepEqual(written("note-parts"), ["svg(name)", "html"]);
  for (const name of ["notebook", "carnet", "note-attachments", "note-assistant", "note-references", "note-transfer"]) assert.deepEqual(written(name), [], name);
  assert.match(read("note-parts"), /const html = await renderMarkdown\(text\)/u);
});

test("a long first line is read once, on a closed row and on an open one", () => {
  const long = `${"mot ".repeat(60).trim()}.`;
  const closed = shownWords({ body: `${long}\n\nLa suite.` }), open = shownWords({ body: `${long}\n\nLa suite.` }, true);
  assert.ok(closed.title.endsWith("…"));
  assert.equal(closed.rest, "");
  assert.deepEqual([open.title, open.rest], [long, "La suite."]);
  assert.deepEqual(shownWords({ body: "Court\n\nLa suite." }).rest, "La suite.");
});

test("the notes near the cursor are each in one group, the nearest first", () => {
  const at = (start, end, scene) => ({ scope: passage("a", "x"), place: { state: "attached", passage: { selection_utf16: { start, end }, scene: { id: scene } } } });
  const notes = [note("volume", { scope: { kind: "book", book_id: "one" } }), note("autre volume", { scope: { kind: "book", book_id: "two" } }),
    note("chapitre", { scope: { kind: "chapter", document_id: "a" } }), note("scène", at(50, 60, "s1")), note("passage", at(5, 12, "s1")),
    note("autre scène", at(90, 99, "s2")), note("perdue", { scope: passage("a", "x"), place: { state: "missing" } }), note("libre"), note("ailleurs", { scope: { kind: "chapter", document_id: "b" } })];
  const groups = nearGroups(notes, { document: "a", scene: "s1", caret: { start: 8, end: 8 }, book: "one" });
  assert.deepEqual(groups.map(([name, found]) => [name, bodies(found)]), [["passage", ["passage"]], ["scene", ["scène"]],
    ["chapter", ["chapitre", "autre scène", "perdue"]], ["book", ["volume"]]]);
  assert.deepEqual(nearGroups(notes, { document: null }), []);
});

test("the window of a note stands under its passage, above it, or elsewhere, and never over it", () => {
  const view = { width: 1000, height: 800 }, size = { width: 440, most: 320, least: 150, view };
  assert.deepEqual(besidePassage({ top: 100, bottom: 120, left: 200 }, size), { room: 320, left: 200, top: 130 });
  assert.deepEqual(besidePassage({ top: 600, bottom: 620, left: 200 }, size), { room: 320, left: 200, bottom: 210 });
  // Where both sides are short, the longer one says how far the text may grow.
  assert.deepEqual(besidePassage({ top: 220, bottom: 560, left: 900 }, size), { room: 222, left: 552, top: 570 });
  assert.equal(besidePassage({ top: 100, bottom: 700, left: 200 }, size), null);
});

test("a note is only offered what is open, and what it is already about", () => {
  const values = (...given) => aboutChoices(...given).map(([value]) => value);
  const open = { isText: true, document: "c1", scene: "s2", scenes: 3, book: null, isSaga: false };
  assert.deepEqual(values(open), ["scene:c1:s2", "chapter:c1", "book", "free"]);
  assert.deepEqual(values({ ...open, scenes: 1 }, "passage"), ["passage", "chapter:c1", "book", "free"]);
  assert.deepEqual(values({ ...open, isText: false }, "chapter:c9"), ["chapter:c9", "book", "free"]);
  assert.deepEqual(values({ ...open, isSaga: true, book: "b2" }, "chapter:c1"), ["scene:c1:s2", "chapter:c1", "book:b2", "free"]);
  assert.deepEqual(values({ ...open, isText: false, isSaga: true }), ["free"]);
});
