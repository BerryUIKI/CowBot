import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { FormEvent } from "react";

import {
  automationPresetFields,
  createAutomation,
  deleteAutomation,
  listAgents,
  listAutomationRuns,
  listAutomations,
  listChannels,
  updateAutomation,
} from "./api";
import {
  retryAutomationDelivery,
  runAutomationNow,
  testAutomationPrecheck,
} from "./apiAutomations";
import {
  PLATFORMS,
  PLATFORM_LABEL,
  PRESETS,
  PRESET_LABEL,
  WEEKDAYS,
  WEEKDAY_KEYS,
  blankForm,
  formFromAutomation,
  newAutomationFromForm,
  updateFromForm,
} from "./automationForm";
import type { FormState, ScheduleMode } from "./automationForm";
import { errorMessage } from "./errors";
import { formatDateTime } from "./format";
import { useI18n } from "./i18n";
import type { TranslationKey } from "./i18n/catalog";
import { AutomationRunHistory } from "./AutomationRunHistory";
import SelectMenu from "./SelectMenu";
import { approvalLevelLabel, approvalModes } from "./types";
import type {
  AgentProfile,
  ApprovalLevel,
  Automation,
  AutomationEventKind,
  AutomationRun,
  AutomationSchedulePreset,
  Channel,
  PrecheckOutcome,
  PresetFields,
} from "./types";

/**
 * Settings → Automations (ADR-0090).
 *
 * An automation is a prompt assigned to one agent, started by a schedule,
 * a connector event, or the Run now button. Every run is a root assignment
 * on the assignment tree, so budgets, approvals and history match other work.
 */

function scheduleSummary(
  automation: Automation,
  t: (key: TranslationKey, vars?: Record<string, string | number>) => string,
): string {
  if (!automation.schedule) return "";
  return `${automation.schedule.expression} · ${automation.schedule.timezone}${
    automation.next_run_at
      ? ` · ${t("settings.automations.nextRun", {
          date: formatDateTime(automation.next_run_at),
        })}`
      : ""
  }`;
}

type AssigneesState =
  | { kind: "loading" }
  | { kind: "loaded"; agents: AgentProfile[] }
  | { kind: "failed"; error: string };

export default function AutomationSettings({
  localRuntime,
  onOpenTask,
  onOpenTeam,
}: {
  localRuntime: boolean;
  onOpenTask: (taskId: string) => void;
  onOpenTeam: () => void;
}) {
  const { t } = useI18n();
  const windowsShell = localRuntime && /Windows/i.test(navigator.userAgent);
  const [automations, setAutomations] = useState<Automation[] | null>(null);
  const [assignees, setAssignees] = useState<AssigneesState>({
    kind: "loading",
  });
  const [channels, setChannels] = useState<Channel[]>([]);
  const [runs, setRuns] = useState<Record<string, AutomationRun[]>>({});
  const [expanded, setExpanded] = useState<string | null>(null);
  const [editingId, setEditingId] = useState<string | null | "new">(null);
  const [form, setForm] = useState<FormState | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [precheckTest, setPrecheckTest] = useState<{
    busy: boolean;
    result: PrecheckOutcome | null;
    error: string | null;
  }>({ busy: false, result: null, error: null });
  const expandedRef = useRef(expanded);
  expandedRef.current = expanded;

  const agents = assignees.kind === "loaded" ? assignees.agents : [];
  const assigneesLoaded = useRef(false);
  assigneesLoaded.current = assignees.kind === "loaded";

  const loadAssignees = useCallback(async () => {
    setAssignees({ kind: "loading" });
    try {
      setAssignees({ kind: "loaded", agents: await listAgents() });
    } catch (err) {
      setAssignees({ kind: "failed", error: errorMessage(err) });
    }
  }, []);

  const refresh = useCallback(async (retryAssignees = false) => {
    const [listed, channelList] = await Promise.all([
      listAutomations(),
      listChannels().catch(() => [] as Channel[]),
    ]);
    setAutomations(listed);
    setChannels(channelList);
    if (retryAssignees || !assigneesLoaded.current) {
      await loadAssignees();
    }
  }, [loadAssignees]);

  useEffect(() => {
    let cancelled = false;
    refresh().catch((err) => {
      if (!cancelled) setError(errorMessage(err));
    });
    return () => {
      cancelled = true;
    };
  }, [refresh]);

  // Poll the expanded history while the local run is still in flight (issue
  // #374). The local command answers at once with a `running` row; a poll
  // keeps the row current until a terminal outcome arrives, and the timer is
  // cleaned up when the panel closes or unmounts.
  useEffect(() => {
    if (expanded === null) return;
    const id = expanded;
    const active = runs[id]?.some((run) => run.outcome === "running");
    if (!active) return;
    let cancelled = false;
    const timer = window.setInterval(() => {
      listAutomationRuns(id, 20)
        .then((listed) => {
          if (!cancelled) {
            setRuns((current) => ({ ...current, [id]: listed }));
          }
        })
        .catch(() => {});
    }, 1500);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [expanded, runs]);

  const agentOptions = useMemo(
    () => agents.map((agent) => ({ value: agent.id, label: agent.name })),
    [agents],
  );

  async function loadRuns(id: string, silent = false) {
    try {
      const listed = await listAutomationRuns(id, 20);
      setRuns((current) => ({ ...current, [id]: listed }));
      return listed;
    } catch (err) {
      if (!silent) setError(errorMessage(err));
      return null;
    }
  }

  async function toggleRuns(id: string) {
    if (expanded === id) {
      setExpanded(null);
      return;
    }
    setExpanded(id);
    await loadRuns(id);
  }

  function openCreate() {
    const agentId = agents[0]?.id ?? "";
    setForm(blankForm(agentId));
    setEditingId("new");
    setError(null);
    setNotice(null);
  }

  async function openEdit(automation: Automation) {
    setError(null);
    setNotice(null);
    let presetFields: PresetFields | null = null;
    if (automation.schedule) {
      presetFields = await automationPresetFields(
        automation.schedule.expression,
      ).catch(() => null);
    }
    setForm(formFromAutomation(automation, presetFields, agents[0]?.id ?? ""));
    setEditingId(automation.id);
  }

  function closeForm() {
    setEditingId(null);
    setForm(null);
    setPrecheckTest({ busy: false, result: null, error: null });
  }

  function patch(patchValue: Partial<FormState>) {
    setForm((current) => (current ? { ...current, ...patchValue } : current));
  }

  async function testPrecheck() {
    if (!form || !form.precheckCommand.trim()) return;
    setPrecheckTest({ busy: true, result: null, error: null });
    try {
      const result = await testAutomationPrecheck({
        command: form.precheckCommand.trim(),
        timeout_seconds: form.precheckTimeout,
      });
      setPrecheckTest({ busy: false, result, error: null });
    } catch (err) {
      setPrecheckTest({
        busy: false,
        result: null,
        error: errorMessage(err),
      });
    }
  }

  async function submitForm(event: FormEvent) {
    event.preventDefault();
    if (!form || editingId === null) return;
    setError(null);
    setNotice(null);
    setBusy("save");
    try {
      if (editingId === "new") {
        await createAutomation(newAutomationFromForm(form));
        setNotice(t("settings.automations.created"));
      } else {
        await updateAutomation(editingId, updateFromForm(form));
        setNotice(t("settings.automations.updated"));
      }
      closeForm();
      await refresh();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  }

  async function runNow(id: string) {
    setError(null);
    setNotice(null);
    setBusy(`run:${id}`);
    try {
      await runAutomationNow(id);
      setNotice(t("settings.automations.runStarted"));
      await refresh();
      const listed = await loadRuns(id, true);
      if (expandedRef.current !== id && listed !== null) {
        setExpanded(id);
      }
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  }

  async function retryDelivery(automation: Automation, run: AutomationRun) {
    setError(null);
    setNotice(null);
    setBusy(`retry:${run.id}`);
    try {
      await retryAutomationDelivery(automation.id, run.id);
      await loadRuns(automation.id);
    } catch (err) {
      setError(errorMessage(err));
      await loadRuns(automation.id, true);
    } finally {
      setBusy(null);
    }
  }

  async function toggleEnabled(automation: Automation) {
    setError(null);
    setNotice(null);
    setBusy(`toggle:${automation.id}`);
    try {
      await updateAutomation(automation.id, { enabled: !automation.enabled });
      await refresh();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  }

  async function remove(id: string) {
    if (!window.confirm(t("settings.automations.deleteConfirm"))) return;
    setError(null);
    setNotice(null);
    setBusy(`delete:${id}`);
    try {
      await deleteAutomation(id);
      setNotice(t("settings.automations.deleted"));
      if (expanded === id) setExpanded(null);
      await refresh();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  }

  function renderForm() {
    if (!form) return null;
    return (
      <form
        className="automation-form"
        onSubmit={(event) => void submitForm(event)}
      >
        <h4>
          {editingId === "new"
            ? t("settings.automations.addTitle")
            : t("settings.automations.editTitle")}
        </h4>
        <label>
          {t("settings.automations.name")}
          <input
            value={form.name}
            maxLength={80}
            onChange={(event) => patch({ name: event.target.value })}
            required
          />
        </label>
        <label>
          {t("settings.automations.prompt")}
          <textarea
            className="automation-prompt"
            value={form.prompt}
            rows={4}
            onChange={(event) => patch({ prompt: event.target.value })}
            required
          />
        </label>
        <p className="settings-hint">{t("settings.automations.promptHint")}</p>
        <label>
          {t("settings.automations.assignee")}
          <SelectMenu
            value={form.assignee}
            ariaLabel={t("settings.automations.assignee")}
            options={agentOptions}
            onChange={(value) => patch({ assignee: value })}
          />
        </label>
        <label>
          {t("settings.automations.approval")}
          <SelectMenu
            value={form.approvalLevel}
            ariaLabel={t("settings.automations.approval")}
            options={approvalModes.map((mode) => ({
              value: mode.value,
              label: approvalLevelLabel(mode.value),
            }))}
            onChange={(value) =>
              patch({ approvalLevel: value as ApprovalLevel })
            }
          />
        </label>
        <p className="settings-hint">{t("settings.automations.approvalHint")}</p>
        <label>
          {t("settings.automations.channel")}
          <SelectMenu
            value={form.channelId}
            ariaLabel={t("settings.automations.channel")}
            options={[
              { value: "", label: t("settings.automations.channelNone") },
              ...channels.map((channel) => ({
                value: channel.id,
                label: channel.name,
              })),
            ]}
            onChange={(value) => patch({ channelId: value })}
          />
        </label>
        <p className="settings-hint">{t("settings.automations.channelHint")}</p>

        <label>
          {t("settings.automations.scheduleKind")}
          <SelectMenu
            value={form.scheduleMode}
            ariaLabel={t("settings.automations.scheduleKind")}
            options={[
              { value: "preset", label: t("settings.automations.schedulePreset") },
              { value: "custom", label: t("settings.automations.scheduleCustom") },
              { value: "none", label: t("settings.automations.scheduleNone") },
            ]}
            onChange={(value) => patch({ scheduleMode: value as ScheduleMode })}
          />
        </label>
        {form.scheduleMode !== "none" ? (
          <>
            {form.scheduleMode === "preset" ? (
              <>
                <label>
                  {t("settings.automations.preset")}
                  <SelectMenu
                    value={form.preset}
                    ariaLabel={t("settings.automations.preset")}
                    options={PRESETS.map((preset) => ({
                      value: preset,
                      label: t(PRESET_LABEL[preset]),
                    }))}
                    onChange={(value) =>
                      patch({ preset: value as AutomationSchedulePreset })
                    }
                  />
                </label>
                {form.preset !== "hourly" ? (
                  <div className="automation-time-row">
                    <label>
                      {t("settings.automations.hour")}
                      <input
                        type="number"
                        min={0}
                        max={23}
                        value={form.hour}
                        onChange={(event) =>
                          patch({ hour: Number(event.target.value) })
                        }
                      />
                    </label>
                    <label>
                      {t("settings.automations.minute")}
                      <input
                        type="number"
                        min={0}
                        max={59}
                        value={form.minute}
                        onChange={(event) =>
                          patch({ minute: Number(event.target.value) })
                        }
                      />
                    </label>
                    {form.preset === "weekly" ? (
                      <label>
                        {t("settings.automations.weekday")}
                        <SelectMenu
                          value={String(form.dayOfWeek)}
                          ariaLabel={t("settings.automations.weekday")}
                          options={WEEKDAYS.map((_, index) => ({
                            value: String(index),
                            label: t(WEEKDAY_KEYS[index]),
                          }))}
                          onChange={(value) =>
                            patch({ dayOfWeek: Number(value) })
                          }
                        />
                      </label>
                    ) : null}
                  </div>
                ) : (
                  <label>
                    {t("settings.automations.minute")}
                    <input
                      type="number"
                      min={0}
                      max={59}
                      value={form.minute}
                      onChange={(event) =>
                        patch({ minute: Number(event.target.value) })
                      }
                    />
                  </label>
                )}
              </>
            ) : (
              <label>
                {t("settings.automations.expression")}
                <input
                  value={form.customExpression}
                  placeholder="FREQ=DAILY;BYHOUR=9;BYMINUTE=0"
                  spellCheck={false}
                  onChange={(event) =>
                    patch({ customExpression: event.target.value })
                  }
                  required
                />
              </label>
            )}
            <p className="settings-hint">
              {t("settings.automations.expressionHint")}
            </p>
            <label>
              {t("settings.automations.timezone")}
              <input
                value={form.timezone}
                placeholder="UTC"
                spellCheck={false}
                onChange={(event) => patch({ timezone: event.target.value })}
                required
              />
            </label>
            <p className="settings-hint">
              {t("settings.automations.timezoneHint")}
            </p>
            <label>
              {t("settings.automations.grace")}
              <input
                type="number"
                min={1}
                max={10080}
                value={form.graceMinutes}
                onChange={(event) =>
                  patch({
                    graceMinutes: Math.max(1, Number(event.target.value) || 1),
                  })
                }
              />
            </label>
            <p className="settings-hint">{t("settings.automations.graceHint")}</p>
          </>
        ) : null}

        <label className="context-toggle">
          <input
            type="checkbox"
            checked={form.eventEnabled}
            onChange={(event) => patch({ eventEnabled: event.target.checked })}
          />
          <span>{t("settings.automations.eventEnabled")}</span>
        </label>
        {form.eventEnabled ? (
          <>
            <label>
              {t("settings.automations.eventKind")}
              <SelectMenu
                value={form.eventKind}
                ariaLabel={t("settings.automations.eventKind")}
                options={[
                  { value: "mention", label: t("settings.automations.eventMention") },
                  { value: "message", label: t("settings.automations.eventMessage") },
                ]}
                onChange={(value) =>
                  patch({ eventKind: value as AutomationEventKind })
                }
              />
            </label>
            <label>
              {t("settings.automations.eventPlatform")}
              <SelectMenu
                value={form.eventPlatform}
                ariaLabel={t("settings.automations.eventPlatform")}
                options={[
                  { value: "", label: t("settings.automations.eventAnyPlatform") },
                  ...PLATFORMS.map((platform) => ({
                    value: platform,
                    label: PLATFORM_LABEL[platform],
                  })),
                ]}
                onChange={(value) => patch({ eventPlatform: value })}
              />
            </label>
            <p className="settings-hint">{t("settings.automations.eventHint")}</p>
          </>
        ) : null}

        <label className="context-toggle">
          <input
            type="checkbox"
            checked={form.precheckEnabled}
            onChange={(event) =>
              patch({ precheckEnabled: event.target.checked })
            }
          />
          <span>{t("settings.automations.precheckEnabled")}</span>
        </label>
        {form.precheckEnabled ? (
          <>
            <label>
              {t("settings.automations.precheckCommand")}{" "}
              <code>{localRuntime ? (windowsShell ? "cmd /C" : "sh -c") : `${t("settings.nav.server")} · Windows: cmd /C · Unix: sh -c`}</code>
              <input
                value={form.precheckCommand}
                placeholder={
                  localRuntime
                    ? windowsShell
                      ? "git status --porcelain | findstr . >nul"
                      : "git status --porcelain | grep -q ."
                    : "git diff --quiet"
                }
                spellCheck={false}
                onChange={(event) =>
                  patch({ precheckCommand: event.target.value })
                }
                required
              />
            </label>
            <label>
              {t("settings.automations.precheckTimeout")}
              <input
                type="number"
                min={1}
                max={3600}
                value={form.precheckTimeout}
                onChange={(event) =>
                  patch({ precheckTimeout: Number(event.target.value) })
                }
              />
            </label>
            <p className="settings-hint">{t("settings.automations.precheckHint")}</p>
            <div className="automation-precheck-test">
              <button
                type="button"
                className="ghost-button"
                disabled={precheckTest.busy || !form.precheckCommand.trim()}
                onClick={() => void testPrecheck()}
              >
                {precheckTest.busy
                  ? t("settings.automations.precheckTesting")
                  : t("settings.automations.precheckTest")}
              </button>
              {precheckTest.error ? (
                <p className="settings-error">{precheckTest.error}</p>
              ) : null}
              {precheckTest.result ? (
                <div className="automation-precheck-result">
                  <p className="settings-hint">
                    {precheckTest.result.success
                      ? t("settings.automations.precheckTestPassed")
                      : t("settings.automations.precheckTestFailed", {
                          detail: precheckTest.result.detail,
                        })}
                  </p>
                  <p className="settings-hint">
                    {t("settings.automations.precheckShell", {
                      shell: precheckTest.result.shell,
                    })}
                    {precheckTest.result.exit_code !== null
                      ? ` · ${t("settings.automations.precheckExit", {
                          code: precheckTest.result.exit_code,
                        })}`
                      : ""}
                  </p>
                  {precheckTest.result.output ? (
                    <>
                      <p className="settings-hint">
                        {t("settings.automations.precheckOutput")}
                      </p>
                      <pre className="automation-precheck-output">
                        {precheckTest.result.output}
                      </pre>
                    </>
                  ) : null}
                </div>
              ) : null}
            </div>
          </>
        ) : null}

        <label className="context-toggle">
          <input
            type="checkbox"
            checked={form.enabled}
            onChange={(event) => patch({ enabled: event.target.checked })}
          />
          <span>{t("settings.automations.enabled")}</span>
        </label>

        {error ? (
          <p className="settings-error">
            {t("settings.automations.error", { error })}
          </p>
        ) : null}
        <div className="automation-form-actions">
          <button
            type="submit"
            className="primary-button"
            disabled={busy !== null}
          >
            {busy === "save"
              ? t("settings.automations.saving")
              : t("settings.automations.save")}
          </button>
          <button
            type="button"
            className="ghost-button"
            disabled={busy !== null}
            onClick={closeForm}
          >
            {t("settings.automations.cancel")}
          </button>
        </div>
      </form>
    );
  }

  return (
    <section className="settings-section" aria-labelledby="settings-automations">
      <div className="settings-section-head">
        <h3 id="settings-automations">{t("settings.automations.title")}</h3>
        <p className="settings-hint">{t("settings.automations.hint")}</p>
      </div>

      {assignees.kind === "failed" ? (
        <div className="automation-assignees-state">
          <p className="settings-error" role="alert">
            {t("settings.automations.assigneesFailed", {
              error: assignees.error,
            })}
          </p>
          <button
            type="button"
            className="ghost-button"
            onClick={() => void refresh(true)}
          >
            {t("settings.automations.retry")}
          </button>
        </div>
      ) : null}
      {assignees.kind === "loaded" && agents.length === 0 ? (
        <div className="automation-assignees-state">
          <p className="settings-hint">{t("settings.automations.noAgentsHint")}</p>
          <button type="button" className="ghost-button" onClick={onOpenTeam}>
            {t("settings.automations.noAgentsAction")}
          </button>
        </div>
      ) : null}
      {error && editingId === null ? (
        <p className="settings-error">
          {t("settings.automations.error", { error })}
        </p>
      ) : null}
      {notice ? <p className="settings-hint">{notice}</p> : null}

      {automations === null ? null : automations.length === 0 ? (
        <p className="settings-hint">{t("settings.automations.empty")}</p>
      ) : (
        <ul className="integration-list">
          {automations.map((automation) => {
            const automationRuns = runs[automation.id];
            return (
              <li key={automation.id} className="integration-card">
                <div className="integration-head">
                  <div>
                    <span className="settings-card-title">
                      {automation.name}
                    </span>
                    <p className="settings-hint">
                      {automation.enabled
                        ? t("settings.automations.enabledLabel")
                        : t("settings.automations.pausedLabel")}
                      {" · "}
                      {automation.assignee}
                      {" · "}
                      {approvalLevelLabel(automation.approval_level)}
                      {automation.schedule
                        ? ` · ${scheduleSummary(automation, t)}`
                        : ""}
                      {automation.event
                        ? ` · ${t("settings.automations.eventSummary", {
                            kind: automation.event.kind,
                            platform: automation.event.platform ?? "any",
                          })}`
                        : ""}
                    </p>
                    {automation.precheck ? (
                      <p className="settings-hint">
                        {t("settings.automations.precheckSummary", {
                          command: automation.precheck.command,
                        })}
                      </p>
                    ) : null}
                  </div>
                  <div className="integration-actions">
                    <button
                      type="button"
                      className="ghost-button"
                      disabled={busy !== null}
                      onClick={() => void runNow(automation.id)}
                    >
                      {busy === `run:${automation.id}`
                        ? t("settings.automations.running")
                        : t("settings.automations.runNow")}
                    </button>
                    <button
                      type="button"
                      className="ghost-button"
                      disabled={busy !== null}
                      onClick={() => void toggleEnabled(automation)}
                    >
                      {busy === `toggle:${automation.id}`
                        ? t("settings.automations.saving")
                        : automation.enabled
                          ? t("settings.automations.pause")
                          : t("settings.automations.resume")}
                    </button>
                    <button
                      type="button"
                      className="ghost-button"
                      disabled={busy !== null}
                      onClick={() => void openEdit(automation)}
                    >
                      {t("settings.automations.edit")}
                    </button>
                    <button
                      type="button"
                      className="ghost-button"
                      disabled={busy !== null}
                      onClick={() => void toggleRuns(automation.id)}
                    >
                      {expanded === automation.id
                        ? t("settings.automations.hideRuns")
                        : t("settings.automations.showRuns")}
                    </button>
                    <button
                      type="button"
                      className="ghost-button danger-text"
                      disabled={busy !== null}
                      onClick={() => void remove(automation.id)}
                    >
                      {t("settings.automations.delete")}
                    </button>
                  </div>
                </div>

                {expanded === automation.id ? (
                  <div className="integration-bindings">
                    <AutomationRunHistory
                      automation={automation}
                      runs={automationRuns}
                      busy={busy}
                      onOpenTask={onOpenTask}
                      onRetry={(item, run) => void retryDelivery(item, run)}
                    />
                  </div>
                ) : null}
              </li>
            );
          })}
        </ul>
      )}

      {editingId === null ? (
        <>
          <button
            type="button"
            className="primary-button automation-add-button"
            onClick={openCreate}
            disabled={assignees.kind !== "loaded" || agents.length === 0}
          >
            {t("settings.automations.addTitle")}
          </button>
          {assignees.kind === "loading" ? (
            <p className="settings-hint">
              {t("settings.automations.loadingAssignees")}
            </p>
          ) : null}
        </>
      ) : (
        renderForm()
      )}
    </section>
  );
}
