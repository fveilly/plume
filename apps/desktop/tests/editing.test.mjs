import assert from "node:assert/strict";
import test from "node:test";
import { formattingEdit, indentationEdit, linkEdit } from "../frontend/editing.mjs";

test("inline formatting wraps only prose and toggles around the same UTF-16 selection", () => {
  assert.deepEqual(formattingEdit("A 🌙 ", 1, 5, "bold"), {
    from: 2, to: 4, value: "**🌙**", start: 4, end: 6,
  });
  assert.deepEqual(formattingEdit("**Mara**", 2, 6, "bold"), {
    from: 0, to: 8, value: "Mara", start: 0, end: 4,
  });
  assert.deepEqual(formattingEdit("", 0, 0, "italic"), {
    from: 0, to: 0, value: "**", start: 1, end: 1,
  });
  assert.deepEqual(formattingEdit("***Mara***", 3, 7, "italic"), {
    from: 2, to: 8, value: "Mara", start: 2, end: 6,
  });
});

test("Tab inserts the chosen spaces and Shift+Tab outdents the selected lines", () => {
  assert.deepEqual(indentationEdit("A B", 2, 2, 3, false), {
    from: 2, to: 2, value: "   ", start: 5, end: 5,
  });
  assert.deepEqual(indentationEdit("  first\n\tsecond\nthird", 0, 16, 2, true), {
    from: 0, to: 15, value: "first\nsecond", start: 0, end: 12,
  });
});

test("expanded formatting changes heading levels and respects the scene separator", () => {
  assert.equal(formattingEdit("## The quay", 6, 6, "h4").value, "#### The quay");
  assert.equal(formattingEdit("Example", 7, 7, "rule", "---").value, "\n\n___\n\n");
  assert.equal(formattingEdit("a ``` b", 0, 7, "code-block").value, "````\na ``` b\n````");
  assert.equal(formattingEdit("", 0, 0, "table", "***", "Colonne").value, "| Colonne 1 | Colonne 2 |\n| --- | --- |\n|  |  |\n\n");
  assert.equal(linkEdit(0, 4, "[map]", "a b.png", true).value, "![\\[map\\]](<a b.png>)");
});
