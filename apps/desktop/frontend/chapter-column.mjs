const LEAST = 180;
const MOST = 420;
const SHARE = .4;
const STEP = 16;

/** The width the author asks for, kept between what a title needs and what the page can give. */
export function columnWidth(asked, available) {
  return Math.round(Math.max(LEAST, Math.min(asked, MOST, available * SHARE)));
}

/** The column of the chapters: the author sets its width, and can put it away. Focus mode hides it
    too, without a change to what is kept here. `isTight` tells that the assistant needs its place.
    The column then stays away unless the author asks for it there, which is kept apart. */
export function createChapterColumn({ workspace, column, handle, storage, changed, isTight = () => false, name = "chapters" }) {
  let isHidden = storage.getItem(`plume.${name}-hidden`) === "true";
  let isBesideChat = storage.getItem(`plume.${name}-beside-chat`) === "true";

  const bounds = () => workspace.getBoundingClientRect();

  /** The styles hold a kept width within a smaller window, so that a larger one gives it back. */
  function show(width) {
    workspace.classList.toggle("chapters-sized", width !== null);
    if (width === null) workspace.style.removeProperty("--chapter-width");
    else workspace.style.setProperty("--chapter-width", `${width}px`);
  }
  function resize(asked) {
    const width = columnWidth(asked, bounds().width);
    show(width);
    storage.setItem(`plume.${name}-width`, String(width));
  }
  function describe() {
    if (!column.offsetWidth) return;
    handle.setAttribute("aria-valuemin", String(LEAST));
    handle.setAttribute("aria-valuemax", String(columnWidth(Infinity, bounds().width)));
    handle.setAttribute("aria-valuenow", String(column.offsetWidth));
  }

  show(Number(storage.getItem(`plume.${name}-width`)) || null);
  const observer = new ResizeObserver(describe);
  observer.observe(column);
  observer.observe(workspace);

  handle.addEventListener("pointerdown", event => {
    if (event.button !== 0) return;
    handle.setPointerCapture(event.pointerId);
    event.preventDefault();
  });
  handle.addEventListener("pointermove", event => {
    if (handle.hasPointerCapture(event.pointerId)) resize(event.clientX - bounds().left);
  });
  handle.addEventListener("dblclick", () => {
    storage.removeItem(`plume.${name}-width`);
    show(null);
  });
  handle.addEventListener("keydown", event => {
    const asked = { ArrowLeft: column.offsetWidth - STEP, ArrowRight: column.offsetWidth + STEP, Home: LEAST, End: MOST }[event.key];
    if (asked === undefined) return;
    event.preventDefault();
    resize(asked);
  });
  return {
    isHidden: () => isTight() ? !isBesideChat : isHidden,
    toggle() {
      if (isTight()) {
        isBesideChat = !isBesideChat;
        storage.setItem(`plume.${name}-beside-chat`, String(isBesideChat));
      } else {
        isHidden = !isHidden;
        storage.setItem(`plume.${name}-hidden`, String(isHidden));
      }
      changed();
    },
  };
}
