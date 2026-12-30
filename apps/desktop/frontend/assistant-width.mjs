/** What each side needs to stay usable. The styles stack the panes when both do not fit. */
export const EDITOR_LEAST = 460;
export const CHAT_LEAST = 320;
const LINE = 1;
const STEP = 16;
const KEY = "plume.assistant-pixels";
/** The width was a share of the frame before. */
const SHARE_KEY = "plume.assistant-width";

/** The widths the author can give the assistant in a frame. */
export function chatBounds(frame) {
  return { least: CHAT_LEAST, most: Math.round(Math.max(CHAT_LEAST, Math.min(frame * .55, frame - LINE - EDITOR_LEAST))) };
}

/** The width of the assistant: the one asked for, or else a share of the frame that stops growing. */
export function chatWidth(asked, frame) {
  const { least, most } = chatBounds(frame);
  const wanted = asked ?? Math.min(580, Math.max(420, frame * .3));
  return Math.round(Math.max(least, Math.min(wanted, most)));
}

/** The line between the page and the assistant. A smaller window narrows the assistant for a time, and
    only a width the author chose is kept. */
export function createAssistantWidth({ frame, divider, storage }) {
  const stored = key => Number(storage.getItem(key)) || null;
  let pixels = stored(KEY);
  let share = pixels ? null : stored(SHARE_KEY);
  if (share) share = Math.max(25, Math.min(55, share));

  function show() {
    const available = frame.getBoundingClientRect().width;
    if (!available) return;
    const { least, most } = chatBounds(available);
    const width = chatWidth(pixels ?? (share && available * share / 100), available);
    frame.style.setProperty("--assistant-size", `${width}px`);
    divider.setAttribute("aria-valuemin", String(least));
    divider.setAttribute("aria-valuemax", String(most));
    divider.setAttribute("aria-valuenow", String(width));
  }
  function choose(asked) {
    pixels = chatWidth(asked, frame.getBoundingClientRect().width);
    share = null;
    storage.setItem(KEY, String(pixels));
    storage.removeItem(SHARE_KEY);
    show();
  }
  function reset() {
    pixels = share = null;
    for (const key of [KEY, SHARE_KEY]) storage.removeItem(key);
    show();
  }

  new ResizeObserver(show).observe(frame);
  divider.addEventListener("pointerdown", event => {
    if (event.button !== 0) return;
    divider.setPointerCapture(event.pointerId);
    event.preventDefault();
  });
  divider.addEventListener("pointermove", event => {
    // A press alone, such as a double-click, chooses nothing.
    if (divider.hasPointerCapture(event.pointerId) && event.movementX) choose(frame.getBoundingClientRect().right - event.clientX);
  });
  divider.addEventListener("dblclick", reset);
  divider.addEventListener("keydown", event => {
    const { least, most } = chatBounds(frame.getBoundingClientRect().width);
    const now = Number(divider.getAttribute("aria-valuenow"));
    const asked = { ArrowLeft: now + STEP, ArrowRight: now - STEP, Home: least, End: most }[event.key];
    if (asked === undefined && event.key !== "Enter") return;
    event.preventDefault();
    if (event.key === "Enter") reset();
    else choose(asked);
  });
}
