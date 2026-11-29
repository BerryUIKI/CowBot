import { useCallback, useEffect, useRef, useState } from "react";

import { listWorkspaceChoices, switchServerWorkspace, switchWorkspace } from "./api";
import { errorMessage } from "./errors";
import { useI18n } from "./i18n";
import type { WorkspaceChoice } from "./types";

/**
 * The workspace name in the sidebar footer, made switchable.
 *
 * Renders as plain text when there is nothing to switch to: a disclosure that
 * opens a list of one is worse than no disclosure. With two or more it becomes
 * a menu.
 *
 * Switching restarts the app on both backends — a local switch changes which
 * SQLite file this process opened, a server switch changes the token's
 * workspace binding — so the only thing this needs from an entry is which
 * command to call, and `kind` is what the backend reported.
 *
 * It is a sibling of the account button, never a child: a `<button>` inside a
 * `<button>` is invalid, and the account row already is one.
 */

interface WorkspaceSwitcherProps {
  /** The workspace this device has open now. */
  currentName: string;
  /** Whether the device is in server mode, for the menu's sub-label. */
  serverMode: boolean;
  /** Disables the control while a turn or run is in flight. */
  disabled?: boolean;
}

export default function WorkspaceSwitcher({
  currentName,
  serverMode,
  disabled = false,
}: WorkspaceSwitcherProps) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const [choices, setChoices] = useState<WorkspaceChoice[]>([]);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const rootRef = useRef<HTMLDivElement | null>(null);

  // Loaded once on mount: the control has to know whether it is a menu before
  // anybody clicks it, and the list is two identifiers per workspace.
  useEffect(() => {
    let cancelled = false;
    listWorkspaceChoices()
      .then((loaded) => {
        if (!cancelled) setChoices(loaded);
      })
      .catch((err) => {
        if (!cancelled) setError(errorMessage(err));
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (!open) return;
    const onPointer = (event: MouseEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) setOpen(false);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", onPointer);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onPointer);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const choose = useCallback(
    async (choice: WorkspaceChoice) => {
      if (choice.active || busy) {
        setOpen(false);
        return;
      }
      setBusy(choice.id);
      setError(null);
      try {
        // The backend restarts the app into the chosen workspace, so nothing
        // after this resolves matters except reporting a refusal.
        if (choice.kind === "server") {
          await switchServerWorkspace(choice.id);
        } else {
          await switchWorkspace(choice.id);
        }
      } catch (err) {
        setError(errorMessage(err));
        setBusy(null);
      }
    },
    [busy],
  );

  if (choices.length < 2) {
    return <span className="profile-trigger-workspace">{currentName}</span>;
  }

  return (
    <div className="workspace-switcher" ref={rootRef}>
      <button
        type="button"
        className="workspace-switcher-trigger"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={t("switcher.aria")}
        disabled={disabled || busy !== null}
        onClick={() => setOpen((value) => !value)}
      >
        <span className="profile-trigger-workspace">{currentName}</span>
        <svg
          className="profile-trigger-chevron"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.8"
          aria-hidden="true"
        >
          <path d="m6 9 6 6 6-6" />
        </svg>
      </button>
      {open ? (
        <div className="profile-menu workspace-switcher-menu" role="menu">
          <div className="profile-menu-head">
            <span className="profile-menu-name">{t("switcher.title")}</span>
            <span className="profile-menu-workspace">
              {serverMode ? t("switcher.server", { server: currentName }) : t("switcher.local")}
            </span>
          </div>
          <div className="profile-menu-separator" role="separator" />
          {choices.map((choice) => (
            <button
              key={`${choice.kind}-${choice.id}`}
              type="button"
              role="menuitem"
              className={`profile-menu-item${choice.active ? " is-active" : ""}`}
              disabled={busy !== null}
              onClick={() => void choose(choice)}
            >
              <span className="profile-menu-label">{choice.name}</span>
              <span className="settings-meta-inline">
                {busy === choice.id
                  ? t("switcher.restarting")
                  : choice.active
                    ? t("switcher.current")
                    : (choice.role ?? "")}
              </span>
            </button>
          ))}
          {error ? (
            <p className="dialog-error" role="alert">
              {t("switcher.failed", { error })}
            </p>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
