import { drawTextDiff } from "./disk-changes.mjs";
import { formatNumber, t } from "./localization.mjs";
import { allowsRequest } from "./note-attachments.mjs";

const mostEarlier = 6, earlierBytes = 24 * 1024;

/** What goes again with the next message: the last exchanges, whole, and never more than there is
    room for. */
export function carriedOver(exchanges) {
  const kept = [];
  let left = earlierBytes;
  for (const { message, answer } of exchanges.filter(({ answer }) => answer).toReversed()) {
    left -= new Blob([message, answer]).size;
    if (left < 0 || kept.length === mostEarlier) break;
    kept.unshift({ message, answer });
  }
  return kept;
}

/** Talks with a model about the note on the page, or asks for another way to write it. A request
    holds that note and the message: no chapter, no other note, no page of the bible. What is
    proposed goes in the note only when the author accepts it, and the conversation is not kept. */
export function createNoteAssistant({ $, element, parts, request, approve, notify, page }) {
  const { action, format } = parts;
  const words = $("carnet-chat-text"), list = $("carnet-chat-list"), way = $("carnet-chat-way"), send = $("carnet-chat-send");
  let exchanges = [], running = null, note = null;

  function proposal(exchange) {
    const box = element("div", undefined, "carnet-proposal"), rows = element("div", undefined, "rewrite-diff rewrite-unified-view");
    drawTextDiff(rows, element, exchange.before, exchange.text);
    box.append(rows);
    if (exchange.state) { box.append(element("p", t(`carnet-chat-${exchange.state}`), "muted note-small")); return box; }
    const answers = element("div", undefined, "carnet-row-actions");
    answers.append(action(t("carnet-chat-refuse"), () => { exchange.state = "refused"; draw(); }),
      action(t("carnet-chat-accept"), () => accept(exchange), "button primary compact"));
    box.append(answers);
    return box;
  }
  function accept(exchange) {
    const { from, before, text } = exchange;
    // Only where the words still are as they were sent.
    if (page.text().slice(from, from + before.length) !== before) { exchange.state = "stale"; draw(); return; }
    exchange.state = "accepted";
    page.apply(from, from + before.length, text);
    draw();
  }

  function draw() {
    const isRefused = note && !allowsRequest(note);
    $("carnet-chat-private").hidden = !isRefused;
    $("carnet-chat-form").hidden = Boolean(isRefused);
    $("carnet-chat-new").hidden = !exchanges.length || Boolean(running);
    $("carnet-chat-help").textContent = t(exchanges.some(({ answer }) => answer) ? "carnet-chat-history" : "carnet-chat-help");
    send.toggleAttribute("data-running", Boolean(running));
    send.title = t(running ? "carnet-chat-stop" : "carnet-chat-send");
    send.setAttribute("aria-label", send.title);
    list.replaceChildren(...exchanges.map(exchange => {
      const item = element("li"), said = element("p", exchange.message, "carnet-chat-said");
      item.append(said);
      if (exchange.sent) {
        const sent = element("details", undefined, "carnet-chat-sent");
        sent.append(element("summary", t("carnet-chat-sent")), element("pre", exchange.sent));
        item.append(sent);
      }
      if (exchange.answer) {
        const answer = element("div", exchange.answer, "note-text readable-markdown");
        void format(answer, exchange.answer);
        item.append(answer);
      }
      if (exchange.text !== undefined) item.append(proposal(exchange));
      if (exchange.failure) item.append(element("p", exchange.failure, "note-stray"));
      if (exchange === running?.exchange) item.append(element("p", t("carnet-chat-waiting"), "muted carnet-chat-waiting"));
      return item;
    }));
    list.lastElementChild?.scrollIntoView({ block: "nearest" });
  }

  async function ask() {
    const message = words.value.trim();
    if (!message || running) return;
    const isRewrite = way.value === "rewrite", exchange = { message };
    const mine = { exchange, run: null };
    running = mine;
    exchanges.push(exchange);
    words.value = "";
    draw();
    const isCurrent = () => running === mine;
    try {
      const ready = await page.ready();
      if (!isCurrent()) return;
      if (!ready) throw new Error(t("carnet-chat-unsaved"));
      note = ready;
      const earlier = carriedOver(exchanges.slice(0, -1));
      const turn = { note: { id: ready.id, sha256: ready.sha256 }, message, rewrite: isRewrite, selection: ready.selection, earlier };
      const plan = await request("preview_note_turn", { turn });
      if (!isCurrent()) return;
      exchange.sent = plan.sent;
      if (!await approve(plan)) { if (isCurrent()) { running = null; exchanges.pop(); words.value = message; draw(); } return; }
      if (!isCurrent()) return;
      mine.run = plan.run_id;
      const answer = await request("run_note_turn", { turn, run_id: plan.run_id, approval: plan.approval });
      if (!isCurrent()) return;
      if (!answer) { exchanges.pop(); words.value ||= message; }
      else {
        exchange.answer = answer.answer;
        if (answer.text !== null) Object.assign(exchange, { text: answer.text, before: ready.selection ?? ready.body, from: ready.selection === null ? 0 : ready.start });
      }
    } catch (error) {
      if (isCurrent()) exchange.failure = String(error?.message ?? error);
    }
    if (isCurrent()) { running = null; draw(); }
  }
  async function stop() {
    const { run } = running;
    if (run) { await request("stop_rewrite", { run_id: run }).catch(notify); return; }
    const { exchange } = running;
    running = null;
    exchanges = exchanges.filter(item => item !== exchange);
    words.value ||= exchange.message;
    draw();
  }

  $("carnet-chat-form").addEventListener("submit", event => { event.preventDefault(); void (running ? stop() : ask()); });
  words.addEventListener("keydown", event => {
    if (event.key !== "Enter" || event.shiftKey || event.altKey || event.isComposing) return;
    event.preventDefault();
    if (!event.repeat && !running) void ask();
  });
  $("carnet-chat-new").addEventListener("click", () => { exchanges = []; draw(); words.focus(); });

  return {
    /** Another note is on the page. What was said about the one before does not follow. */
    changed(current) {
      if (current?.id === note?.id && current?.ai === note?.ai) { note = current; return; }
      const isOther = current?.id !== note?.id;
      note = current;
      if (isOther) {
        if (running?.run) void request("stop_rewrite", { run_id: running.run }).catch(() => {});
        running = null;
        exchanges = [];
        words.value = "";
      }
      draw();
    },
    show(isShown) { $("carnet-chat").hidden = !isShown; if (isShown) draw(); },
    focus() { (words.closest("[hidden]") ? $("carnet-side-close") : words).focus({ preventScroll: true }); },
    summary: ({ model, input_units: units, output_limit: limit }) =>
      `${model} · ${t("passage-estimate")} ${formatNumber(units)} · ${t("ai-output-limit")} ${formatNumber(limit)}`,
  };
}
