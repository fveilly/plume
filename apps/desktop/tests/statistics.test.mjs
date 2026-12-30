import assert from "node:assert/strict";
import test from "node:test";
import { visibleLines } from "../frontend/line-numbers.mjs";
import { filterStatistics, lengthDistribution, medianWords } from "../frontend/statistics.mjs";

test("scene searches and length bands narrow large books before sorting", () => {
  const rows = Array.from({ length: 240 }, (_, index) => ({
    name: index % 2 ? `Écluse ${index}` : `Port ${index}`, words: index * 10,
  }));
  const result = filterStatistics(rows, " ECLUSE ", "longest", { min: 100, max: 199 });
  assert.deepEqual(result.map(row => row.words), [190, 170, 150, 130, 110]);
  assert.equal(medianWords(result), 150);
  assert.equal(rows[1].words, 10);
});

test("distribution distinguishes blank scenes and puts each boundary in one interval", () => {
  const rows = [0, 100, 200, 201, 1000].map(words => ({ words }));
  const bins = lengthDistribution(rows);
  assert.equal(bins.length, 6);
  assert.deepEqual(bins.map(bin => bin.count), [1, 2, 1, 0, 0, 1]);
  assert.equal(medianWords([{ words: 100 }, { words: 201 }]), 150.5);
  assert.deepEqual(lengthDistribution([]), []);
});

test("the gutter numbers every displayed line, including partially visible and wrapped rows", () => {
  assert.deepEqual(visibleLines(7, 30, 25, 80, 95), [
    { number: 2, top: -25 }, { number: 3, top: 5 }, { number: 4, top: 35 }, { number: 5, top: 65 },
  ]);
  assert.deepEqual(visibleLines(7, 30, 25, 215, 100), [{ number: 7, top: -10 }]);
  assert.deepEqual(visibleLines(1, 25, 25, 0, 200), [{ number: 1, top: 25 }]);
});
