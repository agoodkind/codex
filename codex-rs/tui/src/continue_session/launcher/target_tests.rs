use super::*;

#[test]
fn ag_remote_sessions_only_launch_in_their_multiplexer() {
    let env = |key: &str| match key {
        "SSH_TTY" => Some("tty".into()),
        "TMUX" => Some("socket,123,42".into()),
        _ => None,
    };
    assert!(select(TerminalName::Rex, None, env, &[]).unwrap().is_none());
    let mux = Some(Multiplexer::Tmux { version: None });
    assert!(matches!(
        select(TerminalName::Rex, mux, env, &[]),
        Ok(Some(Target::Tmux(42)))
    ));
}
