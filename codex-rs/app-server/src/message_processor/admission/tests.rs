use super::*;
use codex_app_server_protocol::RequestId;
use codex_app_server_protocol::ThreadQueueAddParams;
use codex_app_server_protocol::ThreadUnsubscribeParams;
use codex_app_server_protocol::TurnStartParams;
use codex_app_server_protocol::TurnSteerParams;
use codex_request_admission::Admission;
use pretty_assertions::assert_eq;

#[test]
fn ag_rolling_update_keeps_queue_changes_and_detach_with_the_writer() {
    let queue = ClientRequest::ThreadQueueAdd {
        request_id: RequestId::Integer(1),
        params: ThreadQueueAddParams {
            thread_id: "chat".into(),
            input: Vec::new(),
            client_user_message_id: "message".into(),
            responsesapi_client_metadata: None,
        },
    };
    let detach = ClientRequest::ThreadUnsubscribe {
        request_id: RequestId::Integer(2),
        params: ThreadUnsubscribeParams {
            thread_id: "chat".into(),
        },
    };
    for request in [&queue, &detach] {
        assert_eq!(
            operation(request).classify(|| true),
            Some(Admission {
                gate: Gate::Continue("chat"),
                recheck: false
            })
        );
    }
    assert_eq!(operation(&detach).classify(|| false), None);
    assert_eq!(
        operation(&queue).classify(|| false),
        Some(Admission {
            gate: Gate::Global,
            recheck: true
        })
    );
    assert_eq!(operation(&queue).execution_gate(), Gate::Global);
}

#[test]
fn ag_serialized_turn_work_rechecks_the_original_chat() {
    let start = ClientRequest::TurnStart {
        request_id: RequestId::Integer(1),
        params: TurnStartParams {
            thread_id: "first".into(),
            ..Default::default()
        },
    };
    let steer = ClientRequest::TurnSteer {
        request_id: RequestId::Integer(2),
        params: TurnSteerParams {
            thread_id: "second".into(),
            ..Default::default()
        },
    };
    for (request, gate) in [
        (&start, Gate::Start("first")),
        (&steer, Gate::Continue("second")),
    ] {
        assert_eq!(operation(request).execution_gate(), gate);
        assert_eq!(
            operation(request)
                .classify(|| panic!("turn admission must not query the rolling state")),
            Some(Admission {
                gate,
                recheck: true
            })
        );
    }
}
