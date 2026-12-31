use super::*;

fn directory(args: &[&str]) -> Option<PathBuf> {
    let command = args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
    repository(&command, PathBuf::from("parent"))
}

#[test]
fn ag_capture_uses_the_directory_of_a_single_git_command() {
    assert_eq!(
        directory(&["git", "-C", "repo", "-c", "color.ui=false", "push"]),
        Some(PathBuf::from("parent").join("repo")),
    );
    assert_eq!(
        directory(&["gh", "pr", "create"]),
        Some(PathBuf::from("parent"))
    );
    assert_eq!(directory(&["git", "--work-tree=other", "merge"]), None);
    assert_eq!(
        directory(&["bash", "-lc", "git push && git checkout other"]),
        None
    );
}
