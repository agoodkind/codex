//! [ag] Share one buffer budget across all chats and the local replay channel.
use super::ConnectionId;
use super::JSONRPCMessage;
use codex_app_server_transport::TransportEvent;
use std::io;
use std::sync::Arc;
use tokio::sync::OwnedSemaphorePermit;
use tokio::sync::Semaphore;

pub(crate) const MAX_REQUESTS: usize = codex_app_server_transport::CHANNEL_CAPACITY;
const MAX_BYTES: usize = 16 * 1024 * 1024;

pub(super) struct Budget {
    count: Arc<Semaphore>,
    bytes: Arc<Semaphore>,
}

impl Default for Budget {
    fn default() -> Self {
        Self::new(MAX_REQUESTS, MAX_BYTES)
    }
}

impl Budget {
    pub(super) fn new(count: usize, bytes: usize) -> Self {
        Self {
            count: Arc::new(Semaphore::new(count)),
            bytes: Arc::new(Semaphore::new(bytes)),
        }
    }

    pub(super) fn reserve(
        &self,
        client: ConnectionId,
        message: &JSONRPCMessage,
    ) -> Option<Buffered> {
        let count = self.count.clone().try_acquire_owned().ok()?;
        let mut payload = Payload {
            remaining: self.bytes.available_permits(),
            data: Vec::new(),
        };
        serde_json::to_writer(&mut payload, message).ok()?;
        let bytes = self
            .bytes
            .clone()
            .try_acquire_many_owned(payload.data.len().try_into().ok()?)
            .ok()?;
        Some(Buffered {
            client,
            payload: payload.data.into_boxed_slice(),
            _count: count,
            _bytes: bytes,
        })
    }
}

// Stop encoding as soon as the request exceeds the remaining capacity.
struct Payload {
    remaining: usize,
    data: Vec<u8>,
}

impl io::Write for Payload {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.remaining = self
            .remaining
            .checked_sub(buf.len())
            .ok_or_else(|| io::Error::other("Handoff buffer full"))?;
        self.data.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) struct Buffered {
    pub(super) client: ConnectionId,
    payload: Box<[u8]>,
    _count: OwnedSemaphorePermit,
    _bytes: OwnedSemaphorePermit,
}

impl Buffered {
    pub(super) fn message(&self) -> JSONRPCMessage {
        serde_json::from_slice(&self.payload)
            .expect("the handoff buffer contains only serialized JSON-RPC messages")
    }

    pub(crate) fn into_event(self) -> TransportEvent {
        TransportEvent::IncomingMessage {
            connection_id: self.client,
            message: self.message(),
        }
    }
}
