#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::const_readers"))]
use super::{
    body_is_only, declaration_count, function_reads, imports_name, repeats_inline_module,
    returns_constant_whole, word_lines,
};

#[test]
fn a_module_opened_twice_or_split_from_its_brace_is_ambiguous() {
    assert!(repeats_inline_module("mod a {\n}\nmod a {\n}\n"));
    assert!(repeats_inline_module("pub mod a\n{\n}\n"));
    assert!(!repeats_inline_module("mod a {\n}\nmod b {\n}\nmod c;\n"));
}

#[test]
fn only_a_definition_test_calls_and_plain_imports_mention_the_reader() {
    use super::{ReaderMentions, reader_mentions as mentions};
    assert_eq!(
        mentions(
            "use fx::greet;\npub fn greet(n: &str) -> String {\n    x\n}\n#[test]\nfn t() { assert_eq!(greet (\"a\"), \"x\"); }\n",
            "greet"
        ),
        Some(ReaderMentions {
            definitions: 1,
            calls: 1,
            imports: 1,
        })
    );
    assert_eq!(
        mentions("fn greeting() {}\n", "greet"),
        Some(ReaderMentions::default())
    );
    assert_eq!(
        mentions(
            "#[test]\nfn t() {\n    let e = greet(\"a\");\n    assert_eq!(greet(\"a\"), e);\n}\n",
            "greet"
        )
        .map(|found| found.calls),
        Some(2)
    );
    for refused in [
        "const X: fn(&str) -> String = greet;\n",
        "use fx::greet as g;\n",
        "use fx::greet; static F: fn(&str) -> String = greet;\n",
        "#[test]\nfn t() { let f = greet; }\n",
        "pub fn framed() -> String { crate::greet(\"a\") }\n",
        "#[test]\nfn t() {\n    fn expected() -> String { greet(\"a\") }\n}\n",
        "// greet(\"a\")\n",
        "wrap! {\n    #[test]\n    fn t() { greet(\"a\"); }\n}\n",
        "#[test]\nfn t() { let v = vec![greet(\"a\")]; }\n",
        "macro_rules! m { () => {} }\n#[test]\nfn t() { greet(\"a\"); }\n",
    ] {
        assert_eq!(mentions(refused, "greet"), None, "{refused}");
    }
}

#[test]
fn included_pathed_or_pasted_text_is_unscanned() {
    use super::pulls_in_unscanned_text as unscanned;
    for refused in [
        "include!(\"a.rs\");",
        "include !(\"a.rs\");",
        "#![doc = include_str!(\"../README.md\")]",
        "static B: &[u8] = include_bytes!(\"x\");",
        "#[path = \"a.rs.in\"]\nmod a;",
        "# [ path = \"a.rs.in\" ]\nmod a;",
        "#[cfg_attr(unix, path = \"a.rs.in\")]\nmod a;",
        "paste::paste! { fn f() {} }",
        "use std::include as inc;\ninc!(\"a.rs\");",
        "use paste::paste as p;",
        "#[cfg_attr(feature = \"]\", path = \"h.rs.in\")]\nmod h;",
    ] {
        assert!(unscanned(refused), "{refused}");
    }
    for kept in [
        "use std::path::Path;\nfn f(path: &Path) {}\n",
        "#[cfg_attr(test, derive(Debug))]\nstruct S;\n",
        "fn pasted() {}\nlet included_files = 1;\n",
        "fn included() {}\n",
    ] {
        assert!(!unscanned(kept), "{kept}");
    }
}

#[cfg(unix)]
#[test]
fn a_symlink_refuses_the_scan_even_to_a_harmless_file() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-const-scan-link-{}", std::process::id()));
    std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), "pub fn f() {}\n")
        .map_err(|error| error.to_string())?;
    let plain = super::read_workspace_rust(&root).map(|files| files.len());
    std::os::unix::fs::symlink("lib.rs", root.join("src/same.rs"))
        .map_err(|error| error.to_string())?;
    let linked = super::read_workspace_rust(&root).map(|files| files.len());
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    assert_eq!(plain, Some(1));
    assert_eq!(linked, None);
    Ok(())
}

/// #16646: a symlink that cannot carry a Rust module (a non-`.rs` name that
/// points at a file or dangles) is skipped, so one tracked `link -> a.txt`
/// no longer refuses the whole scan. A link to a directory, a dangling
/// `*.rs` link, a `*.rs` or `*.RS` link to a file, and a self link still
/// refuse.
#[cfg(unix)]
#[test]
fn only_a_symlink_that_cannot_carry_rust_is_skipped() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-const-scan-links-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src/dir")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("src/lib.rs"), "pub fn f() {}\n")
        .map_err(|error| error.to_string())?;
    std::fs::write(root.join("a.txt"), "text\n").map_err(|error| error.to_string())?;
    let scan = |root: &std::path::Path| super::read_workspace_rust(root).map(|files| files.len());
    let link = |target: &str, name: &str| {
        std::os::unix::fs::symlink(target, root.join(name)).map_err(|error| error.to_string())
    };
    let unlink = |name: &str| std::fs::remove_file(root.join(name)).map_err(|e| e.to_string());
    let mut seen = Vec::new();
    link("a.txt", "to_file")?;
    seen.push(("non-.rs link to a file", scan(&root)));
    link("missing.txt", "dangling")?;
    seen.push(("dangling non-.rs link", scan(&root)));
    unlink("to_file")?;
    unlink("dangling")?;
    link("src/dir", "to_dir")?;
    seen.push(("link to a directory", scan(&root)));
    unlink("to_dir")?;
    link("missing.rs", "src/gone.rs")?;
    seen.push(("dangling .rs link", scan(&root)));
    unlink("src/gone.rs")?;
    link("../a.txt", "src/other.rs")?;
    seen.push((".rs link to a file", scan(&root)));
    unlink("src/other.rs")?;
    link("../a.txt", "src/upper.RS")?;
    seen.push((".RS link to a file", scan(&root)));
    unlink("src/upper.RS")?;
    link("loop", "loop")?;
    seen.push(("self link", scan(&root)));
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    assert_eq!(
        seen,
        vec![
            ("non-.rs link to a file", Some(1)),
            ("dangling non-.rs link", Some(1)),
            ("link to a directory", None),
            ("dangling .rs link", None),
            (".rs link to a file", None),
            (".RS link to a file", None),
            ("self link", None),
        ]
    );
    Ok(())
}

#[test]
fn only_the_root_target_and_git_are_skipped() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-const-scan-target-{}", std::process::id()));
    for dir in ["target", ".git", "src/target"] {
        std::fs::create_dir_all(root.join(dir)).map_err(|error| error.to_string())?;
        std::fs::write(root.join(dir).join("a.rs"), "fn a() {}\n")
            .map_err(|error| error.to_string())?;
    }
    let scanned = super::read_workspace_rust(&root).map(|files| {
        files
            .into_iter()
            .map(|(path, _)| path.to_string_lossy().replace('\\', "/"))
            .collect::<Vec<_>>()
    });
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    assert_eq!(scanned, Some(vec!["src/target/a.rs".to_string()]));
    Ok(())
}

#[test]
fn declared_targets_require_a_readable_manifest_and_a_scanned_file() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    std::fs::create_dir(root.join("target"))?;
    std::fs::write(root.join("target/demo.rs"), "fn main() {}")?;
    for (manifest, covered) in [
        ("[workspace]", true),
        ("[package", false),
        ("[[example]]\nname='demo'\npath='target/demo.rs'", false),
    ] {
        std::fs::write(root.join("Cargo.toml"), manifest)?;
        assert_eq!(
            super::read_workspace_rust(root).is_some(),
            covered,
            "{manifest}"
        );
    }
    Ok(())
}

#[test]
fn word_lines_count_every_raw_occurrence() {
    let text = "pub const BANNER: &str = \"v1\";\n/// `fx::BANNER`\nfn f() -> String { format!(\"[{BANNER}]\") }\nconst BANNER_X: u8 = 1;\n";
    assert_eq!(word_lines(text, "BANNER"), vec![1, 2, 3]);
    assert_eq!(word_lines("{BANNER}{BANNER}", "BANNER"), vec![1, 1]);
}

#[test]
fn only_a_body_that_is_the_returned_expression_is_followed() {
    let returned = "format!(\"{GREETING}, {name}\")";
    for body in [
        "pub fn greet(name: &str) -> String {\n    format!(\"{GREETING}, {name}\")\n}",
        "pub fn greet(name: &str) -> String {\n    return format!(\"{GREETING}, {name}\");\n}",
    ] {
        assert!(body_is_only(body, returned), "{body}");
    }
    for body in [
        "pub fn greet(name: &str, f: bool) -> String {\n    if f { return format!(\"{GREETING}, {name}\"); }\n    String::new()\n}",
        "pub fn greet(name: &str) -> String {\n    let _ = 1;\n    format!(\"{GREETING}, {name}\")\n}",
    ] {
        assert!(!body_is_only(body, returned), "{body}");
    }
}

#[test]
fn any_use_of_the_name_is_an_import() {
    assert!(imports_name("use crate::lang::GREETING;", "GREETING"));
    assert!(imports_name(
        "mod fr {\n    use crate::{\n        lang::GREETING,\n    };\n}",
        "GREETING"
    ));
    assert!(!imports_name("use crate::lang::GREETING_X;", "GREETING"));
    assert!(!imports_name("fn reuse() { GREETING }", "GREETING"));
}

#[test]
fn only_a_return_that_carries_the_whole_constant_is_followed() {
    for text in [
        "format!(\"{GREETING}, {name}\")",
        "return format!(\"{GREETING}\");",
        "format!(\"{GREETING}{GREETING}\")",
    ] {
        assert!(returns_constant_whole(text, "GREETING"), "{text}");
    }
    for text in [
        "GREETING",
        "self::GREETING",
        "GREETING.to_string()",
        "return GREETING;",
        "x > GREETING",
        "GREETING + 1",
        "GREETING.len()",
        "format!(\"{GREETING:.3}\")",
        "format!(\"{}\", GREETING)",
        "format!(\"{GREETING}\").len()",
        "format!(\"{{GREETING}}\")",
        "format!(\"\\\"{GREETING}\")",
        "format!(\"{GREETING}{n}\", n = f(1))",
        "Other::GREETING",
        "Self::GREETING",
        "format!(\"{GREETING}\", GREETING = name)",
        "format!(\"{GREETING}{x}\", x = GREETING)",
    ] {
        assert!(!returns_constant_whole(text, "GREETING"), "{text}");
    }
}

#[test]
fn reads_accept_bare_self_and_inline_format_captures() {
    assert!(function_reads("{ attempt < LIMIT }", "LIMIT"));
    assert!(function_reads("{ attempt < Self::LIMIT }", "LIMIT"));
    assert!(function_reads("{ attempt < self::LIMIT }", "LIMIT"));
    assert!(function_reads("{ attempt == LIMIT }", "LIMIT"));
    // A range operator is not field access.
    assert!(function_reads("{ for i in 0..LIMIT { go(i) } }", "LIMIT"));
    assert!(function_reads("{ &v[..LIMIT] }", "LIMIT"));
    assert!(function_reads("{ a..LIMIT }", "LIMIT"));
    assert!(function_reads("{ a..=LIMIT }", "LIMIT"));
    assert!(function_reads("{ let LIMIT_X = 1; LIMIT }", "LIMIT"));
    assert!(function_reads("{ f(&mut LIMIT) }", "LIMIT"));
    assert!(function_reads(
        "{ assert_eq!(v.len(), 2, \"{LIMIT}\") }",
        "LIMIT"
    ));
    assert!(function_reads("{ write!(f, \"{LIMIT}\") }", "LIMIT"));
    assert!(function_reads("{ f(a, LIMIT) }", "LIMIT"));
    assert!(function_reads(
        "{ if LIMIT >= 2 { 1 } else { 0 } }",
        "LIMIT"
    ));
    assert!(function_reads("{ format!(\"{LIMIT}\\n\") }", "LIMIT"));
    assert!(function_reads("{ format!(\"{LIMIT:>4}\") }", "LIMIT"));
    assert!(function_reads("{ write!(f, \"x={LIMIT:?}\") }", "LIMIT"));
    // `{{` escapes, so the odd brace still captures.
    assert!(function_reads("{ format!(\"{{{LIMIT}}}\") }", "LIMIT"));
}

#[test]
fn reads_refuse_other_constants_and_non_reads() {
    for body in [
        "{ attempt < LIMIT_MAX }",
        "{ attempt } // LIMIT",
        "{ \"LIMIT\" }",
        "{ crate::other::LIMIT }",
        "{ Other::LIMIT }",
        "{ a::Self::LIMIT }",
        "{ x.LIMIT }",
        "{ x . LIMIT }",
        "{ LIMIT <<= 1; }",
        "{ LIMIT >>= 1; }",
        "{ let (a, LIMIT) = p; LIMIT }",
        "{ let mut LIMIT: u32 = 1; LIMIT }",
        "{ v.map(|a, LIMIT| LIMIT) }",
        "{ v.map(|LIMIT, b| LIMIT) }",
        "{ println!(\"{}\", \"{LIMIT}\") }",
        "{ assert!(s == \"{LIMIT}\") }",
        "{ x.\n LIMIT }",
        "{ let LIMIT = 1; LIMIT }",
        "{ LIMIT = 5; }",
        "{ LIMIT += 1; }",
        "fn f(LIMIT: u32) -> u32 { LIMIT }",
        "fn f(a: u32, LIMIT: u32) -> u32 { LIMIT }",
        "{ for LIMIT in 0..3 { use_it(LIMIT) } }",
        "{ format!(\"{{LIMIT}}\") }",
        "{ format!(\"{label}\") } // {LIMIT}",
        "{ // format!(\"{LIMIT}\")\n 1 }",
        "{ \"{LIMIT}\".to_string() }",
        "{ format!(\"{label}\") }",
    ] {
        assert!(!function_reads(body, "LIMIT"), "{body}");
    }
}

#[test]
fn declaration_count_counts_items_and_generics_not_prefixes() {
    assert_eq!(declaration_count("pub const LIMIT: u32 = 3;", "LIMIT"), 1);
    assert_eq!(declaration_count("static mut LIMIT: u32 = 3;", "LIMIT"), 1);
    assert_eq!(
        declaration_count(
            "const LIMIT: u32 = 3;\nimpl A { const LIMIT: u32 = 4; }",
            "LIMIT"
        ),
        2
    );
    assert_eq!(
        declaration_count("struct B<const LIMIT: usize>;", "LIMIT"),
        1
    );
    // A longer name, a read, and a `const fn` do not declare `LIMIT`.
    assert_eq!(declaration_count("const LIMIT_MAX: u32 = 3;", "LIMIT"), 0);
    assert_eq!(declaration_count("fn f() -> u32 { LIMIT }", "LIMIT"), 0);
    assert_eq!(declaration_count("const fn LIMIT() {}", "LIMIT"), 0);
    assert_eq!(declaration_count("reconst LIMIT", "LIMIT"), 0);
    // Visibility, attributes, line breaks and a local const all count.
    assert_eq!(
        declaration_count("pub(crate) const LIMIT: u32 = 3;", "LIMIT"),
        1
    );
    assert_eq!(
        declaration_count("#[allow(x)]\npub static\n    LIMIT: u32 = 3;", "LIMIT"),
        1
    );
    assert_eq!(
        declaration_count(
            "const LIMIT: u32 = 3;\nfn f() { const LIMIT: u32 = 9; }",
            "LIMIT"
        ),
        2
    );
    assert_eq!(declaration_count("const _: u32 = 3;", "LIMIT"), 0);
}

/// #14089: a char-predicate scan found a multibyte char and the next
/// slice started one byte later, inside it.
#[test]
fn a_path_qualifier_ending_in_a_multibyte_non_identifier_char_is_another_path() {
    // `क्` ends in U+094D, a virama: it continues an identifier but is not
    // alphanumeric, and is three bytes wide.
    assert!(!super::code_reads("let x = क्::LIMIT;", "LIMIT"));
    // A mark inside the qualifier keeps it whole: `क्Self` is not `Self`.
    assert!(!super::code_reads("let x = क्Self::LIMIT;", "LIMIT"));
    assert!(super::code_reads("let x = Self::LIMIT;", "LIMIT"));
}
