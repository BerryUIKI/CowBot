import type { TranslationKey } from "./i18n/catalog";
import type {
  ApprovalLevel,
  Automation,
  AutomationEventKind,
  AutomationSchedulePreset,
  AutomationUpdate,
  NewAutomation,
  PresetFields,
} from "./types";
import type { IntegrationKind } from "./generated/index";

/** Form state and conversions for Settings → Automations (ADR-0090). */

export type ScheduleMode = "none" | "preset" | "custom";

export const PRESETS: AutomationSchedulePreset[] = [
  "hourly",
  "daily",
  "weekdays",
  "weekly",
];

export const PRESET_LABEL: Record<AutomationSchedulePreset, TranslationKey> = {
  hourly: "settings.automations.presetHourly",
  daily: "settings.automations.presetDaily",
  weekdays: "settings.automations.presetWeekdays",
  weekly: "settings.automations.presetWeekly",
};

export const WEEKDAYS = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"] as const;

export const WEEKDAY_KEYS: TranslationKey[] = [
  "settings.automations.weekdaySun",
  "settings.automations.weekdayMon",
  "settings.automations.weekdayTue",
  "settings.automations.weekdayWed",
  "settings.automations.weekdayThu",
  "settings.automations.weekdayFri",
  "settings.automations.weekdaySat",
];

export const PLATFORMS: IntegrationKind[] = [
  "mattermost",
  "telegram",
  "slack",
  "feishu",
];

export const PLATFORM_LABEL: Record<IntegrationKind, string> = {
  mattermost: "Mattermost",
  telegram: "Telegram",
  slack: "Slack",
  feishu: "Feishu",
};

export interface FormState {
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

export function blankForm(agentId: string): FormState {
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

export function formFromAutomation(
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
    scheduleMode:
      schedule === null || schedule === undefined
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

export function scheduleFromForm(form: FormState) {
  if (form.scheduleMode === "none") return null;
  const expression =
    form.scheduleMode === "preset"
      ? presetExpression(form.preset, form.hour, form.minute, form.dayOfWeek)
      : form.customExpression.trim();
  if (!expression) return null;
  return { expression, timezone: form.timezone.trim() || "UTC" };
}

export function eventFromForm(form: FormState) {
  if (!form.eventEnabled) return null;
  return {
    kind: form.eventKind,
    platform: form.eventPlatform
      ? (form.eventPlatform as IntegrationKind)
      : null,
  };
}

export function precheckFromForm(form: FormState) {
  if (!form.precheckEnabled || !form.precheckCommand.trim()) return null;
  return {
    command: form.precheckCommand.trim(),
    timeout_seconds: form.precheckTimeout,
  };
}

export function newAutomationFromForm(form: FormState): NewAutomation {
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

export function updateFromForm(form: FormState): AutomationUpdate {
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
