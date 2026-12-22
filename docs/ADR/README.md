# Architecture decision records

These records accompany the [architecture](../ARCHITECTURE.md). A decision describes intended direction; it does not prove implementation or override a record's status.

| Record | Topic |
| --- | --- |
| [0001](0001-runtime-and-deployment.md) | Runtime and deployment |
| [0002](0002-template-format-and-distribution.md) | Template format and distribution |
| [0003](0003-risk-classification-and-approval.md) | Risk classification and approval |
| [0004](0004-import-export-package.md) | Import/export package |
| [0005](0005-authentication-and-identity.md) | Authentication and identity |
| [0006](0006-assignment-runtime.md) | Assignment runtime |
| [0007](0007-client-api.md) | Client API |
| [0008](0008-cli-and-local-execution.md) | CLI and local execution |
| [0009](0009-desktop-ipc-and-state.md) | Desktop IPC and state |
| [0010](0010-cowbot-product-name.md) | CowBot product name |
| [0011](0011-cowbot-software-rename.md) | CowBot software rename |
| [0012](0012-local-model-configuration.md) | Desktop model provider configuration |
| [0013](0013-first-run-onboarding.md) | First-run onboarding |
| [0014](0014-desktop-release-builds.md) | Desktop release builds |
| [0015](0015-pnpm-for-desktop-dependencies.md) | pnpm for desktop dependencies |
| [0016](0016-model-provider-protocols.md) | Model provider protocols |
| [0017](0017-desktop-workspace-transfer.md) | Desktop workspace transfer |
| [0018](0018-desktop-auto-updates.md) | Desktop automatic updates |
| [0019](0019-assignment-scheduler.md) | Assignment scheduler and cross-root concurrency |
| [0020](0020-cli-configuration-and-channels.md) | CLI configuration and channel commands |
| [0021](0021-vendor-first-model-providers.md) | Vendor-first model providers and model discovery |
| [0022](0022-channel-mention-turns.md) | Channel mention turns and agent replies |
| [0023](0023-channel-turn-scheduler-scope.md) | Scoped assignment scheduling for background turns |
| [0024](0024-agent-direct-conversations.md) | Agent direct conversations |
| [0025](0025-database-migration-checksum-compatibility.md) | Database migration checksum compatibility |
| [0026](0026-channel-and-conversation-management.md) | Channel and conversation management |
| [0027](0027-rich-agent-output.md) | Rich agent output: Markdown and sandboxed HTML artifacts |
| [0028](0028-main-assistant-and-workspace-actions.md) | Main assistant and desktop workspace actions |
| [0029](0029-token-usage-accounting.md) | Token usage accounting |
| [0030](0030-conversation-sessions-and-context.md) | Conversation sessions and context accounting |
| [0031](0031-task-worktrees-and-background-cards.md) | Task worktrees and background task cards |
| [0032](0032-group-conversations-and-routing.md) | Group conversations and routing |
| [0033](0033-agent-memory-and-shared-notes.md) | Agent memory and shared notes |
| [0034](0034-compaction-concurrency.md) | Compaction concurrency and cutoff insertion |
| [0035](0035-model-aware-token-counting.md) | Model-aware token counting |
| [0036](0036-context-preview-and-recall-trace.md) | Context preview and recall trace |
| [0037](0037-prompt-snapshots-for-audit.md) | Redacted prompt snapshots for LLM call audit |
| [0038](0038-slash-commands.md) | Slash commands as desktop actions |
| [0039](0039-side-questions.md) | Side questions as an ephemeral turn |
| [0040](0040-generated-desktop-types.md) | Generated desktop types |
| [0041](0041-turn-streaming-and-cancellation.md) | Turn streaming and cancellation |
| [0042](0042-group-routing-modes-and-mute.md) | Group routing modes, participant mute, and reply cleanup |
| [0043](0043-self-hosted-server-auth.md) | Self-hosted server: password accounts and bearer sessions |
| [0044](0044-workspace-membership-and-roles.md) | Workspace membership, role enforcement, and invitations |
| [0045](0045-collaboration-api-and-remote-client.md) | The collaboration API, API tokens, live stream, and RemoteClient |
| [0046](0046-deploying-the-server.md) | Deploying the server: environment config, Docker image, TLS proxy |
| [0047](0047-hosting-the-workspace-data-surfaces.md) | Serving memory, conversations, previews, snapshots, templates, and packages |
| [0048](0048-default-model-and-connections.md) | A default model and the connections that supply one |
| [0049](0049-conversation-model-scope.md) | A conversation follows the default model or pins its own |
| [0050](0050-desktop-interface-localisation.md) | Desktop interface internationalisation and the account menu |
| [0051](0051-database-lifecycle-safeguards.md) | Data-directory isolation, upgrade consent, and database recovery |
| [0052](0052-default-main-agent-and-agent-tags.md) | A default CowBot main agent, first-chat naming, and agent tags |
| [0053](0053-desktop-server-mode.md) | The desktop's server mode: saved sessions, reconnect, and mode gating |
| [0054](0054-server-api-version-and-read-retry.md) | Checking the server's API version and retrying transient reads |
| [0055](0055-server-side-turn-execution.md) | Server-side turn execution: a configured provider, one executor, a narrow tool set |
| [0056](0056-im-integrations.md) | IM integrations: the adapter contract, identity mapping, and outbound mirror |
| [0057](0057-mattermost-adapter.md) | The Mattermost adapter: in-band socket auth, discovered identity, mention translation |
| [0058](0058-telegram-adapter.md) | The Telegram adapter: long polling, UTF-16 entity offsets, HTML rendering |
| [0059](0059-slack-adapter.md) | The Slack adapter: Socket Mode, envelope acknowledgment, mrkdwn translation |
| [0060](0060-im-approvals.md) | IM approvals and attachments: the decider is checked, files land under the tool root |
| [0061](0061-feishu-adapter.md) | The Feishu adapter: long connection, hand-written protobuf frames, message-id dedupe |
| [0062](0062-webhook-transports.md) | Webhook transports: an inbound surface, per-request verification, hand-written AES |
| [0063](0063-trunk-based-development.md) | Trunk-based development replaces GitFlow |
| [0064](0064-desktop-background-residency.md) | Desktop background residency: a tray icon and a window that closes to it |
| [0065](0065-desktop-notifications.md) | Desktop notifications for a finished run and a waiting approval |
| [0066](0066-invites-as-account-credentials.md) | An invitation is a credential: redeeming one creates the account |
| [0067](0067-stopping-a-live-turn.md) | Stopping a live turn: the id from the stream is the address |
| [0068](0068-avatars-in-the-row.md) | Avatars live in the row: a bounded `data:` URL, one policy function |
| [0069](0069-static-risk-grading-and-opaque-commands.md) | Per-segment risk grading and opaque commands |
| [0070](0070-side-question-approval-anchor.md) | A side question's tool approvals need an anchor |
| [0071](0071-compaction-summary-is-history.md) | A compaction summary is history, not a system prompt |
| [0072](0072-capabilities-follow-the-grant.md) | A system prompt names only the tools the agent was granted |
| [0073](0073-one-draft-release-per-tag.md) | One draft release per tag, and the builds upload into it |
| [0074](0074-prompt-environment-and-server-previews.md) | Prompt environment and server previews |
| [0075](0075-a-channel-reply-names-its-channel.md) | A channel reply's turn names its channel |
| [0076](0076-usage-reports-and-derived-cost.md) | Usage reports, and a cost derived from device-local prices |
| [0077](0077-credits-and-hosted-profile.md) | Credits, open registration, and the hosted deployment profile |
| [0078](0078-hosted-turns-without-host-tools.md) | Hosted turns do not get host tools |
| [0079](0079-official-api-as-a-model-provider.md) | The official API is a model provider |
| [0080](0080-the-note-editor-is-called-a-system-prompt.md) | The note editor is called a system prompt |
| [0081](0081-the-prompt-names-the-room.md) | A prompt says which room the agent is speaking into |
| [0082](0082-upgrades-run-at-launch.md) | A schema upgrade runs at launch, behind a backup |
| [0083](0083-publishing-moves-the-update-channel.md) | Publishing moves the update channel, and something checks it |
| [0084](0084-profiles-in-the-account-menu.md) | Profiles live in the account menu |
| [0085](0085-interface-skins.md) | Interface skins: a style per skin, light and dark per skin |
| [0086](0086-delegation-runs-on-the-assignment-tree.md) | Delegation runs on the assignment tree |
| [0087](0087-native-macos-window-chrome.md) | Native window chrome on macOS, and its icon |
| [0089](0089-one-runtime-per-window.md) | One runtime per window, and profiles that stay open |
| [0090](0090-scheduled-automations.md) | Scheduled automations run on the assignment tree |
| [0091](0091-connector-authorization-and-attribution.md) | Connector authorization and attribution |
| [0092](0092-worktree-environment-preparation.md) | Worktree environment preparation |
| [0093](0093-session-lifecycle-status-ui.md) | Session lifecycle and status UI |
| [0094](0094-external-bot-import.md) | Import an external bot: read-only reader, grouped review plan, paused automations, update manifest |
| [0095](0095-source-ratchets-and-splits.md) | Source ratchets and the split refactor: per-file line caps, pinned TS suppressions and `any`, pinned Rust allows |
| [0096](0096-automation-reliability-and-focus-guards.md) | Automation run reliability, delivery retry, precheck testing, profile guards, dialog focus, and recoverable package export |

For a new decision, copy [the template](TEMPLATE.md), assign the next unused four-digit number, and use a descriptive English filename. Discuss it in a linked issue/PR. Record context, alternatives, consequences, and status; do not silently rewrite an accepted decision when direction changes. Add a superseding record and link both records instead.

Product naming: [0010: CowBot product name](0010-cowbot-product-name.md) and [0011: CowBot software rename](0011-cowbot-software-rename.md).
