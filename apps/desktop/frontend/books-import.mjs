import { formatNumber, t } from "./localization.mjs";

/** How many of the files a book leaves behind are named. */
const SHOWN = 6;

/** The answer a list gives about a page. */
export const answerFor = value => value === "none" ? null : value;

/** Splits the questions into those only the author can answer and those Plume answered. A doubt
    stays one after it is settled, so that the author can change their mind. */
export function sortQuestions(plan, doubts) {
  const isDoubt = ({ id, choices, answer }) => answer.kind === "open" || doubts.has(id) || choices.length > 1;
  return { doubts: plan.questions.filter(isDoubt), found: plan.questions.filter(question => !isDoubt(question)) };
}

export const isReady = plan => plan.books.length > 1 && !plan.questions.some(({ answer }) => answer.kind === "open");

/** The books an earlier page can come from: the ones read before the page's own. */
export function earlierPages(plan, id) {
  const page = plan.pages.find(item => item.id === id);
  const place = plan.books.findIndex(book => book.id === page?.book);
  const before = new Set(plan.books.slice(0, Math.max(place, 0)).map(book => book.id));
  return plan.pages.filter(item => before.has(item.book));
}

/** Takes books the author already has into the open project, which is the first of the plan. */
export function createBooksImport({ dialog, element, invoke, imported }) {
  const find = name => dialog.querySelector(`[data-part="${name}"]`);
  const [first, list, doubtful, joined, error, status, submit] =
    ["first", "books", "doubts", "joined", "error", "status", "submit"].map(find);
  const none = { books: [], questions: [], pages: [] };
  let project = null;
  let plan = none;
  let answers = {};
  let doubts = new Set();
  let busy = false;

  const titleOf = id => plan.books.find(book => book.id === id)?.title ?? "";
  const focusedKey = () => dialog.contains(document.activeElement) ? document.activeElement.dataset.key : undefined;

  async function ask(operation, waiting = "") {
    const focused = focusedKey();
    busy = true;
    error.hidden = true;
    status.textContent = waiting;
    for (const control of dialog.querySelectorAll("button, input, select")) control.disabled = true;
    try {
      return await invoke("import_books", { request: { operation, project_id: project.project_id, answers } });
    } catch (reason) {
      error.textContent = reason?.message ?? String(reason);
      error.hidden = false;
      return null;
    } finally {
      busy = false;
      status.textContent = "";
      render(focused);
    }
  }

  function show(found) {
    plan = found;
    for (const { id, answer } of plan.questions) if (answer.kind === "open") doubts.add(id);
    render();
  }

  /** Keeps the last answers that could be used. */
  async function settle(id, answer) {
    const before = answers;
    answers = { ...answers, [id]: answer };
    const found = await ask("plan");
    if (found) show(found);
    else { answers = before; render(); }
  }

  function bookRow(book) {
    const row = element("li");
    row.append(element("strong", book.title), " ", element("span", t("books-import-chapters").replace("%count%", formatNumber(book.chapters)), "muted"));
    if (book.books.length > 1) row.append(element("p", book.books.join(" · ")));
    const stays = [...book.translated ? [t("books-import-translations")] : [], ...book.others];
    if (stays.length) row.append(element("p", `${t("books-import-stays")} ${stays.slice(0, SHOWN).join(", ")}${stays.length > SHOWN ? "…" : ""}`, "muted"));
    return row;
  }

  function doubtRow(question) {
    const row = element("li");
    const label = element("label", undefined, "books-import-question");
    const { answer, choices } = question;
    const select = element("select");
    const option = (value, text) => {
      const node = element("option", text);
      node.value = value;
      select.append(node);
    };
    if (answer.kind === "open") option("", t("books-import-pick"));
    for (const choice of choices) option(choice.id, `${t("books-import-same")} ${choice.name} (${choice.books.map(titleOf).join(" · ")})`);
    option("none", t("books-import-someone-else"));
    select.value = { open: "", different: "none" }[answer.kind] ?? answer.id;
    select.dataset.key = `page:${question.id}`;
    select.addEventListener("change", () => settle(question.id, answerFor(select.value)));
    label.append(element("span", `${question.name} (${titleOf(question.book)})`), select);
    if (answer.kind === "open") row.className = "books-import-open";
    row.append(label);
    return row;
  }

  function foundRow(question) {
    const row = element("li");
    const label = element("label", undefined, "books-import-question");
    const [choice] = question.choices;
    const box = element("input");
    box.type = "checkbox";
    box.checked = question.answer.kind === "same";
    box.dataset.key = `page:${question.id}`;
    box.addEventListener("change", () => settle(question.id, box.checked ? choice.id : null));
    const name = choice.name === question.name ? question.name : `${question.name} = ${choice.name}`;
    label.append(box, element("span", name),
      element("span", [...choice.books, question.book].map(titleOf).join(" · "), "muted"));
    row.append(label);
    return row;
  }

  function drawQuestions() {
    const names = new Intl.Collator(document.documentElement.lang || undefined);
    const sorted = sortQuestions(plan, doubts);
    const rows = (questions, draw) => questions.toSorted((a, b) => names.compare(a.name, b.name)).map(draw);
    doubtful.hidden = !sorted.doubts.length;
    doubtful.querySelector("ul").replaceChildren(...rows(sorted.doubts, doubtRow));
    joined.querySelector("ul").replaceChildren(...rows(sorted.found, foundRow));
    const count = plan.questions.filter(({ answer }) => answer.kind === "same").length;
    joined.querySelector("summary").textContent = t("books-import-joined").replace("%count%", formatNumber(count));
    drawExtra();
  }

  /** Two pages can be about one person under names that have nothing in common. */
  function drawExtra() {
    const later = plan.pages.filter(page => page.book !== plan.books[0]?.id);
    joined.hidden = !later.length || later.length === plan.pages.length;
    const [page, other] = ["later", "earlier"].map(key => {
      const select = element("select");
      select.dataset.key = key;
      select.setAttribute("aria-label", t(`books-import-${key}-page`));
      return select;
    });
    const fill = (select, pages) => select.replaceChildren(...plan.books.flatMap(book => {
      const own = pages.filter(item => item.book === book.id);
      if (!own.length) return [];
      const group = element("optgroup");
      group.label = book.title;
      group.append(...own.map(({ id, name }) => {
        const option = element("option", name);
        option.value = id;
        return option;
      }));
      return [group];
    }));
    fill(page, later);
    const follow = () => fill(other, earlierPages(plan, page.value));
    follow();
    page.addEventListener("change", follow);
    const join = element("button", t("books-import-join"), "button secondary");
    join.type = "button";
    join.dataset.key = "join";
    join.addEventListener("click", () => settle(page.value, other.value));
    joined.querySelector(".books-import-join").replaceChildren(page, element("span", t("books-import-is-also")), other, join);
  }

  function render(focused = focusedKey()) {
    for (const control of dialog.querySelectorAll("button")) control.disabled = busy;
    first.hidden = Boolean(project?.books.length);
    list.replaceChildren(...plan.books.slice(1).map(bookRow));
    drawQuestions();
    submit.disabled = busy || !isReady(plan);
    if (focused) [...dialog.querySelectorAll("[data-key]")].find(node => node.dataset.key === focused && !node.disabled)?.focus({ preventScroll: true });
  }

  find("cancel").addEventListener("click", () => dialog.close());
  dialog.addEventListener("cancel", event => { if (busy) event.preventDefault(); });
  dialog.querySelector("form").addEventListener("submit", async event => {
    event.preventDefault();
    if (busy || !isReady(plan)) return;
    const workspace = await ask("import", t("books-import-copying"));
    if (!workspace) return;
    dialog.close();
    await imported(workspace);
  });

  return {
    /** Lets the author pick the folders, then shows what will come in. */
    /** Shows what taking in the picked books asks. */
    open(target, found) {
      project = target;
      plan = none;
      answers = {};
      doubts = new Set();
      error.hidden = true;
      joined.open = false;
      show(found);
      dialog.showModal();
      (dialog.querySelector(".books-import-open select") ?? submit).focus();
    },
  };
}
