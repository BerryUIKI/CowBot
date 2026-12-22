//! Presentation helpers shared by the desktop shell and its extracted views
//! (ADR-0095): sender labels, previews, sorting, and small glyph parts.

import type {
  AgentProfile,
  Channel,
  ChannelMessage,
  ClientSession,
  RouteSource,
  Task,
} from "./types";
import { t as translate } from "./i18n/catalog";

export type View = "chat" | "tasks" | "board" | "settings";
export interface PendingReply {
  channelId: string;
  messageId: string;
  agents: AgentProfile[];
}

export interface MenuState {
  kind: "agent" | "channel" | "conversation" | "task";
  channel: Channel;
  agent: AgentProfile | null;
  task: Task | null;
  x: number;
  y: number;
}

export type DialogState =
  | { kind: "rename-channel"; channel: Channel }
  | { kind: "delete-channel"; channel: Channel }
  | { kind: "clear-history"; channel: Channel; agent: AgentProfile }
  | { kind: "edit-agent"; agent: AgentProfile }
  | null;


export const broadcastNames = ["team", "all", "everyone", "here"];

export function senderName(message: ChannelMessage, session: ClientSession | null): string {
  const sender = message.sender;
  if (sender.type === "System") return translate("app.sender.system");
  if (sender.type === "User") {
    return session && sender.id === session.user.id
      ? translate("app.sender.you")
      : translate("app.sender.teammate");
  }
  return translate("app.sender.agent", { id: sender.id.slice(0, 8) });
}

export function senderLabel(
  message: ChannelMessage,
  session: ClientSession | null,
  agents: AgentProfile[],
): string {
  const sender = message.sender;
  if (sender.type === "Agent") {
    return agents.find((agent) => agent.id === sender.id)?.name ?? senderName(message, session);
  }
  return senderName(message, session);
}

/// The picture beside a bubble, when the sender is an agent that has one.
///
/// A human's message is the reader's own, and a channel glyph has no agent row
/// to read, so only an agent sender resolves to anything.
export function senderAvatar(
  sender: ChannelMessage["sender"],
  agents: AgentProfile[],
): string | undefined {
  if (sender.type !== "Agent") return undefined;
  return agents.find((agent) => agent.id === sender.id)?.avatar;
}

export function agentName(agents: AgentProfile[], id: string | null): string {
  if (!id) return translate("app.agent.unassigned");
  return (
    agents.find((agent) => agent.id === id)?.name ??
    translate("app.agent.fallback", { id: id.slice(0, 8) })
  );
}

/** Localized label for the persisted source of a routing decision. */
export function routeSourceLabel(source: RouteSource): string {
  switch (source) {
    case "mention":
      return translate("app.route.sourceMention");
    case "router":
      return translate("app.route.sourceRouting");
    case "rotation":
      return translate("app.route.sourceRotation");
    case "default":
      return translate("app.route.sourceDefault");
    case "silent":
      return translate("app.route.sourceSilent");
    case "unmatched":
      return translate("app.route.sourceUnmatched");
    default:
      return source;
  }
}

/** Compact plain text for sidebar previews; strips Markdown and HTML. */
export function plainTextPreview(content: string): string {
  return content
    .replace(/```[\s\S]*?```/g, translate("app.previewCode"))
    .replace(/`([^`]*)`/g, "$1")
    .replace(/!\[[^\]]*\]\([^)]*\)/g, "")
    .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/<[^>]+>/g, " ")
    .replace(/[*_~#>]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

/** Preview of the branch a worktree task will create. */
export function worktreeBranchPreview(description: string): string {
  let slug = "";
  let pendingDash = false;
  for (const character of description.toLowerCase()) {
    if (/[a-z0-9]/.test(character)) {
      if (pendingDash && slug) slug += "-";
      pendingDash = false;
      slug += character;
      if (slug.length >= 32) break;
    } else if (slug) {
      pendingDash = true;
    }
  }
  const trimmed = slug.replace(/-+$/, "") || "task";
  return `cowbot/${trimmed}-xxxx`;
}

export function mentionedNames(content: string): string[] {
  const names: string[] = [];
  for (const match of content.matchAll(/(^|[^\w@])@([\p{L}\p{N}_-]+)/gu)) {
    const name = match[2];
    if (!names.some((existing) => existing.toLowerCase() === name.toLowerCase())) {
      names.push(name);
    }
  }
  return names;
}

/** Agents a group-channel message addresses, mirroring the backend resolver. */
export function addressedAgents(content: string, agents: AgentProfile[]): AgentProfile[] {
  const names = mentionedNames(content);
  const addressed: AgentProfile[] = [];
  const add = (agent: AgentProfile) => {
    if (!addressed.some((existing) => existing.name === agent.name)) {
      addressed.push(agent);
    }
  };

  for (const name of names) {
    if (broadcastNames.includes(name.toLowerCase())) {
      agents.forEach(add);
      continue;
    }
    const matched = agents.find(
      (agent) =>
        agent.name.toLowerCase() === name.toLowerCase() ||
        agent.id.toLowerCase() === name.toLowerCase(),
    );
    if (matched) add(matched);
  }
  return addressed;
}

export function previewTime(message: ChannelMessage | null | undefined): string {
  return message?.created_at ?? "";
}

export function byRecentActivity(
  left: { channel: Channel; agent?: AgentProfile; name?: string },
  right: { channel: Channel; agent?: AgentProfile; name?: string },
  previews: Record<string, ChannelMessage | null>,
): number {
  if (left.channel.pinned !== right.channel.pinned) {
    return left.channel.pinned ? -1 : 1;
  }
  const leftTime = previewTime(previews[left.channel.id]);
  const rightTime = previewTime(previews[right.channel.id]);
  if (leftTime !== rightTime) return leftTime < rightTime ? 1 : -1;
  const leftName = left.agent?.name ?? left.name ?? left.channel.name;
  const rightName = right.agent?.name ?? right.name ?? right.channel.name;
  return leftName.localeCompare(rightName);
}

export function PinMark() {
  return (
    <svg
      className="pin-mark"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      aria-hidden="true"
    >
      <path d="M12 16v5" />
      <path d="M8 3h8l-1 6 3 3H6l3-3-1-6z" />
    </svg>
  );
}
