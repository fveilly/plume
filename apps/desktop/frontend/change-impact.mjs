import { createImpactScan } from "./impact-scan.mjs";
import { knowledgeValueLabel } from "./knowledge.mjs";
import { formatNumber, locale, named, t } from "./localization.mjs";
import { createRepairReview } from "./repair-review.mjs";
import { affectedGroups, reasonText, trackLabel } from "./translation-facts.mjs";

const limitNames = ["dependency_depth", "dependency_edges", "manuscript_bytes", "mentions"];
const nodeKey = ({ kind, id }) => `${kind}/${id}`;
const short = (id) => id.slice(0, 8);
const readable = (key) => named("value", key);
const nodeKinds = ["entity", "decision", "record", "fact"];
const ambiguous = (mention) => mention.possible_entities.length > 1;
const assessment = (value) => named("impact-assessment", value);
const tick = (value) => Number.isSafeInteger(value) ? String(value) : t("impact-see-json");

export function candidateKey({ kind, candidate_id, decision_id, record_id, assertion_id, revision }) {
  return `${kind}/${candidate_id ?? decision_id ?? record_id ?? assertion_id}/${revision.id}/${revision.sha256}`;
}

export function selectCurrentCandidates(keys, options) {
  return options.filter(({ mutation }) => keys.has(candidateKey(mutation)));
}

export function filterFindings(report, { root, chapter, onlyAmbiguous }) {
  let records = report.dependencies.records;
  let uses = report.facts?.uses ?? [];
  if (root) {
    const reverse = new Map();
    for (const [index, edge] of report.dependencies.edges.entries()) {
      const key = nodeKey(edge.pinned_reference.node);
      if (!reverse.has(key)) reverse.set(key, []);
      reverse.get(key).push(index);
    }
    const paths = new Map([[root, []]]);
    const pending = [root];
    for (const key of pending) {
      for (const index of reverse.get(key) ?? []) {
        const dependent = nodeKey(report.dependencies.edges[index].dependent.node);
        if (paths.has(dependent)) continue;
        paths.set(dependent, [...paths.get(key), index]);
        pending.push(dependent);
      }
    }
    records = records.flatMap((record) => {
      const path = paths.get(nodeKey(record.affected.node));
      return path ? [{ ...record, path }] : [];
    });
    uses = uses.flatMap((use) => {
      const path = paths.get(nodeKey(use.fact));
      return path ? [{ ...use, path }] : [];
    });
  }
  if (chapter) {
    records = records.filter(({ path }) => path.some((index) => report.dependencies.edges[index].evidence?.document_id === chapter));
    uses = uses.filter(({ source }) => source.document_id === chapter);
  }
  const mentions = report.mentions.filter((mention) => (!chapter || chapter === mention.source.document_id)
    && (!root || mention.changed_entities.some((id) => nodeKey({ kind: "entity", id }) === root))
    && (!onlyAmbiguous || ambiguous(mention)));
  return { records, mentions, uses };
}

export function createChangeImpact({ request, runScan, cancelScan, translations, openTranslation, action, confirmAction, element, button, detail, isBusy, refreshManuscript }) {
  const $ = (id) => document.getElementById(id);
  const state = { options: null, keys: new Set(), preview: null, names: new Map(), chapters: new Map() };
  const picked = () => selectCurrentCandidates(state.keys, state.options?.candidates ?? []);
  const scan = createImpactScan({ request, runScan, cancelScan, action, element, detail, isBusy });
  const repairs = createRepairReview({ request, action, confirmAction, element, button, detail, isBusy,
    async afterWrite() {
      await refreshManuscript();
      await reload();
      if (state.preview) await readPreview(state.preview.sha256);
    },
  });

  function nodeName(node) {
    const title = state.names.get(nodeKey(node));
    return title ? `${title} · ${short(node.id)}` : `${named("impact-node", node.kind)} · ${short(node.id)}`;
  }

  function setOptions(select, entries, value) {
    select.replaceChildren(...entries.map(([key, text]) => {
      const option = element("option", text);
      option.value = key;
      return option;
    }));
    select.value = entries.some(([key]) => key === value) ? value : entries[0][0];
  }

  function renderBuilder(firstLoad = false) {
    const sidebar = $("impact-candidates");
    sidebar.replaceChildren();
    if (!state.options) return;
    const { candidates, chapters, recent, limits } = state.options;
    if (!candidates.length) sidebar.append(element("p", t("impact-no-candidates"), "muted"));
    for (const candidate of candidates) {
      const key = candidateKey(candidate.mutation);
      const row = element("label", undefined, "impact-choice");
      const input = element("input");
      input.type = "checkbox";
      input.checked = state.keys.has(key);
      input.dataset.node = nodeKey(candidate.node);
      input.addEventListener("change", () => {
        if (input.checked) state.keys.add(key);
        else state.keys.delete(key);
        $("impact-progress").textContent = "";
        updateControls();
      });
      const title = element("span");
      title.append(element("strong", candidate.title), element("small", `${candidate.changes.map((kind) => named("impact-change", kind)).join(" · ")} · ${short(candidate.mutation.revision.id)}`));
      row.append(input, title);
      sidebar.append(row);
    }
    const scan = $("impact-scope");
    const previous = firstLoad ? "all" : scan.value;
    setOptions(scan, [["", t("impact-choose-scope")], ["all", t("impact-all-chapters")], ["none", t("impact-skip-scan")],
      ...chapters.map(({ id, file_name }) => [id, file_name])], previous);
    if (firstLoad) for (const name of limitNames) $(`impact-${name}`).value = limits[name];
    const history = $("impact-history");
    history.replaceChildren();
    if (!recent.length) history.append(element("p", t("impact-no-saved"), "muted"));
    for (const { sha256, modified_at_unix_ms } of recent) {
      const time = modified_at_unix_ms == null ? "" : new Date(modified_at_unix_ms).toLocaleString(locale);
      const open = button(`${sha256.slice(0, 12)}${time ? ` · ${time}` : ""}`, () => action(() => readPreview(sha256)), "secondary");
      open.title = sha256;
      history.append(open);
    }
    updateControls();
  }

  async function reload(candidate) {
    const firstLoad = !state.options;
    const options = await request("options");
    const selections = selectCurrentCandidates(state.keys, options.candidates);
    let message = selections.length === state.keys.size ? "" : t("impact-selection-gone");
    if (candidate) {
      const key = candidateKey(candidate);
      const entry = options.candidates.find(({ mutation }) => candidateKey(mutation) === key);
      if (!entry) {
        message = t("impact-revision-unavailable");
      } else {
        const index = selections.findIndex(({ node }) => nodeKey(node) === nodeKey(entry.node));
        if (index >= 0) selections[index] = entry;
        else if (selections.length < options.max_candidates) selections.push(entry);
        else message = t("impact-too-many", { count: options.max_candidates });
      }
    }
    state.options = options;
    state.keys = new Set(selections.map(({ mutation }) => candidateKey(mutation)));
    $("impact-progress").textContent = message;
    renderBuilder(firstLoad);
  }

  function list(texts, ordered = false) {
    const node = element(ordered ? "ol" : "ul", undefined, "impact-list");
    for (const text of texts) node.append(element("li", text));
    return node;
  }

  function comparison(before, after) {
    const container = element("div", undefined, "impact-compare");
    for (const [heading, text] of [[t("original"), before], [t("proposed"), after]]) {
      const pane = element("div");
      pane.append(element("h5", heading), element("p", text, "world-prose"));
      container.append(pane);
    }
    return container;
  }

  function timeLabel(time) {
    if (time.kind === "exact") return t("impact-tick", { tick: tick(time.tick) });
    if (time.kind === "interval") return t("impact-ticks", { start: tick(time.start), end: tick(time.end) });
    if (time.kind === "approximate") return t("impact-ticks-about", { start: tick(time.earliest), end: tick(time.latest) });
    return t("unknown");
  }

  function audienceLabel(audience) {
    if (audience.kind === "character") return nodeName({ kind: "entity", id: audience.entity_id });
    return audience.kind === "reader" ? t("reader") : t("narrator");
  }

  function disclosureLabel(visibility) {
    if (visibility.kind === "author_only") return t("impact-author-only");
    if (visibility.kind === "unknown") return t("unknown");
    const scene = ({ source, scene_id }) => `${state.chapters.get(source.document_id) ?? source.document_id} · ${t("impact-source-scene", { scene: short(scene_id) })}`;
    const lines = [
      [t("reader"), visibility.reader_from], [t("narrator"), visibility.narrator_from],
    ].filter(([, anchor]) => anchor).map(([audience, anchor]) => `${audience} · ${scene(anchor)}`);
    for (const { character, from, learned_at } of visibility.characters) {
      lines.push(`${audienceLabel({ kind: "character", entity_id: character.entity_id })} · ${scene(from)} · ${learned_at === null ? t("impact-learning-unknown") : t("impact-learns-at", { tick: tick(learned_at) })}`);
    }
    return lines.join("\n") || t("impact-no-audience");
  }

  function factLabel({ value, story_scope, modality, polarity, qualification }) {
    const scope = story_scope.kind === "during" ? timeLabel(story_scope.time)
      : story_scope.kind === "observed_at" ? t("impact-observed", { id: short(story_scope.event_id) }) : null;
    return [knowledgeValueLabel(value), polarity === "negative" ? t("impact-negated") : null,
      modality === "as_stated" ? null : readable(modality), scope, qualification].filter(Boolean).join("\n");
  }

  function renderOverlay(report) {
    const area = $("impact-overlay");
    area.replaceChildren();
    for (const overlay of report.overlay) {
      const change = element("article", undefined, "impact-change");
      change.append(element("h4", nodeName(overlay.active.node)), element("p", t("impact-revisions", { before: short(overlay.active.revision.id), after: short(overlay.candidate.revision.id) }), "muted"));
      for (const delta of overlay.changes) {
        if (delta.kind === "event_timing") change.append(element("p", t("impact-change-event-timing"), "impact-property"), comparison(timeLabel(delta.before), timeLabel(delta.after)));
        if (delta.kind === "revelation") change.append(element("p", t("impact-change-revelation"), "impact-property"), comparison(disclosureLabel(delta.before), disclosureLabel(delta.after)));
        if (delta.kind === "fact") change.append(element("p", t("impact-fact-states"), "impact-property"),
          comparison(factLabel(delta.before), factLabel(delta.after)));
        if (delta.kind === "claim") change.append(element("p", t("impact-change-claim"), "impact-property"),
          comparison(delta.before, delta.after), comparison(timeLabel(delta.before_time), timeLabel(delta.after_time)));
        if (delta.kind === "canon_evidence") change.append(element("p", t("impact-change-canon-evidence"), "impact-property"),
          comparison(t("impact-spans", { count: delta.before }), t("impact-spans", { count: delta.after })),
          ...(delta.dependencies_changed ? [element("p", t("impact-links-changed"))] : []));
        if (delta.kind === "rename") change.append(comparison(delta.before.join(" · "), delta.after.join(" · ")));
        if (delta.kind === "attributes") {
          const names = new Set([...Object.keys(delta.before), ...Object.keys(delta.after)]);
          for (const name of names) {
            const before = Object.hasOwn(delta.before, name) ? delta.before[name] : null;
            const after = Object.hasOwn(delta.after, name) ? delta.after[name] : null;
            if (before === after) continue;
            change.append(element("p", name, "impact-property"), comparison(before ?? t("impact-absent"), after ?? t("impact-absent")));
          }
        }
        if (delta.kind === "rule") {
          const rule = (text, constraints) => [text, ...constraints.map((item) => `• ${item}`)].join("\n");
          change.append(comparison(rule(delta.before, delta.before_constraints), rule(delta.after, delta.after_constraints)));
        }
      }
      const format = overlay.active.node.kind === "entity" ? "Markdown" : "JSON";
      change.append(detail(t("impact-original-source", { format }), overlay.before), detail(t("impact-proposed-source", { format }), overlay.after));
      area.append(change);
    }
  }

  function evidenceLocation(source) {
    return `${state.chapters.get(source.document_id) ?? source.document_id} · ${t("byte-range", source.byte_range)}`;
  }

  function sourceDetails(source) {
    return [evidenceLocation(source), t("impact-source", { revision: source.revision_id }), `SHA-256 ${source.revision_sha256}`,
      t("impact-source-block", { block: source.block_id })].join("\n");
  }

  function chronologyText(statement) {
    const name = id => nodeName({ kind: "record", id });
    if (statement.kind === "time") return `${name(statement.event_id)} · ${timeLabel(statement.time)}`;
    const { at_least: least, at_most: most } = statement.gap ?? {};
    const gap = least != null && most != null ? t(least === most ? "impact-gap-exact" : "impact-gap-between", { least, most })
      : least != null ? t("impact-gap-least", { least }) : most != null ? t("impact-gap-most", { most }) : null;
    return `${t("impact-before", { first: name(statement.before), second: name(statement.after) })}${gap ? `, ${gap}` : ""}`;
  }

  function renderContinuity(continuity) {
    const area = $("impact-continuity");
    $("impact-continuity-panel").hidden = !continuity;
    area.replaceChildren();
    if (!continuity) return;
    const { introduced = [], settled = [], complete = true } = continuity.chronology ?? {};
    for (const [title, conflicts] of [[t("impact-introduced"), introduced], [t("impact-settled"), settled]]) {
      if (!conflicts.length) continue;
      area.append(element("h4", title));
      for (const { certainty, statements } of conflicts) {
        const row = element("details", undefined, "impact-path");
        row.open = conflicts === introduced;
        row.append(element("summary", certainty === "confirmed" ? t("impact-confirmed") : t("impact-possible")), list(statements.map(chronologyText)));
        area.append(row);
      }
    }
    if (!complete) area.append(element("p", t("impact-chronology-partial"), "muted"));
    if (!continuity.audiences.length && !continuity.links.length && !introduced.length && !settled.length) {
      area.append(element("p", t("impact-no-continuity"), "muted"));
    }
    if (continuity.audiences.length) {
      area.append(element("h4", t("impact-audience-shifts")), list(continuity.audiences.map(({ record_id, audience, manuscript_order, story_time }) =>
        `${nodeName({ kind: "record", id: record_id })} · ${audienceLabel(audience)} · ${t("impact-manuscript-order", { shift: readable(manuscript_order) })}${story_time ? ` · ${t("impact-story-order", { shift: readable(story_time) })}` : ""}`)));
    }
    for (const link of continuity.links) {
      const { relation, declaring, target, before, after, evidence, evidence_state, reference_state } = link;
      const disclosure = element("details", undefined, "impact-path");
      const summary = element("summary", `${nodeName(declaring.node)} ${readable(relation)} ${nodeName(target.node)} · ${assessment(after)}`);
      if (after === "confirmed_conflict") summary.className = "impact-coverage-summary";
      disclosure.append(summary, element("p", t("impact-assessed", { before: assessment(before), after: assessment(after) })));
      if (after === "confirmed_conflict") disclosure.append(element("p", relation === "precedes"
        ? t("impact-overlap")
        : t("impact-late-foreshadowing")));
      disclosure.append(element("p", `${t("impact-target-revision", { revision: target.revision.id })} · ${readable(reference_state)}`, "muted"), detail(`${t("impact-evidence")} · ${readable(evidence_state)}`, sourceDetails(evidence)));
      area.append(disclosure);
    }
  }

  /** Passages linked to the facts in view. Links the author has not reviewed stay apart. */
  function renderFactUses(report, uses) {
    const area = $("impact-facts");
    $("impact-facts-panel").hidden = !report.facts?.uses.length;
    area.replaceChildren();
    for (const [title, group] of [
      [t("impact-reviewed-links"), uses.filter(({ classification }) => classification === "review_only")],
      [t("impact-unreviewed-links"), uses.filter(({ classification }) => classification !== "review_only")],
    ]) {
      if (!group.length) continue;
      area.append(element("h4", `${title} (${formatNumber(group.length)})`));
      for (const use of group) {
        const row = element("details", undefined, "impact-path");
        const place = use.current ?? use.source;
        row.append(element("summary", `“${use.quote}” · ${readable(use.role.relation)} · ${state.chapters.get(place.document_id) ?? place.document_id}`));
        row.append(list([
          `${nodeName(use.fact)} · ${use.path.length ? t("impact-reached", { count: use.path.length }) : t("impact-direct")}`,
          use.role.kind === "evidence" ? t("impact-recorded-evidence") : t("impact-recorded-use"),
          use.names === "earlier" && t("impact-names-earlier"),
          use.names === "property_only" && t("impact-names-property"),
          use.discovery?.kind === "semantic_candidate" && t("impact-by-model"),
          !use.current && t("impact-paragraph-changed"),
        ].filter(Boolean)));
        for (const index of use.path) {
          const edge = report.dependencies.edges[index];
          row.append(element("p", `${nodeName(edge.pinned_reference.node)} → ${nodeName(edge.dependent.node)} · ${readable(edge.link.relation ?? edge.link.kind)}`, "muted"));
        }
        row.append(element("pre", sourceDetails(place)));
        area.append(row);
      }
    }
    if (!uses.length) area.append(element("p", t("impact-no-passages"), "muted"));
  }

  function renderFindings() {
    const { report } = state.preview.review;
    const { records, mentions, uses } = filterFindings(report, {
      root: $("impact-filter-change").value,
      chapter: $("impact-filter-chapter").value,
      onlyAmbiguous: $("impact-only-ambiguous").checked,
    });
    const dependencies = $("impact-dependencies");
    dependencies.replaceChildren();
    if (!records.length) dependencies.append(element("p", t("impact-no-dependencies"), "muted"));
    for (const kind of nodeKinds) {
      const group = records.filter(({ affected }) => affected.node.kind === kind);
      if (!group.length) continue;
      dependencies.append(element("h4", `${t("impact-dependencies", { kind: named("impact-node", kind) })} (${formatNumber(group.length)})`));
      for (const { affected, path } of group) {
        const disclosure = element("details", undefined, "impact-path");
        const count = t("impact-steps", { count: path.length });
        disclosure.append(element("summary", `${nodeName(affected.node)} · ${count} · ${t("impact-review-only")}`));
        const steps = element("ol", undefined, "impact-list");
        for (const index of path) {
          const edge = report.dependencies.edges[index];
          const role = readable(edge.link.relation ?? edge.link.kind);
          const step = element("li", `${nodeName(edge.pinned_reference.node)} → ${nodeName(edge.dependent.node)} · ${role}`);
          step.append(element("p", `${t("impact-pinned-revision", { revision: edge.pinned_reference.revision.id })} · ${readable(edge.reference_state)}`, "muted"));
          step.append(element("p", t("impact-dependent-revision", { revision: edge.dependent.revision.id }), "muted"));
          if (edge.evidence) step.append(detail(`${t("impact-evidence")} · ${readable(edge.evidence_state)}`, sourceDetails(edge.evidence)));
          else step.append(element("p", t("impact-no-evidence"), "muted"));
          steps.append(step);
        }
        disclosure.append(steps);
        dependencies.append(disclosure);
      }
    }
    renderFactUses(report, uses);
    const passages = $("impact-results-mentions");
    passages.replaceChildren();
    if (!mentions.length) passages.append(element("p", t("impact-no-mentions"), "muted"));
    for (const [chapter, file] of state.chapters) {
      const group = mentions.filter(({ source }) => source.document_id === chapter);
      if (!group.length) continue;
      passages.append(element("h4", `${file} (${group.length})`));
      for (const mention of group) {
        const item = element("details", undefined, "impact-path");
        const resolution = t(ambiguous(mention) ? "impact-ambiguous" : "impact-mention");
        item.append(element("summary", `“${mention.matched_text}” · ${resolution} · ${t("byte-range", mention.source.byte_range)}`));
        item.append(list(mention.possible_entities.map((id) => nodeName({ kind: "entity", id }))));
        item.append(element("pre", `${sourceDetails(mention.source)}\n${t("impact-source-scene", { scene: mention.scene_id })}`));
        passages.append(item);
      }
    }
  }

  function renderCoverage(report, hash) {
    const area = $("impact-coverage");
    const { dependency_graph: graph, manuscript, excluded } = report.coverage;
    const { limits } = report.request;
    const chapters = manuscript.chapters;
    const checked = chapters.filter((chapter) => chapter.state === "scanned").length;
    area.replaceChildren(element("p", t("impact-partial"), "impact-coverage-summary"));
    area.append(list([
      t("impact-cover-links", { seen: graph.traversed_edges, all: graph.recorded_edges }),
      t("impact-cover-chapters", { seen: checked, all: chapters.length, excluded: manuscript.blocks_excluded }),
      t("impact-cover-mentions", { count: manuscript.ambiguous_mentions, forms: manuscript.rename_forms_without_words }),
      t("impact-cover-stale", { count: graph.stale_or_unresolved_references, links: graph.missing_or_stale_evidence }),
    ]));
    const facts = report.facts?.coverage;
    if (facts?.facts_reached) area.append(list([
      t("impact-cover-facts", { seen: facts.facts_reached, all: facts.approved_facts, links: facts.reviewed_links, open: facts.unreviewed_links }),
      t("impact-cover-edited", { count: facts.edited_passages, other: facts.outside_validity }),
      t("impact-cover-recorded"),
    ]));
    const gaps = [
      facts?.limit_reached && t("impact-limit-facts"),
      graph.depth_limit_reached && t("impact-limit-depth-reached"),
      graph.edge_limit_reached && t("impact-limit-edges-reached"),
      graph.cycle_detected && t("impact-cycle"),
      report.continuity?.link_limit_reached && t("impact-limit-continuity"),
      report.continuity?.audience_limit_reached && t("impact-limit-audience"),
    ].filter(Boolean);
    if (gaps.length) area.append(list(gaps));
    if (chapters.length) {
      const states = element("details", undefined, "impact-path");
      states.append(element("summary", t("impact-chapter-coverage")), list(chapters.map((chapter) => `${chapter.file_name} · ${named("impact-scan", chapter.state)}${chapter.identity_diagnostics ? ` · ${t("impact-identity-notes", { count: chapter.identity_diagnostics })}` : ""}`)));
      area.append(states);
    }
    area.append(detail(t("impact-scope-limits"), [
      ...excluded.map((key) => named("impact-excluded", key)), "",
      t("impact-limits-links", { depth: limits.dependency_depth, links: limits.dependency_edges }),
      t("impact-limits-read", { read: manuscript.manuscript_bytes_checked, limit: limits.manuscript_bytes, mentions: limits.mentions }),
      "", t("impact-report-hash", { hash }), t("impact-manifest-hash", { hash: report.base.indexed_manifest_sha256 }),
    ].join("\n")));
  }

  function renderPreview(preview) {
    const same = state.preview?.sha256 === preview.sha256;
    state.preview = preview;
    const { report, status } = preview.review;
    $("impact-empty").hidden = true;
    $("impact-report").hidden = false;
    const banner = $("impact-status");
    const conflict = report.continuity?.links.some(({ after }) => after === "confirmed_conflict")
      || report.continuity?.chronology?.introduced.some(({ certainty }) => certainty === "confirmed");
    banner.textContent = status === "stale" ? t("impact-stale")
      : conflict ? t("impact-has-conflict") : t("impact-needs-review");
    banner.dataset.status = status;
    scan.bind(preview);
    repairs.bind(preview);
    void renderTranslations(preview.sha256, status);
    if (same) return;
    $("impact-sha").value = preview.sha256;
    state.names = new Map((report.labels ?? []).map(({ node, title }) => [nodeKey(node), title]));
    state.chapters = new Map(report.coverage.manuscript.chapters.map(({ document_id, file_name }) => [document_id, file_name]));
    setOptions($("impact-filter-change"), [["", t("impact-all-changes")], ...report.overlay.map(({ active }) => [nodeKey(active.node), nodeName(active.node)])], "");
    setOptions($("impact-filter-chapter"), [["", t("impact-all-chapters")], ...state.chapters], "");
    $("impact-only-ambiguous").checked = false;
    renderOverlay(report);
    renderContinuity(report.continuity);
    renderFindings();
    renderCoverage(report, preview.sha256);
    $("impact-report").scrollIntoView({ block: "start" });
  }

  /** The groups of each edition that the previewed change touches. */
  async function renderTranslations(sha256, status) {
    const panel = $("impact-translations-panel");
    const area = $("impact-translations");
    panel.hidden = true;
    area.replaceChildren();
    if (status === "stale") return;
    try {
      const report = await translations(sha256);
      if (state.preview?.sha256 !== sha256 || !report.tracks.length) return;
      const rows = affectedGroups(report);
      area.replaceChildren();
      for (const row of rows) {
        const entry = element("div", undefined, "impact-translation");
        entry.append(element("p", `${trackLabel(row.track)} · ${row.chapter}${row.approved ? ` · ${t("impact-approved")}` : ""}`));
        if (row.target) entry.append(element("blockquote", row.target));
        else entry.append(element("p", row.state === "source_changed" ? t("impact-source-changed") : t("impact-no-alignment"), "muted"));
        entry.append(list([...new Set(row.reasons.map(reasonText))]));
        entry.append(button(t("knowledge-open-translation"), () => openTranslation(row.place)));
        area.append(entry);
      }
      const kept = report.tracks.flatMap(({ chapters }) => chapters);
      area.append(element("p", t("impact-other-groups", { count: kept.reduce((sum, { unaffected_groups }) => sum + unaffected_groups, 0) }), "muted"));
    } catch (error) {
      if (state.preview?.sha256 !== sha256) return;
      area.replaceChildren(element("p", t("impact-translations-failed", { error: error?.message ?? String(error) }), "muted"));
    }
    panel.hidden = false;
  }

  async function readPreview(sha256) {
    try {
      renderPreview(await request("show", { sha256 }));
    } catch (error) {
      if (state.preview?.sha256 === sha256) {
        const banner = $("impact-status");
        banner.textContent = t("impact-status-unavailable");
        banner.dataset.status = "stale";
      }
      throw error;
    }
  }

  function updateControls() {
    const busy = isBusy();
    for (const control of document.querySelectorAll("#change-impact-view button, #change-impact-view input, #change-impact-view select")) control.disabled = busy;
    scan.updateControls();
    repairs.updateControls();
    if (busy) return;
    const chosen = picked();
    const nodes = new Set(chosen.map(({ node }) => nodeKey(node)));
    for (const input of $("impact-candidates").querySelectorAll("input")) {
      input.disabled = !input.checked && (nodes.has(input.dataset.node) || chosen.length >= state.options.max_candidates);
    }
    $("impact-preview").disabled = chosen.length === 0;
  }

  $("impact-reload").addEventListener("click", () => action(async () => {
    await reload();
    if (state.preview) await readPreview(state.preview.sha256);
  }));
  $("impact-form").addEventListener("submit", (event) => {
    event.preventDefault();
    void action(async () => {
      const value = $("impact-scope").value;
      const candidates = picked().map(({ mutation }) => mutation);
      if (!candidates.length || !value) return;
      $("impact-progress").textContent = t("impact-running");
      try {
        const scan_documents = value === "all" ? null : value === "none" ? [] : [value];
        const limits = Object.fromEntries(limitNames.map((name) => [name, $(`impact-${name}`).valueAsNumber]));
        renderPreview(await request("preview", { candidates, scan_documents, limits }));
        await reload();
      } finally {
        if ($("impact-progress").textContent === t("impact-running")) $("impact-progress").textContent = "";
      }
    });
  });
  $("impact-form").addEventListener("invalid", (event) => {
    const details = event.target.closest("details");
    if (details) details.open = true;
  }, true);
  $("impact-open-form").addEventListener("submit", (event) => {
    event.preventDefault();
    void action(() => readPreview($("impact-sha").value));
  });
  $("impact-recheck").addEventListener("click", () => action(async () => {
    await reload();
    await readPreview(state.preview.sha256);
  }));
  for (const filter of ["impact-filter-change", "impact-filter-chapter", "impact-only-ambiguous"]) $(filter).addEventListener("change", renderFindings);

  return {
    updateControls,
    scanProgress: scan.progress,
    async enter(candidate) {
      await reload(candidate);
      if (state.preview) await readPreview(state.preview.sha256);
    },
    reset() {
      scan.bind(null);
      repairs.bind(null);
      Object.assign(state, { options: null, keys: new Set(), preview: null, names: new Map(), chapters: new Map() });
      $("impact-empty").hidden = false;
      $("impact-report").hidden = true;
      $("impact-sha").value = "";
      $("impact-progress").textContent = "";
      for (const id of ["impact-overlay", "impact-dependencies", "impact-results-mentions", "impact-continuity", "impact-facts", "impact-translations", "impact-coverage", "impact-history", "impact-scope", "impact-filter-change", "impact-filter-chapter"]) $(id).replaceChildren();
      renderBuilder();
    },
  };
}

