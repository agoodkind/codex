use std::io;

type Store = super::Store<()>;

#[test]
fn ag_dropping_the_queue_owner_releases_the_lock_with_a_duplicate_descriptor() -> io::Result<()> {
    let home = tempfile::tempdir()?;
    let path = home.path().join("queue.json");
    let owner = Store::open(path.clone())?;
    let duplicate = owner.lock.try_clone()?;
    assert!(matches!(
        Store::open(path.clone()),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock
    ));

    drop(owner);
    let _next_owner = Store::open(path)?;
    drop(duplicate);
    Ok(())
}

#[test]
fn ag_offline_storage_keeps_attachments_and_queue_changes_without_text() {
    use super::Contents;
    use super::Persistence;
    let empty = Contents::default();
    assert_eq!(empty.persistence(false, true), Persistence::Unchanged);
    assert_eq!(empty.persistence(false, false), Persistence::Clear);
    let queued = Contents {
        queued: true,
        ..Default::default()
    };
    assert_eq!(queued.persistence(true, true), Persistence::Save);
    for draft in [
        Contents {
            local_images: true,
            ..Default::default()
        },
        Contents {
            remote_images: true,
            ..Default::default()
        },
        Contents {
            pending_pastes: true,
            ..Default::default()
        },
    ] {
        assert_eq!(draft.persistence(false, false), Persistence::Save);
    }
}
