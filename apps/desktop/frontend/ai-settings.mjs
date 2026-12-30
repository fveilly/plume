import { t } from "./localization.mjs";

/** Plan connections and the subscription provider each one signs in to. */
export const planProviders = { chatgpt: "openai" };
/** Every kind of source the author can add, in the order of the settings. There can be several local
    servers: `local`, then `local-2`, `local-3` and so on. */
export const aiSources = ["local", "chatgpt", "openai", "mock"];
export const aiTasks = ["rewrite", "review", "question", "page"];
/** Plan routes report no enforced output cap, so these only size the input budget. */
const planLimits = { context_window: 128000, output_limit: 8192 };
export const defaultAi = { enabled: false, provider: null, model: "", endpoint: "http://127.0.0.1:8080", context_window: null, output_limit: 1024 };
/** Offered when the model list reports no effort levels, and for the metered API. */
export const fallbackEfforts = ["low", "medium", "high"];
/** Sent as `reasoning_effort`; Strata accepts all of these, other servers may ignore it. */
export const localEfforts = ["none", "low", "medium", "high", "xhigh"];
const pollEvery = 4000;

export const isLocal = source => /^local(-\d+)?$/u.test(source ?? "");
const numberOf = source => Number(source.split("-")[1] ?? 1);
const rankOf = source => aiSources.indexOf(isLocal(source) ? "local" : source) * 1000 + (isLocal(source) ? numberOf(source) : 0);
const inOrder = sources => [...new Set(sources)].filter(source => rankOf(source) >= 0).sort((a, b) => rankOf(a) - rankOf(b));

/** A saved local server. Older settings have one, whose address and limits are apart. */
export function serverOf(ai, id) {
  const server = ai.servers?.find(server => server.id === id);
  if (server || id !== "local") return server ?? { id, name: "", endpoint: "", models: [] };
  const limits = ai.entered?.local ?? (ai.provider === id && ai.context_window
    ? { models: [ai.model], context_window: ai.context_window, output_limit: ai.output_limit } : { models: [] });
  return { id, name: "", endpoint: ai.endpoint, ...limits };
}

const usualName = source => isLocal(source) ? [t("ai-status-name-local"), numberOf(source) > 1 && numberOf(source)].filter(Boolean).join(" ") : t(`ai-status-name-${source}`);

/** What the author calls a source. */
export const sourceName = (ai, source) => (isLocal(source) && serverOf(ai, source).name?.trim()) || usualName(source);

/** The source `task` runs on: its own, else that of the default model. The text of a page is
    written like an answer until the author chooses otherwise. */
export const taskConnection = (ai, task) => ai.connections?.[task] || (task === "page" && ai.connections?.question) || ai.provider;

/** The sources in use, that of the default model first. */
export const connectionsInUse = ai => [...new Set([ai.provider, ...aiTasks.map(task => taskConnection(ai, task))])].filter(Boolean);

/** The sources the author added. Older settings do not list them: those in use count, and a local
    server whose address was entered. */
export function sourcesOf(ai) {
  const isEntered = !ai.sources && ai.endpoint?.trim() && ai.endpoint.trim() !== defaultAi.endpoint;
  return inOrder([...ai.sources ?? [], ...connectionsInUse(ai), ...isEntered ? ["local"] : []]);
}

/** The model and effort `task` runs with: its own choice, else the default model. On a local
    server that is not the main source, no model means the one it has loaded. */
export function taskConfiguration(ai, task) {
  const connection = taskConnection(ai, task);
  const isPage = task === "page";
  const shared = isPage && connection === taskConnection(ai, "question") ? ai.models?.question?.trim() : "";
  return {
    model: ai.models?.[task]?.trim() || shared || (connection === ai.provider ? ai.model : ""),
    effort: (ai.efforts ? ai.efforts[task] || (isPage && ai.efforts.question) : ai.effort) || null,
  };
}

/** Settings with `task` set to a source, a model and an effort, keeping the other tasks as they were. */
export function withTaskConfiguration(settings, task, { connection, model, effort }) {
  const ai = settings.ai;
  const nothing = Object.fromEntries(aiTasks.map(name => [name, null]));
  const own = connection && connection !== ai.provider ? connection : null;
  const connections = { ...nothing, ...ai.connections, [task]: own };
  return { ...settings, ai: { ...ai,
    efforts: { ...savedEfforts(ai), [task]: effort || null },
    models: { ...nothing, ...ai.models, [task]: !own && model === ai.model ? null : model },
    connections: Object.values(connections).some(Boolean) ? connections : null } };
}

const savedEfforts = ai => ai.efforts ?? Object.fromEntries(aiTasks.map(task => [task, ai.effort || null]));

const choiceOf = (source, model) => `${source}:${model ?? ""}`;
const parts = choice => {
  const at = choice.indexOf(":");
  return at < 0 ? { source: "", model: "" } : { source: choice.slice(0, at), model: choice.slice(at + 1) };
};
const listed = text => [...new Set(text.split(",").map(id => id.trim()).filter(Boolean))];
const tokensLabel = value => `${Math.round(value / 1024)}k`;
const reasonOf = reason => String(reason?.message ?? reason);

/** The part of the settings that lists the AI providers, then lets the author choose the model of
    each task among all of them. */
export function createAiSettings({ dialog, invoke, reportError, openPlanUsage }) {
  const field = id => dialog.querySelector(`#${id}`);
  const mode = field("writing-mode");
  const cards = new Map(aiSources.map(source => [source, dialog.querySelector(`.ai-source[data-source="${source}"]`)]));
  const adder = field("ai-source-add");
  const menu = field("ai-source-menu");
  const api = { models: field("openai-models"), context: field("openai-window"), output: field("openai-output") };
  const row = task => ({ task, choice: "", model: dialog.querySelector(`[data-model-task="${task}"]`), effort: dialog.querySelector(`[data-effort-task="${task}"]`) });
  const usual = row("default");
  const rows = aiTasks.map(row);
  const questions = rows.find(({ task }) => task === "question");
  const plan = { provider: planProviders.chatgpt };
  const chatgpt = { status: null, busy: false, message: null, models: null };
  /** The local servers that have a card, by source. */
  const servers = new Map();
  let polling = null;
  let saved = defaultAi;
  let sources = new Set();
  /** The cards that show their details. The others take one line. */
  let expanded = new Set();

  const isOn = () => mode.value === "assisted";
  const uses = source => isOn() && sources.has(source);
  const localSources = () => [...sources].filter(isLocal);
  const nameOf = source => servers.get(source)?.part("name").value.trim() || usualName(source);

  // ----- Models -----

  /** What a source offers: `{ id, label }`, or null while nothing is known of it. */
  function offered(source) {
    const server = servers.get(source);
    const typed = source === "openai" ? api.models : server?.part("models");
    const named = typed ? listed(typed.value).map(id => ({ id, label: id })) : [];
    if (source === "mock") return [{ id: "", label: t("ai-model-simulated") }];
    if (source === "openai") return named;
    if (source === "chatgpt") return chatgpt.models?.map(({ slug, display_name }) => ({ id: slug, label: display_name || slug })) ?? null;
    const loaded = (server.list ?? []).map(({ id, context_window }) => ({ id, label: context_window ? `${id} · ${tokensLabel(context_window)}` : id }));
    const every = [...loaded, ...named.filter(({ id }) => loaded.every(model => model.id !== id))];
    return every.length || server.list ? every : null;
  }

  /** The choice a row runs with, its own or the one it follows. */
  const effective = ({ task, choice }) => choice || (task === "page" && questions.choice) || usual.choice;

  /** The menu of a source: its models, and those chosen that it does not have right now. */
  function group(source) {
    const known = offered(source);
    const models = [...known ?? []];
    for (const { choice } of [usual, ...rows]) {
      const { source: from, model } = parts(choice);
      if (from !== source || models.some(({ id }) => id === model)) continue;
      const note = model && known && source !== "openai" ? t(isLocal(source) ? "ai-status-not-loaded" : "ai-status-not-offered") : "";
      models.push({ id: model, label: [model || t("ai-model-loaded"), note].filter(Boolean).join(" · ") });
    }
    // A server that is not running can be chosen before its models are known.
    if (isLocal(source) && !models.length) models.push({ id: "", label: t("ai-model-loaded") });
    return { source, name: nameOf(source), models };
  }

  function drawModels() {
    const shown = inOrder(sources);
    if (!usual.choice) {
      const first = shown.map(group).find(({ models }) => models.length);
      if (first) usual.choice = choiceOf(first.source, first.models[0].id);
    }
    const groups = shown.map(group).filter(({ models }) => models.length);
    const names = { page: "ai-task-like-questions", default: groups.length ? null : "ai-model-none" };
    for (const { task, choice, model } of [usual, ...rows]) {
      const blank = task in names ? names[task] : "ai-model-default";
      // A task cannot answer with test replies while the others reach a model.
      const mine = task === "default" ? groups : groups.filter(({ source }) => source !== "mock");
      const signature = JSON.stringify([blank && t(blank), mine]);
      if (model.dataset.models !== signature) {
        model.dataset.models = signature;
        model.replaceChildren(...blank ? [new Option(t(blank), "")] : [], ...mine.map(({ source, name, models }) => {
          const options = document.createElement("optgroup");
          options.label = name;
          options.append(...models.map(({ id, label }) => new Option(label, choiceOf(source, id))));
          return options;
        }));
      }
      model.value = choice;
      // The closed menu shows the model alone.
      model.title = choice ? nameOf(parts(choice).source) : "";
    }
    rows.forEach(drawEffort);
  }

  /** The effort levels of the model a task runs on. A chosen level that this model does not have is
      dropped, but only once its levels are known. */
  function drawEffort(row) {
    const { source, model } = parts(effective(row));
    const choice = source in planProviders ? chatgpt.models?.find(({ slug }) => slug === model) : null;
    const isKnown = !(source in planProviders) || Boolean(choice);
    const known = source === "mock" || !source ? [] : isLocal(source) ? localEfforts
      : choice?.reasoning_levels?.length ? choice.reasoning_levels : fallbackEfforts;
    if (isKnown && !known.includes(row.level)) row.level = "";
    const levels = !row.level || known.includes(row.level) ? known : [...known, row.level];
    const level = choice?.default_reasoning;
    const label = t("ai-model-default") + (level ? ` (${t(`chatgpt-effort-${level}`, level)})` : "");
    const signature = JSON.stringify([label, levels]);
    if (row.effort.dataset.levels !== signature) {
      row.effort.dataset.levels = signature;
      row.effort.replaceChildren(new Option(label, ""), ...levels.map(level => new Option(t(`chatgpt-effort-${level}`, level), level)));
    }
    row.effort.value = row.level;
  }

  // ----- Sources -----

  function setState(source, state, text) {
    const card = cards.get(source);
    card.dataset.state = state;
    card.querySelector(".ai-source-state").textContent = text;
  }

  function expand(source, isExpanded) {
    if (isExpanded) expanded.add(source); else expanded.delete(source);
    const card = cards.get(source);
    card.querySelector(".ai-source-toggle").setAttribute("aria-expanded", String(isExpanded));
    card.querySelector(".ai-source-body").hidden = !isExpanded;
  }

  /** The menu that adds a source lists those that are not there yet, and always one more server. */
  function drawAdder() {
    const missing = aiSources.filter(source => source === "local" || !sources.has(source));
    const names = JSON.stringify(missing.map(source => t(`ai-status-name-${source}`)));
    // The same list stays as it is, so an open menu keeps its place.
    if (menu.dataset.names !== names) {
      menu.dataset.names = names;
      menu.replaceChildren(...missing.map(source => {
        const item = document.createElement("button");
        Object.assign(item, { type: "button", tabIndex: -1, textContent: t(`ai-status-name-${source}`) });
        item.setAttribute("role", "menuitem");
        item.addEventListener("click", () => { menu.hidePopover(); add(source); });
        return item;
      }));
    }
    field("ai-sources-help").hidden = sources.size > 0;
  }

  function drawPlan() {
    const { status, busy, message } = chatgpt;
    const isSignedIn = Boolean(status?.signed_in);
    const isAllowed = Boolean(status?.plan_usage);
    field("chatgpt-account").textContent = message ?? (busy ? t("chatgpt-waiting")
      : isSignedIn ? `${t("chatgpt-signed-in")} ${status.email ?? ""}`.trim() : status ? t("chatgpt-signed-out") : "");
    field("chatgpt-sign-in").hidden = !status && !message || isSignedIn || busy;
    field("chatgpt-cancel-sign-in").hidden = !busy;
    field("chatgpt-allow-plan").hidden = !isSignedIn || busy || isAllowed;
    field("chatgpt-sign-out").hidden = !isSignedIn || busy;
    field("chatgpt-settings-usage").hidden = !isSignedIn || busy;
    setState("chatgpt", message ? "error" : !status ? "checking" : isSignedIn && isAllowed ? "connected" : "attention",
      message ? t("ai-source-offline") : !status ? "" : !isSignedIn ? t("ai-source-signed-out") : isAllowed ? t("ai-status-connected") : t("chatgpt-plan-disabled"));
  }

  function drawApi() {
    const isComplete = Object.values(api).every(input => input.value.trim());
    setState("openai", isComplete ? "ready" : "attention", isComplete ? listed(api.models.value).join(", ") : t("ai-source-incomplete"));
  }

  function draw() {
    const isAssisted = isOn();
    const configuration = field("ai-configuration");
    configuration.hidden = configuration.disabled = !isAssisted;
    field("writing-mode-help").textContent = t(isAssisted ? "assisted-mode-help" : "manual-mode-help");
    for (const [source, card] of cards) {
      card.hidden = card.disabled = !sources.has(source);
      expand(source, expanded.has(source));
    }
    drawAdder();
    drawApi();
    drawPlan();
    for (const server of servers.values()) server.draw();
    drawModels();
    for (const source of localSources()) if (isAssisted) servers.get(source).start();
    if (uses("chatgpt") && !chatgpt.status && !chatgpt.busy && !chatgpt.message) void refreshPlan();
    const isPolling = dialog.open && localSources().some(uses);
    if (isPolling && !polling) polling = setInterval(() => { for (const source of localSources()) void servers.get(source).detect(); }, pollEvery);
    if (!isPolling && polling) { clearInterval(polling); polling = null; }
  }

  function add(kind) {
    let source = kind;
    // The number of a server that is still saved stays its own, because it also names its key.
    for (let number = 2; isLocal(source) && (sources.has(source) || saved.sources?.includes(source)); number++) source = `local-${number}`;
    if (isLocal(source)) openServer({ ...serverOf(defaultAi, source), id: source }, true);
    sources.add(source);
    expanded.add(source);
    draw();
    const card = cards.get(source);
    (card.querySelector(".ai-source-body input") ?? card.querySelector(".ai-source-toggle")).focus();
  }

  function remove(source) {
    sources.delete(source);
    expanded.delete(source);
    for (const row of [usual, ...rows]) if (parts(row.choice).source === source) row.choice = "";
    draw();
    adder.focus();
  }

  // ----- Local servers -----

  function connectCard(source) {
    const card = cards.get(source);
    card.querySelector(".ai-source-toggle").addEventListener("click", () => expand(source, !expanded.has(source)));
    card.querySelector(".ai-source-remove").addEventListener("click", () => remove(source));
  }

  /** The card of one more server, made from that of the first. */
  function copyCard(source) {
    const card = cards.get("local").cloneNode(true);
    card.dataset.source = source;
    for (const node of [card, ...card.querySelectorAll("*")]) {
      for (const name of ["id", "aria-controls", "aria-labelledby", "aria-describedby"]) {
        if (node.hasAttribute(name)) node.setAttribute(name, `${node.getAttribute(name)}-${numberOf(source)}`);
      }
    }
    cards.get(inOrder([...cards.keys(), source]).filter(isLocal).findLast(id => numberOf(id) < numberOf(source))).after(card);
    cards.set(source, card);
    connectCard(source);
  }

  /** Shows a server in its card. A new one starts without a key, whatever an earlier one left. */
  function openServer(settings, isNew = false) {
    const source = settings.id;
    if (!cards.has(source)) copyCard(source);
    if (!servers.has(source)) servers.set(source, createServer(source));
    servers.get(source).open(settings, isNew);
  }

  function createServer(source) {
    const card = cards.get(source);
    const part = name => card.querySelector(`[data-part="${name}"]`);
    const key = part("key");
    const endpoint = part("endpoint");
    const server = { part, list: null, open, draw: drawServer, start, detect, saveKey, read: readServer };
    let busy = false, isStarted = false, error = null, signature = "", clearing = null, version = 0;

    function open({ name, endpoint: address, models, context_window, output_limit }, isNew) {
      version++;
      part("name").value = name ?? "";
      endpoint.value = address;
      part("models").value = (models ?? []).join(", ");
      part("context").value = context_window ?? "";
      part("output").value = output_limit ?? "";
      part("entered").open = Boolean(models?.length || context_window);
      key.value = "";
      Object.assign(server, { list: null });
      busy = isStarted = false;
      error = null;
      signature = "";
      clearing = isNew && source !== "local" ? invoke("local_key_remove", { server: source }) : null;
    }

    function readServer() {
      return { id: source, name: part("name").value.trim(), endpoint: endpoint.value.trim(), models: listed(part("models").value),
        context_window: part("context").valueAsNumber || null, output_limit: part("output").valueAsNumber || null };
    }

    function drawServer() {
      const { list } = server;
      const isMissing = Boolean(list?.length) && !part("context").value && list.some(({ context_window }) => !context_window);
      card.querySelector(".ai-source-name").textContent = nameOf(source);
      part("name").placeholder = usualName(source);
      part("models-status").textContent = error ?? (!list ? "" : !list.length ? t("local-models-none") : isMissing ? t("local-context-missing") : "");
      if (isMissing) part("entered").open = true;
      const isBlank = !endpoint.value.trim();
      setState(source, error ? "error" : isBlank ? "attention" : !list ? "checking" : list.length && !isMissing ? "connected" : "attention",
        error ? t("ai-source-offline") : isBlank || isMissing ? t("ai-source-incomplete") : !list ? "" : !list.length ? t("ai-source-no-model")
          : [t("ai-status-connected"), ...list.map(({ id }) => id)].join(" · "));
    }

    /** Reads the key and the models once, when the card first shows. */
    function start() {
      if (isStarted) return;
      isStarted = true;
      void readKey();
      void detect();
    }

    /** A saved key shows as a masked label with Remove; otherwise the entry field shows. */
    function drawKey(hint, note) {
      const isSaved = typeof hint === "string";
      part("key-entry").hidden = isSaved;
      part("key-saved").hidden = !isSaved;
      part("key-hint").textContent = isSaved ? `${t("local-key-saved")} · ${hint}` : "";
      part("key-status").textContent = note ?? (isSaved ? "" : t("local-key-none"));
    }

    /** Shows whether a key is saved for this server; only its masked label comes back. */
    async function readKey() {
      try {
        await clearing;
        drawKey(await invoke("local_key_status", { server: source }));
      } catch (reason) { drawKey(null, reasonOf(reason)); }
    }

    /** Saves a typed key; the field empties as soon as the key is stored. */
    async function saveKey() {
      const typed = key.value.trim();
      if (!typed) return;
      try {
        await clearing;
        const hint = await invoke("local_key_save", { server: source, key: typed });
        key.value = "";
        drawKey(hint);
        void detect();
      } catch (reason) {
        drawKey(null, reasonOf(reason));
      }
    }

    /** Reads the server's loaded models (`GET /v1/models`). It is asked again while the settings are
        open, so loading or unloading a model shows up without a button. */
    async function detect() {
      const address = endpoint.value.trim();
      if (busy || !address || !endpoint.checkValidity()) return;
      const mine = version;
      busy = true;
      let list = null, problem = null;
      try {
        await clearing;
        list = await invoke("local_models", { server: source, endpoint: address });
      } catch (reason) {
        problem = reasonOf(reason);
      }
      if (mine !== version) return;
      busy = false;
      if (address !== endpoint.value.trim()) { void detect(); return; }
      server.list = list;
      error = problem;
      // "The loaded model" was only a name for a model that was not known yet.
      if (list?.length) for (const row of [usual, ...rows]) if (row.choice === choiceOf(source, "")) row.choice = choiceOf(source, list[0].id);
      const found = JSON.stringify([list, problem]);
      if (found === signature) return;
      signature = found;
      draw();
    }

    for (const name of ["name", "models", "context", "output"]) part(name).addEventListener("change", draw);
    endpoint.addEventListener("change", () => {
      server.list = error = null;
      signature = "";
      draw();
      void detect();
    });
    key.addEventListener("change", saveKey);
    key.addEventListener("keydown", event => {
      if (event.key !== "Enter") return;
      event.preventDefault();
      void saveKey();
    });
    part("key-remove").addEventListener("click", async () => {
      try {
        drawKey(await invoke("local_key_remove", { server: source }));
        key.focus();
        void detect();
      } catch (reason) {
        part("key-status").textContent = reasonOf(reason);
      }
    });
    return server;
  }

  // ----- ChatGPT plan -----

  async function loadPlanModels() {
    if (chatgpt.models || !chatgpt.status?.plan_usage) return;
    try { chatgpt.models = await invoke("plan_models", plan); }
    catch (reason) { chatgpt.message = reasonOf(reason); }
  }

  async function refreshPlan() {
    try {
      chatgpt.status = await invoke("plan_status", plan);
      chatgpt.message = null;
    } catch (reason) {
      chatgpt.message = reasonOf(reason);
    }
    // Older settings do not say which sources were added. An account that is signed in is one.
    if (!saved.sources && chatgpt.status?.signed_in) sources.add("chatgpt");
    if (sources.has("chatgpt")) await loadPlanModels();
    draw();
  }

  async function signIn(consent) {
    if (chatgpt.busy) return;
    Object.assign(chatgpt, { busy: true, message: null });
    drawPlan();
    try {
      chatgpt.status = await invoke("plan_sign_in", { ...plan, consent });
      chatgpt.models = null;
    } catch (reason) {
      chatgpt.message = reasonOf(reason);
    }
    chatgpt.busy = false;
    await loadPlanModels();
    draw();
  }

  async function signOut() {
    try {
      const { remote_revoked } = await invoke("plan_sign_out", plan);
      Object.assign(chatgpt, { status: null, models: null });
      await refreshPlan();
      if (!remote_revoked) field("chatgpt-account").textContent = t("chatgpt-revocation-unconfirmed");
    } catch (reason) {
      chatgpt.message = reasonOf(reason);
      drawPlan();
    }
  }

  // ----- Reading and writing the settings -----

  function open(ai) {
    saved = ai;
    mode.value = ai.enabled ? "assisted" : "manual";
    sources = new Set(sourcesOf(ai));
    expanded = new Set();
    usual.choice = ai.provider ? choiceOf(ai.provider, ai.provider === "mock" ? "" : ai.model) : "";
    const efforts = savedEfforts(ai);
    for (const row of rows) {
      const isChosen = ai.connections?.[row.task] || ai.models?.[row.task];
      row.choice = isChosen ? choiceOf(taskConnection(ai, row.task), taskConfiguration(ai, row.task).model) : "";
      row.level = efforts[row.task] ?? "";
      row.effort.dataset.levels = "";
    }
    // Limits were saved for the main source only before each source had its own.
    const limits = ai.entered?.openai ?? (ai.provider === "openai" && ai.context_window
      ? { models: [ai.model], context_window: ai.context_window, output_limit: ai.output_limit } : {});
    api.models.value = (limits.models ?? []).join(", ");
    api.context.value = limits.context_window ?? "";
    api.output.value = limits.output_limit ?? "";
    // The cards of the other servers are made again from what is saved.
    for (const source of [...cards.keys()].filter(source => isLocal(source) && source !== "local")) {
      cards.get(source).remove();
      cards.delete(source);
      servers.delete(source);
    }
    for (const source of localSources()) openServer(serverOf(ai, source));
    if (!chatgpt.busy) Object.assign(chatgpt, { status: null, message: null });
    draw();
    if (isOn() && !ai.sources && !sources.has("chatgpt")) void refreshPlan();
  }

  function limitsOf({ source, model }, own) {
    if (!(source in planProviders)) return { context_window: own?.context_window ?? null, output_limit: own?.output_limit ?? null };
    const choice = chatgpt.models?.find(({ slug }) => slug === model);
    const known = saved.provider === source && saved.model === model ? saved.context_window : null;
    return { context_window: choice?.context_window ?? known ?? planLimits.context_window, output_limit: planLimits.output_limit };
  }

  /** The AI settings as they stand in the dialog. */
  function read() {
    const main = parts(usual.choice);
    const own = inOrder(localSources()).map(source => servers.get(source).read());
    const openai = sources.has("openai")
      ? { models: listed(api.models.value), context_window: api.context.valueAsNumber || null, output_limit: api.output.valueAsNumber || null } : null;
    const byTask = value => {
      const values = Object.fromEntries(rows.map(row => [row.task, value(row) || null]));
      return Object.values(values).some(Boolean) ? values : null;
    };
    return {
      enabled: isOn(), provider: main.source || null, model: main.model, endpoint: own[0]?.endpoint || defaultAi.endpoint,
      ...limitsOf(main, main.source === "openai" ? openai : own.find(({ id }) => id === main.source)),
      efforts: byTask(({ level }) => level) ?? Object.fromEntries(aiTasks.map(task => [task, null])),
      models: byTask(({ choice }) => parts(choice).model), connections: byTask(({ choice }) => parts(choice).source),
      sources: inOrder(sources), servers: own.length ? own : null, entered: openai ? { local: null, openai } : null,
    };
  }

  mode.addEventListener("change", draw);
  aiSources.forEach(connectCard);
  adder.addEventListener("keydown", event => {
    if (event.key !== "ArrowDown") return;
    event.preventDefault();
    menu.showPopover();
  });
  menu.addEventListener("toggle", event => {
    const isOpen = event.newState === "open";
    adder.setAttribute("aria-expanded", String(isOpen));
    if (!isOpen) return;
    const { right, bottom } = adder.getBoundingClientRect();
    menu.style.right = `${document.documentElement.clientWidth - right}px`;
    menu.style.top = `${Math.min(bottom + 4, innerHeight - menu.offsetHeight - 4)}px`;
    menu.firstElementChild.focus();
  });
  menu.addEventListener("keydown", event => {
    const items = [...menu.children];
    const at = items.indexOf(document.activeElement);
    const next = { ArrowDown: (at + 1) % items.length, ArrowUp: (at - 1 + items.length) % items.length, Home: 0, End: items.length - 1 }[event.key];
    if (event.key === "Tab") menu.hidePopover();
    if (next === undefined) return;
    event.preventDefault();
    items[next].focus();
  });
  dialog.querySelector(".settings-body").addEventListener("scroll", () => { if (menu.matches(":popover-open")) menu.hidePopover(); });
  // The browser cannot point at a wrong value in a folded card.
  field("ai-configuration").addEventListener("invalid", event => {
    const source = event.target.closest(".ai-source")?.dataset.source;
    if (source) expand(source, true);
    const details = event.target.closest("details");
    if (details) details.open = true;
  }, true);
  for (const row of [usual, ...rows]) {
    row.model.addEventListener("change", () => { row.choice = row.model.value; drawModels(); });
    row.effort?.addEventListener("change", () => { row.level = row.effort.value; });
  }
  for (const input of Object.values(api)) input.addEventListener("change", draw);
  field("chatgpt-sign-in").addEventListener("click", () => signIn(false));
  field("chatgpt-allow-plan").addEventListener("click", () => signIn(true));
  field("chatgpt-cancel-sign-in").addEventListener("click", () => invoke("plan_cancel_sign_in").catch(reportError));
  field("chatgpt-settings-usage").addEventListener("click", () => openPlanUsage(plan.provider));
  field("chatgpt-sign-out").addEventListener("click", signOut);

  return {
    open, read,
    /** Draws again and starts or stops watching the local servers, as the dialog opens or closes. */
    refresh: draw,
    /** Stores a key that was typed but not left yet. */
    async store() { if (isOn()) await Promise.all(localSources().map(source => servers.get(source).saveKey())); },
  };
}
