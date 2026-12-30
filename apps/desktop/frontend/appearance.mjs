import { t } from "./localization.mjs";

const fontFields = {
  interface_font: ["interface-font", "--interface-font"],
  text_font: ["text-font", "--text-font"],
  monospace_font: ["monospace-font", "--monospace-font"],
};

function accentInk(hex) {
  const [red, green, blue] = hex.slice(1).match(/../g).map(pair => {
    const channel = parseInt(pair, 16) / 255;
    return channel <= .04045 ? channel / 12.92 : ((channel + .055) / 1.055) ** 2.4;
  });
  return .2126 * red + .7152 * green + .0722 * blue > .179 ? "#000" : "#fff";
}

export function createAppearance(panel, refreshTypography, invoke) {
  const root = document.documentElement;
  const field = id => panel.querySelector(`#${id}`);
  const theme = field("appearance-theme");
  const folderError = field("folder-theme-error");
  const color = field("appearance-accent");
  const size = field("appearance-font-size");
  const quickSize = field("quick-font-size");
  const fontSelects = Object.values(fontFields).map(([id]) => field(id));
  const sheet = new CSSStyleSheet();
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  let styles = [];
  let appliedStyles = [];
  let accent = "";
  let sessionSize;
  let lastZoom = -Infinity;
  let fontFamilies = [];
  let loadingFonts;
  let folderFiles = [];
  let catalogRequest = 0;
  let catalogPending = false;
  let catalogTimer;
  const folderCss = new Map();

  const folderFile = (value = theme.value) => value.startsWith("file:") ? value.slice(5) : "";

  function renderThemes(selected = theme.value) {
    theme.querySelectorAll("optgroup").forEach(group => group.remove());
    const folder = document.createElement("optgroup");
    folder.label = t("folder-themes");
    for (const name of folderFiles.toSorted((a, b) => a.localeCompare(b, root.lang || undefined))) {
      folder.append(new Option(name.slice(0, -4), `file:${name}`));
    }
    const missing = folderFile(selected);
    if (missing && !folderFiles.includes(missing)) {
      folder.append(new Option(`${missing} · ${t("missing-folder-theme")}`, selected));
    }
    if (folder.children.length) theme.append(folder);

    const imported = document.createElement("optgroup");
    imported.label = t("local-themes");
    for (const style of styles.filter(style => style.kind === "theme")) {
      imported.append(new Option(style.name, `import:${style.name}`));
    }
    if (imported.children.length) theme.append(imported);
    theme.value = selected;
    if (!theme.value) theme.value = "system";
  }

  async function refreshFolderThemes(selected) {
    const request = ++catalogRequest;
    catalogPending = true;
    try {
      const catalog = await invoke("local_themes", { selected });
      if (request !== catalogRequest || !catalog) return;
      folderError.hidden = true;
      if (catalog.files.length !== folderFiles.length || catalog.files.some((name, i) => name !== folderFiles[i])) {
        folderFiles = catalog.files;
        renderThemes();
      }
      if (selected && (folderCss.get(selected) ?? null) !== catalog.active_css) {
        if (catalog.active_css == null) folderCss.delete(selected);
        else folderCss.set(selected, catalog.active_css);
        panel.dispatchEvent(new Event("input"));
      }
    } catch {
      if (request === catalogRequest) showFolderError();
    } finally {
      if (request === catalogRequest) catalogPending = false;
    }
  }

  function showFolderError() {
    folderError.textContent = t("folder-theme-error");
    folderError.hidden = false;
  }

  theme.addEventListener("input", () => {
    for (const style of styles) {
      if (style.kind === "theme") style.enabled = theme.value === `import:${style.name}`;
    }
    if (folderFile()) void refreshFolderThemes(folderFile());
  });
  field("open-themes-folder").addEventListener("click", async () => {
    try { await invoke("open_themes_folder"); }
    catch { showFolderError(); }
  });

  function populateFonts(select, value) {
    select.querySelectorAll("[data-font-family]").forEach(option => option.remove());
    const names = value && value !== "@system" && !fontFamilies.includes(value)
      ? [...fontFamilies, value] : fontFamilies;
    for (const name of names.toSorted((a, b) => a.localeCompare(b, root.lang || undefined))) {
      const option = new Option(name, name);
      option.dataset.fontFamily = "";
      select.add(option);
    }
    select.value = value;
  }

  function apply(settings, systemDark) {
    const { theme, font_size: fontSize, appearance = {} } = settings;
    const active = (appearance.styles ?? []).filter(style => style.enabled);
    const followSystem = theme === "system" || appearance.theme_file || active.some(style => style.kind === "theme");
    root.dataset.theme = followSystem ? (systemDark ? "dark" : "light") : theme;
    root.style.setProperty("--writing-size", `${fontSize}px`);
    const customAccent = /^#[\da-f]{6}$/i.test(appearance.accent) ? appearance.accent : "";
    root.style.setProperty("--custom-accent", customAccent);
    root.style.setProperty("--custom-accent-strong", customAccent ? "color-mix(in srgb, var(--accent) 35%, light-dark(black, white))" : "");
    root.style.setProperty("--accent-button-ink", customAccent ? accentInk(customAccent) : "");
    for (const [key, [, property]] of Object.entries(fontFields)) {
      const name = appearance[key]?.trim();
      const system = key === "monospace_font" ? "ui-monospace" : "system-ui";
      root.style.setProperty(property, name === "@system" ? system : name ? JSON.stringify(name) : "");
    }

    active.sort((a, b) => Number(b.kind === "theme") - Number(a.kind === "theme"));
    const css = active.map(style => style.css);
    const customTheme = folderCss.get(appearance.theme_file);
    if (customTheme !== undefined) css.unshift(customTheme);
    if (css.length !== appliedStyles.length || css.some((source, i) => source !== appliedStyles[i])) {
      appliedStyles = css;
      sheet.replaceSync("@scope (.workspace, .topbar, .status-bar, .welcome-actions) {}");
      const parsed = new CSSStyleSheet();
      const scope = sheet.cssRules[0];
      // Parse separately so a file cannot close the scope and affect Settings.
      for (const source of css) {
        parsed.replaceSync(source);
        for (const rule of parsed.cssRules) {
          try { scope.insertRule(rule.cssText, scope.cssRules.length); }
          catch { /* Rules such as @font-face are excluded from the workspace scope. */ }
        }
      }
    }
    color.value = customAccent || getComputedStyle(root).getPropertyValue("--base-accent").trim();
    field("reset-accent").disabled = !customAccent;
    field("font-size-value").value = `${fontSize} px`;
    refreshTypography();
  }

  function draft() {
    return {
      accent,
      ...Object.fromEntries(Object.entries(fontFields).map(([key, [id]]) => [key, field(id).value.trim()])),
      quick_font_size: quickSize.checked,
      theme_file: folderFile(),
      styles,
    };
  }

  color.addEventListener("input", () => { accent = color.value; });
  field("reset-accent").addEventListener("click", () => {
    accent = "";
    panel.dispatchEvent(new Event("input"));
  });
  field("reset-font-size").addEventListener("click", () => {
    size.value = size.defaultValue || "17";
    panel.dispatchEvent(new Event("input"));
  });

  return {
    async loadFolderTheme(settings) {
      const saved = settings.appearance?.theme_file;
      if (saved) await refreshFolderThemes(saved);
    },
    watchFolder(active) {
      clearInterval(catalogTimer);
      if (!active) return;
      void refreshFolderThemes(folderFile());
      catalogTimer = setInterval(() => {
        if (!catalogPending) void refreshFolderThemes(folderFile());
      }, 1500);
    },
    loadFonts() {
      loadingFonts ??= invoke("installed_font_families").then(families => {
        fontFamilies = [...new Set(families ?? [])];
        for (const select of fontSelects) populateFonts(select, select.value);
      }).catch(() => { loadingFonts = undefined; });
      return loadingFonts;
    },
    open(settings) {
      const appearance = settings.appearance ?? {};
      accent = appearance.accent ?? "";
      for (const [key, [id]] of Object.entries(fontFields)) populateFonts(field(id), appearance[key] ?? "");
      quickSize.checked = appearance.quick_font_size ?? false;
      styles = (appearance.styles ?? []).map(style => ({ ...style }));
      const savedFile = appearance.theme_file;
      const imported = styles.find(style => style.kind === "theme" && style.enabled);
      for (const name of folderCss.keys()) if (name !== savedFile) folderCss.delete(name);
      renderThemes(savedFile ? `file:${savedFile}` : imported ? `import:${imported.name}` : settings.theme);
      folderError.hidden = true;
    },
    apply,
    draft,
    themePreference() { return theme.value.includes(":") ? "system" : theme.value; },
    preview(systemDark) {
      apply({ theme: theme.value, font_size: size.valueAsNumber, appearance: draft() }, systemDark);
    },
    restore(settings, systemDark) {
      apply({ ...settings, font_size: sessionSize ?? settings.font_size }, systemDark);
    },
    resetZoom() { sessionSize = undefined; },
    zoom(event, settings, systemDark) {
      if (!event.ctrlKey || !event.deltaY || !settings.appearance?.quick_font_size) return;
      event.preventDefault();
      if (event.timeStamp - lastZoom < 65) return;
      lastZoom = event.timeStamp;
      sessionSize = Math.max(Number(size.min), Math.min(Number(size.max),
        (sessionSize ?? settings.font_size) - Math.sign(event.deltaY)));
      this.restore(settings, systemDark);
    },
  };
}
