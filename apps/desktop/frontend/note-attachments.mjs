import { aiTasks, sourceName, taskConfiguration, taskConnection } from "./ai-settings.mjs";
import { formatNumber, t } from "./localization.mjs";
import { folded, listNotes, noteDocument, noteWords } from "./note-parts.mjs";
import { excerptOf } from "./passage-preview.mjs";

/** The program accepts no more in one request. */
export const mostNotes = 12;

/** Tasks that send no note. They stop before sending instead of leaving it out in silence. */
const withoutNotes = ["council", "compare", "compare_reviews", "summarize", "check", "commit", "knowledge", "diagnostics"];
export const takesNotes = intent => !withoutNotes.includes(intent);

/** The same for a page without a notebook. */
export const noNotes = { references: () => [], context: () => ({}), sent() {}, stops: () => false, render() {}, check() {} };

const reference = ({ id, sha256 }) => ({ id, sha256 });

/** A note the author lets Plume add by itself can also be attached by hand. A setting this version
    does not know allows nothing. */
export const allowsRequest = ({ ai }) => ai === "on_request" || ai === "automatic";

/** The notes still attached once the notebook was read again, with what became of the others. */
export function followed(attached, notes) {
  const kept = [], gone = [];
  for (const note of attached) {
    const now = notes.find(({ id }) => id === note.id);
    if (now && allowsRequest(now)) kept.push(now);
    else gone.push(now ? "private" : "deleted");
  }
  return { kept, gone };
}

/** What stays attached after a request that took `sent`. A note attached since is for the next one. */
export const unsent = (attached, sent) => attached.filter(({ id }) => !sent.some(note => note.id === id));

/** How near a note is to what is open: its passage, then its scene, its chapter and its book. The
    others keep the order of the notebook. `signals` says which of these count. */
export function nearestFirst(notes, { document, scene = null, range = null }, signals = ["passage", "scene", "chapter", "book"]) {
  const isNear = {
    passage: ({ place }) => Boolean(range && place.state === "attached"
      && place.passage.byte_range.start < Math.max(range.end, range.start + 1) && range.start < place.passage.byte_range.end),
    scene: ({ place }) => Boolean(scene && (place.scene ?? place.passage?.scene)?.id === scene),
    chapter: () => true,
    book: () => false,
  };
  const distance = note => {
    if (note.scope.kind === "book") return signals.includes("book") ? 3 : 4;
    if (!document || noteDocument(note) !== document) return 4;
    const at = ["passage", "scene", "chapter"].findIndex(signal => signals.includes(signal) && isNear[signal](note));
    return at < 0 ? 4 : at;
  };
  return notes.map(note => ({ note, at: distance(note) })).sort((left, right) => left.at - right.at).map(({ note }) => note);
}

/** Where the notes would go: one name when every task runs on the same model, else one for each. */
export function destinations(ai) {
  const tasks = aiTasks.filter(task => task !== "page").map(task => ({
    task, name: [sourceName(ai, taskConnection(ai, task)), taskConfiguration(ai, task).model].filter(Boolean).join(" · "),
  }));
  return new Set(tasks.map(({ name }) => name)).size === 1 ? [{ name: tasks[0].name }] : tasks;
}

/** The notes of the notebook that go with the next request, and with that one alone. They are shown
    whole before it leaves. The program reads them again itself: what is kept here only names them. */
export function createNoteAttachments({ $, element, context, facts, read, notify, hint, startAfresh, whole, near = null }) {
  let attached = [], project = null, open = false, busy = false;
  const chip = $("note-chip"), count = $("note-chip-count"), card = $("note-context"), list = $("note-context-list");
  const picker = $("note-picker"), search = $("note-picker-search"), choices = $("note-picker-list");
  let offered = [];
  const said = number => number === 1 ? t("notes-attached-one") : t("notes-attached", { count: formatNumber(number) });
  const has = id => attached.some(note => note.id === id);
  const action = (label, run, kind = "text-button") => {
    const button = element("button", label, kind);
    button.type = "button";
    button.addEventListener("click", run);
    return button;
  };

  function row(note) {
    const item = element("li");
    const head = element("div", undefined, "note-context-head");
    const away = action(t("note-take-off"), () => {
      remove(note.id);
      (list.querySelector("button") ?? $("rewrite-instruction")).focus({ preventScroll: true });
    });
    away.setAttribute("aria-label", `${t("note-take-off")} · ${noteWords(note).title}`);
    head.append(element("span", facts(note), "note-facts"), away);
    item.append(head);
    // Exactly what is sent: the title when there is one, and the text whole.
    if (note.title) item.append(element("strong", note.title));
    item.append(element("p", note.body, "note-context-text"));
    if (note.reveal) item.append(element("p", t("note-attached-reveal"), "note-context-warning"));
    return item;
  }

  function draw() {
    const { ai } = context();
    chip.hidden = !attached.length;
    card.hidden = !attached.length || !open || busy;
    count.textContent = said(attached.length);
    count.setAttribute("aria-expanded", String(!card.hidden));
    count.disabled = $("note-chip-clear").disabled = busy;
    if (card.hidden) return;
    const focused = list.contains(document.activeElement);
    const { scrollTop } = card;
    list.replaceChildren(...attached.map(row));
    $("note-context-to").replaceChildren(...destinations(ai).map(({ task, name }) =>
      element("span", task ? `${t(`chatgpt-effort-${task}`)} : ${name}` : name)));
    card.scrollTop = scrollTop;
    if (focused) list.querySelector("button")?.focus({ preventScroll: true });
  }

  /** Prepares the next request with a note. Nothing is sent or asked. */
  function add(note) {
    if (!allowsRequest(note)) { hint(t("note-private-help")); return false; }
    if (project !== context().project) { attached = []; project = context().project; }
    if (!has(note.id)) {
      if (attached.length >= mostNotes) { notify(t("notes-too-many", { count: mostNotes })); return false; }
      attached = [...attached, note];
    }
    open = true;
    draw();
    return true;
  }
  /** The author sees all that would leave, and the list only holds the beginning of a long text. */
  async function attach(note, box) {
    const all = await whole(note.id).catch(notify);
    box.checked = box.checked && Boolean(all) && add({ ...all, place: note.place });
  }
  function remove(id) {
    attached = attached.filter(note => note.id !== id);
    draw();
  }

  /** The notebook was read again: the notes attached show what they say now. */
  function follow(notes, projectId) {
    if (!attached.length) return;
    if (project !== projectId) { attached = []; draw(); return; }
    const { kept, gone } = followed(attached, notes);
    kept.forEach((note, index) => {
      if (!note.cut) return;
      const before = attached.find(({ id }) => id === note.id);
      if (before.sha256 === note.sha256) { kept[index] = { ...note, body: before.body, cut: false }; return; }
      void whole(note.id).then(all => {
        if (all && attached.some(({ id, sha256 }) => id === all.id && sha256 === all.sha256)) {
          attached = attached.map(item => item.id === all.id ? { ...item, body: all.body, cut: false } : item);
          draw();
        }
      }).catch(() => {});
    });
    const isSame = !gone.length && kept.every((note, index) => note.sha256 === attached[index].sha256);
    attached = kept;
    if (gone.length) hint(t(gone.includes("private") ? "note-attached-private" : "note-attached-deleted"));
    // Seen again before it leaves with another text.
    if (!isSame) { open ||= !gone.length; draw(); }
  }

  function drawChoices() {
    const notes = listNotes(offered, { query: search.value });
    const eligible = notes.filter(allowsRequest);
    // Off until it is measured with authors: `near` tells what is open.
    const allowed = near && !search.value.trim() ? nearestFirst(eligible, near()) : eligible;
    choices.replaceChildren(...allowed.map(note => {
      const item = element("li"), label = element("label"), box = element("input"), words = element("span");
      box.type = "checkbox";
      box.checked = has(note.id);
      box.addEventListener("change", () => { if (box.checked) void attach(note, box); else remove(note.id); });
      const { title, rest } = noteWords(note);
      words.append(element("strong", title), element("small", [facts(note), excerptOf(rest.slice(0, 300), 80)].filter(Boolean).join(" · ")));
      label.append(box, words);
      item.append(label);
      return item;
    }));
    const hidden = offered.filter(note => note.state !== "archived" && !allowsRequest(note)).length;
    const empty = $("note-picker-empty");
    empty.hidden = Boolean(allowed.length);
    empty.textContent = t(folded(search.value).trim() ? "notebook-no-match" : "note-picker-empty");
    const others = $("note-picker-private");
    others.hidden = !hidden;
    others.textContent = hidden === 1 ? t("note-picker-private-one") : t("note-picker-private", { count: formatNumber(hidden) });
  }
  async function choose() {
    $("rewrite-actions").open = false;
    try { offered = await read(); }
    catch (error) { notify(error); return; }
    search.value = "";
    drawChoices();
    picker.showModal();
    search.focus();
  }

  count.addEventListener("click", () => { open = !open; draw(); });
  $("note-chip-clear").addEventListener("click", () => { attached = []; draw(); $("rewrite-instruction").focus(); });
  $("note-context-new").addEventListener("click", startAfresh);
  $("rewrite-note-action").addEventListener("click", () => void choose());
  search.addEventListener("input", drawChoices);
  picker.addEventListener("close", () => $("rewrite-instruction").focus());
  $("note-picker-close").addEventListener("click", () => picker.close());
  card.addEventListener("keydown", event => {
    if (event.key !== "Escape" || event.isComposing) return;
    event.preventDefault();
    event.stopPropagation();
    open = false;
    draw();
    count.focus();
  });

  return {
    add, follow, choose, localize: draw, allows: allowsRequest,
    /** What the request names. */
    references: () => attached.map(reference),
    /** The request took these notes: the next one starts without them. */
    sent(notes = []) {
      if (!notes.length) return;
      attached = unsent(attached, notes);
      open = attached.length > 0;
      draw();
    },
    /** Says why a task cannot start with notes attached. False when it can. */
    stops(intent) {
      if (!attached.length || takesNotes(intent)) return false;
      open = true;
      draw();
      notify(t("notes-not-for-task"));
      return true;
    },
    /** A request under way keeps its notes in sight, out of reach. */
    render(isBusy) { if (busy !== isBusy) { busy = isBusy; draw(); } },
  };
}
