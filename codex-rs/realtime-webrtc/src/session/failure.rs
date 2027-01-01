use super::ConnectionError;
use anyhow::Result;

// Keep diagnostics bounded and independent of untyped native, SDP, or device error text.
pub(super) fn report_failure<T>(stage: ConnectionError, result: Result<T>) -> Result<T> {
    result.map_err(|error| {
        let kind = if error.is::<tokio::time::error::Elapsed>() {
            "timeout"
        } else if let Some(error) = error.downcast_ref::<std::io::Error>() {
            match error.kind() {
                std::io::ErrorKind::UnexpectedEof
                | std::io::ErrorKind::BrokenPipe
                | std::io::ErrorKind::ConnectionReset => "closed",
                std::io::ErrorKind::InvalidData => "protocol",
                _ => "io",
            }
        } else {
            "other"
        };
        tracing::warn!(?stage, kind, "voice session operation failed");
        let failure = error
            .downcast_ref::<ConnectionError>()
            .copied()
            .unwrap_or(stage);
        // Replace the original error instead of retaining a potentially sensitive source chain.
        anyhow::Error::new(failure)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classified_errors_discard_sensitive_sources_but_preserve_retry_classification() {
        let error = report_failure::<()>(
            ConnectionError::AudioDevices,
            Err(anyhow::anyhow!("synthetic-secret-sdp-device-path")),
        )
        .unwrap_err();
        assert_eq!(
            format!("{error:#}"),
            ConnectionError::AudioDevices.to_string()
        );
        assert!(!format!("{error:?}").contains("synthetic-secret"));
        let error = report_failure::<()>(
            ConnectionError::Transport,
            Err(ConnectionError::NegotiationTimedOut.into()),
        )
        .unwrap_err();
        assert_eq!(
            error.downcast_ref::<ConnectionError>(),
            Some(&ConnectionError::NegotiationTimedOut)
        );
    }
}
