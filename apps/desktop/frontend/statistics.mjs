import { formatNumber, t } from "./localization.mjs";
import { chaptersOf, isSaga } from "./books.mjs";

const pageSize = 12;
/** Marks a book among the scopes, whose other values are chapters. */
const BOOK = "book:";
const fold = value => value.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();

export function filterStatistics(rows, query, sort, band) {
  const search = fold(query.trim());
  const filtered = rows.filter(row => fold(row.name).includes(search)
    && (!band || row.words >= band.min && row.words <= band.max));
  if (sort === "longest") filtered.sort((a, b) => b.words - a.words);
  if (sort === "shortest") filtered.sort((a, b) => a.words - b.words);
  return filtered;
}

export function lengthDistribution(rows) {
  const max = rows.reduce((largest, { words }) => Math.max(largest, words), 0);
  const unit = 10 ** Math.floor(Math.log10(Math.max(1, max / 5)));
  const width = ([1, 2, 5, 10].find(step => step * unit >= max / 5) ?? 10) * unit;
  const bins = [{ min: 0, max: 0, count: 0 }];
  for (let min = 1; min <= max; min += width) {
    bins.push({ min, max: min + width - 1, count: 0 });
  }
  for (const { words } of rows) bins[Math.ceil(words / width)].count += 1;
  return bins[0].count ? bins : bins.slice(1);
}

export function medianWords(rows) {
  const words = rows.map(row => row.words).sort((a, b) => a - b);
  const middle = Math.floor(words.length / 2);
  return words.length % 2 ? words[middle] : (words[middle - 1] + words[middle]) / 2;
}

export function createStatistics({ element, request, title, place = title, sceneTitle, openScene }) {
  const $ = name => document.getElementById(`statistics-${name}`);
  const dialog = document.getElementById("manuscript-statistics");
  const scope = $("scope");
  const search = $("search");
  const sort = $("sort");
  let project, totals, rows, chapter, selected, band, page;
  let version = 0;
  /** The book `totals` counts, or null for every chapter of the project. */
  let counted = null;

  function summary() {
    const counts = chapter?.statistics ?? totals.book;
    const cards = [["words", counts.words], ["characters", counts.characters],
      [chapter ? "scenes" : "chapters", rows.length]];
    if (chapter && !chapter.layout_resolved) cards.pop();
    if (rows.length >= 2) cards.push(["median-words", medianWords(rows)]);
    $("summary").replaceChildren(...cards.map(([label, value]) => {
      const card = element("div");
      card.append(element("dt", t(label)), element("dd", formatNumber(value)));
      return card;
    }));
  }

  function renderDistribution() {
    const bins = lengthDistribution(rows);
    $("distribution").hidden = bins.filter(bin => bin.count).length < 2;
    const max = Math.max(...bins.map(bin => bin.count), 1);
    $("bins").replaceChildren(...bins.map(bin => {
      const range = bin.min === bin.max ? formatNumber(bin.min) : `${formatNumber(bin.min)}–${formatNumber(bin.max)}`;
      const button = element("button", undefined, "statistics-bin");
      button.type = "button";
      button.disabled = !bin.count;
      button.setAttribute("aria-label", `${range} ${t("word-unit")} · ${formatNumber(bin.count)} ${t(chapter ? "scenes" : "chapters").toLowerCase()}`);
      button.setAttribute("aria-pressed", String(bin.min === band?.min));
      const bar = element("span", undefined, "bin-bar");
      bar.style.height = `${100 * bin.count / max}%`;
      button.append(element("strong", formatNumber(bin.count)), bar, element("span", range, "bin-range"));
      button.addEventListener("click", () => {
        band = band?.min === bin.min ? undefined : bin;
        page = 0;
        for (const [index, control] of [...$("bins").children].entries()) {
          control.setAttribute("aria-pressed", String(bins[index].min === band?.min));
        }
        renderTable();
      });
      return button;
    }));
  }

  function message(text) {
    $("message").textContent = text;
    $("message").hidden = !text;
  }

  function renderTable() {
    const filtered = filterStatistics(rows, search.value, sort.value, band);
    const pages = Math.ceil(filtered.length / pageSize);
    const table = element("table", undefined, "statistics-table");
    const header = table.createTHead().insertRow();
    for (const label of [chapter ? "scene" : "chapter", "relative-length", "words", "characters"]) {
      const cell = element("th", t(label));
      cell.scope = "col";
      header.append(cell);
    }
    const body = table.createTBody();
    const maximum = rows.reduce((largest, row) => Math.max(largest, row.words), 1);
    for (const row of filtered.slice(page * pageSize, (page + 1) * pageSize)) {
      const item = body.insertRow();
      item.classList.toggle("current-scope", row.id === selected);
      const heading = element("th");
      heading.scope = "row";
      const button = element("button", row.name, "text-button statistics-title-link");
      button.type = "button";
      button.addEventListener("click", () => {
        if (chapter) {
          dialog.close();
          openScene(chapter.binding.document_id, row.id);
        } else {
          scope.value = row.id;
          void selectScope(row.id);
        }
      });
      heading.append(button);
      const cell = element("td");
      const meter = element("meter");
      meter.setAttribute("aria-hidden", "true");
      meter.max = maximum;
      meter.value = row.words;
      cell.append(meter);
      item.append(heading, cell, element("td", formatNumber(row.words)), element("td", formatNumber(row.characters)));
    }
    $("results").replaceChildren(...(filtered.length ? [table] : []));
    $("pagination").hidden = pages <= 1;
    $("prev").disabled = page === 0;
    $("next").disabled = page + 1 >= pages;
    $("page").textContent = `${formatNumber(page + 1)} / ${formatNumber(pages)}`;
    message(!filtered.length ? t(chapter && !chapter.layout_resolved ? "unresolved-scenes"
      : rows.length ? "statistics-no-matches" : chapter ? "statistics-no-scenes" : "statistics-no-chapters") : "");
  }

  async function selectScope(id, sceneId) {
    const ticket = ++version;
    selected = sceneId;
    page = 0;
    band = undefined;
    search.value = "";
    $("summary").replaceChildren();
    $("results").replaceChildren();
    $("distribution").hidden = $("pagination").hidden = true;
    search.disabled = sort.disabled = true;
    message(t("statistics-loading"));
    try {
      const book = id?.startsWith(BOOK) ? id.slice(BOOK.length) : null;
      const whole = !id || book;
      // Each book of a saga has its own counts, and so has the saga.
      const counts = whole && isSaga(project) && book !== counted
        ? await request("statistics", { book, binding: null }) : totals;
      if (ticket !== version) return;
      if (whole) [totals, counted] = [counts, book];
      const view = !whole ? await request("chapter", { document_id: id }) : null;
      const scenes = view ? await request("chapter_scene_statistics", { binding: view.binding }) : [];
      if (ticket !== version) return;
      chapter = view;
      const names = new Map(project.chapters.map(({ document_id, file_name }) => [document_id, (book ? title : place)(file_name)]));
      const sceneNames = new Map(view?.scenes.map((scene, index) => [scene.id, sceneTitle(scene, index + 1)]));
      rows = view ? scenes.map(({ id, text }) => ({ id, name: sceneNames.get(id), ...text }))
        : totals.chapters.map(({ document_id: id, text }) => ({ id, name: names.get(id) ?? id, ...text }));
      if (sceneId) {
        const index = filterStatistics(rows, "", sort.value).findIndex(row => row.id === sceneId);
        if (index >= 0) page = Math.floor(index / pageSize);
      }
      search.disabled = sort.disabled = false;
      summary();
      renderDistribution();
      renderTable();
    } catch (error) {
      if (ticket === version) message(String(error?.message ?? error));
    }
  }

  scope.addEventListener("change", () => void selectScope(scope.value));
  for (const input of [search, sort]) input.addEventListener("input", () => { page = 0; renderTable(); });
  $("prev").addEventListener("click", () => { page -= 1; renderTable(); });
  $("next").addEventListener("click", () => { page += 1; renderTable(); });
  dialog.addEventListener("close", () => { version += 1; });

  return {
    open(workspace, counts, documentId, sceneId, book = null) {
      project = workspace;
      totals = counts;
      counted = book;
      const options = chapters => chapters.map(chapter => new Option(title(chapter.file_name), chapter.document_id));
      if (isSaga(workspace)) scope.replaceChildren(new Option(t("saga-whole"), ""), ...workspace.books.map(({ id, title: name }) => {
        const group = element("optgroup");
        group.label = name;
        group.append(new Option(`${t("volume")} · ${name}`, BOOK + id), ...options(chaptersOf(workspace, id)));
        return group;
      }));
      else scope.replaceChildren(new Option(t("book"), ""), ...options(workspace.chapters));
      scope.value = documentId ?? (book ? BOOK + book : "");
      sort.value = "order";
      dialog.showModal();
      scope.focus();
      void selectScope(scope.value, sceneId);
    },
  };
}
