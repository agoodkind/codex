//! [ag] Fork additions to `outgoing_message`.

use super::*;

// [ag] The bridge attaches listeners before the successor can continue the turn.
// Only the router can announce completion of this internal resume.
pub(crate) fn is_bridge_resume(request_id: &RequestId) -> bool {
    let RequestId::String(id) = request_id else {
        return false;
    };
    let Some(raw) = id.strip_prefix("resume:") else {
        return false;
    };
    uuid::Uuid::parse_str(raw).is_ok_and(|id| {
        id.get_version_num() == 7
            && id.get_variant() == uuid::Variant::RFC4122
            && id.to_string() == raw
    })
}

impl ThreadScopedOutgoingMessageSender {
    pub(crate) async fn send_question(
        &self,
        request: ServerRequestPayload,
        id: RequestId,
    ) -> (RequestId, oneshot::Receiver<ClientRequestResult>) {
        if self.outgoing.retiring.get().is_none()
            || !matches!(
                &request,
                ServerRequestPayload::PermissionsRequestApproval(_)
                    | ServerRequestPayload::CommandExecutionRequestApproval(_)
            ) && !matches!(&request, ServerRequestPayload::ToolRequestUserInput(params)
                    if params.is_blocking && params.auto_resolution_ms.is_none())
        {
            return self.send_request(request).await;
        }
        self.outgoing
            .send_with_id(
                Some(&self.connection_ids),
                request,
                Some(self.thread_id),
                id,
            )
            .await
    }
}

impl OutgoingMessageSender {
    // [ag] The managed daemon enables these notices before accepting clients.
    pub(crate) fn set_retiring(&self, retiring: bool) {
        self.retiring
            .get_or_init(|| AtomicBool::new(retiring))
            .store(retiring, Ordering::Release);
    }

    // [ag] Delay daemon updates while the server waits for client replies.
    pub(crate) async fn has_pending_requests(&self) -> bool {
        !self.request_id_to_callback.lock().await.is_empty()
    }

    pub(crate) async fn wait_for_replies(&self) {
        self.pending_replies.wait().await;
    }
}
