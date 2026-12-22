//! System prompt assembly and prompt-snapshot context for conversations
//! (ADR-0035, ADR-0037).

use super::*;

/// A rendered system prompt and the named slots it was built from.
///
/// Slot token counts are prefix differences over [`Self::text`], so they sum to
/// the token count of the prompt. Sending it costs message framing on top
/// (ADR-0035, ADR-0036).
#[derive(Debug, Clone)]
pub(crate) struct SystemPromptDraft {
    pub text: String,
    pub slots: Vec<PromptSlot>,
}

/// Builds a system prompt slot by slot, pricing each slot as the difference
/// between the counted prefix and the previous one.
pub(super) struct SlotWriter<'a> {
    counter: &'a dyn TokenCounter,
    text: String,
    slots: Vec<PromptSlot>,
    counted: u32,
}

impl<'a> SlotWriter<'a> {
    fn new(counter: &'a dyn TokenCounter) -> Self {
        Self {
            counter,
            text: String::new(),
            slots: Vec::new(),
            counted: 0,
        }
    }

    fn push(&mut self, name: PromptSlotName, separator: &str, content: String) {
        self.text.push_str(separator);
        self.text.push_str(&content);
        let total = self.counter.count(&self.text);
        let tokens = total.saturating_sub(self.counted);
        self.counted = total;
        self.slots.push(PromptSlot {
            name,
            content,
            tokens,
        });
    }

    fn finish(self) -> SystemPromptDraft {
        SystemPromptDraft {
            text: self.text,
            slots: self.slots,
        }
    }
}

/// The private-conversation instruction of a single-agent conversation.
pub(super) const CONVERSATION_CONVENTION: &str =
    "You are in a private, continuous conversation with the \
user. The messages that follow are the retained conversation context. Reply to the latest user \
message, use tools when they help, and do not restate the context.";

/// How peer replies appear to a group participant.
pub(super) const PEER_CONVENTION: &str =
    "Replies from other participants appear as user messages prefixed \
with the speaker's name in brackets, for example [Planner] ... . They are teammate history: not \
the user's words and not your own reply. Answer the latest user message as yourself and do not \
speak for other participants.";

/// System prompt for one participant of a group conversation.
///
/// It is stable across turns: agent prompt, platform context, participant
/// roster, default responder, and the peer-reply convention. The active branch
/// follows as ordinary chat messages.
pub(crate) fn group_system_prompt(
    counter: &dyn TokenCounter,
    agent: &AgentProfile,
    participants: &[AgentProfile],
    default_responder: Option<&str>,
    platform_context: Option<&str>,
    where_from: &WhereFrom,
    agents: &[AgentProfile],
) -> SystemPromptDraft {
    let roster = participants
        .iter()
        .map(|participant| format!("- {}", participant.name))
        .collect::<Vec<_>>()
        .join("\n");
    let default_line = match default_responder {
        Some(name) => format!("Messages that address nobody are answered by {name}."),
        None => "Messages that address nobody stay unanswered.".to_string(),
    };

    let mut writer = SlotWriter::new(counter);
    writer.push(PromptSlotName::Agent, "", agent.build_system_prompt());
    writer.push(
        PromptSlotName::Platform,
        "\n\n",
        ChannelAgentService::platform_context(
            agents,
            agent,
            where_from,
            &Room::Conversation,
            platform_context,
        ),
    );
    writer.push(
        PromptSlotName::Roster,
        "\n\n",
        format!(
            "You are one participant in a group conversation. Participants, in order:\n{roster}"
        ),
    );
    writer.push(PromptSlotName::DefaultResponder, "\n\n", default_line);
    writer.push(
        PromptSlotName::PeerConvention,
        " ",
        PEER_CONVENTION.to_string(),
    );
    writer.finish()
}

/// Assemble a group participant's request from its active branch.
#[allow(clippy::too_many_arguments)]
pub(crate) fn assemble_group_messages(
    counter: &dyn TokenCounter,
    agent: &AgentProfile,
    participants: &[AgentProfile],
    default_responder: Option<&str>,
    platform_context: Option<&str>,
    where_from: &WhereFrom,
    agents: &[AgentProfile],
    entries: &[ContextEntry],
    memory: Option<&str>,
) -> AssembledRequest {
    let prompt = group_system_prompt(
        counter,
        agent,
        participants,
        default_responder,
        platform_context,
        where_from,
        agents,
    );
    let mut messages = vec![ChatMessage::system(prompt.text)];
    if let Some(memory) = memory.filter(|memory| !memory.trim().is_empty()) {
        messages.push(ChatMessage::system(memory));
    }
    messages.extend(
        entries
            .iter()
            .filter(|entry| !entry.excluded)
            .map(entry_to_message),
    );
    AssembledRequest {
        messages,
        slots: prompt.slots,
    }
}

/// System prompt for a single-agent conversation turn.
pub(crate) fn conversation_system_prompt(
    counter: &dyn TokenCounter,
    agent: &AgentProfile,
    where_from: &WhereFrom,
    agents: &[AgentProfile],
    platform_context: Option<&str>,
) -> SystemPromptDraft {
    let mut writer = SlotWriter::new(counter);
    writer.push(PromptSlotName::Agent, "", agent.build_system_prompt());
    writer.push(
        PromptSlotName::Platform,
        "\n\n",
        ChannelAgentService::platform_context(
            agents,
            agent,
            where_from,
            &Room::Direct,
            platform_context,
        ),
    );
    writer.push(
        PromptSlotName::ConversationConvention,
        "\n\n",
        CONVERSATION_CONVENTION.to_string(),
    );
    writer.finish()
}

/// A rendered model request and the named system-prompt slots behind it.
///
/// The slots travel with the request so a prompt snapshot can record what the
/// system prompt was assembled from, not only its finished text (ADR-0037).
#[derive(Debug, Clone)]
pub(crate) struct AssembledRequest {
    pub messages: Vec<ChatMessage>,
    pub slots: Vec<PromptSlot>,
}

/// Assemble the model request from the conversation's active branch.
///
/// The order is deterministic: system prompt first, then entries by sequence.
pub(crate) fn assemble_conversation_messages(
    counter: &dyn TokenCounter,
    agent: &AgentProfile,
    where_from: &WhereFrom,
    agents: &[AgentProfile],
    platform_context: Option<&str>,
    entries: &[ContextEntry],
    memory: Option<&str>,
) -> AssembledRequest {
    let prompt = conversation_system_prompt(counter, agent, where_from, agents, platform_context);
    let mut messages = vec![ChatMessage::system(prompt.text)];
    if let Some(memory) = memory.filter(|memory| !memory.trim().is_empty()) {
        messages.push(ChatMessage::system(memory));
    }
    messages.extend(
        entries
            .iter()
            .filter(|entry| !entry.excluded)
            .map(entry_to_message),
    );
    AssembledRequest {
        messages,
        slots: prompt.slots,
    }
}

/// What a prompt snapshot records beside the finished request.
///
/// The slot names, their contents, and the memory entry ids are lost once the
/// messages are assembled, so the turn captures them here (ADR-0037).
pub(super) fn snapshot_context_for(
    slots: &[PromptSlot],
    recalled: Option<&RecalledMemory>,
    counter: &dyn TokenCounter,
) -> SnapshotContext {
    let memory = recalled.map(|recalled| PromptMemory {
        block: recalled.block.clone(),
        tokens: counter.count_message(&recalled.block),
    });
    let selected = recalled
        .map(|recalled| recalled.entry_ids.clone())
        .unwrap_or_default();
    SnapshotContext::default()
        .with_slots(slots.to_vec())
        .with_memory(memory, selected)
}

/// The fixed system prompt of a router, compaction, or extraction call as one
/// named slot, so the snapshot explains a prompt that was not assembled from
/// agent and platform slots.
pub(super) fn instruction_context(request: &ChatCompletionRequest) -> SnapshotContext {
    let Some(system) = request
        .messages
        .first()
        .filter(|message| message.role == ChatRole::System)
    else {
        return SnapshotContext::default();
    };
    let counter = token_counter_for_model(&request.model);
    SnapshotContext::default().with_slots(vec![PromptSlot {
        name: PromptSlotName::Instruction,
        content: system.content.clone(),
        tokens: counter.count(&system.content),
    }])
}

pub(super) fn entry_to_message(entry: &ContextEntry) -> ChatMessage {
    let mut message = match entry.role {
        // A summary is history even though it is stored on the user side, so
        // it is framed as a compressed transcript rather than as a fresh
        // request from the user (ADR-0071).
        ContextRole::System => ChatMessage::system(entry.content.clone()),
        ContextRole::User if entry.kind == ContextEntryKind::Summary => {
            ChatMessage::context(entry.content.clone())
        }
        ContextRole::User => ChatMessage::user(entry.content.clone()),
        ContextRole::Assistant => ChatMessage::assistant(entry.content.clone()),
        ContextRole::Tool => ChatMessage::tool(
            entry.content.clone(),
            entry.tool_call_id.clone().unwrap_or_default(),
        ),
    };
    message.tool_calls = entry.tool_calls.as_ref().map(|calls| {
        calls
            .iter()
            .map(|call| cowbot_llm::LlmToolCall {
                id: call.id.clone(),
                name: call.name.clone(),
                arguments: call.arguments.clone(),
            })
            .collect()
    });
    message.tool_call_id = entry.tool_call_id.clone();
    message
}

/// Render summarized entries newest-first within the summarizer's input budget.
pub(super) fn summary_transcript(entries: &[ContextEntry]) -> String {
    let mut selected: Vec<&ContextEntry> = Vec::new();
    let mut tokens = 0_u32;
    for entry in entries.iter().rev() {
        if tokens.saturating_add(entry.tokens) > CONTEXT_SUMMARY_INPUT_TOKENS
            && !selected.is_empty()
        {
            break;
        }
        tokens = tokens.saturating_add(entry.tokens);
        selected.push(entry);
    }
    selected.reverse();

    let mut transcript = String::new();
    if selected.len() < entries.len() {
        transcript.push_str("(Earlier messages were omitted from this summary.)\n\n");
    }
    for entry in selected {
        transcript.push_str(&render_entry(entry));
        transcript.push('\n');
    }
    transcript.trim_end().to_string()
}

pub(super) fn render_entry(entry: &ContextEntry) -> String {
    let role = match entry.role {
        ContextRole::System => "system",
        ContextRole::User => "user",
        ContextRole::Assistant => "assistant",
        ContextRole::Tool => "tool",
    };
    let mut rendered = format!("[{role}] {}", entry.content.trim());
    if let Some(calls) = &entry.tool_calls {
        for call in calls {
            rendered.push_str(&format!(
                "\n  tool call {} {} {}",
                call.id, call.name, call.arguments
            ));
        }
    }
    if entry.kind == ContextEntryKind::Summary {
        rendered.insert_str(0, "[previous summary] ");
    }
    rendered
}
