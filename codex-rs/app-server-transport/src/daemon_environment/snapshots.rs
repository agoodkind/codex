use std::collections::HashMap;
use std::io;
use std::io::ErrorKind;

static TURNS: std::sync::LazyLock<std::sync::Mutex<HashMap<uuid::Uuid, Vec<u8>>>> =
    std::sync::LazyLock::new(Default::default);

pub(super) fn store(id: uuid::Uuid, payload: Vec<u8>) -> io::Result<()> {
    let mut turns = TURNS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if turns.contains_key(&id) {
        return Err(ErrorKind::AlreadyExists.into());
    }
    turns.insert(id, payload);
    Ok(())
}

pub fn take_turn_snapshot(id: uuid::Uuid) -> io::Result<Vec<u8>> {
    TURNS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&id)
        .ok_or_else(|| io::Error::other("Missing private snapshot for a migrating turn"))
}
