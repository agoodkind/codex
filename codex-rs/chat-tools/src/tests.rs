use super::approvals::RestoredApprovalDecision;
use super::approvals::parse_restored_approval_decision;
use super::arguments::CreateArguments;
use super::arguments::ListArguments;
use super::arguments::ReadArguments;
use super::arguments::SendArguments;
use super::arguments::WaitArguments;
use super::arguments::WaitTargets;
use super::arguments::parse_arguments;
use super::response;
use super::wait;
use codex_app_server_protocol::McpServerElicitationAction;
use codex_app_server_protocol::McpServerElicitationRequestResponse;
use codex_app_server_protocol::ThreadActiveFlag;
use codex_app_server_protocol::ThreadStatus;
use codex_app_server_protocol::Turn;
use codex_app_server_protocol::TurnStatus;
use codex_protocol::ThreadId;
use serde_json::Value;
use serde_json::json;

fn turn(id: &str, status: TurnStatus) -> Turn {
    Turn {
        id: id.to_owned(),
        client_turn_id: None,
        root_turn_id: None,
        items: Vec::new(),
        items_view: Default::default(),
        status,
        error: None,
        started_at: None,
        completed_at: None,
        duration_ms: None,
    }
}

#[test]
fn ag_arguments_preserve_tool_specific_bounds() {
    let list: ListArguments = parse_arguments(json!({"cursor":"next"})).unwrap();
    assert!(list.limit(false).is_err());
    assert_eq!(list.limit(true), Ok(10));
    let read: ReadArguments =
        parse_arguments(json!({"threadId":"id", "maxOutputCharsPerItem":0})).unwrap();
    assert_eq!(read.limits(), Ok((1, 0)));
    assert!(parse_arguments::<ReadArguments>(json!({"threadId":"id","limit":1})).is_err());
    for (timeout, valid) in [(0, true), (120000, true), (120001, false)] {
        let args: WaitArguments =
            parse_arguments(json!({"targets":[{"threadId":"id"}], "timeoutMs":timeout})).unwrap();
        assert_eq!(args.timeout().is_ok(), valid);
    }
}

#[test]
fn ag_delegation_checks_both_raw_and_escaped_prompt_sizes() {
    for text in ["&".repeat(400), "字".repeat(334), " ".to_owned()] {
        let args: CreateArguments = parse_arguments(json!({"prompt":text})).unwrap();
        assert!(args.prepare("source").is_err());
    }
    let args: CreateArguments =
        parse_arguments(json!({"prompt":"<read> & reply", "title":"  Review "})).unwrap();
    let (prompt, title) = args.prepare("source").unwrap();
    assert_eq!(title.as_deref(), Some("Review"));
    assert_eq!(
        response::parse_delegated_prompt(&prompt),
        Some(("source".to_owned(), "<read> & reply".to_owned()))
    );
    assert_eq!(
        response::parse_delegated_prompt(&format!(" {prompt}")),
        None
    );
}

#[test]
fn ag_active_delivery_accepts_legacy_queue_flags_and_preserves_the_chat_relation() {
    let args: SendArguments = parse_arguments(json!({
        "threadId": "target", "prompt": "one < two", "queueWhenBusy": true,
    }))
    .unwrap();
    args.validate().unwrap();
    let prompt = args.prepare("source", "Side chat").unwrap();
    assert!(prompt.contains("<source_chat>Side chat</source_chat>"));
    assert_eq!(
        response::parse_delegated_prompt(&prompt),
        Some(("source".into(), "one < two".into()))
    );
}

#[test]
fn ag_wait_rejects_aliases_of_the_caller_and_duplicate_targets() {
    let caller = ThreadId::from_u128(1);
    let target = ThreadId::from_u128(2);
    let mut targets = WaitTargets::default();
    let compact = |id: ThreadId| id.to_string().replace('-', "");
    assert!(targets.insert(&compact(caller), caller).is_err());
    assert_eq!(
        targets.insert(&target.to_string(), caller),
        Ok(Some(target))
    );
    assert!(targets.insert(&compact(target), caller).is_err());
    assert_eq!(targets.insert("invalid", caller), Ok(None));
    assert!(targets.insert("invalid", caller).is_err());
}

#[test]
fn ag_history_pages_exclude_the_cursor_and_report_unknown_ids() {
    let history = ["a", "b", "c"].map(|id| turn(id, TurnStatus::Completed));
    let (recent, cursor) = response::page(&history, None, 2).unwrap();
    assert_eq!(recent, [history[2].clone(), history[1].clone()]);
    assert_eq!(cursor.as_deref(), Some("b"));
    let (older, cursor) = response::page(&history, cursor.as_deref(), 2).unwrap();
    assert_eq!(older, [history[0].clone()]);
    assert!(cursor.is_none());
    assert!(response::page(&history, Some("missing"), 1).is_err());
}

#[test]
fn ag_wait_wakes_on_new_results_and_requests_for_user_input() {
    let done = turn("turn", TurnStatus::Completed);
    let idle = ThreadStatus::Idle;
    assert!(wait::wake_reason("id", &idle, Some(&done), false).is_none());
    assert_eq!(
        wait::wake_reason("id", &idle, Some(&done), true).unwrap()["reason"],
        "turnCompleted"
    );
    let active = ThreadStatus::Active {
        active_flags: vec![ThreadActiveFlag::WaitingOnUserInput],
    };
    assert_eq!(
        wait::wake_reason("id", &active, None, false).unwrap()["reason"],
        "actionableStatus"
    );
    assert_eq!(
        wait::wake_reason("id", &idle, None, false).unwrap()["reason"],
        "inactiveStatus"
    );
}

#[test]
fn ag_response_budget_preserves_the_latest_answer_and_cursor() {
    let text = response::serialize(json!({
        "thread": {"id":"id", "status":"idle"},
        "page": {"nextCursor":"token"},
        "turns":[{"id":"turn","items":[
            {"type":"agentMessage","text":"first"},
            {"type":"agentMessage","text":"字".repeat(8_000)}
        ]}]
    }))
    .unwrap();
    assert!(text.len() <= response::MAX_RESPONSE_BYTES);
    let value: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["page"]["nextCursor"], "token");
    let items = value["turns"][0]["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert!(items[1]["text"].as_str().unwrap().starts_with('字'));
    assert_eq!(items[1]["truncated"], true);
    assert!(response::serialize(json!({"id":"a".repeat(8_001)})).is_err());
}

#[test]
fn ag_oversized_worker_read_keeps_commands_and_worker_references() {
    let input = json!({
        "thread":{"id":"worker","status":"active"},
        "turns":[{"id":"turn","status":"inProgress","nextItemCursor":{"turnId":"turn","cursor":"earlier"},"items":[
            {"type":"subAgentActivity","agentThreadId":"child","kind":"started"},
            {"type":"commandExecution","command":"make check","status":"completed",
             "output":{"text":"📣".repeat(10000),"truncated":false}}
        ]}]
    });
    let text = response::serialize(input).unwrap();
    assert!(text.len() <= response::MAX_RESPONSE_BYTES);
    let result: Value = serde_json::from_str(&text).unwrap();
    let turn = &result["turns"][0];
    assert_eq!(turn["nextItemCursor"]["cursor"], "earlier");
    assert_eq!(turn["items"][0]["agentThreadId"], "child");
    assert_eq!(turn["items"][1]["command"], "make check");
    assert_eq!(turn["items"][1]["output"]["truncated"], true);
}

#[test]
fn ag_oversized_worker_metadata_continues_before_the_first_visible_item() {
    let items: Vec<_> = (0..20)
        .map(|n| json!({"type":"commandExecution","id":format!("c{n}"),"cwd":"w".repeat(500)}))
        .collect();
    let text =
        response::serialize(json!({"thread":{"id":"worker"},"turns":[{"id":"t","items":items}]}))
            .unwrap();
    let value: Value = serde_json::from_str(&text).unwrap();
    let page = &value["turns"][0];
    let shown = page["items"].as_array().unwrap();
    assert_eq!(shown.as_slice(), &items[items.len() - shown.len()..]);
    assert_eq!(page["nextItemCursor"]["cursor"], shown[0]["id"]);
}

#[test]
fn ag_explicit_rejection_overrides_an_accepted_approval_form() {
    for content in [
        json!({"reply":"NO"}),
        json!({"reply":["Cancel this task"]}),
        json!({"reply":"Decline"}),
    ] {
        let response = McpServerElicitationRequestResponse {
            action: McpServerElicitationAction::Accept,
            content: Some(content),
            meta: None,
        };
        assert_eq!(
            parse_restored_approval_decision(Some(response)),
            RestoredApprovalDecision::Declined
        );
    }
    assert_eq!(
        parse_restored_approval_decision(None),
        RestoredApprovalDecision::Cancelled
    );
}
