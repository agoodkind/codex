use super::*;

pub fn catalog(page: Page, tui: &Tui, choices: Result<Vec<(String, String)>, String>) -> Menu {
    let current = page.selection(tui);
    let default = match page {
        Provider => "Use chat provider".to_owned(),
        SuggestionModel | TitleModel if tui.background.model.is_some() => format!(
            "Use shared model ({})",
            tui.background.model.as_deref().unwrap_or_default()
        ),
        SuggestionModel => "Use chat model".to_owned(),
        _ => "Automatic".to_owned(),
    };
    let mut items = vec![row(
        default,
        Event::Save(page, None),
        current.is_none(),
        true,
    )];
    let notice = match choices {
        Ok(choices) => {
            for (id, label) in choices {
                items.push(Choice {
                    description: (label != id).then(|| id.clone()),
                    search_value: Some(format!("{label} {id}")),
                    ..choice(page, &label, &id, Some(id.as_str()) == current)
                });
            }
            None
        }
        Err(error) => Some(error),
    };
    if page != Provider {
        items.push(row("Enter a model ID", Event::Type(page), false, true));
    }
    let mut params = view(page, items);
    params.is_searchable = true;
    params.subtitle = notice;
    params
}
