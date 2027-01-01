import { folded, isStray, noteDocument, noteWords } from "./note-parts.mjs";

/** The lists of the notebook. Each one is a way to look at the same notes: none holds a copy. */
export const views = ["unfiled", "recent", "favorite", "todo", "all", "book"];
const mostRecent = 50;
const none = { folder: null, favorite: false, tags: [], links: [], variant_of: null };
const shelfOf = (shelves, id) => ({ ...none, ...shelves.notes[id] });
const isActive = note => note.state !== "archived";
const isLinked = note => note.scope.kind !== "free";

const rules = {
  /** An idea that has no place yet. Nothing was written on it to put it here. */
  unfiled: (note, shelf) => isActive(note) && !isLinked(note) && !shelf.folder,
  recent: isActive,
  favorite: (note, shelf) => isActive(note) && shelf.favorite,
  todo: note => note.state === "open" && (note.kind === "todo" || isStray(note)),
  all: isActive,
  book: note => isActive(note) && isLinked(note),
  archive: note => !isActive(note),
};

/** The notes of a view, the last changed first. `view` is a name above, `folder:<id>` or `tag:<name>`. */
export function viewNotes(notes, shelves, view) {
  const [name, ...rest] = view.split(":"), value = rest.join(":");
  const rule = name === "folder" ? (note, shelf) => isActive(note) && shelf.folder === value
    : name === "tag" ? (note, shelf) => isActive(note) && shelf.tags.some(tag => folded(tag) === folded(value))
      : rules[name];
  const found = notes.filter(note => rule(note, shelfOf(shelves, note.id)))
    .sort((left, right) => right.modified_at_unix_ms - left.modified_at_unix_ms || left.id.localeCompare(right.id));
  return name === "recent" ? found.slice(0, mostRecent) : found;
}

/** Keeps to one kind and to one volume. A note about no volume stays in none of them. */
export const sifted = (notes, { kind = "", book = "" }, bookId) =>
  notes.filter(note => (!kind || note.kind === kind) && (!book || bookId(note) === book));

/** The folders in the order they are read, with how deep each one is. One whose parent is gone, or
    that a file changed by hand put inside itself, stands at the top. */
export function folderRows(folders) {
  const byName = (left, right) => left.name.localeCompare(right.name);
  const known = new Map(folders.map(folder => [folder.id, folder])), rows = [], seen = new Set();
  const walk = (folder, depth) => {
    if (seen.has(folder.id)) return;
    seen.add(folder.id);
    rows.push({ ...folder, depth });
    for (const child of folders.filter(({ parent }) => parent === folder.id).sort(byName)) walk(child, depth + 1);
  };
  for (const folder of folders.filter(({ parent }) => !known.has(parent)).sort(byName)) walk(folder, 0);
  for (const folder of folders) walk(folder, 0);
  return rows;
}

/** The names from the top down to a folder. */
export function folderPath(folders, id) {
  const path = [];
  for (let folder = folders.find(item => item.id === id); folder && path.length < 50; folder = folders.find(item => item.id === folder.parent)) path.unshift(folder.name);
  return path;
}

/** The folders a folder can go into: not itself, and none of those inside it. */
export function folderTargets(folders, id) {
  const inside = new Set([id]);
  for (const row of folderRows(folders)) if (inside.has(row.parent)) inside.add(row.id);
  return folderRows(folders).filter(folder => !inside.has(folder.id));
}

/** The tags in use and how many active notes have each one, whatever its capitals and accents. */
export function tagCounts(notes, shelves) {
  const tags = new Map();
  for (const note of notes.filter(isActive)) for (const tag of shelfOf(shelves, note.id).tags) {
    const known = tags.get(folded(tag)) ?? { name: tag, count: 0 };
    known.count += 1;
    tags.set(folded(tag), known);
  }
  return [...tags.values()].sort((left, right) => left.name.localeCompare(right.name));
}

/** The notes that lead to this one. */
export const backlinks = (notes, shelves, id) => notes.filter(note => shelfOf(shelves, note.id).links.some(link => link.kind === "note" && link.id === id));

/** The note and those that try it another way, the first one first. */
export function variantsOf(notes, shelves, id) {
  const root = shelfOf(shelves, id).variant_of ?? id;
  const family = notes.filter(note => note.id === root || shelfOf(shelves, note.id).variant_of === root);
  return family.length > 1 ? family.sort((left, right) => left.created_at_unix_ms - right.created_at_unix_ms) : [];
}

const common = new Set(("avec dans pour plus sans sous leur leurs elle elles nous vous mais cette comme tout tous toute toutes etre avoir fait faire " +
  "encore alors aussi dont meme entre quand apres avant that this with from have they them their there what when which would could about into " +
  "were been will your para pero como este esta esto estos estas desde cuando donde sobre entre todo todos toda todas " +
  "etait etaient sont sera serait avait avaient peut deux rien jamais toujours puis donc vers chez cela celui celle ceux autre autres tres bien " +
  "more some than only just also very does estaba estaban habia habian tiene tienen siempre nunca solo otro otra otros otras").split(" "));
const tellingWords = text => new Set((folded(text).match(/[\p{L}\p{N}]{4,}/gu) ?? []).filter(word => !common.has(word)));

/** Notes that may bear on this one, each with the reason why. It is worked out here, from what is
    already on the screen, and no model is asked. A note about another volume is never offered: two
    characters of a saga can share a name. */
export function relatedNotes(note, notes, shelves, bookId, most = 5) {
  const own = shelfOf(shelves, note.id), book = bookId(note);
  const known = new Set([note.id, own.variant_of, ...own.links.map(({ id }) => id)]);
  const others = notes.filter(other => isActive(other) && !known.has(other.id) && shelfOf(shelves, other.id).variant_of !== (own.variant_of ?? note.id))
    .filter(other => { const theirs = bookId(other); return !book || !theirs || book === theirs; });
  const words = tellingWords(`${note.title ?? ""} ${note.body}`);
  // A word half the notebook uses brings nothing together.
  const uses = new Map(), said = new Map();
  for (const other of others) {
    const theirs = tellingWords(`${other.title ?? ""} ${other.body}`);
    said.set(other.id, theirs);
    for (const word of theirs) if (words.has(word)) uses.set(word, (uses.get(word) ?? 0) + 1);
  }
  const isRare = word => uses.get(word) <= Math.max(2, others.length / 10);
  return others.map(other => {
    const shelf = shelfOf(shelves, other.id);
    const tags = shelf.tags.filter(tag => own.tags.some(mine => folded(mine) === folded(tag)));
    const shared = [...words].filter(word => said.get(other.id).has(word) && isRare(word));
    const document = noteDocument(note);
    const isNear = Boolean(document) && noteDocument(other) === document;
    const reason = isNear ? { name: "chapter" } : tags.length ? { name: "tag", words: tags.slice(0, 2) }
      : shared.length > 1 ? { name: "words", words: shared.slice(0, 3) } : null;
    return { note: other, reason, weight: (isNear ? 4 : 0) + tags.length * 3 + Math.min(shared.length, 5) };
  }).filter(({ reason }) => reason)
    .sort((left, right) => right.weight - left.weight || noteWords(left.note).title.localeCompare(noteWords(right.note).title)).slice(0, most);
}
