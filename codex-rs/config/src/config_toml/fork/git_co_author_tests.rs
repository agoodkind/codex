use crate::config_toml::ConfigToml;
use codex_model_provider_info::built_in_model_providers;
use codex_model_provider_info::merge_configured_model_providers;
use pretty_assertions::assert_eq;

#[test]
fn ag_git_co_author_preserves_builtin_provider_settings() {
    let builtins = built_in_model_providers(None);
    for (id, original) in &builtins {
        let config: ConfigToml = toml::from_str(&format!(
            r#"[model_providers.{id}]
git_co_author = "Helper <helper@example.org>""#
        ))
        .unwrap();
        let mut providers =
            merge_configured_model_providers(builtins.clone(), config.model_providers).unwrap();
        let mut merged = providers.remove(id).unwrap();
        assert_eq!(
            merged.git_co_author.take().unwrap().as_str(),
            "Helper <helper@example.org>"
        );
        assert_eq!(&merged, original);
    }
}

#[test]
fn ag_git_co_author_rejects_invalid_identities() {
    for author in [
        "",
        "Gemini",
        " <a@example.org>",
        "Gemini <a>",
        "Gemini <a@@example.org>",
        "Gemini <a@>",
        "Gemini <a@example.org> <b@example.org>",
        "Gemini\nOther <a@example.org>",
        "Gemini <a@example.org>\n",
    ] {
        let source = format!("[model_providers.gemini]\ngit_co_author = {author:?}");
        let error = toml::from_str::<ConfigToml>(&source).unwrap_err();
        assert!(error.to_string().contains("git_co_author"), "{error}");
    }
}
