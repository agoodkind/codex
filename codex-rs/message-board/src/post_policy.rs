use crate::PostRequest;
use crate::api::PostBehavior;
use codex_protocol::ThreadId;
use codex_protocol::error::CodexErr;
use codex_protocol::error::Result;

pub(crate) fn validate(request: &PostRequest) -> Result<()> {
    if request.text.is_empty()
        || request.text.len() > 64 * 1024
        || request.request_id.is_empty()
        || request.request_id.len() > 512
        || request.agents_to_notify.len() > 256
    {
        return Err(invalid(
            "post text, request ID or recipient count exceeds the board limits",
        ));
    }
    Ok(())
}

pub(crate) fn same_request(equal: bool) -> Result<()> {
    if !equal {
        return Err(invalid("request ID was already used for a different post"));
    }
    Ok(())
}

fn invalid(message: &str) -> CodexErr {
    CodexErr::InvalidRequest(message.to_owned())
}

pub(crate) fn storage_identity(
    caller: ThreadId,
    request: &PostRequest,
    behavior: PostBehavior,
) -> serde_json::Result<(String, String)> {
    // Keep existing post fingerprints compatible with persisted retries.
    let payload = match behavior {
        PostBehavior::Discussion => serde_json::to_string(request),
        PostBehavior::SilentAppend => serde_json::to_string(&("append", request)),
    }?;
    Ok((format!("{caller}:{}", request.request_id), payload))
}
