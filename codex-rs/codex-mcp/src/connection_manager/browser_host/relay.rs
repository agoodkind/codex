use super::*;

pub(super) async fn send(input: &mut (impl AsyncWrite + Unpin), message: Value) -> Result<()> {
    let mut bytes = serde_json::to_vec(&message)?;
    bytes.push(b'\n');
    input.write_all(&bytes).await?;
    input.flush().await?;
    Ok(())
}

async fn receive(
    output: &mut tokio::io::Lines<impl tokio::io::AsyncBufRead + Unpin>,
) -> Result<Value> {
    let line = output
        .next_line()
        .await?
        .context("Desktop tool host disconnected")?;
    let message: Value = serde_json::from_str(&line)?;
    if let Some(error) = message.get("error") {
        bail!("Desktop tool host request failed: {}", error["message"]);
    }
    Ok(message)
}

pub(super) async fn response(
    output: &mut tokio::io::Lines<impl tokio::io::AsyncBufRead + Unpin>,
    id: u64,
) -> Result<()> {
    loop {
        let message = receive(output).await?;
        if message.get("id").is_some() {
            ensure!(
                message["id"] == id && message.get("result").is_some(),
                "Unexpected Desktop tool host response"
            );
            return Ok(());
        }
    }
}

// Keep both directions independent. A browser screenshot can exceed the buffer
// while the client is still sending the next request or an approval response.
pub(super) async fn relay(
    server: DuplexStream,
    mut input: impl AsyncWrite + Unpin,
    mut output: tokio::io::Lines<impl tokio::io::AsyncBufRead + Unpin>,
) -> Result<()> {
    let (mut reader, mut writer) = tokio::io::split(server);
    let upload = async {
        let mut bytes = vec![0; 32 * 1024];
        let mut id = 2u64;
        loop {
            let count = reader.read(&mut bytes).await?;
            if count == 0 {
                return Ok(());
            }
            id += 1;
            send(
                &mut input,
                json!({"id":id,"method":"process/writeStdin","params":{
                    "processHandle":PROCESS_HANDLE,"deltaBase64":STANDARD.encode(&bytes[..count])
                }}),
            )
            .await?;
        }
    };
    let download = async {
        loop {
            let message = receive(&mut output).await?;
            let params = &message["params"];
            match message["method"].as_str() {
                Some("process/outputDelta")
                    if params["processHandle"] == PROCESS_HANDLE
                        && params["stream"] == "stdout" =>
                {
                    ensure!(
                        params["capReached"] != true,
                        "Desktop tool host truncated the tool output"
                    );
                    let encoded = params["deltaBase64"]
                        .as_str()
                        .context("Missing Desktop tool output")?;
                    writer.write_all(&STANDARD.decode(encoded)?).await?;
                }
                Some("process/exited") if params["processHandle"] == PROCESS_HANDLE => {
                    bail!("Desktop tool exited with status {}", params["exitCode"])
                }
                _ => {}
            }
        }
    };
    tokio::select! {result=upload=>result,result=download=>result}
}
