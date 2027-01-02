//! [ag] Adapt fork settings and menu actions to the terminal UI.
use super::ConfigEditor;
use super::ConfigPanelStatus;
use super::ConfigSection;
use super::ConfigSetting;
use crate::app_event::AppEvent;
use crate::bottom_pane::SelectionItem;
use crate::bottom_pane::SelectionViewParams;
use crate::bottom_pane::popup_consts::standard_popup_hint_line;
use crate::chatwidget::ChatWidget;
use crate::local_settings::LocalSettings;
use codex_config::config_toml::ModelPickerPreference;
use codex_config::types::Tui;
use codex_protocol::openai_models::ReasoningEffort;
pub(crate) use codex_settings::Event;
use codex_settings::Menu;
pub(crate) use codex_settings::Page;
use codex_settings::Section;
use codex_settings::Status;

pub(super) trait PanelPage {
    fn row(self, tui: &Tui, status: &ConfigPanelStatus) -> ConfigSetting;
    fn value(self, tui: &Tui, status: &ConfigPanelStatus) -> String;
}

impl PanelPage for Page {
    fn row(self, tui: &Tui, status: &ConfigPanelStatus) -> ConfigSetting {
        let (section, description, keywords) = self.metadata();
        ConfigSetting {
            section: match section {
                Section::Appearance => ConfigSection::Appearance,
                Section::Input => ConfigSection::Input,
                Section::Models => ConfigSection::Models,
                Section::Sessions => ConfigSection::Sessions,
                Section::Access => ConfigSection::Access,
            },
            label: self.label(),
            description,
            keywords,
            value: ConfigEditor::Fork(self).value(tui, status),
        }
    }

    fn value(self, tui: &Tui, status: &ConfigPanelStatus) -> String {
        self.display_value(
            tui,
            Status {
                question_mode: status.question_mode,
                keep_recent_percent: status.keep_recent_percent,
                team_count: status.team_count,
            },
        )
    }
}

pub(crate) fn view(menu: Menu) -> SelectionViewParams {
    SelectionViewParams {
        fork_style: true,
        view_id: Some(menu.view_id),
        title: Some(menu.title),
        footer_note: menu.note.map(Into::into),
        footer_hint: Some(standard_popup_hint_line()),
        initial_selected_idx: menu.initial_selected_idx,
        items: menu
            .items
            .into_iter()
            .map(|item| {
                use codex_settings::subagent::Action;

                let event = item.event;
                let (starts_group, secondary_action) = match &event {
                    Event::Delegation(action) => match action.as_ref() {
                        Action::Save(_) | Action::PanelActivate => (true, Some("Exit")),
                        Action::SaveCoordinator(_)
                        | Action::SaveMember(_)
                        | Action::PanelExit
                        | Action::LaunchPlan(..) => (true, Some("Back")),
                        Action::AddMember(_)
                        | Action::RemoveMember(_)
                        | Action::ConfirmDelete(_) => (true, None),
                        _ => (false, None),
                    },
                    _ => (false, None),
                };
                let starts_group = starts_group || item.section.is_some();
                let (value, description) = match (&event, item.value) {
                    (Event::Open(_), None) => (item.description, None),
                    (_, value) => (value, item.description),
                };
                SelectionItem {
                    name: item.name,
                    delegation_group: (starts_group || !item.details.is_empty()).then(|| {
                        Box::new(crate::bottom_pane::DelegationGroup {
                            starts_group,
                            secondary_action,
                            section: item.section,
                            details: item.details,
                        })
                    }),
                    category_tag: value
                        .or_else(|| item.disabled_reason.as_ref().map(|_| "(disabled)".into())),
                    is_disabled: item.disabled_reason.is_some(),
                    description: item.disabled_reason.or(description),
                    search_value: item.search_value,
                    is_current: item.is_current,
                    dismiss_on_select: item.dismiss_on_select,
                    dismiss_parent_on_child_accept: item.dismiss_parent_on_child_accept,
                    actions: vec![Box::new(move |tx| {
                        tx.send(AppEvent::ForkSetting(event.clone()))
                    })],
                    ..Default::default()
                }
            })
            .collect(),
        allow_input_when_disconnected: true,
        is_searchable: menu.is_searchable,
        subtitle: menu.subtitle,
        on_cancel: menu
            .on_cancel
            .map(|event| -> crate::bottom_pane::SelectionAction {
                Box::new(move |tx| tx.send(AppEvent::ForkSetting(event.clone())))
            }),
        ..SelectionViewParams::picker()
    }
}

pub(crate) fn delegation_view(mut menu: Menu) -> SelectionViewParams {
    if let Some(note) = menu.note.take() {
        menu.subtitle = Some(match menu.subtitle.take() {
            Some(text) if !text.contains(&note) => format!("{text} {note}"),
            Some(text) => text,
            None => note,
        });
    }
    let columns = menu.columns;
    let mut params = view(menu);
    params.description_layout = crate::bottom_pane::SelectionDescriptionLayout::Columns;
    if params
        .subtitle
        .as_deref()
        .is_some_and(|text| text.contains('\n'))
    {
        use ratatui::style::Stylize;
        use ratatui::text::Line;
        use ratatui::widgets::Paragraph;
        use ratatui::widgets::Wrap;

        let mut lines = Vec::new();
        if let Some(title) = params.title.take() {
            lines.push(Line::from(title.bold()));
        }
        if let Some(subtitle) = params.subtitle.take() {
            let style = crate::style::secondary_text_style();
            lines.extend(
                subtitle
                    .lines()
                    .map(|line| Line::styled(line.to_owned(), style)),
            );
        }
        params.header = Box::new(Paragraph::new(lines).wrap(Wrap { trim: false }));
    }
    let mut groups = Vec::new();
    for item in params.items {
        if groups.is_empty()
            || item
                .delegation_group
                .as_ref()
                .is_some_and(|group| group.starts_group)
        {
            groups.push(Vec::new());
        }
        groups.last_mut().expect("picker group").push(item);
    }
    params.items = SelectionItem::grouped(groups);
    if let [.., action, back] = params.items.as_mut_slice()
        && back.name == "Back"
        && action
            .delegation_group
            .as_ref()
            .is_some_and(|group| group.secondary_action.is_some())
    {
        params.items.pop();
    } else if let Some(last) = params.items.last_mut().filter(|item| item.name == "Back") {
        last.cancel_on_select = true;
    }
    crate::bottom_pane::delegation_columns(params, columns)
}

pub(crate) fn menu(page: Page, settings: &LocalSettings) -> SelectionViewParams {
    view(codex_settings::menu(
        page,
        &settings.tui,
        settings.question_mode,
        settings.keep_recent_percent,
    ))
}

pub(crate) fn picker_efforts(
    settings: &LocalSettings,
    provider: String,
    model: String,
    efforts: Vec<ReasoningEffort>,
) -> SelectionViewParams {
    view(codex_settings::picker_efforts(
        &settings.provider_reasoning,
        ChatWidget::reasoning_effort_label,
        provider,
        model,
        efforts,
    ))
}

pub(crate) fn picker_plan_efforts(
    settings: &LocalSettings,
    provider: String,
    preference: ModelPickerPreference,
    efforts: Vec<ReasoningEffort>,
) -> SelectionViewParams {
    view(codex_settings::picker_plan_efforts(
        &settings.provider_reasoning,
        ChatWidget::reasoning_effort_label,
        provider,
        preference,
        efforts,
    ))
}
