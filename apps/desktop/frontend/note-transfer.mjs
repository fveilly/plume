import { t } from "./localization.mjs";
import { noteWords } from "./note-parts.mjs";

const shownAround = 240;

/** What goes in a page, and where. At the end, the text stands in a paragraph of its own. */
export function insertion(page, text, caret = null) {
  if (caret !== null) return { from: caret, to: caret, value: text };
  const from = page.trimEnd().length;
  return { from, to: from, value: `${from ? "\n\n" : ""}${text.trim()}` };
}

/** The text of a scene made from a note, under its name when it has one. */
export const sceneText = (name, text) => name ? `## ${name}\n\n${text.trim()}` : text.trim();

/** Puts a copy of a note in the book, where the author says, after they read exactly what goes
    there. The note stays as it is. `book` is the open manuscript. */
export function createNoteTransfer({ $, element, book, confirm, notify, whole, propose }) {
  const dialog = $("note-transfer"), where = $("transfer-where"), chapters = $("transfer-chapter"), name = $("transfer-name");
  let job = null, looking = 0;

  const needsChapter = () => ["end", "scene"].includes(where.value);
  const needsName = () => ["scene", "chapter"].includes(where.value);
  function fail(message = "") {
    $("transfer-error").textContent = message;
    $("transfer-error").hidden = !message;
  }

  /** Reads the destination as it is now, and shows what it would become. */
  async function look() {
    const mine = ++looking;
    $("transfer-chapter-row").hidden = !needsChapter();
    $("transfer-name-row").hidden = !needsName();
    $("transfer-apply").disabled = true;
    const kind = where.value, text = job.text;
    try {
      const target = kind === "chapter" ? null : await book.read(kind === "cursor" ? null : chapters.value);
      if (mine !== looking || !job) return;
      const edit = kind === "chapter" ? { from: 0, value: text.trim() } : kind === "scene" ? { from: target.text.trimEnd().length, value: `\n\n${target.separator}\n\n${sceneText(name.value.trim(), text)}` }
        : insertion(target.text, text, kind === "cursor" ? target.caret : null);
      job.target = target;
      job.edit = edit;
      const before = target?.text.slice(Math.max(0, edit.from - shownAround), edit.from) ?? "", after = kind === "cursor" ? target.text.slice(edit.from, edit.from + shownAround) : "";
      const shown = $("transfer-preview");
      shown.replaceChildren(element("span", before, "muted"), element("ins", edit.value), element("span", after, "muted"));
      $("transfer-place").textContent = [target?.name ?? name.value.trim(), t("carnet-send-source", { title: noteWords(job.note).title })].filter(Boolean).join(" · ");
      shown.querySelector("ins").scrollIntoView({ block: "nearest" });
      $("transfer-apply").disabled = kind === "chapter" && !name.value.trim();
    } catch (error) { if (mine === looking) fail(String(error?.message ?? error)); }
  }

  async function start(kind, note, selection) {
    if (!note || dialog.open) return;
    if (kind === "page") { await toPage(note, selection); return; }
    if (!await book.save()) { notify(t("carnet-send-unsaved")); return; }
    const { list, open, hasCaret } = book.places();
    job = { note, text: selection ?? note.body, target: null, edit: null, isDone: false };
    const choices = [...hasCaret ? ["cursor"] : [], ...list.length ? ["end", "scene"] : [], "chapter"];
    where.replaceChildren(...choices.map(choice => new Option(t(`carnet-send-${choice}`), choice)));
    chapters.replaceChildren(...list.map(({ id, title }) => new Option(title, id, false, id === open)));
    name.value = selection ? "" : note.title ?? "";
    $("transfer-private").hidden = note.ai !== "private" && !note.reveal;
    fail();
    dialog.showModal();
    await look();
  }

  async function apply() {
    const { note, text, target, edit } = job, kind = where.value;
    $("transfer-apply").disabled = true;
    fail();
    try {
      const now = await whole(note.id);
      if (now?.sha256 !== note.sha256) { fail(t("carnet-send-source-changed")); return; }
      if (target) {
        const latest = await book.read(kind === "cursor" ? null : chapters.value);
        // The author agreed to something else: they read it again first.
        if (latest.mark !== target.mark) { await look(); fail(t("carnet-send-changed")); return; }
      }
      const heading = name.value.trim();
      const finish = await book.insert({ kind, target, edit, name: heading, text: kind === "scene" ? sceneText(heading, text) : text.trim() });
      job = null;
      // The text behind the window cannot be written in while the window is open.
      dialog.close("sent");
      await finish();
    } catch (error) { fail(String(error?.message ?? error)); }
    finally { if (job) $("transfer-apply").disabled = false; }
  }

  async function toPage(note, selection) {
    const text = element("div");
    text.append(element("p", t("carnet-send-page-help")), element("pre", selection ?? note.body, "carnet-sent-text"));
    if (!await confirm(t("carnet-send-page").replace(/…$/u, ""), text, t("carnet-send-page-confirm"))) return;
    await propose({ name: selection ? "" : note.title ?? "", body: selection ?? note.body });
  }

  for (const control of [where, chapters]) control.addEventListener("change", () => { fail(); void look(); });
  name.addEventListener("input", () => void look());
  dialog.querySelector("form").addEventListener("submit", event => { event.preventDefault(); void apply(); });
  $("transfer-cancel").addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => { job = null; looking += 1; });
  return { kinds: ["text", "page"], start };
}
