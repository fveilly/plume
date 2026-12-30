/** Closer than this to the end, the author is following the conversation. */
const NEAR = 80;

/** Where the author reads in the messages, taken before they are drawn again. */
export function readingPosition(view, messages) {
  const top = view.getBoundingClientRect().top;
  const index = [...messages.children].findIndex(message => message.getBoundingClientRect().bottom > top);
  return {
    top: view.scrollTop,
    following: view.scrollHeight - view.scrollTop - view.clientHeight < NEAR,
    index,
    offset: index < 0 ? 0 : messages.children[index].getBoundingClientRect().top - top,
  };
}

/** Shows the messages from the right place once they are drawn. `place` is:
 * - "end": the author has just asked for something, or opened this conversation;
 * - "answer": an answer arrived. An author who follows sees it from its first line;
 * - "follow": the last message changed. An author who follows still sees the end;
 * - anything else: the message being read stays where it is. */
export function restoreReading(view, messages, before, place) {
  if (place === "end" || (before.following && ["answer", "follow"].includes(place))) {
    view.scrollTop = view.scrollHeight;
    const answer = messages.children[messages.children.length - 1];
    if (place !== "answer" || !answer) return;
    const hidden = view.getBoundingClientRect().top - answer.getBoundingClientRect().top;
    if (hidden > 0) view.scrollTop -= hidden + 8;
    return;
  }
  view.scrollTop = before.top;
  const message = messages.children[before.index];
  if (message) view.scrollTop += message.getBoundingClientRect().top - view.getBoundingClientRect().top - before.offset;
}

/** Keeps the end of the messages in sight while the prompt under them grows. An author who reads
    further up stays there. */
export function keepEnd(view) {
  const isAtEnd = () => view.scrollHeight - view.scrollTop - view.clientHeight < 2;
  let height = view.clientHeight;
  let wasAtEnd = isAtEnd();
  view.addEventListener("scroll", () => { if (view.clientHeight === height) wasAtEnd = isAtEnd(); });
  new ResizeObserver(() => {
    height = view.clientHeight;
    if (wasAtEnd) view.scrollTop = view.scrollHeight;
    else wasAtEnd = isAtEnd();
  }).observe(view);
}
