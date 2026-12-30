import { t } from "./localization.mjs";
import { affectedGroups, trackLabel } from "./translation-facts.mjs";

const relations = ["establishes", "supports", "contradicts", "depends_on", "changes_state", "reveals", "foreshadows"];
const label = key => t(`knowledge-${key.replaceAll("_", "-")}`);
const FOLLOWED = ["place", "holder", "condition", "relationship", "knowledge", "role"];
/** What stays true of a page whatever happens, in the order a reader looks for it. */
export const TRAITS = ["nature", "age", "origin", "family", "trade", "looks", "temper"];
/** What a fact is about. The ones Plume follows by itself have a name in each language. */
export const predicateName = predicate => FOLLOWED.includes(predicate) ? t(`analysis-change-${predicate}`)
  : TRAITS.includes(predicate) ? t(`trait-${predicate}`) : predicate.replaceAll("_", " ");
const factName = fact => [fact.subject, predicateName(fact.predicate), fact.argument_key].filter(Boolean).join(" · ");

export function knowledgeValueLabel(value) {
  switch (value.kind) {
    case "text": return value.text;
    case "quantity": return `${value.precision === "approximate" ? "≈ " : ""}${value.amount} ${value.unit}`.trim();
    case "boolean": return t(value.value ? "knowledge-yes" : "knowledge-no");
    case "entity": return `${label("entity")} ${value.entity.entity_id.slice(0, 8)}`;
    default: return label(value.kind);
  }
}

const editable = value => ["text", "quantity", "boolean"].includes(value.kind);

/** The same kind of value with what the author typed. A corrected amount is exact. */
export function correctedValue(value, typed) {
  if (value.kind === "boolean") return { ...value, value: typed === "true" };
  if (value.kind === "quantity") return { ...value, amount: typed.trim().replace(",", "."), precision: "exact" };
  return { ...value, text: typed.trim() };
}

export function createFactInspector({ $, element, request, passage, jump, openImpact, translations, openTranslation, notify }) {
  const dialog = $("fact-inspector");
  const list = $("fact-list");
  const body = $("fact-detail");
  const form = $("fact-link");
  const query = $("fact-query");
  const status = $("fact-status");
  const linkAssertion = $("fact-link-assertion");
  const linkRelation = $("fact-link-relation");
  let project, facts, fact, selection;
  let pending = false;
  let version = 0;
  const control = (text, click) => {
    const node = element("button", text, "button secondary compact");
    node.type = "button";
    node.addEventListener("click", click);
    return node;
  };
  const call = (operation, values = {}) => request(operation, values, project);

  async function work(run) {
    if (pending) return;
    pending = true;
    status.textContent = "";
    $("fact-controls").disabled = true;
    try { await run(version); }
    catch (error) { if (dialog.open) status.textContent = error?.message ?? String(error); }
    finally { pending = false; $("fact-controls").disabled = false; }
  }

  function showFacts() {
    list.replaceChildren(...facts.facts.map(item => {
      const node = control(factName(item), () => void inspect(item.id));
      if (item.outdated) node.append(element("small", ` · ${item.outdated} ${label("outdated-count")}`));
      node.setAttribute("aria-pressed", String(fact?.label.id === item.id));
      return node;
    }));
    if (!facts.facts.length) list.append(element("p", label("empty")));
    if (facts.has_more) list.append(element("p", label("narrow")));
  }

  function linkRow(hit, binding, reverse) {
    const row = element("li");
    const info = element("div", label(hit.kind.relation));
    if (hit.quote) info.append(element("blockquote", hit.quote));
    row.append(info);
    if (reverse) {
      const property = facts.facts.find(item => item.id === hit.property_id);
      row.append(control(property ? factName(property) : label("inspect"), () => void inspect(hit.property_id)));
    }
    if (hit.source && !reverse) row.append(control(label("jump"), () => {
      dialog.close();
      void jump(hit.source).catch(notify);
    }));
    if (binding) {
      for (const [disposition, key] of [["approved", "approve"], ["rejected", "reject"]]) {
        row.append(control(label(key), () => void work(async stamp => {
          await call("review_usage", { binding, disposition });
          if (stamp !== version) return;
          const updated = await call("fact", { property_id: hit.property_id });
          if (stamp === version) showFact(updated);
        })));
      }
    }
    return row;
  }

  function showReferences(references, bindings = [], reverse = false) {
    for (const [title, matches] of [
      ["evidence", hit => hit.review_status === "accepted" && hit.kind.kind === "support"],
      ["known-usage", hit => hit.review_status === "accepted" && hit.kind.kind === "literary_usage"],
      ["candidates", hit => hit.review_status !== "accepted"],
    ]) {
      const hits = references.hits.filter(matches);
      if (!hits.length) continue;
      const section = element("ul", undefined, "fact-references");
      section.append(...hits.map(hit => linkRow(hit, bindings.find(item => item.target.usage.id === hit.id), reverse)));
      body.append(element("h3", label(title)), section);
    }
    if (!references.hits.length) body.append(element("p", label("no-links")));
    if (references.has_more) body.append(element("p", label("limited")));
  }

  async function refresh(id, stamp) {
    const updated = await call("fact", { property_id: id });
    const rows = await call("list", { query: query.value });
    if (stamp !== version) return;
    facts = rows;
    showFact(updated);
  }

  /** A value the author proposed but has not decided on. */
  function proposalRow(next, proposal) {
    const row = element("div", `${label("proposed-value")} ${knowledgeValueLabel(proposal.value)}`, "fact-proposal");
    if (proposal.note) row.append(element("p", proposal.note, "muted"));
    const { assertion_id, revision } = proposal.binding.target.assertion;
    row.append(control(label("see-impact"), () => {
      dialog.close();
      void openImpact({ kind: "fact", assertion_id, revision });
    }));
    for (const [disposition, key] of [["approved", "approve-value"], ["rejected", "reject-value"]]) {
      row.append(control(label(key), () => void work(async stamp => {
        await call("review_correction", { binding: proposal.binding, disposition });
        await refresh(next.label.id, stamp);
      })));
    }
    return row;
  }

  /** Says that the fact was always something else. */
  function correction(next, item) {
    const panel = element("details", undefined, "fact-correction");
    const fields = element("form");
    const value = element(item.value.kind === "boolean" ? "select" : "input");
    if (item.value.kind === "boolean") {
      value.append(new Option(label("yes"), "true"), new Option(label("no"), "false"));
      value.value = String(!item.value.value);
    } else {
      value.value = item.value.text ?? item.value.amount;
      value.required = true;
    }
    const note = element("input");
    note.required = true;
    note.maxLength = 1000;
    for (const [key, field] of [["new-value", value], ["correction-note", note]]) {
      const line = element("label");
      line.append(element("span", label(key)), field);
      fields.append(line);
    }
    const send = element("button", label("propose-value"), "button secondary compact");
    fields.append(send);
    fields.addEventListener("submit", event => {
      event.preventDefault();
      void work(async stamp => {
        await call("correct_fact", { expected: next.expected, assertion: item.assertion,
          value: correctedValue(item.value, value.value), note: note.value });
        await refresh(next.label.id, stamp);
      });
    });
    panel.append(element("summary", label("correct-value")), fields);
    return panel;
  }

  /** Translated passages that still rest on an earlier value, once an edition exists. */
  async function showTranslations(propertyId, area) {
    let report;
    try { report = await translations(project); }
    catch (error) {
      area.append(element("p", error?.message ?? String(error), "muted"));
      return;
    }
    const rows = affectedGroups(report, reason => reason.property_id === propertyId);
    if (!rows.length) return;
    const section = element("ul", undefined, "fact-references");
    section.append(...rows.map(row => {
      const line = element("li");
      const info = element("div", `${trackLabel(row.track)} · ${row.chapter}`);
      info.append(element("blockquote", row.target ?? row.reasons[0].quote));
      line.append(info, control(label("open-translation"), () => {
        dialog.close();
        void openTranslation(row.place);
      }));
      return line;
    }));
    area.append(element("h3", label("translations")), section);
  }

  function showFact(next) {
    fact = next;
    showFacts();
    body.replaceChildren(element("h3", factName(next.label)));
    if (next.assertions.length) {
      const values = element("ul", undefined, "fact-values");
      values.append(...next.assertions.map(item => {
        const row = element("li", knowledgeValueLabel(item.value));
        row.append(element("small", label(item.approved ? "approved-assertion" : "unverified-assertion")));
        if (item.proposal) row.append(proposalRow(next, item.proposal));
        else if (item.approved && editable(item.value)) row.append(correction(next, item));
        return row;
      }));
      body.append(values);
    }
    if (next.outdated?.length) {
      const section = element("ul", undefined, "fact-references");
      section.append(...next.outdated.map(use => {
        const row = element("li");
        const info = element("div", `${label("rests-on")} ${knowledgeValueLabel(use.relied_on)}`);
        info.append(element("blockquote", use.quote));
        row.append(info, control(label("jump"), () => {
          dialog.close();
          void jump(use.source).catch(notify);
        }));
        return row;
      }));
      body.append(element("h3", label("outdated")), section);
    }
    const edited = element("div");
    body.append(edited);
    void showTranslations(next.label.id, edited);
    showReferences(next.references, next.review_bindings);
    form.hidden = !selection;
    linkAssertion.replaceChildren(new Option(label("property-only"), ""),
      ...next.assertions.map((item, index) => new Option(knowledgeValueLabel(item.value), String(index))));
  }

  function inspect(id) {
    return work(async stamp => {
      const next = await call("fact", { property_id: id });
      if (stamp === version) showFact(next);
    });
  }

  async function open(projectId, fromPassage = false) {
    if (pending) return;
    project = projectId;
    version += 1;
    fact = selection = null;
    query.value = "";
    form.reset();
    form.hidden = true;
    list.replaceChildren();
    body.replaceChildren();
    linkRelation.replaceChildren(...relations.map(value => new Option(label(value), value)));
    linkRelation.value = "depends_on";
    if (!dialog.open) dialog.showModal();
    await work(async stamp => {
      const rows = await call("list", { query: "" });
      if (stamp !== version) return;
      facts = rows;
      showFacts();
      if (fromPassage) {
        const selected = await passage(projectId);
        if (stamp !== version) return;
        if (!selected) return;
        selection = selected.anchor;
        body.replaceChildren(element("h3", label("selected")), element("blockquote", selection.quote));
        showReferences(selected.references, [], true);
      } else {
        body.append(element("p", label("choose")));
      }
    });
    if (dialog.open) query.focus({ preventScroll: true });
  }

  $("fact-search").addEventListener("submit", event => {
    event.preventDefault();
    void work(async stamp => {
      const rows = await call("list", { query: query.value });
      if (stamp !== version) return;
      facts = rows;
      showFacts();
    });
  });
  form.addEventListener("submit", event => {
    event.preventDefault();
    if (!fact || !selection) return;
    void work(async stamp => {
      const { id } = fact.label;
      await call("add_usage", {
        expected: fact.expected, property_id: id,
        assertion: fact.assertions[linkAssertion.value]?.assertion ?? null,
        target: selection, relation: linkRelation.value, rationale: $("fact-link-note").value,
        reader_visible: $("fact-link-disclose").checked,
      });
      if (stamp !== version) return;
      const updated = await call("fact", { property_id: id });
      if (stamp !== version) return;
      $("fact-link-note").value = "";
      $("fact-link-disclose").checked = false;
      showFact(updated);
    });
  });
  dialog.addEventListener("close", () => { version += 1; });
  $("fact-close").addEventListener("click", () => dialog.close());
  return { open };
}
