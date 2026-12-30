/** What an author adds to the story from a page, before it is saved. */

import { TRAITS } from "./knowledge.mjs";

const tidy = text => text.split(/\s+/u).filter(Boolean).join(" ");

const KINDS = {
  character: ["place", "condition", "role", "relationship", "knowledge", "belief", "holds"],
  location: ["here", "condition"],
  object: ["holder", "place", "condition"],
  institution: ["condition", "role", "relationship", "holds"],
};
/** The lines answered with a page. The others are typed. */
const CHOSEN = { holder: "character", holds: "object", here: "character" };

/** What can be said about a page of a kind. */
export const linesFor = kind => KINDS[kind] ?? ["place", "holder", "condition", "role", "relationship"];
/** The kind of page that answers a line, if one does. */
export const chosenFor = line => CHOSEN[line];

const TRAIT_KINDS = {
  character: ["age", "origin", "family", "trade", "looks", "temper"],
  location: ["nature", "looks", "origin"],
  object: ["nature", "looks", "origin", "age"],
};
/** What a page of a kind can be, whatever happens. */
export const traitsFor = kind => TRAIT_KINDS[kind] ?? TRAITS;

/** The line of a page as a change of the story. What a person holds is said about the object. */
export function changeOf({ line, value, event }, id, names) {
  const change = { event_id: event, subject: id, kind: line, value: { kind: "text", text: tidy(value) }, believed_by: null };
  if (line === "holder") change.value = { kind: "page", id: value };
  if (line === "holds") Object.assign(change, { subject: value, kind: "holder", value: { kind: "page", id } });
  if (line === "here") Object.assign(change, { subject: value, kind: "place", value: { kind: "text", text: names[id] } });
  if (line === "belief") Object.assign(change, { kind: "knowledge", believed_by: id });
  return change;
}

const wordsOf = text => new Set(text.toLocaleLowerCase().split(/[^\p{L}\p{N}]+/u).filter(word => word.length > 3));

/** The paragraph that shares the most words with the title of an event, or the first one. */
export function likelyPassage(title, quotes) {
  const words = wordsOf(title);
  const scores = quotes.map(quote => [...wordsOf(quote)].filter(word => words.has(word)).length);
  return Math.max(0, scores.indexOf(Math.max(...scores)));
}

export function createAdditions() {
  let events = [];
  let changes = [];
  let traits = [];
  const isFilled = item => Boolean(tidy(item.title ?? item.value));
  return {
    isFilled,
    events: () => events,
    changes: () => changes,
    traits: () => traits,
    addTrait(item) { traits.push(item); return item; },
    addEvent(item) { events.push(item); return item; },
    addChange(item) { changes.push(item); return item; },
    /** What was said to hold from an event goes with it. */
    drop(item) {
      events = events.filter(other => other !== item);
      traits = traits.filter(other => other !== item);
      changes = changes.filter(other => other !== item && other.event !== item.key);
    },
    dirty: () => [...events, ...changes, ...traits].some(isFilled),
    /** What to send. An event without its passage cannot be written: `missing` says so. */
    values(id, names, missing) {
      const added = events.filter(isFilled);
      if (added.some(({ anchor }) => !anchor)) throw new Error(missing);
      return {
        added_events: added.map(({ key, anchor, title, state, participants, place }) => ({
          key, anchor, title: tidy(title), state, participants, place: state === "planned" ? { kind: "unknown" } : place })),
        added_changes: changes.filter(isFilled).map(item => changeOf(item, id, names)),
        added_traits: traits.filter(isFilled).map(({ kind, value }) => ({ subject: id, kind, value: tidy(value) })),
      };
    },
    /** The added lines whose event has gone from the story. */
    lost(known) {
      const keys = new Set([...known, ...events.map(({ key }) => key)]);
      return changes.filter(item => isFilled(item) && !keys.has(item.event));
    },
    clear() { events = []; changes = []; traits = []; },
  };
}
