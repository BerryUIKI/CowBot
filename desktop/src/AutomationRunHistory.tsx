import { formatDateTime } from "./format";
import { useI18n } from "./i18n";
import type { TranslationKey } from "./i18n/catalog";
import type {
  Automation,
  AutomationRun,
  AutomationRunOutcome,
  AutomationRunTrigger,
} from "./types";

/**
 * Run history for one automation: outcome, precheck details, the task link,
 * and a delivery retry when a channel post failed after a successful run
 * (issues #374, #375).
 */

const OUTCOME_KEYS: Record<AutomationRunOutcome, TranslationKey> = {
  running: "settings.automations.outcomeRunning",
  ran: "settings.automations.outcomeRan",
  failed: "settings.automations.outcomeFailed",
  skipped_precheck: "settings.automations.outcomeSkippedPrecheck",
  skipped_budget: "settings.automations.outcomeSkippedBudget",
  skipped_missed: "settings.automations.outcomeSkippedMissed",
};

const TRIGGER_KEYS: Record<AutomationRunTrigger, TranslationKey> = {
  scheduled: "settings.automations.triggerScheduled",
  event: "settings.automations.triggerEvent",
  manual: "settings.automations.triggerManual",
};

export function AutomationRunHistory({
  automation,
  runs,
  busy,
  onOpenTask,
  onRetry,
}: {
  automation: Automation;
  runs: AutomationRun[] | undefined;
  busy: string | null;
  onOpenTask: (taskId: string) => void;
  onRetry: (automation: Automation, run: AutomationRun) => void;
}) {
  const { t } = useI18n();
  if (runs === undefined) {
    return (
      <p className="settings-hint">{t("settings.automations.runsRefreshing")}</p>
    );
  }
  if (runs.length === 0) {
    return <p className="settings-hint">{t("settings.automations.runsEmpty")}</p>;
  }
  return (
  <ul className="automation-run-list">
    {runs.map((run) => (
      <li key={run.id} className="automation-run">
        <span
          className={`settings-badge outcome-${run.outcome}`}
        >
          {t(OUTCOME_KEYS[run.outcome])}
        </span>
        <span className="settings-meta-inline">
          {t(TRIGGER_KEYS[run.trigger])} ·{" "}
          {formatDateTime(run.scheduled_for)}
          {run.task_id ? (
            <>
              {" · "}
              <button
                type="button"
                className="text-button task-link"
                onClick={() => onOpenTask(run.task_id as string)}
              >
                {t("settings.automations.openTask")}
              </button>
            </>
          ) : null}
          {run.detail ? ` · ${run.detail}` : ""}
        </span>
        {run.delivery_error ? (
          <div className="automation-delivery-warning">
            <p className="settings-error">
              {t("settings.automations.deliveryFailed", {
                error: run.delivery_error,
              })}
            </p>
            <button
              type="button"
              className="ghost-button"
              disabled={busy !== null}
              onClick={() =>
                onRetry(automation, run)
              }
            >
              {busy === `retry:${run.id}`
                ? t("settings.automations.deliveryRetrying")
                : t("settings.automations.retryDelivery")}
            </button>
          </div>
        ) : null}
        {run.outcome === "skipped_precheck" ? (
          <div className="automation-precheck-details">
            {run.precheck_exit_code !== null &&
            run.precheck_exit_code !== undefined ? (
              <p className="settings-hint">
                {t("settings.automations.precheckExit", {
                  code: run.precheck_exit_code,
                })}
              </p>
            ) : null}
            {run.precheck_output ? (
              <>
                <p className="settings-hint">
                  {t("settings.automations.precheckOutput")}
                </p>
                <pre className="automation-precheck-output">
                  {run.precheck_output}
                </pre>
              </>
            ) : null}
          </div>
        ) : null}
      </li>
    ))}
  </ul>
  );
}
