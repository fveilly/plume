import assert from "node:assert/strict";
import test from "node:test";
import { createSaver } from "../frontend/note-saver.mjs";
import { createNoteStore } from "../frontend/note-store.mjs";

const turn = () => new Promise(resolve => setImmediate(resolve));
function desk(options = {}) {
  const writes = [], kept = [], said = [];
  let timer = null;
  const saver = createSaver({
    write: text => new Promise((resolve, reject) => writes.push({ text, resolve, reject })),
    keep: async text => { kept.push(text); }, changed: status => said.push(status),
    clock: { setTimeout: run => { timer = run; return 1; }, clearTimeout: () => { timer = null; } }, ...options,
  });
  return { saver, writes, kept, said, wait: async () => { const run = timer; timer = null; run?.(); await turn(); } };
}

test("only the text that was written is marked as saved", async () => {
  const { saver, writes, wait } = desk();
  saver.open("a");
  saver.typed("ab");
  assert.equal(saver.status, "unsaved");
  await wait();
  saver.typed("abc");
  assert.equal(writes.length, 1);
  writes[0].resolve("saved");
  await turn();
  assert.equal(saver.saved, "ab");
  assert.equal(saver.status, "saving");
  assert.equal(writes[1].text, "abc");
  writes[1].resolve("saved");
  await turn();
  assert.deepEqual([saver.status, saver.saved, saver.isDirty()], ["saved", "abc", false]);
});

test("leaving waits for the save under way and for what was typed since", async () => {
  const { saver, writes } = desk();
  saver.open(null);
  saver.typed("a");
  const first = saver.flush();
  await turn();
  saver.typed("ab");
  const second = saver.flush();
  writes[0].resolve("saved");
  await turn();
  writes[1].resolve("saved");
  assert.deepEqual(await Promise.all([first, second]), [true, true]);
  assert.equal(writes.length, 2);
});

test("a text that could not be written stays, is kept apart, and can be tried again", async () => {
  const { saver, writes, kept } = desk();
  saver.open("a");
  saver.typed("ab");
  const leaving = saver.flush();
  await turn();
  writes[0].reject(new Error("the disk is full"));
  assert.equal(await leaving, false);
  assert.deepEqual([saver.status, saver.message, saver.text, kept], ["failed", "the disk is full", "ab", ["ab"]]);
  const again = saver.flush();
  await turn();
  writes[1].resolve("saved");
  assert.equal(await again, true);
});

test("a note that changed elsewhere is not written over, and what is typed after is kept too", async () => {
  const { saver, writes, kept, wait } = desk();
  saver.open("a");
  saver.typed("ab");
  const leaving = saver.flush();
  await turn();
  writes[0].resolve("conflict");
  assert.equal(await leaving, false);
  saver.typed("abc");
  await wait();
  assert.equal(writes.length, 1);
  assert.equal(await saver.flush(), false);
  assert.deepEqual([saver.status, kept], ["conflict", ["ab", "abc"]]);
});

test("an emptied text is never written", async () => {
  const { saver, writes } = desk({ isEmpty: text => !text });
  saver.open("a");
  saver.typed("");
  assert.equal(await saver.flush(), false);
  assert.deepEqual([saver.status, writes.length], ["empty", 0]);
});

function program(notes) {
  const asked = [];
  const disk = structuredClone(notes);
  const store = createNoteStore({ projectId: () => program.project, request: async (_, { command }, project) => {
    asked.push([command.operation, project]);
    if (command.operation === "list") return { notes: structuredClone(disk), unreadable: [], shelves: null, unsaved: [], binned: 0 };
    const note = disk.find(({ id }) => id === (command.expected?.id ?? command.id));
    if (command.operation === "open") return { note: { ...note, body: "tout le texte" } };
    if (note.sha256 !== command.expected.sha256) return { outcome: "changed", note };
    Object.assign(note, command.change, { sha256: `${note.sha256}+` });
    return { outcome: "saved", note: structuredClone(note) };
  } });
  return { store, asked, disk };
}
const note = (id, extra) => ({ id, sha256: id, title: null, body: id, state: "open", scope: { kind: "free" }, place: { state: "here" }, ...extra });

test("two changes asked at once both name the state the one before left", async () => {
  program.project = "p";
  const { store, disk } = program([note("a"), note("b")]);
  await store.reload();
  assert.equal(store.held.areShelvesLost, true);
  const done = await Promise.all([store.amend("a", { state: "done" }), store.amend("a", { ai: "private" })]);
  assert.deepEqual(done, [true, true]);
  assert.deepEqual([disk[0].state, disk[0].ai, disk[0].sha256], ["done", "private", "a++"]);
  assert.equal(store.byId("a").ai, "private");
  disk[1].sha256 = "elsewhere";
  assert.equal(await store.amend("b", { state: "done" }), false);
  assert.equal(store.byId("b").sha256, "elsewhere");
});

test("a cut text is read whole, and a closed project leaves nothing behind", async () => {
  program.project = "p";
  const { store, asked } = program([note("a", { cut: true }), note("b")]);
  await store.reload();
  assert.equal((await store.whole("a")).body, "tout le texte");
  assert.equal((await store.whole("b")).body, "b");
  assert.deepEqual(asked.map(([operation]) => operation), ["list", "open"]);
  program.project = null;
  await store.reload();
  assert.deepEqual(store.held.notes, []);
});
