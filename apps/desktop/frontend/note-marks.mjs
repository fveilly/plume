import { layoutOf, measureEditor, watchSize } from "./find.mjs";

/** The marks of the notes that begin on the same line, as one. */
export function marksByLine(marks) {
  const lines = new Map();
  for (const mark of marks) {
    if (mark.top === undefined || mark.top === null) continue;
    const line = lines.get(mark.top);
    if (line) line.ids.push(mark.id);
    else lines.set(mark.top, { top: mark.top, height: mark.height, ids: [mark.id] });
  }
  return [...lines.values()].sort((left, right) => left.top - right.top);
}

/** The note a mark opens: the one after the open note when it is among its notes, else the first. */
export const nextNote = (ids, open) => ids[(ids.indexOf(open) + 1) % ids.length];

const size = 14;
const bubble = '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2.75h8a1.75 1.75 0 0 1 1.75 1.75v5A1.75 1.75 0 0 1 12 11.25H7.75l-3 2.5v-2.5H4A1.75 1.75 0 0 1 2.25 9.5v-5A1.75 1.75 0 0 1 4 2.75Z"/></svg>';

/** The marks beside the passages that have a note, and the light on the passage of the open one.
    Pointing at a mark shows its notes and their passage. `point` shows them in the list instead, and
    answers whether the list is there. Nothing is written in the text. */
export function createNoteMarks({ editor, layer, card, label, pick, preview, point }) {
  let spans = [], lit = null, enabled = false, measured = null, frame, timer;
  let shown = null, pointed = null, waiting;
  // The passage of the note that is being written. Null lights nothing, undefined leaves the others.
  let held;

  function close() {
    clearTimeout(waiting);
    if (!shown) return;
    shown = pointed = null;
    point(null);
    card.hidden = true;
    card.replaceChildren();
    schedule();
  }
  const leave = () => { clearTimeout(waiting); waiting = setTimeout(close, 220); };

  function open(button) {
    clearTimeout(waiting);
    if (shown === button || !button.isConnected) return;
    const notes = button.dataset.notes.split(" ");
    if (point(notes)) {
      shown = button;
      pointed = notes.includes(lit) ? lit : notes[0];
      schedule();
      return;
    }
    const parts = notes.map(id => preview(id, close)).filter(Boolean);
    if (!parts.length) { close(); return; }
    shown = button;
    pointed = notes.includes(lit) ? lit : notes[0];
    card.replaceChildren(...parts);
    card.hidden = false;
    card.scrollTop = 0;
    place();
    schedule();
  }
  /** Under the line of the mark, or above it when there is more room. */
  function place() {
    const frame = card.offsetParent.getBoundingClientRect(), mark = shown.getBoundingClientRect();
    const above = mark.top - frame.top - 16, below = frame.bottom - mark.bottom - 16;
    const isUnder = below >= Math.min(card.scrollHeight, 220) || below >= above;
    card.style.maxHeight = `${Math.max(80, Math.min(320, isUnder ? below : above))}px`;
    card.style.left = `${Math.max(8, Math.min(mark.left - frame.left, frame.width - card.offsetWidth - 8))}px`;
    // The text can still grow when its Markdown is drawn. The side near the mark does not move.
    card.style.top = isUnder ? `${mark.bottom - frame.top + 8}px` : "auto";
    card.style.bottom = isUnder ? "auto" : `${frame.bottom - mark.top + 8}px`;
  }

  layer.addEventListener("pointerover", event => {
    const button = event.target.closest("button");
    if (!button || event.pointerType === "touch") return;
    clearTimeout(waiting);
    waiting = setTimeout(() => open(button), shown ? 0 : 120);
  });
  layer.addEventListener("focusin", event => { if (event.target.matches(":focus-visible")) open(event.target); });
  card.addEventListener("pointerover", event => {
    clearTimeout(waiting);
    const id = event.target.closest("[data-note-id]")?.dataset.noteId;
    if (id && id !== pointed) { pointed = id; schedule(); }
  });
  // The words selected in the text stay selected when a button of the card is pressed.
  layer.addEventListener("mousedown", event => event.preventDefault());
  card.addEventListener("mousedown", event => { if (event.target.closest("button")) event.preventDefault(); });
  card.addEventListener("click", event => {
    const id = event.target.closest("[data-note-id]")?.dataset.noteId;
    if (!id || event.target.closest("a, button") || !getSelection().isCollapsed) return;
    close();
    pick(id);
  });
  for (const part of [layer, card]) {
    part.addEventListener("pointerout", event => { if (!card.contains(event.relatedTarget) && !event.relatedTarget?.closest?.("#note-marks button")) leave(); });
    part.addEventListener("focusout", event => {
      if (!layer.contains(event.relatedTarget) && !card.contains(event.relatedTarget) && !card.matches(":hover")) leave();
    });
    part.addEventListener("keydown", event => {
      if (event.key !== "Escape" || !shown) return;
      event.preventDefault();
      event.stopPropagation();
      if (card.contains(event.target)) shown.focus({ preventScroll: true });
      close();
    });
  }

  function measure() {
    const key = JSON.stringify([layoutOf(editor), enabled, spans, held, pointed ?? lit]);
    if (measured?.key === key && measured.text === editor.value) return measured;
    const light = held === undefined ? enabled && spans.find(({ id }) => id === (pointed ?? lit)) : held;
    return measured = measureEditor(editor, (lineAt, _height, selectionRects) => ({
      key, text: editor.value,
      lines: marksByLine((enabled ? spans : []).map(({ id, start, end }) => ({ id, ...lineAt(start, end) }))),
      light: light ? selectionRects(light.start, light.end) : [],
      fresh: held?.isNew ? lineAt(held.start, held.end) : null,
    }));
  }

  function draw() {
    frame = undefined;
    layer.hidden = !(enabled && spans.length || held) || !editor.clientHeight;
    // A passage that is only being written about takes no room from the page: its words would move.
    const isPassing = !(enabled && spans.length);
    layer.toggleAttribute("data-passing", isPassing);
    if (layer.hidden) { layer.replaceChildren(); close(); return; }
    const { lines, light, fresh } = measure();
    const box = editor.getBoundingClientRect();
    const parent = layer.parentElement.getBoundingClientRect();
    Object.assign(layer.style, { left: `${box.left - parent.left}px`, top: `${box.top - parent.top}px`,
      width: `${editor.clientWidth}px`, height: `${editor.clientHeight}px` });
    const { scrollTop, clientHeight } = editor;
    const seen = ({ top, height }) => top + height > scrollTop && top < scrollTop + clientHeight;
    const start = Math.max(0, parseFloat(getComputedStyle(editor).paddingInlineStart) - size - 5);
    // A button that stays keeps the focus of the keyboard.
    const buttons = new Map([...layer.querySelectorAll("button")].map(button => [button.dataset.notes, button]));
    const drawn = lines.filter(seen).map(({ top, height, ids }) => {
      const notes = ids.join(" ");
      const button = buttons.get(notes) ?? document.createElement("button");
      if (!button.dataset.notes) {
        button.type = "button";
        button.dataset.notes = notes;
        button.innerHTML = bubble;
        button.addEventListener("click", event => {
          if (ids.length > 1) {
            open(button);
            // Several notes: the author says which one. From the keyboard, the first is ready to be chosen.
            if (!card.hidden) { if (!event.detail) card.querySelector("button")?.focus({ preventScroll: true }); return; }
          }
          close();
          pick(nextNote(ids, lit));
        });
      }
      const words = label(ids);
      button.setAttribute("aria-label", words);
      button.toggleAttribute("aria-current", ids.includes(lit));
      button.classList.toggle("is-many", ids.length > 1);
      Object.assign(button.style, { left: `${start}px`, top: `${top - scrollTop + (height - size) / 2}px` });
      return button;
    });
    for (const [notes, button] of buttons) if (!drawn.some(kept => kept.dataset.notes === notes)) button.remove();
    for (const row of layer.querySelectorAll("span")) row.remove();
    const rows = light.filter(seen).map(rect => {
      const row = document.createElement("span");
      Object.assign(row.style, { left: `${rect.left - editor.scrollLeft}px`, top: `${rect.top - scrollTop}px`,
        width: `${rect.width}px`, height: `${rect.height}px` });
      return row;
    });
    if (fresh && seen(fresh) && (start > 28 || !isPassing) && !lines.some(({ top }) => top === fresh.top)) {
      const mark = document.createElement("span");
      mark.className = "is-new";
      mark.innerHTML = bubble;
      Object.assign(mark.style, { left: `${start}px`, top: `${fresh.top - scrollTop + (fresh.height - size) / 2}px` });
      rows.push(mark);
    }
    layer.prepend(...rows);
    drawn.forEach((button, index) => { if (layer.children[rows.length + index] !== button) layer.append(button); });
    if (shown && !shown.isConnected) close();
  }
  const schedule = () => { if (enabled && spans.length || held || !layer.hidden) frame ??= requestAnimationFrame(draw); };

  editor.addEventListener("scroll", () => { close(); schedule(); });
  editor.addEventListener("input", close);
  watchSize(editor, schedule);
  return {
    /** The passages with a note, in the text of the editor. While the author types, the marks wait. */
    show(next, wait = 0) {
      clearTimeout(timer);
      timer = setTimeout(() => { spans = next; schedule(); }, wait);
    },
    light(id) { lit = id; schedule(); },
    /** Lights the passage of the note that is being written, at once, and no other. */
    hold(range) {
      if (held === range) return;
      held = range;
      close();
      cancelAnimationFrame(frame);
      draw();
    },
    setEnabled(value) { enabled = value; if (value) schedule(); else { if (!held) layer.hidden = true; close(); } },
  };
}
