use super::*;

#[test]
fn ag_verifies_uncached_notarization_once() -> Result<()> {
    let mut checks = 0;
    let mut lookups = 0;
    verify_with_ticket(
        || {
            checks += 1;
            Ok(checks == 2)
        },
        || {
            lookups += 1;
            Ok(())
        },
    )?;
    assert_eq!((checks, lookups), (2, 1));
    verify_with_ticket(|| Ok(true), || panic!("Ticket already available"))?;
    Ok(())
}

#[test]
fn ag_rejects_failed_notarization_and_invalid_signatures() {
    let mut checks = 0;
    let result = verify_with_ticket(
        || {
            checks += 1;
            Ok(false)
        },
        || anyhow::bail!("Ticket lookup failed"),
    );
    assert!(result.is_err());
    assert_eq!(checks, 1);
    assert!(verify_with_ticket(|| Ok(false), || Ok(())).is_err());
    assert!(
        verify_with_ticket(
            || anyhow::bail!("Damaged signature"),
            || panic!("Cannot repair a damaged signature with a ticket"),
        )
        .is_err()
    );
}
