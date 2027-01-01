use super::QueuedSerializedRequest;
use super::RequestSerializationAccess;
use std::collections::VecDeque;

pub(super) fn take_ready(
    queued: &mut VecDeque<QueuedSerializedRequest>,
) -> Option<Vec<QueuedSerializedRequest>> {
    let first = queued.pop_front()?;
    let shared = first.access == RequestSerializationAccess::SharedRead;
    let mut requests = vec![first];
    if shared {
        take_shared_reads(queued, &mut requests);
    }
    Some(requests)
}

pub(super) fn take_shared_reads(
    queued: &mut VecDeque<QueuedSerializedRequest>,
    ready: &mut Vec<QueuedSerializedRequest>,
) {
    while let Some(request) =
        queued.pop_front_if(|request| request.access == RequestSerializationAccess::SharedRead)
    {
        ready.push(request);
    }
}
