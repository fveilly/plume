export function scanMatches(text, query, start, end) {
  const result = { count: 0, current: 0, previous: null, next: null };
  if (!query) return result;

  const literal = query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  let first;
  let last;
  for (const match of text.matchAll(new RegExp(literal, "giu"))) {
    last = { start: match.index, end: match.index + match[0].length };
    first ??= last;
    result.count += 1;
    if (last.start === start && last.end === end) result.current = result.count;
    if (last.end <= start) result.previous = last;
    if (last.start >= end) result.next ??= last;
  }
  result.previous ??= last ?? null;
  result.next ??= first ?? null;
  return result;
}

/** The font of an element, part by part: with high contrast on, Windows leaves the short form empty. */
const fontOf = styles => Object.fromEntries(["fontFamily", "fontSize", "fontWeight", "fontStyle", "fontStretch", "lineHeight"]
  .map(name => [name, styles[name]]));

/** The width inside the scroll bar. `clientWidth` rounds it, and a part of a pixel can change
    where a line breaks. */
const innerWidth = editor => editor.getBoundingClientRect().width - (editor.offsetWidth - editor.clientWidth);

/** What decides where each word of the editor is drawn. */
export function layoutOf(editor) {
  const styles = getComputedStyle(editor);
  return [innerWidth(editor), ...Object.values(fontOf(styles)), styles.padding, styles.letterSpacing].join("/");
}

/** Tells what is drawn over the text that its font or its size changed, which can leave the editor
    at the same size. */
export const typographyChanged = editor => editor.dispatchEvent(new Event("typographychange"));

/** Calls `changed` when what is drawn over the text may have to move. The lines change with the
    width of the text, and their place with the width of the page, which can grow alone. */
export function watchSize(editor, changed) {
  editor.addEventListener("typographychange", changed);
  const observer = new ResizeObserver(changed);
  observer.observe(editor);
  observer.observe(editor.parentElement);
}

export function measureEditor(editor, measure) {
  const styles = getComputedStyle(editor);
  const mirror = document.createElement("div");
  mirror.className = "find-measure";
  Object.assign(mirror.style, {
    width: `${innerWidth(editor)}px`,
    padding: styles.padding,
    ...fontOf(styles),
    letterSpacing: styles.letterSpacing,
    tabSize: styles.tabSize,
    direction: styles.direction,
    whiteSpace: styles.whiteSpace,
    overflowWrap: styles.overflowWrap,
  });
  // Keep the last empty line measurable when the source ends with a newline.
  const text = editor.value;
  mirror.textContent = !text || text.endsWith("\n") ? `${text}\u200b` : text;
  document.body.append(mirror);
  try {
    const range = document.createRange();
    const bounds = mirror.getBoundingClientRect();
    const setRange = (start, end) => {
      range.setStart(mirror.firstChild, start);
      range.setEnd(mirror.firstChild, end);
    };
    const lineAt = (start, end = start) => {
      setRange(start, end);
      let line = range.getClientRects()[0];
      let useRightEdge = false;
      if (!line?.height && start === end) {
        if (start < mirror.firstChild.length) {
          range.setEnd(mirror.firstChild, start + 1);
        } else if (start > 0) {
          range.setStart(mirror.firstChild, start - 1);
          useRightEdge = true;
        }
        line = range.getClientRects()[0];
      }
      if (!line?.height) return null;
      return { left: (useRightEdge ? line.right : line.left) - bounds.left,
        top: line.top - bounds.top, bottom: line.bottom - bounds.top, height: line.height };
    };
    const selectionRects = (start, end) => {
      setRange(start, end);
      return Array.from(range.getClientRects(), rect => ({
        left: rect.left - bounds.left, top: rect.top - bounds.top,
        width: rect.width, height: rect.height,
      })).filter(rect => rect.width && rect.height);
    };
    return measure(lineAt, bounds.height, selectionRects);
  } finally {
    mirror.remove();
  }
}

export function revealMatch(editor, match) {
  if (editor.scrollHeight <= editor.clientHeight) return;

  // Selecting a range in a textarea does not scroll it in WebView2.
  measureEditor(editor, lineAt => {
    const line = lineAt(match.start, match.end);
    if (!line) return;
    const { top, bottom } = line;
    if (top < editor.scrollTop || bottom > editor.scrollTop + editor.clientHeight) {
      editor.scrollTop = top - (editor.clientHeight - line.height) / 2;
    }
  });
}

/** Shows a match while the focus is elsewhere: a textarea paints its selection only when focused. */
export function createFindMark(editor, layer) {
  let shown;

  function position() {
    layer.hidden = !shown || !editor.clientHeight;
    if (layer.hidden) return;
    const box = editor.getBoundingClientRect();
    const parent = layer.parentElement.getBoundingClientRect();
    Object.assign(layer.style, { left: `${box.left - parent.left}px`, top: `${box.top - parent.top}px`,
      width: `${editor.clientWidth}px`, height: `${editor.clientHeight}px` });
    layer.firstElementChild.style.transform = `translate(${-editor.scrollLeft}px, ${-editor.scrollTop}px)`;
  }

  function show(match) {
    shown = match;
    const rows = document.createElement("div");
    if (match && editor.clientHeight) {
      const rects = measureEditor(editor, (_line, _height, selectionRects) => selectionRects(match.start, match.end));
      rows.append(...rects.map(rect => {
        const row = document.createElement("span");
        for (const [property, value] of Object.entries(rect)) row.style[property] = `${value}px`;
        return row;
      }));
    }
    layer.replaceChildren(rows);
    position();
  }

  editor.addEventListener("focus", () => show(null));
  editor.addEventListener("scroll", () => { if (shown) position(); });
  watchSize(editor, () => { if (shown) show(shown); });
  return { show };
}
