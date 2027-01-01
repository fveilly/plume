/** How long a message stays: the time to notice it, then to read it. */
export const noticeTime = text => Math.min(20000, 4000 + 70 * text.length);

/** A message at the bottom of the window. It always leaves by itself, and only waits while the
    author points at it. Whether the page has the focus says nothing: it loses it to the menu bar. */
export function createNotice({ root, text, close, action, clock = globalThis }) {
  let timer, over = false;

  function run() {
    clock.clearTimeout(timer);
    if (!root.hidden && !over) timer = clock.setTimeout(hide, noticeTime(text.textContent));
  }
  function hide() {
    clock.clearTimeout(timer);
    over = false;
    root.hidden = true;
  }
  const near = value => () => { over = value; run(); };
  root.addEventListener("pointerenter", near(true));
  root.addEventListener("pointerleave", near(false));
  root.addEventListener("focusin", near(true));
  root.addEventListener("focusout", near(false));
  close.addEventListener("click", hide);

  return {
    /** `act` is what the button of the message does. Without one, the message has no button. Good
        news does not look like an error. `label` names the button. */
    show(message, act = null, good = false, label = "") {
      text.textContent = message;
      root.classList.toggle("good", good);
      if (act) action.textContent = label;
      action.hidden = !act;
      action.onclick = act && (() => { hide(); act(); });
      root.hidden = false;
      run();
    },
    hide,
  };
}
