use super::*;

#[tokio::test]
async fn ag_background_restart_defers_for_pending_paste_and_focus() {
    let (broker, handle, _draw_tx, draw_rx, focused) = setup();
    focused.store(false, Ordering::Relaxed);
    let mut stream = make_stream(broker, draw_rx, focused.clone());
    handle.send(Ok(Event::Paste("unsent".into())));
    handle.send(Ok(Event::FocusGained));
    assert!(stream.restart_input_pending());
    assert!(stream.restart_input_pending());
    assert!(matches!(stream.next().await, Some(TuiEvent::Paste(text)) if text == "unsent"));
    assert!(stream.restart_input_pending());
    assert!(matches!(stream.next().await, Some(TuiEvent::FocusGained)));
    assert!(focused.load(Ordering::Relaxed));
    assert!(!stream.restart_input_pending());
}
