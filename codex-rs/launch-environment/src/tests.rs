//! [ag] Exercise shared terminal exports without changing process variables.
use super::*;

#[tokio::test]
async fn ag_active_tasks_keep_their_environment_across_launches() {
    publish(Variables::from([("PROJECT".into(), "first".into())]));
    let original = snapshot().unwrap();
    let task = scope(async {
        let read = capture_blocking(|| var("PROJECT").unwrap());
        tokio::task::spawn_blocking(read).await.unwrap()
    });
    publish(Variables::from([("PROJECT".into(), "second".into())]));
    assert_eq!(tokio::spawn(task).await.unwrap(), "first");
    assert_eq!(var("PROJECT").unwrap(), "second");
    let latest = snapshot().unwrap();
    assert_eq!(latest.revision(), original.revision() + 1);
    assert_eq!(publish(Variables::new()), latest.revision());
    assert_eq!(publish(latest.vars().clone()), latest.revision());
    assert_eq!(var("PROJECT").unwrap(), "second");
    assert!(var_os("PATH").is_none());
    assert!(!format!("{original:?}").contains("first"));
}

#[test]
fn ag_launch_merges_exports_and_protects_only_credentials() {
    let mut state = ManagedEnvironment::default();
    state.credentials.insert("PROVIDER".into());
    let first = state.merge(Variables::from([
        ("PROVIDER".into(), "one".into()),
        ("PROJECT".into(), "local".into()),
        ("PATH".into(), "/bin".into()),
    ]));
    let snapshot = state.current.clone().unwrap();
    for blank in ["", "  "] {
        let revision = state.merge(Variables::from([
            ("PROVIDER".into(), blank.into()),
            ("CODEX_THREAD_ID".into(), "private".into()),
            ("NODE_REPL_AUTH_TOKEN".into(), "private".into()),
        ]));
        assert_eq!(revision, first);
        assert!(Arc::ptr_eq(
            &snapshot.variables,
            &state.current.as_ref().unwrap().variables
        ));
    }
    let next = state.merge(Variables::from([
        ("PROJECT".into(), String::new()),
        ("EDITOR".into(), "vim".into()),
    ]));
    assert_eq!(next, first + 1);
    let vars = state.current.as_ref().unwrap().vars();
    assert_eq!(vars["PROJECT"], "");
    assert_eq!(vars["EDITOR"], "vim");
    assert_eq!(vars["PATH"], "/bin");
    assert_eq!(vars["PROVIDER"], "one");
    assert_eq!(vars.len(), 4);
    state.merge(Variables::from([("PROVIDER".into(), "two".into())]));
    assert_eq!(state.current.unwrap().vars()["PROVIDER"], "two");
    assert_eq!(snapshot.vars()["PROVIDER"], "one");
    assert_eq!(snapshot.vars()["PROJECT"], "local");
}
