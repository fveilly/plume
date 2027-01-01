import { byteRangeText, chapterTitle, draftChapterText, editingText, editorRange, editorText, framed, insertFootnoteSource, pageFrame, updateSource, withTitle } from "./buffer.mjs";
import { createWorldbuilding } from "./worldbuilding.mjs";
import { createFactInspector } from "./knowledge.mjs";
import { createTimeline } from "./timeline.mjs";
import { createScenePeople, createSheet } from "./sheet.mjs";
import { createEventDialog } from "./storyline.mjs";
import { createTranslation } from "./translation.mjs";
import { createChangeImpact } from "./change-impact.mjs";
import { createPlanUsage, openAiAttemptDetails } from "./provider-usage.mjs";
import { createAuthoring } from "./authoring.mjs";
import { createRewrite, insertionExcerpt } from "./rewrite.mjs";
import { createExtraction } from "./extraction.mjs";
import { createAnalysis } from "./analysis.mjs";
import { createBookCheck } from "./book-check.mjs";
import { createPageWriter, duration, pageRequests, pageStages, pageTotals } from "./page-writer.mjs";
import { evidenceMatches, passageRange, wholeParagraphs, movedPassage } from "./stylist.mjs";
import { createEditorialReview } from "./editorial-review.mjs";
import { createModelTrial } from "./model-trial.mjs";
import { createChatComparisons } from "./chat-comparison.mjs";
import { createAiStatus } from "./ai-status.mjs";
import { createBackgroundActivity } from "./background-activity.mjs";
import { assistantInstruction, assistantIntent, assistantScope, createAssistant } from "./assistant.mjs";
import { createDiagnostics, diagnosticMatchesEditor, sameDiagnosticPassage } from "./diagnostics.mjs";
import { createSpelling } from "./spelling.mjs";
import { createFindMark, measureEditor, revealMatch, scanMatches, typographyChanged, watchSize } from "./find.mjs";
import { applyTextEdit, editContextMenu, formattingEdit, indentationEdit, linkEdit } from "./editing.mjs";
import { connectionsInUse, planProviders, sourceName } from "./ai-settings.mjs";
import { createPreferences } from "./preferences.mjs";
import { errorPlain, errorText, formatNumber, locale, named, t } from "./localization.mjs";
import { researchCeiling } from "./research-activity.mjs";
import { createPreviewScroll } from "./preview-scroll.mjs";
import { footnoteInsertion, groupPreviewFootnotes, noteRanges } from "./footnotes.mjs";
import { createLineNumbers } from "./line-numbers.mjs";
import { createStatistics } from "./statistics.mjs";
import { createLanguagePicker, languageName } from "./language-picker.mjs";
import { createRecentProjects } from "./recent-projects.mjs";
import { drawTextDiff, movedOffsets } from "./disk-changes.mjs";
import { createGitComparison } from "./git-comparison.mjs";
import { createBooksImport } from "./books-import.mjs";
import { createClosing } from "./closing.mjs";
import { createAssistantWidth } from "./assistant-width.mjs";
import { createMainMenu } from "./main-menu.mjs";
import { createPageWidth, pageWidths } from "./page-width.mjs";
import { keepEnd } from "./reading-position.mjs";
import { createNoteAttachments } from "./note-attachments.mjs";
import { createRequestSources } from "./request-sources.mjs";
import { stepTyping } from "./field-history.mjs";
import { createNotebook, sentenceAt, trimmedRange } from "./notebook.mjs";
import { createCarnet } from "./carnet.mjs";
import { createNoteAssistant } from "./note-assistant.mjs";
import { createNoteParts } from "./note-parts.mjs";
import { createReferences } from "./note-references.mjs";
import { createNoteStore } from "./note-store.mjs";
import { createNoteTransfer } from "./note-transfer.mjs";
import { createNotice } from "./notice.mjs";
import { createUpdates } from "./updates.mjs";
import { callName, createProblemReport, createRecorder, windowError } from "./problem-report.mjs";
import { createBooksWindow } from "./books-window.mjs";
import { createVersionsWindow } from "./versions.mjs";
import { replyTime } from "./history-days.mjs";
import { createBookFileImport } from "./book-file-import.mjs";
import { createChapterColumn } from "./chapter-column.mjs";
import { chapterAfter, createChapterDrag, rowAfter } from "./chapter-order.mjs";
import { createSceneRail, placeAt, sceneAt, sceneProgress, sceneStarts } from "./scene-rail.mjs";
import { bookOf, chaptersOf, isSaga, openBook, placeTitle, shortName, storyBooks } from "./books.mjs";

const $ = (id) => document.getElementById(id);
const mac = navigator.platform.startsWith("Mac");
const rewriteShortcut = mac
  ? { label: "⌘Option+J", aria: "Meta+Alt+J" }
  : { label: "Ctrl+Space", aria: "Control+Space" };
const insertionShortcut = mac
  ? { label: "⌘Option+I", aria: "Meta+Alt+I" }
  : { label: "Ctrl+Alt+I", aria: "Control+Alt+I" };
const noteShortcut = mac ? { label: "⌘Option+N", aria: "Meta+Alt+N" } : { label: "Ctrl+Alt+N", aria: "Control+Alt+N" };
const annotateShortcut = mac ? { label: "⌘Option+M", aria: "Meta+Alt+M" } : { label: "Ctrl+Alt+M", aria: "Control+Alt+M" };
const primaryShortcut = key => ({ label: `${mac ? "⌘" : "Ctrl+"}${key}`, aria: `${mac ? "Meta" : "Control"}+${key}` });
const editorShortcuts = {
  undo: primaryShortcut("Z"),
  redo: primaryShortcut(mac ? "Shift+Z" : "Y"),
  cut: primaryShortcut("X"),
  copy: primaryShortcut("C"),
  paste: primaryShortcut("V"),
  "select-all": primaryShortcut("A"),
  bold: primaryShortcut("B"),
  italic: primaryShortcut("I"),
  find: primaryShortcut("F"),
};
const moveShortcuts = Object.fromEntries([["up", "↑", "ArrowUp"], ["down", "↓", "ArrowDown"]].map(([way, sign, key]) =>
  [way, { label: `${mac ? "⌥" : "Alt+"}${sign}`, aria: `Alt+${key}` }]));
const editorModeShortcuts = new Map([
  ["1", "write"],
  ["2", "split"],
  ["3", "preview"],
  ["4", "assisted"],
]);
const manuscript = $("manuscript");
const lineNumbers = createLineNumbers(manuscript, $("line-numbers"));
const tauri = window.__TAURI__;
const recordProblem = createRecorder((kind, text) => tauri?.core.invoke("record_problem", { kind, text }));
const invoke = (command, args) => tauri.core.invoke(command, args).catch(error => {
  if (error === "chapter_file_missing") throw error;
  const isInternal = error === "internal_problem";
  recordProblem("error", `${callName(command, args)}: ${isInternal ? "broke, see the crash" : errorPlain(String(error))}`);
  if (isInternal) throw Object.assign(new Error(t("problem-internal")), { code: error });
  throw errorText(error);
});
window.addEventListener("error", ({ error, message }) => recordProblem("window", windowError(error ?? message)));
window.addEventListener("unhandledrejection", ({ reason }) => recordProblem("window", windowError(reason)));
const request = (action, data = {}, projectId = state.project?.project_id ?? null) => invoke("editor_request", {
  projectId,
  request: { action, ...data },
}).catch(error => {
  if (error === "chapter_file_missing") throw Object.assign(new Error(t("disk-file-removed")), { code: error });
  throw error;
});

const state = {
  starting: true,
  project: null, chapter: null, sceneId: null, editScene: null, savedText: "", raw: "", frame: pageFrame("", {}), workflow: null, workflows: [], view: "manuscript",
  blocks: new Set(), busy: false, saving: null, timer: null, composing: false, running: null,
  disk: null, diskGeneration: null,
  inspectorOpen: false, editorialReviewOpen: false, focusMode: false, editorMode: "write", saveLabel: "local-workspace",
  diagnosticsOpen: false, diagnosticsRevision: false, peopleOpen: false, notebookOpen: false,
};
const taskName = task => t(task.replaceAll("_", "-"), task);
const pauseText = (reason, otherwise) => t(`workflow-pause-${reason?.replaceAll("_", "-")}`, t(otherwise));
const connectionNames = { mock: () => t("connection-mock"), llama_cpp: () => "llama.cpp", openai_responses: () => "OpenAI Responses", subscription: () => t("billing-subscription-allowance") };
const chapterId = () => state.chapter?.binding.document_id;
const scene = () => state.chapter?.scenes.find((item) => item.id === state.sceneId);
const dirty = () => state.chapter && state.raw !== state.savedText;

// The page leaves out the title of the chapter and the empty lines around a scene. `state.raw` has
// them, and every range that leaves this file counts from its start.
const pageStart = () => state.frame.lead.length + (manuscript.value ? state.frame.leadGap.length : 0);
const pageCaret = () => pageStart() + manuscript.selectionStart;
const pageSelection = () => ({ start: pageCaret(), end: pageStart() + manuscript.selectionEnd });
const onPage = ({ start, end }) => {
  const place = offset => Math.min(Math.max(offset - pageStart(), 0), manuscript.value.length);
  return { start: place(start), end: place(end) };
};

function element(tag, text, className) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (className) node.className = className;
  return node;
}
const gitComparison = createGitComparison({
  $, element, request, chapter: () => state.chapter?.file_name,
  saveDraft, hint: showEditorHint,
  availabilityChanged: () => rewrite.refreshCommandHints(),
  async approveMessage({ preview, diff }) {
    const mode = preview.route.billing_mode;
    if (mode === "local") return true;
    if (mode === "subscription_allowance" && !await approvePlanNotice()) return false;
    const disclosure = element("div");
    disclosure.append(element("p", t(mode === "metered_api" ? "git-message-metered" : "git-message-subscription")));
    disclosure.append(element("p", `${preview.model} · ${t("passage-estimate")} ${formatNumber(preview.input_units)}`));
    disclosure.append(detail(t("git-changes"), diff));
    return confirmAction(t("git-draft-message"), disclosure, t("git-send-diff"));
  },
  aiEnabled: () => assisted(),
  async planNotice() {
    const plan = planProvider();
    if (!plan.provider) throw new Error(t("git-status-error"));
    const status = await invoke("plan_status", plan);
    if (status.notice_acknowledged) return null;
    return { text: t("chatgpt-notice-body"), acknowledge: () => invoke("plan_acknowledge_notice", plan) };
  },
  inManuscript: () => state.view === "manuscript",
  canOpen: () => state.view === "manuscript" && !state.composing,
  remember(previousFocus) {
    const binding = chapterId();
    const sceneId = state.editScene;
    const value = manuscript.value;
    const selection = [manuscript.selectionStart, manuscript.selectionEnd, manuscript.selectionDirection];
    const scroll = [manuscript, preview, $("chapter-tree")].map(pane => [pane, pane.scrollLeft, pane.scrollTop]);
    return focus => {
      if (chapterId() !== binding || state.editScene !== sceneId || manuscript.value !== value) return;
      if (focus) {
        const prior = previousFocus?.closest("#manuscript-view") && previousFocus.getClientRects().length ? previousFocus : null;
        const editor = state.editorMode === "preview" ? preview : manuscript;
        (prior ?? (editor.getClientRects().length ? editor : $("git-status"))).focus({ preventScroll: true });
      }
      manuscript.setSelectionRange(...selection);
      for (const [pane, left, top] of scroll) {
        pane.scrollLeft = left;
        pane.scrollTop = top;
      }
    };
  },
});
function button(text, action, kind = "secondary") {
  const node = element("button", text, `button ${kind}`);
  node.type = "button";
  node.disabled = state.busy;
  node.addEventListener("click", action);
  return node;
}
function title(file) {
  const name = shortName(file).replace(/\.md$/i, "").replace(/^[\d]+[-_. ]+/, "").replace(/[-_]+/g, " ");
  return name ? name[0].toLocaleUpperCase() + name.slice(1) : file;
}

/** A chapter named in a list that covers every book of a saga. */
const place = file => placeTitle(state.project, file, title);
/** The book of the open chapter in a saga. */
const currentBook = () => openBook(state.project, chapterId(), state.pickedBook);
const bookTitle = id => state.project?.books?.find(book => book.id === id)?.title ?? "";
const chapterNumber = () => chaptersOf(state.project, currentBook()).findIndex(item => item.document_id === chapterId()) + 1;

const sceneTitle = (entry, ordinal) => entry?.title ?? entry?.heading ?? `${t("scene")} ${formatNumber(ordinal)}`;
function detail(label, text) {
  const item = element("details", undefined, "detail");
  item.append(element("summary", label), element("pre", text));
  return item;
}
function card(label, head) {
  const node = element("section", undefined, "inspector-card");
  node.append(element("p", label, "eyebrow"), element("h3", head));
  return node;
}
function metrics(entries) {
  const node = element("dl", undefined, "metrics");
  for (const [label, value] of entries) node.append(element("dt", label), element("dd", String(value)));
  return node;
}

function renderOmittedFindings(card, findings) {
  if (!findings?.length) return;
  const disclosure = element("details", undefined, "detail");
  disclosure.append(element("summary", t("review-omitted", { count: findings.length })));
  const list = element("ul");
  for (const { index, reason } of findings) {
    list.append(element("li", t("review-omitted-row", { number: index, reason: t(`review-omitted-${reason.replaceAll("_", "-")}`, t("review-omitted-other")) })));
  }
  disclosure.append(list);
  card.append(disclosure);
}

const notice = createNotice({ root: $("notice"), text: $("notice-text"), close: $("dismiss-notice"), action: $("notice-action") });
function notify(error) {
  clearEditorHint();
  notice.show(String(error?.message ?? error), error?.code === "internal_problem" ? () => problemReport.open() : null, false, t("problem-menu"));
}
const problemReport = createProblemReport({ dialog: $("problem-report"), invoke, copy: text => navigator.clipboard.writeText(text),
  saved: message => notice.show(message, null, true),
  describe: async () => {
    const agent = await navigator.userAgentData?.getHighEntropyValues(["platformVersion"]).catch(() => null);
    const project = state.project;
    return {
      facts: await invoke("problem_facts"), ai: preferences.current().ai, language: locale, date: new Date().toString().slice(0, 33),
      screen: `${innerWidth} x ${innerHeight}, scale ${devicePixelRatio}`,
      system: agent ? `${agent.platform} ${agent.platformVersion}` : navigator.platform,
      book: project && { books: storyBooks(project).length || 1, chapters: project.chapters.length, view: `${state.view} ${state.editorMode}` },
    };
  } });

const updates = createUpdates({ dialog: $("update"), buttons: [$("welcome-update"), $("status-update")], element, invoke,
  // A computer that is often offline must not fill the journal.
  look: () => tauri.core.invoke("check_update"),
  channel: receive => { const channel = new tauri.core.Channel(); channel.onmessage = receive; return channel; },
  say: message => { if (message) notice.show(message, null, true); else notice.hide(); },
  leave: install => createWindowClosing(install)().catch(notify),
});
/** Whether this Plume can replace itself. A build from the sources cannot. */
let updatable = false;
function applyUpdates() {
  const agreed = preferences.current().check_updates;
  for (const id of ["about-update", "update-setting"]) $(id).hidden = !updatable;
  $("update-question").hidden = !updatable || agreed !== null || state.starting || Boolean(state.project);
  updates.watch(updatable && agreed === true);
}
for (const [id, agreed] of [["update-yes", true], ["update-no", false]]) {
  $(id).addEventListener("click", () => action(() => preferences.setCheckUpdates(agreed)));
}

let editorHintTimer;
function clearEditorHint() {
  clearTimeout(editorHintTimer);
  $("editor-hint").textContent = "";
}

function showEditorHint(message) {
  clearEditorHint();
  $("editor-hint").textContent = message;
  editorHintTimer = setTimeout(clearEditorHint, 5000);
}

/** What happened to the file on the disk takes the place of "saved", which no longer holds. */
function hideSuperseded() {
  $("save-state").hidden = Boolean(state.disk) && $("save-state").dataset.state === "saved";
}

function saveStatus(status, label) {
  $("save-state").dataset.state = status;
  hideSuperseded();
  state.saveLabel = label;
  $("save-label").textContent = t(label);
}
const aiStatus = createAiStatus({
  root: $("ai-status"), label: $("ai-status-label"), contents: $("ai-status-details"), element, invoke,
  settings: () => preferences.current().ai, hasApiKey: () => state.project?.openai_key_available === true,
  openSettings: () => preferences.openAssistance(),
});
const openPlanUsage = createPlanUsage({ dialog: $("plan-usage"), invoke, element });
const pageWidth = createPageWidth({ root: document.documentElement, storage: localStorage, changing(change) {
  const bookmark = previewScroll.bookmark();
  const panes = [manuscript, preview].map(pane => [pane, pane.scrollTop / pane.scrollHeight]);
  change();
  typographyChanged(manuscript);
  lineNumbers.refresh();
  // Without the synchronized scroll, a share of the text is the best guess.
  if (bookmark === undefined) for (const [pane, share] of panes) if (pane.scrollHeight) pane.scrollTop = share * pane.scrollHeight;
  previewScroll.restore(bookmark);
  rewrite.refresh();
  assistant.update();
  labelPageWidth();
} });
/** The page beside its preview has a width of its own. */
const pageKind = () => state.editorMode === "split" ? "split" : "page";
function labelPageWidth() {
  $("page-width").title = `${t("page-width")} · ${t(`page-width-${pageWidth.current(pageKind())}`)}`;
}
const mainMenu = createMainMenu({ button: $("main-menu"), storage: localStorage, invoke, mac, reportError: notify });
$("menu-bar-setting").hidden = mac;
/** Kept on this computer, as the width of the text is. */
const sceneLines = {
  shown: () => localStorage.getItem("plume.scene-lines") !== "hidden",
  choose(shown) {
    if (shown === sceneLines.shown()) return;
    if (shown) localStorage.removeItem("plume.scene-lines");
    else localStorage.setItem("plume.scene-lines", "hidden");
    renderSceneRail();
  },
};
const preferences = createPreferences({ pageWidth, mainMenu, sceneLines, dialog: $("editor-settings"), invoke, reportError: notify, openPlanUsage,
  refreshTypography() { typographyChanged(manuscript); previewScroll.invalidate(); },
  onApply(settings, previous) {
  const bookmark = previewScroll.bookmark();
  const modeChanged = settings.ai?.enabled !== previous?.ai?.enabled;
  if (!assisted()) {
    state.inspectorOpen = false;
    state.workflow = null;
    state.workflows = [];
    analysis.reset();
    pageWriter.reset();
    bookCheck.reset();
    if (["extraction", "analysis"].includes(state.view)) {
      state.view = "manuscript";
      renderWorkspace();
    }
  } else if (modeChanged && chapterId()) {
    void readWorkflows().catch(notify);
  }
  $("save-label").textContent = t(state.saveLabel);
  render();
  lineNumbers.refresh();
  rewrite.localize();
  worldbuilding.refreshLabels();
  notebook.localize(); carnet.refresh(); noteAttachments.localize(); requestSources.localize();
  editorialReview.render();
  assistant.render();
  void aiStatus.check();
  diagnostics.localize();
  diagnostics.sync();
  translation.refreshLanguage();
  previewScroll.restore(bookmark);
  updateWordCount();
  schedulePreview();
  if (dirty()) scheduleSave();
  if (state.view === "notebook") carnet.refresh();
} });
const assisted = () => preferences.current().ai?.enabled === true;
const canToggleRewrite = () => assisted() && state.view === "manuscript" && state.editorMode !== "preview"
  && Boolean(state.chapter?.layout_resolved);
let textCountTimer;
let countVersion = 0;
let currentWords;
let draftChapterWords;
let bookKey;
let bookVersion = 0;
let bookWords = null;
let knownChapters = new Map();
let chapterUpdates;

function renderStatus() {
  gitComparison.renderStatus();
  $("status-file-name").hidden = !state.chapter || state.view !== "manuscript";
  const showCurrent = state.view === "manuscript" && currentWords !== undefined;
  $("word-count").hidden = !showCurrent;
  if (showCurrent) {
    $("word-count").textContent = `${t(state.editScene ? "scene" : "chapter")} · ${formatNumber(currentWords)} ${t("word-unit")}`;
    $("word-count").title = t(state.editScene ? "scene-statistics" : "chapter-statistics").replace("…", "");
  }
  $("open-statistics").hidden = !state.project;
  const activeInBook = state.project?.chapters.some(chapter => chapter.document_id === chapterId());
  const delta = draftChapterWords === undefined || !activeInBook ? 0
    : draftChapterWords - state.chapter.statistics.words;
  $("book-word-count").textContent = bookWords === null ? "…" : formatNumber(bookWords + delta);
  renderBookCounts(delta);
  $("scene-warning").hidden = state.view !== "manuscript" || state.chapter?.layout_resolved !== false;
  const removed = state.disk?.chapter === null;
  const diskMessage = state.disk && t(state.disk.unavailable
    ? state.chapter ? "disk-unavailable" : "disk-file-unavailable"
    : removed ? "disk-file-removed-draft" : "disk-conflict");
  $("disk-change").hidden = !diskMessage || state.view !== "manuscript";
  hideSuperseded();
  if ($("disk-change-message").textContent !== (diskMessage || "")) $("disk-change-message").textContent = diskMessage || "";
  $("compare-disk").hidden = !state.disk || Boolean(state.disk.unavailable);
  $("compare-disk").textContent = t(removed ? "disk-review-draft" : "disk-compare");
}

const countOf = (count, one, several) => `${formatNumber(count)} ${t(count === 1 ? one : several).toLowerCase()}`;

/** The chapters and the words of the open book, `delta` being the words not saved yet. */
function renderBookCounts(delta = 0) {
  $("project-details").textContent = state.project ? [
    countOf(chaptersOf(state.project, currentBook()).length, "chapter", "chapters"),
    ...bookWords === null ? [] : [`${formatNumber(bookWords + delta)} ${t("word-unit")}`],
  ].join(" · ") : "";
}

function updateBookChapter(chapter) {
  if (!chapter) return;
  const id = chapter.binding.document_id;
  // The conversation compares a proposal with the saved text of its chapter,
  // even when another one is open.
  const summary = state.project?.chapters.find(item => item.document_id === id);
  if (summary) summary.revision_id = chapter.binding.revision_id;
  const words = chapter.statistics.words;
  chapterUpdates?.set(id, words);
  if (bookWords === null || !knownChapters.has(id)) return;
  bookWords += words - knownChapters.get(id);
  knownChapters.set(id, words);
  renderStatus();
}

function useBookStatistics(counts) {
  knownChapters = new Map(counts.chapters.map(({ document_id, text }) => [document_id, text.words]));
  bookWords = counts.book.words;
  for (const [id, words] of chapterUpdates ?? []) {
    if (!knownChapters.has(id)) continue;
    bookWords += words - knownChapters.get(id);
    knownChapters.set(id, words);
  }
  chapterUpdates = undefined;
  renderStatus();
}

function refreshBookStatistics(force = false) {
  const project = state.project;
  const book = currentBook();
  const key = project && JSON.stringify([project.project_id, book, ...chaptersOf(project, book).map(chapter => chapter.document_id)]);
  if (!force && key === bookKey) return;
  if (key !== bookKey) {
    bookWords = null;
    knownChapters.clear();
  }
  bookKey = key;
  const version = ++bookVersion;
  chapterUpdates = new Map();
  renderStatus();
  if (!project) return;
  void request("statistics", { book, binding: null }).then(counts => {
    if (version === bookVersion) useBookStatistics(counts);
  }).catch(() => {
    if (version === bookVersion) chapterUpdates = undefined;
  });
}

function updateWordCount() {
  const version = ++countVersion;
  clearTimeout(textCountTimer);
  const { chapter, editScene, raw } = state;
  if (!chapter) return;
  textCountTimer = setTimeout(async () => {
    try {
      const changed = raw !== state.savedText;
      const count = requestText => request("text_statistics", { text: requestText });
      const [current, full] = await Promise.all([
        editScene || changed ? count(raw) : chapter.statistics,
        editScene && changed ? count(draftChapterText(chapter, editScene, raw)) : null,
      ]);
      if (version !== countVersion) return;
      currentWords = current.words;
      draftChapterWords = changed ? (full ?? current).words : undefined;
      renderStatus();
    } catch {
      if (version === countVersion) {
        currentWords = draftChapterWords = undefined;
        renderStatus();
      }
    }
  }, 140);
}

function updateControls() {
  for (const id of ["empty-action", "empty-alternative", "book-menu", "open-settings", "welcome-settings", "welcome-about", "chapter-add", "workflow-list", "task", "budget", "toggle-focus"]) {
    $(id).disabled = state.busy;
  }
  for (const control of document.querySelectorAll("#chapter-tree button, #block-list input, .inspector-actions button")) {
    control.disabled = (state.busy && !control.dataset.cancelRun) || control.dataset.unavailable === "true";
  }
  for (const control of $("recent-projects").querySelectorAll("button")) control.disabled = state.busy;
  for (const control of document.querySelectorAll("#worldbuilding-view button, #worldbuilding-view input, #worldbuilding-view select")) {
    // The analysis runs in the background and locks its own controls.
    if (!control.closest("[data-own-controls]")) control.disabled = state.busy || control.dataset.unavailable === "true";
  }
  $("open-manuscript-view").disabled = state.busy;
  $("open-notebook-view").disabled = state.busy || !state.project;
  $("open-worldbuilding-view").disabled = state.busy || !state.project;
  $("open-translation-view").disabled = state.busy || !state.project;
  $("open-statistics").disabled = $("word-count").disabled = state.busy;
  $("compare-disk").disabled = state.busy || state.composing;
  for (const control of $("format-toolbar").querySelectorAll("button, select")) control.disabled = state.busy || !state.chapter?.layout_resolved;
  translation.updateControls();
  changeImpact.updateControls();
  extraction.updateControls();
  $("world-analysis").hidden = $("world-status").hidden = !assisted();
  $("rewrite-review-action").disabled = state.busy || !state.chapter?.layout_resolved;
  editorialReview.updateControls();
  diagnostics.updateControls();
  // Its buttons wait while the editor is busy or has unsaved text.
  if (state.editorMode === "assisted") assistant.update();
  rewrite.refresh();
  $("preview").disabled = state.busy || !scene() || !state.chapter?.layout_resolved
    || ($("task").value === "proofread" && state.blocks.size === 0);
  manuscript.readOnly = state.busy || Boolean(state.editScene && !state.chapter.layout_resolved);
}

async function action(work) {
  if (state.busy) return;
  state.busy = true;
  notice.hide();
  clearEditorHint();
  updateControls();
  try { await work(); } catch (error) {
    if (error?.code === "chapter_file_missing") showEditorHint(error.message);
    else notify(error);
  }
  finally { state.busy = false; updateControls(); }
}

async function saveDraft() {
  clearTimeout(state.timer);
  if (state.saving) return state.saving;
  if (!dirty()) return true;
  if (state.disk) return false;
  state.saving = (async () => {
    saveStatus("pending", "saving");
    try {
      while (dirty()) {
        const text = state.raw;
        const chapter = await request("save", { binding: state.chapter.binding, scene_id: state.editScene, text });
        const saved = editingText(chapter, state.editScene);
        if (saved !== text) throw new Error(t("save-changed"));
        state.chapter = chapter;
        state.savedText = saved;
        syncScene();
      }
      saveStatus("saved", "saved-locally");
      draftChapterWords = undefined;
      updateBookChapter(state.chapter);
      if (assisted()) analysis.changed(state.project.project_id);
      bookCheck.refresh();
      updateWordCount();
      renderTree();
      renderSelection();
      scenePeople.follow();
      notebook.follow();
      diagnostics.sync();
      gitComparison.schedule();
      return true;
    } catch (error) {
      if (error?.code === "chapter_file_missing") {
        saveStatus("pending", "unsaved-changes");
        setDiskState({ chapter: null });
      } else {
        saveStatus("error", "save-error");
        notify(error);
      }
      return false;
    }
  })();
  try { return await state.saving; } finally { state.saving = null; updateControls(); }
}

let pendingManuscriptEdit;
let footnoteEdit;
function stageInput() {
  const edit = pendingManuscriptEdit?.source === state.raw ? pendingManuscriptEdit : undefined;
  pendingManuscriptEdit = undefined;
  const text = framed(state.frame, manuscript.value);
  if (state.raw === footnoteEdit?.before && text === editorText(footnoteEdit.after)) {
    state.raw = footnoteEdit.after;
  } else if (state.raw === footnoteEdit?.after && text === editorText(footnoteEdit.before)) {
    state.raw = footnoteEdit.before;
  } else {
    footnoteEdit = undefined;
    state.raw = updateSource(state.raw, text);
  }
  diagnosticHistory = null;
  diagnostics.sync();
  notebook.edited();
  if (state.editorialReviewOpen) editorialReview.updateControls();
  if (state.editorMode === "assisted") assistant.update();
  rewrite.refresh(edit);
  previewScroll.sourceChanged();
  lineNumbers.refresh();
  updateWordCount();
  schedulePreview();
  renderFind();
  clearTimeout(state.timer);
  if (dirty()) {
    saveStatus("pending", "unsaved-changes");
    scheduleSave();
  } else {
    saveStatus("saved", "saved-locally");
  }
}

function scheduleSave() {
  clearTimeout(state.timer);
  if (!state.composing && !state.disk) state.timer = setTimeout(saveDraft, preferences.current().autosave_ms);
}
function syncScene() {
  if (!scene()) {
    state.sceneId = state.chapter?.scenes[0]?.id ?? null;
    state.blocks.clear();
  } else {
    state.blocks = new Set(scene().blocks.filter((block) => state.blocks.has(block.id)).map((block) => block.id));
  }
}
function setChapter(chapter, editScene = null, preservePreview = false) {
  if (chapter && assisted()) analysis.changed(state.project.project_id);
  state.disk = null;
  state.chapter = chapter;
  state.editScene = chapter?.scenes.some((entry) => entry.id === editScene) ? editScene : null;
  if (state.editScene) state.sceneId = state.editScene;
  state.savedText = chapter ? editingText(chapter, state.editScene) : "";
  state.raw = state.savedText;
  const { scenes = [] } = chapter ?? {};
  state.frame = pageFrame(state.raw, {
    opens: !state.editScene || scenes[0].id === state.editScene,
    isScene: Boolean(state.editScene), isLast: scenes.at(-1)?.id === state.editScene,
  });
  manuscript.value = state.frame.shown;
  startsShown = wentTo = undefined;
  state.cursorPlaced = false;
  lineNumbers.refresh();
  manuscript.scrollTop = 0;
  state.blocks.clear();
  syncScene();
  saveStatus(chapter ? "saved" : "idle", chapter ? "saved-locally" : "local-workspace");
  currentWords = draftChapterWords = undefined;
  updateBookChapter(chapter);
  renderStatus();
  updateWordCount();
  if (!chapter) hideFind();
  renderFind();
  if (!preservePreview) preview.replaceChildren();
  previewScroll.reset();
  schedulePreview(true);
  if (state.editorialReviewOpen) editorialReview.sync();
  scenePeople.follow();
  bookCheck.follow();
  diagnostics.sync();
}

/** The chapter to come back to in each book. */
const lastChapters = new Map();
const rememberChapter = () => { if (chapterId()) lastChapters.set(currentBook(), chapterId()); };

async function showChapter(id, editScene = null) {
  const chapter = await request("chapter", { document_id: id });
  forgetPlace();
  rememberChapter();
  state.sceneId = null;
  state.workflow = null;
  state.workflows = [];
  state.pickedBook = null;
  setChapter(chapter, editScene);
  refreshBookStatistics();
  render();
  await readWorkflows();
}
async function readWorkflows() {
  const documentId = chapterId();
  const projectId = state.project?.project_id;
  if (!assisted() || !documentId) return;
  const workflows = await request("workflows", { document_id: documentId });
  if (!assisted() || chapterId() !== documentId || state.project?.project_id !== projectId) return;
  state.workflows = workflows;
  renderSavedRuns();
}
async function openWorkspace(project) {
  forgetPlace();
  let chapter = null;
  let chapterError;
  const firstChapter = project?.chapters[0];
  if (firstChapter) {
    try { chapter = await request("chapter", { document_id: firstChapter.document_id }, project.project_id); }
    catch (error) { chapterError = error; }
  }
  modelTrial.reset();
  state.project = project;
  state.pickedBook = null;
  void aiStatus.check();
  lastChapters.clear();
  gitComparison.openProject(project?.project_id);
  state.diskGeneration = null;
  state.view = "manuscript";
  worldbuilding.reset();
  extraction.reset();
  analysis.reset();
  carnet.reset();
  pageWriter.reset();
  bookCheck.reset();
  scenePeople.reset();
  sheet.reset();
  state.editorialReviewOpen = false;
  state.diagnosticsOpen = state.diagnosticsRevision = state.notebookOpen = false;
  diagnosticHistory = null;
  diagnostics.mode(false);
  diagnostics.reset();
  editorialReview.reset();
  assistant.reset();
  if ($("editorial-review-panel").open) $("editorial-review-panel").close();
  translation.reset();
  changeImpact.reset();
  state.sceneId = null;
  state.workflow = null;
  state.workflows = [];
  setChapter(chapter);
  renderWorkspace();
  refreshBookStatistics(true);
  render();
  if (chapterError) notify(chapterError);
  else if (chapter) void readWorkflows().catch(notify);
}
function showScene(id) {
  if (state.workflow?.plan.selection.scene_id !== id) state.workflow = null;
  setChapter(state.chapter, id);
  render();
  if (state.editorMode === "preview") preview.focus();
  else {
    manuscript.focus();
    manuscript.setSelectionRange(0, 0);
  }
}

const readingPane = () => state.editorMode === "preview" ? preview : manuscript;
let startsShown;
/** Where the author just went on the lines, while the page stays there: a short scene may not reach the top. */
let wentTo;
const measuredStarts = () => startsShown ??= sceneStarts(state.chapter).map(start => onPage({ start, end: start }).start);
function markScene() {
  const { scenes } = state.chapter;
  if (state.editScene) {
    sceneRail.mark(scenes.findIndex(entry => entry.id === state.editScene));
    return;
  }
  if (wentTo && wentTo.top === readingPane().scrollTop) {
    sceneRail.mark(wentTo.index, wentTo.progress);
    return;
  }
  const starts = measuredStarts(), offset = previewScroll.reading() ?? manuscript.selectionStart;
  sceneRail.mark(sceneAt(starts, offset), sceneProgress(starts, offset, manuscript.value.length));
}
/** Shows a scene in its chapter, with the caret at its start or its end. */
function goToScene(id, atEnd = false) {
  const { scenes } = state.chapter;
  const index = scenes.findIndex(entry => entry.id === id);
  if (index < 0) return;
  startsShown = undefined;
  const range = onPage(editorRange(state.chapter.text, scenes[index].byte_range));
  const start = onPage({ start: sceneStarts(state.chapter)[index], end: 0 }).start;
  const caret = atEnd ? start + manuscript.value.slice(start, range.end).trimEnd().length : start;
  readingPane().focus({ preventScroll: true });
  manuscript.setSelectionRange(caret, caret);
  state.cursorPlaced = true;
  previewScroll.show(index ? start : 0);
  wentTo = previewScroll.reading() === undefined && state.editorMode !== "preview" ? null : { index, progress: index, top: readingPane().scrollTop };
  markScene();
  scenePeople.follow();
}
/** Follows the pointer along the lines. The caret stays where it was, as when the page scrolls. */
function dragThrough(at) {
  if (previewScroll.reading() === undefined) return;
  const starts = measuredStarts(), { index, offset } = placeAt(starts, at, manuscript.value.length);
  previewScroll.read(offset);
  wentTo = { index, progress: Math.min(starts.length - 1, Math.max(0, at - .5)), top: readingPane().scrollTop };
  markScene();
}
const openScene = (id, isAlone) => action(async () => {
  if (!await saveDraft() || !state.chapter.scenes.some(entry => entry.id === id)) return;
  if (isAlone) { showScene(id); return; }
  if (state.editScene) {
    setChapter(state.chapter);
    render();
  }
  goToScene(id);
});
const sceneRail = createSceneRail({
  rail: $("scene-rail"), card: $("scene-card"), element, t,
  name: (entry, index) => sceneTitle(entry, index + 1),
  details: id => {
    const text = editingText(state.chapter, id);
    return { text, canRemove: !state.busy && state.chapter.layout_resolved,
      words: request("text_statistics", { text }).then(({ words }) => countOf(words, "word", "words")) };
  },
  // From a scene shown alone, another line shows that other scene alone.
  pick: id => openScene(id, Boolean(state.editScene)),
  isolate: id => openScene(id, state.editScene !== id),
  remove: id => deleteManuscriptItem(chapterId(), id),
  drag: dragThrough,
});
function renderSceneRail() {
  startsShown = undefined;
  sceneRail.render({
    documentId: chapterId(), scenes: state.chapter?.scenes ?? [], isolated: state.editScene,
    isVisible: sceneLines.shown() && (!state.focusMode || preferences.current().focus_show_chapters),
  });
  followScene();
}
let isFollowing = false;
/** Marks the scene on the page. Each change of the text has to be measured again, so it waits while
    the author types. */
function followScene() {
  if (isFollowing) return;
  isFollowing = true;
  const follow = () => {
    isFollowing = false;
    if (state.view === "manuscript" && !$("scene-rail").hidden) markScene();
  };
  if (dirty()) setTimeout(follow, 150);
  else requestAnimationFrame(follow);
}

function renderManuscriptSettings() {
  $("project-name").textContent = state.project?.name ?? "";
  const source = state.project?.source_locale;
  $("book-menu").hidden = !isSaga(state.project);
  $("book-menu-title").textContent = bookTitle(currentBook());
  $("book-menu").title = bookTitle(currentBook());
  renderBookCounts();
  const statusLanguage = $("status-manuscript-language");
  statusLanguage.hidden = !source;
  statusLanguage.textContent = source ? languageName(source) : "";
  statusLanguage.title = source ? `${t("source-language")} · ${statusLanguage.textContent}` : "";
  $("world-project").textContent = state.project?.name ?? "";
  manuscript.lang = preview.lang = source ?? "en";
}

function renderTree() {
  renderManuscriptSettings();
  const list = $("chapter-tree");
  const focused = list.contains(document.activeElement) ? document.activeElement : null;
  const chapterFocused = focused?.closest("[data-document-id]")?.dataset.documentId;
  list.replaceChildren();
  const chapters = chaptersOf(state.project, currentBook());
  renderChapters(list, chapters);
  if (isSaga(state.project) && !chapters.length) list.append(element("p", t("book-empty"), "muted book-empty"));
  updateControls();
  renderSceneRail();
  // The list is also drawn again when a file changes, while the author goes through it with the keyboard.
  const group = chapterFocused && list.querySelector(`[data-document-id="${chapterFocused}"]`);
  group?.querySelector(".chapter-button").focus({ preventScroll: true });
}

function renderChapters(list, chapters) {
  for (const chapter of chapters) {
    const active = chapter.document_id === chapterId();
    const group = element("div", undefined, "chapter-group");
    group.dataset.documentId = chapter.document_id;
    const entry = element("button", undefined, "chapter-button");
    entry.append(element("span", title(chapter.file_name)));
    if (active) entry.setAttribute("aria-current", "page");
    entry.title = `${shortName(chapter.file_name)}\n${countOf(active ? state.chapter.scenes.length : chapter.scene_count, "scene", "scenes")}`;
    entry.addEventListener("click", () => action(async () => {
      if ((!active || state.editScene) && await saveDraft()) await showChapter(chapter.document_id);
    }));
    group.append(entry);
    list.append(group);
  }
}

function renderEditor() {
  const chapter = state.chapter;
  const welcome = !state.starting && !state.project;
  const emptyBook = state.project && !chaptersOf(state.project, currentBook()).length;
  $("editor-empty").hidden = Boolean(chapter) || !(welcome || emptyBook);
  $("editor-frame").hidden = !chapter;
  $("welcome-logo").hidden = !welcome;
  $("welcome-actions").hidden = !welcome;
  applyUpdates();
  recentProjects.render();
  $("empty-title").hidden = !state.project;
  $("empty-title").textContent = isSaga(state.project) ? bookTitle(currentBook()) : t("start-manuscript");
  $("empty-action-label").textContent = t(state.project ? "new-chapter" : "welcome-new-project");
  $("empty-alternative-label").textContent = t(state.project ? "import-files" : "welcome-open-project");
  renderManuscriptLayout();
  if (!chapter) return;
  const sceneNumber = state.editScene ? chapter.scenes.findIndex((entry) => entry.id === state.editScene) + 1 : null;
  const fileLabel = sceneNumber
    ? `${chapter.file_name} · ${sceneTitle(chapter.scenes[sceneNumber - 1], sceneNumber)}`
    : chapter.file_name;
  $("status-file-name").textContent = fileLabel;
  const directory = state.project?.manuscript_directory;
  const displayDirectory = directory?.replace(/^\\\\\?\\UNC\\/i, "\\\\").replace(/^\\\\\?\\(?=[a-z]:\\)/i, "");
  const separator = /^(?:[a-z]:\\|\\\\)/i.test(displayDirectory ?? "") ? "\\" : "/";
  $("status-file-name").title = displayDirectory ? `${displayDirectory}${separator}${chapter.file_name.replaceAll("/", separator)}` : fileLabel;
  const findLabel = t(sceneNumber ? "find-scene" : "find-chapter");
  $("find-label").textContent = findLabel;
  $("find-text").placeholder = findLabel;
}

const focusLayoutActive = () => state.view === "manuscript" && Boolean(state.chapter) && state.focusMode;
const assistedEditorActive = () => state.view === "manuscript" && Boolean(state.chapter) && state.editorMode === "assisted" && assisted();

function renderWorkspaceChrome() {
  const focus = focusLayoutActive();
  const settings = preferences.current();
  $("workspace-header").hidden = !state.project || (focus && (assistedEditorActive() || !settings.focus_show_workspaces));
  $("main-menu").title = `${t("main-menu")} (F10)`;
  const isNotebook = state.view === "notebook", listColumn = isNotebook ? carnetColumn : chapterColumn;
  $("toggle-library").hidden = state.view !== "manuscript" && !isNotebook;
  $("toggle-library").setAttribute("aria-controls", isNotebook ? "carnet-nav" : "chapter-library");
  $("toggle-library").setAttribute("aria-label", t(isNotebook ? "carnet-lists" : "chapter-navigation"));
  $("toggle-library").setAttribute("aria-expanded", String(!listColumn.isHidden()));
  $("toggle-library").title = t(isNotebook ? listColumn.isHidden() ? "carnet-lists-show" : "carnet-lists-hide" : listColumn.isHidden() ? "chapters-show" : "chapters-hide");
  $("carnet-nav").hidden = carnetColumn.isHidden() || carnet.isFocused();
  const status = $("workspace-status");
  status.hidden = !state.project;
  status.classList.toggle("focus-hide-status", focus && !settings.focus_show_status);
}

function renderManuscriptLayout() {
  const focus = focusLayoutActive();
  const settings = preferences.current();
  const supportPanel = Boolean(state.chapter) && assisted() && !focus;
  // The notebook takes the place of the panel beside the text, which comes back when it closes.
  const notebookVisible = Boolean(state.project) && state.notebookOpen && !focus;
  // Another panel or the assistant can take its place too.
  notebook.shown(state.notebookOpen);
  const diagnosticsVisible = Boolean(state.chapter) && state.diagnosticsOpen && !focus && !notebookVisible;
  const inspector = supportPanel && state.inspectorOpen && !diagnosticsVisible && !notebookVisible;
  const people = Boolean(state.chapter) && state.peopleOpen && !focus && !diagnosticsVisible && !inspector && !notebookVisible;
  const assistantVisible = assistedEditorActive() && !inspector && !diagnosticsVisible && !people && !notebookVisible;
  state.assistantAway = assistedEditorActive() && !assistantVisible;
  renderWorkspaceChrome();
  $("chapter-library").hidden = !state.project || chapterColumn.isHidden() || (focus && (assistedEditorActive() || !settings.focus_show_chapters));
  $("editorial-inspector").hidden = !inspector;
  document.querySelector('[data-mode="assisted"]').hidden = !assisted();
  $("editor-frame").classList.toggle("assisted-layout", assistantVisible);
  $("assistant-pane").hidden = $("assistant-divider").hidden = !assistantVisible;
  $("diagnostics-panel").hidden = !diagnosticsVisible;
  $("people-panel").hidden = !people;
  $("notebook-panel").hidden = !notebookVisible;
  $("toggle-notebook").setAttribute("aria-expanded", String(notebookVisible));
  $("manuscript-view").classList.toggle("notebook-open", notebookVisible);
  notebook.follow();
  scenePeople.follow();
  bookCheck.follow();
  $("manuscript-view").classList.toggle("inspector-open", inspector || diagnosticsVisible || people || notebookVisible);
  $("toggle-focus").setAttribute("aria-pressed", String(state.focusMode));
  $("toggle-focus").title = `${t(state.focusMode ? "focus-leave" : "focus-mode")} (F11)`;
  labelPageWidth();
  $("editor-modes").hidden = focus && !settings.focus_show_modes;
  lineNumbers.setEnabled(settings.show_line_numbers && (!focus || settings.focus_show_line_numbers));
  spelling.sync();
  renderFormattingToolbar();
  rewrite.refresh();
  assistant.update();
  diagnostics.render();
}

const preview = $("markdown-preview");
const previewScroll = createPreviewScroll(manuscript, preview, () => preferences.current().sync_preview_scroll);
for (const pane of [manuscript, preview]) {
  pane.addEventListener("wheel", event => preferences.zoomText(event), { passive: false });
}
let previewTimer;
let previewVersion = 0;
const footnotePanel = $("editor-footnotes");
const footnoteToggle = $("toggle-footnotes");
let footnotesOpen = false;

function canEditFootnotes() {
  return state.view === "manuscript" && state.chapter?.layout_resolved && state.editorMode !== "preview"
    && !state.busy && !state.composing && !manuscript.readOnly && !manuscript.disabled && !rewrite.reviewing();
}

async function addFootnote() {
  if (!canEditFootnotes()) return;
  const { value, selectionEnd } = manuscript;
  const documentId = chapterId();
  const sceneId = state.editScene;
  const { label, edit, reference, definition } = footnoteInsertion(value, selectionEnd, state.chapter.text, t("footnote-placeholder"));
  const candidate = value.slice(0, edit.from) + edit.value;
  try {
    const notes = await request("markdown_footnotes", { text: candidate });
    if (!canEditFootnotes() || chapterId() !== documentId || state.editScene !== sceneId
      || manuscript.value !== value || manuscript.selectionEnd !== selectionEnd) return;
    if (!notes.some(note => note.label === label && note.referenced)) {
      showEditorHint(t("footnote-insert-hint"));
      return;
    }
    footnoteEdit = { before: state.raw, after: insertFootnoteSource(state.raw, pageStart() + edit.from, reference, definition, pageStart() + value.length) };
    applyTextEdit(manuscript, edit);
    revealMatch(manuscript, edit);
  } catch (error) {
    notify(error);
  }
}

function renderFootnotes(text, notes) {
  const buttons = [];
  for (const note of noteRanges(text, notes)) {
    const body = text.slice(note.start, note.end);
    const row = element("div", undefined, "editor-footnote");
    const edit = element("button", body.replace(/\s+/gu, " ").trim() || note.label, "text-button");
    edit.type = "button";
    edit.title = `${t("edit-footnote")} · ${note.label}`;
    const select = () => {
      if (!canEditFootnotes() || manuscript.value !== text) return false;
      manuscript.focus({ preventScroll: true });
      manuscript.setSelectionRange(note.start, note.end);
      revealMatch(manuscript, note);
      return true;
    };
    edit.addEventListener("click", select);
    row.append(edit);
    if (assisted() && body.trim()) {
      const revise = element("button", t("revise-footnote"), "button secondary compact");
      revise.type = "button";
      revise.addEventListener("click", () => { if (select()) reviseSelectedPassage(); });
      row.append(revise);
    }
    buttons.push(row);
  }
  if (!buttons.length) buttons.push(element("p", t("no-footnotes"), "muted"));
  footnotePanel.replaceChildren(...buttons);
}

footnoteToggle.addEventListener("click", () => {
  footnotesOpen = !footnotesOpen;
  schedulePreview(true);
});

function renderFormattingToolbar() {
  const settings = preferences.current();
  $("format-toolbar").hidden = !settings.show_format_toolbar || state.editorMode === "preview"
    || (focusLayoutActive() && !settings.focus_show_format_toolbar);
}

function schedulePreview(immediate = false) {
  clearTimeout(previewTimer);
  const version = ++previewVersion;
  const manuscriptView = Boolean(state.chapter) && state.view === "manuscript";
  footnoteToggle.hidden = !manuscriptView || state.editorMode === "preview" || !manuscript.value.includes("[^");
  const notesVisible = !footnoteToggle.hidden && footnotesOpen;
  footnoteToggle.setAttribute("aria-expanded", String(notesVisible));
  footnotePanel.hidden = !notesVisible;
  const previewVisible = manuscriptView && ["split", "preview"].includes(state.editorMode);
  if (!previewVisible && !notesVisible) return;
  previewTimer = setTimeout(async () => {
    try {
      const text = manuscript.value;
      const [html, notes] = await Promise.all([
        previewVisible ? request("preview_markdown", { chapter: chapterId() ?? null, text }) : null,
        notesVisible ? request("markdown_footnotes", { text }) : [],
      ]);
      if (version !== previewVersion) return;
      if (notesVisible) renderFootnotes(text, notes);
      if (!previewVisible) return;
      const scroll = preview.scrollTop;
      const bookmark = previewScroll.bookmark();
      const notesOpen = preview.querySelector(".preview-footnotes")?.open ?? false;
      // The desktop renderer escapes raw HTML and keeps remote images as descriptions.
      preview.innerHTML = html;
      groupPreviewFootnotes(preview, notesOpen);
      for (const target of preview.querySelectorAll("[id]")) target.id = `preview-${target.id}`;
      for (const link of preview.querySelectorAll("a[href^='https://'], a[href^='http://']")) {
        link.target = "_blank";
        link.rel = "noopener noreferrer";
      }
      if (!preview.textContent.trim() && !preview.firstElementChild) preview.append(element("p", t("preview-empty"), "muted"));
      preview.scrollTop = scroll;
      previewScroll.rendered(text, bookmark);
    } catch (error) {
      if (version === previewVersion) notify(error);
    }
  }, immediate ? 0 : 140);
}

function showEditorMode(mode, moveFocus = true) {
  if (state.view !== "manuscript" || !state.chapter || (mode === "assisted" && !assisted())) return;
  const bookmark = previewScroll.bookmark();
  state.editorMode = mode;
  renderStatus();
  $("editor-panes").dataset.mode = mode;
  $("source-page").hidden = mode === "preview";
  $("preview-page").hidden = mode === "write" || mode === "assisted";
  if (mode === "assisted") state.inspectorOpen = state.diagnosticsOpen = state.peopleOpen = state.notebookOpen = false;
  renderFormattingToolbar();
  if (mode === "preview") {
    hideFind();
  }
  for (const control of $("editor-modes").querySelectorAll("[data-mode]")) {
    control.setAttribute("aria-pressed", String(control.dataset.mode === mode));
  }
  rewrite.hideDiff();
  renderManuscriptLayout();
  previewScroll.restore(bookmark);
  schedulePreview(true);
  diagnostics.render();
  if (moveFocus) (mode === "preview" ? preview : manuscript).focus({ preventScroll: true });
}

preview.addEventListener("click", event => {
  const link = event.target.closest("a[href]");
  if (!link) return;
  if (link.target === "_blank") return;
  event.preventDefault();
  const id = `preview-${link.getAttribute("href").slice(1)}`;
  const target = document.getElementById(id);
  if (target && preview.contains(target)) {
    const notes = target.closest(".preview-footnotes");
    if (notes && !notes.open) {
      notes.open = true;
      previewScroll.invalidate();
    }
    if (notes || link.classList.contains("footnote-backlink")) {
      target.tabIndex = -1;
      target.focus({ preventScroll: true });
    }
    target.scrollIntoView({ block: "nearest" });
  }
});
preview.addEventListener("toggle", event => {
  if (event.target.matches(".preview-footnotes")) previewScroll.invalidate();
}, true);

$("editor-modes").addEventListener("click", event => {
  const mode = event.target.closest("[data-mode]")?.dataset.mode;
  if (mode) showEditorMode(mode);
});

const hasSelection = () => manuscript.selectionStart < manuscript.selectionEnd;
const findMark = createFindMark(manuscript, $("find-mark"));
let exactFindQuery;
// Where typing searches from, so that a longer word starts again from the same place.
let findFrom = 0;
// The match Find selected last. It stays selected on closing, but is not a new search.
let foundRange;

function renderFind(direction, keepFocus = false) {
  if ($("find-bar").hidden) {
    findMark.show(null);
    return;
  }
  const query = exactFindQuery ?? $("find-text").value;
  const scan = () => scanMatches(manuscript.value, query, manuscript.selectionStart, manuscript.selectionEnd);
  let matches = scan();
  const match = matches[direction];
  if (match) {
    if (!keepFocus) manuscript.focus();
    manuscript.setSelectionRange(match.start, match.end);
    foundRange = match;
    revealMatch(manuscript, match);
    matches = scan();
  }
  findMark.show(matches.current && document.activeElement !== manuscript
    ? { start: manuscript.selectionStart, end: manuscript.selectionEnd } : null);
  $("find-count").textContent = !query ? "" : matches.current ? `${formatNumber(matches.current)} ${t("of")} ${formatNumber(matches.count)}`
    : `${formatNumber(matches.count)} ${t(matches.count === 1 ? "match" : "matches")}`;
  $("find-next").disabled = matches.count === 0;
  $("find-previous").disabled = matches.count === 0;
}

function openFind() {
  if (state.view === "notebook") { carnet.find(); return; }
  if (state.view !== "manuscript" || !state.chapter) {
    notify(t("find-needs-chapter"));
    return;
  }
  const bar = $("find-bar");
  if (!bar.hidden && !rewrite.reviewing()) {
    closeFind();
    return;
  }
  const input = $("find-text");
  if (!rewrite.reviewing() && state.editorMode !== "preview" && hasSelection()
    && !(foundRange?.start === manuscript.selectionStart && foundRange.end === manuscript.selectionEnd)) {
    const selected = manuscript.value.slice(manuscript.selectionStart, manuscript.selectionEnd);
    input.value = selected.replace(/\n/g, " ");
    exactFindQuery = selected;
  }
  if (state.editorMode === "preview") showEditorMode("split", false);
  else rewrite.hideDiff();
  bar.hidden = false;
  input.select();
  input.focus();
  renderFind();
}

function hideFind() {
  $("find-bar").hidden = true;
  $("find-text").value = "";
  exactFindQuery = undefined;
  renderFind();
}

function closeFind() {
  hideFind();
  manuscript.focus();
}

function renderSelection() {
  const active = scene();
  $("context-controls").hidden = !active;
  $("context-empty").hidden = Boolean(active);
  if (!active) return;
  const label = sceneTitle(active, state.chapter.scenes.indexOf(active) + 1);
  $("inspector-scene").textContent = label;
  const proofread = $("task").value === "proofread";
  $("proofread-blocks").hidden = !proofread;
  const blocks = $("block-list");
  blocks.replaceChildren();
  if (!proofread) return;
  for (const block of active.blocks) {
    const field = element("label", undefined, "block-choice");
    const choice = document.createElement("input");
    choice.type = "checkbox";
    choice.checked = state.blocks.has(block.id);
    choice.addEventListener("change", () => {
      if (choice.checked) state.blocks.add(block.id); else state.blocks.delete(block.id);
      updateControls();
    });
    const text = byteRangeText(state.chapter.text, block.byte_range).trim().replace(/\s+/g, " ");
    field.append(choice, element("span", text.length > 78 ? `${text.slice(0, 77)}…` : text));
    blocks.append(field);
  }
}

function renderSavedRuns() {
  const select = $("workflow-list");
  $("saved-runs").hidden = state.workflows.length === 0;
  const empty = element("option", t("workflow-choose"));
  empty.value = "";
  select.replaceChildren(empty);
  for (const item of [...state.workflows].reverse()) {
    const status = item.applied_revision ? t("workflow-accepted") : named("workflow-status", item.status);
    const option = element("option", `${taskName(item.task)} · ${status} · ${item.id.slice(0, 6)}`);
    option.value = item.id;
    select.append(option);
  }
  select.value = state.workflow?.workflow.id ?? "";
}

function openAiStatus() {
  return state.project?.openai_key_available
    ? t("openai-key-available")
    : t("openai-key-missing");
}

function renderConnectionSetup() {
  const { provider, model } = preferences.current().ai ?? {};
  $("assistant-plan-usage").hidden = !(assisted() && planProvider().provider);
  $("connection-status").textContent = provider
    ? [sourceName(preferences.current().ai, provider), provider !== "mock" && model].filter(Boolean).join(" · ") : "";
}

function renderResults() {
  const contextArea = $("context-result");
  const reviewArea = $("review-result");
  const usageArea = $("usage-result");
  contextArea.replaceChildren();
  reviewArea.replaceChildren();
  usageArea.replaceChildren();
  const saved = state.workflow;
  reviewArea.classList.toggle("empty-inspector", !saved);
  usageArea.classList.toggle("empty-inspector", !saved);
  if (!saved) {
    reviewArea.textContent = t("workflow-review-empty");
    usageArea.textContent = t("workflow-usage-empty");
    return;
  }
  const { workflow, plan, route, context, review, patch } = saved;
  const status = state.running === workflow.id ? t("workflow-running") : saved.applied_revision ? t("workflow-accepted") : named("workflow-status", workflow.status);
  const contextCard = card(status, t("workflow-context"));
  const estimate = context?.estimate.input_tokens;
  contextCard.append(element("p", t("workflow-evidence", { count: context?.items.length ?? 0, revision: plan.selection.revision_id.slice(0, 8) })));
  const connection = metrics([
    [t("workflow-connection"), connectionNames[route.provider]?.() ?? route.provider],
    [t("workflow-billing"), route.provider === "mock" ? t("billing-mock") : named("billing", route.billing_mode)],
    ...(route.provider === "llama_cpp" ? [[t("workflow-endpoint"), route.connection]] : []),
  ]);
  connection.classList.add("connection-metrics");
  contextCard.append(connection);
  if (route.provider === "openai_responses") contextCard.append(element("p", openAiStatus()));
  if (workflow.status === "paused") contextCard.append(element("p", pauseText(workflow.pause_reason, "workflow-is-paused")));
  if (saved.previous_checkpoint) {
    const reason = pauseText(saved.previous_checkpoint.pause_reason, "workflow-subscription-paused");
    contextCard.append(detail(t("workflow-checkpoint"), reason));
  }
  const provenance = { block: t("context-from-block"), scene: t("context-from-scene"), rules: t("context-from-rules"), character_state: t("context-from-character-state") };
  context?.items.forEach((item, index) => {
    const payload = context.request.evidence[index];
    const source = item.sources[0];
    const heading = `${named("context-role", payload.role)}${item.required ? ` · ${t("workflow-required")}` : ""}`;
    const evidence = detail(heading, payload.text);
    const attribution = source?.path ?? provenance[source?.kind] ?? t("impact-evidence");
    evidence.append(element("p", `${attribution} · ${errorText(item.reason)}`));
    contextCard.append(evidence);
  });
  if (context?.excluded.length) {
    contextCard.append(detail(t("workflow-omitted", { count: context.excluded.length }), context.excluded.map((item) => `${named("context-role", item.kind)} · ${errorText(item.reason)}`).join("\n")));
  }
  const contextActions = element("div", undefined, "inspector-actions");
  if (["pending", "running", "failed", "paused"].includes(workflow.status)) {
    const label = { mock: t("workflow-run-mock"), llama_cpp: t("workflow-run-local"), openai_responses: t("workflow-run-metered") }[route.provider];
    if (!state.running && label) {
      const run = button(label, () => action(() => runWorkflow(saved, label)), "primary");
      if (route.provider === "openai_responses" && !state.project?.openai_key_available) {
        run.disabled = true;
        run.dataset.unavailable = "true";
      }
      contextActions.append(run);
    }
    if (!state.running && workflow.status === "paused" && route.billing_mode === "subscription_allowance") {
      contextActions.append(button(t("workflow-recovery"), () => action(() => prepareMeteredRecovery(workflow.id))));
    }
    if (state.running || workflow.status !== "failed") {
      const cancel = button(t("workflow-cancel"), async () => {
        const cancelSaved = async () => {
          state.workflow = await request("cancel", { id: workflow.id });
          await readWorkflows();
          renderResults();
          updateControls();
        };
        if (state.running) {
          cancel.disabled = true;
          try { await cancelSaved(); } catch (error) { notify(error); }
        } else {
          await action(cancelSaved);
        }
      });
      if (state.running) cancel.dataset.cancelRun = "true";
      contextActions.append(cancel);
    }
  }
  if (contextActions.childElementCount) contextCard.append(contextActions);
  contextArea.append(contextCard);

  const reviewCard = card(status, patch ? t("impact-proposed") : t("workflow-findings"));
  if (patch) {
    for (const hunk of patch.hunks) {
      const diff = element("div", undefined, "diff");
      for (const part of ["before", "after"]) {
        const pane = element("div", undefined, part);
        pane.append(element("h4", part === "before" ? t("before") : t("after")), element("pre", hunk[part]));
        diff.append(pane);
      }
      reviewCard.append(diff);
    }
    if (saved.applied_revision) reviewCard.append(element("p", t("accepted-in", { revision: saved.applied_revision.slice(0, 8) })));
    else if (!saved.patch_applicable) reviewCard.append(element("p", t("workflow-outdated")));
    else {
      const controls = element("div", undefined, "inspector-actions");
      controls.append(button(t("workflow-accept"), () => action(async () => {
        if (!await saveDraft()) return;
        if (!await confirmAction(t("workflow-accept-title"), t("workflow-accept-help"), t("workflow-accept"))) return;
        setChapter(await request("accept", { id: workflow.id, patch_id: patch.patch_id, result_sha256: patch.result_sha256 }), state.editScene);
        state.workflow = await request("inspect", { id: workflow.id });
        render();
        await readWorkflows();
      }), "primary"));
      reviewCard.append(controls);
    }
  } else if (review?.findings.length) {
    for (const finding of review.findings) reviewCard.append(detail(finding.comment, finding.quote));
    renderOmittedFindings(reviewCard, review.rejected_findings);
  } else if (workflow.status === "succeeded") {
    reviewCard.append(element("p", review ? t("workflow-no-findings") : t("workflow-no-edits")));
  } else if (workflow.pause_reason) {
    reviewCard.append(element("p", pauseText(workflow.pause_reason, "workflow-is-paused")));
  } else if (workflow.issue === "invalid_review") {
    const failure = workflow.review_failure;
    reviewCard.append(element("p", t(`review-failure-${failure?.reason?.replaceAll("_", "-")}`, t("review-failure"))));
    renderOmittedFindings(reviewCard, failure?.rejected_findings);
    const controls = element("div", undefined, "inspector-actions");
    controls.append(button(t("workflow-back"), () => setTab("context")));
    reviewCard.append(controls);
  } else {
    reviewCard.append(element("p", workflow.issue ? t("workflow-issue", { issue: named("value", workflow.issue) }) : t("workflow-no-result")));
  }
  reviewArea.append(reviewCard);

  const estimateCard = card(t("usage-estimate"), context?.model ?? plan.model.model ?? t("connection-mock"));
  estimateCard.append(metrics([[t("usage-estimated"), estimate == null ? "—" : formatNumber(estimate)], [t("usage-cap"), formatNumber(plan.options.input_cap)]]));
  if (context?.estimate.method) estimateCard.append(element("p", named("value", context.estimate.method)));
  usageArea.append(estimateCard);
  if (!saved.usage.length) usageArea.append(element("p", t("usage-after-run"), "empty-inspector"));
  for (const receipt of saved.usage) {
    const actual = card(t("usage-provider"), t("usage-attempt", { number: receipt.attempt }));
    const usage = receipt.result?.usage;
    actual.append(metrics([[t("workflow-billing"), receipt.billing_mode ? named("billing", receipt.billing_mode) : t("unavailable")],
      [t("usage-outcome"), named("value", receipt.result?.outcome ?? receipt.state)], [t("usage-input"), usage?.input_tokens ?? "—"],
      [t("usage-output"), usage?.output_tokens ?? "—"], [t("usage-cached"), usage?.cached_input_tokens ?? "—"],
      [t("usage-reasoning"), usage?.reasoning_output_tokens ?? "—"]]));
    const account = openAiAttemptDetails(receipt);
    if (account) {
      const observed = metrics([[t("usage-organization"), account.organization],
        ...(account.windows.length ? account.windows : [[t("usage-limits"), t("unavailable")]])]);
      observed.classList.add("connection-metrics");
      actual.append(element("h4", t("usage-details")), observed);
    }
    usageArea.append(actual);
  }
}

async function runWorkflow(saved, buttonLabel) {
  if (!await saveDraft()) return;
  const { workflow, plan, route } = saved;
  const approval = route.provider === "mock" ? null : workflow.plan_sha256;
  const prompt = route.provider === "llama_cpp"
    ? t("workflow-send-local", { model: plan.model.model, address: route.connection })
    : t("workflow-send-openai", { model: plan.model.model });
  if (approval && !await confirmAction(t("workflow-send-title"), prompt, buttonLabel)) return;
  state.running = workflow.id;
  renderResults();
  updateControls();
  try {
    state.workflow = await request("run", { id: workflow.id, approval });
    setTab("review");
  } catch (error) {
    state.workflow = await request("inspect", { id: workflow.id });
    throw error;
  } finally {
    state.running = null;
    await readWorkflows();
    renderResults();
  }
}

async function prepareMeteredRecovery(id) {
  if (!await saveDraft()) return;
  const dialog = $("metered-recovery");
  dialog.returnValue = "cancel";
  const choice = new Promise((resolve) => {
    dialog.addEventListener("close", () => resolve(dialog.returnValue), { once: true });
    dialog.showModal();
  });
  if (await choice !== "preview") return;
  const model = $("recovery-model").value.trim();
  if (!model) throw new Error(t("recovery-need-model"));
  state.workflow = await request("prepare_metered_recovery", { id, connection: {
    model, context_window: $("recovery-window").valueAsNumber, max_output_tokens: $("recovery-limit").valueAsNumber,
  } });
  await readWorkflows();
  setTab("context");
  renderResults();
}

function render() {
  $("impact-semantic-panel").hidden = !assisted();
  renderTree(); renderEditor(); renderSelection(); renderConnectionSetup(); renderSavedRuns(); renderResults(); updateControls();
  refreshBookStatistics();
  renderStatus();
}
function renderWorkspace() {
  renderWorkspaceChrome();
  for (const view of ["manuscript", "notebook", "worldbuilding", "analysis", "extraction", "change-impact", "translation"]) {
    $(`${view}-view`).hidden = state.view !== view;
    $(`open-${view}-view`)?.setAttribute("aria-pressed", String(state.view === view));
  }
  renderStatus();
  rewrite.refresh();
  diagnostics.sync();
  spelling.sync();
}
function setTab(active) {
  for (const tab of ["context", "review", "usage"]) {
    $(`tab-${tab}`).setAttribute("aria-selected", String(active === tab));
    $(`panel-${tab}`).hidden = active !== tab;
  }
}
function confirmAction(title, content, label) {
  const dialog = $("confirmation");
  if (dialog.open) return Promise.resolve(false);
  $("confirm-title").textContent = title;
  $("confirm-message").replaceChildren(typeof content === "string" ? element("p", content) : content);
  $("confirm-button").textContent = label;
  dialog.returnValue = "cancel";
  return new Promise((resolve) => {
    dialog.addEventListener("close", () => resolve(dialog.returnValue === "submit"), { once: true });
    dialog.showModal();
  });
}
const openProject = () => action(async () => {
  if (!await canCloseProject()) return;
  const selected = await invoke("choose_project", { locale: null });
  if (selected) await openWorkspace(selected);
});
async function activateRecentProject(id) {
  await openWorkspace(await invoke("open_recent_project", { id }));
}
const openRecentProject = id => action(async () => {
  if (!await canCloseProject()) return;
  await activateRecentProject(id);
});
const recentProjects = createRecentProjects({
  element,
  welcome: () => !state.project,
  load: () => invoke("recent_projects"),
  open: openRecentProject,
  remove: (id, updateHistory) => action(async () => {
    updateHistory(await invoke("forget_recent_project", { id }));
  }),
  openMenu: trigger => contextMenu.openFrom(trigger),
});
function importPreviewContent(preview) {
  const chapters = element("ul", undefined, "import-preview");
  for (const chapter of preview.chapters) {
    const item = element("li");
    const scenes = `${t("scenes")} : ${formatNumber(chapter.scenes.length)}`;
    const known = chapter.disposition === "already_imported" ? ` · ${t("import-known")}` : "";
    item.append(element("strong", `${formatNumber(chapter.chapter)}. ${chapter.file_name}`), element("div", `${scenes}${known}`));
    if (!chapter.layout_resolved) item.append(element("div", t("import-boundaries")));
    chapters.append(item);
  }
  const content = element("div");
  content.append(chapters);
  return content;
}

function rangeBuffer() {
  const { document_id, revision_id, revision_sha256: sha256 } = state.chapter.binding;
  return { saved: { document_id, revision_id, sha256 }, scene_id: state.editScene, text: state.raw };
}

/** The scene the author's cursor is in while the whole chapter is open, or
 * null when they have not placed it. A chapter's only scene needs no cursor. */
function cursorScene() {
  const scenes = state.chapter?.scenes ?? [];
  if (state.editScene || !scenes.length) return null;
  if (scenes.length === 1) return scenes[0].id;
  if (!state.cursorPlaced || state.editorMode === "preview") return null;
  const caret = pageCaret();
  return scenes.find(scene => editorRange(state.chapter.text, scene.byte_range).end >= caret)?.id ?? scenes.at(-1).id;
}

function selectedPassage() {
  const { selectionStart: start, selectionEnd: end, value } = manuscript;
  const text = value.slice(start, end);
  return text.trim() ? { source: state.raw, range: pageSelection(), text } : null;
}

function reviseSelectedPassage() {
  if (!canToggleRewrite()) return;
  const passage = !rewrite.reviewing() && state.editorMode !== "preview" && selectedPassage();
  if (!passage) {
    showEditorHint(t("passage-select-first"));
    return;
  }
  clearEditorHint();
  rewrite.attachPassage(passage);
}

function canInsertHere() {
  return canToggleRewrite() && !state.busy && !state.composing && !rewrite.reviewing()
    && state.editorMode !== "preview" && manuscript.selectionStart === manuscript.selectionEnd;
}

function insertHere() {
  if (!canInsertHere()) {
    if (canToggleRewrite()) showEditorHint(t("rewrite-place-cursor"));
    return;
  }
  clearEditorHint();
  const { selectionStart: offset, value } = manuscript;
  rewrite.attachPassage({
    source: state.raw, range: pageSelection(), excerpt: insertionExcerpt(value, offset), insert: true,
  });
}

let passagePreview;
function positionPassagePreview() {
  const overlay = $("rewrite-passage-preview");
  if (!passagePreview || state.raw !== passagePreview.passage.source || !manuscript.clientHeight) {
    overlay.hidden = true;
    return;
  }
  const { point, rowHeight } = passagePreview;
  const editorBox = manuscript.getBoundingClientRect();
  const bodyBox = overlay.parentElement.getBoundingClientRect();
  overlay.style.left = `${editorBox.left - bodyBox.left}px`;
  overlay.style.top = `${editorBox.top - bodyBox.top}px`;
  overlay.style.width = `${manuscript.clientWidth}px`;
  overlay.style.height = `${manuscript.clientHeight}px`;
  overlay.hidden = false;
  if (!point) {
    $("rewrite-selection-highlight").style.transform = `translate(${-manuscript.scrollLeft}px, ${-manuscript.scrollTop}px)`;
    return;
  }
  const marker = $("rewrite-insertion-marker");
  const rowTop = point.top - (rowHeight - point.height) / 2 - manuscript.scrollTop;
  const x = Math.max(4, Math.min(point.left - manuscript.scrollLeft, manuscript.clientWidth - 6));
  marker.style.top = `${rowTop}px`;
  marker.style.height = `${rowHeight}px`;
  marker.style.setProperty("--insertion-x", `${x}px`);
  marker.hidden = rowTop + rowHeight <= 0 || rowTop >= manuscript.clientHeight;
}

function previewPassage(passage, remeasure = false) {
  if (!remeasure && passagePreview?.passage === passage) return;
  if (passagePreview) {
    const { passage: previous, originalScroll, shownScroll } = passagePreview;
    passagePreview = null;
    if (state.raw === previous.source && Math.abs(manuscript.scrollTop - shownScroll) <= 1) manuscript.scrollTop = originalScroll;
  }
  const highlight = $("rewrite-selection-highlight");
  highlight.hidden = !passage || passage.insert;
  highlight.replaceChildren();
  $("rewrite-insertion-marker").hidden = true;
  if (passage && state.raw === passage.source && manuscript.clientHeight) {
    const { start, end } = onPage(passage.range);
    const { point, rects } = measureEditor(manuscript, (lineAt, _height, selectionRects) =>
      passage.insert ? { point: lineAt(start), rects: [] } : { rects: selectionRects(start, end) });
    const first = point ?? rects[0];
    if (first) {
      const originalScroll = manuscript.scrollTop;
      const viewportEnd = originalScroll + manuscript.clientHeight;
      const rowHeight = parseFloat(getComputedStyle(manuscript).lineHeight) || first.height;
      const visible = point
        ? point.top >= originalScroll + rowHeight && point.bottom <= viewportEnd - rowHeight
        : rects.some(rect => rect.top >= originalScroll && rect.top + rect.height <= viewportEnd);
      if (!visible) manuscript.scrollTop = first.top - (manuscript.clientHeight - first.height) / 2;
      for (const rect of rects) {
        const fragment = element("span");
        for (const [property, value] of Object.entries(rect)) fragment.style[property] = `${value}px`;
        highlight.append(fragment);
      }
      passagePreview = { passage, originalScroll, shownScroll: manuscript.scrollTop, point, rowHeight };
    }
  }
  positionPassagePreview();
}

manuscript.addEventListener("scroll", () => {
  if (passagePreview) positionPassagePreview();
});
watchSize(manuscript, () => {
  if (passagePreview && manuscript.clientHeight) previewPassage(passagePreview.passage, true);
});

const noteAttachments = createNoteAttachments({
  $, element, notify, hint: message => notice.show(message, null, true),
  context: () => ({ project: state.project?.project_id ?? null, ai: preferences.current().ai }),
  facts: note => noteParts.facts(note), read: () => notebook.read(), whole: id => noteStore.whole(id),
  startAfresh: () => $("assistant-new").click(),
});
const requestSources = createRequestSources({
  $, notify,
  context: () => ({ project: state.project?.project_id ?? null, ai: preferences.current().ai, research: preferences.current().book_research !== false,
    hasScene: Boolean(state.editScene ?? cursorScene() ?? selectedPassage()) }),
});
/** The notes and the reading choice as the two ways of asking use them. A failure may come from a
    note that changed. */
const requestNotes = { ...noteAttachments, context: requestSources.context,
  stops: intent => noteAttachments.stops(intent) || requestSources.stops(intent),
  render(isBusy) { noteAttachments.render(isBusy); requestSources.render(isBusy); },
  check() { if (noteAttachments.references().length) void notebook.reload(); } };
const rewrite = createRewrite({
  notes: requestNotes,
  showAssistant: () => showEditorMode("assisted", false),
  $, element, request, shortcut: rewriteShortcut, reportError: notify,
  revisePassage: reviseSelectedPassage,
  canRevisePassage: () => !state.busy && !state.composing && !rewrite.reviewing() && state.editorMode !== "preview" && Boolean(selectedPassage()),
  insertHere, canInsertHere, previewPassage,
  /** The prompt under the page can hide the passage it is about: its end, then its start, stay in sight. */
  revealPassage({ range }) {
    const { start, end } = onPage(range);
    revealMatch(manuscript, { start: Math.max(start, end - 1), end });
    revealMatch(manuscript, { start, end });
  },
  leave: () => manuscript.focus({ preventScroll: true }),
  selectedPassage,
  assistant: {
    gitAvailable: gitComparison.available,
    route: (text, passage) => assistant.route(text, passage),
    instruction: assistantInstruction,
    clearReview: () => assistant.clearReview(),
    hasReview: () => assistant.hasReview(),
    liveSelection: text => state.editorMode !== "preview" && assistant.aimsAtSelection(text) ? selectedPassage() : null,
    dropSelection: () => manuscript.setSelectionRange(manuscript.selectionEnd, manuscript.selectionEnd),
    status: () => assistant.status(),
    followEdit: (generation, done) => assistant.followEdit(generation, done),
    refresh: () => assistant.update(),
    leaveReview: () => manuscript.focus({ preventScroll: true }),
    cancel: () => assistant.cancel(),
    begin: (text, binding) => assistant.startEdit(text, binding),
    record: (ticket, reply) => assistant.append(ticket, reply),
    fail: (error, text) => assistant.editFailed(error, text),
    mark: (ticket, id, status) => assistant.editStatus(ticket, id, status),
    restore: async ({ kind, sha256, session_id, run_id, scene_id }) => {
      if (kind === "rewrite") return request("inspect_rewrite", { reference: { run_id, sha256 } });
      const view = await request("authoring", { command: { operation: "inspect", id: session_id } });
      const scope = view.session.request.edit_scope?.target;
      const candidate = view.candidates.find(item => item.reference.sha256 === sha256);
      if (!candidate || view.session.active_candidate?.sha256 !== sha256 || !scope?.base?.saved || view.session.working_revision) {
        throw new Error(t("rewrite-stale"));
      }
      const { document_id, revision_id, sha256: revision_sha256 } = scope.base.saved;
      return { target: { binding: { document_id, revision_id, revision_sha256 }, scene_id },
        instruction: view.session.request.instruction,
        review: { proposal: sha256, result: candidate.diff.result_sha256, changes: [candidate.diff.hunks] } };
    },
    openTarget: async target => {
      if (!await saveDraft()) return false;
      if (chapterId() !== target.binding.document_id || state.editScene !== target.scene_id) {
        await showChapter(target.binding.document_id, target.scene_id);
      }
      return true;
    },
    editTarget: (text, passage, continuing, rewrittenScene) => {
      if (state.editorMode === "preview") return false;
      const selected = passage ?? (continuing ? null : selectedPassage());
      const open = continuing && rewrittenScene ? rewrittenScene : state.editScene;
      const target = assistantScope(text, {
        chapterNumber: chapterNumber(),
        scenes: state.chapter?.scenes, editScene: open, selection: selected?.insert ? null : selected?.range,
      });
      if (!target || (target.scene_id ?? null) !== open
          || (passage && !passage.insert && target.kind !== "selection")) {
        showEditorHint(t("assistant-scope-unavailable"));
        return false;
      }
      if (passage || continuing) return null;
      if (target.kind === "selection") return selected;
      if (assistantIntent(text) !== "insert") return null;
      const offset = manuscript.selectionStart;
      return { source: state.raw, range: { start: pageCaret(), end: pageCaret() }, excerpt: insertionExcerpt(manuscript.value, offset), insert: true };
    },
  },
  context: () => {
    const sceneRange = state.editScene ? state.chapter?.scenes.find(entry => entry.id === state.editScene)?.byte_range : null;
    return {
      projectKey: state.project?.project_id,
      key: chapterId() ? `${chapterId()}/${state.editScene ?? ""}` : undefined,
      available: canToggleRewrite(),
      assisted: assisted(), binding: state.chapter?.binding,
      workspace: assistedEditorActive(), away: state.assistantAway,
      scene_id: state.editScene, source: state.raw, chapterText: state.chapter?.text, sceneRange,
      sourceStart: sceneRange?.start ?? 0,
      title: $("status-file-name").textContent,
      busy: state.busy || state.composing, dirty: Boolean(dirty()),
      research: preferences.current().book_research !== false,
    };
  },
  snapshot: async passage => {
    const id = chapterId();
    const project = state.project?.project_id;
    const sceneId = state.editScene;
    if (!canToggleRewrite() || state.busy || state.composing || (passage && passage.source !== state.raw) || !await saveDraft() ||
      !canToggleRewrite() || id !== chapterId() || project !== state.project?.project_id || sceneId !== state.editScene ||
      (passage && passage.source !== state.raw)) {
      throw new Error(t("rewrite-stale"));
    }
    const target = { binding: state.chapter.binding, scene_id: sceneId };
    return passage ? { ...target, buffer: rangeBuffer() } : target;
  },
  approveMetered: (plan, passage, refine) => {
    if (plan.route.billing_mode === "subscription_allowance") return approvePlanNotice();
    const disclosure = element("div");
    const context = plan.insertion_context;
    disclosure.append(element("p", t(context ? "rewrite-insert-metered" : passage
      ? refine ? "passage-refinement-metered-notice" : "passage-metered-notice"
      : "rewrite-disclosure-metered")));
    if (plan.notes) disclosure.append(detail(t("editorial-disclosure-author_notes"), plan.notes));
    if (context?.before) disclosure.append(detail(t("rewrite-insert-before"), context.before));
    if (context?.after) disclosure.append(detail(t("rewrite-insert-after"), context.after));
    if (plan.original) disclosure.append(detail(t("passage-original"), plan.original));
    if (passage && (!context || refine)) disclosure.append(detail(t(refine ? "passage-proposal" : "passage-original"), plan.passage));
    disclosure.append(element("p", `${plan.model} · ${t("passage-estimate")} ${formatNumber(plan.input_units)} · ${t("ai-output-limit")} ${formatNumber(plan.output_limit)}`));
    if (plan.research) disclosure.append(element("p", researchCeiling(plan.research)));
    return confirmAction(t("rewrite-metered-title"), disclosure, t("passage-approve-metered"));
  },
  write: async (operation, payload, expected) => {
    if (state.busy || state.composing || state.saving || dirty() || !assisted() ||
      expected.document_id !== chapterId() || expected.revision_id !== state.chapter?.binding.revision_id ||
      expected.revision_sha256 !== state.chapter.binding.revision_sha256) {
      throw new Error(t("rewrite-stale"));
    }
    state.busy = true;
    updateControls();
    try {
      const chapter = await request(operation, operation === "authoring"
        ? { command: { ...payload.command, buffer: rangeBuffer() } } : payload);
      const scroll = manuscript.scrollTop;
      const start = manuscript.selectionStart;
      const end = manuscript.selectionEnd;
      const placed = state.cursorPlaced;
      setChapter(chapter, state.editScene);
      manuscript.setSelectionRange(start, end);
      state.cursorPlaced = placed;
      manuscript.scrollTop = scroll;
      render();
      return chapter;
    } finally { state.busy = false; updateControls(); }
  },
});

const authoringRequest = (operation, values = {}) => request("authoring", { command: { operation, ...values } });
const pinSelection = () => request("pin_range", {
  buffer: rangeBuffer(),
  selection_utf16: pageSelection(),
});
const authoring = createAuthoring({
  dialog: $("authoring-session"),
  request: authoringRequest,
  element, detail, buffer: rangeBuffer,
  pin: pinSelection,
  readScope: () => {
    const saved = rangeBuffer().saved;
    const scene_id = state.editScene ?? state.sceneId;
    const target = { source: saved, scene_id };
    return { scenes: [target], audience: { kind: "reader" }, cutoff: target, story_time: null, references: [] };
  },
  setChapter: chapter => { setChapter(chapter, state.editScene); render(); },
  openExtraction: id => switchWorkspace("extraction", id),
  openImpact: () => switchWorkspace("change-impact"),
  onClose: () => { if (dirty()) scheduleSave(); },
});
const openRevision = () => action(async () => {
  if (!assisted()) return;
  if (!state.chapter?.layout_resolved || state.view !== "manuscript") {
    notify(t("revision-needs-chapter"));
    return;
  }
  if (state.composing) return;
  clearTimeout(state.timer);
  try {
    if (state.saving && !await state.saving) return;
    await authoring.open(chapterId());
  } finally {
    if (!$("authoring-session").open && dirty()) scheduleSave();
  }
});

function replacementInput(selected) {
  const dialog = $("range-edit");
  const textarea = $("range-replacement");
  textarea.value = editorText(selected);
  dialog.returnValue = "cancel";
  return new Promise((resolve) => {
    dialog.addEventListener("close", () => {
      const replacement = dialog.returnValue === "review" ? updateSource(selected, textarea.value) : null;
      textarea.value = "";
      resolve(replacement);
    }, { once: true });
    dialog.showModal();
  });
}

const editRange = () => action(async () => {
  if (!state.chapter || state.composing) return;
  clearTimeout(state.timer);
  try {
    if (state.saving && !await state.saving) return;
    const pinned = await request("pin_range", {
      buffer: rangeBuffer(),
      selection_utf16: pageSelection(),
    });
    const replacement = await replacementInput(pinned.selected_text);
    if (replacement === null || replacement === pinned.selected_text) return;
    const { review } = await request("propose_range", {
      scope_sha256: pinned.scope_sha256,
      range_id: pinned.scope.target.ranges[0].id,
      replacement,
    });
    const content = element("div", undefined, "range-review");
    const [hunk] = review.hunks;
    content.append(element("p", review.file_name));
    if (hunk.before) content.append(element("strong", t("before")), element("pre", hunk.before));
    content.append(element("strong", t("after")), element("pre", hunk.after || t("selection-removed")));
    if (!await confirmAction(t("range-confirm"), content, t("range-apply"))) return;
    const chapter = await request("apply_range", {
      patch_id: review.patch_id, result_sha256: review.result_sha256, buffer: rangeBuffer(),
    });
    setChapter(chapter, state.editScene);
    render();
  } finally {
    if (dirty()) scheduleSave();
  }
});

/** The style the author chose for the images of each book. */
const imageStyles = () => { try { return JSON.parse(localStorage.getItem("plume.image-styles")) ?? {}; } catch { return {}; } };

/** The chapters as the Story Bible names them. */
const chapterNames = {
  chapterTitle: id => {
    const chapter = state.project?.chapters.find(item => item.document_id === id);
    return chapter ? place(chapter.file_name) : "";
  },
  shortTitle: id => {
    const chapter = state.project?.chapters.find(item => item.document_id === id);
    return chapter ? title(chapter.file_name) : "";
  },
  bookOf: id => {
    const chapter = state.project?.chapters.find(item => item.document_id === id);
    return chapter && bookOf(state.project, chapter.file_name)?.title || null;
  },
};
const sheet = createSheet({
  element, notify,
  call: (operation, values) => request("knowledge", { command: { operation, ...values } }),
  ...chapterNames,
  chapters: () => (state.project?.chapters ?? []).map(({ document_id }) => document_id),
  jump: source => jumpFromBible(source),
});

const scenePeople = createScenePeople({
  $, element, sheet, notify,
  request: (operation, values, projectId) => request("knowledge", { command: { operation, ...values } }, projectId),
  context: () => ({ projectId: state.project?.project_id, chapter: state.chapter, open: !$("people-panel").hidden,
    sceneId: state.chapter?.layout_resolved ? state.editScene ?? cursorScene() ?? state.chapter.scenes[0]?.id : null }),
  sceneTitle: (chapter, id) => {
    const index = chapter.scenes.findIndex(item => item.id === id);
    return `${title(chapter.file_name)} · ${sceneTitle(chapter.scenes[index], index + 1)}`;
  },
  openPage: async id => {
    await switchWorkspace("worldbuilding");
    if (state.view === "worldbuilding") await action(() => worldbuilding.openPage(id));
  },
});

function togglePeople() {
  if (state.view !== "manuscript" || !state.chapter) return;
  const bookmark = previewScroll.bookmark();
  state.peopleOpen = $("people-panel").hidden;
  if (state.peopleOpen) state.focusMode = state.notebookOpen = state.editorialReviewOpen = state.diagnosticsOpen = state.inspectorOpen = false;
  renderManuscriptLayout();
  previewScroll.restore(bookmark);
}
$("people-close").addEventListener("click", togglePeople);

/** The notebook is about the project: it opens with or without a chapter, and never turns the AI on. */
function showNotebook(open) {
  const bookmark = previewScroll.bookmark();
  const isNew = open && !state.notebookOpen;
  if (isNew || !open) state.notebookOpen = open;
  if (open) state.focusMode = false;
  renderManuscriptLayout();
  previewScroll.restore(bookmark);
  if (!open) leaveNotebook();
}
function leaveNotebook() {
  if (state.view === "notebook") return;
  if (state.notebookOpen && smallWindow.matches) { showNotebook(false); return; }
  if (!state.chapter) return;
  (rewrite.reviewing() ? $("rewrite-inline") : state.editorMode === "preview" ? preview : manuscript).focus({ preventScroll: true });
}
async function toggleNotebook() {
  if (!state.project) { notify(t("notebook-needs-project")); return; }
  if (state.view !== "manuscript") await switchWorkspace("manuscript");
  if (state.view !== "manuscript") return;
  gitComparison.close();
  const open = $("notebook-panel").hidden;
  showNotebook(open);
  if (open) notebook.focus();
}
// Below this width, a panel beside the text would leave no room to write.
const smallWindow = matchMedia("(max-width: 900px)");
/** What the notes need to know of what is open. */
const noteContext = () => ({
    project: state.project, document: chapterId() ?? null, chapter: chapterId(), title,
    scene: state.editScene, scenes: state.chapter?.layout_resolved ? state.chapter.scenes.map((entry, index) =>
      ({ id: entry.id, number: index + 1, title: entry.title ?? entry.heading })) : [],
    revision: state.chapter?.binding.revision_id, text: state.raw, open: !$("notebook-panel").hidden,
    marked: state.view === "manuscript" && Boolean(state.chapter) && !focusLayoutActive() && state.editorMode !== "preview",
    isText: state.view === "manuscript" && Boolean(state.chapter), leave: leaveNotebook, assisted: assisted(), toolbar: preferences.current().show_format_toolbar,
    /** Where the cursor is, for the notes nearest to it. */
    here: () => ({ document: chapterId() ?? null, scene: state.editScene ?? cursorScene(), book: currentBook() ?? null,
      caret: state.chapter && state.cursorPlaced ? pageSelection() : null }),
});
const noteStore = createNoteStore({ request: (action, data, projectId) => request(action, data, projectId), projectId: () => state.project?.project_id ?? null });
const noteParts = createNoteParts({ element, context: noteContext, renderMarkdown: text => request("preview_markdown", { chapter: null, text }) });
const offerUndo = (message, label, run) => notice.show(message, run, true, label);
const notebook = createNotebook({
  $, element, store: noteStore, parts: noteParts, context: noteContext, buffer: rangeBuffer, onPage,
  confirm: confirmAction, notify, offer: offerUndo, attachments: noteAttachments,
  hint: message => state.view === "manuscript" && state.chapter ? showEditorHint(message) : notice.show(message, null, true),
  openWorkspace: openCarnet,
  /** Whether the assistant is there to prepare a request. Without the AI, says how to turn it on. */
  openAssistant() {
    if (!assisted()) {
      void confirmAction(t("note-join"), element("p", t("note-join-manual")), t("note-join-settings"))
        .then(isWanted => { if (isWanted) preferences.openAssistance(); });
      return false;
    }
    if (!state.chapter) { notify(t("note-join-chapter")); return false; }
    showEditorMode("assisted", false);
    return true;
  },
  /** The words selected in the text. A new note written from the text, or from the panel, can also be
      about the sentence of the cursor, once the author has placed it. */
  passage(from = null) {
    if (state.view !== "manuscript" || !state.chapter || state.editorMode === "preview" || rewrite.reviewing()
      || from === "text" && document.activeElement !== manuscript) return null;
    const { value, selectionStart, selectionEnd } = manuscript;
    const words = selectedPassage() ? trimmedRange(value, { start: selectionStart, end: selectionEnd })
      : from && state.cursorPlaced && sentenceAt(value, selectionStart);
    if (!words) return null;
    const { start, end } = words;
    return { buffer: rangeBuffer(), range: { start: pageStart() + start, end: pageStart() + end }, text: value.slice(start, end) };
  },
  menu: trigger => contextMenu.openFrom(trigger),
  openPanel: showNotebook,
  /** Opens a chapter for a note, whole when a scene alone does not show the passage. */
  async showChapter(id, whole) {
    if (chapterId() === id && !(whole && state.editScene)) return !whole;
    let shown = false;
    await action(async () => {
      if (state.composing || !await saveDraft()) return;
      if (chapterId() === id) { setChapter(state.chapter); render(); }
      else await showChapter(id);
      shown = chapterId() === id;
    });
    return shown;
  },
  reveal(range) { if (state.editorMode !== "preview") revealMatch(manuscript, range); },
  place({ start, end }, isSelected) {
    if (state.editorMode === "preview") showEditorMode("write", false);
    manuscript.focus({ preventScroll: true });
    manuscript.setSelectionRange(start, isSelected ? end : start);
    revealMatch(manuscript, { start, end });
  },
});
if (mac) $("note-save-keys").textContent = "⌘ ↵";
$("toggle-notebook").addEventListener("click", () => void toggleNotebook());
const needsProject = run => (...values) => state.project ? run(...values) : notify(t("notebook-needs-project"));
/** An idea written from any view. It is about nothing, whatever is selected. */
const newIdea = needsProject(() => notebook.capture());
const annotate = needsProject(() => notebook.annotate());
/** Writes a note about the chapter, the scene or the volume of a menu. */
const addNote = needsProject(scope => notebook.add(scope));

/** Opens the notebook: where the author left it, on one note, or with null on a new one. */
async function openCarnet(id, isStarted = false) {
  if (state.view === "notebook") await carnet.enter(id);
  else await switchWorkspace("notebook", id);
  if (isStarted && state.view === "notebook") carnet.writeOn();
}
/** Goes back to the text, at the very place the author left. */
async function leaveCarnet() {
  await switchWorkspace("manuscript");
  if (state.view === "manuscript") leaveNotebook();
}
const manuscriptText = () => editorText(state.raw);
/** The manuscript as a note can go in it. Every text is the whole chapter, as its file has it. */
const transferBook = {
  save: async () => !state.composing && await saveDraft(),
  places: () => ({
    open: chapterId() ?? null, hasCaret: Boolean(state.chapter?.layout_resolved && state.cursorPlaced),
    list: state.project.chapters.map(({ document_id, file_name }) => ({ id: document_id, title: placeTitle(state.project, file_name, title) })),
  }),
  async read(id) {
    const caret = id ? null : pageCaret();
    const chapter = id && id !== chapterId() ? await request("chapter", { document_id: id }) : null;
    const document = id ?? chapterId(), text = chapter ? editorText(chapter.text) : manuscriptText();
    const entry = state.project.chapters.find(item => item.document_id === document);
    return { document, text, caret, name: title(entry.file_name), separator: state.project.scene_separator,
      mark: JSON.stringify([document, (chapter ?? state.chapter).binding.revision_sha256, caret, text]) };
  },
  async insert({ kind, target, edit, name, text }) {
    if (kind === "chapter") {
      const file_name = `${name.replace(/\.md$/iu, "")}.md`;
      const chapter = await request("create_chapter", { book: currentBook(), file_name, document_id: crypto.randomUUID() });
      return () => withManuscript(async () => {
        await showNewChapter(chapter);
        writeInManuscript({ from: 0, to: 0, value: text });
      });
    }
    return () => withManuscript(async () => {
      await action(async () => {
        if (chapterId() !== target.document) await showChapter(target.document);
        else if (kind !== "cursor" && state.editScene) { setChapter(state.chapter); render(); }
      });
      if (chapterId() !== target.document || manuscriptText() !== target.text) throw new Error(t("carnet-send-changed"));
      if (kind === "scene") {
        await action(async () => {
          const { binding, scenes } = state.chapter;
          const proposal = await request("prepare_scene_creation", { binding, after_scene_id: scenes.at(-1)?.id ?? null, markdown: text });
          await showNewScene(await request("apply_scene_creation", { proposal }));
        });
        return;
      }
      const at = onPage({ start: edit.from, end: edit.to });
      writeInManuscript({ from: at.start, to: at.end, value: manuscript.value ? edit.value : edit.value.trimStart() });
    });
  },
};
/** Shows the manuscript, then writes in it. A note never goes in a chapter that is not in view. */
async function withManuscript(write) {
  await switchWorkspace("manuscript");
  if (state.view !== "manuscript") return;
  try { await write(); } catch (error) { notify(error); }
}
function writeInManuscript({ from, to, value }) {
  if (state.editorMode === "preview") showEditorMode("write", false);
  applyTextEdit(manuscript, { from, to, value, start: from, end: from + value.length });
  revealMatch(manuscript, { start: from, end: from + value.length });
  notice.show(t("carnet-sent"), null, true);
}
const noteTransfer = createNoteTransfer({
  $, element, book: transferBook, confirm: confirmAction, notify: message => notify(message), whole: id => noteStore.whole(id),
  async propose(written) {
    await switchWorkspace("worldbuilding");
    if (state.view === "worldbuilding") await worldbuilding.compose(written);
  },
});
const references = createReferences({
  element, parts: noteParts, confirm: confirmAction, notify, ask: (operation, values) => noteStore.ask(operation, values),
  add: () => request("add_reference"), redraw: () => carnet.refresh(),
  /** The copy is a note of its own, tied to the document it comes from. */
  async copy({ title: name, body, document }) {
    await action(async () => {
      const id = crypto.randomUUID(), heading = name.slice(0, 200);
      const made = await noteStore.ask("create", { id, draft: { title: heading, body, kind: "note", state: "open", reveal: false, ai: "private", scope: { kind: "free" } } });
      if (made.outcome !== "saved") return;
      await noteStore.arrange({ change: "link", note: id, link: { kind: "document", id: document.id, name: name.slice(0, 120) } });
      await noteStore.reload();
      await carnet.open(id);
    });
  },
});
const noteAssistant = createNoteAssistant({
  $, element, parts: noteParts, notify, request: (action, data) => request(action, data),
  page: { ready: () => carnet.ready(), text: () => carnet.text(), apply: (from, to, value) => carnet.apply(from, to, value) },
  async approve(plan) {
    const mode = plan.route.billing_mode;
    if (mode === "subscription_allowance") return approvePlanNotice();
    if (mode !== "metered_api") return true;
    const disclosure = element("div");
    disclosure.append(element("p", t("carnet-chat-metered")), element("p", noteAssistant.summary(plan)), detail(t("carnet-chat-sent"), plan.sent));
    return confirmAction(t("rewrite-metered-title"), disclosure, t("passage-approve-metered"));
  },
});
const carnet = createCarnet({
  $, element, store: noteStore, parts: noteParts, context: noteContext, storage: localStorage,
  confirm: confirmAction, notify, hint: message => notice.show(message, null, true), offer: offerUndo,
  menu: trigger => contextMenu.openFrom(trigger), format: (kind, editor) => formatText(kind, editor),
  pages: () => request("worldbuilding", { command: { operation: "list_entities", query: null } }),
  references, transfer: noteTransfer, assistant: noteAssistant, leave: () => void leaveCarnet(),
  async openPage(id) {
    await switchWorkspace("worldbuilding");
    if (state.view === "worldbuilding") await action(() => worldbuilding.openPage(id));
  },
  async goTo(id) {
    await switchWorkspace("manuscript");
    if (state.view === "manuscript") await notebook.go(id);
  },
  async join(id) {
    await switchWorkspace("manuscript");
    if (state.view === "manuscript") await notebook.join(id);
  },
  layout: () => renderWorkspaceChrome(),
});

/** The passage of a source as a note can keep it, or null once its chapter has changed. */
async function passageAt(source) {
  const chapter = source.document_id === chapterId() ? state.chapter : await request("chapter", { document_id: source.document_id });
  if (!evidenceMatches(chapter, source)) return null;
  const { document_id, revision_id, revision_sha256: sha256 } = chapter.binding;
  const range = editorRange(chapter.text, source.byte_range);
  return { buffer: { saved: { document_id, revision_id, sha256 }, scene_id: null, text: chapter.text }, range, text: editorText(chapter.text).slice(range.start, range.end) };
}

/** Shows a passage in the text. Coming from the bible, the author keeps the way to where they wrote. */
async function jumpFromBible(source) {
  if (state.view === "manuscript") { await jumpToEditorialSource(source, true); return; }
  const project = state.project?.project_id;
  await switchWorkspace("manuscript");
  if (state.view !== "manuscript") return;
  const spot = state.chapter && { document: chapterId(), scene: state.editScene, mode: state.editorMode,
    start: manuscript.selectionStart, end: manuscript.selectionEnd, way: manuscript.selectionDirection, top: manuscript.scrollTop };
  await jumpToEditorialSource(source, true);
  if (spot) notice.show(t("bible-jumped"), () => void action(async () => {
    if (state.project?.project_id !== project || !await saveDraft()) return;
    if (chapterId() !== spot.document) await showChapter(spot.document, spot.scene);
    else if (state.editScene !== spot.scene) { setChapter(state.chapter, spot.scene); render(); }
    if (spot.mode === "preview") { showEditorMode("preview", false); return; }
    manuscript.focus({ preventScroll: true });
    manuscript.setSelectionRange(spot.start, spot.end, spot.way);
    manuscript.scrollTop = spot.top;
  }), true, t("bible-jump-back"));
}

/** Places the cursor at the end of a scene, or of a chapter, and keeps the next requests to what the
    book says by there. Nothing is sent: the author still writes the request. */
async function keepAssistantTo({ document_id, scene_id }) {
  await switchWorkspace("manuscript");
  if (state.view !== "manuscript") return;
  await action(async () => {
    if (!await saveDraft()) return;
    if (chapterId() !== document_id) await showChapter(document_id);
    else if (state.editScene) { setChapter(state.chapter); render(); }
    const scene = scene_id ? state.chapter.scenes.find(({ id }) => id === scene_id) : state.chapter.scenes.at(-1);
    if (!scene) { notify(t("reading-needs-scene")); return; }
    showEditorMode("assisted", false);
    const { start, end } = onPage(editorRange(state.chapter.text, scene.byte_range));
    const at = Math.max(start, end - 1);
    manuscript.focus({ preventScroll: true });
    manuscript.setSelectionRange(at, at);
    state.cursorPlaced = true;
    revealMatch(manuscript, { start: at, end: at });
    requestSources.keepToScene();
    notice.show(t("bible-scope-sent"), null, true);
  });
}

const worldbuilding = createWorldbuilding({
  copy: text => navigator.clipboard.writeText(text),
  imageStyle: {
    read: () => imageStyles()[state.project.project_id] ?? "",
    keep: style => localStorage.setItem("plume.image-styles", JSON.stringify({ ...imageStyles(), [state.project.project_id]: style })),
  },
  request: (operation, values = {}) => request("worldbuilding", { command: { operation, ...values } }),
  action, confirmAction, element, button, detail,
  openImpact: (candidate) => switchWorkspace("change-impact", candidate),
  exportWiki: () => invoke("export_wiki", { projectId: state.project.project_id }),
  format: (kind, editor) => formatText(kind, editor),
  separateName: async name => { if (assisted()) await analysis.separate(name); },
  knowledge: (operation, values) => request("knowledge", { command: { operation, ...values } }),
  book: {
    ...chapterNames,
    project: () => state.project?.project_id,
    title: () => state.project?.name ?? "",
    chapters: () => state.project?.chapters ?? [],
    here: () => chapterId() ? { document_id: chapterId(), scene_id: state.chapter.layout_resolved ? state.editScene ?? cursorScene() : null } : null,
    scenesOf: async id => (id === chapterId() ? state.chapter : await request("chapter", { document_id: id })).scenes.map(scene => scene.id),
  },
  jump: jumpFromBible,
  storage: localStorage, offer: offerUndo, hint: notify,
  menu: trigger => contextMenu.openFrom(trigger),
  isAnalyzed: id => !assisted() || analysis.hasRead(id),
  notes: {
    store: noteStore, parts: noteParts, edit: id => notebook.edit(id), openWorkspace: openCarnet,
    addAbout: page => notebook.addAbout(page),
    addAt: async (source, page) => notebook.addAt(await passageAt(source), page).catch(notify),
  },
  transfer: { isAvailable: assisted, run: keepAssistantTo },
  drawSheet: (data, id, edit) => sheet.drawPage(data, id, edit),
  drawArticle: (data, id, about) => sheet.drawArticle(data, id, about),
  searchBible: query => request("knowledge", { command: { operation: "search_bible", query } }),
  passageLink: (text, source) => sheet.passageLink(text, "found", { found: { title: text, source } }),
  correctStory: values => request("knowledge", { command: { operation: "correct_story", ...values } }),
  writer: {
    isAvailable: assisted,
    stateOf: id => pageWriter.stateOf(id),
    halt: id => pageWriter.halt(id),
    write: (id, name, again) => pageWriter.write(state.project.project_id, id, name, again),
  },
  story: {
    scenes: async () => (await request("knowledge", { command: { operation: "narrative_overview" } })).scenes.map(row => ({
      document_id: row.at.source.document_id, scene_id: row.at.scene_id, byte_range: row.byte_range,
      name: `${place(row.chapter)} · ${row.title || `${t("scene")} ${formatNumber(row.number)}`}`, book: bookOf(state.project, row.chapter)?.id })),
    passages: (document_id, scene_id) => request("knowledge", { command: { operation: "scene_passages", document_id, scene_id } }),
  },
  pagesChanged: async () => {
    scenePeople.refresh();
    bookCheck.refresh();
    if (assisted()) await analysis.refresh();
  },
});

$("carnet-body").addEventListener("wheel", event => preferences.zoomText(event), { passive: false });
$("carnet-preview").addEventListener("wheel", event => preferences.zoomText(event), { passive: false });
$("carnet-formats").addEventListener("change", event => {
  const kind = event.target.value;
  event.target.value = "";
  if (kind) formatText(kind, $("carnet-body"));
});
// A text that Plume could not save before it stopped is offered once, when its project opens.
let offeredProject = null;
noteStore.follow(({ unsaved, isRead }) => {
  if (!isRead || offeredProject === noteStore.project) return;
  offeredProject = noteStore.project;
  if (unsaved.length) notice.show(t("carnet-rescued-notice"), () => void openCarnet(undefined).then(() => carnet.look("rescued")), true, t("carnet-rescued-open"));
});
const exportNotebook = () => action(async () => {
  if (!state.project) { notify(t("notebook-needs-project")); return; }
  if (!await carnet.settle()) return;
  await noteStore.reload();
  const isGuarded = note => note.ai === "private" || note.ai === "unknown" || note.reveal;
  const guarded = noteStore.held.notes.filter(isGuarded).length;
  let has;
  if (guarded) {
    const text = element("div"), label = element("label"), choice = element("input");
    Object.assign(choice, { type: "checkbox", checked: true });
    label.append(choice, ` ${t("notebook-export-guarded", { count: guarded })}`);
    text.append(element("p", t("notebook-export-help")), label);
    if (!await confirmAction(t("notebook-export").replace("…", ""), text, t("notebook-export-confirm"))) return;
    if (!choice.checked) has = note => !isGuarded(note);
  }
  if (await invoke("export_notebook", { text: await notebook.markdown(has) })) notice.show(t("notebook-exported"), null, true);
});

const extraction = createExtraction({
  request: (operation, values = {}) => request("extraction", { command: { operation, ...values } }),
  action, confirmAction, element, button, detail, isBusy: () => state.busy,
  openEvidence: ({ source }) => action(async () => {
    if (!await saveDraft()) return;
    const chapter = await request("chapter", { document_id: source.document_id });
    if (chapter.binding.revision_id !== source.revision_id || chapter.binding.revision_sha256 !== source.revision_sha256) {
      throw new Error(t("passage-historical"));
    }
    state.view = "manuscript";
    state.sceneId = null;
    state.workflow = null;
    setChapter(chapter);
    renderWorkspace();
    render();
    await readWorkflows();
    const range = onPage(editorRange(chapter.text, source.byte_range));
    manuscript.focus();
    manuscript.setSelectionRange(range.start, range.end);
  }),
});

const editorialReview = createEditorialReview({
  $, element, button, save: saveDraft,
  request: (operation, values = {}) => request("editorial_review", { command: { operation, ...values } }),
  legacyRequest: (operation, values) => request("stylist", { command: { operation, ...values } }),
  preview: (turn, projectId) => request("preview_editorial_review", { turn }, projectId),
  run: (turn, plan, projectId) => request("run_editorial_review", { turn, run_id: plan.run_id, approval: plan.approval }, projectId),
  stop: (run_id, projectId) => request("stop_rewrite", { run_id }, projectId),
  approve: approveEditorialMetered,
  context: () => ({ chapter: state.chapter, projectId: state.project?.project_id,
    sceneId: state.editScene ?? state.sceneId, editScene: state.editScene, busy: state.busy,
    open: state.editorialReviewOpen && assisted() && state.view === "manuscript",
    dirty: Boolean(dirty() || state.disk), raw: state.raw,
    configured: Boolean(preferences.current().ai?.provider),
    available: canUseEditorialReview() && !state.composing && !state.disk,
    selection: state.editorMode !== "preview" ? selectedPassage()?.range ?? null : null,
    research: preferences.current().book_research !== false,
  }),
  scopedTitle: editorialScopeTitle,
  chapterTitle: title,
  close: closeEditorialReview,
  settings: preferences.open,
  jump: async source => { closeEditorialReview(); await jumpToEditorialSource(source); },
  work: (source, instruction) => prepareEditorialEdit(source, instruction),
  resize: width => $("editorial-review-panel").classList.toggle("expanded", Boolean(width)),
  onReview: async (result, scope) => {
    await assistant.recordReview(t(`editorial-evaluate-${scope}`), result);
    closeEditorialReview();
  },
  onAttach: attachEditorialContext,
  onDiscuss: attachEditorialContext,
  onModelTrial: () => {
    closeEditorialReview();
    void modelTrial.open("review").catch(notify);
  },
});

function editorialScopeTitle(scope) {
  const chapter = state.chapter && title(state.chapter.file_name);
  const scene = state.chapter?.scenes.findIndex(item => item.id === scope.scene_id);
  const label = scope.kind === "scene" && scene >= 0
    ? sceneTitle(state.chapter.scenes[scene], scene + 1) : chapter;
  return [t(`editorial-scope-${scope.kind}`), label].filter(Boolean).join(" · ");
}

const modelTrialChoices = task => preferences.taskChoices(task);
const modelTrialPreview = (id, index, task, candidate, projectId) =>
  request("preview_model_trial_run", { id, index, task, candidate }, projectId);

const modelTrial = createModelTrial({
  dialog: $("model-trial-dialog"), element, button,
  context: () => editorialReview.modelTrialContext(),
  chapterTitle: title,
  focusManuscript: () => {
    if (state.editorMode === "preview") showEditorMode("write", false);
    manuscript.focus({ preventScroll: true });
  },
  choices: modelTrialChoices,
  create: (source, name, projectId) => request("create_model_trial", { source, name }, projectId),
  preview: modelTrialPreview,
  run: (id, index, task, plan, candidate, projectId) => request("run_model_trial",
    { id, index, task, run_id: plan.run_id, approval: plan.approval, candidate }, projectId),
  stop: (run_id, projectId) => request("stop_rewrite", { run_id }, projectId),
  progressOf: (run_id, projectId) => request("run_progress", { run_id }, projectId),
  approve: approveModelTrial,
  request: (operation, values = {}, projectId) => request("model_trial", { command: { operation, ...values } }, projectId),
  save: saveDraft,
  apply: (task, configuration) => preferences.setTaskConfiguration(task, configuration),
  confirm: confirmAction,
  backgroundRunning: (id, projectId) => chatComparisons.outside(id, projectId),
});

const backgroundActivity = createBackgroundActivity({
  root: $("background-activity"), label: $("background-activity-label"), contents: $("background-activity-list"), element,
});

const chatComparisons = createChatComparisons({
  choices: modelTrialChoices,
  context: () => editorialReview.modelTrialContext(),
  create: (source, configurations, candidate, projectId) => request("create_model_trial", { source, configurations, candidate }, projectId),
  preview: modelTrialPreview,
  approve: approveModelTrial,
  run: (id, task, runs, projectId) => request("run_model_trial_batch", { id, task, runs }, projectId),
  read: (id, projectId) => request("model_trial", { command: { operation: "show", id } }, projectId),
  open: (id, projectId) => {
    if (state.project?.project_id === projectId) return modelTrial.openSaved(id);
  },
  download: (id, projectId, includeModels = false) => invoke("export_model_trial", { id, projectId, includeModels }),
  updated: (id, projectId) => modelTrial.refresh(id, projectId),
  save: saveDraft,
  activity: backgroundActivity,
});

/** One approval covers every configuration; metered runs list each model's estimate. */
async function approveModelTrial(plans, configurations) {
  for (const connection of new Set(configurations.map(item => item.connection))) {
    if (connection in planProviders && !await approvePlanNotice({ provider: planProviders[connection] })) return false;
  }
  const metered = plans.map((plan, index) => ({ plan, effort: configurations[index].effort }))
    .filter(({ plan }) => plan.route.billing_mode === "metered_api");
  if (!metered.length) return true;
  const disclosure = element("div");
  disclosure.append(element("p", t("model-trial-metered")));
  for (const { role, text } of metered[0].plan.context) disclosure.append(detail(t(`editorial-disclosure-${role}`), text));
  const list = element("ul");
  for (const { plan, effort } of metered) {
    list.append(element("li", `${plan.model} · ${effort ? t(`chatgpt-effort-${effort}`, effort) : t("chatgpt-effort-default")} · ${t("passage-estimate")} ${formatNumber(plan.input_units)} · ${t("ai-output-limit")} ${formatNumber(plan.output_limit)}`));
  }
  disclosure.append(list);
  return confirmAction(t("model-trial-metered-title"), disclosure, t("passage-approve-metered"));
}

function attachEditorialContext(result, recommendation) {
  closeEditorialReview();
  showEditorMode("assisted", false);
  assistant.attachReview(result, recommendation);
}

/** The plan that a task or the main connection uses. */
const planProvider = () => ({ provider: planProviders[connectionsInUse(preferences.current().ai ?? {}).find(id => id in planProviders)] });

async function approvePlanNotice(plan = planProvider()) {
  if (!plan.provider) return false;
  const status = await invoke("plan_status", plan);
  if (status.notice_acknowledged) return true;
  if (!await confirmAction(t("chatgpt-notice-title"), t("chatgpt-notice-body"), t("chatgpt-notice-ok"))) return false;
  await invoke("plan_acknowledge_notice", plan);
  return true;
}

function approveSummaries(plan) {
  if (plan.route.billing_mode === "subscription_allowance") return approvePlanNotice();
  const disclosure = element("div");
  disclosure.append(element("p", t("summaries-metered")));
  disclosure.append(element("p", `${t("summaries-chapters")} ${plan.chapters.join(", ")}`));
  disclosure.append(element("p", `${plan.model} · ${t("passage-estimate")} ${formatNumber(plan.input_units)} · ${t("ai-output-limit")} ${formatNumber(plan.output_limit)}`));
  return confirmAction(t("rewrite-metered-title"), disclosure, t("passage-approve-metered"));
}

function approveAnalysis(plan) {
  if (plan.route.billing_mode === "subscription_allowance") return approvePlanNotice();
  const disclosure = element("div");
  const scenes = plan.scenes + plan.remaining;
  // Once the scenes are read, two requests compare the people and the places whose names look
  // alike, and one for each busy page groups its traits.
  const requests = scenes + 2 + plan.portraits;
  disclosure.append(element("p", t("analysis-metered")));
  disclosure.append(element("p", `${t("analysis-scenes-to-read")} ${formatNumber(scenes)}`));
  disclosure.append(element("p", `${plan.model} · ${t("passage-estimate")} ${formatNumber(plan.input_units + plan.remaining_units + plan.name_units)} · ${t("ai-output-limit")} ${formatNumber(plan.output_limit * requests)}`));
  return confirmAction(t("rewrite-metered-title"), disclosure, t("passage-approve-metered"));
}

/** What a page sends to each connection that bills its use. */
const pageBill = plan => ["reading", "writing"].filter(role => plan[role]?.route.billing_mode === "metered_api").map(role => {
  const { model, input_units, output_limit, requests } = plan[role];
  return element("p", `${t(`page-write-stage-${role}`)} ${model} · ${t("passage-estimate")} ${formatNumber(input_units)} · ${t("ai-output-limit")} ${formatNumber(output_limit * requests)}`);
});
const usesPlan = plan => pageStages(plan).some(({ route }) => route.billing_mode === "subscription_allowance");

async function approvePageText(plan) {
  if (usesPlan(plan) && !await approvePlanNotice()) return false;
  const bill = pageBill(plan);
  if (!bill.length) return true;
  const disclosure = element("div");
  disclosure.append(element("p", t("page-write-metered")));
  if (plan.pages > 1) disclosure.append(element("p", `${t("page-write-pages")} ${formatNumber(plan.pages)}`));
  disclosure.append(element("p", `${t("analysis-scenes-to-read")} ${formatNumber(plan.scenes)}`), ...bill);
  return confirmAction(t("rewrite-metered-title"), disclosure, t("passage-approve-metered"));
}

/** How many of the main pages to write now, the most present first. 0 when the author gives up. */
async function choosePages(plans, pace) {
  const isMetered = pageBill(pageTotals(plans)).length > 0;
  const content = element("div", undefined, "page-choice");
  const caption = element("label", t("page-write-how-many"));
  const pick = element("select");
  pick.id = caption.htmlFor = "page-write-count";
  for (const count of [10, 25].filter(count => count < plans.length)) {
    const option = element("option", `${t("page-write-first")} ${formatNumber(count)}`);
    option.value = count;
    pick.append(option);
  }
  const all = element("option", `${t("page-write-all")} (${formatNumber(plans.length)})`);
  all.value = plans.length;
  pick.append(all);
  pick.value = plans.length;
  const facts = element("div");
  facts.setAttribute("role", "status");
  const show = () => {
    const chosen = plans.slice(0, Number(pick.value));
    const total = count => chosen.reduce((sum, plan) => sum + count(plan), 0);
    const requests = total(pageRequests);
    facts.replaceChildren(element("p", `${t("page-write-requests")} ${formatNumber(requests)}`));
    if (chosen.every(pace)) facts.append(element("p", `${t("page-write-time")} ${duration(total(plan => pace(plan) * pageRequests(plan)))}`));
    else if (chosen.some(plan => pageStages(plan).some(({ route }) => route.billing_mode === "local"))) facts.append(element("p", t("page-write-time-unknown")));
    facts.append(...pageBill(pageTotals(chosen)));
  };
  pick.addEventListener("change", show);
  show();
  content.append(caption, pick, facts);
  if (isMetered) content.append(element("p", t("page-write-metered")));
  content.append(element("p", t("page-write-all-help"), "muted"));
  if (!await confirmAction(t(isMetered ? "rewrite-metered-title" : "page-write-all-title"), content, t(isMetered ? "passage-approve-metered" : "page-write-all-confirm"))) return 0;
  if (plans.some(usesPlan) && !await approvePlanNotice()) return 0;
  return Number(pick.value);
}

/** How long one request of a kind takes with each model, as measured on this computer. */
function paceOf(key) {
  const read = () => { try { return JSON.parse(localStorage.getItem(key)) ?? {}; } catch { return {}; } };
  return {
    of: model => read()[model] ?? null,
    learn: (model, milliseconds) => localStorage.setItem(key, JSON.stringify({ ...read(), [model]: Math.round(milliseconds) })),
  };
}

function approveEditorialMetered(plan) {
  if (plan.route.billing_mode === "subscription_allowance") return approvePlanNotice();
  const disclosure = element("div");
  disclosure.append(element("p", t("editorial-metered")));
  for (const { role, text } of plan.context) {
    disclosure.append(detail(t(`editorial-disclosure-${role}`), text));
  }
  disclosure.append(element("p", `${plan.model} · ${t("passage-estimate")} ${formatNumber(plan.input_units)} · ${t("ai-output-limit")} ${formatNumber(plan.output_limit)}`));
  if (plan.research) disclosure.append(element("p", researchCeiling(plan.research)));
  return confirmAction(t("rewrite-metered-title"), disclosure, t("passage-approve-metered"));
}

// The author picks the council's roles and approves the exact plan in one
// dialog: a preset fills the roles in, any role can be added or left out,
// and the plan for the current choice is shown as one readable cost line,
// with what each role is sent folded away. Nothing is sent from here.
async function chooseCouncil(options, asked, planFor) {
  const names = new Map(options.roles.map(role => [role.id, role.name]));
  const content = element("div", undefined, "council-choice");
  const preset = element("select");
  const custom = element("option", t("council-preset-custom"));
  custom.value = "";
  preset.append(custom, ...options.presets.map(item => {
    const option = element("option", t(`council-preset-${item.name}`, item.name));
    option.value = item.name;
    return option;
  }));
  const boxes = options.roles.map(role => {
    const label = element("label", undefined, "council-role");
    const box = element("input");
    box.type = "checkbox";
    box.value = role.id;
    label.append(box, element("span", role.name));
    return box;
  });
  const fill = name => {
    const roles = options.presets.find(item => item.name === name)?.roles;
    if (roles) for (const box of boxes) box.checked = roles.includes(box.value);
  };
  preset.value = asked.preset ?? options.presets[0]?.name ?? "";
  fill(preset.value);
  const parallel = element("input");
  parallel.type = "number";
  parallel.min = "1";
  parallel.max = String(options.max_roles);
  parallel.value = "2";
  const question = element("textarea");
  question.rows = 3;
  question.value = asked.instruction;
  question.placeholder = t("council-question-placeholder");
  const field = (label, control) => {
    const row = element("label", undefined, "council-field");
    row.append(element("span", label), control);
    return row;
  };
  const roles = element("fieldset", undefined, "council-roles");
  roles.append(element("legend", t("council-roles")), ...boxes.map(box => box.parentElement));
  const known = options.decisions ?? [];
  const shared = known.map(item => {
    const label = element("label", undefined, "council-role");
    const box = element("input");
    box.type = "checkbox";
    label.append(box, element("span", item.decision));
    return box;
  });
  const decisions = element("details", undefined, "detail");
  const decisionsLabel = element("summary", t("council-decisions"));
  decisions.hidden = !known.length;
  decisions.append(decisionsLabel, element("p", t("council-decisions-body"), "muted"), ...shared.map(box => box.parentElement));
  const cost = element("p", undefined, "council-cost");
  const sent = element("div");
  const advanced = element("details", undefined, "detail");
  advanced.append(element("summary", t("council-options")), field(t("council-parallel"), parallel));
  content.append(element("p", t("council-choose-body")), field(t("council-preset"), preset), roles,
    decisions, field(t("council-question"), question), cost, sent, advanced);
  const confirm = $("confirm-button");
  const choice = () => {
    const chosen = boxes.filter(box => box.checked).map(box => box.value);
    return { roles: chosen, max_parallel: Math.max(1, Math.min(Number(parallel.value) || 1, chosen.length)), instruction: question.value.trim(),
      intent: known.filter((_, index) => shared[index].checked).map(({ id, revision }) => ({ id, revision })) };
  };
  let shown = null;
  let sequence = 0;
  let timer;
  const refresh = async () => {
    clearTimeout(timer);
    const token = ++sequence;
    shown = null;
    confirm.disabled = true;
    const asking = choice();
    if (!asking.roles.length) {
      cost.textContent = t("council-no-roles");
      sent.replaceChildren();
      return;
    }
    cost.textContent = t("council-estimating");
    try {
      const plan = await planFor(asking);
      if (token !== sequence) return;
      shown = plan;
      cost.textContent = councilCost(plan);
      sent.replaceChildren(councilDetails(plan, names));
      confirm.disabled = false;
    } catch (error) {
      if (token === sequence) cost.textContent = error?.message ?? String(error);
    }
  };
  const later = () => { clearTimeout(timer); timer = setTimeout(() => void refresh(), 400); };
  preset.addEventListener("change", () => { fill(preset.value); void refresh(); });
  for (const box of boxes) box.addEventListener("change", () => { preset.value = ""; void refresh(); });
  for (const box of shared) box.addEventListener("change", () => {
    const count = shared.filter(item => item.checked).length;
    decisionsLabel.textContent = count ? `${t("council-decisions")} · ${formatNumber(count)}` : t("council-decisions");
    void refresh();
  });
  parallel.addEventListener("input", later);
  question.addEventListener("input", later);
  void refresh();
  let approved;
  try {
    approved = await confirmAction(t("council-choose-title"), content, t("council-approve"));
  } finally {
    clearTimeout(timer);
    sequence += 1;
    confirm.disabled = false;
  }
  if (!approved || !shown) return null;
  if (shown.stages.some(stage => stage.billing === "subscription_allowance") && !await approvePlanNotice()) return null;
  return shown;
}

/** One readable line on what a council plan costs: how many roles, the
 * models, about how much text goes out and how it is billed. */
function councilCost(plan) {
  const input = plan.stages.reduce((sum, stage) => sum + stage.input_units, 0);
  const models = [...new Set(plan.stages.map(stage => stage.model))].join(", ");
  const billing = plan.stages.some(stage => stage.billing === "metered_api") ? "metered_api"
    : plan.stages.some(stage => stage.billing === "subscription_allowance") ? "subscription_allowance" : "local";
  return `${formatNumber(plan.stages.length)} ${t(plan.stages.length === 1 ? "council-cost-role" : "council-cost-roles")} · ${models} · ≈ ${formatNumber(input)} ${t("council-cost-input")} · ${t(`council-billing-${billing}`)}`;
}

/** What each role of a council plan is sent, and the shared ceiling. */
function councilDetails(plan, names) {
  const content = element("details", undefined, "detail");
  content.append(element("summary", t("council-details")), element("p", t("council-approve-body")));
  for (const stage of plan.stages) {
    const name = names.get(stage.role.id) ?? stage.role.id;
    content.append(element("p", `${name} · ${stage.model} · ${t("passage-estimate")} ${formatNumber(stage.input_units)} · ${t("ai-output-limit")} ${formatNumber(stage.output_limit)}`));
    if (stage.settled) content.append(detail(`${name} · ${t("council-earlier-decisions")}`, stage.settled));
    for (const item of stage.context) content.append(detail(`${name} · ${t(`council-context-${item.source}`, item.source)}`, item.text));
  }
  if (plan.instruction) content.append(detail(t("council-question"), plan.instruction));
  content.append(element("p", `${t("council-ceiling")} ${formatNumber(plan.limits.calls)} · ${t("passage-estimate")} ≤ ${formatNumber(plan.limits.input_tokens)} · ${t("ai-output-limit")} ≤ ${formatNumber(plan.limits.output_tokens)}`));
  return content;
}

// A recheck asks only for a short confirmation: the roles read again, the
// cost line, and the details folded away.
async function approveCouncil(plan, names, inDoubt = false) {
  const updated = plan.updated_decisions ?? [];
  const withheld = plan.withheld_decisions ?? [];
  const whole = inDoubt || withheld.length > 0;
  if (plan.stages.some(stage => stage.billing === "subscription_allowance") && !await approvePlanNotice()) return false;
  const content = element("div");
  const roles = plan.stages.map(stage => names.get(stage.role.id) ?? stage.role.id).join(", ");
  content.append(element("p", `${t(whole ? "council-recheck-whole-body" : "council-recheck-body")} ${roles}.`),
    ...updated.map(text => element("p", `${t("council-decision-updated")} ${text}`)),
    ...withheld.map(text => element("p", `${t("council-decision-withheld")} ${text}`)),
    element("p", councilCost(plan), "council-cost"),
    councilDetails(plan, names));
  return confirmAction(t(whole ? "assistant-council-recheck-whole" : "council-recheck-title"), content, t("council-recheck-approve"));
}

function openCouncil() {
  if (state.view !== "manuscript" || !state.chapter?.layout_resolved) {
    notify(t("council-menu-unavailable"));
    return;
  }
  assistant.route("/council");
}

/** Opens the check of the scenes in the chat, where the author chooses what to check. */
async function openChecks() {
  if (state.view !== "manuscript") await switchWorkspace("manuscript");
  if (state.view !== "manuscript" || !assisted()) return;
  if (!state.chapter) { notify(t("workflow-open-scene")); return; }
  assistant.route("/check");
}

/** Asks once for a whole series of scenes, when it uses a paid connection or a plan. */
function approveChecks({ model, route, output_limit }, scenes) {
  if (route.billing_mode === "subscription_allowance") return approvePlanNotice();
  if (route.billing_mode !== "metered_api") return true;
  const units = scenes.reduce((total, scene) => total + scene.input_units, 0);
  const content = element("div");
  content.append(element("p", t("checks-metered")), element("p", `${t("checks-count")} ${formatNumber(scenes.length)}`),
    element("p", `${model} · ${t("passage-estimate")} ${formatNumber(units)} · ${t("ai-output-limit")} ${formatNumber(output_limit * scenes.length)}`));
  return confirmAction(t("draft-check"), content, t("passage-approve-metered"));
}

const chapterPlace = id => {
  const chapter = state.project?.chapters.find(item => item.document_id === id);
  return chapter ? place(chapter.file_name) : "";
};

const bookCheck = createBookCheck({
  dismiss: (scene_id, { fact, quotes }, dismissed) => request("dismiss_check_point", { scene_id, point: { fact, quotes }, dismissed }, state.project.project_id),
  element, button, notify, save: saveDraft, chapterTitle: chapterPlace, background: backgroundActivity,
  request: (operation, values, projectId) => request(operation, values, projectId),
  stop: (run_id, projectId) => request("stop_rewrite", { run_id }, projectId),
  progressOf: (run_id, projectId) => request("run_progress", { run_id }, projectId),
  approve: approveChecks, agree: approveEditorialMetered, pace: paceOf("plume.check-pace"),
  context: () => ({ projectId: state.project?.project_id, documentId: chapterId(), sceneId: state.editScene ?? cursorScene(),
    book: state.chapter && (bookOf(state.project, state.chapter.file_name)?.id ?? null) }),
  isShown: () => assistant.checkShown(), show: () => assistant.showCheck(),
  // The text may have moved since the check, so the words are looked for where they stand now.
  openLine: async (source, quote) => {
    if (!await saveDraft()) return;
    const chapter = chapterId() === source.document_id ? state.chapter
      : await request("chapter", { document_id: source.document_id }, state.project.project_id);
    const now = movedPassage(chapter, source, quote);
    if (!now) throw new Error(t("check-scene-gone"));
    await keepingPlace(() => jumpToEditorialSource(now, true));
  },
});
const assistant = createAssistant({
  notes: requestNotes,
  $, element, button, notify, save: saveDraft, confirm: confirmAction, sceneChecks: bookCheck,
  progressOf: (run_id, projectId) => request("run_progress", { run_id }, projectId),
  comparison: chatComparisons,
  resetCommit: gitComparison.resetChatCommit,
  openCommit: (message, command) => {
    if (gitComparison.chatCommit(message)) rewrite.clearPrompt(command);
  },
  context: () => ({
    projectId: state.project?.project_id, chapter: state.chapter, raw: state.raw,
    gitAvailable: gitComparison.available(),
    chapterNumber: chapterNumber(), chapterAt: number => chaptersOf(state.project, currentBook())[number - 1]?.document_id,
    chapters: state.project?.chapters, scenes: state.chapter?.scenes, editScene: state.editScene,
    confirmActions: Boolean(preferences.current().confirm_assistant_actions),
    research: preferences.current().book_research !== false,
    sceneId: state.editScene ?? state.sceneId, cursorScene: cursorScene(),
    title: state.chapter && title(state.chapter.file_name),
    available: canUseEditorialReview() && !state.composing && !state.disk,
    selection: state.editorMode !== "preview" ? selectedPassage()?.range ?? null : null,
    dirty: Boolean(dirty() || state.disk), busy: state.busy || state.composing,
    assisted: assistedEditorActive() && !state.assistantAway,
    editingBusy: rewrite.editingBusy(), refreshPrompt: rewrite.refresh,
  }),
  request: (operation, values = {}, projectId) => request("assistant", { command: { operation, ...values } }, projectId),
  editorial: (operation, values, projectId) => request("editorial_review", { command: { operation, ...values } }, projectId),
  summaries: {
    // The run belongs to the book it was planned for, even if another chapter opens meanwhile.
    preview: async (chapter, projectId) => {
      const book = currentBook();
      return { ...await request("preview_chapter_summaries", { book, chapter }, projectId), book };
    },
    run: (plan, chapter, projectId) => request("run_chapter_summaries", { book: plan.book, chapter, run_id: plan.run_id, approval: plan.approval }, projectId),
    approve: approveSummaries,
  },
  councils: {
    options: projectId => request("council_options", {}, projectId),
    plan: (turn, projectId) => request("plan_council", { turn }, projectId),
    run: (plan, projectId) => request("run_council", { plan, approval: plan }, projectId),
    status: (plan, projectId) => request("council_status", { plan }, projectId),
    decide: (plan, decision, projectId) => request("decide_council", { plan, decision }, projectId),
    recheck: (plan, projectId) => request("recheck_council", { plan }, projectId),
    proposeDecision: (plan, proposal, projectId) => request("propose_council_decision", { plan, proposal }, projectId),
    decisions: projectId => request("worldbuilding", { command: { operation: "list_decisions" } }, projectId),
    choose: chooseCouncil, approve: approveCouncil,
  },
  preview: (turn, projectId) => request("preview_editorial_review", { turn }, projectId),
  run: (turn, plan, projectId) => request("run_editorial_review", { turn, run_id: plan.run_id, approval: plan.approval }, projectId),
  stop: (run_id, projectId) => request("stop_rewrite", { run_id }, projectId),
  approve: approveEditorialMetered,
  prompt: rewrite.fillPrompt, retry: rewrite.retryPrompt, clear: rewrite.clearPrompt,
  enter: () => showEditorMode("assisted", false),
  openReviewOptions, resetEdit: rewrite.resetThread, clearPassage: rewrite.clearPassage,
  // An earlier message must not cover the buttons that decide.
  openProposal: (entry, ticket) => { notice.hide(); return rewrite.showProposal(entry, ticket); }, regenerateProposal: rewrite.regenerateProposal,
  decideProposal: rewrite.decideProposal, proposalSelection: rewrite.selection,
  chapterName: id => {
    const chapter = state.project?.chapters.find(item => item.document_id === id);
    return chapter ? place(chapter.file_name) : null;
  },
  copy: text => navigator.clipboard.writeText(text), jump: source => keepingPlace(() => jumpToEditorialSource(source, true)),
  openImpact: (candidate) => switchWorkspace("change-impact", candidate),
  openDecision: async (id, revision) => { await switchWorkspace("worldbuilding"); if (state.view === "worldbuilding") await worldbuilding.showDecision(id, revision); },
  prepareEdit: (source, instruction, options) => prepareEditorialEdit(source, instruction, undefined, Boolean(options?.remark)),
  // The author already sent the request once: the edit starts at once, and
  // only its result awaits their approval.
  stageInterpretedEdit: async (instruction, scope, binding, label, origin) => {
    if (origin) {
      // The author has moved on: the edit still applies to the text it was asked about.
      const open = origin.editScene ?? null;
      const range = scope.selection_utf16;
      const sceneId = range ? open : scope.scene_id ?? null;
      const { document_id, revision_id, revision_sha256: sha256 } = binding;
      const edit = rewrite.editElsewhere({
        key: `${document_id}/${open ? sceneId ?? "" : ""}`, binding, sceneId, scene: open ? null : sceneId, instruction, label,
        ...(range ? { buffer: { saved: { document_id, revision_id, sha256 }, scene_id: open, text: origin.raw },
          passage: { source: origin.raw, range, text: editorText(origin.raw).slice(range.start, range.end) } } : {}),
      });
      if (!edit) throw new Error(t("editorial-editing-busy"));
      await edit;
      return;
    }
    const draft = rewrite.editorialDraft();
    if (draft.blocked) throw new Error(t("editorial-editing-busy"));
    if (draft.prompt.trim()
        && !await confirmAction(t("editorial-replace-title"), t("editorial-replace-description"), t("editorial-replace"))) return;
    const range = scope.selection_utf16;
    const scene = scope.scene_id ?? null;
    const elsewhere = state.editScene !== scene;
    if (!evidenceMatches(state.chapter, binding) || dirty() || state.disk || (elsewhere && (range || !scene))) {
      throw new Error(t("rewrite-stale"));
    }
    // With the whole chapter open its scene is rewritten in place; from
    // another scene, the one asked for opens first.
    if (elsewhere && state.editScene) await showChapter(chapterId(), scene);
    const passage = range ? { source: state.raw, range, text: editorText(state.raw).slice(range.start, range.end) } : null;
    if (!rewrite.seedEditorialEdit(passage, instruction, rewrite.editorialDraft().prompt, binding, { scene: state.editScene ? null : scene })) {
      throw new Error(t("editorial-editing-busy"));
    }
    await rewrite.sendEditorialEdit(label);
  },
  applyCreation: async (proposal, projectId) => {
    if (state.busy || state.composing || !await saveDraft() || state.project?.project_id !== projectId) return false;
    state.busy = true;
    updateControls();
    try {
      const applied = await request("assistant", { command: { operation: "apply_creation", proposal } }, projectId);
      const workspace = await request("workspace");
      if (state.project?.project_id === projectId && workspace?.project_id === projectId) {
        state.project = workspace;
        await showChapter(applied.document_id, applied.scene_id);
      }
      return true;
    } finally {
      state.busy = false;
      updateControls();
    }
  },
});

async function prepareEditorialEdit(source, instruction, initialPrompt, asRemark = false) {
  const draft = rewrite.editorialDraft();
  if (draft.blocked) throw new Error(t("editorial-editing-busy"));
  if (draft.prompt.trim() && (initialPrompt == null || initialPrompt !== draft.prompt.trim())
      && !await confirmAction(t("editorial-replace-title"), t("editorial-replace-description"), t("editorial-replace"))) return false;
  closeEditorialReview();
  await jumpToEditorialSource(source);
  if (asRemark) {
    const { start, end } = wholeParagraphs(manuscript.value, { start: manuscript.selectionStart, end: manuscript.selectionEnd });
    manuscript.setSelectionRange(start, end);
  }
  if (!rewrite.seedEditorialEdit(selectedPassage(), instruction, draft.prompt, undefined, { asRemark })) {
    throw new Error(t("editorial-editing-busy"));
  }
  return true;
}

function canUseEditorialReview() {
  return assisted() && state.view === "manuscript" && Boolean(state.chapter?.layout_resolved);
}

const factInspector = createFactInspector({
  $, element, notify,
  openImpact: (candidate) => switchWorkspace("change-impact", candidate),
  translations: (projectId) => request("translation_facts", { command: { operation: "impact", change_sha256: null } }, projectId),
  openTranslation: (place) => switchWorkspace("translation", place),
  request: (operation, values, projectId) => request("knowledge", { command: { operation, ...values } }, projectId),
  passage: async projectId => {
    const selected = selectedPassage();
    const documentId = chapterId();
    const sceneId = state.editScene;
    if (!selected || !await saveDraft() || state.project?.project_id !== projectId
        || chapterId() !== documentId || state.editScene !== sceneId || state.raw !== selected.source) return null;
    return request("knowledge", { command: {
      operation: "passage", saved: rangeBuffer().saved, scene_id: sceneId, selection_utf16: selected.range,
    } }, projectId);
  },
  jump: async source => {
    await switchWorkspace("manuscript");
    if (state.view === "manuscript") await jumpToEditorialSource(source, true);
  },
});
$("world-facts").addEventListener("click", () => {
  if (state.project && !state.busy) void factInspector.open(state.project.project_id);
});

const pageWriter = createPageWriter({
  request: (operation, values, projectId) => request(operation, values, projectId),
  approve: approvePageText,
  stop: (run_id, projectId) => request("stop_rewrite", { run_id }, projectId),
  progressOf: (run_id, projectId) => request("run_progress", { run_id }, projectId),
  background: backgroundActivity, notify, save: saveDraft, chapterTitle: place,
  open: async (id, projectId) => {
    if (state.project?.project_id !== projectId) return;
    await switchWorkspace("worldbuilding");
    if (state.view === "worldbuilding" && !worldbuilding.isShown(id)) await action(() => worldbuilding.openPage(id));
  },
  isShown: id => state.view === "worldbuilding" && worldbuilding.isShown(id),
  outdated: projectId => request("knowledge", { command: { operation: "outdated_texts" } }, projectId),
  unwritten: projectId => request("knowledge", { command: { operation: "unwritten_texts" } }, projectId),
  choose: choosePages, pace: paceOf("plume.page-pace"),
  isEditing: id => worldbuilding.isEditingPage(id),
  drawUnwritten: (pages, isRunning) => {
    $("world-unwritten").hidden = !pages.length;
    $("world-unwritten-status").textContent = `${formatNumber(pages.length)} ${t(pages.length === 1 ? "page-write-unwritten-one" : "page-write-unwritten-many")}`;
    $("world-unwritten-status").title = pages.map(({ name }) => name).join(", ");
    $("world-unwritten-write").disabled = isRunning;
  },
  drawOutdated: (pages, isRunning) => {
    $("world-texts").hidden = !pages.length;
    $("world-texts-status").textContent = `${formatNumber(pages.length)} ${t(pages.length === 1 ? "page-write-outdated-one" : "page-write-outdated-many")}`;
    $("world-texts-status").title = pages.map(({ name }) => name).join(", ");
    $("world-texts-update").disabled = isRunning;
  },
  changed: (id, isOver) => {
    if (state.view === "worldbuilding") worldbuilding.showWriting();
    if (!isOver) return;
    scenePeople.refresh();
    if (state.view === "worldbuilding" && worldbuilding.isShown(id)) void worldbuilding.refreshStory().catch(notify);
  },
});

const analysis = createAnalysis({
  $, element, button, notify, chapterTitle: place,
  request: (operation, values, projectId) => request(operation, values, projectId),
  save: saveDraft,
  approve: approveAnalysis,
  stop: (run_id, projectId) => request("stop_rewrite", { run_id }, projectId),
  progressOf: (run_id, projectId) => request("run_progress", { run_id }, projectId),
  jump: async source => {
    await switchWorkspace("manuscript");
    if (state.view === "manuscript") await jumpToEditorialSource(source, true);
  },
  openCandidates: () => switchWorkspace("extraction"),
  background: backgroundActivity,
  open: async review => {
    await switchWorkspace("worldbuilding");
    if (review && state.view === "worldbuilding") await action(worldbuilding.showReview);
  },
  isOpen: () => state.view === "worldbuilding",
  onCheck: (count, minor) => worldbuilding.setChecks(count, minor),
  onStatus: status => worldbuilding.setStatus(status),
  onPages: () => {
    scenePeople.refresh();
    bookCheck.refresh();
    if (state.view !== "worldbuilding") return;
    void worldbuilding.refresh().catch(notify);
    showOutdatedTexts();
  },
  isBusy: () => state.busy || state.composing || dirty() || rewrite.editingBusy(),
});
$("world-analysis").addEventListener("click", () => switchWorkspace("analysis"));
const showOutdatedTexts = () => void pageWriter.refresh(state.project.project_id).catch(notify);
$("world-texts-update").addEventListener("click", () => void pageWriter.writeOutdated(state.project.project_id));
$("world-unwritten-write").addEventListener("click", () => void pageWriter.writeUnwritten(state.project.project_id));

const timeline = createTimeline({
  $, element, notify, chapterTitle: place, shortTitle: title,
  bookOf: file => bookOf(state.project, file), books: () => storyBooks(state.project),
  moveBook: async (book, to) => {
    const project = await request("move_book_in_story", { book, to });
    if (project.project_id !== state.project?.project_id) return;
    state.project = project;
    render();
  },
  request: (operation, values, projectId) => request("knowledge", { command: { operation, ...values } }, projectId),
  jump: async source => {
    await switchWorkspace("manuscript");
    if (state.view === "manuscript") await jumpToEditorialSource(source, true);
  },
});
// Events can be moved, confirmed or removed there.
$("timeline-dialog").addEventListener("close", () => {
  scenePeople.refresh();
  if (state.view === "worldbuilding") void worldbuilding.refresh().catch(notify);
});
// Clears the open project's conversations from the Assistance settings.
$("clear-conversations").addEventListener("click", async () => {
  const projectId = state.project?.project_id;
  if (!projectId) { notify(t("assistant-clear-needs-project")); return; }
  if (state.busy) return;
  if (!await confirmAction(t("assistant-clear-title"), t("assistant-clear-body"), t("assistant-clear"))) return;
  try {
    const { cleared } = await request("assistant", { command: { operation: "clear" } }, projectId);
    if (state.project?.project_id !== projectId) return;
    assistant.reset();
    rewrite.resetThread();
    notify(`${t("assistant-cleared")} ${formatNumber(cleared)}`);
  } catch (error) { notify(error); }
});

$("world-timeline").addEventListener("click", () => {
  if (state.project && !state.busy) void timeline.open(state.project.project_id);
});

const openEventDialog = createEventDialog({
  $, element, notify, bookOf: file => bookOf(state.project, file),
  request: (operation, values, projectId) => request("knowledge", { command: { operation, ...values } }, projectId),
  created: () => { showEditorHint(t("storyline-added")); scenePeople.refresh(); },
});

async function createEventFromSelection() {
  const projectId = state.project?.project_id;
  const selected = selectedPassage();
  const documentId = chapterId();
  const sceneId = state.editScene;
  if (!selected || !await saveDraft() || state.project?.project_id !== projectId
    || chapterId() !== documentId || state.editScene !== sceneId || state.raw !== selected.source) return;
  await openEventDialog(projectId, { saved: rangeBuffer().saved, scene_id: sceneId, selection_utf16: selected.range });
}

async function openCharacterState() {
  const projectId = state.project?.project_id;
  const documentId = chapterId();
  const caret = pageCaret();
  if (!projectId || !await saveDraft() || state.project?.project_id !== projectId || chapterId() !== documentId) return;
  const sceneId = state.editScene ?? state.chapter.scenes.find(scene => {
    const range = editorRange(state.chapter.text, scene.byte_range);
    return range.start <= caret && caret <= range.end;
  })?.id;
  if (sceneId) await timeline.open(projectId, sceneId);
  else showEditorHint(t("timeline-choose-scope"));
}

/** Where the author was before a link of the assistant took them elsewhere. */
let leftPlace = null;
let wroteSince = false;
manuscript.addEventListener("input", () => { wroteSince = true; });

function forgetPlace() {
  leftPlace = null;
  $("assistant-way-back").hidden = true;
}

/** Follows a link and keeps the way back. From link to link, it leads to where the author was working. */
async function keepingPlace(jump) {
  const here = state.chapter && {
    id: chapterId(), scene: state.editScene, top: manuscript.scrollTop, start: manuscript.selectionStart, end: manuscript.selectionEnd,
  };
  const known = !wroteSince && leftPlace;
  await jump();
  if (known || !here) return;
  const near = here.id === chapterId() && here.scene === state.editScene && Math.abs(manuscript.scrollTop - here.top) < manuscript.clientHeight / 2;
  if (near) return;
  leftPlace = here;
  wroteSince = false;
  $("assistant-way-back").hidden = false;
}

$("assistant-way-back").addEventListener("click", () => action(async () => {
  const place = leftPlace;
  if (!place || !await saveDraft()) return;
  if (chapterId() !== place.id || state.editScene !== place.scene) await showChapter(place.id, place.scene);
  forgetPlace();
  if (state.editorMode === "preview") showEditorMode("write", false);
  manuscript.focus({ preventScroll: true });
  manuscript.setSelectionRange(place.start, place.end);
  manuscript.scrollTop = place.top;
}));

async function jumpToEditorialSource(source, acrossChapters = false) {
  if (!await saveDraft()) throw new Error(t("editorial-stale-reference"));
  if (acrossChapters && chapterId() !== source.document_id) {
    const projectId = state.project?.project_id;
    const chapter = await request("chapter", { document_id: source.document_id }, projectId);
    if (state.project?.project_id !== projectId || !evidenceMatches(chapter, source)) throw new Error(t("editorial-stale-reference"));
    state.sceneId = state.workflow = null;
    setChapter(chapter);
    render();
    void readWorkflows().catch(notify);
  }
  if (!evidenceMatches(state.chapter, source)) throw new Error(t("editorial-stale-reference"));
  let range = passageRange(state.chapter, state.editScene, source);
  if (!range) {
    setChapter(state.chapter);
    render();
    range = passageRange(state.chapter, state.editScene, source);
  }
  if (!range) throw new Error(t("editorial-stale-reference"));
  if (state.editorMode === "preview") showEditorMode("write", false);
  manuscript.focus({ preventScroll: true });
  const shown = onPage(range);
  manuscript.setSelectionRange(shown.start, shown.end);
  revealMatch(manuscript, shown);
}

function closeEditorialReview() {
  const dialog = $("editorial-review-panel");
  if (dialog.open) dialog.close();
  state.editorialReviewOpen = false;
}

function openModelTrial() {
  if (!canUseEditorialReview()) {
    notify(t("model-trial-menu-unavailable"));
    return;
  }
  void modelTrial.open().catch(notify);
}

function openReviewOptions() {
  if (!canUseEditorialReview()) return;
  const dialog = $("editorial-review-panel");
  state.editorialReviewOpen = true;
  if (!dialog.open) dialog.showModal();
  editorialReview.openOptions();
}

$("editorial-review-panel").addEventListener("close", () => {
  state.editorialReviewOpen = false;
});

// Below this width, the chapters, the page and the assistant do not fit side by side.
const tightWindow = matchMedia("(max-width: 1499px)");
const chapterColumn = createChapterColumn({
  workspace: $("manuscript-view"), column: $("chapter-library"), handle: $("chapter-divider"), storage: localStorage,
  changed: renderManuscriptLayout, isTight: () => tightWindow.matches && assistedEditorActive(),
});
tightWindow.addEventListener("change", renderManuscriptLayout);
const carnetColumn = createChapterColumn({
  workspace: $("notebook-view"), column: $("carnet-nav"), handle: $("carnet-divider"), storage: localStorage, name: "carnet", changed: renderWorkspaceChrome,
});
$("toggle-library").addEventListener("click", () => (state.view === "notebook" ? carnetColumn : chapterColumn).toggle());

keepEnd(document.querySelector(".assistant-scroll"));
createAssistantWidth({ frame: $("editor-frame"), divider: $("assistant-divider"), storage: localStorage });
const diagnosticRequest = (operation, values = {}) => request("diagnostics", { command: { operation, ...values } });
const spelling = createSpelling({
  editor: manuscript, marks: $("spelling-marks"), invoke, t, hint: showEditorHint,
  async request(operation, values, project) {
    const result = await request("diagnostics", { command: { operation, ...values } }, project);
    if (operation === "add_spelling_word" && state.project?.project_id === project) diagnostics.invalidate();
    return result;
  },
  context() {
    const project = state.project?.project_id;
    const enabled = tauri && project && chapterId() && state.view === "manuscript" && state.editorMode !== "preview"
      && preferences.current().spellcheck && !focusLayoutActive();
    return { project, key: enabled ? `${project}/${chapterId()}/${state.chapter.binding.revision_id}/${state.editScene ?? ""}` : null,
      editable: Boolean(enabled && state.chapter?.layout_resolved && !state.busy && !state.disk && !state.composing
        && !manuscript.disabled && !manuscript.readOnly) };
  },
});
let diagnosticHistory;

function diagnosticContext() {
  const chapter = state.chapter;
  const summary = { document_id: chapterId(), revision_id: chapter?.binding.revision_id, file_name: chapter?.file_name, scene_count: chapter?.scenes.length };
  const resolvedView = state.view === "manuscript" && chapter;
  let sceneNumber = Math.max(0, chapter?.scenes.findIndex(item => item.id === (state.editScene ?? state.sceneId)) ?? 0);
  if (chapter && state.diagnosticsOpen && !state.editScene && !dirty() && $("diagnostics-scope").value === "scene") {
    const position = pageCaret();
    const index = chapter.scenes.findIndex(item => editorRange(chapter.text, item.byte_range).end >= position);
    if (index >= 0) sceneNumber = index;
  }
  return {
    buffer: resolvedView ? rangeBuffer() : null, enabled: preferences.current().diagnostics_enabled, busy: state.busy,
    delay: preferences.current().diagnostics_delay_ms, conflict: Boolean(state.disk), composing: state.composing,
    dirty: Boolean(dirty()), sceneNumber, projectId: state.project?.project_id, locale: state.project?.source_locale,
    chapters: (state.project?.chapters ?? []).map(item => item.document_id === summary.document_id ? summary : item),
    panel: Boolean(resolvedView && state.diagnosticsOpen && !state.focusMode),
    inline: Boolean(resolvedView && !state.composing && !state.focusMode && state.editorMode !== "preview" && !rewrite.reviewing()),
    chapterName: entry => title(entry?.file_name ?? ""),
    sceneName: (id, index) => sceneTitle(id === chapterId() ? chapter?.scenes[index] : null, index + 1),
  };
}

function diagnosticBound(row) {
  return state.view === "manuscript" && !state.disk && !state.composing && !rewrite.reviewing()
    && evidenceMatches(state.chapter, row.report.binding) && state.editScene === row.report.scene_id
    && (row.text === null ? !dirty() : row.text === state.raw)
    && diagnosticMatchesEditor(editorText(state.raw), row.item);
}

async function activateDiagnostic(row) {
  if (state.busy) return null;
  let result;
  await action(async () => {
    if (!diagnosticBound(row)) {
      if (!await saveDraft()) return;
      if (!evidenceMatches(state.chapter, row.report.binding) || state.editScene !== row.report.scene_id) {
        await showChapter(row.report.binding.document_id, row.report.scene_id);
      }
      if (!diagnosticBound(row)) return;
    }
    if (state.editorMode === "preview") showEditorMode("write", false);
    manuscript.focus({ preventScroll: true });
    const range = onPage(row.item.utf16);
    manuscript.setSelectionRange(range.start, range.end);
    revealMatch(manuscript, range);
    result = measureEditor(manuscript, lineAt => {
      const bounds = manuscript.getBoundingClientRect();
      const point = lineAt(range.start, range.end);
      return { x: bounds.left + (point?.left ?? 0) - manuscript.scrollLeft,
        y: bounds.top + (point?.bottom ?? 0) - manuscript.scrollTop };
    });
  });
  return result;
}

function diagnosticDecision(row, operation) {
  return action(async () => {
    if (!diagnosticBound(row)) { showEditorHint(t("diagnostics-source-changed")); return; }
    const original = rangeBuffer();
    if (!await saveDraft() || original.text !== state.raw || original.scene_id !== state.editScene) return;
    const buffer = rangeBuffer();
    const bound = buffer.saved.revision_id === row.report.binding.revision_id ? row.report
      : await diagnosticRequest("analyze", { input: { source: "draft", buffer } });
    const item = bound.findings.find(item => sameDiagnosticPassage(item, row.item));
    if (!item) { showEditorHint(t("diagnostics-source-changed")); return; }
    const options = { buffer, finding: item.id, source_hash: bound.source_hash };
    if (operation === "keep") {
      if (!item.can_keep) { showEditorHint(t("diagnostics-ambiguous-keep")); return; }
      await diagnosticRequest("keep", options);
      diagnostics.invalidate();
      saveStatus("saved", "diagnostics-kept");
    } else {
      const { review } = await diagnosticRequest("preview", options);
      const [hunk] = review.hunks;
      if (hunk.before !== item.original || hunk.after !== item.replacement || review.hunks.length !== 1) {
        throw new Error(t("diagnostics-source-changed"));
      }
      const top = manuscript.scrollTop;
      const chapter = await request("apply_range", { patch_id: review.patch_id, result_sha256: review.result_sha256, buffer });
      setChapter(chapter, state.editScene, true);
      diagnosticHistory = { binding: chapter.binding, sceneId: state.editScene, command: "undo" };
      manuscript.scrollTop = top;
      const { start: caret } = onPage({ start: item.utf16.start + editorText(item.replacement).length, end: 0 });
      manuscript.setSelectionRange(caret, caret);
      render();
      saveStatus("saved", "stylist-repair-applied");
    }
    manuscript.focus({ preventScroll: true });
  });
}

function diagnosticUndo(command) {
  if (!diagnosticHistory || diagnosticHistory.command !== command || dirty() || state.disk || state.view !== "manuscript"
    || !evidenceMatches(state.chapter, diagnosticHistory.binding) || state.editScene !== diagnosticHistory.sceneId
    || document.activeElement !== manuscript) return false;
  const previous = diagnosticHistory;
  void action(async () => {
    const chapter = await diagnosticRequest("undo", { binding: previous.binding });
    const top = manuscript.scrollTop;
    const caret = manuscript.selectionStart;
    setChapter(chapter, previous.sceneId, true);
    manuscript.scrollTop = top;
    manuscript.setSelectionRange(caret, caret);
    diagnosticHistory = { ...previous, binding: chapter.binding, command: command === "undo" ? "redo" : "undo" };
    render();
  });
  return true;
}

function openDiagnostics(revision = state.diagnosticsRevision) {
  if (state.view !== "manuscript" || !state.chapter) return;
  const bookmark = previewScroll.bookmark();
  state.focusMode = false;
  state.editorialReviewOpen = state.notebookOpen = false;
  state.diagnosticsOpen = true;
  state.diagnosticsRevision = revision;
  renderManuscriptLayout();
  diagnostics.mode(revision);
  diagnostics.open(state.editScene);
  previewScroll.restore(bookmark);
  $("diagnostics-title").focus({ preventScroll: true });
}

const diagnostics = createDiagnostics({
  $, element, button, editor: manuscript, async request(operation, values) {
    const result = await diagnosticRequest(operation, values);
    if (operation === "save_preferences" && !values.document_id) spelling.reloadVocabulary();
    return result;
  }, context: diagnosticContext, onPage,
  activate: activateDiagnostic, approve: row => diagnosticDecision(row, "apply"), keep: row => diagnosticDecision(row, "keep"),
  setRevision: enabled => { state.diagnosticsRevision = enabled; diagnostics.mode(enabled); },
  notify, hint: showEditorHint,
  close: () => { state.diagnosticsOpen = false; renderManuscriptLayout(); manuscript.focus({ preventScroll: true }); },
});

const pickLanguage = createLanguagePicker();
const translation = createTranslation({
  request: (operation, values = {}) => request("translation", { command: { operation, ...values } }),
  examples: (values) => request("translation_examples", values),
  facts: (operation, values) => request("translation_facts", { command: { operation, ...values } }),
  authoring: { open: authoring.open, request: authoringRequest },
  action, confirmAction, element, button, detail, isBusy: () => state.busy, assisted, preferences, pickLanguage, reportError: notify,
});

const changeImpact = createChangeImpact({
  request: (operation, values = {}) => request("change_impact", { command: { operation, ...values } }),
  runScan: (approval) => request("run_impact_scan", { approval }),
  cancelScan: (approval) => request("cancel_impact_scan", { approval }),
  translations: (change_sha256) => request("translation_facts", { command: { operation: "impact", change_sha256 } }),
  openTranslation: (place) => switchWorkspace("translation", place),
  action, confirmAction, element, button, detail, isBusy: () => state.busy,
  async refreshManuscript() {
    const current = chapterId();
    state.project = await request("workspace");
    refreshBookStatistics(true);
    if (current) await showChapter(current, state.editScene);
    else render();
  },
});

function switchWorkspace(view, candidate) {
  const from = state.view;
  return action(async () => {
    if (state.view === view) {
      if (view === "manuscript") gitComparison.close();
      return;
    }
    if (["extraction", "analysis"].includes(view) && !assisted()) return;
    if (!state.project || !await saveDraft() || !await translation.canLeave()) return;
    if (state.view === "notebook" && !await carnet.leave()) return;
    if (view === "worldbuilding") await worldbuilding.reload();
    if (state.view === "translation") translation.discard();
    gitComparison.close(false);
    state.view = view;
    renderWorkspace();
    if (view === "manuscript") {
      assistant.reloadCouncils();
      scenePeople.refresh();
    }
    if (view === "notebook") await carnet.enter(candidate);
    if (view === "change-impact") await changeImpact.enter(candidate);
    if (view === "extraction") await extraction.enter(state.project, candidate);
    if (view === "analysis") await analysis.enter(state.project.project_id);
    // The pages are ready before the analysis has been read.
    if (view === "worldbuilding" && assisted()) {
      void analysis.enter(state.project.project_id).catch(notify);
      showOutdatedTexts();
    }
    if (view === "translation") await translation.enter(state.project, chapterId(), candidate);
  }).then(() => {
    // The page takes its place, and the focus, once the window is free again.
    if (view === "worldbuilding" && from !== view && state.view === view) worldbuilding.arrive();
  });
}

// The style rules may be edited in another program.
// Signing in or saving a key changes the connection without changing the settings.
$("editor-settings").addEventListener("close", () => void aiStatus.check(true));
window.addEventListener("focus", () => {
  assistant.reloadCouncils();
  // The notes are plain files: another program may have written one meanwhile.
  if (state.project && (["notebook", "worldbuilding"].includes(state.view) || state.notebookOpen)) void noteStore.reload();
});
$("open-manuscript-view").addEventListener("click", () => switchWorkspace("manuscript"));
$("open-notebook-view").addEventListener("click", () => switchWorkspace("notebook"));
$("open-worldbuilding-view").addEventListener("click", () => switchWorkspace("worldbuilding"));
$("open-translation-view").addEventListener("click", () => switchWorkspace("translation"));
let newProjectLocale = "fr-FR";
const newProject = () => action(async () => {
  if (!await canCloseProject()) return;
  const locale = await pickLanguage({ current: newProjectLocale });
  if (!locale) return;
  newProjectLocale = locale;
  const selected = await invoke("choose_project", { locale });
  if (selected) await openWorkspace(selected);
});

/** Shows the chapters of a book, at the one the author left there. */
async function openBookChapters(book) {
  const chapters = chaptersOf(state.project, book);
  const next = chapters.find(({ document_id }) => document_id === lastChapters.get(book)) ?? chapters[0];
  if (next) { await showChapter(next.document_id); return; }
  rememberChapter();
  state.sceneId = null;
  state.workflow = null;
  state.workflows = [];
  setChapter(null);
  state.pickedBook = book;
  refreshBookStatistics(true);
  render();
}
const pickBook = book => action(async () => {
  if (book !== currentBook() && await saveDraft()) await openBookChapters(book);
});

const bookDialog = $("book-edit");
const bookInput = $("book-edit-title");
const bookForm = bookDialog.querySelector("form");
/** Whether a change to the books of the project can start now. */
async function canChangeBooks() {
  if (!state.project) { notify(t("book-needs-project")); return false; }
  return !state.composing && await saveDraft() && await translation.canLeave();
}
const newBook = () => action(async () => {
  if (!await canChangeBooks()) return;
  const { books } = state.project;
  bookInput.value = t("next-book-title").replace("%number%", formatNumber(Math.max(books.length, 1) + 1));
  $("book-edit-note").hidden = books.length > 0;
  $("book-edit-error").hidden = true;
  bookDialog.showModal();
  bookInput.select();
});
/** Goes to a book that was just made. */
async function enterBook(id) {
  booksWindow.close();
  if (state.view === "translation") translation.discard();
  state.view = "manuscript";
  renderWorkspace();
  await openBookChapters(id);
}
$("book-edit-cancel").addEventListener("click", () => bookDialog.close());
bookDialog.addEventListener("cancel", event => { if (state.busy) event.preventDefault(); });
bookForm.addEventListener("submit", event => {
  event.preventDefault();
  void action(async () => {
    const value = bookInput.value.trim();
    if (!value) { bookInput.focus(); return; }
    try {
      state.project = await request("add_book", { title: value });
    } catch (reason) {
      $("book-edit-error").textContent = String(reason?.message ?? reason);
      $("book-edit-error").hidden = false;
      return;
    }
    bookDialog.close();
    // A new book is the last one.
    await enterBook(state.project.books.at(-1).id);
  });
});
const booksWindow = createBooksWindow({
  dialog: $("books-window"), element, project: () => state.project,
  change: async (operation, values) => {
    state.project = await request(operation, values);
    render();
  },
  statistics: () => request("statistics", { binding: null, book: null }).catch(() => null),
  formats: () => invoke("import_books", { request: { operation: "formats" } }),
});
const manageBooks = () => action(async () => { if (await canChangeBooks()) await booksWindow.open(); });

const exportDialog = $("book-export");
const exportChoice = $("book-export-what");
let exportFormat = "docx";
const exportOptions = { chapter_titles: $("book-export-titles"), scene_marks: $("book-export-marks") };
/** Writes one volume, or everything without one, where the author says. */
async function writeBook(book) {
  const written = await invoke("export_book", { projectId: state.project.project_id, book, format: exportFormat,
    options: Object.fromEntries(Object.entries(exportOptions).map(([name, box]) => [name, box.checked])) });
  if (!written) return;
  const images = written.images ? ` · ${t("export-book-images").replace("%count%", formatNumber(written.images))}` : "";
  showEditorHint(t("export-book-done").replace("%name%", () => written.name) + images);
}
const exportBook = format => action(async () => {
  if (!state.project) { notify(t("export-book-needs-project")); return; }
  if (state.composing || !await saveDraft()) return;
  exportFormat = format;
  $("book-export-heading").textContent = t(`export-${format}-title`);
  const option = (value, label) => {
    const node = element("option", label);
    node.value = value;
    return node;
  };
  const saga = isSaga(state.project);
  $("book-export-choice").hidden = !saga;
  exportChoice.replaceChildren(...saga ? state.project.books.map(({ id, title: label }) => option(id, label)) : [], option("", t("export-book-all")));
  exportChoice.value = saga ? currentBook() : "";
  for (const [name, box] of Object.entries(exportOptions)) box.checked = localStorage.getItem(`plume.export.${name}`) !== "false";
  exportDialog.showModal();
});
$("book-export-cancel").addEventListener("click", () => exportDialog.close());
exportDialog.querySelector("form").addEventListener("submit", event => {
  event.preventDefault();
  exportDialog.close();
  for (const [name, box] of Object.entries(exportOptions)) localStorage.setItem(`plume.export.${name}`, box.checked);
  void action(() => writeBook(exportChoice.value || null));
});

const booksImport = createBooksImport({
  dialog: $("books-import"), element, invoke,
  imported: workspace => action(async () => {
    const before = Math.max(state.project.books.length, 1);
    state.project = workspace;
    // The file of the open chapter may have moved with its book.
    if (chapterId()) await showChapter(chapterId(), state.editScene);
    else render();
    refreshBookStatistics(true);
    booksWindow.close();
    showEditorHint(t("books-import-done").replace("%count%", formatNumber(workspace.books.length - before)));
  }),
});
const bookFileImport = createBookFileImport({
  dialog: $("book-file-import"), element, invoke,
  imported: (workspace, book) => action(async () => {
    const before = new Set(state.project.chapters.map(({ document_id }) => document_id));
    const added = chaptersOf(workspace, book).filter(({ document_id }) => !before.has(document_id));
    state.project = workspace;
    // The volume opens at the first chapter that came in.
    if (added.length) lastChapters.set(book, added[0].document_id);
    await enterBook(book);
    refreshBookStatistics(true);
    $("chapter-tree").querySelector('[aria-current="page"]')?.scrollIntoView({ block: "nearest" });
    showEditorHint(t("book-file-done").replace("%count%", formatNumber(added.length)));
  }),
});
async function reviewChapters(preview, book) {
  const hasNewChapters = preview.chapters.some((chapter) => chapter.disposition !== "already_imported");
  const content = importPreviewContent(preview);
  if (isSaga(state.project)) content.prepend(element("p", `${t("volume")} : ${bookTitle(book)}`));
  const accept = await confirmAction(t("import-chapters"), content, t(hasNewChapters ? "books-import-submit" : "close"));
  const selected = await request("finish_import", { preview_sha256: preview.preview_sha256, accept });
  if (!accept) return;
  state.project = selected;
  booksWindow.close();
  const [first] = chaptersOf(selected, book);
  if (!state.chapter && first) await showChapter(first.document_id);
  render();
}
/** Takes in what the author picks or drops, whatever it is: the backend tells what it holds. */
const importAny = values => action(async () => {
  if (!await canChangeBooks()) return;
  const { project } = state;
  const book = currentBook();
  try {
    const found = await invoke("import_books", { request: { project_id: project.project_id, book, ...values } });
    if (found?.kind === "books") booksImport.open(project, found.plan);
    else if (found?.kind === "file") bookFileImport.open(project, found.file, book);
    else if (found) await reviewChapters(found.preview, book);
  } catch (error) {
    // A notice would stay behind the window.
    if (!booksWindow.fail(error)) throw error;
  }
});
const importFiles = () => importAny({ operation: "choose", folders: false });
$("add-book").addEventListener("click", newBook);
$("import-any-files").addEventListener("click", importFiles);
$("import-any-folders").addEventListener("click", () => importAny({ operation: "choose", folders: true }));
/** Whether something dropped now can be taken in. */
const canDrop = () => Boolean(state.project) && !state.busy && !document.querySelector("dialog[open]:not(#books-window)");
function showDropHint(isOver) {
  const hint = $("drop-hint");
  if (hint.matches(":popover-open") !== (isOver && canDrop())) hint.togglePopover();
}

const manuscriptSettings = $("manuscript-settings");
const manuscriptName = $("manuscript-name");
const manuscriptLanguage = $("manuscript-language");
const manuscriptSettingsError = $("manuscript-settings-error");
let expectedManuscriptSettings, selectedSource;

function showManuscriptLanguage() {
  manuscriptLanguage.textContent = languageName(selectedSource);
  $("manuscript-language-note").hidden = selectedSource === expectedManuscriptSettings.source_locale;
}

const openManuscriptSettings = () => action(async () => {
  if (!state.project) { notify(t("manuscript-settings-no-project")); return; }
  const { name, source_locale } = await request("workspace");
  expectedManuscriptSettings = { name, source_locale };
  manuscriptName.value = name;
  selectedSource = source_locale;
  manuscriptSettingsError.hidden = true;
  showManuscriptLanguage();
  manuscriptSettings.showModal();
});

$("cancel-manuscript-settings").addEventListener("click", () => manuscriptSettings.close());
manuscriptSettings.addEventListener("cancel", event => { if (state.busy) event.preventDefault(); });
manuscriptLanguage.addEventListener("click", async () => {
  const selected = await pickLanguage({ current: selectedSource, editSource: true });
  if (selected) {
    selectedSource = selected;
    showManuscriptLanguage();
  }
});
manuscriptSettings.querySelector("form").addEventListener("submit", event => {
  event.preventDefault();
  void action(async () => {
    manuscriptSettingsError.hidden = true;
    const name = manuscriptName.value === expectedManuscriptSettings.name ? manuscriptName.value : manuscriptName.value.trim();
    if (!name) {
      manuscriptSettingsError.textContent = t("manuscript-name-required");
      manuscriptSettingsError.hidden = false;
      manuscriptName.focus();
      return;
    }
    const languageChanged = selectedSource !== expectedManuscriptSettings.source_locale;
    if (!languageChanged && name === expectedManuscriptSettings.name) { manuscriptSettings.close(); return; }
    const previousSource = state.project.source_locale;
    const fields = [...manuscriptSettings.querySelectorAll("input, button")];
    fields.forEach(field => { field.disabled = true; });
    try {
      if (selectedSource !== previousSource && !await translation.canLeave()) return;
      state.project = await request("update_manuscript_settings", {
        expected: expectedManuscriptSettings, settings: { name, source_locale: selectedSource },
      });
    } catch (error) {
      manuscriptSettingsError.textContent = String(error?.message ?? error);
      manuscriptSettingsError.hidden = false;
      return;
    } finally {
      fields.forEach(field => { field.disabled = false; });
    }
    manuscriptSettings.close();
    renderManuscriptSettings();
    if (state.project.source_locale !== previousSource) {
      translation.reset();
      if (state.view === "translation") await translation.enter(state.project, chapterId());
    }
  });
});

const chapterDialog = $("chapter-create");
const chapterName = $("chapter-create-name");
const chapterError = $("chapter-create-error");
const chapterBook = $("chapter-create-book");
let pendingChapter;
function proposeChapterName() {
  const chapters = chaptersOf(state.project, chapterBook.value || null);
  const names = new Set(chapters.map(({ file_name }) => shortName(file_name).toLowerCase()));
  let number = chapters.length + 1;
  while (names.has(`${t("chapter").toLowerCase()} ${number}.md`)) number += 1;
  chapterName.value = `${t("chapter")} ${number}`;
}
chapterBook.addEventListener("change", proposeChapterName);
const newChapter = () => action(async () => {
  if (!state.project) { notify(t("chapter-needs-project")); return; }
  if (state.composing || !await saveDraft() || !await translation.canLeave()) return;
  $("chapter-create-in").hidden = !isSaga(state.project);
  chapterBook.replaceChildren(...(state.project.books ?? []).map(book => new Option(book.title, book.id)));
  chapterBook.value = currentBook() ?? "";
  proposeChapterName();
  chapterError.hidden = true;
  pendingChapter = null;
  chapterDialog.showModal();
  chapterName.select();
});

/** Opens a chapter that was just made. */
async function showNewChapter(chapter, close = () => {}) {
  state.project = await request("workspace");
  if (state.view === "notebook" && !await carnet.leave()) { close(); return; }
  if (state.view === "translation") translation.discard();
  state.view = "manuscript";
  state.sceneId = null;
  state.workflow = null;
  state.workflows = [];
  rememberChapter();
  state.pickedBook = null;
  setChapter(chapter);
  renderWorkspace();
  refreshBookStatistics();
  render();
  close();
  showEditorMode("write");
}

chapterDialog.querySelector("form").addEventListener("submit", event => {
  event.preventDefault();
  return action(async () => {
    const name = chapterName.value.trim();
    const file_name = /\.md$/i.test(name) ? name : `${name}.md`;
    chapterError.hidden = true;
    $("chapter-create-submit").disabled = true;
    $("chapter-create-cancel").disabled = true;
    chapterName.readOnly = true;
    chapterBook.disabled = true;
    try {
      if (!name || !file_name.slice(0, -3).trim()) throw new Error(t("chapter-title-required"));
      const book = chapterBook.value || null;
      if (pendingChapter?.file_name !== file_name || pendingChapter.book !== book) {
        pendingChapter = { book, file_name, document_id: crypto.randomUUID() };
      }
      await showNewChapter(await request("create_chapter", pendingChapter), () => chapterDialog.close());
    } catch (error) {
      chapterError.textContent = String(error?.message ?? error);
      chapterError.hidden = false;
      chapterName.focus();
    } finally {
      $("chapter-create-submit").disabled = false;
      $("chapter-create-cancel").disabled = false;
      chapterName.readOnly = false;
      chapterBook.disabled = false;
    }
  });
});
chapterDialog.addEventListener("cancel", event => { if (state.busy) event.preventDefault(); });
$("chapter-create-cancel").addEventListener("click", () => chapterDialog.close());

const sceneDialog = $("scene-create");
const sceneForm = sceneDialog.querySelector("form");
let pendingScene;
const newScene = (documentId = chapterId(), after = undefined) => action(async () => {
  if (!documentId || state.view !== "manuscript") {
    notify(t("scene-needs-chapter"));
    return;
  }
  if (state.composing || !await saveDraft()) return;
  if (documentId !== chapterId()) await showChapter(documentId);
  if (!state.chapter.layout_resolved) {
    notify(t("scene-needs-boundaries"));
    return;
  }
  const after_scene_id = (after === undefined ? state.editScene : after) ?? state.chapter.scenes.at(-1)?.id ?? null;
  const index = state.chapter.scenes.findIndex(item => item.id === after_scene_id);
  const blank = state.chapter.scenes.length === 1 && state.chapter.scenes[0].blocks.length === 0;
  const ordinal = blank ? 1 : index + 2;
  pendingScene = { binding: state.chapter.binding, after_scene_id, ordinal };
  sceneForm.reset();
  $("scene-create-error").hidden = true;
  $("scene-create-placement").textContent = blank ? `${t("first-scene")} · ${title(state.chapter.file_name)}`
    : index >= 0 ? `${t("insert-after")} ${sceneTitle(state.chapter.scenes[index], index + 1)} · ${title(state.chapter.file_name)}` : title(state.chapter.file_name);
  sceneDialog.showModal();
});

/** Shows a scene that was just made, at its place in the chapter. */
async function showNewScene({ chapter, scene_id }, close = () => {}) {
  state.project.chapters.find(entry => entry.document_id === chapter.binding.document_id).scene_count = chapter.scenes.length;
  state.workflow = null;
  state.workflows = [];
  const isAlone = state.editScene && chapter.scenes.length > 1;
  setChapter(chapter, isAlone ? scene_id : null);
  render();
  close();
  showEditorMode("write");
  if (isAlone) manuscript.setSelectionRange(manuscript.textLength, manuscript.textLength);
  else goToScene(scene_id, true);
  await readWorkflows();
}

sceneForm.addEventListener("submit", event => {
  event.preventDefault();
  return action(async () => {
    const heading = $("scene-create-heading").value.trim();
    const body = $("scene-create-text").value;
    const markdown = heading ? `## ${heading}${body.trim() ? `\n\n${body}` : ""}` : body.trim() ? body : `## ${sceneTitle(null, pendingScene.ordinal)}`;
    const controls = [...sceneForm.elements];
    controls.forEach(control => { control.disabled = true; });
    const error = $("scene-create-error");
    error.hidden = true;
    try {
      if (pendingScene.markdown !== markdown) {
        const { binding, after_scene_id } = pendingScene;
        pendingScene.proposal = await request("prepare_scene_creation", { binding, after_scene_id, markdown });
        pendingScene.markdown = markdown;
      }
      await showNewScene(await request("apply_scene_creation", { proposal: pendingScene.proposal }), () => sceneDialog.close());
    } catch (reason) {
      if (!sceneDialog.open) throw reason;
      error.textContent = String(reason?.message ?? reason);
      error.hidden = false;
    } finally { controls.forEach(control => { control.disabled = false; }); }
  });
});
sceneDialog.addEventListener("cancel", event => { if (state.busy) event.preventDefault(); });
$("cancel-scene").addEventListener("click", () => sceneDialog.close());

const renameDialog = $("rename-item");
const renameForm = renameDialog.querySelector("form");
const renameInput = $("rename-item-name");
const printedTitle = $("rename-item-printed-title");
let renameTarget;

const openRename = (documentId = chapterId(), sceneId = null) => action(async () => {
  if (!documentId || state.view !== "manuscript" || state.composing || !await saveDraft()) return;
  const chapter = documentId === chapterId() ? state.chapter : await request("chapter", { document_id: documentId });
  const position = chapter.scenes.findIndex(item => item.id === sceneId);
  if (sceneId && position === -1) return;
  const target = chapter.scenes[position];
  renameTarget = { chapter, target };
  renameInput.required = !target;
  renameInput.value = target ? target.title ?? "" : shortName(chapter.file_name).replace(/\.md$/i, "");
  renameInput.placeholder = target ? sceneTitle(target, position + 1) : "";
  $("rename-item-title").textContent = t(target ? "rename-scene" : "rename-chapter");
  $("rename-item-label").textContent = t(target ? "scene-title" : "chapter-title");
  $("rename-item-hint").hidden = !target;
  const printed = target ? null : chapterTitle(chapter.text);
  printedTitle.value = printed?.text ?? "";
  $("rename-item-printed").hidden = !printed;
  $("rename-item-error").hidden = true;
  renameDialog.showModal();
  renameInput.select();
});

/** Shows a chapter whose text was changed as a whole, at a scene if it is still there. */
async function showChanged(updated, editScene) {
  const { document_id } = updated.binding;
  const open = document_id === chapterId();
  const summary = state.project.chapters.find(item => item.document_id === document_id);
  if (summary) summary.scene_count = updated.scenes.length;
  if (open) {
    state.workflow = null;
    state.workflows = [];
    setChapter(updated, editScene);
  }
  refreshBookStatistics(true);
  render();
  if (open) await readWorkflows();
}

const versionsWindow = createVersionsWindow({
  dialog: $("chapter-versions"), element, request, copy: text => navigator.clipboard.writeText(text),
  restore: async (chapter, version) => {
    const updated = await request("restore_version", { binding: chapter.binding, revision_id: version.revision_id });
    await showChanged(updated, state.editScene);
    notice.show(t("versions-restored", { date: replyTime(version.recorded_at_unix_ms) }), null, true);
  },
});
const openVersions = (documentId = chapterId()) => action(async () => {
  if (!documentId || state.view !== "manuscript" || state.composing || !await saveDraft()) return;
  const chapter = documentId === chapterId() ? state.chapter : await request("chapter", { document_id: documentId });
  await versionsWindow.open(chapter, title(chapter.file_name));
});

/** Copies the whole chapter as it is on screen, also what is not saved yet. */
const copyChapter = documentId => action(async () => {
  const text = documentId === chapterId() ? draftChapterText(state.chapter, state.editScene, state.raw)
    : (await request("chapter", { document_id: documentId })).text;
  await navigator.clipboard.writeText(editorText(text));
  showEditorHint(t("chapter-copied"));
});

const deleteManuscriptItem = (documentId, sceneId) => action(async () => {
  if (!await saveDraft()) return;
  const chapter = documentId === chapterId() ? state.chapter : await request("chapter", { document_id: documentId });
  const sceneIndex = chapter.scenes.findIndex(item => item.id === sceneId);
  if (sceneId && (sceneIndex < 0 || !chapter.layout_resolved)) return;
  const chapterName = title(chapter.file_name);
  const name = sceneId ? `${chapterName} / ${sceneTitle(chapter.scenes[sceneIndex], sceneIndex + 1)}` : chapterName;
  const content = element("div");
  const target = element("p");
  target.append(element("strong", name));
  content.append(target, element("p", t(sceneId ? "delete-scene-description" : "delete-chapter-description")));
  if (!await confirmAction(t(sceneId ? "delete-scene-title" : "delete-chapter-title"), content, t("delete"))) return;

  if (sceneId) {
    const updated = await request("remove_scene", { binding: chapter.binding, scene_id: sceneId });
    const neighbor = updated.scenes[sceneIndex] ?? updated.scenes.at(-1);
    // A chapter with one scene left has no line that leads back from it.
    const isAlone = state.editScene && updated.scenes.length > 1;
    await showChanged(updated, !isAlone ? null : state.editScene === sceneId ? neighbor.id : state.editScene);
    if (!isAlone && neighbor && chapterId() === documentId) goToScene(neighbor.id);
    return;
  }

  const { book } = state.project.chapters.find(item => item.document_id === documentId) ?? {};
  const index = chaptersOf(state.project, book).findIndex(item => item.document_id === documentId);
  state.project = await request("archive_chapter", { binding: chapter.binding, file_name: chapter.file_name });
  if (chapterId() === documentId) {
    state.sceneId = null;
    state.workflow = null;
    state.workflows = [];
    setChapter(null);
    render();
    const kept = chaptersOf(state.project, book);
    const neighbor = kept[index] ?? kept.at(-1) ?? state.project.chapters[0];
    if (neighbor) await showChapter(neighbor.document_id);
  } else render();
});

renameForm.addEventListener("submit", event => {
  event.preventDefault();
  void action(async () => {
    const { target } = renameTarget;
    let { chapter } = renameTarget;
    const name = renameInput.value.trim();
    const error = $("rename-item-error");
    const controls = [...renameForm.elements];
    controls.forEach(control => { control.disabled = true; });
    error.hidden = true;
    try {
      if (!target && (!name || /^\.md$/i.test(name))) throw new Error(t("chapter-title-required"));
      const { file_name } = chapter;
      const own = target ? null : chapterTitle(chapter.text);
      const next = printedTitle.value.trim();
      if (own && next !== own.text) {
        // A name that is refused must not save the title a second time.
        renameTarget.chapter = chapter = await request("save", { binding: chapter.binding, scene_id: null, text: withTitle(chapter.text, next) });
        if (chapterId() === chapter.binding.document_id) setChapter(chapter, state.editScene);
      }
      const { binding } = chapter;
      const renamed = target ? await request("rename_scene", {
        binding, scene_id: target.id, previous: target.title, title: name || null,
      }) : await request("rename_chapter", {
        binding, previous: file_name, file_name: /\.md$/i.test(name) ? name : `${name}.md`,
      });
      const summary = state.project.chapters.find(item => item.document_id === binding.document_id);
      if (summary) summary.file_name = renamed.file_name;
      if (chapterId() === binding.document_id) {
        if (state.chapter.binding.revision_id === renamed.binding.revision_id) state.chapter = renamed;
        else setChapter(renamed, state.editScene);
      }
      renameDialog.close();
      render();
      const group = $("chapter-tree").querySelector(`[data-document-id="${binding.document_id}"]`);
      const renamedButton = target ? $("scene-rail").querySelector(`[data-scene-id="${target.id}"]`) : group?.querySelector(".chapter-button");
      setTimeout(() => renamedButton?.focus(), 0);
    } catch (reason) {
      error.textContent = String(reason?.message ?? reason);
      error.hidden = false;
    } finally { controls.forEach(control => { control.disabled = false; }); }
  });
});
renameDialog.addEventListener("cancel", event => { if (state.busy) event.preventDefault(); });
renameForm.querySelector("[type=button]").addEventListener("click", () => renameDialog.close());

const manuscriptStatistics = createStatistics({
  element, request, title, place, sceneTitle,
  openScene(documentId, sceneId) {
    void action(async () => {
      if (!await saveDraft() || !await translation.canLeave()) return;
      if (state.view === "translation") translation.discard();
      state.view = "manuscript";
      await showChapter(documentId, sceneId);
      renderWorkspace();
      $("chapter-tree").querySelector('[aria-current="location"]')?.scrollIntoView({ block: "nearest" });
      (state.editorMode === "preview" ? preview : manuscript).focus({ preventScroll: true });
    });
  },
});
const openStatistics = (documentId = chapterId(), sceneId = state.editScene, book = currentBook()) => action(async () => {
  if (!state.project) { notify(t("statistics-open-project")); return; }
  if (state.composing || !await saveDraft()) return;
  const counts = await request("statistics", { book, binding: null });
  if (book === currentBook()) {
    bookVersion += 1;
    chapterUpdates = undefined;
    useBookStatistics(counts);
  }
  manuscriptStatistics.open(state.project, counts, documentId, sceneId, book);
});

for (const id of ["book-menu", "chapter-add", "page-width"]) $(id).addEventListener("click", event => contextMenu.openFrom(event.currentTarget));
$("open-statistics").addEventListener("click", () => openStatistics(null, null));
$("word-count").addEventListener("click", () => openStatistics());
$("empty-action").addEventListener("click", () => state.project ? newChapter() : newProject());
$("empty-alternative").addEventListener("click", () => state.project ? importFiles() : openProject());
$("welcome-settings").addEventListener("click", () => dispatchMenu("settings"));
$("open-settings").addEventListener("click", () => dispatchMenu("settings"));
$("welcome-about").addEventListener("click", () => dispatchMenu("about-plume"));
$("about-licences").addEventListener("click", () => action(() => invoke("open_licences")));
$("about-update").addEventListener("click", () => { $("about-plume").close(); dispatchMenu("check-updates"); });
$("about-problem").addEventListener("click", () => { $("about-plume").close(); void problemReport.open(); });

const sameBinding = (left, right) => left?.document_id === right?.document_id
  && left?.revision_id === right?.revision_id && left?.revision_sha256 === right?.revision_sha256;
const diskCanUpdate = () => state.project && !state.busy && !state.saving && !state.composing
  && !gitComparison.active() && !document.querySelector("dialog:modal");

function displayDiskChapter(next) {
  const previous = state.chapter;
  const sceneId = state.editScene;
  const sameChapter = next?.binding.document_id === previous?.binding.document_id;
  const sameScope = sameChapter && (!sceneId || next?.scenes.some(scene => scene.id === sceneId));
  const before = manuscript.value;
  const selection = [manuscript.selectionStart, manuscript.selectionEnd, manuscript.selectionDirection];
  const bookmark = previewScroll.bookmark();
  const [sourceTop, previewTop] = [manuscript.scrollTop, preview.scrollTop];
  clearTimeout(state.timer);
  if (!sameChapter) state.sceneId = null;
  state.workflow = null;
  state.workflows = [];
  const placed = state.cursorPlaced;
  setChapter(next, sameScope ? sceneId : null, sameScope);
  state.cursorPlaced = sameScope && placed;
  render();
  if (sameScope) {
    const move = movedOffsets(before, manuscript.value);
    manuscript.setSelectionRange(move(selection[0]), move(selection[1]), selection[2]);
    if (bookmark !== undefined) previewScroll.restore(move(bookmark));
    else {
      manuscript.scrollTop = sourceTop;
      if (!preview.hidden) preview.scrollTop = previewTop;
    }
  }
  void readWorkflows().catch(notify);
}

function setDiskState(next) {
  const paused = state.disk;
  state.disk = next;
  diagnostics.sync();
  if (next) clearTimeout(state.timer);
  if (paused && !next && dirty()) scheduleSave();
  if (next || paused) renderStatus();
}

async function pollDisk() {
  if (!diskCanUpdate()) return;
  const { project, chapter, editScene } = state;
  const unchanged = () => diskCanUpdate() && state.project === project && state.chapter === chapter && state.editScene === editScene;
  const observedId = chapterId() ?? project.chapters[0]?.document_id ?? null;
  const report = await request("watch_disk", { known_generation: state.diskGeneration, document_id: observedId });
  if (!unchanged() || !report) return;
  const workspace = report.workspace ?? project;
  const current = workspace.chapters.find(entry => entry.document_id === chapter?.binding.document_id);
  const changed = chapter && (!current || current.revision_id !== chapter.binding.revision_id);
  const unavailable = report.unavailable && workspace.chapters.some(entry => entry.document_id === observedId);
  let replacement = null;
  if (current && changed && !unavailable) {
    const cached = state.disk?.chapter;
    replacement = dirty() && cached?.binding.revision_id === current.revision_id && cached.file_name === current.file_name
      ? cached : await request("chapter", { document_id: current.document_id });
  } else if (!unavailable && (!chapter || (!current && !dirty()))) {
    // An empty book stays open. A chapter that is gone leaves its place to another one.
    const next = chaptersOf(workspace, currentBook())[0] ?? (chapter && workspace.chapters[0]);
    if (next) replacement = await request("chapter", { document_id: next.document_id });
  }
  if (!unchanged()) return;
  state.diskGeneration = report.generation;
  state.project = workspace;
  if (unavailable) {
    setDiskState({ unavailable: true });
    if (report.workspace) renderTree();
  } else if (changed && dirty()) {
    setDiskState({ chapter: current ? replacement : null });
    if (report.workspace) renderTree();
  } else if (changed || (!chapter && replacement)) displayDiskChapter(replacement);
  else {
    setDiskState(null);
    if (current && chapter.file_name !== current.file_name) state.chapter = { ...chapter, file_name: current.file_name };
    if (report.workspace) { renderTree(); renderEditor(); }
  }
  if (report.workspace) refreshBookStatistics(true);
}

function watchDisk() {
  // An in-flight save, a modal or a second external write can invalidate this sample.
  // The next poll starts from the last generation accepted by the editor.
  void pollDisk().catch(() => {}).finally(() => setTimeout(watchDisk, 600));
}

const diskComparison = $("disk-comparison");
const diskError = $("disk-comparison-error");
const diskScopeExists = chapter => Boolean(chapter && (!state.editScene ||
  (chapter.layout_resolved && chapter.scenes.some(scene => scene.id === state.editScene))));

$("compare-disk").addEventListener("click", () => {
  if (!state.disk || state.disk.unavailable || !dirty() || state.saving || state.composing) return;
  const next = state.disk.chapter;
  const sameScope = diskScopeExists(next);
  const scope = !next ? "disk-scope-removed" : !sameScope ? "disk-scope-scene-missing"
    : state.editScene ? "disk-scope-scene" : "disk-scope-chapter";
  $("disk-comparison-scope").textContent = t(scope);
  $("disk-version-label").textContent = t(next ? "disk-current-version" : "disk-file-removed");
  $("disk-reload").textContent = t(next ? "disk-reload" : "disk-leave-chapter");
  $("disk-keep").hidden = !sameScope;
  diskError.hidden = true;
  const diff = $("disk-comparison-diff");
  drawTextDiff(diff, element, state.raw, sameScope ? editingText(next, state.editScene) : "");
  diskComparison.showModal();
  diff.scrollTop = 0;
});
$("disk-comparison-close").addEventListener("click", () => { if (!state.busy) diskComparison.close(); });
diskComparison.addEventListener("cancel", event => { if (state.busy) event.preventDefault(); });
$("disk-copy-draft").addEventListener("click", () => {
  const copy = $("disk-draft-copy");
  copy.value = editorText(state.raw);
  copy.select();
  if (document.execCommand("copy")) showEditorHint(t("disk-copied-draft"));
  $("disk-copy-draft").focus();
});

const resolveDiskConflict = useDraft => action(async () => {
  const reviewed = state.disk?.chapter;
  const controls = [...diskComparison.querySelectorAll("button")];
  controls.forEach(control => { control.disabled = true; });
  diskError.hidden = true;
  try {
    let next = null;
    if (reviewed) {
      next = await request("chapter", { document_id: reviewed.binding.document_id });
      if (!sameBinding(next.binding, reviewed.binding)) throw new Error(t("disk-review-again"));
      if (useDraft) {
        if (!diskScopeExists(next)) throw new Error(t("disk-review-again"));
        next = await request("save", { binding: next.binding, scene_id: state.editScene, text: state.raw });
      }
    } else {
      const workspace = await request("workspace");
      if (workspace.chapters.some(chapter => chapter.document_id === chapterId())) throw new Error(t("disk-review-again"));
      if (workspace.chapters.length) next = await request("chapter", { document_id: workspace.chapters[0].document_id });
      state.project = workspace;
    }
    diskComparison.close();
    displayDiskChapter(next);
  } catch (error) {
    diskError.textContent = String(error?.message ?? error);
    diskError.hidden = false;
  } finally {
    controls.forEach(control => { control.disabled = false; });
  }
});
$("disk-reload").addEventListener("click", () => resolveDiskConflict(false));
$("disk-keep").addEventListener("click", () => resolveDiskConflict(true));

function toggleInspector() {
  if (!assisted() || state.view !== "manuscript" || !state.chapter) return;
  const bookmark = previewScroll.bookmark();
  state.inspectorOpen = state.editorialReviewOpen || state.diagnosticsOpen || state.notebookOpen || state.focusMode || !state.inspectorOpen;
  state.editorialReviewOpen = state.notebookOpen = false;
  state.diagnosticsOpen = false;
  state.focusMode = false;
  renderManuscriptLayout();
  previewScroll.restore(bookmark);
}
function toggleFocus() {
  if (state.view === "notebook") { carnet.toggleFocus(); renderWorkspaceChrome(); return; }
  if (state.view !== "manuscript" || !state.chapter) return;
  const bookmark = previewScroll.bookmark();
  state.focusMode = !state.focusMode;
  renderManuscriptLayout();
  previewScroll.restore(bookmark);
  (rewrite.reviewing() ? $("rewrite-inline") : state.editorMode === "preview" ? preview : manuscript).focus({ preventScroll: true });
}
$("toggle-focus").addEventListener("click", toggleFocus);
$("find-text").addEventListener("input", () => {
  exactFindQuery = undefined;
  manuscript.setSelectionRange(findFrom, findFrom);
  renderFind("next", true);
});
manuscript.addEventListener("pointerdown", () => { foundRange = undefined; });
$("find-text").addEventListener("focus", () => {
  findFrom = manuscript.selectionStart;
  renderFind();
});
$("find-text").addEventListener("keydown", event => {
  // The focus stays here: a second Enter would replace the match in the manuscript.
  if (event.key === "Enter" && !event.isComposing) {
    event.preventDefault();
    renderFind(event.shiftKey ? "previous" : "next", true);
    findFrom = manuscript.selectionStart;
  }
});
$("find-bar").addEventListener("submit", event => { event.preventDefault(); renderFind("next"); });
$("find-previous").addEventListener("click", () => renderFind("previous"));
$("find-close").addEventListener("click", closeFind);
$("task").addEventListener("change", () => { renderSelection(); updateControls(); });
$("cancel-recovery").addEventListener("click", () => $("metered-recovery").close("cancel"));
$("assistant-plan-usage").addEventListener("click", () => void openPlanUsage(planProvider().provider));
$("preview").addEventListener("click", () => action(async () => {
  if (!assisted() || !$("budget").reportValidity() || !await saveDraft() || !scene()) return;
  const task = $("task").value;
  if (task === "proofread" && !state.blocks.size) throw new Error(t("proofread-needs-blocks"));
  const prepared = await request("prepare", { options: {
    selection: { ...state.chapter.binding, scene_id: scene().id },
    task, input_cap: Number($("budget").value), blocks: task === "proofread" ? [...state.blocks] : [],
  } });
  if (!prepared) return;
  state.workflow = prepared;
  await readWorkflows();
  renderResults();
}));
$("workflow-list").addEventListener("change", (event) => action(async () => {
  state.workflow = event.target.value ? await request("inspect", { id: event.target.value }) : null;
  renderResults();
}));
for (const tab of ["context", "review", "usage"]) $(`tab-${tab}`).addEventListener("click", () => setTab(tab));
for (const event of ["pointerdown", "input"]) {
  manuscript.addEventListener(event, () => { state.cursorPlaced = true; scenePeople.follow(); });
}
// The caret has moved by then.
for (const event of ["click", "keyup"]) manuscript.addEventListener(event, () => { bookCheck.follow(); followScene(); });
for (const pane of [manuscript, preview]) pane.addEventListener("scroll", followScene);
manuscript.addEventListener("keydown", event => {
  if (/^(?:Arrow|Home$|End$|Page)/u.test(event.key)) {
    state.cursorPlaced = true;
    scenePeople.follow();
  }
});
manuscript.addEventListener("beforeinput", event => {
  if (state.composing || event.isComposing || !/^(?:insertText|insertFromPaste|insertLineBreak|delete(?:Content|Word)(?:Backward|Forward)|deleteByCut)$/.test(event.inputType)) {
    pendingManuscriptEdit = undefined;
    return;
  }
  pendingManuscriptEdit = { source: state.raw, ...pageSelection(), type: event.inputType };
});
manuscript.addEventListener("compositionstart", () => { pendingManuscriptEdit = undefined; state.composing = true; clearTimeout(state.timer); diagnostics.sync(); });
manuscript.addEventListener("compositionend", () => { state.composing = false; stageInput(); spelling.sync(); });
manuscript.addEventListener("input", event => {
  if (!state.composing) {
    stageInput();
    spelling.input(event);
  }
});
manuscript.addEventListener("select", () => {
  if (state.editorialReviewOpen) editorialReview.updateControls();
  if (state.editorMode === "assisted") assistant.update();
  if (state.diagnosticsOpen && $("diagnostics-scope").value === "scene") diagnostics.render();
});

let selectionFrame;
document.addEventListener("selectionchange", () => {
  if (state.notebookOpen && document.activeElement === manuscript) notebook.moved();
  if (state.editorMode !== "assisted") return;
  selectionFrame ??= requestAnimationFrame(() => { selectionFrame = undefined; rewrite.followSelection(); });
});

const saveActive = () => state.view === "translation" ? action(translation.save) : state.view === "notebook" ? carnet.save()
  : state.view === "worldbuilding" && worldbuilding.isEditing() ? worldbuilding.save() : saveDraft();
/** Whether another project can take the place of this one. */
const canCloseProject = async () => await saveDraft() && await translation.canLeave() && await worldbuilding.canLeave() && await carnet.settle();
const createWindowClosing = close => createClosing({
  dialogs: () => [...document.querySelectorAll("dialog:modal")],
  busy: () => state.busy,
  // A note that is not saved already asks what becomes of it.
  confirmStop: async () => !notebook.isWriting() && confirmAction(t("close-busy-title"), t("close-busy-help"), t("close-busy")),
  canLeave: async () => await translation.canLeave() && await worldbuilding.canLeave() && await carnet.settle()
    && (await saveDraft() || await confirmAction(t("close-unsaved-title"), t("close-unsaved-help"), t("close-unsaved"))),
  close,
});
const closeWindow = createWindowClosing(() => invoke("close_editor"));
const closeActive = () => {
  // Leaving the field ends a character that is still being composed.
  if (state.composing) document.activeElement?.blur();
  return closeWindow().catch(notify);
};
const shortcuts = () => {
  const modifier = mac ? "⌘" : "Ctrl+";
  const items = [
    [t("new-project"), `${modifier}Shift+N`], [t("open-project"), `${modifier}O`],
    [t("settings"), `${modifier},`], [t("close"), `${modifier}W`],
  ];
  if (state.project) items.push(
    [t("new-chapter"), `${modifier}N`], [t("save"), `${modifier}S`],
    [t("find"), editorShortcuts.find.label], [t("note-new"), noteShortcut.label], [t("note-annotate"), annotateShortcut.label], [t("rename"), "F2"],
    ...Array.from(editorModeShortcuts, ([key, mode]) => [t(mode), `${modifier}${key}`]),
    [t("undo"), editorShortcuts.undo.label], [t("redo"), editorShortcuts.redo.label],
    [`${t("bold")} / ${t("italic")}`, `${editorShortcuts.bold.label} / ${editorShortcuts.italic.label}`],
    [t("code"), `${modifier}E`], [t("link"), `${modifier}K`],
    [t("indent-outdent"), "Tab / Shift+Tab"], [t("leave-text"), "Esc, Tab"],
    [t("next-previous"), "F3 / Shift+F3"], [t("focus-mode"), "F11"], ...(mac ? [] : [[t("main-menu"), "F10"]]),
    [t("move-chapter"), `${moveShortcuts.up.label} / ${moveShortcuts.down.label}`],
  );
  if (state.project && assisted()) {
    items.push([`${t("rewrite-chat")} / ${t("revise-passage")}`, rewriteShortcut.label], [t("insert-here"), insertionShortcut.label]);
  }
  $("shortcut-list").replaceChildren(...items.flatMap(([label, keys]) => [element("dt", label), element("dd", keys)]));
  $("shortcuts").showModal();
};

const formats = new Set(["bold", "italic", "strike", "code", "heading", "bullets", "numbered", "task-list", "quote", "code-block", "link", "image", "rule", "table"]);

const insertLinkDialog = $("insert-markdown-link");
function promptLink(editor, image) {
  if (insertLinkDialog.open) return;
  const start = editor.selectionStart;
  const end = editor.selectionEnd;
  const previous = editor.value;
  $("insert-link-title").textContent = t(image ? "image" : "link");
  $("insert-link-label").textContent = t(image ? "image-description" : "link-text");
  $("insert-link-text").value = previous.slice(start, end).replace(/\s*\n\s*/g, " ");
  $("insert-link-url").value = "";
  insertLinkDialog.returnValue = "cancel";
  insertLinkDialog.addEventListener("close", () => {
    const url = $("insert-link-url").value.trim();
    if (insertLinkDialog.returnValue !== "insert" || !url || !editor.isConnected || editor.value !== previous) return;
    applyTextEdit(editor, linkEdit(start, end, $("insert-link-text").value, url, image));
  }, { once: true });
  insertLinkDialog.showModal();
}

function formatText(kind, editor = document.activeElement) {
  if (!(editor instanceof HTMLTextAreaElement)) {
    if (document.querySelector("dialog:modal") || state.view !== "manuscript" || !state.chapter) return;
    editor = manuscript;
  }
  if (editor.readOnly || editor.disabled || (editor === manuscript && (rewrite.reviewing() || state.editorMode === "preview"))) return;
  if (kind === "link" || kind === "image") { promptLink(editor, kind === "image"); return; }
  applyTextEdit(editor, formattingEdit(editor.value, editor.selectionStart, editor.selectionEnd, kind, state.project?.scene_separator, t("column", "Column")));
}
$("format-toolbar").addEventListener("click", event => {
  const kind = event.target.closest("[data-format]")?.dataset.format;
  if (kind) formatText(kind, manuscript);
});
$("more-formats").addEventListener("change", event => {
  const kind = event.target.value;
  event.target.value = "";
  if (kind === "add-footnote") void addFootnote();
  else if (kind) formatText(kind, manuscript);
});

/** Undoes or redoes where the cursor is. In the notebook, never in the chapter behind it. */
function stepBack(command, control) {
  if ($("notebook-view").contains(control)) stepTyping(command, carnet.typedWith(control));
  else document.execCommand(command);
}
const textControl = "textarea, input:not([type]), input[type=text], input[type=search], input[type=url]";
async function clipboardEdit(control, command) {
  if (!control.isConnected || control.disabled) return;
  control.focus();
  if (command === "select-all") { control.select(); return; }
  if (command === "undo" || command === "redo") { stepBack(command, control); return; }
  if (command !== "paste") { document.execCommand(command); return; }
  const start = control.selectionStart;
  const end = control.selectionEnd;
  const previous = control.value;
  const clipboard = editorText(await invoke("read_clipboard"));
  if (clipboard && control.value === previous && control.isConnected && document.activeElement === control
    && control.selectionStart === start && control.selectionEnd === end) {
    applyTextEdit(control, { from: start, to: end, value: clipboard, start: start + clipboard.length, end: start + clipboard.length });
  }
}

const contextMenu = editContextMenu({ menu: $("editor-context-menu"), reportError: notify, enrich: spelling.commands, describe(target) {
  const command = (id, run, disabled = state.busy, shortcut = editorShortcuts[id]) => ({ label: t(id), run, disabled, shortcut });
  const recent = target.closest("[data-recent-project-id]")?.dataset.recentProjectId;
  if (recent) return [command("recent-project-forget", () => recentProjects.remove(recent))];
  const control = target.closest(textControl);
  if (control) {
    const selected = control.selectionStart < control.selectionEnd;
    const locked = control.disabled || control.readOnly || state.busy;
    const edit = (id, disabled) => command(id, () => clipboardEdit(control, id), disabled);
    const items = [edit("undo", locked), edit("redo", locked),
      edit("cut", locked || !selected), edit("copy", control.disabled || !selected),
      edit("paste", locked), edit("select-all", !control.value)];
    if (control instanceof HTMLTextAreaElement) {
      items.push(command("bold", () => formatText("bold", control), locked), command("italic", () => formatText("italic", control), locked));
    }
    if (control === manuscript) {
      items.push(command("find", openFind));
      items.push(command("note-annotate", annotate, state.busy, annotateShortcut));
      items.push(command("add-footnote", addFootnote, locked || !canEditFootnotes()));
      items.push(command("timeline-character-state", openCharacterState, locked || !state.chapter?.layout_resolved));
      if (selected) items.push(command("storyline-create", createEventFromSelection, locked || !state.chapter?.layout_resolved));
      if (selected) items.push(command("knowledge-inspect-selection",
        () => factInspector.open(state.project.project_id, true), locked || !state.chapter?.layout_resolved));
      if (assisted()) {
        items.push(selected
          ? command("revise-passage", reviseSelectedPassage, locked || !state.chapter?.layout_resolved, rewriteShortcut)
          : command("insert-here", insertHere, locked || !canInsertHere(), insertionShortcut));
      }
    }
    return items;
  }
  if (target.closest("dialog") || !state.project) return [];
  if (state.view === "notebook") {
    const folder = target.closest("[data-folder-id]")?.dataset.folderId;
    const listed = target.closest("[data-note-id]")?.dataset.noteId ?? (target.closest("#carnet-more") && carnet.current()?.id);
    return listed ? carnet.commands(listed) : folder ? carnet.folderCommands(folder) : [];
  }
  if (state.view === "worldbuilding") return worldbuilding.commands(target);
  if (state.view !== "manuscript") return [];
  const note = target.closest("[data-note-id]")?.dataset.noteId;
  if (note) return notebook.commands(note);
  if (target.closest("#book-menu")) {
    const { books } = state.project;
    return [
      ...books.map(({ id, title: label }) => ({ label, checked: id === currentBook(), run: () => pickBook(id), disabled: state.busy })),
      {},
      command("manage-books", manageBooks),
    ];
  }
  if (target.closest("#page-width")) {
    return Object.keys(pageWidths).map(width => ({ label: t(`page-width-${width}`), checked: pageWidth.current(pageKind()) === width,
      run: () => pageWidth.choose(pageKind(), width) }));
  }
  if (target.closest("#chapter-add")) {
    const open = state.chapter;
    return [
      command("new-chapter", newChapter),
      ...open ? [{
        label: t("add-scene-to").replace("%title%", () => title(open.file_name)), disabled: state.busy || !open.layout_resolved,
        // Another chapter can open while the menu is shown.
        run: () => newScene(open.binding.document_id, open.binding.document_id === chapterId() ? undefined : null),
      }] : [],
      command("import-files", importFiles),
    ];
  }
  const chapter = target.closest("[data-document-id]")?.dataset.documentId;
  const selectedScene = target.closest("[data-scene-id]")?.dataset.sceneId;
  if (selectedScene && chapter) return [
    command("rename-scene", () => openRename(chapter, selectedScene)),
    command("add-scene-after", () => newScene(chapter, selectedScene)),
    command("scene-statistics", () => openStatistics(chapter, selectedScene)),
    command("note-add", () => addNote({ kind: "scene", document_id: chapter, scene_id: selectedScene }), state.busy || !state.chapter?.layout_resolved),
    command("delete-scene", () => deleteManuscriptItem(chapter, selectedScene), state.busy || !state.chapter?.layout_resolved),
  ];
  if (chapter) return [
    command("rename-chapter", () => openRename(chapter)),
    command("new-scene", () => newScene(chapter, null)),
    command("copy-chapter", () => copyChapter(chapter)),
    command("chapter-statistics", () => openStatistics(chapter, null)),
    command("chapter-versions", () => openVersions(chapter)),
    command("note-add", () => addNote({ kind: "chapter", document_id: chapter })),
    ...["up", "down"].map(way => {
      const before = placeFor(chapter, way === "up" ? -1 : 1);
      return command(`move-chapter-${way}`, () => placeChapter(chapter, before), state.busy || before === undefined, moveShortcuts[way]);
    }),
    command("delete-chapter", () => deleteManuscriptItem(chapter)),
  ];
  if (target.closest("#chapter-library")) return [
    command("new-chapter", newChapter),
    command("import-files", importFiles),
    command("book-statistics", () => openStatistics(null, null)),
    command("note-add", () => addNote(isSaga(state.project) ? { kind: "book", book_id: currentBook() } : { kind: "book" })),
    {},
    command("manage-books", manageBooks),
  ];
  return [];
} });

async function copyStatusFilePath(event) {
  event.preventDefault();
  event.stopPropagation();
  contextMenu.close();
  if (!state.project?.manuscript_directory) return;
  try {
    await navigator.clipboard.writeText(event.currentTarget.title);
    showEditorHint(t("full-path-copied"));
  } catch (error) {
    notify(error);
  }
}

$("status-file-name").addEventListener("contextmenu", copyStatusFilePath);
$("status-file-name").addEventListener("keydown", event => {
  if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) copyStatusFilePath(event);
});

/** Puts a chapter before another one of its book, or at the end. */
async function placeChapter(id, before) {
  const { busy } = state;
  await action(async () => {
    const project = await request("move_chapter", { document_id: id, before });
    if (project.project_id === state.project?.project_id) state.project = project;
  });
  // Also after a refusal, since a dragged chapter already shows its new place.
  renderTree();
  if (busy || state.view !== "manuscript") return;
  const button = $("chapter-tree").querySelector(`[data-document-id="${id}"] .chapter-button`);
  button?.focus({ preventScroll: true });
  button?.scrollIntoView({ block: "nearest" });
}
const placeFor = (id, by) => chapterAfter(chaptersOf(state.project, currentBook()), id, by);
createChapterDrag({
  list: $("chapter-tree"), canDrag: () => !state.busy && !state.composing, drop: placeChapter, redraw: renderTree,
});
$("chapter-tree").addEventListener("keydown", event => {
  if (!event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey) {
    const rows = [...$("chapter-tree").querySelectorAll(".chapter-button")];
    const row = rowAfter(rows, event.target, event.key);
    if (!row) return;
    event.preventDefault();
    row.focus();
    return;
  }
  if (!event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || !["ArrowUp", "ArrowDown"].includes(event.key)) return;
  const id = event.target.closest(".chapter-button")?.closest("[data-document-id]").dataset.documentId;
  if (!id) return;
  event.preventDefault();
  const before = placeFor(id, event.key === "ArrowUp" ? -1 : 1);
  if (before !== undefined && !state.busy) void placeChapter(id, before);
});

function renameSelection() {
  const active = document.activeElement;
  const chapter = active?.closest("[data-document-id]")?.dataset.documentId ?? chapterId();
  const sceneId = active?.dataset.sceneId ?? (active === manuscript ? state.editScene : null);
  return openRename(chapter, sceneId);
}

const menuActions = {
  "new-project": newProject, "manage-books": manageBooks, "open-project": openProject, "new-chapter": newChapter,
  "manuscript-settings": openManuscriptSettings,
  "add-footnote": addFootnote,
  "import-chapters": importFiles, "export-docx": () => exportBook("docx"), "export-epub": () => exportBook("epub"), save: saveActive, close: closeActive, find: openFind,
  "new-scene": () => newScene(), "chapter-versions": () => openVersions(), settings: preferences.open, statistics: () => openStatistics(),
  rename: renameSelection,
  "show-write": () => showEditorMode("write"), "show-split": () => showEditorMode("split"),
  "show-preview": () => showEditorMode("preview"),
  "show-assisted": () => showEditorMode("assisted"),
  "toggle-preview": () => state.view === "notebook" ? carnet.togglePreview() : showEditorMode(state.editorMode === "preview" ? "write" : "preview"),
  "export-wiki": () => action(async () => {
    if (!state.project) { notify(t("wiki-needs-project")); return; }
    await worldbuilding.exportWiki();
  }),
  "open-manuscript-view": () => switchWorkspace("manuscript"),
  "open-notebook-view": () => switchWorkspace("notebook"),
  "open-worldbuilding-view": () => switchWorkspace("worldbuilding"),
  "open-translation-view": () => switchWorkspace("translation"),
  "open-analysis-view": async () => {
    if (!assisted()) return;
    await switchWorkspace("worldbuilding");
    if (state.view === "worldbuilding") await analysis.start(state.project.project_id);
  },
  "open-diagnostics": () => state.diagnosticsOpen && !state.focusMode
    ? $("diagnostics-close").click() : openDiagnostics(),
  "revision-diagnostics": () => openDiagnostics(!state.diagnosticsRevision),
  "open-change-impact-view": () => switchWorkspace("change-impact"),
  "new-idea": newIdea, annotate, "open-notebook": toggleNotebook, "export-notebook": exportNotebook,
  "open-people": togglePeople, inspector: toggleInspector, "focus-mode": toggleFocus, shortcuts,
  "check-updates": () => void updates.check().catch(notify),
  "about-plume": () => action(async () => {
    $("about-version-number").textContent = await tauri.app.getVersion();
    $("about-licences").hidden = !await invoke("licences_installed");
    $("about-plume").showModal();
  }),
  "insert-here": insertHere, "open-authoring": openRevision,
  "open-model-trial": openModelTrial, "open-council": openCouncil, "open-checks": () => void openChecks().catch(notify),
  "ai-change-history": () => { if (state.project) void rewrite.openHistory(); },
  "rewrite-chat": () => {
    if (!canToggleRewrite()) return;
    const passage = document.activeElement === manuscript ? selectedPassage() : null;
    rewrite.toggle(passage);
  },
  "edit-range": () => {
    if (state.view === "manuscript" && state.chapter?.layout_resolved && !rewrite.reviewing()) return editRange();
    notify(t("range-needs-chapter"));
  },
};

const welcomeCommands = new Set(["new-project", "open-project", "close", "settings", "shortcuts", "check-updates", "about-plume"]);
const commandAvailable = id => state.project || welcomeCommands.has(id);

function dispatchMenu(id) {
  // Also while Plume is busy: that can be the problem.
  if (id === "report-problem") { void problemReport.open(); return; }
  if (state.starting || state.busy || state.composing) return;
  if (formats.has(id) && (state.project || document.querySelector("dialog:modal"))) { formatText(id); return; }
  if (id === "undo" || id === "redo") {
    if (diagnosticUndo(id)) return;
    if (document.activeElement?.matches("input, textarea, [contenteditable=true]")) stepBack(id, document.activeElement);
    return;
  }
  if (document.querySelector("dialog:modal")) return;
  if (id === "rewrite-chat" || id === "insert-here") contextMenu.close(true);
  const recentPrefix = "open-recent-project:";
  if (state.project && id.startsWith(recentPrefix)) {
    void openRecentProject(id.slice(recentPrefix.length));
    return;
  }
  if (commandAvailable(id) && Object.hasOwn(menuActions, id)) {
    if (id.startsWith("show-") || ["toggle-preview", "focus-mode", "find", "open-model-trial"].includes(id)) gitComparison.close();
    void menuActions[id]();
  }
}

let tabExit;
document.addEventListener("keydown", (event) => {
  if (event.defaultPrevented || event.isComposing || state.composing) return;
  const key = event.key.toLowerCase();
  const editor = event.target;
  const dialog = document.querySelector("dialog:modal");
  if (!dialog && key === "escape" && gitComparison.close()) {
    event.preventDefault();
    return;
  }
  const step = event.altKey || !(event.ctrlKey || event.metaKey) ? null
    : key === "z" ? (event.shiftKey ? "redo" : "undo") : key === "y" && !event.shiftKey ? "redo" : null;
  if (!dialog && step && !state.busy && editor === manuscript && diagnosticUndo(step)) { event.preventDefault(); return; }
  if (!dialog && step && editor.matches?.(textControl) && $("notebook-view").contains(editor)) {
    event.preventDefault();
    stepBack(step, editor);
    return;
  }
  if (!dialog && state.diagnosticsOpen && !state.focusMode && key === "f8" && !event.ctrlKey && !event.metaKey && !event.altKey) {
    event.preventDefault();
    diagnostics.navigate(event.shiftKey ? -1 : 1);
    return;
  }
  // A message to the assistant and a note have no indents: Tab goes on to the next control.
  if (editor instanceof HTMLTextAreaElement && !["rewrite-instruction", "note-body", "carnet-chat-text"].includes(editor.id) && !editor.readOnly && !editor.disabled) {
    if (key === "tab" && !event.altKey && !event.ctrlKey && !event.metaKey) {
      const leave = tabExit === editor;
      tabExit = null;
      if (leave) return;
      event.preventDefault();
      applyTextEdit(editor, indentationEdit(editor.value, editor.selectionStart, editor.selectionEnd, preferences.current().indent_width, event.shiftKey));
      return;
    }
    if (key === "escape" && tabExit !== editor) {
      tabExit = editor;
      if (dialog) { event.preventDefault(); return; }
    } else tabExit = null;
  } else tabExit = null;
  let command;
  if (!mac && event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey &&
    (event.code === "Space" || key === " ") && canToggleRewrite()) {
    command = "rewrite-chat";
  } else if ((event.ctrlKey || event.metaKey) && event.altKey && !event.shiftKey && !event.getModifierState("AltGraph")) {
    // AltGr+N writes a letter on some keyboards, and is not this shortcut. With Option, a Mac gives
    // the sign the key writes instead of its letter.
    const letter = /^[a-z]$/u.test(key) ? key : event.code.replace(/^Key/u, "").toLowerCase();
    if (mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey) command = { n: "new-idea", m: "annotate" }[letter];
    if (key === "i" && canToggleRewrite()) command = "insert-here";
    if (mac && event.metaKey && !event.ctrlKey && key === "j" && canToggleRewrite()) command = "rewrite-chat";
  } else if ((event.ctrlKey || event.metaKey) && !event.altKey) {
    // AZERTY can present the same top-row digit with or without Shift.
    const digit = /^(?:Digit|Numpad)([1-4])$/.exec(event.code)?.[1] ?? key;
    const mode = (!event.shiftKey || digit === key) && editorModeShortcuts.get(digit);
    if (mode) {
      command = `show-${mode}`;
    } else if (event.shiftKey) {
      command = { n: "new-project", p: "toggle-preview", m: "open-diagnostics" }[key];
    } else {
      command = { n: "new-chapter", o: "open-project", s: "save", w: "close", f: "find", b: "bold", i: "italic", e: "code", k: "link", ",": "settings" }[key];
    }
  } else if (!event.altKey && !event.shiftKey) {
    command = { f1: "shortcuts", f2: "rename", f11: "focus-mode" }[key];
  }
  if (!dialog && state.project && !mainMenu.barShown() && key === "f10" && !event.altKey && !event.ctrlKey && !event.shiftKey) {
    event.preventDefault();
    void mainMenu.show();
    return;
  }
  if (dialog && !formats.has(command)) return;
  if (!dialog && command && !commandAvailable(command)) return;
  if (command) {
    event.preventDefault();
    if (!event.repeat) dispatchMenu(command);
  } else if (state.view === "manuscript" && !$("find-bar").hidden && ["escape", "f3"].includes(key)) {
    event.preventDefault();
    if (key === "escape") closeFind();
    else renderFind(event.shiftKey ? "previous" : "next");
  }
});

async function start() {
  if (!tauri) {
    state.starting = false;
    render();
    return;
  }
  await tauri.event.listen("change-impact-scan-progress", ({ payload }) => {
    if (payload.project_id === state.project?.project_id) changeImpact.scanProgress(payload);
  });
  await tauri.event.listen("model-trial-progress", ({ payload }) => backgroundActivity.progress(payload));
  await tauri.event.listen("editor-menu-action", ({ payload }) => dispatchMenu(payload));
  await tauri.event.listen("editor-close-requested", closeActive);
  await tauri.event.listen("files-over", ({ payload }) => showDropHint(payload));
  await tauri.event.listen("files-dropped", () => { if (canDrop()) void importAny({ operation: "dropped" }); });
  await mainMenu.apply();
  await invoke("editor_ready");
  await preferences.load();
  updatable = await invoke("updates_supported");
  const updated = await invoke("updated");
  const project = await request("workspace");
  if (project) await openWorkspace(project);
  else {
    const lastProject = await recentProjects.load();
    const previous = updated?.project ?? (preferences.current().reopen_last_project && lastProject);
    if (previous) {
      try { await activateRecentProject(previous); }
      catch (error) { notify(error); }
    }
  }
  state.starting = false;
  render();
  watchDisk();
  if (updated && updated.version === await tauri.app.getVersion()) {
    notice.show(t("update-done", { version: updated.version }), null, true);
  }
  if (await invoke("broke_before")) notice.show(t("problem-before"), () => problemReport.open());
}

start().catch(error => {
  state.starting = false;
  render();
  notify(error);
});
