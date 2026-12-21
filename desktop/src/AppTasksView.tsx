//! The tasks view: the new-task form and the task list.
//! Extracted from App.tsx without changing its markup or behavior (ADR-0095).

import ApprovalModeMenu from "./ApprovalModeMenu";
import { templateName } from "./templates";
import { worktreeBranchPreview } from "./appHelpers";

import type { AppTasksShell } from "./appShell";

export default function AppTasksView({ shell }: { shell: AppTasksShell }) {
  const {
    agents,
    availableProjects,
    busy,
    channels,
    creatingTask,
    handleAddAgents,
    handleCreateTask,
    localRuntime,
    projectBranches,
    projectBranchesBusy,
    setCreatingTask,
    setTaskApproval,
    setTaskAssignee,
    setTaskBaseBranch,
    setTaskChannel,
    setTaskDescription,
    setTaskOutput,
    setTaskProject,
    setTemplateId,
    setView,
    setWorktreeEnabled,
    startCreatingTask,
    t,
    taskApproval,
    taskAssignee,
    taskBaseBranch,
    taskChannel,
    taskDescription,
    taskDescriptionRef,
    taskOutput,
    taskProject,
    templateId,
    templates,
    worktreeEnabled,
  } = shell;

  return (
            creatingTask ? (
              <div className="task-form-view">
                <header className="view-header">
                  <h2 className="view-title">{t("app.taskForm.title")}</h2>
                  <p className="view-subtitle">
                    {t("app.taskForm.subtitle")}
                  </p>
                </header>

                {agents.length === 0 ? (
                  <div className="agent-bootstrap">
                    <p className="empty-title">{t("app.taskForm.noAgents")}</p>
                    <p>{t("app.taskForm.addTeam")}</p>
                    <div className="inline-form">
                      <select
                        value={templateId}
                        onChange={(event) => setTemplateId(event.target.value)}
                        aria-label={t("app.taskForm.template")}
                      >
                        {templates.map((template) => (
                          <option key={template.id} value={template.id}>
                            {templateName(template)}
                          </option>
                        ))}
                      </select>
                      <button
                        type="button"
                        className="primary-button"
                        onClick={handleAddAgents}
                        disabled={busy === "add-agents" || !templateId}
                      >
                        {busy === "add-agents"
                          ? t("app.taskForm.adding")
                          : t("app.taskForm.addAgents")}
                      </button>
                    </div>
                  </div>
                ) : (
                  <form className="task-form" onSubmit={handleCreateTask}>
                    <label className="field">
                      <span>{t("app.taskForm.description")}</span>
                      <textarea
                        ref={taskDescriptionRef}
                        value={taskDescription}
                        onChange={(event) => setTaskDescription(event.target.value)}
                        placeholder={t("app.taskForm.descriptionPlaceholder")}
                        rows={3}
                      />
                    </label>
                    <label className="field">
                      <span>{t("app.taskForm.expectedOutput")}</span>
                      <textarea
                        value={taskOutput}
                        onChange={(event) => setTaskOutput(event.target.value)}
                        placeholder={t("app.taskForm.expectedOutputPlaceholder")}
                        rows={2}
                      />
                    </label>
                    <div className="form-row">
                      <label className="field">
                        <span>{t("app.taskForm.assignee")}</span>
                        <select
                          value={taskAssignee}
                          onChange={(event) => setTaskAssignee(event.target.value)}
                        >
                          {agents.map((agent) => (
                            <option key={agent.id} value={agent.id}>
                              {agent.name}
                            </option>
                          ))}
                        </select>
                      </label>
                      <label className="field">
                        <span>{t("app.taskForm.channel")}</span>
                        <select
                          value={taskChannel}
                          onChange={(event) => setTaskChannel(event.target.value)}
                        >
                          <option value="">{t("app.taskForm.noChannel")}</option>
                          {channels.map((channel) => (
                            <option key={channel.id} value={channel.id}>
                              {channel.agent_id ? channel.name : `#${channel.name}`}
                            </option>
                          ))}
                        </select>
                      </label>
                      <div className="field">
                        <span>{t("app.taskForm.approval")}</span>
                        <ApprovalModeMenu
                          value={taskApproval}
                          onChange={setTaskApproval}
                        />
                      </div>
                    </div>
                    {localRuntime && availableProjects.length > 0 ? (
                      <section
                        className="task-worktree"
                        aria-label={t("app.taskForm.worktreeAria")}
                      >
                        <label className="worktree-toggle">
                          <input
                            type="checkbox"
                            checked={worktreeEnabled}
                            onChange={(event) =>
                              setWorktreeEnabled(event.target.checked)
                            }
                          />
                          <span>
                            <strong>{t("app.taskForm.worktreeTitle")}</strong>
                            <small>
                              {t("app.taskForm.worktreeBody")}
                            </small>
                          </span>
                        </label>
                        {worktreeEnabled ? (
                          <div className="form-row">
                            <label className="field">
                              <span>{t("app.taskForm.project")}</span>
                              <select
                                value={taskProject}
                                onChange={(event) =>
                                  setTaskProject(event.target.value)
                                }
                              >
                                {availableProjects.map((project) => (
                                  <option key={project.id} value={project.id}>
                                    {project.name}
                                  </option>
                                ))}
                              </select>
                            </label>
                            <label className="field">
                              <span>{t("app.taskForm.baseBranch")}</span>
                              <select
                                value={taskBaseBranch}
                                onChange={(event) =>
                                  setTaskBaseBranch(event.target.value)
                                }
                                disabled={projectBranchesBusy || !projectBranches}
                              >
                                {projectBranches ? (
                                  projectBranches.branches.map((branch) => (
                                    <option key={branch} value={branch}>
                                      {branch}
                                    </option>
                                  ))
                                ) : (
                                  <option value="">
                                    {projectBranchesBusy
                                      ? t("app.taskForm.loadingBranches")
                                      : t("app.taskForm.noBranches")}
                                  </option>
                                )}
                              </select>
                            </label>
                            <div className="field">
                              <span>{t("app.taskForm.worktreeBranch")}</span>
                              <code className="worktree-preview">
                                {worktreeBranchPreview(taskDescription)}
                              </code>
                            </div>
                          </div>
                        ) : null}
                      </section>
                    ) : null}
                    <div className="form-actions">
                      <button
                        type="submit"
                        className="primary-button"
                        disabled={
                          busy === "create-task" ||
                          !taskDescription.trim() ||
                          !taskOutput.trim() ||
                          !taskAssignee ||
                          (worktreeEnabled &&
                            (!taskProject ||
                              !taskBaseBranch ||
                              projectBranchesBusy))
                        }
                      >
                        {busy === "create-task"
                          ? t("app.sidebar.creating")
                          : t("app.taskForm.create")}
                      </button>
                      <button
                        type="button"
                        className="ghost-button"
                        onClick={() => {
                          setCreatingTask(false);
                          setView("chat");
                        }}
                      >
                        {t("app.taskForm.cancel")}
                      </button>
                    </div>
                  </form>
                )}
              </div>
            ) : (
              <div className="empty-workspace">
                <p className="empty-title">{t("app.taskForm.noTaskTitle")}</p>
                <p>{t("app.taskForm.noTaskBody")}</p>
                <button type="button" className="primary-button" onClick={startCreatingTask}>
                  {t("app.taskForm.newTask")}
                </button>
              </div>
            )
  );
}
