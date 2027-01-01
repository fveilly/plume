import assert from "node:assert/strict";
import test from "node:test";
import { stepTyping } from "../frontend/field-history.mjs";

/** A page with the one history that a browser keeps for all its fields. */
function page(steps) {
  const undone = [], listeners = new Set(), heard = [];
  const document = {
    activeElement: null,
    addEventListener: (_, listener) => listeners.add(listener),
    removeEventListener: (_, listener) => listeners.delete(listener),
    execCommand(command) {
      const [from, to] = command === "undo" ? [steps, undone] : [undone, steps];
      const target = from.pop();
      if (!target) return false;
      to.push(target);
      let isStopped = false;
      for (const listener of listeners) listener({ target, stopImmediatePropagation() { isStopped = true; } });
      if (!isStopped) heard.push(target);
      return true;
    },
  };
  return { document, steps, undone, heard, listeners };
}

test("undo in a note never takes back what was typed in the chapter", () => {
  const { document, steps, undone, heard, listeners } = page(["chapter", "note"]);
  stepTyping("undo", ["title", "note"], document);
  assert.deepEqual([steps, undone, heard], [["chapter"], ["note"], ["note"]]);
  stepTyping("undo", ["title", "note"], document);
  assert.deepEqual([steps, undone, heard], [["chapter"], ["note"], ["note"]]);
  stepTyping("redo", ["title", "note"], document);
  assert.deepEqual([steps, undone], [["chapter", "note"], []]);
  assert.equal(listeners.size, 0);
});
