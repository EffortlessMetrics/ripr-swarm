#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

fn sole_site(source: &str) -> bool {
    ErrorChangeFacts::default()
        .with_owner_source(
            Some(source),
            &["fn".to_string()],
            "throw new Error(\"x\");",
            None,
            None,
        )
        .sole_throw_site
}

#[test]
fn sole_throw_site_reads_code_only_and_fails_closed_on_rejection_constructs() {
    let base = "function f(fn) {\n  BODY\n  throw new Error(\"x\");\n}";
    let with = |body: &str| base.replace("BODY", body);
    // A parameter callback is exempt only inside a `try` with a `catch`.
    assert!(!sole_site(&with("fn();")));
    assert!(sole_site(&with(
        "try { await fn(); } catch (e) { void e; }"
    )));
    assert!(!sole_site(&with("try { void 1; } catch (e) { fn(); }")));
    // `new` of a built-in runs no user code; a user class may throw.
    assert!(sole_site(&with("const m = new Map();")));
    assert!(!sole_site(&with("const c = new Custom(1);")));
    // Words in a string or a comment are not throw sites.
    assert!(sole_site(&with(
        "const m = 'throw reject new Promise'; // throw reject"
    )));
    // A second throw, a rejection construct or an outside call is unknown.
    assert!(!sole_site(&with("if (a) throw new Error(\"y\");")));
    assert!(!sole_site(&with("return new Promise((_, r) => r(1));")));
    assert!(!sole_site(&with("Promise.reject(1);")));
    assert!(!sole_site(&with("await other();")));
    assert!(!sole_site(&with("fn().then(g);")));
    assert!(!sole_site(&with("fn().catch(g);")));
    // A generic call is an outside call; an arrow `=>(` is not.
    assert!(!sole_site(&with("other<T>(1);")));
    assert!(sole_site(&with("const h = (a) =>(a);")));
}

#[test]
fn sole_throw_site_must_be_the_changed_line() {
    let source = "function f() {\n  throw new Error(\"other\");\n}";
    let sole = |line: &str| {
        ErrorChangeFacts::default()
            .with_owner_source(Some(source), &[], line, None, None)
            .sole_throw_site
    };
    assert!(sole("throw new Error(\"other\");"));
    assert!(!sole("throw new Error(\"x\");"));
}

#[test]
fn builtin_class_is_unread_when_a_line_has_two_throw_sites() {
    let single = ErrorChangeFacts::read(
        Some(r#"if (a) throw new RangeError("x");"#),
        r#"if (a) throw new TypeError("x");"#,
    );
    assert_eq!(single.old_builtin_class.as_deref(), Some("RangeError"));
    assert_eq!(single.new_builtin_class.as_deref(), Some("TypeError"));
    // The first throw becomes TypeError, but a second site on the line
    // can still throw the old class: neither side's class is read.
    let double = ErrorChangeFacts::read(
        Some(r#"if (a) throw new RangeError("x"); else throw new TypeError("y");"#),
        r#"if (a) throw new TypeError("x"); else throw new TypeError("y");"#,
    );
    assert_eq!(double.old_builtin_class, None);
    assert_eq!(double.new_builtin_class, None);
}

fn payload(kind: TypeScriptErrorPayloadKind, expected: &str) -> TypeScriptErrorPayload {
    TypeScriptErrorPayload {
        expected: expected.to_string(),
        kind,
    }
}

#[test]
fn an_interpolated_message_is_separated_only_when_no_fill_can_match_both() {
    use TypeScriptErrorPayloadKind as Kind;
    let credits = |old: &str, new: &str, regex: &str| {
        let facts = ErrorChangeFacts::read(Some(old), new);
        error_payload_credits(&payload(Kind::ThrowsRegex, regex), &facts)
    };
    let old = "throw new Error(`not a count: ${text}`);";
    let new = "throw new Error(`not a number: ${text}`);";
    // The pinned message fits the old text for a hole filled `x` and no
    // fill of the new text.
    assert!(credits(old, new, "/^not a count: x$/"));
    assert!(credits(old, new, "/^not a number: x$/"));
    // It fits neither version, or both versions.
    assert!(!credits(old, new, "/^something else$/"));
    assert!(!credits(
        "throw new Error(`a${x}`);",
        "throw new Error(`a${x}b`);",
        "/^ab$/"
    ));
    // Different interpolated expressions are filled by different values.
    assert!(!credits(
        old,
        "throw new Error(`not a number: ${other}`);",
        "/^not a count: x$/"
    ));
    // Unanchored, flagged or substring payloads match more than one text.
    assert!(!credits(old, new, "/not a count/"));
    assert!(!credits(old, new, "/^not a count: x$/i"));
    assert!(!error_payload_credits(
        &payload(Kind::ThrowsLiteral, "\"not a count: x\""),
        &ErrorChangeFacts::read(Some(old), new)
    ));
}

#[test]
fn message_only_reads_literal_values_not_spelling() {
    let changed = ErrorChangeFacts::read(
        Some(r#"    throw new Error("empty");"#),
        r#"    throw new Error("blank");"#,
    );
    assert!(changed.message_only);
    assert_eq!(changed.old_message.as_deref(), Some("empty"));

    // Same value, other quotes: no message changed.
    let respelled = ErrorChangeFacts::read(
        Some(r#"    throw new Error("memo required");"#),
        "    throw new Error('memo required');",
    );
    assert!(!respelled.message_only);

    // A `+` split that reads the same message on both sides is a
    // rewrite, not a message change (rule 4 text).
    let split = ErrorChangeFacts::read(
        Some(r#"    throw new Error("unsupported currency");"#),
        r#"    throw new Error("unsupported " + "currency");"#,
    );
    assert!(!split.message_only);
    assert_eq!(split.new_message.as_deref(), Some("unsupported currency"));
    assert_eq!(split.old_message.as_deref(), Some("unsupported currency"));

    // A changed condition on the same line is not message-only.
    let condition = ErrorChangeFacts::read(
        Some(r#"if (s === "") throw new Error("empty");"#),
        r#"if (s !== "") throw new Error("empty");"#,
    );
    assert!(!condition.message_only);

    // A dropped `;` or a trailing comment adds no behavior.
    let semicolon = ErrorChangeFacts::read(
        Some(r#"    throw new Error("not blank")"#),
        r#"    throw new Error("blank");"#,
    );
    assert!(semicolon.message_only);
    let comment = ErrorChangeFacts::read(
        Some(r#"    throw new Error("not blank");"#),
        r#"    throw new Error("blank"); // don't trim"#,
    );
    assert!(comment.message_only);
    assert_eq!(comment.new_message.as_deref(), Some("blank"));

    // Escapes decode to their characters; `\u` stays unreadable.
    let escaped = ErrorChangeFacts::read(
        Some(r#"throw new Error("line\none");"#),
        r#"throw new Error("line one");"#,
    );
    assert_eq!(escaped.old_message.as_deref(), Some("line\none"));
    let unicode = ErrorChangeFacts::read(
        Some(r#"throw new Error("\u00e9");"#),
        r#"throw new Error("e");"#,
    );
    assert!(!unicode.message_only);
    assert_eq!(unicode.old_message, None);

    // A changed interpolation, or a dropped operand, changes only the
    // message argument; the side with a non-literal operand stays
    // unread.
    let interpolation = ErrorChangeFacts::read(
        Some("throw new Error(`bad ${a}`);"),
        "throw new Error(`bad ${b}`);",
    );
    assert!(interpolation.message_only);
    assert_eq!(interpolation.old_message, None);
    let dropped = ErrorChangeFacts::read(
        Some(r#"  throw new RangeError("limit " + max);"#),
        r#"  throw new RangeError("limit ");"#,
    );
    assert!(dropped.message_only);
    assert_eq!(dropped.old_message, None);
    assert_eq!(dropped.new_message.as_deref(), Some("limit "));
    let primitive = ErrorChangeFacts::read(Some(r#"throw "limit " + max;"#), r#"throw "limit ";"#);
    assert!(primitive.message_only);
    // A changed literal in a later argument stays message-only, so a
    // payload on the unchanged first-argument message does not
    // separate the versions and gains no credit.
    let later = ErrorChangeFacts::read(
        Some(r#"throw new Error("bad", { cause: "x" });"#),
        r#"throw new Error("bad", { cause: "y" });"#,
    );
    assert!(later.message_only);
    assert!(!error_payload_credits(
        &payload(TypeScriptErrorPayloadKind::ThrowsLiteral, r#""bad""#),
        &later
    ));
    // A generic factory's message is read past its type arguments.
    let generic_read =
        ErrorChangeFacts::read(Some(r#"throw make<A>("a");"#), r#"throw make<A>("b");"#);
    assert!(generic_read.message_only);
    assert_eq!(generic_read.old_message.as_deref(), Some("a"));
    // An operand that continues past the message's closing `)` throws
    // more than the literal read, so no message is read.
    for (old, new) in [
        (r#"throw ("a" + "b") + "ab";"#, r#"throw ("cd") + "ab";"#),
        (r#"throw ("a") + "b";"#, r#"throw ("ab") + "b";"#),
        (r#"throw new Error("a").x;"#, r#"throw new Error("b").x;"#),
    ] {
        let facts = ErrorChangeFacts::read(Some(old), new);
        assert_eq!(
            (facts.old_message, facts.new_message),
            (None, None),
            "{old}"
        );
    }
    // A block that closes after the statement still reads its message.
    let block = ErrorChangeFacts::read(
        Some(r#"if (x) { throw new Error("a"); }"#),
        r#"if (x) { throw new Error("b"); }"#,
    );
    assert_eq!(block.old_message.as_deref(), Some("a"));
    assert_eq!(block.new_message.as_deref(), Some("b"));
    // A sequence throws its last operand, so no message is read from
    // an earlier one.
    for (old, new) in [
        (r#"throw (log("a"), e);"#, r#"throw (log("b"), e);"#),
        (r#"throw ("x", "b");"#, r#"throw ("y", "b");"#),
        (r#"throw "x", "b";"#, r#"throw "y", "b";"#),
    ] {
        let facts = ErrorChangeFacts::read(Some(old), new);
        assert_eq!(
            (facts.old_message, facts.new_message),
            (None, None),
            "{old}"
        );
    }
    // A dotted or generic callee that stays the same keeps the change
    // inside its first argument; a shape the split cannot name a call
    // in (a sequence, an unclosed line) is read whole. Either way the
    // change is message-only, which can only remove credit: refusing
    // the split would leave the ladder's credit in place.
    for (old, new) in [
        (
            r#"throw new errors.ParseError("bad " + x);"#,
            r#"throw new errors.ParseError("bad ");"#,
        ),
        (
            r#"throw errors.ParseError("bad " + x);"#,
            r#"throw errors.ParseError("bad ");"#,
        ),
        (r#"throw make<A>("bad " + x);"#, r#"throw make<A>("bad ");"#),
        (
            "throw errors.make(`bad ${a}`);",
            "throw errors.make(`bad ${b}`);",
        ),
        (r#"throw (log(a), e);"#, r#"throw (log(b), e);"#),
        (r#"throw x, e;"#, r#"throw y, e;"#),
        (r#"throw f([a"#, r#"throw f([b"#),
    ] {
        assert!(
            ErrorChangeFacts::read(Some(old), new).message_only,
            "{old} -> {new}"
        );
    }
    // A changed class or factory (single-name, dotted or generic), a
    // later argument that also changes, and an added argument are not.
    for (old, new) in [
        (r#"throw new Error("a");"#, r#"throw new TypeError("b");"#),
        (
            r#"throw new errors.A("bad");"#,
            r#"throw new errors.B("bad");"#,
        ),
        (r#"throw errors.A("bad");"#, r#"throw errors.B("bad");"#),
        (r#"throw makeErr("a");"#, r#"throw makeOther("b");"#),
        (
            r#"throw errors.make("bad " + x);"#,
            r#"throw errors.other("bad ");"#,
        ),
        (r#"throw make<A>("bad " + x);"#, r#"throw make<B>("bad ");"#),
        (
            r#"throw new Error("a", { cause: x });"#,
            r#"throw new Error("b", { cause: y });"#,
        ),
        (r#"throw new Error();"#, r#"throw new Error("x");"#),
    ] {
        assert!(
            !ErrorChangeFacts::read(Some(old), new).message_only,
            "{old} -> {new}"
        );
    }
    // A change in another argument, or after the call, is not.
    let cause = ErrorChangeFacts::read(
        Some(r#"throw new Error("bad", { cause: a });"#),
        r#"throw new Error("bad", { cause: b });"#,
    );
    assert!(!cause.message_only);
    let member = ErrorChangeFacts::read(
        Some(r#"return Promise.reject(new Error("bad")).a;"#),
        r#"return Promise.reject(new Error("bad")).b;"#,
    );
    assert!(!member.message_only);
}

#[test]
fn multiple_throw_sites_read_no_message() {
    use TypeScriptErrorPayloadKind as Kind;
    // Two throw sites: the first-site messages would "separate"
    // `toThrow("a")`, which credits a test that may only hit the
    // second throw (#7950).
    let two_throws = ErrorChangeFacts::read(
        Some(r#"if (a) throw new Error("a"); if (b) throw new Error("b");"#),
        r#"if (a) throw new Error("x"); if (b) throw new Error("b");"#,
    );
    assert_eq!(two_throws.old_message, None);
    assert_eq!(two_throws.new_message, None);
    // The split is kept, so a literal-only first-site change is still
    // message-only; unread messages then keep `separates` false.
    assert!(two_throws.message_only);
    assert!(!error_payload_credits(
        &payload(Kind::ThrowsLiteral, r#""a""#),
        &two_throws
    ));
    assert!(!error_payload_credits(
        &payload(Kind::ThrowsLiteral, r#""x""#),
        &two_throws
    ));
    assert!(!error_payload_credits(
        &payload(Kind::ThrowsLiteral, r#""b""#),
        &two_throws
    ));

    let two_rejects = ErrorChangeFacts::read(
        Some(r#"c ? Promise.reject("a") : Promise.reject("b")"#),
        r#"c ? Promise.reject("x") : Promise.reject("b")"#,
    );
    assert_eq!(two_rejects.old_message, None);
    assert_eq!(two_rejects.new_message, None);
    assert!(!error_payload_credits(
        &payload(Kind::RejectsThrowLiteral, r#""a""#),
        &two_rejects
    ));

    let mixed = ErrorChangeFacts::read(
        Some(r#"throw new Error("a"); return Promise.reject("b");"#),
        r#"throw new Error("x"); return Promise.reject("b");"#,
    );
    assert_eq!(mixed.old_message, None);
    assert_eq!(mixed.new_message, None);

    // A throw inside a template interpolation is a second site.
    let nested = ErrorChangeFacts::read(
        Some(r#"if (a) throw new Error("a"); return `${(() => { throw new Error("b") })()}`; "#),
        r#"if (a) throw new Error("x"); return `${(() => { throw new Error("b") })()}`; "#,
    );
    assert_eq!(nested.old_message, None);
    assert_eq!(nested.new_message, None);
    assert!(!error_payload_credits(
        &payload(Kind::ThrowsLiteral, r#""a""#),
        &nested
    ));
    // An interpolation without a throw is not a second site.
    let template_value = ErrorChangeFacts::read(
        Some(r#"if (a) throw new Error("a"); return `${n}`; "#),
        r#"if (a) throw new Error("x"); return `${n}`; "#,
    );
    assert_eq!(template_value.old_message.as_deref(), Some("a"));
    assert_eq!(template_value.new_message.as_deref(), Some("x"));

    // A `throw` inside a string is not a second site.
    let literal_word = ErrorChangeFacts::read(
        Some(r#"throw new Error("throw a");"#),
        r#"throw new Error("throw x");"#,
    );
    assert_eq!(literal_word.old_message.as_deref(), Some("throw a"));
    assert_eq!(literal_word.new_message.as_deref(), Some("throw x"));

    // A first-site primitive/Error flip is not a known `toThrow(Error)`
    // discriminator when a later site already throws an Error.
    let class_flip = ErrorChangeFacts::read(
        Some(r#"catch (e) { throw "a"; } if (b) throw new Error("b");"#),
        r#"catch (e) { throw new Error("a"); } if (b) throw new Error("b");"#,
    );
    assert!(!class_flip.primitive_throw_flips);
    assert!(!error_payload_credits(
        &payload(Kind::ThrowsClass, "Error"),
        &class_flip
    ));

    // One throw site still reads the message (control).
    let one = ErrorChangeFacts::read(
        Some(r#"if (a) throw new Error("a");"#),
        r#"if (a) throw new Error("x");"#,
    );
    assert_eq!(one.old_message.as_deref(), Some("a"));
    assert_eq!(one.new_message.as_deref(), Some("x"));
    assert!(error_payload_credits(
        &payload(Kind::ThrowsLiteral, r#""a""#),
        &one
    ));
}

#[test]
fn a_dropped_message_operand_leaves_no_payload_exact() {
    // RIPR-SPEC-0248 example 10: `toThrow("limit ")` matches both
    // `limit 5` and `limit `, and the old message is not a literal.
    let facts = ErrorChangeFacts::read(
        Some(r#"  throw new RangeError("limit " + max);"#),
        r#"  throw new RangeError("limit ");"#,
    );
    for (kind, expected) in [
        (TypeScriptErrorPayloadKind::ThrowsLiteral, r#""limit ""#),
        (TypeScriptErrorPayloadKind::ThrowsLiteral, r#""limit 5""#),
        (TypeScriptErrorPayloadKind::ThrowsClass, "RangeError"),
    ] {
        assert!(
            !error_payload_credits(&payload(kind, expected), &facts),
            "{expected}"
        );
    }
    // The same holds behind a dotted factory: the split falls back to
    // its first argument rather than refusing, so `toThrow("bad")`,
    // which passes on both versions, is not credited.
    let factory = ErrorChangeFacts::read(
        Some(r#"throw errors.make("bad " + x);"#),
        r#"throw errors.make("bad ");"#,
    );
    assert!(!error_payload_credits(
        &payload(TypeScriptErrorPayloadKind::ThrowsLiteral, r#""bad""#),
        &factory
    ));
    // A pinned rejection reason that only the old, readable message
    // holds separates the versions and keeps its credit.
    // The reason must equal a message: a substring of the old one
    // (`"input"`) passes on neither version.
    let shortened = ErrorChangeFacts::read(
        Some(r#"return Promise.reject("bad " + "input");"#),
        r#"return Promise.reject("bad ");"#,
    );
    assert!(shortened.message_only);
    assert!(literal_rejection_credits(
        Some(r#""bad input""#),
        &shortened
    ));
    assert!(literal_rejection_credits(Some(r#""bad ""#), &shortened));
    assert!(!literal_rejection_credits(Some(r#""input""#), &shortened));
    assert!(!literal_rejection_credits(Some(r#""bad""#), &shortened));
    // A rejected `Error` never equals a string, whatever its message
    // (#7944): no credit on either path.
    let error_reason = ErrorChangeFacts::read(
        Some(r#"throw new Error("a" + "b");"#),
        r#"throw new Error("a");"#,
    );
    assert!(error_reason.message_only);
    assert!(!literal_rejection_credits(Some(r#""ab""#), &error_reason));
    assert!(!literal_rejection_credits(Some(r#""a""#), &error_reason));
    let added_error = ErrorChangeFacts::read(None, r#"throw new Error("bad");"#);
    assert!(!literal_rejection_credits(Some(r#""bad""#), &added_error));
    let rejected_error = ErrorChangeFacts::read(
        Some(r#"return Promise.reject(new Error("a"));"#),
        r#"return Promise.reject(new Error("b"));"#,
    );
    assert!(!literal_rejection_credits(Some(r#""a""#), &rejected_error));
    // A caught rejection throws nothing this line reads.
    let caught = ErrorChangeFacts::read(
        Some(r#"return Promise.reject("a").catch(f);"#),
        r#"return Promise.reject("b").catch(f);"#,
    );
    assert!(!literal_rejection_credits(Some(r#""a""#), &caught));
    // Off the message-only path (here an added line) the reason must
    // equal the new message.
    let unrelated = ErrorChangeFacts::read(None, r#"return Promise.reject("bad input");"#);
    assert!(!unrelated.message_only);
    assert!(literal_rejection_credits(
        Some(r#""bad input""#),
        &unrelated
    ));
    assert!(!literal_rejection_credits(Some(r#""input""#), &unrelated));
}

#[test]
fn old_message_joins_literal_chains_and_refuses_non_literals() {
    let joined = ErrorChangeFacts::read(
        Some(r#"throw new Error("ba" + "d");"#),
        r#"throw new Error("good");"#,
    );
    assert_eq!(joined.old_message.as_deref(), Some("bad"));
    let dynamic = ErrorChangeFacts::read(
        Some(r#"throw new Error("bad " + name);"#),
        r#"throw new Error("good " + name);"#,
    );
    assert!(dynamic.message_only);
    assert_eq!(dynamic.old_message, None);
    let reject = ErrorChangeFacts::read(
        Some(r#"return Promise.reject(new Error("no"));"#),
        r#"return Promise.reject(new Error("nope"));"#,
    );
    assert!(reject.message_only);
    assert_eq!(reject.old_message.as_deref(), Some("no"));
}

#[test]
fn rule_4_string_payload_must_match_exactly_one_message() {
    use TypeScriptErrorPayloadKind as Kind;
    let facts = ErrorChangeFacts::read(
        Some(r#"throw new Error("empty");"#),
        r#"throw new Error("blank");"#,
    );
    assert!(error_payload_credits(
        &payload(Kind::ThrowsLiteral, r#""blank""#),
        &facts
    ));
    // A test pinning the old message fails on the new one: it separates.
    assert!(error_payload_credits(
        &payload(Kind::ThrowsLiteral, r#""empty""#),
        &facts
    ));
    // An empty string passes on both versions.
    assert!(!error_payload_credits(
        &payload(Kind::ThrowsLiteral, r#""""#),
        &facts
    ));
    assert!(error_payload_credits(
        &payload(Kind::ChaiThrowLiteral, r#""blank""#),
        &facts
    ));
    let not_blank = ErrorChangeFacts::read(
        Some(r#"throw new Error("not blank");"#),
        r#"throw new Error("blank");"#,
    );
    assert!(!error_payload_credits(
        &payload(Kind::ThrowsLiteral, r#""blank""#),
        &not_blank
    ));
    assert!(!error_payload_credits(
        &payload(Kind::ChaiThrowLiteral, r#""blank""#),
        &not_blank
    ));
}

#[test]
fn rule_4a_a_new_throw_needs_a_payload_that_its_message_meets() {
    use TypeScriptErrorPayloadKind as Kind;
    let line = "throw new RangeError('negative');";
    let facts = ErrorChangeFacts::read(None, line).with_owner_source(
        Some("function f (a) {\nthrow new RangeError('negative');\n}"),
        &[],
        line,
        None,
        None,
    );
    for (kind, expected, credits) in [
        (Kind::ThrowsLiteral, "'negative'", true),
        (Kind::ThrowsLiteral, "'nega'", true),
        (Kind::ThrowsLiteral, "'closed'", false),
        (Kind::RejectsThrowLiteral, "'closed'", false),
        (Kind::ChaiThrowLiteral, "'closed'", false),
        // A value that is not a literal is not compared.
        (Kind::ThrowsLiteral, "text", true),
        (Kind::ThrowsRegex, "/nega/", true),
        (Kind::ThrowsRegex, "/^negative$/", true),
        (Kind::ThrowsRegex, "/^nega$/", false),
        (Kind::RejectsThrowRegex, "/closed/", false),
        (Kind::ThrowsRegex, "/clo.*/", true),
    ] {
        let payload = payload(kind, expected);
        assert_eq!(
            error_payload_credits(&payload, &facts),
            credits,
            "{expected}"
        );
    }
}

#[test]
fn rule_4_class_payloads_on_message_and_other_changes() {
    use TypeScriptErrorPayloadKind as Kind;
    let message = ErrorChangeFacts::read(
        Some(r#"throw new TypeError("empty");"#),
        r#"throw new TypeError("blank");"#,
    );
    assert!(!error_payload_credits(
        &payload(Kind::ThrowsClass, "TypeError"),
        &message
    ));
    assert!(!error_payload_credits(
        &payload(Kind::ThrowsClass, "Error"),
        &message
    ));
    let class_swap = ErrorChangeFacts::read(
        Some(r#"throw new Error("empty");"#),
        r#"throw new TypeError("empty");"#,
    );
    assert!(error_payload_credits(
        &payload(Kind::ThrowsClass, "TypeError"),
        &class_swap
    ));
    assert!(!error_payload_credits(
        &payload(Kind::ThrowsClass, "Error"),
        &class_swap
    ));
    let primitive =
        ErrorChangeFacts::read(Some(r#"throw "empty";"#), r#"throw new Error("empty");"#);
    assert!(error_payload_credits(
        &payload(Kind::ThrowsClass, "Error"),
        &primitive
    ));
    // The other direction: an `Error` becomes a primitive.
    let to_primitive =
        ErrorChangeFacts::read(Some(r#"throw new Error("empty");"#), r#"throw "empty";"#);
    assert!(error_payload_credits(
        &payload(Kind::ThrowsClass, "Error"),
        &to_primitive
    ));
    // A side ripr cannot type (a variable, an object) is not an `Error`.
    let variable = ErrorChangeFacts::read(Some("throw reason;"), r#"throw "bad";"#);
    assert!(!error_payload_credits(
        &payload(Kind::ThrowsClass, "Error"),
        &variable
    ));
    let object = ErrorChangeFacts::read(Some(r#"throw { message: "x" };"#), r#"throw "x";"#);
    assert!(!error_payload_credits(
        &payload(Kind::ThrowsClass, "Error"),
        &object
    ));
    // Primitives on both sides fail `toThrow(Error)` on both sides.
    let both_primitive = ErrorChangeFacts::read(Some(r#"throw "a";"#), r#"throw "b";"#);
    assert!(!error_payload_credits(
        &payload(Kind::ThrowsClass, "Error"),
        &both_primitive
    ));
    // A changed guard decides which inputs throw: not established.
    let guard = ErrorChangeFacts::read(
        Some(r#"if (s === "") throw "empty";"#),
        r#"if (s !== "") throw new Error("empty");"#,
    );
    assert!(!error_payload_credits(
        &payload(Kind::ThrowsClass, "Error"),
        &guard
    ));
    // Object payloads are unaffected for Jest.
    assert!(error_payload_credits(
        &payload(Kind::ThrowsObject, r#"{ message: "empty" }"#),
        &message
    ));
}

#[test]
fn rule_10_node_assert_payloads_under_the_message_guard() {
    use TypeScriptErrorPayloadKind as Kind;
    let facts = ErrorChangeFacts::read(
        Some(r#"throw new Error("empty");"#),
        r#"throw new Error("blank");"#,
    );
    assert!(error_payload_credits(
        &payload(Kind::AssertThrowsRegex, "/^Error: blank$/"),
        &facts
    ));
    // Pinning the old message also tells the versions apart.
    assert!(error_payload_credits(
        &payload(Kind::AssertThrowsRegex, "/^Error: empty$/"),
        &facts
    ));
    // Matching neither message establishes nothing.
    assert!(!error_payload_credits(
        &payload(Kind::AssertThrowsRegex, "/^Error: other$/"),
        &facts
    ));
    // Metacharacters between the anchors: ripr cannot compare it.
    assert!(!error_payload_credits(
        &payload(Kind::AssertThrowsRegex, "/^Error: bl.nk$/"),
        &facts
    ));
    // A message object needs the owner read: no other site may throw the
    // pinned message (#18868).
    let owned = facts.clone().with_owner_source(
        Some("async function f() {\n  throw new Error(\"blank\");\n}"),
        &[],
        r#"throw new Error("blank");"#,
        None,
        None,
    );
    assert!(!error_payload_credits(
        &payload(Kind::AssertRejectsObject, r#"{ message: "blank" }"#),
        &facts
    ));
    assert!(error_payload_credits(
        &payload(Kind::AssertRejectsObject, r#"{ message: "blank" }"#),
        &owned
    ));
    assert!(!error_payload_credits(
        &payload(Kind::AssertRejectsObject, r#"{ message: "other" }"#),
        &owned
    ));
    // A quoted `message` key reads the same as a bare one.
    assert!(error_payload_credits(
        &payload(Kind::AssertRejectsObject, r#"{ "message": "blank" }"#),
        &owned
    ));
    // `node:assert` tests the regex against `String(err)`: a regex
    // without the `Error: ` prefix matches neither version.
    assert!(!error_payload_credits(
        &payload(Kind::AssertThrowsRegex, "/^blank$/"),
        &facts
    ));
    assert!(!error_payload_credits(
        &payload(Kind::AssertThrowsRegex, "/^TypeError: blank$/"),
        &facts
    ));
    // `i` widens the match: `/^Error: blank$/i` also matches `BLANK`.
    let case = ErrorChangeFacts::read(
        Some(r#"throw new Error("BLANK");"#),
        r#"throw new Error("blank");"#,
    );
    assert!(!error_payload_credits(
        &payload(Kind::AssertThrowsRegex, "/^Error: blank$/i"),
        &case
    ));
    // A user class may set any `name`: its `String(err)` is unknown.
    let user_class = ErrorChangeFacts::read(
        Some(r#"throw new ParseError("empty");"#),
        r#"throw new ParseError("blank");"#,
    );
    assert!(!error_payload_credits(
        &payload(Kind::AssertThrowsRegex, "/^ParseError: blank$/"),
        &user_class
    ));
    // A thrown primitive renders as itself.
    let primitive = ErrorChangeFacts::read(Some(r#"throw "empty";"#), r#"throw "blank";"#);
    assert!(error_payload_credits(
        &payload(Kind::AssertThrowsRegex, "/^blank$/"),
        &primitive
    ));
    // Only a top-level `message` key is the error's message.
    assert!(!error_payload_credits(
        &payload(
            Kind::AssertRejectsObject,
            r#"{ cause: { message: "blank" }, message: "other" }"#
        ),
        &facts
    ));
    // Not a message-only change: anchored regexes keep their credit.
    let class = ErrorChangeFacts::read(
        Some(r#"throw new Error("unsupported currency");"#),
        r#"throw new TypeError("unsupported currency");"#,
    );
    assert!(error_payload_credits(
        &payload(
            Kind::AssertThrowsRegex,
            "/^TypeError: unsupported currency$/"
        ),
        &class
    ));
    // A `+` split that keeps the message is a rewrite: anchored regexes
    // keep their credit.
    let split = ErrorChangeFacts::read(
        Some(r#"throw new Error("unsupported currency");"#),
        r#"throw new Error("unsupported " + "currency");"#,
    );
    assert!(error_payload_credits(
        &payload(Kind::AssertThrowsRegex, "/^Error: unsupported currency$/"),
        &split
    ));
    // A readable dropped operand that changes the message is
    // message-only, and an exact payload for one side separates them.
    let shortened = ErrorChangeFacts::read(
        Some(r#"throw new Error("unsupported " + "currency");"#),
        r#"throw new Error("unsupported ");"#,
    );
    assert!(shortened.message_only);
    assert!(error_payload_credits(
        &payload(Kind::AssertThrowsRegex, "/^Error: unsupported $/"),
        &shortened
    ));
}

#[test]
fn pinnable_generic_error_message_needs_a_literal_the_old_side_cannot_satisfy() {
    let new = "throw new Error('division by zero');";
    let source = |line: &str| {
        format!(
            "function divide(a, b) {{\n  if (b === 0) {{\n    {line}\n  }}\n  return Math.floor(a / b);\n}}"
        )
    };
    let pin = |old: Option<&str>, new: &str| {
        ErrorChangeFacts::read(old, new)
            .with_owner_source(
                Some(&source(new)),
                &["a".to_string(), "b".to_string()],
                new,
                None,
                None,
            )
            .pinnable_generic_error_message()
            .map(str::to_string)
    };
    // A pure addition, and a known old message the new one is not part of.
    assert_eq!(pin(None, new).as_deref(), Some("division by zero"));
    assert_eq!(
        pin(Some("throw new Error('empty divisor');"), new).as_deref(),
        Some("division by zero")
    );
    // The old side would satisfy the substring pin too.
    assert_eq!(
        pin(Some("throw new Error('division by zero occurred');"), new),
        None
    );
    assert_eq!(
        pin(Some("throw new RangeError('division by zero');"), new),
        None
    );
    assert_eq!(pin(Some("throw 'division by zero';"), new), None);
    // A user class or factory may build a longer runtime message, and a
    // call inside the old line may throw first.
    assert_eq!(pin(Some("throw new DivisionError('division');"), new), None);
    assert_eq!(pin(Some("throw divisionError('division');"), new), None);
    assert_eq!(
        pin(
            Some("throw new Error('empty divisor', { cause: check(b) });"),
            new
        ),
        None
    );
    // A replaced non-throw line or an unread old message is not established.
    assert_eq!(pin(Some("return a / b;"), new), None);
    assert_eq!(pin(Some("throw new Error(`div ${b}`);"), new), None);
    // Only a generic `Error` with a plain literal.
    assert_eq!(pin(None, "throw new RangeError('division by zero');"), None);
    assert_eq!(pin(None, "throw new Error(`division by ${b}`);"), None);
    assert_eq!(pin(None, "throw new Error('');"), None);
}

#[test]
fn removed_line_may_throw_flags_throws_rejections_and_calls() {
    for line in [
        "  if (b === 0) throw new Error('division by zero occurred');",
        "  return Promise.reject(err);",
        "  return new Promise((ok) => ok(1));",
        "  checkDivisor(b);",
        "  invariant(b !== 0, 'division by zero');",
        "  return lib.divide(a, b);",
        "  const c = new Custom(1);",
        "export function divide(a: number, b: number): number {",
        "  /* throw */ return a;",
        "  const m = new Map();",
        "  const c = new Custom;",
        "  await pending;",
        "  return validate`${b}`;",
        "  (b);",
    ] {
        assert!(removed_line_may_throw(line), "{line}");
    }
    for line in [
        "  return Math.floor(a / b);",
        "  if (b === 0) {",
        "  const q = a / b;",
        "  return 'checkDivisor(b)';",
        "  }",
        "",
    ] {
        assert!(!removed_line_may_throw(line), "{line}");
    }
}

#[test]
fn a_one_line_exported_owner_lets_a_message_object_credit_the_changed_throw() {
    use TypeScriptErrorPayloadKind as Kind;
    let owner = "function parse() { throw new Error('new'); }";
    let changed = "export function parse() { throw new Error('new'); }";
    let facts = ErrorChangeFacts::read(
        Some("export function parse() { throw new Error('old'); }"),
        changed,
    )
    .with_owner_source(Some(owner), &[], changed, Some(1), Some(1));
    let pinned_new = payload(Kind::AssertThrowsObject, "{ message: 'new' }");
    let pinned_old = payload(Kind::AssertThrowsObject, "{ message: 'old' }");
    assert!(error_payload_credits(&pinned_new, &facts));
    assert!(error_payload_credits(&pinned_old, &facts));
}

#[test]
fn a_one_line_export_with_two_throws_on_the_changed_line_stays_uncredited() {
    use TypeScriptErrorPayloadKind as Kind;
    let owner = "function parse(a) { if (a) throw new Error('old'); throw new Error('new'); }";
    let changed =
        "export function parse(a) { if (a) throw new Error('old'); throw new Error('new'); }";
    let facts = ErrorChangeFacts::read(
        Some("export function parse(a) { if (a) throw new Error('old'); throw new Error('old'); }"),
        changed,
    )
    .with_owner_source(Some(owner), &[], changed, Some(1), Some(1));
    let pinned_old = payload(Kind::AssertThrowsObject, "{ message: 'old' }");
    assert!(!error_payload_credits(&pinned_old, &facts));
}

#[test]
fn a_message_object_gets_no_credit_when_another_site_throws_the_pinned_message() {
    use TypeScriptErrorPayloadKind as Kind;
    // #18868: `parse('')` reaches the first, unchanged throw, which still
    // throws the pinned old message on both versions.
    let changed = "throw new TypeError('invalid media-type')";
    let owner = |other: &str| {
        format!(
            "function parse (header) {{\n  if (header.length === 0) {{\n    {other}\n  }}\n  if (!header.includes('/')) {{\n    {changed}\n  }}\n  return header\n}}"
        )
    };
    let facts = |other: &str| {
        ErrorChangeFacts::read(Some("throw new TypeError('invalid media type')"), changed)
            .with_owner_source(
                Some(&owner(other)),
                &["header".to_string()],
                changed,
                None,
                None,
            )
    };
    let pinned_old = payload(
        Kind::AssertThrowsObject,
        "{ message: 'invalid media type' }",
    );
    let pinned_new = payload(
        Kind::AssertThrowsObject,
        "{ message: 'invalid media-type' }",
    );
    let duplicate = facts("throw new TypeError('invalid media type')");
    assert!(!error_payload_credits(&pinned_old, &duplicate));
    // The new message is thrown nowhere else, so pinning it still separates.
    assert!(error_payload_credits(&pinned_new, &duplicate));
    // Another site with a different literal message cannot pass the test.
    let distinct = facts("throw new TypeError('empty media type')");
    assert!(error_payload_credits(&pinned_old, &distinct));
    // A forwarded error or a message built at run time may be either one.
    assert!(!error_payload_credits(&pinned_old, &facts("throw header")));
    assert!(!error_payload_credits(
        &pinned_new,
        &facts("throw new TypeError(`invalid ${header}`)")
    ));
    for kind in [
        Kind::AssertRejectsObject,
        Kind::AvaThrowsObject,
        Kind::AvaThrowsAsyncObject,
    ] {
        assert!(!error_payload_credits(
            &payload(kind, "{ message: 'invalid media type' }"),
            &duplicate
        ));
    }
}

#[test]
fn a_class_only_change_is_pinned_by_a_class_check_and_not_by_a_message_check() {
    use TypeScriptErrorPayloadKind as Kind;
    // #17989: only the built-in class differs, so both versions carry the
    // same message for the same call.
    let facts = ErrorChangeFacts::read(
        Some(r#"throw new RangeError("negative value");"#),
        r#"throw new TypeError("negative value");"#,
    );
    assert!(facts.builtin_class_only);
    assert!(!facts.message_only);
    let credits = |kind, expected: &str| error_payload_credits(&payload(kind, expected), &facts);
    assert!(!credits(Kind::ThrowsLiteral, r#""negative value""#));
    assert!(!credits(Kind::RejectsThrowLiteral, r#""negative value""#));
    assert!(!credits(Kind::ThrowsRegex, "/^negative value$/"));
    assert!(!credits(
        Kind::ThrowsObject,
        r#"{ message: "negative value" }"#
    ));
    assert!(!credits(
        Kind::RejectsMatchObject,
        r#"{ message: "negative value" }"#
    ));
    assert!(!credits(
        Kind::AssertThrowsObject,
        r#"{ message: "negative value" }"#
    ));
    assert!(!credits(Kind::AssertThrowsRegex, "/^negative value$/"));
    assert!(!credits(
        Kind::AssertThrowsRegex,
        r"/^\w+: negative value$/"
    ));
    // A payload that names the class is on one side only.
    assert!(credits(Kind::ThrowsClass, "RangeError"));
    assert!(credits(
        Kind::RejectsMatchObject,
        r#"{ name: "RangeError", message: "negative value" }"#
    ));
    assert!(credits(
        Kind::AssertThrowsObject,
        r#"{ name: "RangeError", message: "negative value" }"#
    ));
    assert!(credits(
        Kind::AssertThrowsRegex,
        "/^RangeError: negative value$/"
    ));
    assert!(credits(
        Kind::AssertThrowsRegex,
        r"/^RangeError: \w+ value$/"
    ));
    // An alternation can match the other class through its second branch:
    // node's `assert.throws` passes for both classes with this pattern.
    assert!(!credits(
        Kind::AssertThrowsRegex,
        "/^TypeError:|^RangeError:/"
    ));
    assert!(!credits(
        Kind::AssertThrowsRegex,
        "/^RangeError: negative value$|^TypeError: negative value$/"
    ));
}

#[test]
fn a_class_only_change_needs_the_same_other_tokens_and_built_in_classes() {
    let read = |old: &str, new: &str| ErrorChangeFacts::read(Some(old), new).builtin_class_only;
    assert!(read(
        r#"if (a) throw new RangeError("x");"#,
        r#"if (a) throw new TypeError("x");"#
    ));
    assert!(read(
        "throw new RangeError(msg);",
        "throw new TypeError(msg);"
    ));
    // The message changes too.
    assert!(!read(
        r#"throw new RangeError("x");"#,
        r#"throw new TypeError("y");"#
    ));
    // The same class.
    assert!(!read(
        r#"throw new RangeError("x");"#,
        r#"throw new RangeError("x");"#
    ));
    // A user class may build its own message.
    assert!(!read(
        r#"throw new InputError("x");"#,
        r#"throw new TypeError("x");"#
    ));
    // The guard before the throw changes too.
    assert!(!read(
        r#"if (a) throw new RangeError("x");"#,
        r#"if (b) throw new TypeError("x");"#
    ));
    // A pure addition has no old side.
    assert!(!ErrorChangeFacts::read(None, r#"throw new TypeError("x");"#).builtin_class_only);
}

#[test]
fn callback_mismatch_owner_skips_unresolved_multiline_payload_locals() {
    use super::super::{
        OracleConfidence, OracleKind, OracleStrength, TypeScriptAssertion, TypeScriptErrorPayload,
        TypeScriptErrorPayloadKind, TypeScriptImport, TypeScriptTest,
        admission::TypeScriptAssertionAdmission,
    };
    use std::path::PathBuf;

    let throws_local = |body: &str| TypeScriptTest {
        name: "errors".into(),
        local_name: "errors".into(),
        describe_names: Vec::new(),
        file: PathBuf::from("test/index.test.js"),
        line: 4,
        body_text: body.into(),
        assertion_admission: TypeScriptAssertionAdmission::Recognized,
        assertions: vec![TypeScriptAssertion {
            matcher: "throws".into(),
            argument_count: 2,
            line: 5,
            oracle_kind: OracleKind::ExactErrorVariant,
            oracle_strength: OracleStrength::Strong,
            mock_payload: None,
            error_payload: Some(TypeScriptErrorPayload {
                expected: "{ message: 'x' }".into(),
                kind: TypeScriptErrorPayloadKind::ThrowsLiteral,
            }),
            observed_start: None,
            observed_file_len: None,
            observed_expression: Some("bad".into()),
            expected_value_or_variant: Some("{ message: 'x' }".into()),
            has_dynamic_matcher_arg: false,
            dynamic_expected_text: None,
            oracle_confidence: OracleConfidence::High,
            rendered_call: None,
            loose_number_expected: false,
            loose_literal_pin: false,
            expected_object_const: None,
            settles_subject: false,
            compares_reference_identity: false,
        }],
        reach_body_text: None,
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        expression_helpers_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        screen_query_unsafe_in_file: false,
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        harmless_spies_in_file: Default::default(),
        require_rebound_in_file: false,
        testing_module_receivers: Vec::new(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        conditional_registration: None,
        file_body_text: None,
        factory_call_line: None,
        runner_setup_hook_bodies: Vec::new(),
        setup_hook_bodies: Vec::new(),
        masked_file_text: Default::default(),
        imports_in_file: vec![TypeScriptImport {
            source: "../index.js".into(),
            imported: Some("parseStrict".into()),
            local: "parseStrict".into(),
            namespace: false,
        }]
        .into(),
    };

    assert!(!test_error_payload_callback_mismatch_owner(
        &throws_local(concat!(
            "parse('a')\n",
            "const bad = () =>\n",
            "  parse('')\n",
            "assert.throws(bad, { message: 'x' })"
        )),
        "parse",
        &[],
    ));
    assert!(test_error_payload_callback_mismatch_owner(
        &throws_local(concat!(
            "parse('a')\n",
            "const bad = () => parseStrict('')\n",
            "assert.throws(bad, { message: 'x' })"
        )),
        "parse",
        &[],
    ));
    // `runInFile` is not an import, so the file may route it to the owner.
    assert!(!test_error_payload_callback_mismatch_owner(
        &throws_local(concat!(
            "parse('a')\n",
            "const bad = () => runInFile('')\n",
            "assert.throws(bad, { message: 'x' })"
        )),
        "parse",
        &[],
    ));
}

#[test]
fn the_word_before_a_position_is_read_back_across_whitespace() {
    let before = |text: &str, word: &str| {
        let chars = text.chars().collect::<Vec<_>>();
        word_before_is(&chars, chars.len(), word)
    };
    assert!(before("const m = new", "new"));
    assert!(before("const m = new \n ", "new"));
    assert!(!before("const m = ", "new"));
    assert!(!before("ew", "new"));
    assert!(!before("", "new"));
}

#[test]
fn only_a_try_keyword_opens_a_try_block() {
    let inside = |text: &str| inside_try_block(&text.chars().collect::<Vec<_>>(), text.len());
    assert!(inside("{ try { a("));
    assert!(inside("try{ if (b) { a("));
    assert!(!inside("{ try { } a("));
    assert!(!inside("{ retry { a("));
    assert!(!inside("{ x.try { a("));
}
