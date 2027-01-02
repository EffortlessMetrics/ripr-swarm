#![cfg(not(ripr_lib_test_skip = "analysis::classify::activation"))]
/// #14726: `x == A` to `x == A || x == B` reads the added `x == B`; every
/// other two-comparison shape keeps no boundary reading (RIPR-SPEC-0158).
#[test]
fn an_added_equality_disjunct_is_the_boundary_reading() {
    use super::changed_comparison_conjunct as conjunct;
    let kept = Some("flag == \"-v\"");
    assert_eq!(
        conjunct("flag == \"-v\" || flag == \"--verbose\"", kept),
        Some("flag == \"--verbose\"")
    );
    // Either order, chars and integers.
    assert_eq!(
        conjunct("flag == \"--verbose\" || flag == \"-v\"", kept),
        Some("flag == \"--verbose\"")
    );
    assert_eq!(
        conjunct("c == 'a' || c == 'b'", Some("c == 'a'")),
        Some("c == 'b'")
    );
    assert_eq!(conjunct("n == 1 || n == 2", Some("n == 1")), Some("n == 2"));
    // A field place path names one value too.
    assert_eq!(
        conjunct("self.mode == 1 || self.mode == 2", Some("self.mode == 1")),
        Some("self.mode == 2")
    );
    for (expression, before) in [
        // No pre-edit text, or a pre-edit text that is not kept verbatim.
        ("flag == \"-v\" || flag == \"--verbose\"", None),
        ("flag == \"-x\" || flag == \"--verbose\"", kept),
        // `&&`, a third operand, and a mixed connective.
        ("flag == \"-v\" && flag == \"--verbose\"", kept),
        (
            "flag == \"-v\" || flag == \"-q\" || flag == \"--verbose\"",
            kept,
        ),
        ("flag == \"-v\" || flag == \"--verbose\" && on", kept),
        // Another left side, a non-equality, or a non-literal right side.
        ("flag == \"-v\" || other == \"--verbose\"", kept),
        ("flag == \"-v\" || flag != \"--verbose\"", kept),
        ("flag == \"-v\" || flag == VERBOSE", kept),
        // A left side that may read another value on each evaluation.
        ("it.next() == 1 || it.next() == 2", Some("it.next() == 1")),
        ("xs[i] == 1 || xs[i] == 2", Some("xs[i] == 1")),
        ("f(\"a b\") == 1 || f(\"ab\") == 2", Some("f(\"a b\") == 1")),
        // An escape can spell the kept value again.
        ("s == \"A\" || s == \"\\x41\"", Some("s == \"A\"")),
        ("c == 'a' || c == '\\x61'", Some("c == 'a'")),
        (
            "flag != \"-v\" || flag != \"--verbose\"",
            Some("flag != \"-v\""),
        ),
        // The same literal value spelled again flips nothing.
        ("n == 5 || n == 05", Some("n == 5")),
        ("flag == \"-v\" || flag == \"-v\"", kept),
        // A pre-edit text that already held two comparisons.
        ("a == 1 || a == 2 || a == 3", Some("a == 1 || a == 2")),
    ] {
        assert_eq!(conjunct(expression, before), None, "{expression}");
    }
}

#[test]
fn a_compound_predicate_reads_only_its_one_changed_comparison() {
    use super::changed_comparison_conjunct as conjunct;
    // #9637: the added conjunct, not `s.starts_with('-') && s.len()`.
    assert_eq!(
        conjunct(
            "s.starts_with('-') && s.len() > 1",
            Some("s.starts_with('-')")
        ),
        Some("s.len() > 1")
    );
    assert_eq!(
        conjunct(
            "if label == \"beta\" && on {",
            Some("if label == \"alpha\" && on {")
        ),
        Some("if label == \"beta\"")
    );
    assert_eq!(conjunct("ready || n >= 10", None), Some("n >= 10"));
    // No connective: read whole, exactly as before.
    assert_eq!(
        conjunct("amount >= 100", Some("amount > 100")),
        Some("amount >= 100")
    );
    assert_eq!(conjunct("x | y > 1", None), Some("x | y > 1"));
    // Connectives inside calls, strings and chars do not split.
    assert_eq!(
        conjunct("f(a && b) > 1", Some("f(a && b) >= 1")),
        Some("f(a && b) > 1")
    );
    assert_eq!(conjunct("s == \"a && b\"", None), Some("s == \"a && b\""));
    assert_eq!(
        conjunct("s.ends_with('&') && n > 1", Some("s.ends_with('&')")),
        Some("n > 1")
    );
    assert_eq!(
        conjunct("s.ends_with('\\'') && n > 1", Some("s.ends_with('\\'')")),
        Some("n > 1")
    );
    assert_eq!(
        conjunct("s.ends_with('é') && n > 1", Some("s.ends_with('é')")),
        Some("n > 1")
    );
    assert_eq!(
        conjunct(
            "s.ends_with('\\u{41}') && n > 1",
            Some("s.ends_with('\\u{41}')")
        ),
        Some("n > 1")
    );
    assert_eq!(
        conjunct("f(&&x) > 1", Some("f(&&x) >= 1")),
        Some("f(&&x) > 1")
    );
    // Two comparisons, an unchanged comparison, or an unreadable shape:
    // no single boundary.
    assert_eq!(conjunct("x > 1 && y < 5", None), None);
    assert_eq!(conjunct("x > 1 && b", Some("x > 1 && a")), None);
    assert_eq!(conjunct("x > 1 && b", Some("x  >  1 || a")), None);
    assert_eq!(conjunct("a && b", None), None);
    assert_eq!(conjunct("a && ) > 1", None), None);
    assert_eq!(conjunct("a && s == \"open", None), None);
    assert_eq!(conjunct("&& n > 1", None), None);
    assert_eq!(conjunct("    || n >= 10", None), None);
    assert_eq!(conjunct("x > 1)", None), None);
    // A line comment's connective never splits; a block comment is not read.
    assert_eq!(conjunct("a && n > 1 // b || c", Some("a")), Some("n > 1"));
    assert_eq!(conjunct("n > 1 // a && b", None), Some("n > 1 // a && b"));
    assert_eq!(conjunct("a /* x || y */ && n > 1", None), None);
    // A quoted operator is not a comparison, and whitespace inside a
    // literal is part of its value.
    assert_eq!(
        conjunct(
            "s.starts_with('>') && s.len() > 1",
            Some("s.starts_with('>')")
        ),
        Some("s.len() > 1")
    );
    assert_eq!(
        conjunct("s.contains(\"<\") && n > 1", Some("s.contains(\"<\")")),
        Some("n > 1")
    );
    assert_eq!(
        conjunct("label == \"ab\" && on", Some("label == \"a b\" && on")),
        Some("label == \"ab\"")
    );
    assert_eq!(
        conjunct("label  ==  \"a b\" && on", Some("label == \"a b\" && off")),
        None
    );
}

#[test]
fn observed_value_listing_bounds_count_and_bytes_with_explicit_elision() {
    let values: Vec<String> = (0..100).map(|i| format!("value_{i:03}")).collect();
    let result = super::list_or_unknown(&values);
    assert!(result.len() <= 1100, "{} bytes", result.len());
    assert!(result.contains("84 values elided"), "{result}");
    let huge = vec!["é".repeat(5000)];
    let result = super::list_or_unknown(&huge);
    assert!(result.len() <= 1100, "{} bytes", result.len());
    assert!(result.contains("1 value elided"), "{result}");
    let exactly = "é".repeat(512);
    assert_eq!(
        super::list_or_unknown(std::slice::from_ref(&exactly)),
        exactly
    );
    let over_then_short = vec!["é".repeat(513), "short".to_string()];
    assert_eq!(
        super::list_or_unknown(&over_then_short),
        "(2 values elided)"
    );
    assert_eq!(super::list_or_unknown(&["3", "7"]), "3, 7");
    assert_eq!(super::list_or_unknown(&[] as &[String]), "unknown");
}

#[test]
fn receiver_mode_is_established_only_when_the_signature_says_so() {
    // #12061: guidance names a value to assert on from `Some` only.
    for (body, mode) in [
        ("fn bump(&mut self) {", Some(true)),
        ("fn apply<F: Fn(u32) -> u32>(&mut self, f: F) {", Some(true)),
        ("fn retries(mut self, n: u32) -> Self {", Some(false)),
        ("fn retries(self) -> Self {", Some(false)),
        (
            "fn retries<F: Fn(u32)>(mut self, f: F) -> Self {",
            Some(false),
        ),
        // Typed receivers, no receiver and unreadable signatures are not
        // established either way.
        ("fn retries(self: Box<Self>) -> Self {", None),
        ("fn new(n: u32) -> Self {", None),
        ("fn wrap(selfish: &mut Opts) {", None),
        ("no signature", None),
        ("fn broken", None),
    ] {
        assert_eq!(super::owner_receiver_borrow(body), mode, "{body}");
    }
}

#[test]
fn only_a_borrowed_receiver_writes_the_binding_the_test_reads() {
    // #11398 review: a by-value receiver writes a moved copy.
    for body in [
        "fn bump(&mut self) {",
        "pub fn bump(&self) -> u32 {",
        "fn bump(&'a mut self, n: u32) {",
        "fn bump( & mut self ) {",
        "fn bump(&mut\n    self) {",
        "fn bump(&\n    mut\tself, n: u32) {",
        "fn apply<F: Fn(u32) -> u32>(&mut self, f: F) {",
        "fn apply<'a, T: Into<Vec<(u32, u32)>>>(&'a mut self, t: T) {",
        "fn bump(self: &mut Self, n: u32) {",
        "fn bump(self: &Self) {",
        "#[inline(always)]\nfn bump(&mut self) {",
    ] {
        assert!(super::owner_borrows_receiver(body), "{body}");
    }
    for body in [
        "fn retries(mut self, n: u32) -> Self {",
        "fn retries(self, n: u32) -> Self {",
        "fn retries(self: Self) -> Self {",
        "fn retries(self: Box<Self>) -> Self {",
        "fn new(n: u32) -> Self {",
        "fn wrap(selfish: &mut Opts) {",
        "fn wrap(&mutself) {",
        "no signature",
    ] {
        assert!(!super::owner_borrows_receiver(body), "{body}");
    }
}

#[test]
fn builder_pattern_matches_exactly_the_former_string_predicate() {
    fn legacy(line: &str) -> bool {
        line.contains('.')
            && line.contains('(')
            && (line.contains("builder")
                || line.contains("with_")
                || line.contains(".amount(")
                || line.contains(".token(")
                || line.contains(".threshold("))
    }
    let lines = [
        "Request::builder().build()",
        ".with_limit(5)",
        ".amount(100)",
        ".token(\"abc\")",
        ".threshold(3)",
        ".build()",
        "amount(100)",
        "with_limit",
        "let x = builder;",
        "(1, 2),",
        "",
    ];
    for line in lines {
        assert_eq!(
            super::looks_like_builder_method(line),
            legacy(line),
            "{line}"
        );
    }
    assert_eq!(
        super::BuilderPattern::of("Request::builder().build()"),
        Some(super::BuilderPattern::BuilderCall)
    );
    assert_eq!(
        super::BuilderPattern::of(".with_limit(5)"),
        Some(super::BuilderPattern::WithSetter)
    );
    assert_eq!(
        super::BuilderPattern::of(".amount(100)"),
        Some(super::BuilderPattern::NamedSetter)
    );
    assert_eq!(super::BuilderPattern::of(".build()"), None);
    assert_eq!(super::BuilderPattern::of("amount(100)"), None);
}

/// #20534: `builder` and `with_` count only as whole names, so a longer
/// identifier that merely contains one is not read as a builder line.
#[test]
fn builder_pattern_matches_whole_names() {
    for (line, expected) in [
        (
            "order_builder.total(5)",
            Some(super::BuilderPattern::BuilderCall),
        ),
        (
            "let b = builders::order().build();",
            Some(super::BuilderPattern::BuilderCall),
        ),
        (
            "Config::default().with_retries(3)",
            Some(super::BuilderPattern::WithSetter),
        ),
        ("rebuilder.run(1)", None),
        ("x.forthwith_send(1)", None),
        ("report.starts_with_prefix(2)", None),
        // Still read as a setter: one line cannot say whose method it is.
        (
            "ledger.amount(100)",
            Some(super::BuilderPattern::NamedSetter),
        ),
    ] {
        assert_eq!(super::BuilderPattern::of(line), expected, "{line}");
    }
}

#[test]
fn a_constant_the_file_imports_is_not_read_from_a_same_named_declaration() {
    let source = "mod a { pub const KB: u64 = 1000; }\nmod b {\n    use external::KB;\n}\n";
    assert!(name_imported_in_file(source, "KB"));
    assert!(name_imported_in_file("pub use other::{KB, KIB};", "KIB"));
    assert!(!name_imported_in_file(source, "KIB"));
    // A longer name that merely contains it, and a comment, are not imports.
    assert!(!name_imported_in_file("use external::KBPS;\n", "KB"));
    assert!(!name_imported_in_file("// use external::KB;\n", "KB"));
}

#[test]
fn an_equality_fact_names_the_integer_a_local_evaluated_to() {
    let local = ResolvedOperand::Local(
        "unit".into(),
        "if si { KIB } else { KB }".into(),
        vec![],
        vec![],
    );
    let side =
        |text, value, parameter, resolved| EqualitySide::new(text, value, parameter, resolved);
    // A parameter against an evaluated local reads like the literal
    // comparison, whichever side the local sits on.
    assert_eq!(
        equality_value(
            &side("bytes", "1024", Some("bytes"), None),
            &side("unit", "1024", None, Some(&local)),
        ),
        ("bytes == 1024".to_string(), true)
    );
    assert_eq!(
        equality_value(
            &side("unit", "1024", None, Some(&local)),
            &side("bytes", "1024", Some("bytes"), None),
        ),
        ("bytes == 1024".to_string(), true)
    );
    // A boolean local, or two non-parameter operands, keep their text.
    let open = ResolvedOperand::Local(
        "open".into(),
        "label.starts_with(\"p\")".into(),
        vec![],
        vec![],
    );
    assert_eq!(
        equality_value(
            &side("open", "true", None, Some(&open)),
            &side("want", "true", Some("want"), None),
        ),
        ("open == want".to_string(), false)
    );
    assert_eq!(
        equality_value(
            &side("a", "1", None, Some(&local)),
            &side("b", "1", None, Some(&local)),
        ),
        ("a == b".to_string(), false)
    );
}

#[test]
fn a_duplicate_of_the_initializer_text_cannot_hide_a_flag_rebinding() {
    let init = "if si { KIB } else { KB }";
    let body =
        format!("{{\n let _u0 = {init};\n for si in [false] {{\n let unit = {init};\n }}\n}}");
    let owner = function(&body);
    assert!(name_seen_before(&owner, "si", init));
    let single = function(&format!("{{\n let unit = {init};\n}}"));
    assert!(!name_seen_before(&single, "si", init));
}

#[test]
fn exact_values_compare_plain_decimals_by_digits_only() {
    assert!(exact_values_equal("1024", "1_024"));
    assert!(exact_values_equal("1_000", "1000"));
    assert!(exact_values_equal("\"a\"", "\"a\""));
    // A suffixed, hex, signed or different value is never parsed into
    // equality.
    assert!(!exact_values_equal("1024", "1024u64"));
    assert!(!exact_values_equal("1024", "0x400"));
    assert!(!exact_values_equal("1024", "-1024"));
    assert!(!exact_values_equal("1024", "1_025"));
    assert!(!exact_values_equal("\"1024\"", "1024"));
}

#[test]
fn an_integer_local_meets_only_an_integer_counterpart_cell() {
    let row = |value: &str| {
        vec![ParameterValue {
            parameter: "bytes".to_string(),
            value: value.to_string(),
            line: 1,
            text: "".into(),
            file: None,
        }]
    };
    assert!(counterpart_is_comparable(
        &row("1_024"),
        Some("bytes"),
        "1024"
    ));
    // The literal inside `to_string(parse("128.000 GiB"), true)` is not
    // the compared number.
    assert!(!counterpart_is_comparable(
        &row("\"128.000 GiB\""),
        Some("bytes"),
        "1024"
    ));
    // Nothing to compare against leaves the row as it was.
    assert!(counterpart_is_comparable(&row("\"x\""), None, "1024"));
    assert!(counterpart_is_comparable(
        &row("\"x\""),
        Some("other"),
        "1024"
    ));
    assert!(counterpart_is_comparable(
        &row("\"x\""),
        Some("bytes"),
        "\"y\""
    ));
}

#[test]
fn constructed_field_name_reads_plain_and_shorthand_initializers() {
    assert_eq!(constructed_field_name("retries: 1,"), Some("retries"));
    assert_eq!(constructed_field_name("retries,"), Some("retries"));
    assert_eq!(
        constructed_field_name("ptr: NonNull::from(Box::leak(ptr))"),
        Some("ptr")
    );
    assert_eq!(constructed_field_name("Self::default()"), None);
    assert_eq!(constructed_field_name("a + b"), None);
}

#[test]
fn field_reads_count_only_on_the_owner_result() {
    let body =
        "fn t() {\n    let cfg = default_config();\n    let fallback = Config::fallback();\n";
    let reads =
        |assertion: &str| reads_owner_result_field(body, assertion, ".retries", "default_config");
    assert!(reads("assert_eq!(cfg.retries, 3);"));
    assert!(reads("assert_eq!(default_config().retries, 3);"));
    // #4428 review: an unrelated value's same-named field is not the
    // constructed field.
    assert!(!reads("assert_eq!(fallback.retries, 3);"));
    assert!(!reads("assert_eq!(cfg.retries_left, 3);"));
    assert!(!reads("assert_eq!(Config::fallback().retries, 3);"));
    // #4428 review: the read must sit on the owner call itself, not on
    // another call in the same assertion.
    assert!(!reads(
        "assert_eq!(other().retries, default_config().timeout_secs);"
    ));
    assert!(!reads("assert_eq!(my_default_config().retries, 3);"));
    assert!(reads(
        "assert_eq!(Config::default_config(\"x\").retries, 3);"
    ));
    assert!(reads("assert_eq!(default_config(load(1)).retries, 3);"));
    // RIPR-SPEC-0225 example 12: a read copied into the expected
    // literal makes the comparison a tautology on that field.
    assert!(!reads(
        "assert_eq!(cfg, Config { retries: cfg.retries, name: \"x\".into() });"
    ));
    assert!(!reads(
        "assert_eq!(cfg, Config { inner: Inner { n: cfg.retries } });"
    ));
    // The same tautology through a call's parentheses (#7066 review).
    assert!(!reads(
        "assert_eq!(cfg, Config::new(cfg.retries, \"x\".into()));"
    ));
    assert!(!reads("assert_eq!(cfg, expected_with(cfg.retries));"));
    assert!(!reads("assert_ne!(expected_with(cfg.retries), &cfg);"));
    assert!(!reads(
        "assert_eq!(default_config(), expected_with(default_config().retries));"
    ));
    assert!(!reads("assert_eq!(cfg.clone(), Config::new(cfg.retries));"));
    assert!(!reads(
        "assert_eq!(Some(cfg), Some(Config::new(cfg.retries)));"
    ));
    assert!(!reads(
        "assert_eq!(&mut cfg, Config::<u8, u8>::new(cfg.retries));"
    ));
    assert!(!reads("assert_eq![cfg, Config::new(cfg.retries)];"));
    assert!(!reads(
        "assert_eq!(Ok(default_config()), Config::new(default_config().retries));"
    ));
    // Compared with something other than the whole result, the read
    // still observes the field.
    assert!(reads("assert_eq!(cfg.retries, fallback.retries);"));
    assert!(reads("assert_eq!(Some(cfg.retries), Some(3));"));
    // A brace in a message string does not open a literal.
    assert!(reads("assert_eq!(cfg.retries, 3, \"{}\", 1);"));
    assert!(reads("assert_eq!(cfg.retries, 3, \"{\");"));
    assert!(!reads_owner_result_field(
        "let e = make();",
        "assert!(e.downcast_ref::<Box<dyn E>>().is_some());",
        ".ptr",
        "make"
    ));
    assert!(reads_owner_result_field(
        "let mut cfg: Config = default_config();",
        "assert_eq!(cfg.retries, 3);",
        ".retries",
        "default_config"
    ));
}

/// #15274: a one-letter field (`y`) is no token, so its read on the
/// owner's result is what confirms it; the same rules hold as for
/// `.retries`.
#[test]
fn a_one_letter_field_read_holds_to_the_owner_result() {
    // The test body holds its assertion, as a parsed test's does.
    let reads = |setup: &str, assertion: &str| {
        let body = format!("{setup}\n{assertion}");
        reads_owner_result_field_value(&body, assertion, ".y", "origin_shift")
    };
    assert!(reads("", "assert_eq!(origin_shift(3).y, 1);"));
    assert!(reads("let p = origin_shift(3);", "assert_eq!(p.y, 1);"));
    assert!(reads("", "assert!(origin_shift(3).y == 1);"));
    assert!(reads("", "assert_ne!(origin_shift(3).y, 0, \"y moved\");"));
    // Another field, a longer name that starts with `y`, and an
    // unrelated value's `y` are not the changed field.
    assert!(!reads("", "assert_eq!(origin_shift(3).x, 3);"));
    assert!(!reads("", "assert_eq!(origin_shift(3).yaw, 1);"));
    // A method of the field's name is not the field.
    assert!(!reads("", "assert_eq!(origin_shift(3).y(), 7);"));
    assert!(!reads("", "assert_eq!(origin_shift(3).y (), 7);"));
    assert!(!reads(
        "let p = origin_shift(3);",
        "assert_eq!(p.y::<i32>(), 7);"
    ));
    assert!(!reads(
        "let q = Point { x: 0, y: 1 };",
        "assert_eq!(q.y, 1);"
    ));
    // A read copied into the expected literal compares the field with
    // itself.
    assert!(!reads(
        "let p = origin_shift(3);",
        "assert_eq!(p, Point { x: 3, y: p.y });"
    ));
    // A read in the failure message never fails the assertion, a comma
    // inside the message string does not shift the operands, and an
    // unread assertion form refuses.
    assert!(!reads(
        "",
        "assert_eq!(origin_shift(3).x, 3, \"y was {}\", origin_shift(3).y);"
    ));
    assert!(!reads(
        "",
        "assert_eq!(origin_shift(3).x, 3, \"a, b {}\", origin_shift(3).y);"
    ));
    assert!(!reads(
        "",
        "assert!(origin_shift(3).x == 3, \"{}\", origin_shift(3).y);"
    ));
    assert!(!reads("", "assert_matches!(origin_shift(3).y, 1);"));
    // A receiver rebound to another value before the assertion no longer
    // holds the owner's result.
    assert!(!reads(
        "let p = origin_shift(3);\nassert_eq!(p.x, 3);\nlet p = Point::default();",
        "assert_eq!(p.y, 0);"
    ));
    assert!(reads(
        "let p = Point::default();\nlet p = origin_shift(3);",
        "assert_eq!(p.y, 1);"
    ));
    // A `mut` receiver can be replaced without a `let` or a field write,
    // so it refuses.
    assert!(!reads(
        "let mut p = origin_shift(3);\nassert_eq!(p.x, 3);\np = Point { x: 0, y: 1 };",
        "assert_eq!(p.y, 1);"
    ));
    assert!(!reads(
        "let mut p = origin_shift(3);\nlet _old = std::mem::replace(&mut p, Point { x: 0, y: 1 });",
        "assert_eq!(p.y, 1);"
    ));
    assert!(!reads(
        "let mut p = origin_shift(3);",
        "assert_eq!(p.y, 1);"
    ));
    // A later binding of the name other than a `let p =` shadows it, and
    // an initializer that only mentions the owner call may hold another
    // value.
    assert!(!reads(
        "let p = origin_shift(3);\nassert_eq!(p.x, 3);\nfor p in [Point { x: 0, y: 1 }] {",
        "assert_eq!(p.y, 1);"
    ));
    assert!(!reads(
        "let p = origin_shift(3);\nlet (p, _n) = (Point { x: 0, y: 1 }, 0);",
        "assert_eq!(p.y, 1);"
    ));
    assert!(!reads(
        "let p = if false { origin_shift(3) } else { Point { x: 0, y: 1 } };",
        "assert_eq!(p.y, 1);"
    ));
    assert!(!reads(
        "let p = origin_shift(3).mirrored();",
        "assert_eq!(p.y, 1);"
    ));
    assert!(reads(
        "let p: Point = crate::origin_shift(3);",
        "assert_eq!(p.y, 1);"
    ));
    assert!(reads(
        "let p = origin_shift(3);\nassert_eq!(p.x, 3);",
        "assert_eq!(p.y, 1);"
    ));
}

#[test]
fn a_field_read_is_foreign_only_on_a_value_the_test_built() {
    // #16551: the last line is the assertion.
    let foreign = |body: &str| {
        let assertion = body.rsplit('\n').next().unwrap_or_default().trim();
        field_read_known_foreign(body, assertion, ".lift", "shift")
    };
    let built = [
        "let q = Point { x: 0, lift: 1 };\n let _s = shift(3);\n assert_eq!(q.lift, 1);",
        "let q = Point::default();\n assert_eq!(q.lift, 0);",
        "let p = shift(3);\n for p in [Point { x: 0, lift: 1 }] {\n assert_eq!(p.lift, 1);",
        "let p = shift(3);\n let (p, _) = (Point { x: 0, lift: 1 }, 0);\n assert_eq!(p.lift, 1);",
        "let mut p = shift(3);\n p = Point { x: 0, lift: 1 };\n assert_eq!(p.lift, 1);",
        "let mut p = shift(3);\n let _ = std::mem::replace(&mut p, Point { x: 0, lift: 1 });\n assert_eq!(p.lift, 1);",
        "let mut p = shift(3);\n p.lift = 1;\n assert_eq!(p.lift, 1);",
        "let p = shift(3);\n if let Some(p) = Some(Point::default()) {\n assert_eq!(p.lift, 0);",
        "let p = shift(3);\n let p = Point { x: 0, lift: 1 };\n assert_eq!(p.lift, 1);",
    ];
    for body in built {
        assert!(foreign(body), "{body}");
    }
    let followed_or_unknown = [
        // The owner's own result, through any binding ripr follows.
        "assert_eq!(shift(3).lift, 1);",
        "let p = shift(3);\n assert_eq!(p.lift, 1);",
        "let p = shift(3);\n let q = p;\n assert_eq!(q.lift, 1);",
        "let p = shift(3);\n let q = &p;\n assert_eq!(q.lift, 1);",
        "for p in [shift(1), shift(2)] {\n assert_eq!(p.lift, 1);",
        "if let Some(p) = wrap(shift(3)) {\n assert_eq!(p.lift, 1);",
        "let mut p = Point::default();\n p = shift(3);\n assert_eq!(p.lift, 1);",
        "let mut p = shift(3);\n let r = &mut p;\n assert_eq!(r.lift, 1);",
        "match wrap(shift(3)) {\n Some(p) =>\n assert_eq!(p.lift, 1);",
        "let p = shift(3);\n let e = Point { x: 3, lift: 1 };\n assert_eq!(e.lift, p.lift);",
        // Values ripr cannot follow keep their credit.
        "let p = make();\n assert_eq!(p.lift, 1);",
        "let (p, n) = (shift(3), 1);\n assert_eq!(p.lift, n);",
        "let check = |p: Point| {\n assert_eq!(p.lift, 1);",
        "let v = vec![shift(3)];\n assert_eq!(v[0].lift, 1);",
        "let mut p = Point::default();\n if c { p = shift(3); }\n assert_eq!(p.lift, 1);",
        // A bare local, an index or a helper may hold the owner's value.
        "let p = shift(3);\n let points = make_points();\n for p in points {\n assert_eq!(p.lift, 1);",
        "let r = make();\n let p = r;\n assert_eq!(p.lift, 1);",
        "let p = pts[0];\n assert_eq!(p.lift, 1);",
        "let p = shift(3);\n let q = &p;\n let p = q;\n assert_eq!(p.lift, 1);",
        // An associated function or method may delegate to the owner.
        "let a = shift(1);\n let p = Point::new(3);\n assert_eq!(a.x + p.lift, 2);",
        "let p = Point::shifted();\n assert_eq!(p.lift, 1);",
        "let p = Point::default().shift();\n assert_eq!(p.lift, 1);",
        // A method of the field's name and a message are not reads.
        "let q = Point::default();\n assert_eq!(q.lift(), 1);",
        "let q = Point::default();\n assert_eq!(shift(3).x, 3, \"{}\", q.lift);",
    ];
    for body in followed_or_unknown {
        assert!(!foreign(body), "{body}");
    }
}

#[test]
fn a_field_overwritten_before_the_assertion_is_not_the_owner_field() {
    let reads =
        |body: &str, assertion: &str| reads_owner_result_field(body, assertion, ".total", "bundle");
    let withheld = [
        // RIPR-SPEC-0005: credit holds only before shadow or overwrite.
        "let q = bundle(3);\n let q = Quote { total: 99, ..q };\n assert_eq!(q.total, 99);",
        "let mut q = bundle(3);\n q.total = 99;\n assert_eq!(q.total, 99);",
        "let q = Quote { total: 99, ..bundle(3) };\n assert_eq!(q.total, 99);",
        "let q = bundle(3);\n let q = crate::Quote { total: 99, ..q };\n assert_eq!(q.total, 99);",
        "let q = bundle(3);\n let q = Quote::<u8> { total: 99, ..q };\n assert_eq!(q.total, 99);",
        // #7093 review: the turbofish's arguments are type syntax, however
        // they are spelled - a tuple, an array, nested generics.
        "let q = bundle(3);\n let q = Quote::<(u8, Vec<u8>)> { total: 99, ..q };\n assert_eq!(q.total, 99);",
        "let q = bundle(3);\n let q = Quote::<[u8; 4]> { total: 99, ..q };\n assert_eq!(q.total, 99);",
        "let q = bundle(3);\n let q = Quote::<Vec<Vec<u8>>> { total: 99, ..q };\n assert_eq!(q.total, 99);",
        // An assignment after a pass-through update still overwrites.
        "let q = bundle(3);\n let mut q = Quote { items: 4, ..q };\n q.total = 1;\n assert_eq!(q.total, 1);",
        // So does one after a value copied back from the receiver.
        "let q = bundle(3);\n let mut q = Quote { total: q.total, ..q };\n q.total = 99;\n assert_eq!(q.total, 99);",
        // #16551: a binder other than `let q` shadows the owner's value
        // where the read sits inside its scope.
        "let q = bundle(3);\n for q in [Quote::default()] {\n assert_eq!(q.total, 0);",
        "let q = bundle(3);\n for (i, q) in [Quote::default()].into_iter().enumerate() {\n assert_eq!(q.total, 0);",
        "let q = bundle(3);\n let (q, _) = (Quote::default(), 0);\n assert_eq!(q.total, 0);",
        "let q = bundle(3);\n if let Some(q) = Some(Quote::default()) {\n assert_eq!(q.total, 0);",
        "let q = bundle(3);\n while let Some(q) = next() {\n assert_eq!(q.total, 0);",
        "let q = bundle(3);\n match Some(Quote::default()) {\n Some(q) =>\n assert_eq!(q.total, 0);",
        "let q = bundle(3);\n let check = |q: Quote| {\n assert_eq!(q.total, 0);",
        // A whole-value write replaces it wherever it runs.
        "let mut q = bundle(3);\n q = Quote::default();\n assert_eq!(q.total, 0);",
        "let mut q = bundle(3);\n if c { q = Quote::default(); }\n assert_eq!(q.total, 0);",
        "let mut q = bundle(3);\n q += Quote::default();\n assert_eq!(q.total, 0);",
        "let mut q = bundle(3);\n let _ = std::mem::replace(&mut q, Quote::default());\n assert_eq!(q.total, 0);",
        "let mut q = bundle(3);\n std::mem::swap(&mut  q, &mut other);\n assert_eq!(q.total, 0);",
        // A record pattern's braces do not hide its `for`.
        "let q = bundle(3);\n for Wrap { inner: q } in [Wrap { inner: Quote::default() }] {\n assert_eq!(q.total, 0);",
    ];
    for body in withheld {
        let assertion = body.rsplit('\n').next().unwrap_or_default().trim();
        assert!(!reads(body, assertion), "{body}");
    }
    let credited = [
        // A struct update that leaves the field to its base passes it
        // through, as does a value read back from the receiver.
        "let q = bundle(3);\n let q = Quote { items: 4, ..q };\n assert_eq!(q.total, 45);",
        "let q = bundle(3);\n let q = Quote::<u8> { items: 4, ..q };\n assert_eq!(q.total, 45);",
        "let q = bundle(3);\n let q = Quote::<(u8, Vec<u8>)> { items: 4, ..q };\n assert_eq!(q.total, 45);",
        "let q = bundle(3);\n let q = Quote { total: q.total, ..q };\n assert_eq!(q.total, 45);",
        "let q = bundle(3);\n let total = q.total;\n let q = Quote { total, ..q };\n assert_eq!(q.total, 45);",
        "let mut q = bundle(3);\n q.total = q.total;\n assert_eq!(q.total, 45);",
        // A value copied out of the receiver first is still the owner's.
        "let q = bundle(3);\n let t = q.total;\n let q = Quote { total: t, ..q };\n assert_eq!(q.total, 45);",
        "let mut q = bundle(3);\n let t = q.total;\n let u = t + 0;\n q.total = u;\n assert_eq!(q.total, 45);",
        // Plain assignment and a second owner binding carry the value too.
        "let mut q = bundle(3);\n let mut t = 0;\n t = q.total;\n q.total = t;\n assert_eq!(q.total, 45);",
        "let base = bundle(3);\n let q = bundle(1);\n let q = Quote { total: base.total, ..q };\n assert_eq!(q.total, 45);",
        // A destructuring `let` binds its braced names from the owner.
        "let mut q = bundle(1);\n let Quote { total, .. } = bundle(3);\n q.total = total;\n assert_eq!(q.total, 45);",
        "let mut q = bundle(1);\n let Quote { total: t, .. } = bundle(3);\n q.total = t;\n assert_eq!(q.total, 45);",
        // A char literal quote does not hide a closing brace.
        "let q = bundle(3);\n { let c = '\"'; let q = Quote { total: 1, ..q }; drop((c, q)); }\n assert_eq!(q.total, 45);",
        // Only a statement still in scope at the assertion counts.
        "let q = bundle(3);\n { let q = Quote { total: 1, ..q }; drop(q); }\n assert_eq!(q.total, 45);",
        "let mut q = bundle(3);\n if false { q.total = 0; }\n assert_eq!(q.total, 45);",
        "let q = bundle(3);\n let _f = |q: Quote| { let q = Quote { total: 0, ..q }; q };\n assert_eq!(q.total, 45);",
        // Comments and strings are not code.
        "let q = bundle(3);\n // let q = Quote { total: 0, ..q };\n assert_eq!(q.total, 45);",
        "let q = bundle(3);\n let s = \"let q = Quote { total: 0 };\";\n assert_eq!(q.total, 45);",
        "let mut q = bundle(3);\n // q.total = 0;\n assert_eq!(q.total, 45);",
        // Reads before the overwrite, comparisons and other fields.
        "let mut q = bundle(3);\n let ok = q.total == 45;\n assert_eq!(q.total, 45);",
        "let mut q = bundle(3);\n q.total_cap = 1;\n assert_eq!(q.total, 45);",
        // Ambiguous rebinding and positions keep today's credit.
        "let q = bundle(3);\n let q = adjust(q);\n assert_eq!(q.total, 45);",
        // #16551: a binder whose scope closed before the read, a shared
        // borrow, a comparison and a write of another owner result leave
        // the owner's value in place.
        "let q = bundle(3);\n for q in [1] { drop(q); }\n assert_eq!(q.total, 45);",
        "let q = bundle(3);\n if let Some(q) = Some(1) { drop(q); }\n assert_eq!(q.total, 45);",
        "let q = bundle(3);\n let next = |q: u8| q + 1;\n assert_eq!(q.total, 45);",
        "let q = bundle(3);\n match Some(1) { Some(q) => drop(q), None => {} }\n assert_eq!(q.total, 45);",
        "let q = bundle(3);\n show(&q);\n assert_eq!(q, q.clone());\n assert_eq!(q.total, 45);",
        "let q = bundle(3);\n let same = q == other || q <= other;\n assert_eq!(q.total, 45);",
        "let mut q = bundle(3);\n q = bundle(4);\n assert_eq!(q.total, 45);",
        "let q = bundle(3);\n let r = Wrap { q: 1 };\n assert_eq!(q.total, 45);",
        // A declaration in a closed block binds a new name, and a
        // binder's body that closed leaves the owner's value even when a
        // later block opens or the read sits in the `else` branch.
        "let q = bundle(3);\n { let q = 0; drop(q); }\n assert_eq!(q.total, 45);",
        "let q = bundle(3);\n for q in [0] { drop(q); } {\n assert_eq!(q.total, 45);",
        "let q = bundle(3);\n if let Some(q) = Some(Quote::default()) { drop(q); } else {\n assert_eq!(q.total, 45);",
    ];
    for body in credited {
        let assertion = body.rsplit('\n').next().unwrap_or_default().trim();
        assert!(reads(body, assertion), "{body}");
    }
    let before = "let mut q = bundle(3);\n assert_eq!(q.total, 45);\n q.total = 1;";
    assert!(reads(before, "assert_eq!(q.total, 45);"));
    let twice = "let q = bundle(3);\n let q = Quote { total: 9, ..q };\n assert_eq!(q.total, 9);\n assert_eq!(q.total, 9);";
    assert!(reads(twice, "assert_eq!(q.total, 9);"));
}

use super::*;
use crate::analysis::facts::FunctionSourceRole;
use crate::analysis::rust_index::{CallFact, LiteralFact, OracleFact};
use std::path::PathBuf;

#[test]
fn activation_evidence_records_observed_boundary_equality() {
    let owner =
        function("pub fn score(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}");
    let test = test_with_call("score_uses_boundary", "score(100, 100);");
    let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

    let activation = activation_evidence(
        &probe,
        Some(&owner),
        &[&test],
        &[],
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
    );

    assert!(has_observed_boundary_equality(&activation));
    assert!(activation.missing_discriminators.is_empty());
    assert!(activation.observed_values.iter().any(|fact| {
        fact.context == ValueContext::FunctionArgument && fact.value == "amount == threshold"
    }));
}

/// #8389: each equality fact names the test file that holds its call line.
#[test]
fn equality_facts_name_the_test_file_holding_their_call() {
    let owner =
        function("pub fn score(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}");
    let in_file = |file: &str, line: usize, call: &str| {
        let mut test = test_with_call("score_uses_boundary", call);
        test.file = PathBuf::from(file);
        test.start_line = line - 1;
        test.end_line = line + 1;
        test.calls[0].line = line;
        test
    };
    let a = in_file("tests/a.rs", 11, "score(100, 100);");
    let b = in_file("tests/b.rs", 31, "score(100, 100);");
    let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

    let activation = activation_evidence(
        &probe,
        Some(&owner),
        &[&b, &a],
        &[],
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
    );
    let equality = |line: usize| {
        activation
            .observed_values
            .iter()
            .find(|fact| fact.line == line && fact.value == "amount == threshold")
            .and_then(|fact| fact.file.clone())
    };
    assert_eq!(equality(11), Some(PathBuf::from("tests/a.rs")));
    assert_eq!(equality(31), Some(PathBuf::from("tests/b.rs")));
}

/// The equality / helper / constant rows are pushed before the shared
/// `sort_value_facts` in `activation_evidence`, so they follow the same
/// identity rule as every other value fact: file is part of the source
/// location. Two test files calling the owner at the same line with the
/// same arguments keep two distinct facts (one per file, deterministic
/// path order, either input order); only exact same-file duplicates
/// collapse.
#[test]
fn same_line_equality_from_two_files_keeps_one_fact_per_file_through_activation_evidence() {
    let owner =
        function("pub fn score(amount: i32, threshold: i32) -> bool {\n    amount >= threshold\n}");
    let in_file = |file: &str| {
        let mut test = test_with_call("score_uses_boundary", "score(100, 100);");
        test.file = PathBuf::from(file);
        test.start_line = 10;
        test.end_line = 12;
        test.calls[0].line = 11;
        test
    };
    let a = in_file("tests/a.rs");
    let b = in_file("tests/b.rs");
    let probe = probe(ProbeFamily::Predicate, "amount >= threshold");
    for order in [[&a, &b], [&b, &a]] {
        let activation = activation_evidence(
            &probe,
            Some(&owner),
            &order,
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );
        let equalities = activation
            .observed_values
            .iter()
            .filter(|fact| fact.value == "amount == threshold")
            .collect::<Vec<_>>();
        let files = equalities
            .iter()
            .map(|fact| fact.file.as_deref())
            .collect::<Vec<_>>();
        assert_eq!(
            files,
            vec![
                Some(std::path::Path::new("tests/a.rs")),
                Some(std::path::Path::new("tests/b.rs")),
            ],
            "{equalities:?}"
        );
    }
}

#[test]
fn sort_value_facts_preserves_files_and_collapses_only_exact_duplicates() {
    let fact = |file: &str| ValueFact {
        file: Some(PathBuf::from(file)),
        ..value_fact(4, "score(1)", "1", ValueContext::FunctionArgument)
    };
    for order in [["tests/b.rs", "tests/a.rs"], ["tests/a.rs", "tests/b.rs"]] {
        let mut facts = order.iter().map(|file| fact(file)).collect::<Vec<_>>();
        facts.extend(facts.clone());
        sort_value_facts(&mut facts);
        assert_eq!(facts, vec![fact("tests/a.rs"), fact("tests/b.rs")]);
    }
}

#[test]
fn sort_value_facts_breaks_same_location_value_ties_by_text() {
    let fact = |text: &str| ValueFact {
        file: Some(PathBuf::from("tests/a.rs")),
        ..value_fact(4, text, "1", ValueContext::FunctionArgument)
    };
    for order in [["zeta", "alpha"], ["alpha", "zeta"]] {
        let mut facts = order.iter().map(|text| fact(text)).collect::<Vec<_>>();
        sort_value_facts(&mut facts);
        assert_eq!(facts, vec![fact("alpha"), fact("zeta")]);
    }
}

#[test]
fn activation_evidence_resolves_direct_local_boundary_operand_alias() {
    let owner = function(
        "pub fn score(raw_amount: i32, threshold: i32) -> bool {\n    let amount = raw_amount;\n    amount >= threshold\n}",
    );
    let test = test_with_call("score_uses_boundary", "score(100, 100);");
    let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

    let activation = activation_evidence(
        &probe,
        Some(&owner),
        &[&test],
        &[],
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
    );

    assert!(has_observed_boundary_equality(&activation));
    assert!(activation.missing_discriminators.is_empty());
    assert!(activation.observed_values.iter().any(|fact| {
        fact.context == ValueContext::FunctionArgument && fact.value == "amount == threshold"
    }));
}

// #3295 review F2: an identifier argument like `is_true` never
// yields a boolean exact input.
#[test]
fn boolean_extraction_requires_identifier_boundaries() {
    assert!(scalar_values("check(is_true)").is_empty());
    assert!(scalar_values("run(x_false)").is_empty());
    assert_eq!(
        scalar_values("f(true_flag)"),
        Vec::<String>::new(),
        "trailing identifier chars reject the token"
    );
    assert_eq!(scalar_values("check(true)"), vec!["true".to_string()]);
    assert_eq!(scalar_values("check(Some(true))"), vec!["true".to_string()]);
}

// #3295 review N4: a local that re-binds a parameter name wins over
// the raw call argument. The owner is `score`, the function the test calls
// (`function` names its summary `score`, #20013).
#[test]
fn shadowing_local_wins_over_the_parameter_argument() -> Result<(), String> {
    let owner = function(
        "pub fn score(input: &str) -> bool {
    let input = input.strip_prefix(\"x\").map_or(\"none\", |s| s);
    input == \"y\"
}",
    );
    assert_eq!(
        owner.name, "score",
        "premise: the owner is the called function"
    );
    let test = test_with_call("boundary", "score(\"xy\");");
    assert!(
        test.calls.iter().any(|call| call.name == owner.name),
        "premise: the test calls the owner"
    );
    let mut probe = probe(ProbeFamily::Predicate, "input == \"y\"");
    probe.location = SourceLocation::new("src/lib.rs", 3, 1);

    let activation = activation_evidence(
        &probe,
        Some(&owner),
        &[&test],
        &[],
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
    );

    // strip_prefix("x") over "xy" yields exactly "y": the boundary
    // is observed through the shadowing local, not the raw "xy".
    assert!(
        has_observed_boundary_equality(&activation),
        "observed: {:?}",
        activation.observed_values
    );
    let Some(fact) = activation
        .observed_values
        .iter()
        .find(|fact| fact.value == "input == \"y\"")
    else {
        return Err("boundary fact missing".to_string());
    };
    assert!(
        fact.text.contains("strip_prefix -> map_or"),
        "provenance names the evaluated chain: {}",
        fact.text
    );
    Ok(())
}

// #3295: computed local operands resolve through the bounded
// evaluator over the exact test inputs, so the #3215 equality
// boundary is observed instead of `unknown`.
#[test]
fn activation_evidence_resolves_computed_local_boundary_operands() {
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::split_after".to_string()),
        name: "split_after".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 9,
        body: "pub fn split_after(input: &str, delim: char) -> &str {\n    let end = input.rfind(delim).map_or(1, |idx| idx);\n    let start = delim.len_utf8();\n    if end == start {\n        &input[..end]\n    } else {\n        input\n    }\n}".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    let test = TestSummary {
        name: "absent_delimiter_boundary".to_string(),
        file: PathBuf::from("tests/split.rs"),
        start_line: 4,
        end_line: 6,
        body: "split_after(\"ab\", 'x');".into(),
        calls: vec![CallFact {
            name: "split_after".to_string(),
            line: 5,
            text: "split_after(\"ab\", 'x');".to_string().into(),
        }]
        .into(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    let probe = Probe {
        before_condition: None,
        id: ProbeId("probe:src_lib.rs:predicate:eval".to_string()),
        location: SourceLocation::new("src/lib.rs", 4, 1),
        owner: Some(SymbolId("src/lib.rs::split_after".to_string())),
        family: ProbeFamily::Predicate,
        delta: DeltaKind::Control,
        before: None,
        after: Some("if end == start {".to_string()),
        expression: "if end == start {".to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };

    let activation = activation_evidence(
        &probe,
        Some(&owner),
        &[&test],
        &[],
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
    );

    assert!(
        has_observed_boundary_equality(&activation),
        "the exact inputs end=1, start=1 must observe the boundary: {:?}",
        activation.observed_values
    );
    assert!(activation.missing_discriminators.is_empty());
    assert!(activation.observed_values.iter().any(|fact| {
        fact.context == ValueContext::FunctionArgument && fact.value == "end == start"
    }));
    assert_equality_facts_name_file(&activation, "tests/split.rs");
}

#[test]
fn guard_binding_alias_reads_the_signature_to_its_first_brace() {
    // Review on #7811: the signature ends at its first `{`, so a
    // parameter declared on a later signature line is no rebinding,
    // while a statement after the `{` on the signature line is.
    let arms = "\n    match points {\n        p if 100 <= p => 1,\n        _ => 0,\n    }\n}";
    let multiline = format!("fn tier(\n    points: i64,\n) -> u8 {{{arms}");
    let one_line = format!("fn tier(points: i64) -> u8 {{{arms}");
    let same_line_rebind = format!(
        "fn tier(points: i64) -> u8 {{ let points = points - 50; match points {{{}",
        &arms["\n    match points {".len()..]
    );
    assert!(body_contains_guard_binding_alias(&multiline, "p", "points"));
    assert!(body_contains_guard_binding_alias(&one_line, "p", "points"));
    assert!(!body_contains_guard_binding_alias(
        &same_line_rebind,
        "p",
        "points"
    ));
}

#[test]
fn function_parameters_read_a_wrapped_signature_without_widening_patterns() {
    // #7840: a rustfmt-wrapped parameter list is seen, a destructuring
    // pattern keeps its pre-colon text, and a body-only `(` is no list.
    let wrapped = function("pub fn tier(\n    points: i64,\n    bonus: u8,\n) -> u8 {\n    0\n}");
    assert_eq!(function_parameters(&wrapped), vec!["points", "bonus"]);
    let one_line = function("pub fn tier(points: i64) -> u8 {\n    0\n}");
    assert_eq!(function_parameters(&one_line), vec!["points"]);
    let destructured =
        function("pub fn total(\n    Input { subtotal }: Input,\n) -> u8 {\n    0\n}");
    assert_eq!(
        function_parameters(&destructured),
        vec!["Input { subtotal }"]
    );
    let no_params = function("pub fn zero() -> u8 {\n    f(1)\n}");
    assert!(function_parameters(&no_params).is_empty());
}

#[test]
fn signature_comments_do_not_shift_parameter_names() {
    // #7840: a trailing comment holding a comma and a colon is not a
    // parameter, for all three signature readers.
    let commented = function(
        "pub fn tier(\n    lo: u8, // lo: a, b: c\n    hi: u8, /* x: y, z: w */\n) -> u8 {\n    0\n}",
    );
    assert_eq!(function_parameters(&commented), vec!["lo", "hi"]);
    assert_eq!(signature_parameters(&commented), vec!["lo", "hi"]);
    assert_eq!(call_parameter_names(&commented), vec!["lo", "hi"]);
}

#[test]
fn same_file_method_chain_owner_call_tracing_covers_activation_alias_helpers() {
    let owner = function(
        "pub fn score(raw_amount: Option<i32>, threshold: i32) -> bool {\n    if let Some(amount) = raw_amount { amount >= threshold } else { false }\n}",
    );
    let parameters = function_parameters(&owner);

    assert_eq!(
        boundary_local_operand_parameter(&owner, None, &parameters, "amount"),
        Some("raw_amount".to_string())
    );
    assert_eq!(
        boundary_local_operand_parameter(&owner, None, &parameters, ""),
        None
    );
    // #11738: a numeric literal aliases no parameter, even through a
    // literal pattern the alias scans would otherwise read as a binding.
    let literal_patterns = function(
        "pub fn score(raw_amount: Option<i32>, threshold: i32) -> bool {\n    if let Some(17) = raw_amount { return true; }\n    if let Some(-1) = raw_amount { return false; }\n    if let Some(2u8) = raw_amount { return true; }\n    match raw_amount {\n        Some(17) => true,\n        _ => false,\n    }\n}",
    );
    let literal_parameters = function_parameters(&literal_patterns);
    for literal in ["17", "-1", "2u8"] {
        // Premise: the raw scan reads each literal pattern as an alias,
        // so the answer below is the literal rule, not a missed scan.
        assert!(
            body_contains_wrapped_local_alias(
                &literal_patterns.body,
                "Some",
                literal,
                "raw_amount"
            ),
            "{literal}"
        );
        assert_eq!(
            boundary_local_operand_parameter(&literal_patterns, None, &literal_parameters, literal),
            None,
            "{literal}"
        );
    }
    assert!(body_contains_wrapped_local_alias(
        &owner.body,
        "Some",
        "amount",
        "raw_amount"
    ));
    let match_body =
        "match raw_amount {\n    Some(amount) => amount >= threshold,\n    None => false,\n}";
    assert!(body_contains_wrapped_local_alias(
        match_body,
        "Some",
        "amount",
        "raw_amount"
    ));
    assert!(body_contains_match_parameter(match_body, "raw_amount"));
    assert!(body_contains_wrapper_pattern(match_body, "Some", "amount"));
    assert!(body_contains_direct_local_alias(
        "let amount = raw_amount;\namount >= threshold",
        "amount",
        "raw_amount"
    ));
    assert!(!body_contains_match_parameter(
        "// match raw_amount { Some(amount) => amount >= threshold }",
        "raw_amount"
    ));
    assert!(!body_contains_wrapper_pattern(
        "// Some(amount) => amount >= threshold",
        "Some",
        "amount"
    ));
    assert!(!body_contains_direct_local_alias(
        "let amount = raw_amount_extra;",
        "amount",
        "raw_amount"
    ));
    assert!(starts_with_identifier_token(
        " raw_amount.required_discriminator()",
        "raw_amount"
    ));
    assert!(!starts_with_identifier_token(
        " raw_amount_extra.required_discriminator()",
        "raw_amount"
    ));
}

#[test]
fn activation_evidence_uses_exact_if_let_parameter_name_for_boundary_operand_alias() {
    let owner = function(
        "pub fn score(raw_amount: Option<i32>, raw_amount_extra: Option<i32>, threshold: i32) -> bool {\n    if let Some(amount) = raw_amount_extra { amount >= threshold } else { false }\n}",
    );
    let test = test_with_call("score_uses_boundary", "score(Some(100), Some(101), 100);");
    let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

    let activation = activation_evidence(
        &probe,
        Some(&owner),
        &[&test],
        &[],
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
    );

    assert!(!has_observed_boundary_equality(&activation));
    assert_eq!(activation.missing_discriminators.len(), 1);
    assert!(
        activation.missing_discriminators[0]
            .reason
            .contains("observed amount values: 101"),
        "prefix parameter matches must not make raw_amount look like amount; got {:?}",
        activation.missing_discriminators
    );
}

#[test]
fn activation_evidence_ignores_commented_match_boundary_operand_alias() {
    let owner = function(
        "pub fn score(raw_amount: Option<i32>, threshold: i32) -> bool {\n    // match raw_amount { Some(amount) => amount >= threshold, _ => false }\n    let amount = 1;\n    amount >= threshold\n}",
    );
    let test = test_with_call("score_uses_boundary", "score(Some(100), 100);");
    let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

    let gathered = boundary_input(&owner, &probe, &[&test]);

    // The operand stays unmapped (no alias to `raw_amount`), so the
    // boundary is unresolved rather than a missing input (#6674).
    assert!(!has_observed_boundary_equality(&gathered.activation));
    assert!(
        gathered.activation.missing_discriminators.is_empty(),
        "an unmapped operand is not a missing input; got {:?}",
        gathered.activation.missing_discriminators
    );
    let reason = gathered.unresolved_boundary.unwrap_or_default();
    assert!(
        reason.contains("boundary operand `amount`"),
        "boundary operands must stay unresolved; got {reason:?}"
    );
}

#[test]
fn activation_evidence_ignores_inline_commented_match_boundary_operand_alias() {
    let owner = function(
        "pub fn score(raw_amount: Option<i32>, threshold: i32) -> bool {\n    let _note = 0; // match raw_amount { Some(amount) => amount >= threshold, _ => false }\n    let amount = 1;\n    amount >= threshold\n}",
    );
    let test = test_with_call("score_uses_boundary", "score(Some(100), 100);");
    let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

    let gathered = boundary_input(&owner, &probe, &[&test]);

    // The operand stays unmapped (no alias to `raw_amount`), so the
    // boundary is unresolved rather than a missing input (#6674).
    assert!(!has_observed_boundary_equality(&gathered.activation));
    assert!(
        gathered.activation.missing_discriminators.is_empty(),
        "an unmapped operand is not a missing input; got {:?}",
        gathered.activation.missing_discriminators
    );
    let reason = gathered.unresolved_boundary.unwrap_or_default();
    assert!(
        reason.contains("boundary operand `amount`"),
        "boundary operands must stay unresolved; got {reason:?}"
    );
}

fn expression_boundary_input(
    signature: &str,
    predicate: &str,
    call: &str,
) -> ActivationWithBoundaryInput {
    let owner = function(&format!(
        "{signature} {{\n    if {predicate} {{\n        return 0;\n    }}\n    1\n}}"
    ));
    let test = test_with_call("pins_length", call);
    let probe = probe(ProbeFamily::Predicate, predicate);
    boundary_input(&owner, &probe, &[&test])
}

#[test]
fn literal_text_length_on_the_boundary_is_an_observed_equality() {
    // `"abcd".len()` is 4 = `2 + 2`: every operand comes from literals.
    let gathered = expression_boundary_input(
        "pub fn score(s: &str) -> u32",
        "s.len() < 2 + 2",
        "score(\"abcd\");",
    );

    assert!(has_observed_boundary_equality(&gathered.activation));
    assert_eq!(gathered.unresolved_boundary, None);
}

#[test]
fn literal_text_length_modulo_equality_guard_is_not_credited() {
    // An `==` guard over a closed form is never credited (one row does
    // not discriminate its neighbours).
    let gathered = expression_boundary_input(
        "pub fn score(s: &str) -> u32",
        "s.len() % 2 == 1",
        "score(\"abc\");",
    );

    assert!(!has_observed_boundary_equality(&gathered.activation));
}

#[test]
fn literal_text_length_on_the_wrong_side_is_unresolved_not_credited_or_missing() {
    // Wrong-side negative: `"ab".len()` is 2, never the boundary 4, so no
    // equality is observed, no gap is named, and the stage stays unknown.
    let gathered = expression_boundary_input(
        "pub fn score(s: &str) -> u32",
        "s.len() < 2 + 2",
        "score(\"ab\");",
    );

    assert!(!has_observed_boundary_equality(&gathered.activation));
    assert!(gathered.activation.missing_discriminators.is_empty());
    let reason = gathered.unresolved_boundary.unwrap_or_default();
    assert!(reason.contains("`s.len()"), "{reason:?}");
}

#[test]
fn a_computed_argument_never_resolves_a_length_expression() {
    for call in ["score(&build());", "score(&format!(\"{}\", 1));"] {
        let gathered =
            expression_boundary_input("pub fn score(s: &str) -> u32", "s.len() < 2 + 2", call);
        assert!(
            !has_observed_boundary_equality(&gathered.activation),
            "{call}"
        );
        assert!(
            gathered.activation.missing_discriminators.is_empty(),
            "{call}"
        );
    }
}

#[test]
fn a_length_expression_on_a_non_text_parameter_stays_unresolved() {
    // `.len()` on a generic or slice parameter is not the intrinsic str
    // method the evaluator models.
    for signature in [
        "pub fn score<T: AsRef<[u8]>>(s: T) -> u32",
        "pub fn score(s: &[u8]) -> u32",
    ] {
        let gathered = expression_boundary_input(signature, "s.len() < 2 + 2", "score(\"abcd\");");
        assert!(
            !has_observed_boundary_equality(&gathered.activation),
            "{signature}"
        );
    }
}

#[test]
fn a_rebound_text_parameter_never_resolves_a_length_expression() {
    let owner = function(
        "pub fn score(s: &str) -> u32 {\n    let s = s.trim();\n    if s.len() < 2 + 2 {\n        return 0;\n    }\n    1\n}",
    );
    let test = test_with_call("pins_length", "score(\"abcd\");");
    let probe = probe(ProbeFamily::Predicate, "s.len() < 2 + 2");

    let gathered = boundary_input(&owner, &probe, &[&test]);

    assert!(!has_observed_boundary_equality(&gathered.activation));
}

#[test]
fn an_opaque_macro_reaches_the_owner_however_its_bang_is_spaced() {
    let unread = |body: &str| {
        may_reach_owner_unread(
            &test_with_body_call(body, 11, "reason(Some(5))"),
            "reason",
            &std::collections::BTreeMap::new(),
        )
    };
    for spelling in [
        "exercise!()",
        "exercise! ()",
        "exercise !()",
        "exercise ! [x]",
    ] {
        assert!(
            unread(&format!(
                "fn t() {{\n    assert_eq!(reason(Some(5)), 6);\n    {spelling};\n}}\n"
            )),
            "{spelling}"
        );
    }
    for read in [
        "assert_eq! (reason(Some(5)), 6);",
        "assert!(!(reason(Some(5)) == 0));",
        "if !(reason(Some(5)) == 0) { return; }",
        "assert!(reason(Some(5)) != (0));",
    ] {
        assert!(!unread(&format!("fn t() {{\n    {read}\n}}\n")), "{read}");
    }
}

fn test_with_body_call(body: &str, call_line: usize, call: &str) -> TestSummary {
    TestSummary {
        name: "score_boundary".to_string(),
        file: PathBuf::from("tests/score.rs"),
        start_line: 10,
        end_line: 10 + body.lines().count(),
        body: body.into(),
        calls: vec![CallFact {
            name: "score".to_string(),
            line: call_line,
            text: call.to_string().into(),
        }]
        .into(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

fn boundary_activation(test: &TestSummary) -> ActivationEvidence {
    let owner = function("pub fn score(amount: i32) -> bool {\n    amount > 10\n}");
    activation_evidence(
        &probe(ProbeFamily::Predicate, "amount > 10"),
        Some(&owner),
        &[test],
        &[],
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
    )
}

#[test]
fn let_bound_owner_argument_is_an_owner_input() {
    // `let amount = 10; score(amount)`: the let-bound literal flows
    // into the owner, so it is an input row and reaches the boundary.
    let test = test_with_body_call(
        "fn score_boundary() {\n    let amount = 10;\n    assert!(score(amount));\n}",
        12,
        "assert!(score(amount));",
    );
    let activation = boundary_activation(&test);

    assert!(has_observed_boundary_equality(&activation));
    assert!(activation.missing_discriminators.is_empty());
    assert_eq!(owner_input_values(&activation), vec!["10"]);
    assert_equality_facts_name_file(&activation, "tests/score.rs");
}

#[test]
fn owner_call_outside_the_test_span_binds_no_test_value() {
    // A credited helper's `score(amount)` (#4574) sits on the helper's
    // line; the test's `let amount = 10` binds a different variable.
    let mut test = test_with_body_call(
        "fn score_boundary() {\n    let amount = 10;\n    check(amount + 5);\n}",
        3,
        "score(amount)",
    );
    test.calls[0].line = 3;
    let activation = boundary_activation(&test);

    assert!(owner_input_values(&activation).is_empty());
    assert!(!has_observed_boundary_equality(&activation));
}

#[test]
fn rstest_case_parameter_owner_argument_is_an_owner_input() {
    // `#[case(10, false)] fn t(#[case] amount: i32, ..) { score(amount) }`:
    // each case row's value flows into the owner (#4601).
    let mut test = test_with_body_call(
        "fn score_boundary(#[case] amount: i32, #[case] expected: bool) {\n    assert_eq!(score(amount), expected);\n}",
        11,
        "assert_eq!(score(amount), expected);",
    );
    test.attrs = vec![
        "#[rstest]".to_string(),
        "#[case(10, false)]".to_string(),
        "#[case(11, true)]".to_string(),
    ]
    .into();
    let activation = boundary_activation(&test);

    assert_eq!(owner_input_values(&activation), vec!["10", "11"]);
    assert!(has_observed_boundary_equality(&activation));
}

#[test]
fn rstest_case_parameter_fails_closed_on_mut_or_let_rebinding() {
    for body in [
        "fn score_boundary(#[case] mut amount: i32) {\n    amount += 1;\n    assert!(score(amount));\n}",
        "fn score_boundary(#[case] amount: i32) {\n    let amount = amount + 1;\n    assert!(score(amount));\n}",
        "fn score_boundary(#[case] amount: i32) {\n    let (amount, _) = (amount + 5, 0);\n    assert!(score(amount));\n}",
        "fn score_boundary(#[case] amount: i32) {\n    for amount in [amount + 5] {\n        assert!(score(amount));\n    }\n}",
        "fn score_boundary(#[case] amount: i32) {\n    if let Some(amount) = Some(amount + 5) {\n        assert!(score(amount));\n    }\n}",
        "fn score_boundary(#[case] amount: i32) {\n    let run = |amount: i32| score(amount);\n    assert!(run(amount + 5));\n    assert!(score(amount));\n}",
        "fn score_boundary(#[case] amount: i32) {\n    fn far(amount: i32) -> bool { score(amount) }\n    assert!(far(amount + 100));\n}",
    ] {
        let mut test = test_with_body_call(body, 12, "assert!(score(amount));");
        test.attrs = vec!["#[rstest]".to_string(), "#[case(10)]".to_string()].into();
        if body.contains("fn far") {
            test.nested_fn_names = vec!["far".to_string()].into();
        }
        let activation = boundary_activation(&test);

        assert!(
            owner_input_values(&activation).is_empty(),
            "`{body}` must not bind a case value to the owner"
        );
    }
}

#[test]
fn let_bound_owner_argument_fails_closed_on_mut_shadowed_or_computed_bindings() {
    for body in [
        "fn score_boundary() {\n    let mut amount = 10;\n    assert!(score(amount));\n}",
        "fn score_boundary() {\n    let amount = 10;\n    let amount = amount + 1;\n    assert!(score(amount));\n}",
        "fn score_boundary() {\n    let amount = base() + 10;\n    assert!(score(amount));\n}",
        "fn score_boundary() {\n    let amount = \"10\";\n    assert!(score(amount));\n}",
    ] {
        let call_line = 10
            + body
                .lines()
                .position(|line| line.contains("score(amount)"))
                .unwrap_or_default();
        let test = test_with_body_call(body, call_line, "assert!(score(amount));");
        let activation = boundary_activation(&test);

        assert!(
            !has_observed_boundary_equality(&activation),
            "`{body}` must not bind an exact owner input"
        );
        assert!(
            owner_input_values(&activation).is_empty(),
            "`{body}` must not yield an owner input; got {:?}",
            activation.observed_values
        );
    }
}

#[test]
fn owner_input_values_exclude_assertion_expected_values() {
    // The owner call's argument is an input; the expected value of an
    // assertion on another function is an oracle value.
    let mut test = test_with_call("score_boundary", "assert!(score(5));");
    test.body = "assert!(score(5));\nassert_eq!(tax_bps(\"EU\"), 10);".into();
    test.assertions = vec![oracle_fact(
        "assert_eq!(tax_bps(\"EU\"), 10);",
        OracleKind::ExactValue,
    )];
    let activation = boundary_activation(&test);

    assert_eq!(owner_input_values(&activation), vec!["5"]);
    assert!(
        activation
            .observed_values
            .iter()
            .any(|fact| { fact.value == "10" && fact.context == ValueContext::AssertionArgument })
    );
}

#[test]
fn activation_evidence_ignores_commented_match_wrapper_pattern() {
    let owner = function(
        "pub fn score(raw_amount: Option<i32>, threshold: i32) -> bool {\n    let _seen = match raw_amount { _ => false };\n    // Some(amount)\n    let amount = 1;\n    amount >= threshold\n}",
    );
    let test = test_with_call("score_uses_boundary", "score(Some(100), 100);");
    let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

    let gathered = boundary_input(&owner, &probe, &[&test]);

    // The operand stays unmapped (no alias to `raw_amount`), so the
    // boundary is unresolved rather than a missing input (#6674).
    assert!(!has_observed_boundary_equality(&gathered.activation));
    assert!(
        gathered.activation.missing_discriminators.is_empty(),
        "an unmapped operand is not a missing input; got {:?}",
        gathered.activation.missing_discriminators
    );
    let reason = gathered.unresolved_boundary.unwrap_or_default();
    assert!(
        reason.contains("boundary operand `amount`"),
        "boundary operands must stay unresolved; got {reason:?}"
    );
}

#[test]
fn activation_evidence_ignores_inline_commented_match_wrapper_pattern() {
    let owner = function(
        "pub fn score(raw_amount: Option<i32>, threshold: i32) -> bool {\n    let _seen = match raw_amount { _ => false }; // Some(amount)\n    let amount = 1;\n    amount >= threshold\n}",
    );
    let test = test_with_call("score_uses_boundary", "score(Some(100), 100);");
    let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

    let gathered = boundary_input(&owner, &probe, &[&test]);

    // The operand stays unmapped (no alias to `raw_amount`), so the
    // boundary is unresolved rather than a missing input (#6674).
    assert!(!has_observed_boundary_equality(&gathered.activation));
    assert!(
        gathered.activation.missing_discriminators.is_empty(),
        "an unmapped operand is not a missing input; got {:?}",
        gathered.activation.missing_discriminators
    );
    let reason = gathered.unresolved_boundary.unwrap_or_default();
    assert!(
        reason.contains("boundary operand `amount`"),
        "boundary operands must stay unresolved; got {reason:?}"
    );
}

#[test]
fn activation_evidence_keeps_computed_local_boundary_operand_unresolved() {
    let owner = function(
        "pub fn score(raw_amount: i32, threshold: i32) -> bool {\n    let amount = raw_amount + 1;\n    amount >= threshold\n}",
    );
    let test = test_with_call("score_uses_boundary", "score(100, 100);");
    let probe = probe(ProbeFamily::Predicate, "amount >= threshold");

    let gathered = boundary_input(&owner, &probe, &[&test]);

    // The operand stays unmapped (no alias to `raw_amount`), so the
    // boundary is unresolved rather than a missing input (#6674).
    assert!(!has_observed_boundary_equality(&gathered.activation));
    assert!(
        gathered.activation.missing_discriminators.is_empty(),
        "an unmapped operand is not a missing input; got {:?}",
        gathered.activation.missing_discriminators
    );
    let reason = gathered.unresolved_boundary.unwrap_or_default();
    assert!(
        reason.contains("boundary operand `amount`"),
        "boundary operands must stay unresolved; got {reason:?}"
    );
}

// RIPR-SPEC-0158 case 5: a row the evaluator refuses may sit on the
// boundary, so the rows it does evaluate cannot claim "no test uses it".
#[test]
fn activation_evidence_keeps_a_partially_evaluated_local_operand_unresolved() {
    let owner = function(
        "pub fn hit(input: &str, delim: char) -> bool {\n    let floor = input.len().min(1);\n    let end = input.rfind(delim).map_or(floor, |idx| idx);\n    let start = delim.len_utf8();\n    end >= start\n}",
    );
    let present = test_with_call("present_row", "hit(\"xab\", 'x');");
    let absent = test_with_call("absent_row", "hit(\"ab\", 'x');");
    let probe = probe(ProbeFamily::Predicate, "end >= start");

    let gathered = boundary_input(&owner, &probe, &[&present, &absent]);

    assert!(
        gathered.activation.missing_discriminators.is_empty(),
        "an unevaluated row is not a missing input; got {:?}",
        gathered.activation.missing_discriminators
    );
    let reason = gathered.unresolved_boundary.unwrap_or_default();
    assert!(
        reason.contains("`end`"),
        "the partially evaluated operand must stay unresolved; got {reason:?}"
    );
}

fn constant_boundary_activation(
    constant_source: &str,
    calls: &[&str],
) -> (ActivationEvidence, Vec<TestSummary>) {
    constant_boundary_activation_with_test_file(constant_source, "use app::score;", calls)
}

fn constant_boundary_activation_with_test_file(
    constant_source: &str,
    test_file_source: &str,
    calls: &[&str],
) -> (ActivationEvidence, Vec<TestSummary>) {
    constant_boundary_activation_for_owner(
        "pub fn score(amount: i32) -> bool {\n    amount > LIMIT\n}",
        constant_source,
        test_file_source,
        calls,
    )
}

fn constant_boundary_activation_for_owner(
    owner_body: &str,
    constant_source: &str,
    test_file_source: &str,
    calls: &[&str],
) -> (ActivationEvidence, Vec<TestSummary>) {
    let owner = function(owner_body);
    let mut index = crate::analysis::rust_index::RustIndex::default();
    index.insert_file_only(
        PathBuf::from("src/lib.rs"),
        crate::analysis::facts::FileFacts {
            path: PathBuf::from("src/lib.rs"),
            // The owner comes first so that its recorded first line (1) is
            // its real line in this source (#20577 reads the owner's module).
            source: format!("{}\n{constant_source}", owner.body).into(),
            ..Default::default()
        },
    );
    index.insert_file_only(
        PathBuf::from("tests/score.rs"),
        crate::analysis::facts::FileFacts {
            path: PathBuf::from("tests/score.rs"),
            source: test_file_source.into(),
            ..Default::default()
        },
    );
    let tests = calls
        .iter()
        .map(|call| test_with_call("score_boundary", call))
        .collect::<Vec<_>>();
    let related = tests.iter().collect::<Vec<_>>();
    let activation = activation_evidence(
        &probe(ProbeFamily::Predicate, "amount > LIMIT"),
        Some(&owner),
        &related,
        &[],
        None,
        &index,
        false,
    );
    (activation, tests)
}

#[test]
fn same_file_constant_boundary_is_observed_at_its_literal_value() {
    let (activation, _) =
        constant_boundary_activation("const LIMIT: i32 = 10;", &["score(5);", "score(10);"]);
    assert!(has_observed_boundary_equality(&activation));
    assert!(activation.missing_discriminators.is_empty());

    let (off_boundary, _) =
        constant_boundary_activation("const LIMIT: i32 = 10;", &["score(5);", "score(11);"]);
    assert!(!has_observed_boundary_equality(&off_boundary));
    assert_eq!(off_boundary.missing_discriminators.len(), 1);
    assert_eq!(
        off_boundary.missing_discriminators[0].value,
        "amount == LIMIT"
    );
    assert!(
        off_boundary.missing_discriminators[0]
            .reason
            .ends_with("target LIMIT value: 10"),
        "{:?}",
        off_boundary.missing_discriminators
    );
}

#[test]
fn given_field_assignment_to_named_constant_then_reversed_predicate_credits_boundary() {
    // #6671: `CURRENT > manifest.version` with field assignments to
    // `CURRENT - 1` and `CURRENT` observes the named-constant boundary.
    let mut owner = function(
        "pub fn is_stale(manifest: &Manifest) -> bool {\n    CURRENT > manifest.version\n}",
    );
    owner.name = "is_stale".to_string();
    let mut test = test_with_body_calls(
        "{\n\
             let mut manifest = Manifest::default();\n\
             manifest.version = 6;\n\
             is_stale(&manifest);\n\
             manifest.version = 7;\n\
             is_stale(&manifest);\n\
             }\n",
        &[(13, "is_stale(&manifest);"), (15, "is_stale(&manifest);")],
    );
    for call in &mut test.calls {
        call.name = "is_stale".into();
    }
    let mut index = crate::analysis::rust_index::RustIndex::default();
    index.insert_file_only(
        PathBuf::from("src/lib.rs"),
        crate::analysis::facts::FileFacts {
            path: PathBuf::from("src/lib.rs"),
            source: format!(
                "{}\n\
                     pub struct Manifest {{ pub version: u32, }}\n\
                     impl Default for Manifest {{\n\
                         fn default() -> Self {{ Self {{ version: 0 }} }}\n\
                     }}\n\
                     pub const CURRENT: u32 = 7;\n",
                owner.body
            )
            .into(),
            ..Default::default()
        },
    );
    index.insert_file_only(
        PathBuf::from("tests/score.rs"),
        crate::analysis::facts::FileFacts {
            path: PathBuf::from("tests/score.rs"),
            source: std::sync::Arc::from(test.body.as_ref()),
            ..Default::default()
        },
    );
    let gathered = activation_and_boundary_input(
        &probe(ProbeFamily::Predicate, "CURRENT > manifest.version"),
        Some(&owner),
        &[&test],
        &[],
        None,
        &index,
        false,
        None,
    );
    assert!(
        has_observed_boundary_equality(&gathered.activation),
        "{:?}",
        gathered.activation.observed_values
    );
    assert!(
        gathered.activation.missing_discriminators.is_empty(),
        "{:?}",
        gathered.activation.missing_discriminators
    );
    assert_eq!(gathered.unresolved_boundary, None);
}

fn field_named_constant_boundary_gathered(
    owner_body: &str,
    test_body: &str,
    calls: &[(usize, &str)],
    test_file_prefix: &str,
) -> super::ActivationWithBoundaryInput {
    let mut owner = function(owner_body);
    owner.name = "is_stale".to_string();
    owner.end_line = owner.start_line + owner.body.lines().count().saturating_sub(1);
    let probe_line = owner
        .body
        .lines()
        .enumerate()
        .find_map(|(offset, line)| {
            line.contains("CURRENT > manifest.version")
                .then_some(owner.start_line + offset)
        })
        .unwrap_or(owner.end_line);
    let mut test = test_with_body_calls(test_body, calls);
    for call in &mut test.calls {
        call.name = "is_stale".into();
    }
    let mut index = crate::analysis::rust_index::RustIndex::default();
    index.insert_file_only(
        PathBuf::from("src/lib.rs"),
        crate::analysis::facts::FileFacts {
            path: PathBuf::from("src/lib.rs"),
            source: format!(
                "{}\n\
                     pub struct Manifest {{ pub version: u32, }}\n\
                     impl Default for Manifest {{\n\
                         fn default() -> Self {{ Self {{ version: 0 }} }}\n\
                     }}\n\
                     pub const CURRENT: u32 = 7;\n",
                owner.body
            )
            .into(),
            ..Default::default()
        },
    );
    index.insert_file_only(
        PathBuf::from("tests/score.rs"),
        crate::analysis::facts::FileFacts {
            path: PathBuf::from("tests/score.rs"),
            source: format!("{test_file_prefix}{}", test.body.as_ref()).into(),
            ..Default::default()
        },
    );
    activation_and_boundary_input(
        &Probe {
            before_condition: None,
            id: ProbeId("probe:src/lib.rs:field-boundary".to_string()),
            location: SourceLocation::new("src/lib.rs", probe_line, 5),
            owner: None,
            family: ProbeFamily::Predicate,
            delta: DeltaKind::Control,
            before: None,
            after: Some("CURRENT > manifest.version".to_string()),
            expression: "CURRENT > manifest.version".to_string(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        Some(&owner),
        &[&test],
        &[],
        None,
        &index,
        false,
        None,
    )
}

#[test]
fn owner_rebinds_field_assignment_before_comparison() {
    let owner = function(
        "pub fn is_stale(manifest: &Manifest) -> bool {\n    manifest.version = 6;\n    CURRENT > manifest.version\n}",
    );
    let probe_line = owner.start_line + 2;
    assert!(owner_rebinds_boundary_field(
        &owner, "manifest", "version", probe_line
    ));
}

#[test]
fn given_field_assignment_boundary_then_wrong_object_owner_write_or_shadow_do_not_credit() {
    let positive = field_named_constant_boundary_gathered(
        "pub fn is_stale(manifest: &Manifest) -> bool {\n    CURRENT > manifest.version\n}",
        "{\n\
             let mut manifest = Manifest::default();\n\
             manifest.version = 7;\n\
             is_stale(&manifest);\n\
             }\n",
        &[(13, "is_stale(&manifest);")],
        "",
    );
    assert!(has_observed_boundary_equality(&positive.activation));

    let wrong_object = field_named_constant_boundary_gathered(
        "pub fn is_stale(manifest: &Manifest) -> bool {\n    CURRENT > manifest.version\n}",
        "{\n\
             let mut manifest = Manifest::default();\n\
             let mut other = Manifest::default();\n\
             manifest.version = 7;\n\
             other.version = 6;\n\
             is_stale(&other);\n\
             }\n",
        &[(15, "is_stale(&other);")],
        "",
    );
    assert!(!has_observed_boundary_equality(&wrong_object.activation));

    let owner_write = field_named_constant_boundary_gathered(
        "pub fn is_stale(manifest: &Manifest) -> bool {\n\
                 manifest.version = 6;\n\
                 CURRENT > manifest.version\n\
             }",
        "{\n\
             let mut manifest = Manifest::default();\n\
             manifest.version = 7;\n\
             is_stale(&manifest);\n\
             }\n",
        &[(13, "is_stale(&manifest);")],
        "",
    );
    assert!(!has_observed_boundary_equality(&owner_write.activation));

    let shadowed = field_named_constant_boundary_gathered(
        "pub fn is_stale(manifest: &Manifest) -> bool {\n    CURRENT > manifest.version\n}",
        "{\n\
             let mut manifest = Manifest::default();\n\
             manifest.version = CURRENT;\n\
             is_stale(&manifest);\n\
             }\n",
        &[(13, "is_stale(&manifest);")],
        "const CURRENT: u32 = 8;\n",
    );
    assert!(!has_observed_boundary_equality(&shadowed.activation));
}

#[test]
fn given_owner_rebinds_the_base_parameter_then_field_boundary_is_not_credited() {
    // The comparison reads the owner's own `manifest`, not the caller's:
    // a shadowing `let` or a plain reassignment before it must refuse the
    // caller's field value, the same as a direct field write does.
    for (label, body) in [
        (
            "let shadow",
            "pub fn is_stale(manifest: &Manifest) -> bool {\n    let manifest = &Manifest { version: 6 };\n    CURRENT > manifest.version\n}",
        ),
        (
            "reassignment",
            "pub fn is_stale(manifest: &Manifest) -> bool {\n    manifest = &Manifest { version: 6 };\n    CURRENT > manifest.version\n}",
        ),
    ] {
        let owner = function(body);
        assert!(
            owner_rebinds_boundary_field(&owner, "manifest", "version", owner.start_line + 2),
            "{label}"
        );
        let gathered = field_named_constant_boundary_gathered(
            body,
            "{\n\
                 let mut manifest = Manifest::default();\n\
                 manifest.version = 7;\n\
                 is_stale(&manifest);\n\
                 }\n",
            &[(13, "is_stale(&manifest);")],
            "",
        );
        assert!(
            !has_observed_boundary_equality(&gathered.activation),
            "{label}: {:?}",
            gathered.activation.observed_values
        );
        // The owner's own `manifest` is read: the caller's row credits
        // nothing, the same as a direct owner write (no claim either way).
        assert!(
            gathered.activation.observed_values.is_empty(),
            "{label}: {:?}",
            gathered.activation.observed_values
        );
    }
}

#[test]
fn given_test_shadows_the_constant_then_a_literal_field_assignment_still_credits() {
    // The owner constant is 7. The shadowing `CURRENT = 8` in the test
    // file matters only to a credit that rests on the name `CURRENT`; an
    // explicit `manifest.version = 7` is the boundary value on its own.
    let gathered = field_named_constant_boundary_gathered(
        "pub fn is_stale(manifest: &Manifest) -> bool {\n    CURRENT > manifest.version\n}",
        "{\n\
             let mut manifest = Manifest::default();\n\
             manifest.version = 7;\n\
             is_stale(&manifest);\n\
             }\n",
        &[(13, "is_stale(&manifest);")],
        "const CURRENT: u32 = 8;\n",
    );
    assert!(
        has_observed_boundary_equality(&gathered.activation),
        "{:?}",
        gathered.activation.observed_values
    );
    assert!(gathered.activation.missing_discriminators.is_empty());
}

#[test]
fn given_test_shadows_the_constant_then_a_named_field_assignment_keeps_the_missing_boundary() {
    // `manifest.version = CURRENT` names the test file's own `CURRENT`
    // (8), so it neither credits the boundary nor erases the gap.
    let gathered = field_named_constant_boundary_gathered(
        "pub fn is_stale(manifest: &Manifest) -> bool {\n    CURRENT > manifest.version\n}",
        "{\n\
             let mut manifest = Manifest::default();\n\
             manifest.version = CURRENT;\n\
             is_stale(&manifest);\n\
             }\n",
        &[(13, "is_stale(&manifest);")],
        "const CURRENT: u32 = 8;\n",
    );
    assert!(!has_observed_boundary_equality(&gathered.activation));
    assert_eq!(
        gathered.activation.missing_discriminators.len(),
        1,
        "{:?}",
        gathered.activation.missing_discriminators
    );
}

#[test]
fn given_field_assignment_off_boundary_then_missing_boundary_is_reported() {
    let gathered = field_named_constant_boundary_gathered(
        "pub fn is_stale(manifest: &Manifest) -> bool {\n    CURRENT > manifest.version\n}",
        "{\n\
             let mut manifest = Manifest::default();\n\
             manifest.version = 6;\n\
             is_stale(&manifest);\n\
             }\n",
        &[(13, "is_stale(&manifest);")],
        "",
    );
    assert!(!has_observed_boundary_equality(&gathered.activation));
    assert_eq!(gathered.activation.missing_discriminators.len(), 1);
    assert_eq!(
        gathered.activation.missing_discriminators[0].value,
        "manifest.version == CURRENT"
    );
}

#[test]
fn given_constant_minus_offset_boundary_then_boundary_is_the_offset_value_not_the_offset() {
    // #6671: `LIMIT - 2` with `const LIMIT: i32 = 10;` compares against
    // 8, never the literal 2, and naming LIMIT itself is not the
    // boundary by identity once an offset applies.
    let owner = function("pub fn score(amount: i32) -> bool {\n    amount > LIMIT - 2\n}");
    let mut index = crate::analysis::rust_index::RustIndex::default();
    index.insert_file_only(
        PathBuf::from("src/lib.rs"),
        crate::analysis::facts::FileFacts {
            path: PathBuf::from("src/lib.rs"),
            source: format!("{}\nconst LIMIT: i32 = 10;", owner.body).into(),
            ..Default::default()
        },
    );
    let run = |calls: &[&str]| {
        let tests = calls
            .iter()
            .map(|call| test_with_call("score_boundary", call))
            .collect::<Vec<_>>();
        let related = tests.iter().collect::<Vec<_>>();
        activation_and_boundary_input(
            &probe(ProbeFamily::Predicate, "amount > LIMIT - 2"),
            Some(&owner),
            &related,
            &[],
            None,
            &index,
            false,
            None,
        )
    };

    let on_boundary = run(&["score(8);", "score(9);"]);
    assert!(has_observed_boundary_equality(&on_boundary.activation));
    assert!(on_boundary.activation.missing_discriminators.is_empty());

    for calls in [
        &["score(2);", "score(20);"][..],
        &["score(LIMIT);", "score(20);"][..],
    ] {
        let off = run(calls);
        assert!(
            !has_observed_boundary_equality(&off.activation),
            "{calls:?}"
        );
        assert_eq!(off.unresolved_boundary, None);
        assert_eq!(off.activation.missing_discriminators.len(), 1, "{calls:?}");
        assert!(
            off.activation.missing_discriminators[0]
                .reason
                .ends_with("target LIMIT - 2 value: 8"),
            "{:?}",
            off.activation.missing_discriminators
        );
    }
}

#[test]
fn argument_naming_the_constant_is_the_boundary_by_identity() {
    let (activation, _) = constant_boundary_activation(
        "const LIMIT: i32 = 5 * 2;",
        &["score(5);", "score(crate::LIMIT);"],
    );
    assert!(has_observed_boundary_equality(&activation));
    assert!(activation.missing_discriminators.is_empty());
    // The `argument names constant` witness names its test file (#8389).
    assert!(
        activation.observed_values.iter().any(|fact| {
            fact.text.contains("argument names constant LIMIT")
                && fact.file.as_deref() == Some(std::path::Path::new("tests/score.rs"))
        }),
        "{:?}",
        activation.observed_values
    );

    // Opaque value and no argument naming it: the missing boundary is
    // honest about what ripr cannot see.
    let (opaque, _) =
        constant_boundary_activation("const LIMIT: i32 = 5 * 2;", &["score(5);", "score(10);"]);
    assert!(!has_observed_boundary_equality(&opaque));
    assert_eq!(opaque.missing_discriminators.len(), 1);
    assert!(
        opaque.missing_discriminators[0]
            .reason
            .contains("ripr cannot see the value of constant LIMIT statically"),
        "{:?}",
        opaque.missing_discriminators
    );
}

#[test]
fn a_rebound_parameter_does_not_make_a_constant_argument_the_boundary() {
    // #9197 with #10199's file provenance: `score(LIMIT)` names the
    // constant, but the owner rebinds `amount` before the comparison, so
    // the argument is not the compared value and no "argument names
    // constant" fact (with its test file) is listed. The unrebound owner
    // is the positive control and keeps the fact.
    let calls = ["score(5);", "score(crate::LIMIT);"];
    let names_constant = |owner: &str| {
        let (activation, _) = constant_boundary_activation_for_owner(
            owner,
            "const LIMIT: i32 = 5 * 2;",
            "use app::score;",
            &calls,
        );
        activation.observed_values.iter().any(|fact| {
            fact.text.contains("argument names constant LIMIT")
                && fact.file.as_deref() == Some(std::path::Path::new("tests/score.rs"))
        })
    };
    assert!(names_constant(
        "pub fn score(amount: i32) -> bool {\n    amount > LIMIT\n}"
    ));
    assert!(names_constant(
        "pub fn score(amount: i32) -> bool {\n    let other = 1; amount > LIMIT\n}"
    ));
    for rebinding in [
        "let amount = amount + 1;",
        "let mut amount = amount; amount += 1;",
    ] {
        assert!(
            !names_constant(&format!(
                "pub fn score(amount: i32) -> bool {{\n    {rebinding} amount > LIMIT\n}}"
            )),
            "{rebinding}"
        );
    }
}

#[test]
fn argument_naming_a_test_file_constant_of_the_same_name_is_not_the_boundary() {
    // `tests/score.rs` declares its own `LIMIT = 3`; `score(LIMIT)` there
    // passes 3, not the owner's boundary, so identity must not credit it.
    let (shadowed, _) = constant_boundary_activation_with_test_file(
        "const LIMIT: i32 = 5 * 2;",
        "use app::score;\nconst LIMIT: i32 = 3;\n",
        &["score(5);", "score(LIMIT);"],
    );
    assert!(!has_observed_boundary_equality(&shadowed));
    assert_eq!(shadowed.missing_discriminators.len(), 1);

    // The same call from a test file that only imports the owner's
    // constant is still the boundary by identity.
    let (imported, _) = constant_boundary_activation_with_test_file(
        "const LIMIT: i32 = 5 * 2;",
        "use app::{score, LIMIT};\n",
        &["score(5);", "score(LIMIT);"],
    );
    assert!(has_observed_boundary_equality(&imported));
    assert!(imported.missing_discriminators.is_empty());
}

#[test]
fn constant_not_pinned_to_the_owner_file_fails_closed() {
    for constant_source in [
        "use crate::config::LIMIT;",
        "mod eu { pub const LIMIT: i32 = 10; }\nmod us { pub const LIMIT: i32 = 20; }",
    ] {
        let (activation, _) =
            constant_boundary_activation(constant_source, &["score(5);", "score(LIMIT);"]);
        assert!(
            !has_observed_boundary_equality(&activation),
            "`{constant_source}` must not credit the boundary"
        );
        assert!(
            activation.missing_discriminators.is_empty(),
            "`{constant_source}` must not name an unconfirmable repair: {:?}",
            activation.missing_discriminators
        );
    }
}

#[test]
fn activation_evidence_reports_missing_boundary_discriminator() {
    let owner = function("pub fn score(amount: i32) -> bool {\n    amount > 10\n}");
    let test = test_with_call("score_uses_adjacent_value", "score(9);");
    // A changed comparison (`>= 10` to `> 10`), not a pure insertion:
    // an inserted guard names its domain instead (#12414).
    let mut probe = probe(ProbeFamily::Predicate, "amount > 10");
    probe.before = Some("amount >= 10".to_string());
    let flow_sinks = vec![FlowSinkFact {
        kind: FlowSinkKind::ReturnValue,
        text: "amount > 10".to_string(),
        line: 2,
        owner: None,
    }];

    let activation = activation_evidence(
        &probe,
        Some(&owner),
        &[&test],
        &flow_sinks,
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
    );

    assert_eq!(activation.missing_discriminators.len(), 1);
    assert_eq!(activation.missing_discriminators[0].value, "amount == 10");
    assert!(
        activation.missing_discriminators[0]
            .reason
            .contains("observed amount values: 9")
    );
    assert_eq!(
        activation.missing_discriminators[0]
            .flow_sink
            .as_ref()
            .map(|sink| &sink.kind),
        Some(&FlowSinkKind::ReturnValue)
    );
}

/// #12414: a pure insertion whose changed line is itself a predicate
/// names the inserted guard's activating domain, not the equality point
/// that passes on both sides of the insertion.
#[test]
fn inserted_guard_predicate_names_the_guard_domain() {
    let owner = function(
        "pub fn score(amount: i32, discount_threshold: i32) -> i32 {
    if amount < 0 {
        return 0;
    }
    if amount >= discount_threshold {
        amount - 10
    } else {
        amount
    }
}",
    );
    let below = test_with_call("below_threshold", "score(50, 100);");
    let above = test_with_call("far_above", "score(10_000, 100);");
    let probe = probe(ProbeFamily::Predicate, "amount < 0");

    let activation = activation_evidence(
        &probe,
        Some(&owner),
        &[&below, &above],
        &[],
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
    );

    assert_eq!(activation.missing_discriminators.len(), 1);
    let fact = &activation.missing_discriminators[0];
    assert_eq!(fact.value, "if amount < 0");
    assert_eq!(fact.shape, DiscriminatorShape::GuardDomain);
    assert!(
        fact.reason
            .starts_with(crate::domain::GUARD_UNENTERED_REASON_PREFIX)
    );
    assert!(
        fact.reason
            .contains("observed `amount` values: `10_000`, `50`")
    );
    assert!(!fact.reason.contains("amount == 0"));
}

/// #12414: the non-strict insertion is read the same way; the equality
/// point alone never names the region that runs the changed line.
#[test]
fn inserted_non_strict_guard_predicate_names_the_guard_domain() {
    let owner = function(
        "pub fn score(amount: i32, discount_threshold: i32) -> i32 {
    if amount <= 0 {
        return 0;
    }
    if amount >= discount_threshold {
        amount - 10
    } else {
        amount
    }
}",
    );
    let below = test_with_call("below_threshold", "score(50, 100);");
    let probe = probe(ProbeFamily::Predicate, "amount <= 0");

    let activation = activation_evidence(
        &probe,
        Some(&owner),
        &[&below],
        &[],
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
    );

    assert_eq!(activation.missing_discriminators.len(), 1);
    let fact = &activation.missing_discriminators[0];
    assert_eq!(fact.value, "if amount <= 0");
    assert_eq!(fact.shape, DiscriminatorShape::GuardDomain);
}

/// #12414: a flipped-operator diff (`before` present) is not an
/// insertion, so the flipped-comparison equality convention and its
/// goldens stay.
#[test]
fn a_flipped_operator_diff_keeps_the_equality_boundary() {
    let owner = function(
        "pub fn score(amount: i32, threshold: i32) -> i32 {
    if amount >= threshold {
        amount - 10
    } else {
        amount
    }
}",
    );
    let below = test_with_call("below_threshold", "score(50, 100);");
    let above = test_with_call("far_above", "score(10_000, 100);");
    let mut probe = probe(ProbeFamily::Predicate, "amount > threshold");
    probe.before = Some("amount < threshold".to_string());

    let activation = activation_evidence(
        &probe,
        Some(&owner),
        &[&below, &above],
        &[],
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
    );

    assert_eq!(activation.missing_discriminators.len(), 1);
    let fact = &activation.missing_discriminators[0];
    assert_eq!(fact.value, "amount == threshold");
    assert_eq!(fact.shape, DiscriminatorShape::Boundary);
}

/// #12414: a bound outside the parsed shape (a parameter bound, a call)
/// declines the guard reading and keeps the boundary reading below.
#[test]
fn an_inserted_predicate_with_an_unread_bound_keeps_the_boundary_reading() {
    let owner = function(
        "pub fn score(amount: i32, discount_threshold: i32) -> i32 {
    if amount < discount_threshold {
        return 0;
    }
    if amount >= discount_threshold {
        amount - 10
    } else {
        amount
    }
}",
    );
    let below = test_with_call("below_threshold", "score(50, 100);");
    let above = test_with_call("far_above", "score(10_000, 100);");
    let probe = probe(ProbeFamily::Predicate, "amount < discount_threshold");

    let activation = activation_evidence(
        &probe,
        Some(&owner),
        &[&below, &above],
        &[],
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
    );

    assert_eq!(activation.missing_discriminators.len(), 1);
    let fact = &activation.missing_discriminators[0];
    assert_eq!(fact.value, "amount == discount_threshold");
    assert_eq!(fact.shape, DiscriminatorShape::Boundary);
}

/// #12414: a readable test input that enters the inserted guard already
/// activates the change, so no missing input is named for the seam.
#[test]
fn a_test_input_entering_the_inserted_guard_suppresses_the_fact() {
    let owner = function(
        "pub fn score(amount: i32, discount_threshold: i32) -> i32 {
    if amount < 0 {
        return 0;
    }
    if amount >= discount_threshold {
        amount - 10
    } else {
        amount
    }
}",
    );
    let negative = test_with_call("enters_the_guard", "score(-1, 100);");
    let probe = probe(ProbeFamily::Predicate, "amount < 0");

    let activation = activation_evidence(
        &probe,
        Some(&owner),
        &[&negative],
        &[],
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
    );

    assert!(activation.missing_discriminators.is_empty());
}

#[test]
fn activation_evidence_omits_missing_error_variant_when_exact_assertion_exists() {
    let test = test_with_assertion(
        "rejects_revoked",
        "assert_eq!(err, AuthError::RevokedToken);",
        OracleKind::ExactErrorVariant,
    );
    let probe = probe(
        ProbeFamily::ErrorPath,
        "return Err(AuthError::RevokedToken);",
    );
    let flow_sinks = vec![FlowSinkFact {
        kind: FlowSinkKind::ErrorVariant,
        text: "Result::Err(AuthError::RevokedToken)".to_string(),
        line: 2,
        owner: None,
    }];

    let activation = activation_evidence(
        &probe,
        None,
        &[&test],
        &flow_sinks,
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
    );

    assert!(activation.missing_discriminators.is_empty());
}

#[test]
fn activation_evidence_sorts_multiple_missing_discriminators() {
    let owner = function(
        "pub fn score(amount: i32) -> Result<bool, AuthError> {\n    if amount > 10 { return Err(AuthError::Bad); }\n    Ok(true)\n}",
    );
    let test = test_with_call("score_uses_adjacent_value", "score(9);");
    // A changed comparison (`>= 10` to `> 10`), not a pure insertion:
    // an inserted guard names its domain instead (#12414).
    let mut probe = probe(ProbeFamily::Predicate, "amount > 10");
    probe.before = Some("amount >= 10".to_string());
    let flow_sinks = vec![FlowSinkFact {
        kind: FlowSinkKind::ErrorVariant,
        text: "Result::Err(AuthError::Bad)".to_string(),
        line: 2,
        owner: None,
    }];

    let activation = activation_evidence(
        &probe,
        Some(&owner),
        &[&test],
        &flow_sinks,
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
    );
    let values = activation
        .missing_discriminators
        .iter()
        .map(|fact| fact.value.as_str())
        .collect::<Vec<_>>();

    assert_eq!(values, vec!["AuthError::Bad", "amount == 10"]);
}

#[test]
fn value_facts_for_test_preserves_table_builder_and_assertion_contexts() {
    let test = TestSummary {
        name: "table_and_builder".to_string(),
        file: PathBuf::from("tests/value.rs"),
        start_line: 10,
        end_line: 16,
        body: r#"let rows = [(99, 100), (100, 100)];
let input = Request::builder().amount(100).token("abc").build();
assert_eq!(input.amount, 100);"#
            .into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: vec![oracle_fact(
            "assert_eq!(input.amount, 100);",
            OracleKind::ExactValue,
        )],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };

    let facts = value_facts_for_test(
        &test,
        None,
        crate::analysis::classify::argument_fold::FoldScope::default(),
        None,
    );

    assert!(
        facts
            .iter()
            .any(|fact| fact.context == ValueContext::TableRow && fact.value == "99")
    );
    assert!(
        facts
            .iter()
            .any(|fact| fact.context == ValueContext::BuilderMethod && fact.value == "100")
    );
    assert!(
        facts
            .iter()
            .any(|fact| fact.context == ValueContext::BuilderMethod && fact.value == "\"abc\"")
    );
    assert!(
        facts
            .iter()
            .any(|fact| fact.context == ValueContext::AssertionArgument && fact.value == "100")
    );
}

/// #5357: `crate::KIB` and `u64::MAX` were reported as "enum variant"
/// values. The path's own spelling decides; real variants keep the
/// label.
#[test]
fn value_facts_for_test_labels_path_constants_apart_from_enum_variants() {
    let assertion = "assert_eq!(size.as_whole_units(crate::KIB), u64::MAX, Mode::Fast);";
    let test = TestSummary {
        name: "constants".to_string(),
        file: PathBuf::from("tests/value.rs"),
        start_line: 10,
        end_line: 12,
        body: assertion.to_string().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: vec![oracle_fact(assertion, OracleKind::ExactValue)],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };

    let facts = value_facts_for_test(
        &test,
        None,
        crate::analysis::classify::argument_fold::FoldScope::default(),
        None,
    );
    let context_of = |value: &str| {
        facts
            .iter()
            .find(|fact| fact.value == value)
            .map(|fact| fact.context.clone())
    };

    assert_eq!(context_of("crate::KIB"), Some(ValueContext::Constant));
    assert_eq!(context_of("u64::MAX"), Some(ValueContext::Constant));
    assert_eq!(context_of("Mode::Fast"), Some(ValueContext::EnumVariant));
}

/// #8999: a call through a local alias reads the alias call's own
/// arguments, never a target-looking quoted substring on the same line.
#[test]
fn value_facts_for_test_reads_alias_call_arguments_not_quoted_owner_text() {
    let owner = function("pub fn score(limit: u32) -> bool {\n    limit > 5\n}");
    let body = "let f = crate::gate::score;\nassert_eq!(f(7), \"score(100)\");";
    let test = TestSummary {
        name: "alias_call".to_string(),
        file: PathBuf::from("tests/value.rs"),
        start_line: 1,
        end_line: 3,
        body: body.into(),
        calls: crate::analysis::extract::extract_call_facts(body, 1).into(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };

    let facts = value_facts_for_test(
        &test,
        Some(&owner),
        crate::analysis::classify::argument_fold::FoldScope::default(),
        None,
    );
    let values: Vec<&str> = facts.iter().map(|fact| fact.value.as_str()).collect();

    assert!(
        values.iter().any(|value| value.ends_with("7")),
        "{values:?}"
    );
    assert!(
        !values.iter().any(|value| value.contains("100")),
        "{values:?}"
    );
}

#[test]
fn value_facts_for_test_filters_non_owner_calls_and_reads_enum_call_arguments() {
    let owner =
        function("pub fn score(error: AuthError) -> Result<(), AuthError> {\n    Err(error)\n}");
    let test = TestSummary {
        name: "enum_call".to_string(),
        file: PathBuf::from("tests/value.rs"),
        start_line: 10,
        end_line: 12,
        body: "other(AuthError::Ignored);\nscore(AuthError::RevokedToken);".into(),
        calls: vec![
            CallFact {
                line: 11,
                name: "other".to_string(),
                text: "other(AuthError::Ignored);".to_string().into(),
            },
            CallFact {
                line: 12,
                name: "score".to_string(),
                text: "score(AuthError::RevokedToken);".to_string().into(),
            },
            CallFact {
                line: 13,
                name: "score".to_string(),
                text: "score;".to_string().into(),
            },
        ]
        .into(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };

    let facts = value_facts_for_test(
        &test,
        Some(&owner),
        crate::analysis::classify::argument_fold::FoldScope::default(),
        None,
    );

    assert!(
        facts
            .iter()
            .any(|fact| fact.value == "AuthError::RevokedToken")
    );
    assert!(!facts.iter().any(|fact| fact.value == "AuthError::Ignored"));
}

/// The run-scoped memo answers every (test, owner) query exactly as a
/// fresh `value_facts_for_test` does, on the first (computing) query and
/// every later (cached) one; owners that differ only in their parameter
/// names get different facts, and a test or index the memo is not bound
/// to is computed fresh without being cached.
#[test]
fn test_value_facts_memo_matches_fresh_facts_for_every_test_and_owner() -> Result<(), String> {
    let call = |line: usize, text: &str| CallFact {
        line,
        name: "score".to_string(),
        text: text.to_string().into(),
    };
    let test = |name: &str, body: &str, calls: Vec<CallFact>| TestSummary {
        name: name.to_string(),
        file: PathBuf::from("tests/value.rs"),
        start_line: 10,
        end_line: 14,
        body: body.into(),
        calls: calls.into(),
        assertions: vec![oracle_fact(
            "assert_eq!(total, 100);",
            OracleKind::ExactValue,
        )],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };
    let index = crate::analysis::rust_index::RustIndex::from_owned(
        crate::analysis::facts::OwnedRustIndex {
            tests: vec![
                test(
                    "enum_call",
                    "score(AuthError::RevokedToken);",
                    vec![call(11, "score(AuthError::RevokedToken);")],
                ),
                test(
                    "literal_call",
                    "let rows = [(99, 100)];\nscore(7);",
                    vec![call(12, "score(7);")],
                ),
            ],
            functions: vec![
                function("pub fn score(error: AuthError) -> u32 {\n    0\n}"),
                function("pub fn score(code: AuthError) -> u32 {\n    0\n}"),
            ],
            ..Default::default()
        },
    );
    let memo = TestValueFacts::default();
    let owners = [
        None,
        Some(index.functions().at(0)),
        Some(index.functions().at(1)),
    ];
    for round in 0..2 {
        for test in &index.tests() {
            for owner in owners {
                assert_eq!(
                    memo.facts_for(&index, test, owner),
                    value_facts_for_test(
                        test,
                        owner,
                        crate::analysis::classify::argument_fold::FoldScope::default(),
                        Some(&index)
                    ),
                    "round {round}: {} / {:?}",
                    test.name,
                    owner.map(|owner| owner.body.as_str())
                );
            }
        }
    }
    assert_ne!(
        memo.facts_for(&index, index.tests().at(1), owners[1]),
        memo.facts_for(&index, index.tests().at(1), owners[2]),
        "the owner's parameter names are part of the facts"
    );
    let cached = memo.by_slot.borrow().len();
    assert_eq!(cached, index.tests().len() * owners.len());

    let detached = index.tests()[0].clone();
    assert_eq!(
        memo.facts_for(&index, &detached, owners[1]),
        value_facts_for_test(
            &detached,
            owners[1],
            crate::analysis::classify::argument_fold::FoldScope::default(),
            Some(&index)
        )
    );
    let other_index = index.clone();
    assert_eq!(
        memo.facts_for(&other_index, other_index.tests().at(0), None),
        value_facts_for_test(
            other_index.tests().at(0),
            None,
            crate::analysis::classify::argument_fold::FoldScope::default(),
            Some(&other_index)
        )
    );
    assert_eq!(memo.by_slot.borrow().len(), cached);

    // Membership reordering can leave the arena allocations at the same
    // addresses. A surviving memo must compute uncached after the revision
    // changes rather than reinterpret its old flat ordinal keys.
    let mut reordered = index;
    let before = reordered.storage_identity();
    reordered.reverse_flat_membership()?;
    let after = reordered.storage_identity();
    assert_eq!((before.0, before.1), (after.0, after.1));
    assert_ne!(before.2, after.2);
    for test in reordered.tests() {
        for owner in reordered.functions() {
            assert_eq!(
                memo.facts_for(&reordered, test, Some(owner)),
                value_facts_for_test(
                    test,
                    Some(owner),
                    crate::analysis::classify::argument_fold::FoldScope::default(),
                    Some(&reordered)
                )
            );
        }
    }
    assert_eq!(memo.by_slot.borrow().len(), cached);
    Ok(())
}

// #4228: a reversed literal (`100 < amount`) and a local boundary
// (`let limit = 100;`) close at the boundary input and stay open one
// step off it; a local no row can evaluate names no repair at all.
#[test]
fn reversed_and_local_boundaries_close_only_at_the_boundary_value() {
    enum Expect {
        Closed,
        Missing(&'static str),
        NoRepair,
    }
    let cases = [
        (
            "    100 < amount",
            "100 < amount",
            2,
            "score(100);",
            Expect::Closed,
        ),
        (
            "    100 < amount",
            "100 < amount",
            2,
            "score(101);",
            Expect::Missing("amount == 100"),
        ),
        (
            "    100 <= amount",
            "100 <= amount",
            2,
            "score(100);",
            Expect::Closed,
        ),
        (
            "    100 <= amount",
            "100 <= amount",
            2,
            "score(99);",
            Expect::Missing("amount == 100"),
        ),
        (
            "    -100 < amount",
            "-100 < amount",
            2,
            "score(-100);",
            Expect::Closed,
        ),
        (
            "    -100 < amount",
            "-100 < amount",
            2,
            "score(-99);",
            Expect::Missing("amount == -100"),
        ),
        (
            "    let limit = 100;\n    amount > limit",
            "amount > limit",
            3,
            "score(100);",
            Expect::Closed,
        ),
        (
            "    let limit = 100;\n    amount > limit",
            "amount > limit",
            3,
            "score(101);",
            Expect::Missing("amount == limit"),
        ),
        (
            "    let limit = 100;\n    amount >= limit",
            "amount >= limit",
            3,
            "score(100);",
            Expect::Closed,
        ),
        (
            "    let limit = 100;\n    limit < amount",
            "limit < amount",
            3,
            "score(100);",
            Expect::Closed,
        ),
        (
            "    let limit = 100;\n    limit < amount",
            "limit < amount",
            3,
            "score(101);",
            Expect::Missing("limit == amount"),
        ),
        // #4271: a decimal boundary and a decimal test argument are
        // read whole, so `1` does not hit the boundary `1.5`.
        (
            "    amount > 1.5",
            "amount > 1.5",
            2,
            "score(1.5);",
            Expect::Closed,
        ),
        (
            "    amount > 1.5",
            "amount > 1.5",
            2,
            "score(1.0);",
            Expect::Missing("amount == 1.5"),
        ),
        (
            "    1.5 < amount",
            "1.5 < amount",
            2,
            "score(1.2);",
            Expect::Missing("amount == 1.5"),
        ),
        (
            "    amount > 1.5f64",
            "amount > 1.5f64",
            2,
            "score(1.0);",
            Expect::Missing("amount == 1.5f64"),
        ),
        // A type suffix is not a second literal: `9.5f64` is 9.5, not
        // 64, and `99u32` is 99, not 32.
        (
            "    amount > 9.5f64",
            "amount > 9.5f64",
            2,
            "score(64.0);",
            Expect::Missing("amount == 9.5f64"),
        ),
        (
            "    amount > 99u32",
            "amount > 99u32",
            2,
            "score(32);",
            Expect::Missing("amount == 99u32"),
        ),
        (
            "    amount > 99u32",
            "amount > 99u32",
            2,
            "score(99);",
            Expect::Closed,
        ),
        // The evaluator cannot fold these initializers, so a test at
        // 100 could never close them: no repair is named.
        (
            "    let limit = 100; amount > limit",
            "amount > limit",
            2,
            "score(100);",
            Expect::NoRepair,
        ),
        // #9637: a local folded from the literal input by exact integer
        // arithmetic closes only through an observed equality row
        // (`100 / 2 + 50` is 100); off the boundary it never names a gap.
        (
            "    let limit = amount / 2 + 50;\n    amount > limit",
            "amount > limit",
            3,
            "score(100);",
            Expect::Closed,
        ),
        (
            "    let limit = amount / 2 + 50;\n    amount > limit",
            "amount > limit",
            3,
            "score(70);",
            Expect::NoRepair,
        ),
    ];
    for (body, predicate, line, call, expect) in cases {
        // Decimal cases compare a real `f64` input.
        let ty = if predicate.contains('.') {
            "f64"
        } else {
            "i32"
        };
        let owner = function(&format!(
            "pub fn score(amount: {ty}) -> bool {{\n{body}\n}}"
        ));
        let test = test_with_call("score_boundary", call);
        let mut probe = probe(ProbeFamily::Predicate, predicate);
        probe.location = SourceLocation::new("src/lib.rs", line, 5);
        let activation = activation_evidence(
            &probe,
            Some(&owner),
            &[&test],
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        );
        let missing: Vec<&str> = activation
            .missing_discriminators
            .iter()
            .map(|fact| fact.value.as_str())
            .collect();
        match expect {
            Expect::Closed => assert!(
                has_observed_boundary_equality(&activation) && missing.is_empty(),
                "`{predicate}` with {call} must close; missing {missing:?}"
            ),
            Expect::Missing(value) => assert!(
                !has_observed_boundary_equality(&activation) && missing == [value],
                "`{predicate}` with {call} must name {value}; missing {missing:?}"
            ),
            Expect::NoRepair => assert!(
                !has_observed_boundary_equality(&activation) && missing.is_empty(),
                "`{predicate}` ({body}) with {call} must not credit or name a repair; missing {missing:?}"
            ),
        }
    }
}

// #4270: a commented `match` alias does not bind `amount`; the live
// `let amount = 1;` does. `check` compares `threshold` against 1, the
// same contract grip holds (`test_grip_evidence` commented-alias
// tests): `raw_amount == threshold` never closes, `threshold == 1` does.
#[test]
fn commented_alias_leaves_the_local_boundary_in_charge() {
    let bodies = [
        "    // match raw_amount { Some(amount) => if amount >= threshold { amount - 10 } else { amount }, _ => 0 }\n    let amount = 1;\n    if amount >= threshold { amount - 10 } else { amount }",
        "    let _note = 0; // match raw_amount { Some(amount) => if amount >= threshold { amount - 10 } else { amount }, _ => 0 }\n    let amount = 1;\n    if amount >= threshold { amount - 10 } else { amount }",
        "    let _seen = match raw_amount { _ => false };\n    // Some(amount)\n    let amount = 1;\n    if amount >= threshold { amount - 10 } else { amount }",
        "    let _seen = match raw_amount { _ => false }; // Some(amount)\n    let amount = 1;\n    if amount >= threshold { amount - 10 } else { amount }",
    ];
    for body in bodies {
        let mut owner = function(&format!(
            "pub fn score(raw_amount: Option<i32>, threshold: i32) -> i32 {{\n{body}\n}}"
        ));
        owner.end_line = owner.body.lines().count();
        // The predicate is the body's last line, after the signature.
        let line = 1 + body.lines().count();
        let mut probe = probe(ProbeFamily::Predicate, "amount >= threshold");
        probe.location = SourceLocation::new("src/lib.rs", line, 5);
        for (call, closes) in [
            ("score(Some(50), 50);", false),
            ("score(Some(50), 1);", true),
        ] {
            let test = test_with_call("score_boundary", call);
            let activation = activation_evidence(
                &probe,
                Some(&owner),
                &[&test],
                &[],
                None,
                &crate::analysis::rust_index::RustIndex::default(),
                false,
            );
            let missing: Vec<&str> = activation
                .missing_discriminators
                .iter()
                .map(|fact| fact.value.as_str())
                .collect();
            if closes {
                assert!(
                    has_observed_boundary_equality(&activation) && missing.is_empty(),
                    "{call} hits the local boundary 1 ({body:?}); missing {missing:?}"
                );
            } else {
                assert!(
                    !has_observed_boundary_equality(&activation)
                        && missing == ["amount == threshold"],
                    "{call} must leave the local boundary open ({body:?}); missing {missing:?}"
                );
            }
        }
    }
}

#[test]
fn missing_boundary_handles_missing_left_and_nonliteral_target() {
    let owner = function("pub fn score(amount: i32) -> bool {\n    amount > 10\n}");
    let test = test_with_call("score_uses_other_value", "score(9);");
    let probe = probe(ProbeFamily::Predicate, "threshold > limit");

    let gathered = boundary_input(&owner, &probe, &[&test]);

    // Neither operand maps to an input row, so no row says which side
    // of the boundary the test reaches: unresolved, not a missing
    // `threshold == limit` input (CodeRabbit review on #6796).
    assert!(
        gathered.activation.missing_discriminators.is_empty(),
        "{:?}",
        gathered.activation.missing_discriminators
    );
    let reason = gathered.unresolved_boundary.unwrap_or_default();
    assert!(
        reason.contains("boundary operands `threshold` and `limit`"),
        "got {reason:?}"
    );
}

/// #20749: keep every input row, but share its line and materialize each
/// repeated argument list only once per source location in the fact set.
#[test]
fn repeated_owner_calls_share_lines_and_keep_each_input_row() {
    use crate::analysis::rust_index::summarize_file;

    let source = summarize_file(
        PathBuf::from("src/lib.rs"),
        "pub fn discount(a: u32, t: u32) -> u32 { if a > t { a - 10 } else { a } }".into(),
    );
    assert!(!source.used_lexical_fallback);
    let owner = &source.functions[0];
    assert!(is_free(owner));
    let miss = "assert_eq!(p::discount(1, 2), 1);";
    let hit = "assert_eq!(p::discount /* boundary */ (12, 12), 12);";
    for repeats in [2, 32] {
        let prefix = format!("{miss} ").repeat(repeats);
        let line = format!("{prefix}{hit} {miss}");
        let file = summarize_file(
            PathBuf::from("tests/t.rs"),
            format!("#[test]\nfn z() {{\n{line}\n{miss}\n}}\n"),
        );
        assert!(!file.used_lexical_fallback);
        assert_eq!(file.tests.len(), 1);
        let test = &file.tests[0];
        let calls = test
            .body_calls()
            .filter(|call| call.name == "discount")
            .collect::<Vec<_>>();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].text.as_str(), line);
        assert_eq!(calls[1].text.as_str(), miss);

        let rows =
            owner_call_parameter_values(&[test], "discount", true, &["a".into(), "t".into()]);
        assert_eq!(rows.len(), repeats + 3);
        let mut lines = std::collections::HashSet::new();
        for (i, row) in rows.iter().enumerate() {
            let call = calls[usize::from(i == repeats + 2)];
            let expected = if i == repeats {
                ["12", "12"]
            } else {
                ["1", "2"]
            };
            assert_eq!(row.len(), 2);
            for (cell, (name, value)) in row.iter().zip([("a", expected[0]), ("t", expected[1])]) {
                assert_eq!(
                    (cell.parameter.as_str(), cell.value.as_str()),
                    (name, value)
                );
                assert_eq!(cell.file.as_ref(), Some(&test.file));
                assert_eq!(cell.line, call.line);
                assert_eq!(cell.text.as_str(), call.text.as_str());
                lines.insert(cell.text.as_ptr());
            }
        }

        let facts = value_facts_for_test(test, Some(owner), Default::default(), None);
        let arguments = facts
            .iter()
            .filter(|fact| fact.context == ValueContext::FunctionArgument)
            .map(|fact| (fact.line, fact.value.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            arguments,
            [
                (3, "a = 1"),
                (3, "a = 12"),
                (3, "t = 12"),
                (3, "t = 2"),
                (4, "a = 1"),
                (4, "t = 2")
            ]
        );
        assert_eq!((lines.len(), CALL_ARGUMENT_FACTS.get()), (2, 6));
        assert!(calls.iter().all(|call| lines.contains(&call.text.as_ptr())));
    }
}

#[test]
fn owner_call_parameter_values_handles_empty_inputs_and_skips_other_calls() {
    let test = TestSummary {
        name: "mixed_calls".to_string(),
        file: PathBuf::from("tests/value.rs"),
        start_line: 10,
        end_line: 12,
        body: "other(1);\nscore(2);".into(),
        calls: vec![
            CallFact {
                line: 11,
                name: "other".to_string(),
                text: "other(1);".to_string().into(),
            },
            CallFact {
                line: 12,
                name: "score".to_string(),
                text: "score(2);".to_string().into(),
            },
            CallFact {
                line: 13,
                name: "score".to_string(),
                text: "score;".to_string().into(),
            },
        ]
        .into(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    };

    assert!(owner_call_parameter_values(&[&test], "", false, &["amount".to_string()]).is_empty());
    assert!(owner_call_parameter_values(&[&test], "score", false, &[]).is_empty());

    let rows = owner_call_parameter_values(&[&test], "score", false, &["amount".to_string()]);

    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][0].value, "2");
}

#[test]
fn text_helpers_handle_braces_escapes_negative_numbers_and_dedup_contexts() {
    let owner = function("pub fn score(amount: i32) -> bool {\n    amount > 10\n}");
    let non_comparison_probe = probe(ProbeFamily::ReturnValue, "amount");
    assert!(
        observed_discriminator_values(
            &non_comparison_probe,
            Some(&owner),
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        )
        .is_empty()
    );
    assert!(
        observed_discriminator_values(
            &probe(ProbeFamily::Predicate, "amount > 10"),
            None,
            &[],
            None,
            &crate::analysis::rust_index::RustIndex::default(),
            false,
        )
        .is_empty()
    );
    assert_eq!(
        comparison_operands("if amount > 10 {"),
        Some(("amount".to_string(), "10".to_string()))
    );
    assert_eq!(comparison_operands("> 10"), None);
    assert_eq!(
        call_arguments(r#"score("a\",b", -12)"#, "score"),
        Some(vec![r#""a\",b""#.to_string(), "-12".to_string()])
    );
    assert_eq!(
        scalar_values(r#""a\"b" -12"#),
        vec!["\"a\\\"b\"".to_string(), "-12".to_string()]
    );
    // #4271: a fraction is part of the literal; a range or a method
    // call on an integer is not.
    assert_eq!(
        scalar_values("f(1.5, -0.25, 1_000.5)"),
        vec![
            "-0.25".to_string(),
            "1.5".to_string(),
            "1_000.5".to_string()
        ]
    );
    assert_eq!(
        scalar_values("f(99u32, 9.5f64, x1, 100_u8)"),
        vec!["100_".to_string(), "9.5".to_string(), "99".to_string()]
    );
    assert_eq!(
        scalar_values("f(0..5, 2.max(3), 1.2.3)"),
        vec![
            "0".to_string(),
            "1.2".to_string(),
            "2".to_string(),
            "3".to_string(),
            "5".to_string()
        ]
    );

    let mut facts = vec![
        value_fact(1, "score(1)", "1", ValueContext::FunctionArgument),
        value_fact(1, "score(1)", "1", ValueContext::AssertionArgument),
    ];

    sort_value_facts(&mut facts);

    assert_eq!(facts.len(), 2);
}

#[test]
fn scalar_values_read_a_float_exponent_as_no_exact_value() {
    // #6912: `1e5` was read as `1` and `1E-5f64` as `-5` and `1`, inputs the
    // test never passes. The exponent form yields no exact value.
    for spelled in [
        "score(1e5)",
        "score(1E-5f64)",
        "score(2.5e3)",
        "score(1e+5)",
        "score(1e5_f32)",
        "score(1_0e1_0)",
        "score(1.0e_5)",
        "score(1.0e-_5)",
    ] {
        assert!(scalar_values(spelled).is_empty(), "{spelled}");
    }
    // Another argument beside the exponent literal is still read.
    assert_eq!(scalar_values("f(1e5, 7)"), vec!["7".to_string()]);
    // Controls: no exponent keeps its reading, and an `e` that is part of
    // an identifier or not followed by a digit is not an exponent.
    assert_eq!(scalar_values("f(1.5)"), vec!["1.5".to_string()]);
    assert_eq!(scalar_values("f(1_000)"), vec!["1_000".to_string()]);
    assert_eq!(scalar_values("f(1.5f64)"), vec!["1.5".to_string()]);
    assert_eq!(scalar_values("f(2e)"), vec!["2".to_string()]);
    assert!(scalar_values("f(x1e5)").is_empty());
    assert_eq!(scalar_values("f(0xE5)"), vec!["0xE5".to_string()]);
}

#[test]
fn scalar_values_read_a_value_changing_cast_as_no_exact_value() {
    // #6912: `300 as u8` is 44, not 300.
    for spelled in [
        "score(300 as u8)",
        "score(-1 as u32)",
        "score(128 as i8)",
        "score(1.5 as u8)",
        "score(70_000 as u16)",
        "score(0x100 as u8)",
        "score(0b1_0000_0000 as u8)",
        "score(-0x81 as i8)",
        "score(1.5e0 as u8)",
        "score(300u16 as u8)",
        "score((300) as u8)",
        "score(300 as u16 as u8)",
        "score(300_u16 as u8)",
        "score(0x100u16 as u8)",
    ] {
        assert!(scalar_values(spelled).is_empty(), "{spelled}");
    }
    // Controls: a cast that keeps the value, a widening cast, a float
    // target and a non-cast `as`-prefixed word keep the reading.
    assert_eq!(scalar_values("score(255 as u8)"), vec!["255".to_string()]);
    assert_eq!(scalar_values("score(300 as u64)"), vec!["300".to_string()]);
    assert_eq!(scalar_values("score(-1 as i32)"), vec!["-1".to_string()]);
    assert_eq!(scalar_values("score(3 as f64)"), vec!["3".to_string()]);
    // A whole-valued float and an in-range radix literal convert unchanged.
    assert_eq!(scalar_values("score(1.0 as u8)"), vec!["1.0".to_string()]);
    assert_eq!(scalar_values("score(0.0 as i32)"), vec!["0.0".to_string()]);
    assert_eq!(scalar_values("score(0xFF as u8)"), vec!["0xFF".to_string()]);
    assert_eq!(
        scalar_values("score(0x100 as u16)"),
        vec!["0x100".to_string()]
    );
    assert_eq!(scalar_values("score(300 assert)"), vec!["300".to_string()]);
}

#[test]
fn scalar_values_read_a_radix_prefixed_integer_as_one_literal() {
    // #9164: `0xFF` was read as `0` (the leading digit), so `is_big(0x10)`
    // against a `0xFF` boundary compared equal and read as the boundary.
    assert_eq!(scalar_values("is_big(0xFF)"), vec!["0xFF".to_string()]);
    assert_eq!(scalar_values("f(0b1010)"), vec!["0b1010".to_string()]);
    assert_eq!(scalar_values("f(0o17)"), vec!["0o17".to_string()]);
    assert_eq!(scalar_values("f(-0x10)"), vec!["-0x10".to_string()]);
    assert_eq!(scalar_values("f(0xE000_u32)"), vec!["0xE000_".to_string()]);
    assert_eq!(
        scalar_values("f(0xE000, 0xD7FF)"),
        vec!["0xD7FF".to_string(), "0xE000".to_string()]
    );
    for spelled in ["f(0xFF)", "f(0b1010)", "f(0o17)", "f(-0x10)"] {
        assert!(
            !scalar_values(spelled).contains(&"0".to_string()),
            "{spelled} must not read as the value 0"
        );
    }
    // Two different hex inputs stay different values.
    assert_ne!(scalar_values("f(0x10)"), scalar_values("f(0xFF)"));
    assert_eq!(literal_operand_value("0xFF"), Some("0xFF".to_string()));
}

#[test]
fn scalar_values_leave_non_radix_zero_prefixed_text_alone() {
    // Negative controls: a plain zero, a range, a float and an
    // identifier that merely contains `0b`/`0x` keep their old reading.
    assert_eq!(scalar_values("f(0)"), vec!["0".to_string()]);
    assert_eq!(scalar_values("f(0.5)"), vec!["0.5".to_string()]);
    assert!(scalar_values("f(x0b1, y0x1F)").is_empty());
    assert_eq!(
        scalar_values("f(0..5)"),
        vec!["0".to_string(), "5".to_string()]
    );
    // A radix marker with no digits after it is not a radix literal.
    assert_eq!(scalar_values("f(0x)"), vec!["0".to_string()]);
}

#[test]
fn scalar_values_radix_literal_spellings_never_collapse_to_zero() {
    // #9164 adversarial spellings: suffixes, separators, case, sign.
    let cases = [
        ("f(0xFFu8)", "0xFF"),
        ("f(0b1010_1010)", "0b1010_1010"),
        ("f(0o77)", "0o77"),
        ("f(0XFF)", "0XFF"),
        ("f(0B101)", "0B101"),
        ("f(0O17)", "0O17"),
        ("f(0xdead_beef)", "0xdead_beef"),
        ("f(-0b11)", "-0b11"),
        ("f(0b1010u8)", "0b1010"),
    ];
    for (text, expected) in cases {
        assert_eq!(scalar_values(text), vec![expected.to_string()], "{text}");
    }
    // The suffix digits are not a separate value that could read as a boundary.
    assert!(!scalar_values("f(0xFFu8)").contains(&"8".to_string()));
    // Distinct spellings stay distinct.
    assert_ne!(scalar_values("f(0b1010)"), scalar_values("f(0b1011)"));
    // Decimal and float reading is unchanged; an exponent literal yields no
    // exact value (#6912, it was read as its mantissa digits).
    assert_eq!(scalar_values("f(100)"), vec!["100".to_string()]);
    assert_eq!(scalar_values("f(1_000)"), vec!["1_000".to_string()]);
    assert_eq!(scalar_values("f(-5)"), vec!["-5".to_string()]);
    assert_eq!(scalar_values("f(0.5f32)"), vec!["0.5".to_string()]);
    assert!(scalar_values("f(1e5)").is_empty());
    assert_eq!(scalar_values("f(99u32)"), vec!["99".to_string()]);
    assert!(scalar_values("f(a0, b1x, c0o7)").is_empty());
    // Non-radix letter after a zero is not a radix literal.
    assert_eq!(scalar_values("f(0xg)"), vec!["0".to_string()]);
    assert_eq!(scalar_values("f(0b2)"), vec!["0".to_string()]);
    assert_eq!(scalar_values("f(0o8)"), vec!["0".to_string()]);
}

fn probe(family: ProbeFamily, expression: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:src/lib.rs:2:score".to_string()),
        location: SourceLocation::new("src/lib.rs", 2, 5),
        owner: None,
        family,
        delta: DeltaKind::Control,
        before: None,
        after: Some(expression.to_string()),
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

/// #10304: only a bare `left == literal` line on both sides of the edit
/// names the constant the edit replaced.
#[test]
fn replaced_equality_constant_needs_a_bare_literal_swap() {
    let replaced = |before: &str, after: &str| {
        let mut p = probe(ProbeFamily::Predicate, after);
        p.before = Some(before.to_string());
        replaced_literal_swap(&p).map(|c| c.text)
    };
    assert_eq!(
        replaced("if label == \"alpha\" {", "if label == \"beta\" {"),
        Some("\"alpha\"".to_string())
    );
    assert_eq!(
        replaced("if n == 5 {", "if n == 6 {"),
        Some("5".to_string())
    );
    assert_eq!(
        replaced("if label != \"alpha\" {", "if label != \"beta\" {"),
        Some("\"alpha\"".to_string())
    );
    // The same value spelled twice is no swap.
    assert_eq!(replaced("if n == 5 {", "if n == 05 {"), None);
    assert_eq!(
        replaced("if n == 5 {", "if n == 5_0 {"),
        Some("5".to_string())
    );
    assert!(same_literal_value("\"a\"", "a"));
    assert!(!same_literal_value("\"a_b\"", "\"ab\""));
    // A compound predicate, a changed operand or operator, a named or
    // computed constant, an unchanged literal and a missing `before`
    // all keep the missing equality.
    for (before, after) in [
        ("label == \"alpha\" && on", "label == \"beta\" && on"),
        ("a == \"x\"", "b == \"x\""),
        ("a == \"x\"", "a != \"y\""),
        ("n == LIMIT", "n == OTHER"),
        ("n == 5", "n == 5 + 1"),
        ("a == \"x\"", "a == \"x\""),
        ("n >= 5", "n >= 6"),
        ("a == \"x == y\"", "a == \"x == z\" || b"),
    ] {
        assert_eq!(replaced(before, after), None, "{before} -> {after}");
    }
    let mut no_before = probe(ProbeFamily::Predicate, "n == 6");
    no_before.before = None;
    assert!(replaced_literal_swap(&no_before).is_none());
}

/// #10856: an earlier branch, loop or early exit can take a row away from
/// the changed predicate.
#[test]
fn a_row_is_only_credited_when_nothing_decides_before_the_changed_line() {
    let first = |src: &str, line: usize| changed_line_is_first_decision(1, src, line, false);
    let plain = "fn f(n: u32) -> u32 {\n    let m = n + 1;\n    if m == 5 {\n        1\n    } else {\n        0\n    }\n}\n";
    assert!(first(plain, 3));
    let chain = "fn f(n: u32) -> u32 {\n    if n >= 3 {\n        7\n    } else if n == 5 {\n        1\n    } else {\n        0\n    }\n}\n";
    assert!(!first(chain, 4));
    let early = "fn f(n: u32) -> u32 {\n    if n > 3 {\n        return 9;\n    }\n    if n == 5 {\n        1\n    } else {\n        0\n    }\n}\n";
    assert!(!first(early, 5));
    let tried = "fn f(n: &str) -> Option<u32> {\n    let k = n.parse::<u32>().ok()?;\n    if k == 5 {\n        Some(1)\n    } else {\n        None\n    }\n}\n";
    assert!(!first(tried, 3));
    let looped = "fn f(n: u32) -> u32 {\n    for i in 0..n {\n        if i == 5 {\n            return 1;\n        }\n    }\n    0\n}\n";
    assert!(!first(looped, 3));
    // A keyword inside a string or comment is not control flow.
    let quoted = "fn f(n: u32) -> u32 {\n    let s = \"if x { return }\"; // else\n    if n == 5 {\n        1\n    } else {\n        0\n    }\n}\n";
    assert!(first(quoted, 3));
    assert!(!first("", 3));
    // Whole words only: `elsewhere` and `format` are not control flow.
    let words = "fn f(n: u32) -> u32 {\n    let elsewhere = format!(\"{n}\");\n    if n == 5 {\n        1\n    } else {\n        0\n    }\n}\n";
    assert!(first(words, 3));
}

/// #10856: on a match arm only the enclosing `match` is not a diversion.
#[test]
fn a_match_arm_is_diverted_by_an_earlier_arm_or_statement() {
    let arm = |src: &str, line: usize| changed_line_is_first_decision(1, src, line, true);
    let first_arm = "fn f(n: u32) -> u32 {\n    match n {\n        x if x == 5 => 1,\n        _ => 0,\n    }\n}\n";
    assert!(arm(first_arm, 3));
    let later_arm = "fn f(n: u32) -> u32 {\n    match n {\n        x if x > 3 => 9,\n        x if x == 5 => 1,\n        _ => 0,\n    }\n}\n";
    assert!(!arm(later_arm, 4));
    let after_return = "fn f(n: u32) -> u32 {\n    if n > 3 {\n        return 9;\n    }\n    match n {\n        x if x == 5 => 1,\n        _ => 0,\n    }\n}\n";
    assert!(!arm(after_return, 6));
}

/// #9116: an explicit `return` normalises only to a top-level comparison.
#[test]
fn explicit_return_normalises_only_a_top_level_comparison() {
    let view = |before: &str, after: &str| {
        let mut p = probe(ProbeFamily::ReturnValue, after);
        p.before = Some(before.to_string());
        returned_comparison_view(&p).map(|v| (v.expression, v.before))
    };
    assert_eq!(
        view("return x > 100", "return x > 101;"),
        Some(("x > 101".to_string(), Some("x > 100".to_string())))
    );
    assert_eq!(
        view("x > 100", "x > 101").map(|v| v.0),
        Some("x > 101".to_string())
    );
    assert_eq!(view("return f(x > 100)", "return f(x > 101)"), None);
    assert_eq!(view("return v[x > 1]", "return v[x > 2]"), None);
    assert_eq!(
        view("return x.parse::<i32>() > 5", "return x.parse::<i32>() > 6"),
        None
    );
    assert_eq!(view("return x > 1 && y", "return x > 2 && y"), None);
    assert_eq!(view("return x == 100", "return x > 101"), None);
    // Implicit tails need the same top-level operator: a turbofish
    // arithmetic rewrite (`sum::<u64>() + 50` -> `.. + 25 * 2`) or a
    // nested comparison is not a returned bare comparison.
    assert_eq!(
        view(
            "lines.iter().map(|l| l.cents).sum::<u64>() + 50",
            "lines.iter().map(|l| l.cents).sum::<u64>() + 25 * 2"
        ),
        None
    );
    assert_eq!(view("f(x > 100)", "f(x > 101)"), None);
    assert_eq!(view("v[x > 1]", "v[x > 2]"), None);
    assert_eq!(view("x.parse::<i32>() > 5", "x.parse::<i32>() > 6"), None);
    // #16114: a macro's `!` is no `!=`, so a `<` inside its string literal
    // never makes `write!(..)` a returned comparison.
    assert_eq!(
        view(
            r#"write!(f, "{:{<3}C", self.0)"#,
            r#"write!(f, "{:{<3}F", self.0)"#
        ),
        None
    );
    assert_eq!(
        view("x != 100", "x != 101").map(|v| v.0),
        Some("x != 101".to_string())
    );
}

/// #9145 keyword boundary: `return` is stripped before any whitespace, never
/// inside an identifier.
#[test]
fn explicit_return_keyword_needs_a_whitespace_boundary() {
    let strip = |text: &str| strip_explicit_return(text);
    assert_eq!(strip("return x > 1;"), ("x > 1".to_string(), true));
    assert_eq!(strip("return\tx > 1;"), ("x > 1".to_string(), true));
    assert_eq!(strip("return\nx > 1;"), ("x > 1".to_string(), true));
    for identifier in ["returnx > 1", "return_x > 1", "returned > 1", "return"] {
        assert_eq!(strip(identifier), (identifier.to_string(), false));
    }
    let view = |before: &str, after: &str| {
        let mut p = probe(ProbeFamily::ReturnValue, after);
        p.before = Some(before.to_string());
        returned_comparison_view(&p).map(|v| v.expression)
    };
    assert_eq!(
        view("return\tx > 100", "return\tx > 101;"),
        Some("x > 101".to_string())
    );
    assert_eq!(
        view("returned > 100", "returned > 101"),
        Some("returned > 101".to_string())
    );
}

/// #9145 literals: brackets and operators inside string or char literals do
/// not change depth or count as the comparison; lifetimes are not literals.
#[test]
fn top_level_comparison_skips_string_and_char_literals() {
    assert!(is_top_level_comparison(r#"s == ")""#));
    assert!(is_top_level_comparison(r#"s == "(""#));
    assert!(is_top_level_comparison(r#"s == "a\"(" "#.trim()));
    assert!(is_top_level_comparison("c == ')'"));
    assert!(is_top_level_comparison("c == '('"));
    assert!(is_top_level_comparison("c == '\\''"));
    assert!(is_top_level_comparison("c == '\\n'"));
    // Operators inside a literal are not the comparison.
    assert!(!is_top_level_comparison(r#""a<b""#));
    assert!(!is_top_level_comparison(r#"f("x", y > 1)"#));
    // A bracket in a literal does not hide a real nested comparison.
    assert!(!is_top_level_comparison(r#"f(")", a > 1)"#));
    // Unterminated strings and raw strings fail closed.
    assert!(!is_top_level_comparison(r#"s == "abc"#));
    assert!(!is_top_level_comparison(r##"s == r#"a"#"##));
    // Lifetimes keep the plain scan.
    assert!(is_top_level_comparison("p(&'a x) > 1"));
    assert!(!is_top_level_comparison("f(&'a str, a > 1)"));
}

#[test]
fn top_level_comparison_declines_arm_and_closure_expressions() {
    for expression in [
        "None => 601,",
        "|n| n > 101",
        "move |n| n > 101",
        "async |n| n > 101",
        "async move |n| n > 101",
        "move/* comment */|n| n > 101",
        "async|n| n > 101",
    ] {
        assert!(!is_top_level_comparison(expression), "{expression}");
    }
    for expression in [
        "x >= 101",
        "x == 101",
        "x != 101",
        "(a | b) > 101",
        r#"s == "=>""#,
    ] {
        assert!(is_top_level_comparison(expression), "{expression}");
    }
}

/// RIPR-SPEC-0228 keyed reads: argument `i` of a method call is call
/// parameter `i`, receiver excluded.
#[test]
fn call_parameter_names_follow_argument_positions() {
    let names = |signature: &str| call_parameter_names(&function(signature));
    assert_eq!(
        names("pub fn ship(&mut self, sku: &str, qty: u32) -> u32 { 0 }"),
        ["sku", "qty"]
    );
    assert_eq!(names("fn f(self: Box<Self>, mut a: u8) {}"), ["a"]);
    assert_eq!(names("fn f(mut self, a: u8) {}"), ["a"]);
    assert_eq!(names("fn f<F: Fn(u8)>(f: F, b: u8) {}"), ["f", "b"]);
    // A pattern binding two names or none keeps its position, unnamed.
    assert_eq!(
        names("fn f((a, b): (u8, u8), _: u8, c: u8) {}"),
        ["", "", "c"]
    );
    assert_eq!(names("fn f(a: HashMap<String, u8>, c: u8) {}"), ["a", "c"]);
}

fn function(body: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId("src/lib.rs::score".to_string()),
        name: "score".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 3,
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

/// #8389: every observed equality fact (the boundary witnesses) names the
/// test file its call was read from, so human evidence can point at it.
fn assert_equality_facts_name_file(activation: &ActivationEvidence, file: &str) {
    let files = activation
        .observed_values
        .iter()
        .filter(|fact| fact.value.contains(" == "))
        .map(|fact| fact.file.clone())
        .collect::<Vec<_>>();
    assert!(
        !files.is_empty()
            && files
                .iter()
                .all(|found| found.as_deref() == Some(std::path::Path::new(file))),
        "{file}: {files:?}"
    );
}

fn scanner_left(value: &str) -> ExactOperand {
    ExactOperand {
        value: value.to_string(),
        provenance: format!("scan = {value} via helper return of `scan` over bound inputs (1 hop)"),
    }
}

// RIPR-SPEC-0163 example 2 (#10108): the variant operand reads as the
// quoted token the scanner returns, and only beside such a token.
#[test]
fn scanner_state_path_operand_reads_a_variant_beside_a_path_state() {
    let lefts = [scanner_left("\"Scan::Word\"")];
    let operand = scanner_state_path_operand(" Scan::Word ", &lefts);
    assert_eq!(
        operand.map(|operand| operand.value),
        Some("\"Scan::Word\"".to_string())
    );
    // A prefixed spelling can never equal the scanner's token.
    assert!(scanner_state_path_operand("crate::Scan::Word", &lefts).is_none());
}

#[test]
fn scanner_state_path_operand_stays_unresolved_without_a_path_state_left() {
    // No left, an integer, a plain string state and an unquoted path
    // are not scanner path states: the operand keeps its old reading.
    for left in ["", "7", "\"word\"", "Scan::Word", "\"error: a::b\""] {
        let lefts = if left.is_empty() {
            Vec::new()
        } else {
            vec![scanner_left(left)]
        };
        assert!(
            scanner_state_path_operand("Scan::Word", &lefts).is_none(),
            "left {left:?}"
        );
    }
}

#[test]
fn scanner_state_path_operand_needs_a_helper_returned_left() {
    // #10308: a quoted call argument or literal that looks like a path is
    // not a scanner state, whatever the right operand spells.
    for provenance in [
        "exact input input = \"Scan::Word\"",
        "state = \"Scan::Word\" (exact literal)",
    ] {
        let lefts = [ExactOperand {
            value: "\"Scan::Word\"".to_string(),
            provenance: provenance.to_string(),
        }];
        assert!(
            scanner_state_path_operand("Scan::Word", &lefts).is_none(),
            "{provenance}"
        );
    }
}

#[test]
fn scanner_state_path_operand_refuses_constants_and_non_paths() {
    let lefts = [scanner_left("\"Scan::Word\"")];
    for operand in [
        "Word",
        "u64::MAX",
        "limits::MAX",
        "Scan::Word()",
        "a + Scan::Word",
        "Scan::",
    ] {
        assert!(
            scanner_state_path_operand(operand, &lefts).is_none(),
            "operand {operand:?}"
        );
    }
}

fn test_with_call(name: &str, call: &str) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: PathBuf::from("tests/score.rs"),
        start_line: 10,
        end_line: 12,
        body: call.into(),
        calls: vec![CallFact {
            name: "score".to_string(),
            line: 11,
            text: call.to_string().into(),
        }]
        .into(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

fn test_with_assertion(name: &str, assertion: &str, kind: OracleKind) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: PathBuf::from("tests/score.rs"),
        start_line: 10,
        end_line: 12,
        body: assertion.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: vec![oracle_fact(assertion, kind)],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

/// #14407: reveal's short-field credit needs an owner whose only touch of
/// the field is the changed write.
#[test]
fn only_a_single_plain_field_write_admits_the_owner() {
    for kept in [
        "pub fn reset(&mut self) {\n    self.n = 1;\n}",
        "pub fn reset(&mut self) {\n    self.m = 0;\n    self.n += 2;\n}",
    ] {
        assert!(owner_writes_field_only_at_probe(kept, "n"), "{kept}");
    }
    for refused in [
        "pub fn reset(&mut self) {\n    self.n = 1 + 0;\n    self.n = 1;\n}",
        "pub fn reset(&mut self) {\n    self.n = self.n + 1;\n}",
        "pub fn reset(&mut self) {\n    self.seed();\n    self.n = 1;\n}",
        "pub fn reset(&mut self) {\n    let s = &mut *self;\n    s.n = 1;\n    self.n = 1;\n}",
        "pub fn reset(&mut self) {\n    Self::seed(self);\n    self.n = 1;\n}",
        "pub fn reset(&mut self) {\n    self.m = 0;\n}",
        "pub fn reset(&mut self) {\n    self.r#n = 1;\n    self.n = 1;\n}",
    ] {
        assert!(!owner_writes_field_only_at_probe(refused, "n"), "{refused}");
    }
    assert!(!owner_writes_field_only_at_probe(
        "pub fn reset(&mut self) {\n    self.inner.n = 1;\n}",
        "inner.n"
    ));
}

/// #14407: only one plain `self.<field> = <value>;` names the value the
/// owner writes; a compound write or a second write names none.
#[test]
fn only_a_single_plain_literal_write_names_the_written_value() {
    assert_eq!(
        owner_plain_written_value("pub fn reset(&mut self) {\n    self.n = 1;\n}", "n").as_deref(),
        Some("1")
    );
    assert_eq!(
        owner_plain_written_value(
            "pub fn reset(&mut self) {\n    self.name = \"a; b\";\n}",
            "name"
        )
        .as_deref(),
        Some("\"a; b\"")
    );
    for none in [
        "pub fn reset(&mut self) {\n    self.n += 1;\n}",
        "pub fn reset(&mut self) {\n    self.n = 1;\n    self.n = 2;\n}",
        "pub fn reset(&mut self) {\n    self.nn = 1;\n}",
        "pub fn reset(&mut self) {\n    if self.n == 1 {}\n}",
    ] {
        assert_eq!(owner_plain_written_value(none, "n"), None, "{none}");
    }
}

/// #14407: reveal's short-field credit needs a receiver built by one
/// visible struct literal.
#[test]
fn only_a_struct_literal_receiver_has_a_visible_seed() {
    let visible = |lines: &[&str]| {
        let body = lines.join("\n");
        let assertion = lines.last().copied().unwrap_or_default().trim();
        let test = TestSummary {
            start_line: 10,
            end_line: 10 + lines.len(),
            body: body.as_str().into(),
            ..test_with_assertion("reference", assertion, OracleKind::ExactValue)
        };
        let fact = OracleFact {
            line: 10 + lines.len() - 1,
            ..oracle_fact(assertion, OracleKind::ExactValue)
        };
        assigned_field_seed_is_visible(&test, "reset", "n", Some("1"), &fact)
    };
    for kept in [
        &[
            "let mut c = probe::Counter { n: 5 };",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ][..],
        &[
            "let mut c = Counter { n: 5 };",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        &[
            "let mut c = Counter { n: 0u32, m: 7 };",
            "c.reset();",
            "c.reset();",
            "assert_eq!(1, c.n);",
        ],
    ] {
        assert!(visible(kept), "{kept:?}");
    }
    for refused in [
        &[
            "let mut c = probe::Counter::new();",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ][..],
        &[
            "let mut c = Counter::default();",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        &["let mut c = make();", "c.reset();", "assert_eq!(c.n, 1);"],
        &[
            "let mut c = Counter { n: 5 }.clone();",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        &["c.reset();", "assert_eq!(c.n, 1);"],
        &[
            "let mut c = Counter::new();",
            "let mut c = Counter { n: 5 };",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        // A seed equal to the expected value by value, not by spelling,
        // or an expected operand that is not a plain literal.
        &[
            "let mut c = Counter { n: ONE };",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        &[
            "let mut c = Counter { n: 0 + 1 };",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        &[
            "let mut c = Counter { n: 1u32 };",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        &[
            "let expected = 1;",
            "let mut c = Counter { n: 5 };",
            "c.reset();",
            "assert_eq!(c.n, expected);",
        ],
        &[
            "let mut c = Counter { n: 5 };",
            "let d = Counter { n: 1 };",
            "c.reset();",
            "assert_eq!(c.n, d.n);",
        ],
        // Float literals compare as `f64` (#14407 F6).
        &[
            "let mut c = Counter { n: 0.1 };",
            "c.reset();",
            "assert_eq!(c.n, 0.10000000149011612);",
        ],
        &[
            "let mut c = Counter { n: 5 };",
            "c.reset();",
            "assert_eq!(c.n, 1f32);",
        ],
        &[
            "let mut c = Counter { n: 5, ..Default::default() };",
            "let mut c2 = Counter { ..c };",
            "c2.reset();",
            "assert_eq!(c2.n, 1);",
        ],
        // Any other pre-call use of the binding may seed the field.
        &[
            "let mut c = Counter { n: 5 };",
            "c.set_n(1);",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        &[
            "let mut c = Counter { n: 5 };",
            "c = Counter { n: 1 };",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        &[
            "let mut c = Counter { n: 5 };",
            "let r = &mut c;",
            "r.n = 1;",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        &[
            "let mut c = Counter { n: 5 };",
            "std::mem::replace(&mut c.n, 1);",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        &[
            "let mut c = Counter { n: 5 };",
            "c . n = 1;",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        &[
            "let mut c = Counter { n: 5 };",
            "if flag { c.reset().set_n(1); }",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
    ] {
        assert!(!visible(refused), "{refused:?}");
    }
}

/// #14407: a field the test seeded with the expected value before the
/// owner call cannot tell a deleted or changed write from a kept one.
#[test]
fn a_read_restating_the_seeded_field_value_is_refused() {
    // The body's first line is file line 10; the assertion is on the
    // last line, line 10 + (lines - 1).
    let restates = |lines: &[&str]| {
        let body = lines.join("\n");
        let assertion = lines.last().copied().unwrap_or_default().trim();
        let test = TestSummary {
            start_line: 10,
            end_line: 10 + lines.len(),
            body: body.as_str().into(),
            ..test_with_assertion("reference", assertion, OracleKind::ExactValue)
        };
        let fact = OracleFact {
            line: 10 + lines.len() - 1,
            ..oracle_fact(assertion, OracleKind::ExactValue)
        };
        assertion_restates_seeded_field(&test, "n", &fact)
    };
    // A different seed, or a constructor this scan does not read, keeps
    // the credit.
    for kept in [
        &[
            "let mut c = probe::Counter { n: 5 };",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ][..],
        &[
            "let mut c = Counter { m: 1, n: 5 };",
            "c.reset();",
            "assert_eq!(1, c.n);",
        ],
        &[
            "let mut c = Counter::new();",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        &[
            "let mut c = Counter { n: 5 };",
            "c.n = 7;",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
    ] {
        assert!(!restates(kept), "{kept:?}");
    }
    for refused in [
        // The literal seeds the expected value, under any spelling.
        &[
            "let mut c = probe::Counter { n: 1 };",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ][..],
        &[
            "let mut c = Counter { n: 1u32 };",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        &[
            "let mut c = Counter { m: 0, n : 1 };",
            "c.reset();",
            "assert_eq!(1, c.n);",
        ],
        // Shorthand and a functional update hide the seeded value.
        &[
            "let n = 1;",
            "let mut c = Counter { n };",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        &[
            "let mut c = Counter { ..base };",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
        // A plain assignment seeds it before the call.
        &[
            "let mut c = Counter { n: 5 };",
            "c.n = 1;",
            "c.reset();",
            "assert_eq!(c.n, 1);",
        ],
    ] {
        assert!(restates(refused), "{refused:?}");
    }
}

fn oracle_fact(assertion: &str, kind: OracleKind) -> OracleFact {
    OracleFact {
        kind,
        strength: OracleStrength::Strong,
        line: 11,
        text: assertion.to_string(),
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    }
}

fn value_fact(line: usize, text: &str, value: &str, context: ValueContext) -> ValueFact {
    ValueFact {
        file: None,
        line,
        text: text.to_string(),
        value: value.to_string(),
        context,
    }
}

fn boundary_input(
    owner: &FunctionSummary,
    probe: &Probe,
    tests: &[&TestSummary],
) -> ActivationWithBoundaryInput {
    activation_and_boundary_input(
        probe,
        Some(owner),
        tests,
        &[],
        None,
        &crate::analysis::rust_index::RustIndex::default(),
        false,
        None,
    )
}

fn test_with_body_calls(body: &str, calls: &[(usize, &str)]) -> TestSummary {
    TestSummary {
        name: "boundary_inputs".to_string(),
        file: PathBuf::from("tests/score.rs"),
        start_line: 10,
        end_line: 10 + body.lines().count(),
        body: body.to_string().into(),
        calls: calls
            .iter()
            .map(|(line, text)| CallFact {
                name: "score".to_string(),
                line: *line,
                text: (*text).to_string().into(),
            })
            .collect(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

#[test]
fn a_constant_row_table_feeds_one_input_row_per_table_row() {
    let body = "fn table() {\n    let cases = [(4_999, false), (5_000, true)];\n    for (cents, want) in cases {\n        assert_eq!(score(cents, 7), want);\n    }\n}";
    let test = test_with_body_calls(body, &[(13, "score(cents, 7)")]);
    assert_eq!(
        owner_argument_values(&test, "cents"),
        vec!["4_999".to_string(), "5_000".to_string()]
    );
    let rows = owner_call_parameter_values(
        &[&test],
        "score",
        false,
        &["amount".to_string(), "rate".to_string()],
    );
    let cells = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| format!("{} = {}", cell.parameter, cell.value))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        cells,
        vec![
            vec!["amount = 4_999".to_string(), "rate = 7".to_string()],
            vec!["amount = 5_000".to_string(), "rate = 7".to_string()],
        ]
    );
    // A row cell ripr cannot read as one scalar drops the whole column:
    // a partial column would hide the rows it cannot see.
    for unreadable in [
        "fn table() {\n    for (cents, want) in [(5_000, true), (\"x\", false)] {\n        assert_eq!(score(cents, 7), want);\n    }\n}",
        "fn table() {\n    for (cents, want) in [(5_000, true), (Some(1), false)] {\n        assert_eq!(score(cents, 7), want);\n    }\n}",
        // Not a table the loop is known to iterate.
        "fn table() {\n    for (cents, want) in rows() {\n        assert_eq!(score(cents, 7), want);\n    }\n}",
        // A second binding of the name.
        "fn table() {\n    for (cents, want) in [(5_000, true)] {\n        for cents in [1] {\n            assert_eq!(score(cents, 7), want);\n        }\n    }\n}",
        // A row of another arity.
        "fn table() {\n    for (cents, want) in [(5_000, true), (1, false, 2)] {\n        assert_eq!(score(cents, 7), want);\n    }\n}",
        // A jump before the call: some rows never reach it.
        "fn table() {\n    for (cents, want) in [(4_999, false), (5_000, true)] {\n        if want {\n            break;\n        }\n        assert_eq!(score(cents, 7), want);\n    }\n}",
        // A row-dependent branch skips the assertion for some rows.
        "fn table() {\n    for (cents, want) in [(4_999, None), (5_000, Some(true))] {\n        if let Some(want) = want {\n            assert_eq!(score(cents, 7), want);\n        }\n    }\n}",
        "fn table() {\n    for (cents, want) in [(4_999, false), (5_000, true)] {\n        match cents {\n            5_000 => assert_eq!(score(cents, 7), want),\n            _ => {}\n        }\n    }\n}",
        // A short-circuit skips the call for some rows.
        "fn table() {\n    for cents in [4_999, 5_000] {\n        let _ = cents != 5_000 && score(cents, 7);\n    }\n}",
        // A closure inside the macro rebinds the name the parser cannot see.
        "fn table() {\n    for (cents, want) in [(4_999, false), (5_000, true)] {\n        assert_eq!([1].map(|cents| score(cents, 7)), [want]);\n    }\n}",
    ] {
        let test = test_with_body_calls(unreadable, &[(12, "score(cents, 7)")]);
        assert!(
            owner_argument_values(&test, "cents").is_empty(),
            "{unreadable}"
        );
    }
    // #23002: a part of the row, and only the rows that run before a jump
    // after the call.
    for (readable, value) in [
        (
            "fn table() {\n    for ((cents, _), want) in [((5_000, 1), true)] {\n        assert_eq!(score(cents, 7), want);\n    }\n}",
            "5_000",
        ),
        (
            "fn table() {\n    for (cents, want) in [(4_999, false), (5_000, true)] {\n        assert_eq!(score(cents, 7), want);\n        break;\n    }\n}",
            "4_999",
        ),
        (
            "fn table() {\n    for (cents, want) in [(4_999, false), (5_000, true)] {\n        assert_eq!(score(cents, 7), want);\n        return;\n    }\n}",
            "4_999",
        ),
    ] {
        let test = test_with_body_calls(readable, &[(12, "score(cents, 7)")]);
        assert_eq!(
            owner_argument_values(&test, "cents"),
            vec![value.to_string()],
            "{readable}"
        );
    }
    // An rstest column drops the cases it cannot read, so its values no
    // longer line up with rows: `LOW` leaves `amount` one value, which
    // must not be spread into a `(100, 100)` row no case runs.
    let mut cases = test_with_body_calls(
        "fn t(#[case] amount: u32, #[case] limit: u32, #[case] want: bool) {\n    assert_eq!(score(amount, limit), want);\n}",
        &[(11, "score(amount, limit)")],
    );
    cases.attrs = vec![
        "#[rstest]".to_string(),
        "#[case(100, 7, true)]".to_string(),
        "#[case(LOW, 100, false)]".to_string(),
    ]
    .into();
    assert_eq!(owner_argument_values(&cases, "amount"), vec!["100"]);
    assert_eq!(owner_argument_values(&cases, "limit"), vec!["7", "100"]);
    let rows = owner_call_parameter_values(
        &[&cases],
        "score",
        false,
        &["amount".to_string(), "rate".to_string()],
    );
    assert_eq!(rows.len(), 1);
    assert!(
        rows[0]
            .iter()
            .all(|cell| cell.value != "100" || cell.parameter == "amount"),
        "{rows:?}"
    );
    let whole = "fn table() {\n    for cents in [4_999, 5_000] {\n        assert!(score(cents, 7) > 0);\n    }\n}";
    let test = test_with_body_calls(whole, &[(12, "score(cents, 7)")]);
    assert_eq!(
        owner_argument_values(&test, "cents"),
        vec!["4_999".to_string(), "5_000".to_string()]
    );
}

#[test]
fn rstest_case_rows_cross_constant_table_rows_for_owner_call_inputs() {
    // #7127: each `#[case]` run executes every constant-row loop row, so
    // activation must pair every case value with every table value.
    let body = "fn t(#[case] left: u32) {\n    for right in [99, 100] {\n        assert_eq!(eq(left, right), left == right);\n    }\n}";
    let mut test = test_with_body_calls(body, &[(13, "eq(left, right)")]);
    test.calls[0].name = "eq".into();
    test.attrs = vec![
        "#[rstest]".to_string(),
        "#[case(100)]".to_string(),
        "#[case(99)]".to_string(),
    ]
    .into();
    let rows = owner_call_parameter_values(
        &[&test],
        "eq",
        false,
        &["left".to_string(), "right".to_string()],
    );
    let pairs = rows
        .iter()
        .map(|row| {
            (
                row.iter()
                    .find(|cell| cell.parameter == "left")
                    .map(|cell| cell.value.as_str())
                    .unwrap_or(""),
                row.iter()
                    .find(|cell| cell.parameter == "right")
                    .map(|cell| cell.value.as_str())
                    .unwrap_or(""),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(pairs.len(), 4);
    assert!(pairs.contains(&("100", "99")));
    assert!(pairs.contains(&("100", "100")));
    assert!(pairs.contains(&("99", "99")));
    assert!(pairs.contains(&("99", "100")));
}

/// An rstest test calling `eq(left, right)` with `cases` `#[case]` rows
/// and a `for right in [..]` table of `table` rows.
fn case_by_table_rows(cases: usize, table: usize) -> Vec<Vec<ParameterValue>> {
    let table_cells = (0..table)
        .map(|row| row.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let body = format!(
        "fn t(#[case] left: u32) {{\n    for right in [{table_cells}] {{\n        assert_eq!(eq(left, right), left == right);\n    }}\n}}"
    );
    let mut test = test_with_body_calls(&body, &[(13, "eq(left, right)")]);
    test.calls[0].name = "eq".into();
    let mut attrs = vec!["#[rstest]".to_string()];
    attrs.extend((0..cases).map(|case| format!("#[case({})]", 1000 + case)));
    test.attrs = attrs.into();
    owner_call_parameter_values(
        &[&test],
        "eq",
        false,
        &["left".to_string(), "right".to_string()],
    )
}

#[test]
fn rstest_case_by_table_expansion_past_its_budget_contributes_no_rows() {
    // #18002: 64 x 64 = 4096 rows is the whole budget and expands in full;
    // 65 x 64 = 4160 is past it, so the call contributes no rows at all
    // rather than a truncated subset that could misstate which inputs ran.
    // 65 x 63 = 4095 still expands, so 65 cases alone are readable and the
    // empty result comes from the budget. The classifier then keeps the
    // boundary unresolved (owner_pin_execution case_table_budget).
    let at_budget = case_by_table_rows(64, 64);
    assert_eq!(at_budget.len(), 4096);
    assert!(at_budget.iter().any(|row| {
        row.iter()
            .any(|cell| cell.parameter == "left" && cell.value == "1063")
            && row
                .iter()
                .any(|cell| cell.parameter == "right" && cell.value == "63")
    }));
    assert_eq!(case_by_table_rows(65, 63).len(), 4095);
    assert!(case_by_table_rows(65, 64).is_empty());
    assert!(!case_table_product_within_budget(usize::MAX, 2));
}

#[test]
fn rstest_case_columns_stay_correlated_without_inventing_cross_pairs() {
    // #7127 negative control: columns of one `#[case(a, b, c)]` row zip
    // together; ripr must not invent `(1, 1)` or `(2, 2)`.
    let body = "fn correlated_cases(\n    #[case] left: u32,\n    #[case] right: u32,\n    #[case] expected: bool,\n) {\n    assert_eq!(less(left, right), expected);\n}";
    let mut test = test_with_body_calls(body, &[(15, "less(left, right)")]);
    test.calls[0].name = "less".into();
    test.attrs = vec![
        "#[rstest]".to_string(),
        "#[case(1, 2, true)]".to_string(),
        "#[case(2, 1, false)]".to_string(),
    ]
    .into();
    let rows = owner_call_parameter_values(
        &[&test],
        "less",
        false,
        &["left".to_string(), "right".to_string()],
    );
    let pairs = rows
        .iter()
        .map(|row| {
            (
                row.iter()
                    .find(|cell| cell.parameter == "left")
                    .map(|cell| cell.value.as_str())
                    .unwrap_or(""),
                row.iter()
                    .find(|cell| cell.parameter == "right")
                    .map(|cell| cell.value.as_str())
                    .unwrap_or(""),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(pairs, vec![("1", "2"), ("2", "1")]);
}

#[test]
fn rstest_case_zip_uses_original_row_index_not_compressed_columns() {
    // When one case cell is unreadable, do not zip surviving literals from
    // different original case rows (#7127 / Devin review).
    let body = "fn t(#[case] left: u32, #[case] right: u32) {\n    assert_eq!(eq(left, right), left == right);\n}";
    let mut test = test_with_body_calls(body, &[(13, "eq(left, right)")]);
    test.calls[0].name = "eq".into();
    test.attrs = vec![
        "#[rstest]".to_string(),
        "#[case(1, 2)]".to_string(),
        "#[case(UNKNOWN, 4)]".to_string(),
        "#[case(4, UNKNOWN)]".to_string(),
        "#[case(5, 6)]".to_string(),
    ]
    .into();
    let rows = owner_call_parameter_values(
        &[&test],
        "eq",
        false,
        &["left".to_string(), "right".to_string()],
    );
    let pairs = rows
        .iter()
        .map(|row| {
            (
                row.iter()
                    .find(|cell| cell.parameter == "left")
                    .map(|cell| cell.value.as_str())
                    .unwrap_or(""),
                row.iter()
                    .find(|cell| cell.parameter == "right")
                    .map(|cell| cell.value.as_str())
                    .unwrap_or(""),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(pairs, vec![("1", "2"), ("5", "6")]);
}

#[test]
fn computed_value_expressions_are_told_apart_from_spelled_values() {
    for computed in [
        "base + 1",
        "CURRENT - 2",
        "2 + 2",
        "n * 2",
        "x / 2",
        "x % 2",
        "flags | 1",
        "flags & 1",
        "flags ^ 1",
        "s.len() - 1",
        "Some(base + 1)",
        "&[b'f'; 16]",
        "[0u8; 4]",
        // A literal suffix or hex digit `e`/`E` is not a float exponent.
        "16usize - 1",
        "16usize-1",
        "2isize + 1",
        "0xFE - 1",
        "0x1E-1",
        "x? + 1",
        "parse(s)? - 1",
        "{ x } + 1",
        "1 << 4",
        "x >> 1",
    ] {
        assert!(
            is_computed_value_expression(computed),
            "`{computed}` computes its value"
        );
    }
    for spelled in [
        "10",
        "-5",
        "f(x, -1)",
        "Some(-5)",
        "&x",
        "*x",
        "\"a + b\"",
        "'+'",
        "b'-'",
        "1e-5",
        "1.5E+3",
        "a && b",
        "a || b",
        "[1, 2, 3]",
        "Vec::<u8>::new()",
        "base",
    ] {
        assert!(
            !is_computed_value_expression(spelled),
            "`{spelled}` spells its value"
        );
    }
}

#[test]
fn computed_owner_argument_yields_no_exact_input_value() {
    // #6672: `score(base + 1)` passes neither `1` nor `base`; an
    // array-repeat length (`[b'f'; 16]`) is not an element value.
    let test = test_with_body_calls("let base = 9;", &[]);
    assert!(owner_argument_values(&test, "base + 1").is_empty());
    assert!(owner_argument_values(&test, "&[b'f'; 16]").is_empty());
    assert_eq!(owner_argument_values(&test, "base"), vec!["9"]);
    assert_eq!(owner_argument_values(&test, "Some(10)"), vec!["10"]);
    assert_eq!(owner_argument_values(&test, "-5"), vec!["-5"]);
    assert_eq!(literal_operand_value("2 + 2"), None);
    assert_eq!(literal_operand_value("CURRENT - 2"), None);
    assert_eq!(literal_operand_value("10"), Some("10".to_string()));
}

#[test]
fn a_literal_inside_a_call_chain_is_not_the_argument() {
    // #10484: `std::env::var("WHO").unwrap_or_default()` passes whatever
    // the variable holds, not `"WHO"`.
    let test = test_with_body_calls("", &[]);
    for chain in [
        r#"&std::env::var("WHO").unwrap_or_default()"#,
        r#"&std::env::var ("WHO").unwrap_or_default ()"#,
        r#"&make_name("Bob")"#,
        r#"&make_name::<u8>("Bob")"#,
        r#"&(make_name)("Bob")"#,
        r#"&format!("{}", "Bob")"#,
        r#"name_for("Bob").as_str()"#,
        r#"Some(load("Bob"))"#,
        r#"&"Bob".repeat(3)"#,
        r#"7.max(load(2))"#,
    ] {
        assert!(
            owner_row_argument_values(
                &test,
                chain,
                false,
                crate::analysis::classify::argument_fold::FoldScope::default()
            )
            .is_empty(),
            "`{chain}` holds a literal inside a call and passes none"
        );
    }
}

#[test]
fn a_literal_behind_a_value_preserving_wrapper_is_still_the_argument() {
    let test = test_with_body_calls("", &[]);
    for (spelled, expected) in [
        ("\"Bob\"", "\"Bob\""),
        ("&\"Bob\"", "\"Bob\""),
        ("\"Bob\".to_string()", "\"Bob\""),
        ("\"Bob\".to_owned()", "\"Bob\""),
        ("\"Bob\".into()", "\"Bob\""),
        ("String::from(\"Bob\")", "\"Bob\""),
        ("String :: from (\"Bob\")", "\"Bob\""),
        ("\"Bob\".to_string ()", "\"Bob\""),
        ("\"Bob\" . into ( )", "\"Bob\""),
        ("&String::from(\"Bob\")", "\"Bob\""),
        ("Some(10)", "10"),
        ("Some(\"Bob\")", "\"Bob\""),
        ("(10, true)", "10"),
        ("-5", "-5"),
    ] {
        assert_eq!(
            owner_row_argument_values(
                &test,
                spelled,
                false,
                crate::analysis::classify::argument_fold::FoldScope::default()
            )
            .first()
            .map(String::as_str),
            Some(expected),
            "`{spelled}` is the literal it spells"
        );
    }
}

#[test]
fn given_computed_argument_for_compared_parameter_then_boundary_is_unresolved_not_missing() {
    // #6672: `score(base + 1)` with `let base = 9` is 10, the boundary.
    // Arithmetic over the test's own literal bindings is read (RIPR-SPEC-0158
    // example 21), so both rows are definite inputs and nothing is missing.
    let owner = function("pub fn score(amount: u32) -> bool {\n    10 <= amount\n}");
    let test = test_with_body_calls(
        "let base = 9;\nassert!(score(base + 1));\nassert!(!score(base));",
        &[
            (11, "assert!(score(base + 1));"),
            (12, "assert!(!score(base));"),
        ],
    );
    let gathered = boundary_input(
        &owner,
        &probe(ProbeFamily::Predicate, "10 <= amount"),
        &[&test],
    );
    assert!(gathered.activation.missing_discriminators.is_empty());
    assert_eq!(gathered.unresolved_boundary, None);
    let mut values = owner_input_values(&gathered.activation);
    values.sort();
    assert_eq!(values, vec!["10", "9"]);

    // An operand the fold cannot read keeps the argument computed: the
    // bare `score(base)` row stays, the boundary is unresolved, not missing.
    let unread = test_with_body_calls(
        "let base = 9;\nassert!(score(base + 1u32));\nassert!(!score(base));",
        &[
            (11, "assert!(score(base + 1u32));"),
            (12, "assert!(!score(base));"),
        ],
    );
    let gathered = boundary_input(
        &owner,
        &probe(ProbeFamily::Predicate, "10 <= amount"),
        &[&unread],
    );

    assert!(gathered.activation.missing_discriminators.is_empty());
    assert_eq!(owner_input_values(&gathered.activation), vec!["9"]);
    let reason = gathered.unresolved_boundary.unwrap_or_default();
    assert!(
        reason.contains("computed argument for `amount`"),
        "got {reason:?}"
    );

    // A computation over a value ripr cannot bind (the loop variable
    // in `score(age + 1)`) is no more readable than the bare variable:
    // it is not a definite input, so the exact rows keep the missing
    // input (grid-boundary-property in the verdict corpus).
    let looped = test_with_body_calls(
        "for age in 0..120 {\n    if score(age) {\n        assert!(score(age + 1));\n    }\n}\nassert!(!score(0));\nassert!(score(119));",
        &[
            (11, "if score(age) {"),
            (12, "assert!(score(age + 1));"),
            (15, "assert!(!score(0));"),
            (16, "assert!(score(119));"),
        ],
    );
    let gathered = boundary_input(
        &owner,
        &probe(ProbeFamily::Predicate, "10 <= amount"),
        &[&looped],
    );
    assert_eq!(gathered.unresolved_boundary, None);
    assert_eq!(gathered.activation.missing_discriminators.len(), 1);
}

#[test]
fn call_built_boundary_inputs_are_unresolved_not_missing() {
    // #6615 / RIPR-SPEC-0032: `score(big_order())` and
    // `score(small_order())` feed the compared parameter through
    // calls ripr does not evaluate; the only literals are expected
    // values, so no missing `amount == 999` is named.
    let owner =
        function("pub fn score(amount: u64) -> u64 {\n    if amount > 999 { 25 } else { 0 }\n}");
    let predicate = probe(ProbeFamily::Predicate, "amount > 999");
    let helpers = test_with_body_calls(
        "assert_eq!(score(big_order()), 25);\nassert_eq!(score(small_order()), 0);",
        &[
            (10, "assert_eq!(score(big_order()), 25);"),
            (11, "assert_eq!(score(small_order()), 0);"),
        ],
    );
    let gathered = boundary_input(&owner, &predicate, &[&helpers]);
    assert!(gathered.activation.missing_discriminators.is_empty());
    let reason = gathered.unresolved_boundary.unwrap_or_default();
    assert!(
        reason.contains("passes `amount` the result of a call (`big_order()`)"),
        "got {reason:?}"
    );

    // Turbofish, path and method calls are call inputs too, read from
    // the syntax tree (a comma inside the generics does not split).
    for argument in [
        "build::<Order, u8>()",
        "fixtures::order()",
        "order.amount()",
    ] {
        let line = format!("assert_eq!(score({argument}), 25);");
        let test = test_with_body_calls(&line, &[(10, line.as_str())]);
        let gathered = boundary_input(&owner, &predicate, &[&test]);
        assert!(gathered.activation.missing_discriminators.is_empty());
        assert!(
            gathered
                .unresolved_boundary
                .as_deref()
                .is_some_and(|reason| reason.contains(&format!("(`{argument}`)"))),
            "{argument}: {:?}",
            gathered.unresolved_boundary
        );
    }

    // The call feeding another parameter says nothing about `amount`
    // when no row reads `amount` either (a call in its slot does).
    let two = function(
        "pub fn score(amount: u64, rate: u64) -> u64 {\n    if amount > 999 { rate } else { 0 }\n}",
    );
    let compared = test_with_body_calls(
        "assert_eq!(score(big(), 3), 3);",
        &[(10, "assert_eq!(score(big(), 3), 3);")],
    );
    let gathered = boundary_input(&two, &predicate, &[&compared]);
    assert!(gathered.activation.missing_discriminators.is_empty());
    assert!(gathered.unresolved_boundary.is_some());

    // Control: with the literal row alone the same boundary names its
    // missing input, so the guard (not a failed parse) holds it back.
    let literal_only = test_with_body_calls(
        "assert!(score(\"123\"));",
        &[(11, "assert!(score(\"123\"));")],
    );
    let gathered = boundary_input(
        &owner,
        &probe(ProbeFamily::Predicate, "s.len() < 4"),
        &[&literal_only],
    );
    assert!(
        gathered.unresolved_boundary.is_some()
            || !gathered.activation.missing_discriminators.is_empty()
    );
}

#[test]
fn visible_boundary_inputs_keep_their_gap_beside_call_built_inputs() {
    let owner =
        function("pub fn score(amount: u64) -> u64 {\n    if amount > 999 { 25 } else { 0 }\n}");
    // A changed comparison (`>= 999` to `> 999`), not a pure insertion:
    // an inserted guard names its domain instead (#12414).
    let mut predicate = probe(ProbeFamily::Predicate, "amount > 999");
    predicate.before = Some("amount >= 999".to_string());
    let gap = |body: &str, lines: &[(usize, &str)]| {
        let test = test_with_body_calls(body, lines);
        let gathered = boundary_input(&owner, &predicate, &[&test]);
        (
            gathered.unresolved_boundary,
            gathered
                .activation
                .missing_discriminators
                .iter()
                .map(|fact| fact.value.clone())
                .collect::<Vec<_>>(),
        )
    };
    let missing = vec!["amount == 999".to_string()];
    // A one-sided literal input stays the missing equality.
    assert_eq!(
        gap(
            "assert_eq!(score(5000), 25);",
            &[(10, "assert_eq!(score(5000), 25);")]
        ),
        (None, missing.clone())
    );
    // A literal inside a call is that call's operand, not the input the
    // owner received (#10484): `order(5000)` may return 999, so no
    // `amount == 999` gap is claimed from it; the boundary is unresolved
    // as for any call-built input. The reading used to take `5000` as a
    // visible literal.
    let (unresolved, missing_for_call) = gap(
        "assert_eq!(score(order(5000)), 25);",
        &[(10, "assert_eq!(score(order(5000)), 25);")],
    );
    assert!(
        unresolved
            .as_deref()
            .is_some_and(|reason| reason.contains("result of a call (`order(5000)`)")),
        "{unresolved:?}"
    );
    assert!(missing_for_call.is_empty(), "{missing_for_call:?}");
    // A visible one-sided literal beside a call-built input keeps the
    // missing equality: the visible row already names the boundary.
    assert_eq!(
        gap(
            "assert_eq!(score(5000), 25);\nassert_eq!(score(big_order()), 25);",
            &[
                (10, "assert_eq!(score(5000), 25);"),
                (11, "assert_eq!(score(big_order()), 25);"),
            ]
        ),
        (None, missing.clone())
    );
    // Call-shaped text in a string literal or a macro is not a call
    // input, so nothing unresolves the boundary.
    for argument in [r#""big_order()""#, "amount!()", "base() + 1"] {
        let line = format!("assert_eq!(score({argument}), 25);");
        let (unresolved, _) = gap(&line, &[(10, line.as_str())]);
        assert!(
            unresolved
                .as_deref()
                .is_none_or(|reason| !reason.contains("result of a call")),
            "{argument}: {unresolved:?}"
        );
    }
}

#[test]
fn suffixed_or_shifted_arguments_are_computed_end_to_end() {
    // Review on #6796: `5usize - 1` once read as the literal 1 (the
    // `e` of `usize` passed for a float exponent), which credited the
    // boundary `1 <= amount` with an input the test never passes.
    let owner = function("pub fn score(amount: u32) -> bool {\n    1 <= amount\n}");
    let credit = test_with_body_calls(
        "assert!(score(5usize - 1));\nassert!(score(1 << 4));",
        &[
            (10, "assert!(score(5usize - 1));"),
            (11, "assert!(score(1 << 4));"),
        ],
    );
    let gathered = boundary_input(
        &owner,
        &probe(ProbeFamily::Predicate, "1 <= amount"),
        &[&credit],
    );
    assert!(!has_observed_boundary_equality(&gathered.activation));
    assert!(
        owner_input_values(&gathered.activation).is_empty(),
        "{:?}",
        gathered.activation.observed_values
    );
    assert!(
        gathered
            .unresolved_boundary
            .as_deref()
            .is_some_and(|reason| reason.contains("computed argument for `amount`")),
        "{:?}",
        gathered.unresolved_boundary
    );

    // The false-gap half: `16usize - 1` is 15, the boundary; it is a
    // definite unreadable input, so the boundary is unresolved rather
    // than missing beside the exact off-boundary row 20.
    let owner = function("pub fn score(amount: u32) -> bool {\n    15 <= amount\n}");
    let gap = test_with_body_calls(
        "assert!(score(16usize - 1));\nassert!(score(20));",
        &[
            (10, "assert!(score(16usize - 1));"),
            (11, "assert!(score(20));"),
        ],
    );
    let gathered = boundary_input(
        &owner,
        &probe(ProbeFamily::Predicate, "15 <= amount"),
        &[&gap],
    );
    assert!(gathered.activation.missing_discriminators.is_empty());
    assert!(gathered.unresolved_boundary.is_some());
}

#[test]
fn table_and_builder_lines_skip_computed_arguments() {
    // Review on #6796: `.amount(base + 10)` passes neither 10 nor
    // `base`, and `[b'f'; 16]`'s 16 is a length.
    assert!(spelled_scalar_values(".amount(base + 10)").is_empty());
    assert!(spelled_scalar_values("(&[b'f'; 16], true),").contains(&"true".to_string()));
    assert!(!spelled_scalar_values("(&[b'f'; 16], true),").contains(&"16".to_string()));
    assert_eq!(
        spelled_scalar_values("(10, Some(-5), \"a, b\"),"),
        scalar_values("(10, Some(-5), \"a, b\"),")
    );
    assert_eq!(spelled_scalar_values(".amount(10)"), vec!["10".to_string()]);

    // Exact-head review on #6796: a char literal is one unit, never a
    // delimiter.
    let strings = |values: &[&str]| values.iter().map(|v| (*v).to_string()).collect::<Vec<_>>();
    assert_eq!(
        spelled_scalar_values("(',', true),"),
        strings(&["','", "true"])
    );
    assert_eq!(
        spelled_scalar_values("('(', Token::LParen),"),
        strings(&["'('"])
    );
    assert_eq!(spelled_scalar_values("('{', 1),"), strings(&["'{'", "1"]));
    assert_eq!(
        spelled_scalar_values("(b')', '\\''),"),
        // `scalar_values` reads the byte literal `b')'` as its char.
        strings(&["')'", "'\\''"])
    );

    // A binary operator after a group computes the argument: none of
    // its literals is a passed value.
    for computed in [
        ".amount(base.len() + 10)",
        ".amount(f(x) - 1)",
        ".amount((a + 1) * 2)",
        ".amount(parse(s)? - 1)",
        ".amount({ x } + 1)",
    ] {
        assert!(spelled_scalar_values(computed).is_empty(), "{computed}");
    }
    assert_eq!(spelled_scalar_values("(x.len() - 1, 9),"), strings(&["9"]));
    assert_eq!(
        spelled_scalar_values("(Some(base) + 1, 7),"),
        strings(&["7"])
    );
    assert_eq!(
        spelled_scalar_values("Case { input: 5, expected: Some(-3) },"),
        strings(&["-3", "5"])
    );
    assert_eq!(
        spelled_scalar_values("[(1, true), (2, false)],"),
        strings(&["1", "2", "false", "true"])
    );

    // Devin review on #6796: a group read through a call computes the
    // argument; only constructors and bare tuples/arrays pass through.
    for computed in [
        ".amount(x.min(10))",
        ".amount(base.saturating_add(10))",
        ".amount(parse(10))",
        ".amount(format!(\"{}\", 10))",
        ".amount(rows[10])",
        ".amount({ 10 })",
    ] {
        assert!(spelled_scalar_values(computed).is_empty(), "{computed}");
    }
    assert_eq!(spelled_scalar_values("(10.min(x), 3),"), strings(&["3"]));
    assert_eq!(spelled_scalar_values(".amount(Some(10))"), strings(&["10"]));
    assert_eq!(
        spelled_scalar_values("(10, true),"),
        strings(&["10", "true"])
    );
    assert_eq!(
        spelled_scalar_values("(Case { n: 1 }, 2),"),
        strings(&["1", "2"])
    );
    assert_eq!(
        spelled_scalar_values("(Ok(4), Token::Num(5)),"),
        strings(&["4", "5"])
    );
    assert_eq!(
        spelled_scalar_values(".with_items(vec![6, 7])"),
        strings(&["6", "7"])
    );
}

#[test]
fn escaped_char_literals_are_one_value_with_no_digits_read_from_inside() {
    // #17997: `scalar_values` assumed every `'\..'` literal closes three
    // characters in, so `'\u{2C}'` fell through and its `2` was read as an
    // input, and `'\x41'` was dropped.
    let strings = |values: &[&str]| values.iter().map(|v| (*v).to_string()).collect::<Vec<_>>();
    assert_eq!(scalar_values("'\\u{2C}'"), strings(&["'\\u{2C}'"]));
    assert_eq!(scalar_values("'\\x41'"), strings(&["'\\x41'"]));
    assert_eq!(
        spelled_scalar_values("('\\u{2C}', 7, true),"),
        strings(&["'\\u{2C}'", "7", "true"])
    );
    // Controls: the short escapes, a plain char, an escaped quote and a
    // lifetime keep their old reading.
    assert_eq!(scalar_values("'\\n'"), strings(&["'\\n'"]));
    assert_eq!(scalar_values("'\\''"), strings(&["'\\''"]));
    assert_eq!(scalar_values("','"), strings(&["','"]));
    assert_eq!(scalar_values("'a"), Vec::<String>::new());
}

#[test]
fn a_row_array_inside_a_lowercase_wrapper_is_not_a_table_row() {
    // #17997: `looks_like_table_row` matched any line holding `[(`.
    assert!(!looks_like_table_row(
        "normalize(&[(10, true), (20, false)]);"
    ));
    assert!(!looks_like_table_row("let r = normalize(&[(10, true)]);"));
    assert!(!looks_like_table_row("let r = rows[(1, 2)];"));
    assert!(!looks_like_table_row(
        "let a = [(1, 2)]; let b = f(&[(3, 4)]);"
    ));
    // Plain rows, a `vec!` table, a loop over an array and a constructor
    // wrapper keep reading as rows.
    assert!(looks_like_table_row("(10, true),"));
    assert!(looks_like_table_row(
        "let rows = [(10, true), (20, false)];"
    ));
    assert!(looks_like_table_row("let rows = vec![(10, true)];"));
    assert!(looks_like_table_row("for (n, ok) in [(10, true)] {"));
    assert!(looks_like_table_row(
        "let rows = Some([(10, true), (1, 2)]);"
    ));
    // A quoted `[(` is not a row array.
    assert!(!looks_like_table_row("let s = \"[(1\"; let t = (5, 6);"));
    // The deep-row guard keeps its broad reading.
    assert!(looks_like_table_row_loose("normalize(&[(10, true)]);"));
}

#[test]
fn a_non_ascii_callee_computes_its_argument() {
    // #17997: `last.is_ascii_alphanumeric()` sent `café(10)` into the
    // bare-tuple branch, so its `10` was credited as an input.
    assert!(spelled_scalar_values(".amount(café(10))").is_empty());
    assert!(spelled_scalar_values(".amount(naïve_parse(10))").is_empty());
    let strings = |values: &[&str]| values.iter().map(|v| (*v).to_string()).collect::<Vec<_>>();
    assert_eq!(spelled_scalar_values(".amount(Some(10))"), strings(&["10"]));
    assert_eq!(
        spelled_scalar_values("(Ok(4), Token::Num(5)),"),
        strings(&["4", "5"])
    );
    assert!(!group_is_transparent("café", b'('));
    assert!(group_is_transparent("Some", b'('));
}

#[test]
fn a_builder_argument_continued_on_the_next_line_is_unresolved_not_a_gap() {
    // #17997: `.amount(base` / `+ 10)` was read one line at a time, so the
    // computed argument was missed and a weak gap was emitted.
    let owner = function("pub fn score(amount: u32) -> bool {\n    amount > 10\n}");
    let gap = probe(ProbeFamily::Predicate, "amount > 10");
    for body in [
        "let req = Request::new()\n    .amount(base\n        + 10);\nfor n in inputs() { assert!(score(n)); }",
        "let req = Request::new()\n    .amount(\n        10);\nfor n in inputs() { assert!(score(n)); }",
    ] {
        let test = test_with_body_calls(body, &[(14, "for n in inputs() { assert!(score(n)); }")]);
        let gathered = boundary_input(&owner, &gap, &[&test]);
        assert!(
            gathered
                .unresolved_boundary
                .as_deref()
                .is_some_and(|reason| reason.contains("continues its argument list")),
            "{body}: {:?}",
            gathered.unresolved_boundary
        );
    }
    // A closed builder line is read as before, and a multi-line assertion
    // is no builder continuation.
    assert!(builder_line_continues(".amount(base"));
    assert!(!builder_line_continues(".amount(base + 10)"));
    assert!(!builder_line_continues("assert_eq!(req.with_x(1),"));
    assert!(!builder_line_continues("let req = Request::builder()"));
}

/// Production-path read of a test body: the owner inputs the run carries and
/// why the boundary is unresolved, if it is (#17997).
fn gathered_inputs(body: &str) -> (Vec<String>, Option<String>) {
    let owner = function("pub fn score(n: u32) -> bool {\n    n > 2\n}");
    let gap = probe(ProbeFamily::Predicate, "n > 2");
    let test = test_with_body_calls(body, &[(12, "for n in inputs() { assert!(score(n)); }")]);
    let gathered = boundary_input(&owner, &gap, &[&test]);
    (
        owner_input_values(&gathered.activation)
            .into_iter()
            .map(str::to_string)
            .collect(),
        gathered.unresolved_boundary,
    )
}

#[test]
fn escaped_char_row_cell_carries_no_digit_from_inside_the_escape() {
    // Production path: `('\u{2C}', 7, true)` is a table row line, read by
    // `spelled_scalar_values`; the `2` inside the escape is not an input.
    let (values, _) =
        gathered_inputs("    ('\\u{2C}', 7, true),\n    for n in inputs() { assert!(score(n)); }");
    assert!(values.contains(&"7".to_string()), "{values:?}");
    assert!(!values.contains(&"2".to_string()), "{values:?}");
    assert!(!values.contains(&"2C".to_string()), "{values:?}");
}

#[test]
fn a_wrapped_row_array_is_not_credited_and_leaves_the_boundary_unresolved() {
    // `normalize` / a pass-through helper may compute or forward its rows:
    // the `10` / `2` is not credited, and the missing input is unresolved,
    // never a named weak gap.
    for body in [
        "normalize(&[(10, true)]);\nfor n in inputs() { assert!(score(n)); }",
        "check_all(&[(2, true), (3, false)]);\nfor n in inputs() { assert!(score(n)); }",
        "check_all(&[\n    (2, true),\n    (3, false),\n]);\nfor n in inputs() { assert!(score(n)); }",
    ] {
        let (values, unresolved) = gathered_inputs(body);
        assert!(
            !values
                .iter()
                .any(|v| matches!(v.as_str(), "10" | "2" | "3")),
            "{body}: {values:?}"
        );
        assert!(
            unresolved
                .as_deref()
                .is_some_and(|reason| reason.contains("row array through a call")),
            "{body}: {unresolved:?}"
        );
    }
    // Transparent wrappers keep their rows credited and add no abstain.
    for body in [
        "let m = HashMap::from([(2, true)]);\nfor n in inputs() { assert!(score(n)); }",
        "let rows = vec![(2, true)];\nfor n in inputs() { assert!(score(n)); }",
        "for (n, ok) in [(2, true)] {\n    assert!(score(n));\n}",
    ] {
        let (values, unresolved) = gathered_inputs(body);
        assert!(values.contains(&"2".to_string()), "{body}: {values:?}");
        assert!(unresolved.is_none(), "{body}: {unresolved:?}");
    }
    assert!(is_collection_from("let m = HashMap::from"));
    assert!(is_collection_from("Vec::from_iter"));
    assert!(!is_collection_from("Celsius::from"));
    assert!(!is_collection_from("x.HashMap::from"));
}

#[test]
fn a_wrapped_row_array_with_no_owner_call_in_the_test_is_unresolved() {
    // The helper holds the owner call, so the test body has none: the rows
    // handed to `check_all` are the only way the owner is fed.
    let owner = function("pub fn score(n: u32) -> bool {\n    n > 2\n}");
    let gap = probe(ProbeFamily::Predicate, "n > 2");
    for body in [
        "check_all(&[(2, true), (3, true)]);",
        "check_all(&[\n    (2, true),\n    (3, true),\n]);",
    ] {
        let test = test_with_body_calls(body, &[]);
        let gathered = boundary_input(&owner, &gap, &[&test]);
        assert!(
            !owner_input_values(&gathered.activation).contains(&"2"),
            "{body}"
        );
        assert!(
            gathered
                .unresolved_boundary
                .as_deref()
                .is_some_and(|reason| reason.contains("row array through a call")),
            "{body}: {:?}",
            gathered.unresolved_boundary
        );
    }
}

#[test]
fn a_non_ascii_callee_in_a_builder_line_credits_no_input_in_production() {
    let (values, _) = gathered_inputs(
        "let req = Request::new()\n    .amount(café(10));\nfor n in inputs() { assert!(score(n)); }",
    );
    assert!(!values.contains(&"10".to_string()), "{values:?}");
}

#[test]
fn a_nested_builder_continuation_is_a_known_limit() {
    // `.amount(helper(` / `10))` ends line one with an unclosed group whose
    // callee is `helper`, not the builder method: the line-at-a-time reader
    // does not flag it (documented limit in RIPR-SPEC-0001).
    assert!(!builder_line_continues(".amount(helper("));
    assert!(builder_line_continues(".amount(base"));
}

#[test]
fn an_owner_passed_as_a_path_keeps_the_deep_row_guard() {
    // #17997: a sibling exact call (`score(n)` after `let n = 20`) cleared the
    // test, though `rows.into_iter().all(score)` feeds the owner the deep
    // row's inputs.
    let line = format!("{}{}", "(1, ".repeat(40), ")".repeat(40));
    let owner = function("pub fn score(amount: u32) -> bool {\n    amount > 10\n}");
    let gap = probe(ProbeFamily::Predicate, "amount > 10");
    let body = format!(
        "let n = 20;\nassert!(score(n));\nlet rows = vec![\n{line},\n];\nassert!(rows.into_iter().all(score));"
    );
    let test = test_with_body_calls(&body, &[(11, "assert!(score(n));")]);
    let gathered = boundary_input(&owner, &gap, &[&test]);
    assert!(
        gathered
            .unresolved_boundary
            .as_deref()
            .is_some_and(|reason| reason.contains("nests deeper than")),
        "{:?}",
        gathered.unresolved_boundary
    );
    // Without the path use the deep row feeds something else and the exact
    // call is read as before.
    let body =
        format!("let n = 20;\nassert!(score(n));\nlet rows = vec![\n{line},\n];\nother(rows);");
    let test = test_with_body_calls(&body, &[(11, "assert!(score(n));")]);
    let gathered = boundary_input(&owner, &gap, &[&test]);
    assert!(
        gathered.unresolved_boundary.is_none(),
        "{:?}",
        gathered.unresolved_boundary
    );
    assert!(passed_as_path("xs.all(score)", "score"));
    assert!(passed_as_path("let f = p::score;", "score"));
    assert!(!passed_as_path(
        "score(1); xs.score(2); score_all(3)",
        "score"
    ));
    assert!(!passed_as_path("fn score() {}", "score"));
}

#[test]
fn deeply_nested_table_line_is_unreadable_not_a_crash() {
    // Exact-head review on #6796: the recursive split once had no depth
    // bound, so one hostile line overflowed the stack.
    let line = format!("{}{}", "(1, ".repeat(5000), ")".repeat(5000));
    assert!(spelled_line_is_unreadable(&line));
    assert!(spelled_scalar_values(&line).is_empty());
    let shallow = format!(
        "{}{}",
        "(1, ".repeat(MAX_SPELLED_DEPTH),
        ")".repeat(MAX_SPELLED_DEPTH)
    );
    assert!(!spelled_line_is_unreadable(&shallow));
    assert_eq!(spelled_scalar_values(&shallow), vec!["1".to_string()]);

    // A test that feeds the owner from its rows (`score(n)`) cannot be
    // read past the deep line, so the boundary is unresolved.
    let owner = function("pub fn score(amount: u32) -> bool {\n    amount > 10\n}");
    let gap = probe(ProbeFamily::Predicate, "amount > 10");
    let body = format!("let rows = [\n{line},\n];\nfor (n, _) in rows {{ assert!(score(n)); }}");
    let test = test_with_body_calls(&body, &[(13, "for (n, _) in rows { assert!(score(n)); }")]);
    let gathered = boundary_input(&owner, &gap, &[&test]);
    assert!(gathered.activation.missing_discriminators.is_empty());
    assert!(
        gathered
            .unresolved_boundary
            .as_deref()
            .is_some_and(|reason| reason.contains("nests deeper than")),
        "{:?}",
        gathered.unresolved_boundary
    );

    // Devin review on #6796: a deep row feeding something else does not
    // hide exact owner calls. `score(10)` stays credited ...
    let body = format!("let rows = [\n{line},\n];\nother(rows);\nassert!(score(10));");
    let test = test_with_body_calls(&body, &[(14, "assert!(score(10));")]);
    let gathered = boundary_input(&owner, &gap, &[&test]);
    assert!(
        gathered.unresolved_boundary.is_none(),
        "{:?}",
        gathered.unresolved_boundary
    );
    assert!(has_observed_boundary_equality(&gathered.activation));
    assert!(gathered.activation.missing_discriminators.is_empty());

    // ... and `score(20)` keeps its missing equality discriminator.
    let body = format!("let rows = [\n{line},\n];\nother(rows);\nassert!(score(20));");
    let test = test_with_body_calls(&body, &[(14, "assert!(score(20));")]);
    let gathered = boundary_input(&owner, &gap, &[&test]);
    assert!(
        gathered.unresolved_boundary.is_none(),
        "{:?}",
        gathered.unresolved_boundary
    );
    assert!(
        gathered
            .activation
            .missing_discriminators
            .iter()
            .any(|fact| fact.value.contains("==")),
        "{:?}",
        gathered.activation.missing_discriminators
    );
}

#[test]
fn char_literal_table_rows_are_owner_inputs_end_to_end() {
    // Exact-head review on #6796: `(',', true)` once split inside the
    // char literal, lost `','`, and read the boundary as present only
    // outside the owner's inputs.
    let owner = function("pub fn is_comma(ch: char) -> bool {\n    ch == ','\n}");
    let body = "let rows = [\n(',', true),\n('x', false),\n];\nfor (ch, expected) in rows { assert_eq!(is_comma(ch), expected); }";
    let mut test = test_with_body_calls(body, &[]);
    test.literals = ["','", "'x'", "true", "false"]
        .iter()
        .map(|value| LiteralFact {
            line: 11,
            value: (*value).to_string(),
        })
        .collect();
    let probe = probe(ProbeFamily::Predicate, "ch == ','");
    let gathered = boundary_input(&owner, &probe, &[&test]);
    let infection = super::super::infection::infection_evidence_with_boundary_input(
        &probe,
        &[&test],
        &gathered.activation,
        gathered.unresolved_boundary.as_deref(),
    );
    assert_eq!(infection.state, StageState::Yes, "{}", infection.summary);
}

#[test]
fn computed_builder_argument_is_not_credited_end_to_end() {
    // Exact-head review on #6796: `.amount(name.len() + 10)` passes
    // no 10, so the boundary `amount > 10` is not credited.
    let owner = function("pub fn score(amount: u32) -> bool {\n    amount > 10\n}");
    let body = "let request = Request::builder()\n.amount(name.len() + 10)\n.build();\nassert!(score(request.amount));";
    let mut test = test_with_body_calls(body, &[]);
    test.literals = vec![LiteralFact {
        line: 11,
        value: "10".to_string(),
    }]
    .into();
    let probe = probe(ProbeFamily::Predicate, "amount > 10");
    let gathered = boundary_input(&owner, &probe, &[&test]);
    assert!(owner_input_values(&gathered.activation).is_empty());
    let infection = super::super::infection::infection_evidence_with_boundary_input(
        &probe,
        &[&test],
        &gathered.activation,
        gathered.unresolved_boundary.as_deref(),
    );
    assert_ne!(infection.state, StageState::Yes, "{}", infection.summary);
}

#[test]
fn free_identifiers_name_only_the_variables_an_expression_reads() {
    assert_eq!(free_identifiers("base + 1"), vec!["base"]);
    assert_eq!(free_identifiers("&[b'f'; 16]"), Vec::<String>::new());
    assert_eq!(free_identifiers("cfg.limit + 1"), vec!["cfg"]);
    assert_eq!(free_identifiers("len(x) * 2u32"), vec!["x"]);
    assert_eq!(free_identifiers("n as u64 + LIMIT"), vec!["n", "LIMIT"]);
    assert!(deterministic_computed_argument("LIMIT - 1", |_| false));
    assert!(deterministic_computed_argument("2 + 2", |_| false));
    assert!(!deterministic_computed_argument("age + 1", |_| false));
    assert!(deterministic_computed_argument("age + 1", |name| name == "age"));
    assert!(!deterministic_computed_argument("age", |_| true));
}

#[test]
fn given_computed_helper_hop_argument_then_boundary_is_unresolved_not_missing() {
    // CodeRabbit review on #6796: the test calls `entry(9)` with a
    // literal, `entry` forwards to `inner(x)`, and `inner` calls the
    // owner as `score(y + 1)`. Row transfer stops at `y + 1`, so the
    // compared parameter is unreadable, not missing.
    let owner = function("pub fn score(amount: u32) -> bool {\n    10 <= amount\n}");
    let mut inner = function("pub fn inner(y: u32) -> bool {\n    score(y + 1)\n}");
    inner.name = "inner".to_string();
    let mut entry = function("pub fn entry(x: u32) -> bool {\n    inner(x)\n}");
    entry.name = "entry".to_string();
    let chain_with = |owner_argument: &str| super::super::helper_transfer::HelperChain {
        hops: vec![
            super::super::helper_transfer::HelperHop {
                caller: inner.clone(),
                call_text: format!("score({owner_argument})"),
                arguments: vec![owner_argument.to_string()],
                receiver: None,
                through_macro: false,
                multi_site: false,
                module_qualified: false,
                crate_qualifier: None,
                transparent_macros_rebound: false,
                verified_macro_roots: Vec::new(),
                diverging_handlers: Vec::new(),
            },
            super::super::helper_transfer::HelperHop {
                caller: entry.clone(),
                call_text: "inner(x)".to_string(),
                arguments: vec!["x".to_string()],
                receiver: None,
                through_macro: false,
                multi_site: false,
                module_qualified: false,
                crate_qualifier: None,
                transparent_macros_rebound: false,
                verified_macro_roots: Vec::new(),
                diverging_handlers: Vec::new(),
            },
        ],
        stop_above: None,
    };
    let mut test = test_with_call("entry_boundary", "assert!(entry(9));");
    test.calls[0].name = "entry".to_string();
    // The #6780 shadow authority fails closed unless the entry caller is
    // unique in the workspace index, and a resolved chain always lives in
    // that index, so the setup registers the chain's three functions.
    let index = crate::analysis::rust_index::RustIndex::from_owned(
        crate::analysis::facts::OwnedRustIndex {
            functions: vec![owner.clone(), inner.clone(), entry.clone()],
            ..Default::default()
        },
    );
    let run = |chain: &super::super::helper_transfer::HelperChain, test: &TestSummary| {
        activation_and_boundary_input(
            &probe(ProbeFamily::Predicate, "10 <= amount"),
            Some(&owner),
            &[test],
            &[],
            Some(chain),
            &index,
            false,
            None,
        )
    };

    // RIPR-SPEC-0159 computed chain-edge argument: `y + 1` over the
    // caller's own `u32` parameter folds exactly (9 + 1 = 10), so the
    // owner holds a row on the boundary and nothing is unresolved.
    let folded = run(&chain_with("y + 1"), &test);
    assert_eq!(folded.unresolved_boundary, None);
    assert!(folded.activation.missing_discriminators.is_empty());

    // A constant the fold does not read keeps the computed argument
    // unreadable.
    let computed = run(&chain_with("y + LIMIT"), &test);
    assert!(computed.activation.missing_discriminators.is_empty());
    let reason = computed.unresolved_boundary.unwrap_or_default();
    assert!(
        reason.contains("computed argument for `amount`"),
        "got {reason:?}"
    );

    // Negative control: a straight pass-through binds the literal row,
    // so the off-boundary input keeps the actionable missing input.
    let straight = run(&chain_with("y"), &test);
    assert_eq!(straight.unresolved_boundary, None);
    assert_eq!(straight.activation.missing_discriminators.len(), 1);

    // A chain no related test enters says nothing about computed
    // arguments: the computed hop is out of scope.
    let mut unrelated = test.clone();
    unrelated.calls[0].name = "other".to_string();
    let unentered = run(&chain_with("y + LIMIT"), &unrelated);
    assert_eq!(unentered.unresolved_boundary, None);
}

fn helper_hop(
    caller: FunctionSummary,
    call_text: &str,
    arguments: &[&str],
) -> super::super::helper_transfer::HelperHop {
    super::super::helper_transfer::HelperHop {
        caller,
        call_text: call_text.to_string(),
        arguments: arguments
            .iter()
            .map(|argument| argument.to_string())
            .collect(),
        receiver: None,
        through_macro: false,
        multi_site: false,
        module_qualified: false,
        crate_qualifier: None,
        transparent_macros_rebound: false,
        verified_macro_roots: Vec::new(),
        diverging_handlers: Vec::new(),
    }
}

fn named_function(name: &str, body: &str) -> FunctionSummary {
    let mut function = function(body);
    function.name = name.to_string();
    function
}

fn two_hop_chain(
    owner: &FunctionSummary,
    inner: FunctionSummary,
    entry: FunctionSummary,
    owner_argument: &str,
    inner_argument: &str,
) -> super::super::helper_transfer::HelperChain {
    super::super::helper_transfer::HelperChain {
        hops: vec![
            helper_hop(
                inner,
                &format!("{}({owner_argument})", owner.name),
                &[owner_argument],
            ),
            helper_hop(
                entry,
                &format!("inner({inner_argument})"),
                &[inner_argument],
            ),
        ],
        stop_above: None,
    }
}

fn entry_call_index(
    owner: FunctionSummary,
    inner: FunctionSummary,
    entry: FunctionSummary,
    call: &str,
) -> (crate::analysis::rust_index::RustIndex, TestSummary) {
    let mut test = test_with_call("entry_fold", call);
    test.calls[0].name = "entry".to_string();
    let index = crate::analysis::rust_index::RustIndex::from_owned(
        crate::analysis::facts::OwnedRustIndex {
            functions: vec![owner, inner, entry],
            ..Default::default()
        },
    );
    (index, test)
}

fn transferred_owner_values(
    owner: &FunctionSummary,
    chain: &super::super::helper_transfer::HelperChain,
    test: &TestSummary,
    index: &crate::analysis::rust_index::RustIndex,
) -> Vec<Vec<(String, String)>> {
    helper_transferred_rows(&function_parameters(owner), chain, &[test], index)
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|cell| (cell.parameter, cell.value))
                .collect()
        })
        .collect()
}

#[test]
fn chain_row_transfer_stop_names_the_real_row_failure_not_a_synthetic_zero_divide() {
    // #12000: `items / items` folds at 3 and divides by zero at 0. The
    // stop-reason probe must use the real entry row; a synthetic `"0"`
    // row misnames this argument even though transfer actually stops on
    // the next hop's unreadable `y + LIMIT`.
    let owner = named_function(
        "score",
        "pub fn score(amount: u32) -> bool {\n    amount > 0\n}",
    );
    let inner = named_function(
        "inner",
        "pub fn inner(y: u32) -> bool {\n    score(y + LIMIT)\n}",
    );
    let entry = named_function(
        "entry",
        "pub fn entry(items: u32) -> bool {\n    inner(items / items)\n}",
    );
    let chain = two_hop_chain(
        &owner,
        inner.clone(),
        entry.clone(),
        "y + LIMIT",
        "items / items",
    );
    let (index, test) = entry_call_index(owner.clone(), inner, entry, "assert!(entry(3));");

    assert!(
        helper_transferred_rows(&function_parameters(&owner), &chain, &[&test], &index).is_empty(),
        "transfer still fails on `y + LIMIT`; only the named reason should move"
    );
    assert_eq!(
        chain_row_transfer_stop(&owner, &[&test], &chain, &index).as_deref(),
        Some("y + LIMIT")
    );

    // Control: the same real row folds `items / items` to 1 and binds
    // through a straight `y`, so the probe is silent.
    let inner_ok = named_function("inner", "pub fn inner(y: u32) -> bool {\n    score(y)\n}");
    let entry_ok = named_function(
        "entry",
        "pub fn entry(items: u32) -> bool {\n    inner(items / items)\n}",
    );
    let ok = two_hop_chain(
        &owner,
        inner_ok.clone(),
        entry_ok.clone(),
        "y",
        "items / items",
    );
    let (ok_index, ok_test) =
        entry_call_index(owner.clone(), inner_ok, entry_ok, "assert!(entry(3));");
    assert_eq!(
        transferred_owner_values(&owner, &ok, &ok_test, &ok_index),
        vec![vec![("amount".to_string(), "1".to_string())]]
    );
    assert_eq!(
        chain_row_transfer_stop(&owner, &[&ok_test], &ok, &ok_index),
        None
    );
}

#[test]
fn hoisted_fold_screening_keeps_multi_row_chain_values() {
    // #12000: signature parse and body mask run once per hop, not per
    // row; the bound values stay the pre-hoist reading.
    let owner = named_function(
        "score",
        "pub fn score(amount: u32) -> bool {\n    amount > 0\n}",
    );
    let inner = named_function(
        "inner",
        "pub fn inner(y: u32) -> bool {\n    score(y + 1)\n}",
    );
    let entry = named_function("entry", "pub fn entry(x: u32) -> bool {\n    inner(x)\n}");
    let chain = two_hop_chain(&owner, inner.clone(), entry.clone(), "y + 1", "x");
    let mut test = test_with_body_calls(
        "assert!(entry(9));\nassert!(entry(4));",
        &[(11, "assert!(entry(9));"), (12, "assert!(entry(4));")],
    );
    test.calls[0].name = "entry".to_string();
    test.calls[1].name = "entry".to_string();
    let index = crate::analysis::rust_index::RustIndex::from_owned(
        crate::analysis::facts::OwnedRustIndex {
            functions: vec![owner.clone(), inner, entry],
            ..Default::default()
        },
    );
    assert_eq!(
        transferred_owner_values(&owner, &chain, &test, &index),
        vec![
            vec![("amount".to_string(), "10".to_string())],
            vec![("amount".to_string(), "5".to_string())],
        ]
    );
}

#[test]
fn mut_pattern_parameter_binds_a_plain_value_and_does_not_fold() {
    // #12000: `parameter_cell` matches `function_parameters` by exact
    // string; `parameter_type_text` strips a leading `mut `. A
    // `items: &mut u64` parameter therefore binds `items` and never
    // folds. A `mut items: u64` pattern is the same fail-closed
    // reading for both the plain hop and a fold (the cell misses).
    let owner = named_function(
        "score",
        "pub fn score(amount: u64) -> bool {\n    amount > 0\n}",
    );
    let bind_inner = named_function(
        "inner",
        "pub fn inner(items: &mut u64) -> bool {\n    score(items)\n}",
    );
    let bind_entry = named_function(
        "entry",
        "pub fn entry(items: &mut u64) -> bool {\n    inner(items)\n}",
    );
    let bind_chain = two_hop_chain(
        &owner,
        bind_inner.clone(),
        bind_entry.clone(),
        "items",
        "items",
    );
    let (bind_index, bind_test) =
        entry_call_index(owner.clone(), bind_inner, bind_entry, "assert!(entry(3));");
    assert_eq!(
        transferred_owner_values(&owner, &bind_chain, &bind_test, &bind_index),
        vec![vec![("amount".to_string(), "3".to_string())]]
    );

    let fold_inner = named_function(
        "inner",
        "pub fn inner(items: &mut u64) -> bool {\n    score(items + 1)\n}",
    );
    let fold_entry = named_function(
        "entry",
        "pub fn entry(items: &mut u64) -> bool {\n    inner(items)\n}",
    );
    let fold_chain = two_hop_chain(
        &owner,
        fold_inner.clone(),
        fold_entry.clone(),
        "items + 1",
        "items",
    );
    let (fold_index, fold_test) =
        entry_call_index(owner.clone(), fold_inner, fold_entry, "assert!(entry(3));");
    assert!(transferred_owner_values(&owner, &fold_chain, &fold_test, &fold_index).is_empty());

    let mut_inner = named_function(
        "inner",
        "pub fn inner(mut items: u64) -> bool {\n    score(items)\n}",
    );
    let mut_entry = named_function(
        "entry",
        "pub fn entry(mut items: u64) -> bool {\n    inner(items)\n}",
    );
    let mut_chain = two_hop_chain(
        &owner,
        mut_inner.clone(),
        mut_entry.clone(),
        "items",
        "items",
    );
    assert_eq!(function_parameters(&mut_inner), ["mut items"]);
    assert_eq!(
        parameter_type_text(&mut_inner, "items").as_deref(),
        Some("u64")
    );
    assert_eq!(parameter_type_text(&mut_inner, "mut items"), None);
    let (mut_index, mut_test) =
        entry_call_index(owner.clone(), mut_inner, mut_entry, "assert!(entry(3));");
    assert!(transferred_owner_values(&owner, &mut_chain, &mut_test, &mut_index).is_empty());
}

#[test]
fn rebound_caller_parameter_still_blocks_the_fold_after_hoist() {
    // #12000: the hoisted foldable set must still refuse a parameter
    // the caller rebinds before the hop.
    let owner = named_function(
        "score",
        "pub fn score(amount: u32) -> bool {\n    amount > 0\n}",
    );
    let inner = named_function(
        "inner",
        "pub fn inner(y: u32) -> bool {\n    let y = y * 2;\n    score(y + 1)\n}",
    );
    let entry = named_function("entry", "pub fn entry(x: u32) -> bool {\n    inner(x)\n}");
    let chain = two_hop_chain(&owner, inner.clone(), entry.clone(), "y + 1", "x");
    let (index, test) = entry_call_index(owner.clone(), inner, entry, "assert!(entry(9));");
    assert!(transferred_owner_values(&owner, &chain, &test, &index).is_empty());

    let inner_ok = named_function(
        "inner",
        "pub fn inner(y: u32) -> bool {\n    score(y + 1)\n}",
    );
    let entry_ok = named_function("entry", "pub fn entry(x: u32) -> bool {\n    inner(x)\n}");
    let ok = two_hop_chain(&owner, inner_ok.clone(), entry_ok.clone(), "y + 1", "x");
    let (ok_index, ok_test) =
        entry_call_index(owner.clone(), inner_ok, entry_ok, "assert!(entry(9));");
    assert_eq!(
        transferred_owner_values(&owner, &ok, &ok_test, &ok_index),
        vec![vec![("amount".to_string(), "10".to_string())]]
    );
}

#[test]
fn given_both_boundary_operands_unreadable_then_boundary_is_unresolved_not_missing() {
    // CodeRabbit review on #6796: exact rows exist, but neither
    // `out.count_ones()` nor `data.count_ones() / 2` folds from them,
    // so no row says which side of the boundary a test reaches.
    let owner = function(
        "pub fn score(out: u32, data: u32) -> bool {\n    out.count_ones() != data.count_ones() / 2\n}",
    );
    let test = test_with_call("score_boundary", "assert!(score(4, 8));");
    let gathered = boundary_input(
        &owner,
        &probe(
            ProbeFamily::Predicate,
            "out.count_ones() != data.count_ones() / 2",
        ),
        &[&test],
    );

    assert!(
        gathered.activation.missing_discriminators.is_empty(),
        "{:?}",
        gathered.activation.missing_discriminators
    );
    let reason = gathered.unresolved_boundary.unwrap_or_default();
    assert!(
        reason.contains("boundary operands `out.count_ones()` and `data.count_ones() / 2`"),
        "got {reason:?}"
    );
}

#[test]
fn given_offset_of_opaque_constant_then_boundary_is_unresolved_not_missing() {
    // #6671 with gemini's review on #6796: `LIMIT - 2` over a
    // suffixed or hex `LIMIT` has no visible value. It is neither
    // read as 2 nor parsed from a guess, and since naming `LIMIT` is
    // not the offset boundary by identity, no missing input is named.
    for declaration in ["const LIMIT: i32 = 10i32;", "const LIMIT: i32 = 0x10;"] {
        let owner = function("pub fn score(amount: i32) -> bool {\n    amount > LIMIT - 2\n}");
        let mut index = crate::analysis::rust_index::RustIndex::default();
        index.insert_file_only(
            PathBuf::from("src/lib.rs"),
            crate::analysis::facts::FileFacts {
                path: PathBuf::from("src/lib.rs"),
                source: format!("{declaration}\n{}", owner.body).into(),
                ..Default::default()
            },
        );
        let tests = [
            test_with_call("score_boundary", "score(2);"),
            test_with_call("score_boundary", "score(LIMIT);"),
        ];
        let related = tests.iter().collect::<Vec<_>>();
        let gathered = activation_and_boundary_input(
            &probe(ProbeFamily::Predicate, "amount > LIMIT - 2"),
            Some(&owner),
            &related,
            &[],
            None,
            &index,
            false,
            None,
        );
        assert!(
            !has_observed_boundary_equality(&gathered.activation),
            "{declaration}"
        );
        assert!(
            gathered.activation.missing_discriminators.is_empty(),
            "{declaration}: {:?}",
            gathered.activation.missing_discriminators
        );
        let reason = gathered.unresolved_boundary.unwrap_or_default();
        assert!(
            reason.contains("offsets constant `LIMIT`"),
            "{declaration}: got {reason:?}"
        );
    }
}

#[test]
fn given_literal_inputs_off_the_boundary_then_missing_boundary_is_still_reported() {
    // Negative control: exact inputs on one side keep the actionable gap.
    let owner = function("pub fn score(amount: u32) -> bool {\n    10 <= amount\n}");
    let test = test_with_body_calls(
        "assert!(score(20));\nassert!(!score(5));",
        &[(10, "assert!(score(20));"), (11, "assert!(!score(5));")],
    );
    let gathered = boundary_input(
        &owner,
        &probe(ProbeFamily::Predicate, "10 <= amount"),
        &[&test],
    );

    assert_eq!(gathered.unresolved_boundary, None);
    assert_eq!(gathered.activation.missing_discriminators.len(), 1);
    assert_eq!(
        gathered.activation.missing_discriminators[0].value,
        "amount == 10"
    );
    assert!(
        gathered.activation.missing_discriminators[0]
            .reason
            .contains("observed amount values: 20, 5")
    );
}

#[test]
fn given_local_accumulator_boundary_then_boundary_is_unresolved_not_missing() {
    // #6674: `count` grows once per input byte; no row maps it to a
    // test input, so "observed count values: unknown" is not a gap.
    let mut owner = function(
        "pub fn score(hex: &[u8]) -> bool {\n    let mut count = 0;\n    for _ in hex {\n        count += 1;\n        if 16 < count {\n            return true;\n        }\n    }\n    false\n}",
    );
    owner.end_line = 10;
    let mut predicate = probe(ProbeFamily::Predicate, "16 < count");
    predicate.location.line = 5;
    let test = test_with_body_calls(
        "assert!(!score(b\"ff\"));\nassert!(!score(&[b'f'; 16]));\nassert!(score(&[b'f'; 17]));",
        &[
            (10, "assert!(!score(b\"ff\"));"),
            (11, "assert!(!score(&[b'f'; 16]));"),
            (12, "assert!(score(&[b'f'; 17]));"),
        ],
    );
    let gathered = boundary_input(&owner, &predicate, &[&test]);

    assert!(gathered.activation.missing_discriminators.is_empty());
    assert!(
        !owner_input_values(&gathered.activation).contains(&"16"),
        "an array-repeat length is not an input value: {:?}",
        gathered.activation.observed_values
    );
    let reason = gathered.unresolved_boundary.unwrap_or_default();
    assert!(
        reason.contains("boundary operand `count`"),
        "got {reason:?}"
    );

    // With only computed arguments there is no row at all: no missing
    // input is named. `hex` is not a compared operand, so the
    // computed-argument reason stays out of scope, but the compared
    // local `count` is still unreadable (Devin review on #6796).
    let computed_only = test_with_body_calls(
        "assert!(!score(&[b'f'; 16]));",
        &[(10, "assert!(!score(&[b'f'; 16]));")],
    );
    let gathered = boundary_input(&owner, &predicate, &[&computed_only]);
    assert!(gathered.activation.missing_discriminators.is_empty());
    let reason = gathered.unresolved_boundary.unwrap_or_default();
    assert!(
        reason.contains("boundary operand `count`"),
        "got {reason:?}"
    );
}

#[test]
fn given_length_of_string_input_boundary_then_boundary_is_observed_only_when_a_row_lands_on_it() {
    // #6693 abstained on `s.len() < 4`; #9637 folds the length of a
    // literal text argument. "1234" is exactly 4 long, so the boundary
    // equality is observed; with only "123" and "12" no row lands on it
    // and the boundary stays unresolved (never a named gap).
    let owner = function("pub fn score(s: &str) -> bool {\n    s.len() < 4\n}");
    let on_boundary = test_with_body_calls(
        "assert!(!score(\"1234\"));\nassert!(score(\"123\"));",
        &[
            (10, "assert!(!score(\"1234\"));"),
            (11, "assert!(score(\"123\"));"),
        ],
    );
    let gathered = boundary_input(
        &owner,
        &probe(ProbeFamily::Predicate, "s.len() < 4"),
        &[&on_boundary],
    );
    assert!(has_observed_boundary_equality(&gathered.activation));
    assert!(gathered.activation.missing_discriminators.is_empty());

    let wrong_side = test_with_body_calls(
        "assert!(score(\"12\"));\nassert!(score(\"123\"));",
        &[
            (10, "assert!(score(\"12\"));"),
            (11, "assert!(score(\"123\"));"),
        ],
    );
    let gathered = boundary_input(
        &owner,
        &probe(ProbeFamily::Predicate, "s.len() < 4"),
        &[&wrong_side],
    );
    assert!(!has_observed_boundary_equality(&gathered.activation));
    assert!(gathered.activation.missing_discriminators.is_empty());
    let reason = gathered.unresolved_boundary.unwrap_or_default();
    assert!(
        reason.contains("boundary operand `s.len()`"),
        "got {reason:?}"
    );
}

#[test]
fn given_narrow_integer_parameter_arithmetic_then_boundary_stays_unresolved() {
    // `n * 1000` with n = 200 is exact 200000 here but overflows u8 at
    // runtime, so a narrow parameter never resolves a closed form.
    // The u32 control proves the same source and call do credit, so the
    // u8 negatives are not vacuous.
    for (ty, expr, bound, arg, credited) in [
        ("u8", "n * 1000", "5", "200", false),
        ("u8", "n + 100", "300", "200", false),
        ("u32", "n + 100", "300", "200", true),
    ] {
        let source = format!("pub fn score(n: {ty}) -> bool {{\n    {expr} < {bound}\n}}");
        let owner = function(&source);
        let call = format!("assert!(score({arg}));");
        let t = test_with_body_calls(&call, &[(10, &call)]);
        let gathered = boundary_input(
            &owner,
            &probe(ProbeFamily::Predicate, &format!("{expr} < {bound}")),
            &[&t],
        );
        assert_eq!(
            has_observed_boundary_equality(&gathered.activation),
            credited,
            "{source}"
        );
        assert!(gathered.activation.missing_discriminators.is_empty());
    }
}

#[test]
fn given_rebound_parameter_in_local_initializer_then_boundary_is_not_credited() {
    for (source, predicate, call, line, credited) in [
        // Controls: the same shapes without the earlier rebinding credit.
        (
            "pub fn score(x: usize) -> u32 {\n    let y = x * 2;\n    if y == 40 {\n        return 0;\n    }\n    1\n}",
            "y == 40",
            "score(20)",
            3,
            true,
        ),
        (
            "pub fn score(s: &str) -> u32 {\n    let n = s.chars().count();\n    if n == 5 {\n        return 0;\n    }\n    1\n}",
            "n == 5",
            "score(\"abcde\")",
            3,
            true,
        ),
        (
            "pub fn score(mut x: usize) -> u32 {\n    x += 5;\n    let y = x * 2;\n    if y == 12 {\n        return 0;\n    }\n    1\n}",
            "y == 12",
            "score(1)",
            4,
            false,
        ),
        (
            "pub fn score(mut x: usize) -> u32 {\n    x = 10;\n    let y = x * 2;\n    if y == 4 {\n        return 0;\n    }\n    1\n}",
            "y == 4",
            "score(2)",
            4,
            false,
        ),
        (
            "pub fn score(x: usize) -> u32 {\n    let mut t = 0;\n    for x in 0..3 {\n        t += x;\n    }\n    let y = x * 2;\n    if y == 4 {\n        return 0;\n    }\n    1\n}",
            "y == 4",
            "score(2)",
            7,
            false,
        ),
        (
            "pub fn score(x: usize) -> u32 {\n    let x = x + 10;\n    let y = x * 2;\n    if y == 40 {\n        return 0;\n    }\n    1\n}",
            "y == 40",
            "score(20)",
            4,
            false,
        ),
        (
            "pub fn score(s: &str) -> u32 {\n    let s = s.replace(\" \", \"\");\n    let n = s.chars().count();\n    if n == 5 {\n        return 0;\n    }\n    1\n}",
            "n == 5",
            "score(\"a b c d e\")",
            4,
            false,
        ),
        (
            "pub fn score(s: &str) -> u32 {\n    let s = s.trim();\n    let n = s.len();\n    if n == 3 {\n        return 0;\n    }\n    1\n}",
            "n == 3",
            "score(\"  abc \")",
            4,
            false,
        ),
    ] {
        let mut owner = function(source);
        owner.end_line = 12;
        let mut predicate = probe(ProbeFamily::Predicate, predicate);
        predicate.location.line = line;
        let body = format!("assert_eq!({call}, 0);");
        let test = test_with_body_calls(&body, &[(10, &body)]);
        let gathered = boundary_input(&owner, &predicate, &[&test]);
        assert_eq!(
            has_observed_boundary_equality(&gathered.activation),
            credited,
            "{source}"
        );
    }
}

#[test]
fn given_identical_initializer_text_with_rebinding_between_then_boundary_is_not_credited() {
    // Both `let y = x * 2;` statements share text. The second reads the
    // rebound `x` (real y = 6 for score(2)), so `y == 4` must not credit
    // whichever statement the text lookup lands on.
    let mut owner = function(
        "pub fn score(x: usize) -> u32 {\n    let y = x * 2;\n    if y == 9 {\n        return 0;\n    }\n    let x = x + 1;\n    let y = x * 2;\n    if y == 4 {\n        return 1;\n    }\n    2\n}",
    );
    owner.end_line = 12;
    let mut predicate = probe(ProbeFamily::Predicate, "y == 4");
    predicate.location.line = 8;
    let body = "assert_eq!(score(2), 1);".to_string();
    let test = test_with_body_calls(&body, &[(10, &body)]);
    let gathered = boundary_input(&owner, &predicate, &[&test]);
    assert!(!has_observed_boundary_equality(&gathered.activation));
}

/// Whether a boundary row is credited for `score(20)` against `m == 40`
/// when `prefix` is spliced before `let m = n * 2;` (#9774).
fn rebind_shape_credits(prefix: &str) -> Result<bool, String> {
    let source = format!(
        "pub fn score(n: usize) -> u32 {{\n    {prefix}let m = n * 2;\n    if m == 40 {{\n        return 0;\n    }}\n    1\n}}"
    );
    let mut owner = function(&source);
    owner.end_line = 12;
    let line = 1 + source
        .find("if m == 40")
        .map_or(0, |at| source[..at].matches('\n').count());
    let mut predicate = probe(ProbeFamily::Predicate, "m == 40");
    predicate.location.line = line;
    let body = "assert_eq!(score(20), 0);".to_string();
    let test = test_with_body_calls(&body, &[(10, &body)]);
    // Subject first: the parsed owner holds the prefix and the declaration.
    if !owner.body.contains("let m = n * 2;") || !owner.body.contains(prefix.trim()) {
        return Err(format!("owner did not parse the subject: {source}"));
    }
    let gathered = boundary_input(&owner, &predicate, &[&test]);
    Ok(has_observed_boundary_equality(&gathered.activation))
}

#[test]
fn given_pattern_position_rebinding_of_parameter_then_boundary_is_not_credited()
-> Result<(), String> {
    // Each pair shares one shape: the rebinding names `n`, the control
    // names an unrelated `a`. The control must credit (so the subject is
    // parsed and the credit path is live) and the rebinding must not.
    assert!(rebind_shape_credits("")?, "empty prefix");
    // Same line as the declaration: the end-to-end resolver does not read a
    // second `let` on one line at all (abstains), so the guard is pinned
    // directly with a positive control of the same shape.
    for (prefix, rebound) in [("let n = 1; ", true), ("let a = 1; ", false)] {
        let source =
            format!("pub fn score(n: usize) -> u32 {{\n    {prefix}let m = n * 2;\n    m\n}}");
        let owner = function(&source);
        assert!(owner.body.contains(&format!("{prefix}let m = n * 2;")));
        assert_eq!(
            parameter_rebound_before(&owner, "n", 2, "n * 2"),
            rebound,
            "{source}"
        );
    }
    for (rebinding, control) in [
        ("let (n, _) = (7, 0);\n    ", "let (a, _) = (7, 0);\n    "),
        (
            "let Some(n) = Some(7) else {\n        return 0;\n    };\n    ",
            "let Some(a) = Some(7) else {\n        return 0;\n    };\n    ",
        ),
        (
            "let Foo { n, .. } = foo;\n    ",
            "let Foo { a, .. } = foo;\n    ",
        ),
        ("let &n = &7;\n    ", "let &a = &7;\n    "),
        (
            "if let (0..=9, n) = t {\n        drop(n);\n    }\n    ",
            "if let (0..=9, a) = t {\n        drop(a);\n    }\n    ",
        ),
        (
            "let Some((1..=5, n)) = opt else {\n        return 0;\n    };\n    ",
            "let Some((1..=5, a)) = opt else {\n        return 0;\n    };\n    ",
        ),
        (
            "let f = |(n, m)| n + m;\n    ",
            "let f = |(a, b)| a + b;\n    ",
        ),
        ("let f = |&n| n;\n    ", "let f = |&a| a;\n    "),
        (
            "let f = |(Either::Left(n) | Either::Right(n))| n;\n    ",
            "let f = |(Either::Left(a) | Either::Right(a))| a;\n    ",
        ),
        (
            "let f = |Foo { n }| { n };\n    ",
            "let f = |Foo { a }| { a };\n    ",
        ),
        (
            "let f = |(b, n): (u8, [u8; 2])| b;\n    ",
            "let f = |(b, a): (u8, [u8; 2])| b;\n    ",
        ),
        ("let f = |n| n + 1;\n    ", "let f = |a| a + 1;\n    "),
        (
            "match k {\n        Some(n)\n            => 1,\n        None => 2,\n    };\n    ",
            "match k {\n        Some(a)\n            => 1,\n        None => 2,\n    };\n    ",
        ),
        (
            "match k {\n        Some(Foo { n, .. })\n            => 1,\n        None => 2,\n    };\n    ",
            "match k {\n        Some(Foo { a, .. })\n            => 1,\n        None => 2,\n    };\n    ",
        ),
        (
            "match k {\n        Some(Foo {\n            n,\n            ..\n        })\n            => 1,\n        None => 2,\n    };\n    ",
            "match k {\n        Some(Foo {\n            a,\n            ..\n        })\n            => 1,\n        None => 2,\n    };\n    ",
        ),
        (
            "match k {\n        None => { drop(1); }\n        Some(Foo { n, .. })\n            => 1,\n    };\n    ",
            "match k {\n        None => { drop(1); }\n        Some(Foo { a, .. })\n            => 1,\n    };\n    ",
        ),
        (
            "match (x, c) {\n        Some(n)\n            if c == ';' => 1,\n        _ => 2,\n    };\n    ",
            "match (x, c) {\n        Some(a)\n            if c == ';' => 1,\n        _ => 2,\n    };\n    ",
        ),
        (
            "if let ('=', n) = pair {\n        drop(n);\n    }\n    ",
            "if let ('=', a) = pair {\n        drop(a);\n    }\n    ",
        ),
        (
            "match k { Some(n) => 1, None => 2 };\n    ",
            "match k { Some(a) => 1, None => 2 };\n    ",
        ),
        (
            "if let Some(n) = Some(7) {\n        drop(n);\n    }\n    ",
            "if let Some(a) = Some(7) {\n        drop(a);\n    }\n    ",
        ),
        (
            "while let Some(n) = it.next() {\n        drop(n);\n    }\n    ",
            "while let Some(a) = it.next() {\n        drop(a);\n    }\n    ",
        ),
        (
            "for (n, _) in v {\n        drop(n);\n    }\n    ",
            "for (a, _) in v {\n        drop(a);\n    }\n    ",
        ),
        (
            "{\n        let n = 7;\n        drop(n);\n    }\n    ",
            "{\n        let a = 7;\n        drop(a);\n    }\n    ",
        ),
    ] {
        assert!(
            rebind_shape_credits(control)?,
            "control must credit: {control:?}"
        );
        assert!(
            !rebind_shape_credits(rebinding)?,
            "rebinding must not credit: {rebinding:?}"
        );
    }
    Ok(())
}

#[test]
fn given_identical_initializer_text_without_rebinding_then_boundary_is_credited() {
    // Positive control for the duplicate-text negative: the same two
    // `let y = x * 2;` statements with no rebinding between them.
    let mut owner = function(
        "pub fn score(x: usize) -> u32 {\n    let y = x * 2;\n    if y == 9 {\n        return 0;\n    }\n    let y = x * 2;\n    if y == 4 {\n        return 1;\n    }\n    2\n}",
    );
    owner.end_line = 12;
    let mut predicate = probe(ProbeFamily::Predicate, "y == 4");
    predicate.location.line = 7;
    let body = "assert_eq!(score(2), 1);".to_string();
    let test = test_with_body_calls(&body, &[(10, &body)]);
    let gathered = boundary_input(&owner, &predicate, &[&test]);
    assert!(has_observed_boundary_equality(&gathered.activation));
}

#[test]
fn given_literal_row_and_computed_row_then_expression_boundary_is_not_credited() {
    // The `all` guard: one on-boundary literal row plus one computed
    // argument row must stay unresolved (the computed row may sit on
    // the other side).
    let owner = function("pub fn score(s: &str) -> bool {\n    s.len() < 4\n}");
    let test = test_with_body_calls(
        "let word = make();\nassert!(score(\"123\"));\nassert!(score(&word));",
        &[
            (11, "assert!(score(\"123\"));"),
            (12, "assert!(score(&word));"),
        ],
    );
    let gathered = boundary_input(
        &owner,
        &probe(ProbeFamily::Predicate, "s.len() < 4"),
        &[&test],
    );
    // The literal row is off the boundary; the computed row may sit on
    // it, so no missing input is named and the boundary stays unresolved.
    assert!(gathered.activation.missing_discriminators.is_empty());
    assert!(gathered.unresolved_boundary.is_some());
}

#[test]
fn given_equality_guard_on_expression_operand_then_boundary_is_not_credited() {
    // `text.len() == 0` tested only with "": the `< 2` neighbour survives
    // (idiom-result-empty-guard), so an equality guard never credits.
    let owner = function("pub fn score(s: &str) -> bool {\n    s.len() == 0\n}");
    let test = test_with_body_calls("assert!(score(\"\"));", &[(10, "assert!(score(\"\"));")]);
    let gathered = boundary_input(
        &owner,
        &probe(ProbeFamily::Predicate, "s.len() == 0"),
        &[&test],
    );
    assert!(!has_observed_boundary_equality(&gathered.activation));

    // Control: the ordering form of the same guard does credit.
    let ordering = function("pub fn score(s: &str) -> bool {\n    s.len() < 1\n}");
    let one = test_with_body_calls("assert!(score(\"a\"));", &[(10, "assert!(score(\"a\"));")]);
    let gathered = boundary_input(
        &ordering,
        &probe(ProbeFamily::Predicate, "s.len() < 1"),
        &[&one],
    );
    assert!(has_observed_boundary_equality(&gathered.activation));
}

#[test]
fn given_reversed_expression_operands_then_boundary_is_credited() {
    let owner = function("pub fn score(s: &str) -> bool {\n    2 + 2 > s.len()\n}");
    let test = test_with_body_calls(
        "assert!(!score(\"1234\"));\nassert!(score(\"123\"));",
        &[
            (10, "assert!(!score(\"1234\"));"),
            (11, "assert!(score(\"123\"));"),
        ],
    );
    let gathered = boundary_input(
        &owner,
        &probe(ProbeFamily::Predicate, "2 + 2 > s.len()"),
        &[&test],
    );
    assert!(has_observed_boundary_equality(&gathered.activation));
}

#[test]
fn given_empty_input_for_counted_local_then_zero_boundary_is_observed() {
    let mut owner = function(
        "pub fn initials(name: &str) -> String {\n    let letters = name.split_whitespace().count();\n    if letters == 0 {\n        return String::new();\n    }\n    name.to_string()\n}",
    );
    owner.end_line = 7;
    owner.name = "initials".to_string();
    let mut predicate = probe(ProbeFamily::Predicate, "letters == 0");
    predicate.location.line = 3;
    let mut test = test_with_body_calls(
        "assert_eq!(initials(\"\"), \"\");\nassert_eq!(initials(\"Ada Lovelace\"), \"AL\");",
        &[
            (10, "assert_eq!(initials(\"\"), \"\");"),
            (11, "assert_eq!(initials(\"Ada Lovelace\"), \"AL\");"),
        ],
    );
    for call in &mut test.calls {
        call.name = "initials".to_string();
    }
    let gathered = boundary_input(&owner, &predicate, &[&test]);
    assert!(has_observed_boundary_equality(&gathered.activation));
}

#[test]
fn given_counted_local_boundary_then_boundary_is_unresolved_not_missing() {
    // #6693's counted-local shape: `letters` counts the input's words.
    // Tests that pass "Ada Lovelace" and "Grace Hopper" never count zero
    // words, so no row lands on `letters == 0`: ripr abstains instead of
    // naming a missing `letters == 0` input. (A test passing "" would now
    // observe that equality, #9637.)
    let mut owner = function(
        "pub fn initials(name: &str) -> String {\n    let letters = name.split_whitespace().count();\n    if letters == 0 {\n        return String::new();\n    }\n    name.to_string()\n}",
    );
    owner.end_line = 7;
    let mut predicate = probe(ProbeFamily::Predicate, "letters == 0");
    predicate.location.line = 3;
    let test = test_with_body_calls(
        "assert_eq!(initials(\"Grace Hopper\"), \"GH\");\nassert_eq!(initials(\"Ada Lovelace\"), \"AL\");",
        &[
            (10, "assert_eq!(initials(\"Grace Hopper\"), \"GH\");"),
            (11, "assert_eq!(initials(\"Ada Lovelace\"), \"AL\");"),
        ],
    );
    let mut test = test;
    for call in &mut test.calls {
        call.name = "initials".to_string();
    }
    owner.name = "initials".to_string();
    let gathered = boundary_input(&owner, &predicate, &[&test]);

    assert!(
        gathered.activation.missing_discriminators.is_empty(),
        "{:?}",
        gathered.activation.missing_discriminators
    );
    let reason = gathered.unresolved_boundary.unwrap_or_default();
    assert!(
        reason.contains("boundary operand `letters`"),
        "got {reason:?}"
    );
}

#[test]
fn computed_only_call_with_local_counter_boundary_is_unknown_not_weak() {
    // Devin review on #6796: the only owner call passes a computed
    // array (`&[b'f'; 16]`), so no row exists, and the compared `count`
    // is a local counter. The stray length literal 16 must not read as
    // a weak boundary gap: the boundary is unresolved, infection unknown.
    let mut owner = function(
        "pub fn too_long(hex: &[u8]) -> bool {\n    let mut count = 0;\n    for _ in hex {\n        count += 1;\n    }\n    16 < count\n}",
    );
    owner.name = "too_long".to_string();
    owner.end_line = 7;
    let mut predicate = probe(ProbeFamily::Predicate, "16 < count");
    predicate.location.line = 6;
    let mut test = test_with_body_calls(
        "assert!(!too_long(&[b'f'; 16]));",
        &[(10, "assert!(!too_long(&[b'f'; 16]));")],
    );
    for call in &mut test.calls {
        call.name = "too_long".to_string();
    }
    test.literals = vec![LiteralFact {
        line: 10,
        value: "16".to_string(),
    }]
    .into();
    let gathered = boundary_input(&owner, &predicate, &[&test]);
    assert!(gathered.activation.missing_discriminators.is_empty());
    assert!(
        gathered
            .unresolved_boundary
            .as_deref()
            .is_some_and(|reason| reason.contains("boundary operand `count`")),
        "{:?}",
        gathered.unresolved_boundary
    );
    let infection = super::super::infection::infection_evidence_with_boundary_input(
        &predicate,
        &[&test],
        &gathered.activation,
        gathered.unresolved_boundary.as_deref(),
    );
    assert_eq!(
        infection.state,
        StageState::Unknown,
        "{}",
        infection.summary
    );

    // Control: with no owner call at all the operand rule does not
    // fire (no call says the inputs exist but are unreadable).
    let mut uncalled = test.clone();
    uncalled.calls.clear();
    let gathered = boundary_input(&owner, &predicate, &[&uncalled]);
    assert!(
        gathered.unresolved_boundary.is_none(),
        "{:?}",
        gathered.unresolved_boundary
    );
}

#[test]
fn method_call_builder_argument_is_not_credited_end_to_end() {
    // Devin review on #6796 (#6918 case a): `.amount(x.min(10))`
    // passes no 10, so `amount > 10` is not credited.
    let owner = function("pub fn score(amount: u32) -> bool {\n    amount > 10\n}");
    let body = "let request = Request::builder()\n.amount(x.min(10))\n.build();\nassert!(score(request.amount));";
    let mut test = test_with_body_calls(body, &[]);
    test.literals = vec![LiteralFact {
        line: 11,
        value: "10".to_string(),
    }]
    .into();
    let probe = probe(ProbeFamily::Predicate, "amount > 10");
    let gathered = boundary_input(&owner, &probe, &[&test]);
    assert!(owner_input_values(&gathered.activation).is_empty());
    let infection = super::super::infection::infection_evidence_with_boundary_input(
        &probe,
        &[&test],
        &gathered.activation,
        gathered.unresolved_boundary.as_deref(),
    );
    assert_ne!(infection.state, StageState::Yes, "{}", infection.summary);
}

/// RIPR-SPEC-0265 rule 1: the boundary reading of a closure binding
/// over the owner's literal-sequence test inputs.
fn adaptor_boundary(tail: &str, expression: &str, calls: &[&str]) -> ActivationWithBoundaryInput {
    let mut owner = function(&format!(
        "pub fn score(xs: &[i64]) -> usize {{\n    {tail}\n}}"
    ));
    owner.item.has_body = true;
    let body = calls.join("\n");
    let lines = calls
        .iter()
        .enumerate()
        .map(|(offset, call)| (10 + offset, *call))
        .collect::<Vec<_>>();
    let test = test_with_body_calls(&body, &lines);
    boundary_input(&owner, &probe(ProbeFamily::Predicate, expression), &[&test])
}

fn missing_values(gathered: &ActivationWithBoundaryInput) -> Vec<(String, String)> {
    gathered
        .activation
        .missing_discriminators
        .iter()
        .map(|fact| (fact.value.clone(), fact.reason.clone()))
        .collect()
}

/// #8389: each element-run fact names the test file of its own run.
#[test]
fn element_run_facts_name_the_file_of_their_run() {
    let mut owner = function(
        "pub fn score(xs: &[i64]) -> usize {\n    xs.iter().filter(|&&x| x > 0).count()\n}",
    );
    owner.item.has_body = true;
    let in_file = |file: &str, line: usize, call: &str| {
        let mut test = test_with_body_calls(call, &[(line, call)]);
        test.file = PathBuf::from(file);
        test.start_line = line - 1;
        test.end_line = line + 1;
        test
    };
    let a = in_file("tests/a.rs", 11, "assert_eq!(score(&[-1, 0, 3]), 1);");
    let b = in_file("tests/b.rs", 41, "assert_eq!(score(&[0, 7]), 1);");
    let gathered = boundary_input(&owner, &probe(ProbeFamily::Predicate, "x > 0"), &[&b, &a]);
    let file_at = |line: usize| {
        gathered
            .activation
            .observed_values
            .iter()
            .find(|fact| fact.line == line && fact.value == "x == 0")
            .and_then(|fact| fact.file.clone())
    };
    assert_eq!(file_at(11), Some(PathBuf::from("tests/a.rs")));
    assert_eq!(file_at(41), Some(PathBuf::from("tests/b.rs")));
}

/// A boundary that is not one whole plain decimal literal (`0x10`,
/// `1e3`, `10u8`) and not a same-file constant stays unresolved: its
/// leading digits (`0`, `1`, `10`) are not its value.
#[test]
fn adaptor_non_decimal_boundary_stays_unresolved() {
    for (owner, expression, call) in [
        (
            "xs.iter().filter(|&&x| x > 0x10).count()",
            "x > 0x10",
            "assert_eq!(score(&[0, 20]), 1);",
        ),
        (
            "xs.iter().filter(|&&x| x > 0x7f).count()",
            "x > 0x7f",
            "assert_eq!(score(&[0, 200]), 1);",
        ),
        (
            "xs.iter().filter(|&&x| x > 1e3).count()",
            "x > 1e3",
            "assert_eq!(score(&[1, 2000]), 1);",
        ),
        (
            "xs.iter().filter(|&&x| x > 10u8).count()",
            "x > 10u8",
            "assert_eq!(score(&[10, 20]), 1);",
        ),
    ] {
        let gathered = adaptor_boundary(owner, expression, &[call]);
        assert!(
            !has_observed_boundary_equality(&gathered.activation),
            "{expression}"
        );
        assert!(missing_values(&gathered).is_empty(), "{expression}");
    }
    // The decimal control on the same shape is observed.
    let decimal = adaptor_boundary(
        "xs.iter().filter(|&&x| x > 16).count()",
        "x > 16",
        &["assert_eq!(score(&[16, 20]), 1);"],
    );
    assert!(has_observed_boundary_equality(&decimal.activation));
}

#[test]
fn adaptor_element_at_the_boundary_is_an_observed_input() {
    let filter = "xs.iter().filter(|&&x| x > 0).count()";
    let gathered = adaptor_boundary(filter, "x > 0", &["assert_eq!(score(&[-1, 0, 3, 7]), 2);"]);
    assert_eq!(gathered.unresolved_boundary, None);
    assert!(missing_values(&gathered).is_empty());
    assert!(has_observed_boundary_equality(&gathered.activation));
    assert_equality_facts_name_file(&gathered.activation, "tests/score.rs");
    // `**x` under `|x|` is the same element.
    let deref = adaptor_boundary(
        "xs.iter().filter(|x| **x > 0).count()",
        "**x > 0",
        &["assert_eq!(score(&[0]), 0);"],
    );
    assert!(has_observed_boundary_equality(&deref.activation));
}

#[test]
fn adaptor_elements_off_the_boundary_keep_the_missing_discriminator() {
    let filter = "xs.iter().filter(|&&x| x > 0).count()";
    let off = adaptor_boundary(filter, "x > 0", &["assert_eq!(score(&[3, 7]), 2);"]);
    assert_eq!(off.unresolved_boundary, None);
    assert!(!has_observed_boundary_equality(&off.activation));
    let missing = missing_values(&off);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].0, "x == 0");
    assert!(
        missing[0].1.contains("observed x values: 3, 7"),
        "{}",
        missing[0].1
    );
    // An empty slice never runs the closure: still a missing input.
    let empty = adaptor_boundary(filter, "x > 0", &["assert_eq!(score(&[]), 0);"]);
    let missing = missing_values(&empty);
    assert_eq!(missing.len(), 1);
    assert!(missing[0].1.contains("empty sequence"), "{}", missing[0].1);
}

#[test]
fn adaptor_boundary_with_an_unreadable_call_stays_unresolved() {
    let filter = "xs.iter().filter(|&&x| x > 0).count()";
    for unreadable in [
        "assert_eq!(score(&v), 2);",
        "assert_eq!(score(&vec![0; n]), 0);",
        "assert_eq!(score(&[0, n]), 1);",
        // Two owner calls on one line: the `&v` call must not read the
        // first call's `[0]`.
        "assert_eq!(score(&[0]), score(&v));",
    ] {
        let gathered = adaptor_boundary(
            filter,
            "x > 0",
            &["assert_eq!(score(&[0, 3]), 1);", unreadable],
        );
        assert!(
            gathered.unresolved_boundary.is_some(),
            "{unreadable}: pre-0265 reading expected"
        );
        assert!(
            !has_observed_boundary_equality(&gathered.activation),
            "{unreadable}"
        );
        assert!(missing_values(&gathered).is_empty(), "{unreadable}");
    }
    // The same readable call observes `x == 0` on the admitted shape,
    // and nothing outside it: a short-circuit `&&` body, and `map` +
    // `count`, which ignores the closure value.
    let observed = |owner: &str| {
        has_observed_boundary_equality(
            &adaptor_boundary(owner, "x > 0", &["assert_eq!(score(&[0]), 0);"]).activation,
        )
    };
    assert!(observed(filter));
    assert!(!observed("xs.iter().filter(|&&x| x > 0 && x < 9).count()"));
    assert!(!observed("xs.iter().map(|&x| x > 0).count()"));
}

#[test]
fn adaptor_short_circuit_counts_a_boundary_element_only_when_it_decides() {
    let any = "xs.iter().any(|&d| d > 30)";
    // `any` stops at 31: 30 never decides the result.
    let stopped = adaptor_boundary(any, "d > 30", &["assert!(score(&[31, 30]));"]);
    assert!(!has_observed_boundary_equality(&stopped.activation));
    let missing = missing_values(&stopped);
    assert_eq!(missing.len(), 1);
    assert!(missing[0].1.contains("never decides"), "{}", missing[0].1);
    // Every other element is false, so 30 decides.
    let decides = adaptor_boundary(any, "d > 30", &["assert!(!score(&[30, 2]));"]);
    assert!(has_observed_boundary_equality(&decides.activation));
    // `all` stops at the first false element.
    let all = "xs.iter().all(|&d| d > 30)";
    let after_false = adaptor_boundary(all, "d > 30", &["assert!(!score(&[2, 30]));"]);
    assert!(!has_observed_boundary_equality(&after_false.activation));
    let decides = adaptor_boundary(all, "d > 30", &["assert!(!score(&[40, 30]));"]);
    assert!(has_observed_boundary_equality(&decides.activation));
}

#[test]
fn owner_result_field_read_after_a_multibyte_character_does_not_panic() {
    let assertion = "assert_eq!(\n    \"before with spaces/前\".len() , r.total)";
    // The read follows a multi-byte character; it must classify, not panic.
    let _ = reads_owner_result_field(assertion, assertion, ".total", "price");
    let tight = "assert_eq!(前.total, 1)";
    let _ = reads_owner_result_field(tight, tight, ".total", "price");
}

#[test]
fn unicode_identifier_boundaries_on_the_owner_result_read_path() {
    let reads =
        |body: &str, assertion: &str| reads_owner_result_field(body, assertion, ".total", "price");
    // A Unicode-prefixed name is one identifier: `前r` is not `r`.
    let unrelated = "let r = price();
 let 前r = Quote { total: 7 };
 let _ = r;";
    assert!(!reads(unrelated, "assert_eq!(前r.total, 7);"));
    assert!(!reads(unrelated, "assert_eq!(r前.total, 7);"));
    // The same shape in ASCII is the control.
    let ascii = "let r = price();
 let q = Quote { total: 7 };
 let _ = r;";
    assert!(!reads(ascii, "assert_eq!(q.total, 7);"));
    // A Unicode-named receiver bound from the owner credits like ASCII.
    let bound = "let 前r = price();";
    assert!(reads(bound, "assert_eq!(前r.total, 101);"));
    assert!(reads("let r = price();", "assert_eq!(r.total, 101);"));
    // `let` boundary and mention checks use the same identifier rule.
    assert!(!reads("let 前r = price();", "assert_eq!(r.total, 101);"));
    assert!(!reads("let r前 = price();", "assert_eq!(r.total, 101);"));
    // CJK adjacent text does not panic.
    let cjk = "assert_eq!(\"前\".len() + 後.total, 1)";
    let _ = reads(cjk, cjk);
}

#[test]
fn every_mention_but_a_header_or_plain_use_path_is_unread() {
    for (source, count) in [
        ("use crate::add as push_big;", 1),
        ("use crate::{add as push_big, other};", 1),
        ("pub static BIG: fn(&mut Vec<u32>, u32) = add;", 1),
        ("pub const OPS: [fn(&mut Vec<u32>, u32); 1] = [add];", 1),
        ("fn t() { apply(&mut v, add); }", 1),
        ("fn t() { let f = add; }", 1),
        ("fn t() { xs.iter().map(Self::add); }", 1),
        ("fn drop(&mut self) { add(&mut self.0, 20); }", 1),
        ("fn t() { add(&mut v, 4); crate::add (&mut v, 5); }", 2),
        ("use crate::add;", 0),
        ("use crate::{add, other};\nuse std::fmt;", 0),
        ("pub fn add(v: &mut Vec<u32>, x: u32) {}", 0),
        (
            "fn t() { adder(1); add_all(); } // add(v, 1) as push_big",
            0,
        ),
        ("fn t() { let s = \"add(v, 20)\"; }", 0),
        ("#[test]\nfn add() {}", 0),
    ] {
        assert_eq!(unread_mentions(source, "add"), count, "{source}");
    }
}

#[test]
fn a_receiver_call_mutates_only_a_mut_parameter() {
    // #9197: `x.add_assign(5)` changes a `mut` parameter in place, so the
    // name no longer holds the test's input; on an immutable parameter the
    // same shape (`x.abs()`, `x.min(3)`) is a read and keeps the credit.
    // This is the pin for the `receiver_call` guard: it fails with the guard
    // disabled. (Publicly a `mut x` parameter is already unmapped, so the
    // guard is defense-in-depth should `mut` parameters become mappable.)
    let credited = |signature: &str, prelude: &str| {
        let owner = function(&format!(
            "pub fn thr({signature}) -> bool {{\n{prelude}\n    x > 102\n}}"
        ));
        let parameters = vec!["x".to_string()];
        let line = 2 + prelude.lines().count();
        credited_parameter(&owner, &parameters, "x", &Some("x".to_string()), line).is_some()
    };
    for prelude in [
        "    x.add_assign(5);",
        "    x .add_assign (5);",
        "    x\n        .add_assign(5);",
        "    x.saturating_add_assign::<i32>(5);",
    ] {
        assert!(!credited("mut x: i32", prelude), "{prelude}");
        assert!(!credited("mut  x : i32", prelude), "{prelude}");
        // Not mutable: the call cannot change the parameter.
        assert!(credited("x: i32", prelude), "{prelude}");
    }
    for prelude in [
        "    let _ = x.abs();",
        "    let _ = x.min(3);",
        "    let _ = self.x.add(1);",
    ] {
        assert!(credited("x: i32", prelude), "{prelude}");
    }
    // A `mut` parameter read by a method that cannot be a mutation is
    // still declined (fail-closed: the scan does not know the method).
    assert!(!credited("mut x: i32", "    let _ = x.abs();"));
    // A different `mut` parameter does not make `x` mutable.
    assert!(credited("mut y: i32, x: i32", "    x.add_assign(5);"));
}

#[test]
fn a_rebound_or_mutated_parameter_is_not_the_compared_value() {
    // #9197: the operand name matches the parameter, but the owner
    // rebinds or mutates it before line 3, so no input row is its value.
    let rebound = |prelude: &str| {
        let owner = function(&format!(
            "pub fn thr(x: i32) -> bool {{\n{prelude}\n    x > 102\n}}"
        ));
        let parameters = function_parameters(&owner);
        let line = 2 + prelude.lines().count();
        credited_parameter(&owner, &parameters, "x", &Some("x".to_string()), line)
    };
    for prelude in [
        "    let x = x * 2;",
        "    let mut x = x;",
        "    x += 5;",
        "    x = x + 5;",
        "    for x in 0..3 { let _ = x; }",
        "    let (x, _) = (x + 5, 0);",
        "    if let Some(x) = Some(1) { let _ = x; }",
        "    let _ = Some(1).map(|x| x + 5);",
        "    let _ = match Some(1) { Some(x) => x, None => 0 };",
        "    let _ = matches!(Some(1), Some(x) if x > 0);",
        "    let _ = foo(&mut x);",
        "    let _ = match Some(1) { Some(x) if x > 0 => x, _ => 0 };",
        "    (x, y) = (y, x);",
        "    match y {\n        0 => a + 1,\n        x => 1,\n    };",
        "    match y {\n        0 => -1,\n        x => 1,\n    };",
        "    match y {\n        0 => a * b,\n        x => 1,\n    };",
        "    match y {\n        0 => !a,\n        x => 1,\n    };",
        "    match y {\n        0 => a < b,\n        x => 1,\n    };",
        "    match y {\n        0 => a == b,\n        x => 1,\n    };",
        "    match y {\n        0 => f(a)?,\n        x => 1,\n    };",
        "    match y {\n        0 => a.b,\n        x => 1,\n    };",
        "    match y {\n        0 => 1.5,\n        x => 1,\n    };",
        "    match y {\n        0 => 1_u8..2,\n        x => 1,\n    };",
        "    match y {\n        0 => vec![1],\n        x => 1,\n    };",
        "    match y {\n        0 => return,\n        x => 1,\n    };",
        "    match y {\n        0 => if a { 1 } else { 2 },\n        x => 1,\n    };",
        "    match y {\n        0 => 5 - 1,\n        x => 1,\n    };",
        "    match y {\n        0 => match z {\n            Z => 1,\n            _ => 2,\n        },\n        x => 1,\n    };",
        "    match y {\n        0 => match z { Z => 1, _ => 2 },\n        x => 1,\n    };",
        "    match y {\n        0 => a + 1\n        ,\n        x => 1,\n    };",
        "    match y {\n        Some(x) if x == 3 =>",
        "    match y {\n        Some(x) if x >= 3 =>",
        "    match y {\n        Some(\n            x\n        ) if y != 3 =>",
        "    match y {\n        (a, x) if a == 1 =>",
        "    match y {\n        Some(x)\n            if a == 1 =>",
        "    match y {\n        x @ 1..=5 =>",
        "    match y {\n        Some(x @ 1..=5) =>",
        "    match y {\n        S { f: x } =>",
        "    match y {\n        S { x } =>",
        "    match y {\n        S { x, .. } =>",
        "    match y {\n        Foo::Bar { x: 1, y: x } =>",
        "    match y {\n        Or(x)\n            if x == 3 =>",
        "    match y {\n        A => 1,\n        Some(x) if foo(x, 1) =>",
        "    match y {\n        A => { 1 }\n        x =>",
        "    let _ = x;\n    match (y, 0) {\n        (\n            x,\n            _\n        )\n        => {",
        "    let _ = x;\n    match [y, 0] {\n        [\n            x,\n            _\n        ]\n        => {",
        "    let _q = b'\"';\n    let mut x = x;\n    x += 5;",
        "    let _ = match y {\n        x\n        => {\n            x > 101\n        }\n    };",
        "    let _q = '\"';\n    let x = x + 5;",
        "    [x, ..] = [1, 2];",
        "    let _ = match x { 0 => 1, _ => 2 };\n    let _ = match o {\n        x => x > 101,\n    };",
    ] {
        assert_eq!(rebound(prelude), None, "{prelude}");
    }
    // Controls: unrelated names, fields, comparisons and a path segment
    // do not decline the parameter.
    for prelude in [
        // A bare first-arm binder of the scrutinee's own name binds the same value.
        "    let _ = match x {\n        x if 0 > x => -1,\n        _ => 1,\n    };",
        "    let y = 7;",
        "    let point = (1, 2);\n    let _ = point.0 <= 3 && x <= 3;",
        "    let _ = self.x;",
        "    let _ = m::x();",
        "    let _ = x == 3;",
        "    let _ = Foo { x: x };",
        "    let _ = x >= y;",
        "    match y {\n        _ => x + 1,\n    };",
        "    match y {\n        0 => a + 1,\n        _ => x * 2,\n    };",
        "    match y {\n        0 => a,\n        _ => foo(a, x),\n    };",
        "    match y {\n        Some(v) if v > x =>",
        "    match y {\n        Some(v) if foo(x, 1) =>",
        "    match y {\n        A => x,\n        B =>",
        "    match y {\n        A => foo(x, 1),\n        B =>",
        "    match y {\n        A => {\n            x\n        }\n        B if y =>",
        "    let _ = match o {\n        Some(v) => x\n            + v,\n        None => 0,\n    };",
        "    let _s = \"let x = 1;\"; // let x = 2",
        "    let _ = match x { 0 => 1, _ => 2 };",
        "    let _ = match o { Some(v) => x, None => 0 };",
        "    let _ = match o {\n        Some(v) => x + v,\n        None => x,\n    };",
    ] {
        assert_eq!(rebound(prelude), Some("x".to_string()), "{prelude}");
    }
    // A rebinding after the compared line is not before it.
    let later = function("pub fn thr(x: i32) -> bool {\n    x > 102\n    let x = 1;\n}");
    let parameters = function_parameters(&later);
    assert_eq!(
        credited_parameter(&later, &parameters, "x", &Some("x".to_string()), 2),
        Some("x".to_string())
    );
}

#[test]
fn rebound_answers_are_reused_per_requested_name_set() {
    // #10977: the whole-index rebound scan is memoized per
    // requested name set, so repeated probes of one analysis share
    // the first scan instead of walking the corpus per probe.
    use crate::analysis::classify::macro_names_rebound;
    let mut index = crate::analysis::rust_index::RustIndex::default();
    for (number, source) in [
        "pub fn score(amount: i32) -> bool {\n    amount > 10\n}\n",
        "#[test]\nfn score_boundary() {\n    assert!(score(20));\n    assert!(!score(5));\n}\n",
    ]
    .iter()
    .enumerate()
    {
        index.insert_file_only(
            PathBuf::from(format!("src/file{number}.rs")),
            crate::analysis::facts::FileFacts {
                path: PathBuf::from(format!("src/file{number}.rs")),
                source: (*source).into(),
                ..Default::default()
            },
        );
    }
    let scans = || index.call_identity_memos.rebound_scan_count();
    assert_eq!(scans(), 0);
    // The first query scans; repeats, probe-scale repeats and a
    // reordered spelling of the same set all reuse the one scan.
    let rebound = ["assert", "assert_eq", "assert_ne"];
    assert!(!macro_names_rebound(&index, &rebound));
    assert_eq!(scans(), 1);
    for _ in 0..8 {
        assert!(!macro_names_rebound(&index, &rebound));
    }
    assert!(!macro_names_rebound(
        &index,
        &["assert_ne", "assert_eq", "assert"]
    ));
    assert_eq!(scans(), 1, "repeated probes must not rescan");
    // A different requested set is its own entry: one more scan,
    // then reuse again.
    assert!(!macro_names_rebound(
        &index,
        &["assert", "assert_eq", "assert_ne", "println"]
    ));
    assert_eq!(scans(), 2);
    assert!(!macro_names_rebound(
        &index,
        &["println", "assert_ne", "assert_eq", "assert"]
    ));
    assert_eq!(scans(), 2);
}

#[test]
fn a_repeat_check_reads_only_the_edited_file_for_rebound_macros() -> Result<(), String> {
    // #11613: a check after a one-line edit parsed every file that may bind
    // an assertion macro, once per name set asked. Each check has its own
    // index, so only the stored scans can spare the unchanged files.
    use crate::analysis::syntax::take_binding_free_index_count;
    let root = std::env::temp_dir().join(format!(
        "ripr-rebound-reuse-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let check = |files: &[&str]| {
        let mut index = crate::analysis::rust_index::RustIndex::default();
        index.drop_in_manifests = crate::analysis::facts::drop_in::DropInManifests::new(&root);
        for (number, source) in files.iter().enumerate() {
            let path = PathBuf::from(format!("src/file{number}.rs"));
            index.insert_file_only(
                path.clone(),
                crate::analysis::facts::FileFacts {
                    path,
                    source: (*source).into(),
                    ..Default::default()
                },
            );
        }
        let _ = take_binding_free_index_count();
        let rebound = macro_names_rebound(&index, &["assert", "assert_eq"]);
        (rebound, take_binding_free_index_count())
    };
    let wrapper = "macro_rules! check { ($e:expr) => { assert!($e) }; }\n#[test]\nfn t() { check!(1 == 1); }\n";
    let other = "macro_rules! same { ($e:expr) => { assert_eq!($e, 1) }; }\n#[test]\nfn u() { same!(1); }\n";
    let edited = "macro_rules! check { ($e:expr) => { assert!($e) }; }\n#[test]\nfn t() { check!(2 == 2); }\n";
    let rebinds = "macro_rules! assert { ($e:expr) => {}; }\n";
    let first = check(&[wrapper, other]);
    let repeat = check(&[wrapper, other]);
    let after_edit = check(&[edited, other]);
    let after_rebind = check(&[wrapper, rebinds]);
    let rebind_again = check(&[wrapper, rebinds]);
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(first, (false, 2));
    assert_eq!(repeat, (false, 0));
    assert_eq!(after_edit, (false, 1));
    // The stored answers still tell a file that rebinds the name.
    assert_eq!(after_rebind, (true, 1));
    assert_eq!(rebind_again, (true, 0));
    Ok(())
}

#[test]
fn rebound_memo_keeps_binding_detection_behavior() {
    // #10977: the memoized answer reports the same binding a fresh
    // scan would: a `macro_rules!` rebinding the name is rebound,
    // and replacing the file on the same index (a rebuilt analysis)
    // clears the memo and recomputes.
    use crate::analysis::classify::macro_names_rebound;
    let mut index = crate::analysis::rust_index::RustIndex::default();
    let insert = |index: &mut crate::analysis::rust_index::RustIndex, source: &str| {
        index.insert_file_only(
            PathBuf::from("src/lib.rs"),
            crate::analysis::facts::FileFacts {
                path: PathBuf::from("src/lib.rs"),
                source: source.into(),
                ..Default::default()
            },
        );
    };
    insert(&mut index, "macro_rules! assert {\n    () => {};\n}\n");
    assert!(macro_names_rebound(&index, &["assert"]));
    assert!(macro_names_rebound(&index, &["assert"]));
    assert_eq!(index.call_identity_memos.rebound_scan_count(), 1);
    // Replacing the file clears the memo, so the same index recomputes
    // instead of serving the rebound answer for the clean sources.
    // The counter reaching 1 proves the clear reset the memo (a stale
    // entry would skip the scan and stay at 0); the clean `false` value
    // proves the post-replacement query recomputed on the new sources
    // (a stale entry would still answer `true`). The repeat query then
    // proves reuse-after-recompute holds at 1. The clean-index control
    // in the reuse test above reads the same macro-free shape as
    // unbound, fixing the expected value.
    insert(&mut index, "pub fn score() -> bool {\n    1 > 0\n}\n");
    assert!(!macro_names_rebound(&index, &["assert"]));
    assert_eq!(index.call_identity_memos.rebound_scan_count(), 1);
    assert!(!macro_names_rebound(&index, &["assert"]));
    assert_eq!(index.call_identity_memos.rebound_scan_count(), 1);
}

/// An index holding `sources` as `src/file<n>.rs`, in order.
fn rebound_scan_index(sources: &[&str]) -> crate::analysis::rust_index::RustIndex {
    let mut index = crate::analysis::rust_index::RustIndex::default();
    for (number, source) in sources.iter().enumerate() {
        index.insert_file_only(
            PathBuf::from(format!("src/file{number}.rs")),
            crate::analysis::facts::FileFacts {
                path: PathBuf::from(format!("src/file{number}.rs")),
                source: (*source).into(),
                ..Default::default()
            },
        );
    }
    index
}

#[test]
fn primed_rebound_scans_hold_the_in_line_answers_and_are_not_rerun() {
    // #21592: the priming scan reads every file once for the fixed name
    // sets and folds them in index order; each memo entry must be what the
    // first asking probe would have computed in line.
    use super::{
        ASSERTION_MACROS, INPUT_ASSERTION_MACROS, names_rebound_sites, prime_rebound_scans,
    };
    let include = "include!(concat!(env!(\"OUT_DIR\"), \"/generated.rs\"));\npub fn score(amount: i32) -> bool {\n    amount > 10\n}\n";
    let clean = "#[test]\nfn score_boundary() {\n    assert!(score(20));\n}\n";
    let rebinding = "macro_rules! assert {\n    () => {};\n}\n";
    let keys: [(bool, &[&str]); 5] = [
        (
            false,
            &crate::analysis::classify::owner_pin::ADMITTED_ASSERTION_MACROS,
        ),
        (false, &INPUT_ASSERTION_MACROS),
        (true, &INPUT_ASSERTION_MACROS),
        (true, &ASSERTION_MACROS),
        (false, &ASSERTION_MACROS),
    ];
    // Expansion-only sites; a site that rebinds anywhere after one (the
    // fold stops there and keeps the earlier file); one before (the fold
    // never reaches the include); no site at all.
    let corpora: [(&[&str], &str); 4] = [
        (
            &[include, clean, include],
            "anywhere: false, expansion: {(\"src/file0.rs\", false), (\"src/file2.rs\", false)}",
        ),
        (
            &[include, clean, rebinding, include],
            "anywhere: true, expansion: {(\"src/file0.rs\", false)}",
        ),
        (&[rebinding, include], "anywhere: true, expansion: {}"),
        (&[clean], "anywhere: false, expansion: {}"),
    ];
    // 600 files span three priming batches: the name sets settle in the
    // second batch (`file450`), so nothing of the third (`file599`) is kept.
    let mut spread = vec![clean; 600];
    spread[0] = include;
    spread[599] = include;
    let mut settles_mid_way = spread.clone();
    settles_mid_way[450] = rebinding;
    let corpora = corpora.into_iter().chain([
        (
            spread.as_slice(),
            "anywhere: false, expansion: {(\"src/file0.rs\", false), (\"src/file599.rs\", false)}",
        ),
        (
            settles_mid_way.as_slice(),
            "anywhere: true, expansion: {(\"src/file0.rs\", false)}",
        ),
    ]);
    for (sources, expected) in corpora {
        let in_line = rebound_scan_index(sources);
        let primed = rebound_scan_index(sources);
        prime_rebound_scans(&primed);
        let after_priming = primed.call_identity_memos.rebound_scan_count();
        // One entry per primed name set, and the module-resolving
        // input-assertion scan only where the unresolved one found a site.
        let second_pass = expected != "anywhere: false, expansion: {}";
        assert_eq!(after_priming, 4 + usize::from(second_pass));
        for (resolve, names) in keys {
            let want = format!("{:?}", names_rebound_sites(&in_line, names, resolve));
            assert_eq!(
                format!("{:?}", names_rebound_sites(&primed, names, resolve)),
                want,
                "resolve={resolve} names={names:?}"
            );
            assert_eq!(want, format!("ReboundSites {{ {expected} }}"));
        }
        // Asking never rescans a primed key; the second-pass key is the only
        // one left to scan on demand, and only where priming skipped it.
        assert_eq!(primed.call_identity_memos.rebound_scan_count(), 5);
        assert_eq!(in_line.call_identity_memos.rebound_scan_count(), 5);
    }
}

#[test]
fn primed_rebound_scans_keep_each_module_edge_reading() {
    // #21592: a `#[macro_use]` module counts as binding every name until
    // the composition resolves it to an indexed file (#17911), so the two
    // readings of one name set differ here. Priming must fill each entry
    // with its own reading.
    use super::{ASSERTION_MACROS, names_rebound_sites, prime_rebound_scans};
    use crate::analysis::facts::{SourceRoleProvenanceEdge, SourceRoleProvenanceEdgeKind};
    let build = || {
        let mut index = rebound_scan_index(&[
            "#[macro_use]\nmod helpers;\n",
            "pub fn score(amount: i32) -> bool {\n    amount > 10\n}\n",
        ]);
        index.execution_module_parents = Some(
            [(
                PathBuf::from("src/file1.rs"),
                vec![SourceRoleProvenanceEdge {
                    kind: SourceRoleProvenanceEdgeKind::Module,
                    parent: PathBuf::from("src/file0.rs"),
                    child: PathBuf::from("src/file1.rs"),
                    declaration: "mod helpers;".to_string(),
                    line: 2,
                    requires_test: false,
                    block_level: false,
                }],
            )]
            .into_iter()
            .collect(),
        );
        index
    };
    let in_line = build();
    let primed = build();
    prime_rebound_scans(&primed);
    let read = |index: &crate::analysis::rust_index::RustIndex, resolve| {
        format!(
            "{:?}",
            names_rebound_sites(index, &ASSERTION_MACROS, resolve)
        )
    };
    assert_eq!(
        read(&in_line, false),
        "ReboundSites { anywhere: true, expansion: {} }"
    );
    assert_eq!(
        read(&in_line, true),
        "ReboundSites { anywhere: false, expansion: {} }"
    );
    assert_eq!(read(&primed, false), read(&in_line, false));
    assert_eq!(read(&primed, true), read(&in_line, true));
    // The unresolved input-assertion scan found the module, so the second
    // pass primed its module-resolving twin, with that twin's own reading.
    let input = |index: &crate::analysis::rust_index::RustIndex, resolve| {
        format!(
            "{:?}",
            names_rebound_sites(index, &super::INPUT_ASSERTION_MACROS, resolve)
        )
    };
    assert_eq!(primed.call_identity_memos.rebound_scan_count(), 5);
    assert_eq!(
        input(&primed, true),
        "ReboundSites { anywhere: false, expansion: {} }"
    );
    assert_eq!(input(&primed, true), input(&in_line, true));
    assert_eq!(input(&primed, false), input(&in_line, false));
    assert_eq!(primed.call_identity_memos.rebound_scan_count(), 5);
}

#[test]
fn workers_that_miss_one_rebound_key_together_scan_once() {
    // #21592: four classify workers that asked for one name set together
    // each walked the corpus. The first now computes and the rest wait.
    let memos = crate::analysis::classify::CallIdentityMemos::default();
    let computed = std::sync::atomic::AtomicUsize::new(0);
    let together = std::sync::Barrier::new(4);
    let key = || (false, vec!["assert".to_string()]);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                together.wait();
                let sites = memos.macro_rebound(key(), || {
                    computed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    super::ReboundSites::default()
                });
                assert!(sites.is_empty());
            });
        }
    });
    assert_eq!(computed.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(memos.rebound_scan_count(), 1);
    // Another key is its own computation.
    memos.macro_rebound(
        (true, vec!["assert".to_string()]),
        super::ReboundSites::default,
    );
    assert_eq!(memos.rebound_scan_count(), 2);
}

#[test]
fn single_comparison_reads_one_operator_and_its_operands() {
    // #18641: the operator-edit reader takes exactly one comparison; a
    // chain, a shift, an arrow or a second comparison is not one.
    assert_eq!(
        single_comparison("left <= right"),
        Some(("<=", "left".to_string(), "right".to_string()))
    );
    assert_eq!(
        single_comparison("x == 10"),
        Some(("==", "x".to_string(), "10".to_string()))
    );
    assert_eq!(single_comparison("a < b && b < c"), None);
    assert_eq!(single_comparison("a == b || a == c"), None);
    assert_eq!(single_comparison("a << 2 == b"), None);
    assert_eq!(single_comparison("a < b < c"), None);
    assert_eq!(single_comparison("left + right"), None);
}

#[test]
fn operator_edit_rows_at_equality_needs_a_row_off_equality() {
    // #18641: `left == right` to `left <= right` differs only where
    // `left < right`. Inputs at equality leave it unseparated; one row off
    // equality separates; a path-qualified call is not read as a row.
    let owner = function("pub fn score(left: u32, right: u32) -> bool {\n    left <= right\n}");
    let mut view = probe(ProbeFamily::Predicate, "left <= right");
    view.before = Some("left == right".to_string());
    let read = |calls: &[(usize, &str)]| {
        let body = calls
            .iter()
            .map(|(_, text)| format!("    assert!({text});"))
            .collect::<Vec<_>>()
            .join("\n");
        let test = test_with_body_calls(&format!("fn t() {{\n{body}\n}}"), calls);
        operator_edit_rows_at_equality(&view, &owner, &[&test])
    };
    assert_eq!(
        read(&[(11, "score(2, 2)"), (12, "score(7, 7)")]),
        Some(OperatorEditRows::Unseparated)
    );
    assert!(matches!(
        read(&[(11, "score(2, 2)"), (12, "score(1, 2)")]),
        Some(OperatorEditRows::Separates(_))
    ));
    assert_eq!(read(&[(11, "mylib::score(1, 2)")]), None);
    // `<` to `<=` disagrees at equality, so this reader has nothing to say.
    let mut strict = view.clone();
    strict.before = Some("left < right".to_string());
    let test = test_with_body_calls(
        "fn t() {\n    assert!(score(2, 2));\n}",
        &[(11, "score(2, 2)")],
    );
    assert_eq!(
        operator_edit_rows_at_equality(&strict, &owner, &[&test]),
        None
    );
}

#[test]
fn split_top_level_args_keeps_char_literals_whole_and_leaves_lifetimes() {
    for (text, expected) in [
        (r#"',', "punctuation""#, vec!["','", r#""punctuation""#]),
        (r#"b',', b')', '(', 1"#, vec!["b','", "b')'", "'('", "1"]),
        (
            r#"'"', '\'', '\\', '\u{2C}', 1"#,
            vec![r#"'"'"#, r#"'\''"#, r#"'\\'"#, r#"'\u{2C}'"#, "1"],
        ),
        (
            r#"'\u{0_0_0_0_0_0_0_2C}', 1"#,
            vec![r#"'\u{0_0_0_0_0_0_0_2C}'"#, "1"],
        ),
        (
            "x as &'a str, Held::<'static>(y), z",
            vec!["x as &'a str", "Held::<'static>(y)", "z"],
        ),
        ("first::<'a,'b>, ','", vec!["first::<'a", "'b>", "','"]),
    ] {
        assert_eq!(split_top_level_args(text), expected, "{text}");
    }
}

#[test]
fn a_tuple_field_index_is_not_a_visible_operand() {
    // #20424
    for projection in ["p.1", "self.0", "pair().1", "rows[0].1", "p.0.1", "(p).0"] {
        assert!(visible_operand(projection, None).is_none(), "{projection}");
    }
    for literal in ["10", "1.0", "-1.5"] {
        assert!(visible_operand(literal, None).is_some(), "{literal}");
    }
}

#[test]
fn split_top_level_args_keeps_raw_strings_whole() {
    for (text, expected) in [
        (r##"r#"'"'"'"#, 1"##, vec![r##"r#"'"'"'"#"##, "1"]),
        (
            r##"shell_quote("it's"), r#"'it'"'"'s'"#"##,
            vec![r#"shell_quote("it's")"#, r##"r#"'it'"'"'s'"#"##],
        ),
        (
            r###"br##"a"#,"##, b','"###,
            vec![r###"br##"a"#,"##"###, "b','"],
        ),
        (r#"r"a\", ",""#, vec![r#"r"a\""#, r#"",""#]),
    ] {
        assert_eq!(split_top_level_args(text), expected, "{text}");
    }
}
