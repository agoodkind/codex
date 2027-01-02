use super::*;

#[derive(PartialEq, Eq)]
pub(super) enum Restart {
    Independent,
    #[expect(dead_code)]
    Wait,
    #[expect(dead_code)]
    Ready,
}

pub(super) struct Update;

impl Update {
    pub(super) fn new(_app: &App, _supports_restart: bool) -> Self {
        Self
    }

    pub(super) async fn tick(&mut self) {
        std::future::pending().await
    }

    pub(super) fn poll(
        &mut self,
        _app: &mut App,
        _now: Instant,
        _rejected: Option<&str>,
        _candidate: &mut Option<Countdown>,
    ) -> Restart {
        Restart::Independent
    }

    pub(super) fn input(&self, _app: &mut App, _event: &TuiEvent) -> Option<bool> {
        None
    }

    pub(super) fn cancel_cli(&mut self, _app: &mut App) {}

    pub(super) fn cancel_cli_when_finished(&mut self, _app: &mut App) {}
}
