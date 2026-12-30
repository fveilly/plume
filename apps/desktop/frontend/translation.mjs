import { byteRangeText, editorText, updateSource } from "./buffer.mjs";
import { createTargetLanguage } from "./language-picker.mjs";
import { knowledgeValueLabel } from "./knowledge.mjs";
import { errorText, named, t } from "./localization.mjs";
import { reasonText, selectedBytes } from "./translation-facts.mjs";

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { ignoreBOM: true });

export function sourceSegments(source, range, occurrences) {
  const bytes = encoder.encode(source);
  const slice = (start, end) => decoder.decode(bytes.subarray(start, end));
  const result = [];
  let offset = range.start;
  for (const match of occurrences) {
    if (match.kind !== "glossary") continue;
    const { start, end } = match.source_ref.byte_range;
    if (start < offset || end > range.end) continue;
    if (start > offset) result.push({ text: slice(offset, start) });
    result.push({ text: slice(start, end), ids: match.entry_ids });
    offset = end;
  }
  if (offset < range.end) result.push({ text: slice(offset, range.end) });
  return result;
}

export function draftEdit(view, group, original, edited) {
  if (!view.source_current || !view.target_current || (view.alignment && !group?.editable)) return null;
  return {
    source: view.source,
    target: view.target,
    scope: view.alignment ? { alignment: view.alignment, group_id: group.id } : null,
    text: updateSource(original, edited),
  };
}

export function createTranslation({ request, facts, authoring, examples, action, confirmAction, element, button, detail, isBusy, assisted, preferences, pickLanguage, reportError }) {
  const $ = (name) => document.getElementById(`translation-${name}`);
  const target = $("target-text");
  const language = createTargetLanguage(preferences, pickLanguage);
  let project, view, recorded, openedTrack, activeGroup, original = "", termIds;
  const group = () => view?.groups.find((entry) => entry.id === activeGroup);
  const canEdit = () => view?.source_current && view.target_current && (!view.alignment || group()?.editable);
  const dirty = () => Boolean(canEdit() && target.value !== editorText(original));

  function updateControls() {
    const busy = isBusy();
    for (const control of $("view").querySelectorAll("button, select, input")) control.disabled = busy;
    $("open").disabled = busy || !$("chapter").value;
    $("save").disabled = busy || !dirty() || !target.value.trim();
    $("authoring").hidden = !assisted();
    $("authoring").disabled = !assisted() || busy || !view?.alignment || !canEdit() || dirty();
    target.readOnly = busy || !canEdit();
    if (view) {
      const state = !view.source_current || !view.target_current ? t("pair-stale")
        : view.progress ? named("pair-stage", view.progress.stage)
        : view.target ? t("pair-to-align") : t("pair-new");
      $("status").textContent = dirty() ? `${state} · ${t("pair-unsaved-edits")}` : state;
    }
  }

  function reset() {
    project = view = recorded = openedTrack = activeGroup = termIds = null;
    original = "";
    $("chapter").replaceChildren();
    language.reset();
    $("edition").value = "";
    render();
  }

  function render() {
    $("empty").hidden = Boolean(view);
    $("pair").hidden = !view;
    $("alignments").hidden = !view?.alignments.length;
    $("groups").replaceChildren();
    if (!view) {
      updateControls();
      return;
    }
    const name = project.chapters.find(({ document_id }) => document_id === view.source.document_id)?.file_name;
    $("title").textContent = name ?? t("translation");
    $("source-label").textContent = `${t("pair-source")} · ${project.source_locale}`;
    $("target-label").textContent = `${t("pair-target")} · ${openedTrack.target}${openedTrack.edition ? ` · ${openedTrack.edition}` : ""}`;
    $("source-revision").textContent = view.source.revision_id.slice(0, 8);
    $("target-revision").textContent = view.target?.revision_id.slice(0, 8) ?? t("pair-unsaved");
    $("source-text").lang = project.source_locale;
    target.lang = openedTrack.target;
    renderAlignments();
    const findings = view.progress?.audits.flatMap((audit) => audit.findings) ?? [];
    for (const [index, entry] of view.groups.entries()) {
      const groupFindings = findings.filter((finding) => finding.group_id === entry.id);
      const status = recorded?.groups[entry.id]?.some(({ to_check }) => to_check) ? t("pair-check-facts")
        : groupFindings.some(({ severity }) => severity === "major" || severity === "blocker") ? t("pair-needs-repair")
        : groupFindings.length ? t("pair-findings", { count: groupFindings.length })
        : view.progress ? named("pair-stage", view.progress.stage) : t("pair-group-stale");
      const label = `${t("pair-group", { number: index + 1 })} · ${named("pair-map", entry.mapping)}${status ? ` · ${status}` : ""}`;
      const select = button(label, () => action(async () => {
        if (entry.id === activeGroup || !await canLeave()) return;
        activeGroup = entry.id;
        termIds = null;
        render();
      }));
      select.setAttribute("aria-current", String(entry.id === activeGroup));
      $("groups").append(select);
    }
    const currentGroup = group();
    const sourcePane = $("source-text");
    sourcePane.replaceChildren();
    sourcePane.scrollTop = 0;
    if (!view.alignment) sourcePane.textContent = editorText(view.source_text);
    else if (!currentGroup?.source) sourcePane.textContent = t("pair-no-source");
    else {
      for (const segment of sourceSegments(view.source_text, currentGroup.source, view.progress?.term_inventory.occurrences ?? [])) {
        if (!segment.ids) sourcePane.append(document.createTextNode(segment.text));
        else {
          const term = element("button", segment.text, "translation-term");
          term.type = "button";
          term.addEventListener("click", () => {
            termIds = segment.ids;
            renderTerms();
            $("terms").scrollIntoView({ block: "nearest" });
          });
          sourcePane.append(term);
        }
      }
    }
    original = !view.alignment ? view.target_text : currentGroup?.target ? byteRangeText(view.target_text, currentGroup.target) : "";
    target.placeholder = view.alignment && !currentGroup?.target ? t("pair-no-target") : t("pair-write");
    target.value = editorText(original);
    target.scrollTop = 0;
    renderProgress(findings.filter((finding) => finding.group_id === activeGroup));
    renderFacts();
    renderTerms();
    renderExamples();
    updateControls();
  }

  /** The facts this group rests on, and a way to link the edition's own words to one. */
  function renderFacts() {
    const panel = $("facts");
    panel.replaceChildren();
    const reasons = recorded?.groups[activeGroup] ?? [];
    $("fact-card").hidden = !recorded || (!reasons.length && !recorded.facts.length);
    if ($("fact-card").hidden) return;
    if (!reasons.length) panel.append(element("p", t("pair-no-fact"), "muted"));
    for (const reason of [...reasons].sort((a, b) => b.to_check - a.to_check)) {
      const row = element("div", undefined, "translation-fact");
      row.append(element("p", `${reason.to_check ? `${t("pair-to-check")} · ` : ""}${reasonText(reason)}`), element("blockquote", reason.quote));
      if (reason.basis === "target_passage") row.append(button(t("pair-unlink"), () => action(async () => {
        if (!await confirmAction(t("pair-unlink-title"), reason.quote, t("pair-unlink"))) return;
        await facts("unlink", { track: openedTrack, link: reason.link });
        recorded = await facts("groups", { track: openedTrack, alignment: view.alignment });
        render();
      })));
      panel.append(row);
    }
    if (!recorded.facts.length || !group()?.target) return;
    const form = element("form");
    const choice = element("select");
    choice.append(...recorded.facts.map((fact, index) => new Option(`${fact.title} · ${knowledgeValueLabel(fact.value)}`, String(index))));
    const reason = element("input");
    reason.required = true;
    reason.maxLength = 1000;
    for (const [name, field] of [[t("pair-fact"), choice], [t("pair-reason"), reason]]) {
      const line = element("label");
      line.append(element("span", name), field);
      form.append(line);
    }
    form.append(element("button", t("pair-link-words"), "button secondary"));
    form.addEventListener("submit", (event) => {
      event.preventDefault();
      const selection = { start: target.selectionStart, end: target.selectionEnd };
      void action(async () => {
        if (dirty()) throw new Error(t("pair-save-before-link"));
        if (selection.start === selection.end) throw new Error(t("pair-select-words"));
        recorded = await facts("link", { track: openedTrack, link: {
          alignment: view.alignment, group_id: activeGroup, assertion: recorded.facts[choice.value].assertion,
          relation: "depends_on", target: { range: selectedBytes(original, group(), selection) }, rationale: reason.value,
        } });
        render();
      });
    });
    const add = element("details");
    add.append(element("summary", t("pair-link-to-fact")), form);
    panel.append(add);
  }

  /** The pair stays usable when its facts cannot be read. */
  async function adopt(next) {
    let found = null;
    if (next.progress) {
      try {
        found = await facts("groups", { track: openedTrack, alignment: next.alignment });
      } catch (error) {
        reportError(error);
      }
    }
    view = next;
    recorded = found;
  }

  function renderExamples() {
    const panel = $("examples");
    panel.replaceChildren();
    $("example-card").hidden = !view.progress || !group()?.source;
    if ($("example-card").hidden) return;
    panel.append(button(t("pair-find-examples"), () => action(async () => {
      const matches = await examples({ track: openedTrack, document_id: view.source.document_id,
        alignment: view.alignment, group_id: activeGroup });
      panel.replaceChildren();
      if (!matches.length) panel.append(element("p", t("pair-no-examples")));
      for (const match of matches) {
        const { provenance, tags } = match.approval.curation;
        const entry = element("details", undefined, "detail");
        const passage = (passages) => passages.map(({ text }) => text).join("\n");
        entry.append(element("summary", tags.length ? tags.join(" · ") : provenance));
        entry.append(element("p", t("pair-source-text")), element("pre", passage(match.source_passages)));
        entry.append(element("p", t("pair-target-text")), element("pre", passage(match.target_passages)));
        panel.append(entry);
      }
    })));
  }

  function renderAlignments() {
    const select = $("alignment");
    select.replaceChildren(new Option(t("pair-current-draft"), ""));
    for (const item of view.alignments) {
      const label = `${t(item.current ? "pair-current" : "pair-historical")} · ${item.target_revision.slice(0, 8)} · ${item.sha256.slice(0, 7)}`;
      select.add(new Option(label, item.sha256));
    }
    select.value = view.alignment ?? "";
  }

  function renderProgress(findings) {
    const panel = $("progress");
    panel.replaceChildren();
    if (!view.progress) {
      const message = !view.source_current || !view.target_current
        ? t("pair-historical-help")
        : t("pair-align-help");
      panel.append(element("p", message));
      return;
    }
    const { audits, required_roles, blockers, missing_target_terms, approval_blocker } = view.progress;
    const list = element("ul");
    for (const role of required_roles) {
      const count = audits.filter((audit) => audit.role === role).length;
      const status = count === 1 ? t("pair-recorded") : count ? t("pair-reports", { count }) : t("pair-pending");
      list.append(element("li", `${named("pair-role", role)} · ${status}`));
    }
    panel.append(list);
    if (blockers.length || missing_target_terms.length) {
      panel.append(element("p", t("pair-gaps", { blockers: blockers.length, terms: missing_target_terms.length })));
    }
    if (approval_blocker) panel.append(element("p", errorText(approval_blocker)));
    for (const finding of findings) {
      panel.append(detail(`${named("value", finding.severity)} · ${named("value", finding.category)}`, finding.rationale));
    }
    if (!findings.length) panel.append(element("p", t("pair-no-findings")));
  }

  function renderTerms() {
    const panel = $("terms");
    panel.replaceChildren();
    const inventory = view.progress?.term_inventory;
    if (!inventory) {
      panel.append(element("p", t("pair-glossary-help")));
      return;
    }
    if (termIds?.length > 1) panel.append(element("p", t("pair-many-terms")));
    const terms = termIds ? inventory.entries.filter((term) => termIds.includes(term.definition.entry_id)) : inventory.entries;
    if (!terms.length) panel.append(element("p", t("pair-no-terms")));
    for (const { definition, revision, status, decision } of terms) {
      const item = detail(`${definition.source_forms.join(" / ")} · ${named("value", status)}`, definition.rationale);
      item.open = Boolean(termIds);
      item.append(element("p", t("pair-target-forms", { forms: definition.target_forms.join(" / ") })));
      if (definition.naming_decision && decision?.state !== "current") {
        item.append(element("p", t("pair-naming")));
      } else if (status !== "approved") {
        item.append(button(t("pair-approve-term"), () => action(async () => {
          if (dirty()) throw new Error(t("pair-save-before-term"));
          if (!await confirmAction(t("pair-approve-term-title"), definition.target_forms.join(" / "), t("pair-approve-term-button"))) return;
          view = await request("approve_term", { track: openedTrack, document_id: view.source.document_id, alignment: view.alignment,
            entry_id: definition.entry_id, revision });
          render();
        })));
      }
      panel.append(item);
    }
  }

  async function load(documentId, track, alignment = null, chooseCurrent = false, preferredGroup = null) {
    let exact = await request("inspect", { track, document_id: documentId, alignment });
    const choices = exact.alignments.filter((entry) => entry.current);
    if (chooseCurrent && choices.length === 1) {
      exact = await request("inspect", { track, document_id: documentId, alignment: choices[0].sha256 });
    }
    openedTrack = track;
    await adopt(exact);
    activeGroup = exact.groups.find(({ id }) => id === preferredGroup)?.id ?? exact.groups[0]?.id ?? null;
    termIds = null;
    render();
  }

  function selectedTrack() {
    return { target: language.current(), edition: $("edition").value.trim() || null };
  }

  /** Opens one group, for example from a change impact preview. */
  async function openPlace({ track, document_id, alignment, group_id }) {
    $("chapter").value = document_id;
    $("edition").value = track.edition ?? "";
    language.set(track.target);
    await load(document_id, track, alignment, !alignment, group_id);
  }

  async function enter(workspace, preferredChapter, place) {
    project = workspace;
    const preferred = view?.source.document_id ?? preferredChapter;
    const chapter = $("chapter");
    chapter.replaceChildren(...project.chapters.map(({ document_id, file_name }) => new Option(file_name, document_id)));
    if (project.chapters.some(({ document_id }) => document_id === preferred)) chapter.value = preferred;
    language.enter(project.source_locale);
    if (place) await openPlace(place);
    else if (chapter.value && !view) await load(chapter.value, selectedTrack(), null, true);
    else render();
  }

  async function canLeave() {
    return !dirty() || confirmAction(t("pair-discard-title"), t("pair-discard-help"), t("pair-discard"));
  }

  function discard() {
    target.value = editorText(original);
    updateControls();
  }

  async function save() {
    if (!dirty()) return;
    const edit = draftEdit(view, group(), original, target.value);
    if (!edit) return;
    await adopt(await request("save_draft", { track: openedTrack, edit }));
    if (!view.groups.some(({ id }) => id === activeGroup)) activeGroup = view.groups[0]?.id ?? null;
    termIds = null;
    render();
  }

  $("setup").addEventListener("submit", (event) => {
    event.preventDefault();
    void action(async () => {
      if (!await canLeave()) return;
      const track = selectedTrack();
      await load($("chapter").value, track, null, true);
      try {
        await preferences.updateTranslationLanguage(track.target, "opened");
      } catch (error) {
        reportError(error);
      }
    });
  });
  $("alignment").addEventListener("change", (event) => {
    const selection = event.target.value || null;
    void action(async () => {
      try {
        if (await canLeave()) await load(view.source.document_id, openedTrack, selection);
      } finally {
        $("alignment").value = view.alignment ?? "";
      }
    });
  });
  target.addEventListener("input", updateControls);
  $("save").addEventListener("click", () => action(save));
  $("authoring").addEventListener("click", () => action(async () => {
    if (!assisted() || !view?.alignment || !canEdit() || dirty()) return;
    const track = openedTrack;
    const document = view.source.document_id;
    const groupId = activeGroup;
    const buffer = () => ({
      target: view.target, alignment: view.alignment, group_id: activeGroup, text: updateSource(original, target.value),
    });
    const options = {
      track,
      buffer: buffer(),
      selection_utf16: { start: target.selectionStart, end: target.selectionEnd },
    };
    await authoring.open(view.target.document_id, {
      pin: () => authoring.request("pin_target", { options }),
      buffer,
      setDraft: ({ reconciliation }) => load(document, track, reconciliation.alignment_sha256, false, groupId),
    });
  }));
  return { reset, enter, updateControls, canLeave, discard, save, refreshLanguage: language.refresh };
}
