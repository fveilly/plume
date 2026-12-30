import assert from "node:assert/strict";
import test from "node:test";
import { kindChoices, pageLinkEdit, sameWords } from "../frontend/page-editor.mjs";

test("the usual categories come first, then the author's own once each", () => {
  const rows = [{ kind: "ship" }, { kind: "character" }, { kind: "myth" }, { kind: "ship" }];
  assert.deepEqual(kindChoices(rows, "custom"), ["character", "location", "institution", "object", "custom", "myth", "ship"]);
  assert.deepEqual(kindChoices([], undefined), ["character", "location", "institution", "object"]);
});

test("linking to a page keeps the selected words and the spaces around them", () => {
  const link = (text, start, end) => {
    const edit = pageLinkEdit(text, start, end, "Suez");
    return text.slice(0, edit.from) + edit.value + text.slice(edit.to);
  };
  assert.equal(link("Vers .", 5, 5), "Vers [[Suez]].");
  assert.equal(link("Vers Suez.", 5, 9), "Vers [[Suez]].");
  assert.equal(link("Vers le port.", 5, 12), "Vers [[Suez|le port]].");
  assert.equal(link("Vers le port.", 4, 12), "Vers [[Suez|le port]].");
  assert.equal(link("a|b", 0, 3), "[[Suez]]");
});

test("a name the analysis adds does not change the words of a page", () => {
  const page = (body, more) => ({ body, entry: { revision: {}, metadata: { name: "Suez", kind: "location", aliases: [], ...more } } });
  assert.ok(sameWords(page("Un port."), page("Un port.", { aliases: ["quai de Suez"] })));
  assert.ok(!sameWords(page("Un port."), page("Un grand port.")));
  assert.ok(!sameWords(page("Un port."), page("Un port.", { name: "Port-Saïd" })));
});
