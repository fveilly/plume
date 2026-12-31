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

/** The marks beside the passages that have a note, and the light on the passage of the open one.
    Nothing is written in the text. */
export function createNoteMarks({ editor, layer, label, pick }) {
  let spans = [], lit = null, enabled = false, measured = null, frame, timer;

  function measure() {
    const key = JSON.stringify([layoutOf(editor), spans, lit]);
    if (measured?.key === key && measured.text === editor.value) return measured;
    const light = spans.find(({ id }) => id === lit);
    return measured = measureEditor(editor, (lineAt, _height, selectionRects) => ({
      key, text: editor.value,
      lines: marksByLine(spans.map(({ id, start, end }) => ({ id, ...lineAt(start, end) }))),
      light: light ? selectionRects(light.start, light.end) : [],
    }));
  }

  function draw() {
    frame = undefined;
    layer.hidden = !enabled || !spans.length || !editor.clientHeight;
    if (layer.hidden) { layer.replaceChildren(); return; }
    const { lines, light } = measure();
    const box = editor.getBoundingClientRect();
    const parent = layer.parentElement.getBoundingClientRect();
    Object.assign(layer.style, { left: `${box.left - parent.left}px`, top: `${box.top - parent.top}px`,
      width: `${editor.clientWidth}px`, height: `${editor.clientHeight}px` });
    const { scrollTop, clientHeight } = editor;
    const seen = ({ top, height }) => top + height > scrollTop && top < scrollTop + clientHeight;
    const start = Math.max(0, parseFloat(getComputedStyle(editor).paddingInlineStart) - size - 5);
    // A button that stays keeps the focus of the keyboard.
    const buttons = new Map([...layer.querySelectorAll("button")].map(button => [button.dataset.notes, button]));
    const shown = lines.filter(seen).map(({ top, height, ids }) => {
      const notes = ids.join(" ");
      const button = buttons.get(notes) ?? document.createElement("button");
      if (!button.dataset.notes) {
        button.type = "button";
        button.dataset.notes = notes;
        button.innerHTML = '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 2.75h8a1.75 1.75 0 0 1 1.75 1.75v5A1.75 1.75 0 0 1 12 11.25H7.75l-3 2.5v-2.5H4A1.75 1.75 0 0 1 2.25 9.5v-5A1.75 1.75 0 0 1 4 2.75Z"/></svg>';
        button.addEventListener("click", () => pick(nextNote(ids, lit)));
      }
      const words = label(ids);
      button.title = words;
      button.setAttribute("aria-label", words);
      button.toggleAttribute("aria-current", ids.includes(lit));
      button.classList.toggle("is-many", ids.length > 1);
      Object.assign(button.style, { left: `${start}px`, top: `${top - scrollTop + (height - size) / 2}px` });
      return button;
    });
    for (const [notes, button] of buttons) if (!shown.some(kept => kept.dataset.notes === notes)) button.remove();
    for (const row of layer.querySelectorAll("span")) row.remove();
    const rows = light.filter(seen).map(rect => {
      const row = document.createElement("span");
      Object.assign(row.style, { left: `${rect.left - editor.scrollLeft}px`, top: `${rect.top - scrollTop}px`,
        width: `${rect.width}px`, height: `${rect.height}px` });
      return row;
    });
    layer.prepend(...rows);
    shown.forEach((button, index) => { if (layer.children[rows.length + index] !== button) layer.append(button); });
  }
  const schedule = () => { if (enabled && spans.length || !layer.hidden) frame ??= requestAnimationFrame(draw); };

  editor.addEventListener("scroll", schedule);
  watchSize(editor, schedule);
  return {
    /** The passages with a note, in the text of the editor. While the author types, the marks wait. */
    show(next, wait = 0) {
      clearTimeout(timer);
      timer = setTimeout(() => { spans = next; schedule(); }, wait);
    },
    light(id) { lit = id; schedule(); },
    setEnabled(value) { enabled = value; if (value) schedule(); else layer.hidden = true; },
  };
}
