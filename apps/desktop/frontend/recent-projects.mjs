import { locale, t } from "./localization.mjs";

const COLLAPSED_COUNT = 3;
const dayStamp = date => Date.UTC(date.getFullYear(), date.getMonth(), date.getDate());

function displayDate(timestamp) {
  const date = new Date(timestamp);
  const offset = (dayStamp(date) - dayStamp(new Date())) / 86_400_000;
  return offset === 0 || offset === -1
    ? new Intl.RelativeTimeFormat(locale, { numeric: "auto" }).format(offset, "day")
    : new Intl.DateTimeFormat(locale, { dateStyle: "medium" }).format(date);
}

export function createRecentProjects({ element, welcome, load, open, remove, openMenu }) {
  const section = document.getElementById("recent-projects");
  const list = document.getElementById("recent-project-list");
  const toggle = document.getElementById("toggle-recent-projects");
  const bookIcon = document.getElementById("recent-project-book");
  const moreIcon = document.getElementById("recent-project-more");
  let projects = [];
  let expanded = false;

  function row(project) {
    const item = element("li");
    const button = element("button", undefined, "recent-project-button");
    button.type = "button";
    button.addEventListener("click", () => open(project.id));
    const book = element("span", undefined, "recent-project-book");
    book.append(bookIcon.content.cloneNode(true));
    const details = element("span", undefined, "recent-project-details");
    const path = project.path.replace(/^\\\\\?\\UNC\\/i, "\\\\").replace(/^\\\\\?\\/, "");
    const parts = path.split(/[\\/]+/).filter(Boolean);
    const shortPath = parts.length > 2 ? `… / ${parts.slice(-2).join(" / ")}` : path;
    details.append(element("span", project.name, "recent-project-title"), element("span", shortPath, "recent-project-path"));
    button.title = path;
    const date = element("time", displayDate(project.opened_at_ms), "recent-project-date");
    date.dateTime = new Date(project.opened_at_ms).toISOString();
    button.append(book, details, date);
    const more = element("button", undefined, "recent-project-more");
    more.type = "button";
    more.setAttribute("aria-label", t("recent-project-actions", { name: project.name }));
    more.setAttribute("aria-haspopup", "menu");
    more.setAttribute("aria-controls", "editor-context-menu");
    more.setAttribute("aria-expanded", "false");
    more.dataset.recentProjectId = project.id;
    more.append(moreIcon.content.cloneNode(true));
    more.addEventListener("click", () => openMenu(more));
    item.append(button, more);
    return item;
  }

  function render() {
    section.hidden = !welcome() || !projects.length;
    if (section.hidden) return;
    toggle.hidden = projects.length <= COLLAPSED_COUNT;
    toggle.setAttribute("aria-expanded", String(expanded));
    toggle.textContent = t(expanded ? "recent-projects-show-fewer" : "recent-projects-show-all");
    list.replaceChildren(...(expanded ? projects : projects.slice(0, COLLAPSED_COUNT)).map(row));
  }

  toggle.addEventListener("click", () => { expanded = !expanded; render(); });
  return {
    async load() {
      projects = await load();
      render();
      return projects[0]?.id;
    },
    async remove(id) {
      const index = projects.findIndex(project => project.id === id);
      let removed = false;
      await remove(id, updated => {
        projects = updated;
        if (projects.length <= COLLAPSED_COUNT) expanded = false;
        render();
        removed = true;
      });
      if (removed) {
        const next = list.children[Math.min(index, list.children.length - 1)];
        (section.hidden ? document.getElementById("empty-alternative") : next?.querySelector(".recent-project-more"))?.focus();
      }
    },
    render,
  };
}
