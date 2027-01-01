use super::*;

pub enum Section {
    Appearance,
    Input,
    Models,
    Sessions,
    Access,
}

pub struct Status {
    pub question_mode: QuestionMode,
    pub keep_recent_percent: u8,
    pub pair_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Questions,
    Startup,
    AgentReactions,
    InlineReasoning,
    ReasoningStatus,
    Suggestions,
    Background,
    TitleModel,
    Compaction,
    Hooks,
    Stash,
    AcceptKey,
    SuggestionModel,
    Provider,
    SharedModel,
    ModelPicker,
    Subagent,
}

use Page::*;

impl Page {
    pub fn requires_workspace(self) -> bool {
        matches!(
            self,
            Questions
                | Compaction
                | Subagent
                | Background
                | ModelPicker
                | TitleModel
                | SuggestionModel
                | Provider
                | SharedModel
        )
    }

    pub fn input(self) -> (&'static str, &'static str) {
        match self {
            Page::Compaction => (
                "Keep recent history",
                "Enter a whole percentage from 0 to 99",
            ),
            Page::Hooks => (
                "Add an environment variable",
                "Enter a variable name, such as REX_BLOCK",
            ),
            _ => (self.label(), "Enter a model ID"),
        }
    }

    pub fn metadata(self) -> (Section, &'static str, &'static str) {
        match self {
            Questions => (
                Section::Sessions,
                "Choose when questions open and whether Codex waits for an answer",
                "picker blocking wait shortcut",
            ),
            Startup => (
                Section::Sessions,
                "Choose the starting mode for new chats",
                "preferred startup mode plan default delegation",
            ),
            AgentReactions => (
                Section::Sessions,
                "Allow the agent to react to the latest message with an emoji",
                "emoji reply tui.agent_reactions",
            ),
            InlineReasoning => (
                Section::Appearance,
                "Choose when to expand reasoning summaries in full-screen chat",
                "thinking latest thought collapsed expanded inline tui.reasoning.inline",
            ),
            ReasoningStatus => (
                Section::Appearance,
                "Choose what appears above the composer during reasoning",
                "thinking preview bottom working stop interrupt hidden tui.reasoning.status",
            ),
            Suggestions => (
                Section::Input,
                "Choose whether to suggest a message, the acceptance key, and the model",
                "automatic tab space right arrow",
            ),
            ModelPicker => (
                Section::Models,
                "Set normal and Plan mode reasoning defaults for each provider",
                "default preference provider account effort",
            ),
            Subagent => (
                Section::Models,
                "Choose model pairs and coordinator access",
                "provider subagent delegation model pairs",
            ),
            Background => (
                Section::Models,
                "Choose the shared provider and model for suggestions and chat titles",
                "provider default",
            ),
            TitleModel => (
                Section::Models,
                "Choose a model for chat titles and /rename",
                "thread name",
            ),
            Compaction => (
                Section::Sessions,
                "Keep a percentage of recent history unchanged",
                "compact context percent tokens",
            ),
            Hooks => (
                Section::Access,
                "Choose which environment variables local prompt hooks can read",
                "terminal environment variables",
            ),
            Stash => (
                Section::Input,
                "Change the keyboard shortcut for stashing and restoring drafts",
                "stash draft composer shortcut",
            ),
            AcceptKey | SuggestionModel | Provider | SharedModel => unreachable!("child setting"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Questions => "Questions",
            Startup => "Startup mode",
            AgentReactions => "Agent reactions",
            InlineReasoning => "Inline reasoning",
            ReasoningStatus => "Reasoning status",
            Suggestions => "Prompt suggestions",
            Background => "Background models",
            TitleModel => "Chat title model",
            Compaction => "Compaction",
            Hooks => "Prompt hooks",
            Stash => "Stash draft",
            AcceptKey => "Accept with",
            SuggestionModel => "Suggestion model",
            Provider => "Provider",
            SharedModel => "Shared model",
            ModelPicker => "Model preferences",
            Subagent => "Delegation",
        }
    }

    pub fn path(self) -> &'static str {
        match self {
            Questions => "tools.experimental_request_user_input.mode",
            Startup => "tui.startup_mode",
            AgentReactions => "tui.agent_reactions",
            InlineReasoning => "tui.reasoning.inline",
            ReasoningStatus => "tui.reasoning.status",
            Suggestions => "tui.suggestions.automatic",
            AcceptKey => "tui.suggestions.accept_key",
            SuggestionModel => "tui.suggestions.model",
            Provider => "tui.background.provider",
            SharedModel => "tui.background.model",
            TitleModel => "tui.chat_titles.model",
            Compaction => "compaction.keep_recent_percent",
            Hooks => "tui.prompt_hooks.share_env",
            ModelPicker => "model_picker",
            Subagent => "delegation",
            Stash | Background => unreachable!("navigation has no preference"),
        }
    }

    pub fn parent(self) -> Self {
        match self {
            AcceptKey | SuggestionModel => Suggestions,
            Provider | SharedModel => Background,
            _ => self,
        }
    }

    pub fn selection(self, tui: &Tui) -> Option<&str> {
        match self {
            Provider => tui.background.provider.as_deref(),
            SharedModel => tui.background.model.as_deref(),
            SuggestionModel => tui.suggestions.model.as_deref(),
            TitleModel => tui.chat_titles.model.as_deref(),
            _ => None,
        }
    }

    pub fn display_value(self, tui: &Tui, status: Status) -> String {
        match self {
            Questions => question_label(status.question_mode).into(),
            Startup => tui.startup_mode.label().into(),
            AgentReactions => if tui.agent_reactions { "On" } else { "Off" }.into(),
            InlineReasoning => inline_label(tui.reasoning.inline).into(),
            ReasoningStatus => status_label(tui.reasoning.status).into(),
            Suggestions => if tui.prompt_suggestions_enabled() {
                "On"
            } else {
                "Off"
            }
            .into(),
            Background => tui
                .background
                .provider
                .as_deref()
                .unwrap_or("Use chat provider")
                .into(),
            TitleModel => tui.title_model().unwrap_or("Automatic").into(),
            Compaction => percent_label(status.keep_recent_percent),
            Hooks => format!("{} selected", tui.prompt_hooks.share_env.len()),
            Stash => "Edit shortcut".into(),
            ModelPicker => "By provider".into(),
            Subagent => format!("{} pairs", status.pair_count),
            _ => unreachable!("child setting"),
        }
    }
}

pub(super) fn inline_label(mode: InlineReasoningMode) -> &'static str {
    match mode {
        InlineReasoningMode::Collapsed => "Collapsed by default",
        InlineReasoningMode::CollapseOnCompletion => "Expanded by default, collapse on completion",
        InlineReasoningMode::LatestExpanded => "Latest thought expanded",
        InlineReasoningMode::Expanded => "Expanded by default",
        InlineReasoningMode::AlwaysExpanded => "Always expanded",
    }
}

pub(super) fn status_label(mode: ReasoningStatusMode) -> &'static str {
    match mode {
        ReasoningStatusMode::Preview => "Live preview",
        ReasoningStatusMode::Working => "Working",
        ReasoningStatusMode::Hint => "Stop hint only",
        ReasoningStatusMode::Hidden => "Hidden",
    }
}

pub(super) fn percent_label(percent: u8) -> String {
    if percent == 0 {
        "Ordinary".into()
    } else {
        format!("Keep {percent}%")
    }
}

pub(super) fn question_label(mode: QuestionMode) -> &'static str {
    match mode {
        QuestionMode::Wait => "Open and wait",
        QuestionMode::Open => "Open and keep working",
        QuestionMode::Shortcut => "Show shortcut and keep working",
    }
}
