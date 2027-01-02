//! [ag] Keep the countdown beside the editor and preserve its space while restarting.

use super::*;
use crate::cli_restart::RestartNotice;
use ratatui::widgets::Wrap;

#[cfg(test)]
mod tests;

pub(super) struct Notice {
    message: Paragraph<'static>,
    pub(super) updating: bool,
}

pub(super) fn current() -> Option<Notice> {
    let notice = crate::fork_update::restart_notice()?;
    let text = match notice {
        RestartNotice::Header(_) => return None,
        RestartNotice::Waiting => "F6 to postpone update".to_owned(),
        RestartNotice::Countdown(seconds) => {
            let unit = if seconds == 1 { "second" } else { "seconds" };
            format!("Codex will restart to install updates in {seconds} {unit} · F6 to postpone")
        }
        RestartNotice::Updating => "Updating Codex…".to_owned(),
        RestartNotice::Preparing => "Preparing to restart Codex…".to_owned(),
        RestartNotice::Restarting => "Restarting Codex…".to_owned(),
    };
    Some(Notice {
        message: Paragraph::new(Line::from(format!("◉ {text}")).fg(crate::style::accent_color()))
            .wrap(Wrap { trim: true }),
        updating: matches!(notice, RestartNotice::Updating | RestartNotice::Restarting),
    })
}

pub(crate) fn activity(frames: &crate::tui::FrameRequester) -> Option<Paragraph<'static>> {
    if let Some(notice) = current() {
        return (!notice.updating).then_some(notice.message);
    }
    crate::fork_update::activity(frames).map(|line| Paragraph::new(line).wrap(Wrap { trim: true }))
}

impl Notice {
    pub(super) fn with_composer(self, composer: RenderableItem<'_>) -> RenderableItem<'_> {
        if self.updating {
            return RenderableItem::Owned(Box::new(Updating {
                message: self.message,
                composer,
            }));
        }
        let mut column = FlexRenderable::new();
        column.push(0, RenderableItem::Owned(Box::new(self.message)));
        column.push(1, composer);
        RenderableItem::Owned(Box::new(column))
    }
}

struct Updating<'a> {
    message: Paragraph<'static>,
    composer: RenderableItem<'a>,
}

impl Renderable for Updating<'_> {
    fn render(&self, area: Rect, buf: &mut Buffer) {
        Renderable::render(&self.message, area, buf);
    }

    fn desired_height(&self, width: u16) -> u16 {
        self.composer.desired_height(width).saturating_add(1)
    }
}
