# Codex fork features and tests

This fork adds MCP prompts and skills to the Codex CLI picker, suggests prompts, updates the CLI automatically, and integrates upstream releases.

[GitHub Releases](https://github.com/agoodkind/codex/releases) lists the pull requests in each new release. The [archived changelog](CHANGELOG.md) covers earlier changes.

## Manage MCP servers

Open `/mcp` in a main chat or a saved or temporary side chat. Press **/** to search. Select a server to inspect its tools, prompts, skills, resources, and configuration. The **Actions** tab includes bulk changes and retries.

The server menu groups actions by purpose. Blank lines separate tools and diagnostics from connection controls and project settings. The arrow keys skip these lines.

When Codex saves a change, reconnects a server, or refreshes its status, a progress screen blocks repeat selections. Codex returns to the menu after it checks the settings and tools. **Enabled** means the setting permits a connection. **Connected** means the server has connected.

If a request fails, **Try Again** shows what Codex can retry. If Codex saved the settings but could not check the result, it checks the status again. **Back** or **Esc** returns to the previous menu.

| Command | Behavior |
| --- | --- |
| `/mcp enable <name>` or `/mcp disable <name>` | Codex changes the private setting for this project. Use `all` to change all eligible servers. |
| `/mcp reconnect <name>` | Codex reconnects one server in this chat. Use `all` to retry failed or canceled connections and servers that need sign-in. |
| `/mcp login <name> [--environment <id>]` | Codex starts sign-in for the selected server. |
| `/mcp verbose` | Codex prints the full inventory in the transcript. |
| `/reload mcp` | Each chat on this app server reloads its MCP settings. Check connection status in `/mcp` while servers start. |
| `/reload skills` | Codex refreshes the current directory’s skills, including personal, bundled system, administrator, and plugin skills. |

The menu can also reconnect a server in all loaded chats with a matching registration. Clearing authentication removes the saved login. Enterprise servers can share one login.

Codex stores private project choices under `mcp_project_overrides` in the user configuration. It uses the Git root or the working directory outside Git. Select **Inherit** to remove an override. User-wide settings apply to projects without an override. Administrator restrictions still apply.

The interactive menu requires an app server that supports `mcpServer/manage`. With older servers, use `/mcp verbose` to inspect the inventory.

## MCP prompts and skills

Typing `$` lists prompts and skills from connected MCP servers alongside local skills. Each MCP entry includes the server name and an `[MCP Prompt]` or `[MCP Skill]` label. Enter inserts the selection into the draft. For example, selecting Tack’s orientation prompt inserts `$tack:tack_getting_started`.

Submitting the message loads the instructions from the selected server. Prompts accept arguments in the order the server specifies. Quotes group words into a single argument. If a required argument is missing or the server cannot load the instructions, Codex displays the error and restores the draft.

Codex sends the full instructions to the model. The transcript and message editor show only the original request, including command names and arguments. This also applies when reopening older conversations.

Codex discovers prompts with `prompts/list`. For servers that advertise the [MCP Skills extension](https://modelcontextprotocol.io/extensions/skills/overview), Codex lists skills with `skills/list` and retrieves the selected skill with `skills/get`. Codex checks skill metadata and verifies files against the server’s manifest when the server supplies one.

## MCP logins on macOS

The fork saves new MCP logins under **agoodkind-codex MCP Credentials**. When encrypted storage is active, the fork uses a separate encrypted file and Keychain key. The fork prefers its own login. If it lacks one, it can use an existing OpenAI Codex login when macOS permits access. Both installations renew a shared login in the same store.

Background checks never open a Keychain dialog. When macOS requires permission, the next local interactive launch asks **Use existing Codex logins?** before opening the terminal interface.

- **Proceed** lets macOS request access. Clicking **Deny** stops the remaining requests and turns off startup reminders.
- **Ask next time** postpones the question until the next interactive launch. Enter selects this option by default.
- **Don't ask again** turns off startup reminders.

Open **Configuration > Sessions > Keychain access** to retry or change the reminder. Logging out of a Keychain login in the fork leaves OpenAI’s credentials intact and stops the fork from reusing that login.

With `mcp_oauth_credentials_store = "auto"`, the fork can read existing file credentials. A failed Keychain save reports an error without creating a plaintext copy. Explicit `file` mode uses the shared plaintext file, including for logout. The `disabled` setting skips local MCP logins.

Enterprise MCP sign-in requires Keychain. Only `auto` and `keyring` modes allow access to local enterprise grants on macOS.

## OpenAI desktop tools on macOS

The fork uses OpenAI’s standalone Codex CLI under `CODEX_HOME` to start three local MCP servers.

| Server | When the fork uses OpenAI’s app server |
|---|---|
| `node_repl` | ChatGPT’s bundled executable runs without arguments and `BROWSER_USE_AVAILABLE_BACKENDS` includes `chrome`. |
| `computer-use` | The configuration starts OpenAI’s Computer Use client with `mcp`. |
| `computer-history` | The bundled Computer History plugin selects the Computer Use client with `computer-history mcp`. |

On the first call to each server, the fork verifies OpenAI’s signatures on the standalone CLI and the tool executable. A private [Codex app server](https://learn.chatgpt.com/docs/app-server) starts the tool outside the shell command sandbox with the experimental `process/spawn` API. The fork handles permission requests and preserves the original session and turn identifiers.

Each chat keeps its own process for each server. Retrying a failed HTTP connection to another MCP server preserves those processes, including the Chrome connection and the tabs that Codex controls.

The Chrome extension lets the CLI list and control Chrome tabs. Opening ChatGPT’s [built-in browser](https://learn.chatgpt.com/docs/browser?surface=cli) in a desktop chat does not give the CLI access to those tabs.

The fork closes the tool host when the conversation releases its connection. If the host disconnects during a call, Codex reports the failure without repeating the action.

## Configuration

Open `/config` in a main or side chat. Press **/** to search across tabs.

| Tab | Settings |
| --- | --- |
| Appearance | Inline reasoning and reasoning status |
| Input | Prompt suggestions and the stash shortcut |
| Sessions | Startup mode, questions, agent reactions, and compaction |
| Models | Current model, providers, model preferences, Delegation, chat title model, and reasoning summary |
| Access | Prompt hooks and Keychain access |

Codex shows **Keychain access** only in local macOS sessions that use Keychain for MCP credentials.

### Emoji and agent reactions

Type `:` at the start of a draft or after a space or newline. The picker shows common emoji above the draft. Type part of a name or shortcode to narrow the list. Use Up and Down to select an emoji. Enter or Tab inserts it without sending the message. Escape keeps the typed text.

When the terminal and server support reactions, the agent can use `react_to_message` to end a turn with one emoji. On macOS, the full-screen transcript in Rex, Ghostty, and Kitty centers the emoji across the flat bottom edge of the latest sent user message when the row below is clear. Native scrollback and terminals without this graphics support show the emoji inside the bottom padding. Neither display adds a row. Reopening a saved chat restores the reaction. Codex displays an ordinary reply containing only an emoji as a separate message.

**Agent reactions** defaults to On. Turn it off to prevent new reactions. The picker and saved reactions remain visible.

```toml
[tui]
agent_reactions = false
```

### Questions

Choose how Codex asks for a decision. These settings enable questions in Default, Plan, and Delegation modes.

```toml
[tools.experimental_request_user_input]
enabled = true
mode = "wait"

[features]
default_mode_request_user_input = true
```

| Mode | What the terminal shows | When work continues |
| --- | --- | --- |
| `wait` (default) | The picker opens immediately. | Codex waits for an answer. Esc interrupts the turn. |
| `open` | The picker opens immediately. | Codex continues independent work. |
| `shortcut` | A question count and the current shortcut appear near the composer. | Codex continues independent work. |

Use **Shift+Left** or **Alt+Up** by default to open pending questions. Codex keeps unanswered questions across turns and restarts, even before anyone starts an answer. The question editor keeps each partial answer separate from the main draft. Press **Enter** to send the answer. After a turn ends, answering starts a new turn in the same chat. Press **Ctrl+]** to skip a question. Codex records the skip for the model without starting another turn.

The waiting mode disables separate asynchronous messages. Progress updates remain available. Codex always waits for secret answers.

## Switch collaboration modes

Choose **Sessions > Startup mode** in `/config` to start new chats in Default, Plan or Delegation. The terminal saves this preference as `tui.startup_mode`. Resuming a chat preserves its saved mode.

After Codex proposes a plan, select **Implement Plan With Subagents**. The team summary lists each agent on a separate line with its provider, model, and reasoning effort. Choose a delegation level to see its suggested tools. Press **Space** or **Enter** to change a tool. Select **Implement Plan** to start work. **Back** and **Esc** return to the plan without starting work.

Press **Shift+Tab** in the composer to cycle through Default, Plan and Delegation without opening a menu. Codex skips Delegation until a team exists. During startup, Codex counts each press and shows the pending selection. When a chat reopens, Codex starts the cycle from its saved mode. Codex applies the selection before sending the first prompt. If the mode is unavailable, Codex keeps the draft for editing.

Enter `/plan` to select Plan. Open Delegation with `/delegation`, **Enter Delegation Mode** in `/model`, or **Models > Delegation** in `/config`. **This Chat** controls the team and permissions for the current chat. **All Chats** manages saved teams and defaults. Select **Enter Delegation Mode** to use the team in this chat.

Delegation menus use unnumbered rows. Press **Up** or **Down** to highlight a row. On a row with two buttons, use **Left**, **Right** or **Tab** to choose a button and **Enter** to activate it. The accent color marks the primary action.

Both commands and **Shift+Tab** work during a turn. Tools already running finish. Codex skips calls from the previous reply that have not started and tells the model why. The next model request uses the selected mode. If the reply finishes the turn, Codex waits for another message.

If a prompt after `/plan` exceeds the input limit, Codex restores the draft with its plugin references. Shorten the prompt and press **Enter** to retry.

An agent can call `enter_plan_mode` to start planning. Only the operator can switch back to Default. After the operator selects Default or approves implementation, Codex asks before the agent can return to Plan during that turn. Select **Enter Plan mode** or **Stay in Default**. Codex waits for this decision even when other questions run in the background.

### Choose a delegation level

Open **Models > Delegation > Default Level** in `/config` to set the default for all teams. In `/delegation`, select **Delegation Level** to choose a level for this chat or **Use Global Default** to clear its override.

Choosing a different level replaces the suggested tools. Choosing the current level again preserves custom permissions. In an active Delegation chat, changes apply to subsequent tool calls. In Plan mode, Codex waits for **Implement Plan**.

| Level | Coordinator responsibilities | Suggested tools |
| --- | --- | --- |
| Delegate Everything | Assign substantive work to subagents and summarize their results. | Coordination only |
| Verify and Review Only | Check the changes and ask subagents to correct problems. | File inspection |
| Help with the Work | Delegate most tasks and handle smaller changes directly. | File inspection, commands and editing |
| Share the Work Equally | Split implementation roughly evenly between the coordinator and subagents. | File inspection, commands and editing |

The coordinator can manage subagents, update the plan and ask questions. **Search the Web** adds web search when the provider supports it. **Run Commands and Edit Files** also allows reading files through commands. Workspace restrictions and approval settings still apply.

The level guides how the coordinator divides work. Codex enforces the selected tool permissions. Switching teams preserves both choices.

## Choose a provider and model

In Default or Plan mode, type `/model` or `/models` and press **Enter** once to open the picker. Select a model or cancel to return to chat. Commands with arguments apply the selection directly.

In `/config`, select **Models > Current model** to open the picker. After a selection or cancellation, Codex shows **Models** with the current choice.

Choose a provider, account, and model. Codex skips a level when only one choice exists. Search at the top to find a model across providers, or search inside an account to narrow the results. Press **Esc** to go back without changing the selection.

Open **Models > Model preferences** in `/config`. Choose an account and a model, then choose the normal reasoning level and the account’s Plan mode level. **Use catalog default** follows the model catalog. **Use global Plan mode default** follows the global Plan setting. **Automatic** clears both account settings.

The model list still highlights the last model for this chat first. The reasoning picker highlights the default for the active mode and marks the chat’s level with `(current)`. Pressing **Enter** applies the highlighted level to this chat. Pressing **Esc** keeps the current level.

In this example, Neon uses Medium when leaving Plan mode. The Gemini account uses High when entering Plan mode. These settings do not switch new chats to Gemini.

```toml
[model_picker.gemini]
model = "Neon"
reasoning_effort = "medium"

[plan_mode_reasoning_effort_by_provider]
gemini = "high"
```

In local chats, changing the model, account, reasoning effort, or speed stops the current reply. Codex lets running tools finish and skips pending tool calls. The selected provider receives the chat history and tool results on the next request. Codex continues the task automatically, even if the previous model was writing its final answer.

Codex remembers the selection for this chat. Switching providers leaves ChatGPT signed in and preserves the default for new chats. Forks inherit the selection and can change it independently.

After a provider switch, Codex records which replies the current provider can reuse. Reopening a fork preserves that selection across restarts and compaction. Codex keeps the current provider’s reasoning summaries and signatures without restoring earlier provider instructions or duplicating tool declarations. Workspace rules and permission changes still apply.

After a provider switch, automatic compaction and `/compact` send only the current request’s compaction trigger. Ordinary turns discard triggers from earlier requests.

Saved and temporary side chats start with the parent chat’s model. Choosing **Current model** in a side chat changes only that chat. Global settings still apply across chats. For example, `/model gpt-5.5 --reasoning=high` selects GPT-5.5 with high reasoning effort. Reopening a saved side chat restores its selection. Side chats exclude Persistent mode and models that require Daybreak.

Open **Models > Model providers** to configure one entry per account. The ID in the table heading, such as `work`, identifies the account in saved chats. Set an optional `name` to display a friendlier label. Export the key in the terminal that starts Codex. This example adds an OpenAI key and a gateway that implements the Responses API.

```toml
[model_providers.personal]
name = "Personal"
base_url = "https://api.openai.com/v1"
env_key = "OPENAI_PERSONAL_KEY"

[model_providers.work]
name = "Work"
base_url = "https://gateway.example.com/v1"
usage_url = "https://gateway.example.com/v1/usage/me"
env_key = "WORK_API_KEY"
discover_models = false

[[model_providers.work.models]]
id = "work-fast"

[[model_providers.work.models]]
id = "work-coder"

[model_providers.work.models.reasoning]
levels = ["none", "low", "medium", "high"]
default = "medium"
supports_summary = true
```

When the workspace enables Git attribution, Codex asks the active provider to include its configured co-author in commit messages. To credit Gemini, add this line to the existing `[model_providers.gemini]` table.

```toml
git_co_author = "Gemini <gemini-code-assist@google.com>"
```

Use one name and email address on a single line. Codex supplies the `Co-authored-by:` prefix. Providers that omit this setting use `Codex <noreply@openai.com>`. Switching providers changes the commit instructions on the next model request. This setting does not enable attribution or change the pull request credit.

OpenAI’s CLI and the ChatGPT app read the same `~/.codex/config.toml` file and require this table format. Codex also accepts the `[[model_providers]]` list from version 0.179.0+ag.38 and keeps that format when it saves changes.

Codex uses the explicit list for Work and requests the Personal catalog from the provider’s models endpoint. A provider can also specify `model_catalog_url` for a Codex catalog. A standard model list supplies IDs only. Codex filters known incompatible model families and treats unfamiliar models as text models. By default, Codex combines discovered models and configured models by ID. Explicit settings override matching catalog entries. Set `discover_models = false` to use only configured entries.

Custom providers can omit `priority` to use each model’s position in the catalog. Codex disables verbosity controls when the provider omits `support_verbosity`. It enables only the experimental tools that the provider lists in `experimental_supported_tools`. A model can omit both `model_messages` and `base_instructions`. Codex still uses the reasoning levels and context window that the provider advertises.

While a provider loads, the picker shows its name with `(loading...)`. Other providers remain available. If discovery fails or the provider does not offer any selectable models, the picker shows `(disabled)` and the reason.

When the saved provider no longer exists, Codex opens the chat history and asks for a replacement. Press **Esc** to read the conversation or **M** to reopen the picker. Codex pauses replies, recaps, prompt suggestions, and generated titles until a selection succeeds.

Codex saves the replacement for this chat immediately, even if the chat closes before the next message. The original conversation and its drafts stay intact.

### Identify a subagent

The terminal shows each worker's nickname, job, and model, such as **Goodall** (Tooling pr) [Neon xyz]. The nickname uses the thread color from the active theme. When Codex learns the nickname after the first activity, it updates the existing row.

Chat shows the model name in square brackets using dim, regular-weight italics. The watch-only transcript shows the model name at the bottom left without brackets. It uses the active theme’s model color when status line colors are enabled. Codex omits the label when it does not know the worker's model.

Codex chooses new nicknames from a list of historical figures unless the role supplies its own choices. Saved workers keep their nicknames.

### Create an agent team

A team has one coordinator and one or more subagents. The coordinator chooses a team member for each assignment. Each member can use a different account, model and reasoning effort. Delegation menus show each setting, its value and an explanation. Narrow terminals wrap explanations below their rows.

Select **Set Up With Codex** in **Manage Teams**, or enter `$setup-team` in chat. Include preferences such as `$setup-team Review Go code with Gemini and prioritize quality` to skip questions those details answer.

Codex asks about the work, priorities, coordinator and providers. The current model uses the answers, available models and saved team names to recommend a team in a separate read-only session. Choose **Make Changes** to revise the recommendation or **Review Team** to edit it. Only **Save Team** writes the team to settings.

After saving a recommendation in settings, choose a default delegation level and review permissions, or select **Keep Current Setting**. These defaults apply to all teams unless a chat has its own settings. Select **Use Team Now** to switch the current chat.

To choose each member manually, follow these steps.

1. Open `/delegation` and select **New Team**. If a team already exists, open **Manage Teams** first.
2. Enter an optional name. Select **Coordinator** and choose a model. Keep **Model Default** or open **Reasoning Effort** to choose a level. Select **Save Coordinator**.
3. Open **Subagents** and select **Add Subagent**. Choose a model to see its reasoning effort and capability.
4. Keep **Balanced** or select another capability. **Speed** suits quick lookups and simple edits. **Balanced** suits implementation and review. **Deep** suits complex investigations. This choice guides task assignment without changing the model’s reasoning effort.
5. Select **Save Subagent** to add the model to the list. Add more subagents as needed. Multiple members can share a capability or use one model with different reasoning efforts.
6. Press **Esc** or select **Back** to return to **New Team**. Select **Save Team** to write the team to `delegation.teams`. Older model pairs open as teams with one Balanced subagent.

To edit a subagent, open **Manage Teams**, select a team and open **Subagents**. Select a member to change its model, reasoning effort or capability. Select **Save Subagent** to return to the team editor. **Undo Removal** restores the last member removed from the open roster. **Save Team** saves all changes together. Chats use the new settings the next time they select that team. Sending another message keeps the current settings.

When a chat reopens with a team that is no longer available, sending a message opens **Agent Teams** and keeps the message in the composer. Choose a replacement or press **Shift+Tab** to return to Default. Press **Enter** to send the draft.

To delete the global default when other teams exist, choose its replacement and confirm **Delete Team**. **Back** keeps both teams and their preferences.

### Choose a team for each provider

Codex uses the first saved team as the global default. Select **Global Default** under **Delegation** to change `delegation.default_team`. Reordering teams preserves that choice.

Open **Provider Overrides** and select an account. Choose any saved team or select **Use Global Default** to remove that account’s preference from `delegation.provider_overrides`. Codex checks the chat’s account when entering Delegation. For example, a Gemini chat can select a team with an OpenAI coordinator.

During Delegation, `/model` and `/delegation` open the same menu. Select **Team** to switch teams immediately for this chat. Switching providers shares the chat history with the new coordinator’s provider. Existing workers finish their assignments with their original models. **Exit Delegation Mode** restores the previous account, model and reasoning effort. If a team member becomes unavailable, edit the team or choose another team.

Codex ignores the retired `[subagent_model]` setting. Default and Plan modes use ordinary subagent selection.

A V2 parent can interrupt a worker and start another one. Codex waits for the interrupted turn to release its execution slot before confirming the interruption. A later assignment can reuse the worker.

The selected provider receives the task and any inherited conversation history. A parent can choose `fork_turns="none"` to start without that history. When the child uses a different provider, Codex uses the child model's instructions and keeps shared instructions in both modes. Codex reports unavailable accounts, missing credentials and unknown models without switching accounts.

Codex checks native model and effort selections against the saved team. Assignments to another provider use the shared task tool. If a worker tries to send a private message to another provider, Codex rejects the message and asks the worker to report its result in the final answer.

New chats use V2 tools when agents are available. Changing models keeps those tools. A message alone does not start an idle worker. A follow-up task starts work, and Codex reports the result to the parent automatically.

Reopening a V1 chat preserves its transcript and previous results. New tasks use fresh V2 workers. Reopening the chat again restores those workers. Existing V3 chats keep their original messaging behavior.

When a saved V2 worker lacks a task path, Codex checks its recorded session and parent before restoring it. The parent still controls input to that worker.

The model lookup tool `list_agent_models` groups choices by provider ID. Use `provider_agents.spawn_agent` to share a plain text task with another account. Use `provider_agents.followup_task` for another task on that worker when the runtime supports follow-ups. OpenAI's built-in collaboration tool keeps its private message format.

### Choose reasoning effort

Codex uses the public OpenAI model list without requiring additional capability fields. For an unfamiliar model, Codex omits reasoning effort and model-specific instructions unless the provider supplies a template or the configuration specifies an override. Explicit user instructions and workspace rules still apply.

Highlight a model in `/model` to inspect its supported reasoning levels and summary support. Configure these under the model’s `reasoning` table. Include the catalog default in `levels`. Codex uses that default when the account lacks a supported normal level. If the provider does not list any levels, Codex skips the picker and lets the provider choose. **None** explicitly disables reasoning when available.

If a provider accepts summary requests but its catalog omits that capability, set `supports_summary = true` for that model. Include its supported effort levels and default in the same table. Set `model_reasoning_summary` at the top level to choose the level of detail.

### Choose how Codex displays reasoning

Codex keeps each reasoning summary where it first appeared, even when a message, tool call, or proposed plan starts before the summary ends. Reopening a chat restores summaries that the server saved. Codex keeps encrypted reasoning private.

If a follow-up interrupts a summary before the server reports its completion, Codex keeps the visible text and changes **Thinking** to **Thought** when the next thought starts or the turn ends.

In full-screen chat, adjacent summaries share one **Thinking** heading. When they finish, Codex adds their durations and shows the total, such as **Thought for 16s**. If any summary lacks timing information, Codex shows **Thought**. Expanding a turn separates summaries wherever a tool call or message appears between them.

Open **Appearance** in `/config` to set **Inline reasoning** and **Reasoning status** independently. The following options correspond to keys under `[tui.reasoning]`.

| Inline reasoning | `inline` | Full-screen chat |
| --- | --- | --- |
| Collapsed by default | `collapsed` | Codex shows only the heading until clicked. This is the default. |
| Expanded by default, collapse on completion | `collapse_on_completion` | Codex expands the summary as it streams and collapses it when it finishes. |
| Latest thought expanded | `latest_expanded` | Codex keeps the latest thought open across tool calls, messages, and turns until a new thought starts. Clicking a heading overrides this behavior for that thought. |
| Expanded by default | `expanded` | Codex shows the summary until the reader collapses it. |
| Always expanded | `always_expanded` | Codex shows the full summary without a toggle. The heading and text align with the tool call arrows. |

Click a heading to expand or collapse that summary. Codex preserves an explicit choice when the summary finishes. Native terminal scrollback keeps the full text. Set `hide_agent_reasoning = true` to hide summaries in chat.

| Reasoning status | `status` | Row above the composer |
| --- | --- | --- |
| Live preview | `preview` | Codex shows the latest reasoning line by default. |
| Working | `working` | Codex shows **Working** and the interrupt shortcut. |
| Stop hint only | `hint` | Codex shows only the interrupt shortcut. |
| Hidden | `hidden` | Codex hides the reasoning row. The interrupt shortcut still works. |

In Plan mode, a reply can include an explanation followed by a proposed plan. Collapsing the work section keeps both visible even when the provider omits the message phase.

### Check usage and limits

Open `/status` to check the active provider on **Overview**. With additional providers configured, select **Providers** to compare them. Codex lists the active provider first and groups ChatGPT subscription limits under ChatGPT.

Set `group` and `account` together to list several accounts under one heading in **Providers**. For example, these entries show **Personal** and **Work** under **Lab**. The model picker also groups these accounts. **Overview** shows the full provider name.

```toml
[model_providers.lab_personal]
name = "Lab (Personal)"
group = "Lab"
account = "Personal"
base_url = "http://localhost:11438/v1"
usage_url = "http://localhost:11438/v1/usage/me"
env_key = "LAB_API_KEY"

[model_providers.lab_work]
name = "Lab (Work)"
group = "Lab"
account = "Work"
base_url = "http://localhost:11439/v1"
usage_url = "http://localhost:11439/v1/usage/me"
env_key = "LAB_API_KEY"
```

Codex lists the active account first in its group. Each account shows its own limits and token counts. If two accounts share a label in one group, Codex adds their provider IDs to distinguish them. Omit both labels to keep a standalone entry.

In `/statusline`, select `provider` to show the provider name, such as ChatGPT or Gemini. Select `model` for the model name or `model-with-reasoning` to include the reasoning level and applicable service tier. Select both a provider and a model item to show both in the chosen order.

Select `agent-label` to show the current agent in a multi-agent conversation. Codex leaves this item unchecked by default and omits it in single-agent conversations.

When Work reports 59 of 60 requests remaining, the five-hour item in the status line shows **Request limit 98% left**. Codex warns when 25% or less of a request or token limit remains and again at zero.

The `weekly-limit` item shows the active account’s weekly quota from `/status`, for example **weekly 61% left**. If the account does not report a weekly quota, Codex shows the lower remaining percentage from the model’s **Text limit** and **Project text limit**. If only one token limit has a percentage, Codex shows that limit. Codex hides the item when neither quota nor token percentages are available.

Codex reads [OpenAI rate limit headers](https://developers.openai.com/api/docs/guides/rate-limits) from model responses. Open `/status` to see the counts and reset times that the provider reports. Opening the panel refreshes ChatGPT limits without sending a model request.

Set `usage_url` for each account that reports rolling limits or monthly spending. Use a trusted endpoint because Codex sends the provider’s credentials. For example, if Work reports five-hour and weekly limits, **Providers** shows the percentage left and any reset time for each window, even while ChatGPT is active. Each account refreshes independently. See [Provider limits and spending](../codex-rs/app-server/README.md#provider-limits-and-spending-in-account-usage-reads) for the response format.

The cache hit percentage divides total cached input by total input. Reasoning tokens count toward output. Codex shows **unknown** for missing measurements. Suggestions and titles have separate totals for the current client view.

### Choose models for chat titles and prompt suggestions

In `/config`, open **Models > Chat title model** or **Input > Prompt suggestions > Model**. Both settings open the `/model` picker. Select a provider and account, then select a model or enter a model ID. Search from the first page to find models across accounts.

The selected provider receives chat context for that feature. Codex keeps the current conversation and the other feature on their own providers. Select **Use chat model** to follow the conversation when it changes models.

This example sends title requests to OpenAI and uses the conversation's model for suggestions.

```toml
[tui.feature_models]
chat_titles = { provider = "openai", model = "gpt-6-luna" }
suggestions = "chat"
```

Codex reads older settings for each feature until a selection replaces them. A legacy feature model overrides the shared model and uses the shared provider or, by default, the conversation's provider. Older releases ignore the new table. Codex does not retry failed requests with another account.

## Edit a running goal

With Goals enabled, enter `/goal Investigate the failing tests` to save the objective and start work with the current model. Enter `/goal` to see the objective, status, and usage.

The footer shows **Delegation** for an unnamed team and **Delegation (Development)** for a team named Development. The team list identifies unnamed teams by their models. The footer also shows the goal status when both fit.

Enter `/goal edit` while Codex works. Edit the existing text and press Enter to update the objective. Codex continues the current turn and preserves the goal’s token budget and usage. Press Esc to cancel the edit.

Use `/goal pause` to pause the goal and `/goal resume` to continue. Use `/goal clear` to remove it.

Use `/persistent` to toggle Persistent mode. If the current model lacks support, Codex offers eligible models.

## Mention another chat

The Codex daemon provides local chat tools through `codex_threads`. Local chats can use them on start, resume, fork and recovery. Remote Control sessions without a local client, subagents and isolated tasks do not receive these tools.

By default, Codex includes `list_threads` and `read_thread` in the first model request even when tool search is active. Strict Code Mode keeps these tools available through discovery. Other chat tools follow the usual discovery and approval rules.

The terminal uses `codex_tui` for worktrees, sidebar previews and Cloud reads. It also supplies local chat tools when an older daemon lacks them.

Type `@` to open **Chats**. Press the right arrow for **All Results**. When chat search is disabled, Codex opens **All Results** directly.

**Chats** shows **Searching…** until a match appears or every chat source responds. If the search finishes without a match, the picker shows **No matches**.

Both tabs show how long ago each chat changed. Codex uses the creation time when it cannot determine the last update and shows `-` when neither time is available.

Type part of a title, then press Enter or Tab to insert a reference. Codex reads the selected chat when it needs the conversation.

In the full-screen transcript, click a Codex chat mention such as `@rename` in a sent message to read that chat in the sidebar. Chat mentions open the same **Watch only** split view as subagent links. The title appears in the tab. The lower left corner shows the model alongside the reading, search and selection shortcuts. The preview follows new replies until scrolling pauses it. Press End to return to the latest reply. Terminals narrower than 100 columns display the preview at full width.

Select **Open chat** to switch conversations. Press Esc in the preview or click **×** to restore the previous sidebar. Previewing a chat does not take control of it from another terminal.

If Codex cannot read other chats, the picker shows **Chat mentions unavailable**. Keep the picker open to retry automatically. Other results remain available.

Codex adds incoming messages to the active turn. The chat displays each message as soon as it accepts it. The model reads it with its next request. An idle chat starts a turn immediately. Older clients can still send `queueWhenBusy`, but the daemon ignores that setting.

When asked to coordinate, Codex should check existing work before contacting another chat. The messaging instructions ask agents to combine necessary requests, omit routine updates and stop replying once they resolve the issue.

The full-screen transcript shows the other chat’s title for each incoming and outgoing message. **Side chat** identifies a child of the current chat. **Main chat** identifies its parent. **External chat** identifies another conversation. Codex uses the last eight characters of the thread ID only when it cannot find a title.

## Message a local Claude Code session

On macOS and Linux, open Claude Code and a Codex chat under the same operating system account. Use the same Claude configuration directory for both applications. Claude Code must have a private session directory.

Type `@` in Codex and select a Claude chat under **Chats**. Ask Codex to send a message. Selecting the chat alone does not send anything or grant access to its history. Codex can also list live chats with `list_claude_sessions` and send text with `send_message_to_claude`. The usual Codex tool approval rules apply.

In Claude Code, type `@codex-` to choose an open Codex chat. Each main chat and side chat runs a separate inbox process. Claude can see its name, working directory and activity status. Closing the last local connection removes that inbox.

A message starts a turn in an idle chat or adds context to an active turn. Codex asks before delivering a message when only one chat skips permission prompts. A message cannot approve an action. A successful socket write does not confirm that the other model read the message.

## Inspect the main chat and manage its workers from a side chat

Ask “status?” in a saved or temporary side chat. Codex instructs the model to check the main chat and its relevant workers unless the conversation establishes another subject. Reading activity does not start a turn or send a message.

For large responses, `read_thread` shortens tool output and marks the response as truncated. To request earlier activity in a local turn, pass its `nextItemCursor` as `itemCursor` with the original turn selection.

The side chat instructions require an explicit request for each action. For example, “Ask the main chat’s audit worker to rerun the tests” assigns work to that worker. “Stop the audit worker” interrupts its current task. A later assignment can start another turn.

With multi-agent V2, `list_agents` accepts `main:` as a path prefix. The result identifies workers in the open parent chat and supplies a target for messages, assignments and interruptions. To start a new worker in the main chat, the model prefixes the task name with `main:`. That worker starts with a fresh assignment. Ordinary worker calls still use the side chat’s team.

Ask the side chat to send a specific message, for example, “Let the main chat know the test passed.” The prompt tells the model to send only when the user explicitly asks in that side chat. Asking for a draft, mentioning the main chat, or quoting an earlier request does not authorize sending.

Side chat, external chat, and subagent titles start at the left edge of the transcript. Expand a message, assignment, or result to read its text as a dimmed quote with the vertical bar that marks command output. Codex keeps the vertical bar out of copied text. When an older record or an encrypted message lacks display text, expand the subagent title to see the task path.

## Fork a chat

When `/fork`, `codex fork`, `codex exec fork`, or `/continue` creates a chat, Codex tells the model to resume inherited work only if the user asks in the new chat. The original chat may still be working on that task. Codex saves this instruction with the new chat without displaying it in the transcript. Cloud forks do not support this instruction.

## Continue a side chat in its own saved session

1. Enter `/continue` in a side chat. To give the session a title, enter `/continue Release notes`.
2. Let Codex finish the reply and queued messages. The waiting notice stays above the composer while the conversation scrolls. Enter `/continue` again to cancel the wait and keep working in the side chat.
3. Continue in the new tab or window. Once Codex confirms that the new session accepts input, it closes the original side tab and returns to the parent chat. The parent keeps working independently.

Codex saves the session even if the side chat was temporary. It includes the parent conversation up to the start of the side chat and the messages from the side chat. It keeps the model, reasoning effort, working directory, and permissions. A saved side chat remains available under **Side chats**. A temporary side chat closes permanently.

| Terminal | Where the session opens |
| --- | --- |
| tmux or Zellij | Codex opens a window or tab in the current multiplexer session. |
| Rex, WezTerm, or kitty | Codex requests a new tab. Kitty requires remote control. |
| Ghostty or iTerm2 on macOS | Codex opens a tab when it can identify the source window. Otherwise it opens a window. |
| Apple Terminal or Windows Terminal | Codex opens a new window. |

A detected multiplexer takes priority over the terminal application. For unsupported terminals and remote workspaces, Codex opens the session in place. Press **←** at an empty prompt to select the original chat again.

If a launcher rejects the request, Codex explains the failure and opens the session in place. If Codex cannot confirm that the new session opened, it keeps the side chat open. Check the destination first. If necessary, run the displayed `codex resume` command.

In a side chat, `/fork` displays a reminder to use `/continue` and leaves the tab open. Main chats still use `/fork`.

If Codex cannot open the new session, it leaves the side chat open. Clicking **×** manually still asks before stopping a reply, discarding input, or closing a temporary chat.

## Rename a conversation

Enter `/rename` and press **Enter** once. The empty composer shows **Generating title…** in place of the next-message suggestion. Typing a draft hides the message without canceling the rename.

Codex asks the model for different wording based on the latest task. It saves the result and reports when the model repeats the current title. If the command fails, Codex reports the error and keeps the existing title.

Codex requests three to five words with a single hyphen between words, such as `debug-fork-auto-rename`. Each word can contain lowercase letters from a to z and digits. The 36-character limit includes the hyphens. The first title, automatic reviews, and bare `/rename` use the same output schema.

For saved chats, `/rename` and automatic title reviews use up to eight recent requests and two recent assistant replies. Codex keeps the beginning and end of long messages. It omits tool results, images, and progress updates from this history. Replies and prompt suggestions still use the full model context.

If the first title request fails, Codex uses an excerpt from the opening message as the title. Codex reviews the title after each proposed plan and every fifth completed turn. It checks once when both occur together. During a review, the model can replace a title that does not match the format or the current task. It can also replace a vague title as the task becomes clearer. It keeps a recognizable title during follow-ups and brief detours. A failed review leaves the title alone.

Enter `/rename Fix daemon updates` to save **Fix daemon updates** exactly and stop automatic updates. Codex records the last automatic title and turn count under `CODEX_HOME`. It leaves existing titles alone when it cannot verify their origin. Run `/rename` without arguments to generate a fresh title and resume automatic updates.

Initial titles, automatic reviews, and bare `/rename` use the chat title model. Turning off `tui.suggestions.automatic` does not disable title generation.

## Keep recent messages during compaction

Enter `/compact --keep 30%` to summarize older work and keep the newest complete messages and tool exchanges that fit within 30% of the conversation’s estimated token count. Codex puts the summary before those messages. It keeps each tool call with its result, even when tools run in parallel.

Choose **Sessions > Compaction** or set `compaction.keep_recent_percent = 30` to apply the same limit to automatic compaction and to `/compact` without arguments. Use a whole number from 0 through 99. Omitting the setting or setting it to zero preserves ordinary compaction.

The command overrides the setting once. For example, `/compact --keep 0%` requests ordinary compaction for the current command. App server clients can specify the same override with the optional `keepPercent` field on `thread/compact/start`.

Codex excludes system instructions from the percentage. If the summary and recent history exceed the context limit, Codex reports a smaller target and retries. If the smaller target still exceeds the limit, Codex uses ordinary compaction. The experimental token budget feature resets the context without requesting a summary and ignores this setting.

## Recall earlier prompts

Press **Up** in an empty composer to recall earlier prompts from the current chat. Press **Down** to return to newer prompts. Recall includes prompts sent before the chat resumed or the CLI restarted. In a new chat, **Up** does nothing until the first prompt.

Forks and side chats recall their own prompts and any inherited prompts that Codex loads into the transcript when the chat opens.

Press **Ctrl+R** to search the same prompts. Neither shortcut shows prompts from other chats.

## Read automation cards in chat

When a reply includes an automation card, Codex shows the task title and any schedule and status it can read from the latest matching tool result before that reply in the same turn. Reopening the chat shows the original details. Codex does not refresh or change the task.

If Codex cannot match the card to a task, it shows **Automation details unavailable**. Raw transcript mode preserves the original markup.

## Read command results in chat

Enter a command with `!` to run it locally and send its result to the agent. Codex includes the command, exit status, duration and output. The agent responds automatically even when the command fails or prints nothing. If the agent is already working, it reads the result on its next request. Canceling a command does not start a reply.

The terminal requests this behavior with `resumeAgent: true` on `thread/shellCommand`. Other clients can omit the field to keep a standalone command from starting an agent response.

Codex hides the background terminal count during a turn. Use `/ps` to inspect running commands or `/stop` to close them. When the turn finishes or stops early, Codex shows the number of terminals still running above the input box.

In full-screen chat, Codex keeps each collapsed command group on one line. Starting another command leaves the completed summary in place. Each redraw includes the results that arrived since the previous redraw.

Codex reserves room for counts. When another target would wrap the row, Codex adds a count such as **Read chatwidget.rs, +10 more**. The failure count includes failures among those additional calls. Codex reports rejected and interrupted calls separately.

Expand a command group to see each action under its original heading. Codex shows failed actions in red and keeps successful rows in place. Open a failed action to see its command, output and exit status together.

Open a successful action to see the original command. Open the command to read its output. Codex omits the last arrow when a successful command prints nothing or repeats the action label, including quotes around a branch name. Extra lines remain available.

Ripgrep headings show the search scope and pattern, as in **Searched src and tests for timeout or retry**. Codex distinguishes file listings, matching filenames, line counts, extracted matches and context around a match. Expand a search to see its original command and result.

Some commands use nonzero exit codes for ordinary results. Codex excludes empty searches, pending checks and differences between files from the failure count. When GitHub reports that a branch lacks a pull request, Codex shows the branch, as in **Checked PR for feat/delegation-mode**. If the output omits the branch, Codex keeps `gh pr view`.

Codex reads literal parts of a command without expanding wildcards or evaluating shell expressions. If a command redirects output, the heading can show the log filename. Codex does not read that file to guess why the command failed.

Expanded details can identify the environment and the reported error. For example, a Ruff report from `uv run` can show **Ruff found 2 errors**.

Codex recognizes renamed Rust test programs when the reported totals agree with the number of tests that started. It also distinguishes a shell permission error from a program that started and then reported a panic, an exception or a missing library. If the command stops without an explanation, the heading shows only what Codex can verify.

While commands run, Codex groups related actions in the order they first appear. When a message closes the group, Codex ranks the heading once. Merges, deployments and releases appear first, followed by other changes, checks, reads and generic commands. Actions with equal priority keep their original order. Expand the group to see every command in execution order.

Codex combines actions on one target and uses the highest priority among them. For example, **Viewed and merged PR #1750 into main** keeps both verbs and links the number to the pull request. Codex also links each number in the expanded rows when it can identify the repository. Matching numbers from different repositories stay separate.

Codex lists pull request numbers before the details it inspected, as in **Viewed PR #285, #284, reviews, comments, and commits**. Each number links to its own pull request when Codex knows the repository. Expand the group to see which details Codex read for each pull request.

Codex can replace “and” with a comma in an earlier list to fit another action on one line. Repeated reads of one file can show a count such as **Read README.md ×3**. Codex drops the count if another action needs the space. Once the heading shows **+N more**, later commands update the counters without rearranging visible targets.

When files share a name, Codex includes enough parent directories to distinguish them. On narrower terminals, **Read assets/query.graphql and src/query.graphql** can become **Read query.graphql (assets, src)**. For `ls ../..`, Codex shows the directory two levels above the command’s working directory.

Codex combines related actions in the heading. For example, when Git creates a detached worktree, creates a branch there and switches to it, the heading shows the worktree and its new branch together. Opening the group reveals all three commands.

| Operation | Example heading |
| --- | --- |
| Commit | Committed **a1b2c3** to **feature/login** |
| GitHub push with one open pull request | Pushed to **#42 Add login**, +6 more |
| GitHub push when the title would wrap | Pushed to **PR #42**, +6 more |
| GitHub push without a unique match | Pushed to **feature/login** |
| Merge | Merged **origin/main** into **feature/login** |
| Rebase | Rebased **feature/login** from **develop** onto **main** |
| Branch or worktree change | Created worktree **widgets** for branch **feature/login** |
| Git file lookup | Read **.github/renovate.json** at **HEAD** |
| Whitespace check | Checked whitespace in **origin/main...HEAD** |
| Image preview | Viewed **clip.png** |
| Clock lookup | Checked **local time** |
| File download | Downloaded **clip.png** and 2 other files |
| File comparison | Compared **first.png** with **second.png** |
| GitHub release lookup | Viewed releases for **terrakube-io/terrakube** |
| Repository lookups | Viewed tags and releases for **terrakube-io/terrakube** |
| Cargo commands | Ran **cargo test** and **build** |
| Rex capture | Read terminal output |
| File copy | Copied **before.json** to **after.json** |
| Pull request edit | Added label to **acme/widgets#42** |
| Two pull request edits | Updated **acme/widgets#42**, **#43**, +6 more |
| Pull request lookup | Viewed PR **#42** |
| GitHub stack submission | Created PR **#41** in **acme/widgets** from branch **auth**, created PR **#42** in **acme/widgets** from branch **api** |
| GitHub merge queue | Added PRs **#41** and **#42** to the merge queue for **main** |
| GitHub checks | Checked **acme/widgets#42** |
| GitHub Actions | Workflow **Build** passed |
| GitHub issues and releases | Published release **acme/widgets v1.4.0** |
| Graphite submission | Updated PR **acme/widgets#42** from branch **api** |
| GitLab merge request | Created MR **acme/widgets!42** from branch **api** |
| Failed test command | Ran **1** command, **1** failed |
| Make build | Running **make build** in **widgets** |
| Make dry run | Previewed **make check** in **widgets** |
| Just recipe | Completed Just recipe **check** |
| Docker image or container | Built Docker image **acme/widgets:dev** |
| Kubernetes resource change | Updated **deployment** **widgets** in namespace **production** |
| OpenTofu or Terraform plan | Planned **3** additions, **2** changes, and **1** deletion |
| OpenTofu or Terraform apply or destroy | Added **3** resources, changed **2**, and deleted **1** |

Codex reads the command arguments and saved output. It links GitHub reviews when the result or repository option identifies the repository. It also recognizes GitHub REST API changes to pull requests. Reopening a chat uses the branch and any pull request details that Codex saved for that push. Codex does not contact GitHub when it reopens a chat.

GitHub stack submissions can create pull requests, change their base branches, disable automatic merges, or mark drafts ready for review. Codex shows each confirmed change once. If a later step fails, the heading keeps the confirmed results and counts the failed command once.

Repeated lookups of one pull request share a single link in each group. When two results report matching pull request actions, Codex shows the action once and links both pull requests. Codex repeats the repository name only when the second pull request belongs to a different repository.

After a successful push to GitHub.com, click the branch to open it on GitHub. When Codex identifies one open pull request for that source repository and branch, the heading links its number and title instead. When the full heading would wrap, Codex shortens the link to **PR** and the number. Expand the group to see the title and both branches.

Codex uses pull request details from the current turn before checking its local cache. Terminals that share a Codex home reuse matches for five minutes and empty or ambiguous results for 30 seconds. If Codex needs more information, it checks GitHub in the background. It tries an environment token, the GitHub CLI login, then public access. A rate limit pauses lookups until GitHub permits another request.

Make and Git worktree headings show the directory name. When two directories share a name in one turn, Codex adds parent directories unless the branch already distinguishes the worktrees. On narrow screens, Codex shortens the middle of long names. Click a directory to open it in the file viewer. Expand the group to see the original paths and arguments.

Make headings show the targets while the command runs and the result when it finishes. Open a failed command to see its exit code. For test and check targets, Codex includes counts when it recognizes a test summary.

Codex recognizes build and test results from Cargo, Go, Swift, npm, pnpm, Yarn, and Bun. It also recognizes pytest summaries. Test totals exclude skipped tests. Go reports package counts and identifies cached results separately. When Codex cannot identify a result, it keeps the ordinary command heading.

## Drop an image into a chat

When the main chat and a side chat appear side by side, drop an image over either conversation or its composer. Codex attaches the image to that draft and gives it keyboard focus. Type a caption without clicking first. Dropping on the divider leaves both drafts alone.

This requires a local macOS or Linux terminal that reports the release position with the [kitty drag and drop protocol](https://sw.kovidgoyal.net/kitty/dnd-protocol/). Codex accepts local image files and PNG, JPEG, or HEIF data. If the terminal pastes only a file path, click the intended chat first. Keyboard pastes always use the focused chat.

## Preview images in chat

In a terminal that supports graphics, the fullscreen transcript shows thumbnails for draft and sent attachments, images in assistant replies, generated images, and images in tool results. Expand a tool result to see its images.

Codex asks the model to show existing local images inline with Markdown and to avoid generating images just to illustrate a reply. The optional `terminal_visualization_instructions` feature limits text diagrams to ASCII characters. It does not restrict inline images.

When only some attachments load, Codex shows a single-line label in each failed slot. In a narrow pane, it shortens the label to the image number. If every preview fails, only the message text shows the numbered references. When reopening a conversation, Codex can display available local files and embedded images. It does not download remote images.

Codex fits each preview to the available screen pixels and preserves the image’s proportions. Small images keep their original size. If a preview exceeds 8 million pixels, Codex trims unused margins. It limits inline previews to 8 million pixels. Large files can show less detail when the decoder needs to limit memory use.

The full-screen viewer reuses the preview until the terminal changes its size, graphics protocol, or character dimensions. Windows Terminal must support Sixel graphics and report the pixel dimensions of each character cell.

Set `image_preview_size` under `[tui]` to choose a preferred thumbnail size. Codex uses smaller thumbnails when the pane cannot fit an image at its preferred size. Attachments wrap to the next row when they run out of space. Scroll over the draft previews to see additional rows.

| Setting | Maximum columns | Maximum rows |
| --- | ---: | ---: |
| `small` (default) | 6 | 3 |
| `medium` | 12 | 6 |
| `large` | 18 | 9 |

Hover over a preview or select a draft attachment with the keyboard. A blue outline marks the active image. Only the selected, hovered, or pressed icon turns blue. Codex draws the icons at the size of the terminal cells and leaves the background visible around them. Larger images include text beside the icons when space allows.

| Corner | Action |
| --- | --- |
| Upper right | **×** removes a draft attachment. Codex renumbers the remaining references. Undo restores the attachment. |
| Lower left | **←→** widens or shrinks the image. Clicking the image itself also toggles its size. |
| Lower right | **⛶** opens the full-screen viewer. |

Press **Up** from the first line of the composer to select **×** on the first attachment. Press **Enter** to activate the selected corner. The keyboard hints wrap in narrow panes.

| Selected corner | Up | Down | Left | Right |
| --- | --- | --- | --- | --- |
| Remove | Remove | Full screen | Previous image’s Remove | Next image’s Remove |
| Full screen | Remove | Composer | Widen | Next image’s Remove |
| Widen | Remove | Composer | Previous image’s Full screen | Full screen |

Left and Right follow attachment order across rows. At the first and last attachments, a key that would leave the list keeps the current selection. **Esc** shrinks an enlarged image or returns to the draft. **R**, **Backspace**, and **Delete** remove the selected draft attachment.

Each image keeps its size when another image changes. Click the empty space to the right of a row to shrink the enlarged images on that row. Transcript images omit **×**. While answering a question, click a transcript image or its corners to inspect it. The question keeps keyboard focus until the full-screen viewer opens.

The full-screen viewer always shows **Close** at the upper left and **Open externally** at the upper right. The icons keep their color when the pointer moves over them. Click **Open externally** or press **O** or **Right Arrow** to open the image in the system viewer. Click **Close** or press **Left Arrow** or **Esc** to return to the conversation or unfinished answer. Draft images also offer **Remove** in the lower left.

The full-screen viewer fits the original image to the terminal’s pixel dimensions and preserves smaller images at their native size. It allows up to 192 MiB per pixel buffer. When a PNG exceeds the thumbnail decoder’s memory limit, Codex reads it one row at a time and limits the longest edge to 768 pixels. For HEIF photos with a `.heic`, `.heiv`, or `.heif` extension, Codex converts the primary image to PNG for the model and leaves the original file intact.

## Take back or send queued messages

While Codex works, **Tab** queues a follow-up for the end of the turn. **Enter** sends a draft to the current turn, even while a command started with `!` runs alongside it. A pending steer is a message that the model has not read yet.

| Key | Result |
| --- | --- |
| Esc with an empty composer and a queued follow-up | Codex restores the last follow-up for editing. Earlier entries stay queued and the turn continues. |
| Enter with an empty composer and pending steers | Codex interrupts the turn and resubmits only unread steers. Earlier follow-ups stay queued. |
| Enter with an empty composer and only queued follow-ups | Codex steers with queued messages up to the first command. Press Enter again while those steers are pending to interrupt and send them immediately. |
| Enter with a draft | Codex steers with the draft and leaves earlier follow-ups queued. |
| Up, with the cursor on the first line | Codex restores waiting messages before the draft and continues the turn. When Codex combines a slash command with other text, it treats the command as plain text. |
| Ctrl+Enter with an empty composer | Codex interrupts the response and sends waiting messages together. Background terminals keep running. |
| Ctrl+Enter with a draft | Codex interrupts the response and sends only the draft. Earlier follow-ups stay queued in their original order. |
| Esc with a draft during a turn | Codex stops the turn, sends waiting messages in order, and keeps the draft. |
| Ctrl+C | Stops the turn and moves the waiting messages into the composer without sending them. |

To drop the messages that Up returns, clear the composer. Without waiting messages, Up opens message history. Codex uses the same shortcut for both, `tui.keymap.editor.move_up`.

Codex returns a message sent with Enter only if the model has not read it. Cloud and older servers cannot return these messages. A queued `!` command returns only when it is the last waiting message and the composer is empty.

With an empty composer, Ctrl+Enter combines messages up to the first queued command. Codex runs commands separately in order. When the chat is idle, **Enter** sends the waiting messages if the composer is empty. With a draft, **Ctrl+Enter** submits the draft. Use `tui.keymap.chat.send_queued_now` to change the dedicated shortcut. Some terminals report Ctrl+Enter as Enter. Use Ctrl+X Ctrl+S in those terminals.

Cloud chats do not support sending queued messages early. With an empty composer, **Esc** restores the last queued follow-up for editing.

## Stash a draft

Press **Ctrl+S** to set aside one unsent message in the current chat. Codex clears the composer without sending the draft, queuing it, or adding it to message history. The empty composer shows **1 message stashed** in gray.

When Codex accepts another message for sending or adds it to the queue, it restores the stashed draft for editing. The draft keeps its cursor position, attachments, mentions, and pasted text. If Codex rejects the new message or the composer already contains another draft, the stash stays available. Press **Ctrl+S** in an empty composer to restore it manually.

Running `/clear` or `/clear <name>` copies the stash to the new chat. Press **Ctrl+S** in either empty composer to restore the draft. Restoring one copy leaves the other chat’s stash intact.

Each chat keeps its own stash through chat switches and automatic updates. Quitting Codex discards the stash.

Use `tui.keymap.composer.stash` to change the shortcut. During history search, **Ctrl+S** still selects the next match by default.

## Prompt suggestions

Codex requests an automatic suggestion when a writable chat finishes a reply or proposed plan or reports a failed turn. Codex skips the request when a follow-up awaits submission. After an interruption, Codex skips automatic suggestions for that turn even after reconnecting or reopening the chat. This includes main chats, forks, and saved or temporary side chats. Typing and window focus do not delay the request.

Typing and pasting hide the automatic suggestion until the composer is empty. Stashing a draft requests a fresh suggestion alongside **1 message stashed**. If Codex is still replying, it waits for the reply to finish. The suggestion uses the conversation and excludes the stashed draft.

Run `/suggest` to generate a fresh draft from the conversation. Add optional guidance after the command. For example, `/suggest add tests` could produce “Add a regression test for the retry behavior.” Codex can rephrase the guidance and uses it only for that draft.

Codex inserts the draft into the composer and waits for Enter to send it. Deleting the draft reveals the previous automatic suggestion, if any.

The command works in an empty chat, during a reply, after an interruption or dismissal, and when automatic suggestions are off. Running it again cancels the previous request. Typing, pasting, or pressing Escape cancels a pending draft without interrupting the conversation. If generation fails, Codex displays an error and restores any previous suggestion.

Codex stores the latest suggestion or dismissal for each saved conversation under `CODEX_HOME`. A chat running only in the daemon waits until a CLI opens it. When the CLI opens the chat, it checks the latest turn’s status before reusing a saved result or requesting a new suggestion. It honors any dismissal for that turn. Temporary chats keep suggestions in memory.

When a new side chat opens with an empty composer, Codex immediately requests a suggestion from the parent conversation’s history. Forked conversations also use inherited history before their first local message. An empty conversation waits for the first turn to finish before requesting an automatic suggestion.

The empty composer shows **Generating suggestion…** during generation, even while tool servers start. A new turn cancels the previous turn’s pending request. A timeout or failure during automatic generation restores the usual placeholder.

For a saved conversation with a latest turn ID, Codex uses `thread/sample` to request a suggestion with the conversation’s history. The server omits local chat tools and prevents tool execution. If the chat server was the only tool server, the request also omits the resource helpers. Temporary side chats and conversations that inherit history without a turn ID use an isolated read-only fork.

Codex requests low reasoning effort for suggestions when the provider and model support it. For third-party models that list Low, Codex sets the effort on the suggestion request itself. A chat set to High still uses High for its next reply.

These controls apply to automatic suggestions.

| Input | Result |
| --- | --- |
| Tab or tap | Copies the prompt suggestion into the composer for editing. |
| Space | Copies the prompt suggestion into the composer when `tui.suggestions.accept_key` is `space`, or when it is `auto` and a connected Rex mobile client owns the pane. |
| Typing or pasting | Hides progress and suggestion text until the draft is empty, including after editing an accepted suggestion. |
| Escape | Cancels a pending request or dismisses a completed suggestion for the rest of the turn. |
| Enter | Submits the edited draft. |

The same suggestion settings apply to main chats, forks, and side chats.

Prompt suggestion settings:

| Setting | Default | Description |
| --- | --- | --- |
| `tui.suggestions.automatic` | `true` | Enables or disables automatic prompt suggestions. |
| `tui.suggestions.model` | Shared model or conversation model | Selects the model for next-message suggestions. |
| `tui.suggestions.accept_key` | `auto` | Sets the acceptance key to `auto`, `tab`, `space`, or `right`. |

## Start a chat while offline

With a saved ChatGPT login, Codex opens local chat history while it verifies the workspace in the background. While the terminal shows **Waiting for network**, `/resume` opens other local chats and `/config` saves local preferences. Model selection and permission changes wait for verification.

Press **Enter** to queue each message. Codex saves a new local chat on the first submission. Reopening a saved chat restores its draft and queued messages. Temporary chats keep input in memory.

Terminals that use one app server share retries for each account and workspace. Once Codex verifies the original login and workspace, it sends queued messages in order. If verification fails, Codex keeps the messages and reports the error. Reopen the chat with the original account after resolving the error.

## OSC 7577 resume records

Codex uses the [Program Resume Protocol (OSC 7577)](https://www.superlogical.com/rex/docs/build/program-resume) to report `codex resume <thread-id>` for saved local conversations. Codex checks for `OSC7577_TOKEN` in the local terminal environment to detect protocol support. Each pane reports its own full thread ID even when several panes share a background server. Switching conversations clears the previous record, and quitting Codex clears the current record.

Under `danger-full-access`, Codex requires the client and server to agree on full access. Codex skips the report if the running executable is inside the project or any workspace root.

When a chat starts in the account's home directory, Codex allows the fork's managed CLI to report even if the home directory is also a workspace root. Codex still checks Git repositories and any other workspace roots for that chat.

The terminal decides whether to run the reported command on restart. The report uses the program name `codex`. The restart environment determines which installation that name selects.

## Expanded activity details

**Waiting** shows elapsed time. **Waited** shows the final duration when Codex has both timestamps. Expand the row to see which agents Codex waited for or whether any agent update or new input could end the wait.

With **Collapse turn details** enabled, Codex keeps the group for new pull requests and merge requests visible after the turn collapses. Click a linked repository and number to open that review. Click the arrow to inspect all results, including any additional review links.

Groups that contain only tool calls list the first three distinct tools and count any others. Repeated calls to one tool appear together, such as **Called web search 6 times**.

When `tui.collapse_turn_details` is enabled, click the arrow beside a tool call to read its output or error. Open a group to see its calls, then expand any number of them independently. Select **Input** to inspect the arguments separately. Press **F4** to focus activity, use the arrow keys to select a row, and press **Enter** to toggle it.

Click anywhere inside an expanded result, including its vertical bar or blank space, to collapse just that result even when its header is offscreen. Codex waits 400 ms for another click so double and triple clicks can select text. The arrow collapses the result immediately. Links, controls, and dragging to select text keep the result open.

Codex shows the available text, structured results, and image previews. A dim vertical bar continues through blank lines, wrapped output, diffs, and image previews for each open result. The terminal does not download linked images or play audio.

When a tool returns JSON, Codex highlights the syntax and fits short records on one line. It indents longer records to fit the terminal. Codex also decodes objects and arrays inside JSON strings and recognizes complete JSON blocks between lines of plain text. If a block contains invalid JSON or exceeds the formatting limits, Codex shows the original text.

The app server includes optional `stdout` and `stderr` fields on completed file changes. An older server can omit patch diagnostics. Reopened conversations show the output that Codex saved, including any truncation notices.

Find and Copy use the displayed text without the bar or the extra indentation. The full transcript keeps its existing layout.

## Inspect a blocked hook

When a hook blocks an action, the full-screen conversation shows the first visible line of the report in red. Click the row to read the full report in red. Click again to collapse it. **Ctrl+T** opens the full transcript.

When a hook blocks a shell command before execution, the app server includes the original command in the optional `blockedCommand` field of the hook notification. Codex shows the command above the expanded report. Older servers omit the field.

## Terminal context for prompt hooks

Use **Access > Prompt hooks** to add or remove variable names. The editor never displays their values. When several terminals share a daemon, the most recent launch can change the daemon’s environment. A local terminal can identify itself on the first prompt by selecting nonsecret variables in the user configuration.

```toml
[tui.prompt_hooks]
share_env = ["REX_BLOCK"]
```

For example, if the terminal exports `REX_BLOCK=block:123`, its `turn/start` request includes `clientContext`. Each `UserPromptSubmit` hook receives `"client_context": {"REX_BLOCK": "block:123"}` on standard input. Hooks must treat these values as untrusted client input.

By default, the terminal omits this field. It ignores project selections and omits missing variables. Remote and Cloud connections omit local values. Codex excludes the map from saved queue entries and model requests. A hook can still include selected values in its reply to the model.

The [prompt hook integration test](../codex-rs/core/tests/suite/hooks.rs) checks that the first hook receives the value, the next prompt omits it, and neither model request includes it.

## Shared environment

On macOS and Linux, Codex starts each managed background server with exports from its user’s login shell. If policy disables login shells, Codex uses its startup environment. On macOS, [install-login-agent.sh](install-login-agent.sh) registers a login job that starts Codex with its saved Remote Control setting.

On macOS, the login job requests the `Interactive` process type. Each managed app server requests User Interactive priority for its runtime thread and Tokio workers, including when an update starts a replacement.

Each new interactive launch captures terminal exports before Codex reads its private environment file or modifies `PATH`. Codex merges those exports into the shared environment after verifying a local socket connection under one user account. Older servers trigger an update warning. Reconnecting a client does not restore earlier values.

Each launch adds new variables and updates existing ones. Codex continues to use the previous value when a launch omits a variable. An empty export clears an ordinary setting. Codex ignores blank replacements for a provider’s `env_key` and variables that supply authentication headers (`Authorization`, `Proxy-Authorization`, `Cookie`, `X-Api-Key`, `Api-Key`, or `X-Auth-Token`). For example, starting Codex without `WORK_API_KEY` leaves the key available to other chats. If Codex never received the key, the provider still reports it missing.

When a terminal selects a team, the app server checks each provider’s credentials while loading its models. The terminal can use a team even when only the server has the provider key.

Every conversation on that server uses the merged environment on its next turn, including Remote Control conversations. Active turns and independent requests finish with their original values. Each conversation retains its own working directory. After a launch changes `WORK_API_KEY`, the model picker uses the new key’s catalog.

When both daemons support environment transfer, the running daemon sends its exports directly to the replacement before retiring. If the previous daemon predates this feature or cannot answer the update probe, the replacement uses its login or startup environment. A full stop and fresh start also rebuilds the environment.

Provider login commands can read any export. When exports change, Codex runs each command the next time it needs that credential. If the command returns the same credential, Codex can reuse the model list. Changing only `PATH` also updates how Codex finds Git.

Codex Apps and remote message boards use the current turn’s tokens. HTTP and WebSocket clients check proxy and certificate settings before they reuse a connection. Amazon Bedrock and Vertex AI use the current cloud settings.

Explicit `shell_environment_policy.set` values override terminal exports for shell commands. Hooks and Model Context Protocol (MCP) servers apply their own access rules. Codex refreshes local MCP connections when variables they use change.

## Copy text from /status

In full-screen mode, click a tab in `/status` to switch tabs. Click a field to copy its entire value or drag to select part of the text. Dragging follows the `tui.copy_on_select` setting. Scroll with the mouse wheel and click the usage link to open it in a browser. The arrow keys select a field and **Enter** copies its value.

To copy a saved or temporary side chat’s ID, open the **Session** tab and select **Side chat ID**. In a main chat, select **Session**.

## Restart the CLI

Run `/restart` in a main or side chat that uses the local daemon. Codex verifies the installed CLI and reopens the chat without an update countdown. The command accepts the running version or a newer installation. It does not download an update or restart the daemon. The daemon continues any active turn. Remote connections and `--no-daemon` sessions cannot use this command.

## Updates

Windows x64 and ARM64 builds support automatic CLI and daemon updates, terminal restarts, and live daemon replacement with turn preservation alongside macOS and Linux.

At startup, Codex displays the running CLI version and update progress in the header. The header, `codex --version`, and the updater use the fork revision from the executable. During a build, **update** links to the release runs for pushes to `main`. If GitHub reports a failure or a delay of six hours, **update** links to the specific workflow run when Codex knows its ID. A linked version opens the integration pull request. Codex hides the build message while the conversation changes servers.

Codex reports the full running version in CLI commands, terminal headers, status-line output, doctor reports, and app-server responses. The installed package and running server have separate version fields. `codex doctor` checks the release manifest for the fork. It compares the upstream release first and the numeric fork revision second.

The **Updates** tab in `/status` shows the CLI’s upstream base. **This session** shows the server handling this conversation and the running CLI. **Installed** shows the packages that the daemon and CLI select for launch. During a server handoff it lists both versions as **current** and **taking over**. **Latest releases** links to each release and shows when OpenAI and the fork published it in local time. **Integration** links to the pull request and workflow run when available.

The **Updates** tab also reports the last daemon update. It shows the original and target versions, outcome, and elapsed time. When the daemon recorded a forced stop or conversation counts, the tab includes those details.

On Apple silicon Macs, Linux x86-64 and ARM64 systems, and Windows x64 and ARM64 systems, open terminals that use the managed server check GitHub every minute. Terminals and the daemon share a file lock and the last attempt time for each source. Startup, opening **Updates**, and changes to local versions respect the same one-minute limit. Manual update commands can check sooner. All processes honor GitHub’s `Retry-After` response.

The release manifest determines which version Codex can install. The header and **Updates** ignore build notices for versions that GitHub already published. If a local version exceeds the published version, Codex hides the older release link. A failed check shows the reason and retains the last successful check time. Codex reuses unchanged responses when GitHub confirms their `ETag` and looks up publication times when the release changes.

If Codex cannot decode cached release metadata, it checks the release source again and updates the cache after a successful check.

Codex can install a published revision while GitHub builds the next one. It verifies each package before selecting it and removes older packages after processes stop using them. Set `check_for_update_on_startup = false` to disable automatic CLI checks.

On Apple silicon Macs, the terminal and the managed fork daemon start from the same executable at `~/.codex/packages/agoodkind/current/bin/codex`. The first update converts the old symbolic link into a directory. Later updates replace that directory in one operation. Codex keeps the previous package for recovery. The daemon's versioned directory contains a symbolic link to that executable.

When a terminal finds a newer release, it asks the background updater to install it. The terminal installs the release itself if neither the daemon nor its updater is running, or if only the CLI is behind. Disabling automatic daemon updates also prevents a terminal from automatically replacing a managed fork daemon. A manual update still checks the managed update policy.

Codex displays local update warnings and installation results above the input box for one minute. Open **/status** to review the update details.

When the updater verifies a compatible fork release for a running daemon, it sets a 10-second countdown for connected local terminals. Codex shows **◉ Codex will restart to install updates in 10 seconds (F6 to postpone)** when the update also restarts the CLI. Otherwise, the countdown identifies the background server. Typing and pasting leave the countdown running. **F6** postpones the update for 15 minutes in every terminal that uses that daemon. Codex shows the countdown again for the final 10 seconds. Terminals and updaters from older releases retain their previous behavior.

When an update replaces only the CLI and the new executable passes its checks, a focused terminal shows its own 10-second countdown. Typing or pasting resets that countdown. When a terminal loses focus, the CLI skips its countdown until focus returns. **F6** postpones that terminal's restart for 15 minutes even if the terminal loses focus. Terminals that do not report focus use the countdown. With `--no-daemon`, the new CLI starts on the next launch.

The countdown appears in accent blue and updates every second. It follows **Working** on the same line when it fits. **Esc** still interrupts a running turn during the countdown.

Once a focused terminal saves its input, the update lock shows **R** to retry and **Ctrl+Esc** to cancel the CLI restart for three seconds. **R** runs the checks that `/restart` uses and skips the remaining wait. **Ctrl+Esc** keeps the current terminal open without stopping the daemon update. These shortcuts disappear when the CLI starts the replacement.

On macOS, the CLI waits for the local daemon to finish transferring chats before restarting. During a compatible fullscreen restart, Codex keeps the transcript visible. Once the CLI saves the conversation and pending input for restart, the lock screen confirms that Codex will restore progress. The replacement redraws the restored chat in one frame. If startup fails, the launcher restores the terminal before retrying.

The daemon continues the active turn while the replacement CLI reopens the parent and side chats. The terminal restores the visible split, keyboard focus, drafts, stashes, cursor positions, pasted images, queued messages, pending approvals, and partial answers. An open **Implement this plan?** dialog keeps its selection. When both daemons support question recovery, a blocking question without a timeout waits for an answer on the original turn. It reserves temporary chats on the local daemon and copies their visible history in memory. The CLI restores form edits only when the daemon reopens the matching request. The CLI waits for an external editor or paste to finish. It restores the side chat chooser and the active transcript’s reading position and Find query when it can match the entries after replay.

The terminal saves offline and restart input in a versioned record and continues to read older records. It restores the draft and reports any unreadable transcript view or saved preferences for reasoning effort, the status line, or the terminal title.

If the terminal cannot restore the saved question view, it keeps pending answers and logs a warning. If the terminal cannot read the answer file or recognize its version, it leaves the file unchanged. See [Recovery and status audit](recovery.md) for compatibility rules and test coverage.

After a local update, Codex checks each pending message ID against the server queue and conversation history. It removes local copies of messages the server already accepted. If a check fails temporarily, Codex retries the check in the background.

When the server missed a message sent with **Enter**, Codex sends it to the continuation of the interrupted turn or waits for the chat to become idle. **Tab** follow-ups still wait for the current turn to finish. If older history lacks the IDs needed to verify delivery, Codex asks for review. **Up** recalls the waiting messages and **Esc** edits the last one.

A CLI restart ends the voice call. The new CLI restores completed captions and tells the user that the call ended. It keeps unsent side chat messages and partial answers available for review.

After the replacement confirms startup, the terminal launcher loads the same executable as the new client. Each update replaces both executables without adding another launcher.

Before the CLI or the daemon selects a release, the new executable loads the current configuration. If it rejects a setting, Codex keeps the installed release and shows **Update waiting** with the reason. Automatic checks try the release again after `config.toml` changes, or after an hour. Each open terminal repeats the check in its own folder before it restarts, because a project can override settings.

If the replacement fails to reopen the chat, Codex tries the previous CLI. On macOS, a terminal can reopen the backup without replacing a working daemon or changing another project's installation. If the previous CLI also fails, Codex tries the replacement once more. When Codex restores the previous installation, automatic CLI checks skip the failed package. Run `codex update` to retry the release. If neither version starts, the terminal prints the reason for each version and the `codex resume` command for the chat.

Switching the managed background server from OpenAI releases to the fork requires a manual update.

After the manual switch, the background server checks for fork releases every five minutes by default. The updater respects an explicit `updater.updateIntervalMinutes` value and skips scheduled checks when `updater.autoUpdateEnabled` is false.

After a temporary manifest failure, the daemon waits at least one minute before its next automatic request. Repeated failures increase the delay to two minutes and then five minutes, subject to the configured interval. A successful check resets the delay.

After the first release check, `codex app-server daemon version` reports the latest result in `updateCheck`. It includes the last successful check, next scheduled check, elapsed time, and consecutive failure count. When a request fails, it identifies the operation, error category, timeout, and HTTP status when available. Timestamps use milliseconds since the Unix epoch. The updater restores the next check time after a restart. A failed manual check cannot postpone an earlier retry unless GitHub requests a longer wait. Codex limits repeated error logs and records recovery once.

The updater checks the contents of both executables before requesting a handoff. Before confirming the replacement, it checks both running processes again and verifies that neither file nor its resolved path changed.

Scheduled updates, `codex app-server daemon update`, and `codex app-server daemon update --from-cli` verify and start the replacement daemon before retiring the current daemon. Codex verifies an identical CLI package without restarting the daemon. Only one installer can change the selected release at a time.

During a managed update, each local CLI remembers the active turn ID for each open saved chat. Compatible daemons include the writer identity and local recovery settings in the existing turn history entry without creating a separate file. Before retiring the previous daemon, the updater records the predecessor's recovery key and scans `thread-writer-locks` for unattended saved chats.

After the replacement daemon takes over the public socket, it checks that the previous daemon wrote each unfinished turn and that the local environment, workspace, and permissions still match. Open CLIs reconnect or restart after the update completes and ask the replacement to check their active turns. The replacement also resumes work that another Codex session started when the saved sender metadata matches the receiving turn and message. The replacement sends a private instruction to check the state of unfinished work and continue. A cancellation, a completed turn, or a newer instruction prevents automatic continuation.

Local chat tools work as soon as the daemon restores a chat. If an update interrupts a chat tool that still needs approval, the daemon restores the unanswered prompt. A reconnecting terminal can request recovery again without starting a new model turn. Codex waits for a decision before continuing.

Codex preserves the reasoning effort for each Delegation configuration across restarts, even after a switch to Default. If Codex cannot save input for a restart, the terminal keeps the draft open and shows a warning with its running version.

When the daemon resumes an interrupted turn, Codex keeps the update notice above the composer while the turn runs. If the CLI also restarts for that update, Codex shows one green message with the total downtime. It follows **Working** on the same line when it fits and appears above the composer after the turn ends. The message expires one minute after the focused chat first displays it following completion. Viewing the chat during the turn does not start the timer. Switching away afterward does not reset it. Codex checks the daemon’s current status before a delayed idle notification can clear the running indicator.

When only the daemon updates, the terminal identifies the daemon in the update message. For a CLI restart without a resumed turn, the terminal shows a green confirmation for one minute after it accepts input, such as **✓ Codex updated to version 0.180.0+ag.86 (took 5 seconds).** Codex counts the time the daemon paused the conversation and the time the terminal could not accept input during restart. It counts overlapping time once and excludes the countdown and any usable time between pauses. Older versions may omit timing or version information. Reopening a chat does not repeat the confirmation.

Saved non-ephemeral side chats also record recovery metadata and resume automatically. When Codex recovers a saved turn, it asks the model to check which operations finished before it tries again. If repeating an uncertain action could cause harm or duplicate an external action, the model must ask first. An unanswered request does not grant permission.

Because live transfer is removed, retiring the old daemon interrupts running commands, model streams, subagents, pending prompts, and temporary in-memory chats. If an update fails before the updater retires the previous daemon, rollback stops only the replacement daemon and restores the previous package selection.

If the server rejects a fork, a side conversation, or a settings change, Codex displays the reason and the server’s error details. When the server reports `serverUpdating`, Codex explains when to retry. For a refused turn, the **Updating Codex** notice shows the details until the update ends. The CLI shows the version of the server handling the chat when it knows that version. Otherwise, it labels the connection version separately. The diagnostic log includes the request ID, chat ID, and available update state.

At the end of the managed update countdown, Codex replaces the composer with **🔒 Updating Codex**. When the release also restarts the CLI, Codex keeps the composer locked across daemon reconnection and restores it when the replacement CLI reopens the chat. Daemon-only updates unlock after the chat reconnects. The transcript remains available for scrolling. The lock ignores typing, pastes and **Esc** without replaying them after recovery. After two minutes of unsuccessful retries, **Reconnecting to Codex** displays the chat ID. Codex keeps retrying automatically. Press **Ctrl+R** to retry immediately.

When another application owns the conversation outside an update, the read-only notice retains its usual shortcuts. Press **Esc** for the command center, **Ctrl+T** for the transcript, or **Q** or **Ctrl+C** to exit that view.

During a managed update, `codex app-server daemon version` includes a `handoff` object. It reports both versions, process IDs, elapsed time, update phase, and the first and latest failures. When both servers support recovery, `ownership` reports the conversation counts and pending transfers. The update ID matches the records in the daemon logs. The `ownership.waiting` entries show the chat ID, current activity, and any terminal IDs still waiting for transfer.

The daemon restores pending chat approvals only when the saved writer matches the expected predecessor. It archives unreadable or mismatched approval records and reports their location in the daemon log.

The daemon continues reading older handoff journals. If an optional diagnostic is unreadable, the daemon reports the problem and still checks the records required for recovery.

The daemon restores valid interrupted turns when an optional review entry is unreadable. If a required recovery record is unreadable, startup reports the problem and leaves the file in place. The daemon checks the saved thread snapshot when the previous process has stopped. During a rolling update, it checks the handoff journal. An explicit recovery discard archives an unreadable record.

During a transfer, the daemon buffers up to 128 requests and 16 MiB across all chats. When a client disconnects, the daemon keeps submitted question answers and releases other pending requests. Each connection tracks up to 128 outstanding handoff receipts within 256 KiB. Codex rejects excess requests before forwarding them. If a reply times out, Codex reports the uncertain outcome and does not repeat the operation.

Codex stops an ownership check after four unsuccessful attempts. The updater increases the delay between failed recovery attempts and counts repeated failures in the journal. It reuses an executable digest within one update attempt only while the file and process identities still match.

On Linux and Windows, the CLI and daemon check the archive against the SHA-256 checksum for the machine’s architecture in the public release manifest. They verify the package metadata and read the version from the executable before selecting it. These checks do not require GitHub credentials.

During cleanup, Linux may deny access to a process’s executable. Codex continues checking other processes and keeps older packages if it cannot confirm that they are idle.

On Apple silicon, the CLI and daemon require the disk image checksum in `dmg_sha256`. They verify the downloaded image against that checksum and the fork’s Developer ID. Gatekeeper assesses the image before the updater mounts it read-only and copies the package. A failed check stops the update without switching to the archive.

Both macOS updaters check each executable and library against its signing requirement. If macOS rejects the requirement, the updater asks `codesign` to check for Apple's notarization ticket online. After a successful lookup, macOS must still verify the original signing requirement before the updater can select the release.

## Upstream integration

[Upstream](../.github/workflows/fork-sync.yml) finishes any pending integration before importing GitHub’s latest stable OpenAI Codex release. When several releases are available, it skips intermediate versions. An idle run leaves any previous failure visible until another update replaces it.

The importer records an unmodified source snapshot on `upstream`. [Monitor integration pull request](../.github/actions/fork-integration/action.yml) finds or opens a pull request against `main` for that snapshot. Comments starting with `[ag]` mark fork-specific code sections to assist with conflict resolution.

The sync bot merges the original OpenAI commits into `main`. GitHub requires people to squash their pull requests. Only the sync app can bypass the linear history and signature rules on a pull request. GitHub still requires the bot to pass fork tests and resolve review threads.

The importer records the stable snapshot ID in [upstream.txt](upstream.txt). It compares the next release with that snapshot and keeps the fork workflows. Restoring the history of earlier imports keeps every file unchanged. The separate Command+C import preserves the stable release version and snapshot marker.

Each sync run verifies the integration branch, its parents and the files it would merge. After the required checks pass, the bot requests a merge for the exact commit it verified. Each merge triggers one release regardless of how many upstream commits it includes.

The bot compares both sides of a Rust conflict with the previous release. It checks whether imports, methods, fields and event alternatives change independently. For example, the fork can add a validation step before an existing condition while upstream changes where the condition reads a flag. The bot also checks for overlapping names and changes to the enclosing method. It accepts a file only when every conflict qualifies and the result parses as Rust.

Both import commands read [reviewed resolutions](resolutions/) from the integration base. An upstream change to this directory stops the import. Each import has a directory under its release version or the date of the OpenAI main import. The filenames mirror the Rust source paths.

Some merges require edits outside Git's conflict markers. A whole-file record such as [resume_preparation.rs.file.json](resolutions/0.178.0/codex-rs/tui/src/app/resume_preparation.rs.file.json) identifies the three original files by their Git object IDs. Only an exact match on the path and all three files permits reuse. The resolver checks the result against the file in the recorded merge. It also verifies that Rust files parse successfully.

Only six keyboard shortcut picker snapshots qualify for whole-file reuse. The resolver leaves any other snapshot conflict for manual review. The required fork tests render the picker with snapshot updates disabled. A changed rendering or a missing snapshot check blocks the merge.

Otherwise, the resolver tries the Rust rules and then the individual conflict records. For example, [lib.rs.001.json](resolutions/0.178.0/codex-rs/app-server/src/lib.rs.001.json) records the first conflict in the app server library for 0.178.0. Each array element preserves one source line and its original ending. Reuse requires an exact match on every conflict and its surrounding lines. The resolver leaves ambiguous matches for manual review.

If any conflict remains, the bot keeps the current files and lists the remaining work on the pull request. The repository owner needs [uv](https://docs.astral.sh/uv/) and a worktree on the integration branch.

1. Run `uv run --project fork --locked python fork/resolve.py start`. The command applies the release snapshot, keeps the fork workflows and records the new snapshot ID. It stages the Rust files that qualify, accepts upstream versions of generated files and lists the remaining conflicts.
2. Resolve and stage the listed files.
3. Run `uv run --project fork --locked python fork/resolve.py finish`. The command updates `Cargo.lock` and writes the protocol, configuration, hook, and Python SDK schemas again. It stages reusable edits only when the unchanged lines between conflicts fit the resolved file in exactly one order and position. A repeated closing brace can qualify when the surrounding code determines which occurrence belongs between the edits.
4. Review each recorded replacement alongside its Rust diff. Sign one resolution commit and push it to the integration branch.

Run `make -C fork check` from the repository root to check Python formatting, lint, types and upstream integration. The fork test job runs this command before compiling Rust. Both the status reporter and the syncer validate nested GitHub responses before acting on them.

The fork tests compare the initial fork tree with its release and replay the stable imports, the OpenAI main import and the keyboard fix. They verify that the history repair left files unchanged. Each replay checks automatic resolutions against the original merged files and keeps cases that require human judgment pending. Separate tests verify recorded edits, reject changed inputs and check which commit the bot asks GitHub to merge.

The hourly sync does not write generated files because that step compiles upstream code. The sync job has a token that can push to this repository.

Tests and releases share [Cargo setup](../.github/actions/fork-cargo/action.yml). OpenAI’s [V8 source helper](../.github/scripts/prebuilt_v8_source.py) reads the commit from the lockfile and verifies the source archive against the checksum in the Bazel configuration. Cargo uses the verified crate without downloading Chromium submodules.

Fork workflows use major version tags for GitHub Actions when available. Tests and releases disable the `sccache` idle timeout to preserve compiler statistics during long builds. Each job prints statistics after fork tests or CLI compilation succeeds. Release jobs save a separate compiler cache for each target in Cloudflare R2. GitHub Actions stores ThinLTO, Cargo download and toolchain caches.

[Linux toolchain setup](../.github/actions/fork-linux/action.yml) enables `use-tool-cache` to install Zig at a consistent path. With a stable compiler path, `sccache` can reuse C, C++, and assembly results across runs.

Both Linux targets compile on ARM64 runners. For x86-64, the setup installs a pinned musl cross-compiler from an immutable fork release and verifies its checksum. QEMU emulation lets the ARM64 runner start the x86-64 executable for the startup check. Compiler cache keys include the target because both jobs use the same runner architecture.

The setup caches the finished OpenSSL and libcap libraries for each target. A change to the setup scripts or the pinned cross-compiler compiles both libraries again.

On pull requests, **Fork Edit Count** reports how many upstream Rust files the fork edits and how many locations it changes. It also reverses the last upstream import and lists every file that conflicts. This job does not block merges.

[Reverse patches](resolutions/reverse/) record how to apply an older release change after code moves between files. Each patch lists the exact source and destination files and the expected Git tree. Fork Edit Count replays a patch in a temporary Git index only when the upstream snapshot and every listed file match. It reports verified results separately and keeps the original conflict count. Forward imports never apply these patches.

The [pull request workflow](../.github/workflows/fork-check.yml) skips drafts. A new push cancels earlier test runs for that pull request. The required **Fork Tests (x86-64)** job runs Linux-compatible `ag_` unit tests in Rust libraries and the CLI binary. The [test selector](test_packages.py) reads Cargo metadata and scans library source directories for fork tests. The job also checks all six keyboard picker snapshots, runs the CLI, model provider and message board integration targets, and selects the daemon recovery contract tests from the app server integration target.

Pull requests restore the compiler cache from Cloudflare R2 and save it after the tests pass. Pull requests and [manual runs](../.github/workflows/fork-check-manual.yml) restore Cargo downloads. Pushes to `main` start the release workflow without repeating the fork tests.

The [Release workflow](../.github/workflows/fork-release.yml) queues pushes to `main` independently of the tests. GitHub Actions runs one build at a time in the order each run starts waiting. Each queued build reads GitHub’s latest published tag. It increments the revision for a matching upstream version or starts at revision 1 for a new upstream version. All five packages and the update metadata use that version.

For each target, [Release Downloader](https://github.com/robinraju/release-downloader) downloads the OpenAI package for the workspace version. For Mac builds, [Install GitHub Release](https://github.com/jaxxstorm/action-install-gh-release) verifies the pinned SHA-256 digest before installing `rcodesign` on Linux x86-64.

[Create Archive](https://github.com/ksm2/archive-action) creates release archives for all five targets. Older Mac clients still use the archive and its top-level `sha256` checksum.

The Linux packaging job creates an HFS+ disk image from the complete Mac package. It signs the image, submits it to Apple for notarization, and staples the ticket to the image. The job checks the signature and ticket before calculating the image checksum.

[Create Release](https://github.com/ncipollo/release-action) creates a draft, uploads packages, Linux and Windows signatures, checksums, and an update manifest, then publishes it. The sync GitHub App grants permission to tag an earlier commit even after later pushes change workflow files.

**Import / Release**, **Prepare / Version**, and **Update / Release Status** share the `fork-status` concurrency group. GitHub Actions runs one of these jobs at a time. Each job can finish reading and updating `status.json` through [Record Codex status](../.github/actions/fork-write-status/action.yml) before the next job starts. GitHub rejects a write if the file has changed since the job read it.

[Release status](../.github/workflows/fork-release-status.yml) runs the reporting code from the default branch. It reads the workspace version from the release commit so queued builds report their own version. On success, it reports a published version when GitHub’s latest release targets that commit. On failure, it reports **Release failed** with job and step details from the failed attempt. Canceled runs leave the status unchanged. When release runs overlap, the status writer compares their start times. A delayed report from an older run cannot replace a report from a newer run.

OpenAI’s [package builder](../scripts/build_codex_package.py) assembles the binaries and validates the package layout. The fork adds the voice runtime and updates the CLI checksum in its manifest. The CLI and daemon use the standalone installer’s package checks and also require the executor and voice host.

Cargo uses upstream release optimizations and skips debug line tables to reduce memory use. Fork packages omit those tables.

All five targets share one **Build CLI** step. For each target, a single Cargo command uses four parallel jobs to compile dependencies and link `codex`.

Before CLI compilation on Linux, Cargo builds and strips `bwrap`, the sandbox helper. GitHub Actions calculates its checksum and stops if the checksum is empty. Codex embeds that checksum. Each Linux package includes both executables, plus other helpers and voice resources from OpenAI’s release. Each Linux archive has a Sigstore signature bundle.

Before packaging, each Linux job runs `codex --version` on the executable that it built. The release stops without publishing if that command fails.

Linux ARM64 runners cross-compile Windows x64 and ARM64 releases with cargo-xwin and Clang. A separate job prepares the Windows SDK and runtime for both targets. Both builds restore that archive from R2. Cargo starts at the repository root and skips the Microsoft-only ARM64 flag. The cross-build keeps the Windows stack size and static runtime settings.

Before the package builder checks the downloaded CLI, the Linux packaging job restores execute permission on that file. Each Windows `.zip` archive includes `bin/codex.exe`, the command runner, sandbox setup, and the other runtime files from the matching OpenAI package.

Release preparation builds one Linux verifier for both Windows architectures. Each packaging job verifies its ZIP signature with Sigstore, then runs the shared verifier. It checks package metadata and required files and reads the architecture and version from the Windows executable without starting it.

Sigstore signs each Windows archive. The workflow updates the voice manifest with the checksum of the built executable.

LLD runs ThinLTO for all five release targets. It caches each optimized module, and the next release reuses the modules that did not change. The `codex-release-stamp` crate compiles the version and commit ID into `codex`. In the executable crate, those values would make LLD optimize its four large modules again in every Linux release. The `codex-allocator` crate selects the memory allocator because LLD copies allocator functions into most modules.

The `codex-command-results` crate parses command output for chat headings. When only a parser rule changes, the linker can reuse optimized terminal UI and CLI modules. The `codex-push-policy` crate decides when a GitHub push needs a fresh pull request lookup. The `codex-push-links` crate supplies the clock, disk cache and GitHub client. The terminal UI decides when to request a lookup and renders the link.

The terminal UI also calls separate crates for transcript formatting, status displays, image previews, terminal resume, prompt suggestions and settings. Separate policies select queue shortcuts, check side chat continuations and schedule reviews of automatic titles. The JSON formatter splits tool output into sections. The terminal UI supplies the size limits and draws each section. The offline input crate locks and saves each chat’s queue. The input dispatch policy decides which queued messages can return to the composer and when a follow-up can redirect the active turn. The terminal sends the selected messages.

The suggestion policy checks chat activity, selects the request source and model, and rejects stale replies. Separate crates track pending suggestions and decide which key accepts a suggestion. The suggestion policy also decides when to load a saved result or refresh it after a stash. The terminal UI translates key events and checks which client owns the pane. A shared terminal storage adapter saves suggestions and title history by server and thread.

During a daemon update, the handoff policy selects chats for inspection. The reconnect policy decides when the terminal can retry. The receipt checker compares the saved queue with full turns before allowing a retry. The callers read the journal, request history and run timers.

Core filters inherited provider history in a separate crate. The app server calls separate crates to select recent messages for chat titles and to decide when to recover a turn. The turn recovery crate classifies unanswered question submissions, retries transient failures, and decides when to record an interruption. The app server supplies the timer and writes the result. The turn stream crate decides when Core can replace the current settings after input hooks and when an empty continuation should retry after a late steer. The provider request crate decides when a model or mode change must restart sampling and how to restore separate chat and live reasoning settings. The turn evidence crate selects and redacts observations before the server saves them. The release policy crate checks build reports and selects the update notice. Separate formatters supply the text, local timestamps and terminal colors. The daemon separates update policy from downloading, verifying and installing packages.

The terminal UI supplies focus changes and keystrokes to the restart countdown. The restart policy decides when the terminal can prepare a restart, what notice to show, and when to retry saving a chat. The launcher and monitor supply file identities and verification results to the CLI replacement policy. The daemon uses the handoff phase to choose whether to retry, continue promotion or roll back. It retains control of processes and the recovery journal.

The LLD version must match the LLVM version in the Rust toolchain. The release workflow uses the LLD that ships with that toolchain.

An ARM64 call instruction can jump at most 128 MB, and the macOS executable contains more code than that. LLD adds small jumps called thunks for the longer calls. The release workflow sets `--slop_scale` to reserve more room for thunks. With LLD's default, the link can fail with `thunk range overrun`.

For Linux ARM64, the release workflow also passes `--no-dynamic-linker`. Without that option, LLD records the musl loader in the static executable, and the executable cannot start.

GitHub Actions reports elapsed time, CPU use, and peak memory for macOS and Linux CLI builds. A Linux control group measures each build and its `sccache` server together. Peak memory includes file cache. Each fully occupied CPU counts as 100% usage.

Peak process RSS shows how much physical memory a single process under Cargo used at its peak. This measurement excludes the separate cache server.

Each target uploads Cargo timing reports and logs compiler cache statistics.

Linux builds also upload an LLD trace and a JSON summary. The summary separates time outside the linker from link-time optimization and other linker work. It counts optimized modules and compares the number and uncompressed size of cached objects before and after the build.

Each Linux cache records the keys that the last ten builds removed. When a build recreates a key, the report lists the corresponding object and its file symbol when available. A change to the dependency lockfile provides context but cannot establish why a module rebuilt. Release tests cover key reuse, overlapping linker work and test cache retention.

## Rust test index

Each row maps a fork behavior to the `ag_` Rust unit tests that verify it. Tests in the policy crates use in-memory inputs. Integration tests in the terminal and server check how those decisions affect live chat state.

Fork Rust tests:

| Behavior | Tests |
| --- | --- |
| Input recovery | `ag_recovery_retries_a_verified_message_once_and_keeps_ambiguous_input_for_review`, `ag_only_the_verified_active_continuation_accepts_a_retry`, `ag_receipts_require_distinct_pages_until_delivery_is_known` |
| Question recovery | `ag_skip_replies_to_only_the_selected_question`, `ag_restore_keeps_saved_pages_and_legacy_receipts` |
| Provider selection | `ag_provider_patch_preserves_omitted_fields_and_clears_explicit_empty_values`, `ag_model_picker_selection_requires_the_original_catalog_and_conversation` |
| Overview refresh | `ag_incomplete_pages_leave_the_last_valid_cursor_and_rows_intact`, `ag_pinned_history_rejects_a_cursor_cycle_after_intervening_pages` |
| Restart and handoff | `ag_restart_counts_overlapping_daemon_and_terminal_pauses_once`, `ag_public_snapshot_waits_for_admissions_unless_shutdown_is_forced` |
| [Automation cards](../codex-rs/tui/src/chatwidget/tests/automation_cards_tests.rs) | The tests cover streaming, replay, schedule changes, missing results, resizing, raw transcripts and literal examples. |
| [Tool output](../codex-rs/tool-output-json/src/tests.rs) | `ag_nested_tool_json_keeps_plain_lines_and_deduplicates_the_result` |
| Reasoning duration | `ag_group_duration_waits_for_the_last_summary` |
| Release links and provider quotas | `ag_header_selects_the_release_list_and_links_the_upstream_version`, `ag_older_reading_cannot_replace_a_newer_provider_limit` |
| Image controls and attachment selection | The tests check all eleven arrow key transitions with two images side by side and on separate rows, verify corner targets at each size, and exercise expansion, dismissal, and removal. |
| Terminal resume permissions and token redaction | `ag_resume_requires_platform_executable_checks`, `ag_validates_the_native_path_and_redacts_the_token` |
| Settings validation and selection | `ag_compaction_and_hooks_validate_input_before_writing`, `ag_menu_selects_the_configured_accept_key` |
| Provider history during compaction | `ag_compaction_keeps_local_reasoning_and_the_current_trigger` |
| Model commands and selection in Configuration | `ag_model_commands_open_the_picker_with_one_enter`, `ag_current_model_returns_to_the_opening_command`, `ag_disconnect_disables_current_model_in_an_open_panel`, `ag_side_chat_picker_only_offers_supported_session_choices` |
| Configuration | `ag_fork_settings_save_and_reopen`, `ag_agent_reactions_update_open_chats_and_persist`, `ag_background_model_defaults_are_independent`, `ag_feature_models_override_shared_settings_independently`, `ag_feature_picker_search_saves_the_account_without_changing_chat`, `ag_obsolete_fork_overrides_identify_the_replacement` |
| [Emoji completion](../codex-rs/emoji-completion/src/tests.rs) | The tests check byte offsets, protected input elements and the order of matching emoji. |
| [Emoji picker](../codex-rs/tui/src/bottom_pane/chat_composer/emoji_tests.rs) | The tests check search, selection, literal colons, and placement above the draft. |
| [Reaction display](../codex-rs/tui/src/app/tests/reaction_tests.rs) | The tests check live updates, duplicate events, and saved history. They check that text reactions keep the bottom edge flat in the transcript and terminal scrollback after resizing. The macOS graphics test checks that the emoji crosses the edge in light and dark themes. |
| [Subagent labels](../codex-rs/tui/src/multi_agents/identity/tests.rs) | `ag_nested_activity_refresh_keeps_the_job_link_and_thread_color`, `ag_agent_model_footer_fits_narrow_panes` |
| [Subagent models in saved chats](../codex-rs/tui/src/chatwidget/tests/model_display_name_tests.rs) | `ag_replay_keeps_each_subagent_model_on_later_rows` |
| [Agent reactions](../codex-rs/app-server/tests/suite/v2/turn_reactions.rs) | The tests check whether each message permits reactions and whether a reaction ends the turn without a reply. |
| [Pending questions](../codex-rs/tui/src/chatwidget/tests/question_turn_end_tests/fork.rs) | `ag_unanswered_questions_survive_turn_end_and_accept_a_late_answer`, `ag_skip_reports_the_question_without_starting_a_turn`, `ag_last_skip_does_not_send_or_queue_earlier_drafts` |
| Provider configuration and navigation | `ag_provider_entries_merge_models_by_id`, `ag_provider_tables_and_lists_load_the_same_accounts`, `ag_provider_entries_reject_duplicates_and_old_models`, `ag_provider_edits_keep_the_format_of_the_file`, `ag_provider_picker_browses_accounts_without_switching_chats`, `ag_provider_picker_skips_single_group_and_selects_exact_account` |
| [Compaction retention](../codex-rs/compaction-policy/src/tests.rs) | The tests check percentage syntax, tool exchange boundaries, token limits and retry decisions. |
| Compaction settings and commands | `ag_compact_keep_percent_accepts_zero_through_ninety_nine`, `ag_compact_keep_percent_dispatches_one_override`, `ag_compact_rejects_invalid_percent_before_starting`, `ag_queued_compact_keep_percent_dispatches_after_active_turn` |
| Recent conversation history | `ag_compact_keeps_parallel_tool_exchanges_together`, `ag_compact_excludes_instructions_and_keeps_whole_messages`, `ag_compact_retries_without_publishing_oversized_summaries`, `ag_compact_background_preserves_recent_history` |
| Saved goals and presets | `ag_sol_goal_stays_editable_when_astra_supports_persistent_mode`, `ag_goal_preset_creates_a_goal_with_persistent_models_available` |
| [Delegation footer](../codex-rs/tui/src/chatwidget/tests/delegation_goal.rs) | `ag_delegation_keeps_the_goal_visible` |
| Image drops in split chats | `ag_image_drop_focuses_the_chat_under_the_pointer`, `ag_only_a_terminal_reply_enables_image_drops`, `ag_fragmented_drop_reports_preserve_keyboard_input_and_paste`, `ag_drop_copies_local_files_before_acknowledging_the_release`, `ag_drop_cancels_invalid_releases_and_ignores_late_data`, `ag_drop_rejects_remote_urls_and_corrupt_images` |
| Attachment previews | The tests check large transparent PNGs, HEIF conversion, thumbnail sizes, removing and undoing draft attachments, click targets, fullscreen viewing, desktop file handling, and local and embedded images in sent messages. They also check that full-screen buttons remain visible without hover effects. They verify aspect ratios, fine detail in large screenshots, cache reuse, and separate thumbnail and full-screen pixel limits for Kitty and Sixel. |
| [Terminal input framing](../codex-rs/terminal-drop/src/framing/tests.rs) | The tests distinguish partial drop reports from keyboard input. |
| [Terminal transfers](../codex-rs/terminal-drop/src/tests.rs) | The tests check chunk completion, cancellation and local file limits. |
| Chat image previews | The tests check icon size, transparent backgrounds, selection colors, arrow navigation across rows, keyboard hints, and image actions during questions. They also cover repeated files, split chats, and full-screen controls in narrow terminals. |
| Terminal image instructions | The tests check that the terminal preserves custom instructions and includes image guidance once with the visualization feature on or off. |
| Side chat model selection | `ag_side_chat_picker_only_offers_supported_session_choices`, `ag_model_changes_only_the_selected_side_chat` |
| Main chat workers | `ag_side_chat_manages_only_workers_in_its_main_chat` checks ownership. `multi_agent_v2_interrupt_agent_accepts_task_name_target` checks which worker receives a stop request. |
| Large thread reads | `ag_oversized_worker_read_keeps_commands_and_worker_references`, `ag_oversized_worker_metadata_continues_before_the_first_visible_item`, `read_thread_returns_the_newest_twenty_items_in_order` |
| Side chat messaging instructions | `temporary_side_chat_sends_policy_on_its_first_request`, `saved_side_chats_preserve_the_parent_prefix_and_retire_persistent_mode`, `ag_main_chat_preserves_custom_instructions_across_side_policy_versions` |
| Side chat sessions | `ag_session_command_matches_the_active_chat`, `ag_queued_side_chat_fork_with_title_shows_continue_hint`, `ag_side_chat_fork_opens_a_main_chat_and_closes_the_tab`, `ag_failed_side_chat_fork_preserves_queued_input`, `ag_side_chat_fork_copies_the_transcript_across_compaction_at_the_original_cutoff` |
| Fork instructions | `ag_regular_forks_instruct_only_the_new_chat`, `ag_side_chat_fork_opens_a_main_chat_and_closes_the_tab`, `exec_fork_creates_distinct_threads_with_and_without_a_prompt` |
| Terminal launch | `ag_terminal_launch_uses_the_source_and_keeps_paths_intact`, `ag_unknown_terminal_stays_in_place`, `ag_only_the_requested_session_confirms_startup`, `ag_failed_launcher_and_missing_confirmation_have_distinct_outcomes` |
| Provider reasoning settings | `ag_model_settings_validate_reasoning_levels_and_default`, `ag_api_key_requests_omit_unknown_effort_and_send_explicit_none`, `ag_provider_picker_distinguishes_omitted_effort_from_none`, `ag_provider_picker_uses_catalog_default_over_previous_effort` |
| [Live model changes](../codex-rs/provider-request/src/switching/tests.rs) | The tests cover saved reasoning effort, provider changes and when to restart a request. |
| [Question guidance](../codex-rs/prompts/src/question_guidance/tests.rs) | The test checks that the blocking picker instruction preserves the surrounding prompt. |
| [Reaction results](../codex-rs/turn-stream/src/reaction/tests.rs) | The tests require an eligible user message and one successful reaction call. |
| [Provider requests](../codex-rs/provider-request/src/tests.rs) | The tests check reasoning defaults, client metadata and which model receives credit for token usage after a fork. |
| [Subagent runtime](../codex-rs/core/tests/suite/unified_agent_tests.rs) | `ag_new_chat_tools`, `ag_resume_preserves_v3_tools`, `ag_legacy_chat_restores_named_worker_on_second_resume` |
| [Subagent provider selection](../codex-rs/core/tests/suite/subagent_providers.rs) | `ag_subagent_provider`, `ag_subagent_legacy_rules`, `ag_subagent_rejects_invalid_selection` |
| [Child model settings](../codex-rs/child-policy/src/account/tests.rs) | The tests check provider and model choices for new and resumed children. |
| [Child runtimes](../codex-rs/child-policy/src/runtime/tests.rs) | The tests check which runtime a child inherits when a conversation resumes. |
| [Child Code Mode values](../codex-rs/child-policy/src/stores/tests.rs) | The tests check when a child can release saved values and when a failed resume must keep them. |
| Reasoning defaults | `ag_model_picker_separates_the_default_from_the_current_level`, `ag_plan_mode_uses_provider_effort_and_restores_normal_default`, `ag_active_turn_uses_provider_defaults_for_both_modes` |
| Model preferences and loading | `ag_fork_settings_save_and_clear_provider_preference`, `ag_fork_model_search_matches_name_id_and_automatic`, `ag_model_picker_highlights_preferences_without_switching_until_acceptance`, `ag_picker_preserves_chat_choices_and_ignores_other_accounts_and_missing_models`, `ag_pending_provider_shows_loading_until_discovery_fails` |
| Git co-authors by provider | `ag_git_co_author_preserves_builtin_provider_settings`, `ag_git_co_author_rejects_invalid_identities`, `ag_git_attribution_follows_the_selected_provider`, `ag_git_attribution_refreshes_retained_instructions_after_compaction` |
| Provider request history | `ag_provider_switch_removes_only_generated_legacy_instructions` |
| [Provider configuration](../codex-rs/provider-config/src/tests.rs) | The tests cover provider lists, keyed settings and explicit clears. |
| [Provider catalogs](../codex-rs/provider-catalog/src/tests.rs) | The tests cover model discovery and configured model overrides. |
| [Provider picker](../codex-rs/settings/src/picker/tests.rs) | The tests distinguish duplicate account labels and check effort selection. |
| [Provider history after a restart](../codex-rs/core/src/client/provider_replay_tests.rs) | `ag_provider_replay_restores_legacy_paginated_fork_input`, `ag_provider_replay_keeps_only_child_outputs_across_compaction_and_switch_back`, `ag_provider_switch_drops_encrypted_agent_messages_and_non_durable_controls`, `ag_provider_replay_preserves_only_the_current_compaction_trigger`, `ag_provider_switch_rejects_compaction_without_a_final_trigger` |
| Usage by provider and task | `ag_usage_aggregates_cached_inputs_by_provider_and_task` |
| Provider rate limit headers | `ag_provider_limits_preserve_independent_counts_and_reset_times`, `ag_provider_limits_discard_invalid_values_without_losing_other_limits` |
| Active provider limits and warnings | `ag_provider_limits_follow_the_selected_model_and_warn_once_per_threshold` |
| Status line selections and agent changes | `ag_status_line_labels_follow_selection_and_agent_switches` |
| Weekly quota in the status line | `ag_weekly_limit_follows_the_active_provider`, `ag_weekly_limit_prefers_provider_quota_until_refresh_removes_it` |
| Provider sections and field selection | `ag_status_keeps_other_provider_limits_off_overview_and_copies_the_selected_provider` |
| Provider usage requests | `ag_provider_limits_read_an_inactive_endpoint_without_switching_accounts`, `ag_provider_limits_identify_the_request_model_and_source_thread` |
| Provider quota windows | `ag_provider_usage_accepts_quota_windows`, `ag_provider_usage_rejects_invalid_windows`, `ag_provider_limits_read_account_windows` |
| Account limits in Providers | `ag_status_shows_quota_windows_for_configured_providers`, `ag_provider_quota_reads_require_matching_identity` |
| Account grouping in Providers | `ag_provider_group_and_account_require_both_labels`, `ag_status_groups_accounts_without_combining_usage`, `ag_status_keeps_provider_selection_after_group_reordering`, `ag_status_omits_empty_inactive_builtin_account` |
| Provider search and switching | `ag_provider_picker_keeps_repeated_model_ids_and_search_during_discovery`, `ag_provider_picker_lists_keys_concurrently_and_isolates_failures`, `ag_provider_picker_switches_identical_model_on_an_empty_chat_after_confirmation` |
| Model changes during a turn | The terminal tests check that the picker waits for server confirmation, clears the previous reasoning heading, and keeps shortcut changes local to the chat. |
| [Live model changes](../codex-rs/app-server/tests/suite/v2/turn_settings_update/model_switch.rs) | The tests check that `turn/model/switch` restarts generation without a prompt and preserves queued input and tool results. They cover invalid selections, repeated changes, provider credentials, and interruption after switching back. |
| [Queued tools](../codex-rs/core/src/tools/parallel/model_switch_tests.rs) | The test checks that a tool waiting to start cannot run after the operator changes model settings. |
| Missing provider recovery | `ag_missing_saved_provider_defers_to_resume_before_device_login`, `ag_replacement_picker_requests_models_when_only_openai_remains`, `ag_provider_picker_recovers_saved_chat_with_explicit_replacement`, `ag_reconnect_offers_a_replacement_when_the_saved_provider_disappears`, `ag_background_requests_wait_for_provider_replacement`, `ag_missing_provider_replacement_survives_restart_before_the_next_turn` |
| Provider history and credentials | `ag_provider_update_preserves_running_turn_and_replaces_future_client`, `ag_provider_switch_preserves_text_and_tool_pairing_without_opaque_history`, `ag_provider_history_detects_a_switch_back_to_the_initial_provider`, `ag_missing_provider_key_does_not_expose_the_chatgpt_login` |
| Provider model discovery | `ag_provider_models_require_unique_nonempty_ids`, `ag_explicit_models_override_discovery_and_the_session_catalog`, `ag_api_key_picker_uses_provider_ids_with_text_capabilities`, `ag_api_key_picker_keeps_native_catalog_metadata`, `ag_custom_catalog_keeps_capabilities_without_codex_metadata`, `ag_api_keys_keep_separate_catalogs_on_disk`, `ag_provider_list_distinguishes_access_denied_from_empty_catalog`, `ag_unreadable_disk_cache_fetches_and_saves_the_current_catalog` |
| [Keychain interaction on macOS](../codex-rs/keyring-store/src/macos_tests.rs) | `ag_silent_operations_restore_keychain_interaction`, `ag_detects_native_keychain_permission_errors` |
| [Login storage and consent](../codex-rs/credential-policy/src/tests.rs) | The tests check storage selection, sharing choices and when the user can retry a request. `ag_startup_requires_explicit_consent_for_keychain_access` checks the startup prompt. |
| [MCP login storage](../codex-rs/rmcp-client/src/oauth/tests/keychain_tests.rs) | `ag_keychain_refresh_stays_with_the_original_login_and_logout_preserves_openai`, `ag_keychain_save_failure_never_writes_plaintext`, `ag_file_logout_skips_both_keychains`, `ag_logout_stops_existing_clients_from_renewing_file_credentials_in_auto_mode` |
| [Enterprise login isolation](../codex-rs/rmcp-client/src/oauth/ema_identity_tests.rs) | `ag_independent_logout_preserves_openai_enterprise_grants` |
| [Keychain reminders](../codex-rs/rmcp-client/src/keychain/tests.rs) | `ag_keychain_denial_stops_remaining_dialogs_until_manual_retry`, `ag_keychain_reminder_preferences_survive_restart`, `ag_keychain_overlapping_launches_share_one_question_and_keep_new_requests`, `ag_keychain_ignores_missing_or_already_accessible_items`, `ag_keychain_logout_blocks_shared_reuse_and_removes_pending_requests`, `ag_keychain_remembers_grants_until_they_need_renewal` |
| [Startup question and retry](../codex-rs/tui/src/config_panel/keychain.rs) | `ag_keychain_picker_defaults_to_postponing_the_request` |
| [Keychain settings](../codex-rs/tui/src/config_panel/config_panel_tests.rs) | `ag_keychain_access_opens_from_configuration_search` |
| [Question tool selection](../codex-rs/core/src/tools/spec_plan_tests.rs) | `ag_blocking_questions_only_register_the_direct_picker` |
| [Question timeout](../codex-rs/tui/src/bottom_pane/request_user_input/tests/fork.rs) | `ag_blocking_picker_waits_past_the_answer_timeout`, `ag_restart_restores_only_the_pending_answer_without_submitting` |
| [Asynchronous answers](../codex-rs/tui/src/bottom_pane/questions_tests.rs) | `ag_cli_restart_keeps_the_open_async_answer` |
| [Tool form drafts](../codex-rs/tui/src/bottom_pane/mcp_server_elicitation/tests/fork.rs) | `ag_cli_restart_restores_the_matching_mcp_form` |
| [Request diagnostics](../codex-rs/tui/src/app/tests/request_failure_tests.rs) | `ag_request_failure_shows_and_logs_side_chat_owner_and_server_details`, `ag_request_failure_reports_settings_cause_without_guessing_from_update_state` |
| [Desktop tool host](../codex-rs/codex-mcp/src/connection_manager/browser_host_tests.rs) | `ag_only_chatgpt_local_chrome_registration_uses_host`, `ag_desktop_host_selects_only_official_sky_commands`, `ag_desktop_host_rejects_non_openai_signature`, `ag_desktop_host_routes_concurrent_tools_by_server`, `ag_browser_host_reuses_chat_and_routes_approvals`, `ag_browser_host_streams_bytes_and_reports_disconnects` |
| [MCP discovery and file verification](../codex-rs/codex-mcp/src/resource_client/commands/tests.rs) | `ag_prompt_pages_preserve_parameters_and_assistant_messages`, `ag_mcp_skill_rejects_modified_supporting_files` |
| [MCP request identity](../codex-rs/app-server-protocol/src/protocol/common/tests/fork.rs) | `ag_mcp_command_requests_keep_thread_and_skill_identity` |
| [MCP picker and history](../codex-rs/tui/src/bottom_pane/chat_composer/mcp_picker.rs) | `ag_mcp_mentions_preserve_server_and_history`, `ag_mcp_entries_only_appear_in_the_dollar_picker`, `ag_mcp_refresh_keeps_the_selected_server` |
| [MCP invocation and replay](../codex-rs/tui/src/chatwidget/tests/mcp_commands.rs) | `ag_mcp_prompt_arguments_and_bound_skill_select_the_correct_target`, `ag_mcp_missing_argument_restores_the_draft`, `ag_mcp_replay_restores_only_the_original_draft`, `ag_mcp_replay_keeps_quoted_guides`, `ag_mcp_ide_context_keeps_the_command_editable` |
| [MCP menu and reload commands](../codex-rs/tui/src/chatwidget/tests/mcp_menu_tests.rs) | The tests cover main and side chats, delayed saves, repeat input, stale replies, spacing when Search opens and closes, focus after refresh, and retries after a timeout. |
| [Picker layout and colors](../codex-rs/tui/src/bottom_pane/list_selection_view/ag_picker_tests.rs) | The tests check spacing, filtering, keyboard navigation, pointer input, and the contrast between the Search label and the query across terminal palettes. |
| [Agent command center](../codex-rs/tui/src/app/agent_center/style_tests.rs) | Search and Rename use the shared picker colors. The test checks label contrast, text emphasis, and cursor placement across terminal palettes. |
| [MCP project settings and reconnects](../codex-rs/app-server/tests/suite/v2/mcp_server_status/management.rs) | `ag_mcp_menu_applies_project_overrides_and_reconnects_exact_servers` |
| [MCP prompt submission](../codex-rs/tui/src/app/tests/mcp_commands.rs) | `ag_mcp_picker_submits_prompt_instructions` |
| [Suggestion policy](../codex-rs/suggestion-policy/src/tests.rs) | The tests cover provider overrides, sampling and stale responses. |
| [Opening, switching, and background replies](../codex-rs/tui/src/app/tests/idle_prompt_suggestions.rs) | `ag_resume_shows_a_suggestion_after_mcp_startup`, `ag_resume_requests_the_latest_suggestion_before_drawing`, `ag_suggest_samples_running_and_interrupted_turns_with_automatic_suggestions_off`, `ag_interrupt_suppresses_automatic_suggestions_across_redraw_and_reconnect`, `ag_fork_shows_a_suggestion_from_inherited_history`, `ag_saved_side_chat_shows_a_suggestion_before_its_first_turn`, `ag_fresh_side_chat_shows_progress_during_mcp_startup`, `ag_temporary_side_chat_shows_a_suggestion_before_its_first_turn`, `ag_background_main_and_saved_side_request_suggestions_before_selection`, `ag_background_fork_and_temporary_side_request_suggestions_before_selection`, `ag_reuse_suggestions_across_side_chats_until_the_next_turn` |
| [Automatic titles](../codex-rs/tui/src/app/thread_title_tests.rs) | `automatic_thread_title_replaces_the_provisional_name`, `automatic_thread_title_saves_the_first_message_if_generation_fails`, `ag_generated_titles_require_three_to_five_words`, `ag_generated_title_limit_counts_characters_without_truncating` |
| [Title policy](../codex-rs/title-policy/src/tests.rs) | The tests cover saved review progress, manual renames and title validation. |
| [Periodic title reviews](../codex-rs/tui/src/app/title_review_tests.rs) | `ag_title_review_counts_once_and_restores_ownership`, `ag_title_review_only_saves_a_changed_valid_title` |
| [Recent messages for chat titles](../codex-rs/app-server/src/thread_sample/title_history_tests.rs) | `ag_rename_keeps_recent_requests_and_answers_in_order` |
| [Terminal title updates](../codex-rs/tui/tests/suite/thread_title.rs) | `ag_bare_rename_updates_the_status_line_with_one_enter`, `automatic_title_after_continue_anyway` |
| [Rename commands](../codex-rs/tui/src/chatwidget/tests/slash_commands.rs) | `ag_bare_rename_generates_a_fresh_title_without_a_dialog`, `ag_queued_bare_rename_drains_next_input_after_name_update` |
| [Title and prompt suggestion generation](../codex-rs/tui/src/app/prompt_suggestions_tests.rs) | `ag_rename_during_a_turn_only_saves_the_latest_request_on_the_original_thread`, `ag_idle_prompt_suggests_once_for_the_latest_turn`, `ag_manual_requests_supersede_each_other_without_replacing_the_cached_suggestion`, `ag_prompt_sample_cancels_only_the_pending_request`, `ag_suggest_in_a_blank_chat_inserts_a_draft_without_submitting`, `ag_prompt_suggestion_fork_preserves_request_prefix_and_stays_hidden`, `ag_saved_side_chat_samples_after_a_reply`, `ag_temporary_side_chat_suggests_from_its_model_context`, `ag_temporary_suggestion_uses_supported_low_effort`, `ag_prompt_suggestion_timeout_detaches_the_pending_fork`, `ag_rename_samples_and_saves_title` |
| [Live turn eligibility](../codex-rs/tui/src/chatwidget/prompt_suggestions_tests.rs) | `ag_prompt_suggestion_follows_completed_and_failed_live_turns_once`, `ag_suggest_uses_guidance_only_for_the_requested_draft`, `ag_resumed_turn_suggests_after_a_plan_while_typing` |
| [Prompt recall lookup](../codex-rs/message-history/src/tests.rs) | `ag_thread_lookup_excludes_other_conversations` |
| [Prompt recall and search responses](../codex-rs/tui/src/app/tests.rs) | `ag_history_lookups_return_only_the_requesting_thread` |
| [Prompt recall navigation](../codex-rs/tui/src/bottom_pane/chat_composer_history/tests/fork.rs) | `ag_navigation_recalls_only_the_current_conversation`, `ag_search_requests_a_foreign_newest_row_once`, `ag_unavailable_history_can_be_retried` |
| [Prompt recall at startup](../codex-rs/tui/src/chatwidget/tests/startup_submission_tests.rs) | `ag_initial_prompt_recall_excludes_other_conversations` |
| [Composer mentions and draft stashing](../codex-rs/tui/src/bottom_pane/chat_composer/fork/tests.rs) | `ag_chat_mentions_search_until_all_sources_reply`, `ag_chat_mentions_browse_and_filter_the_same_chat`, `ag_stash_restores_a_rich_draft_after_sending_another_message`, `ag_stash_flushes_typing_and_preserves_history_search_navigation`, `ag_stash_hint_uses_the_configured_key_and_protects_both_drafts`, `ag_switching_chats_keeps_stashed_drafts_separate`, `ag_cli_restart_restores_stashed_images_in_active_and_parked_chats` |
| [Stash after clearing a chat](../codex-rs/tui/src/app/tests/view_routing_tests.rs) | `ag_clear_keeps_independent_stashes_in_both_chats` |
| [Stash shortcut](../codex-rs/tui/src/keymap/conflict_tests.rs) | `ag_stash_shares_a_shortcut_only_with_forward_history_search`, `ag_stash_default_yields_to_custom_editor_bindings` |
| [Composer input](../codex-rs/tui/src/bottom_pane/chat_composer/prompt_suggestions_tests.rs) | `ag_stash_cancels_the_old_suggestion_without_accepting_late_text`, `ag_suggest_command_never_submits_arguments_as_a_message`, `ag_manual_suggestion_uses_newest_result_and_restores_previous_suggestion`, `ag_manual_suggestion_yields_to_typing_and_paste`, `ag_manual_suggestion_owns_escape_during_a_turn`, `ag_manual_suggestion_failure_restores_ready_suggestion`, `ag_tab_accepts_an_editable_draft_and_enter_submits_it`, `ag_backspace_restores_the_same_suggestion_for_keys_and_taps`, `ag_title_progress_hides_suggestions_without_accepting_or_canceling_them`, `ag_progress_never_becomes_a_draft`, `ag_escape_and_typing_discard_late_suggestions`, `ag_pending_suggestion_finishes_behind_typed_and_pasted_text` |
| [Suggestion input](../codex-rs/suggestion-input/src/tests.rs) | The tests check mobile ownership, stale lookup results and repeated keystrokes after accepting a suggestion. |
| [Suggestion state](../codex-rs/suggestion-state/src/tests.rs) | The tests cover manual drafts, cancellation, late responses and dismissal. |
| [Saved suggestions](../codex-rs/prompt-suggestions/src/cache_tests.rs) | The cache preserves the previous file format and rejects multiline suggestions. |
| [Workspace checks during startup](../codex-rs/app-server/src/request_processors/account_processor/workspace_routing/ag_network_tests.rs) | Codex shares retry deadlines, separates workspaces and credentials, and resets the delay after recovery. |
| [Background verification](../codex-rs/tui/src/startup_draft/workspace_retry/tests.rs) | Codex opens a local chat before verification finishes and rejects unexpected identities and invalid retry delays. |
| [Offline input](../codex-rs/tui/src/chatwidget/offline/tests.rs) | Codex restores the draft and queue, checks ownership, and reconciles delivery after a restart. |
| [Offline queue ownership](../codex-rs/offline-input/src/tests.rs) | On Unix, another terminal can open the queue after the owner closes it, even if a child process still has a duplicate file descriptor. |
| [Offline settings](../codex-rs/tui/src/chatwidget/slash_dispatch/workspace/tests.rs) | Codex allows local preferences and defers commands that require a verified workspace. |
| [Local history at startup](../codex-rs/app-server/tests/suite/v2/ag_local_startup.rs) | Codex checks ownership and indexes new chats before their first turn. |
| [OSC 7577 resume records](../codex-rs/tui/src/app/terminal_resume_tests.rs) | Reports the saved chat ID and folder from project and home directories and checks executable locations. |
| [Suggestion defaults](../codex-rs/config/src/tui_config_tests.rs) | `ag_prompt_suggestions_default_to_enabled_and_respect_explicit_settings` |
| [Launch overrides](../codex-rs/utils/cli/src/config_override/tests/fork.rs) | `ag_prompt_suggestions_accepts_a_launch_override`, `ag_blocking_questions_accept_a_launch_override` |
| [Release checks and rollback](../codex-rs/tui/src/fork_update/monitor_tests.rs) | `ag_clients_share_one_minute_even_after_a_failure`, `ag_restart_uses_attempt_time_instead_of_server_version`, `ag_failed_check_does_not_republish_the_previous_build`, `ag_client_discovers_another_installer_without_another_check`, `ag_cli_rollback_preserves_a_newer_selection_and_skips_the_failed_release`, `ag_restart_rejects_downgrades_unmanaged_packages_and_failed_verification`, `ag_open_terminal_waits_for_the_config_and_then_restarts`, `ag_open_terminal_detects_consecutive_replacements_at_the_same_path`, `ag_restart_rejects_a_file_replaced_during_verification`, `ag_manual_restart_verifies_equal_and_newer_releases_and_rejects_downgrades` |
| [Configuration check before an update](../codex-rs/app-server-daemon/src/fork_release/config_check_tests.rs) | `ag_config_check_reports_the_reason_without_quoting_the_file`, `ag_config_check_separates_a_crash_from_a_rejected_config`, `ag_config_rejection_expires_when_the_file_or_release_changes` |
| [Installation with a rejected configuration](../codex-rs/tui/src/fork_update/tests.rs) | `ag_rejected_config_keeps_the_current_cli_and_stops_repeat_downloads` |
| [Code Mode stores](../codex-rs/code-mode-host/tests/grpc/store_transfer_tests.rs) | `ag_code_mode_transfers_committed_values_across_two_updates`, `ag_code_mode_transfers_an_empty_store`, `ag_code_mode_transfers_values_from_concurrent_and_repeated_cells` |
| [Worker interruption](../codex-rs/core/tests/suite/agent_interrupt_tests.rs) | `ag_interrupt_releases_the_only_worker_slot_before_replacement` |
| [Completed subagents](../codex-rs/core/tests/suite/code_mode_agent_message_tests.rs) | `ag_completed_child_releases_only_after_the_successor_accepts_its_store` |
| [Shared macOS installation](../codex-rs/app-server-daemon/src/fork_release/stable/tests.rs) | `ag_shared_install_migrates_and_replaces_twice_at_the_same_path`, `ag_invalid_candidate_leaves_the_current_package_runnable`, `ag_signed_packages_keep_the_running_daemon_path` |
| [Update ownership](../codex-rs/app-server-daemon/src/update_loop/owner_tests.rs) | `ag_running_updater_installs_releases_that_terminals_find`, `ag_new_release_request_advances_the_check_but_keeps_retry_delays` |
| [Daemon lifecycle](../codex-rs/daemon-lifecycle/src/tests.rs) | The tests check which process may replace the daemon and when an interrupted update may resume queued turns. |
| [Turn permits](../codex-rs/request-admission/src/turn/tests.rs) | The tests check when a local turn can start during an update. |
| [Git command directory](../codex-rs/shell-command/src/branch/tests.rs) | The tests check repository selection for single commands and reject multiple commands. |
| [Request admission](../codex-rs/request-admission/src/tests.rs) | Opening a chat during an update still requires a separate check before starting a turn. |
| [Request routing](../codex-rs/app-server/src/message_processor/admission/tests.rs) | The tests check that queued changes and new turns use the original chat’s writer. |
| [Recovery during reconnect](../codex-rs/app-server/src/request_processors/thread_processor/pending_recovery.rs) | `ag_recovery_waits_for_only_the_requested_chat` |
| [Messages from other sessions](../codex-rs/rollout/src/active_turn_record/tests.rs) | `ag_resume_turn_started_by_another_session` checks that recovery recognizes the original delivery and rejects unrelated tool results. |
| [CLI restart and reconnect](../codex-rs/tui/src/app/tests/update_resume_tests.rs) | `ag_cli_restart_remembers_only_working_saved_chats_on_the_local_daemon`, `ag_reconnect_requests_only_the_unfinished_turn` |
| [Recovery from saved history](../codex-rs/rollout/src/active_turn_record/tests.rs) | `ag_recovery_metadata_stays_on_the_original_turn_start`, `ag_recovery_requires_the_latest_unfinished_turn_with_its_own_input` |
| [Daemon handoff](../codex-rs/handoff-policy/src/tests.rs) | The tests check inspection order, ownership and thread ID validation. |
| [Resume decisions](../codex-rs/recovery-policy/src/tests.rs) | The tests cover exclusive resume, cleared effort, checkpoint eligibility and temporary tickets. |
| [Turn recovery](../codex-rs/turn-recovery/src/tests.rs) | The tests verify previous writer identity, pending operations and interruption notices. |
| [Question transfer](../codex-rs/question-policy/src/tests.rs) | The tests check which approvals and input requests can resume and when a legacy event would duplicate a question. They also check proposal eligibility and command identity. |
| [Turn suspension](../codex-rs/suspension-policy/src/tests.rs) | The tests check pending prompts, unread agent reports and child shutdown during an update. |
| [Tree suspension](../codex-rs/suspension-policy/src/tree/tests.rs) | The tests check child membership and outstanding writes before shutdown. |
| [Terminal transfer](../codex-rs/suspension-policy/src/terminal/tests.rs) | The tests check when an update can preserve completed commands. |
| [Temporary checkpoints](../codex-rs/suspension-policy/src/checkpoint/tests.rs) | The tests check whether a temporary session can resume. |
| [Turn completion](../codex-rs/turn-stream/src/tests.rs) | The tests check summary delivery, pending questions and when a turn can pause or publish a reaction. |
| [Turn evidence](../codex-rs/turn-evidence/src/tests.rs) | The tests check credential redaction, output limits and the order of pending requests, running terminals and recent messages. |
| [Unattended chat lock scan](../codex-rs/app-server-daemon/src/update_loop/offline_tests.rs) | `ag_offline_recovery_lists_chat_locks_without_reading_rollouts` |
| [Unverified reconnect requests](../codex-rs/app-server/tests/suite/v2/offline_recovery.rs) | `ag_offline_recovery_ignores_a_hint_without_a_verified_update` |
| [Interruption duration](../codex-rs/tui/src/app/update_interruption_tests.rs) | `ag_countdown_follows_working_on_the_same_row`, `ag_combined_update_waits_for_focus_after_the_resumed_turn`, `ag_recovery_notice_tracks_the_running_continuation`, `ag_update_interruption_counts_only_time_spent_waiting`, `ag_update_interruption_replays_the_recorded_version`, `ag_update_interruption_shows_elapsed_time_once_across_live_and_replay`, `ag_history_reload_and_overlapping_pages_do_not_repeat_update_notices`, `ag_restart_defers_only_the_reconnecting_turn_until_completion`, `ag_daemon_reconnect_keeps_the_open_chat_until_replay` |
| [Terminal reconnection](../codex-rs/app-server/src/mcp_refresh/tests/fork.rs) | `ag_only_the_original_terminal_can_reconnect_its_task_tools` |
| [Task tools after a CLI restart](../codex-rs/tui/src/dynamic_tools_mcp/fork/tests.rs) | `ag_cli_restart_preserves_only_confirmed_task_callers` |
| [Daemon tool selection](../codex-rs/mcp-routing/src/chat/tests.rs) | `ag_codex_tui_omits_chat_tools_when_daemon_provides_codex_threads_and_keeps_cloud_read_thread` |
| [Chat mentions after reconnection](../codex-rs/tui/src/app/tests/session_lifecycle_requests.rs) | `ag_task_mentions_check_the_current_thread_after_reattaching` |
| [Subagent transcripts](../codex-rs/tui/src/app/sidebar_agent_status_tests.rs) | The tests verify that a parent can control a live subagent while the sidebar displays its transcript. A separate test checks the notice when Codex can only replay saved history. |
| [Chat previews](../codex-rs/tui/src/app/mention_preview/tests.rs) | The tests check duplicate titles, wrapping, click targets, model labels, search, selection, draft preservation, sidebar restoration and narrow terminals. |
| [Chat picker](../codex-rs/tui/src/bottom_pane/mentions_v2/popup/fork/tests.rs) | `ag_identical_chat_titles_insert_the_selected_thread`, `ag_chat_mentions_filter_wraps_and_preserves_the_selected_reference`, `ag_chat_mentions_warning_keeps_other_results_selectable` |
| [Chat timestamps](../codex-rs/tui/src/bottom_pane/mentions_v2/render/fork/tests.rs) | `ag_chat_ages_align_before_titles_at_different_widths` |
| [Chat search retry](../codex-rs/tui/src/task_mentions/fork/tests.rs) | `ag_chat_mentions_retry_until_readable` |
| [In-process MCP transport](../codex-rs/codex-mcp/src/catalog/materialize/tests.rs) | `ag_in_process_transport_survives_materialization_for_matching_transport` |
| [Delegated turn queue](../codex-rs/ext/queue/src/service/fork_tests.rs) | `ag_delegated_turn_input_validation_and_payload_roundtrip` |
| [Chat tool requests](../codex-rs/chat-tools/src/tests.rs) | The tests cover duplicate targets, cursor selection, response limits and approval replies. |
| [Daemon chat tools eligibility and approval persistence](../codex-rs/app-server/src/daemon_threads/tests.rs) | `ag_daemon_threads_eligibility_checks_exclusions_and_promotion`, `ag_pending_chat_approval_extraction_and_decisions`, `ag_pending_approvals_file_rejects_mismatched_writer_and_consumes_once`, `ag_question_recovery_checks_the_writer_and_claims_the_original_turn_once` |
| [Claude Code messaging](../codex-rs/app-server/src/daemon_threads/claude/tests.rs) | The tests check message text, sender and recipient identity, optional session IDs and permission decisions. |
| [Claude chat mentions](../codex-rs/tui/src/task_mentions/fork/tests.rs) | The picker selects the Claude session without requesting Codex chat history. |
| [Direct chat reads](../codex-rs/core/src/tools/spec_plan/fork/tests.rs) | The tests check server identity and restrictions on direct tools. |
| [Chat tool discovery](../codex-rs/app-server/tests/suite/v2/ag_daemon_chat_tools/discovery.rs) | The test checks the first request on start, fork and resume. It also verifies that search still finds the send tool. |
| [Daemon chat tools end-to-end](../codex-rs/app-server/tests/suite/v2/ag_daemon_chat_tools.rs) | `ag_daemon_exposes_codex_threads_without_terminal_mcp_and_runs_read_tools`, `ag_send_message_to_thread_prompts_for_approval_and_steers_when_busy`, `ag_daemon_chat_tools_create_fork_rename_archive_list_and_wait` |
| [Terminal restart during a daemon update](../codex-rs/tui/src/app/cli_update/handoff_tests.rs) | `ag_cli_restart_waits_for_daemon_handoff_and_keeps_edits`, `ag_cli_restart_paints_both_editors_before_the_first_focus_change` |
| [Shared update countdown](../codex-rs/app-server-daemon/src/update_countdown/tests.rs) | The tests check that terminals share one deadline and postponement, and that cancellation clears a pending update. |
| [Shared update lock](../codex-rs/tui/src/app/cli_update/coordinated/tests.rs) | The tests check that the composer stays locked across daemon reconnection until the CLI restarts or cancels, and unlocks after a daemon-only update or rollback. |
| [Update notice spacing and draft restoration](../codex-rs/tui/src/chatwidget/rendering/update_notice/tests.rs) | `ag_restart_countdown_replaces_the_composer_only_during_restart`, `ag_update_result_expires_beside_the_background_terminal_count` |
| [Restart timing](../codex-rs/restart-policy/src/tests.rs) | The tests check the countdown deadline, repeated postponement and when the terminal can accept input or save a snapshot. They also verify draft order and the identity of restored forms. |
| [Restart after Delegation](../codex-rs/tui/src/chatwidget/cli_restart/delegation_tests.rs) | `ag_restart_restores_effort_after_leaving_delegation` |
| [Restart failure notice](../codex-rs/tui/src/app/cli_update/failure_tests.rs) | `ag_restart_snapshot_failure_replaces_deferred_daemon_notice` |
| [Manual CLI restart](../codex-rs/tui/src/app/cli_update/manual_tests.rs) | The tests check repeated restarts, draft preservation, verification failures and connections without a local daemon. |
| [Restart command](../codex-rs/tui/src/chatwidget/tests/restart_tests.rs) | `ag_restart_requests_only_a_cli_restart_during_a_turn` |
| [Terminal countdown](../codex-rs/tui/src/app/cli_update.rs) | `ag_background_restart_preserves_focus_and_input_twice`, `ag_update_controls_cancel_or_retry_without_editing_the_draft`, `ag_restart_waits_for_quiet_and_f6_postpones_without_consuming_escape`, `ag_cli_restart_keeps_drafts_with_their_daemon`, `ag_restart_prepares_a_parked_blank_chat_before_disconnecting`, `ag_restart_reopens_temporary_side_chat_through_its_parent`, `ag_restart_preserves_completed_captions_after_voice_closes` |
| [Restart eligibility and countdown](../codex-rs/restart-policy/src/tests.rs) | `ag_background_restart_respects_focus_return_and_postponement`, `ag_restart_waits_for_terminal_edits_and_throttles_repeated_saves` |
| [Reconnect retry](../codex-rs/reconnect-policy/src/tests.rs) | `ag_reconnect_retry_requires_an_offline_retryable_target` |
| [Input during restart](../codex-rs/tui/src/tui/event_stream/tests/fork.rs) | `ag_background_restart_defers_for_pending_paste_and_focus` |
| [Find during restart](../codex-rs/tui/src/transcript_view/search_tests.rs) | `ag_background_restart_restores_find_after_history_changes` |
| [Replacement startup](../codex-rs/tui/src/cli_restart/launcher.rs) | `ag_background_restart_retries_failed_start_only_on_socket_change` |
| [CLI replacement](../codex-rs/cli-replacement/src/tests.rs) | The tests cover version read errors, configuration retries and reopening the previous CLI. |
| [Drafts and queues](../codex-rs/tui/src/chatwidget/cli_restart.rs) | `ag_cli_restart_preserves_draft_and_recreates_pasted_images`, `ag_cli_restart_keeps_command_order_and_unconfirmed_receipts`, `ag_cli_restart_restores_a_parked_threads_draft_and_queue`, `ag_cli_restart_keeps_in_flight_input_and_defers_oversized_pastes`, `ag_cli_restart_preserves_a_parked_answer_without_submitting_it`, `ag_reconnect_keeps_cursor_and_stash_together`, `ag_update_keeps_the_open_plan_choice`, `ag_stash_returns_once_after_send_or_queue`, `ag_stash_survives_a_rejected_send` |
| [Pending approvals](../codex-rs/tui/src/bottom_pane/tests/fork_tests.rs) | `ag_cli_restart_allows_replayed_approval_choices` |
| [New chat persistence](../codex-rs/app-server/src/request_processors/thread_listener_shutdown_tests.rs) | `ag_cli_restart_saves_a_chat_before_its_first_prompt` |
| [Client restart confirmation](../codex-rs/app-server-transport/src/transport/unix_socket_tests.rs) | `ag_cli_restart_requires_confirmation_for_the_selected_chat` |
| [Release policy](../codex-rs/release-policy/src/tests.rs) | The test checks when an integration report becomes stale. |
| [Release status](../codex-rs/release-status/src/tests.rs) | `ag_published_forks_override_older_build_reports` |
| [Startup status and CLI updates](../codex-rs/tui/src/fork_update/tests.rs) | `ag_session_header_refreshes_the_status_and_links_the_pull_request`, `ag_reports_integration_and_blocked_stages_without_downloading`, `ag_excludes_parallel_installs_and_reports_waiting_before_integration`, `ag_installs_a_numeric_revision_once_and_preserves_previous_packages`, `ag_rejects_tampering_unsafe_paths_and_unsigned_helpers_before_selection`, `ag_prunes_only_idle_older_fork_packages_after_selection`, `ag_releases_the_update_lock_with_an_inherited_file_open`, `ag_fork_publication_tracks_the_exact_tag_independently_of_openai`, `ag_running_cli_installs_the_published_revision_during_the_next_build` |
| [Cancellations and updates in chat history](../codex-rs/tui/src/app/history_pagination_tests.rs) | `ag_resume_keeps_only_manual_interruptions_in_chat` |
| [Last update](../codex-rs/app-server-daemon/src/fork_release.rs) | `ag_last_upgrade_preserves_unknown_counts_and_reports_forced_shutdown` |
| [Updates tab](../codex-rs/tui/src/status/updates.rs) | `ag_updates_compares_upstream_versions_and_links_release_and_integration_fields`, `ag_updates_distinguishes_running_and_installed_versions` |
| [Login shell](../codex-rs/app-server-daemon/src/login_environment/exports.rs) | `ag_login_environment_ignores_banners_and_preserves_exports`, `ag_login_environment_rejects_partial_output_without_logging_values` |
| [Local socket](../codex-rs/app-server-transport/src/daemon_environment.rs) | `ag_only_managed_sockets_accept_terminal_exports`, `ag_unverified_socket_cannot_receive_terminal_exports`, `ag_legacy_daemon_receives_only_the_capability_request`, `ag_handoff_mirrors_launches_only_until_the_guard_drops`, `ag_resume_keeps_the_turn_environment_until_adoption`, `ag_handoff_rejects_an_unverified_successor`, `ag_live_snapshot_is_private_and_single_use` |
| [Provider credentials](../codex-rs/model-provider/tests/provider_environment.rs) | `ag_provider_uses_launch_credentials_for_models_and_inference` |
| [Turn isolation](../codex-rs/launch-environment/src/tests.rs) | `ag_active_tasks_keep_their_environment_across_launches`, `ag_launch_merges_exports_and_protects_only_credentials`, `ag_new_launch_replaces_exports_only_for_future_turns` |
| [Shell environments](../codex-rs/launch-environment/src/shell/tests.rs) | The tests check local and remote variable inheritance and when a shell snapshot requires a sandbox. |
| [Environment transfer](../codex-rs/app-server-daemon/src/update_loop/offline_tests.rs) | `ag_update_requires_confirmation_when_source_can_mirror_exports` |
| Provider login commands | `ag_command_auth_tracks_launch_output_and_keeps_active_turns` |
| Cloud providers | `ag_container_credentials_follow_each_turn`, `ag_aws_sdk_uses_launch_keys_and_resolves_profiles_after_removal`, `ag_bedrock_selects_the_turn_bearer_and_region`, `ag_export_keeps_each_turn_aws_session`, `ag_vertex_routes_with_the_turn_project_and_location` |
| Codex Apps and message boards | `ag_apps_detects_new_changed_and_removed_tokens`, `ag_remote_board_uses_each_turn_token` |
| Proxy settings and certificates | `ag_clients_follow_the_turn_proxy_and_certificate_settings`, `ag_connect_uses_the_current_proxy_without_changing_an_active_turn` |
| Internal Git commands | `ag_git_uses_the_turn_environment_before_command_overrides` |
| [Hooks](../codex-rs/hooks/src/engine/mod_tests.rs) | `ag_hook_uses_its_turn_environment` |
| [Blocked shell commands](../codex-rs/hooks/src/events/pre_tool_use/tests/fork_tests.rs) | `ag_only_blocked_shell_notifications_include_the_original_command` |
| [Terminal selection](../codex-rs/tui/src/app_server_session/tests/fork.rs) | `ag_prompt_hook_context_only_sends_user_selected_local_values` |
| [Prompt context](../codex-rs/core/src/session/turn_input_tests.rs) | `ag_prompt_hook_context_stays_with_the_live_input` |
| [MCP refresh](../codex-rs/codex-mcp/src/runtime/tests/fork.rs) | `ag_refresh_mcp_only_for_effective_launch_changes` |
| [MCP commands](../codex-rs/mcp-commands/src/tests.rs) | The tests cover skill visibility, prompt arguments and message ordering. |
| [MCP routing](../codex-rs/mcp-routing/src/tests.rs) | The tests check registration changes, local launch settings and project overrides. |
| [MCP connections](../codex-rs/codex-mcp/src/server_tests.rs) | `ag_mcp_cache_follows_credential_changes_and_ignores_unrelated_exports` |
| [MCP authentication](../codex-rs/codex-mcp/src/rmcp_client_credential_policy_tests.rs) | `ag_local_mcp_uses_the_turn_bearer_token` |
| [MCP processes and headers](../codex-rs/rmcp-client/src/utils/tests/fork.rs) | `ag_local_mcp_uses_snapshot_for_stdio_and_headers` |
| [Update package selection](../codex-rs/daemon-updates/src/manifest/tests.rs) | `ag_manifest_selects_only_the_requested_archive` |
| [Notarization](../codex-rs/app-server-daemon/src/fork_release/macos_verification/tests.rs) | `ag_verifies_uncached_notarization_once`, `ag_rejects_failed_notarization_and_invalid_signatures` |
| [Verification failures](../codex-rs/app-server-daemon/src/fork_release.rs) | `ag_release_verification_preserves_failure_kinds` |
| [Shared GitHub requests](../codex-rs/app-server-daemon/src/fork_release/shared/tests.rs) | `ag_terminals_and_daemon_share_one_manifest_per_minute`, `ag_failed_checks_share_retry_after_and_recover`, `ag_interrupted_check_releases_lock_but_preserves_attempt`, `ag_release_check_refetches_unreadable_cache` |
| [Release requests](../codex-rs/app-server-daemon/src/fork_release/request_failure.rs) | `ag_release_check_classifies_transport_errors`, `ag_release_check_honors_retry_after`, `ag_release_check_rejects_invalid_retry_after` |
| [Release checks](../codex-rs/app-server-daemon/src/update_loop/check_tests.rs) | `ag_fork_schedule_respects_custom_intervals_and_disabled_updates`, `ag_manifest_timeout_backs_off_and_recovers_once`, `ag_only_transient_manifest_failures_schedule_early_checks`, `ag_release_rate_limit_survives_restart`, `ag_thousand_failed_checks_bound_state_and_log_volume`, `ag_release_retry_survives_restart_and_manual_failure` |
| [Release metadata](../codex-rs/daemon-updates/src/check/metadata/tests.rs) | The tests check retry deadlines and when a manual request can refresh cached metadata. |
| [Installer selection](../codex-rs/daemon-updates/src/handoff/install/tests.rs) | The tests check the selected release, update channel and automatic installation eligibility. |
| [Daemon update policy](../codex-rs/daemon-updates/src/manifest/tests.rs) | The tests verify revision selection and manifest targets. |
| [Daemon handoff phases](../codex-rs/daemon-cutover/src/tests.rs) | The tests check which process can recover a chat and when to retry or reverse a failed handoff. |
| [Background server release selection and rollback](../codex-rs/app-server-daemon/src/update_loop/fork.rs) | `ag_reverts_daemon_selection_if_marker_publication_fails`, `ag_restores_previous_daemon_and_threads_after_failed_update`, `ag_manual_updates_use_handoff_without_enabling_scheduled_updates`, `ag_daemon_updates_exclude_a_second_installer_until_release` |
| [Interrupted daemon updates](../codex-rs/app-server-daemon/src/update_loop/rolling.rs) | `ag_handoff_rechecks_a_replaced_executable_before_reusing_its_digest`, `ag_handoff_rejects_a_retargeted_previous_path_before_confirmation` |
| [Updater scheduling](../codex-rs/app-server-daemon/src/update_loop_tests.rs) | `ag_recovery_backs_off_after_repeated_failures`, `ag_manual_update_can_run_during_manifest_backoff`, `background_request_advances_first_check_and_coalesces_launches` |
| [Update diagnostics](../codex-rs/app-server-daemon/src/update_loop/handoff_journal.rs) | `ag_handoff_diagnostics_preserve_first_failure_and_recovery`, `ag_restart_rejects_corrupt_handoff_instead_of_starting_an_update`, `ag_offline_recovery_checks_writer_phase_and_owner`, `ag_daemon_handoff_recovers_owner_with_corrupt_optional_diagnostics` |
| [Unresponsive daemon on Apple silicon](../codex-rs/app-server-daemon/src/update_loop/offline_live_tests.rs) | `ag_offline_live_update` runs the updater with two isolated packages and a separate client that controls the original daemon. |
| [CLI installation confirmation](../codex-rs/cli/src/daemon_install/confirmation/tests.rs) | `ag_cli_update_distinguishes_handoff_from_package_verification` |
| [Restart confirmation](../codex-rs/app-server-daemon/src/client/tests/fork.rs) | `ag_idle_restart_requires_server_and_updater_agreement`, `ag_update_requires_confirmation_after_active_turns_finish`, `ag_prepares_idle_restart_and_leaves_busy_server_running`, `ag_promote_sends_pid_to_successor_socket` |
| [macOS daemon scheduling](../codex-rs/arg0/src/macos_qos/tests.rs) | `ag_macos_daemon_workers_run_interactively`, `ag_macos_other_commands_keep_their_priority` |
| [Scheduled updates](../codex-rs/app-server/src/daemon_update_tests.rs) | `ag_update_retirement_waits_for_writes_but_bounds_a_stalled_terminal`, `ag_update_waits_for_turns_and_replies_before_restart`, `ag_update_cancellation_restores_admission_and_clears_the_notice`, `ag_rollback_accepts_input_until_the_private_daemon_is_idle` |
| [Client notifications](../codex-rs/tui/src/app/tests/backend_event_tests.rs) | `ag_update_notice_tracks_daemon_events`, `ag_thread_update_locks_only_the_affected_chat_and_preserves_its_draft`, `ag_update_blocks_navigation_and_preserves_the_draft`, `ag_handoff_keeps_the_live_editor_and_ignores_the_source_close`, `ag_handoff_shows_the_update_notice_only_for_the_affected_writer` |
| [Reconnect policy](../codex-rs/reconnect-policy/src/tests.rs) | The tests check writer ownership, retry deadlines and server notifications. They reject stale owners and ineligible turns. |
| [Resume during an update](../codex-rs/tui/src/app/tests/disconnect_tests.rs) | `ag_resume_during_update_replays_history_and_restores_the_draft`, `ag_only_resume_update_refusals_extend_reconnect`, `ag_handoff_retries_the_previous_writer_and_preserves_an_unsent_image`, `ag_resume_retries_server_updating_without_a_prior_notice`, `ag_daemon_update_does_not_hide_an_independent_writer`, `ag_handoff_timeout_keeps_retrying_and_preserves_the_draft` |
| [Drafts and approvals during updates](../codex-rs/tui/src/chatwidget/rendering_tests.rs) | `ag_update_notice_preserves_draft_attachments_and_queued_prompts`, `ag_update_notice_allows_approval_for_running_turn` |
| [New turns during a restart](../codex-rs/app-server/src/turn_admission_tests.rs) | `ag_update_reserves_idle_server_until_restart_or_cancellation` |
| [Private server startup](../codex-rs/app-server-daemon/src/backend/pid_tests.rs) | `ag_successor_listens_on_a_private_socket_with_saved_remote_control_settings` |
| [Side chat continuation](../codex-rs/side-chat-policy/src/tests.rs) | The tests check stale requests, pending input and uncertain launch results. |
| [Continuation retries](../codex-rs/turn-recovery/src/continuation_tests.rs) | `ag_recovery_checks_latest_turn_before_submission`, `ag_recovery_rechecks_user_interruption_on_retry`, `ag_recovery_stops_retrying_after_success`, `ag_recovery_stops_after_configured_retry_delays`, `ag_question_recovery_retries_only_a_busy_turn` |
| [Turn step selection](../codex-rs/turn-stream/src/step/tests.rs) | `ag_guardian_selection_takes_precedence_over_hooks_and_steers`, `ag_input_hooks_hold_current_settings_without_retrying_sampling`, `ag_only_empty_continuations_retry_sampling_when_a_steer_arrives` |
| [Live model and mode switching](../codex-rs/provider-request/src/switching/tests.rs) | `ag_only_effective_changes_restart_sampling`, `ag_mode_switch_preserves_independent_provider_efforts` |
| [Fork source](../codex-rs/session-fork-policy/src/source/tests.rs) | The tests check which requests may copy a live chat and when a child inherits the parent model. |
| [Side chat promotion](../codex-rs/session-fork-policy/src/tests.rs) | The client checks the parent ID before it accepts or cleans up a new chat. |
| [Recovery candidates](../codex-rs/app-server-transport/src/daemon_recovery/tests.rs) | `ag_cutover_keeps_only_untransferred_threads`, `ag_invalid_optional_review_does_not_block_turn_recovery`, `ag_invalid_required_turn_rejects_snapshot` |
| [Recovery archives](../codex-rs/app-server-daemon/src/thread_recovery/tests.rs) | An explicit recovery discard keeps the original bytes of an unreadable record in an archive. |
| [Gateway announcement dismissals](../codex-rs/app-server/src/request_processors/account_processor/organization_messages/tests.rs) | An invalid entry does not clear other saved dismissals. An entirely unreadable file stays on disk. |
| [Active tools and agents](../codex-rs/core/src/agent/control/runtime_tests.rs) | `ag_update_declines_incomplete_history_without_closing_admission`, `ag_update_refuses_live_children_and_fences_new_starts`, `ag_idle_update_waits_for_the_result_receipt` |
| [Pending agent messages](../codex-rs/core/src/session/input_queue/tests/fork.rs) | `ag_idle_update_keeps_mixed_mail_for_the_next_turn` |
| [Server notifications](../codex-rs/app-server/src/outgoing_message/tests/fork.rs) | `ag_managed_server_announces_thread_owner_and_suppresses_retirement_close` |
| [Queued follow-ups and steering](../codex-rs/tui/src/app/tests/turn_submission.rs) | `ag_handoff_transfers_tab_once_and_restores_a_late_steer`, `ag_turn_start_update_refusal_locks_the_right_editor_and_restores_the_draft`, `ag_handoff_idle_enter_starts_once` |
| [Receipt decisions](../codex-rs/update-receipts/src/tests.rs) | The tests cover ambiguous history, partial confirmations and the interrupted turn ID on a recovery request. |
| [Delivery checks](../codex-rs/tui/src/app_server_session/update_receipts_tests.rs) | `ag_local_update_scans_queue_and_settled_turns_by_id`, `ag_local_update_does_not_steer_an_unrelated_turn`, `ag_local_update_start_requires_idle_and_complete_history` |
| [Shell replies](../codex-rs/core/tests/suite/user_shell_reply.rs) | The tests cover automatic replies, empty output, failure, cancellation and duplicate results. |
| [Queued input](../codex-rs/input-dispatch/src/waiting/tests.rs) | The tests cover withdrawal, recall and dispatch of queued shell commands. |
| [Background suggestions](../codex-rs/suggestion-policy/src/background/tests.rs) | The tests check provider selection, request identity and cached suggestions. |
| [Input dispatch](../codex-rs/input-dispatch/src/tests.rs) | The tests check which messages can transfer to a retiring server. |
| [Submission routing](../codex-rs/input-dispatch/src/submission/tests.rs) | Retries keep the original turn ID. Answers still require workspace verification. |
| [Interrupted input](../codex-rs/input-dispatch/src/recovery/tests.rs) | Only a local interruption can release queued follow-ups. Commands and pending receipts stay separate. |
| [Queue recovery](../codex-rs/tui/src/chatwidget/tests/local_update.rs) | Codex verifies delivery before retrying, preserves the original submission ID, and allows editing when it cannot confirm delivery. |
| [Pane policy](../codex-rs/pane-policy/src/tests.rs) | The tests check shortcuts during editing and search text after a menu refresh. |
| [Queue shortcuts](../codex-rs/tui/src/chatwidget/tests/queue_keys.rs) | `ag_up_takes_back_waiting_messages_without_stopping_the_turn`, `ag_steers_stay_listed_unless_the_server_returns_them`, `ag_up_keeps_its_normal_behavior_when_it_cannot_take_back_messages`, `ag_up_restores_a_command_and_separate_draft_as_literal_text`, `ag_up_takes_back_a_shell_command_only_when_nothing_else_waits`, `ag_esc_sends_follow_ups_in_order_and_keeps_the_draft`, `ag_ctrl_c_restores_follow_ups_without_sending_them`, `ag_send_now_combines_messages_up_to_the_first_command`, `ag_send_now_sends_only_the_draft_and_keeps_queue_order`, `ag_send_now_preserves_unread_steers_and_queued_commands`, `ag_send_now_submits_an_idle_draft`, `ag_esc_edits_only_the_last_follow_up_without_interrupting`, `ag_queue_keys_wait_for_delivery_confirmation`, `ag_enter_with_a_draft_keeps_queued_follow_ups_separate`, `ag_empty_enter_retries_pending_steers_before_queued_messages`, `ag_acknowledged_steer_does_not_send_follow_ups_after_interrupt`, `ag_repeated_empty_enter_does_not_interrupt`, `ag_enter_steers_unsent_recovered_messages`, `ag_empty_enter_steers_text_and_image_in_order`, `ag_explicit_send_drains_an_idle_recovered_queue` |
| [Shell commands during a turn](../codex-rs/tui/src/chatwidget/tests/ag_auxiliary_shell.rs) | `ag_enter_steers_during_an_auxiliary_shell_command_after_replay` |
| [Queue shortcuts and transcript navigation](../codex-rs/tui/src/app/tests/queue_keys.rs) | `ag_queue_shortcuts_target_the_active_turn_after_resume`, `ag_empty_composer_handles_queue_keys_before_transcript_navigation` |
| [Taking back a steer](../codex-rs/app-server/tests/suite/v2/turn_steer_withdraw.rs) | `ag_withdrawn_steer_never_reaches_the_model` |
| [Temporary follow-ups](../codex-rs/tui/src/chatwidget/tests/composer_submission.rs) | `ag_live_temporary_follow_up_waits_in_the_terminal` |
| [Steering with attachments](../codex-rs/tui/src/chatwidget/image_submission/fork_tests.rs) | `ag_handoff_preserves_a_late_image_steer`, `ag_handoff_preserves_image_steer_after_server_replacement` |
| [Status menu](../codex-rs/tui/src/chatwidget/tests/status_command_tests.rs) | `ag_status_labels_the_side_chat_id_on_the_session_tab`, `ag_status_shows_the_server_running_this_conversation`, `ag_status_uses_rendered_usage_link_and_scrolls_wrapped_rows` |
| [Status clicks and text selection](../codex-rs/tui/src/app/owned_transcript_tests.rs) | `ag_status_clicks_switch_tabs_and_copy_fields_while_drags_select_text` |
| [Tool availability](../codex-rs/tool-policy/src/tests.rs) | The tests check which tools, model overrides and question modes each session can use. |
| [Delegation tools](../codex-rs/core/src/tools/spec_plan/delegation/tests.rs) | `ag_delegation_limits_the_registry_even_with_code_mode` |
| [Agent team preferences](../codex-rs/config/src/config_toml/delegation/tests.rs) | `ag_legacy_pair_preserves_chat_key_and_effort`, `ag_team_preferences_survive_reordering_and_explicit_overrides`, `ag_invalid_team_never_silently_replaces_a_missing_preference` |
| [Delegation picker](../codex-rs/tui/src/chatwidget/tests/coordination.rs) | `ag_shift_tab_skips_delegation_without_a_team_and_preserves_the_draft`, `ag_shift_tab_cycles_through_delegation_when_a_team_is_available`, `ag_plan_tool_changes_wait_for_implementation`, `ag_delegation_checkboxes_toggle_each_tool_independently` |
| [Delegation commands](../codex-rs/tui/src/chatwidget/tests/delegation_entry.rs) | `ag_delegation_command_opens_chat_panel`, `ag_preferred_startup_delegation_skips_an_empty_team_list`, `ag_delegation_footer_displays_the_active_team_without_the_coordination_level` |
| [Picker controls](../codex-rs/tui/src/bottom_pane/list_selection_view/ag_picker_tests.rs) | `ag_delegation_actions_share_a_row_and_select_independently`, `ag_back_uses_an_unnumbered_row_with_a_blank_line_above_it`, `ag_delegation_picker_preserves_roles_in_light_dark_and_ansi_palettes` |
| [Team editor](../codex-rs/tui/src/app/fork_settings/delegation/editor/tests.rs) | `ag_manual_team_can_choose_a_coordinator_and_clear_its_name`, `ag_subagent_edits_and_undo_remain_in_the_draft_until_save_team` |
| [Delegation settings](../codex-rs/tui/src/app/fork_settings/delegation/tests.rs) | `ag_delegation_entry_routes_share_the_panel_and_restore_their_parent`, `ag_config_activation_and_active_team_switch_preserve_the_draft`, `ag_team_validation_uses_the_server_catalog_for_a_local_daemon`, `ag_agent_teams_save_and_replace_referenced_global_default`, `ag_manage_teams_shows_each_team_with_its_default_and_models`, `ag_empty_team_menu_explains_when_the_first_team_becomes_default`, `ag_plan_delegation_waits_for_an_explicit_level` |
| [Guided setup](../codex-rs/settings/src/subagent/setup/tests.rs) | `ag_team_setup_skips_supplied_preferences_and_returns_to_the_last_question` |
| [Team recommendations](../codex-rs/settings/src/subagent/recommendation_tests.rs) | `ag_recommendation_uses_catalog_providers_and_assigns_distinct_draft_ids`, `ag_recommendation_rejects_unavailable_models_unsupported_effort_and_empty_teams`, `ag_prefill_preserves_unanswered_setup_questions`, `ag_revision_prompt_includes_current_choices_without_saved_ids` |
| [Team setup cancellation](../codex-rs/tui/src/app/fork_settings/delegation/ag_inference_tests.rs) | `ag_team_setup_cancels_and_unsubscribes_an_isolated_thread_before_starting_a_turn` |
| [Team setup defaults](../codex-rs/tui/src/app/fork_settings/delegation/after_setup/tests.rs) | `ag_team_setup_access_returns_to_levels_and_can_keep_global_setting`, `ag_team_setup_saves_access_without_enabling_the_team_in_the_current_chat` |
| [Team menus](../codex-rs/settings/src/subagent/tests.rs) | `ag_team_picker_lists_every_member_and_uses_provider_display_names`, `ag_plan_requires_a_team_and_preserves_custom_tools_until_the_level_changes`, `ag_provider_overrides_identify_the_inherited_team`, `ag_empty_team_preferences_open_the_editor_with_their_own_return_destination`, `ag_team_edits_preserve_permissions_and_the_original_chat`, `ag_deleting_a_team_uses_saved_names_and_clears_only_its_overrides` |
| [Team name entry](../codex-rs/tui/src/bottom_pane/custom_prompt_view_tests.rs) | `ag_prompt_back_cancels_without_submitting_the_draft` |
| [Team model picker](../codex-rs/tui/src/chatwidget/tests/team_model_picker.rs) | `ag_team_model_search_accepts_the_current_model_without_changing_effort`, `ag_team_picker_back_or_escape_cancels_and_provider_default_leaves_effort_unset` |
| [Team member selection](../codex-rs/core/tests/suite/agent_teams.rs) | `ag_team_members_configure_children_and_nested_spawns`, `ag_team_config_reload_preserves_selection_until_a_team_switch` |
| [Startup mode selection](../codex-rs/tui/src/chatwidget/tests/startup_submission_tests.rs) | `ag_startup_shift_tab_applies_to_first_turn_in_restored_mode`, `ag_failed_live_startup_switch_keeps_cli_prompt_and_pending_draft` |
| [Live mode changes](../codex-rs/app-server/tests/suite/v2/turn_settings_update.rs) | `ag_switch_mode_changes_next_request_and_follow_up` checks that `turn/mode/switch` updates the active turn and later requests in the same chat. |
| [Agent requests to resume planning](../codex-rs/core/src/tools/handlers/enter_plan_mode_tests.rs) | `ag_enter_plan_mode_requires_a_choice_only_after_operator_exit` |
| [Inline reasoning](../codex-rs/tui/src/chatwidget/tests/inline_reasoning_tests.rs) | The tests check streaming, elapsed time, replay, and hidden summaries. They also verify that Codex keeps the summary when the server rejects a follow-up from `/plan`. |
| [Reasoning between tool calls](../codex-rs/tui/src/transcript_view/inline_reasoning_tests.rs) | The tests cover all five display modes, including how the latest thought stays open across tool calls and turns. They also check grouping, total duration, indentation after wrapping, clicks, selection, and Find. |
| [Overlapping reasoning](../codex-rs/tui/src/app/tests/reasoning_order_tests.rs) | The tests check summary order during messages and plans. They also verify how full-screen chat and native scrollback display interrupted thoughts after a follow-up. |
| [Reasoning status](../codex-rs/tui/src/chatwidget/tests/reasoning_status_modes.rs) | The test checks all four status options, reconnects, and the interrupt shortcut. |
| [Answers above proposed plans](../codex-rs/tui/src/transcript_view_tests.rs) | `ag_collapsed_plan_keeps_the_answer_above_it` |
| [Background terminals](../codex-rs/tui/src/chatwidget/tests/background_terminals.rs) | The test checks the count across turns, interruptions, restored terminals, and command exits. |
| [Command associations](../codex-rs/command-results/src/group/tests.rs) | The tests check failed commands, worktree associations and separate review rows. |
| [Transcript controls](../codex-rs/transcript-format/src/disclosure/tests.rs) | The tests check link priority and navigation between groups and individual tools. |
| [Ripgrep headings](../codex-rs/command-results/src/activity/ripgrep/tests.rs) | Tests cover search modes, paths, filters, literal patterns, alternatives and ambiguous arguments. |
| [Tool summaries](../codex-rs/tui/src/transcript_view/outcome_tests.rs) | Tests cover inline results, review links at different widths, Make targets, directory labels, tool counts, turn collapse, and replay. |
| [Command groups](../codex-rs/tui/src/transcript_view/outcome_tests/ordered.rs) | Tests check command order, failure totals, counter growth, rapid updates and the position of earlier text. |
| [Mixed command results](../codex-rs/tui/src/transcript_view/outcome_tests/mixed.rs) | Tests check action labels, failure colors, row alignment after a failure, resizing and access to commands and errors. |
| [Command targets](../codex-rs/tui/src/transcript_view/outcome_tests/context.rs) | Tests check priority after a group finishes, shared targets, link destinations before and after resizing, expanded command order, list shortening, duplicate filenames, repetition counts, relative directories, clock formats and Git revisions. |
| [Group replay](../codex-rs/tui/src/transcript_view/turn_details/brief/replay.rs) | The optional local replay measures row height, width, abbreviated targets and counter changes at three terminal widths. It compares how often headings show merges and other changes before and after the group finishes. |
| [Command results](../codex-rs/tui/src/transcript_view/command_results/tests.rs) | Tests cover Git operations, stack submissions, review changes, checks, workflow runs, builds, test counts, infrastructure changes, and partial failures. |
| [Command reports](../codex-rs/command-results/src/activity/reports.rs) | Tests check tool-specific diagnostics, test counts and stack overflows. |
| [Runtime errors](../codex-rs/command-results/src/activity/reports/runtime.rs) | Tests cover process failures, missing packages, workspace dependency errors and incomplete startup reports. |
| [Shell syntax](../codex-rs/command-results/src/activity/shell.rs) | Tests check redirection, filtering, nested commands and sensitive arguments. |
| [Saved command comparison](../codex-rs/tui/src/transcript_view/command_results/tests/replay.rs) | The optional local test compares headings by call identity and times parsing and heading rendering separately. |
| [Command details](../codex-rs/tui/src/transcript_view/outcome_tests/activity.rs) | Tests check worktree paths, separate command and output controls, and repeated confirmations. |
| [GitHub push links](../codex-rs/push-links/src/tests.rs) | Tests cover branch matching, login selection, shared requests, rate limits and offline replay. |
| [Push lookup policy](../codex-rs/push-policy/src/tests.rs) | An in-memory cache and a test clock check when a branch match expires and when GitHub requests can resume. |
| [Expanded activity details](../codex-rs/tui/src/transcript_view/detail_tests.rs) | The tests collapse results with the header offscreen and check command grouping, text selection, links, search highlights, diff colors, and image placement after scrolling. |
| [Thread messages](../codex-rs/tui/src/history_cell/thread_message.rs) | Tests check renamed chats, missing titles, sender relationships, bright headings, hidden message bodies, and independent expansion. They also check dimmed quotes, wrapping, and copying without the vertical bar. |
| [Side chat continuation](../codex-rs/tui/src/app/tests/side_chat_policy_tests.rs) | Tests check that canceling the wait removes the notice and preserves queued input. |
| [Tool output](../codex-rs/tui/src/transcript_view/tool_output_tests.rs) | The tests check that one blank row separates a prompt or manual interruption from a tool group as it finishes and expands. They also open results and inputs independently, check controls for concurrent calls, and copy JSON after resizing the terminal. They check subagent assignments, messages, results, wait durations, and wait targets. |
| [JSON in tool results](../codex-rs/tui/src/history_cell/mcp_details_tests.rs) | The tests check highlighting, nested JSON, links, and duplicate results. They verify that incomplete and oversized records remain readable. |
| [Patch output](../codex-rs/tui/src/chatwidget/tests/patch_output_tests.rs) | The tests check that a completed edit updates its original diff and a failed edit shows its diagnostic. |
| [Tool image previews](../codex-rs/tui/src/transcript_view/image_requests/source_tests.rs) | The test checks that valid images stay with their call when a tool also returns invalid image data. |
| [Blocked hook reports](../codex-rs/tui/src/transcript_view/blocked_hook_tests.rs) | `ag_blocked_hook_collapses_to_one_red_row_and_expands_in_place`, `ag_only_blocked_hooks_collapse_on_replay` |
| [Executable version and app-server startup](../codex-rs/cli/tests/app_server.rs) | `ag_updater_reads_the_cli_version_from_the_executable`, `ag_cli_and_startup_oauth_report_the_executable_version` |
| [Fork revision ordering](../codex-rs/build-info/src/version/tests.rs) | `ag_fork_revisions_order_numerically_within_each_release` |

The [enterprise login tests](../codex-rs/app-server/tests/suite/v2/account_enterprise_tests.rs) check that file mode on macOS skips both MCP Keychain services during status checks, sign-in and account logout.

The [CLI integration tests](../codex-rs/cli/tests/daemon_startup.rs) `terminal_resume_reports_codex_by_name_and_clears_on_quit` and `terminal_resume_reports_full_access_without_a_known_terminal_brand` verify the authenticated command and its removal on quit.

The [compaction integration tests](../codex-rs/core/tests/suite/compact_resume_fork.rs) check that local and remote summarizers receive only older history. They verify that the next request includes the recent exchange once and that forks and resumed chats preserve it. The [app server tests](../codex-rs/app-server/tests/suite/v2/compaction.rs) check that a one-time override preserves the latest reply and that the server rejects invalid percentages before starting compaction.

The [model instruction test](../codex-rs/core/tests/suite/base_instructions.rs) `ag_blocking_questions_replace_only_model_guidance` checks that Codex replaces asynchronous question instructions and preserves unrelated guidance.

The [app server integration test](../codex-rs/app-server/tests/suite/v2/request_user_input.rs) checks that waiting questions pause the turn and both background modes allow work to finish before an answer arrives.

[Run the package tests](tests/README.md) on an Apple silicon Mac to measure daemon exit time across two upgrades. The tests check shell and remote commands, side conversations, saved Code Mode values, approval replies and partial answers. The messaging test checks that a new main chat receives one approved message from the original side chat after each restart.

The [daemon recovery tests](../codex-rs/app-server/tests/suite/v2/daemon_handoff.rs) verify that a reconnect hint alone cannot authorize history-based turn recovery without a verified daemon update journal.

The [daemon recovery tests](../codex-rs/app-server/tests/suite/v2/daemon_update_recovery.rs) check that the replacement server asks the model to continue quietly and seek approval before a risky retry.

The [sampling integration tests](../codex-rs/app-server/tests/suite/v2/thread_sample.rs) check that a third-party suggestion uses Low while the title and the next reply retain the chat’s effort.

The [Core item integration tests](../codex-rs/core/tests/suite/items.rs) verify that a third-party provider can complete a reasoning summary without streaming it first. Codex ignores repeated text and completions for earlier items.

The [Core integration tests](../codex-rs/core/tests/suite/abort_tasks.rs) cover turn recovery and unread subagent results.

- `ag_update_waits_for_question_and_recovers_its_result_once` checks that a legacy server waits for the answer before transferring the turn.
- `ag_live_decision_after_two_updates` checks that the third server continues the original tool call with one answer.
- `ag_idle_update_preserves_late_child_error` checks that the next turn reads the error once and that a failed write prevents transfer.
- `ag_idle_update_saves_grandchild_result` checks that Codex saves the result whether the parent remains in memory or Codex has already unloaded it.
- `ag_live_update_retries_the_same_tree` checks the original turn IDs, nested agents, unread reports and retries in saved and temporary chats.
- `ag_live_update_resumes_original_environment` checks cancellation, retry and restoration of the turn’s shell environment.
- `ag_live_update_restores_legacy_child` checks that a legacy subagent resumes under its original parent.
