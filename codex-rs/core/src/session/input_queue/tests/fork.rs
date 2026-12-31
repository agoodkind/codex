use super::*;
use crate::IdleUpdateBlocker;
use pretty_assertions::assert_eq;

// [ag] An idle update must leave a pending follow-up and its context in order.
#[tokio::test]
async fn ag_idle_update_keeps_mixed_mail_for_the_next_turn() {
    let runtime = crate::agent::control::LocalAgentControl::default().runtime;
    let _root = runtime.admit_session(None).expect("start root");
    let queue = InputQueue::new();
    let worker = AgentPath::try_from("/root/worker").expect("agent path");
    let report = make_mail(
        worker.clone(),
        AgentPath::root(),
        "report",
        /*trigger_turn*/ false,
    );
    let task = make_mail(
        worker,
        AgentPath::root(),
        "next task",
        /*trigger_turn*/ true,
    );
    for mail in [&report, &task] {
        queue.enqueue_mailbox_communication(mail.clone().into(), Default::default());
    }
    assert_eq!(
        queue.close_root_for_update(&runtime, /*save_results*/ true),
        Err(IdleUpdateBlocker::PendingMail)
    );
    let items = queue.drain_mailbox_input_items();
    assert_eq!(
        items,
        vec![
            TurnInput::InterAgentCommunication(report.into()),
            TurnInput::InterAgentCommunication(task.into())
        ]
    );
    assert!(runtime.admit_start().is_ok());
}
