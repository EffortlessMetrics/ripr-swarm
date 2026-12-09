#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::*;
use std::collections::BTreeMap;

fn chain(files: &[(&str, &str)], start: &str) -> Option<Vec<String>> {
    chain_confirmed(files, start, |_| true)
}

fn chain_confirmed(
    files: &[(&str, &str)],
    start: &str,
    confirms_root: impl Fn(&Path) -> bool,
) -> Option<Vec<String>> {
    let trees: BTreeMap<PathBuf, ast::SourceFile> = files
        .iter()
        .map(|(path, text)| {
            let parse = ast::SourceFile::parse(text, ra_ap_syntax::Edition::CURRENT);
            (PathBuf::from(path), parse.tree())
        })
        .collect();
    enclosing_module_files(
        Path::new(start),
        |path| trees.get(path).cloned(),
        confirms_root,
    )
    .map(|files| {
        files
            .iter()
            .map(|tree| tree.syntax().text().to_string())
            .collect()
    })
}

fn root_of_a() -> &'static str {
    "mod a;\n"
}

#[test]
fn a_test_module_file_reads_the_crate_root_that_declares_it() {
    let root = "mod tests;\npub fn f() {}\n";
    assert_eq!(
        chain(
            &[("src/lib.rs", root), ("src/tests.rs", "")],
            "src/tests.rs"
        ),
        Some(vec![root.to_string()])
    );
}

// A crate root declares `mod tests;` beside itself, so `src/lib/tests.rs`
// below a `src/lib.rs` that nothing declares has no known parent: here
// `src/lib.rs` is really `mod src { pub mod lib; }` of a package-level
// `lib.rs` (`[lib] path = "lib.rs"`), whose textual macros reach the
// test. A `src/lib.rs` that `src/main.rs` declares as `mod lib;` is a
// module file, and the chain climbs through it to the binary root.
#[test]
fn a_crate_root_name_reached_as_a_stem_parent_is_not_the_root() {
    let lib = "mod tests;\npub fn f() {}\n";
    assert_eq!(
        chain(
            &[
                (
                    "lib.rs",
                    "macro_rules! assert_eq { ($a:expr, $b:expr) => {}; }\nmod src { pub mod lib; }\n"
                ),
                ("src/lib.rs", lib),
                ("src/lib/tests.rs", "")
            ],
            "src/lib/tests.rs"
        ),
        None
    );
    assert_eq!(
        chain(
            &[("src/lib.rs", lib), ("src/lib/tests.rs", "")],
            "src/lib/tests.rs"
        ),
        None
    );
    let main = "mod lib;\n";
    assert_eq!(
        chain(
            &[
                ("src/main.rs", main),
                ("src/lib.rs", lib),
                ("src/lib/tests.rs", "")
            ],
            "src/lib/tests.rs"
        ),
        Some(vec![lib.to_string(), main.to_string()])
    );
    // The ordinary layout keeps its root.
    assert_eq!(
        chain(&[("src/lib.rs", lib), ("src/tests.rs", "")], "src/tests.rs"),
        Some(vec![lib.to_string()])
    );
}

// `#[path = "tests.rs"] mod tests;` in `src/lib.rs` may load the same
// `src/tests.rs` that `src/main.rs` declares plainly, so `src/main.rs`
// alone does not settle the parent; a single plain declarer still does.
#[test]
fn a_path_moved_declaration_beside_a_plain_declarer_ends_the_chain() {
    let main = "mod tests;\n";
    for moved in [
        "#[path = \"tests.rs\"]\nmod tests;\n",
        "#[cfg_attr(test, path = \"tests.rs\")]\nmod tests;\n",
    ] {
        assert_eq!(
            chain(
                &[
                    ("src/lib.rs", moved),
                    ("src/main.rs", main),
                    ("src/tests.rs", "")
                ],
                "src/tests.rs"
            ),
            None,
            "{moved}"
        );
    }
    assert_eq!(
        chain(
            &[
                ("src/lib.rs", "pub fn f() {}\n"),
                ("src/main.rs", main),
                ("src/tests.rs", "")
            ],
            "src/tests.rs"
        ),
        Some(vec![main.to_string()])
    );
}

#[test]
fn a_raw_attribute_spelling_names_the_same_attribute() {
    let tree = ast::SourceFile::parse(
        "#[r#macro_use]\nmod a;\n#[macro_use]\nmod b;\n#[r#path = \"x.rs\"]\nmod c;\n",
        ra_ap_syntax::Edition::CURRENT,
    )
    .tree();
    let names: Vec<String> = tree
        .items()
        .filter_map(|item| match item {
            ast::Item::Module(module) => module.attrs().next(),
            _ => None,
        })
        .map(|attr| attribute_name(&attr))
        .collect();
    assert_eq!(names, ["macro_use", "macro_use", "path"]);
}

#[test]
fn cfg_and_doc_attributes_keep_default_resolution() {
    let root = "#[cfg(test)]\n#[doc = \"happy path tests\"]\nmod tests;\n";
    assert_eq!(
        chain(
            &[("src/lib.rs", root), ("src/tests.rs", "")],
            "src/tests.rs"
        ),
        Some(vec![root.to_string()])
    );
}

#[test]
fn a_nested_module_file_reads_every_enclosing_file_up_to_the_root() {
    let root = "mod a;\n";
    let a = "mod tests;\n";
    assert_eq!(
        chain(
            &[
                ("src/lib.rs", root),
                ("src/a.rs", a),
                ("src/a/tests.rs", "")
            ],
            "src/a/tests.rs"
        ),
        Some(vec![a.to_string(), root.to_string()])
    );
    assert_eq!(
        chain(
            &[
                ("src/lib.rs", root),
                ("src/a/mod.rs", a),
                ("src/a/tests/mod.rs", "")
            ],
            "src/a/tests/mod.rs"
        ),
        Some(vec![a.to_string(), root.to_string()])
    );
}

#[test]
fn a_path_attribute_an_inline_declaration_or_two_declarers_end_the_chain() {
    assert_eq!(
        chain(
            &[("src/lib.rs", "#[path = \"tests.rs\"]\nmod tests;\n")],
            "src/tests.rs"
        ),
        None
    );
    assert_eq!(
        chain(
            &[("src/lib.rs", "mod outer { mod tests; }\n")],
            "src/tests.rs"
        ),
        None
    );
    assert_eq!(
        chain(
            &[
                ("src/lib.rs", "mod tests;\n"),
                ("src/main.rs", "mod tests;\n")
            ],
            "src/tests.rs"
        ),
        None
    );
    assert_eq!(
        chain(
            &[(
                "src/lib.rs",
                "#[cfg_attr(unix, path = \"t.rs\")]\nmod tests;\n"
            )],
            "src/tests.rs"
        ),
        None
    );
    assert_eq!(
        chain(&[("src/lib.rs", "mod other;\n")], "src/tests.rs"),
        None
    );
    // A stale `a.rs` beside the inline `mod a { mod tests; }` that
    // really declares the test file is not taken as its parent.
    assert_eq!(
        chain(
            &[
                ("src/lib.rs", "mod a { mod tests; }\n"),
                ("src/a.rs", "mod tests;\n"),
                ("src/a/tests.rs", ""),
            ],
            "src/a/tests.rs"
        ),
        None
    );
    // A nested `lib.rs` declared as `mod lib;` is a module file, not a
    // crate root, and is followed to the file that declares it.
    let parent = "mod lib;\n";
    assert_eq!(
        chain(
            &[
                ("src/lib.rs", root_of_a()),
                ("src/a.rs", parent),
                ("src/a/lib.rs", "mod tests;\n")
            ],
            "src/a/lib.rs"
        ),
        Some(vec![parent.to_string(), root_of_a().to_string()])
    );
    assert_eq!(
        chain(
            &[("src/a.rs", "#[path = \"x.rs\"]\nmod lib;\n")],
            "src/a/lib.rs"
        ),
        None
    );
    // A `lib.rs` outside `src/` declared from an inline module is not a
    // crate root either, so the chain through it is unknown.
    assert_eq!(
        chain(
            &[
                ("src/lib.rs", "mod a { mod lib; }\n"),
                ("src/a/lib.rs", "mod tests;\n"),
                ("src/a/lib/tests.rs", "")
            ],
            "src/a/lib/tests.rs"
        ),
        None
    );
    // Nor is a `lib.rs` under a nested `src` directory, or an
    // undeclared file under a `tests` module directory inside `src`.
    assert_eq!(
        chain(
            &[
                ("src/lib.rs", "mod src { mod lib; }\n"),
                ("src/src/lib.rs", "mod tests;\n"),
                ("src/src/lib/tests.rs", "")
            ],
            "src/src/lib/tests.rs"
        ),
        None
    );
    assert_eq!(
        chain(
            &[
                ("src/lib.rs", "mod tests { mod x; }\n"),
                ("src/tests/x.rs", "")
            ],
            "src/tests/x.rs"
        ),
        None
    );
    // A root the manifest does not confirm is not one: `tests/src/lib.rs`
    // declared from an inline `mod src { mod lib; }` in `tests/it.rs`
    // has the shape of a crate root but no package of its own.
    let inline_src = [
        ("tests/it.rs", "mod src { mod lib; }\n"),
        ("tests/src/lib.rs", "mod tests;\n"),
        ("tests/src/lib/tests.rs", ""),
    ];
    let package_roots = |path: &Path| path == Path::new("tests/it.rs");
    assert_eq!(
        chain_confirmed(&inline_src, "tests/src/lib/tests.rs", package_roots),
        None
    );
    assert_eq!(
        chain_confirmed(&[], "tests/it.rs", package_roots),
        Some(Vec::new())
    );
    assert_eq!(chain_confirmed(&[], "src/lib.rs", package_roots), None);
    // A sibling target root that mounts the file as a module is seen.
    let all = ast::SourceFile::parse("mod it;\n", ra_ap_syntax::Edition::CURRENT).tree();
    assert!(declares_module_named(&all, "it"));
    let nested =
        ast::SourceFile::parse("mod a { mod r#it {} }\n", ra_ap_syntax::Edition::CURRENT).tree();
    assert!(declares_module_named(&nested, "it"));
    assert!(!declares_module_named(&all, "cases"));
    // A target root named after its stem resolves its own `mod cases;`
    // beside itself, so `tests/it/cases.rs` is not its module.
    assert_eq!(
        chain(
            &[("tests/it.rs", "mod cases;\n"), ("tests/it/cases.rs", "")],
            "tests/it/cases.rs"
        ),
        None
    );
    // A crate root has no enclosing files, and its chain is known.
    assert_eq!(chain(&[], "src/lib.rs"), Some(Vec::new()));
    assert_eq!(chain(&[], "tests/it.rs"), Some(Vec::new()));
    assert_eq!(chain(&[], "src/bin/tool.rs"), Some(Vec::new()));
    assert_eq!(chain(&[], "src/bin/tool/main.rs"), Some(Vec::new()));
    assert_eq!(chain(&[], "crates/x/src/main.rs"), Some(Vec::new()));
    // A module directory named `tests` is followed to its declarer.
    let root = "mod tests;\n";
    let tests_mod = "mod helpers;\n";
    assert_eq!(
        chain(
            &[("src/lib.rs", root), ("src/tests/mod.rs", tests_mod)],
            "src/tests/helpers.rs"
        ),
        Some(vec![tests_mod.to_string(), root.to_string()])
    );
}
