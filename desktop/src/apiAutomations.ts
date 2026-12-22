import { invoke } from "@tauri-apps/api/core";

import type {
  AutomationId,
  AutomationPrecheck,
  AutomationRun,
  AutomationRunId,
  PrecheckOutcome,
} from "./types";

export function runAutomationNow(id: AutomationId): Promise<AutomationRun> {
  return invoke<AutomationRun>("run_automation_now", { automationId: id });
}

export function retryAutomationDelivery(
  id: AutomationId,
  runId: AutomationRunId,
): Promise<AutomationRun> {
  return invoke<AutomationRun>("retry_automation_delivery", {
    automationId: id,
    runId,
  });
}

export function testAutomationPrecheck(
  precheck: AutomationPrecheck,
): Promise<PrecheckOutcome> {
  return invoke<PrecheckOutcome>("test_automation_precheck", { precheck });
}
