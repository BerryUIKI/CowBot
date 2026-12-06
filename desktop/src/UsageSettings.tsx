import { useCallback, useEffect, useState } from "react";

import { getUsageReport } from "./api";
import { errorMessage } from "./errors";
import { formatTokens } from "./format";
import { useT } from "./i18n";
import type { TranslationKey } from "./i18n/catalog";
import type {
  AgentProfile,
  UsageGroupBy,
  UsageRange,
  UsageReport,
  UsageTotals,
  UsageView,
} from "./types";

interface UsageSettingsProps {
  agents: AgentProfile[];
}

type RangeChoice = "today" | "7" | "30" | "90" | "all";

const rangeChoices: { id: RangeChoice; labelKey: TranslationKey }[] = [
  { id: "today", labelKey: "settings.usage.rangeToday" },
  { id: "7", labelKey: "settings.usage.range7" },
  { id: "30", labelKey: "settings.usage.range30" },
  { id: "90", labelKey: "settings.usage.range90" },
  { id: "all", labelKey: "settings.usage.rangeAll" },
];

const groupChoices: { id: UsageGroupBy; labelKey: TranslationKey }[] = [
  { id: "model", labelKey: "settings.usage.groupModel" },
  { id: "agent", labelKey: "settings.usage.groupAgent" },
  { id: "call_kind", labelKey: "settings.usage.groupCallKind" },
  { id: "channel", labelKey: "settings.usage.groupChannel" },
];

/// The call kinds a usage row can carry, as translation keys.
///
/// The store records the enum's own spelling, so a value this table does not
/// know is shown verbatim rather than dropped: ADR-0050 §7 keeps backend
/// values untranslated, and a kind added later must not vanish from the view.
const callKindKeys: Record<string, TranslationKey> = {
  agent: "settings.usage.callKind.agent",
  router: "settings.usage.callKind.router",
  summary: "settings.usage.callKind.summary",
  compact: "settings.usage.callKind.compact",
  memory_extract: "settings.usage.callKind.memoryExtract",
  side_question: "settings.usage.callKind.sideQuestion",
};

function rangeOf(choice: RangeChoice): UsageRange {
  if (choice === "today") return { kind: "today" };
  if (choice === "all") return { kind: "all" };
  return { kind: "days", days: Number(choice) };
}

/// Every input token, cached or not.
///
/// `UsageTotals::total_input_tokens` is a Rust method and does not exist on the
/// generated type, so the view does the same sum. Reasoning tokens are not
/// added: ADR-0029 records them as a subset of the output count.
function totalInput(totals: UsageTotals): number {
  return (
    totals.uncached_input_tokens +
    totals.cached_input_tokens +
    totals.cache_write_input_tokens
  );
}

/// A cost, formatted with the currency the user typed.
///
/// Prices are entered per million tokens, so a small window can produce a
/// fraction of a unit; two decimals would render it as `0.00`.
function formatCost(value: number, currency: string | null): string {
  const unit = currency?.trim() || "USD";
  const digits = value > 0 && value < 0.01 ? 4 : 2;
  return `${value.toFixed(digits)} ${unit}`;
}

/// Percent of the input tokens that came from a prompt cache.
///
/// `null` when the window has no input at all, because `0 %` would claim a
/// miss where nothing was asked.
function cacheShare(report: UsageReport): number | null {
  const total = totalInput(report.totals);
  if (total <= 0) return null;
  return report.totals.cached_input_tokens / total;
}

export default function UsageSettings({ agents }: UsageSettingsProps) {
  const t = useT();
  const [range, setRange] = useState<RangeChoice>("30");
  const [groupBy, setGroupBy] = useState<UsageGroupBy>("model");
  const [view, setView] = useState<UsageView | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    setBusy(true);
    setError(null);
    try {
      setView(await getUsageReport(rangeOf(range), groupBy));
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }, [range, groupBy]);

  useEffect(() => {
    load().catch(() => undefined);
  }, [load]);

  const report = view?.report;
  const costs = view?.costs;
  const costByGroup = new Map(
    (costs?.rows ?? []).map((row) => [
      row.id ?? "",
      row.cost,
    ]),
  );

  /// What to call a group's id.
  ///
  /// The store already resolves an agent or channel name; a call with no value
  /// for the grouping key lands in the `null` bucket, which needs a label of
  /// its own rather than a blank cell.
  function groupLabel(id: string | null, label: string | null): string {
    if (!id) return t("settings.usage.unattributed");
    if (groupBy === "call_kind") {
      const key = callKindKeys[id];
      if (key) return t(key);
    }
    if (groupBy === "agent") {
      return (
        label ??
        agents.find((agent) => agent.id === id)?.name ??
        id
      );
    }
    return label ?? id;
  }

  const share = report ? cacheShare(report) : null;
  const largest = Math.max(
    1,
    ...(report?.days ?? []).map(
      (day) => day.totals.uncached_input_tokens + day.totals.cached_input_tokens,
    ),
  );

  return (
    <section className="settings-section" aria-labelledby="settings-usage">
        <div className="settings-section-head">
          <h3 id="settings-usage">{t("settings.usage.title")}</h3>
          <p className="settings-hint">{t("settings.usage.hint")}</p>
        </div>

        <div className="settings-form-row usage-filters">
          <label className="field">
            <span>{t("settings.usage.range")}</span>
            <select
              value={range}
              onChange={(event) => setRange(event.target.value as RangeChoice)}
            >
              {rangeChoices.map((choice) => (
                <option key={choice.id} value={choice.id}>
                  {t(choice.labelKey)}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            <span>{t("settings.usage.groupBy")}</span>
            <select
              value={groupBy}
              onChange={(event) =>
                setGroupBy(event.target.value as UsageGroupBy)
              }
            >
              {groupChoices.map((choice) => (
                <option key={choice.id} value={choice.id}>
                  {t(choice.labelKey)}
                </option>
              ))}
            </select>
          </label>
        </div>

        {error ? (
          <p className="settings-status is-error" role="alert">
            {error}
          </p>
        ) : null}
        {busy && !report ? (
          <p className="settings-empty">{t("settings.usage.loading")}</p>
        ) : null}

        {report && report.totals.calls === 0 ? (
          <p className="settings-empty">{t("settings.usage.none")}</p>
        ) : null}

        {report && report.totals.calls > 0 ? (
          <>
            <dl className="settings-meta usage-tiles">
              <div>
                <dt>{t("settings.usage.calls")}</dt>
                <dd>{report.totals.calls}</dd>
              </div>
              <div>
                <dt>{t("settings.usage.input")}</dt>
                <dd>{formatTokens(totalInput(report.totals))}</dd>
              </div>
              <div>
                <dt>{t("settings.usage.output")}</dt>
                <dd>{formatTokens(report.totals.output_tokens)}</dd>
              </div>
              <div>
                <dt>{t("settings.usage.cost")}</dt>
                <dd>
                  {costs?.priced
                    ? formatCost(costs.total, costs.currency)
                    : t("settings.usage.costUnknown")}
                </dd>
              </div>
            </dl>

            <p className="settings-hint">
              {t("settings.usage.cacheHint", {
                percent: share === null ? "—" : Math.round(share * 100),
                cached: formatTokens(report.totals.cached_input_tokens),
                input: formatTokens(totalInput(report.totals)),
              })}
            </p>
            <p className="settings-hint">{t("settings.usage.utcHint")}</p>

            {report.days.length > 1 ? (
              <div className="usage-chart" aria-hidden="true">
                {report.days.map((day) => {
                  const input =
                    day.totals.uncached_input_tokens +
                    day.totals.cached_input_tokens;
                  const cached = day.totals.cached_input_tokens;
                  return (
                    <span
                      className="usage-chart-day"
                      key={day.day}
                      title={t("settings.usage.dayTitle", {
                        day: day.day,
                        tokens: formatTokens(input),
                        calls: day.totals.calls,
                      })}
                    >
                      <span
                        className="usage-chart-bar usage-chart-cached"
                        style={{ height: `${(cached / largest) * 100}%` }}
                      />
                      <span
                        className="usage-chart-bar usage-chart-uncached"
                        style={{
                          height: `${((input - cached) / largest) * 100}%`,
                        }}
                      />
                    </span>
                  );
                })}
              </div>
            ) : null}

            {costs && costs.unpriced_models.length > 0 ? (
              <p className="settings-hint">
                {t("settings.usage.unpriced", {
                  models: costs.unpriced_models.join(", "),
                })}
              </p>
            ) : null}

            <ul className="settings-list usage-groups">
              {report.groups.map((group) => {
                const key = group.id ?? "";
                const cost = costByGroup.get(key);
                return (
                  <li className="settings-card" key={key || "(unattributed)"}>
                    <div className="settings-card-head">
                      <span className="settings-card-title">
                        {groupLabel(group.id, group.label)}
                      </span>
                      <span className="settings-meta-inline">
                        {t("settings.usage.callsCount", {
                          count: group.totals.calls,
                        })}
                      </span>
                    </div>
                    <div className="settings-card-foot">
                      <span className="settings-meta-inline">
                        {t("settings.usage.tokensInOut", {
                          input: formatTokens(totalInput(group.totals)),
                          output: formatTokens(group.totals.output_tokens),
                        })}
                      </span>
                      <span className="settings-meta-inline">
                        {cost === null || cost === undefined
                          ? t("settings.usage.costUnknown")
                          : formatCost(cost, costs?.currency ?? null)}
                      </span>
                    </div>
                  </li>
                );
              })}
            </ul>
          </>
        ) : null}
    </section>
  );
}
