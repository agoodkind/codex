use super::*;
use codex_push_policy::Reply;
use serde_json::Value;
use serde_json::json;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering::Relaxed;

fn key(call: &str) -> Key {
    Key {
        call: call.into(),
        repo: "fork/widgets".into(),
        branch: "feature/login".into(),
    }
}

#[tokio::test]
async fn ag_only_live_pushes_rebuild_damaged_review_matches() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let push = key("first");
    let calls = AtomicUsize::new(0);
    let lookup = || async {
        calls.fetch_add(1, Relaxed);
        Ok(Reply::Found(Some(review())))
    };
    cache::resolve(root, "chat", &push, true, None, lookup).await?;
    for file in std::fs::read_dir(root)? {
        let path = file?.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            std::fs::write(path, b"truncated")?;
        }
    }
    assert_eq!(
        cache::resolve(root, "chat", &push, false, None, lookup).await?,
        None
    );
    assert_eq!(calls.load(Relaxed), 1);
    std::fs::write(root.join("retry.json"), b"truncated")?;
    assert!(
        cache::resolve(root, "chat", &push, true, None, lookup)
            .await
            .is_err()
    );
    assert_eq!(calls.load(Relaxed), 1);
    std::fs::write(root.join("retry.json"), br#"{"expires":0,"review":null}"#)?;
    assert_eq!(
        cache::resolve(root, "chat", &push, true, None, lookup).await?,
        Some(review())
    );
    assert_eq!(calls.load(Relaxed), 2);
    Ok(())
}

fn review() -> Review {
    Review {
        title: "Add login".into(),
        url: "https://github.com/acme/widgets/pull/42".into(),
    }
}

#[test]
fn ag_github_push_requires_a_single_matching_source() {
    let row = json!({"headRepository":{"nameWithOwner":"Fork/widgets"},"headRefName":"feature/login","title":"Add login","url":review().url});
    let parse = |rows: Value| {
        github::parse(
            &key("p"),
            &json!({"data":{"repository":{"ref":{"associatedPullRequests":{"nodes":rows}}}}}),
            false,
        )
        .unwrap()
    };
    assert_eq!(parse(json!([row])), Reply::Found(Some(review())));
    assert_eq!(parse(json!([row, row])), Reply::Found(None));
    let mut other = row;
    other["headRepository"]["nameWithOwner"] = json!("other/widgets");
    assert_eq!(parse(json!([other])), Reply::Found(None));
    let public = json!([{"head":{"repo":{"full_name":"fork/widgets"},"ref":"feature/login"},"title":"Add login","html_url":review().url}]);
    assert_eq!(
        github::parse(&key("p"), &public, true).unwrap(),
        Reply::Found(Some(review()))
    );
}

#[tokio::test]
async fn ag_github_login_stops_after_an_answer_or_rate_limit() {
    for (stop, expected) in [(0, 1), (1, 2), (2, 3)] {
        let attempts = AtomicUsize::new(0);
        let reply = github::with_login(
            Some("environment".into()),
            || async { Ok(Some("stored".into())) },
            |token| {
                let i = attempts.fetch_add(1, Relaxed);
                assert_eq!(
                    token.as_deref(),
                    [Some("environment"), Some("stored"), None][i]
                );
                async move {
                    Ok((i == stop).then_some(if stop == 0 {
                        Reply::Limited(90)
                    } else {
                        Reply::Found(None)
                    }))
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(attempts.load(Relaxed), expected);
        assert_eq!(
            reply,
            if stop == 0 {
                Reply::Limited(90)
            } else {
                Reply::Found(None)
            }
        );
    }
}

#[tokio::test]
async fn ag_pushes_share_a_request_and_resume_without_network() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let calls = AtomicUsize::new(0);
    let request = || async {
        calls.fetch_add(1, Relaxed);
        Ok(Reply::Found(Some(review())))
    };
    let a = key("one");
    let b = key("two");
    let (one, two) = tokio::join!(
        cache::resolve(root, "a", &a, true, None, request),
        cache::resolve(root, "b", &b, true, None, request)
    );
    assert_eq!(one.unwrap(), Some(review()));
    assert_eq!(two.unwrap(), Some(review()));
    assert_eq!(
        cache::resolve(root, "a", &a, false, None, request)
            .await
            .unwrap(),
        Some(review())
    );
    assert_eq!(
        cache::resolve(root, "other", &a, false, None, request)
            .await
            .unwrap(),
        None
    );
    assert_eq!(calls.load(Relaxed), 1);
}

#[tokio::test]
async fn ag_github_retry_deadline_applies_to_other_branches() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let first = key("one");
    let second = Key {
        branch: "feature/logout".into(),
        ..key("two")
    };
    let limited = || async { Ok(Reply::Limited(i64::MAX)) };
    assert_eq!(
        cache::resolve(root, "a", &first, true, None, limited).await?,
        None
    );
    let unexpected = || async { panic!("another branch requested a lookup during a rate limit") };
    assert_eq!(
        cache::resolve(root, "b", &second, true, None, unexpected).await?,
        None
    );
    Ok(())
}
