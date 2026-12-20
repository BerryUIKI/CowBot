import { useT } from "./i18n";
import type { TranslationKey } from "./i18n/catalog";
import { formatDateTime } from "./format";
import SessionStatusGlyph from "./SessionStatus";
import type { Channel, SessionStatus, SessionStatusView } from "./types";

export interface BoardSessionRow {
  channel: Channel;
  name: string;
  view: SessionStatusView;
}

interface SessionBoardProps {
  rows: BoardSessionRow[];
  now: number;
  onOpenChannel: (channelId: string) => void;
  onRefresh: () => void;
  onMarkRead: (channelId: string) => void;
  onMarkUnread: (channelId: string) => void;
}

const BOARD_COLUMNS: { status: SessionStatus; labelKey: TranslationKey }[] = [
  { status: "needs_you", labelKey: "sessionStatus.boardNeedsYou" },
  { status: "working", labelKey: "sessionStatus.boardWorking" },
  { status: "done", labelKey: "sessionStatus.boardDone" },
  { status: "idle", labelKey: "sessionStatus.boardIdle" },
];

/**
 * A small board view of every sidebar session grouped by its derived status
 * (ADR-0093).
 *
 * The board reuses the same `SessionStatusView` the sidebar glyphs read, so the
 * two surfaces never disagree. Needs you, working, done, and idle columns keep
 * the order in which a person acts; blocked sessions sit under done because a
 * failure is a finished attempt that needs a look rather than a new action.
 */
export default function SessionBoard({
  rows,
  now,
  onOpenChannel,
  onRefresh,
  onMarkRead,
  onMarkUnread,
}: SessionBoardProps) {
  const t = useT();
  const byStatus = new Map<SessionStatus, BoardSessionRow[]>();
  for (const status of [...BOARD_COLUMNS.map((column) => column.status), "blocked" as const]) {
    byStatus.set(status, []);
  }
  for (const row of rows) {
    byStatus.get(row.view.status)?.push(row);
  }
  const blocked = byStatus.get("blocked") ?? [];

  return (
    <div className="board-view">
      <header className="view-header board-header">
        <div>
          <h2 className="view-title">{t("sessionStatus.boardTitle")}</h2>
          <p className="view-subtitle">{t("sessionStatus.boardSubtitle")}</p>
        </div>
        <div className="board-actions">
          <span className="muted board-updated">
            {t("sessionStatus.boardUpdated", {
              time: formatDateTime(new Date(now).toISOString()),
            })}
          </span>
          <button type="button" className="ghost-button" onClick={onRefresh}>
            {t("sessionStatus.boardRefresh")}
          </button>
        </div>
      </header>

      <div className="board-columns">
        {BOARD_COLUMNS.map((column) => {
          const entries = byStatus.get(column.status) ?? [];
          const extra = column.status === "done" ? blocked : [];
          return (
            <section
              key={column.status}
              className={`board-column board-column-${column.status}`}
              aria-label={t(column.labelKey)}
            >
              <header className="board-column-head">
                <SessionStatusGlyph status={column.status} showLabel />
                <span className="board-column-count">{entries.length}</span>
              </header>
              {entries.length === 0 && extra.length === 0 ? (
                <p className="board-empty">{t("sessionStatus.boardEmpty")}</p>
              ) : (
                <ul className="board-cards">
                  {entries.map((row) => (
                    <li key={row.channel.id}>
                      <BoardCard
                        row={row}
                        onOpen={() => onOpenChannel(row.channel.id)}
                        onMarkRead={() => onMarkRead(row.channel.id)}
                        onMarkUnread={() => onMarkUnread(row.channel.id)}
                      />
                    </li>
                  ))}
                  {extra.map((row) => (
                    <li key={row.channel.id}>
                      <BoardCard
                        row={row}
                        onOpen={() => onOpenChannel(row.channel.id)}
                        onMarkRead={() => onMarkRead(row.channel.id)}
                        onMarkUnread={() => onMarkUnread(row.channel.id)}
                      />
                    </li>
                  ))}
                </ul>
              )}
              {column.status === "done" ? (
                <p className="board-footnote">
                  {t("sessionStatus.boardDoneHint")}
                </p>
              ) : null}
            </section>
          );
        })}
      </div>
    </div>
  );
}

interface BoardCardProps {
  row: BoardSessionRow;
  onOpen: () => void;
  onMarkRead: () => void;
  onMarkUnread: () => void;
}

function BoardCard({
  row,
  onOpen,
  onMarkRead,
  onMarkUnread,
}: BoardCardProps) {
  const t = useT();
  return (
    <article
      className={`board-card${row.view.unread ? " is-unread" : ""}${
        row.view.muted ? " is-muted" : ""
      }`}
    >
      <button type="button" className="board-card-open" onClick={onOpen}>
        <span className="board-card-title">{row.name}</span>
        <SessionStatusGlyph status={row.view.status} />
      </button>
      <div className="board-card-foot">
        <span className="board-card-time">
          {formatDateTime(row.view.updated_at)}
        </span>
        {row.view.unread ? (
          <button type="button" className="text-button" onClick={onMarkRead}>
            {t("app.menu.markRead")}
          </button>
        ) : (
          <button type="button" className="text-button" onClick={onMarkUnread}>
            {t("app.menu.markUnread")}
          </button>
        )}
      </div>
    </article>
  );
}
