//! The overlays around the main view: inspector, onboarding, menus, and dialogs.
//! Extracted from App.tsx without changing its markup or behavior (ADR-0095).

import AvatarPicker from "./AvatarPicker";
import Inspector from "./Inspector";
import ContextMenu from "./ContextMenu";
import Modal from "./Modal";
import RememberMessageModal from "./RememberMessageModal";
import Onboarding from "./Onboarding";
import LanguageDialog from "./LanguageDialog";
import ProfileDialog from "./ProfileDialog";
import ProfileSwitcher from "./ProfileSwitcher";

import type { AppOverlaysShell } from "./appShell";

export default function AppOverlays({ shell }: { shell: AppOverlaysShell }) {
  const {
    agents,
    approvalDetails,
    approvals,
    availableTools,
    busy,
    closeDialog,
    contextInspectorPanel,
    dialog,
    dialogAvatar,
    dialogBusy,
    dialogError,
    dialogName,
    dialogRole,
    dialogTools,
    dialogTopic,
    handleCompleteOnboarding,
    handleDecideApproval,
    inspectorTab,
    instantiateTemplate,
    languageOpen,
    localRuntime,
    menu,
    menuItems,
    modelMenu,
    modelMenuItems,
    onboarding,
    onboardingOpen,
    openTask,
    overview,
    overviewNow,
    pendingReply,
    profileOpen,
    rememberMessage,
    runningTasks,
    selectedChannel,
    selectedChannelLabel,
    selectedId,
    session,
    sessionStatuses,
    setContextVersion,
    setDialogAvatar,
    setDialogName,
    setDialogRole,
    setDialogTopic,
    setInspectorTab,
    setLanguageOpen,
    setMenu,
    setModelMenu,
    setNotice,
    setProfileOpen,
    setRememberMessage,
    setSession,
    setSettingsSection,
    setSwitcherOpen,
    setView,
    submitClear,
    submitDelete,
    submitEditAgent,
    submitRename,
    switcherOpen,
    t,
    taskInspectorPanel,
    tasks,
    templates,
    toggleTool,
    toolCallDetails,
  } = shell;

  return (
    <>
        {inspectorTab ? (
          <Inspector
            tab={inspectorTab}
            onTabChange={setInspectorTab}
            onClose={() => setInspectorTab(null)}
            taskPanel={taskInspectorPanel}
            contextPanel={contextInspectorPanel}
            overview={overview}
            agents={agents}
            now={overviewNow}
            inert={onboardingOpen}
            onOpenTask={openTask}
            approvals={approvals}
            tasks={tasks}
            toolCalls={toolCallDetails}
            risks={approvalDetails}
            decidingId={busy}
            onDecide={handleDecideApproval}
            sessionStatus={
              selectedId
                ? {
                    name: selectedChannelLabel ?? selectedChannel?.name ?? selectedId,
                    view: sessionStatuses[selectedId] ?? null,
                  }
                : null
            }
          />
        ) : null}

        {onboardingOpen ? (
          <Onboarding
            templates={templates}
            agents={agents}
            databaseDir={onboarding?.databaseDir ?? ""}
            onAddAgents={instantiateTemplate}
            onComplete={handleCompleteOnboarding}
            onOpenLanguage={() => setLanguageOpen(true)}
          />
        ) : null}

        {languageOpen ? (
          <LanguageDialog onClose={() => setLanguageOpen(false)} />
        ) : null}

        {menu ? (
          <ContextMenu
            x={menu.x}
            y={menu.y}
            items={menuItems}
            onClose={() => setMenu(null)}
          />
        ) : null}

        {modelMenu ? (
          <ContextMenu
            x={modelMenu.x}
            y={modelMenu.y}
            items={modelMenuItems}
            onClose={() => setModelMenu(null)}
          />
        ) : null}

        {profileOpen && session ? (
          <ProfileDialog
            session={session}
            onClose={() => setProfileOpen(false)}
            onSaved={setSession}
          />
        ) : null}

        {switcherOpen ? (
          <ProfileSwitcher
            serverMode={!localRuntime}
            disabled={runningTasks.size > 0 || pendingReply !== null}
            onClose={() => setSwitcherOpen(false)}
            onManage={() => {
              setSwitcherOpen(false);
              setSettingsSection("workspace");
              setView("settings");
            }}
          />
        ) : null}

        {dialog?.kind === "rename-channel" ? (
          <Modal
            title={
              dialog.channel.kind === "conversation"
                ? t("app.dialog.renameConversation")
                : t("app.dialog.renameChannel")
            }
            onClose={closeDialog}
            footer={
              <>
                <button
                  type="button"
                  className="ghost-button"
                  onClick={closeDialog}
                  disabled={dialogBusy}
                >
                  {t("app.dialog.cancel")}
                </button>
                <button
                  type="submit"
                  form="rename-channel-form"
                  className="primary-button"
                  disabled={dialogBusy || !dialogName.trim()}
                >
                  {dialogBusy ? t("app.dialog.saving") : t("app.dialog.save")}
                </button>
              </>
            }
          >
            <form id="rename-channel-form" className="dialog-form" onSubmit={submitRename}>
              <label className="field">
                <span>{t("app.dialog.name")}</span>
                <input
                  value={dialogName}
                  onChange={(event) => setDialogName(event.target.value)}
                  autoComplete="off"
                />
              </label>
              <label className="field">
                <span>{t("app.dialog.topic")}</span>
                <input
                  value={dialogTopic}
                  onChange={(event) => setDialogTopic(event.target.value)}
                  autoComplete="off"
                />
              </label>
              {dialogError ? (
                <p className="dialog-error" role="alert">
                  {dialogError}
                </p>
              ) : null}
            </form>
          </Modal>
        ) : dialog?.kind === "delete-channel" ? (
          <Modal
            title={
              dialog.channel.kind === "conversation"
                ? t("app.dialog.deleteConversation")
                : t("app.dialog.deleteChannel")
            }
            onClose={closeDialog}
            footer={
              <>
                <button
                  type="button"
                  className="ghost-button"
                  onClick={closeDialog}
                  disabled={dialogBusy}
                >
                  {t("app.dialog.cancel")}
                </button>
                <button
                  type="button"
                  className="danger-button"
                  onClick={() => void submitDelete()}
                  disabled={dialogBusy}
                >
                  {dialogBusy
                    ? t("app.dialog.deleting")
                    : dialog.channel.kind === "conversation"
                      ? t("app.dialog.deleteConversation")
                      : t("app.dialog.deleteChannel")}
                </button>
              </>
            }
          >
            {dialog.channel.kind === "conversation" ? (
              <p className="dialog-copy">
                {t("app.dialog.deleteConversationBody", {
                  name: dialog.channel.name,
                })}
              </p>
            ) : (
              <p className="dialog-copy">
                {t("app.dialog.deleteChannelBody", {
                  name: dialog.channel.name,
                })}
              </p>
            )}
            {dialogError ? (
              <p className="dialog-error" role="alert">
                {dialogError}
              </p>
            ) : null}
          </Modal>
        ) : dialog?.kind === "clear-history" ? (
          <Modal
            title={t("app.dialog.clearConversation")}
            onClose={closeDialog}
            footer={
              <>
                <button
                  type="button"
                  className="ghost-button"
                  onClick={closeDialog}
                  disabled={dialogBusy}
                >
                  {t("app.dialog.cancel")}
                </button>
                <button
                  type="button"
                  className="danger-button"
                  onClick={() => void submitClear()}
                  disabled={dialogBusy}
                >
                  {dialogBusy
                    ? t("app.dialog.clearing")
                    : t("app.dialog.clearHistory")}
                </button>
              </>
            }
          >
            <p className="dialog-copy">
              {t("app.dialog.clearHistoryBody", {
                name: dialog.agent.name,
              })}
            </p>
            {dialogError ? (
              <p className="dialog-error" role="alert">
                {dialogError}
              </p>
            ) : null}
          </Modal>
        ) : dialog?.kind === "edit-agent" ? (
          <Modal
            title={t("app.dialog.editAgent")}
            onClose={closeDialog}
            footer={
              <>
                <button
                  type="button"
                  className="ghost-button"
                  onClick={closeDialog}
                  disabled={dialogBusy}
                >
                  {t("app.dialog.cancel")}
                </button>
                <button
                  type="submit"
                  form="edit-agent-form"
                  className="primary-button"
                  disabled={dialogBusy || !dialogName.trim()}
                >
                  {dialogBusy ? t("app.dialog.saving") : t("app.dialog.save")}
                </button>
              </>
            }
          >
            <form id="edit-agent-form" className="dialog-form" onSubmit={submitEditAgent}>
              <AvatarPicker
                value={dialogAvatar}
                onChange={setDialogAvatar}
                label={t("profile.avatar")}
                name={dialogName}
                disabled={dialogBusy}
                uploadLabel={t("profile.avatarUpload")}
                removeLabel={t("profile.avatarRemove")}
                errorLabel={t("profile.avatarError")}
              />
              <label className="field">
                <span>{t("app.dialog.name")}</span>
                <input
                  value={dialogName}
                  onChange={(event) => setDialogName(event.target.value)}
                  autoComplete="off"
                />
              </label>
              <label className="field">
                <span>{t("app.dialog.role")}</span>
                <input
                  value={dialogRole}
                  onChange={(event) => setDialogRole(event.target.value)}
                  autoComplete="off"
                />
              </label>
              <fieldset className="tool-picker">
                <legend>{t("app.dialog.tools")}</legend>
                {availableTools.length === 0 ? (
                  <p className="dialog-copy">{t("app.dialog.loadingTools")}</p>
                ) : (
                  availableTools.map((tool) => (
                    <label key={tool.name} className="tool-option">
                      <input
                        type="checkbox"
                        checked={dialogTools.includes(tool.name)}
                        onChange={() => toggleTool(tool.name)}
                      />
                      <span>
                        <strong>{tool.name}</strong>
                        <small>{tool.description}</small>
                      </span>
                    </label>
                  ))
                )}
              </fieldset>
              {dialogError ? (
                <p className="dialog-error" role="alert">
                  {dialogError}
                </p>
              ) : null}
            </form>
          </Modal>
        ) : null}

        {rememberMessage ? (
          <RememberMessageModal
            channelId={rememberMessage.channel_id}
            initialContent={rememberMessage.content}
            onClose={() => setRememberMessage(null)}
            onSaved={() => {
              setNotice(t("app.notice.savedToMemory"));
              setContextVersion((version) => version + 1);
            }}
          />
        ) : null}
    </>
  );
}
