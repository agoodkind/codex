use super::*;

pub(crate) fn profile_files(environment: &EnvironmentSnapshot) -> EnvConfigFiles {
    let vars = environment.vars();
    let home = vars.get("HOME").map(PathBuf::from);
    let mut files = EnvConfigFiles::builder();
    for (kind, name, default) in [
        (EnvConfigFileKind::Config, "AWS_CONFIG_FILE", ".aws/config"),
        (
            EnvConfigFileKind::Credentials,
            "AWS_SHARED_CREDENTIALS_FILE",
            ".aws/credentials",
        ),
    ] {
        let path = match vars.get(name) {
            Some(path) => match (path.strip_prefix("~/"), &home) {
                (Some(relative), Some(home)) => Some(home.join(relative)),
                _ => Some(PathBuf::from(path)),
            },
            None => home
                .as_ref()
                .map(|dir| dir.join(default))
                .filter(|path| path.exists()),
        };
        files = match path {
            Some(path) => files.with_file(kind, path),
            None => files.with_contents(kind, ""),
        };
    }
    files.build()
}

pub(crate) fn sdk_environment_matches(environment: &EnvironmentSnapshot) -> bool {
    let relevant =
        |key: &str| key.starts_with("AWS_") || matches!(key, "HOME" | "SECRET_ACCESS_KEY");
    let vars = environment.vars();
    let mut count = 0;
    for (key, value) in std::env::vars_os() {
        if let Some(key) = key.to_str().filter(|key| relevant(key)) {
            count += 1;
            if vars
                .get(key)
                .is_none_or(|expected| std::ffi::OsStr::new(expected) != value.as_os_str())
            {
                return false;
            }
        }
    }
    count == vars.keys().filter(|key| relevant(key)).count()
}
