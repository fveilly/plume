import assert from "node:assert/strict";
import test from "node:test";
import { carriedOver } from "../frontend/note-assistant.mjs";
import { insertion, sceneText } from "../frontend/note-transfer.mjs";

const put = (page, edit) => page.slice(0, edit.from) + edit.value + page.slice(edit.to);

test("a text goes at the cursor as it is, and at the end in a paragraph of its own", () => {
  const page = "# Un\n\nLa porte grinça.\n";
  assert.equal(put(page, insertion(page, " Encore.", 22)), "# Un\n\nLa porte grinça. Encore.\n");
  assert.equal(put(page, insertion(page, "\nLa mer monta.\n")), "# Un\n\nLa porte grinça.\n\nLa mer monta.\n");
  assert.equal(put("", insertion("", "La mer monta.")), "La mer monta.");
});

test("a scene made from a note has its name when the author gives one", () => {
  assert.equal(sceneText("La marée", "La mer monta.\n"), "## La marée\n\nLa mer monta.");
  assert.equal(sceneText("", "La mer monta."), "La mer monta.");
});

test("what was said before goes with a request only when it was answered", () => {
  const said = Array.from({ length: 9 }, (_, at) => ({ message: `Q${at}`, answer: at === 7 ? undefined : `R${at}` }));
  const kept = carriedOver(said);
  assert.equal(kept.length, 6);
  assert.deepEqual(kept.at(-1), { message: "Q8", answer: "R8" });
  assert.ok(kept.every(({ answer }) => answer));
});
