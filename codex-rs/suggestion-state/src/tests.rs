use super::ComposerHint;
use super::ComposerSuggestions;
use super::Finish;
use super::Request;
use super::Start;
use super::TurnSuggestion;
use std::cell::Cell;
use std::rc::Rc;

#[derive(Clone)]
struct Draft {
    id: u8,
    turn: &'static str,
    manual: bool,
    generating: Rc<Cell<bool>>,
    cancelled: Rc<Cell<bool>>,
}

#[test]
fn ag_suggestion_cache_never_restores_an_inflight_request() -> serde_json::Result<()> {
    let original = Draft::new(1, "first", false);
    let mut saved = TurnSuggestion::new(&original);
    assert!(matches!(saved.begin(&original), Start::Generate));
    let mut payload = serde_json::to_value(&saved)?;
    let mut restored: TurnSuggestion<Draft> = serde_json::from_value(payload.clone())?;
    let next = Draft::new(2, "first", false);
    assert!(matches!(restored.begin(&next), Start::Generate));
    assert_eq!(restored.finish(&original, Some("late")), Finish::Ignore);
    payload["version"] = serde_json::json!("v2");
    assert!(serde_json::from_value::<TurnSuggestion<Draft>>(payload).is_err());
    Ok(())
}

impl Draft {
    fn new(id: u8, turn: &'static str, manual: bool) -> Self {
        Self {
            id,
            turn,
            manual,
            generating: Rc::default(),
            cancelled: Rc::default(),
        }
    }
}

impl Request for Draft {
    type Id = u8;

    fn id(&self) -> Self::Id {
        self.id
    }

    fn turn_id(&self) -> Option<&str> {
        Some(self.turn)
    }

    fn manual(&self) -> bool {
        self.manual
    }

    fn generating(&self) -> bool {
        self.generating.get()
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.get()
    }

    fn cancel(&self) {
        self.cancelled.set(true);
    }
}

#[test]
fn ag_composer_detaches_without_cancelling_the_automatic_request() {
    let automatic = Draft::new(1, "first", false);
    let mut composer = ComposerSuggestions::default();
    composer.set_prompt_suggestion(automatic.clone());
    assert!(composer.hint(false, false).is_none());
    automatic.generating.set(true);
    assert!(matches!(
        composer.hint(false, false),
        Some(ComposerHint::GeneratingSuggestion)
    ));
    composer.apply(&automatic, Some("next step".into()));
    let manual = Draft::new(2, "first", true);
    composer.set_prompt_suggestion(manual.clone());
    composer.detach_prompt_suggestion();
    assert!(manual.is_cancelled());
    assert!(!automatic.is_cancelled());
    assert!(!composer.has_prompt_suggestion());
}

#[test]
fn ag_turn_change_cancels_the_attached_request_and_ignores_late_replies() {
    let original = Draft::new(1, "first", false);
    let mut saved = TurnSuggestion::new(&original);
    assert!(matches!(saved.begin(&original), Start::Generate));
    let replacement = Draft::new(2, "first", false);
    assert!(
        matches!(saved.begin(&replacement), Start::Attach(pending) if pending.id() == original.id())
    );
    let next = Draft::new(3, "second", false);
    assert!(matches!(saved.begin(&next), Start::Generate));
    assert!(original.is_cancelled());
    assert_eq!(saved.finish(&original, Some("stale")), Finish::Ignore);
    assert_eq!(saved.finish(&next, Some("current")), Finish::Save);
    assert_eq!(saved.ready_text(), Some("current"));
}

#[test]
fn ag_saved_suggestion_survives_manual_drafts_and_remembers_dismissal() -> serde_json::Result<()> {
    let previous = r#"{"turn_id":"first","result":{"Ready":"automatic"}}"#;
    let mut saved: TurnSuggestion<Draft> = serde_json::from_str(previous)?;
    let manual = Draft::new(1, "first", true);
    let automatic = Draft::new(2, "first", false);
    assert!(matches!(saved.begin(&manual), Start::Generate));
    assert!(matches!(saved.begin(&automatic), Start::Wait));
    assert_eq!(serde_json::to_string(&saved)?, previous);
    assert_eq!(saved.finish(&manual, Some("private")), Finish::Apply);
    assert!(matches!(saved.begin(&automatic), Start::Cached(Some(text)) if text == "automatic"));
    assert!(saved.dismiss(&automatic));
    let bytes = serde_json::to_string(&saved)?;
    assert_eq!(bytes, r#"{"turn_id":"first","result":"Dismissed"}"#);
    let mut restored: TurnSuggestion<Draft> = serde_json::from_str(&bytes)?;
    assert!(matches!(restored.begin(&automatic), Start::Cached(None)));
    Ok(())
}
