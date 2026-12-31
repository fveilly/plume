import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { folded, listNotes, noteDocument, noteDraft, noteWords, notebookMarkdown, sentenceAt, shownSpans, trimmedRange } from "../frontend/notebook.mjs";
import { marksByLine, nextNote } from "../frontend/note-marks.mjs";

let made = 0;
const note = (body, extra = {}) => ({
  id: String(++made).padStart(3, "0"), created_at_unix_ms: made, title: null, body, kind: "idea", state: "open", reveal: false,
  ai: "on_request", scope: { kind: "free" }, place: { state: "here" }, ...extra,
});
const passage = (document_id, quote) => ({ kind: "passage", anchor: { saved: { document_id }, quote } });
const bodies = notes => notes.map(({ body }) => body);

test("the first line names a note without a title, and nothing of its text is hidden", () => {
  assert.deepEqual(noteWords({ body: "\n## Le *bouton*\n\nIl est bleu.\n" }), { title: "Le bouton", rest: "Il est bleu." });
  assert.deepEqual(noteWords({ body: "Vérifier" }), { title: "Vérifier", rest: "" });
  assert.deepEqual(noteWords({ title: "Le bouton", body: "Il est bleu." }), { title: "Le bouton", rest: "Il est bleu." });
  assert.deepEqual(noteWords({ body: "- \nla suite" }), { title: "-", rest: "la suite" });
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
  const code = readFileSync(new URL("../frontend/notebook.mjs", import.meta.url), "utf8");
  const written = [...code.matchAll(/innerHTML = ([^;]+);/gu)].map(([, value]) => value);
  assert.deepEqual(written.filter(value => !value.startsWith("`<svg")), ["html"]);
  assert.match(code, /renderMarkdown\(rest\)\.then\(html =>/u);
});
