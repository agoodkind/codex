use super::*;
use codex_protocol::launch_environment::EnvironmentSnapshot;
use std::collections::HashMap;

#[tokio::test]
async fn ag_git_uses_the_turn_environment_before_command_overrides() -> anyhow::Result<()> {
    let cwd = tempfile::tempdir()?;
    let cwd = &cwd;
    let read = |value: Option<&'static str>| async move {
        let mut vars = HashMap::from([("PATH".to_owned(), std::env::var("PATH")?)]);
        if let Some(value) = value {
            vars.extend(git_config_override_env([(
                "example.launch".into(),
                value.to_owned(),
            )]));
        }
        let turn = EnvironmentSnapshot::from_vars(vars);
        let args = ["config", "--get", "example.launch"];
        turn.scope(async {
            let output = crate::info::local_git_command(
                "git".as_ref(),
                &args,
                cwd.path(),
                crate::FsmonitorOverride::Disabled,
            )
            .output()
            .await?;
            let override_value = [(
                OsString::from("GIT_CONFIG_VALUE_0"),
                OsString::from("override"),
            )];
            if value.is_some() {
                let result = run_git(cwd.path(), args, Some(&override_value))?;
                assert_eq!(result.output.stdout, b"override\n");
            }
            Ok::<_, anyhow::Error>(output.stdout)
        })
        .await
    };
    assert_eq!(read(Some("one")).await?, b"one\n");
    assert_eq!(read(Some("two")).await?, b"two\n");
    assert!(read(None).await?.is_empty());
    Ok(())
}
