//! The sidebar shell: search, chat list, conversation list, and account row.
//! Extracted from App.tsx without changing its markup or behavior (ADR-0095).

import Avatar from "./Avatar";
import BotTag from "./BotTag";
import BackgroundTaskCard from "./BackgroundTaskCard";
import GroupAvatar from "./GroupAvatar";
import { settingsSections } from "./SettingsView";
import UpdateBanner from "./UpdateBanner";
import SessionStatusGlyph from "./SessionStatus";
import ProfileMenu from "./ProfileMenu";
import { formatListTime } from "./format";
import { PinMark } from "./appHelpers";

import type { AppSidebarShell } from "./appShell";

export default function AppSidebar({ shell }: { shell: AppSidebarShell }) {
  const {
    activeOverviewByChannel,
    agents,
    availableProjects,
    busy,
    channelName,
    channelNameRef,
    channelTopic,
    chatRows,
    conversationDefaultResponder,
    conversationIds,
    conversationRouter,
    conversationRows,
    conversationSummaries,
    conversationTitle,
    conversationWorktreeProject,
    creatingChannel,
    creatingConversation,
    handleCreateChannel,
    handleCreateConversation,
    handleQuit,
    localRuntime,
    moveConversationParticipant,
    normalizedQuery,
    onboardingOpen,
    openBoard,
    openChannel,
    openExternal,
    openMenu,
    openMenuFromButton,
    openMenuFromKey,
    openNewChannel,
    openNewConversation,
    openTask,
    overviewNow,
    pendingReply,
    previewSnippet,
    previews,
    profileMenuOpen,
    query,
    runningTasks,
    selectedId,
    session,
    sessionStatuses,
    setChannelName,
    setChannelTopic,
    setConversationDefaultResponder,
    setConversationRouter,
    setConversationTitle,
    setConversationWorktreeProject,
    setConversationsOpen,
    setCreatingChannel,
    setCreatingConversation,
    setLanguageOpen,
    setProfileMenuOpen,
    setProfileOpen,
    setQuery,
    setSettingsSection,
    setSwitcherOpen,
    setView,
    settingsSection,
    showConversations,
    t,
    toggleConversationParticipant,
    unreadSessionCount,
    updater,
    view,
    visibleChats,
    visibleConversations,
  } = shell;

  return (
        <aside className="sidebar" inert={onboardingOpen}>

          {view !== "settings" ? (
            <div className="sidebar-tools">
            <label className="search-field">
              <svg
                className="search-icon"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.8"
                aria-hidden="true"
              >
                <circle cx="11" cy="11" r="6.5" />
                <path d="m16 16 4 4" />
              </svg>
              <input
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                placeholder={t("app.sidebar.searchPlaceholder")}
                aria-label={t("app.sidebar.searchPlaceholder")}
              />
            </label>
            <button
              type="button"
              className={`icon-button sidebar-board-button${view === "board" ? " is-active" : ""}`}
              title={t("sessionStatus.boardOpen")}
              aria-label={t("sessionStatus.boardOpen")}
              aria-pressed={view === "board"}
              onClick={openBoard}
            >
              <svg
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.7"
                aria-hidden="true"
              >
                <rect x="3" y="4" width="7" height="16" rx="1.5" />
                <rect x="14" y="4" width="7" height="10" rx="1.5" />
              </svg>
              {unreadSessionCount > 0 ? (
                <span className="inspector-trigger-count">{unreadSessionCount}</span>
              ) : null}
            </button>
            </div>
          ) : null}

          <div className="sidebar-scroll">
            {view !== "settings" ? (
              <>
                <section className="sidebar-section" aria-label={t("app.sidebar.chats")}>
                  <div className="nav-heading">
                    <span>{t("app.sidebar.chats")}</span>
                    <button type="button" className="text-button" onClick={openNewChannel}>
                      {t("app.sidebar.new")}
                    </button>
                  </div>
                  {chatRows.length === 0 ? (
                    <p className="nav-note">
                      {t("app.sidebar.noChats")}
                    </p>
                  ) : visibleChats.length === 0 ? (
                    <p className="nav-note">{t("app.sidebar.noChatMatches")}</p>
                  ) : (
                    <ul className="contact-list">
                      {visibleChats.map((row) => {
                        const preview = previews[row.channel.id] ?? null;
                        const isAgent = row.kind === "agent";
                        const name = isAgent ? row.agent.name : row.channel.name;
                        const rowStatus = sessionStatuses[row.channel.id] ?? null;
                        return (
                          <li key={row.channel.id} className="contact-item">
                            <button
                              type="button"
                              className="contact-row"
                              aria-current={row.channel.id === selectedId ? "page" : undefined}
                              onClick={() => openChannel(row.channel.id)}
                              onContextMenu={(event) =>
                                isAgent
                                  ? openMenu(event, "agent", row.channel, row.agent)
                                  : openMenu(event, "channel", row.channel)
                              }
                              onKeyDown={(event) =>
                                isAgent
                                  ? openMenuFromKey(event, "agent", row.channel, row.agent)
                                  : openMenuFromKey(event, "channel", row.channel)
                              }
                            >
                              <Avatar
                                name={name}
                                kind={isAgent ? "agent" : "channel"}
                                src={isAgent ? row.agent.avatar : undefined}
                              />
                              <span className="contact-text">
                                <span className="contact-top">
                                  <span className="contact-name">
                                    {row.channel.pinned ? <PinMark /> : null}
                                    {name}
                                    {isAgent ? <BotTag /> : null}
                                    {rowStatus ? (
                                      <SessionStatusGlyph status={rowStatus.status} />
                                    ) : null}
                                    {rowStatus?.unread ? (
                                      <span
                                        className="session-unread-bell"
                                        aria-label={t("sessionStatus.unreadAria", { name })}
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
                                    {rowStatus?.muted ? (
                                      <span
                                        className="session-muted-mark"
                                        aria-label={t("sessionStatus.mutedAria", { name })}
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
                                  </span>
                                  <time className="contact-time">
                                    {preview ? formatListTime(preview.created_at) : ""}
                                  </time>
                                </span>
                                <span className="contact-snippet">
                                  {preview
                                    ? previewSnippet(preview, row.channel)
                                    : isAgent
                                      ? row.agent.role
                                      : row.channel.topic || t("app.sidebar.noMessages")}
                                </span>
                              </span>
                            </button>
                            <button
                              type="button"
                              className="contact-more"
                              title={isAgent ? t("app.sidebar.conversationActions") : t("app.sidebar.channelActions")}
                              aria-label={t("app.sidebar.actionsFor", { name })}
                              onClick={(event) =>
                                isAgent
                                  ? openMenuFromButton(event, "agent", row.channel, row.agent)
                                  : openMenuFromButton(event, "channel", row.channel)
                              }
                            >
                              ⋯
                            </button>
                            {!isAgent &&
                            (activeOverviewByChannel.get(row.channel.id) ?? []).length > 0 ? (
                              <div className="background-cards">
                                {(activeOverviewByChannel.get(row.channel.id) ?? []).map(
                                  (entry) => (
                                    <BackgroundTaskCard
                                      key={entry.run_id}
                                      entry={entry}
                                      now={overviewNow}
                                      onOpen={() => openTask(entry.run_id)}
                                    />
                                  ),
                                )}
                              </div>
                            ) : null}
                          </li>
                        );
                      })}
                    </ul>
                  )}

                  {creatingChannel ? (
                    <form className="new-channel" onSubmit={handleCreateChannel}>
                      <label className="field">
                        <span>{t("app.sidebar.name")}</span>
                        <input
                          ref={channelNameRef}
                          value={channelName}
                          onChange={(event) => setChannelName(event.target.value)}
                          placeholder={t("app.sidebar.namePlaceholder")}
                          autoComplete="off"
                        />
                      </label>
                      <label className="field">
                        <span>{t("app.sidebar.topic")}</span>
                        <input
                          value={channelTopic}
                          onChange={(event) => setChannelTopic(event.target.value)}
                          placeholder={t("app.sidebar.topicPlaceholder")}
                          autoComplete="off"
                        />
                      </label>
                      <div className="form-actions">
                        <button
                          type="submit"
                          className="primary-button"
                          disabled={!channelName.trim()}
                        >
                          {t("app.sidebar.createChannel")}
                        </button>
                        <button
                          type="button"
                          className="ghost-button"
                          onClick={() => setCreatingChannel(false)}
                        >
                          {t("app.dialog.cancel")}
                        </button>
                      </div>
                    </form>
                  ) : (
                    <button
                      type="button"
                      className="new-channel-button"
                      onClick={openNewChannel}
                    >
                      <span aria-hidden="true">+</span> {t("app.sidebar.newChannel")}
                    </button>
                  )}
                </section>

                <section className="sidebar-section" aria-label={t("app.sidebar.conversations")}>
                  <div className="nav-heading">
                    <button
                      type="button"
                      className="nav-disclosure"
                      aria-expanded={showConversations}
                      aria-controls="sidebar-conversations"
                      onClick={() => setConversationsOpen((open) => !open)}
                    >
                      <span
                        className={`disclosure-mark${showConversations ? " is-open" : ""}`}
                        aria-hidden="true"
                      >
                        ▸
                      </span>
                      <span>{t("app.sidebar.conversations")}</span>
                      {conversationRows.length > 0 ? (
                        <span className="nav-count-soft">{conversationRows.length}</span>
                      ) : null}
                    </button>
                    <button
                      type="button"
                      className="text-button"
                      onClick={openNewConversation}
                      disabled={agents.length === 0}
                    >
                      {t("app.sidebar.new")}
                    </button>
                  </div>
                  <div id="sidebar-conversations" hidden={!showConversations}>
                  {visibleConversations.length > 0 ? (
                    <ul className="contact-list">
                      {visibleConversations.map(({ channel }) => {
                        const preview = previews[channel.id] ?? null;
                        const rowStatus = sessionStatuses[channel.id] ?? null;
                        return (
                          <li key={channel.id} className="contact-item">
                            <button
                              type="button"
                              className="contact-row"
                              aria-current={channel.id === selectedId ? "page" : undefined}
                              onClick={() => openChannel(channel.id)}
                              onContextMenu={(event) =>
                                openMenu(event, "conversation", channel)
                              }
                              onKeyDown={(event) =>
                                openMenuFromKey(event, "conversation", channel)
                              }
                            >
                              <GroupAvatar
                                names={(conversationSummaries[channel.id]?.participants ?? []).map(
                                  (participant) => participant.name,
                                )}
                                sources={(conversationSummaries[channel.id]?.participants ?? []).map(
                                  (participant) => participant.avatar,
                                )}
                              />
                              <span className="contact-text">
                                <span className="contact-top">
                                  <span className="contact-name">
                                    {channel.pinned ? <PinMark /> : null}
                                    {channel.name}
                                    {rowStatus ? (
                                      <SessionStatusGlyph status={rowStatus.status} />
                                    ) : null}
                                    {rowStatus?.unread ? (
                                      <span
                                        className="session-unread-bell"
                                        aria-label={t("sessionStatus.unreadAria", {
                                          name: channel.name,
                                        })}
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
                                    {rowStatus?.muted ? (
                                      <span
                                        className="session-muted-mark"
                                        aria-label={t("sessionStatus.mutedAria", {
                                          name: channel.name,
                                        })}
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
                                  </span>
                                  <time className="contact-time">
                                    {preview ? formatListTime(preview.created_at) : ""}
                                  </time>
                                </span>
                                <span className="contact-snippet">
                                  {preview
                                    ? previewSnippet(preview, channel)
                                    : channel.topic || t("app.sidebar.newConversation")}
                                </span>
                              </span>
                            </button>
                            <button
                              type="button"
                              className="contact-more"
                              title={t("app.sidebar.conversationActions")}
                              aria-label={t("app.sidebar.actionsFor", {
                                name: channel.name,
                              })}
                              onClick={(event) =>
                                openMenuFromButton(event, "conversation", channel)
                              }
                            >
                              ⋯
                            </button>
                            {(activeOverviewByChannel.get(channel.id) ?? []).length > 0 ? (
                              <div className="background-cards">
                                {(activeOverviewByChannel.get(channel.id) ?? []).map(
                                  (entry) => (
                                    <BackgroundTaskCard
                                      key={entry.run_id}
                                      entry={entry}
                                      now={overviewNow}
                                      onOpen={() => openTask(entry.run_id)}
                                    />
                                  ),
                                )}
                              </div>
                            ) : null}
                          </li>
                        );
                      })}
                    </ul>
                  ) : normalizedQuery && conversationRows.length > 0 ? (
                    <p className="nav-note">{t("app.sidebar.noConversationMatches")}</p>
                  ) : null}

                  {creatingConversation ? (
                    <form className="new-channel" onSubmit={handleCreateConversation}>
                      <label className="field">
                        <span>{t("app.sidebar.title")}</span>
                        <input
                          value={conversationTitle}
                          onChange={(event) => setConversationTitle(event.target.value)}
                          placeholder={t("app.sidebar.titlePlaceholder")}
                          autoComplete="off"
                        />
                      </label>
                      <fieldset className="participant-picker">
                        <legend>
                          {t("app.sidebar.participants")} <span>{conversationIds.length}/8</span>
                        </legend>
                        <ul>
                          {agents.map((agent) => {
                            const order = conversationIds.indexOf(agent.id);
                            const selected = order >= 0;
                            return (
                              <li key={agent.id}>
                                <button
                                  type="button"
                                  className={`participant-option${
                                    selected ? " is-selected" : ""
                                  }`}
                                  aria-pressed={selected}
                                  disabled={!selected && conversationIds.length >= 8}
                                  onClick={() =>
                                    toggleConversationParticipant(agent.id)
                                  }
                                >
                                  <Avatar
                                    name={agent.name}
                                    kind="agent"
                                    size="small"
                                    src={agent.avatar}
                                  />
                                  <span className="participant-name">
                                    {agent.name}
                                    <BotTag />
                                  </span>
                                  {selected ? (
                                    <span className="participant-order">
                                      {order + 1}
                                    </span>
                                  ) : (
                                    <span className="participant-add">+</span>
                                  )}
                                </button>
                                {selected ? (
                                  <span className="participant-move">
                                    <button
                                      type="button"
                                      aria-label={t("app.sidebar.moveEarlier", {
                                        name: agent.name,
                                      })}
                                      disabled={order === 0}
                                      onClick={() =>
                                        moveConversationParticipant(agent.id, -1)
                                      }
                                    >
                                      ↑
                                    </button>
                                    <button
                                      type="button"
                                      aria-label={t("app.sidebar.moveLater", {
                                        name: agent.name,
                                      })}
                                      disabled={
                                        order === conversationIds.length - 1
                                      }
                                      onClick={() =>
                                        moveConversationParticipant(agent.id, 1)
                                      }
                                    >
                                      ↓
                                    </button>
                                  </span>
                                ) : null}
                              </li>
                            );
                          })}
                        </ul>
                      </fieldset>
                      {localRuntime && availableProjects.length > 0 ? (
                        <label className="field">
                          <span>{t("app.sidebar.worktree")}</span>
                          <select
                            value={conversationWorktreeProject}
                            onChange={(event) =>
                              setConversationWorktreeProject(event.target.value)
                            }
                          >
                            <option value="">{t("app.sidebar.worktreeNone")}</option>
                            {availableProjects.map((project) => (
                              <option key={project.id} value={project.id}>
                                {project.name}
                              </option>
                            ))}
                          </select>
                        </label>
                      ) : null}
                      {conversationIds.length > 1 ? (
                        <>
                          <label className="field">
                            <span>{t("app.sidebar.defaultResponder")}</span>
                            <select
                              value={conversationDefaultResponder}
                              onChange={(event) =>
                                setConversationDefaultResponder(event.target.value)
                              }
                            >
                              {conversationIds.map((id) => {
                                const agent = agents.find(
                                  (candidate) => candidate.id === id,
                                );
                                return agent ? (
                                  <option key={id} value={id}>
                                    {agent.name}
                                  </option>
                                ) : null;
                              })}
                            </select>
                          </label>
                          <label className="context-toggle">
                            <input
                              type="checkbox"
                              checked={conversationRouter}
                              onChange={(event) =>
                                setConversationRouter(event.target.checked)
                              }
                            />
                            <span>{t("app.sidebar.routeUnaddressed")}</span>
                          </label>
                        </>
                      ) : null}
                      <div className="form-actions">
                        <button
                          type="submit"
                          className="primary-button"
                          disabled={
                            busy === "create-conversation" ||
                            conversationIds.length === 0
                          }
                        >
                          {busy === "create-conversation"
                            ? t("app.sidebar.creating")
                            : t("app.sidebar.create")}
                        </button>
                        <button
                          type="button"
                          className="ghost-button"
                          onClick={() => setCreatingConversation(false)}
                        >
                          {t("app.dialog.cancel")}
                        </button>
                      </div>
                    </form>
                  ) : (
                    <button
                      type="button"
                      className="new-channel-button"
                      onClick={openNewConversation}
                      disabled={agents.length === 0}
                    >
                      <span aria-hidden="true">+</span> {t("app.sidebar.newConversation")}
                    </button>
                  )}
                  </div>
                </section>



              </>
            ) : (
              <section className="sidebar-section" aria-label={t("app.sidebar.settingsSections")}>
                <div className="nav-heading">
                  <button
                    type="button"
                    className="nav-back"
                    onClick={() => setView("chat")}
                  >
                    <svg
                      viewBox="0 0 24 24"
                      fill="none"
                      stroke="currentColor"
                      strokeWidth="1.8"
                      aria-hidden="true"
                    >
                      <path d="M15 18l-6-6 6-6" />
                    </svg>
                    {t("app.sidebar.backToChat")}
                  </button>
                </div>
                <ul className="contact-list">
                  {settingsSections.map((item) => (
                    <li key={item.id}>
                      <button
                        type="button"
                        className="contact-row"
                        aria-current={
                          settingsSection === item.id ? "page" : undefined
                        }
                        onClick={() => setSettingsSection(item.id)}
                      >
                        <span className="contact-text">
                          <span className="contact-top">
                            <span className="contact-name">{t(item.labelKey)}</span>
                          </span>
                        </span>
                      </button>
                    </li>
                  ))}
                </ul>
              </section>
            )}
          </div>

          <div className="sidebar-footer">
            <UpdateBanner
              updater={updater}
              tasksRunning={runningTasks.size > 0 || pendingReply !== null}
            />
            <div className="profile">
              <button
                type="button"
                className="profile-trigger"
                aria-haspopup="menu"
                aria-expanded={profileMenuOpen}
                aria-label={t("profile.openMenu")}
                onClick={() => setProfileMenuOpen((open) => !open)}
              >
                <Avatar
                  name={session?.user.name ?? t("app.sender.you")}
                  kind="user"
                  size="small"
                  src={session?.user.avatar}
                />
                <span className="profile-trigger-text">
                  <span className="profile-trigger-name">
                    {session?.user.name ?? t("app.sender.you")}
                  </span>
                  <span className="profile-trigger-workspace">
                    {session?.workspace.name ?? t("app.sidebar.localWorkspace")}
                  </span>
                </span>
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
              <button
                type="button"
                className={`icon-button profile-settings${
                  view === "settings" ? " is-active" : ""
                }`}
                title={t("app.sidebar.settings")}
                aria-label={t("app.sidebar.settings")}
                aria-current={view === "settings" ? "page" : undefined}
                onClick={() => setView("settings")}
              >
                <svg
                  viewBox="0 0 24 24"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="1.6"
                  aria-hidden="true"
                >
                  <circle cx="12" cy="12" r="3" />
                  <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
                </svg>
              </button>
              {profileMenuOpen ? (
                <ProfileMenu
                  userName={session?.user.name ?? t("app.sender.you")}
                  workspaceName={
                    session?.workspace.name ?? t("app.sidebar.localWorkspace")
                  }
                  serverMode={!localRuntime}
                  onClose={() => setProfileMenuOpen(false)}
                  onProfile={() => setProfileOpen(true)}
                  onSwitchProfile={() => setSwitcherOpen(true)}
                  onSettings={() => setView("settings")}
                  onLanguage={() => setLanguageOpen(true)}
                  onModels={() => {
                    setSettingsSection("model");
                    setView("settings");
                  }}
                  onWorkspace={() => {
                    setSettingsSection("workspace");
                    setView("settings");
                  }}
                  onChangelog={() =>
                    openExternal("https://github.com/BerryUIKI/CowBot/releases")
                  }
                  onLearnMore={() =>
                    openExternal("https://github.com/BerryUIKI/CowBot")
                  }
                  onQuit={handleQuit}
                />
              ) : null}
            </div>
          </div>
        </aside>
  );
}
