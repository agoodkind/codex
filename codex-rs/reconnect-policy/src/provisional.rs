/// A channel can change owners while an attachment waits for its reply.
pub struct Channel {
    pub compatible_owner: bool,
    pub original_store: bool,
    pub active: bool,
    pub live: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Cleanup {
    pub discard_buffer: bool,
    pub unsubscribe: bool,
}

pub fn cleanup(
    channel: Option<Channel>,
    owned: bool,
    created: bool,
    side_thread: bool,
    subscribed: bool,
    dispatched: bool,
) -> Cleanup {
    let claimed = channel.is_some_and(|channel| {
        channel.compatible_owner
            && (!channel.original_store
                || channel.active
                || (channel.live && (!created || side_thread)))
    });
    Cleanup {
        discard_buffer: owned && created && !claimed && !side_thread,
        unsubscribe: subscribed && !claimed && !dispatched,
    }
}

pub fn can_reuse(idle: bool, unsubscribing: bool) -> bool {
    idle && !unsubscribing
}

pub fn untouched_page(empty: bool, more: bool) -> bool {
    empty && !more
}

pub fn replaced_blank<Id>(
    source: Option<Id>,
    environment_change: bool,
    queued: bool,
    destination_active: bool,
    still_blank: impl FnOnce(&Id) -> bool,
) -> Option<Id> {
    source.filter(|id| !environment_change && !queued && destination_active && still_blank(id))
}
