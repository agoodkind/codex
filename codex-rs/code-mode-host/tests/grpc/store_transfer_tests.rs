//! [ag] Stored values survive a server update without host support for the transfer.

use super::*;
use pretty_assertions::assert_eq;

async fn start_session() -> Result<(HostHarness, Arc<dyn CodeModeSession>)> {
    let host = HostHarness::start("grpc://127.0.0.1:0").await?;
    let session = GrpcCodeModeSessionProvider::new(host.endpoint.clone())
        .create_session()
        .await
        .map_err(anyhow::Error::msg)?;
    Ok((host, session))
}

async fn replacement(values: Vec<u8>) -> Result<(HostHarness, Arc<dyn CodeModeSession>)> {
    let (host, session) = start_session().await?;
    assert!(session.import_store(b"invalid".to_vec()).await.is_err());
    session
        .import_store(values.clone())
        .await
        .map_err(anyhow::Error::msg)?;
    // A second import could replace values that a new cell has read.
    assert!(session.import_store(values).await.is_err());
    Ok((host, session))
}

fn output(response: RuntimeResponse) -> Result<Vec<FunctionCallOutputContentItem>> {
    match response {
        RuntimeResponse::Result {
            content_items,
            error_text: None,
            ..
        } => Ok(content_items),
        other => anyhow::bail!("unexpected response: {other:?}"),
    }
}

#[tokio::test]
async fn ag_code_mode_transfers_committed_values_across_two_updates() -> Result<()> {
    let (_first_host, first) = start_session().await?;
    let delegate = Arc::new(RecordingDelegate::default());
    let source = r#"
        store("key", {numbers: [1, null, NaN], word: "été"});
        store("$serde_json::private::Number", null);
        store("large", "x".repeat(2 * 1024 * 1024));
        try { store("key", undefined); } catch {}
        throw new Error("after store");
    "#;
    let response = execute(&first, request(source), delegate.clone()).await?;
    assert!(output(response).is_err());

    let values = first.export_store().await.map_err(anyhow::Error::msg)?;
    let (_second_host, second) = replacement(values).await?;
    // A cell ID from the first server must not match a cell on the second server.
    let stale = WaitRequest {
        cell_id: CellId::new("1".into()),
        yield_time_ms: 1,
        max_output_tokens: None,
    };
    assert!(second.wait(stale, /*preempt*/ None).await.is_err());
    let source = r#"store("second", load("key").word)"#;
    output(execute(&second, request(source), delegate.clone()).await?)?;

    let values = second.export_store().await.map_err(anyhow::Error::msg)?;
    let (_third_host, third) = replacement(values).await?;
    let source = r#"
        const saved = load("key");
        text([
            saved.numbers,
            saved.word,
            load("second"),
            load("large").length,
            load("$serde_json::private::Number") === null,
            load("missing") === undefined,
        ]);
    "#;
    assert_eq!(
        output(execute(&third, request(source), delegate).await?)?,
        vec![FunctionCallOutputContentItem::InputText {
            text: r#"[[1,null,null],"été","été",2097152,true,true]"#.into()
        }]
    );
    Ok(())
}

#[tokio::test]
async fn ag_code_mode_transfers_an_empty_store() -> Result<()> {
    let (_first_host, first) = start_session().await?;
    let delegate = Arc::new(RecordingDelegate::default());
    output(execute(&first, request("text(1)"), delegate.clone()).await?)?;
    let values = first.export_store().await.map_err(anyhow::Error::msg)?;
    let (_second_host, second) = replacement(values).await?;
    let source = r#"text(load("key") === undefined)"#;
    assert_eq!(
        output(execute(&second, request(source), delegate).await?)?,
        vec![FunctionCallOutputContentItem::InputText {
            text: "true".into()
        }]
    );
    Ok(())
}
