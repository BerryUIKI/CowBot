import { useCallback, useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";

import {
  closeProfileWindow,
  getOpenProfilesInWindows,
  listWorkspaceChoices,
  openProfileWindow,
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
 * profile is one local database. A workspace hosted by a CowBot server is the
 * same kind of thing and keeps its own vocabulary: the picker names whichever
 * the device is actually in and never calls a server workspace a profile.
 *
 * How a local profile opens depends on the device switch (ADR-0089): by default
 * choosing one restarts CowBot into it, while **Open profiles in windows** makes
 * it a second window that leaves this one running. A profile that already has a
 * window is focused instead of opened twice, because one database shown twice
 * would put two windows' background work over the same conversations.
 */

interface ProfileSwitcherProps {
  /** Whether the device is in server mode, which changes every label. */
  serverMode: boolean;
  /** A turn or run is in flight here, so a restart-based switch is refused. */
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
  const [inWindows, setInWindows] = useState(false);
  const [ownLabel, setOwnLabel] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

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
    // The device switch decides what choosing a profile does. A device that
    // cannot read it keeps the restart-based behaviour every installation had.
    getOpenProfilesInWindows()
      .then((enabled) => {
        if (!cancelled) setInWindows(enabled);
      })
      .catch(() => {});
    // A button's click does not count as user activation here, so closing a
    // window is a shell call rather than `Window.close`. The label is still
    // read synchronously, because this effect may run after a fast navigation.
    setOwnLabel(getCurrentWindow().label);
    return () => {
      cancelled = true;
    };
  }, []);

  const choose = useCallback(
    async (choice: WorkspaceChoice) => {
      if (choice.active || busy !== null) return;
      // A window switch leaves this one running, so it is allowed while work is
      // in flight; a restart would end that work, so it is not.
      if (choice.kind === "server" && disabled) return;
      setBusy(choice.id);
      setError(null);
      setNotice(null);
      try {
        if (choice.kind === "server") {
          // The backend restarts the app into the chosen workspace, so nothing
          // after this resolves matters except reporting a refusal.
          await switchServerWorkspace(choice.id);
          return;
        }
        if (inWindows) {
          const opened = await openProfileWindow(choice.id);
          // `false` means the profile already had a window, which this call
          // brought to the front. Either way this window keeps running, so the
          // list is refreshed and the notice says where the profile is.
          setNotice(
            opened
              ? t("switcher.opened", { name: choice.name })
              : t("switcher.focused", { name: choice.name }),
          );
          setChoices(await listWorkspaceChoices());
          return;
        }
        // Without the switch the backend restarts the app into the profile.
        await switchWorkspace(choice.id);
      } catch (err) {
        setError(errorMessage(err));
      } finally {
        // A successful restart never returns — the process restarts — so
        // reaching here with a restart means the backend declined.
        setBusy(null);
      }
    },
    [busy, disabled, inWindows, t],
  );

  const closeOwnWindow = useCallback(async () => {
    if (ownLabel === null || ownLabel === "main") return;
    setError(null);
    try {
      await closeProfileWindow(ownLabel);
    } catch (err) {
      setError(errorMessage(err));
    }
  }, [ownLabel]);

  const title = serverMode
    ? t("settings.server.switchWorkspace")
    : t("switcher.profileTitle");

  return (
    <Modal
      title={title}
      onClose={onClose}
      footer={
        <>
          {serverMode || ownLabel === null || ownLabel === "main" ? null : (
            <button
              type="button"
              className="ghost-button"
              disabled={disabled}
              onClick={() => void closeOwnWindow()}
            >
              {t("switcher.closeWindow")}
            </button>
          )}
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

      {notice ? (
        <p className="settings-status is-ok" role="status">
          {notice}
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
                {choice.open && !choice.active ? (
                  <span className="settings-badge">
                    {t("switcher.openInWindow")}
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
                      disabled={
                        busy !== null || (choice.kind === "server" && disabled)
                      }
                      onClick={() => void choose(choice)}
                    >
                      {busy === choice.id
                        ? t("switcher.restarting")
                        : choice.kind === "server"
                          ? t("settings.workspace.switch")
                          : t("switcher.openProfile")}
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
