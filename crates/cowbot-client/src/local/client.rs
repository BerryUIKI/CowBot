//! The `Client` trait implementation for `LocalClient` (ADR-0045).
//!
//! A child module of `local.rs` (`local/client.rs`) and split by domain into `impl Client` sections
//! (session/channels, conversations/memory, tasks/approvals, agents/integrations,
//! automations/credit) so no one file crosses the source ratchet (ADR-0095). It is a child module of
//! `local` so private fields of `LocalClient` stay reachable.
#![allow(clippy::too_many_arguments)]

use tokio::sync::{broadcast, mpsc};

use async_trait::async_trait;
use cowbot_core::agent::{AgentId, AgentProfile};
use cowbot_core::approval::{
    Approval, ApprovalId, ApprovalStatus, BypassCritical, WorkspacePolicy,
};
use cowbot_core::assignment::{
    Assignment, AssignmentEvent, AssignmentId, AssignmentRequester, AssignmentStatus,
};
use cowbot_core::audit::AuditEvent;
use cowbot_core::automation::{
    Automation, AutomationId, AutomationRun, AutomationUpdate, NewAutomation,
};
use cowbot_core::channel::{Channel, ChannelId, ChannelMessage};
use cowbot_core::conversation::{
    ChannelParticipant, ConversationContext, ConversationSettings, ConversationSettingsUpdate,
    ConversationTurn, TurnId,
};
use cowbot_core::error::{CowError, CowResult};
use cowbot_core::identity::{Role, UserId};
use cowbot_core::integration::{IntegrationBinding, IntegrationId, NewIntegration};
use cowbot_core::memory::{MemoryEntry, MemorySettings};
use cowbot_core::permission::{PermissionRule, RuleDecision};
use cowbot_core::prompt_snapshot::{
    PromptSnapshotDetail, PromptSnapshotSettings, PromptSnapshotSummary,
};
use cowbot_core::run::{Run, RunId, ToolCallRecord};
use cowbot_core::task::{Task, TaskId};
use cowbot_core::template::TemplateDocument;
use cowbot_core::tool::ToolDefinition;
use cowbot_core::usage::{UsageGroupBy, UsageRange, UsageReport};
use cowbot_core::worktree::TaskWorktree;
use cowbot_service::{ConversationPreview, TaskRunPreview, TemplateService};
use tracing::warn;

use super::*;
use crate::{
    AgentUpdate, AskerView, BindingView, Client, ClientSession, ClientUser, ConversationSummary,
    CreditStatement, CreditView, EventStream, IntegrationView, InviteGrant, InviteView, MemberView,
    MemoryFilter, MemoryNotes, MemorySave, MemorySettingsUpdate, MemoryUpdate, NewBinding,
    NewConversation, NewIntegrationRequest, NewMemory, NewTask, NoteSave, RecalledMemory,
    RemoteWorkspace, SessionDecisionView,
};

#[async_trait]
impl Client for LocalClient {
    // ---- from local/base.rs ----
    async fn session(&self) -> CowResult<ClientSession> {
        let user_id = self.session.user.id.clone();
        let user = self
            .store
            .get_user(&user_id)
            .await?
            .ok_or_else(|| CowError::Storage(format!("user '{}' was not found", user_id.0)))?;
        Ok(ClientSession {
            user: ClientUser {
                id: user.id,
                name: user.name,
                email: user.email,
                avatar: user.avatar,
            },
            workspace: self.session.workspace.clone(),
            role: self.session.role,
            grantable_roles: self.session.grantable_roles.clone(),
        })
    }

    async fn update_user_profile(
        &self,
        name: &str,
        email: &str,
        avatar: Option<&str>,
    ) -> CowResult<ClientSession> {
        let name = cowbot_core::avatar::normalize_display_name(name)?;
        let email = cowbot_core::avatar::normalize_email(email)?;
        if let Some(existing) = self.store.get_user_by_email(&email).await? {
            if existing.id != self.session.user.id {
                return Err(CowError::Config(
                    "That email is already used by another local user.".to_string(),
                ));
            }
        }
        // `None` keeps the picture the account already has, so a rename does
        // not silently drop it.
        let avatar = match avatar {
            Some(value) => cowbot_core::avatar::normalize_avatar(value)?,
            None => self.session.user.avatar.clone(),
        };

        self.store
            .update_user(&self.session.user.id, &name, &email, &avatar)
            .await?;

        Ok(ClientSession {
            user: ClientUser {
                id: self.session.user.id.clone(),
                name,
                email,
                avatar,
            },
            workspace: self.session.workspace.clone(),
            role: self.session.role,
            grantable_roles: self.session.grantable_roles.clone(),
        })
    }

    fn subscribe(&self) -> EventStream {
        let mut broadcast_rx = self.bus.subscribe();
        let (tx, rx) = mpsc::channel(256);

        tokio::spawn(async move {
            loop {
                match broadcast_rx.recv().await {
                    Ok(event) => {
                        if tx.send(event).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        warn!(skipped, "client event stream lagged; events were skipped");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        EventStream::new(rx)
    }

    async fn list_channels(&self) -> CowResult<Vec<Channel>> {
        self.channels
            .list_channels(&self.session.workspace.id)
            .await
    }

    async fn get_channel(&self, channel_id: &ChannelId) -> CowResult<Option<Channel>> {
        self.store.get_channel(channel_id).await
    }

    async fn create_channel(&self, name: &str, topic: &str) -> CowResult<Channel> {
        self.channels
            .create_channel(&self.session.workspace.id, name, topic)
            .await
    }

    async fn rename_channel(
        &self,
        channel_id: &ChannelId,
        name: &str,
        topic: &str,
    ) -> CowResult<Channel> {
        self.channels
            .rename_channel(&self.session.workspace.id, channel_id, name, topic)
            .await
    }

    async fn delete_channel(&self, channel_id: &ChannelId) -> CowResult<Channel> {
        self.channels.delete_channel(channel_id).await
    }

    async fn set_channel_pinned(&self, channel_id: &ChannelId, pinned: bool) -> CowResult<Channel> {
        self.channels.set_channel_pinned(channel_id, pinned).await
    }

    async fn clear_channel_messages(&self, channel_id: &ChannelId) -> CowResult<u64> {
        // A reply still streaming into this channel would land in the history
        // the user just cleared, so stop the channel's turns first (ADR-0041).
        self.channel_agents.cancel_channel_turns(channel_id);
        self.channels.clear_channel_messages(channel_id).await
    }

    async fn post_message(
        &self,
        channel_id: &ChannelId,
        content: &str,
    ) -> CowResult<ChannelMessage> {
        self.channels
            .post_message(channel_id, self.user_sender(), content)
            .await
    }

    async fn post_thread_message(
        &self,
        channel_id: &ChannelId,
        content: &str,
        thread_id: &str,
    ) -> CowResult<ChannelMessage> {
        self.channels
            .post_thread_message(
                channel_id,
                self.user_sender(),
                content,
                Some(thread_id.to_string()),
            )
            .await
    }

    async fn list_messages(
        &self,
        channel_id: &ChannelId,
        limit: u32,
    ) -> CowResult<Vec<ChannelMessage>> {
        self.channels.list_messages(channel_id, limit).await
    }

    // ---- from local/conversations.rs ----
    async fn create_conversation(&self, conversation: &NewConversation) -> CowResult<Channel> {
        match conversation.agent_ids.as_slice() {
            [agent_id] => {
                let channel = self
                    .conversations
                    .create(
                        conversation.title.as_deref(),
                        agent_id,
                        conversation.provider_id.clone(),
                        &conversation.model,
                    )
                    .await?;
                if let Some(project_id) = conversation
                    .worktree_project_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                {
                    self.conversations
                        .update_settings(
                            &channel.id,
                            &ConversationSettingsUpdate {
                                worktree_enabled: Some(true),
                                worktree_project_id: Some(project_id.to_string()),
                                ..Default::default()
                            },
                        )
                        .await?;
                }
                Ok(channel)
            }
            _ => {
                self.conversations
                    .create_group_in_worktree(
                        conversation.title.as_deref(),
                        &conversation.agent_ids,
                        conversation.provider_id.clone(),
                        &conversation.model,
                        conversation.default_responder.clone(),
                        conversation.worktree_project_id.as_deref(),
                    )
                    .await
            }
        }
    }

    async fn list_conversation_summaries(&self) -> CowResult<Vec<ConversationSummary>> {
        let channels = self
            .channels
            .list_channels(&self.session.workspace.id)
            .await?;
        let mut summaries = Vec::new();
        for channel in channels
            .into_iter()
            .filter(|channel| channel.is_conversation())
        {
            let Some(settings) = self.store.get_conversation_settings(&channel.id).await? else {
                continue;
            };
            let mut participants = Vec::new();
            for link in self.store.list_channel_participants(&channel.id).await? {
                if let Some(agent) = self.store.get_agent(&link.agent_id).await? {
                    participants.push(agent);
                }
            }
            summaries.push(ConversationSummary {
                channel,
                settings,
                participants,
            });
        }
        Ok(summaries)
    }

    async fn list_conversation_participants(
        &self,
        channel_id: &ChannelId,
    ) -> CowResult<Vec<ChannelParticipant>> {
        self.store.list_channel_participants(channel_id).await
    }

    async fn list_conversation_turns(
        &self,
        channel_id: &ChannelId,
        limit: u32,
    ) -> CowResult<Vec<ConversationTurn>> {
        self.store.list_conversation_turns(channel_id, limit).await
    }

    async fn conversation_settings(
        &self,
        channel_id: &ChannelId,
    ) -> CowResult<ConversationSettings> {
        self.conversations.settings(channel_id).await
    }

    async fn update_conversation_settings(
        &self,
        channel_id: &ChannelId,
        update: &ConversationSettingsUpdate,
    ) -> CowResult<ConversationSettings> {
        self.conversations.update_settings(channel_id, update).await
    }

    async fn conversation_context(&self, channel_id: &ChannelId) -> CowResult<ConversationContext> {
        self.conversations.context(channel_id).await
    }

    async fn conversation_context_preview(
        &self,
        channel_id: &ChannelId,
        agent_id: &AgentId,
        draft: Option<&str>,
        platform_context: Option<&str>,
        plan_mode: bool,
        tools: &[ToolDefinition],
    ) -> CowResult<ConversationPreview> {
        self.preview
            .conversation(
                channel_id,
                agent_id,
                draft,
                platform_context,
                plan_mode,
                tools,
            )
            .await
    }

    async fn task_run_context_preview(
        &self,
        run_id: &RunId,
        model: &str,
        tools: &[ToolDefinition],
    ) -> CowResult<Option<TaskRunPreview>> {
        self.preview.task_run(run_id, model, tools).await
    }

    async fn list_run_prompt_snapshots(
        &self,
        run_id: &RunId,
    ) -> CowResult<Vec<PromptSnapshotSummary>> {
        self.prompt_snapshots.list_for_run(run_id).await
    }

    async fn list_recent_prompt_snapshots(
        &self,
        limit: u32,
    ) -> CowResult<Vec<PromptSnapshotSummary>> {
        self.prompt_snapshots.list_recent(limit).await
    }

    async fn prompt_snapshot(&self, llm_call_id: &str) -> CowResult<Option<PromptSnapshotDetail>> {
        self.prompt_snapshots.detail(llm_call_id).await
    }

    async fn prompt_snapshot_settings(&self) -> CowResult<PromptSnapshotSettings> {
        self.prompt_snapshots.settings().await
    }

    async fn update_prompt_snapshot_settings(
        &self,
        enabled: Option<bool>,
        retention_days: Option<u32>,
    ) -> CowResult<PromptSnapshotSettings> {
        self.prompt_snapshots
            .update_settings(enabled, retention_days)
            .await
    }

    async fn purge_prompt_snapshots(&self) -> CowResult<u64> {
        self.prompt_snapshots.sweep().await
    }

    async fn clear_conversation_context(&self, channel_id: &ChannelId) -> CowResult<u64> {
        // A turn in flight would append to the branch just excluded.
        self.channel_agents.cancel_channel_turns(channel_id);
        self.conversations.clear_context(channel_id).await
    }

    async fn clear_conversation_participant_context(
        &self,
        channel_id: &ChannelId,
        agent_id: &AgentId,
    ) -> CowResult<u64> {
        self.conversations
            .clear_participant_context(channel_id, agent_id)
            .await
    }

    async fn memory_notes(&self, channel_id: Option<&ChannelId>) -> CowResult<MemoryNotes> {
        let (workspace, conversation) = self.memory.notes(channel_id).await?;
        Ok(MemoryNotes {
            workspace,
            conversation,
        })
    }

    async fn save_workspace_note(&self, content: &str) -> CowResult<NoteSave> {
        self.memory.save_workspace_note(content).await
    }

    async fn save_conversation_note(
        &self,
        channel_id: &ChannelId,
        content: &str,
    ) -> CowResult<NoteSave> {
        self.memory
            .save_conversation_note(channel_id, content)
            .await
    }

    async fn delete_conversation_note(&self, channel_id: &ChannelId) -> CowResult<u64> {
        self.memory.delete_conversation_note(channel_id).await
    }

    async fn memory_settings(&self) -> CowResult<MemorySettings> {
        self.memory.settings().await
    }

    async fn update_memory_settings(
        &self,
        update: &MemorySettingsUpdate,
    ) -> CowResult<MemorySettings> {
        self.memory.update_settings(update).await
    }

    async fn list_memory_entries(&self, filter: &MemoryFilter) -> CowResult<Vec<MemoryEntry>> {
        self.memory.list_entries(filter).await
    }

    async fn add_memory_entry(&self, new: NewMemory) -> CowResult<MemorySave> {
        self.memory.add_entry(new).await
    }

    async fn update_memory_entry(&self, id: &str, update: &MemoryUpdate) -> CowResult<MemorySave> {
        self.memory.update_entry(id, update).await
    }

    async fn approve_memory_entry(&self, id: &str) -> CowResult<MemoryEntry> {
        self.memory.approve_entry(id).await
    }

    async fn dismiss_memory_entry(&self, id: &str) -> CowResult<MemoryEntry> {
        self.memory.dismiss_entry(id).await
    }

    async fn archive_memory_entry(&self, id: &str) -> CowResult<MemoryEntry> {
        self.memory.archive_entry(id).await
    }

    async fn delete_memory_entry(&self, id: &str) -> CowResult<u64> {
        self.memory.delete_entry(id).await
    }

    async fn preview_memory_recall(
        &self,
        channel_id: Option<&ChannelId>,
        agent_id: &AgentId,
        query: &str,
    ) -> CowResult<Option<RecalledMemory>> {
        self.memory
            .preview_recall(channel_id, agent_id, query)
            .await
    }

    // ---- from local/tasks.rs ----
    async fn create_task(&self, task: &NewTask) -> CowResult<Task> {
        let mut model = Task::new(task.description.clone(), task.expected_output.clone())
            .assign_to(task.assignee.clone());
        if let Some(channel_id) = &task.channel_id {
            model = model.with_channel(channel_id.clone());
        }
        self.tasks
            .create(
                &self.session.workspace.id,
                task.channel_id.as_ref(),
                &model,
                AssignmentRequester::User(self.session.user.id.0.clone()),
                task.approval_level,
            )
            .await?;
        Ok(model)
    }

    async fn list_tasks(&self) -> CowResult<Vec<Task>> {
        self.tasks.list(&self.session.workspace.id).await
    }

    async fn list_run_tasks(&self, task_id: &TaskId) -> CowResult<Vec<Task>> {
        self.tasks.list_run_tasks(task_id).await
    }

    async fn get_task(&self, task_id: &TaskId) -> CowResult<Option<Task>> {
        self.tasks.get(task_id).await
    }

    async fn cancel_task(&self, task_id: &TaskId, reason: &str) -> CowResult<()> {
        self.tasks.cancel(task_id, reason).await
    }

    async fn cancel_turn(&self, turn_id: &TurnId) -> CowResult<bool> {
        // Every turn the client starts — conversation, group, channel, and task
        // run — registers with this one runner, so one lookup covers them all.
        Ok(self.channel_agents.cancel_turn(turn_id))
    }

    async fn archive_task(&self, task_id: &TaskId) -> CowResult<Task> {
        self.tasks.set_archived(task_id, true).await
    }

    async fn unarchive_task(&self, task_id: &TaskId) -> CowResult<Task> {
        self.tasks.set_archived(task_id, false).await
    }

    async fn approve_task_plan(&self, task_id: &TaskId) -> CowResult<Task> {
        self.tasks.approve_plan(task_id).await
    }

    async fn answer_question(
        &self,
        assignment_id: &AssignmentId,
        answer: &str,
    ) -> CowResult<Assignment> {
        let answer = answer.trim();
        if answer.is_empty() {
            return Err(CowError::Task(
                "an answer cannot be empty; cancel the task instead".to_string(),
            ));
        }
        // The question is in the assignment's last `needs_input` event, and the
        // answer goes back through the same resume the scheduler's wake path
        // uses, so a parked agent continues on a new attempt with it in context
        // (ADR-0086).
        let assignment = self.assignments.get(assignment_id).await?.ok_or_else(|| {
            CowError::NotFound(format!("assignment '{assignment_id}' was not found"))
        })?;
        if assignment.status != AssignmentStatus::NeedsInput {
            return Err(CowError::Task(format!(
                "assignment '{}' is not waiting for an answer",
                assignment.id
            )));
        }
        if !self.may_answer(&assignment) {
            return Err(CowError::Config(
                "only the person or agent this task was asked for can answer it".to_string(),
            ));
        }
        self.assignments
            .resume(assignment_id, Some(answer.to_string()))
            .await
    }

    async fn list_assignments(&self, task_id: &TaskId) -> CowResult<Vec<Assignment>> {
        self.assignments.list_for_task(task_id).await
    }

    async fn list_runs(&self, task_id: &TaskId) -> CowResult<Vec<Run>> {
        self.store.list_runs(task_id).await
    }

    async fn get_run(&self, run_id: &RunId) -> CowResult<Option<Run>> {
        self.store.get_run(run_id).await
    }

    async fn list_tool_calls(&self, run_id: &RunId) -> CowResult<Vec<ToolCallRecord>> {
        self.store.list_tool_calls(run_id).await
    }

    async fn list_assignment_events(
        &self,
        assignment_id: &AssignmentId,
    ) -> CowResult<Vec<AssignmentEvent>> {
        self.assignments.events(assignment_id).await
    }

    async fn list_audit_events(
        &self,
        limit: u32,
        source: Option<&str>,
    ) -> CowResult<Vec<AuditEvent>> {
        self.store
            .list_audit_events_by_source(&self.session.workspace.id, source, limit)
            .await
    }

    async fn usage_report(
        &self,
        range: UsageRange,
        group_by: UsageGroupBy,
    ) -> CowResult<UsageReport> {
        self.store
            .usage_report(&self.session.workspace.id, range, group_by)
            .await
    }

    async fn list_permission_rules(&self) -> CowResult<Vec<PermissionRule>> {
        self.permissions.list().await
    }

    async fn create_permission_rule(
        &self,
        tool: &str,
        command: Option<&str>,
        decision: RuleDecision,
    ) -> CowResult<PermissionRule> {
        self.permissions.create(tool, command, decision).await
    }

    async fn set_permission_rule_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> CowResult<PermissionRule> {
        self.permissions.set_enabled(id, enabled).await
    }

    async fn delete_permission_rule(&self, id: &str) -> CowResult<()> {
        self.permissions.delete(id).await
    }

    async fn workspace_policy(&self) -> CowResult<WorkspacePolicy> {
        self.permissions.policy().await
    }

    async fn set_bypass_critical(
        &self,
        bypass_critical: BypassCritical,
    ) -> CowResult<WorkspacePolicy> {
        self.permissions.set_bypass_critical(bypass_critical).await
    }

    async fn pending_approvals(&self) -> CowResult<Vec<Approval>> {
        self.approvals.pending_for_workspace().await
    }

    async fn decide_approval(
        &self,
        approval_id: &ApprovalId,
        approved: bool,
    ) -> CowResult<Approval> {
        let status = if approved {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Rejected
        };
        self.approvals
            .decide(approval_id, status, &self.session.user.id.0)
            .await
    }

    async fn decide_approval_for_session(
        &self,
        approval_id: &ApprovalId,
        approved: bool,
    ) -> CowResult<Approval> {
        let status = if approved {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Rejected
        };
        let (approval, _remembered) = self
            .approvals
            .decide_for_session(approval_id, status, &self.session.user.id.0)
            .await?;
        Ok(approval)
    }

    async fn session_decisions(&self) -> CowResult<Vec<SessionDecisionView>> {
        Ok(self
            .session_decisions
            .entries()
            .into_iter()
            .map(|entry| SessionDecisionView {
                key: entry.key,
                decision: entry.decision,
            })
            .collect())
    }

    async fn clear_session_decisions(&self) -> CowResult<()> {
        self.session_decisions.clear();
        Ok(())
    }

    async fn list_templates(&self) -> CowResult<Vec<TemplateDocument>> {
        self.templates.list().await
    }

    async fn get_template(&self, id: &str) -> CowResult<Option<TemplateDocument>> {
        self.templates.get(id).await
    }

    async fn save_template(&self, document: &TemplateDocument) -> CowResult<()> {
        self.templates.save(document).await
    }

    async fn delete_template(&self, id: &str) -> CowResult<()> {
        self.templates.delete(id).await
    }

    async fn import_template(&self, json: &str) -> CowResult<TemplateDocument> {
        self.templates.import_json(json).await
    }

    async fn export_template(&self, id: &str) -> CowResult<String> {
        let document = self
            .templates
            .get(id)
            .await?
            .ok_or_else(|| CowError::Config(format!("template '{id}' was not found")))?;
        TemplateService::export_json(&document)
    }

    // ---- from local/integrations.rs ----
    async fn instantiate_agents(&self, template_id: &str) -> CowResult<Vec<AgentProfile>> {
        self.templates
            .instantiate_agents(&self.session.workspace.id, template_id)
            .await
    }

    async fn request_task_worktree(
        &self,
        task_id: &TaskId,
        project_id: &str,
        project_path: &str,
        base_branch: &str,
    ) -> CowResult<TaskWorktree> {
        self.request_worktree(task_id, project_id, project_path, base_branch)
            .await
    }

    async fn set_worktree_status_comment(
        &self,
        task_id: &TaskId,
        comment: &str,
    ) -> CowResult<TaskWorktree> {
        self.worktrees.set_status_comment(task_id, comment).await
    }

    async fn list_agents(&self) -> CowResult<Vec<AgentProfile>> {
        self.store.list_agents(&self.session.workspace.id).await
    }

    async fn update_agent(&self, update: &AgentUpdate) -> CowResult<AgentProfile> {
        self.agents
            .update_agent(&self.session.workspace.id, update)
            .await
    }

    async fn list_members(&self) -> CowResult<Vec<MemberView>> {
        // One person, and the membership row bootstrap wrote says so. Reading
        // it beats returning an empty list, which would look like a workspace
        // nobody can be in.
        let mut members = Vec::new();
        for membership in self.store.list_members(&self.session.workspace.id).await? {
            let Some(user) = self.store.get_user(&membership.user_id).await? else {
                continue;
            };
            members.push(MemberView {
                user_id: user.id,
                name: user.name,
                email: user.email,
                role: membership.role,
                // There is nobody else here to manage.
                manageable: false,
            });
        }
        Ok(members)
    }

    async fn set_member_role(&self, user_id: &UserId, role: Role) -> CowResult<MemberView> {
        // A local workspace has exactly one member, so changing a role is never
        // a thing to do here: refusing names the reason instead of pretending.
        let _ = (user_id, role);
        Err(no_members_to_manage())
    }

    async fn remove_member(&self, user_id: &UserId) -> CowResult<()> {
        let _ = user_id;
        Err(no_members_to_manage())
    }

    async fn list_invites(&self) -> CowResult<Vec<InviteView>> {
        // Unlike the writes below, an empty list is true: nobody is invited to
        // a workspace with one person in it.
        Ok(Vec::new())
    }

    async fn create_invite(&self, role: Role) -> CowResult<InviteGrant> {
        let _ = role;
        Err(no_invites())
    }

    async fn revoke_invite(&self, invite_id: &str) -> CowResult<()> {
        let _ = invite_id;
        Err(no_invites())
    }

    async fn accept_invite(&self, token: &str) -> CowResult<RemoteWorkspace> {
        let _ = token;
        Err(no_invites())
    }

    async fn list_integrations(&self) -> CowResult<Vec<IntegrationView>> {
        let records = self
            .store
            .list_integrations(&self.session.workspace.id)
            .await?;
        let mut views = Vec::with_capacity(records.len());
        for record in records {
            views.push(IntegrationView {
                supported: supported_locally(record.kind),
                binding_count: self
                    .store
                    .list_integration_bindings(&record.id)
                    .await?
                    .len(),
                id: record.id,
                workspace_id: record.workspace_id.0,
                kind: record.kind,
                label: record.label,
                created_at: record.created_at,
                revoked_at: record.revoked_at,
            });
        }
        Ok(views)
    }

    async fn create_integration(
        &self,
        request: &NewIntegrationRequest,
    ) -> CowResult<IntegrationView> {
        let label = request.label.trim();
        if label.is_empty() {
            return Err(CowError::Config("an integration needs a label".into()));
        }
        if !request.config.is_object() {
            return Err(CowError::Config(
                "config must be a JSON object; its shape depends on the adapter".into(),
            ));
        }
        let new = NewIntegration::new(
            &self.session.workspace.id,
            request.kind,
            label,
            request.config.to_string(),
        );
        self.store.create_integration(&new).await?;
        let record = self
            .store
            .get_integration(&new.id)
            .await?
            .ok_or_else(|| CowError::NotFound("the integration was not found".into()))?;
        Ok(IntegrationView {
            supported: supported_locally(record.kind),
            binding_count: 0,
            id: record.id,
            workspace_id: record.workspace_id.0,
            kind: record.kind,
            label: record.label,
            created_at: record.created_at,
            revoked_at: record.revoked_at,
        })
    }

    async fn revoke_integration(&self, id: &IntegrationId) -> CowResult<()> {
        let Some(record) = self.store.get_integration(id).await? else {
            return Err(CowError::NotFound("the integration was not found".into()));
        };
        if record.workspace_id != self.session.workspace.id {
            return Err(CowError::NotFound("the integration was not found".into()));
        }
        self.store.revoke_integration(id).await?;
        Ok(())
    }

    async fn list_integration_bindings(&self, id: &IntegrationId) -> CowResult<Vec<BindingView>> {
        let bindings = self.store.list_integration_bindings(id).await?;
        let mut views = Vec::with_capacity(bindings.len());
        for binding in bindings {
            views.push(self.binding_view_with_askers(binding).await?);
        }
        Ok(views)
    }

    async fn bind_integration_channel(
        &self,
        id: &IntegrationId,
        binding: &NewBinding,
    ) -> CowResult<BindingView> {
        let Some(record) = self.store.get_integration(id).await? else {
            return Err(CowError::NotFound("the integration was not found".into()));
        };
        if record.workspace_id != self.session.workspace.id {
            return Err(CowError::NotFound("the integration was not found".into()));
        }
        let external_id = binding.external_id.trim();
        if external_id.is_empty() {
            return Err(CowError::Config(
                "a binding needs the platform's conversation id".into(),
            ));
        }
        // A binding is a write path into a channel, so it may only point at a
        // channel this workspace owns.
        let channel_workspace = self.store.channel_workspace(&binding.channel_id).await?;
        if channel_workspace.as_ref() != Some(&self.session.workspace.id) {
            return Err(CowError::NotFound("the channel was not found".into()));
        }
        if let Some(agent_id) = &binding.agent_id {
            if !self
                .store
                .agent_in_workspace(agent_id, &self.session.workspace.id)
                .await?
            {
                return Err(CowError::NotFound("the agent was not found".into()));
            }
        }

        let stored = IntegrationBinding {
            integration_id: id.clone(),
            external_id: external_id.to_string(),
            channel_id: binding.channel_id.clone(),
            agent_id: binding.agent_id.clone(),
        };
        self.store.bind_integration_channel(&stored).await?;
        self.binding_view_with_askers(stored).await
    }

    async fn unbind_integration_channel(
        &self,
        id: &IntegrationId,
        external_id: &str,
    ) -> CowResult<()> {
        if !self
            .store
            .unbind_integration_channel(id, external_id)
            .await?
        {
            return Err(CowError::NotFound("the binding was not found".into()));
        }
        Ok(())
    }

    async fn list_integration_askers(
        &self,
        id: &IntegrationId,
        external_id: &str,
    ) -> CowResult<Vec<AskerView>> {
        self.require_binding(id, external_id).await?;
        self.asker_views(&self.session.workspace.id, id, external_id)
            .await
    }

    async fn add_integration_asker(
        &self,
        id: &IntegrationId,
        external_id: &str,
        user_id: &UserId,
    ) -> CowResult<Vec<AskerView>> {
        self.require_binding(id, external_id).await?;
        self.require_workspace_member(user_id).await?;
        self.store
            .add_integration_asker(id, external_id, user_id)
            .await?;
        self.asker_views(&self.session.workspace.id, id, external_id)
            .await
    }

    async fn remove_integration_asker(
        &self,
        id: &IntegrationId,
        external_id: &str,
        user_id: &UserId,
    ) -> CowResult<Vec<AskerView>> {
        self.require_binding(id, external_id).await?;
        let owner = self.store.first_owner(&self.session.workspace.id).await?;
        if owner.as_ref() == Some(user_id) {
            return Err(CowError::Config(
                "the workspace owner always may ask and cannot be removed".into(),
            ));
        }
        if !self
            .store
            .remove_integration_asker(id, external_id, user_id)
            .await?
        {
            return Err(CowError::NotFound("that asker was not on the list".into()));
        }
        self.asker_views(&self.session.workspace.id, id, external_id)
            .await
    }

    async fn list_automations(&self) -> CowResult<Vec<Automation>> {
        LocalClient::list_automations_impl(self).await
    }

    async fn get_automation(&self, id: &AutomationId) -> CowResult<Option<Automation>> {
        LocalClient::get_automation_impl(self, id).await
    }

    async fn create_automation(&self, new: &NewAutomation) -> CowResult<Automation> {
        LocalClient::create_automation_impl(self, new).await
    }

    async fn update_automation(
        &self,
        id: &AutomationId,
        update: &AutomationUpdate,
    ) -> CowResult<Automation> {
        LocalClient::update_automation_impl(self, id, update).await
    }

    async fn delete_automation(&self, id: &AutomationId) -> CowResult<()> {
        LocalClient::delete_automation_impl(self, id).await
    }

    async fn list_automation_runs(
        &self,
        id: &AutomationId,
        limit: u32,
    ) -> CowResult<Vec<AutomationRun>> {
        LocalClient::list_automation_runs_impl(self, id, limit).await
    }

    async fn run_automation_now(&self, id: &AutomationId) -> CowResult<AutomationRun> {
        LocalClient::run_automation_now_impl(self, id).await
    }

    async fn retry_automation_delivery(
        &self,
        id: &AutomationId,
        run_id: &cowbot_core::automation::AutomationRunId,
    ) -> CowResult<AutomationRun> {
        LocalClient::retry_automation_delivery(self, id, run_id).await
    }

    async fn test_automation_precheck(
        &self,
        precheck: &cowbot_core::automation::AutomationPrecheck,
    ) -> CowResult<crate::PrecheckOutcome> {
        self.test_automation_precheck_impl(precheck).await
    }

    // ---- from local/automations.rs ----
    /// A local workspace charges nobody, so its wallet is always free.
    ///
    /// Answering rather than erroring keeps the credits screen's code path one
    /// shape; the desktop hides the screen in local mode because the wallet it
    /// draws has no meaning there.
    async fn credit(&self, _limit: u32, _offset: u32) -> CowResult<CreditStatement> {
        Ok(CreditStatement {
            credit: CreditView::free(),
            total: 0,
            entries: Vec::new(),
        })
    }

    /// There is no wallet to top up locally, and saying so is clearer than
    /// pretending a code was applied.
    async fn redeem_code(&self, _code: &str) -> CowResult<CreditView> {
        Err(CowError::Config(
            "a local workspace has no credit to redeem".into(),
        ))
    }
}
