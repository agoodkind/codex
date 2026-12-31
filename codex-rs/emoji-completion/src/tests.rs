use super::*;

#[test]
fn ag_emoji_token_uses_byte_offsets_and_respects_protected_elements() {
    let text = "猫 :+1";
    assert_eq!(token(text, |_| false), Some((4..7, "+1")));
    assert_eq!(token(text, |range| range.contains(&5)), None);
    assert_eq!(token("12:30", |_| false), None);
}

#[test]
fn ag_emoji_search_respects_the_callers_order_and_aliases() {
    let choices = [("😮", "Surprise", "astounded"), ("👍", "Approve", "yes")];
    let initial: Vec<_> = search("", &choices)
        .into_iter()
        .map(Emoji::as_str)
        .collect();
    assert_eq!(initial, ["😮", "👍"]);
    assert_eq!(
        search("astounded", &choices)
            .first()
            .map(|emoji| emoji.as_str()),
        Some("😮")
    );
}
