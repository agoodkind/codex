use super::github::Reply;
use super::*;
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
async fn ag_push_cache_expires_and_observes_shared_retry_time() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let branch = root.join("branch");
    let check = |now, answer| {
        cache::cached(
            root,
            branch.clone(),
            None,
            move || async move { Ok(answer) },
            move || now,
        )
    };
    assert_eq!(check(0, Reply::Found(None)).await.unwrap(), None);
    assert_eq!(check(29, Reply::Found(Some(review()))).await.unwrap(), None);
    assert_eq!(
        check(30, Reply::Found(Some(review()))).await.unwrap(),
        Some(review())
    );
    assert_eq!(
        check(329, Reply::Found(None)).await.unwrap(),
        Some(review())
    );
    assert_eq!(check(330, Reply::Limited(400)).await.unwrap(), None);
    assert_eq!(
        cache::cached(
            root,
            root.join("other"),
            None,
            || async { panic!("rate limited") },
            || 399
        )
        .await
        .unwrap(),
        None
    );
    assert_eq!(
        check(400, Reply::Found(Some(review()))).await.unwrap(),
        Some(review())
    );
}
