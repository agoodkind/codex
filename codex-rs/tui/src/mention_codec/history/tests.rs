use super::*;

#[test]
fn ag_mcp_history_preserves_distinct_bindings_after_a_multibyte_prefix() {
    let mentions = [None, Some("skill://docs/review")].map(|uri| LinkedMention {
        sigil: '$',
        mention: "docs:review".into(),
        path: codex_mcp_commands::mentions::binding("docs", "review", uri),
    });
    let draft = "λ $docs:review $docs:review";
    let ranges: Vec<_> = draft
        .match_indices("$docs:review")
        .map(|(index, name)| index..index + name.len())
        .collect();
    let elements: Vec<_> = ranges
        .iter()
        .map(|range| codex_protocol::user_input::TextElement::new(range.clone().into(), None))
        .collect();
    let saved = encode_history_mentions_at_elements(
        draft,
        &mentions,
        &elements,
        HistoryMentionMode::Standard,
    );
    let restored = decode_history_mentions_with_at_mentions(&saved, true);
    assert_eq!(restored.text, draft);
    assert_eq!(restored.mentions, mentions);
    assert_eq!(restored.linked_mention_ranges, ranges);
}
