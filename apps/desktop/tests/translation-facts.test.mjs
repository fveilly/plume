import assert from "node:assert/strict";
import test from "node:test";
import { english } from "./english.mjs";
import { affectedGroups, reasonText, selectedBytes, trackLabel } from "../frontend/translation-facts.mjs";

english();

const years = amount => ({ kind: "quantity", amount, unit: "ans", precision: "exact" });
const reason = (values = {}) => ({ basis: "source_passage", property_id: "age", title: "Camille · age", quote: "quatorze ans",
  before: years("14"), after: years("16"), reviewed: true, to_check: true, ...values });

test("a selection becomes the exact bytes of the target revision", () => {
  const original = "\uFEFF🪶 Maëlle waits.\r\nShe is fourteen.\r\n";
  const shown = original.slice(1).replaceAll("\r\n", "\n");
  const bytes = Buffer.from(`Before.\r\n${original}`);
  const group = { target: { start: Buffer.byteLength("Before.\r\n"), end: bytes.length } };
  for (const words of ["🪶", "Maëlle", "waits.\nShe", "fourteen"]) {
    const start = shown.indexOf(words);
    const range = selectedBytes(original, group, { start, end: start + words.length });
    assert.equal(bytes.subarray(range.start, range.end).toString(), words.replace("\n", "\r\n"));
  }
});

test("affected groups keep their edition, exact place and approval", () => {
  const chapter = { document_id: "doc", file_name: "sea.md", state: "aligned", alignment: "pair", approvals: ["ok"], unplaced: [], unaffected_groups: 1,
    groups: [{ group_id: "g", source: [], target: [{ text: "Camille is fourteen.\r\n" }], reasons: [reason(), reason({ property_id: "name" })] }] };
  const changed = { ...chapter, state: "source_changed", alignment: null, approvals: [], groups: [], unplaced: [reason({ basis: "unrevised_translation" })] };
  const german = { target: "de-DE", edition: "poche" };
  const report = { tracks: [{ track: { target: "en-GB", edition: null }, chapters: [chapter] }, { track: german, chapters: [changed] }] };
  const rows = affectedGroups(report);
  assert.deepEqual(rows.map(({ target, approved, place }) => ({ target, approved, place })), [
    { target: "Camille is fourteen.", approved: true, place: { track: { target: "en-GB", edition: null }, document_id: "doc", alignment: "pair", group_id: "g" } },
    { target: null, approved: false, place: { track: german, document_id: "doc", alignment: null, group_id: null } },
  ]);
  assert.equal(trackLabel(german), "de-DE · poche");
  const names = affectedGroups(report, ({ property_id }) => property_id === "name");
  assert.equal(names.length, 1);
  assert.equal(names[0].reasons.length, 1);
});

test("a reason says what changed and whether the author reviewed the link", () => {
  assert.equal(reasonText(reason()), "Camille · age · 14 ans → 16 ans · through the source passage");
  assert.equal(reasonText(reason({ before: null, reviewed: false, basis: "target_passage" })), "Camille · age · 16 ans · linked to these words · not reviewed");
  assert.equal(reasonText(reason({ before: null, after: null, basis: "term", title: "Camille" })), "Camille · through a glossary term");
});
