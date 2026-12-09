#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::facts"))]
use super::*;

const GENERATOR: &str = "macro_rules! t { ($n:ident) => { #[test] fn $n() {} }; }\n";

fn visibility(files: &[(&str, &str)]) -> MacroVisibility {
    MacroVisibility::new(
        files
            .iter()
            .map(|(path, text)| (PathBuf::from(path), Arc::<str>::from(*text))),
    )
}

fn defines_t(text: &str) -> bool {
    text.starts_with("macro_rules! t ")
}

const EXPORTED: &str =
    "#[macro_export]\nmacro_rules! t { ($n:ident) => { #[test] fn $n() {} }; }\n";

fn path_imported(files: &[(&str, &str)], file: &str) -> (String, Vec<String>) {
    let imported = visibility(files).imported_macros(Path::new(file));
    (imported.definitions, imported.path_imports)
}

#[test]
fn an_exported_macro_named_by_path_resolves_in_its_crate() {
    let files = [
        ("src/lib.rs", "mod macros;\nmod cases;\n"),
        ("src/macros.rs", EXPORTED),
        ("src/cases.rs", "use crate::t;\nt!(a);\n"),
    ];
    let (definitions, path_imports) = path_imported(&files, "src/cases.rs");
    assert!(defines_t(&definitions) || definitions.contains("macro_rules! t "));
    assert_eq!(path_imports, vec!["t".to_string()]);
    // The defining file names nothing by path.
    assert_eq!(
        path_imported(&files, "src/macros.rs").1,
        Vec::<String>::new()
    );
}

#[test]
fn a_crate_path_call_resolves_without_an_import_but_a_bare_call_does_not() {
    let lib = ("src/lib.rs", "mod macros;\nmod cases;\n");
    let files = [
        lib,
        ("src/macros.rs", EXPORTED),
        ("src/cases.rs", "crate::t!(a);\ncrate :: t!(b);\n"),
    ];
    let imported = visibility(&files).imported_macros(Path::new("src/cases.rs"));
    assert!(imported.definitions.contains("macro_rules! t "));
    assert_eq!(imported.blanked_prefixes.len(), 2);
    assert!(imported.path_imports.is_empty());
    let bare = [
        lib,
        ("src/macros.rs", EXPORTED),
        ("src/cases.rs", "crate::t!(a);\nt!(b);\n"),
    ];
    assert_eq!(
        visibility(&bare).imported_macros(Path::new("src/cases.rs")),
        ImportedMacros::default()
    );
    let nested = [
        lib,
        ("src/macros.rs", EXPORTED),
        ("src/cases.rs", "fn f() { crate::t!(a); }\n"),
    ];
    assert_eq!(
        visibility(&nested).imported_macros(Path::new("src/cases.rs")),
        ImportedMacros::default()
    );
}

#[test]
fn an_exported_macro_of_another_crate_is_not_a_second_definition() {
    let files = [
        ("a/src/lib.rs", "mod macros;\nmod cases;\n"),
        ("a/src/macros.rs", EXPORTED),
        ("a/src/cases.rs", "use crate::t;\nt!(a);\n"),
        ("b/src/lib.rs", "mod macros;\n"),
        ("b/src/macros.rs", EXPORTED),
    ];
    assert_eq!(
        path_imported(&files, "a/src/cases.rs").1,
        vec!["t".to_string()]
    );
}

#[test]
fn a_path_import_that_is_not_exactly_one_plain_export_refuses() {
    let cases = "use crate::t;\nt!(a);\n";
    let lib = "mod macros;\nmod other;\nmod cases;\n";
    let refused = |macros: &str, other: &str| {
        let files = [
            ("src/lib.rs", lib),
            ("src/macros.rs", macros),
            ("src/other.rs", other),
            ("src/cases.rs", cases),
        ];
        path_imported(&files, "src/cases.rs")
    };
    let none = (String::new(), Vec::<String>::new());
    // A second macro of the name anywhere in the crate.
    assert_eq!(refused(EXPORTED, GENERATOR), none, "second definition");
    assert_eq!(refused(EXPORTED, EXPORTED), none, "second export");
    // Not exported: `use crate::t` cannot name it.
    assert_eq!(refused(GENERATOR, "fn f() {}\n"), none, "not exported");
    // An export the scope cannot list can define the name too.
    let hidden = "mod inner {\n    #[macro_export]\n    macro_rules! t { ($n:ident) => { #[test] fn $n() {} }; }\n}\n";
    assert_eq!(refused(EXPORTED, hidden), none, "export inside a module");
    let gated = "#[cfg(feature = \"x\")]\n#[macro_export]\nmacro_rules! t { () => {} }\n";
    assert_eq!(refused(EXPORTED, gated), none, "cfg'd export");
    let local = "#[macro_export(local_inner_macros)]\nmacro_rules! t { () => {} }\n";
    assert_eq!(refused(local, "fn f() {}\n"), none, "export with arguments");
}

#[test]
fn a_path_import_needs_top_level_calls_and_a_declared_definer() {
    let lib = "mod macros;\nmod cases;\n";
    let nested = "use crate::t;\nmod tests { t!(a); }\n";
    let files = [
        ("src/lib.rs", lib),
        ("src/macros.rs", EXPORTED),
        ("src/cases.rs", nested),
    ];
    assert_eq!(
        path_imported(&files, "src/cases.rs"),
        (String::new(), Vec::new()),
        "a child module does not see the import"
    );
    let cases = "use crate::t;\nt!(a);\n";
    for declaration in [
        "#[cfg(feature = \"x\")]\nmod macros;\nmod cases;\n",
        "#[path = \"macros.rs\"]\nmod macros;\nmod cases;\n",
        "mod cases;\n",
    ] {
        let files = [
            ("src/lib.rs", declaration),
            ("src/macros.rs", EXPORTED),
            ("src/cases.rs", cases),
        ];
        assert_eq!(
            path_imported(&files, "src/cases.rs"),
            (String::new(), Vec::new()),
            "{declaration}"
        );
    }
    // `#[cfg(test)]` leaves the module plain.
    let files = [
        ("src/lib.rs", "#[cfg(test)]\nmod macros;\nmod cases;\n"),
        ("src/macros.rs", EXPORTED),
        ("src/cases.rs", cases),
    ];
    assert_eq!(
        path_imported(&files, "src/cases.rs").1,
        vec!["t".to_string()]
    );
}

#[test]
fn a_nested_lib_rs_is_a_module_not_a_crate_root() {
    // `src/a/lib.rs` is declared by `mod lib;` in `src/a.rs`; `module_identity`
    // cannot name it, so the exported macro in it is not attributed to a
    // crate, and a sibling is refused rather than credited from a wrong root.
    let files = [
        ("src/lib.rs", "mod a;\n"),
        ("src/a.rs", "mod lib;\nmod cases;\n"),
        ("src/a/lib.rs", EXPORTED),
        ("src/a/cases.rs", "use crate::t;\nt!(boundary);\n"),
    ];
    let visibility = visibility(&files);
    assert!(!visibility.is_crate_root(Path::new("src/a/lib.rs")));
    assert!(visibility.is_crate_root(Path::new("src/lib.rs")));
    assert!(visibility.is_crate_root(Path::new("crates/x/src/main.rs")));
    assert!(visibility.is_crate_root(Path::new("src/bin/tool/main.rs")));
    assert_eq!(
        visibility
            .imported_macros(Path::new("src/a/cases.rs"))
            .path_imports,
        Vec::<String>::new()
    );
}

#[test]
fn a_module_file_named_like_a_root_is_not_taken_for_a_crate() {
    // `module_identity` cannot name a `build.rs` module, so its parent is
    // unknown; it must not become a crate of its own either.
    let files = [
        ("src/lib.rs", "mod commands;\nmod macros;\nmod other;\n"),
        ("src/commands/mod.rs", "mod build;\n"),
        ("src/commands/build.rs", "use crate::t;\nt!(a);\n"),
        ("src/macros.rs", EXPORTED),
        ("src/other.rs", GENERATOR),
    ];
    assert_eq!(
        path_imported(&files, "src/commands/build.rs"),
        (String::new(), Vec::new())
    );
    // A package-root build script is still a root.
    assert!(!visibility(&files).is_crate_root(Path::new("src/commands/build.rs")));
    assert!(visibility(&files).is_crate_root(Path::new("crates/x/build.rs")));
}

#[test]
fn an_unresolved_path_import_does_not_withdraw_a_resolved_one() {
    let two = "#[macro_export]\nmacro_rules! u { ($n:ident) => { #[test] fn $n() {} }; }\n";
    let macros = format!("{EXPORTED}{two}");
    let other = "macro_rules! u { () => {} }\n";
    let files = [
        ("src/lib.rs", "mod macros;\nmod other;\nmod cases;\n"),
        ("src/macros.rs", macros.as_str()),
        ("src/other.rs", other),
        (
            "src/cases.rs",
            "use crate::t;\nuse crate::u;\nt!(a);\nu!(b);\n",
        ),
    ];
    // `u` has a second definition, `t` does not.
    assert_eq!(
        path_imported(&files, "src/cases.rs").1,
        vec!["t".to_string()]
    );
}

#[test]
fn a_renamed_glob_cfgd_or_orphan_path_import_resolves_nothing() {
    let lib = "mod macros;\nmod cases;\n";
    for cases in [
        "use crate::t as u;\nt!(a);\n",
        "use crate::{t as u};\nt!(a);\n",
        "use crate::{t, nested::u};\nt!(a);\n",
        "pub use crate::{t, u};\nt!(a);\n",
        "use crate::*;\nt!(a);\n",
        "#[cfg(unix)]\nuse crate::t;\nt!(a);\n",
    ] {
        let files = [
            ("src/lib.rs", lib),
            ("src/macros.rs", EXPORTED),
            ("src/cases.rs", cases),
        ];
        assert_eq!(
            path_imported(&files, "src/cases.rs"),
            (String::new(), Vec::new()),
            "{cases}"
        );
    }
    // `cases.rs` that no `mod` declaration reaches has no known crate.
    let files = [
        ("src/lib.rs", "mod macros;\n"),
        ("src/macros.rs", EXPORTED),
        ("src/cases.rs", "use crate::t;\nt!(a);\n"),
    ];
    assert_eq!(
        path_imported(&files, "src/cases.rs"),
        (String::new(), Vec::new())
    );
}

#[test]
fn a_group_of_exported_macros_resolves_each_member_and_keeps_the_rest() {
    let both = format!(
        "{EXPORTED}{}",
        EXPORTED.replace("macro_rules! t ", "macro_rules! u ")
    );
    let files = [
        ("src/lib.rs", "mod macros;\nmod cases;\n"),
        ("src/macros.rs", both.as_str()),
        (
            "src/cases.rs",
            "use crate::{t, helper, u};\nt!(a);\nu!(b);\n",
        ),
    ];
    let (definitions, imports) = path_imported(&files, "src/cases.rs");
    assert!(definitions.contains("macro_rules! t ") && definitions.contains("macro_rules! u "));
    assert_eq!(imports, vec!["t".to_string(), "u".to_string()]);
    // A member that does not resolve stays imported; the other is hoisted.
    let one = [
        ("src/lib.rs", "mod macros;\nmod cases;\n"),
        ("src/macros.rs", EXPORTED),
        ("src/cases.rs", "use crate::{t, u};\nt!(a);\nu!(b);\n"),
    ];
    let (definitions, imports) = path_imported(&one, "src/cases.rs");
    assert!(definitions.contains("macro_rules! t "), "{definitions}");
    assert_eq!(imports, vec!["t".to_string()]);
}

#[test]
fn an_integration_test_crate_resolves_its_own_exported_macro() {
    let files = [
        ("tests/main.rs", "mod support;\nmod cases;\n"),
        ("tests/support/mod.rs", EXPORTED),
        ("tests/cases.rs", "use crate::t;\nt!(a);\n"),
        ("tests/other.rs", EXPORTED),
    ];
    // `tests/other.rs` is another test crate with its own `t`.
    assert_eq!(
        path_imported(&files, "tests/cases.rs").1,
        vec!["t".to_string()]
    );
    // A second test crate that exports the name is a different crate; a
    // module of the same crate that does is a second definition.
    let twice = [
        ("tests/main.rs", "mod support;\nmod cases;\n"),
        ("tests/support/mod.rs", EXPORTED),
        ("tests/cases.rs", "use crate::t;\nt!(a);\n"),
        ("tests/support/extra.rs", EXPORTED),
    ];
    assert_eq!(
        path_imported(&twice, "tests/cases.rs").1,
        Vec::<String>::new()
    );
}

#[test]
fn a_module_file_inherits_through_every_anchor_layout() {
    let invoke = "t!(a);\n";
    let layouts: [(&[(&str, &str)], &str); 3] = [
        // Library crate root: children beside it.
        (
            &[("src/lib.rs", "mod a;\n"), ("src/a.rs", invoke)],
            "src/a.rs",
        ),
        // A non-root module file: children under `src/a/`.
        (
            &[
                ("src/lib.rs", "mod a;\n"),
                ("src/a.rs", "mod b;\n"),
                ("src/a/b.rs", invoke),
            ],
            "src/a/b.rs",
        ),
        // A `mod.rs` directory module.
        (
            &[
                ("src/lib.rs", "mod a;\n"),
                ("src/a/mod.rs", "mod b;\n"),
                ("src/a/b.rs", invoke),
            ],
            "src/a/b.rs",
        ),
    ];
    for (files, invoking) in layouts {
        let mut sources: Vec<(String, String)> = files
            .iter()
            .map(|(path, text)| (path.to_string(), text.to_string()))
            .collect();
        // The crate root defines the generator before declaring `mod a;`.
        sources[0].1 = format!("{GENERATOR}{}", sources[0].1);
        let refs: Vec<(&str, &str)> = sources
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
            .collect();
        let imported = visibility(&refs).imported_definitions(Path::new(invoking));
        assert!(defines_t(&imported), "{invoking}: {imported:?}");
    }
}

#[test]
fn the_call_precheck_never_hides_a_call_the_parser_finds() {
    let names: BTreeSet<String> = ["t".to_string()].into();
    for call in [
        "t!(a);",
        "t !(a);",
        "t\n!(a);",
        "t /* c */ !(a);",
        "t // c\n!(a);",
        "mod m { t!(a); }",
        "fn f() { let _ = (t!(a)); }",
    ] {
        assert!(may_call_generator(call, &names), "{call}");
        assert!(first_macro_call(call, &names).is_some(), "{call}");
    }
    for other in [
        "fn t() {}",
        "let t = 1;",
        "at!(a);",
        "t_!(a);",
        "t",
        "x!(t);",
    ] {
        assert!(!may_call_generator(other, &names), "{other}");
    }
}

#[test]
fn a_file_with_no_generator_call_resolves_nothing() {
    let visibility = visibility(&[
        ("tests/main.rs", &format!("{GENERATOR}mod cases;\n")),
        ("tests/cases.rs", "fn unrelated() {}\n"),
    ]);
    assert_eq!(
        visibility.imported_definitions(Path::new("tests/cases.rs")),
        ""
    );
}

#[test]
fn a_chain_deeper_than_the_limit_is_refused() {
    let mut files: Vec<(String, String)> =
        vec![("src/lib.rs".to_string(), format!("{GENERATOR}mod m1;\n"))];
    for depth in 1..=MAX_DEPTH + 1 {
        let next = if depth == MAX_DEPTH + 1 {
            "t!(x);\n".to_string()
        } else {
            format!("mod m{};\n", depth + 1)
        };
        let directory = (1..depth).map(|n| format!("m{n}/")).collect::<String>();
        files.push((format!("src/{directory}m{depth}.rs"), next));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let deepest = files[files.len() - 1].0.clone();
    let imported = visibility(&refs).imported_definitions(Path::new(&deepest));
    assert_eq!(
        imported,
        "",
        "the generator is {} modules up",
        MAX_DEPTH + 1
    );
}

fn imported(files: &[(&str, &str)], file: &str) -> String {
    visibility(files).imported_definitions(Path::new(file))
}

#[test]
fn an_unresolved_macro_use_module_could_shadow_so_nothing_is_imported() {
    let generator = |tag: &str| {
        format!("macro_rules! t {{ ($n:ident) => {{ #[test] fn $n() {{ {tag} }} }}; }}\n")
    };
    let cases = "t!(a);\n";
    let v1 = generator("1");
    for declaration in [
        "#[macro_use] #[path = \"m2.rs\"] mod m2;\n",
        "#[cfg(feature = \"x\")] #[macro_use] mod m2;\n",
        "#[macro_use] mod missing;\n",
    ] {
        let main = format!("{v1}{declaration}mod cases;\n");
        let files = [
            ("tests/main.rs", main.as_str()),
            ("tests/m2.rs", "macro_rules! t { () => {} }\n"),
            ("tests/cases.rs", cases),
        ];
        assert_eq!(imported(&files, "tests/cases.rs"), "", "{declaration}");
    }
    let inline =
        format!("{v1}#[macro_use]\nmod inner {{ macro_rules! t {{ () => {{}} }} }}\nmod cases;\n");
    let files = [
        ("tests/main.rs", inline.as_str()),
        ("tests/cases.rs", cases),
    ];
    assert_eq!(imported(&files, "tests/cases.rs"), "", "inline macro_use");
}

#[test]
fn a_definition_that_cannot_be_listed_refuses_the_older_one() {
    let main = format!(
        "{GENERATOR}macro_rules! t {{ ($n:ident) => {{ #[test] fn $n() {{ \"a\nb\"; }} }}; }}\nmod cases;\n"
    );
    let files = [
        ("tests/main.rs", main.as_str()),
        ("tests/cases.rs", "t!(a);\n"),
    ];
    assert_eq!(imported(&files, "tests/cases.rs"), "");
}

#[test]
fn a_macro_use_module_declared_after_the_call_is_not_in_scope() {
    let main = "t!(a);\n#[macro_use]\nmod macros;\n";
    let files = [("tests/main.rs", main), ("tests/macros.rs", GENERATOR)];
    assert_eq!(imported(&files, "tests/main.rs"), "");
    let before = "#[macro_use]\nmod macros;\nt!(a);\n";
    let files = [("tests/main.rs", before), ("tests/macros.rs", GENERATOR)];
    assert!(defines_t(&imported(&files, "tests/main.rs")));
}

#[test]
fn a_path_or_cfg_declaration_of_the_module_elsewhere_makes_the_parent_ambiguous() {
    let main = format!("{GENERATOR}mod cases;\n");
    let other = "#[path = \"../tests/cases.rs\"]\nmod cases;\n";
    let files = [
        ("tests/main.rs", main.as_str()),
        ("tests/other.rs", other),
        ("tests/cases.rs", "t!(a);\n"),
    ];
    assert_eq!(imported(&files, "tests/cases.rs"), "");
}

#[test]
fn a_path_value_ending_in_the_file_name_may_mount_it() {
    for source in [
        "#[path = \"tool.rs\"]\nmod mounted;\n",
        "#[path=\"../bin/tool.rs\"]\nmod mounted;\n",
        "#[path = r\"tool.rs\"]\nmod mounted;\n",
        "#[path = r#\"tool.rs\"#]\nmod mounted;\n",
        "#[path /* x */ = \"tool.rs\"]\nmod mounted;\n",
        "#[path = \"\\x74ool.rs\"]\nmod mounted;\n",
        "#[path /* x */ = \"\\x74ool.rs\"]\nmod mounted;\n",
        "#[path // x\n= \"\\x74ool.rs\"]\nmod mounted;\n",
        "#[path = \"\\u{74}o\\u{6F}l.rs\"]\nmod mounted;\n",
        "#[path = \"../bin/\\\n    tool.rs\"]\nmod mounted;\n",
        "#[path = \"\\q.rs\"]\nmod mounted;\n",
        "#[path = \"..\\\\bin\\\\tool.rs\"]\nmod mounted;\n",
        "#[path = r\"..\\bin\\tool.rs\"]\nmod mounted;\n",
        "#[path = \"../bin/Tool.RS\"]\nmod mounted;\n",
        "#[cfg_attr(test, path = \"tool.rs\")]\nmod mounted;\n",
        "#[r#path = \"tool.rs\"]\nmod mounted;\n",
        "#[cfg_attr(test, r#path = \"tool.rs\")]\nmod mounted;\n",
        "macro_rules! m { ($f:literal) => { #[path = $f] mod mounted; }; }\n",
    ] {
        assert!(may_mount_file_named(source, "tool.rs"), "{source}");
    }
    for source in [
        "const NAME: &str = \"tool.rs\";\n",
        "let path = \"tool.rs\";\n",
        "#[doc = \"tool.rs\"]\nfn f() {}\n",
        "#[path = \"tool.rs.bak\"]\nmod mounted;\n",
        "#[path = \"mytool.rs\"]\nmod mounted;\n",
        "#[serde(path = some::module)]\nstruct S;\n",
        "#[path = \"\\x6Fther.rs\"]\nmod mounted;\n",
        "#[path = \"a\\\"tool.rs\"]\nmod mounted;\n",
        "#[xr#path = \"tool.rs\"]\nmod mounted;\n",
    ] {
        assert!(!may_mount_file_named(source, "tool.rs"), "{source}");
    }
}

#[test]
fn only_a_mount_that_decodes_to_the_file_name_unseats_a_binary_root() {
    let tool = ("src/bin/tool.rs", "fn main() {}\n");
    for (sibling, root) in [
        ("#[path = \"helpers/\\x78.rs\"]\nmod helper;\n", true),
        ("#[path = \"\\x6Fther_tool.rs\"]\nmod helper;\n", true),
        ("#[path = \"\\x74ool.rs\"]\nmod mounted;\n", false),
        ("#[path = \"\\u{74}ool.rs\"]\nmod mounted;\n", false),
    ] {
        let v = visibility(&[tool, ("src/bin/other.rs", sibling)]);
        let found = v.crate_root(Path::new("src/bin/tool.rs"));
        assert_eq!(found.is_some(), root, "{sibling}");
    }
}

#[test]
fn a_src_tests_directory_is_a_module_directory_not_a_crate_root() {
    assert!(is_root_directory(Path::new("tests")));
    assert!(is_root_directory(Path::new("crates/x/tests")));
    assert!(!is_root_directory(Path::new("src/tests")));
    assert!(!is_root_directory(Path::new("crates/x/src/tests")));
}

#[test]
fn a_generator_exactly_at_the_depth_limit_is_followed() {
    let mut files: Vec<(String, String)> =
        vec![("src/lib.rs".to_string(), format!("{GENERATOR}mod m1;\n"))];
    for depth in 1..=MAX_DEPTH {
        let next = if depth == MAX_DEPTH {
            "t!(x);\n".to_string()
        } else {
            format!("mod m{};\n", depth + 1)
        };
        let directory = (1..depth).map(|n| format!("m{n}/")).collect::<String>();
        files.push((format!("src/{directory}m{depth}.rs"), next));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let deepest = files[files.len() - 1].0.clone();
    assert!(defines_t(&imported(&refs, &deepest)));
}

#[test]
fn only_a_real_call_orders_the_macro_use_modules() {
    let before = [
        "assert!(x);\n#[macro_use]\nmod macros;\nt!(a);\n",
        "fn helper() { /* t!(earlier); */ }\n#[macro_use]\nmod macros;\nt!(a);\n",
        "const S: &str = \"t!(earlier)\";\n#[macro_use]\nmod macros;\nt!(a);\n",
        "macro_rules! unused { () => { t!(earlier); } }\n#[macro_use]\nmod macros;\nt!(a);\n",
    ];
    for main in before {
        let files = [("tests/main.rs", main), ("tests/macros.rs", GENERATOR)];
        assert!(defines_t(&imported(&files, "tests/main.rs")), "{main}");
    }
}

#[test]
fn a_cycle_through_the_anchor_alternatives_is_refused() {
    let a = "#[macro_use]\nmod b;\nt!(x);\n";
    let b = format!("{GENERATOR}#[macro_use]\nmod a;\n");
    let files = [("tests/a.rs", a), ("tests/b.rs", b.as_str())];
    assert_eq!(imported(&files, "tests/a.rs"), "");
}

/// Resolvers built over the same source allocations (the facts pass, then
/// the classifier, or a clone) must share the derived scope instead of
/// parsing each file again; a different allocation holding the same text
/// is a different key and derives its own.
#[test]
fn resolvers_over_one_source_share_its_scope() {
    let source: Arc<str> = Arc::from("macro_rules! t { () => { #[test] fn a() {} }; }\n");
    let path = PathBuf::from("tests/a.rs");
    let build = |source: &Arc<str>| {
        MacroVisibility::new(std::iter::once((path.clone(), Arc::clone(source))))
    };
    let (first, second) = (build(&source), build(&source));
    let (a, b) = (first.scope(&path), second.scope(&path));
    assert!(a.is_some() && b.is_some(), "a clean macro file has a scope");
    let shared = a
        .as_ref()
        .zip(b.as_ref())
        .is_some_and(|(a, b)| Arc::ptr_eq(a, b));
    assert!(shared, "the second resolver re-derived the scope");
    let copy: Arc<str> = Arc::from(&*source);
    let other = build(&copy).scope(&path);
    assert!(other.is_some_and(|other| a.as_ref().is_some_and(|a| !Arc::ptr_eq(&other, a))));
}

#[test]
fn a_stale_entry_at_a_reused_address_is_not_returned() {
    let source: Arc<str> = Arc::from("macro_rules! t { () => { #[test] fn a() {} }; }\n");
    let key = Arc::as_ptr(&source).cast::<u8>() as usize;
    // An entry at this address whose `Weak` points at a freed allocation,
    // as after the address was reused: it must be ignored, not returned.
    let dead: Weak<str> = Arc::downgrade(&Arc::<str>::from("fn gone() {}"));
    let bogus = Arc::new(MacroScope::default());
    lock_shared_scopes()
        .get_or_insert_with(HashMap::new)
        .insert(key, (dead, Some(Arc::clone(&bogus))));
    let derived = shared_scope(&source);
    assert!(derived.is_some_and(|scope| !Arc::ptr_eq(&scope, &bogus)));
}
