import { isSaga, storyBooks } from "./books.mjs";
import { formatNumber, t } from "./localization.mjs";

/** How much each volume holds, from the counts of the whole project. */
export function volumeSizes(project, statistics) {
  const words = new Map(statistics?.chapters.map(({ document_id, text }) => [document_id, text.words]));
  const sizes = new Map();
  for (const { book = null, document_id } of project.chapters) {
    const size = sizes.get(book) ?? { chapters: 0, words: 0 };
    sizes.set(book, { chapters: size.chapters + 1, words: size.words + (words.get(document_id) ?? 0) });
  }
  return sizes;
}

/** The volumes of the project: their titles, their order, and the way in for new ones.
    `change` asks for one change and leaves the result in the open project. `formats` names what this
    build of Plume can import. */
export function createBooksWindow({ dialog, element, project, change, statistics, formats }) {
  const find = name => dialog.querySelector(`[data-part="${name}"]`);
  const [list, story, error] = ["books", "story", "error"].map(find);
  let counts = null;
  let busy = false;

  function show(reason) {
    error.textContent = reason?.message ?? String(reason);
    error.hidden = false;
  }

  async function run(operation, values, focus) {
    if (busy) return;
    busy = true;
    error.hidden = true;
    try {
      await change(operation, values);
    } catch (reason) {
      show(reason);
    } finally {
      busy = false;
      const active = document.activeElement;
      const row = active?.closest?.("[data-key]");
      const place = row ? [...row.querySelectorAll("input, button")].indexOf(active) : -1;
      draw();
      if (place >= 0) dialog.querySelector(`[data-key="${row.dataset.key}"]`)?.querySelectorAll("input, button")[place]?.focus();
      if (!focus) return;
      // At either end, only the way back is left.
      const nodes = [...dialog.querySelectorAll(`[data-key="${focus}"] button`)];
      (nodes.find(node => node.dataset.to === String(values.to) && !node.disabled) ?? nodes.find(node => !node.disabled))?.focus();
    }
  }

  function titleField(book) {
    const input = element("input");
    input.type = "text";
    input.value = book.title;
    input.autocomplete = "off";
    input.setAttribute("aria-label", t("book-title"));
    input.addEventListener("keydown", event => {
      if (event.key === "Enter") input.blur();
      if (event.key !== "Escape" || input.value === book.title) return;
      event.preventDefault();
      input.value = book.title;
    });
    input.addEventListener("change", () => {
      const title = input.value.trim();
      if (!title || title === book.title) input.value = book.title;
      else void run("rename_book", { book: book.id, previous: book.title, title });
    });
    return input;
  }

  /** Rows that keep an order, moved by their handle or by their arrows. */
  function drawOrder(root, books, operation, content) {
    root.replaceChildren(...books.map((book, index) => {
      const row = element("li");
      row.dataset.key = `${operation}:${book.id}`;
      const handle = element("span", "⠿", "books-handle");
      handle.setAttribute("aria-hidden", "true");
      handle.addEventListener("pointerdown", event => drag(event, root, row, to => run(operation, { book: book.id, to })));
      const arrows = [["↑", "move-book-up", index], ["↓", "move-book-down", index + 2]].map(([sign, key, to]) => {
        const button = element("button", sign, "books-arrow");
        button.type = "button";
        button.title = `${t(key)} · ${book.title}`;
        button.setAttribute("aria-label", button.title);
        button.disabled = to < 1 || to > books.length;
        // The arrow that goes on the same way takes the focus after the move.
        button.dataset.to = String(to + Math.sign(to - index - 1));
        button.addEventListener("click", () => run(operation, { book: book.id, to }, row.dataset.key));
        return button;
      });
      row.append(handle, ...content(book), ...arrows);
      return row;
    }));
  }

  function drag(event, root, row, drop) {
    if (event.button !== 0 || busy) return;
    event.preventDefault();
    const { pointerId } = event;
    const from = [...root.children].indexOf(row);
    root.setPointerCapture(pointerId);
    row.classList.add("is-dragged");
    const move = ({ clientY }) => {
      const others = [...root.children].filter(other => other !== row);
      const next = others.find(other => {
        const box = other.getBoundingClientRect();
        return clientY < box.top + box.height / 2;
      }) ?? null;
      if (row.nextElementSibling !== next) root.insertBefore(row, next);
    };
    const end = ({ type }) => {
      root.removeEventListener("pointermove", move);
      for (const name of ["pointerup", "pointercancel"]) root.removeEventListener(name, end);
      row.classList.remove("is-dragged");
      const to = [...root.children].indexOf(row);
      if (type === "pointerup" && to !== from) void drop(to + 1);
      else draw();
    };
    root.addEventListener("pointermove", move);
    for (const name of ["pointerup", "pointercancel"]) root.addEventListener(name, end);
  }

  function draw() {
    const open = project();
    if (!open) return;
    const size = book => {
      const node = element("span", undefined, "muted books-size");
      node.dataset.book = book ?? "";
      return node;
    };
    const saga = isSaga(open);
    if (saga) drawOrder(list, open.books, "move_book", book => [titleField(book), size(book.id)]);
    else {
      const row = element("li");
      row.append(element("strong", open.books[0]?.title ?? t("first-book-title")), size(open.books[0]?.id ?? null));
      list.replaceChildren(row);
    }
    story.hidden = !saga;
    if (saga) drawOrder(story.querySelector("ol"), storyBooks(open), "move_book_in_story", ({ title }) => [element("span", title, "books-name")]);
    drawSizes();
  }

  function drawSizes() {
    const sizes = volumeSizes(project(), counts);
    for (const node of list.querySelectorAll("[data-book]")) {
      const { chapters, words } = sizes.get(node.dataset.book || null) ?? { chapters: 0, words: 0 };
      node.textContent = t("books-size").replace("%chapters%", formatNumber(chapters)).replace("%words%", counts ? formatNumber(words) : "…");
    }
  }

  find("close").addEventListener("click", () => dialog.close());

  return {
    async open() {
      counts = null;
      error.hidden = true;
      const books = project().books;
      story.open = storyBooks(project()).some((book, index) => book !== books[index]);
      draw();
      dialog.showModal();
      find("close").focus();
      const names = await formats();
      const help = [t("import-help").replace("%formats%", names.join(", "))];
      if (names.includes("Word")) help.push(t("import-help-word"));
      find("import-help").textContent = help.join(" ");
      counts = await statistics();
      drawSizes();
    },
    close: () => dialog.close(),
    /** Shows why something failed, if the window is open. */
    fail(reason) {
      if (dialog.open) show(reason);
      return dialog.open;
    },
  };
}
