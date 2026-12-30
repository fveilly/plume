import { measureEditor, watchSize } from "./find.mjs";

export function visibleLines(rowCount, lineHeight, padding, scrollTop, viewportHeight) {
  const first = Math.max(0, Math.floor((scrollTop - padding) / lineHeight));
  const end = Math.min(rowCount, Math.ceil((scrollTop + viewportHeight - padding) / lineHeight));
  return Array.from({ length: Math.max(0, end - first) }, (_, index) => {
    const row = first + index;
    return { number: row + 1, top: padding + row * lineHeight - scrollTop };
  });
}

export function createLineNumbers(editor, gutter) {
  let rowCount;
  let frame;
  let lineHeight;
  let padding;
  let needsMeasure = true;

  function draw() {
    frame = undefined;
    if (gutter.hidden || !editor.clientHeight) return;
    if (needsMeasure) {
      const style = getComputedStyle(editor);
      lineHeight = parseFloat(style.lineHeight);
      padding = parseFloat(style.paddingTop);
      const bottom = parseFloat(style.paddingBottom);
      rowCount = measureEditor(editor, (_lineAt, height) =>
        Math.max(1, Math.round((height - padding - bottom) / lineHeight)));
      // The prompt under the page begins at this column too.
      gutter.closest(".editor-frame").style.setProperty("--line-digits", String(rowCount).length);
      needsMeasure = false;
    }

    const marks = document.createDocumentFragment();
    for (const { number, top } of visibleLines(rowCount, lineHeight, padding, editor.scrollTop, editor.clientHeight)) {
      const mark = document.createElement("span");
      mark.textContent = String(number);
      mark.style.top = `${top}px`;
      marks.append(mark);
    }
    gutter.replaceChildren(marks);
  }

  function schedule() {
    if (!gutter.hidden) frame ??= requestAnimationFrame(draw);
  }

  function refresh() {
    needsMeasure = true;
    schedule();
  }

  editor.addEventListener("scroll", schedule);
  watchSize(editor, refresh);
  return {
    refresh,
    setEnabled(enabled) {
      if (gutter.hidden === !enabled) return;
      gutter.hidden = !enabled;
      refresh();
    },
  };
}
