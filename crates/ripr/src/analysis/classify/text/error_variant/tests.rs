#![cfg(not(ripr_lib_test_skip = "analysis::classify::text"))]
use super::*;

#[test]
fn changed_error_variant_is_opaque_when_the_two_readers_disagree() {
    assert_eq!(
        changed_error_variant("let v = x.map(|_| Err(E::V)).ok_or(E::W)?;"),
        None
    );
    assert_eq!(
        changed_error_variant("let v = x.map(|_| Err(E::V)).ok_or(E::V)?;").as_deref(),
        Some("E::V")
    );
    assert_eq!(
        changed_error_variant("return Err(E::V);").as_deref(),
        Some("E::V")
    );
    assert_eq!(
        changed_error_variant("let v = x.ok_or(E::W)?;").as_deref(),
        Some("E::W")
    );
    // `.ok_or` beside an `Err(..)` with a different variant, where the
    // ok_or reader itself refuses the shape.
    assert_eq!(
        changed_error_variant("let v = Err(E::V).or_else(|_| x.ok_or(E::W))?;"),
        None
    );
    assert_eq!(
        changed_error_variant("let v = x.ok_or(E::W).and(Err(E::V))?;"),
        None
    );
    assert_eq!(
        changed_error_variant("let v = Err(E::V).or_else(|_| x.ok_or(E::V))?;").as_deref(),
        Some("E::V")
    );
}

#[test]
fn err_constructor_must_be_a_whole_code_segment() {
    for text in [
        "return Err(E::V);",
        "return Result::Err(E::V);",
        "return Err::<i64, E>(E::V);",
        "return std::result::Result::Err::<i64, E>(E::V);",
    ] {
        assert!(spells_result_err(text), "{text}");
        assert_eq!(exact_error_variant(text).as_deref(), Some("E::V"), "{text}");
    }
    for text in [
        "return MyErr::<E>(E::V);",
        "return MyErr(E::V);",
        "return My\u{301}Err::<E>(E::V);",
        "return Ok(0); // was Err(E::V)",
        "return Ok(\"Err::<(), E>(E::V)\");",
        "return Ok(0); /* Err(E::V) */",
        // #7130 review: a quote inside a comment is no string
        // delimiter, so it must not trip the unbalanced-fragment
        // fallback and let the comment's spelling bind the identity.
        "return Ok(0); // diagnostic \" Err(E::V)",
        "/* \"note */ return Ok(0); /* Err(E::V) */",
    ] {
        assert!(!spells_result_err(text), "{text}");
        assert_eq!(exact_error_variant(text), None, "{text}");
    }
    // Rust whitespace before `Err` is no identifier.
    assert!(spells_result_err("return\u{2028}Err(E::V);"));
    // A fragment closing a string begun on an earlier line is read as
    // written rather than with an inverted mask.
    assert_eq!(
        exact_error_variant("second\", Err(E::V))").as_deref(),
        Some("E::V")
    );
    // The first code occurrence wins even after a commented one.
    assert_eq!(
        exact_error_variant("/* Err(E::W) */ return Err(E::V);").as_deref(),
        Some("E::V")
    );
}

#[test]
fn question_mark_error_variant_reads_ok_or_and_ok_or_else() {
    for text in [
        "let d = digit(c).ok_or(CodeError::NotDigit)?;",
        "let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;",
        "digit(c).ok_or( CodeError::NotDigit )?",
        "let x = s.chars().find(|c| c.is_ascii()).ok_or(CodeError::NotDigit)?;",
    ] {
        assert_eq!(
            question_mark_error_variant(text).as_deref(),
            Some("CodeError::NotDigit"),
            "{text}"
        );
    }
    assert_eq!(
        question_mark_error_variant("let n = v.first().ok_or(E::Wrap(1))?;").as_deref(),
        Some("E::Wrap")
    );
    assert_eq!(
        question_mark_error_variant("i.checked_sub(5).ok_or(ParseError::Syntax(i))").as_deref(),
        Some("ParseError::Syntax")
    );
    assert_eq!(
        question_mark_error_variant("slot.ok_or(ConfigError::MissingLine { line: idx })?")
            .as_deref(),
        Some("ConfigError::MissingLine")
    );
}

#[test]
fn question_mark_error_variant_refuses_every_other_shape() {
    for text in [
        // Bound without `?`: the conversion is stored, not a tail return.
        "let d = digit(c).ok_or(CodeError::NotDigit);",
        // `?` not on the ok_or call, or the statement continues.
        "let d = digit(c).ok_or(CodeError::NotDigit).map(f)?;",
        "let d = digit(c).ok_or(CodeError::NotDigit)?.value;",
        // Inside a call argument or a closure.
        "let v = Ok(digit(c).ok_or(CodeError::NotDigit)?);",
        "let f = |c| digit(c).ok_or(CodeError::NotDigit)?;",
        // Argument is not one qualified variant path.
        "let d = digit(c).ok_or(make_error())?;",
        "let d = digit(c).ok_or(NotDigit)?;",
        "let d = digit(c).ok_or(CodeError::NotDigit.into())?;",
        "let d = digit(c).ok_or_else(|c| CodeError::NotDigit)?;",
        "let d = digit(c).ok_or_else(make_error)?;",
        // Two conversions on one line.
        "let d = a.ok_or(E::A)?.b().ok_or(E::B)?;",
    ] {
        assert_eq!(question_mark_error_variant(text), None, "{text}");
    }
}

#[test]
fn exact_error_variant_reads_first_variant_inside_result_error() {
    assert_eq!(
        exact_error_variant("return Err(AuthError::RevokedToken);").as_deref(),
        Some("AuthError::RevokedToken")
    );
}

#[test]
fn exact_error_variant_reads_turbofish_and_qualified_constructors() {
    assert_eq!(
        exact_error_variant("return Err::<i64, PayError>(PayError::Insufficient);").as_deref(),
        Some("PayError::Insufficient")
    );
    assert_eq!(
        exact_error_variant("return Result::Err(PayError::Insufficient);").as_deref(),
        Some("PayError::Insufficient")
    );
    assert_eq!(
        exact_error_variant("return Err::<Vec<u8>, E>(E::Bad);").as_deref(),
        Some("E::Bad")
    );
    assert_eq!(exact_error_variant("let x = Err::<u8, E>;"), None);
}

#[test]
fn exact_error_variant_reads_through_a_box_new_wrapper() {
    for text in [
        "return Err(Box::new(ParseError::InvalidData));",
        "return Err(std::boxed::Box::new(ParseError::InvalidData));",
        "return Err(Box::new(Box::new(ParseError::InvalidData)));",
        "return Err(Box::new(ParseError::InvalidData { reason }));",
    ] {
        assert_eq!(
            exact_error_variant(text).as_deref(),
            Some("ParseError::InvalidData"),
            "{text}"
        );
    }
}

#[test]
fn exact_error_variant_keeps_other_wrappers_opaque() {
    // `.into()` and `From` may map the variant to another type's, and a
    // box that does not span the whole payload is not a plain box.
    for text in [
        "return Err(ParseError::InvalidData.into());",
        "return Err(Box::new(ParseError::InvalidData).into());",
        "return Err(Box::new(ParseError::InvalidData) as Box<dyn Error>);",
        "return Err(Wrapper::new(ParseError::InvalidData));",
    ] {
        let variant = exact_error_variant(text);
        assert_ne!(variant.as_deref(), Some("Wrapper::new"), "{text}");
    }
    assert_eq!(
        unboxed_error_expression("Box::new(a).into()"),
        "Box::new(a).into()"
    );
    assert_eq!(unboxed_error_expression("Box::new(a)"), "a");
}

#[test]
fn exact_error_variant_returns_none_without_result_error() {
    assert_eq!(exact_error_variant("return Ok(value);"), None);
}

#[test]
fn exact_error_variant_preserves_outer_nested_constructor() {
    assert_eq!(
        exact_error_variant("return Err(SomeError::Wrap(Inner::Value));").as_deref(),
        Some("SomeError::Wrap")
    );
}

/// #18602: the payload line of a multi-line `Err(..)` reads its enclosing
/// construction; a later line of the payload, a computed payload and a line
/// outside any `Err` call do not.
#[test]
fn enclosing_err_construction_reads_the_payload_line_only() {
    let body = "pub fn pay(amount: u32) -> Result<u32, PayError> {\n    if amount > 1000 {\n        return Err(\n            PayError::Code(8),\n        );\n    }\n    if amount == 1 {\n        return Err::<u32, PayError>(\n            PayError::Other,\n        );\n    }\n    if amount == 2 {\n        return Err(match amount {\n            2 => PayError::Other,\n            _ => PayError::Code(1),\n        });\n    }\n    Ok(amount)\n}";
    // The owner starts on file line 10.
    let read = |line: usize, text: &str| enclosing_err_construction(body, 10, line, text);
    assert_eq!(
        read(13, "PayError::Code(8),").as_deref(),
        Some("Err(\n            PayError::Code(8),\n        )")
    );
    assert_eq!(
        read(18, "PayError::Other,").as_deref(),
        Some("Err::<u32, PayError>(\n            PayError::Other,\n        )")
    );
    // A line inside a computed payload names no single variant.
    assert_eq!(read(23, "2 => PayError::Other,"), None);
    // A line outside every `Err` call, and the line that opens the call.
    assert_eq!(read(27, "Ok(amount)"), None);
    assert_eq!(read(12, "return Err("), None);
    // A changed line that does not start with the constructed variant.
    assert_eq!(read(13, "other(PayError::Code(8)),"), None);
    // A line before the owner, the owner's own first line, and a line past
    // the owner's last line.
    assert_eq!(read(3, "PayError::Code(8),"), None);
    assert_eq!(read(10, "PayError::Code(8),"), None);
    assert_eq!(read(29, "PayError::Code(8),"), None);
}

/// #18602: the one-line form a test writes for a multi-line call; a literal
/// keeps its brackets and commas.
#[test]
fn one_line_call_text_drops_rustfmt_line_breaks_and_trailing_commas() {
    assert_eq!(
        one_line_call_text("Err(\n            PayError::Code(8),\n        )"),
        "Err(PayError::Code(8))"
    );
    assert_eq!(
        one_line_call_text("Err(PayError::Range {\n    low: 1,\n    high: 2,\n})"),
        "Err(PayError::Range {low: 1, high: 2})"
    );
    assert_eq!(
        one_line_call_text("Err(PayError::Code(8))"),
        "Err(PayError::Code(8))"
    );
    assert_eq!(
        one_line_call_text("Err(\n    PayError::Msg(\"a, )\"),\n)"),
        "Err( PayError::Msg(\"a, )\"), )"
    );
}

/// #21893: diff probes often carry only the variant argument of an `ok_or`
/// conversion, not the enclosing call.
#[test]
fn standalone_error_variant_construction_reads_ok_or_arguments() {
    for text in [
        "ParseError::Syntax(i)",
        "ParseError::Syntax(i + 1),",
        "ConfigError::MissingLine { line: idx + 1 }",
    ] {
        assert!(
            standalone_error_variant_construction(text).is_some(),
            "{text}"
        );
    }
    assert_eq!(
        changed_error_variant("let v = i.checked_sub(5).ok_or(ParseError::Syntax(i))?;").as_deref(),
        Some("ParseError::Syntax")
    );
    assert_eq!(
        changed_error_variant_ok_or_fragment("ParseError::Syntax(i + 1)").as_deref(),
        Some("ParseError::Syntax")
    );
    assert_eq!(changed_error_variant("PayError::Code(8),"), None);
    assert!(!text_in_ok_or_statement_context(
        "E::Credit { total: a + b }"
    ));
    assert!(text_in_ok_or_statement_context(
        "let v = i.checked_sub(5).ok_or(ParseError::Syntax(i + 1))?;"
    ));
    assert_eq!(standalone_error_variant_construction("make_error()"), None);
    assert_eq!(standalone_error_variant_construction("digit(10)"), None);
    assert_eq!(
        standalone_error_variant_construction("ParseError::Syntax(i).foo()"),
        None
    );
    assert_eq!(
        standalone_error_variant_construction("ParseError::Syntax(i) + 1"),
        None
    );
    assert_eq!(standalone_error_variant_construction("Level::Debug"), None);
    assert_eq!(changed_error_variant("Level::Debug"), None);
}

/// #21893 / #7063: wildcard payload patterns do not observe payload changes.
#[test]
fn assertion_ignores_error_variant_payload_reads_wildcard_shapes() {
    let variant = "ParseError::Syntax";
    for oracle in [
        "assert!(matches!(parse(1), Err(ParseError::Syntax(_))));",
        "assert!(matches!(parse(1), Err(ParseError::Syntax(..))));",
        "assert!(matches!(parse(1), Err(ParseError::Syntax { .. })));",
        "assert!(matches!(parse(1), Err(ParseError::Syntax { pos: _, })));",
        "let e = parse(1).unwrap_err(); assert!(matches!(e, ParseError::Syntax(_)));",
    ] {
        assert!(
            assertion_ignores_error_variant_payload(oracle, variant),
            "{oracle}"
        );
    }
    for oracle in [
        "assert_eq!(parse(1), Err(ParseError::Syntax(1)));",
        "assert!(matches!(parse(1), Err(ParseError::Syntax(1))));",
        "assert_eq!(parse(-1), Err(ParseError::Syntax(\"bad input\")));",
        "assert!(matches!(e, ParseError::Other));",
        concat!(
            "assert!(matches!(parse(1), Err(ParseError::Syntax(_)))",
            " || matches!(parse(1), Err(ParseError::Syntax(1))));"
        ),
    ] {
        assert!(
            !assertion_ignores_error_variant_payload(oracle, variant),
            "{oracle}"
        );
    }
}

#[test]
fn payload_is_wildcard_only_accepts_trailing_comma_struct_fields() {
    assert!(payload_is_wildcard_only("{ .. }"));
    assert!(payload_is_wildcard_only("{ pos: _, }"));
    assert!(!payload_is_wildcard_only("{ pos: 1, }"));
}

/// The rewrite as first written (#21698): mask and scan the whole text again
/// after every single change. Slow on purpose, and the answer the in-place
/// rewrite must keep.
fn compared_value_text_rescanning(text: &str) -> Option<String> {
    let mask = crate::analysis::extract::mask_comments_and_strings;
    let mut current = text.to_string();
    while let Some(found) = annotation_type_arguments(&current, &mask(&current), 0) {
        current.replace_range(found.start..found.end, "");
    }
    while let Some(found) = discarding_projection(&current, &mask(&current), 0) {
        current.replace_range(found.start..found.end, &found.replacement);
    }
    (current != text).then_some(current)
}

const REWRITE_PIECES: [&str; 48] = [
    "3",
    "Error::Empty",
    "Ok::<u64, Error>(3)",
    "Ok :: < _ , demo::Error > (3)",
    "Result::<u64, Error>::Ok(3)",
    "Result::<u64, Error>::Err(Error::Empty)",
    "Option::<Error>::Some(Error::Empty)",
    "None::<Error>",
    "None::<Error> as Option<Error>",
    "size_of::<Error>()",
    "Vec::<Result<u8, Error>>::new()",
    "v.iter().collect::<Result<Vec<_>, Error>>()",
    "Kind::Vec < k && k > Kind::Box",
    "Vec<[u8; size_of::<Error>()]>::new()",
    "\"x\".parse::<Error>()",
    "(3, Error::Empty).0",
    "(3, Error::Empty).1",
    "((3, Error::Empty,)).0",
    "[Error::Bad, Error::Empty][1usize]",
    "[Error::Bad, Error::Empty][[0u8].len()]",
    "[Error::Empty].len()",
    "![Error::Empty].is_empty()",
    "vec![Error::Empty, Error::Bad].len()",
    "[Error::Empty; 3].len()",
    "P { n: 3, _e: Error::Empty }.n",
    "P { n: 3, _e: Error::Empty }._e",
    "(P { n: (3, Error::Empty).0, _e: Error::Bad }.n, 4).0",
    "(P { n: (1, Error::Empty) }.n).1",
    "R { r: 3, r#type: Error::Empty }.r#type",
    "match 1 { _ => [Error::Empty].len() }",
    "if a == b { c } else { d }.e",
    "(level(\"\")).unwrap_err()",
    "(a + b).pow(2)",
    "(<W as C<u8, u16>>::conv(), Error::Empty).1",
    "(\"é€ ( [ {\", 3, Ошибка::Пусто).1",
    "('(', Error::Empty /* ) */).0",
    "f((1, Error::Empty).0, [2, 3][0])",
    "m!((1, Error::Empty).0)",
    "x[(0, Error::Empty).0]",
    "[(3, Error::Empty)][0].0",
    "(*p, Error::Empty).0",
    "[*p][0]",
    "P { n: *p }.n",
    "([0], Error::Empty).0",
    "(\"a\", Error::Empty).0",
    "(Error::Empty, b)",
    "(r\"a\\\", 1).0",
    "(br#\"a\"#, Error::Empty).0",
];

/// #23363: the in-place rewrite gives the answer of the rescanning one on
/// every piece alone, every ordered pair in an assertion, and every piece
/// nested in every other as a tuple element, an index and a field value.
#[test]
fn compared_value_text_matches_a_full_rescan_after_every_rewrite() {
    let mut texts: Vec<String> = Vec::new();
    for a in REWRITE_PIECES {
        texts.push(format!("assert_eq!(level(\"abc\"), {a});"));
        for b in REWRITE_PIECES {
            texts.push(format!("assert_eq!({a}, {b});"));
            texts.push(format!("assert_eq!(x, ({a}, {b}).1);"));
            texts.push(format!("assert_eq!(x, (({a}, 1).0, {b}).0);"));
            texts.push(format!("assert_eq!(x, [{a}, 2][[{b}].len()]);"));
            texts.push(format!("assert_eq!(x, Q {{ a: {a}, b: {b} }}.a);"));
            texts.push(format!("assert!({a} == y && Ok::<u8, Error>({b}) == z);"));
            // A rewrite that joins tokens or completes a projection of the
            // literal before it: `x /(*p, 2).0`, `[a, b]([0], c).0`.
            texts.push(format!("assert_eq!(x /{a} + {b}, y);"));
            texts.push(format!("assert_eq!(x, {a}{b});"));
            texts.push(format!("assert_eq!(x, {a}.{b});"));
            texts.push(format!("assert_eq!(x, {a} . ({b}, 1).1);"));
            texts.push(format!("assert_eq!(x, r{a} + br#{b});"));
            texts.push(format!("assert_eq!(x, 'x'{a} + \"s\"{b});"));
        }
    }
    let mut changed = 0usize;
    for text in &texts {
        let rewritten = compared_value_text(text);
        changed += usize::from(rewritten.is_some());
        assert_eq!(rewritten, compared_value_text_rescanning(text), "{text}");
    }
    // The corpus exercises the rewrite, not only the stand-aside paths.
    assert!(changed > texts.len() / 2, "{changed} of {}", texts.len());
}

/// #23363 work-unit pin: a long run of sibling projections reads each
/// candidate a bounded number of times, not once per earlier rewrite.
#[test]
fn compared_value_text_scans_a_long_assertion_in_time_linear_in_its_length() {
    let bytes_scanned = |siblings: usize| {
        let body =
            vec!["(1, Error::Empty).0 + Ok::<u64, Error>(2).unwrap_or(0)"; siblings].join(" + ");
        let text = format!("assert_eq!(level(\"abc\").unwrap(), 3 + 0 * ({body}));");
        BYTES_SCANNED.with(|count| count.set(0));
        let rewritten = compared_value_text(&text);
        assert!(
            rewritten.is_some_and(|text| !text.contains("Error")),
            "{siblings} siblings"
        );
        BYTES_SCANNED.with(std::cell::Cell::get)
    };
    // Ten times the text is ten times the work; a scan that restarts at the
    // start after every rewrite reads about a hundred times as much.
    let small = bytes_scanned(20);
    let large = bytes_scanned(200);
    assert!(small >= 20 * 50, "{small}");
    assert!(
        large <= small * 15,
        "20 siblings scanned {small} bytes, 200 scanned {large}"
    );
}
