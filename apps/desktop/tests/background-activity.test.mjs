import assert from "node:assert/strict";
import test from "node:test";
import { createBackgroundActivity } from "../frontend/background-activity.mjs";

globalThis.document ??= { addEventListener() {} };

test("a job shows its count while closed and leaves nothing once over", () => {
  const summary = { addEventListener() {} };
  const root = { hidden: true, open: false, querySelector: () => summary, addEventListener() {} };
  const label = { textContent: "" };
  const contents = { replaceChildren() {}, addEventListener() {}, contains: () => false };
  const activity = createBackgroundActivity({ root, label, contents, element: () => ({}) });
  activity.job("analysis", { title: "Analysis", text: "Reading", value: 12, max: 37 });
  assert.equal(root.hidden, false);
  assert.equal(label.textContent, "Analysis · 12/37");
  // The count names the scene being read, as the text of the job does.
  activity.job("analysis", { title: "Analysis", text: "Reading 13/37", value: 12, current: 13, max: 37 });
  assert.equal(label.textContent, "Analysis · 13/37");
  // What waits is counted after it.
  activity.plan({ items: [{}, {}], left: "" });
  assert.equal(label.textContent, "Analysis · 13/37 · +2");
  activity.job("page", { title: "Page", text: "Reading" });
  assert.equal(label.textContent, "background-tasks · 4");
  activity.job("page", null);
  // What is over only shows when nothing is left to do.
  activity.job("other", { title: "Page", text: "Done", close() {} });
  assert.equal(label.textContent, "Analysis · 13/37 · +2");
  activity.job("other", null);
  activity.plan({ items: [], left: "" });
  activity.job("analysis", { title: "Analysis", text: "Finished", close() {} });
  assert.equal(label.textContent, "Analysis · Finished");
  activity.job("analysis", null);
  assert.equal(root.hidden, true);
});
