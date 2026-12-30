import assert from "node:assert/strict";
import test from "node:test";
import { draftEdit, sourceSegments } from "../frontend/translation.mjs";

test("terminology highlights use exact UTF-8 ranges and keep ambiguous matches explicit", () => {
  const source = "🪶 Maëlle passe.\r\n";
  const bytes = Buffer.byteLength(source);
  const start = Buffer.byteLength("🪶 ");
  const end = start + Buffer.byteLength("Maëlle");
  assert.deepEqual(sourceSegments(source, { start: 0, end: bytes }, [
    { kind: "glossary", source_ref: { byte_range: { start, end } }, entry_ids: ["first", "second"] },
  ]), [{ text: "🪶 " }, { text: "Maëlle", ids: ["first", "second"] }, { text: " passe.\r\n" }]);
});

test("group edits preserve CRLF and bind the selected alignment and target revision", () => {
  const view = { alignment: "alignment-sha", source_current: true, target_current: true, source: { revision_id: "source" }, target: { revision_id: "target" } };
  const group = { id: "split-group", editable: true };
  assert.deepEqual(draftEdit(view, group, "\uFEFFMaëlle waits.\r\n", "Maëlle listens.\n"), {
    source: view.source, target: view.target, scope: { alignment: "alignment-sha", group_id: "split-group" }, text: "\uFEFFMaëlle listens.\r\n",
  });
  assert.equal(draftEdit({ ...view, target_current: false }, group, "old", "changed"), null);
  assert.equal(draftEdit(view, { ...group, editable: false }, "old", "changed"), null);
});
