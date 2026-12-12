import { useCallback, useEffect, useState } from "react";

import {
  listWorkspaceChoices,
  switchServerWorkspace,
  switchWorkspace,
} from "./api";
import { errorMessage } from "./errors";
import { useI18n } from "./i18n";
import Modal from "./Modal";
import type { WorkspaceChoice } from "./types";

/**
 * The profile picker the account menu opens (ADR-0084).
 *
 * A **profile** is the independently switchable local environment: its own
 * name, picture, conversations, agents, tasks, and memory. On this device one
 * profile is one local database, so switching is a restart rather than an
 * in-place reload. A workspace hosted by a CowBot server is the same kind of
 * thing and keeps its own vocabulary: the picker names whichever the device is
 * actually in and never calls a server workspace a profile.
 *
 * With a single profile the list would say nothing the account menu does not,
 * so the picker stays reachable anyway and becomes the way to create or manage
 * another one.
 */

interface ProfileSwitcherProps {
  /** Whether the device is in server mode, which changes every label. */
  serverMode: boolean;
  /** A turn or run is in flight, so switching is refused. */
  disabled: boolean;
  onClose: () => void;
  /** Opens Settings, where profiles are created and managed. */
  onManage: () => void;
}

export default function ProfileSwitcher({
  serverMode,
  disabled,
  onClose,
  onManage,
}: ProfileSwitcherProps) {
  const { t } = useI18n();
  const [choices, setChoices] = useState<WorkspaceChoice[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    listWorkspaceChoices()
      .then((loaded) => {
        if (!cancelled) setChoices(loaded);
      })
      .catch((err) => {
        if (!cancelled) {
          setChoices([]);
          setError(errorMessage(err));
        }
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const choose = useCallback(
    async (choice: WorkspaceChoice) => {
      if (choice.active || busy !== null || disabled) return;
      setBusy(choice.id);
      setError(null);
      try {
        // The backend restarts the app into the chosen profile, so nothing
        // after this resolves matters except reporting a refusal.
        if (choice.kind === "server") {
          await switchServerWorkspace(choice.id);
        } else {
          await switchWorkspace(choice.id);
        }
      } catch (err) {
        setError(errorMessage(err));
      } finally {
        // A successful switch never returns — the process restarts — so
        // reaching here at all means the backend declined.
        setBusy(null);
      }
    },
    [busy, disabled],
  );

  const title = serverMode
    ? t("settings.server.switchWorkspace")
    : t("switcher.profileTitle");

  return (
    <Modal
      title={title}
      onClose={onClose}
      footer={
        <>
          {serverMode ? null : (
            <button type="button" className="ghost-button" onClick={onManage}>
              {t("switcher.manage")}
            </button>
          )}
          <button type="button" className="primary-button" onClick={onClose}>
            {t("modal.close")}
          </button>
        </>
      }
    >
      <p className="settings-hint">
        {serverMode
          ? t("switcher.workspaceHint")
          : t("switcher.profileHint")}
      </p>

      {disabled ? (
        <p className="settings-status is-error" role="alert">
          {t("switcher.busy")}
        </p>
      ) : null}

      {choices === null ? null : (
        <ul className="settings-list">
          {choices.map((choice) => (
            <li key={`${choice.kind}-${choice.id}`} className="settings-card">
              <div className="settings-card-head">
                <span className="settings-card-title">{choice.name}</span>
                {choice.active ? (
                  <span className="settings-badge settings-badge-active">
                    {t("switcher.current")}
                  </span>
                ) : null}
                {choice.role ? (
                  <span className="settings-badge">{choice.role}</span>
                ) : null}
              </div>
              {choice.active ? null : (
                <div className="settings-card-foot">
                  <div className="settings-card-actions">
                    <button
                      type="button"
                      className="ghost-button"
                      disabled={disabled || busy !== null}
                      onClick={() => void choose(choice)}
                    >
                      {busy === choice.id
                        ? t("switcher.restarting")
                        : t("settings.workspace.switch")}
                    </button>
                  </div>
                </div>
              )}
            </li>
          ))}
        </ul>
      )}

      {error ? (
        <p className="settings-status is-error" role="alert">
          {t("switcher.failed", { error })}
        </p>
      ) : null}
    </Modal>
  );
}
