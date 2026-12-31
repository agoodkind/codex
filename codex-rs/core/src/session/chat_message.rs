//! [ag] Announce accepted messages before the next model request.
use super::Session;
use super::TurnInput;
use codex_protocol::items::FunctionCallOutputItem;
use codex_protocol::items::FunctionCallOutputKind;
use codex_protocol::items::TurnItem;
use codex_protocol::models::ResponseItem;
use codex_protocol::protocol::Event;
use codex_protocol::protocol::EventMsg;
use codex_protocol::protocol::ItemStartedEvent;

pub(super) fn announced(item: &TurnItem) -> bool {
    matches!(item, TurnItem::FunctionCallOutput(output)
        if output.is_steer && output.kind == Some(FunctionCallOutputKind::Delegation)
        && output.name == "send_message_to_thread"
        && matches!(output.namespace.as_deref(), Some("codex_threads" | "codex_tui" | "codex_app")))
}

pub(super) fn announce(session: &Session, turn: &str, input: &TurnInput) {
    let TurnInput::FunctionCallOutput {
        item,
        kind: Some(FunctionCallOutputKind::Delegation),
        is_steer: true,
    } = input
    else {
        return;
    };
    let ResponseItem::FunctionCallOutput {
        id: Some(id),
        name: Some(name),
        namespace,
        output,
        ..
    } = &item.item
    else {
        return;
    };
    let item = TurnItem::FunctionCallOutput(FunctionCallOutputItem {
        id: id.to_string(),
        name: name.clone(),
        namespace: namespace.clone(),
        kind: Some(FunctionCallOutputKind::Delegation),
        is_steer: true,
        output: output.body.clone(),
    });
    if !announced(&item) {
        return;
    }
    // The turn lock orders notices with admission. Recording still publishes completion.
    let event = Event {
        id: turn.to_owned(),
        msg: EventMsg::ItemStarted(ItemStartedEvent {
            thread_id: session.thread_id,
            turn_id: turn.to_owned(),
            item,
            started_at_ms: crate::turn_timing::now_unix_timestamp_ms(),
        }),
    };
    if session.get_tx_event().try_send(event).is_err() {
        tracing::warn!("The chat event receiver closed before the message notice");
    }
}
