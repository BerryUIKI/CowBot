//! Unit tests for prompt, router, and snapshot assembly.

use super::*;
use cowbot_core::conversation::ContextToolCall;
use cowbot_core::usage::ESTIMATE_COUNTER;
use cowbot_llm::ChatRole;

fn entry(role: ContextRole, content: &str) -> ContextEntry {
    let mut entry = ContextEntry::new(
        ChannelId::new("channel"),
        AgentId::new("agent"),
        role,
        content,
    );
    entry.recount();
    entry
}

#[test]
fn system_prompt_slots_render_the_original_text() {
    let planner = AgentProfile::new("Planner", "Architect", "Plan", "Careful");
    let coder = AgentProfile::new("Coder", "Engineer", "Ship", "Careful");
    let participants = vec![planner.clone(), coder.clone()];

    let group = group_system_prompt(
        &ESTIMATE_COUNTER,
        &planner,
        &participants,
        Some("Coder"),
        None,
        &WhereFrom::Desktop,
        &participants,
    );
    assert_eq!(
        group.text,
        format!(
            "{}\n\n{}\n\nYou are one participant in a group conversation. Participants, in \
                 order:\n- Planner\n- Coder\n\nMessages that address nobody are answered by Coder. \
                 Replies from other participants appear as user messages prefixed with the \
                 speaker's name in brackets, for example [Planner] ... . They are teammate \
                 history: not the user's words and not your own reply. Answer the latest user \
                 message as yourself and do not speak for other participants.",
            planner.build_system_prompt(),
            ChannelAgentService::platform_context(
                &participants,
                &planner,
                &WhereFrom::Desktop,
                &Room::Conversation,
                None
            ),
        )
    );
    assert_eq!(
        group.slots.iter().map(|slot| slot.tokens).sum::<u32>(),
        ESTIMATE_COUNTER.count(&group.text)
    );

    let single = conversation_system_prompt(
        &ESTIMATE_COUNTER,
        &planner,
        &WhereFrom::Desktop,
        &participants,
        None,
    );
    assert_eq!(
        single.text,
        format!(
            "{}\n\n{}\n\nYou are in a private, continuous conversation with the user. The \
                 messages that follow are the retained conversation context. Reply to the latest \
                 user message, use tools when they help, and do not restate the context.",
            planner.build_system_prompt(),
            ChannelAgentService::platform_context(
                &participants,
                &planner,
                &WhereFrom::Desktop,
                &Room::Direct,
                None
            ),
        )
    );
    assert_eq!(
        single.slots.iter().map(|slot| slot.tokens).sum::<u32>(),
        ESTIMATE_COUNTER.count(&single.text)
    );
}

#[test]
fn assembly_is_deterministic_and_skips_excluded_entries() {
    let agent = AgentProfile::new("Planner", "Architect", "Plan", "Careful");
    let mut excluded = entry(ContextRole::User, "forgotten");
    excluded.excluded = true;
    let entries = vec![
        entry(ContextRole::User, "first question"),
        excluded,
        entry(ContextRole::Assistant, "first answer"),
        entry(ContextRole::User, "latest question"),
    ];

    let first = assemble_conversation_messages(
        &ESTIMATE_COUNTER,
        &agent,
        &WhereFrom::Desktop,
        std::slice::from_ref(&agent),
        None,
        &entries,
        None,
    );
    let second = assemble_conversation_messages(
        &ESTIMATE_COUNTER,
        &agent,
        &WhereFrom::Desktop,
        std::slice::from_ref(&agent),
        None,
        &entries,
        None,
    );

    let first = first.messages;
    let second = second.messages;

    assert_eq!(first.len(), second.len());
    for (left, right) in first.iter().zip(second.iter()) {
        assert_eq!(left.role, right.role);
        assert_eq!(left.content, right.content);
    }
    assert_eq!(first[0].role, ChatRole::System);
    assert_eq!(first[1].content, "first question");
    assert_eq!(first[2].content, "first answer");
    assert_eq!(first[3].content, "latest question");
    assert!(!first.iter().any(|message| message.content == "forgotten"));
}

#[test]
fn assembly_inserts_memory_after_the_system_prompt() {
    let agent = AgentProfile::new("Planner", "Architect", "Plan", "Careful");
    let entries = vec![entry(ContextRole::User, "question")];

    let messages = assemble_conversation_messages(
        &ESTIMATE_COUNTER,
        &agent,
        &WhereFrom::Desktop,
        std::slice::from_ref(&agent),
        None,
        &entries,
        Some(cowbot_core::memory::MEMORY_BLOCK_HEADER),
    )
    .messages;
    assert_eq!(messages[0].role, ChatRole::System);
    assert_eq!(
        messages[1].content,
        cowbot_core::memory::MEMORY_BLOCK_HEADER
    );
    assert_eq!(messages[2].content, "question");

    let blank = assemble_conversation_messages(
        &ESTIMATE_COUNTER,
        &agent,
        &WhereFrom::Desktop,
        std::slice::from_ref(&agent),
        None,
        &entries,
        Some("  "),
    )
    .messages;
    assert_eq!(
        blank[1].content, "question",
        "a blank memory block adds no message"
    );
}

#[test]
fn assembly_preserves_tool_messages() {
    let agent = AgentProfile::new("Coder", "Engineer", "Ship", "Careful");
    let mut assistant = entry(ContextRole::Assistant, "reading");
    assistant.tool_calls = Some(vec![ContextToolCall {
        id: "call-1".into(),
        name: "read_file".into(),
        arguments: serde_json::json!({ "path": "a.txt" }),
    }]);
    assistant.recount();
    let mut tool = entry(ContextRole::Tool, "file contents");
    tool.tool_call_id = Some("call-1".into());
    tool.recount();

    let messages = assemble_conversation_messages(
        &ESTIMATE_COUNTER,
        &agent,
        &WhereFrom::Desktop,
        std::slice::from_ref(&agent),
        None,
        &[assistant, tool],
        None,
    )
    .messages;
    assert_eq!(
        messages[1].tool_calls.as_ref().unwrap()[0].name,
        "read_file"
    );
    assert_eq!(messages[2].role, ChatRole::Tool);
    assert_eq!(messages[2].tool_call_id.as_deref(), Some("call-1"));
}

#[test]
fn summary_transcript_keeps_recent_entries_within_budget() {
    let entries = vec![
        entry(ContextRole::User, "old"),
        entry(ContextRole::Assistant, "answer"),
    ];
    let transcript = summary_transcript(&entries);
    assert!(transcript.contains("[user] old"));
    assert!(transcript.contains("[assistant] answer"));
    assert!(!transcript.contains("omitted"));
}

#[test]
fn router_response_parses_fenced_json() {
    let (names, reason) = parse_router_response(
        "```json\n{\"agents\":[\"Planner\",\"Coder\"],\"reason\":\"both\"}\n```",
    )
    .unwrap();
    assert_eq!(names, vec!["Planner", "Coder"]);
    assert_eq!(reason.as_deref(), Some("both"));
}

#[test]
fn router_selection_preserves_order_deduplicates_and_caps_at_three() {
    let participants = vec![
        AgentProfile::new("Planner", "Architect", "Plan", "Careful"),
        AgentProfile::new("Coder", "Engineer", "Ship", "Careful"),
        AgentProfile::new("Reviewer", "Reviewer", "Review", "Careful"),
        AgentProfile::new("Writer", "Writer", "Write", "Careful"),
    ];
    let names = [
        "writer".to_string(),
        "Planner".to_string(),
        "WRITER".to_string(),
        "Ghost".to_string(),
        "Coder".to_string(),
        "Reviewer".to_string(),
    ];

    let selected = select_participants(&names, &participants);
    let picked = selected
        .iter()
        .map(|agent| agent.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(picked, vec!["Writer", "Planner", "Coder"]);
}

#[tokio::test]
async fn router_timeout_is_reported() {
    struct SlowLlm;

    #[async_trait::async_trait]
    impl LlmProvider for SlowLlm {
        fn name(&self) -> &str {
            "slow"
        }

        async fn chat_complete(
            &self,
            _request: &ChatCompletionRequest,
        ) -> CowResult<ChatCompletionResponse> {
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(ChatCompletionResponse {
                content: Some("late".to_string()),
                tool_calls: Vec::new(),
                finish_reason: None,
                usage: None,
                raw_usage: None,
            })
        }
    }

    let request = ChatCompletionRequest {
        model: "mock-model".to_string(),
        messages: vec![ChatMessage::user("route this")],
        tools: Vec::new(),
        temperature: Some(0.0),
    };
    let failure = complete_with_timeout(Arc::new(SlowLlm), &request, Duration::from_millis(10))
        .await
        .unwrap_err();
    assert_eq!(failure, "the router timed out");
}
