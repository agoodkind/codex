use crate::Part;
use crate::Turn;
use std::borrow::Cow;

fn heading(script: &str) -> Option<String> {
    let mut results = Turn::default().detect(&[script.to_owned()], "match", None, 0, |line| {
        Cow::Borrowed(line)
    });
    let op = results.pop()?;
    let mut title = format!("{} ", op.verb);
    for part in op.parts {
        match part {
            Part::Name(name) => title.push_str(&name),
            Part::Text(text) => title.push_str(text),
            _ => panic!("unexpected search label"),
        }
    }
    Some(title)
}

#[test]
fn ag_ripgrep_labels_preserve_the_operation_and_scope() {
    for (command, expected) in [
        ("rg -n word src", "searched src for word"),
        ("rg word src tests", "searched src and tests for word"),
        ("rg -C 2 word lib.rs", "read context around word in lib.rs"),
        ("rg -A20 'fn resolve' lib.rs", "read lib.rs from fn resolve"),
        ("rg -in word src", "searched src for word ignoring case"),
        (
            "rg -l word src",
            "looked for files containing “word” in src",
        ),
        (
            "rg -i word src tests",
            "searched src and tests for word ignoring case",
        ),
        (
            "rg --context=3 word src tests",
            "read context around word in src and tests",
        ),
        (
            "rg word src tests --files-with-matches",
            "looked for files containing “word” in src and tests",
        ),
        (
            "rg word src tests -g '!*.snap'",
            "searched src and tests for word excluding *.snap",
        ),
        ("rg --glob '*.rs' word src", "searched *.rs in src for word"),
        ("rg --files src -g '*.rs'", "listed *.rs files in src"),
        (
            "rg --hidden --max-depth 2 -g '*.toml' word .",
            "searched *.toml in the current directory for word within 2 levels, including hidden files",
        ),
        ("rg -c word src", "counted lines matching word in src"),
        ("rg -B 2 word src", "read lines before word in src"),
        (
            "rg -C3 word src -g '!*.snap'",
            "read context around word in src excluding *.snap",
        ),
        (
            "rg -A 10 word src tests",
            "read lines after word in src and tests",
        ),
        (
            "rg word src -g '!test'",
            "searched src for word excluding test",
        ),
        (
            "rg --max-depth 2 -g '*.rs' word src",
            "searched *.rs in src for word within 2 levels",
        ),
        (
            r"rg -o 'https?://\S+' README.md",
            r"extracted matches for https?://\S+ from README.md",
        ),
        ("rg 'a|b' .", "searched the current directory for a or b"),
        ("rg -F 'a|b' .", "searched the current directory for a|b"),
        (r"rg 'a\|b' .", r"searched the current directory for a\|b"),
        ("rg '^a|b$' .", "searched the current directory for ^a|b$"),
        ("rg -e a -e b src", "searched src for a or b"),
        (
            "rg -- -n a b c d",
            "searched a, b, and 2 other paths for -n",
        ),
        ("rg --files -g AGENTS.md", "looked for AGENTS.md"),
    ] {
        assert_eq!(heading(command).as_deref(), Some(expected), "{command}");
    }
}

#[test]
fn ag_ripgrep_skips_ambiguous_arguments() {
    for command in [
        "rg -C nope term src",
        "rg -g",
        "rg $pattern src",
        "rg -f patterns src",
        "rg term -",
        "rg -cl term src",
        "rg term | head",
        "rg '$(echo)' $dir",
    ] {
        assert_eq!(heading(command), None, "{command}");
    }
}
