use super::*;

fn run(entries: &[(&str, &str)]) -> Vec<String> {
    let files: Vec<String> = entries.iter().map(|(path, _)| path.to_string()).collect();
    let read = |path: &str| {
        entries
            .iter()
            .find(|(candidate, _)| *candidate == path)
            .map(|(_, text)| text.to_string())
            .ok_or_else(|| format!("missing {path}"))
    };
    unreached_files(&files, &read).unwrap_or_else(|err| vec![format!("scan error: {err}")])
}

#[test]
fn undeclared_file_is_reported_and_declared_file_is_not() {
    let unreached = run(&[
        ("crates/demo/src/lib.rs", "mod reached;\n"),
        ("crates/demo/src/reached.rs", "pub fn a() {}\n"),
        ("crates/demo/src/orphan_tests.rs", "fn t() {}\n"),
    ]);
    assert_eq!(
        unreached,
        vec!["crates/demo/src/orphan_tests.rs".to_string()]
    );
}

#[test]
fn declaring_the_orphan_clears_it() {
    let unreached = run(&[
        (
            "crates/demo/src/lib.rs",
            "mod reached;\n#[cfg(test)]\nmod orphan_tests;\n",
        ),
        ("crates/demo/src/reached.rs", ""),
        ("crates/demo/src/orphan_tests.rs", ""),
    ]);
    assert!(unreached.is_empty(), "{unreached:?}");
}

#[test]
fn nested_mod_rs_and_stem_directories_resolve() {
    let unreached = run(&[
        ("xtask/src/main.rs", "mod a;\nmod b;\n"),
        ("xtask/src/a/mod.rs", "mod c;\n"),
        ("xtask/src/a/c.rs", ""),
        ("xtask/src/b.rs", "mod d;\n"),
        ("xtask/src/b/d.rs", ""),
        // `d` lives under `b/`, not beside `b.rs`.
        ("xtask/src/d.rs", ""),
    ]);
    assert_eq!(unreached, vec!["xtask/src/d.rs".to_string()]);
}

#[test]
fn mod_inside_inline_module_resolves_under_the_inline_name() {
    let unreached = run(&[
        ("crates/demo/src/lib.rs", "mod outer {\n    mod inner;\n}\n"),
        ("crates/demo/src/outer/inner.rs", ""),
        ("crates/demo/src/inner.rs", ""),
    ]);
    assert_eq!(unreached, vec!["crates/demo/src/inner.rs".to_string()]);
}

#[test]
fn path_attribute_cfg_attr_path_and_include_reach_files() {
    let unreached = run(&[
        (
            "crates/demo/src/lib.rs",
            "#[cfg(test)]\n#[path = \"odd_name.rs\"]\nmod t;\n#[cfg_attr(unix, path = \"unix_impl.rs\")]\nmod u;\ninclude!(\"generated_part.rs\");\n",
        ),
        ("crates/demo/src/odd_name.rs", "mod child;\n"),
        // A `#[path]` file is mod-rs-like: its children sit beside it.
        ("crates/demo/src/child.rs", ""),
        ("crates/demo/src/unix_impl.rs", ""),
        ("crates/demo/src/generated_part.rs", ""),
        ("crates/demo/src/t.rs", ""),
    ]);
    assert_eq!(unreached, vec!["crates/demo/src/t.rs".to_string()]);
}

#[test]
fn bin_roots_reach_their_own_modules_and_tests_dir_is_not_scanned() {
    let unreached = run(&[
        ("crates/demo/src/lib.rs", ""),
        ("crates/demo/src/bin/x/main.rs", "mod y;\n"),
        ("crates/demo/src/bin/x/y.rs", ""),
        ("crates/demo/src/bin/x/stray.rs", ""),
        ("crates/demo/tests/ignored.rs", ""),
    ]);
    // Dropping bin roots would also flag `y.rs`; `stray.rs` stays flagged.
    assert_eq!(
        unreached,
        vec!["crates/demo/src/bin/x/stray.rs".to_string()]
    );
}

#[test]
fn mod_text_in_comments_and_strings_does_not_reach_files() {
    let unreached = run(&[
        (
            "crates/demo/src/lib.rs",
            "// mod orphan;\n/* mod orphan; */\nconst A: &str = \"mod orphan;\";\nconst B: &str = r#\"mod orphan;\"#;\n",
        ),
        ("crates/demo/src/orphan.rs", ""),
    ]);
    assert_eq!(unreached, vec!["crates/demo/src/orphan.rs".to_string()]);
}

#[test]
fn path_attribute_on_inline_module_resolves_under_the_inline_dir() {
    let unreached = run(&[
        (
            "crates/demo/src/lib.rs",
            "mod outer {\n    #[path = \"renamed.rs\"]\n    mod inner;\n}\n",
        ),
        ("crates/demo/src/outer/renamed.rs", ""),
        ("crates/demo/src/renamed.rs", ""),
    ]);
    assert_eq!(unreached, vec!["crates/demo/src/renamed.rs".to_string()]);
}

#[test]
fn path_attribute_inside_inline_module_of_non_mod_rs_file_uses_stem_dir() {
    let unreached = run(&[
        ("crates/demo/src/lib.rs", "mod b;\n"),
        (
            "crates/demo/src/b.rs",
            "mod outer {\n    #[path = \"z.rs\"]\n    mod inner;\n}\n",
        ),
        // base dir is `b/`, then the inline `outer/`.
        ("crates/demo/src/b/outer/z.rs", ""),
        ("crates/demo/src/outer/z.rs", ""),
        ("crates/demo/src/z.rs", ""),
    ]);
    assert_eq!(
        unreached,
        vec![
            "crates/demo/src/outer/z.rs".to_string(),
            "crates/demo/src/z.rs".to_string()
        ]
    );
}

#[test]
fn violations_with_flags_orphans_stale_and_reached_allowlist_entries() {
    let files: Vec<String> = [
        "crates/demo/src/lib.rs",
        "crates/demo/src/reached.rs",
        "crates/demo/src/orphan.rs",
        "crates/demo/src/kept.rs",
    ]
    .iter()
    .map(|path| path.to_string())
    .collect();
    let read = |path: &str| {
        Ok(match path {
            "crates/demo/src/lib.rs" => "mod reached;\n".to_string(),
            _ => String::new(),
        })
    };
    let allowlist = "# comment\n\ncrates/demo/src/kept.rs|kept on purpose\n";
    let found = violations_with(&files, &read, allowlist).unwrap_or_default();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found.iter().all(|v| v.contains("orphan.rs")), "{found:?}");

    let stale = "crates/demo/src/kept.rs|r\ncrates/demo/src/orphan.rs|r\ncrates/demo/src/reached.rs|r\ncrates/demo/src/gone.rs|r\n";
    let found = violations_with(&files, &read, stale).unwrap_or_default();
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found
            .iter()
            .any(|v| v.contains("reached.rs") && v.contains("now reaches"))
    );
    assert!(
        found
            .iter()
            .any(|v| v.contains("gone.rs") && v.contains("not a tracked file"))
    );
}

#[test]
fn allowlist_parsing_rejects_malformed_and_duplicate_lines() {
    assert_eq!(parse_allowlist("no-reason\n").ok(), None);
    assert_eq!(parse_allowlist("a.rs|\n").ok(), None);
    assert_eq!(parse_allowlist("a.rs|r\na.rs|s\n").ok(), None);
    assert_eq!(
        parse_allowlist("# c\na.rs | why\n").map(|map| map.len()),
        Ok(1)
    );
}

#[test]
fn report_flags_unlisted_and_stale_allowlist_entries() {
    let tracked: BTreeSet<&str> = ["crates/demo/src/x.rs", "crates/demo/src/y.rs"].into();
    let unreached = vec!["crates/demo/src/x.rs".to_string()];
    let mut allowed = BTreeMap::new();
    assert_eq!(report(&unreached, &allowed, &tracked).len(), 1);
    allowed.insert("crates/demo/src/x.rs".to_string(), "why".to_string());
    assert!(report(&unreached, &allowed, &tracked).is_empty());
    allowed.insert("crates/demo/src/y.rs".to_string(), "why".to_string());
    assert_eq!(report(&unreached, &allowed, &tracked).len(), 1);
    allowed.insert("crates/demo/src/gone.rs".to_string(), "why".to_string());
    assert_eq!(report(&unreached, &allowed, &tracked).len(), 2);
}

#[test]
fn zero_packages_is_an_error() {
    let read = |_: &str| Ok(String::new());
    assert_eq!(
        unreached_files(&["README.md".to_string()], &read).ok(),
        None
    );
}

#[test]
fn build_script_example_and_cross_package_path_attributes_reach_files() {
    let unreached = run(&[
        ("crates/demo/src/lib.rs", ""),
        (
            "crates/demo/build.rs",
            "#[path = \"src/record.rs\"]\nmod record;\n",
        ),
        ("crates/demo/src/record.rs", ""),
        (
            "xtask/examples/probe.rs",
            "#[path = \"../src/probe_impl.rs\"]\nmod probe_impl;\n",
        ),
        ("xtask/src/main.rs", ""),
        ("xtask/src/probe_impl.rs", "mod nested;\n"),
        ("xtask/src/nested.rs", ""),
        (
            "tools/repo-policy/src/lib.rs",
            "#[path = \"../../../xtask/src/shared.rs\"]\nmod shared;\n",
        ),
        ("xtask/src/shared.rs", ""),
    ]);
    // `nested.rs` sits beside the `#[path]` file (mod-rs-like), so `mod nested;`
    // resolves to `xtask/src/nested.rs`.
    assert!(unreached.is_empty(), "{unreached:?}");
}

#[test]
fn conditional_path_attribute_keeps_the_default_module_file_reached() {
    let unreached = run(&[
        (
            "crates/demo/src/lib.rs",
            "#[cfg_attr(feature = \"alt\", path = \"renamed.rs\")]\nmod foo;\n#[path = \"plain_target.rs\"]\nmod bar;\n",
        ),
        ("crates/demo/src/foo.rs", ""),
        ("crates/demo/src/renamed.rs", ""),
        ("crates/demo/src/plain_target.rs", ""),
        // An unconditional `#[path]` replaces the default file.
        ("crates/demo/src/bar.rs", ""),
    ]);
    assert_eq!(unreached, vec!["crates/demo/src/bar.rs".to_string()]);
}

#[test]
fn conditional_path_attribute_inside_inline_module_keeps_both_files_reached() {
    let unreached = run(&[
        (
            "crates/demo/src/lib.rs",
            "mod inl {\n    #[cfg_attr(unix, path = \"r.rs\")]\n    mod foo;\n}\n",
        ),
        ("crates/demo/src/inl/foo.rs", ""),
        ("crates/demo/src/inl/r.rs", ""),
        ("crates/demo/src/r.rs", ""),
    ]);
    assert_eq!(unreached, vec!["crates/demo/src/r.rs".to_string()]);
}
