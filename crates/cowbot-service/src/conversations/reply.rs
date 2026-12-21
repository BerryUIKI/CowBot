//! Reply paths for conversation turns: single-agent, group routing, and
//! settlement (ADR-0030, ADR-0032).

use super::*;

impl ConversationService {
    /// Answer `message` in a conversation.
    ///
    /// The participant count is authoritative: one participant is served by the
    /// single-agent path (imported rows with a stale mode included), and two or
    /// more use group routing.
    pub async fn reply(
        &self,
        channel_id: &ChannelId,
        message: &ChannelMessage,
        llm: Arc<dyn LlmProvider>,
        tools: ToolRegistry,
        options: &ChannelTurnOptions,
    ) -> CowResult<ChannelTurnReport> {
        let channel = self.conversation_channel(channel_id).await?;
        let mut settings = self.settings(channel_id).await?;
        let participants = self.load_participants(&channel).await?;
        if !participants.is_empty() {
            self.prepare_worktree(&channel, &mut settings).await?;
        }
        let asked_by = match &message.sender {
            Sender::User(user_id) => self
                .store
                .connector_attribution(
                    &self.workspace_id,
                    &channel.id,
                    &cowbot_core::identity::UserId::new(user_id.clone()),
                )
                .await
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, "could not read a connector attribution");
                    None
                }),
            _ => None,
        };
        match participants.len() {
            0 => {
                self.channels
                    .post_system_notice(
                        &channel.id,
                        "This conversation has no agent participant. Create a new conversation.",
                    )
                    .await?;
                let mut report = ChannelTurnReport::default();
                if settings.mode == ConversationMode::Group {
                    let turn = ConversationTurn::new(
                        channel.id.clone(),
                        message.id.clone(),
                        RouteSource::Silent,
                    );
                    self.record_turn(&turn).await?;
                    report.route = Some(turn.source);
                    report.turn_id = Some(turn.id);
                }
                Ok(report)
            }
            1 => {
                let context = ReplyContext {
                    channel: &channel,
                    settings: &settings,
                    participants: &participants,
                    asked_by,
                };
                self.reply_single(&context, message, llm, tools, options)
                    .await
            }
            _ => {
                let context = ReplyContext {
                    channel: &channel,
                    settings: &settings,
                    participants: &participants,
                    asked_by,
                };
                self.reply_group(&context, message, llm, tools, options)
                    .await
            }
        }
    }

    pub(super) async fn reply_single(
        &self,
        context: &ReplyContext<'_>,
        message: &ChannelMessage,
        llm: Arc<dyn LlmProvider>,
        tools: ToolRegistry,
        options: &ChannelTurnOptions,
    ) -> CowResult<ChannelTurnReport> {
        let channel = context.channel;
        let settings = context.settings;
        let participants = context.participants;
        let Some(agent) = participants.first() else {
            self.channels
                .post_system_notice(
                    &channel.id,
                    "This conversation has no agent participant. Create a new conversation.",
                )
                .await?;
            return Ok(ChannelTurnReport::default());
        };
        let agents = self.store.list_agents(&self.workspace_id).await?;
        let counter = token_counter_for_model(&settings.model);
        let platform_context = self
            .worktree_platform_context(settings, options.platform_context.as_deref())
            .await;

        // A single-participant conversation has no routing step, so nothing
        // checks the branch after routing the way the group path does. This is
        // the only place a budget can be enforced, and it has to be here rather
        // than in each caller: the desktop runs the same turn, and a check that
        // lives in one transport lets the other overrun (ADR-0055).
        //
        // The window comes from the caller because the service does not own
        // model metadata. A caller that passes none — the CLI, the server's
        // executor — is saying it cannot tell us, and the check is skipped
        // rather than guessed, matching the group capacity gate.
        if let Some(capacity) = options
            .participant_capacity
            .iter()
            .find(|capacity| capacity.agent_id == agent.id)
        {
            let window = capacity.usable_window;
            if window > 0 {
                let pending = counter.count_message(message.content.trim());
                let mut projection = self
                    .branch_projection(
                        counter.as_ref(),
                        channel,
                        agent,
                        participants,
                        None,
                        platform_context.as_deref(),
                        &options.where_from,
                        &agents,
                        capacity.tool_tokens,
                    )
                    .await?;
                let percent = context_usage_state(
                    projection.total_tokens().saturating_add(pending),
                    Some(window),
                )
                .0;
                let crosses =
                    percent.is_some_and(|percent| percent >= settings.compact_threshold as f32);
                let mut notice = None;
                if settings.auto_compact && crosses {
                    match self
                        .compact_branch(channel, agent, llm.clone(), &settings.model, false)
                        .await
                    {
                        Ok(outcome) if outcome.compacted => {
                            self.channels
                                .post_system_notice(
                                    &channel.id,
                                    &format!("Context compacted automatically for {}.", agent.name),
                                )
                                .await?;
                            // The branch changed under us; the check below needs
                            // the new size.
                            projection = self
                                .branch_projection(
                                    counter.as_ref(),
                                    channel,
                                    agent,
                                    participants,
                                    None,
                                    platform_context.as_deref(),
                                    &options.where_from,
                                    &agents,
                                    capacity.tool_tokens,
                                )
                                .await?;
                        }
                        Ok(outcome) if outcome.in_progress => {
                            notice = Some(
                                "its context is being compacted; try again shortly".to_string(),
                            );
                        }
                        Ok(outcome) if outcome.invalid_sequences => {
                            notice = Some(
                                "its context branch cannot be compacted; start a new conversation \
                                 or re-import the workspace"
                                    .to_string(),
                            );
                        }
                        Ok(_) => {}
                        Err(error) => {
                            // Automatic compaction is an optimization. A provider
                            // or store failure must not abort the user's turn; the
                            // capacity check below decides.
                            tracing::warn!(
                                error = %error,
                                agent = %agent.name,
                                "Automatic compaction failed; answering without it"
                            );
                        }
                    }
                }
                if projection.total_tokens().saturating_add(pending) >= window {
                    let notice = match notice {
                        Some(detail) => format!("No reply was posted: {}.", detail),
                        None => "This conversation's context is full. Compact the context, \
                                 clear it, or start a new conversation before sending."
                            .to_string(),
                    };
                    self.channels
                        .post_system_notice(&channel.id, &notice)
                        .await?;
                    return Ok(ChannelTurnReport {
                        skipped: vec![agent.id.clone()],
                        ..ChannelTurnReport::default()
                    });
                }
            }
        }

        // The user message enters the branch before assembly, so the model
        // request is exactly the active branch plus a fresh system prompt.
        let mut user_entry = ContextEntry::new(
            channel.id.clone(),
            agent.id.clone(),
            ContextRole::User,
            message.content.trim(),
        );
        user_entry.recount();
        self.store.append_context_entry(&user_entry).await?;

        let entries = self
            .store
            .list_context_entries(&channel.id, &agent.id)
            .await?;
        let memory = self
            .memory
            .recall_for_prompt_memory(Some(&channel.id), &agent.id, message.content.trim())
            .await;
        let assembled = assemble_conversation_messages(
            counter.as_ref(),
            agent,
            &options.where_from,
            &agents,
            platform_context.as_deref(),
            &entries,
            memory.as_ref().map(|memory| memory.block.as_str()),
        );
        let snapshot_context =
            snapshot_context_for(&assembled.slots, memory.as_ref(), counter.as_ref());
        let messages = assembled.messages;

        let mut task = Task::new(
            message.content.trim(),
            "A concise reply addressed to the user in this conversation.",
        )
        .assign_to(agent.id.clone())
        .in_channel(channel.id.clone())
        .from_source(TaskSource::ConversationTurn);
        if let Some(attribution) = &context.asked_by {
            task = task.with_asked_by(attribution.clone());
        }
        let task_id = task.id.clone();

        let requester = match &message.sender {
            Sender::User(id) => AssignmentRequester::User(id.clone()),
            _ => AssignmentRequester::System,
        };
        let mut scheduler = AssignmentScheduler::new(
            self.store.clone(),
            self.bus.clone(),
            self.workspace_id.clone(),
            options.max_concurrency,
        )
        .with_scope()
        .with_model_permissions(options.use_model_permissions)
        .with_session_decisions(self.session_decisions.clone())
        .with_turns(self.turns.clone())
        .with_worktrees(Some(self.worktrees.clone()));
        scheduler.register_agent(agent.clone(), llm.clone(), tools, settings.model.clone());

        let mut run_options = CrewRunOptions {
            approval_level: options.approval_level,
            channel_id: Some(channel.id.clone()),
            max_concurrency: options.max_concurrency,
            use_model_permissions: options.use_model_permissions,
            capture_plan_task: None,
            approval_timeout: options.approval_timeout,
        };
        if options.approval_level == ApprovalLevel::PlanOnly {
            run_options.capture_plan_task = Some(task.id.clone());
        }
        scheduler
            .enqueue_conversation_turn(
                &task,
                ConversationTurnRequest {
                    messages,
                    channel_id: channel.id.clone(),
                    agent_id: agent.id.clone(),
                    snapshot_context,
                    record_context: true,
                    // A single conversation has no peers to cross-talk with.
                    cleanup: None,
                },
                requester,
                AssignmentOrigin::User,
                &run_options,
            )
            .await?;

        let outcome = scheduler.run_until_idle().await;
        // The turn runner posts a conversation reply with its text and its
        // stopped marker, so this path only needs the text for memory
        // extraction (ADR-0041).
        let reply = self.store.task_output(&task_id).await?;
        outcome?;

        // A settled turn may contribute pending memory candidates. Extraction
        // is opt-in and best-effort, so it never changes the reply outcome.
        if let Some(reply) = reply {
            self.memory
                .extract_after_turn(
                    channel,
                    llm,
                    &settings.model,
                    message.content.trim(),
                    &reply,
                    Some(&agent.id),
                    &message.id,
                )
                .await;
        }

        Ok(ChannelTurnReport {
            agents: vec![agent.id.clone()],
            unknown_mentions: Vec::new(),
            tasks: vec![task_id],
            ..ChannelTurnReport::default()
        })
    }
}
