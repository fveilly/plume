import { drawTextDiff } from "./disk-changes.mjs";
import { dayLabel, historyDays, historyTime, replyTime } from "./history-days.mjs";
import { t } from "./localization.mjs";

/** The earlier versions of a chapter: what each one had, and the way to bring one back.
    `restore` makes a version the text of the chapter again. */
export function createVersionsWindow({ dialog, element, request, copy, restore, draw = drawTextDiff }) {
  const find = name => dialog.querySelector(`[data-part="${name}"]`);
  const [heading, empty, body, list, then, diff, error, copyButton, restoreButton, closeButton]
    = ["heading", "empty", "body", "list", "then", "diff", "error", "copy", "restore", "close"].map(find);
  let chapter = null;
  /** The version on the right, with its text once it is read. */
  let shown = null;
  let busy = false;

  function update() {
    const ready = shown?.text != null && !busy;
    copyButton.disabled = restoreButton.disabled = !ready;
    closeButton.disabled = busy;
    for (const row of list.querySelectorAll("button")) {
      row.disabled = busy;
      if (row.dataset.id === shown?.version.revision_id) row.setAttribute("aria-current", "true");
      else row.removeAttribute("aria-current");
    }
  }

  function fail(reason) {
    error.textContent = reason?.message ?? String(reason);
    error.hidden = false;
  }

  async function show(version) {
    const choice = shown = { version, text: null };
    error.hidden = true;
    copyButton.textContent = t("versions-copy");
    update();
    try {
      const text = await request("version_text", { document_id: chapter.binding.document_id, revision_id: version.revision_id });
      // The author has selected another one since.
      if (shown !== choice) return;
      choice.text = text;
      then.textContent = t("versions-then", { date: replyTime(version.recorded_at_unix_ms) });
      draw(diff, element, text, chapter.text);
      const change = diff.querySelector('[data-kind="change"]');
      diff.scrollTop = change ? change.offsetTop - 60 : 0;
    } catch (reason) {
      if (shown === choice) fail(reason);
    }
    update();
  }

  function row(version) {
    const button = element("button");
    button.type = "button";
    button.dataset.id = version.revision_id;
    button.append(element("span", historyTime(version.recorded_at_unix_ms)));
    if (version.end !== "pause") button.append(element("small", t(`versions-end-${version.end}`)));
    button.addEventListener("click", () => void show(version));
    const item = element("li");
    item.append(button);
    return item;
  }

  closeButton.addEventListener("click", () => dialog.close());
  dialog.addEventListener("cancel", event => { if (busy) event.preventDefault(); });
  dialog.addEventListener("close", () => {
    chapter = shown = null;
    list.replaceChildren();
    diff.replaceChildren();
  });
  copyButton.addEventListener("click", async () => {
    try {
      await copy(shown.text);
      copyButton.textContent = t("versions-copied");
    } catch (reason) { fail(reason); }
  });
  restoreButton.addEventListener("click", async () => {
    if (busy || shown?.text == null) return;
    busy = true;
    error.hidden = true;
    update();
    try {
      await restore(chapter, shown.version);
      dialog.close();
    } catch (reason) {
      fail(reason);
    } finally {
      busy = false;
      update();
    }
  });

  return {
    async open(opened, name) {
      const versions = await request("chapter_versions", { document_id: opened.binding.document_id });
      chapter = opened;
      shown = null;
      heading.textContent = t("versions-title", { chapter: name });
      empty.hidden = versions.length > 0;
      body.hidden = copyButton.hidden = restoreButton.hidden = !versions.length;
      error.hidden = true;
      list.replaceChildren(...historyDays(versions, version => version.recorded_at_unix_ms).map(day => {
        const group = element("section"), rows = element("ol");
        rows.append(...day.rows.map(row));
        group.append(element("h3", dayLabel(day)), rows);
        return group;
      }));
      update();
      dialog.showModal();
      if (versions.length) await show(versions[0]);
    },
  };
}
