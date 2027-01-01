#![cfg(not(ripr_lib_test_skip = "analysis::probes"))]
use super::*;

#[test]
fn compile_error_selects_no_runtime_family() {
    for line in [
        "compile_error!(\"Features process,signal are not supported.\");",
        "    compile_error!(\"no\")",
        "core::compile_error!(\"no\");",
        "::std::compile_error!{\"no\"}",
        "compile_error ! [\"a > b\"];",
        "compile_error!(",
        "compile_error!(concat!(\"a\", \"b\"));",
    ] {
        assert_eq!(
            classify_changed_line(line),
            vec![ProbeFamily::StaticUnknown],
            "{line}"
        );
        assert!(is_compile_error_line(line), "{line}");
    }
    // Another macro, or code sharing the line, keeps its ordinary reading.
    for line in [
        "my::compile_error!(\"no\");",
        "compile_errors!(\"no\");",
        "compile_error!(\"no\"); notify(user);",
        "notify(user); compile_error!(\"no\");",
        // A literal sharing the line is code, not a masked blank.
        "compile_error!(\"no\"); \"old\"",
        "compile_error!(\"no\"); 'x'",
    ] {
        assert_ne!(
            classify_changed_line(line),
            vec![ProbeFamily::StaticUnknown],
            "{line}"
        );
        assert!(!is_compile_error_line(line), "{line}");
    }
}

#[test]
fn compile_error_lines_cover_a_split_invocation_only() {
    let source = "\
#[cfg(feature = \"a\")]
compile_error!(\"one line\");
fn keep() { notify(user); }
#[cfg(feature = \"b\")]
compile_error!(
    \"split ) over\",
    \" lines\"
);
compile_error!(\"shared\"); notify(user);
// compile_error!(\"comment\");
";
    assert_eq!(
        compile_error_lines(source).into_iter().collect::<Vec<_>>(),
        vec![2, 5, 6, 7, 8]
    );
}

#[test]
fn inline_const_assertion_selects_no_runtime_family() {
    for line in [
        "const { assert!(N <= 249) };",
        "    const { assert!(Self::PREFIX.len() + N <= u8::MAX as usize) };",
        "const { assert_eq!(N, 4) }",
        "const { assert!(N > 0, \"N must be } positive\"); };",
        "const {assert!(N < 8)};",
        "const { core::assert!(N <= 249) };",
        "const { ::std::assert!(N <= 249, \"too long\") };",
        "const { assert /* note */ !(N <= 249) };",
        "const { assert !(N <= 249) };",
        "const { assert![N <= 249] };",
        "const { assert!{N <= 249} };",
        "const { core:: /* note */ assert!(N <= 249) };",
        "const { assert!(N > 0, \"n {}\", 'x') };",
    ] {
        assert_eq!(
            classify_changed_line(line),
            vec![ProbeFamily::StaticUnknown],
            "{line}"
        );
    }
    // A const block that yields a value, a declaration, or an assertion
    // followed by other code keeps its ordinary reading.
    for line in [
        "let ok = const { N <= 249 };",
        "const LIMIT: bool = N <= 249;",
        "const { assert!(N <= 249); f(x) > 3 };",
        "const { assert!(N <= 249) }; f(x) > 3;",
        "const { other::assert!(N <= 249) };",
        "const { asserts!(N <= 249) };",
        "const { assert!(N <= 249); \"small\" > \"a\" };",
        // Masking blanks the literal tail; only the literal-span check
        // keeps this value-yielding block out.
        "const { assert!(N <= 249); \"small\" };",
        "const { assert!(N <= 249); 'x' };",
    ] {
        assert!(
            classify_changed_line(line).contains(&ProbeFamily::Predicate),
            "{line}: {:?}",
            classify_changed_line(line)
        );
    }
}

#[test]
fn split_inline_const_assertion_lines_cover_the_block() {
    let lines = |source: &str| {
        inline_const_assertion_lines(source)
            .into_iter()
            .collect::<Vec<_>>()
    };
    // One line, rustfmt-split, and split arguments with a message.
    assert_eq!(
        lines("fn f() {\n    const { assert!(N <= 249) };\n}\n"),
        [2]
    );
    assert_eq!(
        lines("fn f() {\n    const {\n        assert!(N <= 249);\n    };\n    g();\n}\n"),
        [2, 3, 4]
    );
    assert_eq!(
        lines(
            "fn f() {\n    const {\n        assert!(\n            N <= 249,\n            \"a } b\"\n        );\n    }\n}\n"
        ),
        [2, 3, 4, 5, 6, 7]
    );
    assert_eq!(
        lines("fn f() {\n    const {\n        // why\n        core::assert_eq!(A, B)\n    };\n}\n"),
        [2, 3, 4, 5]
    );
    // A trailing line comment does not share the closing line.
    assert_eq!(
        lines("fn f() {\n    const {\n        assert!(N < 2);\n    }; // why\n}\n"),
        [2, 3, 4]
    );
    // A literal on the closing line is code: `}; "new"` keeps its reading.
    assert_eq!(
        lines(
            "fn f() -> &'static str {\n    const {\n        assert!(N < 2);\n    }; \"new\"\n}\n"
        ),
        [2, 3]
    );
    assert_eq!(
        lines("fn f() -> char {\n    const {\n        assert!(N < 2);\n    }; 'x'\n}\n"),
        [2, 3]
    );
    assert_eq!(
        lines("fn f() -> char {\n    const { assert!(N < 2) }; 'x'\n}\n"),
        Vec::<usize>::new()
    );
    // A statement sharing the opening or closing line keeps its reading.
    assert_eq!(
        lines("fn f() {\n    g(); const {\n        assert!(N < 2);\n    }; h();\n}\n"),
        [3]
    );
    for source in [
        // A block that yields a value or runs another statement.
        "fn f() {\n    let x = const {\n        N <= 249\n    };\n}\n",
        "fn f() {\n    const {\n        assert!(N <= 249);\n        N\n    };\n}\n",
        "fn f() {\n    const {\n        assert!(N <= 249);\n        \"small\"\n    };\n}\n",
        // A line comment before the yielded literal must not hide it.
        "fn f() {\n    const {\n        // validate\n        assert!(N <= 249);\n        \"small\"\n    };\n}\n",
        "fn f() {\n    const {\n        // validate\n        assert!(N <= 249);\n        'x'\n    };\n}\n",
        // Not an assertion macro, a `const` item, or `const` in a name.
        "fn f() {\n    const {\n        check!(N <= 249);\n    };\n}\n",
        "const X: () = assert!(N <= 249);\n",
        "fn f() {\n    my_const {\n        assert!(N <= 249);\n    };\n}\n",
        // Quoted or commented-out blocks.
        "fn f() {\n    let s = \"const {\n        assert!(N <= 249);\n    }\";\n}\n",
        "fn f() {\n    /* const {\n        assert!(N <= 249);\n    } */\n}\n",
        // An unclosed block.
        "fn f() {\n    const {\n        assert!(N <= 249);\n",
    ] {
        assert_eq!(lines(source), Vec::<usize>::new(), "{source:?}");
    }
}

const MAX_LINE: &str =
    "let idx = self.queue.iter().enumerate().max_by_key(|(_, t)| t.prio).map(|(i, _)| i)?;";
const MIN_LINE: &str =
    "let idx = self.queue.iter().enumerate().min_by_key(|(_, t)| t.prio).map(|(i, _)| i)?;";

/// #9866: a selector swap beside an unchanged trailing `?` is not an error
/// arm; it abstains instead of reading `error_path`.
#[test]
fn selector_swap_on_a_try_line_abstains_instead_of_reading_error_path() {
    assert_eq!(
        classify_changed_line_against(MIN_LINE, Some(MAX_LINE)),
        vec![ProbeFamily::StaticUnknown]
    );
    for (old, new) in [
        (
            "let v = xs.first().copied()?;",
            "let v = xs.last().copied()?;",
        ),
        ("let v = it.next()?;", "let v = it.next_back()?;"),
        ("let v = xs.iter().min()?;", "let v = xs.iter().max()?;"),
    ] {
        let found = classify_changed_line_against(new, Some(old));
        assert!(!found.contains(&ProbeFamily::ErrorPath), "{new}: {found:?}");
    }
}

/// Alternate and negative controls: every other edit keeps the existing
/// lexical families, including a real changed `?` error arm.
#[test]
fn non_selector_edits_keep_the_error_path_family() {
    for (old, new) in [
        // no old line to compare against
        (None, MIN_LINE),
        // the `?` itself was added
        (
            Some("let idx = xs.iter().min_by_key(|t| t.prio).map(|(i, _)| i);"),
            MIN_LINE,
        ),
        // a non-selector call changed
        (Some("let v = parse(buf)?;"), "let v = parse_strict(buf)?;"),
        // selector swapped and an unrelated token changed too
        (
            Some("let v = xs.first().copied()?;"),
            "let v = ys.last().copied()?;",
        ),
        // selector swap beside an explicit error variant: unchanged behavior
        (
            Some("let v = xs.first().ok_or(Error::Empty)?;"),
            "let v = xs.last().ok_or(Error::Empty)?;",
        ),
        // identical text is not a swap
        (Some(MIN_LINE), MIN_LINE),
        // selector-spelled arguments, fields, strings and comments (#9866 review)
        (Some("let v = check(x, min)?;"), "let v = check(x, max)?;"),
        (Some("let v = load(first)?;"), "let v = load(last)?;"),
        (Some("let v = parse(\"max\")?;"), "let v = parse(\"min\")?;"),
        (Some("let v = cfg.first?;"), "let v = cfg.last?;"),
        (
            Some("let v = it.next()?; // min"),
            "let v = it.next()?; // max",
        ),
        (
            Some("let v = m.get(\"first\")?;"),
            "let v = m.get(\"last\")?;",
        ),
    ] {
        assert!(
            classify_changed_line_against(new, old).contains(&ProbeFamily::ErrorPath),
            "{new}"
        );
    }
}

#[test]
fn selector_swap_detection_compares_whole_identifiers() {
    assert!(is_selector_swap(MAX_LINE, MIN_LINE));
    // `minimum` is not a selector name even though it starts with `min`.
    assert!(!is_selector_swap("a.max()?;", "a.minimum()?;"));
    // a substring edit inside a non-selector name is not a swap
    assert!(!is_selector_swap("a.xmax()?;", "a.xmin()?;"));
    // selector and non-selector
    assert!(!is_selector_swap("a.first()?;", "a.get(0)?;"));
    // spaced method-call position still counts
    assert!(is_selector_swap("a . first ()?;", "a . last ()?;"));
}

#[test]
fn restricted_visibility_parens_are_not_a_call() {
    for line in [
        "pub(crate) struct IgnoreRef<'a> {",
        "pub(super) enum Mode {",
        "#[derive(Clone)] pub(in crate::walk) struct Walk {",
        "pub(crate) use self::walk::Walk;",
        "pub(crate) mod dir;",
    ] {
        assert!(
            !classify_changed_line(line).contains(&ProbeFamily::CallDeletion),
            "`{line}` is a declaration, not a call"
        );
    }
    for line in ["send_invoice(invoice)", "self.inner.parent.clone()"] {
        let families = classify_changed_line(line);
        assert!(
            families.contains(&ProbeFamily::CallDeletion),
            "`{line}` must stay a call: {families:?}"
        );
    }
}

#[test]
fn a_local_accumulator_update_is_not_a_call_deletion() {
    // The update consumes the call's value (#6677); the line reads like
    // the call-free `sum += w;`.
    for line in [
        "count += line.split_whitespace().count();",
        "count = count + line.split_whitespace().count();",
        "out += &format!(\"{}\", x);",
        "acc <<= shift(x);",
        "total -= fee(weight);",
        "total += compute(x); }",
    ] {
        assert!(
            !classify_changed_line(line).contains(&ProbeFamily::CallDeletion),
            "{line}"
        );
    }
    for line in [
        "send_invoice(invoice);",
        "total = compute(x);",
        "self.label = compute(x);",
        "self.total += f(x);",
        "*out += f(x);",
        "v[i] += f(x);",
        "count = other + f(x);",
        "count = count_of(x);",
        "count = count(x);",
        "count = count.max(f(x));",
        "count += 1; notify(x);",
        "count += 1; notify(x); }",
    ] {
        assert!(
            classify_changed_line(line).contains(&ProbeFamily::CallDeletion),
            "{line}"
        );
    }
    for (line, family) in [
        ("written += sink.write(buf)?;", ProbeFamily::ErrorPath),
        ("if a == f(b) {", ProbeFamily::Predicate),
    ] {
        assert!(classify_changed_line(line).contains(&family), "{line}");
    }
}

#[test]
fn wildcard_discard_does_not_cover_unrelated_removed_call() {
    assert!(
        !super::wildcard_discard_call_may_cover_removed_call(
            "let _ = compute_fee(amount * 9);",
            "record_charge(amount);",
        ),
        "shared argument must not pair unrelated callees"
    );
    assert!(super::wildcard_discard_call_may_cover_removed_call(
        "let _ = compute_fee(amount * 9);",
        "compute_fee(amount);",
    ));
}

#[test]
fn wildcard_discard_call_statements_read_as_call_deletion() {
    for line in [
        "let _ = compute_fee(amount * 9);",
        "let _: i32 = compute_fee(amount * 9);",
        "let _ : i32 = compute_fee(amount * 9);",
        "let _=compute_fee(amount * 9);",
    ] {
        let families = classify_changed_line(line);
        assert!(
            families.contains(&ProbeFamily::CallDeletion),
            "{line}: {families:?}"
        );
        assert!(
            !families.contains(&ProbeFamily::StaticUnknown),
            "{line} must not stop at static_unknown only: {families:?}"
        );
    }
    for line in [
        "let _unused = compute_fee(amount * 9);",
        "let _result = helper(a);",
    ] {
        let families = classify_changed_line(line);
        assert!(
            !families.contains(&ProbeFamily::CallDeletion),
            "{line} is a named binding, not call_deletion: {families:?}"
        );
        assert_eq!(families, vec![ProbeFamily::StaticUnknown], "{line}");
    }
    assert_eq!(
        classify_changed_line("let _ = amount;"),
        vec![ProbeFamily::StaticUnknown]
    );
}

#[test]
fn classify_changed_line_detects_core_probe_shapes() {
    let cases = [
        ("if x > 5 { }", ProbeFamily::Predicate),
        ("return Ok(total)", ProbeFamily::ReturnValue),
        ("Err(AuthError::Revoked)", ProbeFamily::ErrorPath),
        ("events.publish(invoice)", ProbeFamily::SideEffect),
        ("send_invoice(invoice)", ProbeFamily::CallDeletion),
        ("total: discounted_total", ProbeFamily::FieldConstruction),
        ("match status {", ProbeFamily::MatchArm),
        ("Status::Ready => total", ProbeFamily::MatchArm),
        ("let value = total;", ProbeFamily::StaticUnknown),
    ];

    for (text, expected) in cases {
        let families = classify_changed_line(text);
        assert!(
            families.contains(&expected),
            "{text} did not classify as {}",
            expected.as_str()
        );
    }
}

/// #10259: an empty-parameter closure head spells `||` but is no logical
/// or, so a default combinator rewrite is not a predicate. A real `||`
/// (it has a left operand) still reads as one.
#[test]
fn empty_closure_head_is_not_a_predicate() {
    let closure_heads = [
        "let end = sku.find('-').unwrap_or_else(|| sku.len());",
        "let n = opt.map_or_else(|| 0, |v| v + 1);",
        "std::thread::spawn(move || work());",
        "let f = || compute();",
        "let g = [|| 1, || 2];",
        "Some(x) => || x,",
        "MyStruct { field: || x }",
        "let task = async || work().await;",
        "let task = async move || work().await;",
        "let r = &|| true;",
    ];
    for text in closure_heads {
        assert!(
            !classify_changed_line(text).contains(&ProbeFamily::Predicate),
            "{text} read as a predicate"
        );
    }
    let real_ors = [
        "let ok = a || b;",
        "if a || b { }",
        "let ok = f(x) || g(y);",
        "let ok = x.is_some() || (|| true)();",
        "let ok = a == b || move_count > 0;",
        "|| other_condition",
        "|| other_condition)",
    ];
    for text in real_ors {
        assert!(
            classify_changed_line(text).contains(&ProbeFamily::Predicate),
            "{text} lost its predicate family"
        );
    }
}

/// FIX #3719: a constant declaration must not acquire call_deletion or
/// field_construction behavior from its `pub(crate)` parentheses or its
/// `: Type` colon. It falls through to StaticUnknown, which the canonical
/// alignment maps to the static_limitation canonical item.
#[test]
fn constant_declarations_do_not_acquire_call_or_field_shapes() {
    for text in [
        "pub(crate) const OBSERVATION_SCHEMA_GENERATION: u32 = 3;",
        "pub const MAX_RETRIES: usize = 5;",
        "const CACHE_TTL_SECS: u64 = 60;",
        "static ACTIVE: AtomicUsize = AtomicUsize::new(0);",
        "pub static INSTANCE: OnceLock<Config> = OnceLock::new();",
    ] {
        let families = classify_changed_line(text);
        assert!(
            !families.contains(&ProbeFamily::CallDeletion),
            "{text} must not classify as call_deletion"
        );
        assert!(
            !families.contains(&ProbeFamily::FieldConstruction),
            "{text} must not classify as field_construction"
        );
        assert!(
            families.contains(&ProbeFamily::StaticUnknown),
            "{text} should fall through to static_unknown"
        );
    }
}

/// #6676: a `let` binding's pattern and type annotation never read as a
/// struct-literal field, so `let value: u8 = parse()?;` keeps its error
/// family but acquires no field_construction probe.
#[test]
fn let_binding_type_annotations_are_not_field_construction() {
    for text in [
        "let value: u8 = text.trim_end_matches('%').parse()?;",
        "let mut count: usize = 0;",
        "let (lo, hi): (u8, u8) = (a, b);",
        "let Point { x, y }: Point = origin;",
        "let total: u64;",
        "let label: &str = \"a: b\"; // note: c",
        "let\tvalue: u8 = 0;",
        "let\n    value: u8 = 0;",
        "let/* note */value: u8 = 0;",
    ] {
        let families = classify_changed_line(text);
        assert!(
            !families.contains(&ProbeFamily::FieldConstruction),
            "{text} is a binding, not a field: {families:?}"
        );
    }
    assert!(
        classify_changed_line("let value: u8 = text.trim_end_matches('%').parse()?;")
            .contains(&ProbeFamily::ErrorPath),
        "the changed `?` still reads as an error path"
    );
}

/// #6676 negative control: a struct literal field keeps
/// field_construction, including one constructed in a `let` initializer.
#[test]
fn struct_literal_fields_keep_field_construction_beside_let_bindings() {
    for text in [
        "total: discounted_total,",
        "start: self.start,",
        "let window: Window = Window { start: lo, end: hi };",
        "let mut w = Window { start: lo };",
        "let\tw = Window { start: lo };",
    ] {
        let families = classify_changed_line(text);
        assert!(
            families.contains(&ProbeFamily::FieldConstruction),
            "{text} constructs a field: {families:?}"
        );
    }
}

/// #6578: a colon that only appears inside a string or comment never
/// mints field_construction; a struct-literal field beside one still
/// does.
#[test]
fn colons_in_strings_and_comments_are_not_field_construction() {
    for text in [
        "out += &format!(\"{:<8}{:>6}\\n\", l.label, l.cents);",
        "println!(\"total: {}\", total);",
        "write!(f, \"{}: {}\", key, value)?;",
        "render(&line) // note: aligned",
        "emit(r#\"a: b\"#)",
    ] {
        let families = classify_changed_line(text);
        assert!(
            !families.contains(&ProbeFamily::FieldConstruction),
            "{text} constructs no field: {families:?}"
        );
    }
    for text in [
        "Line { label: \"tea: green\".into(), cents }",
        "total: format!(\"{:>6}\", cents),",
        // A fragment that starts inside a multi-line string (#8013).
        "tail\", count: 3 }",
        // A `::` inside a string no longer hides a real field.
        "Route { path: \"a::b\" }",
    ] {
        let families = classify_changed_line(text);
        assert!(
            families.contains(&ProbeFamily::FieldConstruction),
            "{text} constructs a field: {families:?}"
        );
    }
}

/// #8013: a `::` that appears only inside a string or comment must not
/// suppress a real field colon. Masking already drops that `::`; these
/// pins keep the widening from regressing.
#[test]
fn path_separator_inside_string_or_comment_does_not_suppress_field_construction() {
    for text in ["Foo { path: \"a::b\" }", "x: 1, // see Foo::bar"] {
        let families = classify_changed_line(text);
        assert!(
            families.contains(&ProbeFamily::FieldConstruction),
            "{text} constructs a field: {families:?}"
        );
    }
}

/// Review (#3720, devin BUG thread): declarations with behavioral-shape
/// initializers keep the initializer family alongside StaticUnknown —
/// the threshold comparison still reads Predicate, the Err initializer
/// still reads ErrorPath — while declaration syntax never reads as
/// call/field behavior.
#[test]
fn constant_declarations_keep_initializer_behavior_alongside_unknown() {
    for (text, expected) in [
        (
            "const VALUE: Result<(), Error> = Err(error);",
            ProbeFamily::ErrorPath,
        ),
        (
            "pub(crate) const READY: bool = a > b;",
            ProbeFamily::Predicate,
        ),
    ] {
        let families = classify_changed_line(text);
        assert!(
            families.contains(&expected),
            "{text} must keep {} from its initializer",
            expected.as_str()
        );
        assert!(
            families.contains(&ProbeFamily::StaticUnknown),
            "{text} must record the declared-flow limitation"
        );
        assert!(
            !families.contains(&ProbeFamily::CallDeletion),
            "{text} must not read declaration syntax as call_deletion"
        );
        assert!(
            !families.contains(&ProbeFamily::FieldConstruction),
            "{text} must not read declaration syntax as field_construction"
        );
    }
}

/// Review (#3720, devin BUG thread): operator/match tokens inside
/// string literals are data, not behavior — they must not mint
/// threshold or match families on a declaration line.
#[test]
fn constant_string_literals_do_not_mint_behavioral_families() {
    for text in [
        "const OPERATOR: &str = \" > \";",
        "const ARROW: &str = \"=>\";",
        "pub(crate) const MSG: &str = \"Err(not real)\";",
    ] {
        let families = classify_changed_line(text);
        assert_eq!(
            families,
            vec![ProbeFamily::StaticUnknown],
            "{text} must classify as static_unknown alone"
        );
    }
}

/// Review (#3720, coderabbit Major threads): comments between `pub`
/// and `const` must not hide the declaration, and the type annotation
/// must not mint behavioral families — only the initializer span can.
#[test]
fn constant_declaration_gate_ignores_comments_and_annotations() {
    for text in [
        "pub /* note */ const VALUE: u32 = 3;",
        "const VALUE: NoneType = value;",
    ] {
        let families = classify_changed_line(text);
        assert_eq!(
            families,
            vec![ProbeFamily::StaticUnknown],
            "{text} must classify as static_unknown alone"
        );
    }
}

/// Controls: actual deletable calls and actual field constructions keep
/// their families, and a const with a function-call initializer stays
/// out of call_deletion (the initializer call is not the declaration).
#[test]
fn call_and_field_controls_keep_their_families() {
    assert!(classify_changed_line("send_invoice(invoice)").contains(&ProbeFamily::CallDeletion));
    assert!(
        classify_changed_line("total: discounted_total").contains(&ProbeFamily::FieldConstruction)
    );
    let initializer = classify_changed_line("pub(crate) const LIMIT: usize = compute_limit(64);");
    assert!(
        !initializer.contains(&ProbeFamily::CallDeletion),
        "const initializer call must not classify the declaration as call_deletion"
    );
}

/// #3740 / #3749: tuple enum variants and tuple structs are declarations.
/// The reported `Invalid(String),` lines already fail the trailing-comma
/// gate; the last variant (no comma) and a tuple struct still matched
/// `call_deletion`. Field visibility and generics are part of the
/// declaration. Value arguments and `Err(...)` stay calls.
#[test]
fn tuple_type_declarations_are_not_call_deletion() {
    for text in [
        "Invalid(String),",
        "Ambiguous(String),",
        "Invalid(String)",
        "pub(crate) Invalid(&str)",
        "Invalid(Box<String>)",
        "Invalid(std::path::PathBuf) = 1",
        "struct Wrap(String);",
        "pub struct Wrap(std::path::PathBuf);",
        "struct Foo(String);",
        "pub struct Foo(pub String);",
        "pub(crate) struct Foo(pub(crate) u32);",
        "pub struct Foo<T>(pub T);",
        "struct Foo<'a>(&'a str);",
        "struct Foo<T: Clone>(T);",
        "#[derive(Clone)] struct Wrap(String);",
        "#[repr(transparent)] pub struct Wrap(String);",
        "#[derive(Debug)] #[repr(transparent)] pub struct Wrap(u32);",
        "#[derive(Debug)] Invalid(String),",
        "struct Foo<T>(T) where T: Clone;",
        "pub struct Foo<T>(pub T) where T: Clone;",
        "#[derive(Clone)] pub struct Foo<T>(T) where T: Clone;",
        "struct Foo<'a, 'b>(&'a str) where'a: 'b;",
        "struct Foo<T>(T) where[T; 4]: Clone;",
    ] {
        let families = classify_changed_line(text);
        assert_eq!(
            families,
            vec![ProbeFamily::StaticUnknown],
            "{text} must be a non-executable declaration, got {families:?}"
        );
    }
    for text in [
        "send_invoice(invoice)",
        "NotFound(id)",
        "Invalid(msg);",
        "Err(AuthError::Revoked)",
        "Foo(value)",
        "Id(0)",
        "#[inline] send_invoice(invoice)",
        "#[allow(unused)] Foo(value)",
    ] {
        let families = classify_changed_line(text);
        assert!(
            families.contains(&ProbeFamily::CallDeletion),
            "{text} must stay call_deletion, got {families:?}"
        );
    }
}

#[test]
fn classify_changed_line_detects_fallible_error_context() {
    let families = classify_changed_line("let parsed = parse()?; ErrKind::Invalid");

    assert!(families.contains(&ProbeFamily::ErrorPath));
}

#[test]
fn classify_changed_line_detects_bare_question_operator() {
    for text in [
        "let x = func()?;",
        "stream.read_to_end(&mut buf)?;",
        "let value = parse()?.trim().to_string();",
    ] {
        let families = classify_changed_line(text);

        assert!(
            families.contains(&ProbeFamily::ErrorPath),
            "{text} did not classify as error_path"
        );
    }
}

#[test]
fn classify_changed_line_detects_observable_effect_families() {
    for text in [
        "events.publish(invoice)",
        "cache.insert(key, value)",
        "repository.save(invoice)",
        "log::info!(\"saved\")",
        "config.set_option(\"mode\", mode)",
    ] {
        let families = classify_changed_line(text);

        assert!(
            families.contains(&ProbeFamily::SideEffect),
            "{text} did not classify as side_effect"
        );
    }
}

/// R3 (OSS replay, tokio-rs/bytes 7930d93): an arrow inside a macro
/// call's arguments is macro syntax, not a match arm.
#[test]
fn macro_argument_arrows_are_not_match_arms() {
    for text in [
        "buf_try_get_impl!(be => self, i64, 8);",
        "let map = hash_map!{ \"a\" => 1 };",
        "vec![a => b]",
        "log(\"a => b\");",
        "route!(key => match value);",
        "const X: u32 = choose!(a => 1);",
        "static MAP: Map = phf_map! { \"a\" => 1 };",
    ] {
        let families = classify_changed_line(text);
        assert!(
            !families.contains(&ProbeFamily::MatchArm),
            "{text} must not classify as match_arm, got {families:?}"
        );
    }
    for text in [
        "Some(value) => value + 1,",
        "(Ok(a), Ok(b)) => a == b,",
        "Point { x, y } => x + y,",
        "}) => break,",
        ".map(|x| match x { A => 1, B => 2 })",
        "let n = match state { State::On => 1, _ => 0 };",
        "Some(v) => match v { A => 1, _ => 0 },",
        "macro_rules! choose { ($v:expr) => { $v } }",
        "($x:expr) => { $x };",
        "const X: u32 = match MODE { Mode::A => 1, _ => 2 };",
    ] {
        let families = classify_changed_line(text);
        assert!(
            families.contains(&ProbeFamily::MatchArm),
            "{text} must classify as match_arm, got {families:?}"
        );
    }
}

#[test]
fn classify_changed_line_handles_indented_rust_shapes() {
    let cases = [
        ("    while ready {", ProbeFamily::Predicate),
        ("        return None;", ProbeFamily::ReturnValue),
        ("        match status {", ProbeFamily::MatchArm),
    ];

    for (text, expected) in cases {
        let families = classify_changed_line(text);

        assert!(
            families.contains(&expected),
            "{text} did not classify as {}",
            expected.as_str()
        );
    }
}

#[test]
fn classify_changed_line_does_not_treat_indented_function_signatures_as_probes() {
    for text in [
        "    fn helper(value: usize) -> usize {",
        "    pub fn helper(value: usize) -> usize {",
        "    pub(crate) fn helper(value: usize) -> usize {",
        "    async fn helper(value: usize) -> usize {",
        "    pub async fn helper(value: usize) -> usize {",
        "    pub(crate) unsafe extern \"C\" fn helper(value: usize) -> usize {",
    ] {
        let families = classify_changed_line(text);

        assert_eq!(
            families,
            vec![ProbeFamily::StaticUnknown],
            "{text} should stay static_unknown"
        );
    }
}

#[test]
fn classify_changed_line_rejects_non_standalone_call_shapes() -> Result<(), String> {
    for text in [
        "let value = read()?;",
        "let Some(value) = selected else { return None; };",
        "if let Some(value) = selected {",
        "(GateState::Pending, None)",
        "Ok(())",
        "Vec::new(),",
    ] {
        let families = classify_changed_line(text);
        if families.contains(&ProbeFamily::CallDeletion) {
            return Err(format!("{text} should not be a call-deletion probe"));
        }
    }
    Ok(())
}
