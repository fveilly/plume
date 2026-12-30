import assert from "node:assert/strict";
import test from "node:test";
import { lineReach, placeAt, sceneAt, sceneOpening, sceneProgress, sceneStarts } from "../frontend/scene-rail.mjs";

const text = "\uFEFF# Été\r\n\r\nIl pleut 🚢.\r\n\r\n***\r\n\r\nNuit.\r\n";
const bytes = part => Buffer.byteLength(text.slice(0, text.indexOf(part)));

test("a scene begins at its first words, in the text of the editor", () => {
  const scenes = [{ byte_range: { start: 0, end: bytes("***") } }, { byte_range: { start: bytes("***") + 3, end: Buffer.byteLength(text) } }];
  const shown = text.slice(1).replaceAll("\r\n", "\n");
  assert.deepEqual(sceneStarts({ text, scenes }), [0, shown.indexOf("Nuit")]);
});

test("a place between two scenes belongs to the one before it", () => {
  assert.deepEqual([0, 9, 10, 25, 99].map(offset => sceneAt([0, 10, 30], offset)), [0, 0, 1, 1, 2]);
  assert.equal(sceneAt([5, 10], 2), 0);
});

test("the lines follow the reading without a jump from scene to scene", () => {
  const progress = offset => sceneProgress([0, 100, 120], offset, 220);
  assert.deepEqual([0, 50, 75, 100, 110, 120, 170, 220].map(progress), [0, 0, .25, .5, 1, 1.5, 2, 2]);
  // The scene read has the longest line, whatever the length of the scenes.
  for (let offset = 0; offset < 220; offset++) assert.ok(Math.abs(sceneAt([0, 100, 120], offset) - progress(offset)) <= .5);
  assert.equal(sceneProgress([0, 0], 0, 0), .5 + .5);
  assert.deepEqual([0, 3, -3, 8].map(lineReach), [1, 0, 0, 0]);
  assert.ok(lineReach(0) > lineReach(1) && lineReach(1) > lineReach(2));
});

test("going along the lines goes through the whole text, scene by scene", () => {
  const starts = [0, 100, 120];
  const place = at => { const { index, offset } = placeAt(starts, at, 220); return [index, offset]; };
  assert.deepEqual([0, .5, 1, 1.5, 2.5, 3, 9, -1].map(place), [[0, 0], [0, 50], [1, 100], [1, 110], [2, 170], [2, 220], [2, 220], [0, 0]]);
  assert.equal(sceneProgress(starts, placeAt(starts, 1.75, 220).offset, 220), 1.25);
});

test("the opening of a scene leaves out its headings and the marks of the text", () => {
  assert.equal(sceneOpening("\r\n\r\n## Le port\r\n\r\nLe *vent* tourna.\r\n\r\nIl fit nuit."), "Le vent tourna. Il fit nuit.");
  assert.equal(sceneOpening("# Chapitre\n\n## Le port\n\nLe vent."), "Le vent.");
  assert.equal(sceneOpening("## Le port\n"), "");
  assert.equal(sceneOpening("Un mot puis un autre", 12), "Un mot puis\u00a0…");
});
