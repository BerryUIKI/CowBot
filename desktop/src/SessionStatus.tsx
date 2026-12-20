import { useT } from "./i18n";
import { t as translate } from "./i18n/catalog";
import type { TranslationKey } from "./i18n/catalog";
import type { SessionStatus, SessionStatusView } from "./types";

/**
 * One derived session status's glyph and label (ADR-0093).
 *
 * Only `needs_you` is tinted: colour means "look here", not decoration. Every
 * other status is drawn in the muted foreground so a scan of the sidebar stops
 * at the one row that asks for an action.
 */
export const sessionStatusLabels: Record<SessionStatus, TranslationKey> = {
  working: "sessionStatus.working",
  needs_you: "sessionStatus.needsYou",
  done: "sessionStatus.done",
  blocked: "sessionStatus.blocked",
  idle: "sessionStatus.idle",
};

export function sessionStatusLabel(status: SessionStatus): string {
  return translate(sessionStatusLabels[status]);
}

interface SessionStatusGlyphProps {
  status: SessionStatus;
  /** Show the visible label next to the glyph; defaults to glyph only. */
  showLabel?: boolean;
  className?: string;
}

/**
 * A small dot with a distinct shape for each derived status, plus an optional
 * label. The dot keeps meaning without colour: working pulses, needs-you is a
 * ring, done is a check tick, blocked is a square, idle is hollow.
 */
export default function SessionStatusGlyph({
  status,
  showLabel = false,
  className,
}: SessionStatusGlyphProps) {
  const t = useT();
  const label = t(sessionStatusLabels[status]);
  return (
    <span
      className={`session-glyph session-glyph-${status}${
        className ? ` ${className}` : ""
      }`}
      title={label}
      data-status={status}
    >
      <span
        className={`session-glyph-dot status-${status}`}
        aria-hidden="true"
      />
      {showLabel ? (
        <span className="session-glyph-label">{label}</span>
      ) : (
        <span className="sr-only">{label}</span>
      )}
    </span>
  );
}

interface SessionStatusHeaderProps {
  status: SessionStatusView | null;
  channelName: string;
}

/**
 * The status of the open session in the chat header, with the unread bell and
 * the mute switch beside it (ADR-0093).
 */
export function SessionStatusHeader({
  status,
  channelName,
}: SessionStatusHeaderProps) {
  const t = useT();
  if (!status) return null;
  const label = t(sessionStatusLabels[status.status]);
  return (
    <span
      className={`chat-session-status${
        status.status === "needs_you" ? " is-needs-you" : ""
      }${status.muted ? " is-muted" : ""}`}
    >
      <SessionStatusGlyph status={status.status} showLabel />
      {status.unread ? (
        <span
          className="session-unread-bell"
          aria-label={t("sessionStatus.unreadAria", { name: channelName })}
          title={t("sessionStatus.unread")}
        >
          <svg
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.8"
            aria-hidden="true"
          >
            <path d="M18 8a6 6 0 0 0-12 0c0 7-3 9-3 9h18s-3-2-3-9" />
            <path d="M13.7 21a2 2 0 0 1-3.4 0" />
          </svg>
        </span>
      ) : null}
      {status.muted ? (
        <span
          className="session-muted-mark"
          aria-label={t("sessionStatus.mutedAria", { name: channelName })}
          title={t("sessionStatus.muted")}
        >
          <svg
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.8"
            aria-hidden="true"
          >
            <path d="M11 5 6 9H2v6h4l5 4V5z" />
            <path d="m23 9-6 6" />
            <path d="m17 9 6 6" />
          </svg>
        </span>
      ) : null}
      <span className="sr-only">{label}</span>
    </span>
  );
}
