use super::*;
use Exchange::Call;
use Exchange::Other;
use Exchange::Output;

#[test]
fn ag_settings_and_command_preserve_distinct_percentage_formats() {
    for value in 0..=u8::MAX {
        let expected = (value <= 99).then_some(value);
        assert_eq!(settings_percentage(&value.to_string()), expected);
        assert_eq!(settings_percentage(&format!(" {value}% ")), expected);
        assert_eq!(
            parse_compact_keep_percent(&format!("--keep {value}%")),
            expected
        );
    }
    assert_eq!(settings_percentage(" +10% "), Some(10));
    assert_eq!(parse_compact_keep_percent(" --keep  000% "), Some(0));
    for value in [
        "--keep",
        "--keep 1",
        "--keep +1%",
        "--keep 5% extra",
        "1%",
        "--save 1%",
    ] {
        assert_eq!(parse_compact_keep_percent(value), None);
    }
    for value in ["%", "-1%", "1.5%", "256%", "1%%", "1 %"] {
        assert_eq!(settings_percentage(value), None);
        assert_eq!(parse_compact_keep_percent(&format!("--keep {value}")), None);
    }
}

#[test]
fn ag_suffix_keeps_only_contiguous_items_within_the_percentage() {
    let costs = [60, 0, 30, 0, 10];
    let boundary = |percent| suffix_boundary(percent, &costs, |_| false, std::convert::identity);
    assert_eq!(boundary(0), None);
    assert_eq!(boundary(9), None);
    assert_eq!(boundary(10), Some(4));
    assert_eq!(boundary(39), Some(4));
    assert_eq!(boundary(40), Some(2));
    assert_eq!(boundary(99), Some(2));
    assert_eq!(
        suffix_boundary(90, &[1, 98, 1], |_| false, std::convert::identity),
        Some(2)
    );
}

#[test]
fn ag_suffix_stops_at_checkpoints_and_skips_empty_tails() {
    let costs = [60, 10, 0, 10, 0];
    assert_eq!(
        suffix_boundary(99, &costs, |i| i == 2, std::convert::identity),
        Some(3)
    );
    assert_eq!(
        suffix_boundary(99, &costs, |i| i == 3, std::convert::identity),
        None
    );
    assert_eq!(
        suffix_boundary(99, &[0, 0], |_| false, std::convert::identity),
        None
    );
}

#[test]
fn ag_parallel_exchanges_keep_each_call_with_its_own_output_kind() {
    let function = ("function", "same");
    let search = ("search", "same");
    let events = [
        Other,
        Call(function),
        Call(search),
        Output(search),
        Output(function),
        Other,
    ];
    let cut = suffix_boundary(
        40,
        &[60, 10, 10, 10, 10, 10],
        |_| false,
        |cut| complete_exchange_boundary(events.into_iter(), cut),
    );
    assert_eq!(cut, Some(5));
    let unfinished = [Other, Call(function), Output(search), Other];
    assert_eq!(complete_exchange_boundary(unfinished.into_iter(), 2), 4);
}

#[test]
fn ag_suffix_requires_positive_cost_after_finishing_an_exchange() {
    let events = [Other, Call("a"), Output("a"), Other];
    let cut = suffix_boundary(
        10,
        &[80, 10, 10, 0],
        |_| false,
        |cut| complete_exchange_boundary(events.into_iter(), cut),
    );
    assert_eq!(cut, None);
}

#[test]
fn ag_reusable_background_work_requires_provider_and_retention_to_match() {
    let previous = BackgroundSettings {
        keep_percent: 40,
        provider_id: "first".into(),
    };
    assert!(previous.matches("first", || 40));
    assert!(!previous.matches("first", || 0));
    assert!(!previous.matches("second", || 40));
}

#[test]
fn ag_oversized_history_retries_at_half_then_zero() {
    let mut retention = Retention::new(51, Some(120), Some(100));
    assert!(retention.fits(|| 99));
    assert!(!retention.fits(|| 100));
    assert_eq!(
        retention.after_rejection(Attempt::Background),
        Retry::Reduced(25)
    );
    assert_eq!(retention.keep_percent(), 25);
    assert!(!retention.fits(|| 101));
    assert_eq!(
        retention.after_rejection(Attempt::Foreground),
        Retry::Reduced(0)
    );
    assert!(retention.fits(|| panic!("ordinary compaction must skip estimation")));
    assert_eq!(
        retention.after_rejection(Attempt::Foreground),
        Retry::ConversationChanged
    );
}

#[test]
fn ag_only_stale_background_results_allow_an_unchanged_foreground_retry() {
    let mut retention = Retention::new(40, None, None);
    assert!(retention.fits(|| panic!("unlimited compaction must skip estimation")));
    assert_eq!(
        retention.after_rejection(Attempt::Background),
        Retry::Foreground
    );
    assert_eq!(retention.keep_percent(), 40);
    assert_eq!(
        retention.after_rejection(Attempt::Foreground),
        Retry::ConversationChanged
    );
}

#[test]
fn ag_context_window_caps_retention_even_with_a_larger_total_limit() {
    let mut retention = Retention::new(1, Some(50), Some(100));
    assert!(!retention.fits(|| 50));
    assert_eq!(
        retention.after_rejection(Attempt::Foreground),
        Retry::Reduced(0)
    );
    assert!(retention.fits(|| 100));
}

#[test]
fn pending_input_waits_for_synchronous_admission() {
    assert_eq!(
        before_sampling(7, || true, false, || false),
        CompactionFallback::BeforeInput(7),
    );
    assert_eq!(
        before_sampling(7, || true, true, || true),
        CompactionFallback::Foreground,
    );
    assert_eq!(
        before_sampling(7, || true, false, || true),
        CompactionFallback::Skip,
    );
}

#[test]
fn pending_input_after_compaction_still_obeys_the_full_window_limit() {
    let policy = PendingInputPolicy::FullWindowAndScope { buffered_limit: 80 };
    assert!(policy.reaches_limit(90, Some(200), 5, Some(70), 75, false));
    assert!(!policy.reaches_limit(90, Some(200), 5, Some(70), 75, true));
    assert!(policy.reaches_limit(125, Some(200), 5, Some(70), 75, true));
}

#[test]
fn downshift_obeys_full_window_and_total_scope_boundaries() {
    assert!(!requires_downshift(true, 200, 100, 75, Some(75)));
    assert!(requires_downshift(true, 200, 100, 76, Some(75)));
    assert!(!requires_downshift(true, 200, 100, 99, None));
    assert!(requires_downshift(true, 200, 100, 100, None));
    assert!(!requires_downshift(false, 200, 100, 100, None));
    assert!(!requires_downshift(true, 100, 100, 100, None));
}

#[test]
fn ag_window_limits_keep_buffered_and_full_thresholds_independent() {
    let limits = WindowLimits::calculate(170, Some(200), 90, 45, Some(40), 10, 90);
    assert_eq!(limits.full_context_window_limit, Some(180));
    assert_eq!(limits.base_window_tokens_remaining, Some(0));
    assert_eq!(limits.buffered_auto_compact_limit, Some(50));
    assert!(!limits.token_limit_reached);
    assert!(!limits.full_context_window_limit_reached);
    assert!(limits.turn_end_compaction_threshold_reached);

    let hard_limit = WindowLimits::calculate(180, Some(200), 90, 0, Some(40), 10, 0);
    assert!(hard_limit.token_limit_reached);
    assert!(hard_limit.full_context_window_limit_reached);
    assert!(!hard_limit.turn_end_compaction_threshold_reached);
}
