use super::*;

const RUST: &[LanguageId] = &[LanguageId::Rust];

fn entry(commit: &str, parents: &str, files: &[(&str, &str)]) -> String {
    let files: String = files
        .iter()
        .map(|(status, path)| format!("{status}\0{path}\0"))
        .collect();
    format!("\u{1}{commit} {parents}\0\n{files}")
}

fn base(entries: &[String], enabled: &[LanguageId]) -> Option<String> {
    newest_in_log(&entries.concat(), enabled).map(|found| found.base)
}

#[test]
fn the_newest_earlier_commit_with_production_source_is_named() {
    let log = [
        entry("aaa", "bbb", &[("M", "README.md")]),
        entry("bbb", "ccc", &[("M", "tests/api.rs"), ("D", "src/old.rs")]),
        entry(
            "ccc",
            "ddd eee",
            &[("M", "Cargo.toml"), ("M", "src/lib.rs")],
        ),
        entry("ddd", "fff", &[("M", "src/lib.rs")]),
    ];
    assert_eq!(
        newest_in_log(&log.concat(), RUST),
        Some(EarlierSourceCommit {
            commit: "ccc".to_string(),
            base: "HEAD~3".to_string(),
        })
    );
}

#[test]
fn a_commit_that_gives_no_range_is_not_named() {
    let docs = entry("aaa", "bbb", &[("M", "README.md")]);
    let source = [("M", "src/lib.rs")];
    // The last commit itself, a commit without a parent, no source at all.
    assert_eq!(base(&[entry("aaa", "bbb", &source)], RUST), None);
    assert_eq!(base(&[docs.clone(), entry("bbb", "", &source)], RUST), None);
    assert_eq!(base(&[docs.clone(), entry("bbb", "ccc", &[])], RUST), None);
    assert_eq!(base(&[], RUST), None);
    // An enabled language only.
    let python = [docs, entry("bbb", "ccc", &[("A", "app/main.py")])];
    assert_eq!(base(&python, RUST), None);
    assert_eq!(
        base(&python, &[LanguageId::Rust, LanguageId::Python]).as_deref(),
        Some("HEAD~2")
    );
}

#[test]
fn a_path_that_says_test_is_not_production_source() {
    let all = [LanguageId::Rust, LanguageId::Python, LanguageId::TypeScript];
    for (path, production) in [
        ("src/lib.rs", true),
        ("src/latest.ts", true),
        ("contest.py", true),
        ("src/tests.rs", false),
        ("crates/a/tests/api.rs", false),
        ("benches/speed.rs", false),
        ("test_app.py", false),
        ("app/conftest.py", false),
        ("src/a.test.ts", false),
        ("src/__tests__/a.ts", false),
        ("README.md", false),
    ] {
        assert_eq!(
            is_production_source(Path::new(path), &all),
            production,
            "{path}"
        );
    }
}
