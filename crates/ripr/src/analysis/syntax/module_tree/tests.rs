use super::*;

/// Held by the tests that read the memo back or force it to restart, so
/// a parallel restart cannot evict the entry another test is checking.
static MEMO_RESET_LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    /// Uncached scans run on the observing thread, so parallel tests
    /// never pollute each other's count.
    pub(super) static UNCACHED_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn default(inline: &[&str], name: &str) -> RustModuleTreeEdge {
    RustModuleTreeEdge::Default {
        inline: inline.iter().map(|segment| segment.to_string()).collect(),
        name: name.to_string(),
    }
}

#[test]
fn memoized_scan_equals_a_fresh_scan_for_complete_and_incomplete_sources() {
    for source in [
        "mod a;\n#[path = \"b.rs\"]\nmod b;\n",
        "mod a { mod b; }\n",
        "mod broken {",
        "cfg_if::cfg_if! { if #[cfg(unix)] { mod unix; } }\n",
    ] {
        let fresh = scan_module_tree(source);
        assert_eq!(rust_module_tree_scan(source), fresh, "{source}");
        assert_eq!(rust_module_tree_scan(source), fresh, "repeat {source}");
    }
}

#[test]
fn a_repeat_ask_is_served_from_the_memo() {
    let _serial = MEMO_RESET_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let source = "mod served_from_memo;\n";
    let before = UNCACHED_SCANS.with(std::cell::Cell::get);
    let first = rust_module_tree_scan(source);
    let second = rust_module_tree_scan(source);
    let third = rust_module_tree_scan(source);
    assert_eq!(first, second);
    assert_eq!(first, third);
    assert_eq!(
        UNCACHED_SCANS.with(std::cell::Cell::get) - before,
        1,
        "three asks of one exact text must parse it once"
    );
}

#[test]
fn memo_is_keyed_by_exact_text_not_by_a_prefix_or_hash() {
    let first = rust_module_tree_scan("mod same_len_a;\n");
    let second = rust_module_tree_scan("mod same_len_b;\n");
    assert_eq!(first.edges, vec![default(&[], "same_len_a")]);
    assert_eq!(second.edges, vec![default(&[], "same_len_b")]);
}

#[test]
fn spent_key_budget_restarts_the_memo_without_changing_results() {
    let _serial = MEMO_RESET_LOCK
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    // Distinct texts large enough to overflow the budget several times.
    let filler = " ".repeat(SCAN_MEMO_MAX_TEXT_BYTES / 2);
    let count = SCAN_MEMO_KEY_BYTES / filler.len() * 3;
    for n in 0..count {
        let source = format!("mod m{n};\n{filler}");
        assert_eq!(
            rust_module_tree_scan(&source).edges,
            vec![default(&[], &format!("m{n}"))]
        );
    }
    let guard = SCAN_MEMO.lock().unwrap_or_else(PoisonError::into_inner);
    let held = guard.as_ref().map_or(0, |memo| memo.key_bytes);
    assert!(held <= SCAN_MEMO_KEY_BYTES, "{held}");
}

#[test]
fn oversized_text_is_scanned_but_never_kept() {
    let big = format!("mod big_one;\n{}", " ".repeat(SCAN_MEMO_MAX_TEXT_BYTES));
    assert_eq!(
        rust_module_tree_scan(&big).edges,
        vec![default(&[], "big_one")]
    );
    assert!(scan_memo_lookup(&big).is_none());
}

#[test]
fn scan_reports_default_path_include_and_nested_inline_edges() {
    let scan = rust_module_tree_scan(
        "mod plain;\n\
             #[cfg(test)]\nmod tests;\n\
             #[path = \"odd/place.rs\"]\nmod placed;\n\
             #[r#path = \"odd/raw.rs\"]\nmod placed_raw;\n\
             pub mod outer { pub mod inner { mod leaf; } }\n\
             mod inline_only { fn f() {} }\n\
             include!(\"fragment.rs\");\n",
    );
    assert!(scan.complete, "{scan:?}");
    assert!(scan.items_complete, "{scan:?}");
    assert_eq!(
        scan.edges,
        vec![
            default(&[], "plain"),
            default(&[], "tests"),
            RustModuleTreeEdge::Path(PathBuf::from("odd/place.rs")),
            RustModuleTreeEdge::Path(PathBuf::from("odd/raw.rs")),
            default(&["outer", "inner"], "leaf"),
            RustModuleTreeEdge::Include(PathBuf::from("fragment.rs")),
        ]
    );
}

#[test]
fn a_mod_no_build_enables_declares_no_edge_and_keeps_the_scan_complete() {
    let scan = rust_module_tree_scan(
        "mod kept;\n\
             #[cfg(any())]\nmod stripped;\n\
             #[cfg(any())]\n#[path = concat!(\"a\", \".rs\")]\nmod stripped_dynamic;\n\
             #[cfg(not(all()))]\nmod outer { mod nested; #[cfg_attr(unix, path = \"u.rs\")] mod plat; }\n\
             #[cfg(any(),)]\nmod trailing_comma;\n\
             #[cfg(any())]\nmod macros { include!(\"frag.rs\"); decl::declare_mod!(generated); }\n\
             #[cfg(feature = \"x\")]\nmod featured;\n",
    );
    assert!(scan.complete, "{scan:?}");
    assert!(scan.items_complete, "{scan:?}");
    assert_eq!(
        scan.edges,
        vec![default(&[], "kept"), default(&[], "featured")],
        "only the mods some build enables declare edges"
    );
}

#[test]
fn block_level_path_mod_records_a_block_path_edge() {
    let scan =
        rust_module_tree_scan("fn f() {\n    #[path = \"N/strong.rs\"]\n    mod strong;\n}\n");
    assert_eq!(
        scan.edges,
        vec![RustModuleTreeEdge::BlockPath {
            inline: Vec::new(),
            path: PathBuf::from("N/strong.rs"),
        }],
    );
}

#[test]
fn block_level_path_mod_records_its_enclosing_inline_modules() {
    // rustc reads the literal below `<module directory>/a/type/` (#19984).
    let scan = rust_module_tree_scan(
        "mod a {\n    mod r#type {\n        fn f() {\n            #[path = \"x.rs\"]\n            mod x;\n        }\n    }\n}\n",
    );
    assert_eq!(
        scan.edges,
        vec![RustModuleTreeEdge::BlockPath {
            inline: vec!["a".to_string(), "type".to_string()],
            path: PathBuf::from("x.rs"),
        }],
    );
    assert!(scan.complete);
    // An inline module inside the block still owns a directory.
    let scan = rust_module_tree_scan(
        "fn f() {\n    mod m {\n        #[path = \"x.rs\"]\n        mod x;\n    }\n}\n",
    );
    assert_eq!(
        scan.edges,
        vec![RustModuleTreeEdge::BlockPath {
            inline: vec!["m".to_string()],
            path: PathBuf::from("x.rs"),
        }],
    );
}

#[test]
fn item_level_path_mod_inside_inline_modules_records_an_inline_path_edge() {
    // rustc reads the literal below the directory the inline modules own
    // (#19984), so the scan names it instead of staying incomplete.
    let scan = rust_module_tree_scan("mod outer { #[path = \"x.rs\"] mod child; }\n");
    assert_eq!(
        scan.edges,
        vec![RustModuleTreeEdge::InlinePath {
            inline: vec!["outer".to_string()],
            path: PathBuf::from("x.rs"),
        }],
    );
    assert!(scan.complete);
    assert!(scan.items_complete);
}

#[test]
fn block_level_path_mod_below_a_moved_inline_module_declares_no_edge() {
    // `#[path]` on the inline module moves the directory the literal is
    // read from, which this scan does not place.
    let scan = rust_module_tree_scan(
        "#[path = \"dir\"]\nmod m {\n    fn f() {\n        #[path = \"x.rs\"]\n        mod x;\n    }\n}\n",
    );
    assert_eq!(scan.edges, Vec::new());
    assert!(!scan.complete);
}

#[test]
fn scan_is_incomplete_for_edges_it_cannot_resolve() {
    for source in [
        "#[path = concat!(\"a\", \".rs\")]\nmod dynamic;\n",
        "#[r#path = concat!(\"a\", \".rs\")]\nmod dynamic_raw;\n",
        "#[cfg_attr(unix, path = \"unix.rs\")]\nmod platform;\n",
        "#[cfg_attr(unix, r#path = \"unix.rs\")]\nmod platform_raw;\n",
        "#[path = \"inline\"]\nmod inline { mod child; }\n",
        "fn f() { mod hidden; }\n",
        "cfg_if::cfg_if! { if #[cfg(unix)] { mod unix; } }\n",
        "macro_rules! declare { ($name:ident) => { mod $name; }; }\n",
        "include!(concat!(\"frag\", \".rs\"));\n",
        "include!(concat!(env!(\"OUT_DIR\"), \"/generated.rs\"));\n",
        "decl::declare_mod!(generated);\n",
        "cfg_if::cfg_if! { if #[cfg(unix)] { include!(\"unix.rs\"); } }\n",
        "mod outer { lazy_static::lazy_static! { static ref X: u8 = 1; } }\n",
        "fn f() { decl::declare_path_mod!(generated); }\n",
        "fn f() -> u8 { decl::with_module!(generated) }\n",
        "fn f() { let _ = preinclude!(\"x.rs\"); }\n",
        "fn f() { println!(\"{}\", decl::with_module!(generated)); }\n",
        "mod broken\n",
        // A backslash names a different file on Windows than elsewhere.
        "#[path = \"back\\\\slash.rs\"]\nmod platform;\n",
    ] {
        let scan = rust_module_tree_scan(source);
        assert!(!scan.complete, "`{source}` must not scan as complete");
        // Only a body macro call leaves the item tree complete: it can
        // declare a module local to its function, never a crate-level one.
        let body_macro = source.starts_with("fn f()") && source.contains("!(");
        assert_eq!(scan.items_complete, body_macro, "`{source}` items");
    }
    // Over the nesting budget the parse is refused and the scan stays incomplete.
    let deep = format!(
        "mod plain;\nfn f() {}{}\n",
        "{".repeat(300),
        "}".repeat(300)
    );
    assert!(!rust_module_tree_scan(&deep).complete);
    assert!(!rust_module_tree_scan(&deep).items_complete);
}

fn unresolved(
    line: usize,
    name: &str,
    candidates: &[&str],
    default_applies: bool,
) -> RustModuleTreeEdge {
    RustModuleTreeEdge::UnresolvedPath {
        inline: Vec::new(),
        name: name.to_string(),
        line,
        candidates: candidates.iter().map(PathBuf::from).collect(),
        default_applies,
    }
}

#[test]
fn unresolved_path_declarations_report_the_targets_they_spell() {
    let scan = rust_module_tree_scan(
        "#[cfg_attr(all(unix, feature = \"fast\"), path = \"unix.rs\")]\n\
             #[cfg_attr(windows, cfg_attr(target_env = \"msvc\", path = r\"win/msvc.rs\"))]\n\
             mod sys;\n\
             #[path = \"a.rs\"]\n#[path = \"b.rs\"]\nmod twice;\n\
             #[path = concat!(\"dyn\", \".rs\")]\nmod r#dynamic;\n\
             mod outer { #[cfg_attr(unix, path = \"nested.rs\")] mod inner; }\n\
             #[cfg_attr(path = \"predicate.rs\", path = \"chosen.rs\")] mod keyed;\n\
             #[cfg_attr(unix, path = \"u.rs\")]\n#[cfg_attr(not(unix), path = \"w.rs\")]\nmod either;\n\
             #[cfg_attr(unix, cfg_attr(x, path = \"n.rs\"))]\n#[cfg_attr(not(unix), path = \"m.rs\")]\nmod nested_pair;\n",
    );
    assert!(!scan.complete, "{scan:?}");
    assert_eq!(
        scan.edges,
        vec![
            // A cfg predicate's own `feature = "..."` is not a target.
            unresolved(3, "sys", &["unix.rs", "win/msvc.rs"], true),
            // A plain `#[path]` always applies: no default resolution.
            unresolved(6, "twice", &["a.rs", "b.rs"], false),
            unresolved(8, "dynamic", &[], false),
            // Inside an inline module the directory rules differ, so no
            // spelled target is reported; default resolution still is.
            RustModuleTreeEdge::UnresolvedPath {
                inline: vec!["outer".to_string()],
                name: "inner".to_string(),
                line: 9,
                candidates: Vec::new(),
                default_applies: true,
            },
            // A custom cfg whose key is `path` is predicate, not target.
            unresolved(10, "keyed", &["chosen.rs"], true),
            // `unix` and `not(unix)` cover every target: no default.
            unresolved(13, "either", &["u.rs", "w.rs"], false),
            // Under `unix` without `x` neither path applies.
            unresolved(16, "nested_pair", &["n.rs", "m.rs"], true),
        ]
    );
}

#[test]
fn scan_ignores_non_item_text_and_resolves_raw_identifiers() {
    let scan = rust_module_tree_scan(
        "// mod commented;\n\
             const TEXT: &str = \"mod quoted;\";\n\
             fn f() { println!(\"in a body\"); assert_eq!(1, 1); let _ = std::vec![1]; assert!(!(1 != 2), \"{}\", format!(\"x\")); }\n\
             thread_local! { static COUNT: u8 = 0; }\n\
             mod r#type;\n\
             mod r#async { mod r#match; }\n\
             std::include!(\"frag.rs\");\n\
             r#include!(\"raw_frag.rs\");\n\
             include!(/* note */ \"trivia_frag.rs\");\n",
    );
    assert!(scan.complete, "{scan:?}");
    assert_eq!(
        scan.edges,
        vec![
            default(&[], "type"),
            default(&["async"], "match"),
            RustModuleTreeEdge::Include(PathBuf::from("frag.rs")),
            RustModuleTreeEdge::Include(PathBuf::from("raw_frag.rs")),
            RustModuleTreeEdge::Include(PathBuf::from("trivia_frag.rs")),
        ]
    );
}

#[test]
fn only_a_top_level_item_macro_can_add_a_top_level_module() {
    for (source, expected) in [
        ("mod a;\nmod tests { cases!(one); }\n", true),
        ("cases!(one);\nmod a;\n", false),
        (
            "mod a;\nmod tests { include!(concat!(\"x\", \".rs\")); }\n",
            false,
        ),
        ("mod tests { cases!(mod hidden;); }\n", false),
    ] {
        let scan = rust_module_tree_scan(source);
        assert!(!scan.complete, "`{source}`");
        assert_eq!(scan.root_modules_complete, expected, "`{source}`");
    }
}

/// #20729: the scan names the top-level inline module around an item macro
/// it cannot expand, since the macro may declare file modules under it.
#[test]
fn an_inline_module_item_macro_names_its_top_level_module() {
    for (source, expected) in [
        ("mod a;\nmod tests { cases!(one); }\n", vec!["tests"]),
        ("mod outer { mod inner { cases!(one); } }\n", vec!["outer"]),
        (
            "mod r#shared { mount!(); }\nmod shared2 { mount!(); mount!(); }\n",
            vec!["shared", "shared2"],
        ),
        ("mod a;\nfn f() { log!(); }\n", vec![]),
    ] {
        let scan = rust_module_tree_scan(source);
        assert!(scan.root_modules_complete, "`{source}`");
        assert_eq!(scan.macro_module_roots, expected, "`{source}`");
    }
}

/// #13738: the edges-only reader answers exactly what a fresh scan finds,
/// for texts the word check passes on to the scan and for texts it answers
/// alone.
#[test]
fn edges_reader_equals_a_fresh_scans_edges() {
    let mut with_edges = 0;
    for source in [
        "mod a;\n#[path = \"b.rs\"]\nmod b;\n",
        "mod a { mod b; }\n",
        "pub(crate)mod tight;\n",
        "#[cfg(test)]mod\ttabbed;\n",
        "mod r#type;\nmod r#async { mod r#match; }\n",
        "std::include!(\"frag.rs\");\nr#include!(\"raw_frag.rs\");\n",
        "fn f() { include!(\"body.rs\"); }\n",
        "fn caf\u{e9}() {}\u{2028}mod after_unicode_space;\n",
        "mod broken {",
        "cfg_if::cfg_if! { if #[cfg(unix)] { mod unix; } }\n",
        "// mod commented;\nconst TEXT: &str = \"mod quoted;\";\n",
        "fn model() { modify(); x_mod(); mod_x(); modulo(1); }\n",
        "fn plain() -> u8 { 1 }\n",
        "",
    ] {
        let fresh = scan_module_tree(source).edges;
        with_edges += usize::from(!fresh.is_empty());
        assert_eq!(
            rust_module_tree_edges(source, rust_module_tree_scan),
            fresh,
            "{source}"
        );
    }
    assert_eq!(with_edges, 8, "the table must hold real edges to compare");
}

/// A text that spells neither word is answered without a parse; one that
/// spells `mod` is still scanned, so the count below is a live witness.
#[test]
fn edges_reader_parses_only_a_text_that_may_spell_an_edge() {
    let before = UNCACHED_SCANS.with(std::cell::Cell::get);
    assert_eq!(
        rust_module_tree_edges(
            "fn model_only_edges_reader() { modify(); x_mod(); }\n",
            rust_module_tree_scan
        ),
        Vec::new()
    );
    assert_eq!(
        UNCACHED_SCANS.with(std::cell::Cell::get) - before,
        0,
        "no `mod` or `include` word: no scan"
    );
    assert_eq!(
        rust_module_tree_edges("mod only_edges_reader_witness;\n", rust_module_tree_scan),
        vec![default(&[], "only_edges_reader_witness")]
    );
    assert_eq!(UNCACHED_SCANS.with(std::cell::Cell::get) - before, 1);
}

#[test]
fn word_check_reads_mod_at_identifier_boundaries_and_include_anywhere() {
    for (text, expected) in [
        ("mod", true),
        ("mod x;", true),
        ("pub(crate)mod x;", true),
        ("]mod\tx;", true),
        ("\u{e9}mod x;", true),
        ("mod\u{e9}", true),
        ("r#include!(\"x.rs\")", true),
        ("core::include!(\"x.rs\")", true),
        ("include_str!(\"x.txt\")", true),
        ("model", false),
        ("xmod", false),
        ("_mod", false),
        ("mod_", false),
        ("mod9", false),
        ("9mod", false),
        ("fn f() {}", false),
        ("", false),
    ] {
        assert_eq!(may_spell_module_tree_edge(text), expected, "{text:?}");
    }
}
