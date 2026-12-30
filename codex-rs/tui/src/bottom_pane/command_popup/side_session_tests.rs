use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_session_command_matches_the_active_chat() {
    for (side_conversation_active, prefix, command, description, hidden) in [
        (
            true,
            "/cont",
            SlashCommand::Continue,
            "continue this side chat in its own saved session",
            "/fork",
        ),
        (
            false,
            "/fo",
            SlashCommand::Fork,
            "fork the current chat",
            "/continue",
        ),
    ] {
        let mut popup = CommandPopup::new(
            CommandPopupFlags {
                side_conversation_active,
                ..CommandPopupFlags::default()
            },
            Vec::new(),
        );
        popup.on_composer_text_change(prefix.into());
        assert_eq!(popup.selected_item(), Some(CommandItem::Builtin(command)));
        let rows = popup.rows_from_matches(popup.filtered());
        assert_eq!(rows[0].description.as_deref(), Some(description));

        popup.on_composer_text_change(hidden.into());
        assert!(popup.filtered_items().is_empty());
    }
}
