/** How long a message stays: the time to notice it, then to read it. */
export const noticeTime = text => Math.min(20000, 4000 + 70 * text.length);

/** A message at the bottom of the window. It leaves by itself once the author has had the time to
    read it: the time only runs while they are in Plume and away from the message. */
export function createNotice({ root, text, close, action, view = window, clock = globalThis }) {
  let timer, present = view.document.hasFocus(), over = false;

  function run() {
    clock.clearTimeout(timer);
    if (!root.hidden && present && !over) timer = clock.setTimeout(hide, noticeTime(text.textContent));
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
  view.addEventListener("focus", () => { present = true; run(); });
  view.addEventListener("blur", () => { present = false; run(); });
  close.addEventListener("click", hide);

  return {
    /** `act` is what the button of the message does. Without one, the message has no button. Good
        news does not look like an error. */
    show(message, act = null, good = false) {
      text.textContent = message;
      root.classList.toggle("good", good);
      action.hidden = !act;
      action.onclick = act && (() => { hide(); act(); });
      root.hidden = false;
      run();
    },
    hide,
  };
}
