import { useCallback, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";

import { applyExternalBot, previewExternalBot } from "./api";
import { errorMessage } from "./errors";
import { useT } from "./i18n";
import type { TranslationKey } from "./i18n/catalog";
import Modal from "./Modal";
import type {
  ExternalBotImportResult,
  ExternalBotItemKind,
  ExternalBotPlan,
  ExternalBotPlanItem,
  ExternalBotReason,
  ExternalBotReconnectItem,
} from "./types";

interface ExternalBotImportProps {
  localRuntime: boolean;
  /** Called after a confirmed import so the shell reloads its lists. */
  onImported: () => void;
}

const KIND_KEYS: Record<ExternalBotItemKind, TranslationKey> = {
  agent: "externalBot.kind.agent",
  memory: "externalBot.kind.memory",
  skill: "externalBot.kind.skill",
  automation: "externalBot.kind.automation",
  ability: "externalBot.kind.ability",
  file: "externalBot.kind.file",
};

const REASON_KEYS: Record<ExternalBotReason, TranslationKey> = {
  key_file: "externalBot.reason.keyFile",
  login_file: "externalBot.reason.loginFile",
  session_file: "externalBot.reason.sessionFile",
  database_file: "externalBot.reason.databaseFile",
  config_file: "externalBot.reason.configFile",
  history_file: "externalBot.reason.historyFile",
  unsupported_file: "externalBot.reason.unsupportedFile",
  too_large: "externalBot.reason.tooLarge",
  secret_lines_dropped: "externalBot.reason.secretLinesDropped",
  invalid_entry: "externalBot.reason.invalidEntry",
  no_assignee: "externalBot.reason.noAssignee",
  unchanged: "externalBot.reason.unchanged",
  user_edited: "externalBot.reason.userEdited",
  needs_reconnect: "externalBot.reason.needsReconnect",
  platform_connected: "externalBot.reason.platformConnected",
};

/**
 * Settings → Team: import another bot application's folder (ADR-0094).
 *
 * The folder is read only after the user chooses it. The grouped review plan
 * is shown and nothing is written until the confirm button is pressed. A
 * second pass over the same folder offers Update, which adds only new or
 * changed source items and keeps the user's edits.
 */
export default function ExternalBotImport({
  localRuntime,
  onImported,
}: ExternalBotImportProps) {
  const t = useT();
  const [reading, setReading] = useState(false);
  const [applying, setApplying] = useState(false);
  const [plan, setPlan] = useState<ExternalBotPlan | null>(null);
  const [result, setResult] = useState<ExternalBotImportResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  const chooseFolder = useCallback(async () => {
    setError(null);
    setResult(null);
    let selected: string | null = null;
    try {
      selected = await open({
        title: t("externalBot.chooseTitle"),
        multiple: false,
        directory: true,
      });
    } catch (err) {
      setError(errorMessage(err));
      return;
    }
    if (typeof selected !== "string") return;

    setReading(true);
    try {
      setPlan(await previewExternalBot(selected));
    } catch (err) {
      setPlan(null);
      setError(errorMessage(err));
    } finally {
      setReading(false);
    }
  }, [t]);

  const confirm = useCallback(async () => {
    if (!plan) return;
    setApplying(true);
    setError(null);
    try {
      const applied = await applyExternalBot(plan.folder);
      setResult(applied);
      setPlan(null);
      onImported();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setApplying(false);
    }
  }, [onImported, plan]);

  const itemDetail = (item: ExternalBotPlanItem): string => {
    const parts: string[] = [];
    if (item.reason) parts.push(t(REASON_KEYS[item.reason]));
    if (item.count !== null && item.count !== undefined) {
      if (item.kind === "memory" || item.kind === "skill") {
        parts.push(
          t(
            item.count === 1
              ? "externalBot.countOne"
              : "externalBot.countOther",
            { count: item.count },
          ),
        );
      } else if (item.reason === "secret_lines_dropped") {
        parts.push(
          t("externalBot.linesDropped", { count: item.count }),
        );
      }
    }
    if (item.summary) parts.push(item.summary);
    return parts.join(" · ");
  };

  const renderItems = (items: ExternalBotPlanItem[], emptyKey: TranslationKey) => {
    if (items.length === 0) {
      return <p className="settings-empty">{t(emptyKey)}</p>;
    }
    return (
      <ul className="settings-list external-bot-list">
        {items.map((item, index) => (
          <li key={`${item.key}-${index}`} className="settings-card">
            <div className="settings-card-head">
              <span className="settings-badge">
                {t(KIND_KEYS[item.kind])}
              </span>
              <span className="settings-card-title">{item.name}</span>
            </div>
            <p className="settings-card-body">{itemDetail(item)}</p>
            {item.source && item.source !== item.name ? (
              <p className="settings-card-subtitle">{item.source}</p>
            ) : null}
          </li>
        ))}
      </ul>
    );
  };

  const renderReconnect = (items: ExternalBotReconnectItem[]) => {
    if (items.length === 0) return null;
    return (
      <div className="external-bot-reconnect">
        <h4>{t("externalBot.reconnectTitle")}</h4>
        <p className="settings-hint">{t("externalBot.reconnectHint")}</p>
        <ul className="settings-list external-bot-list">
          {items.map((item, index) => (
            <li key={`${item.name}-${index}`} className="settings-card">
              <div className="settings-card-head">
                <span className="settings-card-title">{item.name}</span>
                {item.platform ? (
                  <span className="settings-badge">{item.platform}</span>
                ) : null}
              </div>
              {item.detail ? (
                <p className="settings-card-body">{item.detail}</p>
              ) : null}
              {item.requires.length > 0 ? (
                <p className="settings-card-subtitle">
                  {t("externalBot.requires", {
                    names: item.requires.join(", "),
                  })}
                </p>
              ) : null}
            </li>
          ))}
        </ul>
      </div>
    );
  };

  const hasWrites =
    plan !== null &&
    (plan.comes_over.length > 0 || plan.changes.length > 0);

  return (
    <section
      className="settings-section"
      aria-labelledby="settings-external-bot"
    >
      <div className="settings-section-head">
        <h3 id="settings-external-bot">{t("externalBot.title")}</h3>
        <p className="settings-hint">{t("externalBot.hint")}</p>
      </div>

      {!localRuntime ? (
        <p className="settings-empty">{t("externalBot.localOnly")}</p>
      ) : (
        <>
          {error ? (
            <p className="settings-status is-error" role="alert">
              {error}
            </p>
          ) : null}

          {result ? (
            <div className="settings-status is-ok" role="status">
              <p>{t("externalBot.applied")}</p>
              <p>
                {t("externalBot.resultCounts", {
                  created: result.created,
                  updated: result.updated,
                  kept: result.kept,
                  paused: result.automations_paused,
                })}
              </p>
              {result.secret_lines_dropped > 0 ? (
                <p>
                  {t("externalBot.linesDropped", {
                    count: result.secret_lines_dropped,
                  })}
                </p>
              ) : null}
              {renderReconnect(result.reconnect)}
            </div>
          ) : null}

          <div className="form-actions">
            <button
              type="button"
              className="ghost-button"
              onClick={() => void chooseFolder()}
              disabled={reading || applying}
            >
              {reading ? t("externalBot.reading") : t("externalBot.choose")}
            </button>
          </div>

          {plan ? (
            <Modal
              title={t("externalBot.reviewTitle", { name: plan.bot_name })}
              onClose={() => {
                if (!applying) setPlan(null);
              }}
              className="external-bot-modal"
              footer={
                <>
                  <button
                    type="button"
                    className="ghost-button"
                    onClick={() => setPlan(null)}
                    disabled={applying}
                  >
                    {t("externalBot.cancel")}
                  </button>
                  <button
                    type="button"
                    className="primary-button"
                    onClick={() => void confirm()}
                    disabled={applying || !hasWrites}
                  >
                    {applying
                      ? t("externalBot.applying")
                      : plan.existing_import
                        ? t("externalBot.update")
                        : t("externalBot.import")}
                  </button>
                </>
              }
            >
              <div className="external-bot-review">
                <p className="settings-meta-inline">{plan.folder}</p>
                <p className="settings-hint">
                  {t("externalBot.scanned", {
                    count: plan.files_scanned,
                  })}
                  {plan.secret_lines_dropped > 0
                    ? ` · ${t("externalBot.linesDropped", {
                        count: plan.secret_lines_dropped,
                      })}`
                    : ""}
                </p>
                {plan.warnings.length > 0 ? (
                  <ul className="external-bot-warnings">
                    {plan.warnings.map((warning, index) => (
                      <li key={index}>{warning}</li>
                    ))}
                  </ul>
                ) : null}
                {!hasWrites ? (
                  <p className="settings-status">
                    {t("externalBot.nothingToImport")}
                  </p>
                ) : null}

                <h4>{t("externalBot.comesOver")}</h4>
                {renderItems(plan.comes_over, "externalBot.none")}

                <h4>{t("externalBot.changes")}</h4>
                {renderItems(plan.changes, "externalBot.none")}

                <h4>{t("externalBot.staysBehind")}</h4>
                {renderItems(plan.stays_behind, "externalBot.none")}

                {renderReconnect(plan.reconnect)}
              </div>
            </Modal>
          ) : null}
        </>
      )}
    </section>
  );
}
