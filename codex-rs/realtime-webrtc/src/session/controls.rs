use super::*;

// Devices are still disabled. The snapshot and request enqueue share the setters' lock;
// later setters remain ordered after this request without waiting for its acknowledgement.
pub(super) fn startup_controls<T>(
    commands: &mut mpsc::Receiver<Command>,
    controls: &Mutex<AudioControls>,
    dispatch: impl FnOnce(AudioControls) -> Result<T>,
) -> Result<T> {
    let controls = controls
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for _ in 0..commands.max_capacity() {
        match commands.try_recv() {
            Ok(Command::Controls(_)) => {}
            Err(mpsc::error::TryRecvError::Empty) => return dispatch(*controls),
            Ok(Command::Answer(..)) | Err(mpsc::error::TryRecvError::Disconnected) => {
                anyhow::bail!("voice startup control sequence invalid");
            }
        }
    }
    anyhow::ensure!(commands.is_empty(), "voice startup controls overloaded");
    dispatch(*controls)
}
