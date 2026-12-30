#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
/// #8389: the memo returns exactly the parse a fresh call would, for
/// repeated and interleaved sources, so classification results cannot
/// depend on call order.
#[test]
fn parse_source_file_memo_matches_a_fresh_parse_for_interleaved_sources() {
    let sources = [
        "fn a() { let x = 1; }\n",
        "struct W; impl W { fn f(&self) {} }\n",
        "fn broken( {\n",
    ];
    for round in 0..3 {
        for text in sources.iter().chain(sources.iter().rev()) {
            let cached = parse_source_file(text);
            let (fresh, fresh_errors) = parse_source_file_uncached(text);
            assert_eq!(
                format!("{:#?}", cached.syntax_node()),
                format!("{:#?}", fresh.syntax_node()),
                "round {round}: {text}"
            );
            assert_eq!(cached.errors().len(), fresh.errors().len(), "{text}");
            let (_, checked) = parse_source_file_checked(text);
            assert_eq!(checked, fresh_errors, "{text}");
            assert_eq!(checked, fresh.errors().len(), "{text}");
        }
    }
    // More distinct sources than cache slots still return correct parses.
    for n in 0..(PARSE_CACHE_ENTRIES * 2) {
        let text = format!("fn f{n}() {{}}\n");
        let parse = parse_source_file(&text);
        assert!(parse.errors().is_empty(), "{text}");
        assert!(format!("{:?}", parse.syntax_node()).contains("SOURCE_FILE"));
        assert!(parse.syntax_node().text().to_string() == text, "{text}");
    }
}

/// Counter oracle: the memo hit must not rerun `Parse::errors`. One
/// clean source asked for five times validates once; a source that
/// fails every edition validates once per edition tried, once overall.
#[test]
fn repeated_clean_checks_of_one_source_validate_once() {
    let clean = "fn counter_probe_clean() { let x = 1; }\n";
    let before = VALIDATION_PASSES.with(std::cell::Cell::get);
    for _ in 0..5 {
        assert!(parse_clean_source_file(clean).is_some());
        assert_eq!(parse_source_file_checked(clean).1, 0);
    }
    let after = VALIDATION_PASSES.with(std::cell::Cell::get);
    assert_eq!(after - before, 1, "clean source validated more than once");

    let broken = "fn counter_probe_broken( {\n";
    let before = VALIDATION_PASSES.with(std::cell::Cell::get);
    let expected = SourceFile::parse(broken, Edition::CURRENT).errors().len();
    assert!(expected > 0);
    for _ in 0..5 {
        assert!(parse_clean_source_file(broken).is_none());
        assert_eq!(parse_source_file_checked(broken).1, expected);
    }
    let after = VALIDATION_PASSES.with(std::cell::Cell::get);
    // current + 2021 editions on the first ask (no `try!`), then memo hits.
    assert_eq!(after - before, 2, "broken source revalidated on memo hits");
}

/// A comment-padded function of exactly `len` bytes that still parses.
fn rust_source_of_len(len: usize) -> String {
    let header = "fn analyzer_sized_probe() {\n    let _value = 1;\n    // ";
    let footer = "\n}\n";
    let fill = len.saturating_sub(header.len() + footer.len());
    let mut source = String::with_capacity(header.len() + fill + footer.len());
    source.push_str(header);
    source.push_str(&"x".repeat(fill));
    source.push_str(footer);
    source
}

/// #8629: analyzer files such as `owner_pin.rs` (~684 KiB) sat above the
/// old 512 KiB cutoff, so every `parse_clean_source_file` call reparsed
/// them. A clean source just over that historical bound must be remembered.
#[test]
fn analyzer_sized_sources_are_remembered_by_the_parse_cache() {
    let historic_bypass = 512 * 1024 + 256;
    assert!(
        historic_bypass <= PARSE_CACHE_MAX_BYTES,
        "the memo must cover the historical 512 KiB analyzer-file cutoff"
    );
    let source = rust_source_of_len(historic_bypass);
    assert_eq!(source.len(), historic_bypass);
    let before = VALIDATION_PASSES.with(std::cell::Cell::get);
    for _ in 0..5 {
        assert!(
            parse_clean_source_file(&source).is_some(),
            "analyzer-sized fixture must parse cleanly"
        );
    }
    let after = VALIDATION_PASSES.with(std::cell::Cell::get);
    assert_eq!(
        after - before,
        1,
        "a {historic_bypass}-byte source was revalidated on memo hits"
    );
}

/// The memo covers `..=PARSE_CACHE_MAX_BYTES`: one byte past the bound is
/// parsed every time, and a source at the bound is remembered.
#[test]
fn parse_cache_bounds_are_inclusive_and_outside_texts_bypass_it() {
    let at_bound = rust_source_of_len(PARSE_CACHE_MAX_BYTES);
    assert_eq!(at_bound.len(), PARSE_CACHE_MAX_BYTES);
    let before = VALIDATION_PASSES.with(std::cell::Cell::get);
    for _ in 0..2 {
        assert!(parse_clean_source_file(&at_bound).is_some());
    }
    assert_eq!(
        VALIDATION_PASSES.with(std::cell::Cell::get) - before,
        1,
        "PARSE_CACHE_MAX_BYTES is remembered"
    );

    let over = rust_source_of_len(PARSE_CACHE_MAX_BYTES + 1);
    assert_eq!(over.len(), PARSE_CACHE_MAX_BYTES + 1);
    let before = VALIDATION_PASSES.with(std::cell::Cell::get);
    for _ in 0..2 {
        assert!(parse_clean_source_file(&over).is_some());
    }
    assert_eq!(
        VALIDATION_PASSES.with(std::cell::Cell::get) - before,
        2,
        "one byte past PARSE_CACHE_MAX_BYTES must bypass the memo"
    );
}

use super::*;

/// #11407: a long run of recursive prefix keywords nests the parser once
/// per keyword; it must hit the same budget as a prefix-operator run.
#[test]
fn keyword_prefix_runs_are_refused_like_prefix_operator_runs() {
    for keyword in ["return", "break", "yield", "become", "if", "match", "while"] {
        let over = format!(
            "fn f() {{ let _v = {}x; }}\n",
            format!("{keyword} ").repeat(3_000)
        );
        assert!(
            rust_nesting_refusal(&over)
                .is_some_and(|reason| reason.contains("rust_nesting_budget")),
            "{keyword} x3000 must be refused"
        );
    }
}

/// #11410: right-associative `=` and `in` links nest the parser once each.
#[test]
fn right_nested_assignment_and_for_in_runs_are_refused() {
    let lets = format!("fn f() {{ if {}x {{}} }}\n", "let _ = ".repeat(3_000));
    let fors = format!("fn f() {{ {}y {{}} }}\n", "for x in ".repeat(3_000));
    let assigns = format!("fn f() {{ {}1; }}\n", "a = ".repeat(3_000));
    for source in [lets, fors, assigns] {
        assert!(
            rust_nesting_refusal(&source)
                .is_some_and(|reason| reason.contains("rust_nesting_budget")),
            "{}",
            &source[..40]
        );
    }
    let ordinary = "fn f(v: Vec<u8>) { let mut a = 1; let b = a == 2; a += 1; for x in v { let _y = x <= 3; } let c = |x| x => y; }\n";
    assert_eq!(rust_nesting_refusal(ordinary), None);
}

/// #11661: left-nested `::`, `as`, call and index chains and `box`
/// patterns must hit the budget too (release builds abort near 100k).
#[test]
fn path_cast_call_index_and_box_chains_are_refused() {
    let cases = [
        format!("fn f() {{ let _v = a{}; }}\n", "::b".repeat(5_000)),
        format!("fn f() {{ let _v = x{}; }}\n", " as u8".repeat(5_000)),
        format!("fn f() {{ let _v = x{}; }}\n", "[0]".repeat(5_000)),
        format!("fn f() {{ let _v = f{}; }}\n", "()".repeat(5_000)),
        format!("fn f() {{ let {}x = 1; }}\n", "box ".repeat(3_000)),
    ];
    for source in cases {
        assert!(
            rust_nesting_refusal(&source)
                .is_some_and(|reason| reason.contains("rust_nesting_budget")),
            "{}",
            &source[..40]
        );
    }
    let ordinary = "use std::collections::BTreeMap;\nfn f(v: Vec<Vec<u8>>, m: BTreeMap<u8, u8>) -> u8 { let a = v[0][1] as u8; let b = std::cmp::max(a, m.get(&1).copied().unwrap_or(0)); g(b)(a) }\n";
    assert_eq!(rust_nesting_refusal(ordinary), None);
}

/// #11572: left-nested `@` binding chains and `break 'a` label runs, and
/// the flat sibling-call controls that must stay accepted.
#[test]
fn binding_and_label_chains_are_refused_and_flat_runs_are_not() {
    let refused = [
        (
            "binding",
            format!("fn f() {{ let {}z = 1; }}\n", "y @ ".repeat(5_000)),
        ),
        (
            "label",
            format!("fn f() {{ let _v = {}x; }}\n", "break 'a ".repeat(5_000)),
        ),
    ];
    for (name, source) in refused {
        assert!(
            rust_nesting_refusal(&source)
                .is_some_and(|reason| reason.contains("rust_nesting_budget")),
            "{name}"
        );
    }
    let flat = [
        (
            "flat macro calls",
            format!("fn f() {{ m!({}); }}\n", "foo() ".repeat(5_000)),
        ),
        (
            "flat macro indexes",
            format!("fn f() {{ m!({}); }}\n", "a[0] ".repeat(5_000)),
        ),
        (
            "flat lifetimes",
            format!("fn f<{}>() {{}}\n", "'a, ".repeat(5_000)),
        ),
    ];
    for (name, source) in flat {
        assert_eq!(rust_nesting_refusal(&source), None, "{name}");
    }
}

/// Comments are trivia between postfix links, including nested comments
/// and line comments containing misleading delimiters.
#[test]
fn postfix_comments_preserve_chain_budget_and_flat_controls() {
    for trivia in [" ", "/* gap */", "/* outer /* inner */ ) ] */", "// ) ]\n"] {
        for postfix in ["()", "[0]"] {
            let link = format!("{trivia}{postfix}");
            for links in [
                0,
                1,
                32,
                RUST_OPERATOR_RUN_BUDGET,
                RUST_OPERATOR_RUN_BUDGET + 1,
            ] {
                let source = format!("fn f() {{ x(){}; }}", link.repeat(links));
                let estimate = estimate_rust_nesting(&source);
                assert_eq!(estimate.operator_run, links, "{trivia:?} {postfix} {links}");
                if links > RUST_OPERATOR_RUN_BUDGET {
                    assert!(
                        rust_nesting_refusal(&source)
                            .is_some_and(|reason| reason.contains("rust_nesting_budget"))
                    );
                    assert!(parse_clean_source_file(&source).is_none());
                } else {
                    assert_eq!(rust_nesting_refusal(&source), None);
                }
            }
            // An intervening identifier starts a flat token-tree sibling.
            let sibling = format!("x{postfix}{trivia}");
            let flat = format!("fn f() {{ m!({}); }}", sibling.repeat(5_000));
            assert_eq!(estimate_rust_nesting(&flat).operator_run, 0);
            assert_eq!(rust_nesting_refusal(&flat), None);
        }
    }
}

#[test]
fn postfix_comment_controls_match_parser_structure() {
    use ra_ap_syntax::SyntaxKind;

    for trivia in ["", "/* gap */", "// gap\n", "/* /* nested */ */"] {
        let source = format!(
            "fn f() {{ x(){}; }}",
            format!("{trivia}(){trivia}[0]").repeat(16)
        );
        let parsed = parse_clean_source_file(&source);
        assert!(
            parsed.is_some(),
            "short postfix chain must parse: {trivia:?}"
        );
        let Some(parse) = parsed else { return };
        let syntax = parse.syntax_node();
        assert_eq!(
            syntax
                .descendants()
                .filter(|node| node.kind() == SyntaxKind::CALL_EXPR)
                .count(),
            17
        );
        assert_eq!(
            syntax
                .descendants()
                .filter(|node| node.kind() == SyntaxKind::INDEX_EXPR)
                .count(),
            16
        );
        assert_eq!(estimate_rust_nesting(&source).operator_run, 32);
    }
    // These intervening tokens must clear the closer state, even when a
    // literal contains a misleading closer or comment delimiter.
    for token in [
        "foo",
        "123",
        "\") /*\"",
        "r#\"] /*\"#",
        "')'",
        "'label",
        ",",
        ";",
    ] {
        let flat = format!(
            "m!({});",
            format!("(){token}/* gap */() separator ").repeat(5_000)
        );
        assert_eq!(estimate_rust_nesting(&flat).operator_run, 0, "{token}");
        assert_eq!(rust_nesting_refusal(&flat), None, "{token}");
    }
}

#[test]
fn ordinary_keyword_use_stays_within_the_nesting_budget() {
    let source = "fn f(a: bool, b: Option<u8>) -> u8 {\n    if a { return 1; }\n    while a { break; }\n    match b { Some(x) if x > 1 => return x, _ => {} }\n    else_ok(if a { 1 } else if !a { 2 } else { 3 })\n}\n";
    assert_eq!(rust_nesting_refusal(source), None);
    let chained = format!("fn f() {{ {}1; }}\n", "return ".repeat(10));
    assert_eq!(rust_nesting_refusal(&chained), None);
}

#[test]
fn block_comment_only_lines_lists_interior_lines_and_not_code_lines() {
    let source = "fn f() {}\n/* name: value\n   x < y\n*/\nlet a = 1; /* tail */\n/* head */ let b = 2;\nlet s = \"/* not a comment\";\nlet c = 3;\n";
    let lines = block_comment_only_lines(source);
    assert_eq!(lines.into_iter().collect::<Vec<_>>(), vec![2, 3, 4]);
}

#[test]
fn block_comment_only_lines_handles_doc_blocks_and_nesting() {
    let source =
        "/*! crate\n For example:\n*/\n/** doc /* nested */ still\ncomment */\nfn g() {}\n";
    let lines = block_comment_only_lines(source);
    assert_eq!(lines.into_iter().collect::<Vec<_>>(), vec![1, 2, 3, 4, 5]);
}

#[test]
fn string_literal_continuation_lines_masks_interior_and_closing_only_lines() {
    let source = "pub fn value() -> u32 { 1 }\npub const TEMPLATE: &str = \"\\\npub mod generated {\n    pub use crate::value;\n}\n\";\n";
    let lines = string_literal_continuation_lines(source);
    assert_eq!(lines.iter().copied().collect::<Vec<_>>(), vec![3, 4, 5, 6]);
    assert!(!lines.contains(&2), "{lines:?}");
}

#[test]
fn string_literal_continuation_lines_covers_raw_and_backslash_continued_strings() {
    let plain = "let s = \"a\\\nb\";\n";
    assert_eq!(
        string_literal_continuation_lines(plain)
            .into_iter()
            .collect::<Vec<_>>(),
        vec![2]
    );
    let raw = "let s = r#\"line1\nline2\"#;\n";
    assert_eq!(
        string_literal_continuation_lines(raw)
            .into_iter()
            .collect::<Vec<_>>(),
        vec![2]
    );
}

#[test]
fn string_literal_continuation_lines_leaves_code_after_a_closing_quote_on_the_same_line() {
    let source = "let s = \"a\nb\"; let live = 1;\n";
    let lines = string_literal_continuation_lines(source);
    assert!(lines.is_empty(), "{lines:?}");
}

#[test]
fn a_rust_2021_gen_identifier_parses_clean_and_real_errors_do_not() {
    // regex-automata: `fn arbitrary(gen: &mut quickcheck::Gen)`. `gen` is
    // reserved in 2024, so the current edition alone rejected the file.
    let legacy = "fn arbitrary(gen: &mut Gen) -> u8 { gen.next() }";
    assert!(
        !SourceFile::parse(legacy, Edition::CURRENT)
            .errors()
            .is_empty(),
        "control: the current edition must reject `gen` as a binding"
    );
    assert!(parse_clean_source_file(legacy).is_some());
    assert!(parse_clean_source_file("fn f() -> u8 { 1 }").is_some());
    assert!(parse_clean_source_file("fn f( {").is_none());
    // An error under both editions keeps the current edition's errors.
    assert!(!parse_source_file("fn gen( {").errors().is_empty());
}

#[test]
fn a_rust_2015_try_macro_parses_clean_and_real_errors_do_not() {
    // regex-syntax 2016: `try!(..)` is a keyword in 2018+, so both newer
    // editions rejected the whole file (#10054).
    let legacy = "fn f(x: Result<u8, ()>) -> Result<u8, ()> { let v = try!(x); Ok(v) }";
    assert!(
        !SourceFile::parse(legacy, Edition::CURRENT)
            .errors()
            .is_empty(),
        "control: the current edition must reject `try!`"
    );
    assert!(
        !SourceFile::parse(legacy, Edition::Edition2021)
            .errors()
            .is_empty(),
        "control: 2021 must reject `try!`"
    );
    assert!(parse_clean_source_file(legacy).is_some());
    assert!(!parse_source_file("fn f( { try!(x)").errors().is_empty());
    // The retry is gated on `try!`: a 2015-only identifier alone stays an error.
    assert!(parse_clean_source_file("fn f(async: u8) -> u8 { async }").is_none());
    // The tree keeps `try!` as a macro call.
    let parse = parse_source_file(legacy);
    assert!(format!("{:#?}", parse.syntax_node()).contains("MACRO_CALL"));
}

fn nested(open: &str, close: &str, levels: usize) -> String {
    format!(
        "pub fn f(x: i32) -> i32 {{ {}x{} }}\n",
        open.repeat(levels),
        close.repeat(levels)
    )
}

#[test]
fn ordinary_rust_is_within_budget() {
    let source = r####"
            // comment with ((((((( and "quotes"
            /* nested /* block */ ((((( */
            pub fn f<'a>(x: &'a [u8], y: &mut Vec<Option<u8>>) -> Result<(), String> {
                let s = "(((((((((((\"(((";
                let r = r#"((((("(((("#;
                let c = '(';
                let q = '\'';
                if x.len() > 3 && !y.is_empty() { return Err(format!("{}", -1)); }
                else if x.is_empty() { *y.first_mut().unwrap_or(&mut None) = None; }
                'outer: loop { break 'outer; }
                Ok(())
            }
        "####;
    let estimate = estimate_rust_nesting(source);
    assert!(estimate.depth <= 6, "{estimate:?}");
    assert!(estimate.else_if_chain <= 1, "{estimate:?}");
    assert!(rust_nesting_refusal(source).is_none());
    assert!(parse_clean_source_file(source).is_some());
}

#[test]
fn deep_nesting_is_refused_before_parsing() {
    // Each shape aborted `ripr check` with a stack overflow in a debug
    // build at 600-1,000 levels before the budget existed.
    let cases = [
        nested("(", ")", 1_000),
        nested("{", "}", 1_000),
        nested("[", "]", 1_000),
        nested("if x > 1 { ", " } else { 0 }", 1_000),
        nested("(|y: i32| ", ")", 1_000),
        format!("pub fn f(x: i32) -> i32 {{ {}x }}\n", "- ".repeat(1_000)),
        format!("pub fn f(x: bool) -> bool {{ {}x }}\n", "!".repeat(1_000)),
        format!(
            "pub fn f(x: i32) -> i32 {{ if x == 0 {{ 0 }} {}else {{ 1 }} }}\n",
            (1..3_000)
                .map(|i| format!("else if x == {i} {{ {i} }} "))
                .collect::<String>()
        ),
        format!("pub fn f(x: i32) -> i32 {{ x{} }}\n", " + 1".repeat(5_000)),
        format!(
            "pub type T = {}u8{};\n",
            "Vec<".repeat(3_000),
            ">".repeat(3_000)
        ),
        format!(
            "pub fn f(x: i32) -> i32 {{ x{} }}\n",
            ".clone()".repeat(5_000)
        ),
        // Short runs per depth that chain through parens into one tree,
        // left-nested and right-nested.
        format!(
            "pub fn f(x: i32) -> i32 {{ {}x{} }}\n",
            "(".repeat(200),
            format!("){}", " + 1".repeat(40)).repeat(200)
        ),
        format!(
            "pub fn f(x: i32) -> i32 {{ {}x{} }}\n",
            format!("{}(", "1 + ".repeat(40)).repeat(200),
            ")".repeat(200)
        ),
        format!(
            "pub fn g(o: &S) -> Option<i32> {{ Some(o{}.v) }}\n",
            ".s.as_ref()?".repeat(20_000)
        ),
    ];
    for (case, source) in cases.iter().enumerate() {
        assert!(
            rust_nesting_refusal(source).is_some(),
            "case {case}: {:?}",
            estimate_rust_nesting(source)
        );
        assert!(parse_clean_source_file(source).is_none(), "case {case}");
    }
}

#[test]
fn nesting_just_under_budget_still_parses() {
    let source = nested("(", ")", RUST_NESTING_BUDGET - 2);
    assert!(rust_nesting_refusal(&source).is_none());
    assert!(parse_clean_source_file(&source).is_some());
}

#[test]
fn literal_contents_do_not_count() {
    let parens = "(".repeat(5_000);
    let source = format!(
        "pub const A: &str = \"{parens}\";\npub const B: &str = r##\"{parens}\"##;\n// {parens}\n/* {parens} */\n"
    );
    // Only the `&str` reference prefix counts.
    assert!(estimate_rust_nesting(&source).depth <= 1);
    assert!(parse_clean_source_file(&source).is_some());
}

/// #9794: cargo's `fence-too-many-dashes.rs` opens with a 230-dash
/// frontmatter fence. The parser lexes the block as one token, so it must
/// not count as an operator chain (it made the whole analysis partial).
#[test]
fn a_terminated_leading_frontmatter_block_is_not_nesting() {
    let fence = "-".repeat(5_000);
    let deep = "(".repeat(5_000);
    for source in [
        format!("{fence}\n[dependencies]\n{fence}\n\n#![feature(frontmatter)]\nfn main() {{}}\n"),
        format!("---\n[dependencies]\nx = \"{deep}\"\n---\nfn main() {{}}\n"),
        "#!/usr/bin/env cargo\n---cargo\n[dependencies]\n---\nfn main() {}\n".to_string(),
        format!("\n\n{fence}\n[dependencies]\n{fence}\nfn main() {{}}\n"),
    ] {
        assert_eq!(rust_nesting_refusal(&source), None, "{:?}", &source[..40]);
        assert!(
            parse_clean_source_file(&source).is_some(),
            "{}",
            &source[..40]
        );
    }
}

/// The skip is only for a terminated block at the top of the file: a
/// dash run anywhere else, or a fence that never closes, keeps its
/// estimate and its refusal.
#[test]
fn dash_runs_outside_a_terminated_leading_block_still_count() {
    let run = "-".repeat(5_000);
    for source in [
        format!("{run}\n[dependencies]\nfn main() {{}}\n"),
        format!("fn main() {{}}\n{run}\n[dependencies]\n{run}\n"),
        format!("fn f() -> i32 {{ {run}1 }}\n"),
        format!("// header\n{run}\n[dependencies]\n{run}\nfn main() {{}}\n"),
        format!("{run}\n[dependencies]\n---\nfn main() {{}}\n"),
        // The parser needs the closing fence to match the opening one.
        format!("---\n[dependencies]\n----\n{run}\nfn main() {{}}\n"),
        // A BOM before the fence keeps it from lexing as frontmatter.
        format!("\u{feff}{run}\n[dependencies]\n{run}\nfn main() {{}}\n"),
        // The parser rejects a block whose closing line has extra
        // dashes or trailing text, or that is followed by a second one.
        format!("---\nA\n----\n{run}\n---\n"),
        format!("---\n---x\n{run}\n---\n"),
        format!("---\n{run}\n---\n\n---\n"),
        format!("#! [x]\n---\n{run}\n---\n"),
        format!("\u{a0}\n---\n{run}\n---\n"),
        // Too short to be a fence, and an inner attribute is not a shebang.
        format!("--\n[dependencies]\n--\n{run}\n"),
        format!("#![feature(frontmatter)]\n---\n{run}\n---\n"),
        // Code after a skipped block is still estimated.
        format!("---\n[dependencies]\n---\nfn f() -> i32 {{ {run}1 }}\n"),
        // An indented fence is not frontmatter to the parser.
        format!("  {run}\n[dependencies]\n  {run}\nfn main() {{}}\n"),
    ] {
        assert!(rust_nesting_refusal(&source).is_some(), "{}", &source[..40]);
    }
}

/// `frontmatter_end` must never skip more than the parser lexes as its
/// frontmatter token: compare against the real token boundary for
/// accepted and rejected shapes (small payloads; the boundary does not
/// depend on size).
#[test]
fn frontmatter_skip_matches_the_parsers_frontmatter_token() {
    let sources = [
        "---\n[dependencies]\n---\nfn main() {}\n",
        "-----\n[dependencies]\n-----\nfn main() {}\n",
        "\n\n---\nx = 1\n---\nfn main() {}\n",
        "#!/usr/bin/env cargo\n---cargo\n[dependencies]\n---\nfn main() {}\n",
        "---\r\nx = 1\r\n---  \r\nfn main() {}\r\n",
        "---\nx = 1\n---\n\nfn main() {}\n",
        "---\nA\n----\nfn main() {}\n---\n",
        "---\n---x\nfn main() {}\n---\n",
        "---\nx = 1\n---\n\n---\nfn main() {}\n",
        "#! [x]\n---\nx = 1\n---\nfn main() {}\n",
        "\u{a0}\n---\nx = 1\n---\nfn main() {}\n",
        "#![feature(frontmatter)]\n---\nx = 1\n---\nfn main() {}\n",
        "--\nx = 1\n--\nfn main() {}\n",
        "  ---\nx = 1\n  ---\nfn main() {}\n",
        "\u{feff}---\nx = 1\n---\nfn main() {}\n",
        "---\nx = 1\nfn main() {}\n",
        "fn main() {}\n",
    ];
    for source in sources {
        let parse = parse_source_file(source);
        let lexed = parse
            .syntax_node()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .find(|token| token.kind() == ra_ap_syntax::SyntaxKind::FRONTMATTER)
            .map_or(0, |token| usize::from(token.text_range().end()));
        let skipped = frontmatter_end(source);
        // Skipping nothing is always safe; skipping must stop at the
        // parser's boundary.
        assert!(
            skipped == 0 || skipped == lexed,
            "{source:?}: skipped {skipped}, parser frontmatter ends at {lexed}"
        );
    }
}

#[test]
fn statement_boundaries_reset_chains() {
    let statements: String = (0..5_000)
        .map(|i| format!("if x > {i} {{ return {i}; }}\n"))
        .collect();
    let source = format!("pub fn f(x: i32) -> i32 {{\n{statements}0 }}\n");
    let estimate = estimate_rust_nesting(&source);
    assert!(estimate.operator_run < 10, "{estimate:?}");
    assert!(rust_nesting_refusal(&source).is_none());

    // Ordinary field and method chains, floats, ranges and `?` reset per
    // statement too, so a long body of them stays within budget.
    let statements: String = (0..5_000)
        .map(|i| format!("let v{i} = self.a.b.get({i}..2).map(|x| x * 1.5)?;\n"))
        .collect();
    let source = format!("fn f(&self) -> Option<f64> {{\n{statements}None }}\n");
    let estimate = estimate_rust_nesting(&source);
    assert!(estimate.operator_run < 32, "{estimate:?}");
    assert!(rust_nesting_refusal(&source).is_none());
}

/// Fuzz finding: a lone `'` in a message (`'git version ...', got: {x}"`)
/// is an unterminated char literal to the parser, so the quote after it is
/// not a string opener. The scan used to treat it as a lifetime, invert
/// string parity, and hide a 4,000-deep paren chain from the budget (stack
/// overflow in `ra_ap_parser`).
#[test]
fn an_unterminated_char_literal_does_not_invert_string_parity() {
    let source = format!(
        "fn f(r: &str) -> String {{ format!(\"expected 'git version ...', got: {{r}}\") }}\nfn g(x: i32) -> i32 {{ {}x {{ 1 }} }}\n",
        "(".repeat(4_000)
    );
    assert!(rust_nesting_refusal(&source).is_some());
    assert!(parse_clean_source_file(&source).is_none());
    // Real chars and lifetimes still close where the lexer closes them.
    for ok in [
        "let c = '\\'';",
        "let c = 'é';",
        "fn f<'a>(x: &'a str) {}",
        "let c = '\\u{1F600}';",
        "let l = 'outer: loop {};",
    ] {
        let at = ok.find('\'').unwrap_or(0);
        assert!(skip_char_or_lifetime(ok, at) > at, "{ok}");
    }
    assert_eq!(skip_char_or_lifetime("'a' x", 0), 3);
    assert_eq!(skip_char_or_lifetime("'a x", 0), 1);
    assert_eq!(skip_char_or_lifetime("'\\'' x", 0), 4);
    assert_eq!(skip_char_or_lifetime("', got\n\"y", 0), 6);
    // An unterminated literal stops at a `/` (a possible comment).
    assert_eq!(skip_char_or_lifetime("', x/ y'", 0), 4);
    assert_eq!(skip_char_or_lifetime("'/' x", 0), 3);
    assert_eq!(skip_char_or_lifetime("''' x", 0), 3);
    // A lone quote outside any string is the case that used to flip parity.
    let source = format!(
        "fn g() {{ let c = 'git version ...', got: x\"; }}\nfn h(x: i32) -> i32 {{ {}x {{ 1 }} }}\n",
        "(".repeat(4_000)
    );
    assert!(rust_nesting_refusal(&source).is_some());
    // `'/'` closes as a char, so the brackets after it still balance.
    let source = "fn f(s: &str) { s.split('/'); s.split('/'); }\n".repeat(300);
    assert!(rust_nesting_refusal(&source).is_none());
    assert_eq!(
        block_comment_only_lines("x = '/'; /* c */\n/* d */\n").len(),
        1
    );
}

/// #21429: a pin check reads the test's file and more short texts than the
/// memo has entries for each assertion. The file must stay.
#[test]
fn short_texts_do_not_push_a_file_out_of_the_memo() {
    let file = rust_source_of_len(SHORT_TEXT_MAX_BYTES + 1);
    assert!(parse_clean_source_file(&file).is_some());
    for n in 0..(PARSE_CACHE_ENTRIES * 2) {
        let short = format!("fn short_beside_a_file_21429_{n}() {{}}\n");
        assert!(parse_clean_source_file(&short).is_some());
    }
    let before = VALIDATION_PASSES.with(std::cell::Cell::get);
    assert!(parse_clean_source_file(&file).is_some());
    let after = VALIDATION_PASSES.with(std::cell::Cell::get);
    assert_eq!(after, before, "the file was parsed again");

    // Files still replace each other, so the memo stays bounded.
    for n in 0..PARSE_CACHE_ENTRIES {
        let other = rust_source_of_len(SHORT_TEXT_MAX_BYTES + 2 + n);
        assert!(parse_clean_source_file(&other).is_some());
    }
    assert!(parse_clean_source_file(&file).is_some());
    let evicted = VALIDATION_PASSES.with(std::cell::Cell::get);
    assert_eq!(evicted - after, PARSE_CACHE_ENTRIES + 1);
}
