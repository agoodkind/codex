// [ag] Exercise Run in the same transcript across successive builds.
use super::*;
use crate::history_cell::ForkNotice;
use crate::history_cell::ForkStatus;
use crate::history_cell::HistoryCell;
use crate::history_cell::SessionHeaderHistoryCell;
use crate::transcript_view::TranscriptView;
use crate::transcript_view::ViewAction;
use crossterm::event::KeyModifiers;
use crossterm::event::MouseButton;
use crossterm::event::MouseEvent;
use crossterm::event::MouseEventKind;
use pretty_assertions::assert_eq;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;
use std::sync::Arc;
use std::sync::RwLock;

fn output(status: i32, stdout: &str) -> Output {
    Output {
        status: ExitStatus::from_raw(status << 8),
        stdout: stdout.as_bytes().to_vec(),
        stderr: Vec::new(),
    }
}

#[tokio::test]
async fn ag_run_opens_the_latest_main_build_on_each_click() {
    let mut header = SessionHeaderHistoryCell::new(String::new(), None, "/".into(), "0.177.3");
    header.fork_status = Some(Arc::new(RwLock::new(ForkStatus {
        notice: ForkNotice::BuildingRevision,
        workflow: Some(format!("{RUN_PREFIX}10")),
        ..Default::default()
    })));
    let cells: Vec<Arc<dyn HistoryCell>> = vec![Arc::new(header)];
    let mut view = TranscriptView::default();
    let area = Rect::new(0, 0, 40, 10);
    let mut buffer = Buffer::empty(area);
    view.render(area, &mut buffer, &cells);
    let (column, row) = (0..area.height)
        .flat_map(|row| (0..area.width).map(move |col| (col, row)))
        .find(|&(col, row)| view.link_at(col, row).as_deref() == Some(ACTION))
        .expect("the wrapped Run action must be clickable");
    // Click different letters to avoid selecting a word with a double-click.
    for (column, id) in [(column, 11), (column + 1, 12)] {
        let down = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        view.handle_mouse(down, &cells);
        view.render(area, &mut buffer, &cells);
        let up = MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            ..down
        };
        let Some(ViewAction::OpenLink(action)) = view.handle_mouse(up, &cells) else {
            panic!("Run should activate for build {id}");
        };
        assert_eq!(action, ACTION);
        let expected = format!("{RUN_PREFIX}{id}");
        let event = lookup(async |command| {
            let command = command.as_std();
            assert_eq!(command.get_program(), "gh");
            let args = command.get_args().collect::<Vec<_>>();
            assert!(
                args.windows(2)
                    .any(|pair| pair == ["-R", "agoodkind/codex"])
            );
            assert!(
                args.windows(2)
                    .any(|pair| pair == ["--workflow", "fork-release.yml"])
            );
            assert!(args.windows(2).any(|pair| pair == ["--branch", "main"]));
            assert!(args.windows(2).any(|pair| pair == ["--event", "push"]));
            Ok(output(0, &format!("{expected}\n")))
        })
        .await;
        let AppEvent::OpenUrlInBrowser { url } = event else {
            panic!("Run should open the build in the browser");
        };
        assert_eq!(url, expected);
    }
}

#[tokio::test]
async fn ag_run_reports_lookup_failures_without_opening_a_build() {
    for result in [
        Err(io::Error::from(io::ErrorKind::NotFound)),
        Ok(output(1, &format!("{RUN_PREFIX}10"))),
        Ok(output(0, "")),
        Ok(output(0, "null\n")),
        Ok(output(0, "https://example.com/")),
    ] {
        let event = lookup(async move |_| result).await;
        assert!(matches!(event, AppEvent::InsertHistoryCell(_)));
    }
}
