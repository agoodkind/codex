use super::*;

#[derive(Default)]
struct Memory {
    branch: Option<Entry>,
    retry: Option<Entry>,
}

impl Cache for Memory {
    async fn read(&mut self, slot: Slot) -> Result<Option<Entry>> {
        Ok(match slot {
            Slot::Branch => self.branch.clone(),
            Slot::Retry => self.retry.clone(),
        })
    }

    async fn save(&mut self, slot: Slot, entry: Entry) -> Result<()> {
        match slot {
            Slot::Branch => self.branch = Some(entry),
            Slot::Retry => self.retry = Some(entry),
        }
        Ok(())
    }
}

#[tokio::test]
async fn ag_push_cache_expires_and_observes_shared_retry_time() -> Result<()> {
    let mut cache = Memory::default();
    let review = Review {
        title: "Add login".into(),
        url: "https://github.com/acme/widgets/pull/42".into(),
    };

    let miss = || async { Ok(Reply::Found(None)) };
    let found = || async { Ok(Reply::Found(Some(review.clone()))) };
    let unexpected = || async { panic!("unexpected lookup") };
    assert_eq!(resolve(&mut cache, None, miss, || 0).await?, None);
    assert_eq!(resolve(&mut cache, None, unexpected, || 29).await?, None);
    assert_eq!(
        resolve(&mut cache, None, found, || 30).await?,
        Some(review.clone())
    );
    assert_eq!(
        resolve(&mut cache, None, unexpected, || 329).await?,
        Some(review.clone())
    );
    let limited = || async { Ok(Reply::Limited(400)) };
    assert_eq!(resolve(&mut cache, None, limited, || 330).await?, None);
    cache.branch = None;
    assert_eq!(resolve(&mut cache, None, unexpected, || 399).await?, None);
    assert_eq!(
        resolve(&mut cache, None, found, || 400).await?,
        Some(review)
    );
    Ok(())
}

#[test]
fn ag_stored_push_evidence_takes_precedence_over_live_lookups() {
    let review = Review {
        title: "Add login".into(),
        url: "https://github.com/acme/widgets/pull/42".into(),
    };
    let snapshot = Entry {
        expires: 0,
        review: Some(review.clone()),
    };
    assert_eq!(
        PushLookup::select(Some(snapshot), true),
        PushLookup::Stored(Some(review.clone()))
    );
    assert_eq!(PushLookup::select(None, false), PushLookup::Stored(None));
    assert_eq!(PushLookup::select(None, true), PushLookup::Live);
    let mut known = review.clone();
    assert!(!review.supplements(Some(&known)));
    known.title.clear();
    assert!(review.supplements(Some(&known)));
    known.url.push('1');
    assert!(!review.supplements(Some(&known)));
}
