/** Saves a text by itself while its author writes it. One save is under way at a time, and only the
    text it took is marked as saved: what was typed meanwhile goes with the next one.

    `write(text)` answers "saved", or "conflict" when the note changed elsewhere, and throws when it
    could not be written. `keep(text)` puts a text that was not written somewhere safe. */
export function createSaver({ write, keep, changed, isEmpty = () => false, delay = 600, clock = globalThis }) {
  let text = null, saved = null, status = "saved", running = null, timer, message = "";

  const same = (left, right) => JSON.stringify(left) === JSON.stringify(right);
  const isDirty = () => !same(text, saved);
  function say(next, why = "") {
    if (status === next && message === why) return;
    status = next;
    message = why;
    changed(status, message);
  }

  async function run() {
    clock.clearTimeout(timer);
    while (isDirty() && status !== "conflict") {
      if (isEmpty(text)) { say("empty"); return false; }
      const sent = text;
      say("saving");
      try {
        const outcome = await write(sent);
        if (outcome === "conflict") {
          say("conflict");
          await keep(text).catch(() => {});
          return false;
        }
        saved = sent;
      } catch (error) {
        say("failed", String(error?.message ?? error));
        await keep(text).catch(() => {});
        return false;
      }
    }
    if (status === "conflict") return false;
    say("saved");
    return true;
  }

  return {
    get status() { return status; },
    get message() { return message; },
    get text() { return text; },
    get saved() { return saved; },
    isDirty,
    /** Starts with what is on the disk, or null for a note that is not there yet. */
    open(known) { clock.clearTimeout(timer); text = saved = known; say("saved"); },
    typed(next) {
      text = next;
      if (status === "conflict") { clock.clearTimeout(timer); timer = clock.setTimeout(() => void keep(text).catch(() => {}), delay); return; }
      if (running) return;
      if (!isDirty()) { clock.clearTimeout(timer); say("saved"); return; }
      say("unsaved");
      clock.clearTimeout(timer);
      timer = clock.setTimeout(() => void this.flush(), delay);
    },
    /** What is on the disk now says `known`: the text typed since stays to be saved. */
    rebase(known) { saved = known; if (!isDirty()) say("saved"); },
    /** The note changed elsewhere, and both texts are wanted. */
    dispute() { clock.clearTimeout(timer); say("conflict"); return keep(text).catch(() => {}); },
    /** Saves now. False when something is left that is not on the disk. */
    async flush() {
      running ??= run().finally(() => { running = null; });
      const done = await running;
      return done && !isDirty() ? true : done ? this.flush() : false;
    },
  };
}
