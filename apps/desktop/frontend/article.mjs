/** What a page of the Story Bible tells a reader, drawn from the events the book gives it. */

/** A page with no more events than this tells all of them. */
const SHORT = 12;
/** Longer pages have one part for about this many events, within these bounds. */
const EVENTS_PER_PART = 25;
const [FEWEST_PARTS, MOST_PARTS] = [2, 8];
/** The events a part tells. The others stay in the list for the author. */
const TOLD = 4;
const MOST_RELATIONS = 6;
/** How much a change says about the course of a life. */
const WEIGHT = { relationship: 3, condition: 3, role: 3, holder: 2, knowledge: 1, place: 1 };

const escaped = text => text.replace(/[.*+?^${}()|[\]\\]/gu, "\\$&");
const wordOf = (names, flags) => new RegExp(`(?<![\\p{L}\\p{N}])(?:${names.map(escaped).join("|")})(?![\\p{L}\\p{N}])`, flags);

/** A title without the marks around its slanted words. */
export const plainTitle = title => title.replace(/(?<![\p{L}\p{N}])([_*]{1,2})(?=\S)([^_*]+?)\1(?![\p{L}\p{N}])/gu, "$2");

/** The text cut where it names other pages: strings, and `{ text, id }` for the first mention of
    each page not in `seen` yet. */
export function linkNames(text, names, self, seen = new Set()) {
  const known = new Map(Object.entries(names).filter(([id]) => id !== self).map(([id, name]) => [name, id]));
  if (!known.size) return [text];
  const parts = [];
  let end = 0;
  for (const { 0: name, index } of text.matchAll(wordOf([...known.keys()].sort((a, b) => b.length - a.length), "gu"))) {
    const id = known.get(name);
    if (seen.has(id)) continue;
    seen.add(id);
    if (index > end) parts.push(text.slice(end, index));
    parts.push({ text: name, id });
    end = index + name.length;
  }
  if (end < text.length) parts.push(text.slice(end));
  return parts;
}

const chapterOf = (sheet, event) => sheet.passages[event.id]?.source?.document_id ?? null;
const happened = event => event.placed && event.state === "occurred";

function weight(event, sheet, name) {
  const { title } = sheet.passages[event.id];
  // The words of a name that are not a title: "Fogg" stands for "Phileas Fogg".
  const own = name.split(/\s+/u).filter(word => /^\p{Lu}[\p{L}'’-]{2,}/u.test(word));
  return (own.length && wordOf(own, "u").test(title) ? 2 : 0)
    + Math.max(0, ...event.changes.map(({ predicate, believed_by }) => believed_by ? 0 : WEIGHT[predicate] ?? 1))
    + Math.min(event.participants.length, 3) / 2 - (event.recalled ? 1 : 0);
}

/** The history of a page, in story order: `{ chapters, before, events }` for each part. `before`
    marks what the book only looks back on. `bookOf` keeps the books of a saga apart. */
export function historyParts(sheet, name, bookOf = () => null) {
  const events = sheet.events.filter(event => happened(event) && sheet.passages[event.id]);
  if (events.length <= SHORT) return events.length ? [{ chapters: [], before: false, events }] : [];
  const start = events.findIndex(event => !event.recalled);
  const before = start < 0 ? events : events.slice(0, start);
  const rest = events.slice(before.length);
  const count = new Set(rest.map(event => chapterOf(sheet, event))).size;
  const parts = Math.min(MOST_PARTS, Math.max(FEWEST_PARTS, Math.round(rest.length / EVENTS_PER_PART)));
  const each = Math.max(1, Math.ceil(count / parts));
  const cut = before.length ? [{ chapters: [], before: true, events: before }] : [];
  for (const event of rest) {
    const chapter = chapterOf(sheet, event);
    let last = cut.at(-1);
    const isNew = chapter && !last?.chapters.includes(chapter);
    if (!last || last.before || isNew && (last.chapters.length >= each || last.chapters.length && bookOf(last.chapters[0]) !== bookOf(chapter))) {
      last = { chapters: [], before: false, events: [] };
      cut.push(last);
    }
    if (chapter && !last.chapters.includes(chapter)) last.chapters.push(chapter);
    last.events.push(event);
  }
  return cut.map(part => {
    const told = part.events.map((event, index) => ({ event, index, weight: weight(event, sheet, name) }))
      .sort((a, b) => b.weight - a.weight || a.index - b.index).slice(0, TOLD).sort((a, b) => a.index - b.index);
    return { ...part, events: told.map(({ event }) => event) };
  });
}

/** The pages that share the most events with this one: `{ id, says, together, since }`. */
export function relationsOf(sheet, id) {
  const others = new Map();
  const other = page => {
    if (!others.has(page)) others.set(page, { id: page, says: [], isLinked: false, together: 0, since: null });
    return others.get(page);
  };
  for (const event of sheet.events.filter(happened)) {
    if (!event.participants.includes(id)) continue;
    for (const page of event.participants) {
      if (page === id || !sheet.names[page]) continue;
      const row = other(page);
      row.together += 1;
      if (!event.recalled) row.since ??= event.id;
    }
  }
  for (const { subject_id, predicate, value, believed_by } of sheet.standing) {
    if (predicate !== "relationship" || believed_by) continue;
    if (value.kind === "entity") {
      const page = subject_id === id ? value.entity.entity_id : subject_id;
      if (page !== id && sheet.names[page]) other(page).isLinked = true;
    } else if (value.kind === "text" && subject_id === id) {
      const [page] = linkNames(value.text, sheet.names, id).filter(part => part.id);
      if (!page) continue;
      other(page.id).isLinked = true;
      // The name alone says nothing more.
      if (value.text.trim() !== page.text) other(page.id).says.push(value.text);
    }
  }
  return [...others.values()].filter(row => row.isLinked || row.together > 1)
    .sort((a, b) => b.together - a.together || b.isLinked - a.isLinked).slice(0, MOST_RELATIONS)
    .map(({ isLinked, ...row }) => row);
}

/** The chapters where something happens to the page, in the order of the book. */
export function presence(sheet, chapters) {
  const seen = new Set(sheet.events.filter(event => event.state === "occurred" && !event.recalled).map(event => chapterOf(sheet, event)));
  const present = chapters.filter(chapter => seen.has(chapter));
  const first = present.length ? sheet.events.filter(event => event.state === "occurred" && !event.recalled && chapterOf(sheet, event) === present[0])
    .reduce((a, b) => sheet.passages[b.id].source.byte_range.start < sheet.passages[a.id].source.byte_range.start ? b : a) : null;
  return { first: first?.id ?? null, present: present.length, of: chapters.length };
}
