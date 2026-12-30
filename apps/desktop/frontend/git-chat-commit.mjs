import { formatNumber, t } from "./localization.mjs";
import { createGitDiffPreview } from "./git-diff-preview.mjs";

/** One pending, project-bound action. The buttons expire when the action is replaced or declined. */
export function createChatCommit({ panel, element, request, saveDraft, aiEnabled, planNotice, defaultMessage, refresh, openDiff }) {
  let active;
  const preview = createGitDiffPreview({ element, request });
  const reset = () => {
    preview.close();
    active = null;
    panel.hidden = true;
    panel.replaceChildren();
  };
  function display(content) {
    preview.close();
    panel.hidden = false;
    panel.replaceChildren(...content);
    panel.scrollIntoView({ block: "nearest" });
  }
  function action(label, run, primary = false, repeat = false) {
    const button = element("button", t(label), `button compact ${primary ? "primary" : "secondary"}`);
    button.type = "button";
    button.addEventListener("click", run, { once: !repeat });
    return button;
  }
  function actions(...buttons) {
    const row = element("div", undefined, "git-chat-actions");
    row.append(...buttons);
    return row;
  }
  const line = id => element("p", t(id));
  const errorLine = error => element("p", error.message ?? String(error));

  function summary(files, projectId, commit = null) {
    const section = element("section", undefined, "git-chat-summary");
    const header = element("header");
    const label = `${formatNumber(files.length)} ${t(files.length === 1 ? "git-changed-file" : "git-changed-files")}`;
    header.append(element("strong", label));
    if (!commit) header.append(action("git-show-diff", () => { preview.close(); openDiff(); }, false, true));
    section.append(header);
    function rows(entries) {
      const list = element("ul");
      for (const file of entries) {
        const row = element("li");
        const button = element("button", undefined, "git-summary-file");
        button.type = "button";
        const name = element("span", file.file_name, "git-summary-name");
        const counts = element("span", undefined, "git-summary-counts");
        if (Number.isInteger(file.added) && Number.isInteger(file.removed)) {
          counts.setAttribute("aria-label", `${file.added} ${t("git-added-lines")}, ${file.removed} ${t("git-removed-lines")}`);
          counts.append(element("span", `+${formatNumber(file.added)}`, "git-summary-added"),
            element("span", `−${formatNumber(file.removed)}`, "git-summary-removed"));
        }
        button.append(name, counts);
        preview.bind(button, file, projectId, commit);
        row.append(button);
        list.append(row);
      }
      return list;
    }
    section.append(rows(files.slice(0, 3)));
    if (files.length > 3) {
      const more = element("details");
      more.append(element("summary", `${t("git-more-files")} (${formatNumber(files.length - 3)})`), rows(files.slice(3)));
      section.append(more);
    }
    return section;
  }

  async function begin(projectId, instruction) {
    if (active?.writing) return;
    const ticket = { projectId };
    active = ticket;
    const current = () => active === ticket;
    display([element("code", "/commit"), line("git-loading")]);
    let files;
    let overview;
    let message;

    function offer(note) {
      if (!current()) return;
      display([
        summary(overview, projectId), element("pre", message),
        ...(note ? [note] : []),
        actions(action("git-confirm-commit", async () => {
          if (!current()) return;
          ticket.writing = true;
          display([line("git-writing-commit")]);
          try {
            const head = await request("git_commit", { files, message, all_chapters: true }, projectId);
            if (current()) display([element("p", `${t("git-commit-created")} ${head}`), summary(overview, projectId, head)]);
            await refresh();
          } catch (error) {
            if (current()) display([errorLine(error)]);
          } finally {
            ticket.writing = false;
          }
        }, true), action("git-refuse-commit", reset)),
      ]);
    }

    async function draft(prepared) {
      if (!current()) return;
      display([line("git-preparing-message"), actions(action("git-refuse-commit", reset))]);
      try {
        const { run_id, approval } = prepared.preview;
        const result = await request("run_git_commit_message", { files, run_id, approval }, projectId);
        if (!current()) return;
        if (result) message = result;
        offer(result ? undefined : line("git-message-fallback"));
      } catch (error) {
        offer(errorLine(error));
      }
    }

    try {
      if (!await saveDraft()) throw new Error(t("git-save-before-commit"));
      if (!current()) return;
      overview = await request("git_commit_overview", {}, projectId);
      if (!current()) return;
      files = overview.map(({ file_name, fingerprint }) => ({ file_name, fingerprint }));
      if (!files.length) { display([line("git-no-changes")]); return; }
      message = instruction || defaultMessage(files);
      if (instruction || !aiEnabled()) { offer(); return; }
      display([line("git-preparing-message"), actions(action("git-refuse-commit", reset))]);
      const prepared = await request("preview_git_commit_message", { files }, projectId);
      if (!current()) return;
      const { preview, diff } = prepared;
      const mode = preview.route.billing_mode;
      if (mode === "local") { await draft(prepared); return; }
      const notice = mode === "subscription_allowance" ? await planNotice() : null;
      if (!current()) return;
      const disclosure = element("details");
      disclosure.append(element("summary", t("git-changes")), element("pre", diff));
      display([
        line(mode === "metered_api" ? "git-message-metered" : "git-message-subscription"),
        element("p", `${preview.model} · ${t("passage-estimate")} ${formatNumber(preview.input_units)}`),
        ...(notice ? [element("p", notice.text)] : []),
        disclosure,
        actions(action("git-send-diff", async () => {
          if (!current()) return;
          display([line("git-preparing-message"), actions(action("git-refuse-commit", reset))]);
          try { if (notice) await notice.acknowledge(); } catch (error) { offer(errorLine(error)); return; }
          await draft(prepared);
        }, true), action("git-use-default-message", () => offer()), action("git-refuse-commit", reset)),
      ]);
    } catch (error) {
      if (current()) {
        if (message) offer(errorLine(error));
        else display([errorLine(error)]);
      }
    }
  }
  return { begin, reset };
}
