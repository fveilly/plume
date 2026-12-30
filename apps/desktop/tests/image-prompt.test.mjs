import assert from "node:assert/strict";
import test from "node:test";
import { describe, restyle } from "../frontend/image-prompt.mjs";
import { createStoryEditor } from "../frontend/sheet-edit.mjs";

const trait = (predicate, text) => ({ predicate, text });

test("a description tells what can be seen, once each and in order", () => {
  const traits = [trait("trade", "gardienne"), trait("temper", "tout en retenue"), trait("looks", "yeux gris."), trait("looks", "yeux gris"), trait("looks", "manteau long"), trait("family", "sœur de Nora")];
  assert.deepEqual(describe({ name: "Camille", kind: "character", traits }, " aquarelle ").split("\n"), [
    "image-prompt-character Camille.", "image-prompt-looks yeux gris; manteau long.", "image-prompt-trade gardienne.",
    "image-prompt-style aquarelle.", "image-prompt-no-text"]);
  assert.deepEqual(describe({ name: "Le Bac", kind: "ship", traits: [] }, "").split("\n"), ["image-prompt-subject Le Bac.", "image-prompt-no-text"]);
});

test("another style leaves the words of the author alone", () => {
  const text = "Camille au port.\nimage-prompt-style aquarelle.\nLe soir.";
  assert.equal(restyle(text, "aquarelle", "gravure"), "Camille au port.\nimage-prompt-style gravure.\nLe soir.");
  assert.equal(restyle(text, "aquarelle", ""), "Camille au port.\nLe soir.");
  assert.equal(restyle("Camille.", "aquarelle", "gravure"), "Camille.\nimage-prompt-style gravure.");
  assert.equal(restyle("Camille.", "", " "), "Camille.");
});

test("a description starts from the traits as the page has them", () => {
  const { traits } = createStoryEditor({ element: () => ({}), pages: [], story: {} });
  assert.deepEqual(traits([{ id: "t", predicate: "looks", value: { kind: "text", text: "yeux gris" } }]), [trait("looks", "yeux gris")]);
});
