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
