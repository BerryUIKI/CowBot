//! The chat view: header, timeline, background cards, and the composer.
//! Extracted from App.tsx without changing its markup or behavior (ADR-0095).

import { Fragment } from "react";
import ApprovalCard from "./ApprovalCard";
import AgentNamingPrompt from "./AgentNamingPrompt";
import ApprovalModeMenu from "./ApprovalModeMenu";
import Avatar from "./Avatar";
import BotTag from "./BotTag";
import GroupAvatar from "./GroupAvatar";
import ContextMeter from "./ContextMeter";
import RichText from "./RichText";
import OfflineModelNotice from "./OfflineModelNotice";
import SideAnswerPanel from "./SideAnswerPanel";
import SlashCommandMenu from "./SlashCommandMenu";
import CommandArgumentMenu from "./CommandArgumentMenu";
import { isCommandDraft, slashQuery } from "./command";
import { SessionStatusHeader } from "./SessionStatus";
import icon from "./assets/cowbot-icon.svg";
import { formatDayLabel, formatTime } from "./format";
import { senderAvatar, senderLabel } from "./appHelpers";

import type { AppChatShell } from "./appShell";

export default function AppChatView({ shell }: { shell: AppChatShell }) {
  const {
    acceptArgument,
    acceptCommand,
    acceptMention,
    activeArgumentIndex,
    activeCommandIndex,
    activeMentionIndex,
    agents,
    approvalDetails,
    argumentCandidates,
    availableProjects,
    busy,
    channelApproval,
    channelIsStreaming,
    channelMentionNames,
    channelStreams,
    clearContextForChannel,
    commandAsMessage,
    commandCandidates,
    commandCatalogue,
    commandHint,
    compactChannel,
    composerModelLabel,
    composerModelTitle,
    composerRef,
    composerTarget,
    contextBusy,
    contextOpenSignal,
    conversationContext,
    conversationFull,
    conversationParticipantAvatars,
    conversationParticipantNames,
    conversationParticipants,
    conversationScope,
    defaultResponderName,
    draft,
    endRef,
    handleComposerKeyDown,
    handleDecideApproval,
    inlineApprovalTool,
    inlineApprovals,
    inspectConversationContext,
    localRuntime,
    mentionCandidates,
    messages,
    modelMenu,
    namingAgent,
    offlineNoticeKey,
    openModelMenu,
    openNewChannel,
    openNewConversation,
    refreshAgents,
    refreshChannels,
    renderRouteLine,
    renderedMessages,
    selectedAgent,
    selectedChannel,
    selectedId,
    sendCommandDraft,
    sendMessage,
    sending,
    session,
    sessionStatuses,
    setArgumentDismissed,
    setArgumentIndex,
    setChannelApproval,
    setCommandAsMessage,
    setCommandDismissed,
    setCommandExpanded,
    setCommandHint,
    setCommandIndex,
    setContextVersion,
    setDraft,
    setOfflineNoticeDismissed,
    setRememberMessage,
    setSettingsSection,
    setSideAnswer,
    setView,
    showOfflineModelNotice,
    sideAnswer,
    sideQuestionBusy,
    startTaskForCurrentChannel,
    stopCurrentTurn,
    stopTurn,
    t,
    taskStream,
    tasks,
    threadRef,
    toolCallDetails,
    updateConversationOptions,
    updateConversationRouting,
    updateConversationSetting,
    updateDefaultResponder,
    waitingAgents,
  } = shell;

  return (
            selectedChannel ? (
              <>
                <header className="chat-header">
                  <div className="chat-identity">
                    {selectedChannel.kind === "conversation" &&
                    conversationParticipants.length > 1 ? (
                      <GroupAvatar
                        names={conversationParticipantNames}
                        sources={conversationParticipantAvatars}
                        size="large"
                      />
                    ) : (
                      <Avatar
                        name={selectedAgent?.name ?? selectedChannel.name}
                        kind={selectedAgent ? "agent" : "channel"}
                        size="large"
                        src={selectedAgent?.avatar}
                      />
                    )}
                    <div className="chat-heading">
                      <h2 className="chat-title">
                        {selectedChannel.kind === "conversation" ? (
                          selectedChannel.name
                        ) : selectedAgent ? (
                          <>
                            {selectedAgent.name}
                            <BotTag />
                          </>
                        ) : (
                          <>
                            <span className="channel-hash" aria-hidden="true">
                              #
                            </span>
                            {selectedChannel.name}
                          </>
                        )}
                      </h2>
                      <p className="chat-subtitle">
                        {selectedChannel.kind === "conversation"
                          ? conversationParticipants.length > 1
                            ? t(
                                conversationParticipants.length === 1
                                  ? "app.chat.participantSummaryOne"
                                  : "app.chat.participantSummaryOther",
                                {
                                  count: conversationParticipants.length,
                                  answering: defaultResponderName
                                    ? t("app.chat.answersUnaddressed", {
                                        name: defaultResponderName,
                                      })
                                    : t("app.chat.staysSilent"),
                                },
                              )
                            : selectedAgent
                              ? (
                                  <>
                                    {selectedAgent.name}
                                    <BotTag /> · {selectedAgent.role}
                                  </>
                                )
                              : t("app.chat.privateConversation")
                          : selectedAgent
                            ? selectedAgent.role
                            : selectedChannel.topic.trim() || t("app.chat.noTopic")}
                      </p>
                      {selectedChannel.kind === "conversation" &&
                      conversationParticipants.length > 1 ? (
                        <div
                          className="chat-participants"
                          aria-label={t("app.chat.participantsAria")}
                        >
                          {conversationParticipants.map((participant) => (
                            <span
                              key={participant.agent_id}
                              className="chat-participant-chip"
                            >
                              <Avatar
                                name={participant.agent_name}
                                kind="agent"
                                size="small"
                                src={
                                  agents.find(
                                    (agent) => agent.id === participant.agent_id,
                                  )?.avatar
                                }
                              />
                              {participant.agent_name}
                              <BotTag />
                              {participant.agent_id ===
                              conversationContext?.default_responder ? (
                                <span className="chip-default">
                                  {t("app.chat.defaultChip")}
                                </span>
                              ) : null}
                            </span>
                          ))}
                        </div>
                      ) : null}
                      {selectedChannel.kind === "channel" && channelMentionNames.length > 0 ? (
                        <p className="chat-members">
                          {t("app.chat.mention", {
                            names: channelMentionNames
                              .map((agent) => `@${agent.name}`)
                              .join(" · "),
                          })}
                        </p>
                      ) : null}
                    </div>
                  </div>
                  <div className="chat-actions">
                    <SessionStatusHeader
                      status={selectedId ? (sessionStatuses[selectedId] ?? null) : null}
                      channelName={selectedChannel.name}
                    />
                    <span className="chat-kind">
                      {selectedChannel.kind === "conversation"
                        ? conversationParticipants.length > 1
                          ? t("app.chat.group")
                          : t("app.chat.conversation")
                        : selectedAgent
                          ? t("app.chat.direct")
                          : ""}
                    </span>
                  </div>
                </header>

                <section
                  className="chat-thread"
                  ref={threadRef}
                  aria-label={t("app.chat.messagesAria", {
                    name: selectedChannel.name,
                  })}
                  key={selectedChannel.id}
                >
                  {messages.length === 0 ? (
                    <div className="chat-empty">
                      {selectedChannel.kind === "conversation" &&
                      conversationParticipants.length > 1 ? (
                        <GroupAvatar
                        names={conversationParticipantNames}
                        sources={conversationParticipantAvatars}
                        size="large"
                      />
                      ) : (
                        <Avatar
                          name={selectedAgent?.name ?? selectedChannel.name}
                          kind={selectedAgent ? "agent" : "channel"}
                          size="large"
                          src={selectedAgent?.avatar}
                        />
                      )}
                      <p className="empty-title">
                        {selectedChannel.kind === "conversation"
                          ? conversationParticipants.length > 1
                            ? t("app.chat.startGroup", {
                                names: conversationParticipantNames.join(", "),
                              })
                            : selectedAgent
                              ? t("app.chat.startConversation", {
                                  name: selectedAgent.name,
                                })
                              : t("app.chat.startAny")
                          : selectedAgent
                            ? t("app.chat.sayHello", { name: selectedAgent.name })
                            : t("app.chat.noMessagesYet")}
                      </p>
                      <p>
                        {selectedChannel.kind === "conversation"
                          ? conversationParticipants.length > 1
                            ? defaultResponderName
                              ? t("app.chat.groupHintWithDefault", {
                                  name: defaultResponderName,
                                })
                              : t("app.chat.groupHintSilent")
                            : t("app.chat.singleHint")
                          : selectedAgent
                            ? t("app.chat.agentHint")
                            : t("app.chat.channelHint", {
                                name: selectedChannel.name,
                              })}
                      </p>
                      {namingAgent ? (
                        <AgentNamingPrompt
                          agent={namingAgent}
                          workspaceId={session?.workspace.id ?? ""}
                          onNamed={async () => {
                            await refreshAgents();
                            await refreshChannels();
                          }}
                        />
                      ) : null}
                    </div>
                  ) : (
                    <ol className="chat-messages">
                      {renderedMessages.map(({ message, separator }) => (
                        <Fragment key={message.id}>
                          {separator ? (
                            <li className="chat-day">
                              {formatDayLabel(message.created_at)}
                            </li>
                          ) : null}
                          {message.sender.type === "System" ? (
                            <li className="chat-system">{message.content}</li>
                          ) : (
                            <li
                              className={`chat-row ${
                                message.sender.type === "User"
                                  ? "chat-row-user"
                                  : "chat-row-agent"
                              }`}
                            >
                              {message.sender.type === "User" ? null : (
                                <Avatar
                                  name={senderLabel(message, session, agents)}
                                  kind="agent"
                                  size="small"
                                  src={senderAvatar(message.sender, agents)}
                                />
                              )}
                              <div className="chat-bubble-wrap">
                                {message.sender.type === "User" ? null : (
                                  <span className="chat-sender">
                                    {senderLabel(message, session, agents)}
                                    <BotTag />
                                  </span>
                                )}
                                <div
                                  className={`chat-bubble ${
                                    message.sender.type === "User"
                                      ? "chat-bubble-user"
                                      : "chat-bubble-agent"
                                  }`}
                                >
                                  <RichText content={message.content} />
                                </div>
                                <span className="chat-meta">
                                  <time dateTime={message.created_at}>
                                    {formatTime(message.created_at)}
                                  </time>
                                  {message.thread_id ? t("app.chat.inThread") : null}
                                  {message.sender.type === "User" &&
                                  selectedChannel.kind === "conversation" ? (
                                    <>
                                      {" · "}
                                      <button
                                        type="button"
                                        className="text-button chat-remember"
                                        onClick={() => setRememberMessage(message)}
                                      >
                                        {t("app.chat.remember")}
                                      </button>
                                    </>
                                  ) : null}
                                </span>
                              </div>
                            </li>
                          )}
                          {message.sender.type === "User" &&
                          selectedChannel.kind === "conversation"
                            ? renderRouteLine(message)
                            : null}
                        </Fragment>
                      ))}
                      {inlineApprovals.map((approval) => {
                        const task = tasks.find(
                          (candidate) => candidate.id === approval.task_id,
                        );
                        const agent = task?.assigned_agent
                          ? agents.find(
                              (candidate) => candidate.id === task.assigned_agent,
                            )
                          : undefined;
                        return (
                          <li
                            className="chat-approval-row"
                            key={`approval-${approval.id}`}
                          >
                            {agent ? (
                              <Avatar
                                name={agent.name}
                                kind="agent"
                                size="small"
                                src={agent.avatar}
                              />
                            ) : null}
                            <div className="chat-approval-body">
                              <span className="chat-sender">
                                {agent?.name ?? t("app.chat.approval")}
                                {agent ? <BotTag /> : null}
                              </span>
                              <ApprovalCard
                                approval={approval}
                                task={task}
                                call={toolCallDetails[approval.tool_call_id]}
                                risk={approvalDetails[approval.id]}
                                deciding={busy === approval.id}
                                compact
                                onDecide={handleDecideApproval}
                              />
                            </div>
                          </li>
                        );
                      })}
                      {inlineApprovals.length > 0 ? (
                        <li className="chat-row chat-row-agent" key="approval-waiting">
                          <div className="chat-bubble-wrap">
                            <div className="chat-bubble chat-bubble-agent chat-bubble-waiting">
                              {inlineApprovalTool
                                ? t("app.chat.waitingApprovalTool", {
                                    tool: inlineApprovalTool,
                                  })
                                : t("app.chat.waitingApproval")}
                            </div>
                          </div>
                        </li>
                      ) : waitingAgents.length > 0 ? (
                        waitingAgents.map((agent) => (
                          <li className="chat-row chat-row-agent" key={`typing-${agent.id}`}>
                            <Avatar
                              name={agent.name}
                              kind="agent"
                              size="small"
                              src={agent.avatar}
                            />
                            <div className="chat-bubble-wrap">
                              <span className="chat-sender">
                                {agent.name}
                                <BotTag />
                              </span>
                              <div className="chat-bubble chat-bubble-agent">
                                <span className="typing-dots" aria-label={t("app.chat.working")}>
                                  <span />
                                  <span />
                                  <span />
                                </span>
                              </div>
                            </div>
                          </li>
                        ))
                      ) : null}
                      {channelStreams.map((turn) => {
                        // Each turn names its own agent, so two participants who
                        // answer at once are labelled correctly.
                        const name = turn.name;
                        return (
                          <li className="chat-row chat-row-agent" key={`stream-${turn.id}`}>
                            <Avatar
                              name={name}
                              kind="agent"
                              size="small"
                              src={
                                agents.find((agent) => agent.id === turn.agentId)?.avatar
                              }
                            />
                            <div className="chat-bubble-wrap">
                              <span className="chat-sender">
                                {name}
                                <BotTag />
                              </span>
                              <div className="chat-bubble chat-bubble-agent chat-bubble-streaming">
                                {turn.reasoning ? (
                                  <details className="stream-reasoning">
                                    <summary>{t("app.chat.thinking")}</summary>
                                    <RichText content={turn.reasoning} />
                                  </details>
                                ) : null}
                                {turn.tools.length > 0 ? (
                                  <div className="stream-tools">
                                    {turn.tools.map((tool, index) => (
                                      <span
                                        className={
                                          tool.running
                                            ? "stream-tool stream-tool-running"
                                            : "stream-tool"
                                        }
                                        key={`${tool.name}-${index}`}
                                      >
                                        {tool.running ? "⟳" : "✓"} {tool.name}
                                      </span>
                                    ))}
                                  </div>
                                ) : null}
                                {turn.text ? (
                                  <RichText content={turn.text} />
                                ) : (
                                  <span className="typing-dots" aria-label={t("app.chat.working")}>
                                    <span />
                                    <span />
                                    <span />
                                  </span>
                                )}
                              </div>
                            </div>
                          </li>
                        );
                      })}
                    </ol>
                  )}
                  <div ref={endRef} />
                </section>

                {conversationFull && selectedChannel.kind === "conversation" ? (
                  <div className="context-full-banner" role="alert">
                    <span>
                      {t("app.chat.contextFull")}
                    </span>
                    <div className="context-full-actions">
                      {localRuntime ? (
                        <button
                          type="button"
                          className="primary-button"
                          disabled={contextBusy}
                          onClick={() => void compactChannel(selectedChannel)}
                        >
                          {t("app.chat.compact")}
                        </button>
                      ) : null}
                      <button
                        type="button"
                        className="ghost-button"
                        disabled={contextBusy}
                        onClick={() => void clearContextForChannel(selectedChannel)}
                      >
                        {t("app.chat.clearContext")}
                      </button>
                      <button
                        type="button"
                        className="ghost-button"
                        onClick={openNewConversation}
                      >
                        {t("app.chat.newConversation")}
                      </button>
                    </div>
                  </div>
                ) : null}

                {showOfflineModelNotice ? (
                  <OfflineModelNotice
                    onOpenModelSettings={() => {
                      setSettingsSection("model");
                      setView("settings");
                    }}
                    onDismiss={() =>
                      setOfflineNoticeDismissed((dismissed) => {
                        if (offlineNoticeKey === null) return dismissed;
                        const next = new Set(dismissed);
                        next.add(offlineNoticeKey);
                        return next;
                      })
                    }
                  />
                ) : null}

                {sideAnswer ? (
                  <SideAnswerPanel
                    answer={sideAnswer}
                    onDismiss={() => setSideAnswer(null)}
                    onAskAgain={() => {
                      setSideAnswer(null);
                      setDraft("/btw ");
                      composerRef.current?.focus();
                    }}
                  />
                ) : null}

                <form
                  className="composer-bar"
                  onSubmit={(event) => {
                    event.preventDefault();
                    if (
                      commandCatalogue.length > 0 &&
                      isCommandDraft(draft) &&
                      !commandAsMessage
                    ) {
                      void sendCommandDraft();
                      return;
                    }
                    void sendMessage();
                  }}
                >
                  <div className="composer-main">
                    {commandCandidates.length > 0 || commandHint ? (
                      <SlashCommandMenu
                        commands={commandCandidates}
                        activeIndex={activeCommandIndex}
                        onAccept={acceptCommand}
                        onHover={setCommandIndex}
                        hint={commandHint}
                      />
                    ) : null}
                    {argumentCandidates.length > 0 ? (
                      <CommandArgumentMenu
                        suggestions={argumentCandidates}
                        activeIndex={activeArgumentIndex}
                        onAccept={acceptArgument}
                        onHover={setArgumentIndex}
                      />
                    ) : null}
                    {mentionCandidates.length > 0 ? (
                      <div
                        className="mention-suggestions"
                        id="mention-suggestions"
                        role="listbox"
                        aria-label={t("app.composer.mentionSuggestions")}
                      >
                        {mentionCandidates.map((candidate, index) => (
                          <button
                            key={candidate.key}
                            type="button"
                            role="option"
                            id={`mention-option-${index}`}
                            aria-selected={index === activeMentionIndex}
                            className={`mention-option${
                              index === activeMentionIndex ? " is-active" : ""
                            }`}
                            onMouseDown={(event) => {
                              event.preventDefault();
                              acceptMention(candidate.name);
                            }}
                          >
                            <span>@{candidate.name}</span>
                            {candidate.broadcast ? (
                              <span className="mention-broadcast">
                                {t("app.composer.everyone")}
                              </span>
                            ) : null}
                          </button>
                        ))}
                      </div>
                    ) : null}
                    <button
                      type="button"
                      className="composer-add"
                      title={
                        selectedAgent
                          ? t("app.composer.newTaskFor", { name: selectedAgent.name })
                          : t("app.composer.newTask")
                      }
                      aria-label={t("app.composer.newTask")}
                      onClick={startTaskForCurrentChannel}
                    >
                      +
                    </button>
                    <textarea
                      ref={composerRef}
                      className="composer-input"
                      value={draft}
                      onChange={(event) => {
                        setDraft(event.target.value);
                        // A new draft is a new question for the command menu.
                        setCommandDismissed(false);
                        setCommandAsMessage(false);
                        setCommandIndex(0);
                        setCommandHint(null);
                        setArgumentDismissed(false);
                        setArgumentIndex(0);
                        if (slashQuery(event.target.value) === null) {
                          setCommandExpanded(false);
                        }
                      }}
                      onKeyDown={handleComposerKeyDown}
                      placeholder={
                        conversationFull
                          ? t("app.composer.contextFull")
                          : sideQuestionBusy
                            ? t("app.composer.sideQuestion")
                            : t("app.composer.messagePlaceholder", {
                                target: composerTarget,
                              })
                      }
                      aria-label={t("app.composer.messagePlaceholder", {
                        target: composerTarget,
                      })}
                      aria-autocomplete="list"
                      aria-expanded={
                        argumentCandidates.length > 0 ||
                        commandCandidates.length > 0 ||
                        mentionCandidates.length > 0
                      }
                      aria-controls={
                        argumentCandidates.length > 0
                          ? "command-argument-suggestions"
                          : commandCandidates.length > 0
                            ? "command-suggestions"
                            : mentionCandidates.length > 0
                              ? "mention-suggestions"
                              : undefined
                      }
                      aria-activedescendant={
                        argumentCandidates.length > 0
                          ? `command-argument-option-${activeArgumentIndex}`
                          : commandCandidates.length > 0
                            ? `command-option-${activeCommandIndex}`
                            : mentionCandidates.length > 0
                              ? `mention-option-${activeMentionIndex}`
                              : undefined
                      }
                      disabled={conversationFull}
                      rows={1}
                    />
                    {channelIsStreaming ? (
                      <button
                        type="button"
                        className="composer-stop"
                        title={t("app.composer.stopReply")}
                        aria-label={t("app.composer.stopReply")}
                        onClick={() => void stopCurrentTurn()}
                      >
                        <svg
                          viewBox="0 0 24 24"
                          fill="currentColor"
                          aria-hidden="true"
                        >
                          <rect x="7" y="7" width="10" height="10" rx="2" />
                        </svg>
                      </button>
                    ) : (
                      <button
                        type="submit"
                        className="composer-send"
                        disabled={!draft.trim() || sending || conversationFull}
                        aria-label={t("app.composer.send")}
                      >
                        <svg
                          viewBox="0 0 24 24"
                          fill="none"
                          stroke="currentColor"
                          strokeWidth="2"
                          aria-hidden="true"
                        >
                          <path d="M12 19V5" />
                          <path d="m6 11 6-6 6 6" />
                        </svg>
                      </button>
                    )}
                  </div>
                </form>
                <div className="composer-footer">
                  {taskStream ? (
                    <button
                      type="button"
                      className="composer-task-run"
                      title={t("app.composer.stopTaskRun", {
                        name: taskStream.name,
                      })}
                      onClick={() => void stopTurn(taskStream.id)}
                    >
                      <span className="composer-task-run-dot" aria-hidden="true" />
                      {t("app.composer.taskRun", { name: taskStream.name })}
                      {taskStream.tools.some((tool) => tool.running)
                        ? t("app.composer.taskRunTool")
                        : ""}
                    </button>
                  ) : null}
                  <span className="composer-footer-spacer" />
                  <button
                    type="button"
                    className="composer-model"
                    aria-haspopup="menu"
                    aria-expanded={modelMenu !== null}
                    title={composerModelTitle}
                    onClick={openModelMenu}
                  >
                    {composerModelLabel}
                    {conversationScope
                      ? conversationScope.model_follows_default
                        ? t("app.model.defaultSuffix")
                        : t("app.model.pinnedSuffix")
                      : ""}
                  </button>
                  {agents.length > 0 ? (
                    <ApprovalModeMenu
                      value={channelApproval}
                      onChange={setChannelApproval}
                    />
                  ) : null}
                  {selectedChannel.kind === "conversation" && conversationContext ? (
                    <ContextMeter
                      context={conversationContext}
                      busy={contextBusy}
                      openSignal={contextOpenSignal}
                      placement="composer"
                      onCompact={(agentId) =>
                        void compactChannel(selectedChannel, agentId)
                      }
                      onClear={(agentId) =>
                        void clearContextForChannel(selectedChannel, agentId)
                      }
                      onAutoCompactChange={(enabled) =>
                        void updateConversationOptions(
                          selectedChannel,
                          enabled,
                          conversationContext.compact_threshold,
                        )
                      }
                      onThresholdChange={(threshold) =>
                        void updateConversationOptions(
                          selectedChannel,
                          conversationContext.auto_compact,
                          threshold,
                        )
                      }
                      onRouterChange={(enabled) =>
                        void updateConversationRouting(selectedChannel, enabled)
                      }
                      onRoutingModeChange={(mode) =>
                        void updateConversationSetting(selectedChannel, {
                          routingMode: mode,
                        })
                      }
                      onMutedChange={(agentIds) =>
                        void updateConversationSetting(selectedChannel, {
                          mutedParticipants: agentIds,
                        })
                      }
                      onReplyCleanupChange={(enabled) =>
                        void updateConversationSetting(selectedChannel, {
                          replyCleanup: enabled,
                        })
                      }
                      onDefaultResponderChange={(agentId) =>
                        void updateDefaultResponder(selectedChannel, agentId)
                      }
                      onMemoryChanged={() =>
                        setContextVersion((version) => version + 1)
                      }
                      onNewConversation={openNewConversation}
                      onOpenModelSettings={() => {
                        setSettingsSection("model");
                        setView("settings");
                      }}
                      onInspect={inspectConversationContext}
                      projects={availableProjects}
                      onWorktreeChange={(enabled, projectId) =>
                        void updateConversationSetting(selectedChannel, {
                          worktreeEnabled: enabled,
                          worktreeProjectId: projectId,
                        })
                      }
                      localRuntime={localRuntime}
                    />
                  ) : null}
                </div>
              </>
            ) : (
              <div className="empty-workspace">
                <span className="empty-icon-tile">
                  <img className="empty-icon" src={icon} alt="" />
                </span>
                <p className="empty-title">{t("app.chat.emptyTitle")}</p>
                <p>{t("app.chat.emptyBody")}</p>
                <button type="button" className="primary-button" onClick={openNewChannel}>
                  {t("app.chat.createChannel")}
                </button>
              </div>
            )
  );
}
