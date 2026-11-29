import Avatar from "./Avatar";
import { t } from "./i18n/catalog";

interface GroupAvatarProps {
  names: string[];
  /** The matching `data:` URLs, aligned with `names`; empty entries fall back. */
  sources?: string[];
  size?: "small" | "medium" | "large";
}

/**
 * Overlapping participant avatars for a group conversation.
 *
 * Falls back to a channel avatar when the participant list is unknown, and to
 * a single agent avatar when only one participant is known.
 *
 * `sources` is positional: `sources[index]` is `names[index]`'s picture. It is
 * optional so a caller that only has names still renders.
 */
export default function GroupAvatar({ names, sources = [], size = "medium" }: GroupAvatarProps) {
  if (names.length === 0) {
    return <Avatar name={t("app.chat.group")} kind="channel" size={size} />;
  }
  if (names.length === 1) {
    return <Avatar name={names[0]} kind="agent" size={size} src={sources[0]} />;
  }
  const shown = names.slice(0, 3);
  return (
    <span className={`group-avatar group-avatar-${size}`} aria-hidden="true">
      {shown.map((name, index) => (
        <span className="group-avatar-item" key={name}>
          <Avatar name={name} kind="agent" size="small" src={sources[index]} />
        </span>
      ))}
      {names.length > shown.length ? (
        <span className="group-avatar-more">+{names.length - shown.length}</span>
      ) : null}
    </span>
  );
}
