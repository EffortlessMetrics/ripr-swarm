#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classifier"))]
use super::*;

const OWNER: &str = "#[cfg_attr(test, mockall::automock)]\npub trait Mailer {\n    fn send(&self, to: &str, body: &str) -> bool;\n}\n\npub const GRACE_DAYS: u32 = 30;\n\npub fn remind(mailer: &dyn Mailer, user: &str, overdue_days: u32) -> bool {\n    if GRACE_DAYS < overdue_days {\n        let body = format!(\"{user}, your book is {overdue_days} days late\");\n        return mailer.send(user, &body);\n    }\n    false\n}\n";

const TEST: &str = "    let mut mailer = MockMailer::new();\n    mailer.expect_send().with(eq(\"ann\"), always()).times(1).return_const(true);\n    assert!(remind(&mailer, \"ann\", 31));\n    assert!(!remind(&mailer, \"ann\", 30));";

fn gate(source: &str) -> Option<CountGate> {
    let root = parsed(source)?;
    let function = unique_plain_free_function(root.syntax(), "remind")?;
    CountGate::read(&function, root.syntax(), source)
}

/// Whether the test is counted on both sides. A source or gate that does
/// not read is an error, so a control cannot pass on a broken premise.
fn counted(owner: &str, body: &str) -> Result<bool, String> {
    let source = format!("{owner}#[test]\nfn t() {{\n{body}\n}}\n");
    let root = parsed(&source).ok_or("premise: the source parses")?;
    let gate = gate(&source).ok_or("premise: the owner gate reads")?;
    let test = unique_function(root.syntax(), "t").ok_or("premise: one test `t`")?;
    Ok(gate.counted_on_both_sides(&test, "remind"))
}

#[test]
fn the_corpus_shape_reads_and_counts() -> Result<(), String> {
    let read = gate(OWNER).ok_or("premise: the owner gate reads")?;
    assert_eq!(
        (
            read.parameter,
            read.receiver,
            read.bound,
            read.mock_type.as_str(),
            read.expectation.as_str(),
            read.condition_line,
        ),
        (2, 0, 30, "MockMailer", "expect_send", 9)
    );
    assert!(read.takes(31) && !read.takes(30));
    assert!(counted(OWNER, TEST)?);
    Ok(())
}

#[test]
fn other_owner_shapes_the_rule_reads() -> Result<(), String> {
    for (label, owner) in [
        (
            "literal bound",
            OWNER.replace("GRACE_DAYS < overdue_days", "overdue_days > 30"),
        ),
        ("impl trait", OWNER.replace("&dyn Mailer", "&impl Mailer")),
        (
            "plain automock",
            OWNER.replace("#[cfg_attr(test, mockall::automock)]", "#[automock]"),
        ),
        (
            "statement call",
            OWNER.replace(
                "return mailer.send(user, &body);",
                "mailer.send(user, &body);\n        return true;",
            ),
        ),
        (
            "tail call",
            OWNER.replace("-> bool;\n}", ";\n}").replace(
                "        return mailer.send(user, &body);\n",
                "        mailer.send(user, &body)\n",
            ),
        ),
        (
            "let call",
            OWNER.replace(
                "return mailer.send(user, &body);",
                "let sent = mailer.send(user, &body);\n        return sent;",
            ),
        ),
    ] {
        assert!(counted(&owner, TEST)?, "{label}");
    }
    Ok(())
}

#[test]
fn other_test_shapes_the_rule_counts() -> Result<(), String> {
    for body in [
        TEST.replace(".times(1)", ".once()"),
        TEST.replace("MockMailer::new()", "MockMailer::default()"),
        TEST.replace("return_const(true)", "return_once(|| true)").replace("|| true", "true"),
        TEST.replace("return_const(true)", "return_const_st(true)"),
        // Example 6: the count alone, with no assertion.
        "    let mut mailer = MockMailer::new();\n    mailer.expect_send().times(1).return_const(true);\n    remind(&mailer, \"ann\", 31);\n    remind(&mailer, \"ann\", 30);".to_string(),
        TEST.replace(
            "assert!(remind(&mailer, \"ann\", 31));",
            "assert_eq!(remind(&mailer, \"ann\", 31), true);",
        ),
        TEST.replace(
            "assert!(remind(&mailer, \"ann\", 31));",
            "let sent = remind(&mailer, \"ann\", 31);",
        ),
        TEST.replace(
            "assert!(!remind(&mailer, \"ann\", 30));",
            "remind(&mailer, \"ann\", 30);",
        ),
        // A far input on the taken side counts toward `times`.
        TEST.replace(".times(1)", ".times(2)") + "\n    assert!(remind(&mailer, \"ann\", 90));",
        // A far skipped input adds no call.
        TEST.to_string() + "\n    assert!(!remind(&mailer, \"ann\", 2));",
        // Another method's expectation leaves this count alone.
        TEST.replace(
            "    assert!(remind",
            "    mailer.expect_close().times(3).return_const(());\n    assert!(remind",
        ),
        // A message argument that names neither the owner nor the mock.
        TEST.replace("\"ann\", 30));", "\"ann\", 30), \"day {}\", 30);"),
    ] {
        assert!(counted(OWNER, &body)?, "{body}");
    }
    Ok(())
}

#[test]
fn tests_the_count_cannot_vouch_for_are_not_counted() -> Result<(), String> {
    for body in [
        // One side only, or far from the edge.
        TEST.replace("    assert!(!remind(&mailer, \"ann\", 30));", ""),
        TEST.replace("    assert!(remind(&mailer, \"ann\", 31));", "")
            .replace(".times(1)", ".times(0)"),
        TEST.replace("31", "40").replace("30));", "3));"),
        // A count the current code does not meet: ripr misreads the test.
        TEST.replace(".times(1)", ".times(2)"),
        // Counts mockall reads as a range, or none at all.
        TEST.replace(".times(1)", ".times(1..3)"),
        TEST.replace(".times(1)", ""),
        TEST.replace(".times(1)", ".times(1).times(1)"),
        TEST.replace(".times(1)", ".times(1).in_sequence(&mut seq)"),
        // A second expectation on the same method.
        TEST.replace(
            "    assert!(remind",
            "    mailer.expect_send().times(1).return_const(true);\n    assert!(remind",
        ),
        // A call outside mockall's count, or a mock that never drops.
        TEST.to_string() + "\n    mailer.checkpoint();",
        TEST.to_string() + "\n    std::mem::forget(mailer);",
        TEST.replace(
            "let mut mailer = MockMailer::new();",
            "let mut mailer = std::mem::ManuallyDrop::new(MockMailer::new());",
        ),
        // A second name for the mock, or a call through another mock.
        TEST.to_string() + "\n    let other = &mailer;",
        TEST.replace(
            "remind(&mailer, \"ann\", 30)",
            "remind(&spare, \"ann\", 30)",
        ),
        // Calls that may not run, or not once.
        TEST.replace(
            "assert!(!remind(&mailer, \"ann\", 30));",
            "if true { remind(&mailer, \"ann\", 30); }",
        ),
        TEST.replace(
            "assert!(!remind(&mailer, \"ann\", 30));",
            "assert!(true || remind(&mailer, \"ann\", 30));",
        ),
        TEST.replace(
            "assert!(!remind(&mailer, \"ann\", 30));",
            "assert!(true, \"{}\", remind(&mailer, \"ann\", 30));",
        ),
        TEST.replace(
            "assert!(!remind(&mailer, \"ann\", 30));",
            "for _ in 0..1 { remind(&mailer, \"ann\", 30); }",
        ),
        // An input the rule cannot read.
        TEST.replace(
            "assert!(!remind(&mailer, \"ann\", 30));",
            "let day = 30;\n    assert!(!remind(&mailer, \"ann\", day));",
        ),
        // A second mock binding.
        TEST.to_string() + "\n    let mut spare = MockMailer::new();",
        // Names that defeat mockall's count without naming the mock.
        TEST.to_string() + "\n    let _ = std::panic::catch_unwind;",
        TEST.to_string() + "\n    let _ = std::process::exit;",
        TEST.to_string() + "\n    let _ = Box::leak;",
        // A raw identifier still names the mock.
        TEST.to_string() + "\n    let _keep = std::mem::MaybeUninit::new(r#mailer);",
        // Calls that never run: an unawaited `async` block, a labeled
        // block left early.
        TEST.replace(
            "assert!(!remind(&mailer, \"ann\", 30));",
            "let _ = async { remind(&mailer, \"ann\", 30) };",
        ),
        TEST.replace(
            "assert!(!remind(&mailer, \"ann\", 30));",
            "'skip: {\n        break 'skip;\n        remind(&mailer, \"ann\", 30);\n    }",
        ),
        // An expectation bound to a second name, then widened.
        TEST.replace(
            "    mailer.expect_send().with(eq(\"ann\"), always()).times(1).return_const(true);",
            "    let e = mailer.expect_send().times(1).return_const(true);\n    e.times(1..3);",
        ),
        // Arity, `&mut` and a typed mock binding.
        TEST.replace("remind(&mailer, \"ann\", 30)", "remind(&mailer, 30)"),
        TEST.replace(
            "remind(&mailer, \"ann\", 30)",
            "remind(&mut mailer, \"ann\", 30)",
        ),
        TEST.replace(
            "let mut mailer = MockMailer::new();",
            "let mut mailer: MockMailer = MockMailer::new();",
        ),
    ] {
        assert!(!counted(OWNER, &body)?, "{body}");
    }
    // The shared test gates refuse these.
    for body in [
        TEST.replace("return_const(true)", "returning(|_, _| true)"),
        TEST.to_string() + "\n    return;",
        TEST.replace(
            "    assert!(!remind",
            "    #[cfg(any())]\n    assert!(!remind",
        ),
        "    skip!();\n".to_string() + TEST,
    ] {
        assert!(!counted(OWNER, &body)?, "{body}");
    }
    let should_panic = format!("{OWNER}#[test]\n#[should_panic]\nfn t() {{\n{TEST}\n}}\n");
    let root = parsed(&should_panic).ok_or("premise: the source parses")?;
    let read = gate(&should_panic).ok_or("premise: the owner gate reads")?;
    let test = unique_function(root.syntax(), "t").ok_or("premise: one test `t`")?;
    assert!(!read.counted_on_both_sides(&test, "remind"));
    Ok(())
}

#[test]
fn owners_whose_call_count_is_not_plain_are_not_read() {
    for (label, owner) in [
        (
            "else branch",
            OWNER.replace(
                "    }\n    false",
                "    } else {\n        return false;\n    }\n    false",
            ),
        ),
        (
            "earlier statement",
            OWNER.replace("    if GRACE", "    let today = 1;\n    if GRACE"),
        ),
        (
            "equality",
            OWNER.replace("GRACE_DAYS < overdue_days", "overdue_days == GRACE_DAYS"),
        ),
        (
            "non-integer parameter",
            OWNER.replace("overdue_days: u32", "overdue_days: Days"),
        ),
        (
            "non-integer const",
            OWNER.replace("GRACE_DAYS: u32", "GRACE_DAYS: Days"),
        ),
        ("computed const", OWNER.replace("= 30;", "= 15 * 2;")),
        (
            "shadowed const",
            OWNER.replace("    if GRACE", "    let GRACE_DAYS = 1;\n    if GRACE"),
        ),
        (
            "second const binding",
            OWNER.replace(
                "pub fn remind",
                "mod m { const GRACE_DAYS: u32 = 9; }\npub fn remind",
            ),
        ),
        (
            "mutable reference",
            OWNER.replace("&dyn Mailer", "&mut dyn Mailer"),
        ),
        (
            "boxed receiver",
            OWNER.replace("&dyn Mailer", "Box<dyn Mailer>"),
        ),
        (
            "second call",
            OWNER.replace("    false\n}", "    mailer.send(user, \"\");\n    false\n}"),
        ),
        (
            "receiver passed on",
            OWNER.replace("    false\n}", "    audit(mailer);\n    false\n}"),
        ),
        (
            "call in a loop",
            OWNER.replace(
                "return mailer.send(user, &body);",
                "for _ in 0..2 { mailer.send(user, &body); }\n        return true;",
            ),
        ),
        (
            "call in a branch",
            OWNER.replace(
                "return mailer.send(user, &body);",
                "if user.is_empty() { return mailer.send(user, &body); }\n        return true;",
            ),
        ),
        (
            "early return",
            OWNER.replace(
                "        let body",
                "        if user.is_empty() { return false; }\n        let body",
            ),
        ),
        (
            "try before",
            OWNER.replace(
                "        let body",
                "        let n = parse(user)?;\n        let body",
            ),
        ),
        ("other macro", OWNER.replace("format!", "log!")),
        (
            "closure call",
            OWNER.replace(
                "return mailer.send(user, &body);",
                "let send = || mailer.send(user, &body);\n        return send();",
            ),
        ),
        (
            "not automocked",
            OWNER.replace("#[cfg_attr(test, mockall::automock)]\n", ""),
        ),
        ("method not declared", OWNER.replace("fn send(", "fn post(")),
        (
            "generic trait",
            OWNER
                .replace("pub trait Mailer {", "pub trait Mailer<T> {")
                .replace("&dyn Mailer", "&dyn Mailer<u8>"),
        ),
        (
            "async owner",
            OWNER.replace("pub fn remind", "pub async fn remind"),
        ),
        (
            "lifetime receiver",
            OWNER.replace("&dyn Mailer", "&'a dyn Mailer"),
        ),
        (
            "bound list",
            OWNER.replace("&dyn Mailer", "&(dyn Mailer + Send)"),
        ),
        (
            "qualified trait",
            OWNER.replace("&dyn Mailer", "&dyn crate::Mailer"),
        ),
        (
            "mutable receiver binding",
            OWNER.replace("mailer: &dyn", "mut mailer: &dyn"),
        ),
        (
            "trait declared twice",
            OWNER.replace(
                "pub const",
                "mod m { pub trait Mailer { fn send(&self); } }\npub const",
            ),
        ),
        (
            "await before",
            OWNER.replace(
                "        let body",
                "        ready().await;\n        let body",
            ),
        ),
        (
            "shadowed const after the guard",
            OWNER.replace("    false\n}", "    let GRACE_DAYS = 1;\n    false\n}"),
        ),
        (
            "raw receiver after",
            OWNER.replace(
                "    false\n}",
                "    r#mailer.send(user, \"\");\n    false\n}",
            ),
        ),
    ] {
        // The owner still parses and is the plain free function, so
        // the refusal is the gate's own.
        let root = parsed(&owner);
        assert!(
            root.as_ref()
                .is_some_and(|root| unique_function(root.syntax(), "remind").is_some()),
            "premise: {label} parses"
        );
        assert!(gate(&owner).is_none(), "{label}");
    }
}

#[test]
fn a_const_input_is_not_read_as_its_value() -> Result<(), String> {
    // In the owner's own file too: a glob import or a macro-defined
    // item can rebind the name where the test reads it.
    let body = TEST.replace("\"ann\", 30)", "\"ann\", GRACE_DAYS)");
    assert!(!counted(OWNER, &body)?);
    assert!(counted(OWNER, TEST)?);
    Ok(())
}

#[test]
fn the_old_line_must_move_the_same_edge() -> Result<(), String> {
    let gate = gate(OWNER).ok_or("premise: the owner gate reads")?;
    // Same parameter, same direction: an edge move.
    assert!(gate.old_condition_moves_edge("overdue_days > GRACE_DAYS"));
    assert!(gate.old_condition_moves_edge("    if overdue_days >= GRACE_DAYS {"));
    assert!(gate.old_condition_moves_edge("GRACE_DAYS < overdue_days"));
    // An inversion takes the opposite input, so the count is the same.
    assert!(!gate.old_condition_moves_edge("overdue_days <= GRACE_DAYS"));
    assert!(!gate.old_condition_moves_edge("if overdue_days < 30 {"));
    assert!(!gate.old_condition_moves_edge("GRACE_DAYS >= overdue_days"));
    // Another parameter, equality, a call or a macro are not edge moves.
    assert!(!gate.old_condition_moves_edge("limit > GRACE_DAYS"));
    assert!(!gate.old_condition_moves_edge("overdue_days == GRACE_DAYS"));
    assert!(!gate.old_condition_moves_edge("if overdue_days != 30 {"));
    assert!(!gate.old_condition_moves_edge("check(overdue_days)"));
    assert!(!gate.old_condition_moves_edge("overdue_days > limit!()"));
    Ok(())
}

#[test]
fn a_file_that_declares_or_imports_the_mock_name_is_not_counted() -> Result<(), String> {
    assert!(counted(OWNER, TEST)?);
    for (label, extra) in [
        ("a local struct", "struct MockMailer;\n"),
        ("an imported name", "use fakes::MockMailer;\n"),
        ("a local alias", "type MockMailer = Fake;\n"),
        ("a foreign glob", "use fakes::*;\n"),
        ("a doubled super glob", "use super::super::*;\n"),
        ("a glob under a super-suffixed name", "use mysuper::*;\n"),
        ("a local macro", "macro_rules! stand_in { () => {}; }\n"),
    ] {
        let owner = format!("{OWNER}{extra}");
        assert!(!counted(&owner, TEST)?, "{label}");
    }
    Ok(())
}
