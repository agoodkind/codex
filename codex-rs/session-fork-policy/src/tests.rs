use super::*;

fn saved_child() -> ForkReply<'static> {
    ForkReply {
        id: "new",
        parent_id: Some("side"),
        user_source: true,
        ephemeral: false,
        attached: false,
    }
}

#[test]
fn ag_wrong_fork_source_prevents_cleanup_even_when_the_chat_is_temporary() {
    for (id, parent_id) in [
        ("side", Some("side")),
        ("new", None),
        ("new", Some("other")),
    ] {
        let reply = ForkReply {
            id,
            parent_id,
            ephemeral: true,
            ..saved_child()
        };
        assert_eq!(reply.promotion("side"), Promotion::WrongSource);
    }
}

#[test]
fn ag_side_chat_promotion_requires_an_independent_saved_user_chat() {
    assert_eq!(saved_child().promotion("side"), Promotion::Saved);
    for reply in [
        ForkReply {
            user_source: false,
            ..saved_child()
        },
        ForkReply {
            ephemeral: true,
            ..saved_child()
        },
        ForkReply {
            attached: true,
            ..saved_child()
        },
    ] {
        assert_eq!(reply.promotion("side"), Promotion::Unsupported);
    }
}
