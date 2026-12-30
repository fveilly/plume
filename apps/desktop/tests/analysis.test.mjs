import assert from "node:assert/strict";
import test from "node:test";
import { canRecord, changeText, commonNames, doubtfulNames, isFound, isLoose, isWaiting, lastingNames, needsLook, othersIn, timeText, toCheck, toldLater, unreadTexts } from "../frontend/analysis.mjs";
import { predicateName } from "../frontend/knowledge.mjs";

test("a scene's place in time gives the length only when the text does", () => {
  assert.equal(timeText({ relation: "later", delay: { amount: 2, unit: "day" } }), "2 days analysis-later-by");
  assert.equal(timeText({ relation: "earlier", delay: null }), "analysis-earlier");
  assert.equal(timeText({ relation: "same", delay: { amount: 1, unit: "hour" } }), "analysis-same");
});

test("a change names its new value, its end and who believes it", () => {
  assert.equal(changeText({ subject: "Registre", kind: "holder", value: "garde", believed_by: null }), "Registre · analysis-change-holder : Garde");
  assert.equal(changeText({ subject: "registre", kind: "holder", value: null, believed_by: "Camille" }),
    "Registre · analysis-change-holder : analysis-no-longer (analysis-believed-by Camille)");
});

test("only an order that differs from the telling is spelled out", () => {
  const events = [{ title: "Arrival", after: [1] }, { title: "Memory", after: [] }, { title: "Talk", after: [0] }];
  assert.deepEqual(events.map((_, index) => toldLater(events, index)), [["Memory"], [], []]);
});

test("a participant the title names is not listed again", () => {
  assert.deepEqual(othersIn({ title: "Lucie répond au garde", who: ["Lucie", "garde", "Mina"] }), ["Mina"]);
});

test("what the author still has to look at is kept out of a grouped acceptance", () => {
  const event = more => ({ status: "open", unclear: [], doubtful: [], change_states: ["open"], ...more });
  assert.deepEqual(["open", "partial", "outdated", "recorded", "refused"].map(status => isWaiting({ status })), [true, true, true, false, false]);
  assert.equal(needsLook(event()), false);
  assert.equal(needsLook(event({ unclear: [{ name: "Nora", pages: [] }] })), true);
  assert.equal(needsLook(event({ change_states: ["clashing", "clashing"] })), true);
  assert.equal(needsLook(event({ doubtful: ["Mr. Fogg"] })), true);
  assert.equal(needsLook(event({ resembles: "Fogg quitte sa maison" })), true);
  assert.equal(needsLook(event({ status: "refused", change_states: ["clashing"] })), false);
});

test("only names that hold an event back are asked about", () => {
  const names = [{ name: "Mr. Fogg", alike: ["Phileas Fogg"] }, { name: "Aouda", alike: ["Mrs. Aouda"] }, { name: "Fix", alike: [] }];
  const scenes = [{ events: [{ doubtful: ["Mr. Fogg"] }, { doubtful: [] }] }, { events: [] }];
  assert.deepEqual(doubtfulNames({ names, scenes }).map(item => item.name), ["Mr. Fogg"]);
});

test("only what the author can settle is left to check", () => {
  const event = more => ({ status: "open", ready: false, doubtful: [], ...more });
  const events = [event({ ready: true }), event({ doubtful: ["Fogg"] }), event({ status: "partial" }), event({ status: "recorded" })];
  const checked = toCheck({ names: [{ name: "Fogg", alike: ["Phileas Fogg", "Paul Fogg"] }], scenes: [{ events }, { events, simulated: true }, { events: [events[0]] }] });
  assert.deepEqual(checked.names.map(({ name }) => name), ["Fogg"]);
  assert.deepEqual(checked.scenes.map(({ indexes }) => indexes), [[2]]);
});

test("a new reading also replaces what an earlier one found", () => {
  assert.equal(canRecord({ events: [{ ready: false }], others: [] }), false);
  assert.equal(canRecord({ events: [{ ready: true }], others: [] }), true);
  assert.equal(canRecord({ events: [], others: [{ confirmed: true }] }), false);
  assert.equal(canRecord({ events: [], others: [{ confirmed: false }] }), true);
});

test("names seen once are put away when there are many", () => {
  const named = (...scenes) => scenes.map(count => ({ scenes: count }));
  assert.deepEqual(commonNames(named(3, 1, 1)), { shown: named(3, 1, 1), rare: 0 });
  assert.deepEqual(commonNames(named(3, 2, 1, 1, 1, 1)), { shown: named(3, 2), rare: 4 });
});

test("an event found by the analysis waits for the author's word", () => {
  assert.deepEqual([{ event_id: "a", confirmed: false }, { event_id: "a", confirmed: true }, { event_id: null, confirmed: false }].map(isFound), [true, false, false]);
});

test("only what the analysis recorded and can record again needs no model", () => {
  const event = (ready, status) => ({ ready, status });
  assert.deepEqual([event(true, "outdated"), event(false, "outdated"), event(true, "open"), event(false, "recorded")].map(isLoose), [true, false, false, false]);
});

test("a scene is read again when its text changes, not because it failed", () => {
  const scenes = [{ analyzed: true, scene_sha256: "a" }, { analyzed: false, scene_sha256: "b" }];
  assert.deepEqual(unreadTexts({ scenes, uncompared: 0 }), ["b"]);
  assert.deepEqual(unreadTexts({ scenes: [], uncompared: 2 }), ["names 2"]);
  assert.deepEqual(unreadTexts({ scenes: [], uncompared: 0, ungrouped: 3 }), ["pages 3"]);
  // A scene read before the analysis asked for traits is read once more for them.
  assert.deepEqual(unreadTexts({ scenes: [{ analyzed: true, lacks_traits: true, scene_sha256: "c" }], uncompared: 0 }), ["traits c"]);
});

test("people, places and groups seen again get a page, objects and doubts do not", () => {
  const name = more => ({ name: more.kind, pages: [], alike: [], ignored: false, scenes: 2, ...more });
  assert.deepEqual(lastingNames([name({ kind: "location" }), name({ kind: "object" }), name({ kind: "character", alike: ["Fogg"] }),
    name({ kind: "institution", scenes: 1 }), name({ kind: "character", ignored: true }), name({ kind: "character", pages: ["p"] })]), ["location"]);
  // A town several people reach in one scene counts, and a second name of a place does not.
  assert.deepEqual(lastingNames([{ ...name({ kind: "location", scenes: 1, returns: true }), name: "Chicago" },
    name({ kind: "location", same_place: "Suez" })]), ["Chicago"]);
});

test("a place the model could not tell waits for the author", () => {
  const places = [{ name: "quai de Suez", other: "Suez", source: null }];
  assert.deepEqual(toCheck({ names: [], scenes: [], places }).places, places);
});

test("the facts Plume follows have a name in each language", () => {
  assert.equal(predicateName("holder"), "analysis-change-holder");
  assert.equal(predicateName("eye_colour"), "eye colour");
});

test("pages that may be about one person wait for the author", () => {
  const twins = [{ page: { id: "a", name: "Jean Passepartout" }, others: [{ id: "b", name: "Passepartout", same: true }] }];
  assert.deepEqual(toCheck({ names: [], scenes: [], twins }).twins, twins);
  assert.deepEqual(toCheck({ names: [], scenes: [] }).twins, []);
});
