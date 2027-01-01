import test from "node:test";
import assert from "node:assert/strict";
import { replyTime } from "../frontend/history-days.mjs";
import { readFileSync } from "node:fs";
import { aimsAtSelection, assistantCommand, assistantCommandHints, assistantIntent, assistantSummary, assistantScope, councilChoice, councilCoverage, councilDecisions, councilProblem, councilReviewScope, councilRoleName, createAssistant, creationTarget, creationTitle, designatesScene, recommendationIndex } from "../frontend/assistant.mjs";
import { elapsedTime } from "../frontend/localization.mjs";

test("the commit hint requires Git and accepts an optional literal message", () => {
  assert.ok(assistantCommandHints("/com", true).includes("commit"));
  assert.deepEqual(assistantCommandHints("/com", false), ["compare", "compare-reviews"]);
  assert.ok(!assistantCommandHints("/").includes("commit"));
  assert.equal(assistantIntent("/commit"), "commit");
  assert.deepEqual(assistantCommand("/commit Revoir le quai"), {
    name: "commit", intent: "commit", instruction: "Revoir le quai",
  });
});
import { comparisonDraft, createChatComparisons } from "../frontend/chat-comparison.mjs";
import { inlineEditorialReport } from "../frontend/editorial-review.mjs";

test("slash hints match command prefixes and subcommands without consuming an instruction", () => {
  const all = assistantCommandHints("/");
  assert.deepEqual(all.slice(0, 3), ["review", "create scene", "create chapter"]);
  const needsInstruction = new Set(["rewrite", "insert", "ask", "opinion", "discuss", "apply"]);
  for (const command of all) {
    const example = needsInstruction.has(command) ? `/${command} Example` : `/${command}`;
    assert.notEqual(assistantIntent(example), "command_help", example);
  }
  assert.deepEqual(assistantCommandHints(" /Revie"), ["review"]);
  assert.deepEqual(assistantCommandHints("/crea"), ["create scene", "create chapter"]);
  assert.deepEqual(assistantCommandHints("/create "), ["create scene", "create chapter"]);
  assert.deepEqual(assistantCommandHints("/create  ch"), ["create chapter"]);
  for (const text of ["/review ", "/rewrite tighten the pacing", "/create scene named The quay", "/inexistent", "A slash /review", "/review\n"]) {
    assert.deepEqual(assistantCommandHints(text), [], text);
  }
});

test("slash commands route directly and ordinary wording goes to interpretation", () => {
  const examples = [
    ["/review", "review"],
    ["/ask Why does this dialogue feel unnatural?", "ask"],
    ["/rewrite Réécris le début.\nGarde la voix de Mara.", "edit"],
    ["/insert Add a description of the harbour.", "insert"],
    ["/create scene appelée La vie est belle", "create_scene"],
    ["/create chapter", "create_chapter"],
    ["/knowledge Quel âge a Maëlle ?", "knowledge"],
    ["/diagnostics", "diagnostics"],
    ["/discuss Développe la première recommandation.", "followup"],
    ["/apply Apply the second suggestion to this passage.", "recommendation_edit"],
    ["/compare", "compare"],
    ["/summarize", "summarize"],
    ["/rewiew", "command_help"],
    ["/create", "command_help"],
    ["Something about the scene.", "interpret"],
    ["Could you rewrite this passage?", "interpret"],
    ["crée une nouvelle scène appelé La vie est belle", "interpret"],
    ["écrrit le chapitr suivan", "interpret"],
  ];
  for (const [request, expected] of examples) assert.equal(assistantIntent(request), expected, request);
});

test("creation keeps the original title and typography", () => {
  assert.equal(creationTitle("crée une nouvelle scène appelé La vie est belle"), "La vie est belle");
  assert.equal(creationTitle("Créer un chapitre intitulé « L’été d’après », dans le port"), "L’été d’après");
  assert.equal(creationTitle("Write the next chapter"), null);
  assert.equal(creationTitle("Write a scene about a boy named Jules"), null);
});

test("creation targets use the current scene or chapter without overwriting existing numbered units", () => {
  const active = { chapter: { text: "Draft" }, chapterNumber: 1, editScene: "one",
    chapters: [{ file_name: "chapter 1.md" }, { file_name: "chapter 2.md" }],
    scenes: [{ id: "one" }, { id: "two" }] };
  assert.deepEqual(creationTarget("Write next scene.", "create_scene", active), { kind: "scene", after_scene_id: "one" });
  assert.equal(creationTarget("Écrit la scène 2", "create_scene", active), null);
  assert.deepEqual(creationTarget("Écrit la scène 3", "create_scene", active), { kind: "scene", after_scene_id: "two" });
  assert.deepEqual(creationTarget("Write next chapter.", "create_chapter", active), { kind: "chapter", file_name: "chapter 3.md" });
  // In a saga, only the chapters of the open book count.
  const saga = { ...active, chapter: { text: "Draft", binding: { document_id: "b" } }, chapters: [
    { document_id: "a", book: "one", file_name: "One/chapter 2.md" }, { document_id: "b", book: "two", file_name: "Two/chapter 1.md" }] };
  assert.deepEqual(creationTarget("Write chapter 2.", "create_chapter", saga), { kind: "chapter", file_name: "chapter 2.md" });
});

test("scope and recommendation references remain explicit when context changes", () => {
  const view = { chapterNumber: 1, scenes: [{ id: "s1" }, { id: "s2" }], editScene: "s1", selection: { start: 5, end: 9 } };
  assert.deepEqual(assistantScope("Why this passage?", view),
    { kind: "selection", scene_id: "s1", selection_utf16: view.selection });
  assert.deepEqual(assistantScope("Evaluate this chapter", view), { kind: "chapter" });
  assert.deepEqual(assistantScope("Évalue la scène 2", view), { kind: "scene", scene_id: "s2" });
  assert.deepEqual(assistantScope("What do you think?", { ...view, selection: null }), { kind: "scene", scene_id: "s1" });
  assert.equal(assistantScope("Is chapter 1 consistent with chapter 2?", view), null);
  assert.equal(assistantScope("Compare scene 1 with scene 2", view), null);
  assert.equal(assistantScope("Rewrite scene 3", view), null);
  assert.equal(assistantScope("Evaluate this scene", { ...view, editScene: null }), null);
  assert.equal(assistantScope("Review the selected passage", { ...view, selection: null }), null);
  assert.equal(recommendationIndex("Développe la deuxième recommandation.", 3), 1);
  assert.equal(recommendationIndex("Explain recommendation 3.", 3), 2);
  assert.equal(recommendationIndex("Explain the recommendation.", 3), null);
});

class NodeStub {
  children = [];
  events = {};
  dataset = {};
  style = { setProperty: (name, value) => { this.style[name] = value; } };
  attributes = {};
  classList = { add() {} };
  constructor(text, tag) { this.textContent = text; this.tag = tag; }
  setAttribute(name, value) { this.attributes[name] = value; }
  getBoundingClientRect() { return { top: 0, bottom: 0 }; }
  focus() {}
  closest() { return this; }
  querySelector() { return null; }
  append(...children) { this.children.push(...children); }
  replaceChildren(...children) { this.children = children; }
  addEventListener(event, callback) { this.events[event] = callback; }
}

function assistantFixture({ billing = "local", progressOf, save, review, savedConversation, jump, run, interpret, comparison, summaries, councils, openImpact, openDecision, prepareEdit, stageInterpretedEdit, changes, regenerateProposal, copy, decideProposal, openProposal, takeVersion, chapterName, sceneChecks, notify = () => {}, proposalSelection = () => null, notes } = {}) {
  const nodes = new Map();
  const $ = id => {
    if (!nodes.has(id)) nodes.set(id, new NodeStub());
    return nodes.get(id);
  };
  const active = { projectId: "book", available: true, raw: "sample", title: "Chapter", chapter: { binding: { document_id: "ch", revision_id: "r", revision_sha256: "hash" } }, chapterNumber: 1,
    assisted: false, refreshPrompt() {} };
  const turns = [];
  const calls = [];
  const assistant = createAssistant({
    $, button: (text, click) => Object.assign(new NodeStub(text, "button"), { click }),
    element: (tag, text) => new NodeStub(text, tag), context: () => active, notify, comparison, summaries, councils, openImpact, openDecision, prepareEdit, stageInterpretedEdit, chapterName, sceneChecks, progressOf, notes,
    request: async (operation, args) => {
      calls.push(operation);
      if (operation === "list") return savedConversation ? [{ id: savedConversation.id, title: savedConversation.title }] : [];
      if (operation === "show") return savedConversation;
      if (operation === "proposal_changes" && changes) return changes(args.proposal);
      if (operation === "take_version" && takeVersion) await takeVersion(args);
      if (operation === "reserve_creation") return { grant_sha256: "grant" };
      if (args?.turn) turns.push(args.turn);
      return { id: "c", turns: [...turns] };
    },
    editorial: async operation => {
      calls.push(operation === "history" ? "review-history" : "saved-review");
      return operation === "history" ? [{ ...review.review, id: "previous" }] : review;
    },
    enter: () => { active.assisted = true; },
    save: save ?? (async () => true),
    preview: async turn => { calls.push(turn.kind); return { route: { billing_mode: billing }, run_id: "r" }; },
    run: run ?? (async turn => {
      calls.push("dispatch");
      if (turn.kind === "interpret") return interpret;
      if (turn.kind === "draft_creation") return {
        simulated: true, creation: { proposal_sha256: "hash", chapter: 1, scene: 2, inserted_text: "Un nouvel événement." },
      };
      return turn.kind === "evaluate" ? review : { answer: "Reply", references: [], execution: {}, scope: {} };
    }),
    approve: async () => { calls.push("consent"); return false; },
    clear: () => calls.push("clear"),
    prompt: text => { calls.push(text); return true; },
    retry: text => calls.push(`retry:${text}`),
    regenerateProposal, copy, decideProposal, openProposal, proposalSelection,
    resetEdit: () => calls.push("reset-edit"),
    jump: jump ?? (async () => {}),
  });
  assistant.reset();
  return { assistant, calls, active, $, status: () => $("assistant-status").textContent };
}

const settle = () => new Promise(resolve => setImmediate(resolve));

test("a submitted slash command enters Assisted and uses its direct route", async () => {
  const { assistant, calls } = assistantFixture();
  assert.deepEqual(calls, []);
  assert.equal(assistant.route("/rewrite Rewrite the beginning."), false);
  assert.equal(assistant.route("/ask Why does this dialogue feel unnatural?"), true);
  await settle();
  assert.deepEqual(calls, ["new", "ask", "dispatch", "append", "clear"]);
});

test("the passage shown beside the prompt is the one the message is sent with", async () => {
  const selection = { start: 2, end: 9 };
  for (const [text, isAbout] of [["Raccourcis un peu.", true], ["/ask Pourquoi ce ton ?", true], ["/ask Que dit ce chapitre ?", false],
    ["/review", true], ["/review ce chapitre", false], ["/review scene 2", false], ["/create scene Une suite", false]]) {
    const sent = [];
    const { assistant, active } = assistantFixture({ run: async turn => { sent.push(turn.scope); throw new Error("stop"); } });
    Object.assign(active, { assisted: true, selection, scenes: [{ id: "s1" }, { id: "s2" }] });
    assert.equal(assistant.aimsAtSelection(text), isAbout, text);
    assistant.route(text);
    await settle();
    assert.equal(sent.length, 1, text);
    assert.deepEqual(sent[0]?.kind === "selection" ? sent[0].selection_utf16 : null, isAbout ? selection : null, text);
  }
});

test("a selection is not shown where the message leaves it out", () => {
  const active = { chapterNumber: 1, scenes: [{ id: "s1" }], selection: { start: 2, end: 9 } };
  // Nothing written yet, or a command not finished.
  assert.ok(["", "/", "/rev"].every(text => aimsAtSelection(text, active)));
  assert.ok(["/summarize", "/check", "/compare-reviews", "résume ce chapitre"].every(text => !aimsAtSelection(text, active)));
  // A review joined to the request takes its place.
  assert.equal(aimsAtSelection("Pourquoi ?", active, true), false);
  assert.equal(aimsAtSelection("Pourquoi ?", { ...active, selection: null }), false);
});

function summaryFixture(billing, plan = {}) {
  const sent = [];
  const summaries = {
    preview: async chapter => { sent.push(`preview:${chapter}`); return { route: { billing_mode: billing, provider: "local_open_ai" }, run_id: "s", approval: "a", chapters: [2, 3], current: 1, summary: null, ...plan }; },
    approve: async () => { sent.push("consent"); return false; },
    run: async (plan, chapter) => {
      sent.push(`run:${chapter}`);
      return { chapters: [2], failed: [3], summaries: [{ chapter: 2, text: "Basile perd le billet.", model: "m" }] };
    },
  };
  return { sent, ...assistantFixture({ summaries }) };
}

function councilFixture(approve, extra = {}, run) {
  const sent = [];
  const shared = [];
  let report = { plan_sha256: "plan", plan_id: "p", current: true, complete: true, stopped: false, exhausted: false,
    stages: [], budget: { calls: 2 }, ...extra };
  // The recheck's own report, when a test sets one.
  let recheck;
  const reportOf = plan => plan === "plan2" && recheck ? recheck : report;
  const councils = {
    options: async () => ({ presets: [{ name: "scene-review", roles: ["editorial.stylist"] }, { name: "world-review", roles: ["editorial.worldbuilding_specialist"] }],
      roles: [{ id: "editorial.stylist", name: "Stylist" }], max_roles: 8 }),
    choose: async (options, asked, planFor) => {
      sent.push(`choose:${asked.preset}:${asked.instruction}`);
      const plan = await planFor({ roles: ["editorial.stylist"], max_parallel: 2, instruction: asked.instruction, intent: extra.share });
      sent.push("approve");
      return approve ? plan : null;
    },
    plan: async turn => { shared.push(...turn.intent); sent.push(`plan:${turn.scene_id}:${turn.selection_utf16}:${turn.instruction}`); return { plan_sha256: "plan", plan_id: "p", stages: [] }; },
    approve: async () => { sent.push("approve"); return approve; },
    run: async plan => { sent.push(`run:${plan}`); return reportOf(plan); },
    status: async plan => reportOf(plan),
    recheck: async plan => { sent.push(`recheck:${plan}`); return { plan_sha256: "plan2", plan_id: "p2", stages: [] }; },
    decisions: async () => [{ id: "d1", decision: "Les portes ne s'ouvrent qu'à minuit.", status: "approved", candidate_open: false },
      { id: "d2", decision: "En revue.", status: "proposed", candidate_open: true }],
    proposeDecision: async (plan, proposal) => {
      sent.push(`propose:${plan}:${proposal.stage_id}:${proposal.finding_id}:${proposal.revises}:${proposal.decision}:${proposal.rationale}`);
      const link = { decision_id: "d1", revision: { id: "r2", sha256: "x" }, ...(proposal.revises ? { base: { id: "r1", sha256: "y" } } : {}) };
      report = { ...report, decisions: [{ stage_id: proposal.stage_id, finding_id: proposal.finding_id, disposition: "accept", reason: null, proposal: link }] };
      return report;
    },
    decide: async (plan, decision) => {
      sent.push(`decide:${plan}:${decision.stage_id}:${decision.finding_id}:${decision.disposition}`);
      report = { ...report, decisions: [{ ...decision, reason: null }] };
      return report;
    },
  };
  const opened = [];
  const setReport = next => { report = { ...report, ...next }; };
  const setRecheck = next => { recheck = { ...report, ...next }; };
  return { sent, shared, opened, setReport, setRecheck, ...assistantFixture({ councils, run,
    prepareEdit: async (source, work) => { sent.push(`edit:${work}`); return true; },
    openImpact: candidate => opened.push(["impact", candidate]), openDecision: async (id, revision) => opened.push(["decision", id, revision]) }) };
}

test("a council command names a preset first and a question after it", () => {
  const presets = ["scene-review", "world-review"];
  assert.deepEqual(councilChoice("World-review  Is the magic consistent?", presets), { preset: "world-review", instruction: "Is the magic consistent?" });
  assert.deepEqual(councilChoice("Is the pace right?", presets), { preset: null, instruction: "Is the pace right?" });
  assert.deepEqual(councilChoice("", presets), { preset: null, instruction: "" });
  assert.equal(assistantIntent("/council"), "council");
  assert.deepEqual(assistantCommandHints("/coun"), ["council"]);
});

test("a council role says why it has no review yet", () => {
  assert.equal(councilProblem({ status: "interrupted", last_attempt: "incomplete" }), "assistant-council-truncated");
  assert.equal(councilProblem({ status: "interrupted", last_attempt: "completed" }), "assistant-council-unusable");
  assert.equal(councilProblem({ status: "interrupted", last_attempt: "provider_failed" }), "assistant-council-failed");
  assert.equal(councilProblem({ status: "interrupted", last_attempt: "cancelled" }), null);
  assert.equal(councilProblem({ status: "completed", last_attempt: null }), null);
  assert.equal(councilProblem({ status: "pending", last_attempt: null }), null);
});

test("a council card groups findings by passage, keeps each role's view and records the author's decision", async () => {
  const source = { document_id: "ch", revision_id: "r", revision_sha256: "hash", block_id: "b", byte_range: { start: 4, end: 12 } };
  const finding = (stage_id, finding_id, role, summary) => ({ stage_id, finding_id, role, summary, quote: "la porte", source });
  const report = {
    stages: [{ stage_id: "s1", role: "editorial.stylist", status: "completed", attempts: 1, findings: [{}] },
      { stage_id: "s2", role: "editorial.literary_editor", status: "completed", attempts: 1, findings: [{}] }],
    groups: [{ byte_range: { start: 4, end: 12 }, roles: 2,
      findings: [finding("s1", "f1", "editorial.stylist", "Trop lent."), finding("s2", "f2", "editorial.literary_editor", "Le rythme sert la tension.")] }],
    decisions: [],
    coverage: { target: "chapter", reviewed: null, answered: 2, roles: 2, context: [] },
  };
  assert.equal(councilCoverage(report), "editorial-scope-chapter · assistant-council-answered 2/2");
  assert.deepEqual(councilDecisions({ decisions: [{ stage_id: "s1", finding_id: "f1", disposition: "defer" }, { stage_id: "s1", finding_id: "f1", disposition: "accept" }] }),
    new Map([["s1/f1", "accept"]]));
  const reviewed = [];
  const { assistant, sent, active, $ } = councilFixture(true, report, async turn => { reviewed.push(turn); return null; });
  active.assisted = true;
  assistant.route("/council");
  await settle();
  const nodes = () => nodesWithin($("assistant-messages"));
  assert.ok(nodes().some(node => node.textContent === "Trop lent."));
  assert.ok(nodes().some(node => node.textContent === "Le rythme sert la tension."));
  assert.ok(nodes().some(node => node.textContent === "“la porte”"));
  assert.ok(nodes().some(node => node.textContent === "2 assistant-council-views"));
  // One way into the text for the passage, not one for each role.
  assert.equal(nodes().filter(node => node.tag === "button" && node.textContent === "editorial-go").length, 1);
  assert.equal(nodes().filter(node => node.tag === "button" && node.textContent === "assistant-council-correct").length, 2);
  // Correcting accepts the finding, then opens the passage to edit.
  nodes().find(node => node.tag === "button" && node.textContent === "assistant-council-correct").click();
  await settle();
  assert.deepEqual(sent.slice(-2), ["decide:plan:s1:f1:accept", "edit:Trop lent."]);
  nodes().find(node => node.tag === "button" && node.textContent === "assistant-council-intentional").click();
  await settle();
  assert.equal(sent.at(-1), "decide:plan:s1:f1:intentional");
  assert.ok(nodes().some(node => node.textContent === "assistant-council-decided-intentional"));

  // The review weighs the council's views on the same chapter.
  assert.deepEqual(councilReviewScope(report), { kind: "chapter" });
  assert.deepEqual(councilReviewScope({ coverage: { target: "selection", scene_id: "s2" } }), { kind: "scene", scene_id: "s2" });
  nodes().find(node => node.tag === "button" && node.textContent === "assistant-council-review").click();
  await settle();
  await settle();
  assert.equal(reviewed.length, 1);
  assert.equal(reviewed[0].kind, "evaluate");
  assert.equal(reviewed[0].council, "plan");
  assert.equal(reviewed[0].instruction, null);
  assert.deepEqual(reviewed[0].scope, { kind: "chapter" });
});

test("a council card leads with the most severe passages, shows five first and lists settled findings apart", async () => {
  const source = start => ({ document_id: "ch", revision_id: "r", revision_sha256: "hash", block_id: "b", byte_range: { start, end: start + 4 } });
  const item = (index, role, severity) => ({ plan_sha256: "plan", stage_id: "s1", finding_id: `f${index}`, role, summary: `Constat ${index}.`, severity,
    quote: `passage ${index}`, source: source(index * 10), state: "current" });
  const groups = [item(0, "editorial.stylist", "blocking"), ...[1, 2, 3, 4, 5, 6].map(index => item(index, "editorial.stylist", "advisory"))]
    .map(finding => ({ byte_range: finding.source.byte_range, severity: finding.severity, roles: 1, findings: [finding] }));
  const report = {
    stages: [{ plan_sha256: "plan", stage_id: "s1", role: "editorial.stylist", status: "completed", attempts: 1, changed: 0, resolved: 1, findings: [{}] }],
    groups, changed: [], resolved: [{ ...item(9, "editorial.stylist", "warning"), state: "resolved" }], recheck_roles: ["editorial.stylist"],
    decisions: [], coverage: { target: "chapter", reviewed: null, answered: 1, roles: 1, context: [] },
  };
  const { assistant, active, $ } = councilFixture(true, report);
  active.assisted = true;
  assistant.route("/council");
  await settle();
  const nodes = () => nodesWithin($("assistant-messages"));
  assert.ok(nodes().some(node => node.textContent === "assistant-council-severity-blocking"));
  assert.ok(nodes().some(node => node.textContent === "“passage 4”"));
  assert.ok(!nodes().some(node => node.textContent === "“passage 5”"));
  assert.ok(nodes().some(node => node.textContent === "assistant-council-resolved-count · 1"));
  // A style finding offers no canon decision.
  assert.ok(!nodes().some(node => node.textContent === "assistant-council-propose-decision"));
  nodes().find(node => node.tag === "button" && node.textContent === "assistant-council-show-all · 2").click();
  assert.ok(nodes().some(node => node.textContent === "“passage 6”"));
});

test("a council finding proposes a revision of an approved decision and links to its impact", async () => {
  const source = { document_id: "ch", revision_id: "r", revision_sha256: "hash", block_id: "b", byte_range: { start: 0, end: 8 } };
  const report = {
    stages: [{ stage_id: "s1", role: "editorial.worldbuilding_specialist", status: "completed", attempts: 1, findings: [{}] }],
    groups: [{ byte_range: source.byte_range, roles: 1,
      findings: [{ plan_sha256: "plan", stage_id: "s1", finding_id: "f1", role: "editorial.worldbuilding_specialist", summary: "La porte s'ouvre à midi.", quote: "La porte", source, state: "current" }] }],
    decisions: [], coverage: { target: "chapter", reviewed: null, answered: 1, roles: 1, context: [] },
  };
  const { assistant, sent, opened, active, $ } = councilFixture(true, report);
  active.assisted = true;
  assistant.route("/council");
  await settle();
  const nodes = () => nodesWithin($("assistant-messages"));
  const button = name => nodes().find(node => node.tag === "button" && node.textContent === name);
  button("assistant-council-propose-decision").click();
  await settle();
  // Only an approved decision with no revision under review can be revised.
  const target = nodes().find(node => node.tag === "select");
  assert.deepEqual(target.children.map(option => option.value), ["", "d1"]);
  target.value = "d1";
  target.events.change();
  const [decision, rationale] = nodes().filter(node => node.tag === "textarea");
  assert.equal(decision.value, "Les portes ne s'ouvrent qu'à minuit.");
  decision.value = "";
  decision.events.input();
  assert.equal(button("assistant-council-propose").disabled, true);
  decision.value = "Les portes s'ouvrent à midi.";
  decision.events.input();
  // Typing the decision enables the button without any other event.
  assert.equal(button("assistant-council-propose").disabled, false);
  rationale.value = "  ";
  rationale.events.input();
  button("assistant-council-propose").click();
  await settle();
  assert.equal(sent.at(-1), "propose:plan:s1:f1:d1:Les portes s'ouvrent à midi.:null");
  assert.ok(nodes().some(node => node.textContent === "assistant-council-decision-proposed"));
  assert.equal(button("assistant-council-propose-decision"), undefined);
  button("assistant-council-decision-impact").click();
  button("assistant-council-decision-open").click();
  await settle();
  assert.deepEqual(opened, [["impact", { kind: "decision", decision_id: "d1", revision: { id: "r2", sha256: "x" } }],
    ["decision", "d1", { id: "r2", sha256: "x" }]]);
});

test("a council card reads its report again once the chapter is saved in a new revision", async () => {
  const source = { document_id: "ch", revision_id: "r", revision_sha256: "hash", block_id: "b", byte_range: { start: 0, end: 8 } };
  const finding = { plan_sha256: "plan", stage_id: "s1", finding_id: "f1", role: "editorial.stylist", summary: "Ligne isolée.", quote: "1gggdfg", source, state: "current" };
  const report = {
    stages: [{ plan_sha256: "plan", stage_id: "s1", role: "editorial.stylist", status: "completed", attempts: 1, changed: 0, findings: [{}] }],
    groups: [{ byte_range: source.byte_range, roles: 1, findings: [finding] }], changed: [], recheck_roles: [],
    decisions: [], coverage: { target: "chapter", reviewed: null, answered: 1, roles: 1, context: [] },
  };
  const { assistant, active, setReport, $ } = councilFixture(true, report);
  active.assisted = true;
  assistant.route("/council");
  await settle();
  const nodes = () => nodesWithin($("assistant-messages"));
  assistant.update();
  assert.ok(!nodes().some(node => node.textContent?.startsWith("assistant-council-recheck")));
  // The author removes the passage and saves: the card follows.
  setReport({ current: false, groups: [], changed: [{ ...finding, state: "changed" }], recheck_roles: ["editorial.stylist"],
    stages: [{ ...report.stages[0], changed: 1 }] });
  active.dirty = true;
  active.chapter = { binding: { ...active.chapter.binding, revision_id: "r2" } };
  assistant.update();
  await settle();
  assert.ok(!nodes().some(node => node.textContent?.startsWith("assistant-council-recheck")), "not while unsaved");
  active.dirty = false;
  assistant.update();
  await settle();
  await settle();
  assert.ok(nodes().some(node => node.textContent === "assistant-council-changed-count · 1"));
  assert.ok(nodes().some(node => node.tag === "button" && node.textContent?.startsWith("assistant-council-recheck")));
});

test("after an edit a council card keeps the findings that still hold, lists the changed ones and rechecks the affected roles", async () => {
  const source = { document_id: "ch", revision_id: "r", revision_sha256: "hash", block_id: "b", byte_range: { start: 0, end: 8 } };
  const item = (plan_sha256, stage_id, finding_id, role, summary, state) => ({ plan_sha256, stage_id, finding_id, role, summary, quote: "La porte", source, state });
  const report = {
    current: false, complete: true, scope_changed: true, follows: null,
    recheck_roles: ["editorial.character_specialist"],
    stages: [
      { plan_sha256: "plan", inherited: false, stage_id: "s1", role: "editorial.stylist", status: "completed", attempts: 1, changed: 0, findings: [{}] },
      { plan_sha256: "plan", inherited: false, stage_id: "s2", role: "editorial.character_specialist", status: "completed", attempts: 1, changed: 1, findings: [{}] },
    ],
    groups: [{ byte_range: source.byte_range, roles: 1, findings: [item("earlier", "s1", "f1", "editorial.stylist", "Ouverture sèche.", "moved")] }],
    changed: [item("plan", "s2", "f2", "editorial.character_specialist", "Parle trop vite.", "changed")],
    decisions: [], coverage: { target: "chapter", scene_id: null, reviewed: null, answered: 2, roles: 2, context: [] },
  };
  const { assistant, sent, active, $ } = councilFixture(true, report);
  active.assisted = true;
  assistant.route("/council");
  await settle();
  const nodes = () => nodesWithin($("assistant-messages"));
  const button = name => nodes().find(node => node.tag === "button" && node.textContent.startsWith(name));
  assert.ok(nodes().some(node => node.textContent === "assistant-council-changed-count · 1"));
  assert.ok(nodes().some(node => node.textContent === "Parle trop vite."));
  assert.ok(nodes().some(node => node.textContent?.includes("editorial.character_specialist · assistant-council-stage-completed · 1")));
  // A finding that still holds can be decided on, in its own council.
  button("assistant-council-dismiss").click();
  await settle();
  assert.equal(sent.at(-1), "decide:earlier:s1:f1:dismiss");
  button("assistant-council-recheck").click();
  await settle();
  await settle();
  assert.deepEqual(sent.slice(-3), ["recheck:plan", "approve", "run:plan2"]);
});

test("a council card says why a finding on an unchanged passage is to check again", async () => {
  const source = { document_id: "ch", revision_id: "r", revision_sha256: "hash", block_id: "b", byte_range: { start: 0, end: 8 } };
  const item = (finding_id, start, summary, relies_on, state = "affected") => ({ plan_sha256: "plan", stage_id: "s1", finding_id,
    role: "editorial.character_specialist", summary, quote: summary, source: { ...source, byte_range: { start, end: start + 5 } }, state, relies_on });
  const groups = [item("f1", 0, "Mina hésite trop.", { characters: ["Mina", "Lucie"] }), item("f2", 10, "Le chapitre traîne.", { whole_text: true }),
    item("f3", 20, "Geste vague.", undefined, "moved")].map(finding => ({ byte_range: finding.source.byte_range, roles: 1, findings: [finding] }));
  const { assistant, sent, active, $ } = councilFixture(true, {
    current: false, complete: true, scope_changed: true, follows: null, recheck_roles: ["editorial.character_specialist"], groups, changed: [], resolved: [],
    stages: [{ plan_sha256: "plan", inherited: false, stage_id: "s1", role: "editorial.character_specialist", status: "completed", attempts: 1, changed: 0, affected: 2, findings: [{}, {}, {}] }],
    decisions: [], coverage: { target: "chapter", scene_id: null, reviewed: null, answered: 1, roles: 1, context: [] },
  });
  active.assisted = true;
  assistant.route("/council");
  await settle();
  const texts = () => nodesWithin($("assistant-messages")).map(node => node.textContent);
  assert.equal(texts().filter(text => text === "assistant-council-doubt").length, 2);
  assert.ok(texts().includes("assistant-council-doubt-characters Mina, Lucie"));
  assert.equal(texts().filter(text => text === "assistant-council-doubt-whole").length, 1);
  assert.ok(!texts().includes("assistant-council-recheck"));
  nodesWithin($("assistant-messages")).find(node => node.tag === "button" && node.textContent === "assistant-council-recheck-whole").click();
  await settle();
  assert.deepEqual(sent.slice(-3), ["recheck:plan", "approve", "run:plan2"]);
});

test("a council card says when a decision or the style changed and offers the recheck on unchanged text", async () => {
  const source = { document_id: "ch", revision_id: "r", revision_sha256: "hash", block_id: "b", byte_range: { start: 0, end: 5 } };
  const item = (finding_id, start, guidance) => ({ plan_sha256: "plan", stage_id: "s1", finding_id, role: "editorial.stylist", summary: finding_id, quote: finding_id,
    source: { ...source, byte_range: { start, end: start + 5 } }, state: "affected", guidance });
  const groups = [item("f1", 0, ["decisions"]), item("f2", 10, ["style"]), item("f3", 20, ["decisions", "style"]), item("f4", 30, ["style", "facts"])]
    .map(finding => ({ byte_range: finding.source.byte_range, roles: 1, findings: [finding] }));
  const fresh = { recheck_roles: [], groups: [], stages: [{ stage_id: "s1", role: "editorial.stylist", status: "completed", attempts: 1, affected: 0, findings: [] }] };
  const { assistant, sent, active, $, setReport } = councilFixture(true, { changed: [], resolved: [], decisions: [], follows: null, ...fresh,
    coverage: { target: "chapter", scene_id: null, reviewed: null, answered: 1, roles: 1, context: [] } });
  active.assisted = true;
  assistant.route("/council");
  await settle();
  const nodes = () => nodesWithin($("assistant-messages"));
  const recheck = () => nodes().find(node => node.tag === "button" && node.textContent === "assistant-council-recheck-whole");
  assert.equal(recheck(), undefined);
  // The author approved a new decision in another view, then came back.
  const value = truth => ({ kind: "boolean", value: truth });
  setReport({ recheck_roles: ["editorial.stylist"], groups,
    outdated_facts: [{ id: "u1", quote: "sans la clé", relied_on: value(true), current: value(false), source }],
    stages: [{ ...fresh.stages[0], affected: 4, guidance: ["decisions", "style"], findings: [{}, {}, {}, {}] }] });
  assistant.reloadCouncils();
  await settle();
  const texts = nodes().map(node => node.textContent);
  for (const reason of ["decisions", "style", "guidance"]) assert.ok(texts.includes(`assistant-council-doubt-${reason}`), reason);
  assert.ok(texts.includes("assistant-council-doubt-style assistant-council-doubt-facts"));
  assert.ok(texts.includes("assistant-council-outdated-facts · 1") && texts.includes("sans la clé"));
  recheck().click();
  await settle();
  assert.deepEqual(sent.slice(-3), ["recheck:plan", "approve", "run:plan2"]);
});

test("once a recheck is complete the council it follows folds away without actions", async () => {
  const source = { document_id: "ch", revision_id: "r", revision_sha256: "hash", block_id: "b", byte_range: { start: 0, end: 8 } };
  const finding = { plan_sha256: "plan", stage_id: "s1", finding_id: "f1", role: "editorial.stylist", summary: "Ouverture sèche.", quote: "La porte", source, state: "moved" };
  const report = {
    current: false, complete: true, follows: null, recheck_roles: ["editorial.stylist"],
    stages: [{ plan_sha256: "plan", stage_id: "s1", role: "editorial.stylist", status: "completed", attempts: 1, findings: [{}] }],
    groups: [{ byte_range: source.byte_range, roles: 1, findings: [finding] }], changed: [], resolved: [], decisions: [],
    coverage: { target: "chapter", scene_id: null, reviewed: null, answered: 1, roles: 1, context: [] },
  };
  const { assistant, active, $, setRecheck } = councilFixture(true, report);
  active.assisted = true;
  assistant.route("/council");
  await settle();
  const nodes = () => nodesWithin($("assistant-messages"));
  const corrections = () => nodes().filter(node => node.tag === "button" && node.textContent === "assistant-council-correct").length;
  assert.equal(corrections(), 1);
  setRecheck({ current: true, follows: "plan", recheck_roles: [] });
  nodes().find(node => node.tag === "button" && node.textContent === "assistant-council-recheck").click();
  await settle();
  await settle();
  assert.ok(nodes().some(node => node.textContent === "assistant-council-title · assistant-council-superseded"));
  // Only the newer card is left to act on.
  assert.equal(corrections(), 1);
  assert.ok(!nodes().some(node => node.tag === "button" && node.textContent === "assistant-council-recheck"));
});

test("a role the project renamed keeps its own name", () => {
  assert.equal(councilRoleName("Lectrice du dimanche"), "Lectrice du dimanche");
});

test("a review that weighs a council reads as its synthesis, the grade kept in the details", () => {
  const review = council => ({ review: { rubric_version: 1, scope: { source: { revision_id: "r" } },
    configuration: { model: "m", ...(council ? { council: { plan_sha256: "plan" } } : {}) },
    assessment: { global_score: 690, overall: "Tenue.", complete: true, strengths: [], categories: [], recommendations: [{ id: "one" }] } } });
  const stub = { element: (tag, text) => new NodeStub(text, tag), metadata: new NodeStub("scope"),
    disclosure: (key, label) => new NodeStub(label, "details"), recommendation: () => new NodeStub("action") };
  const texts = council => nodesWithin(inlineEditorialReport(review(council), stub)).map(node => node.textContent);
  const heading = council => inlineEditorialReport(review(council), stub).children[0].children.map(node => node.textContent);
  assert.deepEqual(heading(true), ["assistant-council-synthesis"]);
  assert.ok(texts(true).includes("assistant-council-actions · 1"));
  assert.ok(texts(true).some(text => text?.endsWith("/ 10")));
  assert.equal(heading(false)[0], "editorial-review");
  assert.ok(heading(false)[1].endsWith("/ 10"));
  // A plain review keeps its details under the grade, a synthesis after its actions.
  const order = council => texts(council).filter(text => ["assistant-assessment", "action"].includes(text));
  assert.deepEqual([order(false), order(true)], [["assistant-assessment", "action"], ["action", "assistant-assessment"]]);
});

test("/council without an open scene or a selection reviews the whole chapter", async () => {
  const { assistant, sent, active, calls } = councilFixture(true);
  active.assisted = true;
  assistant.route("/council");
  await settle();
  assert.deepEqual(sent, ["choose:null:", "plan:null:null:null", "approve", "run:plan"]);
  assert.ok(calls.includes("append"));
});

test("/council plans the chosen roles and runs nothing until the author approves the plan", async () => {
  const { assistant, sent, active, calls } = councilFixture(false);
  Object.assign(active, { assisted: true, editScene: "s1" });
  assistant.route("/council world-review Is the magic consistent?");
  await settle();
  assert.deepEqual(sent, ["choose:world-review:Is the magic consistent?", "plan:s1:null:Is the magic consistent?", "approve"]);
  assert.ok(!calls.includes("append"));
});

test("/council plans with the decisions the author shares", async () => {
  const share = [{ id: "d1", revision: { id: "r1", sha256: "x" } }];
  const { assistant, shared, active } = councilFixture(true, { share });
  active.assisted = true;
  assistant.route("/council");
  await settle();
  assert.deepEqual(shared, share);
});

test("an approved council runs once and is recorded in the conversation", async () => {
  const { assistant, sent, active, calls } = councilFixture(true);
  Object.assign(active, { assisted: true, editScene: "s1", selection: { start: 2, end: 9 } });
  assistant.route("/council");
  await settle();
  assert.deepEqual(sent, ["choose:null:", "plan:s1:[object Object]:null", "approve", "run:plan"]);
  assert.ok(calls.includes("append"));
});

test("summary requests name one chapter, the open one or the whole book", () => {
  const cases = [
    ["/summarize", null], ["/summarize chapter", 4], ["/summarize chapitre 2", 2], ["/summarize the book", null],
    ["résume le chapitre actuel", 4], ["Résume-moi ce chapitre.", 4], ["Peux-tu résumer le chapitre 3 ?", 3],
    ["summarize this chapter please", 4], ["résume tout le livre", null], ["Resúmeme el capítulo", 4],
  ];
  for (const [text, chapter] of cases) assert.deepEqual(assistantSummary(text, 4), { chapter }, text);
  for (const text of ["résume ce que pense Basile du chapitre 3", "Résume la scène", "/summarize Basile", "/review", "Que se passe-t-il ?"]) {
    assert.equal(assistantSummary(text, 4), null, text);
  }
  assert.equal(assistantIntent("résume le chapitre actuel"), "summarize");
  assert.equal(assistantIntent("/summarize Basile"), "command_help");
});

test("any task under way shows its time, its tokens and what it reads in the book", async context => {
  // With the real clock, a timer of one second can fire at 999 ms and show 0 s.
  context.mock.timers.enable({ apis: ["setInterval", "setTimeout", "Date"] });
  const second = async () => { for (let step = 0; step < 10; step += 1) { await settle(); context.mock.timers.tick(100); } await settle(); };
  const work = Promise.withResolvers();
  let live = { sent_tokens: 1_000, reasoning_tokens: 0, output_tokens: 0, tools: [] };
  const { assistant, $, status } = assistantFixture({ run: () => work.promise, progressOf: async (id, project) => {
    assert.deepEqual([id, project], ["r", "book"]);
    return live;
  } });
  assistant.route("/ask Who is Nora?");
  await second();
  // Nothing received is not shown: some servers tell nothing while their model thinks.
  assert.match($("assistant-elapsed").textContent, /^1 s · ↑ 1.*k model-trial-tokens$/iu);
  assert.equal($("assistant-line").hidden, false);
  live = { sent_tokens: 3_000, reasoning_tokens: 40, output_tokens: 2, tools: [{ tool: "find_mentions", detail: "Nora" }] };
  await second();
  assert.match($("assistant-elapsed").textContent, /↑ 3.*k · ↓ 42 model-trial-tokens$/iu);
  assert.match(status(), /research-progress · find_mentions « Nora »/u);
  work.resolve({ answer: "Reply", references: [], execution: {}, scope: {} });
  await settle();
  await settle();
  assert.equal($("assistant-line").hidden, true);
  assert.equal($("assistant-elapsed").hidden, true);
});

test("asking for the open chapter's summary reads a current one without sending anything", async () => {
  const { assistant, sent, active } = summaryFixture("metered_api", { chapters: [], summary: { chapter: 1, text: "Mara arrive.", model: "m" } });
  active.assisted = true;
  assistant.route("résume le chapitre actuel");
  await settle();
  assert.deepEqual(sent, ["preview:1"]);
});

test("asking for the open chapter's summary writes it when the text has none", async () => {
  const { assistant, sent, active } = summaryFixture("local", { chapters: [1] });
  active.assisted = true;
  assistant.route("résume le chapitre actuel");
  await settle();
  assert.deepEqual(sent, ["preview:1", "run:1"]);
});

test("/summarize writes the missing summaries and says which chapters it covered", async () => {
  const { assistant, calls, sent, active } = summaryFixture("local");
  active.assisted = true;
  assistant.route("/summarize");
  await settle();
  assert.deepEqual(sent, ["preview:null", "run:null"]);
  assert.ok(calls.includes("append"));
});

test("/summarize asks before a metered connection summarizes, and runs nothing when declined", async () => {
  const { assistant, sent, active } = summaryFixture("metered_api");
  active.assisted = true;
  assistant.route("/summarize");
  await settle();
  assert.deepEqual(sent, ["preview:null", "consent"]);
});

test("/summarize sends nothing when every chapter is already summarized", async () => {
  const { assistant, sent, active, calls } = summaryFixture("local", { chapters: [], current: 3 });
  active.assisted = true;
  assistant.route("/summarize");
  await settle();
  assert.deepEqual(sent, ["preview:null"]);
  assert.ok(calls.includes("append"));
});

test("declining metered consent preserves the draft and prevents dispatch", async () => {
  const { assistant, calls, active } = assistantFixture({ billing: "metered_api" });
  active.assisted = true;
  assistant.route("/review");
  await settle();
  assert.deepEqual(calls, ["new", "evaluate", "consent"]);
});

test("the composer menu prepares a review for the open scene without dispatching it", () => {
  const { active, calls, $ } = assistantFixture();
  active.editScene = "s1";
  $("rewrite-review-action").events.click();
  assert.equal(active.assisted, true);
  assert.deepEqual(calls, ["/review assistant-evaluate-scene"]);
});

test("an empty conversation offers three tasks, prepares them and sends nothing", async () => {
  const opened = [];
  const { active, assistant, calls, $ } = assistantFixture({ sceneChecks: { card: new NodeStub(), open: target => opened.push(target), follow() {} },
    savedConversation: { id: "saved", title: "Kept", turns: [{ id: "t", text: "Bonjour", reply: { kind: "text", text: "Oui" } }] } });
  const start = $("assistant-start");
  active.assisted = true;
  $("assistant-git-commit").hidden = true;
  assistant.update();
  assert.equal(start.hidden, false);
  $("assistant-start-review").events.click();
  $("assistant-start-discuss").events.click();
  assert.deepEqual(calls, ["/review assistant-evaluate", "assistant-start-discuss-text "]);
  // A draft takes their place, and they come back without it.
  for (const text of ["Une idée", ""]) {
    $("rewrite-instruction").value = text;
    $("rewrite-instruction").events.input();
    assert.equal(start.hidden, Boolean(text));
  }
  active.available = false;
  assistant.update();
  assert.equal(start.hidden, true);
  active.available = true;
  // Neither while the history loads, nor in the conversation it opens.
  $("assistant-history").events.click();
  assert.equal(start.hidden, true);
  await settle();
  assert.equal(start.hidden, true);
  $("assistant-history").events.click();
  assert.equal(start.hidden, false);
  // The checks open with their own choices.
  $("assistant-start-check").events.click();
  assert.equal(opened.length, 1);
  assert.equal(start.hidden, true);
  assert.ok(!calls.some(call => ["new", "dispatch", "append"].includes(call)));
});

test("an answer that came out of sight leaves a mark until it is seen", async () => {
  const { active, assistant, $ } = assistantFixture();
  const mark = () => $("assistant-mode").dataset.unread;
  active.assisted = true;
  assistant.route("/ask Pourquoi ce ton ?");
  await settle();
  assert.equal(mark(), "false");
  assistant.route("/ask Et cette fin ?");
  active.assisted = false;
  await settle();
  assert.equal(mark(), "true");
  assert.equal($("assistant-mode").attributes["aria-description"], "assistant-unread");
  assert.equal(active.assisted, false);
  active.assisted = true;
  assistant.update();
  assert.equal(mark(), "false");
});

test("editing during preparation cannot rebind the question to new text", async () => {
  const saved = Promise.withResolvers();
  const { assistant, calls, active, status } = assistantFixture({ save: () => saved.promise });
  active.assisted = true;
  assistant.route("/ask Why does this dialogue feel unnatural?");
  await settle();
  active.raw = "edited elsewhere";
  saved.resolve(true);
  await settle();
  assert.deepEqual(calls, ["new"]);
  assert.equal(status(), "rewrite-stale");
});

const nodesWithin = root => [root, ...root.children.flatMap(nodesWithin)];

test("comparison uses the chip instead of the current selection and anchors an insertion", () => {
  const binding = { document_id: "ch", revision_id: "r" };
  const active = { available: true, chapter: { binding }, raw: "Un quai. 💡 Une gare.", chapterNumber: 1,
    selection: { start: 9, end: 11 }, editScene: "s1", scenes: [{ id: "s1" }, { id: "s2" }] };
  const range = { start: 0, end: 7 };
  const chip = { source: active.raw, range };
  const selected = comparisonDraft("Plus sobre.", active, chip);
  assert.deepEqual(selected.source, { task: "replace", binding,
    scope: { kind: "selection", scene_id: "s1", selection_utf16: range }, instruction: "Plus sobre." });
  assert.equal(comparisonDraft("review: Évalue le rythme.", active, chip).source.task, "review");
  assert.equal(comparisonDraft("", active, { ...chip, source: "stale" }).error, "rewrite-stale");
  const insertion = comparisonDraft("Écris une transition.", active,
    { source: active.raw, range: { start: 11, end: 11 }, insert: true });
  assert.deepEqual(insertion.source, { task: "insert", binding, scene_id: "s1",
    offset_utf16: 11, instruction: "Écris une transition." });
  const review = comparisonDraft("Relis la scène 2.", { ...active, selection: null });
  assert.deepEqual(review.source.turn.scope, { kind: "scene", scene_id: "s2" });
});

test("the chat confirms the chosen models, then keeps its prompt available and links to the persisted result", async () => {
  const onRun = Promise.withResolvers();
  const calls = [];
  const stages = [];
  let active;
  const scope = { source: { document_id: "ch", revision_id: "r", sha256: "hash" },
    target: { kind: "selection", scene_id: null }, range: { start: 0, end: 6 } };
  const trial = { id: "trial", task: "replace", title: "Chapter", scope, variants: [] };
  let persisted;
  const comparison = createChatComparisons({
    context: () => active,
    choices: async () => ({ current: { connection: "local", model: "A", effort: null },
      connections: [{ id: "local", models: ["A", "B"], efforts: ["medium"] }] }),
    save: async () => true,
    create: async (source, configurations) => {
      calls.push(["create", source, configurations]);
      return { ...trial, variants: configurations.map(configuration => ({ finished: false, configuration })) };
    },
    preview: async (_id, index) => {
      calls.push(["preview", index]);
      return { run_id: String(index), approval: "signed", prompt_sha256: "same" };
    },
    approve: async () => { calls.push(["approve"]); return true; },
    run: async (_id, _task, runs) => {
      calls.push(["run", runs]);
      await onRun.promise;
      persisted = { ...trial, variants: runs.map(() => ({ finished: true })) };
      return { errors: [] };
    },
    read: async () => persisted,
    updated: () => {},
    open: async id => { calls.push(["open", id]); },
    download: async (id, _project, includeModels) => { calls.push(["pdf", id, includeModels]); },
    activity: {
      start: entry => stages.push(`start:${entry.id}`),
      phase: (_id, _project, phase) => stages.push(phase),
      finish: () => stages.push("finished"),
    },
  });
  const fixture = assistantFixture({ comparison });
  active = fixture.active;
  const { assistant, $, calls: conversationCalls } = fixture;
  const button = name => nodesWithin($("assistant-messages")).find(node => node.tag === "button" && node.textContent === name);
  assistant.route("/compare Plus sobre.", { source: active.raw, range: { start: 0, end: 6 } });
  await settle();
  assert.deepEqual(calls, [], "preparing the chat card never creates or dispatches a comparison");
  const selectors = () => nodesWithin($("assistant-messages")).filter(node => node.tag === "select");
  assert.equal(selectors().length, 4);
  selectors()[3].value = "medium";
  selectors()[3].events.change();
  button("+ model-trial-add").click();
  assert.equal(selectors().length, 6);
  button("assistant-comparison-start").click();
  await settle();
  assert.equal(calls[0][2].length, 3);
  assert.equal(calls[0][2][1].effort, "medium");
  assert.equal(calls[0][2][1].model, "B");
  assert.deepEqual(calls.map(call => call[0]), ["create", "preview", "preview", "preview", "approve", "run"]);
  assert.ok(conversationCalls.includes("append"));
  assert.equal(assistant.status().pending, false);
  assert.deepEqual(stages, ["start:trial", "approval", "running"]);
  assert.ok(nodesWithin($("assistant-messages")).some(node => node.textContent === "assistant-comparison-running"));
  assert.equal(button("assistant-comparison-view"), undefined);
  onRun.resolve();
  await settle();
  button("assistant-comparison-view").click();
  button("assistant-comparison-pdf-named").click();
  button("assistant-comparison-pdf-blind").click();
  assert.deepEqual(calls.slice(-3), [["open", "trial"], ["pdf", "trial", true], ["pdf", "trial", false]]);
  assert.equal(stages.at(-1), "finished");
});

test("the composer menu starts a separate comparison", () => {
  const { active, calls, $ } = assistantFixture();
  $("assistant-new-comparison").events.click();
  assert.equal(active.assisted, true);
  assert.deepEqual(calls, ["/compare "]);
});

test("refusing a comparison's metered approval starts none of its runs", async () => {
  const states = [];
  const comparison = createChatComparisons({
    context: () => ({ projectId: "book" }),
    preview: async (_id, index) => ({
      run_id: String(index), approval: "signed", prompt_sha256: "same", route: { billing_mode: index ? "metered_api" : "local" },
    }),
    approve: async plans => {
      assert.equal(plans.length, 2);
      assert.ok(plans.some(plan => plan.route.billing_mode === "metered_api"));
      return false;
    },
    run: () => assert.fail("consent was declined"),
    updated: () => {},
  });
  const trial = { id: "trial", task: "replace", variants: ["local", "openai"].map(connection => ({
    finished: false, configuration: { connection, model: "fixture", effort: null },
  })) };
  assert.equal(await comparison.start(trial, "local", "book", () => states.push(comparison.outside("trial", "book"))), null);
  assert.deepEqual(states, [true, false]);
});

test("the command label includes the subcommand and leaves the instruction separate", () => {
  assert.deepEqual(assistantCommand("/CREATE  SCENE « Le quai »\nGarde la voix."),
    { name: "create scene", intent: "create_scene", instruction: "« Le quai »\nGarde la voix." });
  assert.equal(assistantCommand("/rewrite"), null);
  assert.equal(assistantCommand("Use /review later"), null);
});

test("a review shows its command and progress separately, then keeps the command in the transcript", async () => {
  const result = Promise.withResolvers();
  const { assistant, $, status } = assistantFixture({ run: () => result.promise });
  assistant.route("/review Focus on the dialogue.");
  await settle();
  const transcript = $("assistant-messages");
  assert.equal(transcript.children[0].children[0].tag, "code");
  assert.equal(transcript.children[0].children[0].textContent, "/review");
  assert.equal(transcript.children[0].children[1].textContent, "Focus on the dialogue.");
  assert.equal(status(), "editorial-running");
  result.resolve(reviewFixture());
  await settle();
  assert.equal(nodesWithin(transcript).filter(node => node.tag === "code" && node.textContent === "/review").length, 1);
  assert.equal(status(), "");
});

test("plain text runs the action it reads unless the author asked to confirm it", async () => {
  const { assistant, calls, active, $ } = assistantFixture({
    interpret: { action: { kind: "create_scene", title: "L’incendie" }, simulated: true },
  });
  active.editScene = "s1";
  active.scenes = [{ id: "s1" }];
  assistant.route("et si on rajoutan un ptit moment ou le feu reprend");
  await settle();
  assert.deepEqual(calls, ["new", "interpret", "dispatch", "append", "clear", "reserve_creation", "draft_creation", "dispatch", "append"]);
  assert.ok(nodesWithin($("assistant-messages")).some(node => node.textContent === "Un nouvel événement."));
});

test("attached notes go with the task alone, once it is known, and leave after it", async () => {
  const note = { id: "p", sha256: "1" };
  let attached = [note];
  const sent = [], shown = [];
  const notes = { references: () => attached, context: () => ({}), sent: taken => { if (taken) attached = attached.filter(item => !taken.includes(item)); },
    stops: intent => { shown.push(intent); return attached.length > 0 && intent === "council"; }, render() {}, check() {} };
  const { assistant, active, calls } = assistantFixture({ notes, run: async turn => {
    sent.push([turn.kind, turn.notes]);
    if (turn.kind !== "interpret") return { answer: "Reply", references: [], execution: {}, scope: {} };
    return { action: { kind: "question", scope: "active" }, simulated: true };
  } });
  active.assisted = true;
  // A task without notes does not start, and they stay.
  assert.equal(assistant.route("/council"), true);
  await settle();
  assert.ok(!calls.includes("new"));
  assert.equal(attached.length, 1);
  assistant.route("Que devient le bouton ?");
  await settle();
  assert.deepEqual(sent, [["interpret", undefined], ["ask", [note]]]);
  assert.deepEqual(attached, []);
  assistant.route("/ask Et ensuite ?");
  await settle();
  assert.deepEqual(sent.at(-1), ["ask", undefined]);
});

test("a request kept to its scene says so from the first step on, and names what it was given", async () => {
  const sent = [];
  const reading = { context: { reading: "here" } };
  const supplied = [{ chapter: 1, form: "cut", document_id: "chapter", revision_id: "old", sha256: "x" }];
  const notes = { references: () => [], context: () => reading, sent() {}, stops: () => false, render() {}, check() {} };
  const { assistant, active, $ } = assistantFixture({ notes, run: async turn => {
    sent.push([turn.kind, turn.context]);
    if (turn.kind !== "interpret") return { answer: "Reply", references: [], execution: { receipt: { research: { supplied } } }, scope: {} };
    return { action: { kind: "question", scope: "active" }, simulated: true };
  } });
  active.assisted = true;
  assistant.route("Que devient le bouton ?");
  await settle();
  assert.deepEqual(sent, [["interpret", reading.context], ["ask", reading.context]]);
  const texts = nodesWithin($("assistant-messages")).map(node => node.textContent);
  for (const text of ["sources-given", "sources-form-cut", "sources-changed"]) assert.ok(texts.includes(text), text);
});

test("a request that failed keeps its notes and reads them again", async () => {
  const note = { id: "p", sha256: "1" };
  let checks = 0, taken = 0;
  const notes = { references: () => [note], context: () => ({}), sent: () => { taken += 1; }, stops: () => false, render() {}, check: () => { checks += 1; } };
  const { assistant, active } = assistantFixture({ notes, run: async () => { throw new Error("changed"); } });
  active.assisted = true;
  assistant.route("/ask Que devient le bouton ?");
  await settle();
  assert.deepEqual([checks, taken], [1, 0]);
});

test("the chat shows the task under way, then only its result", async () => {
  const work = Promise.withResolvers();
  const { assistant, active, $, status } = assistantFixture({
    interpret: { action: { kind: "revise", scope: "active" }, simulated: false },
    stageInterpretedEdit: () => work.promise,
  });
  const texts = () => nodesWithin($("assistant-messages")).map(node => node.textContent).filter(Boolean);
  assistant.route("améliore le chapitre");
  await settle();
  assert.equal(status(), "assistant-rewriting · editorial-scope-chapter");
  assert.equal($("assistant-status").dataset.working, "true");
  assert.deepEqual(texts(), ["améliore le chapitre"]);
  // The rewrite is generated under the action's name, which the author never typed.
  const generation = { text: "assistant-action-revise", stopping: false };
  const ticket = await assistant.startEdit(generation.text, active.chapter.binding);
  assistant.followEdit(generation);
  assert.deepEqual(texts(), ["améliore le chapitre"]);
  generation.stopping = true;
  assistant.followEdit(generation);
  assert.equal(status(), "rewrite-stopping");
  await assistant.append(ticket, { kind: "text", text: "Rien à changer.", references: [], execution: null });
  assistant.followEdit(generation, true);
  work.resolve();
  await settle();
  assert.equal(status(), "");
  assert.deepEqual(texts(), ["améliore le chapitre", "Rien à changer."]);
});

test("an action that produced nothing says so in a few words, and can be sent again", async () => {
  let staged = 0;
  const { assistant, $, status } = assistantFixture({
    interpret: { action: { kind: "revise", scope: "active" }, simulated: false },
    stageInterpretedEdit: async () => { staged += 1; },
  });
  assistant.route("améliore le chapitre");
  await settle();
  assert.equal(status(), "");
  const nodes = nodesWithin($("assistant-messages"));
  assert.deepEqual(nodes.map(node => node.textContent).filter(Boolean), ["améliore le chapitre", "assistant-interrupted"]);
  await nodes.find(node => node.attributes["aria-label"] === "rewrite-regenerate").click();
  await settle();
  assert.equal(staged, 2);
});

test("the progress line names the chapter being worked on, whichever one is open", async () => {
  const chapterName = id => ({ ch: "Le signal", other: "Le quai" })[id] ?? null;
  const progress = async (action, scenes) => {
    const { assistant, active, status } = assistantFixture({
      interpret: { action, simulated: false }, stageInterpretedEdit: () => new Promise(() => {}), chapterName,
    });
    active.scenes = scenes;
    active.cursorScene = "s1";
    assistant.route("améliore");
    await settle();
    const before = status();
    active.chapter = { binding: { document_id: "other", revision_id: "o", revision_sha256: "o" } };
    active.scenes = [];
    assistant.update();
    assert.equal(status(), before);
    return before;
  };
  assert.equal(await progress({ kind: "revise", scope: "active" }), "assistant-rewriting · Le signal");
  const scenes = [{ id: "s1", title: "Après minuit" }, { id: "s2" }];
  assert.equal(await progress({ kind: "revise", scope: "scene", scene: 1 }, scenes), "assistant-rewriting · Le signal · Après minuit");
  assert.equal(await progress({ kind: "revise", scope: "scene", scene: 2 }, scenes), "assistant-rewriting · Le signal · scene 2");
  // A proposal written again has no action to read the chapter from.
  const { assistant, status } = assistantFixture({ chapterName });
  assistant.followEdit({ text: "Régénérer", stopping: false, document: "other" });
  assert.equal(status(), "assistant-rewriting · Le quai");
});

test("a rewrite started from the proposal shows its message and progress in the chat", async () => {
  const { assistant, $, status } = assistantFixture();
  const generation = { text: "Régénérer · plus court", stopping: false };
  assistant.followEdit(generation);
  assert.deepEqual(nodesWithin($("assistant-messages")).map(node => node.textContent).filter(Boolean), ["Régénérer · plus court"]);
  assert.equal(status(), "assistant-rewriting");
  generation.tools = [{ tool: "read_scene", detail: "2" }];
  assistant.followEdit(generation);
  assert.match(status(), /read_scene/u);
  // A finished run cannot clear the one that replaced it.
  const next = { text: "/insert Une pluie fine.", stopping: false };
  assistant.followEdit(next);
  assistant.followEdit(generation, true);
  assert.equal(status(), "assistant-drafting-insertion");
  assistant.followEdit(next, true);
  assert.equal(status(), "");
});

test("a proposal shows its changes, and a later one for the same chapter takes its place", async () => {
  const proposal = (id, status) => ({ id, text: id, source: { document_id: "ch", revision_id: "r", revision_sha256: "hash" },
    reply: { kind: "proposal", reference: { kind: "rewrite", run_id: id, sha256: id }, status, simulated: false } });
  const { assistant, $, active } = assistantFixture({
    changes: ({ sha256 }) => {
      if (sha256 === "lost") throw new Error("unreadable");
      return { message: `Message ${sha256}`, groups: [{ approved: false, changes: [{ before: "Un.", after: "Deux." }] }] };
    },
  });
  const ticket = await assistant.startEdit("first", active.chapter.binding);
  for (const id of ["first", "second", "lost"]) {
    await assistant.append({ ...ticket, turnId: id, text: id }, proposal(id, "ready").reply);
  }
  await settle();
  const texts = nodesWithin($("assistant-messages")).map(node => node.textContent);
  assert.ok(texts.includes("Message first"));
  assert.equal(texts.filter(text => text === "proposal-earlier").length, 2);
  // One that cannot be read keeps the plain line.
  assert.ok(texts.includes("assistant-proposal-ready"));
});

test("a proposal is accepted or rejected from its card, on the text it was written for", async () => {
  const decided = [];
  let selected = null;
  const { assistant, $, active } = assistantFixture({
    changes: () => ({ message: "", groups: [1, 2].map(index => ({ approved: false, changes: [{ before: "Un.", after: `Deux ${index}.` }] })) }),
    decideProposal: async (reply, _ticket, accept) => { decided.push([reply.reference.sha256, accept]); },
    proposalSelection: () => selected,
  });
  const nodes = () => nodesWithin($("assistant-messages"));
  const control = label => nodes().find(node => node.textContent?.startsWith(label));
  const ticket = await assistant.startEdit("one", active.chapter.binding);
  await assistant.append(ticket, { kind: "proposal", reference: { kind: "rewrite", run_id: "p", sha256: "p" }, status: "ready", simulated: false });
  await settle();
  await control("proposal-reject").click();
  await control("proposal-accept").click();
  assert.deepEqual(decided, [["p", false], ["p", true]]);
  selected = { count: 1, total: 2 };
  assistant.update();
  assert.equal(control("proposal-accept").textContent, "proposal-accept 1 / 2");
  selected = { count: 0, total: 2 };
  assistant.update();
  assert.equal(control("proposal-accept").disabled, true);
  active.chapter = { ...active.chapter, binding: { ...active.chapter.binding, revision_id: "later" } };
  assistant.update();
  assert.equal(nodes().find(node => node.children.includes(control("proposal-accept"))).hidden, true);
});

test("the latest reply can be copied or asked for again, and says when it was given", async () => {
  const regenerated = [];
  const copied = [];
  const { assistant, $, active, calls } = assistantFixture({
    regenerateProposal: async reply => { regenerated.push(reply.reference.sha256); },
    copy: async text => { copied.push(text); },
  });
  const icons = label => nodesWithin($("assistant-messages")).filter(node => node.attributes?.["aria-label"] === label);
  const ticket = await assistant.startEdit("one", active.chapter.binding);
  const text = { kind: "text", text: "La réponse.", simulated: false, references: [], execution: {} };
  const proposal = sha256 => ({ kind: "proposal", reference: { kind: "rewrite", run_id: sha256, sha256 }, status: "ready", simulated: false });
  await assistant.append({ ...ticket, turnId: "t1", text: "/ask Qui parle ?" }, text);
  assert.equal(icons("copy").length, 1);
  await icons("copy")[0].click();
  assert.deepEqual(copied, ["La réponse."]);
  calls.length = 0;
  await icons("rewrite-regenerate")[0].click();
  await settle();
  assert.ok(calls.includes("ask"));

  await assistant.append({ ...ticket, turnId: "t2", text: "two" }, proposal("p1"));
  await assistant.append({ ...ticket, turnId: "t3", text: "three" }, proposal("p2"));
  assert.equal(icons("rewrite-regenerate").length, 1, "only the latest reply offers another version");
  await icons("rewrite-regenerate")[0].click();
  assert.deepEqual(regenerated, ["p2"]);
  await assistant.append({ ...ticket, turnId: "t4", text: "four" }, { ...proposal("p3"), status: "applied" });
  assert.equal(icons("rewrite-regenerate").length, 0);

  const noon = new Date(2026, 4, 3, 12, 5).getTime();
  assert.ok(!replyTime(noon, noon + 1000).includes("2026"));
  assert.ok(replyTime(noon, noon + 86_400_000).includes("2026"));
});

test("an answer whose quotes were cut says that links may be missing", async () => {
  const { assistant, $, active } = assistantFixture({});
  const ticket = await assistant.startEdit("one", active.chapter.binding);
  const reply = outcome => ({ kind: "text", text: "La réponse.", simulated: false, references: [], execution: { receipt: { outcome } } });
  const notices = () => nodesWithin($("assistant-messages")).filter(node => node.textContent === "assistant-answer-cut").length;
  await assistant.append({ ...ticket, turnId: "t1", text: "/ask Qui ?" }, reply("completed"));
  assert.equal(notices(), 0);
  await assistant.append({ ...ticket, turnId: "t2", text: "/ask Où ?" }, reply("incomplete"));
  assert.equal(notices(), 1);
});

test("elapsed time reads in seconds, then minutes", () => {
  assert.deepEqual([400, 12_900, 65_000].map(elapsedTime), ["", "12 s", "1 min 05 s"]);
});

test("with confirmation on, plain text prepares a typed action and the second click only generates a draft", async () => {
  const { assistant, calls, active, $ } = assistantFixture({
    interpret: { action: { kind: "create_scene", title: "L’incendie" }, simulated: true },
  });
  active.confirmActions = true;
  active.editScene = "s1";
  active.scenes = [{ id: "s1" }];
  assistant.route("et si on rajoutan un ptit moment ou le feu reprend");
  await settle();
  assert.equal($("assistant-messages").children[0].tag, "p");
  const continueAction = nodesWithin($("assistant-messages")).find(node => node.textContent === "assistant-prepare-action");
  assert.ok(continueAction);
  assert.deepEqual(calls, ["new", "interpret", "dispatch", "append", "clear"]);
  continueAction.click();
  await settle();
  assert.deepEqual(calls.slice(-4), ["reserve_creation", "draft_creation", "dispatch", "append"]);
  assert.ok(nodesWithin($("assistant-messages")).some(node => node.textContent === "Un nouvel événement."));
});

/** An assistant whose interpreter gives `replies` in turn, with the turns
 * it was sent and the edits it staged. */
function askingFixture(...replies) {
  const sent = [];
  const staged = [];
  const fixture = assistantFixture({
    run: async turn => { sent.push(turn); return replies.shift(); },
    stageInterpretedEdit: async (...edit) => { staged.push(edit); },
  });
  return { sent, staged, ...fixture };
}
const asks = question => ({ action: { kind: "clarify", question }, simulated: false, answers: false });

test("an answer to the assistant's question completes the request it was about, on the same passage", async () => {
  const { assistant, active, sent, staged } = askingFixture(asks("La sélection ou la scène ?"),
    { ...asks("Lucie ou Lucy ?"), answers: true },
    { action: { kind: "revise", scope: "selection" }, simulated: false, answers: true });
  active.selection = { start: 3, end: 9 };
  assistant.route("change maelle par lucie");
  await settle();
  assert.equal("prior" in sent[0], false);
  // The editor dropped the selection; the question was about it.
  active.selection = null;
  assistant.route("sélection uniquement");
  await settle();
  assert.deepEqual(sent[1].prior, { request: "change maelle par lucie", question: "La sélection ou la scène ?" });
  assert.equal(sent[1].instruction, "sélection uniquement");
  assert.deepEqual(sent[1].scope, sent[0].scope);
  // A second question keeps the whole exchange.
  assistant.route("Lucie");
  await settle();
  const exchange = "change maelle par lucie\n\n> La sélection ou la scène ?\nsélection uniquement";
  assert.deepEqual(sent[2].prior, { request: exchange, question: "Lucie ou Lucy ?" });
  assert.equal(staged.length, 1);
  assert.equal(staged[0][0], `${exchange}\n\n> Lucie ou Lucy ?\nLucie`);
  assert.deepEqual(staged[0][1], { kind: "selection", selection_utf16: { start: 3, end: 9 }, scene_id: undefined });
  // The conversation names the action instead of repeating the request.
  assert.equal(staged[0][3], "assistant-action-revise");
});

test("a new request after a question stands alone and does not take the earlier passage", async () => {
  const { assistant, active, sent, staged } = askingFixture(asks(null),
    { action: { kind: "revise", scope: "selection" }, simulated: false, answers: false });
  active.selection = { start: 3, end: 9 };
  assistant.route("maelle");
  await settle();
  active.selection = null;
  assistant.route("raccourcis le chapitre");
  await settle();
  // A question the model left blank is the one the author saw.
  assert.deepEqual(sent[1].prior, { request: "maelle", question: "assistant-clarify" });
  assert.equal(staged[0][0], "raccourcis le chapitre");
  assert.deepEqual(staged[0][1], { kind: "chapter" });
});

test("an answer after the text changed no longer names the earlier passage", async () => {
  const { assistant, active, sent } = askingFixture(asks("Où ?"), { ...asks("Où ?"), answers: true });
  active.selection = { start: 3, end: 9 };
  assistant.route("change maelle par lucie");
  await settle();
  active.selection = null;
  active.chapter = { binding: { ...active.chapter.binding, revision_id: "r2" } };
  assistant.route("dans la sélection");
  await settle();
  assert.equal(sent[1].prior.request, "change maelle par lucie");
  assert.deepEqual(sent[1].scope, { kind: "chapter" });
});

test("a scene named or under the cursor is the only one edited while the chapter is open", async () => {
  const { assistant, active, $, sent, staged } = askingFixture(
    { action: { kind: "revise", scope: "scene", scene: 2 }, simulated: false, answers: false });
  active.scenes = [{ id: "s1" }, { id: "s2" }];
  active.cursorScene = "s2";
  assistant.route("améliore la scène");
  await settle();
  assert.equal(sent[0].cursor_scene, "s2");
  assert.deepEqual(sent[0].scope, { kind: "chapter" });
  assert.deepEqual(staged[0][1], { kind: "scene", scene_id: "s2" });
  // Shown for confirmation, the action names its target.
  active.confirmActions = true;
  assistant.render();
  const shows = text => nodesWithin($("assistant-messages")).some(node => node.textContent === text);
  assert.ok(shows("scene 2"));
  active.scenes = [{ id: "s1" }, { id: "s2", title: "La seconde scène", heading: "Autre" }];
  assistant.render();
  assert.ok(shows("La seconde scène"));
  // The number belongs to the text the request was about.
  active.chapter = { binding: { ...active.chapter.binding, revision_id: "r2" } };
  assistant.render();
  assert.ok(shows("scene 2"));
});

test("a request goes on in its chapter when the author opens another one", async () => {
  const away = { document_id: "other", revision_id: "o", revision_sha256: "other" };
  const start = async action => {
    let answer;
    const sent = [];
    const staged = [];
    const fixture = assistantFixture({
      run: turn => { sent.push(turn); return turn.kind === "interpret" ? new Promise(resolve => { answer = resolve; }) : { answer: "Réponse", references: [], execution: {}, scope: {} }; },
      stageInterpretedEdit: async (...edit) => { staged.push(edit); },
    });
    const { assistant, active } = fixture;
    active.assisted = true;
    const home = active.chapter;
    assistant.route("demande");
    await settle();
    active.chapter = { binding: away };
    active.raw = "elsewhere";
    active.dirty = true;
    answer({ action, simulated: false, answers: false });
    await settle();
    return { ...fixture, sent, staged, home };
  };
  const edited = await start({ kind: "revise", scope: "active" });
  const [, target, binding, , origin] = edited.staged[0];
  assert.deepEqual([target, binding, origin.raw], [{ kind: "chapter" }, edited.home.binding, "sample"]);
  const asked = await start({ kind: "question", scope: "active" });
  assert.deepEqual(asked.sent[1].binding, asked.home.binding);
  assert.ok(nodesWithin(asked.$("assistant-messages")).some(node => node.textContent === "Réponse"));
});

test("a scene the model picked without any sign of which one is asked about instead", async () => {
  const picked = { action: { kind: "revise", scope: "scene", scene: 2 }, simulated: false, answers: false };
  const { assistant, active, $, sent, staged } = askingFixture(picked, { ...picked, answers: true });
  active.scenes = [{ id: "s1" }, { id: "s2", title: "La seconde scène" }];
  const choice = text => nodesWithin($("assistant-messages")).find(node => node.tag === "button" && node.textContent === text);
  assistant.route("anémiore la scène");
  await settle();
  assert.equal(staged.length, 0);
  assert.ok(choice("scene 1"));
  choice("La seconde scène").click();
  await settle();
  assert.equal(sent[1].instruction, "La seconde scène");
  assert.deepEqual(staged[0][1], { kind: "scene", scene_id: "s2" });
});

test("a request designates a scene by its position or its name", () => {
  const scenes = [{ id: "s1" }, { id: "s2", heading: "Le départ" }, { id: "s3", title: "Scène" }];
  for (const text of ["améliore la scène 2", "la deuxième scène", "Improve the last scene", "la scène du depart"]) {
    assert.equal(designatesScene(text, scenes), true, text);
  }
  for (const text of ["anémiore la chose", "improve this", "améliore le passage"]) {
    assert.equal(designatesScene(text, scenes), false, text);
  }
  assert.equal(designatesScene("améliore la scène", scenes), false);
});

test("a question with choices is answered by a button, until it is settled", async () => {
  const choice = { kind: "clarify", question: "Quelle scène ?", options: ["Scène 1", "Scène 2"], recommended: true };
  const { assistant, active, $, sent, staged } = askingFixture({ action: choice, simulated: false, answers: false },
    { action: { kind: "revise", scope: "scene", scene: 1 }, simulated: false, answers: true });
  active.scenes = [{ id: "s1" }, { id: "s2" }];
  const choices = () => nodesWithin($("assistant-messages")).filter(node => node.tag === "button" && choice.options.includes(node.textContent));
  assistant.route("améliore la scène");
  await settle();
  assert.equal("cursor_scene" in sent[0], false);
  assert.deepEqual(choices().map(node => node.textContent), ["Scène 1", "Scène 2"]);
  choices()[0].click();
  await settle();
  assert.equal(sent[1].instruction, "Scène 1");
  assert.deepEqual(sent[1].prior, { request: "améliore la scène", question: "Quelle scène ?" });
  assert.deepEqual(staged[0][1], { kind: "scene", scene_id: "s1" });
  assert.deepEqual(choices(), []);
});

test("an interpreted action cannot proceed after its saved revision changes", async () => {
  const { assistant, calls, active, $ } = assistantFixture({
    interpret: { action: { kind: "create_chapter", title: null }, simulated: false },
  });
  active.confirmActions = true;
  assistant.route("I want the following part to start a new day");
  await settle();
  const continueAction = nodesWithin($("assistant-messages")).find(node => node.textContent === "assistant-prepare-action");
  active.chapter.binding = { ...active.chapter.binding, revision_id: "r2" };
  assistant.update();
  assert.equal(continueAction.disabled, true);
  continueAction.click();
  await settle();
  assert.deepEqual(calls, ["new", "interpret", "dispatch", "append", "clear"]);
});

const reviewFixture = () => ({
  current: true, cached: false,
  review: {
    id: "review", title: "The station", created_at_unix_ms: 10, rubric_version: 1, discussions: [],
    scope: { target: { kind: "chapter" }, source: { document_id: "ch", revision_id: "r", sha256: "hash" } },
    configuration: { model: "fixture", route: { provider: "mock" } },
    assessment: {
      complete: true, global_score: 76, overall: "The opening creates tension.", strengths: ["Clear viewpoint."],
      categories: [{ category: "pacing", score: 76, reason: "The second scene moves quickly." }],
      recommendations: [1, 2, 3].map(id => ({
        id: `rec-${id}`, title: `Recommendation ${id}`, summary: "Shorten the pause.", detail: "Trim an explanatory line.",
        references: [{ quote: "sample", source: { document_id: "ch", revision_id: "r", sha256: "hash", byte_range: { start: 0, end: 6 } } }],
      })),
    },
  },
});

test("the conversation renders the full editorial assessment with expandable recommendations and exact links", async () => {
  const review = reviewFixture();
  const jumps = [];
  const { assistant, calls, active, $ } = assistantFixture({ review, jump: async source => jumps.push(source) });
  active.assisted = true;
  assistant.route("/review");
  await settle();
  const transcript = nodesWithin($("assistant-messages"));
  const labels = transcript.map(node => node.textContent);
  assert.ok(labels.includes("7.6 / 10"));
  assert.ok(labels.includes("Recommendation 3"));
  assert.ok(labels.includes("Clear viewpoint."));
  assert.ok(labels.includes("The second scene moves quickly."));
  assert.ok(!labels.includes("assistant-report"));
  const link = transcript.find(node => node.tag === "button" && node.textContent === "editorial-go");
  assert.equal(link.disabled, false);
  link.click();
  assert.deepEqual(jumps, [review.review.assessment.recommendations[0].references[0].source]);
  active.dirty = true;
  assistant.update();
  assert.equal(link.disabled, true);
  assert.deepEqual(calls, ["new", "evaluate", "dispatch", "append", "clear"]);
});

test("the compact composer enters the same history and restores a saved report without rerunning the review", async () => {
  const review = reviewFixture();
  const savedConversation = { id: "c", title: "Station review", turns: [
    { id: "t", text: "Evaluate this chapter", reply: { kind: "review", review: "review", compare_to: null } },
  ] };
  const { calls, active, $ } = assistantFixture({ review, savedConversation });
  $("rewrite-open-conversation").events.click();
  await settle();
  assert.equal(active.assisted, true);
  assert.equal($("assistant-messages").hidden, true);
  // The entry holds the title and the time of day.
  nodesWithin($("assistant-history-list")).find(node => node.tag === "button"
    && nodesWithin(node).some(child => child.textContent === "Station review")).click();
  await settle();
  assert.equal($("assistant-history-list").hidden, true);
  assert.ok(nodesWithin($("assistant-messages")).some(node => node.textContent === review.review.assessment.overall));
  assert.deepEqual(calls, ["list", "show", "reset-edit", "saved-review"]);
});

test("the HTML uses one shared prompt and the assistant holds it", () => {
  const html = readFileSync(new URL("../frontend/index.html", import.meta.url), "utf8");
  const css = readFileSync(new URL("../frontend/studio.css", import.meta.url), "utf8");
  assert.equal(html.match(/<textarea[^>]+id="rewrite-instruction"/g)?.length, 1);
  assert.doesNotMatch(html, /id="(?:rewrite-conversation|assistant-references)"/);
  const pane = html.indexOf('id="assistant-pane"');
  const prompt = html.indexOf('id="rewrite-panel"');
  assert.ok(pane > 0 && pane < prompt && html.slice(pane, prompt).includes("</aside>"));
  assert.match(css, /\.assisted-layout > \.rewrite-panel \{ grid-area: 3 \/ 3;/);
  assert.match(css, /\.assisted-layout > \.writing-surface \{ grid-area: 2 \/ 1 \/ 4 \/ 2; \}/);
  assert.match(css, /\.assistant-scroll\s*\{[^}]*min-height: 0; overflow: hidden auto/);
});

test("Retry resends a failed request instead of only restoring its text", async () => {
  const { assistant, calls, active, $, status } = assistantFixture({
    run: async () => { calls.push("dispatch"); throw new Error("No model is loaded on the local server."); },
  });
  active.assisted = true;
  assistant.route("/ask Why does this dialogue feel unnatural?");
  await settle();
  assert.equal(status(), "No model is loaded on the local server.");
  assert.equal($("assistant-retry").hidden, false);
  calls.length = 0;
  $("assistant-retry").events.click();
  assert.deepEqual(calls, ["retry:/ask Why does this dialogue feel unnatural?"]);
  assert.equal($("assistant-retry").hidden, true);
});

test("history rows group by local day, newest first, with today and yesterday named", async () => {
  const { historyDays } = await import("../frontend/history-days.mjs");
  const now = new Date(2026, 11, 17, 15, 0).getTime();
  const at = (day, hour) => new Date(2026, 11, day, hour, 0).getTime();
  const rows = [
    { id: "a", updated: at(17, 14) }, { id: "b", updated: at(17, 0) }, { id: "c", updated: at(16, 23) },
    { id: "d", updated: at(12, 9) }, { id: "e", updated: undefined }, { id: "f", updated: at(12, 8) },
  ];
  const days = historyDays(rows, row => row.updated, now);
  assert.deepEqual(days.map(day => day.kind), ["today", "yesterday", "date", "unknown"]);
  assert.deepEqual(days.map(day => day.rows.map(row => row.id).join("")), ["ab", "c", "df", "e"]);
  assert.deepEqual(historyDays([], row => row.updated, now), []);
});

test("a draft is checked against the story bible on request, and stays a draft", async () => {
  const source = { document_id: "ch3", revision_id: "r3", revision_sha256: "s3", block_id: "b", byte_range: { start: 0, end: 4 } };
  const answers = [
    { simulated: false, check: { problems: [{ quotes: ["nouvel événement", "Un"], reason: "Il est ancien.", page: { id: "p", name: "Tiphaine" },
      label: "condition", fact: "muette depuis la mort de son père", told: { source, words: "plus prononcé un mot" } },
      { quotes: ["Un"], reason: "Trop tôt.", possible: true, page: { id: "p", name: "Tiphaine" }, label: null, fact: "Tiphaine cesse de parler", later: true, told: null }],
      pages: [{ id: "p", name: "Tiphaine" }], left_out: [], changed: ["5.2"], dropped: 1 } },
    { simulated: false, check: { problems: [], pages: [{ id: "p", name: "Tiphaine" }], left_out: [], changed: [], dropped: 0 } },
  ];
  const sent = [], jumps = [];
  const work = Promise.withResolvers();
  const { assistant, calls, $, status } = assistantFixture({
    chapterName: () => "La nuit noire", jump: async at => jumps.push(at),
    run: async turn => {
      sent.push(turn);
      if (turn.kind === "draft_creation") return { simulated: false, creation: { proposal_sha256: "hash", chapter: 1, scene: 2, inserted_text: "Un nouvel événement." } };
      if (sent.length === 2) await work.promise;
      const answer = answers.shift();
      if (!answer) throw new Error("no page");
      return answer;
    },
  });
  assistant.route("/create scene Écris la suite.");
  await settle();
  const shown = () => nodesWithin($("assistant-messages"));
  const has = text => shown().some(node => node.textContent === text);
  const check = () => shown().find(node => node.textContent === "draft-check").click();
  const before = calls.length;
  const messages = () => shown().filter(node => node.attributes.class === "assistant-author" || node.textContent?.startsWith("/create")).length;
  const told = messages();
  check();
  await settle();
  assert.deepEqual(sent[1], { kind: "check_draft", proposal: "hash" });
  // The check is a task of the chat, not a message of the author.
  assert.equal(status(), "draft-checking");
  assert.equal(messages(), told);
  work.resolve();
  await settle();
  assert.equal(status(), "");
  assert.ok(has("draft-check-one"));
  assert.ok(has("draft-check-possible"));
  assert.ok(shown().some(node => node.tag === "mark" && node.textContent === "nouvel événement"));
  assert.ok(has("Tiphaine · condition · muette depuis la mort de son père"));
  // Every line that one fact contradicts is quoted, and the same words are marked once.
  assert.equal(shown().filter(node => node.tag === "blockquote").length, 3);
  assert.equal(shown().filter(node => node.tag === "mark").length, 2);
  assert.ok(has("Tiphaine · draft-check-later · Tiphaine cesse de parler"));
  assert.ok(has("draft-check-changed 5.2"));
  shown().find(node => node.textContent === "La nuit noire").click();
  await settle();
  assert.deepEqual(jumps, [source]);
  // Nothing was saved, and the draft can still be inserted.
  assert.deepEqual(calls.slice(before), ["check_draft"]);
  assert.ok(has("assistant-insert-draft"));

  check();
  await settle();
  assert.ok(has("draft-check-none"));
  assert.ok(!shown().some(node => node.tag === "mark"));
  // A check that fails says why and keeps the last result.
  check();
  await settle();
  assert.equal(status(), "no page");
  assert.ok(has("draft-check-none"));
});

test("the check of the scenes stands in the conversation without being a turn of it", async () => {
  const opened = [], card = new NodeStub("card");
  let followed = 0;
  const { assistant, calls, active, $ } = assistantFixture({ sceneChecks: { card, open: target => opened.push(target), follow: () => { followed += 1; } } });
  const place = () => $("assistant-messages").children.indexOf(card);
  active.scenes = [{ id: "s1" }, { id: "s2" }];
  active.cursorScene = "s2";
  assistant.route("/check");
  assistant.route("/check scene");
  assert.deepEqual(opened, [null, { kind: "scene", documentId: "ch", sceneId: "s2" }]);
  assert.equal(place(), 0);
  assert.ok(assistant.checkShown() && followed);
  // No turn and no conversation is made for it.
  assert.ok(!calls.includes("new") && !calls.includes("append"));

  // What the author writes next comes below, and a new check moves the card to the end.
  assistant.route("/ask Who sings?");
  await settle();
  assert.equal(place(), 0);
  assert.ok($("assistant-messages").children.length > 1);
  assistant.route("/check book");
  assert.equal(place(), $("assistant-messages").children.length - 1);

  // Another conversation does not show it, until it is asked for.
  $("assistant-new").events.click();
  assert.equal(place(), -1);
  assert.equal(assistant.checkShown(), false);
  assistant.showCheck();
  assert.equal(place(), 0);
});

const opinionReply = texts => ({ opinion: { opinion: "Oui.", gains: ["Plus vif."], losses: [], conflicts: [],
  versions: texts.map(([kind, text]) => ({ kind, text, note: "" })) }, scope: { target: {} }, simulated: false, execution: {} });

test("an opinion on the author's version keeps its thread on the same passage", async () => {
  const opinion = { action: { kind: "opinion" }, simulated: false, answers: false };
  const { assistant, active, sent } = askingFixture(opinion, opinionReply([["yours", "Un."]]),
    opinion, opinionReply([["other", "Deux."]]), { action: { kind: "question", scope: "selection" }, simulated: false, answers: false });
  active.selection = { start: 3, end: 9 };
  assistant.route("Ma version : « Un. » Elle est bien ?");
  await settle();
  await settle();
  assert.deepEqual(sent.map(turn => turn.kind), ["interpret", "opinion"]);
  assert.equal("after_opinion" in sent[0], false);
  assert.equal(sent[1].message, "Ma version : « Un. » Elle est bien ?");
  assert.equal(sent[1].prior, null);
  // The editor dropped the selection, and the author goes on.
  active.selection = null;
  assistant.route("et comme ça : « Deux. »");
  await settle();
  await settle();
  assert.equal(sent[2].after_opinion, true);
  assert.deepEqual(sent[3].scope, sent[1].scope);
  assert.equal(sent[3].prior.conversation_id, "c");
  // Another passage starts afresh.
  active.selection = { start: 20, end: 30 };
  assistant.route("Pourquoi ce passage ?");
  await settle();
  assert.equal("after_opinion" in sent[4], false);
});

test("a version typed without a selection stays in the prompt until a passage is chosen", async () => {
  const { assistant, calls, status } = assistantFixture();
  assistant.route("/opinion Ma version : « Un. »");
  await settle();
  assert.equal(status(), "opinion-select");
  assert.equal(calls.includes("clear"), false);
  assert.equal(calls.includes("dispatch"), false);
});

async function opinionFixture(options = {}) {
  const opened = [], decided = [], taken = [], notices = [];
  const fixture = assistantFixture({
    openProposal: async (entry, ticket) => { opened.push([entry.reference.sha256, entry.status, ticket.id, entry.version]); },
    decideProposal: async (...args) => { decided.push(args); },
    takeVersion: async args => { taken.push(args); },
    notify: error => notices.push(error.message ?? error),
    ...options,
  });
  const { assistant, $, active } = fixture;
  const reply = { kind: "opinion", request: "Ma version", ...opinionReply([["corrected", "Il se tut."], ["yours", "Il se tue."]]), scope: {},
    taken: [0, 1].map(version => ({ version, reference: { kind: "passage", session_id: "s", sha256: `v${version}` }, status: "ready" })) };
  const ticket = await assistant.startEdit("Ma version", active.chapter.binding);
  await assistant.append(ticket, reply);
  const control = label => nodesWithin($("assistant-messages")).find(node => node.textContent === label);
  return { ...fixture, opened, decided, taken, notices, reply, control };
}

test("a version is compared with the manuscript first, and never accepted by looking at it", async () => {
  const { assistant, active, opened, decided, taken, control } = await opinionFixture();
  await control("opinion-preview-yours").click();
  await control("opinion-preview-corrected").click();
  assert.deepEqual(taken.map(({ version, passage }) => [version, passage]), [[1, undefined], [0, undefined]]);
  assert.deepEqual(opened, [["v1", "ready", "c", "opinion-version-yours"], ["v0", "ready", "c", "opinion-version-corrected"]]);
  assert.deepEqual(decided, []);
  active.chapter = { ...active.chapter, binding: { ...active.chapter.binding, revision_id: "later" } };
  assistant.update();
  assert.equal(control("opinion-preview-yours").hidden, true);
  assert.equal(control("opinion-preview-corrected").hidden, true);
});

test("a version is prepared once, whatever the clicks, and not over unsaved words", async () => {
  let release;
  const { assistant, active, opened, taken, control } = await opinionFixture({
    takeVersion: args => { taken.push(args); return new Promise(resolve => { release = resolve; }); },
  });
  const first = control("opinion-preview-corrected").click();
  assert.equal(control("opinion-preview-corrected").disabled, true);
  await control("opinion-preview-corrected").click();
  await control("opinion-preview-yours").click();
  release();
  await first;
  assert.equal(taken.length, 1);
  assert.equal(opened.length, 1);
  assert.equal(control("opinion-preview-corrected").disabled, false);
  active.dirty = true;
  assistant.update();
  assert.equal(control("opinion-preview-corrected").disabled, true);
  await control("opinion-preview-corrected").click();
  assert.equal(taken.length, 1);
});

test("a version prepared for a project that closed meanwhile opens nothing", async () => {
  let fixture;
  fixture = await opinionFixture({ takeVersion: async () => { fixture.active.projectId = "other"; fixture.assistant.reset(); } });
  await fixture.control("opinion-preview-corrected").click();
  assert.deepEqual(fixture.opened, []);
  assert.deepEqual(fixture.notices, []);
});

test("a comparison that cannot open says so, decides nothing and can be tried again", async () => {
  let fails = true;
  const { opened, decided, notices, control } = await opinionFixture({
    openProposal: async entry => { if (fails) throw new Error("gone"); opened.push(entry.reference.sha256); },
  });
  await control("opinion-preview-corrected").click();
  assert.deepEqual(notices, ["gone"]);
  fails = false;
  await control("opinion-preview-corrected").click();
  assert.deepEqual([opened, decided], [["v0"], []]);
});

test("once the chapter has changed, a version is compared only with a passage the author selects", async () => {
  const { assistant, active, opened, taken, notices, control } = await opinionFixture();
  assert.equal(control("opinion-changed").hidden, true);
  const binding = { ...active.chapter.binding, revision_id: "later" };
  active.chapter = { ...active.chapter, binding };
  assistant.update();
  assert.equal(control("opinion-changed").hidden, false);
  await control("opinion-compare-corrected").click();
  assert.deepEqual([taken, notices], [[], ["opinion-changed"]]);
  active.selection = { start: 4, end: 9 };
  await control("opinion-compare-corrected").click();
  assert.deepEqual(taken[0].passage, { binding, scope: { kind: "selection", scene_id: null, selection_utf16: { start: 4, end: 9 } } });
  assert.equal(opened.length, 1);
});

test("a proposal too long for its card is read in the manuscript before it can be accepted", async () => {
  const opened = [], decided = [];
  let selected = null;
  const { assistant, $, active } = assistantFixture({
    changes: () => ({ message: "", groups: [{ approved: false, changes: [{ before: "Un. ".repeat(500), after: "Deux." }] }] }),
    openProposal: async reply => { opened.push(reply.reference.sha256); },
    decideProposal: async (_reply, _ticket, accept) => { decided.push(accept); },
    proposalSelection: () => selected,
  });
  const control = label => nodesWithin($("assistant-messages")).find(node => node.textContent?.startsWith(label));
  const ticket = await assistant.startEdit("one", active.chapter.binding);
  await assistant.append(ticket, { kind: "proposal", reference: { kind: "rewrite", run_id: "p", sha256: "p" }, status: "ready", simulated: false });
  await settle();
  const button = control("proposal-review");
  await button.click();
  assert.deepEqual([opened, decided], [["p"], []]);
  selected = { count: 1, total: 1, reviewed: true };
  assistant.update();
  assert.equal(button.textContent, "proposal-accept");
  await button.click();
  assert.deepEqual(decided, [true]);
});
