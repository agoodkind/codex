#[test]
fn ag_distinguishes_negative_results_from_execution_errors() {
    for (script, code, output, expected) in [
        ("rg sample src", 1, "", "found no matches"),
        (
            "rg sample src",
            2,
            "rg: src: No such file or directory",
            "tried to search files (path not found, exit 2)",
        ),
        (
            "git merge-base --is-ancestor topic main",
            1,
            "",
            "checked ancestry: topic is not an ancestor of main",
        ),
        (
            "gh pr view",
            1,
            "no pull requests found for branch test",
            "found no matching pull request",
        ),
        ("gh pr checks 42", 8, "", "pull request checks pending"),
        (
            "env MODE=x cargo check",
            101,
            "error[E1234]: private",
            "tried to run cargo check (compilation failed, exit 101)",
        ),
        (
            "ssh host whoami",
            255,
            "Permission denied",
            "tried to run a remote command (permission denied, exit 255)",
        ),
        (
            "curl https://example.org",
            28,
            "",
            "tried to send a request (request timed out, exit 28)",
        ),
    ] {
        let result = super::attempt(&[script.to_string()], code, output).expect("label");
        let mut label = result.verb.to_owned();
        if !result.parts.is_empty() {
            label.push(' ')
        }
        for part in result.parts {
            match part {
                super::super::Part::Text(t) => label.push_str(t),
                super::super::Part::Name(t) => label.push_str(&t),
                _ => panic!("unexpected link"),
            }
        }
        assert_eq!(label, expected);
    }
}

use super::activity;
#[test]
fn ag_redirected_reads_preserve_the_target() {
    let title = |cmd: &str| activity(&[cmd.to_owned()]).map(|o| o.verb);
    assert_eq!(
        title(
            "gh api repos/terrakube-io/terrakube/releases --jq '[.[] | .tag_name]' > ../live.json"
        ),
        Some("viewed")
    );
    assert_eq!(
        title("git show HEAD:.github/renovate.json > ../before.json"),
        Some("read")
    );
    assert_eq!(title("gh api repos/acme/app/releases -f tag_name=v1"), None);
    assert_eq!(title("gh api -X DELETE repos/acme/app/releases/1"), None);
    assert_eq!(title("git status | cat"), None);
    assert_eq!(
        title("env MODE=dev ssh host git status"),
        Some("checked working tree status")
    );
}
