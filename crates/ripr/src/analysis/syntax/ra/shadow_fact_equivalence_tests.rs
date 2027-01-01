#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
//! #3727 Slice A: the parser-produced body facts must decide the shared
//! shadow authority EXACTLY like the lexical scanners decide the same
//! masked body, so switching consumers between the two authorities
//! cannot move a verdict. The battery pins scanner equivalence over the
//! #3722/#3728 pin families plus the positional and same-line rules.

use super::*;
use crate::analysis::extract::{
    ShadowAuthority, fact_body_defines_callee_fn, fact_body_let_shadow_line,
    mask_comments_and_strings, test_body_defines_callee_fn, test_body_let_shadow_line,
};

/// The callees every battery body is probed against: shadowing names,
/// prefix-coincidence names, and absent names.
const CALLEES: [&str; 5] = [
    "try_parse_summary",
    "expect_response",
    "parse_summary",
    "try_parse_summary_result",
    "score",
];

fn parser_facts(source: &str) -> Result<(Vec<String>, Vec<LetBindingFact>), String> {
    let parse = SourceFile::parse(source, Edition::CURRENT);
    assert!(
        parse.errors().is_empty(),
        "battery source must parse cleanly: {source}"
    );
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)
        .ok_or_else(|| format!("battery source carries no fn item: {source}"))?;
    let line_index = LineIndex::new(source);
    let fn_token = function
        .fn_token()
        .ok_or_else(|| format!("battery fn carries no fn token: {source}"))?;
    let fn_line = line_index.line(fn_token.text_range().start());
    Ok(collect_body_shadow_facts(
        &function,
        &|offset| line_index.line(offset),
        fn_line,
    ))
}

fn assert_scanner_equivalent(source: &str) -> Result<(), String> {
    let (nested_fn_names, let_bindings) = parser_facts(source)?;
    let masked = mask_comments_and_strings(source);
    for callee in CALLEES {
        assert_eq!(
            fact_body_defines_callee_fn(&nested_fn_names, callee),
            test_body_defines_callee_fn(&masked, callee),
            "fn-defeat verdicts must agree for `{callee}` in:\n{source}"
        );
        assert_eq!(
            fact_body_let_shadow_line(&let_bindings, callee),
            test_body_let_shadow_line(&masked, callee),
            "let-shadow verdicts must agree for `{callee}` in:\n{source}"
        );
    }
    Ok(())
}

#[test]
fn let_inside_macro_token_tree_is_recorded_as_a_shadow() -> Result<(), String> {
    let (_, inside) =
        parser_facts("fn probe() {\n    assert_eq!({ let score = build(); score(1) }, 1);\n}\n")?;
    assert!(
        inside.iter().any(|binding| binding.name == "score"),
        "a block-local `let score` inside a macro argument must shadow: {inside:?}"
    );
    let (_, absent) = parser_facts("fn probe() {\n    assert_eq!(score(1), 1);\n}\n")?;
    assert!(
        absent.iter().all(|binding| binding.name != "score"),
        "no `let` means no shadow fact: {absent:?}"
    );
    let (_, field) = parser_facts(
        "fn probe() {\n    assert_eq!({ let Foo { a: score } = f(); score(1) }, 1);\n}\n",
    )?;
    assert!(
        field.iter().any(|binding| binding.name == "score"),
        "a field pattern's binding name must be recorded: {field:?}"
    );
    let (_, label_only) =
        parser_facts("fn probe() {\n    assert_eq!({ let Foo { a: score } = f(); }, 1);\n}\n")?;
    assert!(
        label_only.iter().any(|binding| binding.name == "score"),
        "shorthand `a: score` binds `score`: {label_only:?}"
    );
    let (_, renamed_field) = parser_facts(
        "fn probe() {\n    assert_eq!({ let Foo { a: renamed } = f(); renamed(1) }, 1);\n}\n",
    )?;
    assert!(
        !renamed_field.iter().any(|binding| binding.name == "a"),
        "struct field labels are not bindings: {renamed_field:?}"
    );
    Ok(())
}

#[test]
fn battery_plain_fn_and_let_shadows_are_equivalent() -> Result<(), String> {
    assert_scanner_equivalent(
        "fn probe() {\n    fn try_parse_summary(raw: &str) -> usize { raw.len() }\n    let r = try_parse_summary(\"x\");\n}\n",
    )?;
    assert_scanner_equivalent(
        "fn probe() {\n    let result = parse_summary(\"@bad\");\n    let try_parse_summary = build();\n    let r = try_parse_summary;\n}\n",
    )?;
    assert_scanner_equivalent("fn probe() {\n    score(1);\n}\n")?;
    assert_scanner_equivalent(
        "fn probe(x: i32) -> i32 {\n    let score = score(x);\n    score\n}\n",
    )?;
    assert_scanner_equivalent(
        "struct Config { score: i32 }\nfn probe() -> i32 {\n    let Config { score: value } = Config { score: 0 };\n    score(value)\n}\n",
    )?;
    Ok(())
}

#[test]
fn battery_let_mut_ref_typed_and_destructuring_are_equivalent() -> Result<(), String> {
    assert_scanner_equivalent(
        "fn probe() {\n    let mut expect_response = mock();\n    expect_response();\n}\n",
    )?;
    assert_scanner_equivalent(
        "fn probe() {\n    let ref parse_summary = owner();\n    let _ = parse_summary;\n}\n",
    )?;
    assert_scanner_equivalent(
        "fn probe() {\n    let try_parse_summary: Vec<u8> = build();\n    drop(try_parse_summary);\n}\n",
    )?;
    assert_scanner_equivalent(
        "fn probe() {\n    let (a, try_parse_summary) = pair();\n    drop((a, try_parse_summary));\n}\n",
    )?;
    assert_scanner_equivalent(
        "fn probe() {\n    let Summary { name, expect_response } = make();\n    drop((name, expect_response));\n}\n",
    )?;
    assert_scanner_equivalent(
        "fn probe() {\n    let Some(score) = opt() else { return };\n    drop(score);\n}\n",
    )?;
    Ok(())
}

#[test]
fn battery_initializer_less_binding_is_equivalent() -> Result<(), String> {
    // #3728 round-5: `let flag;` has no initializer and is not a
    // shadow — the parser facts must skip it exactly like the lexical
    // `;` bound, and must NOT borrow a LATER binding's `=`.
    assert_scanner_equivalent(
        "fn probe() {\n    let flag;\n    flag = true;\n    let try_parse_summary = build();\n    drop(try_parse_summary);\n}\n",
    )?;
    assert_scanner_equivalent(
        "fn probe() {\n    let typed: expect_response;\n    drop(typed);\n}\n",
    )?;
    Ok(())
}

#[test]
fn battery_string_comment_char_and_multiline_shapes_are_equivalent() -> Result<(), String> {
    // #3722/#3728 pins: shadow-shaped text inside strings, comments,
    // char literals, and multiline strings never defeats — the parser
    // facts never see those bytes as syntax at all.
    assert_scanner_equivalent(
        "fn probe() {\n    let text = \"let try_parse_summary = 1;\";\n    let note = \"fn expect_response() {}\";\n    real();\n}\n",
    )?;
    assert_scanner_equivalent(
        "fn probe() {\n    // fn try_parse_summary(raw: &str) {}\n    // let expect_response = build();\n    real();\n}\n",
    )?;
    assert_scanner_equivalent("fn probe() {\n    /* let parse_summary = 1; */\n    real();\n}\n")?;
    assert_scanner_equivalent(
        "fn probe() {\n    let quote = '\"';\n    fn try_parse_summary() {}\n    try_parse_summary();\n}\n",
    )?;
    assert_scanner_equivalent(
        "fn probe() {\n    let doc = \"let score = 1;\nfn parse_summary() {}\";\n    real();\n}\n",
    )?;
    Ok(())
}

#[test]
fn battery_positional_and_same_line_rules_are_equivalent() -> Result<(), String> {
    // A call BEFORE the binding precedes the shadow: no defeat in
    // either authority.
    assert_scanner_equivalent(
        "fn probe() {\n    let r = try_parse_summary(\"x\");\n    let try_parse_summary = build();\n    drop(r);\n}\n",
    )?;
    // Same-line conservative defeat: the binding and the use share a
    // line, and both authorities defeat.
    assert_scanner_equivalent(
        "fn probe() {\n    let try_parse_summary = build(); let r = try_parse_summary();\n}\n",
    )?;
    // A use BEFORE the binding line is not defeated; one at or after
    // it is.
    assert_scanner_equivalent(
        "fn probe() {\n    let r = expect_response(&mut cursor, 12);\n    let expect_response = build();\n    drop((r, expect_response));\n}\n",
    )?;
    Ok(())
}

#[test]
fn battery_nested_fns_and_nested_blocks_are_equivalent() -> Result<(), String> {
    assert_scanner_equivalent(
        "fn probe() {\n    fn outer() {\n        fn try_parse_summary() {}\n    }\n    try_parse_summary();\n}\n",
    )?;
    assert_scanner_equivalent(
        "fn probe() {\n    if ready {\n        let expect_response = build();\n        expect_response();\n    }\n}\n",
    )?;
    assert_scanner_equivalent(
        "fn probe() {\n    let closure = |raw: &str| {\n        let parse_summary = raw.len();\n        parse_summary\n    };\n    drop(closure);\n}\n",
    )?;
    Ok(())
}

#[test]
fn battery_prefix_coincidence_names_are_equivalent() -> Result<(), String> {
    // `let try_parse_summary_result = ..` is a DIFFERENT binding; a
    // `fn try_parse_summary_result` is a DIFFERENT item. Neither
    // defeats a `try_parse_summary` callee in either authority.
    assert_scanner_equivalent(
        "fn probe() {\n    let try_parse_summary_result = build();\n    let r = real();\n    drop((try_parse_summary_result, r));\n}\n",
    )?;
    assert_scanner_equivalent(
        "fn probe() {\n    fn try_parse_summary_result() {}\n    real();\n}\n",
    )?;
    assert_scanner_equivalent(
        "fn probe() {\n    fn score_board() {}\n    let scoring = 1;\n    real(scoring);\n}\n",
    )?;
    Ok(())
}

/// Removal control at the producer boundary (#3727 acceptance): a
/// shadow-bearing body MUST produce non-empty facts on the parser
/// path. A producer regression that silently stops populating the
/// fields fails here instead of quietly letting parser-backed
/// consumers read "no shadow" and over-credit.
#[test]
fn producer_populates_shadow_facts_for_shadow_bearing_bodies() -> Result<(), String> {
    let (nested, bindings) = parser_facts(
        "fn probe() {\n    fn try_parse_summary() {}\n    let expect_response = build();\n    drop(expect_response);\n}\n",
    )?;
    assert!(nested.contains(&"try_parse_summary".to_string()));
    assert!(
        bindings
            .iter()
            .any(|binding| binding.name == "expect_response" && binding.line == 2)
    );
    Ok(())
}

/// #3739 review (devin h0fZ1, codex h6Z9y, gemini h6ZRp, coderabbit
/// h6cfM): the synthetic wrapper in [`shadow_facts_for_body_text`] must
/// CLOSE the fn item it opens. The pre-fix wrapper left the brace
/// unterminated, `SourceFile::parse` reported errors on every input,
/// and the fail-closed branch returned empty facts for every harness
/// body — parser-backed harness subjects then read "no shadow" and a
/// closure-local binding could impersonate the wrapper seam's callee.
/// These controls fail empty: a harness-style closure body with a
/// shadow-bearing `let` and a nested `fn` must produce the non-empty
/// facts its consumers' flag law reads.
#[test]
fn body_text_wrapper_produces_non_empty_facts_for_harness_bodies() {
    let (nested, bindings) = shadow_facts_for_body_text(
        "|| {\n    let try_parse_summary = fake;\n    try_parse_summary(input)\n}",
    );
    assert!(
        bindings
            .iter()
            .any(|binding| binding.name == "try_parse_summary" && binding.line == 1),
        "the harness body's shadow-bearing let must become a fact: {bindings:?}"
    );
    assert!(nested.is_empty(), "a closure body defines no fn items");

    let (nested, bindings) = shadow_facts_for_body_text("{\n    fn fake_helper() {}\n}");
    assert!(
        nested.contains(&"fake_helper".to_string()),
        "a nested fn item in a harness body must become a fact: {nested:?}"
    );
    assert!(bindings.is_empty(), "no let bindings in this body");
}

/// The stored `TestFact` fields are body-relative to the `fn` keyword
/// line — the same base `test.body` gives the lexical scanners — so a
/// parser-backed summary and a lexical scan of the same body agree
/// through the real summarizer, not just the descent helper.
#[test]
fn summarizer_facts_decide_like_the_lexical_scanners_on_test_body() -> Result<(), String> {
    let source = concat!(
        "use fixture::try_parse_summary;\n",
        "\n",
        "#[test]\n",
        "fn misc_edge_case() {\n",
        "    let try_parse_summary = build();\n",
        "    let r = try_parse_summary;\n",
        "}\n",
    );
    let facts = summarize_file_with_parser(std::path::Path::new("tests/fixture.rs"), source)
        .map_err(|error| error.to_string())?;
    let test = facts
        .tests
        .iter()
        .find(|test| test.name == "misc_edge_case")
        .ok_or_else(|| format!("test fact missing: {:?}", facts.tests))?;
    let masked = mask_comments_and_strings(&test.body);
    for callee in CALLEES {
        assert_eq!(
            fact_body_defines_callee_fn(&test.nested_fn_names, callee),
            test_body_defines_callee_fn(&masked, callee),
            "stored facts must equal the lexical scan of `test.body` for `{callee}`"
        );
        assert_eq!(
            fact_body_let_shadow_line(&test.let_bindings, callee),
            test_body_let_shadow_line(&masked, callee),
            "stored let facts must equal the lexical scan of `test.body` for `{callee}`"
        );
    }
    assert!(
        test.let_bindings
            .iter()
            .any(|binding| binding.name == "try_parse_summary" && binding.line == 1),
        "the binding sits on body-relative line 1: {:?}",
        test.let_bindings
    );
    Ok(())
}

/// Consumer-side equivalence for the guarded-match scanner: driving
/// `guarded_result_match_scan_with_shadow_authority` with the parser
/// facts of a body must emit exactly what the lexical entry point
/// emits on the same body.
#[test]
fn guarded_match_scan_with_parser_facts_matches_lexical_scan() -> Result<(), String> {
    let bodies = [
        // Clean guarded match: credited through both authorities.
        "fn probe() {\n    match expect_response(\"busy\", 12) {\n        Ok(v) => assert_eq!(v, 12),\n        Err(e) => panic!(\"{e}\"),\n    }\n}\n",
        // Let-shadowed callee: defeated through both authorities.
        "fn probe() {\n    let expect_response = build();\n    match expect_response(\"busy\", 12) {\n        Ok(v) => assert_eq!(v, 12),\n        Err(e) => panic!(\"{e}\"),\n    }\n}\n",
        // fn-shadowed callee: defeated through both authorities.
        "fn probe() {\n    fn expect_response(a: &str, b: u8) -> Result<u8, String> { Ok(b) }\n    match expect_response(\"busy\", 12) {\n        Ok(v) => assert_eq!(v, 12),\n        Err(e) => panic!(\"{e}\"),\n    }\n}\n",
        // Shadow-shaped text in a string never defeats in either.
        "fn probe() {\n    let note = \"let expect_response = build();\";\n    match expect_response(\"busy\", 12) {\n        Ok(v) => assert_eq!(v, 12),\n        Err(e) => panic!(\"{e}\"),\n    }\n}\n",
    ];
    for body in bodies {
        let (nested, bindings) = parser_facts(body)?;
        let lexical = guarded_result_match_scan_with_shadow_authority(
            body,
            1,
            ShadowAuthority::LexicalMaskedBody,
        );
        let parser_backed = guarded_result_match_scan_with_shadow_authority(
            body,
            1,
            ShadowAuthority::ParserBodyFacts {
                nested_fn_names: &nested,
                let_bindings: &bindings,
            },
        );
        assert_eq!(
            lexical.oracles.len(),
            parser_backed.oracles.len(),
            "oracle counts must agree for:\n{body}"
        );
        for (left, right) in lexical.oracles.iter().zip(parser_backed.oracles.iter()) {
            assert_eq!(left.line, right.line);
            assert_eq!(left.text, right.text);
            assert_eq!(left.kind, right.kind);
        }
        assert_eq!(
            lexical.match_start_lines, parser_backed.match_start_lines,
            "owned-statement lines must agree for:\n{body}"
        );
    }
    Ok(())
}

#[test]
fn parser_bodies_and_verbatim_shapes_share_the_file_allocation() -> Result<(), String> {
    // #5415 step 2 mechanism pin: parser bodies slice exact spans, so
    // they must share the file allocation (one 36MB source instead of
    // ~84MB of substring copies). Synthetic/normalized shape text stays
    // owned by construction; verbatim shapes share.
    let text = "fn alpha(x: i32) -> i32 {\n    if x > 0 {\n        x\n    } else {\n        0\n    }\n}\n#[test]\nfn beta() {\n    assert_eq!(alpha(1), 1);\n}\n";
    let facts = summarize_file_with_parser(Path::new("src/lib.rs"), text)?;
    assert_eq!(facts.functions.len(), 2);
    assert_eq!(facts.tests.len(), 1);
    assert!(
        !facts.probe_shapes.is_empty(),
        "needs shapes to pin sharing"
    );
    let alpha = facts
        .functions
        .iter()
        .find(|function| function.name == "alpha")
        .ok_or("missing alpha")?;
    assert_eq!(
        alpha.body.as_str(),
        &text[..text.find("\n#[test]").unwrap_or(text.len())]
    );
    for body in facts
        .functions
        .iter()
        .map(|function| &function.body)
        .chain(facts.tests.iter().map(|test| &test.body))
    {
        assert!(
            body.shared_source()
                .is_some_and(|arc| Arc::ptr_eq(arc, &facts.source)),
            "parser body must share the file allocation: {body:?}"
        );
    }
    assert!(
        facts.probe_shapes.iter().any(|shape| shape
            .text
            .shared_source()
            .is_some_and(|arc| Arc::ptr_eq(arc, &facts.source))),
        "at least the verbatim predicate shape must share the allocation"
    );
    for shape in &facts.probe_shapes {
        assert!(!shape.text.is_empty());
    }
    Ok(())
}

fn return_error_path_texts(source: &str) -> Result<Vec<String>, String> {
    let facts = summarize_file_with_parser(Path::new("src/lib.rs"), source)?;
    Ok(facts
        .probe_shapes
        .iter()
        .filter(|shape| shape.kind == ProbeShapeKind::ErrorPath)
        .map(|shape| shape.text.as_str().to_string())
        .filter(|text| text.trim_start().starts_with("return"))
        .collect())
}

/// #6904: a `return` inside a closure or `async` block leaves that body,
/// so it must not add an owner `ErrorPath`. Function-level returns stay.
#[test]
fn return_error_path_shapes_skip_closure_and_async_block() -> Result<(), String> {
    let source = concat!(
        "pub enum E { Bad, Other }\n",
        "pub fn parse(x: Option<u8>, flag: bool) -> Result<u8, E> {\n",
        "    let _c = |c: Option<u8>| -> Result<u8, E> {\n",
        "        if c.is_none() { return Err(E::Bad); }\n",
        "        return c.ok_or(E::Bad)?;\n",
        "    };\n",
        "    let _a = async {\n",
        "        if flag { return Err(E::Bad); }\n",
        "        return x.ok_or(E::Bad)?;\n",
        "    };\n",
        "    if flag { return Err(E::Other); }\n",
        "    return x.ok_or(E::Other)?;\n",
        "}\n",
    );
    let return_errors = return_error_path_texts(source)?;
    assert_eq!(
        return_errors,
        vec![
            "return Err(E::Other)".to_string(),
            "return x.ok_or(E::Other)?".to_string(),
        ],
        "closure/async returns must not add owner ErrorPath: {return_errors:?}"
    );
    let facts = summarize_file_with_parser(Path::new("src/lib.rs"), source)?;
    let nested_returns: Vec<&str> = facts
        .probe_shapes
        .iter()
        .filter(|shape| shape.kind == ProbeShapeKind::ReturnValue)
        .map(|shape| shape.text.as_str())
        .filter(|text| text.contains("E::Bad"))
        .collect();
    assert!(
        nested_returns
            .iter()
            .any(|text| text.contains("return Err(E::Bad)")),
        "ReturnValue for a nested return Err must stay: {nested_returns:?}"
    );
    Ok(())
}

#[test]
fn nested_fn_still_emits_its_own_return_error_path() -> Result<(), String> {
    let source = concat!(
        "pub enum E { Bad }\n",
        "pub fn parse() -> Result<u8, E> {\n",
        "    fn inner() -> Result<u8, E> {\n",
        "        return Err(E::Bad);\n",
        "    }\n",
        "    inner()\n",
        "}\n",
    );
    let return_errors = return_error_path_texts(source)?;
    assert_eq!(
        return_errors,
        vec!["return Err(E::Bad)".to_string()],
        "the nested fn's own walk must still emit its return: {return_errors:?}"
    );
    Ok(())
}

/// RIPR-SPEC-0228: which assignments are probed as field writes.
#[test]
fn field_assignment_path_reads_single_line_plain_self_field_writes() {
    let path = |statement: &str| {
        let source = format!("impl P {{ fn f(&mut self) {{ {statement} }} }}");
        let parse = SourceFile::parse(&source, Edition::CURRENT);
        parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::BinExpr::cast)
            .and_then(|bin_expr| field_assignment_path(&bin_expr))
    };
    for (statement, expected) in [
        ("self.count += 2 - 1;", "count"),
        ("self.child.count = 0;", "child.count"),
        ("self.state = State::Done;", "state"),
        ("self.total <<= 1;", "total"),
        ("self.z\u{e4}hler = 1;", "z\u{e4}hler"),
        // A trailing comment is trivia outside the assignment node.
        ("self.total += 1 /* c */;", "total"),
    ] {
        assert_eq!(path(statement).as_deref(), Some(expected), "{statement}");
    }
    for statement in [
        "self.0 = 1;",
        "self.r#type = 1;",
        "self.count =\n    self.count + 1;",
        "self.label = compute(2);",
        "self.count = self.count + compute(2);",
        "self.count = (self.size() as u32) * 2;",
        "self.ok = !self.a.is_empty();",
        "self.label = self.name.clone();",
        "self.label = format!(\"x\");",
        "self.count = parse()?;",
        "count += 1;",
        "other.count = 1;",
        "self.items[0] = 1;",
        "self.count == 1;",
        "self.locked = self.count >= 4;",
        "self.ok = self.a && self.b;",
        "self.count = if self.locked { 2 } else { 5 };",
        "self.count = match self.locked { true => 1, false => 2 };",
        // #8061 review: a block can leave the owner before the write,
        // and a comment hides the write from the textual reader.
        "self.count = { let Some(n) = self.next else { return }; n };",
        "self.count = { 1 };",
        "self.count = loop { break 2 };",
        "self.count /* c */ += 1;",
        "self.count += /* c */ 1;",
    ] {
        assert_eq!(path(statement), None, "{statement}");
    }
}

/// Whether the parser facts read the `score(` marked `/*here*/` as shadowed,
/// by call offset and by call line.
fn marked_call_is_shadowed(source: &str) -> Result<(bool, bool), String> {
    let (nested_fn_names, let_bindings) = parser_facts(source)?;
    let at = source
        .find("/*here*/score(")
        .map(|at| at + "/*here*/".len())
        .ok_or_else(|| format!("no marked call in:\n{source}"))?;
    let line = source
        .get(..at)
        .map_or(0, |head| head.matches('\n').count());
    let authority = ShadowAuthority::ParserBodyFacts {
        nested_fn_names: &nested_fn_names,
        let_bindings: &let_bindings,
    };
    let anchor = source.find("fn ").unwrap_or(0);
    Ok((
        authority.body_shadows_call_at("", "score", at - anchor, line),
        authority.body_shadows_callee_at_line("", "score", line),
    ))
}

#[test]
fn a_pattern_binding_shadows_calls_inside_its_scope() -> Result<(), String> {
    for source in [
        "fn t() {\n if let Some(score) = make() {\n /*here*/score(1);\n }\n}",
        "fn t() {\n if let Some(score) = make() && /*here*/score(1) > 0 {}\n}",
        "fn t() {\n while let Some(score) = next() {\n /*here*/score(1);\n }\n}",
        "fn t() {\n match make() {\n score => /*here*/score(1),\n };\n}",
        "fn t() {\n match make() {\n Some(score) if /*here*/score(1) > 0 => {}\n _ => {}\n }\n}",
        "fn t() {\n let run = |score: F| {\n /*here*/score(1);\n };\n}",
        "fn t(score: F) {\n /*here*/score(1);\n}",
        "fn t() {\n for score in all() {\n /*here*/score(1);\n }\n}",
        "fn t() {\n for (r#score, _) in all() { /*here*/score(1); }\n}",
        "fn t() {\n assert!({ for score in all() { /*here*/score(1); } true });\n}",
        "fn t() {\n assert!(match make() { Some(score) => /*here*/score(1) == 1, None => false });\n}",
        "fn t() {\n assert_eq!(make().map(|score| /*here*/score(1)), Some(1));\n}",
        "fn t() {\n check! {\n if let Some(score) = make() { /*here*/score(1); }\n }\n}",
        "fn t() {\n assert!(vec![make().map(|score| /*here*/score(1))].len() == 1);\n}",
    ] {
        assert_eq!(marked_call_is_shadowed(source)?, (true, true), "{source}");
    }
    Ok(())
}

#[test]
fn a_pattern_binding_leaves_calls_outside_its_scope_alone() -> Result<(), String> {
    for source in [
        "fn t() {\n if let Some(score) = make() {\n score(1);\n }\n /*here*/score(1);\n}",
        "fn t() {\n if let Some(score) = make() {\n score(1);\n } else {\n /*here*/score(1);\n }\n}",
        "fn t() {\n if let Some(score) = /*here*/score(1) {\n score(1);\n }\n}",
        "fn t() {\n for score in [/*here*/score(1)] {\n score(1);\n }\n}",
        "fn t() {\n match /*here*/score(1) {\n score => score(1),\n };\n}",
        "fn t() {\n match make() {\n Some(score) => score(1),\n None => /*here*/score(1),\n };\n}",
        "fn t() {\n let run = |score: F| {\n score(1);\n };\n /*here*/score(1);\n}",
        "fn t() {\n assert!(make().map(|score| score(1)).is_some());\n /*here*/score(1);\n}",
    ] {
        let (by_offset, _) = marked_call_is_shadowed(source)?;
        assert!(!by_offset, "{source}");
    }
    Ok(())
}

#[test]
fn a_pattern_name_its_scope_does_not_call_is_not_recorded() -> Result<(), String> {
    for source in [
        "fn t() {\n for score in all() {\n assert_eq!(score, 1);\n }\n score(1);\n}",
        "fn t() {\n all().map(|score| score.score(1) + Table::score(1));\n}",
        "fn t() {\n let text = stringify!(|score| score(1));\n}",
    ] {
        let (_, let_bindings) = parser_facts(source)?;
        assert!(
            let_bindings.iter().all(|binding| binding.name != "score"),
            "{source}: {let_bindings:?}"
        );
    }
    Ok(())
}

/// maturin gives an rstest case a block value (#23064). Its `let` stands
/// before the function's `fn`, so it has no offset in the body.
#[test]
fn a_binding_in_an_attribute_is_not_the_functions_own() -> Result<(), String> {
    for attribute in [
        "#[case::sub_dir({\n    let score = make();\n    if cfg!(unix) { score.zig() } else { score }\n})]",
        "#[case({ let score = 1; score })]",
        "#[doc = pick!(|score| score(1))]",
        "#[doc = pick!(match make() { score => score(1) })]",
    ] {
        let source = format!("{attribute}\nfn t(n: u32) {{\n let kept = n;\n score(kept);\n}}");
        let parse = SourceFile::parse(&source, Edition::CURRENT);
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)
            .ok_or_else(|| format!("no function: {source}"))?;
        let line_index = LineIndex::new(&source);
        let line_of = |offset| line_index.line(offset);
        // The oracle reader counts lines from the attributes on.
        let (_, let_bindings) = collect_body_shadow_facts(&function, &line_of, 1);
        let names: Vec<&str> = let_bindings
            .iter()
            .map(|bound| bound.name.as_str())
            .collect();
        assert_eq!(names, ["kept"], "{source}");
    }
    Ok(())
}
