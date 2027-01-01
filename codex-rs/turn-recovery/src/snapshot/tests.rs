use super::*;

#[test]
fn ag_temporary_restart_ticket_expires_at_the_reservation_deadline() {
    let started = Instant::now();
    let lease = TemporaryRestart::reserve("ticket", started);
    assert_eq!(lease.active_ticket(started), Some("ticket"));
    assert_eq!(lease.active_ticket(started + RESTART_RESERVATION), None);
}
