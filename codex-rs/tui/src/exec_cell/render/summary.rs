use super::ExecCall;
use super::extract_bash_command;

pub(super) fn name(call: &ExecCall) -> String {
    if call.is_unified_exec_interaction() {
        return "terminal input".into();
    }
    let argv = call.command.as_slice();
    let script = match argv {
        [script] => Some(script.as_str()),
        _ => extract_bash_command(argv).map(|(_, script)| script),
    };
    let parsed = script.and_then(shlex::split);
    let args = parsed.as_deref().unwrap_or(argv);
    for arg in args {
        if arg.contains('=') || arg.starts_with('-') {
            continue;
        }
        let name = arg.rsplit(['/', '\\']).next().unwrap_or_default();
        if !matches!(name, "" | "env" | "sudo" | "time" | "command") {
            return name.to_owned();
        }
    }
    "shell".into()
}
