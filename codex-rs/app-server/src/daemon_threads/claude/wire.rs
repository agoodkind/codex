//! [ag] Claude Code protocol version 1. The kernel identifies the sender.

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use codex_app_server_transport::claude::Peer;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use uuid::Uuid;

pub(super) const LIMIT: usize = 1_048_576;
const END: &str = "</cross-session-message>";

#[derive(Serialize, Deserialize, Debug)]
pub(super) enum Incoming {
    Message {
        sender: Peer,
        id: Uuid,
        text: String,
        mode: Option<String>,
    },
    Status {
        sender: Peer,
        id: Uuid,
        status: String,
    },
}

fn address(peer: &Peer) -> String {
    use std::fmt::Write;
    let mut result = String::from("uds:");
    for &byte in peer.messaging_socket_path.as_os_str().as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || b":_/.\\-".contains(&byte) {
            result.push(byte as char);
        } else {
            let _ = write!(result, "%{byte:02X}");
        }
    }
    result
}

pub(super) fn message(sender: &Peer, target: &Peer, id: Uuid, text: &str, mode: &str) -> Value {
    let from = address(sender);
    let body = text.replace(END, "<\\/cross-session-message>");
    let name = sender.label().replace(['"', '<', '>'], "");
    let content = format!(
        "<cross-session-message from=\"{from}\" from-session=\"{}\" from-name=\"{name}\" from-mode=\"{mode}\">\n{body}\n{END}",
        sender.session_id
    );
    json!({"type":"user","msgV":1,"msg_id":id,"session_id":target.session_id,
        "priority":"next","from":from,"message":{"role":"user","content":content}})
}

pub(super) fn receipt(sender: &Peer, target: &Peer, id: Uuid, status: &str) -> Value {
    json!({"type":"control","action":"peer_message_status","msgV":1,"msg_id":Uuid::now_v7(),
        "session_id":target.session_id,"from":address(sender),"orig_msg_id":id,"status":status})
}

pub(super) fn parse(frame: Value, sender: Peer, target: Uuid) -> Result<Incoming> {
    // Claude can address the socket without including either session ID.
    if let Some(recipient) = frame.get("session_id") {
        ensure!(recipient == &target.to_string(), "Wrong recipient");
    }
    let from = address(&sender);
    ensure!(
        frame["from"] == from,
        "Sender address does not match registration"
    );
    if frame["type"] == "control" {
        ensure!(
            frame["action"] == "peer_message_status",
            "Unsupported control message"
        );
        let status = frame["status"].as_str().context("Missing status")?;
        ensure!(
            matches!(
                status,
                "held" | "delivered" | "expired" | "denied" | "dropped"
            ),
            "Unknown status"
        );
        return Ok(Incoming::Status {
            sender,
            id: serde_json::from_value(frame["orig_msg_id"].clone())?,
            status: status.to_owned(),
        });
    }
    ensure!(
        frame["type"] == "user" && frame["msgV"] == 1 && frame["message"]["role"] == "user",
        "Unsupported message"
    );
    ensure!(
        frame
            .get("file_attachments")
            .is_none_or(|v| v.as_array().is_some_and(Vec::is_empty)),
        "Attachments are unsupported"
    );
    let content = frame["message"]["content"]
        .as_str()
        .context("Expected plain text")?;
    let (header, body) = content.split_once('\n').context("Missing sender")?;
    let prefix = format!("<cross-session-message from=\"{from}\"");
    let attrs = header
        .strip_prefix(&prefix)
        .and_then(|s| s.strip_suffix('>'))
        .context("Wrong sender")?;
    let mut mode = None;
    let mut rest = attrs;
    while !rest.is_empty() {
        let (key, value) = rest
            .strip_prefix(' ')
            .and_then(|s| s.split_once("=\""))
            .context("Invalid attribute")?;
        let (value, tail) = value.split_once('"').context("Invalid attribute value")?;
        match key {
            "from-mode" if mode.is_none() && matches!(value, "prompting" | "bypass") => {
                mode = Some(value.to_owned())
            }
            "from-session" => ensure!(value == sender.session_id.to_string(), "Wrong sender"),
            "from-name" | "hop-chain" | "from-plugin" => {}
            _ => anyhow::bail!("Invalid sender attributes"),
        }
        rest = tail;
    }
    let text = body
        .strip_suffix(END)
        .and_then(|s| s.strip_suffix('\n'))
        .context("Incomplete message")?;
    ensure!(
        !text.trim().is_empty() && !text.contains(END),
        "Invalid message body"
    );
    Ok(Incoming::Message {
        sender,
        id: serde_json::from_value(frame["msg_id"].clone())?,
        text: text.replace("<\\/cross-session-message>", END),
        mode,
    })
}
