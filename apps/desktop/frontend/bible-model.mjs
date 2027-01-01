/** What the Story Bible shows at a glance, worked out from the outline Rust gives: nothing here
    reads a file, calls a model or knows the page. */
import { folded } from "./note-parts.mjs";

/** The kinds Plume creates, in the order of the overview. Any other is the author's own word. */
const KINDS = ["character", "location", "object", "institution"];
/** More marks than this cannot be told apart, or pointed at. */
export const MOST_MARKS = 60;

/** The groups of the side list and of the overview: the kinds, then the categories of the author. A
    page is in one of them only. `{ id, kind, name, rows }`, `name` for a category of the author. */
export function groupsOf(rows, view = null) {
  const own = (view?.categories ?? []).map(({ id, name }) => ({ id, kind: null, name, rows: [] }));
  const byId = new Map(own.map(group => [group.id, group]));
  const kinds = new Map();
  for (const row of rows) {
    const category = byId.get(view?.members?.[row.id]);
    if (category) { category.rows.push(row); continue; }
    if (!kinds.has(row.kind)) kinds.set(row.kind, { id: row.kind, kind: row.kind, name: null, rows: [] });
    kinds.get(row.kind).rows.push(row);
  }
  const rank = kind => KINDS.includes(kind) ? KINDS.indexOf(kind) : KINDS.length;
  return [...[...kinds.values()].sort((left, right) => rank(left.kind) - rank(right.kind) || left.kind.localeCompare(right.kind)), ...own];
}

const byName = (left, right) => left.name.localeCompare(right.name);
/** How much the book comes back to each page. Without a count, by name. */
const byPresence = (left, right) => (right.chapters ?? 0) - (left.chapters ?? 0) || (right.mentions ?? 0) - (left.mentions ?? 0) || byName(left, right);
export const sorts = ["presence", "name"];
export const filters = ["all", "here", "written", "unwritten"];
export const sortRows = (rows, sort = "presence") => rows.toSorted(sort === "name" ? byName : byPresence);
const keeps = { all: () => true, here: row => Boolean(row.here), written: row => row.written, unwritten: row => !row.written };
export const filterRows = (rows, filter = "all") => rows.filter(keeps[filter]);

/** The pages whose name or other names have the words looked for. `same` are those that go by exactly
    these words: with more than one, nothing says which the author means. `by` has the other name that
    led to a page whose own name does not have the words. */
export function findPages(rows, query) {
  const key = folded(query).trim();
  const by = new Map();
  if (!key) return { rows, same: [], by };
  const names = row => [row.name, ...row.aliases ?? []];
  const has = name => folded(name).includes(key);
  const found = rows.filter(row => names(row).some(has));
  const same = found.filter(row => names(row).some(name => folded(name) === key));
  for (const row of found) if (!has(row.name)) by.set(row.id, row.aliases.find(has));
  return { rows: [...same, ...found.filter(row => !same.includes(row))], same, by };
}

/** What is known of a page in the book: how often it is named, or only the events on record. */
export const measureOf = strip => strip.some(([, mentions]) => mentions) ? "mentions" : strip.length ? "events" : null;

/** The marks of a strip, one for each chapter, or for a few neighbours of the same volume in a long
    book: `{ chapters, mentions, events, parts, isUnread }`. The chapters are places in the book. */
export function marksOf(strip, chapters, bookOf = () => null, most = MOST_MARKS) {
  const known = new Map(strip.map(([chapter, ...counts]) => [chapter, counts]));
  const runs = [];
  chapters.forEach((chapter, index) => {
    const book = bookOf(chapter.id);
    if (!runs.length || runs.at(-1).book !== book) runs.push({ book, chapters: [] });
    runs.at(-1).chapters.push(index);
  });
  const size = Math.max(1, Math.ceil(chapters.length / Math.max(1, most - runs.length + 1)));
  const marks = [];
  for (const { book, chapters: run } of runs) {
    // Neighbours that are as many as the others, rather than a few left over at the end.
    const count = Math.ceil(run.length / size);
    for (let at = 0; at < count; at += 1) {
      const own = run.slice(Math.round(at * run.length / count), Math.round((at + 1) * run.length / count));
      const counts = own.map(index => known.get(index) ?? [0, 0, 0]);
      const sum = place => counts.reduce((total, row) => total + row[place], 0);
      marks.push({ book, isFirst: at === 0, chapters: own, mentions: sum(0), events: sum(1), parts: sum(2), isUnread: own.every(index => chapters[index].state !== "read") });
    }
  }
  return marks;
}

/** How dark a mark is, on one scale for every page: how often a chapter names it, or the mean of the
    chapters a mark stands for. */
export const steps = [1, 2, 4, 10];
export function shadeOf(mark, measure) {
  const mean = mark[measure] / mark.chapters.length;
  return mean ? [40, 58, 78, 100][Math.max(0, steps.findLastIndex(step => mean >= step))] : 0;
}

/** Where the arrows lead along a strip. */
export function markAfter(key, at, count) {
  const to = { ArrowLeft: at - 1, ArrowUp: at - 1, ArrowRight: at + 1, ArrowDown: at + 1, Home: 0, End: count - 1 }[key];
  return to === undefined ? null : Math.max(0, Math.min(count - 1, to));
}

/** Who is in a chapter: those who take part in what happens, apart from those who are only named. */
export function peopleHere(rows) {
  const here = rows.filter(row => row.here);
  const order = (left, right) => right.here[2] - left.here[2] || right.here[0] - left.here[0] || byName(left, right);
  return { part: here.filter(row => row.here[2] > 0).sort(order), named: here.filter(row => !row.here[2] && row.here[0] > 0).sort(order),
    told: here.filter(row => !row.here[2] && !row.here[0]).sort(order) };
}

/** The notes of the author about each page, from the links they made in the notebook. One note can be
    about several pages: it counts once in `all`. Archived notes stay out. `joined` leads from a page
    that another one took over to that one. */
export function notesAbout({ notes, shelves }, joined = {}) {
  const pages = new Map(), all = [];
  for (const note of notes) {
    if (note.state === "archived") continue;
    const links = (shelves.notes[note.id]?.links ?? []).filter(({ kind }) => kind === "page");
    if (!links.length) continue;
    all.push(note);
    for (const link of links) {
      const id = joined[link.id] ?? link.id;
      if (!pages.has(id)) pages.set(id, []);
      if (!pages.get(id).includes(note)) pages.get(id).push(note);
    }
  }
  return { pages, all };
}

/** What the bible can say of its own state in a few words. `null` when there is nothing to say. */
export function analysisState({ running = null, scenes = 0, unread = 0, pending = 0, ended = null }) {
  if (running) return { id: running.stopping ? "stopping" : "running", count: Math.min(running.read + 1, running.total), total: running.total };
  if (!scenes) return null;
  if (ended && pending) return { id: ended === "stopped" ? "stopped" : "incomplete", count: pending };
  if (unread === scenes) return { id: "never" };
  return pending ? { id: "stale", count: pending } : { id: "current" };
}

/** Where the author has been, with the way back to each place as it was. `moment` takes what the
    place on screen looks like when it is left. */
export function createTrail(most = 50) {
  let past = [], next = [];
  const move = (from, to, here) => {
    if (!from.length) return null;
    to.push(here);
    return from.pop();
  };
  return {
    leave(here) { past.push(here); if (past.length > most) past.shift(); next = []; },
    back: here => move(past, next, here),
    forward: here => move(next, past, here),
    get canBack() { return past.length > 0; },
    get canForward() { return next.length > 0; },
    clear() { past = []; next = []; },
  };
}

/** The last pages opened, the newest first. */
export const recentPages = (known, id, most = 8) => [id, ...known.filter(other => other !== id)].slice(0, most);

/** What changes of a page between two points of the book: the lines that go, come and stay. Each line
    is `{ key, name, text, since }`. */
export function betweenStates(before, after) {
  const rows = new Map();
  const add = (lines, side) => {
    for (const { key, name, text, since } of lines) {
      if (!rows.has(key)) rows.set(key, { key, name, before: [], after: [] });
      rows.get(key)[side].push({ text, since });
    }
  };
  add(before, "before");
  add(after, "after");
  const words = items => items.map(({ text }) => text).sort().join("\n");
  return [...rows.values()].map(row => ({ ...row, isSame: words(row.before) === words(row.after) }));
}
