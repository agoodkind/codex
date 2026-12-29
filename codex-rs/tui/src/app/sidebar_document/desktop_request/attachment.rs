//! [ag] Prepare desktop requests without blocking clicks while the attachment decodes.
use super::*;
use crate::app_server_session::fs::AppServerFileSystem;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::Semaphore;

pub(in crate::app) struct DesktopContext {
    pub(super) worker: Arc<Semaphore>,
    pub(super) frames: FrameRequester,
    pub(super) fs: AppServerFileSystem,
}

impl DesktopContext {
    pub(in crate::app) fn new(tui: &Tui, server: &AppServerSession) -> Self {
        Self {
            worker: Arc::clone(&tui.desktop_worker),
            frames: tui.frame_requester(),
            fs: server.file_system(),
        }
    }

    pub(in crate::app) async fn open_image(self, thread: ThreadId, path: &Path) -> Outcome {
        let native = path
            .to_str()
            .ok_or("Cannot open an image with a non-UTF-8 path.")?;
        let original = AppServerPath::from_app_server(native.to_owned());
        let path = PathUri::from_host_native_path(path).map_err(|_| "Cannot locate the image.")?;
        let request = DesktopRequest::start_with_context(
            self,
            thread,
            original,
            path,
            None,
            Action::OpenDefault,
        );
        let DesktopRequest::Pending { deadline, result } = request else {
            return Err("Cannot start the desktop viewer.");
        };
        tokio::time::timeout_at(deadline.into(), result)
            .await
            .map_err(|_| "The desktop did not open the image in time.")?
            .map_err(|_| "The desktop could not open the image.")??;
        Ok(())
    }
}
