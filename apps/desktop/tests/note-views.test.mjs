import assert from "node:assert/strict";
import test from "node:test";
import { backlinks, folderPath, folderRows, folderTargets, relatedNotes, sifted, tagCounts, variantsOf, viewNotes } from "../frontend/note-views.mjs";

let made = 0;
const note = (id, extra = {}) => ({ id, created_at_unix_ms: ++made, modified_at_unix_ms: made, title: null, body: id, kind: "idea", state: "open",
  ai: "on_request", scope: { kind: "free" }, place: { state: "here" }, ...extra });
const about = document_id => ({ scope: { kind: "chapter", document_id } });
const ids = notes => notes.map(({ id }) => id);

test("each view looks at the same notes, and an old free note is waiting to be filed", () => {
  const notes = [note("old"), note("filed"), note("starred"), note("chapter", about("c")), note("task", { kind: "todo" }),
    note("lost", { scope: { kind: "passage", anchor: { saved: { document_id: "c" }, quote: "x" } }, place: { state: "missing" } }),
    note("done", { kind: "todo", state: "done" }), note("archived", { state: "archived" })];
  const shelves = { folders: [{ id: "f", name: "F", parent: null }], notes: { filed: { folder: "f" }, starred: { favorite: true, tags: ["Été"] }, archived: { favorite: true, tags: ["ete"] } } };
  const view = name => ids(viewNotes(notes, shelves, name)).sort();
  assert.deepEqual(view("unfiled"), ["done", "old", "starred", "task"]);
  assert.deepEqual(view("favorite"), ["starred"]);
  assert.deepEqual(view("todo"), ["lost", "task"]);
  assert.deepEqual(view("book"), ["chapter", "lost"]);
  assert.deepEqual(view("folder:f"), ["filed"]);
  assert.deepEqual(view("tag:ETE"), ["starred"]);
  assert.deepEqual(view("archive"), ["archived"]);
  assert.equal(view("all").length, 7);
  assert.deepEqual(ids(viewNotes(notes, shelves, "recent"))[0], "done");
  assert.deepEqual(tagCounts(notes, shelves), [{ name: "Été", count: 1 }]);
  assert.deepEqual(ids(sifted(notes, { kind: "todo" }, () => null)), ["task", "done"]);
  assert.deepEqual(ids(sifted(notes, { book: "b" }, ({ id }) => id === "chapter" ? "b" : null)), ["chapter"]);
});

test("folders are read from the top, and one never goes inside itself", () => {
  const folders = [{ id: "b", name: "Lieux", parent: null }, { id: "c", name: "Gare", parent: "b" }, { id: "a", name: "Fin", parent: null }, { id: "d", name: "Quai", parent: "c" }];
  assert.deepEqual(folderRows(folders).map(({ name, depth }) => [name, depth]), [["Fin", 0], ["Lieux", 0], ["Gare", 1], ["Quai", 2]]);
  assert.deepEqual(folderPath(folders, "d"), ["Lieux", "Gare", "Quai"]);
  assert.deepEqual(ids(folderTargets(folders, "b")), ["a"]);
  assert.deepEqual(ids(folderTargets(folders, "d")), ["a", "b", "c"]);
  // A file changed by hand.
  const loop = [{ id: "x", name: "X", parent: "y" }, { id: "y", name: "Y", parent: "x" }, { id: "z", name: "Z", parent: "gone" }];
  assert.deepEqual(ids(folderRows(loop)).sort(), ["x", "y", "z"]);
  assert.ok(folderPath(loop, "x").length <= 50);
});

test("links are read both ways, and the versions of an idea stay together", () => {
  const notes = [note("a"), note("b"), note("c"), note("d")];
  const shelves = { folders: [], notes: { a: { links: [{ kind: "note", id: "b", name: "b" }, { kind: "page", id: "c", name: "C" }] }, b: { variant_of: "a" }, c: { variant_of: "a" } } };
  assert.deepEqual(ids(backlinks(notes, shelves, "b")), ["a"]);
  assert.deepEqual(ids(backlinks(notes, shelves, "c")), []);
  assert.deepEqual(ids(variantsOf(notes, shelves, "c")), ["a", "b", "c"]);
  assert.deepEqual(variantsOf(notes, shelves, "d"), []);
});

test("a suggestion says why, and never comes from another volume", () => {
  const own = note("own", { ...about("c1"), body: "Camille cache la boussole dans le clocher." });
  const notes = [own,
    note("near", { ...about("c1"), body: "Le vent." }),
    note("words", { body: "La boussole du clocher ne marche plus." }),
    note("other-volume", { ...about("c2"), body: "Camille, la boussole et le clocher." }),
    note("tagged", { body: "Rien." }), note("nothing", { body: "Une recette." }),
    note("linked", { body: "boussole clocher" }), note("archived", { body: "boussole clocher", state: "archived" })];
  const shelves = { folders: [], notes: { own: { tags: ["Fin"], links: [{ kind: "note", id: "linked", name: "" }] }, tagged: { tags: ["fin"] } } };
  const bookId = item => ({ c1: "one", c2: "two" })[item.scope.document_id] ?? null;
  const found = relatedNotes(own, notes, shelves, bookId);
  assert.deepEqual(found.map(({ note: { id }, reason }) => [id, reason.name]), [["near", "chapter"], ["tagged", "tag"], ["words", "words"]]);
  assert.deepEqual(found[2].reason.words, ["boussole", "clocher"]);
  assert.ok(relatedNotes(note("free", { body: "Camille, boussole, clocher" }), notes, shelves, bookId).length <= 5);
});

test("everyday words bring no notes together", () => {
  const notes = [note("one", { body: "Jeanne était seule, et c'était bien." }), note("two", { body: "Jeanne ? Elle n'était jamais bien loin." })];
  assert.deepEqual(relatedNotes(notes[0], notes, { folders: [], notes: {} }, () => null), []);
});
