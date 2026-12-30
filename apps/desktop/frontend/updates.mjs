import { t } from "./localization.mjs";

const DAY = 86400000;

/** The changes of a version, as the changelog lists them: one line for each, with or without a dash. */
export const changeLines = text => text.split(/\r?\n/u).map(line => line.replace(/^\s*[-*]\s+/u, "").trim()).filter(Boolean);

/** New versions of Plume. It only tells the author: they choose when to update.
    `buttons` show that a version is waiting, `look` is the unasked question to GitHub, and `leave`
    saves the work, then runs what it is given. */
export function createUpdates({ dialog, buttons, element, invoke, look, channel, leave, say, clock = globalThis }) {
  const part = name => dialog.querySelector(`[data-part="${name}"]`);
  const now = part("now"), later = part("later"), status = part("status"), progress = part("progress");
  let found = null, loading = false, ready = false, stopped = false, timer = null;

  function draw() {
    for (const button of buttons) {
      button.hidden = !found;
      button.textContent = found ? t("update-available", { version: found.version }) : "";
    }
    if (!found) return;
    part("title").textContent = t("update-available", { version: found.version });
    part("current").textContent = t("update-current", { version: found.current });
    const lines = changeLines(found.changes);
    part("changes").replaceChildren(...lines.map(line => element("li", line)));
    part("changes").hidden = !lines.length;
    now.disabled = loading;
    later.textContent = t(loading ? "cancel" : "update-later");
    progress.hidden = !loading;
  }
  function keep(version) {
    if (version?.version !== found?.version) ready = false;
    found = version;
    draw();
  }
  function open() {
    if (!found || dialog.open) return;
    status.textContent = "";
    draw();
    dialog.showModal();
    now.focus();
  }

  async function update() {
    if (loading) return;
    status.textContent = "";
    try {
      if (!ready) {
        loading = true;
        stopped = false;
        progress.removeAttribute("value");
        status.textContent = t("update-downloading");
        draw();
        ready = await invoke("download_update", { progress: channel(percent => { progress.value = percent; }) });
        status.textContent = "";
      }
    } catch (error) {
      status.textContent = String(error?.message ?? error);
    } finally {
      loading = false;
      draw();
    }
    if (!ready || stopped || !dialog.open) return;
    dialog.close();
    await leave(() => invoke("install_update"));
  }
  function cancel(event) {
    if (!loading) return dialog.close();
    // The answer of the download closes the wait.
    event?.preventDefault();
    stopped = true;
    void invoke("cancel_update");
  }
  now.addEventListener("click", update);
  later.addEventListener("click", () => cancel());
  dialog.addEventListener("cancel", event => { if (loading) cancel(event); });
  for (const button of buttons) button.addEventListener("click", open);

  /** Looks without a word: a computer without a connection is not a problem to report. */
  const quietly = () => look().then(version => { if (!loading && !dialog.open) keep(version); }, () => {});

  return {
    open,
    /** The author asked, so they get an answer in any case. */
    async check() {
      if (loading) return open();
      say(t("update-looking"), true);
      keep(await invoke("check_update"));
      if (!found) return say(t("update-none"), true);
      say(null);
      open();
    },
    /** Looks now, then each day that Plume stays open, or no longer does. */
    watch(on) {
      if (on === (timer !== null)) return;
      clock.clearInterval(timer);
      timer = on ? clock.setInterval(quietly, DAY) : null;
      if (on) void quietly();
    },
  };
}
