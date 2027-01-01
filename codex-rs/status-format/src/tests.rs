use super::ForkNotice;
use super::ForkStatus;
use super::Palette;
use super::providers::Readings;
use codex_protocol::protocol::ProviderLimit;
use codex_protocol::protocol::ProviderRateLimits;

#[test]
fn ag_header_selects_the_release_list_and_links_the_upstream_version() {
    let status = ForkStatus {
        notice: ForkNotice::Building("0.1.0".to_owned()),
        upstream: Some("0.1.0".to_owned()),
        link: Some((
            "PR #1".to_owned(),
            "https://github.com/agoodkind/codex/pull/1".to_owned(),
        )),
        ..Default::default()
    };
    let mut links = Vec::new();
    status.write_header(&Palette::default(), &mut |span, destination| {
        if let Some(url) = destination {
            links.push((span.content.to_string(), url.to_owned()));
        }
    });
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].0, "update");
    assert!(links[0].1.contains("fork-release.yml"));
    assert_eq!(links[1].0, "v0.1.0");
    assert_eq!(links[1].1, "https://github.com/agoodkind/codex/pull/1");
}

#[test]
fn ag_older_reading_cannot_replace_a_newer_provider_limit() {
    let mut readings = Readings::default();
    let snapshot = |observed_at_ms, remaining| ProviderRateLimits {
        provider: "work".to_owned(),
        model: "chat".to_owned(),
        observed_at_ms,
        requests: Some(ProviderLimit {
            limit: Some(100),
            remaining: Some(remaining),
            resets_at_ms: Some(5_000),
        }),
        ..Default::default()
    };
    let warnings = readings
        .record(snapshot(2, 4), Some("Work"), 3)
        .expect("fresh limits");
    assert_eq!(
        warnings,
        ["Work · Request limit 4% left. Resets in 5 seconds"]
    );
    assert!(readings.record(snapshot(1, 0), Some("Work"), 3).is_none());
    assert_eq!(readings.rows("work", 3)[1].1.remaining, Some(4.0));
    assert_eq!(readings.rows("work", 5_000)[1].1.text, "Expired");
}

#[test]
fn ag_footer_yields_spacing_to_questions_and_approvals() {
    let layout = crate::FooterLayout::resolve(true, true, true, true, true, None, false);
    assert!(layout.activity_before_previews);
    assert!(layout.approvals_before_input);
    assert!(!layout.activity_before_composer);
    assert!(layout.move_command_popup_above_composer);
    assert_eq!(layout.separator_flex, 1);
    assert_eq!(layout.content_flex, 0);
}

#[test]
fn ag_weekly_provider_limits_prefer_the_first_matching_window() {
    use super::providers::weekly_window;
    let duration = |id: &u8| (*id > 0).then(|| "weekly".to_owned());
    assert_eq!(weekly_window(false, Some(1), Some(2), duration), None);
    assert_eq!(weekly_window(true, Some(1), Some(2), duration), Some(1));
    assert_eq!(weekly_window(true, Some(0), Some(2), duration), Some(2));
    assert_eq!(weekly_window(true, None, Some(0), duration), None);
}
