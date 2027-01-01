use codex_protocol::num_format::format_with_separators;
use codex_protocol::protocol::ModelTokenUsage;

pub fn provider_rows<'a>(
    foreground: &'a [ModelTokenUsage],
    background: impl IntoIterator<Item = (&'static str, &'a [ModelTokenUsage])>,
    provider: Option<&str>,
) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    let number = |v: Option<i64>| {
        v.map(format_with_separators)
            .unwrap_or_else(|| "unknown".into())
    };
    for (task, usage) in std::iter::once(("Chat", foreground)).chain(background) {
        for u in usage {
            if provider.is_some_and(|id| id != u.provider) {
                continue;
            }
            let rate = u
                .cached_input_tokens
                .filter(|_| u.input_tokens > 0)
                .map(|cached| format!("{:.1}%", 100.0 * cached as f64 / u.input_tokens as f64))
                .unwrap_or_else(|| "unknown".into());
            rows.push((task, format!("{} · {}", u.provider, u.model)));
            rows.push((
                "Tokens",
                format!(
                    "{} input · {} output · {} total",
                    number(Some(u.input_tokens)),
                    number(Some(u.output_tokens)),
                    number(Some(u.total_tokens))
                ),
            ));
            rows.push((
                "Cache",
                format!(
                    "{} read · {} written · {} hit",
                    number(u.cached_input_tokens),
                    number(u.cache_write_input_tokens),
                    rate
                ),
            ));
            rows.push(("Reasoning", number(u.reasoning_output_tokens)));
        }
    }
    rows
}
