import { closeOutside } from "./background-activity.mjs";
import { formatNumber, t } from "./localization.mjs";
import { aiTasks, isLocal, planProviders, serverOf, sourceName, sourcesOf, taskConfiguration, taskConnection } from "./ai-settings.mjs";

const pollEvery = 20000;
/** How long the model list of a plan is kept. It comes from the provider and rarely changes. */
const planListFor = 600000;

/** The settings as one connection sees them: only its tasks, and the main model only on the main one. */
export function connectionView(ai, provider) {
  const tasks = aiTasks.filter(task => taskConnection(ai, task) === provider);
  return { ...ai, provider, endpoint: isLocal(provider) ? serverOf(ai, provider).endpoint : ai.endpoint, model: provider === ai.provider ? ai.model : "", connections: null, tasks,
    models: Object.fromEntries(tasks.map(task => [task, taskConfiguration(ai, task).model])) };
}

/** The models the tasks run on, each with its tasks. A local server runs what it has loaded, so a
    choice it does not have gives way to the connection's model, then to the first one. */
export function modelsInUse(ai, loaded = null) {
  const has = id => loaded.some(model => model.id === id);
  const used = new Map();
  for (const task of ai.tasks ?? aiTasks) {
    const wanted = taskConfiguration(ai, task).model;
    const id = !loaded || has(wanted) ? wanted : has(ai.model) ? ai.model : loaded[0]?.id;
    if (!id) continue;
    const entry = used.get(id) ?? { id, tasks: [], missing: [] };
    entry.tasks.push(task);
    if (wanted && wanted !== id && !entry.missing.includes(wanted)) entry.missing.push(wanted);
    used.set(id, entry);
  }
  return [...used.values()];
}

/** Every model of the settings, the ones that run first: its tasks, whether it is the connection's
    own, and its state. `offered` has the ids the connection lists, or null when it is not asked. */
export function savedModels(ai, state, used, offered = null) {
  const tasks = ai.tasks ?? aiTasks;
  const wanted = new Set([ai.model, ...tasks.map(task => taskConfiguration(ai, task).model)].filter(Boolean));
  const entry = (id, tasks) => {
    const missing = Boolean(offered) && !offered.includes(id);
    return { id, tasks, own: Boolean(id) && id === ai.model, missing, state: missing ? "error" : state };
  };
  const listed = used.map(({ id, tasks }) => entry(id, tasks));
  for (const id of wanted) {
    if (listed.some(model => model.id === id)) continue;
    // With a list, tasks whose model is absent run on another one, which already shows them.
    listed.push(entry(id, used.length ? [] : tasks.filter(task => taskConfiguration(ai, task).model === id)));
  }
  return listed;
}

/** Shows whether the AI connection answers, and each model of the settings with its state. It asks
    the local server or the plan for the list of models and reads the saved sign-in. It never calls a
    model or a paid service. */
export function createAiStatus({ root, label, contents, element, invoke, settings, hasApiKey, openSettings }) {
  const summary = root.querySelector("summary");
  closeOutside(root);
  let version = 0;
  let checked = "";
  let busy = false;
  let shown = { state: "checking", text: "", used: [], connections: [] };
  let planList = null;

  /** The models the plan offers. Null when the list cannot be read: nothing is said of them then. */
  async function planOffers(provider, email) {
    const key = `${provider} ${email ?? ""}`;
    if (planList?.key !== key || Date.now() - planList.at > planListFor) {
      try { planList = { key, at: Date.now(), ids: (await invoke("plan_models", { provider })).map(({ slug }) => slug) }; }
      catch { planList = null; }
    }
    return planList?.ids.length ? planList.ids : null;
  }

  async function probe(ai) {
    const { provider } = ai;
    if (!provider) return { state: "attention", text: t("choose-ai-connection"), used: [] };
    if (provider === "mock") return { state: "ready", text: t("ai-status-simulated"), used: [] };
    if (provider === "openai") {
      return hasApiKey()
        ? { state: "ready", text: t("ai-status-key-found"), used: modelsInUse(ai), models: savedModels(ai, "ready", modelsInUse(ai)) }
        : { state: "error", text: t("openai-key-missing"), used: [], models: savedModels(ai, "error", []) };
    }
    if (isLocal(provider)) {
      const loaded = await invoke("local_models", { server: provider, endpoint: ai.endpoint.trim() });
      const used = modelsInUse(ai, loaded);
      return {
        state: loaded.length ? "connected" : "attention",
        text: t(loaded.length ? "ai-status-connected" : "local-models-none"),
        used, models: savedModels(ai, "connected", used, loaded.map(({ id }) => id)), others: loaded.filter(({ id }) => id !== ai.model && used.every(model => model.id !== id)),
        windows: new Map(loaded.map(({ id, context_window }) => [id, context_window])),
      };
    }
    const account = await invoke("plan_status", { provider: planProviders[provider] });
    if (!account.signed_in) return { state: "error", text: t("ai-status-signed-out"), used: [], models: savedModels(ai, "error", []) };
    if (!account.plan_usage) return { state: "attention", text: t("ai-status-plan-refused"), used: [], models: savedModels(ai, "error", []) };
    const used = modelsInUse(ai);
    const models = savedModels(ai, "connected", used, await planOffers(planProviders[provider], account.email));
    // A plan refuses a request for a model that it does not offer.
    const refused = models.some(({ missing, tasks }) => missing && tasks.length);
    return { state: refused ? "attention" : "connected", text: t(refused ? "ai-status-refused" : "ai-status-signed-in"), used, models };
  }

  /** Asks each source. The worst answer is the one the status bar shows. */
  async function probeAll(ai) {
    const added = sourcesOf(ai);
    if (!ai.provider || added.every(source => source === "mock")) return { ...await probe(ai), connections: [] };
    const connections = await Promise.all(added.map(async id => {
      const view = connectionView(ai, id);
      const name = sourceName(ai, id);
      try { return { id, name, ...await probe(view) }; }
      catch (reason) { return { id, name, state: "error", text: String(reason?.message ?? reason), used: [], models: savedModels(view, "error", []) }; }
    }));
    // A source that no task uses is listed too, but its state hinders nobody.
    const working = connections.filter(({ id }) => connectionView(ai, id).tasks.length);
    const worst = ["error", "attention", "ready", "connected"].map(state => working.find(found => found.state === state)).find(Boolean);
    return { state: worst.state, text: connections.length > 1 && worst.state !== "connected" ? `${worst.name} : ${worst.text}` : worst.text,
      used: connections.flatMap(({ used }) => used), connections };
  }

  async function check(again = false) {
    const ai = settings();
    root.hidden = !ai?.enabled;
    if (root.hidden) { version++; checked = ""; busy = false; root.open = false; return; }
    const wanted = JSON.stringify([ai.provider, ai.endpoint, ai.model, ai.models, ai.connections, ai.sources, ai.servers, hasApiKey()]);
    const changed = wanted !== checked;
    // One question at a time, unless the author chose another connection meanwhile.
    if (!changed && (busy || !again)) { render(); return; }
    const mine = ++version;
    if (changed) shown = { state: "checking", text: t("ai-status-checking"), used: [], connections: [] };
    checked = wanted;
    busy = true;
    render();
    let found;
    try { found = await probeAll(ai); }
    catch (reason) { found = { state: "error", text: String(reason?.message ?? reason), used: [], connections: [] }; }
    if (mine !== version) return;
    busy = false;
    shown = found;
    render();
  }

  const short = () => {
    const { state, used } = shown;
    if (used.length) {
      // Where the text goes comes first, then the model. Several providers leave their models to the details.
      const providers = shown.connections.filter(({ used }) => used.length).map(({ name }) => name);
      const models = used.length > 2 ? `${formatNumber(used.length)} ${t("ai-status-models")}` : used.map(({ id }) => id).join(", ");
      return providers.length > 1 ? providers.join(", ") : [...providers, models].join(" · ");
    }
    return t(settings().provider === "mock" ? "ai-provider-mock"
      : state === "checking" ? "ai-status-checking"
      : state === "error" ? "ai-status-offline" : "ai-status-incomplete");
  };

  let drawn = "";
  function render() {
    const text = short();
    if (root.dataset.state !== shown.state) root.dataset.state = shown.state;
    if (label.textContent !== text) label.textContent = text;
    summary.title = `${t("ai-status-title")} · ${shown.text}`;
    summary.setAttribute("aria-label", `${t("ai-status-title")} · ${text} · ${shown.text}`);
    if (!root.open) { drawn = ""; return; }
    // A check that finds the same thing leaves the focus where it is.
    const key = JSON.stringify([settings().provider, shown.state, shown.text, shown.connections.map(found => [found, [...found.windows ?? []]]), t("ai-status-title")]);
    if (key === drawn) return;
    drawn = key;
    const { connections } = shown;
    if (!connections.length) { contents.replaceChildren(element("p", shown.text, "ai-status-text")); return; }
    contents.replaceChildren(...connections.map(found => connectionPart(found, connections.length > 1)));
  }

  /** What one connection answers, with its models. */
  function connectionPart({ id: connection, name, state, text, models = [], others = [], windows }, isOneOfSeveral) {
    const part = element("div", undefined, "ai-status-connection");
    part.dataset.state = state;
    part.append(element("h3", name));
    // The dots already say that the connection works.
    if (state !== "connected" || !models.length) part.append(element("p", text, "ai-status-text"));
    const list = element("ul");
    // With one model, it does everything.
    const isAlone = !isOneOfSeveral && models.length === 1;
    for (const { id, tasks, own, missing, state: now } of models) {
      const window = windows?.get(id);
      const item = element("li");
      item.dataset.state = now;
      const about = [!isAlone && own && t("ai-model-default"), !isAlone && tasks.map(task => t(`chatgpt-effort-${task}`)).join(", "),
        window && `${t("ai-status-context")} ${formatNumber(Math.round(window / 1024))}k`].filter(Boolean).join(" · ");
      const problem = missing && t(isLocal(connection) ? "ai-status-not-loaded" : "ai-status-not-offered");
      const dot = element("span", undefined, "status-panel-dot");
      dot.title = problem || (now === "connected" ? t("ai-status-connected") : text);
      dot.setAttribute("role", "img");
      dot.setAttribute("aria-label", dot.title);
      item.append(dot, element("span", id, "ai-status-model"));
      if (about) item.append(element("small", about));
      if (problem) item.append(element("small", problem, "ai-status-note"));
      list.append(item);
    }
    if (models.length) part.append(list);
    if (others.length) part.append(element("small", `${t("ai-status-also-loaded")} ${others.map(({ id }) => id).join(", ")}`));
    return part;
  }

  root.addEventListener("toggle", () => { render(); if (root.open) void check(true); });
  root.querySelector("#ai-status-settings").addEventListener("click", () => { root.open = false; openSettings(); });
  const visible = () => !document.hidden && root.getClientRects().length > 0;
  setInterval(() => { if (visible()) void check(true); }, pollEvery);
  window.addEventListener("focus", () => { if (visible()) void check(true); });

  return { check };
}
