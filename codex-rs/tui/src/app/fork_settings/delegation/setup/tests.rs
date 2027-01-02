use super::*;
use crate::app::test_support::make_test_app;
use crate::app_event_sender::AppEventSender;
use tokio::sync::mpsc::UnboundedReceiver;

fn next_action(events: &mut UnboundedReceiver<AppEvent>) -> Action {
    let event = events.try_recv().expect("expected a guided setup action");
    let AppEvent::ForkSetting(Event::Delegation(action)) = event else {
        panic!("expected a delegation action");
    };
    *action
}

#[tokio::test]
async fn ag_guided_setup_returns_the_new_team_to_chat_or_plan() {
    let mut app = crate::boxed_future!(make_test_app()).await;
    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    app.app_event_tx = AppEventSender::new(tx);
    let team = Team {
        id: "guided".into(),
        name: "Guided Team".into(),
        coordinator: TeamTarget::default(),
        subagents: Vec::new(),
    };
    let level = CoordinationLevel::Review;
    let mode = ModeKind::Delegation;
    app.chat_widget.fork.setup_origin = Some(Box::new(TeamList::Chat(mode)));
    assert!(app.return_guided_team(team.clone(), level));
    assert!(matches!(
        next_action(&mut events),
        Action::Apply(selected_mode, saved) if selected_mode == mode && saved == team
    ));
    assert!(app.chat_widget.fork.setup_origin.is_none());

    let thread = ThreadId::new();
    let access = CoordinationLevel::Share.suggested();
    app.chat_widget.fork.setup_origin = Some(Box::new(TeamList::Plan(thread, None, Some(access))));
    assert!(app.return_guided_team(team.clone(), level));
    assert!(matches!(
        next_action(&mut events),
        Action::ReturnToPlanTeams(owner, Some(saved), Some(selected))
            if owner == thread && saved == team && selected == access
    ));
    assert!(!app.return_guided_team(team, level));
}

#[tokio::test]
async fn ag_cancelling_guided_setup_restores_its_destination() {
    let mut app = crate::boxed_future!(make_test_app()).await;
    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    app.app_event_tx = AppEventSender::new(tx);
    let thread = ThreadId::new();
    app.chat_widget.fork.team_setup = Some(Box::new(TeamSetup::default()));
    app.chat_widget.fork.setup_origin = Some(Box::new(TeamList::Plan(thread, None, None)));
    app.cancel_team_setup();
    assert!(app.chat_widget.fork.team_setup.is_none());
    assert!(matches!(
        next_action(&mut events),
        Action::Teams(TeamList::Plan(owner, None, None), 0) if owner == thread
    ));

    app.chat_widget.fork.delegation_panel = Some(Box::new(ui::panel::Panel {
        origin: ui::panel::Origin::Chat,
        team: None,
        inherit_team: true,
        access: CoordinationLevel::Review.suggested(),
        inherit: true,
    }));
    app.chat_widget.fork.setup_origin = Some(Box::new(TeamList::Chat(ModeKind::Delegation)));
    app.cancel_team_setup();
    assert!(matches!(next_action(&mut events), Action::ReturnToPanel(0)));
}
