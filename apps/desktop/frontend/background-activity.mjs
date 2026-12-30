import { formatNumber, t } from "./localization.mjs";
import { trialLiveText } from "./model-trial.mjs";

/** How many planned tasks are named. The others are counted. */
const SHOWN = 6;
const taskKey = (trial, project) => `${project}/${trial}`;

/** A panel of the status bar closes on a click elsewhere and on Escape. */
export function closeOutside(root) {
  document.addEventListener("pointerdown", event => {
    if (root.open && !root.contains(event.target)) root.open = false;
  });
  document.addEventListener("keydown", event => {
    if (event.key !== "Escape" || !root.open || document.querySelector("dialog:modal")) return;
    event.preventDefault();
    root.open = false;
    root.querySelector("summary").focus();
  });
}

export function createBackgroundActivity({ root, label, contents, element }) {
  const tasks = new Map();
  /** Work that is not a comparison: a title, a line of text, its progress and what can be done. */
  const jobs = new Map();
  /** What starts once the current work is over: `{ items, left, clear }`. */
  let planned = null;
  const settled = task => task.runs.filter(run => run.status !== "pending" && run.status !== "active").length;

  /** The one line of the status bar. What is over only counts when nothing is left to do. */
  function summary() {
    const waiting = planned?.items.length ?? 0;
    const active = [...jobs.values()].filter(({ close }) => !close);
    const shown = active.length + tasks.size || waiting ? active : [...jobs.values()];
    const total = shown.length + tasks.size;
    if (total !== 1) return `${t("background-tasks")} · ${formatNumber(total + waiting)}`;
    const [job] = shown;
    const [task] = tasks.values();
    return [...job ? [job.title, job.max ? `${formatNumber(job.current ?? job.value)}/${formatNumber(job.max)}` : job.text]
      : [t("background-comparison"), `${formatNumber(settled(task))}/${formatNumber(task.runs.length)}`],
    waiting && `+${formatNumber(waiting)}`].filter(Boolean).join(" · ");
  }

  function render() {
    root.hidden = !tasks.size && !jobs.size && !planned;
    if (root.hidden) { root.open = false; contents.replaceChildren(); return; }
    const text = summary();
    if (label.textContent !== text) label.textContent = text;
    if (!root.open) return;

    const isOver = ([, job]) => Boolean(job.close);
    const drawn = [...jobs];
    const focused = contents.contains(document.activeElement) ? document.activeElement.dataset.action : null;
    contents.replaceChildren(...drawn.filter(entry => !isOver(entry)).map(drawJob), ...Array.from(tasks.values(), task => {
      const item = element("article", undefined, "background-task");
      item.append(element("strong", task.title), element("small", t(`model-trial-task-${task.kind}`)));
      if (task.phase === "preparing" || task.phase === "approval") {
        item.append(element("p", t(task.phase === "approval" ? "background-confirmation" : "model-trial-preparing"), "muted"));
        return item;
      }
      const runs = element("ol");
      task.runs.forEach((run, i) => {
        const row = element("li");
        row.dataset.status = run.status;
        row.append(element("span", `${t("background-run")} ${formatNumber(i + 1)}`),
          element("span", t(`model-trial-run-${run.status}`), "background-run-status"));
        if (run.status === "active") row.append(element("small", trialLiveText(run)));
        runs.append(row);
      });
      item.append(runs);
      return item;
    }), ...planned ? [drawPlanned()] : [], ...drawn.filter(isOver).map(drawJob));
    if (focused) ([...contents.querySelectorAll("button")].find(node => node.dataset.action === focused) ?? root.querySelector("summary")).focus();
  }

  function cross(key, name, title, run) {
    const node = element("button", "×", "background-cross");
    Object.assign(node, { type: "button", title: name });
    node.dataset.action = `${key} end`;
    node.setAttribute("aria-label", `${name} · ${title}`);
    node.addEventListener("click", run);
    return node;
  }

  /** The title and the text of a task, which show what it is about. */
  function opener(key, title, text, open) {
    const node = element("button", undefined, "background-open");
    node.type = "button";
    node.dataset.action = `${key} open`;
    node.append(element("strong", title));
    if (text) node.append(element("small", text));
    node.addEventListener("click", () => { root.open = false; open(); });
    return node;
  }

  function drawJob([key, { title, text, value, max, open, stop, close }]) {
    const item = element("article", undefined, "background-task background-job");
    if (open) item.append(opener(key, title, text, open));
    else {
      const about = element("div");
      about.append(element("strong", title), element("small", text));
      item.append(about);
    }
    if (stop) item.append(cross(key, t("analysis-stop"), title, stop));
    if (close) item.append(cross(key, t("close"), title, close));
    if (max) {
      const bar = element("progress");
      Object.assign(bar, { max, value });
      bar.setAttribute("aria-label", title);
      item.append(bar);
    }
    return item;
  }

  function drawPlanned() {
    const { items, left, clear } = planned;
    const item = element("section", undefined, "background-task background-planned");
    const head = element("header");
    const title = t("background-next");
    head.append(element("small", [title, formatNumber(items.length), left].filter(Boolean).join(" · ")));
    if (items.length > 1) head.append(cross("planned", t("background-clear"), title, clear));
    const list = element("ol");
    list.append(...items.slice(0, SHOWN).map(({ key, title: name, open, remove }) => {
      const row = element("li", undefined, "background-job");
      row.append(opener(key, name, "", open), cross(key, t("background-remove"), name, remove));
      return row;
    }));
    item.append(head, list);
    if (items.length > SHOWN) item.append(element("small", `+${formatNumber(items.length - SHOWN)}`));
    return item;
  }

  root.addEventListener("toggle", render);
  closeOutside(root);

  return {
    /** Shows a job, or removes it when there is nothing to show. `value` is what is done, and
        `current` the number of the one in progress, when its text names it. `open` shows what the
        job is about, `stop` ends it, and `close` puts away one that is over. */
    job(key, shown) {
      if (shown) jobs.set(key, shown);
      else jobs.delete(key);
      render();
    },
    /** Shows what comes after the current work, in order. */
    plan(next) {
      planned = next?.items.length ? next : null;
      render();
    },
    start(trial, project) {
      const runs = trial.variants.filter(variant => !variant.finished).map(() => ({ status: "pending" }));
      const title = trial.name || trial.title?.replace(/\.md$/iu, "") || t("background-comparison");
      tasks.set(taskKey(trial.id, project), { title, kind: trial.task, phase: "preparing", runs });
      render();
    },
    phase(id, project, phase) {
      const task = tasks.get(taskKey(id, project));
      if (task) { task.phase = phase; render(); }
    },
    progress(event) {
      const task = tasks.get(taskKey(event.trial_id, event.project_id));
      if (!task?.runs[event.position]) return;
      task.phase = "running";
      task.runs[event.position] = event;
      render();
    },
    finish(id, project) {
      tasks.delete(taskKey(id, project));
      render();
    },
  };
}
