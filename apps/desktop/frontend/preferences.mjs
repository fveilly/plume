import { localize, t } from "./localization.mjs";
import { createAppearance } from "./appearance.mjs";
import { aiTasks, createAiSettings, defaultAi, fallbackEfforts, isLocal, localEfforts, planProviders, serverOf, sourceName, sourcesOf,
  taskConfiguration, taskConnection, withTaskConfiguration } from "./ai-settings.mjs";

const defaults = {
  version: 1, theme: "light", language: "system", reopen_last_project: false, check_updates: null,
  font_size: 17, indent_width: 4, spellcheck: true, autosave_ms: 750,
  diagnostics_enabled: true, diagnostics_delay_ms: 750,
  sync_preview_scroll: true, show_line_numbers: false, show_format_toolbar: false,
  focus_show_workspaces: false, focus_show_chapters: false, focus_show_modes: true,
  focus_show_status: true, focus_show_line_numbers: true, focus_show_format_toolbar: true,
  confirm_assistant_actions: false, book_research: true,
  ai: defaultAi,
};

export function createPreferences({ dialog, invoke, onApply, reportError, openPlanUsage, refreshTypography, pageWidth, mainMenu, sceneLines }) {
  const form = dialog.querySelector("form");
  const error = dialog.querySelector("[role=alert]");
  const field = id => dialog.querySelector(`#${id}`);
  const tabList = form.querySelector('[role="tablist"]');
  const tabs = [...tabList.querySelectorAll('[role="tab"]')];
  const body = form.querySelector(".settings-body");
  const systemTheme = matchMedia("(prefers-color-scheme: dark)");
  const appearancePanel = field("settings-appearance");
  const appearance = createAppearance(appearancePanel, refreshTypography, invoke);
  let settings = { ...defaults };
  let saving = false;
  let loadError;
  const aiSettings = createAiSettings({ dialog, invoke, reportError, openPlanUsage });

  function applyLocalization(data) {
    if (data?.languages) {
      const select = form.elements.namedItem("language");
      const options = data.languages.map(({ code, name }) => {
        const option = new Option(name, code);
        option.lang = code;
        return option;
      });
      select.replaceChildren(select.options[0], ...options);
      select.value = settings.language;
    }
    localize(data);
  }

  function selectTab(selected) {
    const showAppearance = selected.getAttribute("aria-controls") === appearancePanel.id;
    if (showAppearance) void appearance.loadFonts();
    appearance.watchFolder(showAppearance);
    for (const tab of tabs) {
      const current = tab === selected;
      tab.tabIndex = current ? 0 : -1;
      tab.setAttribute("aria-selected", String(current));
      field(tab.getAttribute("aria-controls")).hidden = !current;
    }
    body.scrollTop = 0;
  }

  function applyAppearance() {
    if (dialog.open) appearance.preview(systemTheme.matches);
    else appearance.restore(settings, systemTheme.matches);
  }

  function apply(previous) {
    appearance.restore(settings, systemTheme.matches);
    const root = document.documentElement;
    root.style.setProperty("--indent-width", String(settings.indent_width));
    for (const editor of [document.getElementById("manuscript"), document.getElementById("translation-target-text")]) editor.spellcheck = settings.spellcheck;
    onApply(settings, previous);
  }

  /** Opens the settings on the tab that sets the AI connection. */
  function openAssistance() {
    open();
    const tab = field("settings-assistance-tab");
    selectTab(tab);
    tab.focus();
  }

  function open() {
    if (dialog.open) return;
    for (const [key, value] of Object.entries(settings)) {
      const input = form.elements.namedItem(key);
      if (!input) continue;
      if (input.type === "checkbox") input.checked = value;
      else input.value = value;
    }
    for (const kind of ["page", "split"]) field(`settings-${kind}-width`).value = pageWidth.current(kind);
    field("settings-menu-bar").checked = mainMenu.barShown();
    field("settings-scene-rail").checked = sceneLines.shown();
    appearance.open(settings);
    appearance.preview(systemTheme.matches);
    aiSettings.open(settings.ai ?? defaultAi);
    error.textContent = loadError ?? "";
    error.hidden = !loadError;
    selectTab(tabs[0]);
    dialog.showModal();
    aiSettings.refresh();
    tabs[0].focus();
  }

  tabList.addEventListener("click", event => {
    const tab = event.target.closest('[role="tab"]');
    if (tab) selectTab(tab);
  });
  tabList.addEventListener("keydown", event => {
    const index = tabs.indexOf(event.target);
    if (index < 0 || !["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const next = event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1
      : (index + (event.key === "ArrowLeft" ? -1 : 1) + tabs.length) % tabs.length;
    selectTab(tabs[next]);
    tabs[next].focus();
  });
  let findingInvalid = false;
  form.addEventListener("invalid", event => {
    if (findingInvalid) return;
    const panel = event.target.closest('[role="tabpanel"]');
    if (!panel) return;
    findingInvalid = true;
    if (panel.hidden) selectTab(field(panel.getAttribute("aria-labelledby")));
    queueMicrotask(() => { findingInvalid = false; });
  }, true);

  form.addEventListener("submit", async event => {
    event.preventDefault();
    if (saving) return;
    saving = true;
    await aiSettings.store();
    error.hidden = true;
    const next = { ...settings };
    for (const input of form.elements) {
      if (!input.name) continue;
      next[input.name] = input.type === "checkbox" ? input.checked
        : ["number", "range"].includes(input.type) ? input.valueAsNumber : input.value;
    }
    // An empty box is not yet an answer to the question of the first start.
    if (settings.check_updates === null && !next.check_updates) next.check_updates = null;
    next.appearance = appearance.draft();
    next.theme = appearance.themePreference();
    next.ai = aiSettings.read();
    const buttons = [...form.querySelectorAll("button")];
    buttons.forEach(button => { button.disabled = true; });
    try {
      const file = await invoke("save_preferences", { settings: next });
      const previous = settings;
      settings = file.settings;
      appearance.resetZoom();
      loadError = null;
      applyLocalization(file.localization);
      apply(previous);
      for (const kind of ["page", "split"]) pageWidth.choose(kind, field(`settings-${kind}-width`).value);
      await mainMenu.choose(field("settings-menu-bar").checked);
      sceneLines.choose(field("settings-scene-rail").checked);
      dialog.close();
    } catch (reason) {
      error.textContent = String(reason?.message ?? reason);
      error.hidden = false;
    } finally {
      buttons.forEach(button => { button.disabled = false; });
      saving = false;
    }
  });
  dialog.addEventListener("cancel", event => { if (saving) event.preventDefault(); });
  dialog.addEventListener("close", () => {
    appearance.watchFolder(false);
    applyAppearance();
    aiSettings.refresh();
  });
  appearancePanel.addEventListener("input", applyAppearance);
  field("cancel-settings").addEventListener("click", () => dialog.close());
  field("open-settings-folder").addEventListener("click", async () => {
    try { await invoke("open_settings_folder"); }
    catch (reason) {
      error.textContent = String(reason?.message ?? reason);
      error.hidden = false;
    }
  });
  systemTheme.addEventListener("change", applyAppearance);

  async function save(next) {
    const file = await invoke("save_preferences", { settings: next });
    const previous = settings;
    settings = file.settings;
    loadError = null;
    applyLocalization(file.localization);
    apply(previous);
  }

  /** The saved settings for `task` and every source a comparison can use. Test replies are always
      the same, so they offer nothing to compare. */
  async function taskChoices(task) {
    const ai = settings.ai ?? defaultAi;
    const current = { connection: taskConnection(ai, task), ...taskConfiguration(ai, task) };
    const saved = id => [id === ai.provider && ai.model, ...aiTasks.filter(name => taskConnection(ai, name) === id).map(name => ai.models?.[name])].filter(Boolean);
    const own = (id, models) => [...new Set([...models, ...saved(id)])];
    const added = sourcesOf(ai);
    const connections = [];
    if (!ai.enabled) return { current, connections };
    connections.push(...await Promise.all(added.filter(isLocal).map(async id => {
      let models = [];
      try {
        models = (await invoke("local_models", { server: id, endpoint: serverOf(ai, id).endpoint })).map(({ id }) => id);
      } catch {
        // A stopped server still appears; its run reports the problem.
      }
      return { id, efforts: localEfforts, models: own(id, models) };
    })));
    for (const [id, provider] of Object.entries(planProviders)) {
      // Older settings do not list a signed-in account that no task uses.
      if (ai.sources && !added.includes(id)) continue;
      try {
        const status = await invoke("plan_status", { provider });
        if (!status.signed_in && !added.includes(id)) continue;
        const list = await invoke("plan_models", { provider });
        const levels = new Set(list.flatMap(({ reasoning_levels }) => reasoning_levels ?? []));
        const models = list.map(({ slug }) => slug);
        connections.push({ id, efforts: levels.size ? [...levels] : fallbackEfforts, models: own(id, models) });
      } catch {
        if (added.includes(id)) connections.push({ id, efforts: fallbackEfforts, models: saved(id) });
      }
    }
    if (added.includes("openai")) connections.push({ id: "openai", efforts: fallbackEfforts, models: own("openai", ai.entered?.openai?.models ?? []) });
    // The connection of the task comes first.
    connections.sort((a, b) => (b.id === current.connection) - (a.id === current.connection));
    return { current, connections: connections.map(connection => ({ ...connection, name: sourceName(ai, connection.id) })) };
  }

  return {
    open,
    openAssistance,
    current: () => settings,
    zoomText(event) { if (!dialog.open) appearance.zoom(event, settings, systemTheme.matches); },
    taskChoices,
    async setTaskConfiguration(task, configuration) {
      await save(withTaskConfiguration(settings, task, configuration));
    },
    setCheckUpdates: agreed => save({ ...settings, check_updates: agreed }),
    async updateTranslationLanguage(language, choice) {
      const languages = await invoke("update_translation_language", { language, choice });
      settings = { ...settings, translation_languages: languages };
    },
    async load() {
      try {
        const file = await invoke("load_preferences");
        settings = { ...defaults, ...file.settings };
        applyLocalization(file.localization);
        await appearance.loadFolderTheme(settings);
      } catch (reason) {
        loadError = String(reason?.message ?? reason);
        reportError(reason);
      }
      apply();
    },
  };
}
