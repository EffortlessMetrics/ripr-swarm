#![cfg(not(ripr_lib_test_skip = "analysis::extract"))]
use super::*;

fn alias_call_names(body: &str) -> Vec<(usize, String)> {
    extract_call_facts(body, 1)
        .into_iter()
        .map(|call| (call.line, call.name))
        .collect()
}

#[test]
fn local_function_alias_call_also_reads_as_call_to_the_aliased_function() {
    // chrono 6adaa52: the test calls the changed `from_isoywd_opt`
    // only through a `let` alias.
    let body = "fn t() {\n    let from_isoywd = NaiveDate::from_isoywd_opt;\n    assert_eq!(from_isoywd(i32::MIN, 1, Weekday::Mon), None);\n}\n";
    let names = alias_call_names(body);
    assert!(names.contains(&(3, "from_isoywd".to_string())), "{names:?}");
    assert!(
        names.contains(&(3, "from_isoywd_opt".to_string())),
        "{names:?}"
    );
    // The binding line itself is not a call.
    assert!(!names.iter().any(|(line, _)| *line == 2), "{names:?}");
}

fn alias_fact_text(body: &str, name: &str) -> Vec<String> {
    extract_call_facts(body, 1)
        .into_iter()
        .filter(|call| call.name == name)
        .map(|call| call.text.to_string())
        .collect()
}

#[test]
fn alias_fact_text_is_the_aliased_path_call_not_the_whole_line() {
    // The fact reads as if the test spelled `Gate::target(0)`: a
    // target-looking substring in a string on the same line lends neither
    // arguments (activation `call_arguments`) nor a bare free-call spelling.
    let body = "fn t() {\n let f = Gate::target;\n assert_eq!(f(0), \"target(100)\");\n}\n";
    assert_eq!(alias_fact_text(body, "target"), vec!["Gate::target(0)"]);
    // A module-qualified free function keeps its qualifier.
    let body = "fn t() {\n let f = crate::util::parse_value;\n assert_eq!(f (1, g(2)), 3);\n}\n";
    assert_eq!(
        alias_fact_text(body, "parse_value"),
        vec!["crate::util::parse_value(1, g(2))"]
    );
}

#[test]
fn single_segment_alias_is_not_resolved() {
    // `target` may be a local closure or fn-pointer parameter, not a
    // function item, so a bare right-hand side proves nothing.
    for body in [
        "fn t() {\n let target = |x: u8| x + 1;\n let f = target;\n f(1);\n}\n",
        "fn t(target: fn(u8) -> u8) {\n let f = target;\n f(1);\n}\n",
        "fn t() {\n let f = parse_value;\n f(1);\n}\n",
    ] {
        let names = alias_call_names(body);
        assert!(
            !names
                .iter()
                .any(|(_, name)| name == "target" || name == "parse_value"),
            "{body}: {names:?}"
        );
    }
}

#[test]
fn path_value_map_calls_add_owner_reach_on_assert_line() {
    let calls = extract_call_facts(
        "    assert_eq!(vec![1, 2].into_iter().map(inc).collect::<Vec<_>>(), vec![2, 3]);",
        7,
    );
    assert!(calls.iter().any(|call| call.name == "inc"), "{calls:?}");
}

#[test]
fn safe_typed_function_pointer_calls_keep_their_target_and_arguments() {
    for target in ["target", "crate::real::target"] {
        let body =
            format!("fn t() {{\n let f: fn(u32) -> u32 = {target};\n assert_eq!(f (2), 6);\n}}");
        assert_eq!(alias_fact_text(&body, "target"), [format!("{target}(2)")]);
        assert_eq!(
            local_fn_pointer_call(&body, "f (2)", "assert_eq!(f (2), 6)", 2),
            Some(format!("{target}(2)"))
        );
    }
}

#[test]
fn typed_pointer_resolution_refuses_local_targets_and_ambiguous_uses() {
    for body in [
        "fn t(target: fn(u32) -> u32) { let f: fn(u32) -> u32 = target; f(2); }",
        "fn t() { let target = |x| x; let f: fn(u32) -> u32 = target; f(2); }",
        "fn t() { fn target(x: u32) -> u32 { x } let f: fn(u32) -> u32 = target; f(2); }",
        "fn t() { let mut f: fn(u32) -> u32 = target; f(2); }",
        "fn t() { let f: fn(u32) -> u32 = target; let f = other; f(2); }",
        "fn t() { let f: fn(u32) -> u32 = target; pass(f); f(2); }",
        "fn t() { let f: unsafe fn(u32) -> u32 = target; f(2); }",
        "fn t() { let f: extern \"C\" fn(u32) -> u32 = target; f(2); }",
        "fn t() { let f: Callable = target; f(2); }",
        "fn t() { ignored! { let f: fn(u32) -> u32 = target; f(2); } }",
        "fn t() { let _: fn(u32) -> u32 = target; _(2); }",
    ] {
        let body = body.replace("f(2);", "assert_eq!(f(2), 6);");
        // The general lexical scanner may also record the declaration
        // `fn target(..)`. This refusal is about added alias projections.
        let mut projected = Vec::new();
        function_alias::add_local_alias_calls(
            &mask_comments_and_strings(&body),
            &body,
            1,
            &mut projected,
        );
        assert!(projected.is_empty(), "{body}: {projected:?}");
        assert!(
            local_fn_pointer_call(&body, "f(2)", "assert_eq!(f(2), 6)", 0).is_none(),
            "{body}"
        );
    }
}

#[test]
fn typed_pointer_refuses_scope_escape_attributes_and_shadowing() {
    for body in [
        "fn t() { if false { let f: fn(u32) -> u32 = target; f(0); } assert_eq!(f(2), 6); }",
        "fn t() { let f: fn(u32) -> u32 = crate::target; { fn r#f(_: u32) -> u32 { 6 } assert_eq!(f(2), 6); } }",
        "fn t() { let f: fn(u32) -> u32 = crate::target; { use decoy::*; assert_eq!(f(2), 6); } }",
        "fn t() { #[cfg(any())] let f: fn(u32) -> u32 = crate::target; assert_eq!(f(2), 6); }",
        "fn t() { let f: fn(u32) -> u32 = crate::target; { struct f(u32); let _ = f(2); } }",
    ] {
        assert!(alias_fact_text(body, "target").is_empty(), "{body}");
        assert!(
            local_fn_pointer_call(body, "f(2)", "assert_eq!(f(2), 6)", 0).is_none(),
            "{body}"
        );
    }
}

#[test]
fn typed_pointer_pin_requires_the_adjacent_original_assertion() {
    let body = "fn t() {\n let f: fn(u32) -> u32 = target;\n assert_eq!(f(2), 6);\n { assert_eq!(f(2), 6); }\n}";
    assert!(local_fn_pointer_call(body, "f(2)", "assert_eq!(f(2), 6)", 2).is_some());
    assert!(local_fn_pointer_call(body, "f(2)", "assert_eq!(f(2), 6)", 3).is_none());
    let body = "fn t() { let f: fn(u32) -> u32 = target; let _ = f(0); assert_eq!(f(2), 6); }";
    assert!(local_fn_pointer_call(body, "f(2)", "assert_eq!(f(2), 6)", 0).is_none());
}

#[test]
fn refused_annotations_consume_the_typed_alias_budget() {
    for (refused, accepted) in [(63, true), (64, false)] {
        let mut body = String::from("fn t() {\n");
        for at in 0..refused {
            body.push_str(&format!("let _discard{at}: Callable = other;\n"));
        }
        body.push_str("let f: fn(u32) -> u32 = target;\nassert_eq!(f(2), 6);\n}");
        assert_eq!(!alias_fact_text(&body, "target").is_empty(), accepted);
    }
}

#[test]
fn alias_bound_inside_a_macro_token_tree_is_not_resolved() {
    for body in [
        "fn t() {\n let s = stringify!(let f = Type::target; f(1));\n}\n",
        "fn t() {\n m! { let f = Type::target; f(1); }\n}\n",
    ] {
        let names = alias_call_names(body);
        assert!(!names.iter().any(|(_, name)| name == "target"), "{names:?}");
    }
    // The same binding outside a macro still resolves.
    let names = alias_call_names("fn t() {\n let f = Type::target;\n f(1);\n}\n");
    assert!(names.contains(&(3, "target".to_string())), "{names:?}");
}

#[test]
fn ambiguous_or_non_function_aliases_are_not_resolved() {
    let cases = [
        // reassigned / shadowed by a second binding
        "fn t() {\n let f = real::target;\n f(1);\n let f = other;\n f(2);\n}\n",
        // mutable binding can be reassigned
        "fn t() {\n let mut f = real::target;\n f(1);\n}\n",
        // A type alias does not establish a function-pointer annotation.
        "fn t() {\n let f: Callable = real::target;\n f(1);\n}\n",
        // alias passed along or captured: not only direct calls
        "fn t() {\n let f = real::target;\n run(f);\n f(1);\n}\n",
        // closure parameter reuses the name
        "fn t() {\n let f = real::target;\n let g = |f: u8| f(1);\n f(2);\n}\n",
        // nested fn shadows the alias
        "fn t() {\n let f = real::target;\n fn f() {}\n f();\n}\n",
        // used before the binding
        "fn t() {\n f(1);\n let f = real::target;\n}\n",
        // right side is a call result, not a function path
        "fn t() {\n let f = real::target(1);\n f(2);\n}\n",
        // method path, not a plain function path
        "fn t() {\n let f = value.target;\n f(2);\n}\n",
        // type-like final segment (unit struct or variant), not a function
        "fn t() {\n let f = real::Target;\n f(2);\n}\n",
        // fn parameter reuses the name
        "fn t() {\n let f = real::target;\n fn inner(f: fn()) { f(); }\n f(2);\n}\n",
        // pattern binding reuses the name
        "fn t() {\n let f = real::target;\n if let Some(f) = x { f(1); }\n f(2);\n}\n",
        // loop binding reuses the name
        "fn t() {\n let f = real::target;\n for f in xs { f(1); }\n f(2);\n}\n",
        // macro mention of the name
        "fn t() {\n let f = real::target;\n f!(1);\n f(2);\n}\n",
        // struct field mention of the name
        "fn t() {\n let f = real::target;\n let s = S { f: 1 };\n f(2);\n}\n",
        // alias inside a string or comment
        "fn t() {\n // let f = real::target;\n f(2);\n}\n",
    ];
    for body in cases {
        // An alias credit is a fact spelled as the aliased path call
        // (`real::target(..)`); `target(1)` on the binding line is a
        // real call and reads as `let f = ..`.
        let credited = extract_call_facts(body, 1).into_iter().any(|call| {
            matches!(call.name.as_str(), "target" | "Target" | "other")
                && (call.text.starts_with("real::") || call.text.starts_with("other("))
        });
        assert!(!credited, "{body}");
    }
}

#[test]
fn text_inside_stringify_is_no_call() {
    // #20189: `stringify!` renders its tokens and runs none of them.
    let names = |body: &str| -> Vec<String> {
        extract_call_facts(body, 1)
            .into_iter()
            .map(|call| call.name)
            .collect()
    };
    for body in [
        "fn t() { let _ = stringify!(owner(5, 3)); }",
        "fn t() { let _ = vec![{ stringify ! { a(owner()) } }]; }",
        "fn t() { let _ = stringify!(\n    owner(5, 3)\n); }",
    ] {
        assert!(
            !names(body)
                .iter()
                .any(|name| name == "owner" || name == "a"),
            "{body}: {:?}",
            names(body)
        );
    }
    // Controls: a call beside the quoted text, and in another macro, runs.
    for body in [
        "fn t() { let _ = stringify!(x()); owner(5); }",
        "fn t() { my_stringify!(owner(5)); }",
        "fn t() { let _ = vec![stringify!(\")\"), owner(5)]; }",
    ] {
        assert!(names(body).iter().any(|name| name == "owner"), "{body}");
    }
}

#[test]
fn lifetimes_and_labels_do_not_mask_call_and_literal_facts() {
    // #3633 review (devin LYzZ + coderabbit LtlJ): nearby lifetime and
    // label apostrophes used to pair with char-literal openings and
    // erase live calls and numbers between them. Both extractors keep
    // the evidence.
    let body = "fn f<'a>() { x(7); 'b'; }\nfn g() { 'lbl: loop { keep(2); } }\n";

    let calls = extract_call_facts(body, 1);
    let call_names: Vec<&str> = calls.iter().map(|call| call.name.as_str()).collect();
    assert!(
        call_names.contains(&"x") && call_names.contains(&"keep"),
        "{call_names:?}"
    );

    let literals = super::super::extract_literal_facts(body, 1);
    let literal_values: Vec<&str> = literals
        .iter()
        .map(|literal| literal.value.as_str())
        .collect();
    assert!(
        literal_values.contains(&"7") && literal_values.contains(&"2"),
        "{literal_values:?}"
    );
}

#[test]
fn given_control_flow_and_assertion_like_calls_when_extracting_then_skips_non_function_names() {
    let calls = extract_call_facts(
        r#"if(condition) {}
while(condition) {}
assert_eq(actual, expected);
real_call(1);
"#,
        10,
    );

    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].line, 13);
    assert_eq!(calls[0].name, "real_call");
    assert_eq!(calls[0].text, "real_call(1);");
}

#[test]
fn call_extraction_ignores_comment_and_string_mentions() {
    let calls = extract_call_facts(
        r#"// fake_call()
let note = "device_labels(";
real_call(1);
"#,
        20,
    );

    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].line, 22);
    assert_eq!(calls[0].name, "real_call");
    assert_eq!(calls[0].text, "real_call(1);");
}

#[test]
fn attribute_arguments_are_not_calls_but_code_after_them_is() {
    let calls = extract_call_facts(
        r#"#[derive(Error, Debug)]
#[error("braced {msg}")]
struct E { msg: String }
#![cfg_attr(test, allow(dead_code))]
# [ should_panic(expected = "x") ]
let v = vec![derive_me(1)];
real_call(E { msg: build(2) });
"#,
        40,
    );

    assert_eq!(call_names(&calls), vec!["derive_me", "build", "real_call"]);
    assert_eq!(calls[0].line, 45);
}

// rstest parameter attributes run their arguments, so those stay calls,
// while a sibling `#[allow(..)]` on the same parameter list does not.
#[test]
fn parameter_attributes_that_run_their_arguments_stay_calls() {
    let calls = extract_call_facts(
        "fn t(#[values(score(1), score(2))] x: u8, #[rstest::with(make())] y: u8, #[allow(unused)] z: u8) {\n",
        1,
    );

    // Same-line calls are deduplicated; `values`, `with` and `t` keep their
    // pre-#6924 reading.
    assert_eq!(
        call_names(&calls),
        vec!["make", "score", "t", "values", "with"]
    );
}

// Malformed source: the scan stops at an unclosed attribute, so it and
// every later attribute in the body keep the plain call reading.
#[test]
fn an_unclosed_attribute_keeps_the_plain_call_reading() {
    let calls = extract_call_facts("before(1);\n#[derive(Error\n", 1);

    assert_eq!(call_names(&calls), vec!["before", "derive"]);
}

/// A generic list that opens the line has no room for `::` before it. It is
/// no turbofish, and later calls on the line are still read.
#[test]
fn a_generic_list_at_the_start_of_a_line_is_no_turbofish() {
    for line in ["<T>(value) + total(1)", "x<T>(value) + total(1)"] {
        assert_eq!(
            call_names(&extract_call_facts(line, 1)),
            ["total"],
            "{line}"
        );
    }
    assert_eq!(turbofish_start("f::<T>", 6), Some(1));
    assert_eq!(turbofish_start("::<T>", 5), Some(0));
    assert_eq!(turbofish_start(":<T>", 4), None);
    assert_eq!(turbofish_start("<T>", 3), None);
}

#[test]
fn call_extraction_recognizes_turbofish_function_calls() {
    let calls = extract_call_facts(
        r#"
let rendered = render_pipeline::<String>("alpha");
let value = TypeName::new::<usize>();
let parsed = crate::parser::parse::<u64>("42");
let spaced = render_pipeline ("beta");
"#,
        30,
    );

    assert_eq!(
        call_names(&calls),
        vec!["render_pipeline", "new", "parse", "render_pipeline"]
    );
    assert_eq!(calls[0].line, 31);
    assert_eq!(
        calls[0].text,
        "let rendered = render_pipeline::<String>(\"alpha\");"
    );
    assert_eq!(calls[3].line, 34);
    assert_eq!(calls[3].text, "let spaced = render_pipeline (\"beta\");");
}

#[test]
fn repeated_calls_on_one_long_line_collapse_and_share_the_line() {
    // A chain of N `.f()` calls on one line used to push N facts that
    // each copied the whole line (quadratic memory). Distinct names on
    // that line must read one allocation, not a private copy each.
    let n = 5_000;
    let body = format!("fn a(){{ x{};}}\n", ".f()".repeat(n));
    let calls = extract_call_facts(&body, 1);
    assert_eq!(call_names(&calls), vec!["a", "f"]);
    assert_eq!(calls[1].text.len(), body.trim().len());
    assert!(calls[0].text.shares_allocation(&calls[1].text));
}

#[test]
fn the_per_line_budget_keeps_the_first_names_in_scan_order() {
    let total = MAX_CALL_FACTS_PER_LINE + 50;
    let names: Vec<String> = (0..total).map(|index| format!("g{index}")).collect();
    // `g0` repeats after the budget filled; `g300` is first seen past it
    // and repeats too.
    let body = format!(
        "fn a(){{ {}.g0().g300().g300();}}\n",
        names.join("().") + "()"
    );
    let calls = extract_call_facts(&body, 1);
    assert_eq!(calls.len(), MAX_CALL_FACTS_PER_LINE);
    let kept: std::collections::BTreeSet<&str> =
        calls.iter().map(|call| call.name.as_str()).collect();
    // `a` is scanned first, then g0..g254.
    assert!(kept.contains("a"));
    assert!(kept.contains("g0") && kept.contains("g254"));
    assert!(!kept.contains("g255") && !kept.contains("g300"));
    assert!(has_saturated_line(calls.iter()));
}

#[test]
fn line_at_call_budget_reads_only_its_own_line() {
    let names: Vec<String> = (0..MAX_CALL_FACTS_PER_LINE + 5)
        .map(|index| format!("g{index}"))
        .collect();
    let body = format!(
        "fn a(){{ {};}}\nfn b(){{ x.f(); }}\n",
        names.join("().") + "()"
    );
    let calls = extract_call_facts(&body, 1);
    assert!(line_at_call_budget(calls.iter(), 1));
    assert!(!line_at_call_budget(calls.iter(), 2));
}

#[test]
fn a_line_under_the_budget_is_not_saturated() {
    let calls = extract_call_facts("fn a(){ x.f().g(); }\n", 1);
    assert!(!has_saturated_line(calls.iter()));
}

#[test]
fn calls_with_distinct_names_on_one_line_share_one_line_allocation() {
    let names: Vec<String> = (0..MAX_CALL_FACTS_PER_LINE + 50)
        .map(|index| format!("g{index}"))
        .collect();
    let body = format!("fn a(){{ {};}}\n", names.join("().") + "()");
    let calls = extract_call_facts(&body, 1);
    // The budget bounds the facts for the line, and every kept fact
    // reads the same allocation instead of a private copy.
    assert_eq!(calls.len(), MAX_CALL_FACTS_PER_LINE);
    assert!(
        calls
            .iter()
            .all(|call| call.text.shares_allocation(&calls[0].text))
    );
}

#[test]
fn offset_inside_macro_invocation_delimiters_skips_token_tree_text() {
    let masked = crate::analysis::extract::mask_comments_and_strings(
        "fn t() {\n let s = stringify!(#[derive(Error)]);\n #[derive(Error)]\n struct E;\n}\n",
    );
    let attrs = attribute_ranges(&masked);
    let derive_offsets: Vec<usize> = attrs
        .into_iter()
        .filter(|range| masked[range.clone()].contains("derive("))
        .map(|range| range.start)
        .collect();
    assert_eq!(derive_offsets.len(), 2);
    assert!(offset_inside_macro_invocation_delimiters(
        &masked,
        derive_offsets[0]
    ));
    assert!(!offset_inside_macro_invocation_delimiters(
        &masked,
        derive_offsets[1]
    ));
}

#[test]
fn offset_inside_macro_invocation_delimiters_skips_macro_rules_definition_bodies() {
    let masked = crate::analysis::extract::mask_comments_and_strings(
        "macro_rules! unused {\n    () => { #[derive(Error)] struct E; };\n}\n\
             #[test]\nfn smoke() {}\n",
    );
    let attrs = attribute_ranges(&masked);
    let derive_offsets: Vec<usize> = attrs
        .into_iter()
        .filter(|range| masked[range.clone()].contains("derive("))
        .map(|range| range.start)
        .collect();
    assert_eq!(derive_offsets.len(), 1);
    assert!(offset_inside_macro_invocation_delimiters(
        &masked,
        derive_offsets[0]
    ));
}

/// The one-pass answer for every offset agrees with the former
/// per-offset scan (kept here as the reference): rescan the prefix,
/// `rfind` the last `macro_rules!` before each delimiter.
#[test]
fn batched_macro_delimiter_offsets_match_the_per_offset_scan() {
    fn reference(masked: &str, offset: usize) -> bool {
        let bytes = masked.as_bytes();
        let mut stack: Vec<bool> = Vec::new();
        for (index, byte) in bytes[..offset.min(bytes.len())].iter().enumerate() {
            match byte {
                b'(' | b'[' | b'{' => {
                    let before = masked[..index].trim_end();
                    let invocation = before.as_bytes().last() == Some(&b'!');
                    let marker = before.rfind(MACRO_RULES_MARKER);
                    stack
                        .push(invocation || macro_rules_definition_opens_delimiter(before, marker));
                }
                b')' | b']' | b'}' => {
                    stack.pop();
                }
                _ => {}
            }
        }
        stack.into_iter().any(|is_macro| is_macro)
    }
    let sources = [
        "macro_rules! m {\n    () => { #[derive(A)] struct E; };\n}\n#[derive(B)]\nstruct F;\n",
        "fn f() { vec![1, (2)]; m!{ x { y } } }\n#[derive(C)] struct G { a: [u8; 2] }\n",
        "macro_rules!   spaced\n( ($x:expr) => {{ $x }} )\nmacro_rules! 9bad { }\nstruct H(u8);\n)] unbalanced (",
        "fn a() { b(); }\nmacro_rules! m { () => { c(); }; }\nfn d() { e(); }\n",
        "",
    ];
    for source in sources {
        let masked = crate::analysis::extract::mask_comments_and_strings(source);
        let span = masked.len() + 3;
        // Every offset once, out of order (even offsets descending, then
        // odd ones ascending), plus a duplicate, so neither sorted nor
        // reversed order is assumed and no offset is skipped.
        let mut offsets: Vec<usize> = (0..span).filter(|step| step % 2 == 0).rev().collect();
        offsets.extend((0..span).filter(|step| step % 2 == 1));
        let mut covered = offsets.clone();
        covered.sort_unstable();
        assert_eq!(
            covered,
            (0..span).collect::<Vec<_>>(),
            "every offset is checked"
        );
        offsets.push(3);
        let batched = offsets_inside_macro_invocation_delimiters(&masked, &offsets);
        assert_eq!(batched.len(), offsets.len());
        for (&offset, answer) in offsets.iter().zip(&batched) {
            assert_eq!(
                *answer,
                reference(&masked, offset),
                "offset {offset} in {source:?}"
            );
        }
        assert!(
            batched.iter().any(|answer| *answer) || !source.contains('!'),
            "fixture must exercise a macro region: {source:?}"
        );
        if let Some(body) = source.find("c();") {
            assert!(
                offsets_inside_macro_invocation_delimiters(&masked, &[0, body])[1],
                "a macro_rules! body after ordinary blocks is a macro region"
            );
        }
    }
}

#[test]
fn non_ascii_call_name_is_read_whole() {
    // #18124: `prëis(x)` must record a call to `prëis`, not to its ASCII
    // tail `is`, so a caller keeps its reach to the owner.
    let body = "fn price(x: u32) -> u32 {\n    prëis(x) + 日本(x) + is(x)\n}\n";
    let names = alias_call_names(body);
    assert!(names.contains(&(2, "prëis".to_string())), "{names:?}");
    assert!(names.contains(&(2, "日本".to_string())), "{names:?}");
    assert!(names.contains(&(2, "is".to_string())), "{names:?}");
    assert_eq!(
        names.iter().filter(|(_, name)| name == "is").count(),
        1,
        "{names:?}"
    );
    assert_eq!(
        call_name_bounds_before_paren("    prëis(x)", "    prëis".len()),
        Some((4, "    prëis".len()))
    );
    // Non-ASCII punctuation glues on and names no real owner: `x→foo(y)`
    // records no call to `foo`.
    let names = alias_call_names("fn t() {\n    x→foo(y);\n}\n");
    assert!(!names.iter().any(|(_, name)| name == "foo"), "{names:?}");
    // A decomposed identifier (`e` + U+0308 combining diaeresis) is read
    // whole, never as its ASCII tail `is`.
    let names = alias_call_names("fn t() {\n    pre\u{308}is(x);\n}\n");
    assert!(
        names.contains(&(2, "pre\u{308}is".to_string())),
        "{names:?}"
    );
    assert!(!names.iter().any(|(_, name)| name == "is"), "{names:?}");
}

#[test]
fn rust_unicode_whitespace_ends_a_call_name() {
    // Rust's Pattern_White_Space includes non-ASCII separators (U+0085,
    // U+200E, U+200F, U+2028, U+2029). A call after one keeps its plain
    // name, beside a non-ASCII identifier on the same line.
    for separator in ['\u{85}', '\u{200e}', '\u{200f}', '\u{2028}', '\u{2029}'] {
        let body = format!("fn t() -> u32 {{\n    return{separator}price(1) + prëis(2)\n}}\n");
        let names = alias_call_names(&body);
        assert!(
            names.contains(&(2, "price".to_string())),
            "{separator:?}: {names:?}"
        );
        assert!(
            names.contains(&(2, "prëis".to_string())),
            "{separator:?}: {names:?}"
        );
        assert!(
            !names.iter().any(|(_, name)| name.starts_with("return")),
            "{separator:?}: {names:?}"
        );
    }
}
