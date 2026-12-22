//! Group conversation reply paths and settlement (ADR-0032).

use super::*;

/// Outcomes of one group drain, in settle order.
#[derive(Default)]
struct GroupSettlement {
    replied: Vec<AgentId>,
    failed: Vec<AgentId>,
    /// Reply text posted by each agent, in settle order.
    replies: Vec<(AgentId, String)>,
}

/// One settled group task and what was posted for it.
struct SettledGroupReply {
    agent_id: AgentId,
    replied: bool,
    content: Option<String>,
}

impl ConversationService {
    /// Route one group message and fan it out to its responders.
    ///
    /// Explicit mentions always win. Without a mention the default responder
    /// answers; the model router arrives in M3.4 behind `router_enabled`.
    pub(super) async fn reply_group(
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
        let counter = token_counter_for_model(&settings.model);
        if participants.is_empty() {
            self.channels
                .post_system_notice(
                    &channel.id,
                    "This conversation has no available participants. Create a new group \
                     conversation.",
                )
                .await?;
            let turn =
                ConversationTurn::new(channel.id.clone(), message.id.clone(), RouteSource::Silent);
            self.record_turn(&turn).await?;
            return Ok(ChannelTurnReport {
                route: Some(turn.source),
                turn_id: Some(turn.id),
                ..ChannelTurnReport::default()
            });
        }
        let agents = self.store.list_agents(&self.workspace_id).await?;

        // Every participant stays current for later turns, including the ones
        // that do not answer this message.
        for participant in participants {
            let mut entry = ContextEntry::new(
                channel.id.clone(),
                participant.id.clone(),
                ContextRole::User,
                message.content.trim(),
            );
            entry.recount();
            self.store.append_context_entry(&entry).await?;
        }

        let resolution = resolve_mentions(&message.content, participants);
        let unknown = resolution.unknown.clone();
        let mut turn =
            ConversationTurn::new(channel.id.clone(), message.id.clone(), RouteSource::Silent);
        turn.unknown_mentions = unknown.clone();
        let mut skipped = Vec::new();
        let mut auto_compacted = Vec::new();

        let selected = if !resolution.agents.is_empty() {
            turn.source = RouteSource::Mention;
            if !resolution.unknown.is_empty() {
                self.post_participant_notice(channel, &resolution.unknown, participants)
                    .await?;
            }
            resolution.agents
        } else if !resolution.unknown.is_empty() {
            turn.source = RouteSource::Unmatched;
            self.post_participant_notice(channel, &resolution.unknown, participants)
                .await?;
            self.record_turn(&turn).await?;
            return Ok(ChannelTurnReport {
                unknown_mentions: unknown,
                route: Some(turn.source),
                turn_id: Some(turn.id),
                ..ChannelTurnReport::default()
            });
        } else {
            // An explicit mention always wins above. What happens next follows
            // the conversation's routing mode (ADR-0042).
            let mut routed = None;
            if settings.routing_mode == RoutingMode::Rotation {
                let last = last_group_speaker(&self.store, channel, participants).await?;
                match next_rotation(
                    participants,
                    |agent| agent.id.clone(),
                    &settings.muted_participants,
                    last.as_ref(),
                ) {
                    Some(agent) => {
                        turn.source = RouteSource::Rotation;
                        turn.reason = Some(rotation_reason(settings.muted_participants.len()));
                        routed = Some(vec![agent.clone()]);
                    }
                    None => {
                        turn.source = RouteSource::Silent;
                        turn.reason =
                            Some("Every participant is muted, so nobody answered.".to_string());
                        self.record_turn(&turn).await?;
                        return Ok(ChannelTurnReport {
                            unknown_mentions: unknown,
                            route: Some(turn.source),
                            turn_id: Some(turn.id),
                            ..ChannelTurnReport::default()
                        });
                    }
                }
            } else if settings.routing_mode.uses_router(settings.router_enabled) {
                let decision = self
                    .route_with_model(channel, participants, message, llm.clone(), &settings.model)
                    .await?;
                turn.router_call_id = Some(decision.call_id.clone());
                if let Some(failure) = decision.failure {
                    turn.reason = Some(failure.clone());
                    let fallback = if resolve_default_responder(settings, participants)
                        .0
                        .is_some()
                    {
                        " Falling back to the default responder."
                    } else {
                        " The message was left unanswered."
                    };
                    self.channels
                        .post_system_notice(
                            &channel.id,
                            &format!("Routing failed: {failure}.{fallback}"),
                        )
                        .await?;
                } else {
                    turn.source = RouteSource::Router;
                    turn.reason = decision.reason;
                    routed = Some(decision.agents);
                }
            }

            match routed {
                Some(agents) => agents,
                None => {
                    let (responder, stale) = resolve_default_responder(settings, participants);
                    let Some(responder) = responder else {
                        turn.source = RouteSource::Silent;
                        self.record_turn(&turn).await?;
                        return Ok(ChannelTurnReport {
                            unknown_mentions: unknown,
                            route: Some(turn.source),
                            turn_id: Some(turn.id),
                            ..ChannelTurnReport::default()
                        });
                    };
                    if stale {
                        self.channels
                            .post_system_notice(
                                &channel.id,
                                &format!(
                                    "The configured default responder is no longer a participant; \
                                     {} answered instead.",
                                    responder.name
                                ),
                            )
                            .await?;
                    }
                    turn.source = RouteSource::Default;
                    vec![responder.clone()]
                }
            }
        };

        let default_name = resolve_default_responder(settings, participants)
            .0
            .map(|agent| agent.name.clone());
        let platform_context = self
            .worktree_platform_context(settings, options.platform_context.as_deref())
            .await;
        let platform = platform_context.as_deref();
        let capacities: HashMap<&AgentId, &ParticipantCapacity> = options
            .participant_capacity
            .iter()
            .map(|capacity| (&capacity.agent_id, capacity))
            .collect();

        let mut responders = Vec::new();
        for agent in &selected {
            let capacity = capacities.get(&agent.id);
            let window = capacity
                .map(|capacity| capacity.usable_window)
                .filter(|window| *window > 0);
            if let Some(window) = window {
                let tool_tokens = capacity.map(|capacity| capacity.tool_tokens).unwrap_or(0);
                let mut compaction_notice = None;
                let mut projection = self
                    .branch_projection(
                        counter.as_ref(),
                        channel,
                        agent,
                        participants,
                        default_name.as_deref(),
                        platform,
                        &options.where_from,
                        &agents,
                        tool_tokens,
                    )
                    .await?;
                let percent = context_usage_state(projection.total_tokens(), Some(window)).0;
                let crosses =
                    percent.is_some_and(|percent| percent >= settings.compact_threshold as f32);
                if settings.auto_compact && crosses {
                    match self
                        .compact_branch(channel, agent, llm.clone(), &settings.model, false)
                        .await
                    {
                        Ok(outcome) => {
                            if outcome.compacted {
                                auto_compacted.push(agent.name.clone());
                                // The branch changed under us; the capacity
                                // check below needs the new size.
                                projection = self
                                    .branch_projection(
                                        counter.as_ref(),
                                        channel,
                                        agent,
                                        participants,
                                        default_name.as_deref(),
                                        platform,
                                        &options.where_from,
                                        &agents,
                                        tool_tokens,
                                    )
                                    .await?;
                            } else if outcome.in_progress {
                                compaction_notice = Some(
                                    "its context is being compacted; try again shortly".to_string(),
                                );
                            } else if outcome.invalid_sequences {
                                compaction_notice = Some(
                                    "its context branch cannot be compacted; start a new \
                                     conversation or re-import the workspace"
                                        .to_string(),
                                );
                            }
                        }
                        Err(error) => {
                            // Automatic compaction is an optimization. A
                            // provider or store failure must not abort the
                            // user's turn; the capacity check below decides.
                            tracing::warn!(
                                error = %error,
                                agent = %agent.name,
                                "Automatic compaction failed; answering without it"
                            );
                        }
                    }
                }
                if projection.total_tokens() >= window {
                    skipped.push(agent.id.clone());
                    let notice = match compaction_notice {
                        Some(detail) => format!("{} was skipped because {}.", agent.name, detail),
                        None => format!(
                            "{} was skipped because its context is full. Clear or compact \
                             its context to include it again.",
                            agent.name
                        ),
                    };
                    self.channels
                        .post_system_notice(&channel.id, &notice)
                        .await?;
                    continue;
                }
            }
            responders.push(agent.clone());
        }

        if !auto_compacted.is_empty() {
            self.channels
                .post_system_notice(
                    &channel.id,
                    &format!(
                        "Context compacted automatically for {}.",
                        auto_compacted.join(", ")
                    ),
                )
                .await?;
        }

        turn.selected_agents = responders
            .iter()
            .map(|agent| agent.id.clone())
            .collect::<Vec<_>>();
        if responders.is_empty() && !skipped.is_empty() {
            turn.reason = Some("every selected participant's context is full".to_string());
            self.channels
                .post_system_notice(
                    &channel.id,
                    "No participant had room to answer. Compact or clear a context branch and \
                     try again.",
                )
                .await?;
            self.record_turn(&turn).await?;
            return Ok(ChannelTurnReport {
                unknown_mentions: unknown,
                skipped,
                route: Some(turn.source),
                turn_id: Some(turn.id),
                ..ChannelTurnReport::default()
            });
        }

        let requester = match &message.sender {
            Sender::User(id) => AssignmentRequester::User(id.clone()),
            _ => AssignmentRequester::System,
        };
        let max_concurrency = responders.len().clamp(1, MAX_GROUP_PARTICIPANTS);
        let mut scheduler = AssignmentScheduler::new(
            self.store.clone(),
            self.bus.clone(),
            self.workspace_id.clone(),
            max_concurrency,
        )
        .with_scope()
        .with_model_permissions(options.use_model_permissions)
        .with_session_decisions(self.session_decisions.clone())
        .with_turns(self.turns.clone())
        .with_worktrees(Some(self.worktrees.clone()));
        let run_options = CrewRunOptions {
            approval_level: options.approval_level,
            channel_id: Some(channel.id.clone()),
            max_concurrency,
            use_model_permissions: options.use_model_permissions,
            capture_plan_task: None,
            approval_timeout: options.approval_timeout,
        };
        // Persist the route before the drain so the audit survives a restart
        // even when a run fails halfway through.
        self.store.insert_conversation_turn(&turn).await?;

        let mut tasks = Vec::new();
        // Every other participant's name, so a group reply that drifts into
        // another speaker's line is cut where that line begins (ADR-0042).
        let group_cleanup: Option<Vec<String>> = settings.reply_cleanup.then(|| {
            participants
                .iter()
                .map(|participant| participant.name.clone())
                .collect()
        });
        for agent in &responders {
            scheduler.register_agent(
                agent.clone(),
                llm.clone(),
                tools.clone(),
                settings.model.clone(),
            );
            let entries = self
                .store
                .list_context_entries(&channel.id, &agent.id)
                .await?;
            let memory = self
                .memory
                .recall_for_prompt_memory(Some(&channel.id), &agent.id, message.content.trim())
                .await;
            let assembled = assemble_group_messages(
                counter.as_ref(),
                agent,
                participants,
                default_name.as_deref(),
                platform,
                &options.where_from,
                &agents,
                &entries,
                memory.as_ref().map(|memory| memory.block.as_str()),
            );
            let snapshot_context =
                snapshot_context_for(&assembled.slots, memory.as_ref(), counter.as_ref());
            let messages = assembled.messages;
            let mut task = Task::new(
                message.content.trim(),
                "A concise reply addressed to the user in this group conversation.",
            )
            .in_channel(channel.id.clone())
            .assign_to(agent.id.clone())
            .from_source(TaskSource::ConversationTurn);
            if let Some(attribution) = &context.asked_by {
                task = task.with_asked_by(attribution.clone());
            }
            let mut task_options = run_options.clone();
            if options.approval_level == ApprovalLevel::PlanOnly {
                task_options.capture_plan_task = Some(task.id.clone());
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
                        cleanup: group_cleanup
                            .as_ref()
                            .map(|others| crate::turns::ReplyCleanup {
                                speaker: agent.name.clone(),
                                others: others.clone(),
                            }),
                    },
                    requester.clone(),
                    AssignmentOrigin::User,
                    &task_options,
                )
                .await?;
            tasks.push(task.id);
        }
        turn.task_ids = tasks.clone();
        self.store.update_conversation_turn(&turn).await?;
        self.bus
            .publish(Event::new(EventPayload::ConversationRouted(turn.clone())));

        // Replies post as their tasks settle, so fast agents answer without
        // waiting for the slowest participant.
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        let consumer = tokio::spawn(self.clone().consume_group_settlements(
            channel.clone(),
            participants.to_vec(),
            receiver,
        ));
        let outcome = scheduler.run_until_idle_observed(sender).await;
        let settlement = consumer
            .await
            .map_err(|error| CowError::Task(format!("reply poster failed: {error}")))?;
        if let Err(error) = outcome {
            tracing::warn!(
                error = %error,
                "Group turn finished with an error; task statuses are authoritative"
            );
        }

        turn.mirrored_at = Some(chrono::Utc::now());
        self.store.update_conversation_turn(&turn).await?;

        // One aggregate extraction per settled group turn. The entry is
        // conversation-shared because several participants may have answered.
        if !settlement.replies.is_empty() {
            let replies = settlement
                .replies
                .iter()
                .map(|(agent_id, content)| {
                    let name = participants
                        .iter()
                        .find(|participant| &participant.id == agent_id)
                        .map(|participant| participant.name.clone())
                        .unwrap_or_else(|| format!("Agent {}", agent_id.0));
                    format!("{name}: {content}")
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            self.memory
                .extract_after_turn(
                    channel,
                    llm,
                    &settings.model,
                    message.content.trim(),
                    &replies,
                    None,
                    &turn.id.0,
                )
                .await;
        }

        Ok(ChannelTurnReport {
            agents: responders
                .iter()
                .map(|agent| agent.id.clone())
                .collect::<Vec<_>>(),
            unknown_mentions: unknown,
            tasks,
            replied: settlement.replied,
            failed: settlement.failed,
            skipped,
            route: Some(turn.source),
            turn_id: Some(turn.id),
        })
    }

    async fn consume_group_settlements(
        self,
        channel: Channel,
        participants: Vec<AgentProfile>,
        mut receiver: tokio::sync::mpsc::UnboundedReceiver<TaskId>,
    ) -> GroupSettlement {
        let mut settlement = GroupSettlement::default();
        while let Some(task_id) = receiver.recv().await {
            match self
                .settle_group_task(&channel, &task_id, &participants)
                .await
            {
                Ok(Some(settled)) => {
                    if settled.replied {
                        settlement.replied.push(settled.agent_id.clone());
                        if let Some(content) = settled.content {
                            settlement.replies.push((settled.agent_id, content));
                        }
                    } else {
                        settlement.failed.push(settled.agent_id);
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(
                        error = %error,
                        task = %task_id.0,
                        "Failed to post a group reply"
                    );
                }
            }
        }
        settlement
    }

    async fn settle_group_task(
        &self,
        channel: &Channel,
        task_id: &TaskId,
        participants: &[AgentProfile],
    ) -> CowResult<Option<SettledGroupReply>> {
        let Some(task) = self.store.get_task(task_id).await? else {
            return Ok(None);
        };
        let Some(assignee) = task.assigned_agent.clone() else {
            return Ok(None);
        };
        let name = match participants.iter().find(|agent| agent.id == assignee) {
            Some(agent) => agent.name.clone(),
            None => self
                .store
                .get_agent(&assignee)
                .await?
                .map(|agent| agent.name)
                .unwrap_or_else(|| format!("Agent {}", assignee.0)),
        };

        // The turn runner already posted the reply, including a stopped one, so
        // settling mirrors it into the other branches and reports the outcome
        // instead of posting a second copy (ADR-0041).
        match &task.status {
            cowbot_core::task::TaskStatus::Completed { output } => {
                let content = output.trim();
                if content.is_empty() {
                    return Ok(Some(SettledGroupReply {
                        agent_id: assignee,
                        replied: false,
                        content: None,
                    }));
                }
                for participant in participants
                    .iter()
                    .filter(|participant| participant.id != assignee)
                {
                    let peer = ContextEntry::peer(
                        channel.id.clone(),
                        participant.id.clone(),
                        assignee.clone(),
                        &name,
                        content,
                    );
                    self.store.append_context_entry(&peer).await?;
                }
                Ok(Some(SettledGroupReply {
                    agent_id: assignee,
                    replied: true,
                    content: Some(content.to_string()),
                }))
            }
            cowbot_core::task::TaskStatus::Failed { .. } => Ok(Some(SettledGroupReply {
                agent_id: assignee,
                replied: false,
                content: None,
            })),
            _ => Ok(None),
        }
    }

    async fn post_participant_notice(
        &self,
        channel: &Channel,
        rejected: &[String],
        participants: &[AgentProfile],
    ) -> CowResult<()> {
        let rejected = rejected
            .iter()
            .map(|name| format!("@{name}"))
            .collect::<Vec<_>>()
            .join(", ");
        let available = participants
            .iter()
            .map(|agent| format!("@{}", agent.name))
            .collect::<Vec<_>>()
            .join(", ");
        self.channels
            .post_system_notice(
                &channel.id,
                &format!("No participant matched {rejected}. Available participants: {available}."),
            )
            .await?;
        Ok(())
    }

    pub(super) async fn record_turn(&self, turn: &ConversationTurn) -> CowResult<()> {
        self.store.insert_conversation_turn(turn).await?;
        self.bus
            .publish(Event::new(EventPayload::ConversationRouted(turn.clone())));
        Ok(())
    }

    pub(super) async fn load_participants(
        &self,
        channel: &Channel,
    ) -> CowResult<Vec<AgentProfile>> {
        let links = self.store.list_channel_participants(&channel.id).await?;
        let mut participants = Vec::with_capacity(links.len());
        for link in links {
            if let Some(agent) = self.store.get_agent(&link.agent_id).await? {
                participants.push(agent);
            }
        }
        Ok(participants)
    }

    /// The participant's next-request projection: its active branch plus the
    /// system prompt it will be sent with.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn branch_projection(
        &self,
        counter: &dyn TokenCounter,
        channel: &Channel,
        agent: &AgentProfile,
        participants: &[AgentProfile],
        default_name: Option<&str>,
        platform_context: Option<&str>,
        where_from: &WhereFrom,
        agents: &[AgentProfile],
        tool_tokens: u32,
    ) -> CowResult<ContextProjection> {
        let entries = self
            .store
            .list_context_entries(&channel.id, &agent.id)
            .await?;
        let system_tokens = counter.count_message(
            &group_system_prompt(
                counter,
                agent,
                participants,
                default_name,
                platform_context,
                where_from,
                agents,
            )
            .text,
        );
        Ok(project_context(
            counter,
            system_tokens,
            tool_tokens,
            &entries,
        ))
    }

    /// Ask the conversation's fixed model which participants should answer.
    ///
    /// One completion, temperature 0.0, a 20-second timeout, and no retries.
    /// Every failure is returned as a decision with `failure` set so the caller
    /// can post a notice and fall back to the default responder.
    pub(super) async fn route_with_model(
        &self,
        channel: &Channel,
        participants: &[AgentProfile],
        message: &ChannelMessage,
        llm: Arc<dyn LlmProvider>,
        model: &str,
    ) -> CowResult<RouterDecision> {
        let call_id = uuid::Uuid::new_v4().to_string();
        let roster = participants
            .iter()
            .map(|participant| {
                format!(
                    "- {} — {}: {}",
                    participant.name, participant.role, participant.goal
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let counter = token_counter_for_model(model);
        let history = self
            .render_router_history(channel, message, participants, counter.as_ref())
            .await?;
        let request = ChatCompletionRequest {
            model: model.to_string(),
            messages: vec![
                ChatMessage::system(ROUTER_SYSTEM_PROMPT),
                ChatMessage::user(format!(
                    "Participants:\n{roster}\n\nRecent messages:\n{history}\n\n\
                     Latest message from the user:\n{}\n\nReply with JSON only.",
                    message.content.trim()
                )),
            ],
            tools: Vec::new(),
            temperature: Some(0.0),
        };

        let response = match complete_with_timeout(llm, &request, ROUTER_TIMEOUT).await {
            Ok(response) => response,
            Err(failure) => {
                return Ok(RouterDecision {
                    agents: Vec::new(),
                    reason: None,
                    call_id,
                    failure: Some(failure),
                })
            }
        };

        self.record_router_usage(channel, model, &call_id, &request, &response)
            .await;

        let Some(content) = response
            .content
            .as_deref()
            .map(str::trim)
            .filter(|content| !content.is_empty())
        else {
            return Ok(RouterDecision {
                agents: Vec::new(),
                reason: None,
                call_id,
                failure: Some("the router returned no text".to_string()),
            });
        };

        match parse_router_response(content) {
            Ok((names, reason)) => {
                let agents = select_participants(&names, participants);
                if agents.is_empty() {
                    Ok(RouterDecision {
                        agents,
                        reason,
                        call_id,
                        failure: Some("the router named no participant".to_string()),
                    })
                } else {
                    Ok(RouterDecision {
                        agents,
                        reason,
                        call_id,
                        failure: None,
                    })
                }
            }
            Err(failure) => Ok(RouterDecision {
                agents: Vec::new(),
                reason: None,
                call_id,
                failure: Some(failure),
            }),
        }
    }

    pub(super) async fn record_router_usage(
        &self,
        channel: &Channel,
        model: &str,
        call_id: &str,
        request: &ChatCompletionRequest,
        response: &ChatCompletionResponse,
    ) {
        let mut record = LlmCallRecord::new(LlmCallKind::Router, model.to_string());
        record.id = call_id.to_string();
        record.channel_id = Some(channel.id.clone());
        record.usage = response.usage.clone();
        record.raw_usage = response.raw_usage.clone();
        if let Err(error) = self.store.record_llm_call(&record).await {
            tracing::warn!(error = %error, "Failed to record router usage");
        }
        self.record_prompt_snapshot(
            &record.id,
            request,
            LlmCallKind::Router,
            instruction_context(request),
        )
        .await;
    }

    pub(super) async fn render_router_history(
        &self,
        channel: &Channel,
        message: &ChannelMessage,
        participants: &[AgentProfile],
        counter: &dyn TokenCounter,
    ) -> CowResult<String> {
        let messages = self.store.list_messages(&channel.id, 50).await?;
        let mut lines = Vec::new();
        let mut tokens = 0_u32;
        for entry in messages.iter().rev() {
            if entry.id == message.id || entry.created_at >= message.created_at {
                continue;
            }
            let author = match &entry.sender {
                Sender::User(_) => "User".to_string(),
                Sender::Agent(id) => participants
                    .iter()
                    .find(|participant| &participant.id == id)
                    .map(|participant| participant.name.clone())
                    .unwrap_or_else(|| format!("Agent {}", id.0)),
                Sender::System => continue,
            };
            let line = format!(
                "{author}: {}",
                truncate_chars(entry.content.trim(), ROUTER_MESSAGE_CHARS)
            );
            let cost = counter.count(&line);
            if tokens.saturating_add(cost) > ROUTER_INPUT_TOKENS && !lines.is_empty() {
                break;
            }
            tokens = tokens.saturating_add(cost);
            lines.push(line);
            if lines.len() >= ROUTER_HISTORY_LIMIT {
                break;
            }
        }
        lines.reverse();
        Ok(if lines.is_empty() {
            "(no earlier messages)".to_string()
        } else {
            lines.join("\n")
        })
    }
}
