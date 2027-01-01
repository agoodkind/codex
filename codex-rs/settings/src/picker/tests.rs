use super::*;

#[test]
fn ag_picker_distinguishes_accounts_and_skips_unnecessary_pages() {
    let labels = ["personal", "office"].map(|id| PickerProvider {
        id: id.into(),
        name: "Models".into(),
        account: Some(("Group".into(), "Account".into())),
    });
    let providers = Providers(&labels);
    let page = providers.root();
    assert!(matches!(&page, ProviderPage::Accounts(group) if group == "Group"));
    let (label, page) = providers.destination(&page, &labels[0], "Models");
    assert_eq!(label, "Account (personal)");
    assert!(page.includes(&labels[0]));
    assert!(!page.includes(&labels[1]));
    assert_eq!(
        providers.display_name(&labels[1]),
        "Group › Account (office)"
    );
    assert!(matches!(
        Providers(&labels[..1]).root(),
        ProviderPage::Models(_)
    ));
}

#[test]
fn ag_picker_uses_the_first_supported_effort() {
    use ReasoningEffort::High;
    use ReasoningEffort::Low;
    use ReasoningEffort::Medium;
    assert_eq!(
        default_effort(&[Low, Medium], Some(&High), Some(&Medium), &Low),
        Some(Medium)
    );
    assert_eq!(
        default_effort(&[High, Medium], Some(&High), Some(&Medium), &Low),
        Some(High)
    );
    assert_eq!(default_effort(&[], None, None, &Low), None);
}

#[test]
fn ag_provider_recovery_excludes_the_missing_active_provider() {
    let providers = ["active", "alternate"]
        .map(|id| PickerProvider {
            id: id.into(),
            name: id.into(),
            account: None,
        })
        .to_vec();
    assert!(selectable_providers(providers.clone(), "missing", false).is_empty());
    assert_eq!(
        selectable_providers(providers.clone(), "active", true),
        providers[1..]
    );
    assert_eq!(
        selectable_providers(providers.clone(), "active", false),
        providers
    );
}
