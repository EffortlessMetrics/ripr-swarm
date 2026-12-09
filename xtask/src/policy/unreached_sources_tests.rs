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
    unreached_files(&files, &read).expect("scan runs")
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
fn bin_roots_and_unrelated_paths() {
    let unreached = run(&[
        ("crates/demo/src/lib.rs", ""),
        ("crates/demo/src/bin/tool.rs", "mod helper;\n"),
        ("crates/demo/src/bin/helper.rs", ""),
        ("crates/demo/tests/ignored.rs", ""),
    ]);
    // `helper.rs` is itself a bin root and `tests/` is not scanned.
    assert!(unreached.is_empty(), "{unreached:?}");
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
    assert!(unreached_files(&["README.md".to_string()], &read).is_err());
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
