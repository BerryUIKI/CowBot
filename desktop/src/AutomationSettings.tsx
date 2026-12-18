import { useCallback, useEffect, useMemo, useState } from "react";
import type { FormEvent } from "react";

import {
  automationPresetFields,
  createAutomation,
  deleteAutomation,
  listAgents,
  listAutomationRuns,
  listAutomations,
  listChannels,
  runAutomationNow,
  updateAutomation,
} from "./api";
import { errorMessage } from "./errors";
import { formatDateTime } from "./format";
import { useI18n } from "./i18n";
import type { TranslationKey } from "./i18n/catalog";
import SelectMenu from "./SelectMenu";
import { approvalLevelLabel, approvalModes } from "./types";
import type {
  AgentProfile,
  ApprovalLevel,
  Automation,
  AutomationEventKind,
  AutomationRun,
  AutomationRunOutcome,
  AutomationRunTrigger,
  AutomationSchedulePreset,
  AutomationUpdate,
  Channel,
  NewAutomation,
  PresetFields,
} from "./types";
import type { IntegrationKind } from "./generated/index";

/**
 * Settings → Automations (ADR-0090).
 *
 * An automation is a prompt assigned to one agent, started by a schedule,
 * a connector event, or the Run now button. Every run is a root assignment
 * on the assignment tree, so budgets, approvals and history match other work.
 */

type ScheduleMode = "none" | "preset" | "custom";

const PRESETS: AutomationSchedulePreset[] = [
  "hourly",
  "daily",
  "weekdays",
  "weekly",
];

const PRESET_LABEL: Record<AutomationSchedulePreset, TranslationKey> = {
  hourly: "settings.automations.presetHourly",
  daily: "settings.automations.presetDaily",
  weekdays: "settings.automations.presetWeekdays",
  weekly: "settings.automations.presetWeekly",
};

const WEEKDAYS = [
  "SU",
  "MO",
  "TU",
  "WE",
  "TH",
  "FR",
  "SA",
] as const;

const WEEKDAY_KEYS: TranslationKey[] = [
  "settings.automations.weekdaySun",
  "settings.automations.weekdayMon",
  "settings.automations.weekdayTue",
  "settings.automations.weekdayWed",
  "settings.automations.weekdayThu",
  "settings.automations.weekdayFri",
  "settings.automations.weekdaySat",
];

const PLATFORMS: IntegrationKind[] = [
  "mattermost",
  "telegram",
  "slack",
  "feishu",
];

const PLATFORM_LABEL: Record<IntegrationKind, string> = {
  mattermost: "Mattermost",
  telegram: "Telegram",
  slack: "Slack",
  feishu: "Feishu",
};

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

/** Build the canonical RRULE for one preset, matching `preset_rrule` in core. */
function presetExpression(
  preset: AutomationSchedulePreset,
  hour: number,
  minute: number,
  dayOfWeek: number,
): string {
  const h = Math.min(23, Math.max(0, hour));
  const m = Math.min(59, Math.max(0, minute));
  switch (preset) {
    case "hourly":
      return `FREQ=HOURLY;BYMINUTE=${m}`;
    case "daily":
      return `FREQ=DAILY;BYHOUR=${h};BYMINUTE=${m}`;
    case "weekdays":
      return `FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR;BYHOUR=${h};BYMINUTE=${m}`;
    case "weekly":
      return `FREQ=WEEKLY;BYDAY=${WEEKDAYS[Math.min(6, Math.max(0, dayOfWeek))]};BYHOUR=${h};BYMINUTE=${m}`;
  }
}

function defaultTimezone(): string {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
  } catch {
    return "UTC";
  }
}

interface FormState {
  name: string;
  prompt: string;
  assignee: string;
  channelId: string;
  approvalLevel: ApprovalLevel;
  scheduleMode: ScheduleMode;
  preset: AutomationSchedulePreset;
  hour: number;
  minute: number;
  dayOfWeek: number;
  customExpression: string;
  timezone: string;
  eventEnabled: boolean;
  eventKind: AutomationEventKind;
  eventPlatform: string;
  precheckEnabled: boolean;
  precheckCommand: string;
  precheckTimeout: number;
  graceMinutes: number;
  enabled: boolean;
}

function blankForm(agentId: string): FormState {
  return {
    name: "",
    prompt: "",
    assignee: agentId,
    channelId: "",
    approvalLevel: "ask",
    scheduleMode: "preset",
    preset: "daily",
    hour: 9,
    minute: 0,
    dayOfWeek: 1,
    customExpression: "",
    timezone: defaultTimezone(),
    eventEnabled: false,
    eventKind: "mention",
    eventPlatform: "",
    precheckEnabled: false,
    precheckCommand: "",
    precheckTimeout: 60,
    graceMinutes: 30,
    enabled: true,
  };
}

function formFromAutomation(
  automation: Automation,
  presetFields: PresetFields | null,
  defaultAgent: string,
): FormState {
  const schedule = automation.schedule;
  const event = automation.event ?? null;
  const precheck = automation.precheck ?? null;
  return {
    name: automation.name,
    prompt: automation.prompt,
    assignee: automation.assignee || defaultAgent,
    channelId: automation.channel_id ?? "",
    approvalLevel: automation.approval_level,
    // An expression core recognizes as a preset opens with the friendly
    // fields; anything else opens as a custom expression so saving never
    // rewrites what the user typed by hand.
    scheduleMode: schedule === null || schedule === undefined
      ? "none"
      : presetFields
        ? "preset"
        : "custom",
    preset: presetFields?.preset ?? "daily",
    hour: presetFields?.hour ?? 9,
    minute: presetFields?.minute ?? 0,
    dayOfWeek: presetFields?.day_of_week ?? 1,
    customExpression: schedule?.expression ?? "",
    timezone: schedule?.timezone ?? defaultTimezone(),
    eventEnabled: event !== null,
    eventKind: event?.kind ?? "mention",
    eventPlatform: event?.platform ?? "",
    precheckEnabled: precheck !== null,
    precheckCommand: precheck?.command ?? "",
    precheckTimeout: precheck?.timeout_seconds ?? 60,
    graceMinutes: automation.missed_run_grace_minutes,
    enabled: automation.enabled,
  };
}

function scheduleFromForm(form: FormState) {
  if (form.scheduleMode === "none") return null;
  const expression =
    form.scheduleMode === "preset"
      ? presetExpression(form.preset, form.hour, form.minute, form.dayOfWeek)
      : form.customExpression.trim();
  if (!expression) return null;
  return { expression, timezone: form.timezone.trim() || "UTC" };
}

function eventFromForm(form: FormState) {
  if (!form.eventEnabled) return null;
  return {
    kind: form.eventKind,
    platform: form.eventPlatform
      ? (form.eventPlatform as IntegrationKind)
      : null,
  };
}

function precheckFromForm(form: FormState) {
  if (!form.precheckEnabled || !form.precheckCommand.trim()) return null;
  return {
    command: form.precheckCommand.trim(),
    timeout_seconds: form.precheckTimeout,
  };
}

function newAutomationFromForm(form: FormState): NewAutomation {
  return {
    name: form.name.trim(),
    prompt: form.prompt.trim(),
    assignee: form.assignee,
    channel_id: form.channelId || null,
    approval_level: form.approvalLevel,
    schedule: scheduleFromForm(form),
    event: eventFromForm(form),
    precheck: precheckFromForm(form),
    enabled: form.enabled,
    missed_run_grace_minutes: form.graceMinutes,
  };
}

function updateFromForm(form: FormState): AutomationUpdate {
  return {
    name: form.name.trim(),
    prompt: form.prompt.trim(),
    assignee: form.assignee,
    channel_id: form.channelId || null,
    approval_level: form.approvalLevel,
    schedule: scheduleFromForm(form),
    event: eventFromForm(form),
    precheck: precheckFromForm(form),
    enabled: form.enabled,
    missed_run_grace_minutes: form.graceMinutes,
  };
}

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

export default function AutomationSettings({
  localRuntime,
}: {
  localRuntime: boolean;
}) {
  const windowsShell = localRuntime && /Windows/i.test(navigator.userAgent);
  const { t } = useI18n();
  const [automations, setAutomations] = useState<Automation[] | null>(null);
  const [agents, setAgents] = useState<AgentProfile[]>([]);
  const [channels, setChannels] = useState<Channel[]>([]);
  const [runs, setRuns] = useState<Record<string, AutomationRun[]>>({});
  const [expanded, setExpanded] = useState<string | null>(null);
  const [editingId, setEditingId] = useState<string | null | "new">(null);
  const [form, setForm] = useState<FormState | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    const [listed, agentList, channelList] = await Promise.all([
      listAutomations(),
      listAgents().catch(() => [] as AgentProfile[]),
      listChannels().catch(() => [] as Channel[]),
    ]);
    setAutomations(listed);
    setAgents(agentList);
    setChannels(channelList);
    return agentList;
  }, []);

  useEffect(() => {
    let cancelled = false;
    refresh().catch((err) => {
      if (!cancelled) setError(errorMessage(err));
    });
    return () => {
      cancelled = true;
    };
  }, [refresh]);

  const agentOptions = useMemo(
    () => agents.map((agent) => ({ value: agent.id, label: agent.name })),
    [agents],
  );

  async function loadRuns(id: string) {
    try {
      const listed = await listAutomationRuns(id, 20);
      setRuns((current) => ({ ...current, [id]: listed }));
    } catch (err) {
      setError(errorMessage(err));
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
  }

  function patch(patchValue: Partial<FormState>) {
    setForm((current) => (current ? { ...current, ...patchValue } : current));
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
      if (expanded === id) await loadRuns(id);
    } catch (err) {
      setError(errorMessage(err));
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
                min={0}
                max={10080}
                value={form.graceMinutes}
                onChange={(event) =>
                  patch({ graceMinutes: Number(event.target.value) })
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
              <code>{localRuntime
                ? (windowsShell ? "cmd /C" : "sh -c")
                : `${t("settings.nav.server")} · Windows: cmd /C · Unix: sh -c`}</code>
              <input
                value={form.precheckCommand}
                placeholder={localRuntime
                  ? windowsShell
                    ? "git status --porcelain | findstr . >nul"
                    : "git status --porcelain | grep -q ."
                  : "git diff --quiet"}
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
                    {automationRuns === undefined ? null : automationRuns.length ===
                      0 ? (
                      <p className="settings-hint">
                        {t("settings.automations.runsEmpty")}
                      </p>
                    ) : (
                      <ul className="automation-run-list">
                        {automationRuns.map((run) => (
                          <li key={run.id} className="automation-run">
                            <span className={`settings-badge outcome-${run.outcome}`}>
                              {t(OUTCOME_KEYS[run.outcome])}
                            </span>
                            <span className="settings-meta-inline">
                              {t(TRIGGER_KEYS[run.trigger])} ·{" "}
                              {formatDateTime(run.scheduled_for)}
                              {run.task_id ? ` · ${run.task_id}` : ""}
                              {run.detail ? ` · ${run.detail}` : ""}
                            </span>
                          </li>
                        ))}
                      </ul>
                    )}
                  </div>
                ) : null}
              </li>
            );
          })}
        </ul>
      )}

      {editingId === null ? (
        <button
          type="button"
          className="primary-button automation-add-button"
          onClick={openCreate}
          disabled={agents.length === 0 && automations !== null}
        >
          {t("settings.automations.addTitle")}
        </button>
      ) : (
        renderForm()
      )}
    </section>
  );
}
