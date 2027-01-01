import { checkTarget } from "./book-check.mjs";
import { problemRow } from "./check-report.mjs";
import { shortName } from "./books.mjs";
import { elapsedTime, formatNumber, t } from "./localization.mjs";
import { dayLabel, historyDays, historyTime, replyTime } from "./history-days.mjs";
import { fillWorkLine, researchProgress, researchSummary, tokensOf, watchRun, workMeter } from "./research-activity.mjs";
import { knowledgeValueLabel } from "./knowledge.mjs";
import { evidenceMatches } from "./stylist.mjs";
import { noNotes } from "./note-attachments.mjs";
import { passageWithin, suppliedChapters } from "./request-sources.mjs";
import { opinionCard } from "./opinion-card.mjs";
import { proposalCard, shownWhole } from "./proposal-card.mjs";
import { editorialDate, inlineEditorialReport } from "./editorial-review.mjs";
import { readingPosition, restoreReading } from "./reading-position.mjs";
import { MAX_CONFIGURATIONS, MIN_CONFIGURATIONS, nextComparisonConfiguration } from "./model-trial.mjs";

const fold = text => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().trim();

const slashCommand = /^\s*\/([a-z_-]+)(?:\s+([\s\S]*))?$/i;
const commands = new Map([
  ["review", "review"], ["create scene", "create_scene"], ["create chapter", "create_chapter"],
  ["rewrite", "edit"], ["insert", "insert"], ["ask", "ask"], ["opinion", "opinion"],
  ["discuss", "followup"], ["apply", "recommendation_edit"], ["compare", "compare"], ["compare-reviews", "compare_reviews"],
  ["diagnostics", "diagnostics"], ["knowledge", "knowledge"], ["impact", "impact"],
  ["check", "check"], ["summarize", "summarize"], ["council", "council"], ["commit", "commit"],
]);

// What a summary request names: one chapter, by number or as the open
// one, or the whole book. Anything else is not a summary request.
const summaryUnit = /^(?:(?:tout|toute|whole|entire|todo)\s+)?(?:(?:le|la|les|ce|cette|mon|this|the|my|el|los|este|mi)\s+)?(?:(chapitre|chapter|capitulo)(?:\s+(actuel|courant|ouvert|en cours|current|open|actual|abierto|\d+))?|chapitres|chapters|capitulos|livre|book|manuscrit|manuscript|libro|manuscrito)$/u;
const summaryAsk = /^(?:(?:peux tu|pourrais tu|tu peux|can you|could you|please|puedes|podrias)\s+)?(?:me\s+)?(?:resume|resumer|resumez|summari[sz]e|resumir|resumeme)(?:\s+(?:moi|me))?\s+(.+)$/u;
const plainWords = text => fold(text).replace(/[-'’]/gu, " ").replace(/[.!?\s]+$/u, "")
  .replace(/\s+(?:s il te plait|s il vous plait|please|por favor)$/u, "").replace(/\s+/gu, " ").trim();

function summaryTarget(phrase, current) {
  const words = plainWords(phrase);
  if (!words) return { chapter: null };
  const unit = summaryUnit.exec(words);
  if (!unit) return null;
  if (!unit[1]) return { chapter: null };
  return { chapter: /^\d+$/u.test(unit[2] ?? "") ? Number(unit[2]) : current };
}

/** The chapter a summary request names (null for the book), or null when the text asks for no summary. */
export function assistantSummary(text, current) {
  const command = assistantCommand(text);
  if (command) return command.intent === "summarize" ? summaryTarget(command.instruction, current) : null;
  if (text.trimStart().startsWith("/")) return null;
  const ask = summaryAsk.exec(plainWords(text));
  return ask ? summaryTarget(ask[1], current) : null;
}

export function assistantCommandHints(text, gitAvailable = false) {
  const prefix = fold(text.trimStart()).replace(/\s+/gu, " ");
  if (!prefix.startsWith("/") || /[\r\n]/u.test(text)) return [];
  // Keep the subcommand list open after "/create ", but close once an instruction starts.
  const query = prefix.slice(1) + (/\s$/u.test(text) ? " " : "");
  return [...commands.keys()].filter(command => command.startsWith(query) && (command !== "commit" || gitAvailable));
}

export function assistantCommand(text) {
  const match = slashCommand.exec(text);
  if (!match) return null;
  let name = match[1].toLowerCase();
  let instruction = match[2]?.trim() ?? "";
  if (name === "create") {
    const unit = /^(scene|chapter)\b/u.exec(fold(instruction));
    if (!unit) return null;
    name = `create ${unit[1]}`;
    instruction = instruction.replace(/^[\p{L}\p{M}]+/u, "").trimStart();
  }
  if (["rewrite", "insert", "ask", "opinion", "discuss", "apply"].includes(name) && !instruction) return null;
  if (name === "summarize" && !summaryTarget(instruction, 0)) return null;
  const intent = commands.get(name);
  return intent ? { name, instruction, intent } : null;
}

export function assistantIntent(text) {
  if (!text.trimStart().startsWith("/")) return assistantSummary(text, 0) ? "summarize" : "interpret";
  return assistantCommand(text)?.intent ?? "command_help";
}

const commandProgress = {
  review: "editorial-running", create_scene: "assistant-drafting-scene", create_chapter: "assistant-drafting-chapter",
  edit: "assistant-rewriting", insert: "assistant-drafting-insertion", ask: "assistant-answering", opinion: "assistant-judging",
  followup: "assistant-answering", recommendation_edit: "assistant-preparing-revision",
  compare: "model-trial-preparing", compare_reviews: "assistant-comparing-reviews",
  diagnostics: "assistant-checking-diagnostics", knowledge: "assistant-searching-knowledge",
  check: "draft-checking", summarize: "assistant-summarizing", council: "assistant-council-preparing",
};

export function assistantCommandProgress(text) {
  const command = assistantCommand(text);
  return t(command ? commandProgress[command.intent] ?? "rewrite-working" : "rewrite-thinking");
}

/** What the assistant is doing for an action it read from a message. */
function actionProgress(kind) {
  return t(commandProgress[{ revise: "edit", question: "ask" }[kind] ?? kind] ?? "rewrite-working");
}

/** Whether a message is about the text selected in the manuscript, as the routes below read it. */
export function aimsAtSelection(text, active, reviewAttached = false) {
  if (!active.selection) return false;
  const command = assistantCommand(text);
  // A command still being typed says nothing yet.
  if (!text.trim() || (text.trimStart().startsWith("/") && !command)) return !reviewAttached;
  const intent = assistantIntent(text);
  if (intent === "interpret") return !reviewAttached;
  if (["opinion", "council", "compare"].includes(intent)) return true;
  return ["review", "ask", "edit", "insert", "knowledge", "diagnostics"].includes(intent)
    && assistantScope(command.instruction, active)?.kind === "selection";
}

export function assistantInstruction(text) {
  return slashCommand.exec(text)?.[2]?.trim() || text;
}

export function assistantScope(text, active) {
  const phrase = fold(text);
  if (/\b(?:entire manuscript|whole (?:book|manuscript)|tout le (?:livre|manuscrit)|manuscrit entier|todo el (?:libro|manuscrito))\b/u.test(phrase)) return null;
  const chapters = [...phrase.matchAll(/\b(?:chapter|chapitre|capitulo)\s+(\d+)\b/gu)];
  if (chapters.some(([, number]) => Number(number) !== active.chapterNumber)) return null;
  const scenes = new Set([...phrase.matchAll(/\b(?:scene|escena)\s+(\d+)\b/gu)].map(([, number]) => Number(number)));
  if (scenes.size > 1) return null;
  if (scenes.size) {
    const [number] = scenes;
    const sceneId = active.scenes?.[number - 1]?.id;
    return sceneId ? { kind: "scene", scene_id: sceneId } : null;
  }
  if (/\b(?:this chapter|current chapter|ce chapitre|chapitre actuel|este capitulo)\b/u.test(phrase) || chapters.length) return { kind: "chapter" };
  if (/\b(?:this scene|current scene|cette scene|scene actuelle|esta escena)\b/u.test(phrase)) {
    return active.editScene ? { kind: "scene", scene_id: active.editScene } : null;
  }
  if (!active.selection && /\b(?:selected passage|selected text|passage selectionne|selection|pasaje seleccionado)\b/u.test(phrase)) return null;
  if (active.selection) return { kind: "selection", scene_id: active.editScene, selection_utf16: active.selection };
  if (active.editScene) return { kind: "scene", scene_id: active.editScene };
  return { kind: "chapter" };
}

/** The preset a council command names first, and the question after it. */
export function councilChoice(instruction, presets) {
  const [first = "", ...rest] = instruction.trim().split(/\s+/u);
  const preset = presets.find(name => name === first.toLowerCase());
  return preset ? { preset, instruction: rest.join(" ") } : { preset: null, instruction: instruction.trim() };
}

/** How far a council has come: completed stages out of all. */
export function councilProgress(report) {
  const done = report.stages.filter(stage => stage.status === "completed").length;
  return `${t("assistant-council-running")} ${formatNumber(done)}/${formatNumber(report.stages.length)}`;
}

/** Why a council role has no review yet, from how its last attempt ended. */
export function councilProblem(stage) {
  if (stage.status === "completed" || !stage.last_attempt || stage.last_attempt === "cancelled") return null;
  return t(stage.last_attempt === "incomplete" ? "assistant-council-truncated"
    : stage.last_attempt === "completed" ? "assistant-council-unusable" : "assistant-council-failed");
}

/** A built-in role's name in the author's language. A role the project
 * renamed keeps its own name. */
export function councilRoleName(name) {
  return t(`council-role-${name.toLowerCase().replace(/ /g, "-")}`, name);
}

/** How many passages a council card shows before "show all". */
const COUNCIL_FIRST_PASSAGES = 5;
/** Roles whose findings may become canon decisions. */
const COUNCIL_CANON_ROLES = new Set(["editorial.worldbuilding_specialist", "editorial.character_specialist"]);

/** The decision in force for each finding of a council report, by finding. */
export function councilDecisions(report) {
  return new Map((report.decisions ?? []).map(decision => [`${decision.stage_id}/${decision.finding_id}`, decision.disposition]));
}

/** What a council read and how many of its roles answered. */
export function councilCoverage(report) {
  const coverage = report.coverage;
  if (!coverage) return "";
  return `${t(`editorial-scope-${coverage.target}`)} · ${t("assistant-council-answered")} ${formatNumber(coverage.answered)}/${formatNumber(coverage.roles)}`;
}

/** Line icons on a 16 px grid. */
const ICONS = {
  passage: "M8 1.5v3M8 11.5v3M1.5 8h3M11.5 8h3M12 8a4 4 0 1 1-8 0a4 4 0 0 1 8 0",
  more: "M3.5 8h.01M8 8h.01M12.5 8h.01",
  copy: "M6 5.5h7.5v8H6zM10.5 5.5v-3H3v8h3",
  copied: "M3 8.5l3.2 3.2L13 5",
  again: "M13 8a5 5 0 1 1-1.5-3.6L13 5.9M13 2.8v3.1H9.9",
};

/** Shows a labelled button as an icon, its label kept as the tooltip. */
function asIcon(control, path, label) {
  control.innerHTML = `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="${path}"/></svg>`;
  control.setAttribute("aria-label", label);
  control.title = label;
  return control;
}

/** A short, single-line excerpt of a quoted passage. */
function excerpt(quote, length = 80) {
  const line = quote.replace(/\s+/g, " ").trim();
  return line.length > length ? `${line.slice(0, length - 1)}…` : line;
}

/** The review scope that matches what a council reviewed. */
export function councilReviewScope(report) {
  const coverage = report.coverage;
  if (!coverage) return null;
  return coverage.target === "chapter" ? { kind: "chapter" } : coverage.scene_id ? { kind: "scene", scene_id: coverage.scene_id } : null;
}

/** Where a council stands, for its card. */
export function councilState(report) {
  const state = report.complete ? "assistant-council-complete" : !report.current ? "editorial-stale"
    : report.stopped ? "assistant-council-stopped" : report.exhausted ? "assistant-council-exhausted"
    : "assistant-council-partial";
  return `${t(state)} · ${formatNumber(report.budget.calls)} ${t("assistant-council-calls")}`;
}

function evaluationPrompt({ selection, editScene }) {
  return "/review " + t(selection ? "assistant-evaluate-selection" : editScene ? "assistant-evaluate-scene" : "assistant-evaluate");
}

export function recommendationIndex(text, length) {
  const phrase = fold(text);
  const number = /\b(?:recommendation|recommandation|suggestion|piste)\s*(?:n[o°]\s*)?(\d+)\b/u.exec(phrase);
  const ordinal = [
    /\b(?:first|premier\w*|1re|1st)\b/u, /\b(?:second|deuxieme|seconde|2e|2nd)\b/u,
    /\b(?:third|troisieme|3e|3rd)\b/u, /\b(?:fourth|quatrieme|4e)\b/u,
    /\b(?:fifth|cinquieme|5e)\b/u,
  ].findIndex(pattern => pattern.test(phrase));
  const index = number ? Number(number[1]) - 1 : ordinal >= 0 ? ordinal : length === 1 ? 0 : -1;
  return index >= 0 && index < length ? index : null;
}

const editing = intent => intent === "edit" || intent === "insert";
const creating = intent => intent === "create_scene" || intent === "create_chapter";
const activeScope = scene => scene ? { kind: "scene", scene_id: scene } : { kind: "chapter" };

export function creationTitle(text) {
  const name = /\b(?:sc[eè]ne|chapter|chapitre|escena|cap[ií]tulo)(?:\s+\d+|\s+suivante?)?\s+(?:appel[ée]e?|nomm[ée]e?|intitul[ée]e?|called|named|titled)\s+(?:«\s*([^»\r\n]+)»|“([^”\r\n]+)”|"([^"\r\n]+)"|([^\r\n]+))/iu.exec(text);
  return name?.slice(1).find(Boolean)?.trim() || null;
}

export function creationTarget(text, intent, active) {
  const phrase = fold(text);
  if (intent === "create_scene") {
    const scenes = active.scenes ?? [];
    const blank = !active.chapter.text?.trim();
    const current = scenes.findIndex(scene => scene.id === active.editScene);
    const requested = /\b(?:scene|escena)\s+(\d+)\b/u.exec(phrase);
    if (requested && Number(requested[1]) !== (blank ? 1 : scenes.length + 1)) return null;
    const after = requested || current < 0 ? scenes.at(-1) : scenes[current];
    return { kind: "scene", after_scene_id: after?.id ?? null };
  }
  // In a saga, a new chapter joins the book of the open one.
  const open = active.chapters?.find(item => item.document_id === active.chapter?.binding?.document_id);
  const chapters = (active.chapters ?? []).filter(item => item.book === open?.book);
  const requested = /\b(?:chapter|chapitre|capitulo)\s+(\d+)\b/u.exec(phrase);
  if (requested && (Number(requested[1]) !== chapters.length + 1 || active.chapterNumber !== chapters.length)) return null;
  const names = new Set(chapters.map(item => shortName(item.file_name).toLowerCase()));
  let number = active.chapterNumber + 1;
  while (names.has(`${t("chapter").toLowerCase()} ${number}.md`)) number += 1;
  return { kind: "chapter", file_name: `${t("chapter")} ${number}.md` };
}
/** The name the scene list shows, or null for a scene without one. */
/** Whether a council has findings that rely on text edited elsewhere: only
 * reading everything again can settle those. */
const inDoubt = report => Boolean(report?.stages?.some(stage => stage.affected > 0 || stage.guidance?.length));
const sceneName = scene => scene?.title ?? scene?.heading ?? null;

const scenePosition = /\d|\b(?:premi|second|deux|trois|quatr|cinq|derni|suivant|preceden|debut|first|third|two|three|four|five|last|next|previous|primer|segund|tercer|cuart|quint|dos\b|tres\b|ultim|siguient|anterior|fin\b)/u;
const unitWords = new Set(["scene", "escena", "chapitre", "chapter", "capitulo"]);

/** Whether a request says which scene it means, by position or by name.
 * The model sees nothing else that could tell it. */
export function designatesScene(text, scenes = []) {
  const words = fold(text);
  if (scenePosition.test(words)) return true;
  return scenes.some(scene => {
    const name = fold(sceneName(scene) ?? "");
    return name && !unitWords.has(name) && (words.includes(name)
      || (name.match(/[\p{L}\p{N}]{4,}/gu) ?? []).some(word => !unitWords.has(word) && words.includes(word)));
  });
}

const localized = key => ({ kind: "notice", code: key.slice("assistant-".length).replaceAll("-", "_") });
const questionCategories = [
  ["style", /\b(?:style|narration|voice|voix)\b/u], ["character", /\b(?:character\w*|personnage\w*)\b/u],
  ["dialogue", /\bdialogues?\b/u], ["pacing", /\b(?:pacing|rythme|tension)\b/u],
  ["structure", /\bstructure\b/u], ["consistency", /\b(?:consistency|coherence)\b/u],
];

export function createAssistant({
  $, button, element, context, request, editorial, preview, run, stop, approve, save, summaries, councils,
  prompt, retry, enter, clear, confirm, openReviewOptions, resetEdit, clearPassage, openProposal, regenerateProposal, decideProposal, proposalSelection, copy, jump, openImpact, openDecision, prepareEdit, stageInterpretedEdit, applyCreation, notify, chapterName = () => null,
  comparison, openCommit, resetCommit, sceneChecks, notes = noNotes, progressOf = async () => null,
}) {
  const messages = $("assistant-messages");
  const scroll = messages.closest(".assistant-scroll");
  let project, conversation, activeRun, pending, attached, followup;
  let historyTab, historyRows, historyReport, historyError, historyVersion = 0, conversationScroll = 0, historyScroll = 0;
  let lastError, failed, version = 0;
  // The rewrite being generated, and the action being carried out from a message.
  let edit, following;
  /** An answer came while the conversation was out of sight. */
  let unread = false;
  // What was open when each request was read, so it is carried out there
  // even if the author opens another chapter meanwhile.
  const origins = new Map();
  let workingSince, clock;
  /** What the runs of the task under way have used, once each is over. */
  let used = null;
  let draftComparison;
  const comparisons = new Map();
  const comparisonErrors = new Map();
  const reports = new Map();
  const creationDrafts = new Map();
  // What each proposal changes, by its fingerprint and decision (null while
  // loading or when it cannot be read).
  const proposalChanges = new Map();
  const decidingCreations = new Set();
  // What each draft contradicts in the story bible, by its fingerprint. Kept while the project is open.
  const draftChecks = new Map();
  // The scenes of the book compared with the story bible, each after the turn it followed.
  /** Where the card of the checks stands: a conversation, and how many of its turns come before. */
  let checkPlace;
  const discussions = new Map();
  const disclosures = new Map();
  const unavailableReports = new Set();
  // Council reports by plan fingerprint (null when unreadable), and role names.
  const councilReports = new Map();
  const roleNames = new Map();
  const transcriptChecks = [];
  const historyChecks = [];
  // Days the author opened or closed in the history, by tab and day.
  const openDays = new Map();
  /** A version of an opinion is on its way to its preview. */
  let preparing = false;
  const busy = () => {
    const active = context();
    return Boolean(pending || active.editingBusy || active.busy);
  };
  const reportKey = (id, compareTo) => compareTo ? `${id}/${compareTo}` : id;
  const turns = () => conversation?.turns ?? [];
  const lastReview = () => attached ?? turns().findLast(turn => ["review", "discussion"].includes(turn.reply.kind))?.reply.review;

  /** The question the last reply asked, still waiting for the author's
   * answer, with the request it is about. */
  /** Whether `source` is still the saved text, in the open chapter or not. */
  function stillCurrent(active, source) {
    if (!source) return false;
    return active.chapter?.binding.document_id === source.document_id ? evidenceMatches(active.chapter, source)
      : Boolean(active.chapters?.some(item => item.document_id === source.document_id && item.revision_id === source.revision_id));
  }

  /** The editor as a request saw it once the author has opened something
   * else, or as it is now. */
  function viewFor(turn, active = context()) {
    const origin = origins.get(turn.id);
    if (!origin || origin.projectId !== active.projectId || !turn.source) return active;
    // In the same chapter, another text or an unsaved one is a real change.
    // Elsewhere the host checks that the text asked about is still current.
    if (active.chapter?.binding.document_id === turn.source.document_id && (active.dirty
        || !evidenceMatches(active.chapter, turn.source) || (active.editScene ?? null) === (origin.editScene ?? null))) return active;
    return { ...origin, chapters: active.chapters, dirty: false, left: true };
  }

  function openQuestion() {
    const turn = turns().at(-1);
    const reply = turn?.reply;
    const clarify = reply?.kind === "action" ? reply.action.kind === "clarify" : reply?.kind === "notice" && reply.code === "clarify";
    if (!clarify) return null;
    return { request: reply.request ?? turn.text, question: reply.action?.question || t("assistant-clarify"), scope: reply.scope, source: turn.source };
  }

  /** The latest opinion on a version of the open passage, up to the turn
   * `until`, so the next message goes on with it. */
  function lastOpinion(scope, active, until) {
    const place = until ? turns().findIndex(turn => turn.id === until) : turns().length;
    const turn = turns().slice(0, place).findLast(({ reply }) => reply.kind === "opinion");
    if (!turn || active.dirty || !turn.source || !evidenceMatches(active.chapter, turn.source)) return null;
    const { scene_id, selection_utf16: range } = turn.reply.scope;
    if ((scene_id ?? null) !== (scope?.scene_id ?? active.editScene ?? null)) return null;
    if (!scope) return turn;
    const own = scope.selection_utf16;
    return own && own.start === range.start && own.end === range.end ? turn : null;
  }

  function reset() {
    version += 1;
    project = context().projectId;
    conversation = attached = followup = pending = activeRun = edit = following = lastError = failed = undefined;
    unread = false;
    draftComparison = undefined;
    comparisons.clear();
    comparisonErrors.clear();
    historyTab = historyRows = historyReport = historyError = undefined;
    historyVersion += 1;
    conversationScroll = 0;
    reports.clear();
    creationDrafts.clear();
    draftChecks.clear();
    checkPlace = undefined;
    proposalChanges.clear();
    origins.clear();
    discussions.clear();
    disclosures.clear();
    unavailableReports.clear();
    councilReports.clear();
    councilRevision = undefined;
    render();
  }

  function projectReady() {
    if (context().projectId !== project) reset();
    return project;
  }

  async function ensureConversation(projectId) {
    if (conversation) return conversation.id;
    const row = await request("new", {}, projectId);
    if (project === projectId && !conversation) {
      conversation = row;
      // A check shown before the first message stays above it.
      if (checkPlace) checkPlace.conversation ??= row.id;
    }
    return row.id;
  }

  async function getReview(id, projectId, compareTo = null) {
    const result = await editorial("show", { id, compare_to: compareTo }, projectId);
    if (project === projectId) {
      reports.set(reportKey(id, compareTo), result);
      if (!compareTo) rememberDiscussion(result.review);
    }
    return result;
  }

  function rememberDiscussion(review) {
    for (const exchange of review.discussions) discussions.set(exchange.execution.run_id, exchange);
  }

  async function getConversation(id) {
    if (busy() || !historyTab) return;
    const projectId = projectReady();
    const stamp = ++version;
    const historyStamp = historyVersion;
    try {
      const row = await request("show", { id }, projectId);
      if (project !== projectId || stamp !== version || historyStamp !== historyVersion) return;
      conversation = row;
      attached = followup = lastError = failed = undefined;
      draftComparison = undefined;
      resetEdit();
      closeHistory(true);
      const references = new Map();
      for (const { reply } of row.turns) {
        if (reply.review) references.set(reportKey(reply.review, reply.compare_to), reply);
        if (reply.kind === "proposal" && reply.reference.kind === "creation" && reply.status === "ready") {
          references.set(reply.reference.sha256, reply);
        }
      }
      await Promise.allSettled([...references].map(async ([key, reply]) => {
        try {
          if (reply.review) await getReview(reply.review, projectId, reply.compare_to ?? null);
          else {
            const draft = await request("inspect_creation", { proposal: key }, projectId);
            if (project === projectId) creationDrafts.set(key, draft);
          }
        }
        catch { if (project === projectId && stamp === version) unavailableReports.add(key); }
      }));
      if (comparison) await Promise.allSettled(row.turns.filter(({ reply }) => reply.kind === "comparison")
        .map(({ reply }) => loadComparison(reply.trial, projectId)));
      const plans = row.turns.filter(({ reply }) => reply.kind === "council").map(({ reply }) => reply.plan);
      if (plans.length) {
        await councilOptions(projectId).catch(() => null);
        await Promise.allSettled(plans.map(plan => loadCouncil(plan, projectId)));
      }
      if (project === projectId && stamp === version) render("follow");
    } catch (error) { notify(error); }
  }

  async function councilOptions(projectId) {
    const listed = await councils.options(projectId);
    const options = { ...listed, roles: listed.roles.map(role => ({ ...role, name: councilRoleName(role.name) })) };
    if (project === projectId) for (const role of options.roles) roleNames.set(role.id, role.name);
    return options;
  }

  async function loadCouncil(plan, projectId) {
    try {
      const report = await councils.status(plan, projectId);
      if (project === projectId) councilReports.set(plan, report);
    } catch { if (project === projectId) councilReports.set(plan, null); }
  }

  // The saved chapter revision the shown council reports were read on.
  let councilRevision;

  /** Reads the shown council reports again once a new chapter revision is
   * saved, so their cards show which findings still hold and which roles
   * to recheck. */
  function refreshCouncils(active) {
    const revision = active.chapter?.binding.revision_id;
    if (!revision || revision === councilRevision || active.dirty) return;
    const first = councilRevision === undefined;
    councilRevision = revision;
    if (!first) reloadCouncils();
  }

  /** Reads the shown council reports again: a decision or the style rules a
   * role was sent may have changed outside the manuscript. */
  function reloadCouncils() {
    const plans = [...councilReports.keys()];
    if (!project || !plans.length || busy()) return;
    const projectId = project;
    const read = () => JSON.stringify([...councilReports.values()]);
    const before = read();
    void Promise.allSettled(plans.map(plan => loadCouncil(plan, projectId)))
      .then(() => { if (project === projectId && read() !== before) render(); });
  }

  async function loadComparison(id, projectId) {
    try {
      const trial = await comparison.read(id, projectId);
      if (project === projectId) comparisons.set(id, trial);
    } catch { if (project === projectId) comparisons.set(id, null); }
  }

  async function confirmComparison(draft) {
    if (busy() || draft !== draftComparison) return;
    const { ticket } = draft;
    pending = ticket;
    draft.error = null;
    render("end");
    try {
      const trial = draft.trial ??= await comparison.freeze(draft);
      if (pending !== ticket || context().projectId !== ticket.project) return;
      const { source } = trial.scope;
      ticket.binding = { document_id: source.document_id, revision_id: source.revision_id, revision_sha256: source.sha256 };
      ticket.scope = trial.scope;
      comparisons.set(trial.id, trial);
      await append(ticket, { kind: "comparison", trial: trial.id });
      if (pending !== ticket || context().projectId !== ticket.project) return;
      draftComparison = undefined;
      const redraw = () => { if (project === ticket.project && conversation?.id === ticket.id) render("follow"); };
      void comparison.start(trial, draft, ticket.project, redraw).then(outcome => {
        if (project === ticket.project && outcome?.errors?.length) comparisonErrors.set(trial.id, outcome.errors[0]);
      }).catch(error => {
        if (project === ticket.project) comparisonErrors.set(trial.id, error?.message ?? String(error));
      }).finally(async () => {
        if (context().projectId === ticket.project) await loadComparison(trial.id, ticket.project);
        redraw();
      });
    } catch (error) {
      if (draftComparison === draft) draft.error = error?.message ?? String(error);
    } finally {
      if (pending === ticket) { pending = undefined; render("follow"); }
    }
  }

  async function append(ticket, reply) {
    if (!ticket) return;
    const row = await request("append", { id: ticket.id, turn: {
      id: ticket.turnId, text: ticket.text, source: ticket.binding, context: ticket.scope, reply,
      ...(workingSince === undefined ? {} : { elapsed_ms: Math.max(0, Date.now() - workingSince) }),
    } }, ticket.project);
    if (project === ticket.project && conversation?.id === row.id) {
      conversation = row;
      if (edit?.text === ticket.text) edit.recorded = true;
      // An action that goes on by itself has not answered yet.
      if (following?.id !== ticket.turnId) unread = !context().assisted;
      render("answer");
    }
  }

  async function startEdit(text, binding) {
    const projectId = projectReady();
    if (historyTab) closeHistory(true);
    return { project: projectId, id: await ensureConversation(projectId), turnId: crypto.randomUUID(), text, binding };
  }

  async function editStatus(ticket, proposal, status) {
    if (!ticket) return;
    const row = await request("proposal_status", { id: ticket.id, proposal, status }, ticket.project);
    if (project === ticket.project && conversation?.id === row.id) { conversation = row; render(); }
  }

  const attachTo = turn => {
    const attached = notes.references();
    if (attached.length) turn.notes = attached;
  };

  async function dispatch(turn, ticket) {
    // What finds out the intent never gets the notes: they wait for the task itself. It keeps to
    // the scene all the same, since it reads the names of the others.
    if (["interpret", "ask", "evaluate", "opinion", "draft_creation"].includes(turn.kind)) Object.assign(turn, notes.context());
    if (["ask", "evaluate", "opinion", "draft_creation", "discuss"].includes(turn.kind)) attachTo(turn);
    const plan = await preview(turn, ticket.project);
    if (pending !== ticket || context().projectId !== ticket.project) return null;
    if (plan.cached) { notes.sent(turn.notes); return plan.cached; }
    if (["metered_api", "subscription_allowance"].includes(plan.route.billing_mode) && !await approve(plan)) return null;
    if (pending !== ticket || context().projectId !== ticket.project) return null;
    const active = { id: plan.run_id, project: ticket.project, text: ticket.text };
    activeRun = active;
    update();
    const unwatch = follow(active);
    try {
      const result = await run(turn, plan, ticket.project);
      if (result) notes.sent(turn.notes);
      return result;
    } finally { unwatch(); }
  }

  /** Follows what a run uses and looks up, until the returned function ends it. */
  function follow(active) {
    const unwatch = watchRun(() => progressOf(active.id, active.project), live => {
      active.live = live;
      if (!(live.tools?.length > (active.tools?.length ?? 0))) return;
      active.tools = live.tools;
      if (activeRun === active) update();
    });
    return () => {
      unwatch();
      used = tokensOf(used, active.live);
      if (activeRun === active) activeRun = undefined;
      update();
    };
  }

  // Summarizes every chapter whose current text has no summary, or the one
  // chapter asked for, as one run the author can stop; a metered or plan
  // connection asks first. A chapter already summarized answers at once.
  async function summarize(ticket, chapter) {
    if (!await save()) return null;
    const plan = await summaries.preview(chapter, ticket.project);
    if (pending !== ticket || context().projectId !== ticket.project) return null;
    const single = item => ({ kind: "text", text: `${t("assistant-summary-of")} ${formatNumber(item.chapter)}\n\n${item.text}`,
      simulated: plan.route.provider === "mock" && item.model === plan.model, references: [], execution: null });
    if (plan.summary) return single(plan.summary);
    if (!plan.chapters.length) return localized("assistant-summaries-current");
    if (["metered_api", "subscription_allowance"].includes(plan.route.billing_mode) && !await summaries.approve(plan)) return null;
    if (pending !== ticket || context().projectId !== ticket.project) return null;
    const active = { id: plan.run_id, project: ticket.project, text: ticket.text };
    activeRun = active;
    update();
    const unwatch = follow(active);
    try {
      const result = await summaries.run(plan, chapter, ticket.project);
      if (!result) return null;
      if (chapter != null) return result.summaries[0] ? single(result.summaries[0])
        : { kind: "text", text: `${t("assistant-summaries-failed")} ${formatNumber(chapter)}.`, simulated: false, references: [], execution: null };
      const lines = [];
      if (result.chapters.length) lines.push(`${t("assistant-summaries-done")} ${result.chapters.join(", ")}.`);
      if (result.failed.length) lines.push(`${t("assistant-summaries-failed")} ${result.failed.join(", ")}.`);
      if (plan.current) lines.push(`${t("assistant-summaries-already")} ${formatNumber(plan.current)}.`);
      return { kind: "text", text: lines.join(" "), simulated: plan.route.provider === "mock", references: [], execution: null };
    } finally { unwatch(); }
  }

  // Plans a council on the selection, the open scene or else the whole
  // chapter: in one dialog the author picks the roles and approves the
  // exact plan for them before any role is sent.
  async function council(ticket, words, before) {
    if (!await save()) return null;
    const current = context();
    if (current.projectId !== ticket.project || current.chapter?.binding.document_id !== ticket.binding?.document_id
        || current.raw !== before.raw || current.editScene !== before.editScene) throw new Error(t("rewrite-stale"));
    const options = await councilOptions(ticket.project);
    if (pending !== ticket || context().projectId !== ticket.project) return null;
    const asked = councilChoice(words, options.presets.map(preset => preset.name));
    const selection = before.selection && before.selection.start !== before.selection.end ? before.selection : null;
    const plan = await councils.choose(options, asked, choice => councils.plan({
      binding: current.chapter.binding, scene_id: before.editScene ?? null, selection_utf16: selection,
      roles: choice.roles, preset: null, instruction: choice.instruction || null, max_parallel: choice.max_parallel,
      intent: choice.intent ?? [],
    }, ticket.project));
    if (!plan || pending !== ticket || context().projectId !== ticket.project) return null;
    await runCouncil(plan.plan_sha256, plan.plan_id, ticket);
    return { kind: "council", plan: plan.plan_sha256 };
  }

  // Plans the recheck of the roles an edit affected, on the saved text, and
  // runs it once the author approves.
  async function recheckCouncil(ticket, earlier) {
    if (!await save()) return null;
    if (pending !== ticket || context().projectId !== ticket.project) return null;
    await councilOptions(ticket.project);
    const plan = await councils.recheck(earlier, ticket.project);
    if (pending !== ticket || context().projectId !== ticket.project) return null;
    if (!await councils.approve(plan, roleNames, inDoubt(councilReports.get(earlier)))) return null;
    if (pending !== ticket || context().projectId !== ticket.project) return null;
    await runCouncil(plan.plan_sha256, plan.plan_id, ticket);
    return { kind: "council", plan: plan.plan_sha256 };
  }

  // Runs or resumes an approved council as one run the author can stop,
  // showing how many roles have finished.
  async function runCouncil(plan, planId, ticket) {
    const active = { id: planId, project: ticket.project, text: ticket.text };
    activeRun = active;
    update();
    let stopped = false;
    let timer;
    const tick = async () => {
      try {
        const report = await councils.status(plan, ticket.project);
        if (!stopped && activeRun === active) { active.council = report; update(); }
      } catch { /* The next checkpoint answers. */ }
      if (!stopped) timer = setTimeout(tick, 700);
    };
    timer = setTimeout(tick, 700);
    const unwatch = follow(active);
    try {
      const report = await councils.run(plan, ticket.project);
      if (project === ticket.project) councilReports.set(plan, report);
      return report;
    } finally {
      stopped = true;
      clearTimeout(timer);
      unwatch();
    }
  }

  async function resumeCouncil(plan, planId) {
    if (busy()) return;
    const projectId = projectReady();
    const ticket = { project: projectId, text: "/council" };
    pending = ticket;
    lastError = failed = undefined;
    render();
    try { await runCouncil(plan, planId, ticket); }
    catch (error) { if (pending === ticket) lastError = error?.message ?? String(error); }
    finally { if (pending === ticket) { pending = undefined; render(); } }
  }

  /** Compares a draft with the story bible. Nothing is written, and the author decides what to do. */
  async function checkDraft(key) {
    if (busy()) return;
    const ticket = { project: projectReady(), quiet: true, progress: t("draft-checking") };
    pending = ticket;
    lastError = failed = undefined;
    render();
    try {
      const result = await dispatch({ kind: "check_draft", proposal: key }, ticket);
      if (result && pending === ticket) draftChecks.set(key, { ...result.check, simulated: result.simulated });
    } catch (error) { if (pending === ticket) lastError = error?.message ?? String(error); }
    finally { if (pending === ticket) { pending = undefined; render(); } }
  }

  const checkShown = () => Boolean(checkPlace) && checkPlace.conversation === conversation?.id && !historyTab && Boolean(context().assisted);

  /** Puts the card of the checks at the end of the open conversation. It is not a turn of it: it
   * speaks of the text of this moment. */
  function showCheck() {
    projectReady();
    if (!context().assisted) enter();
    if (!context().assisted) return false;
    checkPlace = { conversation: conversation?.id, after: turns().length + (pending && !pending.quiet ? 1 : 0) };
    if (historyTab) closeHistory(true);
    else render("end");
    return true;
  }

  async function cancel() {
    if (!activeRun || activeRun.stopping) return;
    const active = activeRun;
    active.stopping = true;
    update();
    try { if (!await stop(active.id, active.project)) active.stopping = false; }
    catch (error) { active.stopping = false; notify(error); }
    update();
  }

  async function reviewAction(text, intent, ticket, reference, originalPrompt) {
    const saved = reference && (reports.get(reference) ?? await getReview(reference, ticket.project));
    if (!saved) return localized("assistant-no-review");
    const review = saved.review;
    if (intent === "compare_reviews") {
      const history = await editorial("history", { document_id: review.scope.source.document_id }, ticket.project);
      const previous = history.find(row => row.id !== review.id && row.created_at_unix_ms <= review.created_at_unix_ms);
      if (!previous) return localized("assistant-no-comparison");
      await getReview(review.id, ticket.project, previous.id);
      return { kind: "review", review: review.id, compare_to: previous.id };
    }
    const category = questionCategories.find(([, pattern]) => pattern.test(fold(text)))?.[0];
    if (intent === "followup" && category && /\b(?:score|note|rate|donne\w*)\b/u.test(fold(text))) {
      const item = review.assessment.categories.find(item => item.category === category);
      return { kind: "text", text: item?.reason || t("editorial-missing-category"), simulated: review.configuration.route.provider === "mock",
        references: [], execution: null };
    }
    const items = review.assessment.recommendations;
    const index = recommendationIndex(text, items.length);
    const id = index == null && !/\b(?:recommendation|recommandation|suggestion|piste)\b/u.test(fold(text))
      && followup?.review === review.id ? followup.recommendation : items[index]?.id;
    const recommendation = items.find(item => item.id === id);
    if (!recommendation) return localized("assistant-which-recommendation");
    if (intent === "recommendation_edit") {
      const active = context();
      const refs = recommendation.references.filter(ref => evidenceMatches(active.chapter, ref.source));
      if (!recommendation.direction || refs.length !== 1) return localized("assistant-choose-passage");
      return await prepareEdit(refs[0].source, recommendation.direction, originalPrompt) ? localized("assistant-edit-prepared") : null;
    }
    const result = await dispatch({ kind: "discuss", review: review.id, recommendation: id, question: text }, ticket);
    if (!result) return null;
    const exchange = result.review.discussions.findLast(item => item.recommendation === id && item.question === text);
    if (!exchange) return localized("assistant-no-review");
    followup = { review: review.id, recommendation: id };
    reports.set(review.id, result);
    rememberDiscussion(result.review);
    return { kind: "discussion", ...followup, run: exchange.execution.run_id };
  }

  async function execute(text, intent, attachment, suggested) {
    let followThrough;
    if (pending || context().editingBusy || notes.stops(intent)) return;
    const projectId = projectReady();
    const origin = suggested?.origin;
    const before = origin ?? { ...context() };
    const instruction = assistantInstruction(text);
    const reference = lastReview();
    const ticket = { project: projectId, text: suggested?.label ?? text, binding: before.chapter?.binding, turnId: crypto.randomUUID() };
    pending = ticket;
    lastError = failed = undefined;
    if (historyTab) closeHistory(true);
    else render("end");
    try {
      if (text.length > 4000) throw new Error(t("assistant-length"));
      ticket.id = await ensureConversation(projectId);
      let reply;
      if (intent === "compare" && comparison) {
        const draft = await comparison.prepare(assistantCommand(text)?.instruction ?? "", before, attachment);
        if (pending !== ticket || context().projectId !== projectId) return;
        draftComparison = { ...draft, ticket };
        clear(text);
      } else if (["compare_reviews", "followup", "recommendation_edit"].includes(intent)) {
        reply = await reviewAction(instruction, intent, ticket, reference, text);
      } else if (intent === "council" && suggested?.recheck) {
        reply = await recheckCouncil(ticket, suggested.recheck);
      } else if (intent === "council") {
        reply = await council(ticket, assistantCommand(text)?.instruction ?? "", before);
      } else if (intent === "summarize") {
        reply = await summarize(ticket, assistantSummary(text, before.chapterNumber)?.chapter ?? null);
      } else if (intent === "command_help" || intent === "impact") {
        reply = localized(intent === "command_help" ? "assistant-command-help" : "assistant-impact");
      } else {
        // Offsets are captured before saves or navigation can change the target.
        const selection = attachment?.insert ? null : attachment?.range ?? before.selection;
        const asked = intent === "interpret" ? openQuestion() : null;
        // An answer keeps the passage its question was about, unless the
        // author selected another one or the text changed.
        const kept = !selection && !before.dirty && asked?.scope?.kind === "selection" && asked.source
          && evidenceMatches(before.chapter, asked.source) && (asked.scope.scene_id ?? null) === (before.editScene ?? null) ? asked.scope : null;
        const chosen = selection ? { kind: "selection", scene_id: before.editScene, selection_utf16: selection } : null;
        // Right after an opinion, a message may go on with it on the same passage.
        const ongoing = ["interpret", "opinion"].includes(intent) && !suggested && turns().at(-1)?.reply.kind === "opinion"
          ? lastOpinion(chosen, before) : null;
        const asWritten = suggested?.scope ?? (intent === "interpret" || (intent === "opinion" && (chosen || ongoing))
          ? chosen ?? kept ?? ongoing?.reply.scope ?? activeScope(before.editScene)
          : creating(intent) ? { kind: "chapter" } : assistantScope(instruction, { ...before, selection }));
        // The intent keeps the chapter it was read in, which says whether its action can still run.
        const scope = ["ask", "review"].includes(intent) ? passageWithin(asWritten, notes.context(), before.cursorScene) : asWritten;
        if (!scope) reply = localized("assistant-scope-unavailable");
        else {
          if (!origin && !await save()) return;
          const current = origin ?? { ...context() };
          if (current.projectId !== projectId || current.chapter?.binding.document_id !== ticket.binding?.document_id
              || current.raw !== before.raw || current.editScene !== before.editScene) throw new Error(t("rewrite-stale"));
          if (suggested && !evidenceMatches(current.chapter, ticket.binding)) throw new Error(t("rewrite-stale"));
          ticket.binding = current.chapter.binding;
          if (intent === "interpret") {
            const result = await dispatch({ kind: "interpret", binding: ticket.binding, scope, instruction,
              ...(asked ? { prior: { request: asked.request, question: asked.question } } : {}),
              ...(ongoing ? { after_opinion: true } : {}),
              ...(current.cursorScene ? { cursor_scene: current.cursorScene } : {}) }, ticket);
            if (result && pending === ticket) {
              const { simulated } = result;
              const said = asked && result.answers ? `${asked.request}\n${instruction}` : instruction;
              // A scene neither open, under the cursor nor designated would be a guess.
              const action = result.action.scope === "scene" && !current.editScene && !current.cursorScene
                && !designatesScene(said, current.scenes) ? whichScene(current.scenes) : result.action;
              reply = { kind: "action", action, scope, simulated };
              origins.set(ticket.turnId, current);
              if (asked && result.answers) {
                reply.request = `${asked.request}\n\n> ${asked.question}\n${instruction}`;
                if (reply.request.length > 4000) throw new Error(t("assistant-length"));
              } else if ((kept || (ongoing && !chosen)) && action.kind !== "opinion") {
                // A new request does not inherit the earlier passage.
                reply.scope = activeScope(before.editScene);
                if (action.scope === "selection") reply.action = { ...action, scope: "active" };
              }
            }
          } else if (creating(intent)) {
            const target = creationTarget(instruction, intent, before);
            if (!target) reply = localized("assistant-scope-unavailable");
            else {
              const { grant_sha256: grant } = await request("reserve_creation", { binding: ticket.binding, target }, projectId);
              if (pending !== ticket || context().projectId !== projectId) return;
              const result = await dispatch({
                kind: "draft_creation", binding: ticket.binding, grant, instruction,
                title: creationTitle(instruction) ?? suggested?.title ?? null, research: Boolean(context().research),
              }, ticket);
              if (result && pending === ticket) {
                const sha256 = result.creation.proposal_sha256;
                creationDrafts.set(sha256, result.creation);
                reply = { kind: "proposal", reference: { kind: "creation", sha256 }, status: "ready", simulated: result.simulated };
              }
            }
          } else if (intent === "opinion") {
            // The message stays in the prompt while the author selects the passage.
            if (scope.kind !== "selection") throw new Error(t("opinion-select"));
            const earlier = lastOpinion(scope, current, suggested?.until);
            const result = await dispatch({ kind: "opinion", binding: ticket.binding, scope, message: instruction,
              prior: earlier ? { conversation_id: ticket.id, turn_id: earlier.id } : null, research: Boolean(context().research) }, ticket);
            if (result) {
              ticket.scope = result.scope;
              reply = { kind: "opinion", opinion: result.opinion, request: instruction, scope, simulated: result.simulated, execution: result.execution };
            }
          } else if (intent === "knowledge") {
            const result = await editorial("knowledge", { binding: ticket.binding, scope, query: instruction }, projectId);
            ticket.scope = result.scope;
            reply = { kind: "knowledge", records: result.records };
          } else if (intent === "diagnostics") {
            const result = await request("diagnostics", { binding: ticket.binding, scope }, projectId);
            ticket.scope = result.scope;
            reply = { kind: "diagnostics", findings: result.findings, complete: result.complete };
          } else if (suggested?.book && !context().research) {
            reply = localized("assistant-book-needs-research");
          } else {
            const evaluate = intent === "review";
            const earlier = !evaluate && /\b(?:elaborate|explain further|more detail|developpe\w*|precise\w*|approfondi\w*)\b/u.test(fold(text))
              && turns().findLast(turn => turn.reply.kind === "text" && turn.reply.execution);
            const result = await dispatch(evaluate
              ? { kind: "evaluate", binding: ticket.binding, scope, focus: null, refresh: false, include_canon: false,
                instruction: text.trim().toLowerCase() === "/review" ? null : instruction, research: Boolean(context().research),
                ...(suggested?.council ? { council: suggested.council } : {}) }
              : { kind: "ask", binding: ticket.binding, scope, question: instruction,
                prior: earlier ? { conversation_id: ticket.id, turn_id: earlier.id } : null, research: Boolean(context().research),
                book: Boolean(suggested?.book) }, ticket);
            if (result && evaluate) {
              ticket.scope = result.review.scope;
              reports.set(result.review.id, result);
              rememberDiscussion(result.review);
              reply = { kind: "review", review: result.review.id, compare_to: null };
            } else if (result) {
              ticket.scope = result.scope;
              reply = { kind: "text", text: result.answer, simulated: result.simulated, references: result.references, execution: result.execution };
            }
          }
        }
      }
      if (reply && pending === ticket) {
        // Without the confirmation setting, the action read from the message runs at once.
        const direct = reply.kind === "action" && reply.action.kind !== "clarify" && !context().confirmActions;
        if (direct) following = { id: ticket.turnId, reply };
        await append(ticket, reply);
        if (!suggested && intent !== "recommendation_edit") clear(text);
        attached = undefined;
        if (direct && conversation?.id === ticket.id) {
          followThrough = conversation.turns.find(turn => turn.id === ticket.turnId);
        }
      }
    } catch (error) {
      if (pending === ticket) {
        lastError = error?.message ?? String(error);
        // A note may be the reason: the author sees it as it is now before trying again.
        notes.check();
        // Retry through the prompt so any new scope is visible before a new dispatch.
        failed = text;
        unread = !context().assisted;
      }
    } finally {
      if (pending === ticket) {
        pending = undefined;
        following = followThrough ?? (suggested ? following : undefined);
        render("follow");
      }
    }
    if (following && following === followThrough) {
      try {
        // Opening a chapter keeps the editor busy for a moment.
        for (let tries = 0; context().busy && tries < 100; tries += 1) await new Promise(resolve => setTimeout(resolve, 50));
        await interpretedAction(followThrough).run();
      }
      finally {
        if (following === followThrough) { following = undefined; render("follow"); }
      }
    }
  }

  function route(text, passage) {
    const command = assistantCommand(text);
    const active = context();
    if (notes.stops(command?.intent)) return true;
    if (command?.intent === "commit") {
      if (!active.gitAvailable) {
        notify(t("assistant-command-unavailable"));
        return true;
      }
      if (!active.assisted) enter();
      openCommit?.(command.instruction, text);
      return true;
    }
    let intent = assistantIntent(text);
    if (intent === "check") {
      if (showCheck()) {
        clear(text);
        void sceneChecks.open(checkTarget(command.instruction, active));
      }
      return true;
    }
    if (intent === "interpret" && attached) intent = "followup";
    if (intent === "interpret" && passage?.insert) intent = "insert";
    if (!active.assisted && editing(intent)) return false;
    if (!active.assisted) {
      enter();
      $("rewrite-instruction").focus();
      if (context().assisted) void execute(text, intent, passage);
      return true;
    }
    if (editing(intent)) return false;
    void execute(text, intent, passage);
    return true;
  }

  /** The task under way, in one line. */
  function currentProgress() {
    const current = activeRun ?? edit;
    if (current?.stopping) return t("rewrite-stopping");
    // The conversation is shared by every chapter: say which one is worked on.
    const action = following?.reply.action;
    const about = action ? creating(action.kind) ? action.title : interpretedAction(following).location
      : edit && chapterName(edit.document);
    const line = text => [text, about].filter(Boolean).join(" · ");
    if (current?.tools) return line(researchProgress(current.tools));
    if (current?.council) return councilProgress(current.council);
    if (action) return line(actionProgress(action.kind));
    if (pending?.progress) return pending.progress;
    if (pending || assistantCommand(edit.text)) return line(assistantCommandProgress((pending ?? edit).text));
    return line(t(edit.insert ? "assistant-drafting-insertion" : "assistant-rewriting"));
  }

  // The time stays out of the announced status, which would repeat every second.
  function keepTime(working) {
    const node = $("assistant-elapsed");
    const show = () => {
      node.textContent = workingSince === undefined ? "" : workMeter(Date.now() - workingSince, tokensOf(used, (activeRun ?? edit)?.live));
      node.hidden = !node.textContent;
    };
    const stages = working ? activeRun?.council?.stages : null;
    const line = $("assistant-line");
    line.hidden = !working;
    fillWorkLine(line, stages?.filter(stage => stage.status === "completed").length, stages?.length);
    if (working && workingSince === undefined) {
      workingSince = Date.now();
      used = null;
      clock = setInterval(show, 1000);
      clock.unref?.();
    } else if (!working && workingSince !== undefined) {
      workingSince = undefined;
      clearInterval(clock);
    }
    show();
  }

  /** Follows a rewrite being generated, until it is `done`. */
  function followEdit(generation, done = false) {
    if (done && edit !== generation) return;
    const started = edit !== generation;
    if (done) used = tokensOf(used, generation.live);
    edit = done ? undefined : generation;
    if (started) lastError = failed = undefined;
    if (started || done) render(started && !following ? "end" : "follow");
    else update();
  }

  function update() {
    const active = context();
    const chip = $("assistant-attached-review");
    chip.hidden = !attached;
    const attachedItem = followup?.review === attached
      && reports.get(attached)?.review.assessment.recommendations.find(item => item.id === followup.recommendation);
    chip.textContent = `${attachedItem?.title || t("editorial-review")} ×`;
    chip.setAttribute("aria-label", t("assistant-remove-review"));
    for (const id of ["assistant-new", "assistant-history", "rewrite-reset", "rewrite-open-conversation"]) {
      $(id).disabled = busy();
    }
    $("assistant-history").setAttribute("aria-expanded", String(Boolean(historyTab)));
    const status = $("assistant-status");
    const working = Boolean(pending || edit || following) && !lastError;
    const progress = lastError || (working ? currentProgress() : "");
    status.hidden = !progress;
    status.dataset.working = String(working);
    if (status.textContent !== progress) status.textContent = progress;
    keepTime(working);
    $("assistant-retry").hidden = !failed;
    for (const refresh of historyTab ? historyChecks : transcriptChecks) refresh(active);
    refreshCouncils(active);
    if (active.assisted) unread = false;
    const mode = $("assistant-mode");
    mode.dataset.unread = String(unread);
    mode.setAttribute("aria-description", unread ? t("assistant-unread") : "");
    active.refreshPrompt();
    drawStart(active);
  }

  /** Where to begin, in a conversation with nothing in it yet and nothing written in its prompt. */
  function drawStart(active = context()) {
    $("assistant-start").hidden = !active.available || Boolean(historyTab || turns().length || pending || edit || failed
      || draftComparison || checkShown() || attached || $("rewrite-instruction").value || !$("assistant-git-commit").hidden);
    for (const id of ["assistant-start-review", "assistant-start-check", "assistant-start-discuss"]) $(id).disabled = busy();
  }

  function safeLink(source, label, checks = transcriptChecks, work, kind, before, remark = false) {
    const open = async () => {
      if (before) await before();
      await (work ? prepareEdit(source, work, remark ? { remark } : undefined) : jump(source));
    };
    const control = button(label, () => void open().catch(notify), kind);
    checks.push(active => {
      const currentChapter = active.chapter?.binding.document_id === source.document_id;
      control.disabled = Boolean(active.busy) || (currentChapter ? active.dirty || !evidenceMatches(active.chapter, source) : Boolean(work));
    });
    return control;
  }

  /** What a finished run was given of the book, folded: the chapters it started with, then what it
      looked up. */
  function given(execution) {
    const research = execution?.receipt?.research;
    const consulted = researchSummary(research);
    const chapters = suppliedChapters(research, chapterName, binding =>
      context().chapters?.some(item => item.document_id === binding.document_id && item.revision_id === binding.revision_id));
    if (!chapters.length) return consulted ? [element("small", consulted, "assistant-research")] : [];
    const details = element("details", undefined, "assistant-sources"), list = element("ul");
    details.append(element("summary", t("sources-given")), list);
    for (const { name, form, isCurrent, source } of chapters) {
      const row = element("li");
      row.append(isCurrent ? safeLink(source, name, transcriptChecks, undefined, "text-button") : element("span", name));
      if (form !== "whole") row.append(element("span", t(`sources-form-${form}`)));
      if (!isCurrent) row.append(element("span", t("sources-changed")));
      list.append(row);
    }
    if (consulted) list.append(element("li", consulted));
    return [details];
  }

  /** Why the passage of a recommendation cannot be reached or worked on from here, or an empty text. */
  function outOfReach(active, source, work) {
    if (active.chapter?.binding.document_id === source.document_id) {
      return evidenceMatches(active.chapter, source) ? "" : t("editorial-stale-reference");
    }
    const chapter = work && chapterName?.(source.document_id);
    return chapter ? t("editorial-other-chapter", { chapter }) : "";
  }

  /** The way into a passage, as an icon. */
  function passageLink(source, checks) {
    return asIcon(safeLink(source, t("editorial-go"), checks, undefined, "assistant-icon"), ICONS.passage, t("editorial-go"));
  }

  function attachReview(view, recommendation) {
    clearPassage();
    attached = view.review.id;
    followup = recommendation ? { review: attached, recommendation: recommendation.id } : undefined;
    reports.set(attached, view);
    rememberDiscussion(view.review);
    if (historyTab) closeHistory();
    else update();
    $("rewrite-instruction").focus();
  }

  function clearReview() {
    if (!attached) return;
    attached = followup = undefined;
    update();
  }

  function reportCard(view, id, checks) {
    const { review } = view;
    const metadata = element("small", undefined, "assistant-report-meta");
    const source = review.scope.source;
    checks.push(active => {
      const currentChapter = active.chapter?.binding.document_id === source.document_id;
      metadata.textContent = [
        review.configuration.council ? t(`editorial-scope-${review.scope.target.kind}`) : null,
        chapterName?.(source.document_id),
        !view.current || (currentChapter && (active.dirty || !evidenceMatches(active.chapter, source))) ? t("editorial-stale") : null,
        review.configuration.route.provider === "mock" ? t("editorial-simulation") : null,
        view.cached ? t("editorial-cached") : null,
      ].filter(Boolean).join(" · ");
    });
    const disclosure = (key, label, initiallyOpen = false) => {
      const stateKey = `${id}/${key}`;
      const panel = element("details", undefined, "assistant-report-disclosure");
      panel.open = disclosures.get(stateKey) ?? initiallyOpen;
      const summary = element("summary", typeof label === "string" ? label : undefined);
      if (typeof label !== "string") summary.append(label);
      panel.append(summary);
      panel.addEventListener("toggle", () => { if (panel.isConnected) disclosures.set(stateKey, panel.open); });
      return panel;
    };
    const recommendation = item => {
      const label = element("span", undefined, "assistant-recommendation-label");
      label.append(element("strong", item.title), element("span", item.summary, "assistant-recommendation-summary"));
      const panel = disclosure(item.id, label);
      panel.classList.add("assistant-recommendation");
      if (item.detail !== item.summary) panel.append(element("p", item.detail));
      for (const perspective of item.other_perspectives ?? []) panel.append(element("p", perspective));
      if (item.direction) panel.append(element("p", item.direction, "assistant-recommendation-direction"));
      if (item.references.length) {
        const sources = disclosure(`${item.id}/sources`, `${t("assistant-review-sources")} · ${formatNumber(item.references.length)}`);
        sources.classList.add("assistant-review-sources");
        for (const [index, reference] of item.references.entries()) {
          const line = element("div", undefined, "editorial-reference assistant-council-cited");
          const actions = element("div", undefined, "assistant-source-actions");
          actions.append(passageLink(reference.source, checks));
          if (item.direction && index) actions.append(safeLink(reference.source, t("editorial-work"), checks, item.direction, "text-button"));
          line.append(element("blockquote", reference.quote), actions);
          sources.append(line);
        }
        panel.append(sources);
      }
      if (item.unverified_references) panel.append(element("p", t("editorial-unverified"), "muted"));
      // Acting on a recommendation needs no detour through its sources: the
      // first passage it cites is the one to correct.
      const actions = element("div", undefined, "assistant-council-actions");
      const [first] = item.references;
      if (first && item.direction) {
        const correct = safeLink(first.source, t("assistant-council-correct"), checks, item.direction, "secondary compact", undefined, true);
        checks.push(() => { if (busy()) correct.disabled = true; });
        actions.append(correct);
      }
      const discuss = button(t("editorial-discuss"), () => attachReview(view, item), "text-button");
      checks.push(() => { discuss.disabled = busy(); });
      actions.append(discuss);
      if (first) actions.append(passageLink(first.source, checks));
      panel.append(actions);
      if (first) {
        const reason = element("p", undefined, "muted assistant-out-of-reach");
        checks.push(active => {
          reason.textContent = outOfReach(active, first.source, Boolean(item.direction));
          reason.hidden = !reason.textContent;
        });
        panel.append(reason);
      }
      return panel;
    };
    return inlineEditorialReport(view, { element, disclosure, recommendation, metadata });
  }

  /** A disclosure that remembers whether the author left it open. */
  function rememberedPanel(key, open, className = "") {
    const panel = element("details", undefined, `assistant-report-disclosure ${className}`.trim());
    panel.open = disclosures.get(key) ?? open;
    panel.addEventListener("toggle", () => { if (panel.isConnected) disclosures.set(key, panel.open); });
    return panel;
  }

  /** The council's findings by passage, most severe first. A passage has one
   * way into the text; under it each role's view is kept apart. */
  function councilPassages(plan, report, turnId, checks) {
    const decided = councilDecisions(report);
    const proposals = new Map((report.decisions ?? []).filter(decision => decision.proposal)
      .map(decision => [`${decision.stage_id}/${decision.finding_id}`, decision.proposal]));
    const settled = finding => {
      const disposition = decided.get(`${finding.stage_id}/${finding.finding_id}`);
      return Boolean(disposition) && disposition !== "accept";
    };
    const all = disclosures.get(`${turnId}/all`) ?? false;
    const shown = all ? report.groups : report.groups.slice(0, COUNCIL_FIRST_PASSAGES);
    const next = shown.findIndex(group => !group.findings.every(settled));
    const panels = shown.map((group, index) => {
      const [first] = group.findings;
      const passage = element("div", undefined, "assistant-council-passage");
      const panel = rememberedPanel(`${turnId}/group/${group.byte_range.start}`, index === next, "assistant-council-group");
      const summary = element("summary");
      if (group.severity && group.severity !== "advisory") {
        summary.append(element("span", t(`assistant-council-severity-${group.severity}`), `assistant-council-severity ${group.severity}`));
      }
      summary.append(element("span", `“${excerpt(first.quote)}”`, "assistant-council-quote"));
      if (group.findings.every(settled)) summary.append(element("span", t("assistant-council-settled"), "assistant-council-count"));
      else if (group.findings.some(finding => finding.state === "affected")) {
        summary.append(element("span", t("assistant-council-doubt"), "assistant-council-count"));
      } else if (group.roles > 1) summary.append(element("span", `${formatNumber(group.roles)} ${t("assistant-council-views")}`, "assistant-council-count"));
      panel.append(summary);
      for (const finding of group.findings) {
        const key = `${finding.stage_id}/${finding.finding_id}`;
        panel.append(councilFinding(plan, finding, { turnId, disposition: decided.get(key), proposal: proposals.get(key),
          quoted: finding.quote !== first.quote }, checks));
      }
      passage.append(panel, passageLink(first.source, checks));
      return passage;
    });
    const hidden = report.groups.length - shown.length;
    if (hidden > 0) {
      panels.push(button(`${t("assistant-council-show-all")} · ${formatNumber(hidden)}`,
        () => { disclosures.set(`${turnId}/all`, true); render(); }, "text-button"));
    }
    return panels;
  }

  /** Why a finding whose passage is unchanged is worth checking again. */
  function doubt(finding) {
    if (finding.guidance?.includes("facts")) {
      return finding.guidance.map(cause => t(`assistant-council-doubt-${cause}`)).join(" ");
    }
    if (finding.guidance?.length) {
      return t(finding.guidance.length > 1 ? "assistant-council-doubt-guidance" : `assistant-council-doubt-${finding.guidance[0]}`);
    }
    const { characters = [], whole_text: whole } = finding.relies_on ?? {};
    return whole || !characters.length ? t("assistant-council-doubt-whole")
      : `${t("assistant-council-doubt-characters")} ${characters.join(", ")}`;
  }

  /** One role's view of a passage: correct it, keep it as written or ignore
   * the finding. Once kept, ignored or left for later it folds to a line. */
  function councilFinding(plan, finding, { turnId, disposition, proposal, quoted }, checks) {
    const key = `${finding.stage_id}/${finding.finding_id}`;
    const role = roleNames.get(finding.role) ?? finding.role;
    const folded = disposition && disposition !== "accept";
    const line = folded ? rememberedPanel(`${turnId}/finding/${key}/${disposition}`, false, "assistant-council-finding settled")
      : element("div", undefined, "assistant-council-finding");
    const head = element(folded ? "summary" : "div", undefined, "assistant-council-role-name");
    head.append(element("strong", role));
    if (disposition) head.append(element("span", t(`assistant-council-decided-${disposition}`), "assistant-council-count"));
    line.append(head, element("p", finding.summary));
    if (finding.state === "affected") line.append(element("small", doubt(finding), "muted"));
    if (!disposition && finding.settled_before) {
      line.append(element("small", t(`assistant-council-before-${finding.settled_before}`), "muted"));
    }
    if (quoted) {
      const quote = element("div", undefined, "assistant-council-cited");
      quote.append(element("blockquote", `“${excerpt(finding.quote)}”`), passageLink(finding.source, checks));
      line.append(quote);
    }
    const actions = element("div", undefined, "assistant-council-actions");
    // Correcting accepts the finding, so once the passage changes the
    // finding reads as resolved rather than as an alert.
    const correct = safeLink(finding.source, t("assistant-council-correct"), checks, finding.summary, "secondary compact",
      disposition === "accept" ? undefined : () => councils.decide(finding.plan_sha256 ?? plan,
        { stage_id: finding.stage_id, finding_id: finding.finding_id, disposition: "accept" }, projectReady()), true);
    checks.push(() => { if (busy()) correct.disabled = true; });
    actions.append(correct);
    for (const choice of ["intentional", "dismiss"]) actions.append(decisionButton(plan, finding, choice, disposition, checks));
    const extra = [decisionButton(plan, finding, "defer", disposition, checks)];
    if (!proposal && COUNCIL_CANON_ROLES.has(finding.role)) {
      const propose = button(t("assistant-council-propose-decision"), () => void openDecisionDraft(key), "text-button");
      checks.push(() => { propose.disabled = busy() || decisionDrafts.has(key); });
      extra.push(propose);
    }
    actions.append(moreMenu(extra));
    line.append(actions);
    if (proposal) {
      const proposed = element("div", undefined, "assistant-source-actions");
      proposed.append(element("small", t("assistant-council-decision-proposed"), "muted"),
        button(t("assistant-council-decision-open"), () => void openDecision(proposal.decision_id, proposal.revision), "text-button"));
      if (proposal.base) proposed.append(button(t("assistant-council-decision-impact"),
        () => void openImpact({ kind: "decision", decision_id: proposal.decision_id, revision: proposal.revision }), "text-button"));
      line.append(proposed);
    } else if (decisionDrafts.has(key)) {
      line.append(decisionForm(plan, finding, key, checks));
    }
    return line;
  }

  /** The rarer actions, in a menu that closes on a choice, on Escape or
   * when the focus leaves it. */
  function moreMenu(items) {
    const more = element("details", undefined, "assistant-council-more");
    const trigger = asIcon(element("summary", undefined, "assistant-icon"), ICONS.more, t("assistant-council-more"));
    const menu = element("div", undefined, "assistant-council-menu");
    menu.append(...items);
    more.addEventListener("click", event => { if (items.includes(event.target)) more.open = false; });
    more.addEventListener("focusout", event => { if (!more.contains(event.relatedTarget)) more.open = false; });
    more.addEventListener("keydown", event => {
      if (event.key !== "Escape" || !more.open) return;
      event.preventDefault();
      event.stopPropagation();
      more.open = false;
      trigger.focus();
    });
    more.append(trigger, menu);
    return more;
  }

  function decisionButton(plan, finding, choice, disposition, checks) {
    const control = button(t(`assistant-council-${choice}`), () => void decideCouncil(plan, finding, choice), "text-button");
    if (choice === disposition) control.setAttribute("aria-pressed", "true");
    checks.push(() => { control.disabled = busy() || choice === disposition; });
    return control;
  }

  /** Findings to read without acting on them: those settled before their
   * passage changed, or those whose passage the author has since edited. */
  function councilArchive(findings, key, label, quoted) {
    const panel = rememberedPanel(key, false);
    panel.append(element("summary", `${label} · ${formatNumber(findings.length)}`));
    for (const finding of findings) {
      const line = element("div", undefined, "assistant-council-finding");
      const head = element("div", undefined, "assistant-council-role-name");
      head.append(element("strong", roleNames.get(finding.role) ?? finding.role));
      line.append(head, element("p", finding.summary));
      if (quoted) line.append(element("blockquote", finding.quote));
      panel.append(line);
    }
    return panel;
  }

  /** Decisions the author is drafting from findings, by finding. */
  const decisionDrafts = new Map();
  /** The registry's decisions, loaded when a draft opens. */
  let knownDecisions = [];

  async function openDecisionDraft(key) {
    const projectId = projectReady();
    decisionDrafts.set(key, { decision: "", rationale: "", revises: "" });
    try {
      const listed = await councils.decisions(projectId);
      if (project === projectId) knownDecisions = listed;
    } catch (error) {
      notify(error);
    }
    render();
  }

  /** A decision drafted from a finding: new, or revising an approved one. */
  function decisionForm(plan, finding, key, checks) {
    const draft = decisionDrafts.get(key);
    const form = element("div", undefined, "assistant-council-proposal");
    const target = element("select");
    target.setAttribute("aria-label", t("assistant-council-decision-target"));
    const fresh = element("option", t("assistant-council-new-decision"));
    fresh.value = "";
    target.append(fresh);
    for (const item of knownDecisions.filter(item => item.status === "approved" && !item.candidate_open)) {
      const option = element("option", `${t("assistant-council-revise-decision")} · ${excerpt(item.decision)}`);
      option.value = item.id;
      target.append(option);
    }
    target.value = draft.revises;
    const decision = element("textarea");
    decision.value = draft.decision;
    decision.placeholder = t("assistant-council-decision-placeholder");
    decision.setAttribute("aria-label", t("assistant-council-decision-placeholder"));
    const rationale = element("textarea");
    rationale.value = draft.rationale;
    rationale.placeholder = t("assistant-council-rationale-placeholder");
    rationale.setAttribute("aria-label", t("assistant-council-rationale-placeholder"));
    target.addEventListener("change", () => {
      draft.revises = target.value;
      const chosen = knownDecisions.find(item => item.id === target.value);
      if (chosen && !draft.decision.trim()) {
        draft.decision = chosen.decision;
        decision.value = chosen.decision;
      }
      update();
    });
    // The Propose button follows the text as the author types it.
    decision.addEventListener("input", () => { draft.decision = decision.value; update(); });
    rationale.addEventListener("input", () => { draft.rationale = rationale.value; });
    const submit = button(t("assistant-council-propose"), () => void proposeDecision(plan, finding, key), "text-button");
    const cancel = button(t("cancel"), () => { decisionDrafts.delete(key); render(); }, "text-button");
    checks.push(() => { submit.disabled = busy() || !draft.decision.trim(); cancel.disabled = busy(); });
    const actions = element("div", undefined, "assistant-source-actions");
    actions.append(submit, cancel);
    form.append(target, decision, rationale, actions);
    return form;
  }

  async function proposeDecision(plan, finding, key) {
    const draft = decisionDrafts.get(key);
    if (!draft?.decision.trim()) return;
    const projectId = projectReady();
    try {
      await councils.proposeDecision(finding.plan_sha256 ?? plan, {
        stage_id: finding.stage_id, finding_id: finding.finding_id, decision: draft.decision,
        rationale: draft.rationale.trim() || null, revises: draft.revises || null,
      }, projectId);
      decisionDrafts.delete(key);
      const report = await councils.status(plan, projectId);
      if (project === projectId) councilReports.set(plan, report);
      render();
    } catch (error) {
      notify(error);
    }
  }

  async function decideCouncil(plan, finding, disposition) {
    const projectId = projectReady();
    try {
      await councils.decide(finding.plan_sha256 ?? plan, { stage_id: finding.stage_id, finding_id: finding.finding_id, disposition }, projectId);
      const report = await councils.status(plan, projectId);
      if (project === projectId) councilReports.set(plan, report);
      render();
    } catch (error) {
      notify(error);
    }
  }

  /** What the council read and which roles answered: folded once they all
   * have, open while one is missing. */
  function councilRoles(report, turnId) {
    const panel = rememberedPanel(`${turnId}/roles`, !report.complete, "assistant-council-roles");
    const coverage = councilCoverage(report);
    panel.append(element("summary", [coverage, report.complete && coverage ? "" : councilState(report)].filter(Boolean).join(" · ")));
    for (const stage of report.stages) {
      const problem = councilProblem(stage);
      const count = stage.status === "completed" ? formatNumber(stage.findings.length) : "";
      panel.append(element("p", [roleNames.get(stage.role) ?? stage.role, t(`assistant-council-stage-${stage.status}`), problem, count,
        stage.inherited ? t("assistant-council-inherited") : ""].filter(Boolean).join(" · "), "assistant-council-role"));
    }
    if (report.complete && coverage) panel.append(element("p", councilState(report), "assistant-council-role"));
    return panel;
  }

  function councilCard(plan, turnId, checks) {
    const report = councilReports.get(plan);
    if (!report) return element("p", t(report === null ? "assistant-council-unavailable" : "editorial-loading"), "muted");
    // A finished recheck carries this council's findings that still hold, so
    // only the newer card is left to act on.
    const superseded = [...councilReports.values()].some(later => later?.complete && later.follows === plan);
    if (superseded) {
      const panel = rememberedPanel(`${turnId}/superseded`, false, "assistant-council superseded");
      panel.append(element("summary", `${t("assistant-council-title")} · ${t("assistant-council-superseded")}`));
      const read = [...(report.groups ?? []).flatMap(group => group.findings), ...(report.changed ?? []), ...(report.resolved ?? [])];
      for (const finding of read) {
        const line = element("div", undefined, "assistant-council-finding");
        const head = element("div", undefined, "assistant-council-role-name");
        head.append(element("strong", roleNames.get(finding.role) ?? finding.role));
        line.append(head, element("p", finding.summary), element("blockquote", finding.quote));
        panel.append(line);
      }
      return panel;
    }
    const card = element("div", undefined, "assistant-council");
    card.append(element("h3", t("assistant-council-title")), councilRoles(report, turnId));
    if (report.groups) card.append(...councilPassages(plan, report, turnId, checks));
    if (report.outdated_facts?.length) {
      const panel = rememberedPanel(`${turnId}/outdated-facts`, false, "assistant-council-group");
      panel.append(element("summary", `${t("assistant-council-outdated-facts")} · ${formatNumber(report.outdated_facts.length)}`));
      for (const use of report.outdated_facts) {
        const line = element("div", undefined, "assistant-council-finding assistant-council-cited");
        line.append(element("blockquote", use.quote), element("small",
          `${t("knowledge-rests-on")} ${knowledgeValueLabel(use.relied_on)} · ${t("assistant-council-fact-now")} ${knowledgeValueLabel(use.current)}`, "muted"),
        passageLink(use.source, checks));
        panel.append(line);
      }
      card.append(panel);
    }
    if (report.changed?.length) {
      card.append(councilArchive(report.changed, `${turnId}/changed`, t("assistant-council-changed-count"), true));
    }
    if (report.resolved?.length) {
      card.append(councilArchive(report.resolved, `${turnId}/resolved`, t("assistant-council-resolved-count"), false));
    }
    const next = [];
    if (!report.complete && report.current && report.stages.some(stage => ["pending", "interrupted"].includes(stage.status))) {
      const resume = button(t("assistant-council-resume"), () => void resumeCouncil(plan, report.plan_id), "secondary compact");
      checks.push(() => { resume.disabled = busy(); });
      next.push(resume);
    }
    if (report.recheck_roles?.length && (!report.current || report.changed?.length || inDoubt(report))) {
      const label = t(inDoubt(report) ? "assistant-council-recheck-whole" : "assistant-council-recheck");
      const recheck = button(label, () => void execute("/council", "council", undefined, { recheck: plan, label }), "secondary compact");
      recheck.title = report.recheck_roles.map(role => roleNames.get(role) ?? role).join(", ");
      checks.push(active => { recheck.disabled = Boolean(active.busy) || busy() || active.dirty; });
      next.push(recheck);
    }
    const reviewScope = councilReviewScope(report);
    const cited = report.groups?.[0]?.findings[0]?.source;
    if (reviewScope && cited) {
      const review = button(t("assistant-council-review"), () => void execute("/review", "review", undefined,
        { scope: reviewScope, council: plan, label: t("assistant-council-review") }), "secondary compact");
      checks.push(active => {
        review.disabled = Boolean(active.busy) || busy() || active.dirty
          || active.chapter?.binding.document_id !== cited.document_id || !evidenceMatches(active.chapter, cited);
      });
      next.push(review);
    }
    if (next.length) {
      const row = element("div", undefined, "assistant-council-next");
      row.append(...next);
      card.append(row);
    }
    return card;
  }

  function response(turn) {
    const reply = turn.reply;
    const result = element("div", undefined, "assistant-answer");
    if (reply.kind === "action") {
      return actionResponse(turn);
    } else if (reply.kind === "comparison") {
      return comparisonResponse(reply.trial, turn.context);
    } else if (reply.kind === "proposal") {
      const ticket = { project, id: conversation.id };
      if (reply.reference.kind === "creation") return creationResponse(reply, ticket);
      return proposalResponse(turn, ticket);
    } else if (reply.kind === "knowledge") {
      if (!reply.records.length) result.append(element("p", t("assistant-no-knowledge")));
      for (const item of reply.records) {
        result.append(element("p", item.title), ...item.evidence.map(source => safeLink(source, t("editorial-go"))));
      }
    } else if (reply.kind === "diagnostics") {
      result.append(element("p", t(!reply.complete ? "assistant-diagnostics-partial"
        : reply.findings.length ? "diagnostics" : "assistant-diagnostics-empty")));
      for (const item of reply.findings) result.append(safeLink(item.source, item.quote));
    } else if (reply.kind === "discussion") {
      const item = discussions.get(reply.run);
      if (item) result.append(element("p", item.response.answer), element("small", t(`editorial-conclusion-${item.response.conclusion}`)));
      if (item?.configuration.route.provider === "mock") result.append(element("small", t("editorial-simulation")));
    } else if (reply.kind === "review") {
      const key = reportKey(reply.review, reply.compare_to);
      const view = reports.get(key);
      result.append(view ? reportCard(view, turn.id, transcriptChecks)
        : element("p", t(unavailableReports.has(key) ? "assistant-review-unavailable" : "editorial-loading"), "muted"));
    } else if (reply.kind === "council") {
      result.append(councilCard(reply.plan, turn.id, transcriptChecks));
    } else if (reply.kind === "opinion") {
      result.append(...opinionResponse(turn));
    } else if (reply.kind === "notice") {
      result.append(element("p", t(`assistant-${reply.code.replaceAll("_", "-")}`)));
      if (reply.code === "impact") result.append(button(t("assistant-open-impact"), () => openImpact()));
    } else {
      result.append(element("p", reply.text));
      if (reply.execution?.receipt?.outcome === "incomplete") result.append(element("small", t("assistant-answer-cut")));
      if (reply.simulated) result.append(element("small", t("editorial-simulation")));
      result.append(...given(reply.execution));
      for (const item of reply.references) result.append(safeLink(item.source, item.quote));
    }
    return result;
  }

  function comparisonConfirmation(draft) {
    const card = element("div", undefined, "assistant-answer assistant-comparison");
    const task = draft.source.task;
    card.append(element("strong", t(`model-trial-task-${task}`)));
    const scope = task === "insert" ? "insertion" : draft.scope.kind;
    card.append(element("p", `${t(`editorial-scope-${scope}`)} · ${draft.before.title}`, "muted"));
    if (draft.summary) {
      const normalized = draft.summary.trim().replace(/\s+/gu, " ");
      card.append(element("blockquote", normalized.length > 180 ? `${normalized.slice(0, 179)}…` : normalized));
    }
    const locked = busy() || Boolean(draft.trial);
    const models = draft.connections.flatMap(connection => connection.models.map(model => ({ connection, model })));
    for (const [index, row] of draft.rows.entries()) {
      const line = element("div", undefined, "assistant-comparison-config");
      const model = element("select");
      const effort = element("select");
      let position = 0;
      for (const connection of draft.connections) {
        const group = element("optgroup");
        group.label = connection.name ?? t(`model-trial-connection-${connection.id}`, connection.id);
        for (const name of connection.models) {
          const label = draft.connections.length > 1 ? `${name} · ${group.label}` : name;
          const option = element("option", label);
          option.value = String(position++);
          group.append(option);
        }
        model.append(group);
      }
      model.value = String(models.findIndex(option => option.connection.id === row.connection && option.model === row.model));
      const updateEfforts = () => {
        const connection = models[Number(model.value)].connection;
        if (!connection.efforts.includes(row.effort)) row.effort = null;
        effort.replaceChildren(...["", ...connection.efforts].map(level => {
          const option = element("option", level ? t(`chatgpt-effort-${level}`, level) : t("assistant-comparison-effort-default"));
          option.value = level;
          return option;
        }));
        effort.value = row.effort ?? "";
      };
      updateEfforts();
      model.disabled = effort.disabled = locked;
      model.addEventListener("change", () => {
        const selected = models[Number(model.value)];
        row.connection = selected.connection.id;
        row.model = selected.model;
        updateEfforts();
      });
      effort.addEventListener("change", () => { row.effort = effort.value || null; });
      const number = formatNumber(index + 1);
      for (const [key, select] of [["model-trial-model", model], ["model-trial-effort", effort]]) {
        const field = element("label", undefined, "form-row");
        const label = `${t(key)} ${number}`;
        select.setAttribute("aria-label", label);
        field.append(element("span", select === effort ? t("assistant-comparison-effort") : label), select);
        line.append(field);
      }
      if (draft.rows.length > MIN_CONFIGURATIONS) {
        const remove = button("×", () => { draft.rows.splice(index, 1); render(); }, "secondary compact assistant-comparison-remove");
        remove.disabled = locked;
        remove.setAttribute("aria-label", `${t("model-trial-remove")} ${number}`);
        line.append(remove);
      }
      card.append(line);
    }
    if (draft.rows.length < MIN_CONFIGURATIONS) card.append(element("p", t("assistant-comparison-needs-models"), "muted"));
    if (draft.rows.length >= MIN_CONFIGURATIONS && draft.rows.length < MAX_CONFIGURATIONS) {
      const next = nextComparisonConfiguration(draft.connections, draft.rows);
      if (next) {
        const add = button(`+ ${t("model-trial-add")}`, () => {
          const choice = nextComparisonConfiguration(draft.connections, draft.rows);
          if (choice) { draft.rows.push(choice); render("follow"); }
        }, "text-button");
        add.disabled = locked;
        card.append(add);
      }
    }
    if (draft.error) {
      const error = element("p", draft.error, "model-trial-run-error");
      error.setAttribute("role", "alert");
      card.append(error);
    }
    const start = button(t("assistant-comparison-start"), () => void confirmComparison(draft), "primary compact");
    const cancel = button(t("cancel"), () => { draftComparison = undefined; render(); }, "text-button");
    start.disabled = busy() || draft.rows.length < MIN_CONFIGURATIONS;
    cancel.disabled = busy();
    const actions = element("div", undefined, "assistant-comparison-actions");
    actions.append(start, cancel);
    card.append(actions);
    return card;
  }

  function comparisonResponse(id, scope) {
    const card = element("div", undefined, "assistant-answer assistant-comparison");
    const trial = comparisons.get(id);
    const projectId = project;
    const running = comparison.outside(id, projectId);
    const completed = trial?.variants.filter(variant => variant.finished).length ?? 0;
    const status = running ? "running" : trial === null ? "missing" : !trial ? "loading"
      : completed === trial.variants.length && completed ? "ready" : completed ? "partial" : "waiting";
    card.append(element("strong", t(trial ? `model-trial-task-${trial.task}` : "model-trial-title")));
    if (scope) card.append(element("small", [t(`editorial-scope-${scope.target.kind}`), trial?.title].filter(Boolean).join(" · "), "muted"));
    const state = element("p", t(`assistant-comparison-${status}`), "muted");
    state.setAttribute("role", "status");
    card.append(state);
    if (comparisonErrors.has(id)) card.append(element("p", comparisonErrors.get(id), "model-trial-run-error"));
    if (!running && trial) {
      const actions = element("div", undefined, "assistant-comparison-actions");
      if (completed && trial.revealed) {
        actions.append(button(t("assistant-comparison-pdf"),
          () => void comparison.download(id, projectId, true).catch(notify), "primary compact"));
      } else if (completed) {
        const exportOptions = element("details", undefined, "assistant-comparison-export");
        const trigger = element("summary", t("assistant-comparison-pdf"), "button primary compact");
        const menu = element("div", undefined, "assistant-comparison-export-menu");
        for (const [key, includeModels] of [["assistant-comparison-pdf-named", true], ["assistant-comparison-pdf-blind", false]]) {
          menu.append(button(t(key), () => {
            exportOptions.open = false;
            trigger.focus();
            void comparison.download(id, projectId, includeModels).catch(notify);
          }, "secondary compact"));
        }
        exportOptions.addEventListener("keydown", event => {
          if (event.key === "Escape" && exportOptions.open) {
            event.preventDefault();
            exportOptions.open = false;
            trigger.focus();
          }
        });
        exportOptions.append(trigger, menu);
        actions.append(exportOptions);
      }
      actions.append(button(t(completed ? "assistant-comparison-view" : "model-trial-open"),
        () => void comparison.open(id, projectId).catch(notify), completed ? "text-button" : "secondary compact"));
      card.append(actions);
    }
    return card;
  }

  /** The action read from a message: where it applies and how to run it. */
  /** Asks which scene is meant, with a button for each when they are few. */
  function whichScene(scenes = []) {
    const names = scenes.map((scene, index) => sceneName(scene) ?? `${t("scene")} ${formatNumber(index + 1)}`);
    const options = names.length >= 2 && names.length <= 6 && new Set(names).size === names.length
      && names.every(name => name.length <= 80) ? names : null;
    return { kind: "clarify", question: t("assistant-which-scene"), ...(options ? { options, recommended: false } : {}) };
  }

  function interpretedAction(turn) {
    const { action, scope } = turn.reply;
    const asked = turn.reply.request ?? turn.text;
    const label = t(`assistant-action-${action.kind.replaceAll("_", "-")}`);
    const editorScene = scope.scene_id ?? null;
    // A scene is named by its number in the revision the message was about,
    // which is the open one whenever the action can run.
    const target = () => action.scope === "selection" || action.kind === "opinion" ? scope : action.scope === "scene"
      ? { kind: "scene", scene_id: viewFor(turn).scenes?.[action.scene - 1]?.id } : activeScope(editorScene);
    const ready = current => {
      const active = viewFor(turn, current);
      return !busy() && !active.dirty && active.assisted
        && (active.editScene ?? null) === editorScene && turn.source && evidenceMatches(active.chapter, turn.source);
    };
    const run = async () => {
      if (!ready(context())) return;
      const view = viewFor(turn);
      const origin = view.left ? view : undefined;
      if (action.kind === "revise") {
        try { await stageInterpretedEdit(asked, target(), turn.source, label, origin); }
        catch (error) { notify(error); }
        return;
      }
      const intent = action.kind === "question" ? "ask" : action.kind;
      await execute(asked, intent, undefined, { scope: target(), title: action.title, label, book: action.scope === "book", origin, until: turn.id });
    };
    const locate = () => {
      if (action.scope === "book") return t("editorial-scope-book");
      const { kind, scene_id } = target();
      const chapter = turn.source && chapterName(turn.source.document_id);
      if (kind === "chapter") return chapter || t("editorial-scope-chapter");
      const view = viewFor(turn);
      const scenes = turn.source && evidenceMatches(view.chapter, turn.source) ? view.scenes ?? [] : [];
      const index = action.scope === "scene" ? action.scene - 1 : scenes.findIndex(scene => scene.id === scene_id);
      const part = kind === "scene" && index >= 0 ? sceneName(scenes[index]) ?? `${t("scene")} ${formatNumber(index + 1)}`
        : t(`editorial-scope-${kind}`);
      return [chapter, part].filter(Boolean).join(" · ");
    };
    const location = locate();
    return { label, location, editorScene, ready, run };
  }

  /** Reads what a proposal changes, once for each decision about it. */
  function changesOf(reply) {
    const key = `${reply.reference.sha256}/${reply.status}`;
    if (!proposalChanges.has(key)) {
      const projectId = project;
      proposalChanges.set(key, null);
      void request("proposal_changes", { proposal: reply.reference }, projectId).then(view => {
        if (project !== projectId || !view?.groups?.length) return;
        proposalChanges.set(key, view);
        // The card is taller than the line it replaces.
        render("follow");
      }).catch(() => { /* The plain line stays. */ });
    }
    return proposalChanges.get(key);
  }

  function proposalResponse(turn, ticket) {
    const { reply } = turn;
    const result = element("div", undefined, "assistant-answer");
    const open = () => void openProposal(reply, ticket).catch(notify);
    const view = changesOf(reply);
    if (!view) {
      result.append(element("p", t(`assistant-proposal-${reply.status}`)));
      if (reply.simulated) result.append(element("small", t("editorial-simulation")));
      result.append(button(t("rewrite-changes"), open));
      return result;
    }
    // A later proposal for the same chapter took the place of one still undecided.
    const later = turns().slice(turns().indexOf(turn) + 1).some(next => next.reply.kind === "proposal"
      && next.reply.reference.kind !== "creation" && next.source?.document_id === turn.source?.document_id);
    if (view.message) result.append(element("p", view.message));
    if (reply.simulated) result.append(element("small", t("editorial-simulation")));
    const state = reply.status === "ready" && later ? "earlier" : reply.status;
    const card = proposalCard({ element, button: (label, action, kind) => {
      const control = button(label, action, kind);
      // An undecided proposal only opens on the text it was written for.
      if (reply.status === "ready") transcriptChecks.push(active => {
        control.hidden = active.chapter?.binding.document_id === turn.source?.document_id && !evidenceMatches(active.chapter, turn.source);
      });
      return control;
    }, remember: (key, className, open = false) => rememberedPanel(`${turn.id}/${key}`, open, className) },
    { groups: view.groups, state, open, decision: state === "ready" ? decision(turn, ticket, shownWhole(view.groups)) : null });
    result.append(card);
    return result;
  }

  function opinionResponse(turn) {
    const { opinion, taken = [], simulated, execution } = turn.reply;
    const applied = taken.some(item => item.status === "applied");
    const parts = opinionCard(element, {
      opinion,
      statusOf: index => taken.find(item => item.version === index)?.status,
      tools: version => [copyButton(version.text)],
      preview: (version, kind) => {
        const open = () => previewVersion(turn, version).catch(notify);
        const control = button(t(`opinion-preview-${version.kind}`), open, kind);
        const again = button(t(`opinion-compare-${version.kind}`), open, "secondary compact");
        transcriptChecks.push(active => {
          // A version replaces the exact text it was written for. Once that
          // has changed, the author says which passage it is about.
          const current = stillCurrent(active, turn.source);
          control.hidden = !current;
          again.hidden = current || applied;
          control.disabled = again.disabled = busy() || preparing || Boolean(active.dirty);
        });
        return [control, again];
      },
    });
    if (!applied) {
      const changed = element("p", t("opinion-changed"), "muted");
      transcriptChecks.push(active => { changed.hidden = stillCurrent(active, turn.source); });
      parts.push(changed);
    }
    if (simulated) parts.push(element("small", t("editorial-simulation")));
    parts.push(...given(execution));
    return parts;
  }

  /** Compares one version of an opinion with the manuscript. It becomes a
   * proposal like any other change, and the author decides on it there. */
  async function previewVersion(turn, version) {
    const active = context();
    if (busy() || preparing || active.dirty) return;
    const ticket = { project, id: conversation.id };
    let passage;
    if (!stillCurrent(active, turn.source)) {
      if (!active.selection || active.chapter?.binding.document_id !== turn.source?.document_id) throw new Error(t("opinion-changed"));
      passage = { binding: active.chapter.binding,
        scope: { kind: "selection", scene_id: active.editScene ?? null, selection_utf16: active.selection } };
    }
    preparing = true;
    update();
    try {
      const row = await request("take_version", { id: ticket.id, turn: turn.id, version: version.index, ...(passage ? { passage } : {}) }, ticket.project);
      if (project !== ticket.project || conversation?.id !== ticket.id) return;
      conversation = row;
      render();
      const { reference } = row.turns.find(item => item.id === turn.id).reply.taken.find(item => item.version === version.index);
      await openProposal({ reference, status: "ready", version: t(`opinion-version-${version.kind}`) }, ticket);
    } finally {
      preparing = false;
      update();
    }
  }

  /** Rejects a proposal, or accepts the changes selected in it. */
  function decision(turn, ticket, whole) {
    const { reply } = turn;
    const row = element("div", undefined, "proposal-decision");
    const decide = accept => void decideProposal(reply, ticket, accept).catch(notify);
    const reject = button(t("proposal-reject"), () => decide(false), "secondary compact");
    // Nothing is accepted unseen: a change the card does not show whole opens first.
    const unseen = () => !whole && !proposalSelection(reply.reference)?.reviewed;
    const accept = button(t("proposal-accept"), () => unseen() ? void openProposal(reply, ticket).catch(notify) : decide(true), "primary compact");
    row.append(reject, accept);
    transcriptChecks.push(active => {
      // The decision is about the exact text the proposal was written for.
      row.hidden = !stillCurrent(active, turn.source);
      const selected = proposalSelection(reply.reference);
      const partial = selected && selected.count < selected.total;
      accept.textContent = unseen() ? t("proposal-review") : partial ? `${t("proposal-accept")} ${formatNumber(selected.count)} / ${formatNumber(selected.total)}` : t("proposal-accept");
      reject.disabled = busy() || Boolean(active.dirty);
      accept.disabled = reject.disabled || selected?.count === 0;
    });
    return row;
  }

  /** Another try at a reply, or null when it cannot be asked for again. */
  function againFor(turn) {
    const { reply } = turn;
    if (reply.kind === "action") {
      return reply.action.kind === "clarify" ? null : { help: t("rewrite-regenerate"), ...interpretedAction(turn) };
    }
    if (reply.kind === "proposal" && reply.reference.kind !== "creation") {
      return reply.status !== "ready" ? null : {
        help: t("rewrite-regenerate-help"),
        ready: active => !busy() && !active.dirty && stillCurrent(active, turn.source),
        run: () => regenerateProposal(reply, { project, id: conversation.id }),
      };
    }
    if (reply.kind === "opinion" && !stillCurrent(context(), turn.source)) return null;
    if (reply.kind === "proposal" ? reply.status !== "ready" : !(["text", "opinion"].includes(reply.kind) && reply.execution)) return null;
    // A request Plume interpreted keeps the scope it was understood with.
    const action = turns().slice(0, turns().indexOf(turn)).findLast(item => item.reply.kind === "action"
      && item.reply.action.kind !== "clarify" && interpretedAction(item).label === turn.text);
    if (action) return { help: t("rewrite-regenerate"), ...interpretedAction(action) };
    // A command typed about a selection would now miss that selection.
    const command = assistantCommand(turn.text)?.intent;
    if (!["ask", "create_scene", "create_chapter"].includes(command) || turn.context?.target?.kind === "selection") return null;
    return { help: t("rewrite-regenerate"), ready: active => !busy() && active.assisted, run: () => route(turn.text) };
  }

  function copyButton(text) {
    const control = asIcon(button("", () => void copy(text).then(() => {
      asIcon(control, ICONS.copied, t("assistant-copied"));
      setTimeout(() => asIcon(control, ICONS.copy, t("copy")), 1500);
    }).catch(notify), "assistant-icon"), ICONS.copy, t("copy"));
    return control;
  }

  /** What can be done with a reply, and when it was given. */
  function replyFooter(turn, latest) {
    const { reply } = turn;
    if (reply.kind === "action" && reply.action.kind !== "clarify" && context().confirmActions) return null;
    const row = element("div", undefined, "assistant-reply-actions");
    const text = reply.kind === "text" ? reply.text : reply.kind === "discussion" ? discussions.get(reply.run)?.response.answer : "";
    if (text) row.append(copyButton(text));
    const again = latest && againFor(turn);
    if (again) {
      const control = asIcon(button("", () => void Promise.resolve(again.run()).catch(notify), "assistant-icon"), ICONS.again, t("rewrite-regenerate"));
      control.title = again.help;
      transcriptChecks.push(active => { control.disabled = !again.ready(active); });
      row.append(control);
    }
    if (turn.recorded_at_unix_ms) {
      const took = elapsedTime(turn.elapsed_ms ?? 0);
      row.append(element("span", [replyTime(turn.recorded_at_unix_ms), took].filter(Boolean).join(" · "), "assistant-reply-time"));
    }
    return row.children.length ? row : null;
  }

  /** The answers offered with a question still open, the preferred one first. */
  function answers({ question, options, recommended }) {
    const row = element("div", undefined, "assistant-choices");
    row.setAttribute("role", "group");
    row.setAttribute("aria-label", question);
    for (const [index, option] of options.entries()) {
      const answer = button(option, () => void execute(option, "interpret"),
        recommended && index === 0 ? "primary compact" : "secondary compact");
      transcriptChecks.push(() => { answer.disabled = busy(); });
      row.append(answer);
    }
    return row;
  }

  function actionResponse(turn) {
    const { action, simulated } = turn.reply;
    const result = element("div", undefined, "assistant-answer assistant-suggested-action");
    if (simulated) result.append(element("small", t("editorial-simulation")));
    if (action.kind === "clarify") {
      result.append(element("p", action.question || t("assistant-clarify")));
      if (action.options && turn.id === turns().at(-1)?.id && !pending && !edit) result.append(answers(action));
      return result;
    }
    const { label, location, editorScene, ready, run } = interpretedAction(turn);
    // Without the confirmation setting the action runs as soon as it is
    // read, so one still shown was stopped before it gave anything.
    if (!context().confirmActions) {
      result.append(element("p", t("assistant-interrupted"), "muted"));
      return result;
    }
    result.append(element("strong", action.title ? `${label} · ${action.title}` : label),
      element("small", location));
    const proceed = button(t("assistant-prepare-action"), () => void run());
    const stale = element("small", t("rewrite-stale"), "muted");
    transcriptChecks.push(active => {
      stale.hidden = Boolean(turn.source && evidenceMatches(active.chapter, turn.source)
        && (active.editScene ?? null) === editorScene && !active.dirty);
      proceed.disabled = !ready(active);
    });
    result.append(proceed, stale);
    return result;
  }

  function creationResponse(reply, ticket) {
    const result = element("div", undefined, "assistant-answer assistant-creation");
    const key = reply.reference.sha256;
    const draft = creationDrafts.get(key);
    if (reply.simulated) result.append(element("small", t("editorial-simulation")));
    if (reply.status !== "ready") {
      result.append(element("p", t(`assistant-proposal-${reply.status}`)));
      return result;
    }
    if (!draft) {
      result.append(element("p", t(unavailableReports.has(key) ? "rewrite-stale" : "editorial-loading"), "muted"));
      return result;
    }
    const preview = element("details", undefined, "assistant-creation-preview");
    preview.open = true;
    const chapter = `${t("chapter")} ${formatNumber(draft.chapter)}`;
    preview.append(element("summary", draft.scene == null ? chapter : `${chapter} · ${t("scene")} ${formatNumber(draft.scene)}`),
      markedDraft(draft.inserted_text, draftChecks.get(key)?.problems ?? []));
    const decide = async status => {
      if (busy() || decidingCreations.has(key) || context().projectId !== ticket.project) return;
      decidingCreations.add(key);
      update();
      try {
        if (status === "applied" && !await applyCreation(key, ticket.project)) return;
        await editStatus(ticket, reply.reference, status);
      } catch (error) { notify(error); }
      finally { decidingCreations.delete(key); update(); }
    };
    const accept = button(t("assistant-insert-draft"), () => void decide("applied"));
    const reject = button(t("rewrite-reject"), () => void decide("rejected"), "text-button");
    const compare = button(t("draft-check"), () => void checkDraft(key).catch(notify), "secondary");
    compare.title = t("draft-check-help");
    transcriptChecks.push(() => { accept.disabled = reject.disabled = compare.disabled = busy() || decidingCreations.has(key); });
    const checked = draftChecks.get(key);
    result.append(preview, ...(checked ? [checkedDraft(checked)] : []), accept, compare, reject);
    return result;
  }

  /** A draft with the words that contradict the story bible marked. */
  function markedDraft(text, problems) {
    const clear = new Set(problems.filter(item => !item.possible).flatMap(item => item.quotes));
    const places = [...new Set(problems.flatMap(item => item.quotes))]
      .map(quote => [text.indexOf(quote), quote.length, clear.has(quote) ? undefined : "possible"]).filter(([start]) => start >= 0).sort((a, b) => a[0] - b[0]);
    if (!places.length) return element("div", text, "assistant-creation-text");
    const shown = element("div", undefined, "assistant-creation-text");
    let at = 0;
    for (const [start, length, level] of places) {
      if (start + length <= at) continue;
      const from = Math.max(start, at);
      shown.append(element("span", text.slice(at, from)), element("mark", text.slice(from, start + length), level));
      at = start + length;
    }
    shown.append(element("span", text.slice(at)));
    return shown;
  }

  /** What a draft contradicts: its words, then the fact and the passage that tells it. It is not in
   * the book yet, so its words lead nowhere and nothing is kept of its points. */
  function checkedDraft(check) {
    const report = element("section", undefined, "draft-check");
    const count = check.problems.filter(item => !item.possible).length;
    const possible = check.problems.length > count;
    if (check.simulated) report.append(element("small", t("editorial-simulation")));
    report.append(element("strong", count ? t(count === 1 ? "draft-check-one" : "draft-check-many", { count }) : t(possible ? "draft-check-none-clear" : "draft-check-none")));
    for (const [index, item] of check.problems.entries()) {
      // The clear ones come first.
      if (possible && index === count) report.append(element("strong", t("draft-check-possible"), "draft-check-possible"));
      report.append(problemRow(element, item, undefined, ({ source, words }) => {
        const link = safeLink(source, chapterName(source.document_id) ?? t("editorial-go"), transcriptChecks, undefined, "text-button");
        if (words) link.title = words;
        return link;
      }));
    }
    const note = (id, names) => { if (names.length) report.append(element("small", `${t(id)} ${names.join(", ")}`)); };
    note("draft-check-pages", check.pages.map(page => page.name));
    note("draft-check-left-out", check.left_out);
    note("draft-check-changed", check.changed);
    if (check.dropped) report.append(element("small", t("draft-check-dropped", { count: check.dropped })));
    return report;
  }

  function authorMessage(text) {
    const command = assistantCommand(text);
    if (!command) return element("p", text, "assistant-author");
    const message = element("div", undefined, "assistant-author assistant-command-message");
    message.append(element("code", `/${command.name}`, "assistant-command-label"));
    if (command.instruction) message.append(element("p", command.instruction));
    return message;
  }

  /** Draws the conversation again. `place` says what to show of it, see `restoreReading`. */
  function render(place) {
    const before = historyTab ? null : readingPosition(scroll, messages);
    transcriptChecks.length = 0;
    messages.hidden = Boolean(historyTab);
    messages.replaceChildren();
    const shown = [...turns()];
    if (pending && !pending.quiet && draftComparison?.ticket !== pending && turns().at(-1)?.id !== pending.turnId) shown.push({ text: pending.text });
    else if (edit && !edit.recorded) shown.push({ text: edit.text });
    // An action that ran without a confirmation is a step on the way to its
    // result: neither the step nor its name is part of the conversation.
    const names = (turn, next) => turn?.reply?.kind === "action" && turn.reply.action.kind !== "clarify"
      && !context().confirmActions && next?.text === interpretedAction(turn).label;
    const after = checkPlace && checkPlace.conversation === conversation?.id ? Math.min(checkPlace.after, shown.length) : -1;
    const placeCheck = index => { if (index === after) messages.append(sceneChecks.card); };
    placeCheck(0);
    for (const [index, turn] of shown.entries()) {
      if (!names(shown[index - 1], turn)) messages.append(authorMessage(turn.text));
      if (turn.reply && following?.id !== turn.id && !names(turn, shown[index + 1])) {
        const answer = response(turn);
        const footer = replyFooter(turn, index === shown.length - 1 && !following);
        if (footer) answer.append(footer);
        messages.append(answer);
      }
      placeCheck(index + 1);
    }
    if (draftComparison && !turns().some(turn => turn.id === draftComparison.ticket.turnId)) {
      messages.append(authorMessage(draftComparison.ticket.text), comparisonConfirmation(draftComparison));
    }
    drawHistory();
    update();
    // The card may be back after a while.
    if (checkShown()) sceneChecks.follow();
    if (before) restoreReading(scroll, messages, before, place);
  }

  function closeHistory(toEnd = false) {
    historyTab = historyReport = undefined;
    historyVersion += 1;
    render(toEnd ? "end" : undefined);
    if (!toEnd) scroll.scrollTop = conversationScroll;
  }

  async function showHistory(tab) {
    const projectId = projectReady();
    if (!projectId || busy()) return;
    if (!historyTab) conversationScroll = scroll.scrollTop;
    historyTab = tab;
    historyRows = historyReport = historyError = undefined;
    const stamp = ++historyVersion;
    const documentId = context().chapter?.binding.document_id;
    render();
    scroll.scrollTop = 0;
    $("assistant-history-list").querySelector('[aria-pressed="true"]')?.focus();
    try {
      const rows = tab === "conversations" ? await request("list", {}, projectId)
        : await editorial("history", { document_id: documentId }, projectId);
      if (stamp === historyVersion && context().projectId === projectId) historyRows = rows;
    } catch (error) {
      if (stamp === historyVersion) historyError = error?.message ?? String(error);
    }
    if (stamp === historyVersion) { drawHistory(); update(); }
  }

  async function openSavedReview(id) {
    if (busy() || historyTab !== "reviews") return;
    const stamp = ++historyVersion;
    try {
      const view = await getReview(id, project);
      if (stamp !== historyVersion) return;
      historyScroll = scroll.scrollTop;
      historyReport = view;
      historyError = undefined;
      drawHistory();
      update();
      scroll.scrollTop = 0;
      $("assistant-history-list").querySelector("button")?.focus();
    } catch (error) {
      if (stamp === historyVersion) notify(error);
    }
  }

  function historyIcon(label, path, action) {
    return asIcon(button("", action, "assistant-icon"), path, label);
  }

  function drawHistory() {
    const list = $("assistant-history-list");
    const focusTab = list.ownerDocument?.activeElement?.dataset.historyTab;
    list.hidden = !historyTab;
    list.replaceChildren();
    historyChecks.length = 0;
    if (!historyTab) return;
    if (historyReport) {
      const view = historyReport;
      const back = button(t("assistant-back-to-reviews"), () => {
        historyReport = undefined;
        drawHistory();
        update();
        scroll.scrollTop = historyScroll;
        list.querySelector('[aria-pressed="true"]')?.focus();
      }, "text-button");
      const attach = button(t("assistant-use-report"), () => attachReview(view), "text-button");
      historyChecks.push(() => { attach.disabled = busy(); });
      list.append(back, reportCard(view, `saved/${view.review.id}`, historyChecks), attach);
      return;
    }
    const nav = element("div", undefined, "assistant-history-tabs");
    for (const [tab, label] of [["conversations", "assistant-conversations"], ["reviews", "assistant-saved-reviews"]]) {
      const control = button(t(label), () => void showHistory(tab), "text-button");
      control.setAttribute("aria-pressed", String(historyTab === tab));
      control.dataset.historyTab = tab;
      nav.append(control);
    }
    list.append(nav);
    if (focusTab) nav.querySelector(`[data-history-tab="${focusTab}"]`)?.focus();
    if (!historyRows?.length) {
      const message = historyError || t(!historyRows ? "editorial-loading"
        : historyTab === "reviews" ? "editorial-empty-history" : "assistant-empty-conversations");
      list.append(element("p", message, "muted"));
    }
    // Rows by day, newest first: only the latest day and the open conversation's start open.
    const byDay = (stampOf, draw) => historyDays(historyRows ?? [], stampOf).forEach((day, index) => {
      const group = element("details", undefined, "assistant-history-day");
      const key = `${historyTab}/${day.key}`;
      group.open = openDays.get(key) ?? (index === 0 || day.rows.some(row => row.id === conversation?.id));
      group.addEventListener("toggle", () => openDays.set(key, group.open));
      const summary = element("summary");
      summary.append(element("span", dayLabel(day)), element("small", formatNumber(day.rows.length), "muted"));
      group.append(summary, ...day.rows.map(draw));
      list.append(group);
    });
    if (historyTab === "reviews") {
      byDay(row => row.created_at_unix_ms, row => {
        const label = `${t(`editorial-scope-${row.scope.target.kind}`)} · ${historyTime(row.created_at_unix_ms)}`;
        const open = button(row.title || label, () => void openSavedReview(row.id), "assistant-history-entry");
        if (Number.isFinite(row.created_at_unix_ms)) open.title = editorialDate(row.created_at_unix_ms);
        if (row.title) open.append(element("small", label, "muted"));
        return open;
      });
      list.append(button(t("assistant-review-options"), openReviewOptions, "text-button"));
      return;
    }
    byDay(row => row.updated, row => {
      const item = element("div", undefined, "assistant-history-row");
      const open = button("", () => void getConversation(row.id), "assistant-history-entry timed");
      const name = element("span", row.title || t("rewrite-new"));
      const time = element("small", historyTime(row.updated), "assistant-history-time muted");
      if (Number.isFinite(row.updated)) time.title = editorialDate(row.updated);
      open.append(name, time);
      open.setAttribute("aria-current", row.id === conversation?.id ? "true" : "false");
      // Rename and delete show on hover or focus, beside the entry.
      const rename = historyIcon(t("assistant-rename"), "M10.5 2.5l3 3L6 13H3v-3z", () => {
        if (busy()) return;
        const input = element("input");
        input.value = row.title;
        input.maxLength = 100;
        input.setAttribute("aria-label", t("assistant-rename"));
        let done = false;
        const finish = async keep => {
          if (done) return;
          done = true;
          const title = input.value.trim();
          if (keep && title && title !== row.title && !busy()) {
            const projectId = project;
            try {
              const renamed = await request("rename", { id: row.id, title }, projectId);
              if (project !== projectId) return;
              if (conversation?.id === row.id) conversation = renamed;
              row.title = renamed.title;
            } catch (error) { notify(error); }
          }
          drawHistory();
          update();
        };
        input.addEventListener("keydown", event => {
          if (event.key === "Enter") { event.preventDefault(); void finish(true); }
          if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); void finish(false); }
        });
        input.addEventListener("blur", () => void finish(true));
        item.replaceChildren(input);
        input.focus();
        input.select();
      });
      const remove = historyIcon(t("assistant-delete"), "M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.6 8.5h5.8l.6-8.5", async () => {
        const projectId = project;
        if (busy()) return;
        if (!await confirm(t("assistant-delete"), t("assistant-delete-body"), t("assistant-delete"))) return;
        try {
          await request("delete", { id: row.id }, projectId);
          if (project !== projectId) return;
          if (conversation?.id === row.id) {
            conversation = attached = followup = undefined;
            resetEdit();
          }
          if (historyTab === "conversations") historyRows = historyRows?.filter(item => item.id !== row.id);
          render();
        } catch (error) { notify(error); }
      });
      const actions = element("span", undefined, "assistant-history-actions");
      actions.append(rename, remove);
      historyChecks.push(() => { rename.disabled = remove.disabled = busy(); });
      item.append(open, actions);
      return item;
    });
  }

  function newConversation() {
    resetCommit?.();
    if (busy()) return;
    $("rewrite-actions").open = false;
    version += 1;
    conversation = attached = followup = failed = lastError = undefined;
    draftComparison = undefined;
    if (!checkPlace?.conversation) checkPlace = undefined;
    resetEdit();
    closeHistory(true);
    $("rewrite-instruction").focus();
  }

  $("assistant-history").addEventListener("click", () => {
    if (historyTab) { closeHistory(); $("assistant-history").focus(); }
    else void showHistory("conversations");
  });
  $("rewrite-open-conversation").addEventListener("click", () => {
    if (busy()) return;
    $("rewrite-actions").open = false;
    if (!context().assisted) enter();
    void showHistory("conversations");
  });
  for (const id of ["assistant-new", "rewrite-reset"]) $(id).addEventListener("click", newConversation);
  $("assistant-retry").addEventListener("click", () => {
    if (!failed || busy()) return;
    const text = failed;
    lastError = failed = undefined;
    render();
    retry(text);
  });
  $("assistant-attached-review").addEventListener("click", () => { clearReview(); $("rewrite-instruction").focus(); });
  function prepareCommand(text) {
    const active = context();
    if (pending || active.editingBusy) return;
    $("rewrite-actions").open = false;
    if (!active.assisted) enter();
    if (historyTab) closeHistory();
    if (!prompt(text)) $("rewrite-instruction").focus();
    drawStart();
  }
  // Each one prepares a task: the author reads it, completes it and sends it.
  $("assistant-start-review").addEventListener("click", () => prepareCommand(`/review ${t("assistant-evaluate")}`));
  $("assistant-start-check").addEventListener("click", () => route("/check"));
  $("assistant-start-discuss").addEventListener("click", () => prepareCommand(`${t("assistant-start-discuss-text")} `));
  $("rewrite-instruction").addEventListener("input", () => drawStart());
  $("rewrite-review-action").addEventListener("click", () => prepareCommand(evaluationPrompt(context())));
  $("assistant-new-comparison").addEventListener("click", () => prepareCommand("/compare "));
  $("assistant-create-scene").addEventListener("click", () => prepareCommand("/create scene"));
  $("assistant-create-chapter").addEventListener("click", () => prepareCommand("/create chapter"));
  return { reset, render, update, route, startEdit, append, editStatus, cancel, reloadCouncils,
    editFailed: (error, text) => { lastError = error; failed = text; render(); },
    followEdit,
    status: () => ({ pending: Boolean(pending), active: activeRun, stopping: Boolean(activeRun?.stopping) }),
    attachReview, clearReview, hasReview: () => Boolean(attached), aimsAtSelection: text => aimsAtSelection(text, context(), Boolean(attached)),
    showCheck, checkShown,
    recordReview: async (text, result) => {
      const ticket = await startEdit(text, context().chapter?.binding);
      reports.set(result.review.id, result);
      await append(ticket, { kind: "review", review: result.review.id, compare_to: null });
    },
  };
}
