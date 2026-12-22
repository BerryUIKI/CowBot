//! Compaction and context-clearing for conversation branches (ADR-0030).

use super::*;

impl ConversationService {
    /// Summarize older context entries and exclude them from future requests.
    ///
    /// Display messages are never touched. A system notice tells the user what
    /// changed, and a context event records the token counts.
    pub async fn compact(
        &self,
        channel_id: &ChannelId,
        llm: Arc<dyn LlmProvider>,
        model: &str,
    ) -> CowResult<CompactionOutcome> {
        let channel = self.conversation_channel(channel_id).await?;
        let agent = self.single_participant(&channel).await?;
        self.compact_branch(&channel, &agent, llm, model, true)
            .await
    }

    /// Summarize one participant's context branch.
    ///
    /// Manual group compaction targets one participant; a clear-all action
    /// repeats this per branch.
    pub async fn compact_participant(
        &self,
        channel_id: &ChannelId,
        agent_id: &AgentId,
        llm: Arc<dyn LlmProvider>,
        model: &str,
    ) -> CowResult<CompactionOutcome> {
        let channel = self.conversation_channel(channel_id).await?;
        let agent = self
            .load_participants(&channel)
            .await?
            .into_iter()
            .find(|agent| &agent.id == agent_id)
            .ok_or_else(|| {
                CowError::Config(format!(
                    "agent '{}' is not a participant of '{}'",
                    agent_id.0, channel.name
                ))
            })?;
        self.compact_branch(&channel, &agent, llm, model, true)
            .await
    }

    pub(super) async fn compact_branch(
        &self,
        channel: &Channel,
        agent: &AgentProfile,
        llm: Arc<dyn LlmProvider>,
        model: &str,
        announce: bool,
    ) -> CowResult<CompactionOutcome> {
        // Claim the branch before reading it. The lock covers the model call
        // and the guarded write, so a second request cannot summarize the
        // same prefix and then discover the branch moved.
        let key = (channel.id.clone(), agent.id.clone());
        let Some(_guard) = self.compaction_locks.try_acquire(key) else {
            return Ok(CompactionOutcome {
                in_progress: true,
                reason: Some("A compaction is already running for this branch.".to_string()),
                ..CompactionOutcome::default()
            });
        };

        let entries = self
            .store
            .list_context_entries(&channel.id, &agent.id)
            .await?;
        let counter = token_counter_for_model(model);
        let active = entries
            .iter()
            .filter(|entry| !entry.excluded)
            .cloned()
            .collect::<Vec<_>>();
        let tokens_before = active
            .iter()
            .fold(0_u32, |total, entry| total.saturating_add(entry.tokens));

        // A paid summary is the first thing this method does, so refuse a
        // branch the write could not stage before spending on one. The rule
        // lives in `cowbot_core`; the store checks it again inside its
        // transaction, which is a different job — a cross-process import or a
        // hand-edited database can change the rows between here and the write.
        if !compaction_sequences_are_valid(&entries) {
            return Ok(CompactionOutcome {
                compacted: false,
                summarized_entries: 0,
                tokens_before,
                tokens_after: tokens_before,
                reason: Some(
                    "This context branch has invalid sequence numbers; start a new                      conversation or re-import the workspace."
                        .to_string(),
                ),
                invalid_sequences: true,
                ..CompactionOutcome::default()
            });
        }

        let split = compaction_split_by(&active, |entry| {
            context_entry_tokens(counter.as_ref(), entry)
        });
        if split == 0 {
            return Ok(CompactionOutcome {
                compacted: false,
                summarized_entries: 0,
                tokens_before,
                tokens_after: tokens_before,
                reason: Some("There are no older entries to summarize.".to_string()),
                ..CompactionOutcome::default()
            });
        }

        let summarized = &active[..split];
        // `compaction_split_by` guarantees at least one kept entry, so this is
        // the sequence the summary will occupy after the tail shifts.
        let cutoff_seq = active[split].seq;
        let transcript = summary_transcript(summarized);
        let request = ChatCompletionRequest {
            model: model.to_string(),
            messages: vec![
                ChatMessage::system(
                    "You compress conversation history for an AI assistant. Write a concise \
                     summary that preserves decisions, facts, open questions, and user \
                     preferences. Do not add new information. Reply with the summary only.",
                ),
                ChatMessage::user(format!(
                    "Summarize the earlier part of this conversation:\n\n{transcript}"
                )),
            ],
            tools: Vec::new(),
            temperature: Some(0.2),
        };
        let response = match tokio::time::timeout(COMPACTION_TIMEOUT, llm.chat_complete(&request))
            .await
        {
            Ok(result) => result?,
            Err(_) => {
                return Ok(CompactionOutcome {
                    compacted: false,
                    summarized_entries: 0,
                    tokens_before,
                    tokens_after: tokens_before,
                    reason: Some("The summary request timed out; nothing was written.".to_string()),
                    ..CompactionOutcome::default()
                });
            }
        };
        self.record_compaction_usage(channel, agent, model, &request, &response)
            .await;

        let summary_text = response
            .content
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                "The earlier conversation was summarized, but the model returned no text."
                    .to_string()
            });
        let summary = ContextEntry::summary(
            channel.id.clone(),
            agent.id.clone(),
            format!("Summary of the earlier conversation:\n\n{summary_text}"),
        );

        let mut event = ContextEvent::new(
            channel.id.clone(),
            agent.id.clone(),
            ContextEventKind::Compact,
            tokens_before,
            0,
        );
        event.detail = Some(format!("summarized {} entries", summarized.len()));
        let excluded_ids = summarized
            .iter()
            .map(|entry| entry.id.clone())
            .collect::<Vec<_>>();
        let write = self
            .store
            .compact_context(&summary, &excluded_ids, cutoff_seq, &mut event)
            .await?;

        match write {
            CompactionWrite::Applied {
                tokens_before,
                tokens_after,
                ..
            } => {
                if announce {
                    self.channels
                        .post_system_notice(
                            &channel.id,
                            &format!(
                                "Context compacted: {} earlier entries were summarized ({} → {} tokens). \
                                 Earlier messages stay visible but are no longer sent to the model.",
                                summarized.len(),
                                tokens_before,
                                tokens_after
                            ),
                        )
                        .await?;
                }

                Ok(CompactionOutcome {
                    compacted: true,
                    summarized_entries: summarized.len() as u32,
                    tokens_before,
                    tokens_after,
                    summary: Some(summary_text),
                    in_progress: false,
                    reason: None,
                    invalid_sequences: false,
                })
            }
            CompactionWrite::Stale => Ok(CompactionOutcome {
                compacted: false,
                summarized_entries: 0,
                tokens_before: event.tokens_before,
                tokens_after: event.tokens_before,
                reason: Some(
                    "The context changed while it was being summarized; nothing was written."
                        .to_string(),
                ),
                ..CompactionOutcome::default()
            }),
            CompactionWrite::Empty => Ok(CompactionOutcome {
                compacted: false,
                summarized_entries: 0,
                tokens_before: event.tokens_before,
                tokens_after: event.tokens_before,
                reason: Some(
                    "The context was cleared while it was being summarized; nothing was written."
                        .to_string(),
                ),
                ..CompactionOutcome::default()
            }),
            // The pre-check saw a valid branch, so rows changed under it. The
            // summary was already paid for; report the branch as unfixable
            // rather than retrying.
            CompactionWrite::InvalidSequences => Ok(CompactionOutcome {
                compacted: false,
                summarized_entries: 0,
                tokens_before: event.tokens_before,
                tokens_after: event.tokens_before,
                reason: Some(
                    "This context branch has invalid sequence numbers; start a new                      conversation or re-import the workspace."
                        .to_string(),
                ),
                invalid_sequences: true,
                ..CompactionOutcome::default()
            }),
        }
    }

    /// Exclude every active entry from future model requests.
    ///
    /// The rows and display messages stay; the model starts from an empty
    /// context after this call. Group conversations clear every participant
    /// branch and record one event per branch.
    pub async fn clear_context(&self, channel_id: &ChannelId) -> CowResult<u64> {
        let channel = self.conversation_channel(channel_id).await?;
        let participants = self.load_participants(&channel).await?;
        if participants.is_empty() {
            return Err(CowError::Config(format!(
                "conversation '{}' has no participant",
                channel.name
            )));
        }
        let mut tokens_by_agent = Vec::with_capacity(participants.len());
        for agent in &participants {
            let entries = self
                .store
                .list_context_entries(&channel.id, &agent.id)
                .await?;
            let tokens_before = entries
                .iter()
                .filter(|entry| !entry.excluded)
                .fold(0_u32, |total, entry| total.saturating_add(entry.tokens));
            tokens_by_agent.push((agent.id.clone(), tokens_before));
        }
        let cleared = self.store.exclude_all_context_entries(&channel.id).await?;
        if cleared > 0 {
            for (agent_id, tokens_before) in &tokens_by_agent {
                let event = ContextEvent::new(
                    channel.id.clone(),
                    agent_id.clone(),
                    ContextEventKind::Clear,
                    *tokens_before,
                    0,
                );
                self.store.record_context_event(&event).await?;
            }
            let notice = if participants.len() == 1 {
                "Context cleared. Earlier messages stay visible but are no longer sent to the \
                 model."
                    .to_string()
            } else {
                format!(
                    "Context cleared for all {} participants. Earlier messages stay visible but \
                     are no longer sent to the model.",
                    participants.len()
                )
            };
            self.channels
                .post_system_notice(&channel.id, &notice)
                .await?;
        }
        Ok(cleared)
    }

    /// Exclude one participant's active entries from future model requests.
    pub async fn clear_participant_context(
        &self,
        channel_id: &ChannelId,
        agent_id: &AgentId,
    ) -> CowResult<u64> {
        let channel = self.conversation_channel(channel_id).await?;
        let agent = self
            .load_participants(&channel)
            .await?
            .into_iter()
            .find(|agent| &agent.id == agent_id)
            .ok_or_else(|| {
                CowError::Config(format!(
                    "agent '{}' is not a participant of '{}'",
                    agent_id.0, channel.name
                ))
            })?;
        let (cleared, tokens_before) = self
            .store
            .exclude_active_context_entries(&channel.id, &agent.id)
            .await?;
        if cleared == 0 {
            return Ok(0);
        }
        let event = ContextEvent::new(
            channel.id.clone(),
            agent.id.clone(),
            ContextEventKind::Clear,
            tokens_before,
            0,
        );
        self.store.record_context_event(&event).await?;
        self.channels
            .post_system_notice(
                &channel.id,
                &format!(
                    "Context cleared for {}. Earlier messages stay visible but are no longer \
                     sent to the model.",
                    agent.name
                ),
            )
            .await?;
        Ok(cleared)
    }
}
