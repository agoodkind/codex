#[test]
fn ag_only_valid_assignments_from_the_owner_compete_with_installed_packages() {
    let assignments = [(1, "0.1.0+ag.10"), (1, "invalid"), (2, "0.2.0+ag.1")];
    assert_eq!(
        super::newest(1, assignments.into_iter(), ["0.1.0+ag.9"].into_iter()),
        Some("0.1.0+ag.10")
    );
    assert_eq!(
        super::newest(1, assignments.into_iter(), ["0.1.0+ag.11"].into_iter()),
        Some("0.1.0+ag.11")
    );
    assert_eq!(
        super::newest(3, assignments.into_iter(), std::iter::empty()),
        None
    );
}
