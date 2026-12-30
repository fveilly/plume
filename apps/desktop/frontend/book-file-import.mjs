import { chaptersOf } from "./books.mjs";
import { formatNumber, t } from "./localization.mjs";

/** A chapter ends where the next one of the file starts, wherever the author puts it. */
const endOf = (chapters, index, blocks) => chapters
  .reduce((end, { start }) => start > chapters[index].start && start < end ? start : end, blocks.length);

/** The headings a chapter opens with, on one line. */
export function openingTitle(blocks, start) {
  const titles = [];
  for (const { kind, text } of blocks.slice(start)) {
    if (kind === "heading") titles.push(text);
    else if (kind === "text") break;
  }
  return titles.join(" — ");
}

export const chapterWords = (chapters, index, blocks) => blocks
  .slice(chapters[index].start, endOf(chapters, index, blocks))
  .reduce((total, { words = 0 }) => total + words, 0);

/** Starts a chapter at one of the paragraphs. */
export function splitAt(chapters, blocks, start) {
  if (chapters.some(chapter => chapter.start === start)) return chapters;
  const place = chapters.findIndex((chapter, index) => chapter.start < start && start < endOf(chapters, index, blocks));
  if (place < 0) return chapters;
  return chapters.toSpliced(place + 1, 0, { start, title: openingTitle(blocks, start), included: chapters[place].included });
}

/** Whether a chapter goes on where the one before it in the list ends. */
export const followsPrevious = (chapters, index) => index > 0
  && !chapters.some(({ start }) => start > chapters[index - 1].start && start < chapters[index].start)
  && chapters[index - 1].start < chapters[index].start;

/** Adds a chapter to the end of the one before it. */
export function joinToPrevious(chapters, index) {
  const [before, own] = [chapters[index - 1], chapters[index]];
  if (!own || !followsPrevious(chapters, index)) return chapters;
  return chapters.toSpliced(index - 1, 2, { ...before, title: before.title || own.title, included: before.included || own.included });
}

/** Puts a chapter in the place of its neighbor, `by` lines further. */
export function moveChapter(chapters, index, by) {
  if (!chapters[index] || !chapters[index + by]) return chapters;
  const next = [...chapters];
  [next[index], next[index + by]] = [next[index + by], next[index]];
  return next;
}

/** The chapters as they are written: one without a title takes its number. */
export function namedChapters(chapters, name) {
  let number = 0;
  return chapters.map(chapter => {
    if (chapter.included) number += 1;
    return { ...chapter, title: chapter.title.trim() || name(number) };
  });
}

/** A Roman number above one, in capitals so that it is no word. */
const ROMAN = /^(?!I$)(?=[IVXLCD])(?:CD|D?C{0,3})(?:XC|XL|L?X{0,3})(?:IX|IV|V?I{0,3})$/;
/** Whether chapters look like the rest of a book: one alone, or a first one that is not chapter 1. */
export function areMore(chapters) {
  const [first, ...others] = chapters.filter(({ included }) => included);
  if (!first || !others.length) return Boolean(first);
  const [, number] = /^\s*(?:\p{L}+\s+)?(\d+|[IVXLCD]+)(?![\p{L}\d])/u.exec(first.title) ?? [];
  return Number(number) > 1 || ROMAN.test(number ?? "");
}

const language = tag => tag?.trim().toLowerCase().split(/[-_]/u)[0];
/** Whether the book says that it is in another language than the project. */
export const isForeign = (book, project) => Boolean(language(book)) && !["und", "mul"].includes(language(book)) && language(book) !== language(project);

/** Shows the chapters found in the file of a book, and lets the author correct them before they are written. */
export function createBookFileImport({ dialog, element, invoke, imported }) {
  const find = name => dialog.querySelector(`[data-part="${name}"]`);
  const [form, place, places, volume, title, first, notes, summary, list, error, status, submit] =
    ["form", "place", "places", "volume", "title", "first", "notes", "summary", "chapters", "error", "status", "submit"].map(find);
  let project = null;
  /** The volume that receives the chapters: null for the only book, and undefined for a new one. */
  let target = null;
  /** The chapters that volume has already. */
  let already = 0;
  const name = number => `${t("chapter")} ${formatNumber(already + number)}`;
  let blocks = [];
  let chapters = [];
  /** The starts of the chapters whose paragraphs are shown. */
  let unfolded = new Set();
  /** Files that were put together can be in the wrong order. */
  let canMove = false;
  let busy = false;

  function change(next, focus) {
    chapters = next;
    draw();
    list.querySelector(`[data-key="${focus}"]`)?.focus({ preventScroll: true });
    return document.activeElement?.dataset.key === focus;
  }
  const update = (index, values) => { chapters = chapters.with(index, { ...chapters[index], ...values }); };

  function drawParagraphs(index) {
    const { start } = chapters[index];
    const box = element("div", undefined, "book-file-paragraphs");
    if (followsPrevious(chapters, index)) {
      const join = element("button", t("book-file-join"), "text-button");
      join.type = "button";
      join.addEventListener("click", () => {
        const before = chapters[index - 1].start;
        unfolded.delete(start);
        change(joinToPrevious(chapters, index), `fold:${before}`);
      });
      box.append(join);
    }
    const lines = element("ol");
    let isFirst = true;
    blocks.slice(start, endOf(chapters, index, blocks)).forEach(({ kind, text }, offset) => {
      if (kind === "other") return;
      const line = element("li", undefined, `book-file-${kind}`);
      line.append(element("span", kind === "break" ? "* * *" : text));
      if (!isFirst && kind !== "break") {
        const at = start + offset;
        const split = element("button", t("book-file-split"), "text-button");
        split.type = "button";
        split.addEventListener("click", () => {
          unfolded.add(at);
          change(splitAt(chapters, blocks, at), `title:${at}`);
        });
        line.append(split);
      }
      if (kind !== "break") isFirst = false;
      lines.append(line);
    });
    box.append(lines);
    return box;
  }

  function drawChapter(chapter, index, number) {
    const row = element("li");
    row.toggleAttribute("data-left-out", !chapter.included);
    const kept = element("input");
    kept.type = "checkbox";
    kept.checked = chapter.included;
    kept.dataset.key = `kept:${chapter.start}`;
    kept.setAttribute("aria-label", `${t("book-file-keep")} · ${chapter.title || name(number)}`);
    kept.addEventListener("change", () => {
      update(index, { included: kept.checked });
      change(chapters, kept.dataset.key);
    });
    const field = element("input");
    field.type = "text";
    field.value = chapter.title;
    field.placeholder = chapter.included ? name(number) : t("book-file-front");
    field.autocomplete = "off";
    field.dataset.key = `title:${chapter.start}`;
    field.setAttribute("aria-label", t("chapter-title"));
    field.addEventListener("input", () => update(index, { title: field.value }));
    field.addEventListener("keydown", event => { if (event.key === "Enter") event.preventDefault(); });
    const words = element("span", `${formatNumber(chapterWords(chapters, index, blocks))} ${t("word-unit")}`, "muted");
    const fold = element("button", undefined, "book-file-fold");
    fold.type = "button";
    fold.dataset.key = `fold:${chapter.start}`;
    const isOpen = unfolded.has(chapter.start);
    fold.setAttribute("aria-expanded", String(isOpen));
    fold.title = t("book-file-show");
    fold.setAttribute("aria-label", `${t("book-file-show")} · ${chapter.title || name(number)}`);
    fold.addEventListener("click", () => {
      if (!unfolded.delete(chapter.start)) unfolded.add(chapter.start);
      change(chapters, fold.dataset.key);
    });
    const head = element("div", undefined, "book-file-chapter");
    head.append(kept, field, words);
    if (canMove) {
      const arrows = [["↑", "move-chapter-up", -1], ["↓", "move-chapter-down", 1]].map(([sign, label, by]) => {
        const arrow = element("button", sign, "books-arrow");
        arrow.type = "button";
        arrow.dataset.key = `${label}:${chapter.start}`;
        arrow.title = t(label);
        arrow.setAttribute("aria-label", `${t(label)} · ${chapter.title || name(number)}`);
        arrow.disabled = !chapters[index + by];
        arrow.addEventListener("click", () => {
          // At either end, only the way back is left.
          if (!change(moveChapter(chapters, index, by), arrow.dataset.key)) {
            change(chapters, `${by < 0 ? "move-chapter-down" : "move-chapter-up"}:${chapter.start}`);
          }
          document.activeElement.scrollIntoView({ block: "nearest" });
        });
        return arrow;
      });
      head.append(...arrows);
    }
    head.append(fold);
    row.append(head);
    if (isOpen) row.append(drawParagraphs(index));
    return row;
  }

  function draw() {
    let number = 0;
    list.replaceChildren(...chapters.map((chapter, index) => drawChapter(chapter, index, chapter.included ? ++number : number)));
    const words = chapters.reduce((total, chapter, index) => total + (chapter.included ? chapterWords(chapters, index, blocks) : 0), 0);
    summary.textContent = t("books-size").replace("%chapters%", formatNumber(number)).replace("%words%", formatNumber(words));
    submit.disabled = busy || !number;
  }

  function aim(book) {
    target = book;
    const isNew = book === undefined;
    already = isNew ? 0 : chaptersOf(project, book).length;
    volume.hidden = !isNew;
    first.hidden = !isNew || project.books.length > 0;
    draw();
  }
  function drawPlaces(book) {
    const options = [
      ...project.books.length
        ? project.books.map(({ id, title: label }) => [t("book-file-after").replace("%title%", () => label), id])
        : [[t("book-file-after-all"), null]],
      [t("book-file-new"), undefined],
    ];
    places.replaceChildren(...options.map(([label]) => element("option", label)));
    places.selectedIndex = options.findIndex(([, id]) => id === book);
    places.onchange = () => aim(options[places.selectedIndex][1]);
  }

  form.addEventListener("submit", async event => {
    event.preventDefault();
    if (busy || !chapters.some(({ included }) => included)) return;
    const own = title.value.trim();
    const isNew = target === undefined;
    if (isNew && !own) { title.focus(); return; }
    busy = true;
    error.hidden = true;
    status.textContent = t("book-file-writing");
    dialog.querySelectorAll("button, input, select").forEach(control => { control.disabled = true; });
    try {
      const workspace = await invoke("import_books", { request: {
        operation: "import_book_file", project_id: project.project_id, chapters: namedChapters(chapters, name),
        title: isNew ? own : null, book: target ?? null,
      } });
      dialog.close();
      await imported(workspace, isNew ? workspace.books.at(-1).id : target);
    } catch (reason) {
      error.textContent = reason?.message ?? String(reason);
      error.hidden = false;
    } finally {
      busy = false;
      status.textContent = "";
      dialog.querySelectorAll("button, input, select").forEach(control => { control.disabled = false; });
      draw();
    }
  });
  find("cancel").addEventListener("click", () => dialog.close());
  dialog.addEventListener("cancel", event => { if (busy) event.preventDefault(); });

  return {
    /** Shows what a file holds. Its chapters go into the open `book` when that one is empty, and
        otherwise the author says where. */
    open(into, found, book) {
      project = into;
      ({ blocks, chapters } = found);
      unfolded = new Set();
      canMove = found.files > 1;
      const isEmpty = !chaptersOf(project, book).length;
      const start = isEmpty || areMore(chapters) ? book : undefined;
      place.hidden = isEmpty;
      drawPlaces(start);
      title.value = found.title ?? "";
      const said = [
        ...canMove ? [t("book-file-order")] : [],
        ...found.is_pdf ? [t("book-file-pdf")] : [],
        ...found.has_changes ? [t("book-file-changes")] : [],
        ...isForeign(found.language, project.source_locale) ? [t("book-file-language")] : [],
        ...found.images ? [t("book-file-images").replace("%count%", formatNumber(found.images))] : [],
      ];
      notes.replaceChildren(...said.map(text => element("p", text)));
      error.hidden = true;
      aim(start);
      dialog.showModal();
      list.scrollTop = 0;
      (volume.hidden || title.value ? submit : title).focus();
    },
  };
}
