/** What the notebook holds, read once for every place that shows it. A long text comes cut from the
    list: `whole` reads the rest. Nothing here calls a model. */
export function createNoteStore({ request, projectId }) {
  const nothing = { notes: [], unreadable: [], shelves: { folders: [], notes: {} }, areShelvesLost: false, unsaved: [], binned: 0, failure: null, isRead: false };
  let held = nothing, project = null, turn = 0, lane = Promise.resolve();
  const followers = new Set();

  const ask = (operation, values = {}, of = projectId()) => request("notebook", { command: { operation, ...values } }, of);
  const tell = () => { for (const follower of followers) follower(held); };
  const byId = id => held.notes.find(note => note.id === id);
  const reference = ({ id, sha256 }) => ({ id, sha256 });

  /** One change after the other, so that each names the state the one before left. */
  function inTurn(work) {
    const run = lane.then(work, work);
    lane = run.catch(() => {});
    return run;
  }

  async function reload() {
    const asked = projectId(), mine = ++turn;
    if (asked !== project) { held = nothing; project = asked; tell(); }
    if (!asked) return;
    try {
      const { notes, unreadable, shelves, unsaved, binned } = await ask("list", {}, asked);
      if (mine !== turn || projectId() !== asked) return;
      held = { notes, unreadable, shelves: shelves ?? nothing.shelves, areShelvesLost: !shelves, unsaved, binned, failure: null, isRead: true };
    } catch (error) {
      if (mine !== turn || projectId() !== asked) return;
      held = { ...held, failure: String(error?.message ?? error) };
    }
    tell();
  }

  /** Puts a note that was just written in the list, without reading the others again. */
  function absorb(note) {
    const known = byId(note.id);
    if (!known || JSON.stringify(known.scope) !== JSON.stringify(note.scope)) return reload();
    // An older reading under way would bring the text of before back.
    turn += 1;
    const seen = { ...note, place: known.place, bytes: new Blob([note.body]).size };
    held = { ...held, notes: [seen, ...held.notes.filter(({ id }) => id !== note.id)], unsaved: held.unsaved.filter(({ id }) => id !== note.id) };
    tell();
  }

  /** Changes what is said of a note, and not its text. False when it changed elsewhere meanwhile. */
  const amend = (id, change) => inTurn(async () => {
    const note = byId(id);
    if (!note) return false;
    const { outcome, note: now } = await ask("amend", { expected: reference(note), change });
    if (outcome === "saved") await absorb(now);
    else await reload();
    return outcome === "saved";
  });

  /** A change of the folders, the tags, the links and the favorites. */
  const arrange = (...changes) => inTurn(async () => {
    const of = projectId();
    const { shelves } = await ask("arrange", { changes }, of);
    if (projectId() !== of) return;
    held = { ...held, shelves, areShelvesLost: false };
    tell();
  });

  /** Asks for something a note goes through: the bin, the archive of its texts. */
  const move = (operation, note, values = {}) => inTurn(async () => {
    const result = await ask(operation, { expected: reference(note), ...values });
    await reload();
    return result;
  });

  return {
    ask, reload, absorb, amend, arrange, move, inTurn, byId,
    follow(follower) { followers.add(follower); },
    get held() { return held; },
    get project() { return project; },
    shelf: id => ({ folder: null, favorite: false, tags: [], links: [], variant_of: null, ...held.shelves.notes[id] }),
    /** The note with all its text. Null when it is gone. */
    async whole(id) {
      const note = byId(id);
      if (note && !note.cut) return note;
      const { note: found } = await ask("open", { id });
      return found ? { ...note, ...found, cut: false } : null;
    },
  };
}
