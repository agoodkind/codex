//! [ag] Fork additions to `event_stream`.

use super::*;

impl<S: EventSource + Default + Unpin> BrokerInput<S> {
    pub(in crate::tui) fn poll_source(&mut self, cx: &mut Context<'_>) -> Lookahead {
        #[cfg(unix)]
        if let Some(drops) = &mut self.drops {
            return drops.poll_next(cx, self.palette.as_mut());
        }
        let source: &mut (dyn EventSource + Unpin) = match self {
            #[cfg(unix)]
            Self {
                palette: Some(palette),
                ..
            } => palette,
            _ => {
                let Some(source) = self.source.active_event_source_mut() else {
                    return Poll::Pending;
                };
                source
            }
        };
        Pin::new(source)
            .poll_next(cx)
            .map(|event| event.map(|result| result.map(TerminalInput::Event)))
    }

    pub(in crate::tui) fn peek(&mut self, cx: &mut Context<'_>) -> &mut Lookahead {
        if self.lookahead.is_pending() {
            self.lookahead = self.poll_source(cx);
        }
        &mut self.lookahead
    }
}

impl<S: EventSource + Default + Unpin> TuiEventStream<S> {
    // [ag] Register only while both chat panes are visible. An OSC 72 reader must
    // own the terminal exclusively, including when color reports are active.
    #[cfg(unix)]
    pub(crate) fn set_image_drops(&self, enabled: bool) -> std::io::Result<()> {
        let mut state = self
            .broker
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if matches!(state.source, EventBrokerState::Paused) || enabled == state.drops.is_some() {
            return Ok(());
        }
        if enabled {
            state.source = EventBrokerState::Start;
            if let Some(palette) = &mut state.palette {
                palette.pause();
            }
            state.drops = Some(crate::tui::drop_reader::DropReader::open()?);
        } else if let Some(mut drops) = state.drops.take() {
            drops.disable()?;
            match std::mem::replace(&mut state.lookahead, Poll::Pending) {
                Poll::Ready(Some(Ok(TerminalInput::ImageDrop(_)))) => {}
                Poll::Ready(Some(Ok(input))) => state.pending_input.push_back(input),
                boundary => state.lookahead = boundary,
            }
            state.pending_input.extend(drops.drain());
        }
        Ok(())
    }

    // [ag] Keep the next input for normal dispatch if it arrived during serialization.
    pub(crate) fn restart_input_pending(&self) -> bool {
        let mut state = self
            .broker
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.drain_failed || !state.pending_input.is_empty() {
            return true;
        }
        matches!(state.source, EventBrokerState::Paused)
            || state
                .peek(&mut Context::from_waker(std::task::Waker::noop()))
                .is_ready()
    }

    pub(in crate::tui) fn map_input(
        &mut self,
        input: TerminalInput<Event>,
    ) -> Option<TerminalInput> {
        match input {
            TerminalInput::Event(event) => {
                self.map_crossterm_event(event).map(TerminalInput::Event)
            }
            TerminalInput::SelectMention => Some(TerminalInput::SelectMention),
            #[cfg(unix)]
            TerminalInput::ImageDrop(frame) => Some(TerminalInput::ImageDrop(frame)),
        }
    }
}
