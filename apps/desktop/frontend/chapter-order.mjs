/** The chapter that follows a chapter once it is `by` places further: null at the end, and undefined
    when it cannot go there. */
export function chapterAfter(chapters, id, by) {
  const from = chapters.findIndex(({ document_id }) => document_id === id);
  const to = from + by;
  if (from < 0 || to < 0 || to >= chapters.length) return undefined;
  return chapters.filter((_, index) => index !== from)[to]?.document_id ?? null;
}

/** The row a key leads to from another row, or undefined for a key that does not move. */
export function rowAfter(rows, from, key) {
  const index = rows.indexOf(from);
  if (index < 0) return undefined;
  const to = { ArrowUp: Math.max(0, index - 1), ArrowDown: Math.min(rows.length - 1, index + 1), Home: 0, End: rows.length - 1 }[key];
  return rows[to];
}

const THRESHOLD = 5;
const EDGE = 32;

/** Lets the author drag a chapter in the list. A press that does not move stays a click. `drop` gets
    the chapter and the one that follows it, and `redraw` puts the list back. */
export function createChapterDrag({ list, canDrag, drop, redraw }) {
  list.addEventListener("pointerdown", start => {
    const group = start.target.closest(".chapter-button")?.closest(".chapter-group");
    // A finger scrolls the list.
    if (!group || start.button !== 0 || start.pointerType === "touch" || !canDrag()) return;
    const following = () => group.nextElementSibling?.dataset.documentId ?? null;
    const before = following();
    const { pointerId } = start;
    let y = start.clientY;
    let isDragged = false;
    let frame = 0;

    function place() {
      const others = [...list.querySelectorAll(".chapter-group")].filter(other => other !== group);
      const next = others.find(other => {
        const box = other.getBoundingClientRect();
        return y < box.top + box.height / 2;
      }) ?? null;
      if (group.nextElementSibling !== next) list.insertBefore(group, next);
    }
    /** Scrolls a long list while the chapter is held at one of its ends. */
    function scroll() {
      const box = list.getBoundingClientRect();
      const past = y < box.top + EDGE ? y - box.top - EDGE : y > box.bottom - EDGE ? y - box.bottom + EDGE : 0;
      const top = list.scrollTop;
      if (past) list.scrollTop += Math.sign(past) * Math.min(14, 2 + Math.abs(past) / 4);
      if (list.scrollTop !== top) place();
      frame = requestAnimationFrame(scroll);
    }
    function move(event) {
      if (event.pointerId !== pointerId) return;
      // The list was drawn again, so this row is no longer in it.
      if (!group.isConnected) { stop(); return; }
      y = event.clientY;
      if (!isDragged) {
        if (Math.abs(y - start.clientY) < THRESHOLD) return;
        isDragged = true;
        list.setPointerCapture(pointerId);
        list.classList.add("is-ordering");
        group.classList.add("is-dragged");
        frame = requestAnimationFrame(scroll);
      }
      place();
    }
    function stop() {
      cancelAnimationFrame(frame);
      list.removeEventListener("pointermove", move);
      for (const name of ["pointerup", "pointercancel"]) list.removeEventListener(name, end);
      removeEventListener("keydown", cancel, true);
      list.classList.remove("is-ordering");
      group.classList.remove("is-dragged");
      if (list.hasPointerCapture(pointerId)) list.releasePointerCapture(pointerId);
    }
    function end({ type, pointerId: other }) {
      if (other !== pointerId) return;
      const isMoved = isDragged && group.isConnected && following() !== before;
      if (isDragged) {
        // Letting go is no click on the chapter.
        const ignore = event => { event.stopPropagation(); event.preventDefault(); };
        list.addEventListener("click", ignore, { capture: true, once: true });
        setTimeout(() => list.removeEventListener("click", ignore, { capture: true }));
      }
      const next = following();
      stop();
      if (isMoved && type === "pointerup") drop(group.dataset.documentId, next);
      else if (isMoved) redraw();
    }
    function cancel(event) {
      if (event.key !== "Escape" || !isDragged) return;
      event.preventDefault();
      event.stopPropagation();
      stop();
      redraw();
    }
    list.addEventListener("pointermove", move);
    for (const name of ["pointerup", "pointercancel"]) list.addEventListener(name, end);
    addEventListener("keydown", cancel, true);
  });
}
