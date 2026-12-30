import { formatNumber, t } from "./localization.mjs";

const periods = [
  ["today", "chatgpt-usage-today"],
  ["last_7_days", "chatgpt-usage-week"],
  ["last_30_days", "chatgpt-usage-month"],
];

export function createPlanUsage({ dialog, invoke, element }) {
  const status = dialog.querySelector("#plan-usage-status");
  const table = dialog.querySelector("#plan-usage-table");
  const manage = dialog.querySelector("#plan-usage-manage");
  let current;

  dialog.addEventListener("close", () => { if (!dialog.open) current = undefined; });
  manage.addEventListener("click", async () => {
    const request = current;
    if (!request) return;
    try {
      await invoke("plan_manage_usage", request);
    } catch (reason) {
      if (current !== request || !dialog.open) return;
      status.textContent = String(reason?.message ?? reason);
      status.hidden = false;
    }
  });

  return async provider => {
    if (!provider || dialog.open) return;
    const request = { provider };
    current = request;
    status.hidden = false;
    status.textContent = t("chatgpt-usage-loading");
    table.hidden = true;
    dialog.showModal();
    try {
      const usage = await invoke("plan_usage", request);
      if (current !== request || !dialog.open) return;
      const rows = periods.map(([period, label]) => {
        const row = element("tr");
        const heading = element("th", t(label));
        heading.scope = "row";
        const { requests, input_tokens, output_tokens } = usage[period];
        row.append(heading, ...[requests, input_tokens, output_tokens].map(count => element("td", formatNumber(count))));
        return row;
      });
      table.tBodies[0].replaceChildren(...rows);
      table.hidden = false;
      status.hidden = true;
    } catch (reason) {
      if (current === request && dialog.open) status.textContent = String(reason?.message ?? reason);
    }
  };
}

export function openAiAttemptDetails(receipt) {
  if (receipt.provider !== "openai_responses") return null;
  const response = receipt.result?.openai_response;
  const windows = [
    [t("usage-requests"), response?.requests],
    [t("usage-tokens"), response?.tokens],
    [t("usage-project-tokens"), response?.project_tokens],
  ].flatMap(([label, window]) => {
    if (!window) return [];
    const parts = [];
    if (window.remaining != null) parts.push(t("usage-remaining", { count: window.remaining }));
    if (window.limit != null) parts.push(t("usage-limit", { count: window.limit }));
    if (window.reset_after != null) parts.push(t("usage-reset", { delay: window.reset_after }));
    return parts.length ? [[label, parts.join(" · ")]] : [];
  });
  return { organization: response?.organization ?? t("unavailable"), windows };
}
