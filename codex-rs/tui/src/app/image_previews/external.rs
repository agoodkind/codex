//! [ag] Open a rendered attachment only after an explicit desktop action.
use crate::app::App;
use crate::app::sidebar_document::DesktopContext;
use crate::app_event::AppEvent;
use crate::app_server_session::AppServerSession;
use crate::clipboard_paste::PastedImages;
use crate::history_cell::new_error_event;
use crate::image_decode::heif;
use crate::transcript_image::attachments::Attachment;
use crate::tui::Tui;
use image::ImageFormat;
use std::io;
use std::path::Path;
use std::path::PathBuf;
use tokio_util::task::AbortOnDropHandle;

pub(super) fn open(app: &mut App, tui: &Tui, server: &AppServerSession, source: Attachment) {
    let Some(thread) = app
        .current_displayed_thread_id()
        .filter(|thread| app.can_open_on_desktop(server, *thread))
    else {
        app.chat_widget
            .add_error_message("Open the image from a local desktop session.".into());
        return;
    };
    let desktop = DesktopContext::new(tui, server);
    let tx = app.chat_widget.event_sender().clone();
    let images = tx.pasted_images.clone();
    let task = tokio::spawn(async move {
        let prepared = tokio::task::spawn_blocking(move || viewer_path(source, &images)).await;
        let message = match prepared {
            Ok(Ok(path)) => match desktop.open_image(thread, &path).await {
                Ok(()) => return,
                Err(message) => message.to_owned(),
            },
            Ok(Err(error)) => {
                format!("Could not prepare the image for the desktop viewer. {error}")
            }
            Err(error) => format!("The image worker stopped. {error}"),
        };
        tx.send(AppEvent::InsertHistoryCell(Box::new(new_error_event(
            message,
        ))));
    });
    app.sidebar_mut().desktop_click = Some(AbortOnDropHandle::new(task));
}

fn viewer_path(source: Attachment, images: &PastedImages) -> io::Result<PathBuf> {
    let source = match source {
        Attachment::File(path) => {
            let extension = path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            match extension.as_str() {
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "heif" => {
                    return Ok(path.to_path_buf());
                }
                "heiv" if path.symlink_metadata()?.is_file() => {
                    Attachment::Data(heif::png_data_url(&path)?.into())
                }
                _ => return Err(io::Error::other("Unsupported image file.")),
            }
        }
        data => data,
    };
    // Choose the private file extension from its bytes. The message controls the MIME label.
    let bytes = source
        .embedded_bytes()
        .ok_or_else(|| io::Error::other("Invalid embedded image."))?;
    let filename = match image::guess_format(&bytes) {
        Ok(ImageFormat::Png) => "image.png",
        Ok(ImageFormat::Jpeg) => "image.jpg",
        Ok(ImageFormat::Gif) => "image.gif",
        Ok(ImageFormat::WebP) => "image.webp",
        _ if heif::has_header(&bytes) => "image.heic",
        _ => return Err(io::Error::other("Unsupported embedded image.")),
    };
    images.copy(bytes.as_slice(), Path::new(filename))
}

#[cfg(test)]
#[path = "external_tests.rs"]
mod tests;
