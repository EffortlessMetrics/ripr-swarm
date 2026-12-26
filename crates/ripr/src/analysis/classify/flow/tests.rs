#![cfg(not(ripr_lib_test_skip = "analysis::classify::flow"))]
use super::super::propagation_witness::PathCompleteness;
use super::*;
use crate::analysis::facts::FunctionSourceRole;
use crate::analysis::rust_index::ReturnFact;
use std::path::PathBuf;

/// #15274: the inline tail `if` names its value arms exactly, and a
/// value only part of an arm, a multi-line `if`, or an arm with
/// statements is not an arm.
#[test]
fn an_inline_tail_if_names_only_its_whole_value_arms() {
    let returned = "if x % 2 == 0 { None } else { Some(0) }";
    assert!(inline_tail_if_has_arm(returned, "None"));
    assert!(inline_tail_if_has_arm(returned, " Some(0) "));
    assert!(!inline_tail_if_has_arm(returned, "0"));
    assert!(!inline_tail_if_has_arm(returned, "x % 2 == 0"));
    assert!(!inline_tail_if_has_arm("if a { 1 }\nelse { 2 }", "1"));
    assert!(!inline_tail_if_has_arm("if a { log(); 1 } else { 2 }", "1"));
    assert!(!inline_tail_if_has_arm(
        "if a { 1 } else if b { 2 } else { 3 }",
        "3"
    ));
    assert!(!inline_tail_if_has_arm("Some(1)", "Some(1)"));
    // A trailing comment does not hide the arms.
    assert!(inline_tail_if_has_arm(
        "if a { None } else { Some(0) } // even inputs",
        "None"
    ));
}

/// #15189: a long line's memoized arm reading equals the scan, also
/// when lines alternate and when only an arm's string differs.
#[test]
fn memoized_inline_arm_reading_equals_the_scan_for_long_lines() -> Result<(), String> {
    let chain = |arm_text: &str, last: &str| {
        let mut line = String::from("if a == 0 { r = 1; }");
        for arm in 1..200 {
            line.push_str(&format!(" else if a == {arm} {{ {arm_text} }}"));
        }
        line.push_str(&format!(" else {{ {last} }}"));
        line
    };
    let lines = [
        chain("r = 1;", "r = 1;"),
        chain("r = 1;", "r = 2;"),
        chain("r = \"yes\";", "r = \"low\";"),
        chain("r = 1; // { note", "r = 1;"),
        "if a { r = 1; } else { r = 1; }".to_string(),
    ];
    if !lines[..4].iter().all(|line| line.len() >= 1024) {
        return Err("chains must be long enough to enter the memo".to_string());
    }
    for round in 0..3 {
        for line in &lines {
            let expected = scan_inline_arms_all_agree(line);
            for _repeat in 0..round + 1 {
                if inline_arms_all_agree(line) != expected {
                    return Err(format!(
                        "round {round}: memo differs from the scan for {line:?}"
                    ));
                }
            }
        }
    }
    if !inline_arms_all_agree(&lines[0]) || inline_arms_all_agree(&lines[1]) {
        return Err("an all-agreeing chain and a differing chain read the same".to_string());
    }
    Ok(())
}

/// #15189: every seam of one long `else if` line asks the arm reading
/// through the memo, so the full scan runs once, not once per seam.
#[test]
fn one_long_line_is_scanned_for_inline_arms_once_across_its_seams() -> Result<(), String> {
    let mut line = String::from("if a == 0 { 0 }");
    for arm in 1..64 {
        line.push_str(&format!(" else if a == {arm} {{ {arm} }}"));
    }
    line.push_str(" else { a }");
    if line.len() < 1024 {
        return Err(format!(
            "line is {} bytes, below the memo floor",
            line.len()
        ));
    }
    FLOW_SCANS.with(|cell| cell.set((0, 0)));
    for seam in 0..64 {
        if inline_arms_all_agree(&line) {
            return Err(format!("seam {seam}: differing arms read as agreeing"));
        }
    }
    let (arm_scans, _) = FLOW_SCANS.with(std::cell::Cell::get);
    if arm_scans != 1 {
        return Err(format!(
            "64 seams ran {arm_scans} full arm scans, expected 1"
        ));
    }
    Ok(())
}

/// #15189: every predicate probe of one long body asks the mutation
/// reading through the memo, so the full scan runs once per body.
#[test]
fn one_long_body_is_scanned_for_local_mutation_once_across_its_probes() -> Result<(), String> {
    let filler = "    if a == 3 { 3 } else { 4 };\n".repeat(64);
    let body = format!("{{\n{filler}    let mut z = 1;\n}}");
    FLOW_SCANS.with(|cell| cell.set((0, 0)));
    for probe in 0..1900 {
        if !body_may_mutate_locals(&body) {
            return Err(format!(
                "probe {probe}: `let mut` body read as not mutating"
            ));
        }
    }
    let (_, body_scans) = FLOW_SCANS.with(std::cell::Cell::get);
    if body_scans != 1 {
        return Err(format!(
            "1,900 probes ran {body_scans} full body scans, expected 1"
        ));
    }
    Ok(())
}

/// #15189: a long body's memoized mutation reading equals the scan, also
/// when bodies alternate and when the only `&mut` sits in a comment.
#[test]
fn memoized_body_mutation_reading_equals_the_scan_for_long_bodies() -> Result<(), String> {
    let filler = "    if a == 1 { 1 } else { 2 };\n".repeat(64);
    let bodies = [
        format!("{{\n{filler}    bump(&mut x);\n}}"),
        format!("{{\n{filler}    // bump(&mut x);\n}}"),
        format!("{{\n{filler}    let mut y = 1;\n}}"),
        format!("{{\n{filler}}}"),
    ];
    for round in 0..3 {
        for body in &bodies {
            if body.len() < 1024 {
                return Err("bodies must be long enough to enter the memo".to_string());
            }
            let expected = scan_body_may_mutate_locals(body);
            for _repeat in 0..round + 1 {
                if body_may_mutate_locals(body) != expected {
                    return Err(format!("round {round}: memo differs from the scan"));
                }
            }
        }
    }
    let answers: Vec<bool> = bodies
        .iter()
        .map(|body| body_may_mutate_locals(body))
        .collect();
    if answers != [true, false, true, false] {
        return Err(format!("mutation readings were {answers:?}"));
    }
    Ok(())
}

/// #7063: a turbofish `Err::<T, E>(..)` constructs the same error as
/// `Err(..)`, so its return-value sink is the error variant, not the
/// nearest plain return.
#[test]
fn turbofish_err_return_sinks_to_the_error_variant() {
    let owner = function(
        "pub fn refund(amount: i64) -> Result<i64, PayError> {\n    if amount > 10_000 {\n        return Err::<i64, PayError>(PayError::Limit);\n    }\n    Ok(amount)\n}",
    );
    for family in [ProbeFamily::ReturnValue, ProbeFamily::SideEffect] {
        let probe = probe(
            family.clone(),
            "return Err::<i64, PayError>(PayError::Limit);",
            3,
        );
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ErrorVariant
                    && sink.text == "Result::Err(PayError::Limit)"),
            "{family:?}: {sinks:?}"
        );
    }

    // A custom `MyErr::<E>(..)` constructor is not `Result::Err`; the
    // `Err::<` inside its name must not bind the error identity.
    let custom = function(
        "pub fn refund(amount: i64) -> MyErr<PayError> {\n    if amount > 10_000 {\n        return MyErr::<PayError>(PayError::Limit);\n    }\n    MyErr::<PayError>(PayError::None)\n}",
    );
    for family in [ProbeFamily::ReturnValue, ProbeFamily::SideEffect] {
        let probe = probe(
            family.clone(),
            "return MyErr::<PayError>(PayError::Limit);",
            3,
        );
        let sinks = local_flow_sinks(&probe, Some(&custom));
        assert!(
            sinks
                .iter()
                .all(|sink| sink.kind != FlowSinkKind::ErrorVariant),
            "{family:?}: {sinks:?}"
        );
    }

    // A discarded turbofish `Err` propagates nowhere.
    for discarded in [
        "drop(Err::<(), PayError>(PayError::Limit));",
        "let _ = Err::<(), PayError>(PayError::Limit);",
    ] {
        let probe = probe(ProbeFamily::SideEffect, discarded, 3);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            sinks.iter().all(|sink| sink.kind == FlowSinkKind::Unknown),
            "{discarded}: {sinks:?}"
        );
    }
}

/// #7100: a return-value probe on the payload line of a multi-line
/// `return Err(..)` sinks to the constructed error variant, not to the
/// owner's later `Ok(..)` tail, with the payload text the error-path probe
/// on that line reads; a payload the variant reader cannot name
/// keeps the existing return reading.
#[test]
fn multi_line_err_payload_sinks_to_the_error_variant() {
    for (constructor, body_line) in [
        (
            "return Err::<i64, PayError>(",
            "            PayError::Other,",
        ),
        ("return Err(", "            PayError::Other,"),
    ] {
        let mut owner = function(&format!(
            "pub fn pay(amount: i64) -> Result<i64, PayError> {{\n    if amount > 100 {{\n        {constructor}\n{body_line}\n        );\n    }}\n    Ok(amount)\n}}"
        ));
        owner.returns = vec![
            ReturnFact {
                line: 3,
                text: constructor.to_string(),
            },
            ReturnFact {
                line: 7,
                text: "Ok(amount)".to_string(),
            },
        ];
        let probe = probe(ProbeFamily::ReturnValue, body_line.trim(), 4);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert_eq!(
            sinks
                .iter()
                .map(|sink| (sink.kind.clone(), sink.text.as_str(), sink.line))
                .collect::<Vec<_>>(),
            vec![(FlowSinkKind::ErrorVariant, "PayError::Other", 4)],
            "{constructor}"
        );
    }

    // A payload computed by a `match` names no single variant, so the
    // probe keeps the nearest-return reading.
    let mut computed = function(
        "pub fn pay(amount: i64) -> Result<i64, PayError> {\n    if amount > 100 {\n        return Err(match amount {\n            101 => PayError::Other,\n            _ => PayError::Limit,\n        });\n    }\n    Ok(amount)\n}",
    );
    computed.returns = vec![ReturnFact {
        line: 8,
        text: "Ok(amount)".to_string(),
    }];
    let match_probe = probe(ProbeFamily::ReturnValue, "101 => PayError::Other,", 4);
    let sinks = local_flow_sinks(&match_probe, Some(&computed));
    assert!(
        sinks
            .iter()
            .all(|sink| sink.kind != FlowSinkKind::ErrorVariant),
        "{sinks:?}"
    );

    // Many one-line returns: a probe on an ordinary `return Ok(..)` line is
    // not a split payload line, and one-line `Err` returns elsewhere in the
    // body do not make it one.
    let mut lines = vec!["pub fn pick(n: i64) -> Result<i64, PayError> {".to_string()];
    for value in 0..200 {
        if value % 2 == 0 {
            lines.push(format!("    if n == {value} {{ return Ok({value}); }}"));
        } else {
            lines.push(format!(
                "    if n == {value} {{ return Err(PayError::Other); }}"
            ));
        }
    }
    lines.push("    Ok(n)".to_string());
    lines.push("}".to_string());
    let mut many = function(&lines.join("\n"));
    many.returns = vec![ReturnFact {
        line: lines.len() - 1,
        text: "Ok(n)".to_string(),
    }];
    // `lines[index]` is source line `index + 1` (the owner starts on line 1).
    for index in [1, 2, 100, 199, 200] {
        let probe = probe(ProbeFamily::ReturnValue, lines[index].trim(), index + 1);
        assert!(
            !is_multi_line_err_payload(&probe, Some(&many)),
            "line {index}"
        );
    }
    // A payload line can follow a comment inside the split call.
    let mut commented = function(
        "pub fn pay(amount: i64) -> Result<i64, PayError> {\n    if amount > 100 {\n        return Err(\n            // over the limit\n            PayError::Other,\n        );\n    }\n    Ok(amount)\n}",
    );
    commented.returns = vec![ReturnFact {
        line: 7,
        text: "Ok(amount)".to_string(),
    }];
    let probe = probe(ProbeFamily::ReturnValue, "PayError::Other,", 5);
    assert!(is_multi_line_err_payload(&probe, Some(&commented)));
}

/// #7100 review: only the owner's own `return Err(<variant>)` counts. A
/// module whose name starts with `return` is not the keyword; a conversion,
/// a wrapping `Ok(Err(..))`, an uncalled closure, an `async` block and a
/// nested item all keep the existing return reading.
#[test]
fn multi_line_err_payload_needs_the_owners_bare_err_variant() {
    let split = |opening: &str, payload: &str, closing: &str| {
        let mut owner = function(&format!(
            "pub fn pay(amount: i64) -> Result<i64, PayError> {{\n    if amount > 100 {{\n{opening}\n            {payload}\n{closing}\n    }}\n    Ok(amount)\n}}"
        ));
        owner.returns = vec![ReturnFact {
            line: 7,
            text: "Ok(amount)".to_string(),
        }];
        let payload_line = 3 + opening.lines().count();
        let payload_probe = probe(ProbeFamily::ReturnValue, payload, payload_line);
        is_multi_line_err_payload(&payload_probe, Some(&owner))
    };
    for payload in [
        "errors::PayError::Other,",
        "return_errors::PayError::Other,",
        "PayError::Code(7),",
        "PayError::Limit { at: 3 },",
    ] {
        assert!(
            split("        return Err(", payload, "        );"),
            "{payload}"
        );
    }
    let rejected = [
        (
            "        return Err(",
            "PayError::Other.into(),",
            "        );",
        ),
        ("        return Ok(Err(", "PayError::Other,", "        ));"),
        (
            "        let later = || {\n        return Err(",
            "PayError::Other,",
            "        );\n        };",
        ),
        (
            "        let later = async {\n        return Err(",
            "PayError::Other,",
            "        );\n        };",
        ),
        (
            "        fn later() -> Result<i64, PayError> {\n        return Err(",
            "PayError::Other,",
            "        );\n        }",
        ),
    ];
    for (opening, payload, closing) in rejected {
        assert!(!split(opening, payload, closing), "{opening} {payload}");
    }
}

/// #15029: a char-literal chain on the owner's tail sinks to the return
/// like its integer twin; a lifetime is not a char literal.
#[test]
fn char_literal_tail_reaches_the_return_sink() {
    for text in [
        "c == ',' || c == ';'",
        "c == '\\n'",
        "c == '\\''",
        "c == '\\u{1F600}'",
    ] {
        assert!(contains_char_literal(text), "{text}");
        assert!(is_obvious_return_expression(text), "{text}");
    }
    for text in ["x as &'a str", "a || b", "'", "''", "'a"] {
        assert!(!contains_char_literal(text), "{text}");
    }
    let owner = tail_owner("pub fn is_sep(c: char) -> bool {\n    c == ',' || c == ';'\n}");
    let probe = probe(ProbeFamily::ReturnValue, "c == ',' || c == ';'", 2);
    let sinks = local_flow_sinks(&probe, Some(&owner));
    assert_eq!(sinks.len(), 1, "{sinks:?}");
    assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue, "{sinks:?}");
}

/// #15274: the return-value probe of a comparison that is the owner's
/// whole tail reaches the return sink whatever its operands spell, as
/// its predicate twin does.
#[test]
fn name_only_comparison_tail_reaches_the_return_sink() {
    for (body, expression) in [
        (
            "pub fn over_limit(n: u32) -> bool {\n    n >= LIMIT\n}",
            "n >= LIMIT",
        ),
        (
            "pub fn under(n: u32) -> bool {\n    n < limits::MAX\n}",
            "n < limits::MAX",
        ),
        (
            "pub fn over_limit(n: u32) -> bool {\n    (n >= LIMIT)\n}",
            "n >= LIMIT",
        ),
    ] {
        assert!(!is_obvious_return_expression(expression), "{expression}");
        let owner = tail_owner(body);
        let sinks = local_flow_sinks(
            &probe(ProbeFamily::ReturnValue, expression, 2),
            Some(&owner),
        );
        assert_eq!(sinks.len(), 1, "{body}: {sinks:?}");
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue, "{body}");
        assert_eq!(sinks[0].text, expression, "{body}");
        assert_eq!(sinks[0].line, 2, "{body}");
    }
}

/// A tail over a local, or over a parameter the body rebinds, is computed
/// inside the owner: no reader maps a test's arguments to it, so crediting
/// the return would credit a boundary nobody established (RIPR-SPEC-0158
/// example 5, verdict-corpus case `spec-b-0158-dynamic-default`).
#[test]
fn name_only_comparison_tail_over_a_local_keeps_the_unknown_sink() {
    for (body, expression) in [
        (
            "pub fn hit(input: &str, delim: char) -> bool {\n    let floor = input.len().min(1);\n    let end = input.rfind(delim).map_or(floor, |idx| idx);\n    let start = delim.len_utf8();\n    end >= start\n}",
            "end >= start",
        ),
        (
            "pub fn over_limit(n: u32) -> bool {\n    let n = n / 2;\n    n >= LIMIT\n}",
            "n >= LIMIT",
        ),
        (
            "pub fn over_limit(n: u32) -> bool {\n    let (n, _) = split(n);\n    n >= LIMIT\n}",
            "n >= LIMIT",
        ),
        (
            "pub fn over_limit(n: u32) -> bool {\n    let LIMIT = n;\n    n >= LIMIT\n}",
            "n >= LIMIT",
        ),
    ] {
        let owner = tail_owner(body);
        let line = body.lines().count() - 1;
        let sinks = local_flow_sinks(
            &probe(ProbeFamily::ReturnValue, expression, line),
            Some(&owner),
        );
        assert_eq!(sinks.len(), 1, "{body}: {sinks:?}");
        assert_eq!(sinks[0].kind, FlowSinkKind::Unknown, "{body}");
    }
    // Two parameters, a field, or no parameter at all: no reader pairs a
    // test's arguments to that boundary.
    for (signature, expression) in [
        ("width: usize, limit: usize", "width <= limit"),
        ("n: u32, limits: &Limits", "n < limits.max"),
        ("&self, n: u32", "n >= self.max"),
        ("_n: u32", "FLOOR >= LIMIT"),
    ] {
        let body = format!("pub fn fits({signature}) -> bool {{\n    {expression}\n}}");
        let owner = tail_owner(&body);
        let sinks = local_flow_sinks(
            &probe(ProbeFamily::ReturnValue, expression, 2),
            Some(&owner),
        );
        assert_eq!(sinks[0].kind, FlowSinkKind::Unknown, "{body}");
    }
    // An equality over names has no boundary to hold a test to.
    for expression in ["a == b", "b != a"] {
        let body = format!("pub fn same(a: &str, b: &str) -> bool {{\n    {expression}\n}}");
        let owner = tail_owner(&body);
        let sinks = local_flow_sinks(
            &probe(ProbeFamily::ReturnValue, expression, 2),
            Some(&owner),
        );
        assert_eq!(sinks[0].kind, FlowSinkKind::Unknown, "{body}");
    }
    // A statement that binds nothing the tail reads changes nothing.
    let owner = tail_owner(
        "pub fn over_limit(n: u32) -> bool {\n    let _guard = enter();\n    n >= LIMIT\n}",
    );
    let sinks = local_flow_sinks(
        &probe(ProbeFamily::ReturnValue, "n >= LIMIT", 3),
        Some(&owner),
    );
    assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue, "{sinks:?}");
}

/// #15274: a tail that spells a value keeps the sink it had, with its
/// literals intact. Reading it through the comparison-tail reader would
/// blank them (`c ==     || c == `) and break the witness match.
#[test]
fn literal_comparison_tail_keeps_its_own_return_sink_text() {
    for (body, expression) in [
        (
            "pub fn is_sep(c: char) -> bool {\n    c == ',' || c == ';'\n}",
            "c == ',' || c == ';'",
        ),
        (
            "pub fn is_flag(flag: &str) -> bool {\n    flag == \"-v\"\n}",
            "flag == \"-v\"",
        ),
        (
            "pub fn over_limit(n: u32) -> bool {\n    n >= 1000\n}",
            "n >= 1000",
        ),
    ] {
        let owner = tail_owner(body);
        let sinks = local_flow_sinks(
            &probe(ProbeFamily::ReturnValue, expression, 2),
            Some(&owner),
        );
        assert_eq!(sinks.len(), 1, "{body}: {sinks:?}");
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue, "{body}");
        assert_eq!(sinks[0].text, expression, "{body}");
    }
}

/// #15274: only the owner's whole one-comparison tail is read. A unit
/// owner, a `let`-bound comparison, a connective tail whose other operand
/// can mask the change, a comparison that is a statement, and a probe
/// retargeted from other changed text keep the unknown sink.
#[test]
fn name_only_comparison_off_the_owner_tail_keeps_the_unknown_sink() {
    for (body, expression, after) in [
        (
            "pub fn check(n: u32) {\n    n >= LIMIT\n}",
            "n >= LIMIT",
            "n >= LIMIT",
        ),
        (
            "pub fn over(n: u32) -> bool {\n    let over = n >= LIMIT;\n    over\n}",
            "n >= LIMIT",
            "let over = n >= LIMIT;",
        ),
        (
            "pub fn over(n: u32, ready: bool) -> bool {\n    n >= LIMIT && ready\n}",
            "n >= LIMIT && ready",
            "n >= LIMIT && ready",
        ),
        (
            "pub fn over(n: u32, ready: bool) -> bool {\n    n >= LIMIT\n        && ready\n}",
            "n >= LIMIT",
            "n >= LIMIT",
        ),
        (
            "pub fn over(n: u32) -> bool {\n    n >= LIMIT;\n    true\n}",
            "n >= LIMIT",
            "n >= LIMIT",
        ),
        (
            "pub fn over(n: u32) -> bool {\n    n >= LIMIT\n}",
            "n >= LIMIT",
            "limit()",
        ),
    ] {
        let owner = tail_owner(body);
        let mut probe = probe(ProbeFamily::ReturnValue, expression, 2);
        probe.after = Some(after.to_string());
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert_eq!(sinks.len(), 1, "{body}: {sinks:?}");
        assert_eq!(sinks[0].kind, FlowSinkKind::Unknown, "{body}: {sinks:?}");
    }
    // Another function's probe never borrows this owner's tail.
    let owner = tail_owner("pub fn over_limit(n: u32) -> bool {\n    n >= LIMIT\n}");
    let mut foreign = probe(ProbeFamily::ReturnValue, "n >= LIMIT", 2);
    foreign.owner = Some(SymbolId("src/lib.rs::other".to_string()));
    let sinks = local_flow_sinks(&foreign, Some(&owner));
    assert_eq!(sinks[0].kind, FlowSinkKind::Unknown, "{sinks:?}");
}

/// #15274: a tail `if` whose arms are paths (unit variants, constants)
/// decides the returned value like one whose arms are literals.
#[test]
fn tail_if_with_path_branches_flows_to_the_returned_value() {
    for (body, sink) in [
        (
            "pub fn level(n: u32) -> Level {\n    if n > 10 { Level::High } else { Level::Low }\n}",
            "Level::High",
        ),
        (
            "pub fn cap(n: u32) -> u32 {\n    if n > 10 { limits::tier::HIGH } else { Self::LOW }\n}",
            "limits::tier::HIGH",
        ),
        (
            "pub fn level(n: u32) -> Level {\n    if n > 10 { Level::High } else if n > 5 { Level::Mid } else { Level::Low }\n}",
            "Level::High",
        ),
    ] {
        let owner = tail_owner(body);
        let sinks = local_flow_sinks(&probe(ProbeFamily::Predicate, "n > 10", 2), Some(&owner));
        assert_eq!(sinks.len(), 1, "{body}: {sinks:?}");
        assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue, "{body}");
        assert_eq!(sinks[0].text, sink, "{body}");
        assert_eq!(sinks[0].line, 2, "{body}");
    }
    for path in ["Level::High", "Self::MAX", "limits::DEFAULT", "value", "_x"] {
        assert!(is_plain_path(path), "{path}");
    }
    for path in [
        "",
        "::core::MAX",
        "Level::",
        "Level::<T>::High",
        "<T as Limit>::MAX",
        "Level::High as u8",
        "a.b",
        "Level :: High",
        "9lives",
    ] {
        assert!(!is_plain_path(path), "{path}");
    }
}

/// #15274: arms that return the same path leave the condition without a
/// returned value to decide, and a path the reader does not read whole
/// is no plain value.
#[test]
fn tail_if_with_unread_or_equal_path_branches_fails_closed() {
    for body in [
        "pub fn level(n: u32) -> Level {\n    if n > 10 { Level::Low } else { Level::Low }\n}",
        "pub fn level(n: u32) -> u8 {\n    if n > 10 { <A as Limit>::MAX } else { <B as Limit>::MAX }\n}",
        "pub fn level(n: u32) -> u8 {\n    if n > 10 { Tier::<A>::MAX } else { Tier::<B>::MAX }\n}",
        "pub fn level(n: u32) {\n    if n > 10 { Level::High } else { Level::Low }\n}",
        // Two spellings of one variant.
        "pub fn level(n: u32) -> Level {\n    if n > 10 { Level::High } else { crate::Level::High }\n}",
        "pub fn level(n: u32) -> Level {\n    if n > 10 { Self::High } else { Level::High }\n}",
    ] {
        let owner = tail_owner(body);
        let sinks = local_flow_sinks(&probe(ProbeFamily::Predicate, "n > 10", 2), Some(&owner));
        assert!(
            !sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "`{body}` must not produce a return-value sink: {sinks:?}"
        );
    }
}

#[test]
fn tail_if_that_is_an_operand_of_a_wider_tail_fails_closed() {
    for body in [
        "pub fn level(n: u32, force: bool) -> bool {\n    force ||\n    if n > 10 { Mode::HIGH } else { Mode::LOW }\n}",
        "pub fn level(n: u32, force: bool) -> bool {\n    force ||\n    // the boundary\n    if n > 10 { true } else { false }\n}",
        "pub fn level(n: u32, base: u32) -> u32 {\n    base +\n    if n > 10 { 1 } else { 0 }\n}",
    ] {
        let owner = tail_owner(body);
        let line = body.lines().count() - 1;
        let sinks = local_flow_sinks(&probe(ProbeFamily::Predicate, "n > 10", line), Some(&owner));
        assert!(
            !sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "`{body}` must not produce a return-value sink: {sinks:?}"
        );
    }
    // The same `if` after a finished statement is the tail itself.
    let owner = tail_owner(
        "pub fn level(n: u32) -> Level {\n    let _ = n;\n    if n > 10 { Level::High } else { Level::Low }\n}",
    );
    let sinks = local_flow_sinks(&probe(ProbeFamily::Predicate, "n > 10", 3), Some(&owner));
    assert!(
        sinks
            .iter()
            .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
        "{sinks:?}"
    );
}

#[test]
fn predicate_flow_uses_nearest_return_after_changed_line() {
    let owner = function(
        "pub fn score(amount: i32) -> i32 {\n    if amount > 10 {\n        amount - 1\n    }\n}",
    );
    let probe = probe(ProbeFamily::Predicate, "amount > 10", 2);

    let sinks = local_flow_sinks(&probe, Some(&owner));

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(sinks[0].text, "amount - 1");
    assert_eq!(sinks[0].line, 3);
}

#[test]
fn same_line_owner_tail_comparison_reaches_return_sink() {
    for (body, expression, line) in [
        (
            "pub fn gate(input: u32) -> bool { 10 <= input }",
            "10 <= input",
            1,
        ),
        (
            "pub fn gate(input: u32) -> bool { (10 <= input) }",
            "10 <= input",
            1,
        ),
        (
            "pub fn gate(input: u32) -> bool { input >= 10 }",
            "input >= 10",
            1,
        ),
        (
            "pub fn gate(input: u32) -> bool { input >= 10 // threshold\n}",
            "input >= 10 // threshold",
            1,
        ),
        (
            "pub fn gate(input: u32) -> bool {\n  input >= 10\n}",
            "input >= 10",
            2,
        ),
    ] {
        let owner = tail_owner(body);
        let probe = probe(ProbeFamily::Predicate, expression, line);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert_eq!(sinks.len(), 1, "{body}: {sinks:?}");
        assert_eq!(
            sinks[0].kind,
            FlowSinkKind::ReturnValue,
            "{body}: {sinks:?}"
        );
        assert_eq!(sinks[0].line, line);
        assert_eq!(sinks[0].owner.as_ref(), Some(&owner.id));
    }
}

#[test]
fn same_line_owner_tail_refuses_non_tail_ambiguous_and_foreign_predicates() {
    for (body, expression) in [
        (
            "pub fn gate(input: u32) -> bool { let b = input >= 10; b }",
            "input >= 10",
        ),
        (
            "pub fn gate(input: u32) -> bool { input >= 10; true }",
            "input >= 10",
        ),
        (
            "pub fn gate(input: u32) -> bool { (input >= 10) && true }",
            "input >= 10",
        ),
        (
            "pub fn gate(input: u32) -> bool { { input >= 10 } }",
            "input >= 10",
        ),
        (
            "pub fn gate(input: u32) -> impl Fn() -> bool { || input >= 10 }",
            "input >= 10",
        ),
        (
            "pub fn gate(input: u32) -> bool { let _ = input >= 10; input >= 10 }",
            "input >= 10",
        ),
        ("pub fn gate(input: u32) { input >= 10; }", "input >= 10"),
        (
            "pub fn gate(input: u32, callback: fn() -> bool) { input >= 10; }",
            "input >= 10",
        ),
        (
            "pub fn gate(input: u32) -> bool { input >= 10 }\npub fn sibling(input: u32) -> bool { input >= 10 }",
            "input >= 10",
        ),
    ] {
        let owner = tail_owner(body);
        let probe = probe(ProbeFamily::Predicate, expression, 1);
        assert_eq!(
            predicate_as_owner_tail(&probe, Some(&owner)),
            None,
            "{body}"
        );
    }
    let owner = tail_owner("pub fn gate(input: u32) -> bool { input >= 10 }");
    let mut probe = probe(ProbeFamily::Predicate, "input >= 10", 1);
    probe.after = Some("input > 10".to_string());
    assert_eq!(predicate_as_owner_tail(&probe, Some(&owner)), None);
    probe.after = Some("input >= 10".to_string());
    probe.owner = Some(SymbolId("src/lib.rs::sibling".to_string()));
    assert_eq!(predicate_as_owner_tail(&probe, Some(&owner)), None);
    probe.owner = Some(owner.id.clone());
    probe.location.file = std::path::PathBuf::from("src/other.rs");
    assert_eq!(predicate_as_owner_tail(&probe, Some(&owner)), None);
}

/// #15027: a returned `||` tail reaches the return sink only when it is
/// an appended equality arm on the same parameter; other connective tails
/// keep no sink because an operand may be masked.
#[test]
fn appended_equality_arm_tail_reaches_return_sink_and_other_or_tails_do_not() {
    for (body, before, after) in [
        (
            "pub fn gate(n: u32) -> bool { n == 1 || n == 2 }",
            "n == 1",
            "n == 1 || n == 2",
        ),
        (
            "pub fn gate(c: char) -> bool { c == ',' || c == ';' }",
            "c == ','",
            "c == ',' || c == ';'",
        ),
        (
            "pub fn gate(flag: &str) -> bool { flag == \"-v\" || flag == \"--verbose\" }",
            "flag == \"-v\"",
            "flag == \"-v\" || flag == \"--verbose\"",
        ),
    ] {
        let owner = tail_owner(body);
        let mut probe = probe(ProbeFamily::Predicate, after, 1);
        probe.before = Some(before.to_string());
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue && sink.line == 1),
            "{body}: {sinks:?}"
        );
    }
    for (body, before, after) in [
        (
            "pub fn gate(x: u32, y: bool) -> bool { x >= 1 || y }",
            "x >= 1",
            "x >= 1 || y",
        ),
        (
            "pub fn gate(n: u32, m: u32) -> bool { n == 1 || m == 2 }",
            "n == 1",
            "n == 1 || m == 2",
        ),
        (
            "pub fn gate(flag: Flag) -> bool { flag == \"-v\" || flag == \"--verbose\" }",
            "flag == \"-v\"",
            "flag == \"-v\" || flag == \"--verbose\"",
        ),
        (
            "pub fn gate(n: f64) -> bool { n == 1 || n == 2 }",
            "n == 1",
            "n == 1 || n == 2",
        ),
        (
            "pub fn gate(n: u32) -> bool { n == 1 || n == 2 || n == 3 }",
            "n == 1",
            "n == 1 || n == 2 || n == 3",
        ),
    ] {
        let owner = tail_owner(body);
        let mut probe = probe(ProbeFamily::Predicate, after, 1);
        probe.before = Some(before.to_string());
        assert_eq!(
            predicate_as_owner_tail(&probe, Some(&owner)),
            None,
            "{body}"
        );
    }
    // Without a recorded pre-edit text the chain is not an appended arm.
    let owner = tail_owner("pub fn gate(n: u32) -> bool { n == 1 || n == 2 }");
    let probe = probe(ProbeFamily::Predicate, "n == 1 || n == 2", 1);
    assert_eq!(predicate_as_owner_tail(&probe, Some(&owner)), None);
}

#[test]
fn predicate_that_is_the_owner_tail_flows_to_the_returned_value() {
    let owner = tail_owner("pub fn ships_free(items: u32) -> bool {\n    items >= 10\n}");
    let probe = probe(ProbeFamily::Predicate, "items >= 10", 2);

    let sinks = local_flow_sinks(&probe, Some(&owner));

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(sinks[0].text, "items >= 10");
    assert_eq!(sinks[0].line, 2);
}

/// #16006 item 1: a comparison in a returned tuple tail reaches the tuple
/// return sink, including an explicit `return` of the same shape.
#[test]
fn predicate_in_a_returned_tuple_tail_reaches_the_tuple_return() {
    let body = "pub fn pair(a: i32) -> (i32, bool) {\n    (a, a >= 0)\n}";
    let owner = tail_owner(body);
    let mut pair_probe = probe(ProbeFamily::Predicate, "a >= 0", 2);
    pair_probe.before = Some("a > 0".to_string());
    pair_probe.owner = Some(owner.id.clone());
    pair_probe.location.file = owner.file.clone();

    let sinks = local_flow_sinks(&pair_probe, Some(&owner));
    assert_eq!(sinks.len(), 1, "{sinks:?}");
    assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(sinks[0].text, "(a, a >= 0)");
    assert_eq!(sinks[0].line, 2);

    let return_body = "pub fn pair(a: i32) -> (i32, bool) {\n    return (a, a >= 0);\n}";
    let return_owner = tail_owner(return_body);
    let mut return_probe = probe(ProbeFamily::Predicate, "a >= 0", 2);
    return_probe.before = Some("a > 0".to_string());
    return_probe.owner = Some(return_owner.id.clone());
    return_probe.location.file = return_owner.file.clone();
    let return_sinks = local_flow_sinks(&return_probe, Some(&return_owner));
    assert_eq!(return_sinks.len(), 1, "{return_sinks:?}");
    assert_eq!(return_sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(return_sinks[0].text, "(a, a >= 0)");
}

/// Scalar and tuple dead-let are syntactic: `a == b` is treated like other bare
/// comparisons (no proof that `PartialEq::eq` is primitive or side-effect free).
#[test]
fn dead_let_tuple_path_equality_dead_binds_before_later_return() {
    let body = "pub fn score(a: u32, b: u32) -> u32 {\n    let _ = (a == b, 0);\n    a\n}";
    let owner = tail_owner(body);
    let probe = probe(ProbeFamily::Predicate, "a == b", 2);
    let sinks = local_flow_sinks(&probe, Some(&owner));
    assert!(
        !sinks.is_empty() && sinks.iter().all(|sink| sink.kind == FlowSinkKind::Unknown),
        "unread tuple `let` dead-binds the comparison syntactically: {sinks:?}"
    );
}

#[test]
fn dead_let_tuple_with_mutating_operand_does_not_suppress_the_later_return() {
    let body = "pub fn drain(values: &mut Vec<i32>, expected: i32, tag: bool) -> (Vec<i32>, bool) {\n    let _ = (values.pop() == expected, tag);\n    (values.clone(), tag)\n}";
    let owner = tail_owner(body);
    let mut probe = probe(ProbeFamily::Predicate, "values.pop() == expected", 2);
    probe.before = Some("values.last().copied() == expected".to_string());
    probe.owner = Some(owner.id.clone());
    probe.location.file = owner.file.clone();
    let sinks = local_flow_sinks(&probe, Some(&owner));
    assert!(
        !sinks.iter().any(|sink| sink.kind == FlowSinkKind::Unknown),
        "side-effecting tuple field must not dead-let suppress propagation: {sinks:?}"
    );
    assert!(
        sinks.iter().any(|sink| {
            sink.kind == FlowSinkKind::ReturnValue
                && sink.line == 3
                && sink.text.contains("values.clone()")
        }),
        "mutating operand must flow to the later owner return: {sinks:?}"
    );
}

#[test]
fn predicate_tuple_component_index_identifies_the_changed_field() {
    let body = "pub fn pair(a: i32) -> (i32, bool) {\n    (a, a >= 0)\n}";
    let owner = tail_owner(body);
    let mut probe = probe(ProbeFamily::Predicate, "a >= 0", 2);
    probe.before = Some("a > 0".to_string());
    probe.owner = Some(owner.id.clone());
    probe.location.file = owner.file.clone();
    assert_eq!(
        super::returned_tuple_holding_predicate(&probe, Some(&owner))
            .map(|returned| returned.component_index),
        Some(1)
    );
}

/// The sink and the component index accept and refuse the same tuples.
#[test]
fn predicate_tuple_sink_and_component_index_agree() {
    for (body, line, index) in [
        (
            "pub fn pair(a: i32) -> (i32, bool) {\n    (a, a >= 0)\n}",
            2,
            Some(1),
        ),
        (
            "pub fn pair(a: i32) -> (i32, bool) {\n    return (a, a >= 0);\n}",
            2,
            Some(1),
        ),
        // The tuple spans lines.
        (
            "pub fn pair(a: i32) -> (i32, bool) {\n    (a, a >= 0,\n    )\n}",
            2,
            None,
        ),
        // One field, and a field count the return type does not declare.
        (
            "pub fn pair(a: i32) -> (bool,) {\n    (a >= 0,)\n}",
            2,
            None,
        ),
        (
            "pub fn pair(a: i32) -> (i32, bool) {\n    (a, a >= 0, 0u8)\n}",
            2,
            None,
        ),
    ] {
        let owner = tail_owner(body);
        let mut probe = probe(ProbeFamily::Predicate, "a >= 0", line);
        probe.before = Some("a > 0".to_string());
        probe.owner = Some(owner.id.clone());
        probe.location.file = owner.file.clone();
        assert_eq!(
            super::returned_tuple_holding_predicate(&probe, Some(&owner))
                .map(|returned| returned.component_index),
            index,
            "{body}"
        );
        assert_eq!(
            super::predicate_in_returned_tuple_tail(&probe, Some(&owner)).is_some(),
            index.is_some(),
            "{body}"
        );
    }
}

/// A tuple every call returns is told from one a call may bypass, whether
/// the other exit is on an earlier line or on the tuple's own.
#[test]
fn a_returned_tuple_a_call_may_bypass_is_told_apart() {
    for (statements, line, bypassed) in [
        ("    (a, a >= 0)", 2, false),
        ("    return (a, a >= 0);", 2, false),
        (
            "    let f = || { return 3; }; let _ = f();\n    (a, a >= 0)",
            3,
            false,
        ),
        (
            "    if a < 0 { return (a, false); }\n    (a, a >= 0)",
            3,
            true,
        ),
        ("    if a <= 0 { return (a, true); } (a, a >= 0)", 2, true),
        (
            "    if a > 0 { return (a, a >= 0); }\n    (0, true)",
            2,
            true,
        ),
        ("    if a > 0 { return (a, a >= 0); } (0, true)", 2, true),
        (
            "    match a { 1 => return (a, a >= 0), _ => {} }\n    (0, true)",
            2,
            true,
        ),
    ] {
        let owner = tail_owner(&format!(
            "pub fn pair(a: i32) -> (i32, bool) {{\n{statements}\n}}"
        ));
        let mut probe = probe(ProbeFamily::Predicate, "a >= 0", line);
        probe.before = Some("a > 0".to_string());
        probe.owner = Some(owner.id.clone());
        probe.location.file = owner.file.clone();
        assert_eq!(
            super::returned_tuple_holding_predicate(&probe, Some(&owner))
                .map(|returned| returned.may_be_bypassed),
            Some(bypassed),
            "{statements}"
        );
    }
}

#[test]
fn predicate_tuple_tail_negative_controls_refuse_unreturned_or_mismatched_shapes() {
    for (body, expression, line) in [
        (
            "pub fn pair(a: i32) -> (i32, bool) {\n    (a, a >= 0);\n    false\n}",
            "a >= 0",
            2,
        ),
        (
            "pub fn pair(a: i32) -> (i32, bool) {\n    let _ = (a, a >= 0);\n    (a, true)\n}",
            "a >= 0",
            2,
        ),
        (
            "pub fn pair(a: i32) -> bool {\n    (a, a >= 0)\n}",
            "a >= 0",
            2,
        ),
        (
            "pub fn pair(a: i32) -> (i32, bool) {\n    (a, a >= 0, 0u8)\n}",
            "a >= 0",
            2,
        ),
        (
            "pub fn pair(a: i32) -> (i32, bool) {\n    (a, a)\n}",
            "a >= 0",
            2,
        ),
        (
            "pub fn pair(a: i32) -> (i32, bool) {\n    let _f = || { return (a, a >= 0); };\n    (a, true)\n}",
            "a >= 0",
            2,
        ),
        (
            "pub fn pair(a: i32) -> (i32, bool) {\n    let _f = async move { return (a, a >= 0); };\n    (a, true)\n}",
            "a >= 0",
            2,
        ),
        (
            "pub fn pair(a: i32) -> (i32, bool) {\n    fn inner(a: i32) -> (i32, bool) { (a, a >= 0) }\n    inner(a)\n}",
            "a >= 0",
            2,
        ),
    ] {
        let owner = tail_owner(body);
        let mut case_probe = probe(ProbeFamily::Predicate, expression, line);
        case_probe.before = Some("a > 0".to_string());
        case_probe.owner = Some(owner.id.clone());
        case_probe.location.file = owner.file.clone();
        let sinks = local_flow_sinks(&case_probe, Some(&owner));
        assert!(
            sinks.is_empty() || sinks[0].kind == FlowSinkKind::Unknown,
            "{body}: {sinks:?}"
        );
    }
}

#[test]
fn tail_if_with_inline_literal_branches_flows_to_the_returned_value() {
    let owner = tail_owner(
        "pub fn discount(quantity: u32) -> u32 {\n    if quantity >= 7 { 20 } else { 0 }\n}",
    );
    let probe = probe(ProbeFamily::Predicate, "quantity >= 7", 2);

    let sinks = local_flow_sinks(&probe, Some(&owner));

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(sinks[0].text, "20");
    assert_eq!(sinks[0].line, 2);
}

#[test]
fn tail_if_with_inline_parameter_branches_flows_to_the_returned_value() {
    let owner = tail_owner(
        "pub fn capped(value: i32, cap: i32) -> i32 {\n    if value > cap { cap } else { value }\n}",
    );
    let probe = probe(ProbeFamily::Predicate, "value > cap", 2);

    let sinks = local_flow_sinks(&probe, Some(&owner));

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(sinks[0].line, 2);
}

#[test]
fn tail_if_with_string_branches_flows_to_the_returned_value() {
    let owner = tail_owner(
        "pub fn label(x: i32) -> &'static str {\n    if x > 1 { \"high\" } else { \"low\" }\n}",
    );
    let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

    let sinks = local_flow_sinks(&probe, Some(&owner));

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(sinks[0].text, "\"high\"");
}

/// #10880: arms that assign the same value cannot decide what the tail
/// returns, whether or not the tail applies an operator to the binding.
#[test]
fn statement_if_with_identical_arms_has_no_return_sink() {
    let layouts = [
        "pub fn f(x: i32) -> i32 {\n    let r;\n    if x >= 5 { r = 1; } else { r = 1; }\n    r + 0\n}",
        "pub fn f(x: i32) -> i32 {\n    let r;\n    if x >= 5 {\n        r = 1;\n    } else {\n        r = 1;\n    }\n    r + 0\n}",
    ];
    for body in layouts {
        let mut owner = function(body);
        owner.returns = vec![ReturnFact {
            line: body.lines().count() - 1,
            text: "r + 0".to_string(),
        }];
        let probe = probe(ProbeFamily::Predicate, "x >= 5", 3);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            sinks
                .iter()
                .all(|sink| sink.kind != FlowSinkKind::ReturnValue),
            "{body}: {sinks:?}"
        );
    }
}

/// An `else if` with no final `else` is not a two-arm pair: when neither
/// condition holds the binding keeps its earlier value.
#[test]
fn statement_if_ladder_without_a_final_else_keeps_its_return_sink() {
    let body = "pub fn f(x: i32, y: bool) -> i32 {\n    let mut r = 0;\n    if x >= 5 {\n        r = 1;\n    } else if y {\n        r = 1;\n    }\n    r + 0\n}";
    let mut owner = function(body);
    owner.returns = vec![ReturnFact {
        line: body.lines().count() - 1,
        text: "r + 0".to_string(),
    }];
    let probe = probe(ProbeFamily::Predicate, "x >= 5", 3);
    let sinks = local_flow_sinks(&probe, Some(&owner));
    assert!(
        sinks
            .iter()
            .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
        "{sinks:?}"
    );
}

#[test]
fn statement_if_with_distinct_arms_keeps_its_return_sink() {
    let layouts = [
        "pub fn f(x: i32) -> i32 {\n    let r;\n    if x >= 5 { r = 1; } else { r = 2; }\n    r + 0\n}",
        "pub fn f(x: i32) -> i32 {\n    let r;\n    if x >= 5 {\n        r = 1;\n    } else {\n        r = 2;\n    }\n    r + 0\n}",
        // A ladder whose last arm repeats the first is observable for some
        // inputs (x = 3 takes the middle arm), so the first keeps its sink.
        "pub fn f(x: i32) -> i32 {\n    let r;\n    if x >= 5 {\n        r = 1;\n    } else if x > 2 {\n        r = 3;\n    } else {\n        r = 1;\n    }\n    r + 0\n}",
    ];
    for body in layouts {
        let mut owner = function(body);
        owner.returns = vec![ReturnFact {
            line: body.lines().count() - 1,
            text: "r + 0".to_string(),
        }];
        let probe = probe(ProbeFamily::Predicate, "x >= 5", 3);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "{body}: {sinks:?}"
        );
    }
}

#[test]
fn tail_if_with_a_diverging_branch_uses_the_returning_branch_as_sink() {
    let owner =
        tail_owner("pub fn price(x: i32) -> i32 {\n    if x > 1 { panic!() } else { 0 }\n}");
    let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

    let sinks = local_flow_sinks(&probe, Some(&owner));

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(sinks[0].text, "0");
}

/// #10711: the same tail `if` written on the signature line has the same
/// sink as the rustfmt layout, on the owner's own line.
#[test]
fn tail_if_on_the_signature_line_flows_like_the_rustfmt_layout() {
    let compact = tail_owner("pub fn grade(score: u32) -> u32 { if score > 50 { 1 } else { 0 } }");
    let formatted =
        tail_owner("pub fn grade(score: u32) -> u32 {\n    if score > 50 { 1 } else { 0 }\n}");

    let compact_sinks = local_flow_sinks(
        &probe(ProbeFamily::Predicate, "score > 50", 1),
        Some(&compact),
    );
    let formatted_sinks = local_flow_sinks(
        &probe(ProbeFamily::Predicate, "score > 50", 2),
        Some(&formatted),
    );

    assert_eq!(compact_sinks.len(), 1);
    assert_eq!(compact_sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(compact_sinks[0].text, "1");
    assert_eq!(compact_sinks[0].line, 1);
    assert_eq!(compact_sinks[0].kind, formatted_sinks[0].kind);
    assert_eq!(compact_sinks[0].text, formatted_sinks[0].text);
}

/// A brace inside the signature (a const-generic array length) is not the
/// body's opening brace.
#[test]
fn tail_if_on_the_signature_line_finds_the_body_brace_past_signature_braces() {
    let owner = tail_owner(
        "pub fn pick<const N: usize>(score: u32) -> [u32; { N + 1 }] { if score > 50 { first } else { second } }",
    );

    let sinks = local_flow_sinks(
        &probe(ProbeFamily::Predicate, "score > 50", 1),
        Some(&owner),
    );

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].text, "first");
}

/// The inline body range is computed on the masked line and applied to the
/// raw line. Masking keeps every byte offset (comments and string bytes
/// become spaces, one per byte), so non-ASCII text and a trailing comment
/// do not shift the extracted branch text.
#[test]
fn tail_if_on_the_signature_line_keeps_branch_text_with_non_ascii_and_comments() {
    let owner = tail_owner(
        "pub fn label(x: i32) -> &'static str { if x > 1 { \"h\u{e9}llo \u{2713}\" } else { \"low\" } } // \u{fc}n\u{ef} } {",
    );

    let sinks = local_flow_sinks(&probe(ProbeFamily::Predicate, "x > 1", 1), Some(&owner));

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].text, "\"h\u{e9}llo \u{2713}\"");
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&owner.body);
    assert_eq!(masked.len(), owner.body.len());
}

#[test]
fn tail_if_on_the_signature_line_fails_closed_for_a_unit_owner() {
    let owner = tail_owner("pub fn bump(score: u32) -> () { if score > 50 { 1 } else { 0 } }");

    let sinks = local_flow_sinks(
        &probe(ProbeFamily::Predicate, "score > 50", 1),
        Some(&owner),
    );

    assert!(
        sinks
            .iter()
            .all(|sink| sink.kind != FlowSinkKind::ReturnValue)
    );
}

#[test]
fn one_line_else_if_ladder_flows_the_first_arm_to_the_returned_value() {
    let owner = tail_owner(
        "pub fn tier(units: u32) -> &'static str {\n    if 100 <= units { \"bulk\" } else if units >= 10 { \"pack\" } else { \"single\" }\n}",
    );
    let probe = probe(ProbeFamily::Predicate, "100 <= units", 2);

    let sinks = local_flow_sinks(&probe, Some(&owner));

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(sinks[0].text, "\"bulk\"");
    assert_eq!(sinks[0].line, 2);
}

#[test]
fn one_line_else_if_ladder_with_several_continuations_keeps_the_first_arm() {
    let owner = tail_owner(
        "pub fn tier(units: u32) -> &'static str {\n    if units >= 100 { \"bulk\" } else if units >= 10 { \"pack\" } else if units > 1 { \"few\" } else { \"single\" }\n}",
    );
    let first = probe(ProbeFamily::Predicate, "units >= 100", 2);
    let rival = probe(ProbeFamily::Predicate, "units >= 10", 2);

    let sinks = local_flow_sinks(&first, Some(&owner));

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(sinks[0].text, "\"bulk\"");
    // A later arm's condition is not the first condition, so it has no sink.
    assert!(local_flow_sinks(&rival, Some(&owner)).is_empty());
}

#[test]
fn arms_that_return_the_same_value_leave_the_condition_without_a_sink() {
    for body in [
        // Two arms, same value.
        "pub fn f(x: i32) -> i32 {\n    if x > 1 { 1 } else { 1 }\n}",
        // The first two arms of a ladder agree.
        "pub fn f(x: i32) -> i32 {\n    if x > 1 { 1 } else if x > 0 { 1 } else { 3 }\n}",
        // The last arm repeats the first.
        "pub fn f(x: i32) -> i32 {\n    if x > 1 { 1 } else if x > 0 { 2 } else { 1 }\n}",
    ] {
        let owner = tail_owner(body);
        let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert!(
            !sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "`{body}` must not produce a return-value sink: {sinks:?}"
        );
    }
}

#[test]
fn returned_call_branch_if_keeps_return_value_sink() {
    let body = "pub fn pick(flag: bool) -> i32 {\n    if flag { one() } else { two() }\n}";
    let owner = tail_owner(body);
    let probe = probe(ProbeFamily::Predicate, "flag", 2);
    let sinks = local_flow_sinks(&probe, Some(&owner));
    assert!(
        sinks
            .iter()
            .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
        "returned call branches must keep a return-value sink: {sinks:?}"
    );
}

#[test]
fn local_push_before_return_keeps_return_value_sink() {
    let body = "pub fn count(flag: bool) -> usize {\n    let mut items = vec![];\n    if flag { items.push(1); }\n    items.len()\n}";
    let owner = tail_owner(body);
    let probe = probe(ProbeFamily::Predicate, "flag", 3);
    let sinks = local_flow_sinks(&probe, Some(&owner));
    assert!(
        sinks
            .iter()
            .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
        "mutating branch calls must not suppress the return sink: {sinks:?}"
    );
}

#[test]
fn arm_with_value_tail_or_local_mutation_is_not_side_effect_only() {
    assert!(arm_is_side_effect_only("log(1);"));
    assert!(arm_is_side_effect_only("log(1); audit(2);"));
    // The tail expression after the last `;` is the arm's value.
    assert!(!arm_is_side_effect_only("log(1); compute()"));
    assert!(!arm_is_side_effect_only("compute()"));
    // Local-state mutators change a value the function may later return.
    for mutator in [
        "items.clear();",
        "s.push_str(\"x\");",
        "v.pop();",
        "v.truncate(1);",
        "v.append(&mut w);",
        "v.retain(|x| *x > 0);",
        "v.sort();",
        "v.push_back(1);",
    ] {
        assert!(!arm_is_side_effect_only(mutator), "{mutator}");
    }
}

#[test]
fn early_exit_macros_keep_the_return_sink() {
    for stmt in [
        "bail!(\"invalid\");",
        "anyhow::bail!(\"invalid\");",
        "ensure!(ok, \"bad\");",
        "return_err!(e);",
        "panic!(\"x\");",
        "unreachable!();",
        "todo!();",
        "unimplemented!();",
    ] {
        assert!(!arm_is_side_effect_only(stmt), "{stmt}");
    }
    assert!(arm_is_side_effect_only("log_it(1);"));
    let body = "pub fn run(bad: bool) -> Result<i32, E> {\n    if bad {\n        bail!(\"invalid\");\n    }\n    Ok(42)\n}";
    let owner = tail_owner(body);
    assert!(!predicate_branch_side_effect_only(Some(&owner), 2));
}

#[test]
fn mutable_borrow_or_binding_keeps_the_return_sink() {
    assert!(!arm_is_side_effect_only("bump(&mut x);"));
    let direct = "pub fn run(flag: bool) -> i32 {\n    let mut x = 0;\n    if flag {\n        bump(&mut x);\n    }\n    x\n}";
    let alias = "pub fn run(flag: bool) -> i32 {\n    let mut x = 0;\n    let r = &mut x;\n    if flag {\n        bump(r);\n    }\n    x\n}";
    for (body, line) in [(direct, 3), (alias, 4)] {
        let owner = tail_owner(body);
        assert!(
            !predicate_branch_side_effect_only(Some(&owner), line),
            "{body}"
        );
    }
    let clean =
        "pub fn run(flag: bool) -> i32 {\n    if flag {\n        side_only(1);\n    }\n    42\n}";
    let owner = tail_owner(clean);
    assert!(predicate_branch_side_effect_only(Some(&owner), 2));
}

#[test]
fn side_effect_only_branch_does_not_lend_nearest_return_as_sink() {
    let body = "pub fn open(exrescode: bool) -> i32 {\n    if !exrescode {\n        side_only(1);\n    }\n    42\n}";
    let owner = tail_owner(body);
    let probe = probe(ProbeFamily::Predicate, "!exrescode", 2);
    let sinks = local_flow_sinks(&probe, Some(&owner));
    assert!(
        !sinks
            .iter()
            .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
        "side-effect-only branch must not credit a return-value sink: {sinks:?}"
    );
}

#[test]
fn side_effect_only_branch_with_value_assignment_keeps_return_sink() {
    let body = "pub fn pick(flag: bool) -> i32 {\n    let r;\n    if flag { side_only(1); } else { r = 2; }\n    r + 0\n}";
    let owner = tail_owner(body);
    let probe = probe(ProbeFamily::Predicate, "flag", 3);
    let sinks = local_flow_sinks(&probe, Some(&owner));
    assert!(
        sinks
            .iter()
            .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
        "mixed arms must keep a value sink: {sinks:?}"
    );
}

#[test]
fn identical_inline_arms_do_not_lend_the_next_line_as_a_branch_value() {
    for tail in ["r + 0", "r * 2", "r.max(0)"] {
        let body = format!(
            "pub fn f(x: i32) -> i32 {{\n    let r;\n    if x > 5 {{ r = 1; }} else {{ r = 1; }}\n    {tail}\n}}"
        );
        let owner = tail_owner(&body);
        let probe = probe(ProbeFamily::Predicate, "x > 5", 3);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert!(
            !sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "`{body}` must not produce a return-value sink: {sinks:?}"
        );
    }
}

#[test]
fn three_identical_inline_arms_lose_the_sink_and_a_differing_last_arm_keeps_it() {
    let identical = "pub fn f(c: bool, d: bool) -> i32 {\n    let r;\n    if c { r = 1; } else if d { r = 1; } else { r = 1; }\n    r + 0\n}";
    let owner = tail_owner(identical);
    let first = probe(ProbeFamily::Predicate, "c", 3);
    assert!(local_flow_sinks(&first, Some(&owner)).is_empty());

    // The last arm differs, so the condition still decides what `r` is.
    let differing = "pub fn f(c: bool, d: bool) -> i32 {\n    let r;\n    if c { r = 1; } else if d { r = 1; } else { r = 2; }\n    r + 0\n}";
    let owner = tail_owner(differing);
    let second = probe(ProbeFamily::Predicate, "c", 3);
    assert_eq!(local_flow_sinks(&second, Some(&owner)).len(), 1);
}

#[test]
fn differing_inline_arms_and_closures_keep_the_adjacent_value() {
    for (body, line) in [
        (
            "pub fn f(x: i32) -> i32 {\n    let r = if x > 5 { 1 } else { 0 };\n    r + 0\n}",
            2,
        ),
        (
            "pub fn f(x: u32) -> u32 {\n    let _unused = || x > 1;\n    7\n}",
            2,
        ),
    ] {
        let owner = tail_owner(body);
        let probe = probe(ProbeFamily::Predicate, "x > 5", line);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert_eq!(sinks.len(), 1, "`{body}`: {sinks:?}");
    }
}

#[test]
fn later_arms_that_only_agree_with_each_other_keep_the_first_sink() {
    let owner = tail_owner(
        "pub fn f(x: i32) -> i32 {\n    if x > 1 { 1 } else if x > 0 { 2 } else { 2 }\n}",
    );
    let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

    let sinks = local_flow_sinks(&probe, Some(&owner));

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].text, "1");
}

#[test]
fn multi_line_chain_arms_that_repeat_the_first_value_leave_no_sink() {
    for body in [
        "pub fn f(x: i32) -> i32 {\n    if x > 1 {\n        1\n    } else {\n        1\n    }\n}",
        "pub fn f(x: i32) -> i32 {\n    if x > 1 {\n        1\n    } else if x > 0 {\n        1\n    } else {\n        3\n    }\n}",
        "pub fn f(x: i32) -> i32 {\n    if x > 1 {\n        1\n    } else if x > 0 {\n        2\n    } else {\n        1\n    }\n}",
    ] {
        let owner = tail_owner(body);
        let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert!(
            !sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "`{body}` must not produce a return-value sink: {sinks:?}"
        );
    }
}

#[test]
fn multi_line_chain_with_distinct_or_later_only_equal_arms_keeps_the_first_sink() {
    for body in [
        "pub fn f(x: i32) -> i32 {\n    if x > 1 {\n        1\n    } else if x > 0 {\n        2\n    } else {\n        3\n    }\n}",
        "pub fn f(x: i32) -> i32 {\n    if x > 1 {\n        1\n    } else if x > 0 {\n        2\n    } else {\n        2\n    }\n}",
        "pub fn f(x: i32) -> i32 {\n    if x > 1 {\n        1\n    } else {\n        2\n    }\n}",
    ] {
        let owner = tail_owner(body);
        let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert_eq!(sinks.len(), 1, "`{body}`: {sinks:?}");
        assert_eq!(sinks[0].text, "1");
    }
}

#[test]
fn one_line_else_if_ladder_fails_closed_off_plain_value_arms() {
    for body in [
        // A statement inside a later arm is not a plain branch value.
        "pub fn f(x: i32) -> i32 {\n    if x > 1 { 3 } else if x > 0 { log(); 2 } else { 1 }\n}",
        // The ladder never closes with a final `else`.
        "pub fn f(x: i32) -> i32 {\n    if x > 1 { 3 } else if x > 0 { 2 }\n}",
        // Text after the closing `else` arm is not part of the tail.
        "pub fn f(x: i32) -> i32 {\n    if x > 1 { 3 } else if x > 0 { 2 } else { 1 } + 1\n}",
        // A diverging first arm leaves the later arms unread.
        "pub fn f(x: i32) -> i32 {\n    if x > 1 { panic!() } else if x > 0 { 2 } else { 1 }\n}",
        // A nested block arm is not a plain branch value.
        "pub fn f(x: i32) -> i32 {\n    if x > 1 { 3 } else if x > 0 { { 2 } } else { 1 }\n}",
    ] {
        let owner = tail_owner(body);
        let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert!(
            !sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "`{body}` must not produce a return-value sink: {sinks:?}"
        );
    }
}

#[test]
fn tail_if_sink_fails_closed_when_the_if_is_not_the_tail_or_branches_are_not_values() {
    for body in [
        // The `if` is a statement, not the tail expression.
        "pub fn f(x: i32) -> i32 {\n    if x > 1 { 20 } else { 0 };\n    do_work();\n    42\n}",
        // A unit owner has no return value to flow to.
        "pub fn check(x: i32) {\n    if x > 1 { foo(); } else { bar(); }\n}",
        // A nested block branch is not a plain branch value.
        "pub fn f(x: i32) -> i32 {\n    if x > 1 { { 20 } } else { 0 }\n}",
        // An arrow inside a parameter type is not an owner return type.
        "pub fn dispatch(x: i32, callback: fn() -> i32) {\n    if x > 1 { notify() } else { log() }\n}",
        // Both branches diverging produces no returned value.
        "pub fn f(x: i32) -> i32 {\n    if x > 1 { panic!() } else { todo!() }\n}",
        // The probe text inside a branch value is not the `if` condition.
        "pub fn f(a: bool) -> bool {\n    if a { x > 1 } else { false }\n}",
    ] {
        let owner = tail_owner(body);
        let probe = probe(ProbeFamily::Predicate, "x > 1", 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert!(
            !sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "`{body}` must not produce a return-value sink: {sinks:?}"
        );
    }
}

#[test]
fn predicate_tail_with_a_trailing_comment_still_flows_to_the_returned_value() {
    let owner = tail_owner(
        "pub fn ships_free(items: u32) -> bool {\n    items >= 10 // free-shipping line\n}",
    );
    let mut probe = probe(
        ProbeFamily::Predicate,
        "items >= 10 // free-shipping line",
        2,
    );
    probe.after = Some("items >= 10 // free-shipping line".to_string());

    let sinks = local_flow_sinks(&probe, Some(&owner));

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(sinks[0].text, "items >= 10");
    assert_eq!(sinks[0].line, 2);
}

#[test]
fn predicate_tail_sink_fails_closed_off_the_bare_returned_comparison() {
    // (owner body, probe expression, probe `after` text): a unit owner,
    // a comparison continued by `&&` on the next line, a let-bound
    // comparison, and a predicate retargeted from a changed `let`
    // initializer (its changed text is the initializer, not the tail).
    for (body, expression, after) in [
        (
            "pub fn check(items: u32) {\n    items >= 10\n}",
            "items >= 10",
            "items >= 10",
        ),
        (
            "pub fn ships_free(items: u32, ready: bool) -> bool {\n    items >= 10\n        && ready\n}",
            "items >= 10",
            "items >= 10",
        ),
        (
            "pub fn ships_free(items: u32) -> bool {\n    let free = items >= 10;\n    free\n}",
            "items >= 10",
            "let free = items >= 10;",
        ),
        (
            "pub fn within(other: &str) -> bool {\n    size == 3\n}",
            "size == 3",
            "other.len()",
        ),
    ] {
        let owner = tail_owner(body);
        let mut probe = probe(ProbeFamily::Predicate, expression, 2);
        probe.after = Some(after.to_string());

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert!(
            !sinks
                .iter()
                .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
            "`{body}` must not treat `{expression}` as the returned value: {sinks:?}"
        );
    }
}

#[test]
fn error_path_flow_uses_exact_error_variant_text() {
    let probe = probe(
        ProbeFamily::ErrorPath,
        "return Err(AuthError::RevokedToken);",
        2,
    );

    let sinks = local_flow_sinks(&probe, None);

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::ErrorVariant);
    assert_eq!(sinks[0].text, "Result::Err(AuthError::RevokedToken)");
}

#[test]
fn propagation_names_first_visible_sink() {
    let probe = probe(ProbeFamily::Predicate, "amount > 10", 2);
    let sinks = vec![FlowSinkFact {
        kind: FlowSinkKind::ReturnValue,
        text: "amount - 1".to_string(),
        line: 3,
        owner: None,
    }];

    let evidence = propagation_evidence(&probe, &sinks);

    assert_eq!(evidence.state, StageState::Yes);
    assert_eq!(
        evidence.summary,
        "Changed behavior appears to influence returned value: amount - 1"
    );
}

#[test]
fn direct_sink_propagation_requires_complete_owner_bound_witness() {
    for (family, expression, kind) in [
        (
            ProbeFamily::ReturnValue,
            "amount",
            FlowSinkKind::ReturnValue,
        ),
        (
            ProbeFamily::ErrorPath,
            "Result::Err(error)",
            FlowSinkKind::ErrorVariant,
        ),
        (
            ProbeFamily::FieldConstruction,
            "status: amount",
            FlowSinkKind::StructField,
        ),
    ] {
        let probe = probe(family, expression, 2);
        let sinks = vec![FlowSinkFact {
            kind,
            text: expression.to_string(),
            line: 3,
            owner: probe.owner.clone(),
        }];
        let witness = super::super::propagation_witness::current_path_witness(&probe, &sinks);
        let evidence = propagation_evidence_with_witness(&probe, &sinks, witness.as_ref());
        assert_eq!(evidence.state, StageState::Yes);
    }

    let comma_probe = probe(ProbeFamily::FieldConstruction, "status: amount", 2);
    let comma_sinks = vec![FlowSinkFact {
        kind: FlowSinkKind::StructField,
        text: "status: amount,".to_string(),
        line: 3,
        owner: comma_probe.owner.clone(),
    }];
    let comma_witness =
        super::super::propagation_witness::current_path_witness(&comma_probe, &comma_sinks);
    assert!(comma_witness.is_some());
    let comma_evidence =
        propagation_evidence_with_witness(&comma_probe, &comma_sinks, comma_witness.as_ref());
    assert_eq!(comma_evidence.state, StageState::Yes);

    let field_probe = probe(ProbeFamily::FieldConstruction, "status: amount", 2);
    let sinks = vec![FlowSinkFact {
        kind: FlowSinkKind::StructField,
        text: "status: amount".to_string(),
        line: 3,
        owner: field_probe.owner.clone(),
    }];
    let witness = super::super::propagation_witness::current_path_witness(&field_probe, &sinks);

    let mut invalid = witness.clone();
    if let Some(witness) = invalid.as_mut() {
        witness.semantic_digest = "sha256:invalid".to_string();
    }
    assert_eq!(
        propagation_evidence_with_witness(&field_probe, &sinks, invalid.as_ref()).state,
        StageState::Weak
    );

    let mut sibling = sinks.clone();
    sibling[0].owner = Some(SymbolId("src/lib.rs::sibling".to_string()));
    assert_eq!(
        propagation_evidence_with_witness(&field_probe, &sibling, witness.as_ref()).state,
        StageState::Weak
    );

    let probe = probe(ProbeFamily::ReturnValue, "amount", 2);
    let sinks = vec![
        FlowSinkFact {
            kind: FlowSinkKind::ReturnValue,
            text: "sibling".to_string(),
            line: 3,
            owner: probe.owner.clone(),
        },
        FlowSinkFact {
            kind: FlowSinkKind::ReturnValue,
            text: "amount".to_string(),
            line: 4,
            owner: probe.owner.clone(),
        },
    ];
    let witness = super::super::propagation_witness::current_path_witness(&probe, &sinks);
    assert_eq!(
        propagation_evidence_with_witness(&probe, &sinks, witness.as_ref()).state,
        StageState::Yes
    );

    let mut invalid_cases = Vec::new();
    if let Some(witness) = witness {
        let mut invalid_delta = witness.clone();
        invalid_delta.behavior.delta = "effect".to_string();
        invalid_delta.semantic_digest = invalid_delta.compute_semantic_digest();
        invalid_cases.push(invalid_delta);

        let mut invalid_schema = witness.clone();
        invalid_schema.schema_version = 99;
        invalid_schema.semantic_digest = invalid_schema.compute_semantic_digest();
        invalid_cases.push(invalid_schema);

        let mut invalid_family = witness.clone();
        invalid_family.behavior.family = "error_path".to_string();
        invalid_family.semantic_digest = invalid_family.compute_semantic_digest();
        invalid_cases.push(invalid_family);

        let mut invalid_completeness = witness;
        invalid_completeness.completeness = PathCompleteness::Partial;
        invalid_completeness.semantic_digest = invalid_completeness.compute_semantic_digest();
        invalid_cases.push(invalid_completeness);
    }
    for invalid in invalid_cases {
        let evidence = propagation_evidence_with_witness(&probe, &sinks, Some(&invalid));
        assert_eq!(evidence.state, StageState::Weak);
        assert!(
            evidence
                .summary
                .starts_with("No complete owner-bound propagation witness")
        );
    }
}

#[test]
fn candidate_only_and_orthogonal_direct_sinks_do_not_propagate_yes() {
    let probe = probe(ProbeFamily::ReturnValue, "amount", 2);
    let sinks = vec![FlowSinkFact {
        kind: FlowSinkKind::ReturnValue,
        text: "Ok(amount)".to_string(),
        line: 3,
        owner: probe.owner.clone(),
    }];
    let witness = super::super::propagation_witness::current_path_witness(&probe, &sinks);
    let evidence = propagation_evidence_with_witness(&probe, &sinks, witness.as_ref());
    assert_eq!(evidence.state, StageState::Weak);
    assert!(
        evidence
            .summary
            .starts_with("Propagation witness is incomplete for")
    );

    let opaque = vec![FlowSinkFact {
        kind: FlowSinkKind::ReturnValue,
        text: "Box<dyn Handler>::amount".to_string(),
        line: 3,
        owner: probe.owner.clone(),
    }];
    assert_eq!(
        propagation_evidence_with_witness(&probe, &opaque, None).state,
        StageState::Weak
    );
}

#[test]
fn propagation_is_unknown_for_static_unknown_probe() {
    let probe = probe(ProbeFamily::StaticUnknown, "let value = total;", 2);

    let evidence = propagation_evidence(&probe, &[]);

    assert_eq!(evidence.state, StageState::Unknown);
    assert_eq!(
        evidence.summary,
        "No propagation model is available for this changed syntax"
    );
}

#[test]
fn propagation_is_unknown_when_only_unknown_flow_sink_exists() {
    let probe = probe(ProbeFamily::ReturnValue, "opaque_value", 2);
    let sinks = vec![FlowSinkFact {
        kind: FlowSinkKind::Unknown,
        text: "unknown sink".to_string(),
        line: 2,
        owner: None,
    }];

    let evidence = propagation_evidence(&probe, &sinks);

    assert_eq!(evidence.state, StageState::Unknown);
    assert_eq!(
        evidence.summary,
        "Propagation is not statically obvious from syntax-first analysis"
    );
}

#[test]
fn static_unknown_flow_returns_unknown_sink() {
    let probe = probe(ProbeFamily::StaticUnknown, "let value = total;", 2);

    let sinks = local_flow_sinks(&probe, None);

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::Unknown);
    assert_eq!(sinks[0].text, "unknown sink");
}

#[test]
fn side_effect_flow_distinguishes_error_return_and_call_effect() {
    let error_probe = probe(
        ProbeFamily::SideEffect,
        "return Err(AuthError::ExpiredToken);",
        2,
    );
    let call_probe = probe(ProbeFamily::SideEffect, "adapter.flush();", 2);

    let error_sinks = local_flow_sinks(&error_probe, None);
    let call_sinks = local_flow_sinks(&call_probe, None);

    assert_eq!(error_sinks[0].kind, FlowSinkKind::ErrorVariant);
    assert_eq!(error_sinks[0].text, "Result::Err(AuthError::ExpiredToken)");
    assert_eq!(call_sinks[0].kind, FlowSinkKind::CallEffect);
    assert_eq!(call_sinks[0].text, "adapter.flush()");
}

#[test]
fn side_effect_flow_names_event_state_persistence_log_and_config_sinks() {
    let cases = [
        ("events.publish(score);", FlowSinkKind::EventCall),
        ("cache.insert(key, value);", FlowSinkKind::StateWrite),
        ("repository.save(invoice);", FlowSinkKind::Persistence),
        ("log::info!(\"saved\");", FlowSinkKind::LogMessage),
        (
            "config.set_option(\"mode\", mode);",
            FlowSinkKind::ConfigChange,
        ),
    ];

    for (expression, expected_kind) in cases {
        let probe = probe(ProbeFamily::SideEffect, expression, 2);
        let sinks = local_flow_sinks(&probe, None);

        assert_eq!(sinks.len(), 1, "{expression}");
        assert_eq!(sinks[0].kind, expected_kind, "{expression}");
        assert_eq!(
            sinks[0].text,
            expression.trim_end_matches(';'),
            "{expression}"
        );
    }
}

#[test]
fn flow_effect_kind_parses_each_effect_and_preserves_precedence() {
    let cases = [
        ("events.publish(score);", Some(FlowEffectKind::Event)),
        (
            "cache.insert(key, value);",
            Some(FlowEffectKind::StateWrite),
        ),
        (
            "repository.save(invoice);",
            Some(FlowEffectKind::Persistence),
        ),
        ("log::info!(\"saved\");", Some(FlowEffectKind::Log)),
        (
            "config.set_option(\"mode\", mode);",
            Some(FlowEffectKind::Config),
        ),
        (
            "log::info!(config.set_option(\"mode\", mode));",
            Some(FlowEffectKind::Log),
        ),
        (
            "repository.save(config.value);",
            Some(FlowEffectKind::Config),
        ),
        (
            "events.publish(repository.save(score));",
            Some(FlowEffectKind::Persistence),
        ),
        (
            "events.publish(cache.insert(score));",
            Some(FlowEffectKind::Event),
        ),
        ("calculate(score);", None),
    ];

    for (expression, expected_kind) in cases {
        assert_eq!(
            FlowEffectKind::from_text(&expression.to_ascii_lowercase()),
            expected_kind,
            "{expression}"
        );
    }
}

/// #20534: a name needle counts only where it starts a name segment.
#[test]
fn flow_effect_kind_matches_name_needles_on_segment_starts() {
    for (expression, expected_kind) in [
        ("app_config.reload();", Some(FlowEffectKind::Config)),
        ("self.appConfig.reload();", Some(FlowEffectKind::Config)),
        ("Settings.apply(theme);", Some(FlowEffectKind::Config)),
        ("reconfig.apply(theme);", None),
        ("misconfig.count();", None),
        ("catalog::lookup(id);", None),
        ("dialog::open(id);", None),
        ("bus.emit(value);", Some(FlowEffectKind::Event)),
        // Still a persistence kind: the text cannot say whose `store` it is.
        (
            "atomic.store(1, Ordering::SeqCst);",
            Some(FlowEffectKind::Persistence),
        ),
    ] {
        assert_eq!(
            FlowEffectKind::from_text(expression),
            expected_kind,
            "{expression}"
        );
    }
}

#[test]
fn call_deletion_flow_distinguishes_return_value() {
    let probe = probe(ProbeFamily::CallDeletion, "return Ok(total);", 2);

    let sinks = local_flow_sinks(&probe, None);

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(sinks[0].text, "Ok(total)");
}

#[test]
fn field_construction_flow_reports_struct_field() {
    let probe = probe(ProbeFamily::FieldConstruction, "status: Status::Ready", 2);

    let sinks = local_flow_sinks(&probe, None);

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::StructField);
    assert_eq!(sinks[0].text, "status: Status::Ready");
}

#[test]
fn match_arm_flow_distinguishes_error_variant_and_match_result() {
    let error_probe = probe(
        ProbeFamily::MatchArm,
        "State::Bad => Err(AuthError::Bad),",
        2,
    );
    let value_probe = probe(ProbeFamily::MatchArm, "State::Good => total + 1,", 2);

    let error_sinks = local_flow_sinks(&error_probe, None);
    let value_sinks = local_flow_sinks(&value_probe, None);

    assert_eq!(error_sinks[0].kind, FlowSinkKind::ErrorVariant);
    assert_eq!(error_sinks[0].text, "Result::Err(AuthError::Bad)");
    assert_eq!(value_sinks[0].kind, FlowSinkKind::MatchArm);
    assert_eq!(value_sinks[0].text, "total + 1");
}

/// #14420: a head-only arm probe (`Size::Medium =>`, the parser's arm
/// shape) names the arm's same-line result as its sink, so the value a
/// test must pin reaches the gap row. Near misses keep the head.
#[test]
fn head_only_arm_sink_reads_the_same_line_result() {
    let owner = function(
        "pub fn price(size: Size) -> u32 {\n    match size {\n        Size::Small => 300,\n        Size::Medium => 450, // new tier\n        Size::Large => { 500 }\n        Size::Huge =>\n            900,\n        Size::Odd => compute(\"=>\", 1),\n        Size::Bad => Err(PriceError::Bad),\n    }\n}\n",
    );
    let sink_text = |expression: &str, line: usize| {
        let sinks = local_flow_sinks(
            &probe(ProbeFamily::MatchArm, expression, line),
            Some(&owner),
        );
        assert_eq!(sinks[0].kind, FlowSinkKind::MatchArm, "{expression}");
        sinks[0].text.clone()
    };
    assert_eq!(sink_text("Size::Small =>", 3), "300");
    // A trailing line comment is not part of the result.
    assert_eq!(sink_text("Size::Medium =>", 4), "450");
    // A block body, a body on the next line and a head that is not this
    // line's head keep the head too; a `=>` inside a string is not an arm.
    assert_eq!(sink_text("Size::Large =>", 5), "Size::Large =>");
    assert_eq!(sink_text("Size::Huge =>", 6), "Size::Huge =>");
    assert_eq!(sink_text("Size::Odd =>", 8), "compute(\"=>\", 1)");
    assert_eq!(sink_text("Size::Other =>", 3), "Size::Other =>");
    // The kind still follows the probe text: a head-only `Err` arm stays a
    // match-arm sink naming its head, as before.
    assert_eq!(sink_text("Size::Bad =>", 9), "Size::Bad =>");
    // A probe that already carries its body is unchanged.
    assert_eq!(sink_text("Size::Small => 301,", 3), "301");
    // Two arms on one line are not one arm's result.
    let mut packed = function(
        "pub fn price(size: Size) -> u32 {\n    match size { Size::Small => 1, Size::Large => 2 }\n}\n",
    );
    assert_eq!(
        local_flow_sinks(
            &probe(ProbeFamily::MatchArm, "Size::Small =>", 2),
            Some(&packed)
        )[0]
        .text,
        "Size::Small =>"
    );
    // An owner that starts deep in its file reads the probe's own line;
    // a `//` inside a string is kept, and multibyte text slices cleanly.
    packed = function(
        "pub fn label(size: Size) -> &'static str {\n    match size {\n        Size::Small => \"http://s/é\", // ü\n        Size::Large => \"ü\",\n    }\n}\n",
    );
    packed.start_line = 40;
    assert_eq!(
        local_flow_sinks(
            &probe(ProbeFamily::MatchArm, "Size::Small =>", 42),
            Some(&packed)
        )[0]
        .text,
        "\"http://s/é\""
    );
    assert_eq!(
        local_flow_sinks(
            &probe(ProbeFamily::MatchArm, "Size::Large =>", 43),
            Some(&packed)
        )[0]
        .text,
        "\"ü\""
    );
    assert_eq!(
        local_flow_sinks(
            &probe(ProbeFamily::MatchArm, "Size::Large =>", 3),
            Some(&packed)
        )[0]
        .text,
        "Size::Large =>"
    );
    // A result continued on the next line keeps the head: its first line
    // alone (`base`, `a ||`, `"x"`) would name a wrong value. A last arm
    // without a comma reads when the match closes on the next line, and
    // a comment after a raw string holding a quote is cut.
    packed = function(
        "pub fn price(size: Size, base: u32) -> u32 {\n    match size {\n        Size::Small => base\n            + 1,\n        Size::Medium => a ||\n            b,\n        Size::Large => \"x\"\n            .len(),\n        Size::Raw => r#\"a\"b\"#.len(), // c\n        Size::Huge => 900\n        // last arm\n    }\n}\n",
    );
    let read = |head: &str, line: usize| {
        local_flow_sinks(&probe(ProbeFamily::MatchArm, head, line), Some(&packed))[0]
            .text
            .clone()
    };
    assert_eq!(read("Size::Small =>", 3), "Size::Small =>");
    assert_eq!(read("Size::Medium =>", 5), "Size::Medium =>");
    assert_eq!(read("Size::Large =>", 7), "Size::Large =>");
    assert_eq!(read("Size::Raw =>", 9), "r#\"a\"b\"#.len()");
    assert_eq!(read("Size::Huge =>", 10), "900");
    // A `=>` inside a string or comment pattern is not the arm arrow: the
    // probe is head-only and the line's real result is read.
    let literal = function(
        "pub fn label(s: &str) -> u32 {\n    match s {\n        \"a=>b\" => 450,\n        _ => 0,\n    }\n}\n",
    );
    let read_literal = |head: &str| {
        local_flow_sinks(&probe(ProbeFamily::MatchArm, head, 3), Some(&literal))[0]
            .text
            .clone()
    };
    assert_eq!(read_literal("\"a=>b\" =>"), "450");
    assert_eq!(read_literal("\"a=>b\" => 451,"), "451");
    // A turbofish `Err::<..>(..)` result is an error construction too, so
    // the head is kept as for `Err(..)`.
    let turbofish = function(
        "pub fn state(s: State) -> Result<u32, E> {\n    match s {\n        State::Bad => Err::<u32, E>(E::Bad),\n        _ => Ok(0),\n    }\n}\n",
    );
    assert_eq!(
        local_flow_sinks(
            &probe(ProbeFamily::MatchArm, "State::Bad =>", 3),
            Some(&turbofish)
        )[0]
        .text,
        "State::Bad =>"
    );
    // Without an owner there is no source to read.
    let sinks = local_flow_sinks(&probe(ProbeFamily::MatchArm, "Size::Small =>", 3), None);
    assert_eq!(sinks[0].text, "Size::Small =>");
}

#[test]
fn return_value_flow_distinguishes_unknown_and_obvious_expression() {
    let unknown_probe = probe(ProbeFamily::ReturnValue, "opaque_value", 2);
    let value_probe = probe(ProbeFamily::ReturnValue, "total + 1", 2);

    let unknown_sinks = local_flow_sinks(&unknown_probe, None);
    let value_sinks = local_flow_sinks(&value_probe, None);

    assert_eq!(unknown_sinks[0].kind, FlowSinkKind::Unknown);
    assert_eq!(unknown_sinks[0].text, "unknown sink");
    assert_eq!(value_sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(value_sinks[0].text, "total + 1");
}

#[test]
fn predicate_flow_uses_field_construction_when_no_return_is_available() {
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::score".to_string()),
        name: "score".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 5,
        body: "pub fn score(amount: i32) -> Response {\n    if amount > 10 {\n        status: amount,\n    }\n}"
            .into(),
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
    let probe = probe(ProbeFamily::Predicate, "amount > 10", 2);

    let sinks = local_flow_sinks(&probe, Some(&owner));

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::StructField);
    assert_eq!(sinks[0].text, "status: amount");
}

// Regression for a false propagation claim: a `let`-bound predicate with
// no return in scope must not credit an unrelated struct field (one whose
// value expression shares no identifier with the predicate) as the flow
// sink. Picking the first colon-shaped line regardless of relevance
// reported a fabricated "propagation: yes" for a field that could never
// have been influenced by the changed comparison.
#[test]
fn predicate_flow_does_not_credit_unrelated_struct_field() {
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::quote".to_string()),
        name: "quote".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 6,
        body: "pub fn quote(amount: i32, threshold: i32) -> Quote {\n    let eligible = amount >= threshold;\n    Quote {\n        code: 200,\n        eligible,\n    }\n}"
            .into(),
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
    let probe = probe(ProbeFamily::Predicate, "amount >= threshold", 2);

    let sinks = local_flow_sinks(&probe, Some(&owner));

    assert!(
        sinks.is_empty(),
        "an unrelated literal field must not be credited as the predicate's flow sink, got {sinks:?}"
    );
}

#[test]
fn predicate_flow_credits_struct_field_that_references_predicate_operand() {
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::quote".to_string()),
        name: "quote".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 6,
        body: "pub fn quote(amount: i32, threshold: i32) -> Quote {\n    let eligible = amount >= threshold;\n    Quote {\n        code: 200,\n        remaining: threshold,\n    }\n}"
            .into(),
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
    let probe = probe(ProbeFamily::Predicate, "amount >= threshold", 2);

    let sinks = local_flow_sinks(&probe, Some(&owner));

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::StructField);
    assert_eq!(sinks[0].text, "remaining: threshold");
}

#[test]
fn predicate_flow_ignores_self_and_boolean_literal_correlation_tokens() {
    for (expression, field) in [
        ("self.ready && enabled", "code: self.default_code"),
        ("enabled == true", "code: false"),
        ("enabled == false", "code: true"),
    ] {
        let owner = FunctionSummary {
            id: SymbolId("src/lib.rs::quote".to_string()),
            name: "quote".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 6,
            body: format!(
                "pub fn quote() -> Quote {{\n    if {expression} {{\n        Quote {{\n            {field},\n        }}\n    }}\n    Quote {{ code: 0 }}\n}}"
            )
            .into(),
            calls: Default::default(),
            returns: Vec::new(),
            literals: Default::default(),
            source_role: FunctionSourceRole::Production,
            nested_fn_names: Default::default(),
            let_bindings: Default::default(),
            attrs: Default::default(),
            impl_attrs: Vec::new(),
            item: Default::default(),
            impl_context: Default::default(),
        };
        let probe = probe(ProbeFamily::Predicate, expression, 2);

        let sinks = local_flow_sinks(&probe, Some(&owner));

        assert!(
            sinks.is_empty(),
            "non-data token correlation must not credit {field} for {expression}: {sinks:?}"
        );
    }
}

#[test]
fn predicate_operand_tokens_keep_member_and_ordinary_identifiers() {
    assert_eq!(
        predicate_operand_tokens("self.threshold >= limit && enabled == true"),
        vec!["threshold", "limit", "enabled"]
    );
}

#[test]
fn predicate_flow_keeps_real_operands_and_adjacent_branch_tail() {
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::quote".to_string()),
        name: "quote".into(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 8,
        body: "pub fn quote(amount: i32, threshold: i32) -> i32 {\n    if amount >= threshold {\n        amount + 1\n    }\n    0\n}"
            .into(),
        calls: Default::default(),
        returns: Vec::new(),
        literals: Default::default(),
        source_role: FunctionSourceRole::Production,
        nested_fn_names: Default::default(),
        let_bindings: Default::default(),
        attrs: Default::default(),
        impl_attrs: Vec::new(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    let probe = probe(ProbeFamily::Predicate, "amount >= threshold", 2);

    let sinks = local_flow_sinks(&probe, Some(&owner));

    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(sinks[0].text, "amount + 1");
}

fn function(body: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId("src/lib.rs::score".to_string()),
        name: "score".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: body.lines().count(),
        body: body.into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![ReturnFact {
            line: 3,
            text: "amount - 1".to_string(),
        }],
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

/// #6694: `if c { a } else { b }` as a helper's whole body over two
/// distinct parameters sinks the condition at the first branch value;
/// every other shape keeps no sink.
#[test]
fn parameter_returning_tail_if_sinks_the_condition_only_when_whole_and_distinct() {
    let sinks = |body: &str| {
        let owner = function(body);
        local_flow_sinks(
            &probe(ProbeFamily::Predicate, "cap < value", 2),
            Some(&owner),
        )
    };
    let capped = |branches: &str, prefix: &str| {
        format!(
            "fn capped<T: PartialOrd + Copy>(value: T, cap: T) -> T {{\n{prefix}    if cap < value {{\n{branches}}}\n}}"
        )
    };
    let found = sinks(&capped(
        "        cap\n    } else {\n        value\n    ",
        "",
    ));
    assert!(
        found
            .iter()
            .any(|sink| sink.kind == FlowSinkKind::ReturnValue
                && sink.text == "cap"
                && sink.line == 3),
        "{found:?}"
    );
    for (label, body) in [
        (
            "a statement before the if",
            capped(
                "        cap\n    } else {\n        value\n    ",
                "    let value = value;\n",
            ),
        ),
        (
            "the same parameter in both branches",
            capped("        value\n    } else {\n        value\n    ", ""),
        ),
        (
            "a branch that is no parameter",
            capped("        cap\n    } else {\n        other\n    ", ""),
        ),
        (
            "a statement after the branches",
            capped("        cap\n    } else {\n        value\n    ", "")
                .replace("    }\n}", "    }\n    ;\n}"),
        ),
    ] {
        let found = sinks(&body);
        assert!(
            found
                .iter()
                .all(|sink| sink.text != "cap" && sink.text != "value"),
            "{label}: {found:?}"
        );
    }
    // A unit-returning function has no value to decide.
    let unit = sinks(
        "fn capped(value: u32, cap: u32) {\n    if cap < value {\n        cap\n    } else {\n        value\n    }\n}",
    );
    assert!(
        unit.iter()
            .all(|sink| sink.text != "cap" && sink.text != "value"),
        "{unit:?}"
    );
}

// ── #6695: `.ok_or(Variant)?` propagates that error from the owner ──

const OK_OR_LINE: &str = "let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;";

fn ok_or_owner(body: &str) -> FunctionSummary {
    FunctionSummary {
        returns: Vec::new(),
        ..function(body)
    }
}

fn ok_or_propagation(body: &str, line: usize) -> (Vec<FlowSinkFact>, StageEvidence) {
    let owner = ok_or_owner(body);
    let probe = probe(ProbeFamily::ErrorPath, OK_OR_LINE, line);
    let sinks = local_flow_sinks(&probe, Some(&owner));
    let witness = super::super::propagation_witness::current_path_witness(&probe, &sinks);
    let evidence = propagation_evidence_with_witness(&probe, &sinks, witness.as_ref());
    (sinks, evidence)
}

#[test]
fn question_mark_ok_or_in_the_owner_body_is_a_complete_error_witness() {
    let (sinks, evidence) = ok_or_propagation(
        "pub fn parse_code(s: &str) -> Result<u32, CodeError> {\n    let mut value = 0;\n    for c in s.chars().take(4) {\n        let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;\n        value = value * 10 + d;\n    }\n    Ok(value)\n}",
        4,
    );
    assert_eq!(sinks.len(), 1, "{sinks:?}");
    assert_eq!(sinks[0].kind, FlowSinkKind::ErrorVariant);
    assert_eq!(sinks[0].text, "Result::Err(CodeError::NotDigit)");
    assert_eq!(evidence.state, StageState::Yes, "{}", evidence.summary);
    assert!(
        evidence
            .summary
            .contains("Complete propagation witness reaches error variant"),
        "{}",
        evidence.summary
    );
}

#[test]
fn question_mark_ok_or_inside_a_closure_or_async_block_is_not_owner_propagation() {
    for (body, line) in [
        // A braced closure body: `?` returns from the closure.
        (
            "pub fn parse_code(s: &str) -> Result<Vec<u32>, CodeError> {\n    s.chars().map(|c| {\n        let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;\n        Ok(d)\n    }).collect()\n}",
            3,
        ),
        // A closure body without braces, continued on the next line.
        (
            "pub fn parse_code(s: &str) -> Result<Vec<u32>, CodeError> {\n    let all = s.chars().map(|c|\n        let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;\n    );\n    Ok(all)\n}",
            3,
        ),
        // An async block returns from the block's future.
        (
            "pub fn parse_code(s: &str) -> Result<u32, CodeError> {\n    let fut = async move {\n        let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;\n        Ok(d)\n    };\n    Ok(0)\n}",
            3,
        ),
        // The owner body line does not hold the changed expression.
        (
            "pub fn parse_code(s: &str) -> Result<u32, CodeError> {\n    let d = other(c).ok_or_else(|| CodeError::NotDigit)?;\n    Ok(d)\n}",
            2,
        ),
    ] {
        let (sinks, evidence) = ok_or_propagation(body, line);
        assert!(
            sinks
                .iter()
                .all(|sink| sink.text != "Result::Err(CodeError::NotDigit)"),
            "no owner-level error sink for {body:?}: {sinks:?}"
        );
        assert_ne!(evidence.state, StageState::Yes, "{body:?}");
    }
}

#[test]
fn question_mark_ok_or_scan_masks_char_literals_but_keeps_lifetimes() {
    // A `'}'` char literal inside a closure must not pop the closure's
    // delimiter: the `?` still returns from the closure (CodeRabbit,
    // PR #6786). Without masking, the scan saw every delimiter closed
    // and emitted an owner-level error sink.
    let (sinks, evidence) = ok_or_propagation(
        "pub fn parse_code(s: &str) -> Result<u32, CodeError> {\n    let f = |c: char| -> Result<u32, CodeError> {\n        if c == '}' { return Ok(0); }\n        let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;\n        Ok(d)\n    };\n    f('1')\n}",
        4,
    );
    assert!(
        sinks
            .iter()
            .all(|sink| sink.text != "Result::Err(CodeError::NotDigit)"),
        "a closure-local `?` after a '}}' literal is not owner propagation: {sinks:?}"
    );
    assert_ne!(evidence.state, StageState::Yes, "{}", evidence.summary);

    // Positive control: a `'}'` literal and a lifetime/label in the
    // owner body itself leave the line at owner level.
    let (sinks, evidence) = ok_or_propagation(
        "pub fn parse_code<'a>(s: &'a str) -> Result<u32, CodeError> {\n    let close = '}';\n    'outer: for c in s.chars() {\n        let d = digit(c).ok_or_else(|| CodeError::NotDigit)?;\n        if d == 0 { break 'outer; }\n    }\n    Ok(close as u32)\n}",
        4,
    );
    assert_eq!(sinks.len(), 1, "{sinks:?}");
    assert_eq!(sinks[0].text, "Result::Err(CodeError::NotDigit)");
    assert_eq!(evidence.state, StageState::Yes, "{}", evidence.summary);
}

#[test]
fn question_mark_ok_or_sink_requires_the_owner_error_type_to_be_the_variant_enum() {
    // Same type: the `?` returns the variant unchanged.
    let owner = ok_or_owner(
        "pub fn parse(x: Option<u8>) -> Result<u8, Inner> {\n    let v = x.ok_or(Inner::Bad)?;\n    Ok(v)\n}",
    );
    let probe = probe(ProbeFamily::ErrorPath, "let v = x.ok_or(Inner::Bad)?;", 2);
    let sinks = local_flow_sinks(&probe, Some(&owner));
    assert!(
        sinks
            .iter()
            .any(|sink| sink.text == "Result::Err(Inner::Bad)"),
        "{sinks:?}"
    );
    // Converting type: `?` turns `Inner::Bad` into whatever `From<Inner>
    // for Outer` builds, so no exact owner-level variant is claimed.
    for signature in [
        "pub fn parse(x: Option<u8>) -> Result<u8, Outer> {",
        "pub fn parse(x: Option<u8>) -> Result<u8> {",
        "pub fn parse(x: Option<u8>) -> io::Result<u8> {",
        "pub fn parse(x: Option<u8>) -> Result<u8, Box<dyn Error>> {",
    ] {
        let owner = ok_or_owner(&format!(
            "{signature}\n    let v = x.ok_or(Inner::Bad)?;\n    Ok(v)\n}}"
        ));
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            sinks
                .iter()
                .all(|sink| sink.text != "Result::Err(Inner::Bad)"),
            "{signature}: {sinks:?}"
        );
        // The fallback sink flow does emit cannot complete the witness
        // through the generic identity rule either.
        let witness = super::super::propagation_witness::current_path_witness(&probe, &sinks);
        let evidence = propagation_evidence_with_witness(&probe, &sinks, witness.as_ref());
        assert_ne!(
            evidence.state,
            StageState::Yes,
            "{signature}: {}",
            evidence.summary
        );
    }
    // A same-named enum in another module, and a `fn`-level generic that
    // shadows the crate enum's name, are different error types.
    for (definition, variant) in [
        (
            "pub fn parse(x: Option<u8>) -> Result<u8, E> {\n    let v = x.ok_or(other::E::Bad)?;\n    Ok(v)\n}",
            "other::E::Bad",
        ),
        (
            "pub fn parse<E: From<crate::E>>(x: Option<u8>) -> Result<u8, E> {\n    let v = x.ok_or(crate::E::Bad)?;\n    Ok(v)\n}",
            "crate::E::Bad",
        ),
        (
            "pub fn parse<'a, E>(x: Option<&'a u8>) -> Result<u8, E> {\n    let v = x.ok_or(E::Bad)?;\n    Ok(*v)\n}",
            "E::Bad",
        ),
        (
            "pub fn parse<F: Fn(u8) -> u8, E>(x: Option<u8>, f: F) -> Result<u8, E> {\n    let v = x.ok_or(E::Bad)?;\n    Ok(f(v))\n}",
            "E::Bad",
        ),
    ] {
        let owner = ok_or_owner(definition);
        assert!(
            !owner_error_type_names_variant_enum(Some(&owner), variant),
            "{definition}"
        );
    }
    // `crate::` on either side is the same local path.
    let owner = ok_or_owner(
        "pub fn parse(x: Option<u8>) -> Result<u8, crate::E> {\n    let v = x.ok_or(E::Bad)?;\n    Ok(v)\n}",
    );
    assert!(owner_error_type_names_variant_enum(Some(&owner), "E::Bad"));
    assert!(owner_error_type_names_variant_enum(
        Some(&owner),
        "crate::E::Bad"
    ));
    // Nested generics in the success type still split at the right comma.
    let owner = ok_or_owner(
        "pub fn parse(x: Option<u8>) -> Result<Vec<(u8, u8)>, crate::Inner> {\n    let v = x.ok_or(Inner::Bad)?;\n    Ok(vec![(v, v)])\n}",
    );
    assert!(owner_error_type_names_variant_enum(
        Some(&owner),
        "Inner::Bad"
    ));
}

#[test]
fn question_mark_ok_or_in_a_braceless_next_line_closure_is_not_owner_propagation() {
    // The closure head ends the previous line and its body is the probe
    // line, with no brace between them: the `?` returns from the closure.
    const LINE: &str = "c.ok_or(CodeError::NotDigit)?;";
    let owner = ok_or_owner(
        "pub fn parse_code(s: &str) -> Result<u32, CodeError> {\n    let f = |c: Option<Result<u32, CodeError>>|\n        c.ok_or(CodeError::NotDigit)?;\n    Ok(0)\n}",
    );
    let probe = probe(ProbeFamily::ErrorPath, LINE, 3);
    assert!(!question_mark_returns_from_owner(&probe, Some(&owner)));
    let sinks = local_flow_sinks(&probe, Some(&owner));
    assert!(
        sinks
            .iter()
            .all(|sink| sink.text != "Result::Err(CodeError::NotDigit)"),
        "{sinks:?}"
    );
    // Positive control: the same line directly in the owner body.
    let owner = ok_or_owner(
        "pub fn parse_code(c: Option<u32>) -> Result<u32, CodeError> {\n    let total = 1;\n    c.ok_or(CodeError::NotDigit)?;\n    Ok(total)\n}",
    );
    assert!(question_mark_returns_from_owner(&probe, Some(&owner)));
}

/// #10875: a comparison bound by a `let` whose name nothing reads cannot
/// influence the owner's value, so the later literal is not its sink.
#[test]
fn dead_let_bound_comparison_has_no_value_sink() {
    for (body, expression) in [
        (
            "pub fn score(n: u32) -> u32 {\n    let _flag = n == 5;\n    7\n}",
            "n == 5",
        ),
        (
            "pub fn score(n: u32) -> u32 {\n    let _flag = n == 5;\n    7\n}",
            "let _flag = n == 5;",
        ),
        (
            "pub fn score(n: u32) -> u32 {\n    let mut unused = (n == 5);\n    7\n}",
            "n == 5",
        ),
        (
            "pub fn score(n: u32) -> u32 {\n    let _: bool = n == 5;\n    7\n}",
            "n == 5",
        ),
        (
            "pub fn score(n: u32) -> u32 {\n    let _ = n == 5;\n    7\n}",
            "n == 5",
        ),
        (
            "pub fn score(n: u32) -> u32 {\n    let _flag = n == 5;\n    let _other = 1;\n    7\n}",
            "n == 5",
        ),
    ] {
        let owner = tail_owner(body);
        let probe = probe(ProbeFamily::Predicate, expression, 2);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            !sinks.is_empty() && sinks.iter().all(|sink| sink.kind == FlowSinkKind::Unknown),
            "{body}: {sinks:?}"
        );
        let evidence = propagation_evidence_with_witness(&probe, &sinks, None);
        assert_eq!(evidence.state, StageState::Unknown, "{body}");
    }
}

/// #10875 controls: any later occurrence of the name (a read, a shadowing
/// rebind, a macro or closure capture, an inline format argument) keeps the
/// binding live, as do shapes the dead-binding rule does not admit.
#[test]
fn read_or_unproven_let_bound_comparison_keeps_its_value_sink() {
    for body in [
        // `_`-prefixed but read.
        "pub fn score(n: u32) -> u32 {\n    let _flag = n == 5;\n    if _flag { 7 } else { 8 }\n}",
        "pub fn score(n: u32) -> u32 {\n    let flag = n == 5;\n    if flag { 7 } else { 8 }\n}",
        // A rebind of the name counts as a use (conservative).
        "pub fn score(n: u32) -> u32 {\n    let flag = n == 5;\n    let flag = 1;\n    flag + 6\n}",
        // Macro and closure uses.
        "pub fn score(n: u32) -> u32 {\n    let flag = n == 5;\n    assert!(flag);\n    7\n}",
        "pub fn score(n: u32) -> u32 {\n    let flag = n == 5;\n    let f = || flag;\n    7\n}",
        "pub fn score(n: u32) -> String {\n    let flag = n == 5;\n    format!(\"{flag}\")\n}",
        // The initializer is not the bare comparison.
        "pub fn score(n: u32) -> u32 {\n    let _g = guard(n == 5);\n    7\n}",
        // A raw identifier is read as its plain spelling.
        "pub fn score(n: u32) -> u32 {\n    let r#flag = n == 5;\n    if flag { 7 } else { 8 }\n}",
        // The same comparison also guards the line, so the probe may be
        // the `if` condition rather than the `let`.
        "pub fn score(n: u32) -> u32 {\n    if n == 5 { let _t = n == 5; return 1; }\n    7\n}",
    ] {
        let owner = tail_owner(body);
        let probe = probe(ProbeFamily::Predicate, "n == 5", 2);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        assert!(
            sinks.iter().all(|sink| !sink.text.contains("never read")),
            "{body}: {sinks:?}"
        );
    }
    // The `_`-prefixed-but-read binding keeps its returned-value sink.
    let owner = tail_owner(
        "pub fn score(n: u32) -> u32 {\n    let _flag = n == 5;\n    if _flag { 7 } else { 8 }\n}",
    );
    let probe = probe(ProbeFamily::Predicate, "n == 5", 2);
    let sinks = local_flow_sinks(&probe, Some(&owner));
    assert!(
        sinks
            .iter()
            .any(|sink| sink.kind == FlowSinkKind::ReturnValue),
        "{sinks:?}"
    );
}

/// An enclosing block condition that holds a dead `let` keeps its own value
/// flow: the nested statement's dead binding is not the outer probe's sink.
#[test]
fn outer_condition_with_a_nested_dead_let_keeps_its_own_flow() {
    let owner = tail_owner(
        "pub fn score(n: u32) -> u32 {\n    if { let unused = n == 5; n > 0 } { 7 } else { 8 }\n}",
    );
    let probe = probe(ProbeFamily::Predicate, "{ let unused = n == 5; n > 0 }", 2);
    let sinks = local_flow_sinks(&probe, Some(&owner));
    assert!(
        sinks.iter().all(|sink| !sink.text.contains("never read")),
        "{sinks:?}"
    );
    // Control: the nested statement's own comparison is still dead.
    let inner = super::dead_let_bound_comparison(
        &self::probe(ProbeFamily::Predicate, "n == 5", 2),
        Some(&owner),
    );
    assert_eq!(inner.as_deref(), Some("unused"));
}

fn tail_owner(body: &str) -> FunctionSummary {
    let mut owner = FunctionSummary {
        returns: Vec::new(),
        ..function(body)
    };
    if let Some(name) = body
        .split_once("fn ")
        .and_then(|(_, rest)| rest.split_once('('))
    {
        owner.name = name.0.to_string();
    }
    owner
}

// ── Fix B: value_is_swallowed ─────────────────────────────────────────

#[test]
fn swallowed_ok_tail_yields_unknown_sink() {
    let probe = probe(ProbeFamily::SideEffect, "self.persist(amount * 9).ok();", 2);
    let sinks = local_flow_sinks(&probe, None);
    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::Unknown);
    assert!(sinks[0].text.contains("discarded"));
}

#[test]
fn wildcard_discard_binding_yields_unknown_sink() {
    let probe = probe(ProbeFamily::SideEffect, "let _ = compute(x);", 2);
    let sinks = local_flow_sinks(&probe, None);
    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::Unknown);
}

#[test]
fn typed_wildcard_discard_binding_yields_unknown_sink() {
    // #2401: `let _: Ty = expr;` is a typed wildcard discard. The flow
    // stage must flag it as swallowed, matching the infection stage's
    // is_wildcard_discard (which already handles `let _:`).
    let probe = probe(ProbeFamily::SideEffect, "let _: i32 = compute(x);", 2);
    let sinks = local_flow_sinks(&probe, None);
    assert_eq!(sinks.len(), 1);
    assert_eq!(
        sinks[0].kind,
        FlowSinkKind::Unknown,
        "typed wildcard `let _:` must be swallowed, matching infection stage"
    );
}

#[test]
fn whitespace_padded_wildcard_discards_are_still_swallowed() {
    // #3233: whitespace is not semantically meaningful between `let`,
    // `_`, and the binding token. Both stages consume the shared
    // predicate, so these tokenizations must not resurrect a flow sink.
    for expression in [
        "let _ : i32 = compute(x);",
        "let _=compute(x);",
        "let   _   =   compute(x);",
    ] {
        let probe = probe(ProbeFamily::SideEffect, expression, 2);
        let sinks = local_flow_sinks(&probe, None);
        assert_eq!(
            sinks.len(),
            1,
            "`{expression}` must produce exactly one sink"
        );
        assert_eq!(
            sinks[0].kind,
            FlowSinkKind::Unknown,
            "`{expression}` must be swallowed across whitespace shapes"
        );
    }
}

#[test]
fn drop_wrapper_yields_unknown_sink() {
    let probe = probe(ProbeFamily::SideEffect, "drop(compute(x));", 2);
    let sinks = local_flow_sinks(&probe, None);
    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::Unknown);
}

#[test]
fn returned_call_is_not_swallowed_stays_return_value() {
    // Control: `return self.persist(amount*9)` is NOT swallowed — stays exposed
    let probe = probe(
        ProbeFamily::SideEffect,
        "return self.persist(amount * 9);",
        2,
    );
    let sinks = local_flow_sinks(&probe, None);
    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::ReturnValue);
}

#[test]
fn chained_ok_map_is_not_swallowed() {
    // `x.ok().map(f)` is NOT a tail-discard: the value continues to flow
    let probe = probe(
        ProbeFamily::SideEffect,
        "self.compute().ok().map(transform)",
        2,
    );
    let sinks = local_flow_sinks(&probe, None);
    assert_eq!(sinks.len(), 1);
    // Should NOT be Unknown — the value is not swallowed
    assert_ne!(sinks[0].kind, FlowSinkKind::Unknown);
}

// ── Fix C: is_non_escaping_effect ────────────────────────────────────

#[test]
fn println_macro_yields_unknown_sink() {
    let probe = probe(
        ProbeFamily::SideEffect,
        "println!(\"amount is {}\", amount * 9);",
        2,
    );
    let sinks = local_flow_sinks(&probe, None);
    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::Unknown);
}

#[test]
fn eprintln_macro_yields_unknown_sink() {
    let probe = probe(ProbeFamily::SideEffect, "eprintln!(\"err {}\", msg);", 2);
    let sinks = local_flow_sinks(&probe, None);
    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::Unknown);
}

#[test]
fn log_info_macro_stays_log_message_not_downgraded() {
    // Control: `log::info!` is a capturable sink — must NOT be downgraded
    let probe = probe(
        ProbeFamily::SideEffect,
        "log::info!(\"amount is {}\", amount * 9);",
        2,
    );
    let sinks = local_flow_sinks(&probe, None);
    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::LogMessage);
}

#[test]
fn local_vec_push_yields_unknown_sink() {
    // A provably-local Vec receiver: `let mut items = Vec::new(); items.push(x)`
    let owner = FunctionSummary {
        id: SymbolId("src/lib.rs::collect".to_string()),
        name: "collect".to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 5,
        body: "pub fn collect(x: i32) {\n    let mut items = Vec::new();\n    items.push(x);\n}"
            .into(),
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
    let probe = probe(ProbeFamily::SideEffect, "items.push(x * 9);", 3);
    let sinks = local_flow_sinks(&probe, Some(&owner));
    assert_eq!(sinks.len(), 1);
    assert_eq!(sinks[0].kind, FlowSinkKind::Unknown);
}

#[test]
fn self_field_push_stays_state_write_not_downgraded() {
    // Control: `self.items.push(x)` — `self` is not a local binding, must stay Yes
    let probe = probe(ProbeFamily::SideEffect, "self.items.push(x * 9);", 2);
    let sinks = local_flow_sinks(&probe, None);
    assert_eq!(sinks.len(), 1);
    // `self` receiver is NOT considered local-dropped — stays StateWrite
    assert_eq!(sinks[0].kind, FlowSinkKind::StateWrite);
}

#[test]
fn direct_collection_state_write_requires_complete_witness() {
    let probe = probe(ProbeFamily::SideEffect, "items.push(5)", 2);
    let sinks = vec![FlowSinkFact {
        kind: FlowSinkKind::StateWrite,
        text: "items.push(5)".to_string(),
        line: 3,
        owner: probe.owner.clone(),
    }];
    let witness = super::super::propagation_witness::current_path_witness(&probe, &sinks);
    let evidence = propagation_evidence_with_witness(&probe, &sinks, witness.as_ref());
    assert_eq!(evidence.state, StageState::Yes);
    assert!(evidence.summary.contains("Complete propagation witness"));

    assert_eq!(
        propagation_evidence_with_witness(&probe, &sinks, None).state,
        StageState::Weak
    );

    let mut invalid = witness.clone();
    if let Some(witness) = invalid.as_mut() {
        witness.semantic_digest = "sha256:invalid".to_string();
    }
    assert_eq!(
        propagation_evidence_with_witness(&probe, &sinks, invalid.as_ref()).state,
        StageState::Weak
    );
}

#[test]
fn event_call_side_effect_keeps_legacy_syntax_propagation() {
    let probe = probe(ProbeFamily::SideEffect, "events.publish(score)", 2);
    let sinks = vec![FlowSinkFact {
        kind: FlowSinkKind::EventCall,
        text: "events.publish(score)".to_string(),
        line: 3,
        owner: probe.owner.clone(),
    }];
    let evidence = propagation_evidence_with_witness(&probe, &sinks, None);
    assert_eq!(evidence.state, StageState::Yes);
    assert!(
        evidence
            .summary
            .contains("Changed behavior appears to influence")
    );
}

#[test]
fn cache_insert_call_deletion_keeps_legacy_syntax_propagation() {
    // observation_verified_call_deletion: `cache.insert` shares a method
    // name with Vec::insert and must not enter the #4575 push family.
    let probe = probe(
        ProbeFamily::CallDeletion,
        "cache.insert(\"result_key\", result)",
        2,
    );
    let sinks = vec![FlowSinkFact {
        kind: FlowSinkKind::StateWrite,
        text: "cache.insert(\"result_key\", result)".to_string(),
        line: 3,
        owner: probe.owner.clone(),
    }];
    let evidence = propagation_evidence_with_witness(&probe, &sinks, None);
    assert_eq!(evidence.state, StageState::Yes);
    assert!(
        evidence
            .summary
            .contains("Changed behavior appears to influence")
    );
    assert!(
        !evidence.summary.contains("Complete propagation witness"),
        "admitting cache.insert would drift delivered CallDeletion goldens"
    );
}

fn probe(family: ProbeFamily, expression: &str, line: usize) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:test".to_string()),
        location: SourceLocation::new("src/lib.rs", line, 1),
        owner: Some(SymbolId("src/lib.rs::score".to_string())),
        family,
        delta: DeltaKind::Control,
        before: None,
        after: Some(expression.to_string()),
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

// ── #16006: predicate return enclosure matches probe scope (single parse) ──

#[test]
fn predicate_return_matches_probe_enclosure_uses_one_parse_scope_identity() {
    let closure_body = "pub fn pair(a: i32) -> (i32, bool) {\n    let _f = || { return (a, a >= 0); };\n    (a, true)\n}";
    let owner = tail_owner(closure_body);
    let mut probe = probe(ProbeFamily::Predicate, "a >= 0", 2);
    probe.owner = Some(owner.id.clone());
    probe.before = Some("a > 0".to_string());
    probe.location.file = owner.file.clone();
    assert!(deferred_body::predicate_return_matches_probe_enclosure(
        &probe, &owner, 2
    ));
    assert!(!deferred_body::predicate_return_matches_probe_enclosure(
        &probe, &owner, 3
    ));
}

/// #16006: tuple-tail credit stays owner-body scoped; nested comparisons do not
/// pick up the outer tail merely because a constant oracle pins it.
#[test]
fn predicate_flow_enclosure_contract_uncalled_closure_tuple_tail_invoked_closure() {
    let uncalled_body = "pub fn seven(x: u32) -> u32 {\n    let _unused = || x > 1;\n    7\n}";
    let uncalled = tail_owner(uncalled_body);
    let mut uncalled_probe = probe(ProbeFamily::Predicate, "x > 1", 2);
    uncalled_probe.owner = Some(uncalled.id.clone());
    uncalled_probe.location.file = uncalled.file.clone();
    let uncalled_sinks = local_flow_sinks(&uncalled_probe, Some(&uncalled));
    assert!(
        !uncalled_sinks
            .iter()
            .any(|sink| { sink.kind == FlowSinkKind::ReturnValue && sink.line == 3 }),
        "uncalled closure predicates must not credit the owner tail: {uncalled_sinks:?}"
    );
    assert!(!deferred_body::predicate_return_matches_probe_enclosure(
        &uncalled_probe,
        &uncalled,
        3
    ));

    let tuple_body = "pub fn pair(a: i32) -> (i32, bool) {\n    (a, a >= 0)\n}";
    let tuple_owner = tail_owner(tuple_body);
    let mut tuple_probe = probe(ProbeFamily::Predicate, "a >= 0", 2);
    tuple_probe.owner = Some(tuple_owner.id.clone());
    tuple_probe.before = Some("a > 0".to_string());
    tuple_probe.location.file = tuple_owner.file.clone();
    let tuple_sinks = local_flow_sinks(&tuple_probe, Some(&tuple_owner));
    assert_eq!(tuple_sinks.len(), 1, "{tuple_sinks:?}");
    assert_eq!(tuple_sinks[0].kind, FlowSinkKind::ReturnValue);
    assert_eq!(tuple_sinks[0].text, "(a, a >= 0)");

    let invoked_body = "pub fn seven(x: u32) -> u32 {\n    let f = || x > 1;\n    f();\n    7\n}";
    let invoked = tail_owner(invoked_body);
    let mut invoked_probe = probe(ProbeFamily::Predicate, "x > 1", 2);
    invoked_probe.owner = Some(invoked.id.clone());
    invoked_probe.location.file = invoked.file.clone();
    let invoked_sinks = local_flow_sinks(&invoked_probe, Some(&invoked));
    assert!(
        !invoked_sinks
            .iter()
            .any(|sink| { sink.kind == FlowSinkKind::ReturnValue && sink.line == 4 }),
        "invoked closure body comparisons stay nested for the outer tail: {invoked_sinks:?}"
    );

    let split_body =
        "pub fn seven(x: u32) -> u32 {\n    let _unused = || x > 1; (|| x > 2)();\n    7\n}";
    let split = tail_owner(split_body);
    let mut other_predicate = probe(ProbeFamily::Predicate, "x > 2", 2);
    other_predicate.owner = Some(split.id.clone());
    other_predicate.location.file = split.file.clone();
    let other_sinks = local_flow_sinks(&other_predicate, Some(&split));
    assert!(
        !other_sinks
            .iter()
            .any(|sink| { sink.kind == FlowSinkKind::ReturnValue && sink.line == 3 }),
        "a sibling predicate on the line must not piggyback on the unread let closure: {other_sinks:?}"
    );
    assert!(!deferred_body::predicate_return_matches_probe_enclosure(
        &other_predicate,
        &split,
        3
    ));
}

#[test]
fn predicate_probe_line_anchor_prefers_expression_over_err_on_same_line() -> Result<(), String> {
    let body =
        "pub fn pair(a: i32) -> (i32, bool) {\n    let _f = || Err::<(), ()>(()); (a, a >= 0)\n}";
    let owner = tail_owner(body);
    let mut probe = probe(ProbeFamily::Predicate, "a >= 0", 2);
    probe.owner = Some(owner.id.clone());
    probe.location.file = owner.file.clone();
    let anchor_ts = deferred_body::predicate_probe_line_byte_anchor_for_test(&owner, &probe)
        .ok_or_else(|| {
            "predicate probe line must anchor on the comparison expression".to_string()
        })?;
    let anchor = usize::from(anchor_ts);
    if !owner.body[anchor..].starts_with("a >= 0") {
        return Err(format!(
            "predicate anchor must sit on the comparison, not earlier Err/closure text: {:?}",
            owner.body.get(anchor.saturating_sub(4)..anchor + 12)
        ));
    }
    if owner.body[anchor..].starts_with("Err") {
        return Err("anchor must not sit on Err constructor".to_string());
    }
    if deferred_body::comparison_in_nested_enclosure(&probe, Some(&owner)) {
        return Err("tail tuple comparison must not read as nested closure body".to_string());
    }
    if !deferred_body::predicate_return_matches_probe_enclosure(&probe, &owner, 2) {
        return Err("tail tuple return must match owner-body probe enclosure".to_string());
    }
    Ok(())
}

// ── #18694: an error built in a closure or `async` block is not the owner's ──

/// Body line `n` (0-based from the `fn` line) is source line `n + 1`.
fn error_in_deferred_body(body: &str, body_line: usize) -> bool {
    let expression = body.lines().nth(body_line).unwrap_or_default().trim();
    deferred_body::error_built_in_closure_or_async_block(
        &probe(ProbeFamily::ErrorPath, expression, body_line + 1),
        Some(&function(body)),
    )
}

const UNCALLED_CLOSURE_ERR: &str = "pub fn pay(amount: u32) -> Result<u32, PayError> {\n    let _f = || -> Result<u32, PayError> {\n        return Err(\n            PayError::Code(8),\n        );\n    };\n    if amount > 1000 {\n        return Err(PayError::Code(8));\n    }\n    Ok(amount)\n}";

#[test]
fn an_error_built_in_a_closure_or_async_block_is_not_the_owners() {
    assert!(
        error_in_deferred_body(UNCALLED_CLOSURE_ERR, 3),
        "closure payload line"
    );
    assert!(
        !error_in_deferred_body(UNCALLED_CLOSURE_ERR, 7),
        "the owner's own return"
    );

    let inline = "pub fn pay(amount: u32) -> Result<u32, PayError> {\n    let _f = || Err::<u32, PayError>(PayError::Code(8));\n    Ok(amount)\n}";
    assert!(
        error_in_deferred_body(inline, 1),
        "inline closure on an owner line"
    );
    // The diff probe carries only the changed construction, not the line.
    assert!(deferred_body::error_built_in_closure_or_async_block(
        &probe(
            ProbeFamily::ErrorPath,
            "Err::<u32, PayError>(PayError::Code(8))",
            2
        ),
        Some(&function(inline)),
    ));

    // A probe on an error value with no `Err(` on its line anchors on the
    // expression, which sits in the closure, not on the line's `let`.
    let bare = "pub fn pay(amount: u32) -> Result<u32, PayError> {\n    let _f = || PayError::Code(8);\n    Ok(amount)\n}";
    assert!(deferred_body::error_built_in_closure_or_async_block(
        &probe(ProbeFamily::ErrorPath, "PayError::Code(8)", 2),
        Some(&function(bare)),
    ));

    let async_block = "pub fn pay(amount: u32) -> Result<u32, PayError> {\n    let _f = async {\n        return Err::<u32, PayError>(\n            PayError::Code(8),\n        );\n    };\n    Ok(amount)\n}";
    assert!(
        error_in_deferred_body(async_block, 3),
        "async block payload line"
    );

    let nested_ok = "pub fn pay(amount: u32) -> Result<Result<u32, PayError>, ()> {\n    let _f = || -> Result<Result<u32, PayError>, ()> {\n        return Ok(Err(\n            PayError::Code(8),\n        ));\n    };\n    Ok(Ok(amount))\n}";
    assert!(
        error_in_deferred_body(nested_ok, 3),
        "Ok(Err(..)) payload in a closure"
    );
}

#[test]
fn an_error_built_in_the_owner_or_a_nested_fn_keeps_the_existing_reading() {
    let direct = "pub fn pay(amount: u32) -> Result<u32, PayError> {\n    if amount > 1000 {\n        return Err(\n            PayError::Code(8),\n        );\n    }\n    Ok(amount)\n}";
    assert!(
        !error_in_deferred_body(direct, 3),
        "split payload in the owner"
    );
    assert!(
        !error_in_deferred_body(direct, 2),
        "the owner's own return line"
    );

    // Plain blocks, match arms and loop bodies still return from the owner.
    let blocks = "pub fn pay(amount: u32) -> Result<u32, PayError> {\n    match amount {\n        0 => {\n            return Err(PayError::Code(8));\n        }\n        _ => {}\n    }\n    loop {\n        return Err(PayError::Other);\n    }\n}";
    assert!(!error_in_deferred_body(blocks, 3));
    assert!(!error_in_deferred_body(blocks, 8));

    // `.map_err(|_| ..)?` builds no `Err(` and starts in the owner: the
    // line is anchored at its start, so `?` keeps the owner reading.
    let adaptor = "pub fn pay(amount: u32) -> Result<u32, PayError> {\n    let v = check(amount)\n        .map_err(|_| PayError::Declined)?;\n    Ok(v)\n}";
    assert!(!error_in_deferred_body(adaptor, 2));
    // The diff probe on that line carries only the changed variant, which
    // sits in the adaptor closure: a closure passed to a call keeps the
    // existing reading.
    assert!(!deferred_body::error_built_in_closure_or_async_block(
        &probe(ProbeFamily::ErrorPath, "PayError::Declined", 3),
        Some(&function(adaptor)),
    ));
    let spawned = "pub fn pay(amount: u32) -> Result<u32, PayError> {\n    run(async {\n        Err::<u32, PayError>(PayError::Code(8))\n    });\n    Ok(amount)\n}";
    assert!(!error_in_deferred_body(spawned, 2));

    // A nested `fn` is its own item, read by other rules.
    let nested_fn = "pub fn pay(amount: u32) -> Result<u32, PayError> {\n    fn inner() -> Result<u32, PayError> {\n        return Err(\n            PayError::Code(8),\n        );\n    }\n    Ok(amount)\n}";
    assert!(!error_in_deferred_body(nested_fn, 3));

    // No owner, or an unparsable owner body, answers false.
    assert!(!deferred_body::error_built_in_closure_or_async_block(
        &probe(ProbeFamily::ErrorPath, "PayError::Code(8),", 4),
        None,
    ));
    assert!(!error_in_deferred_body(
        "pub fn pay( -> {\n    let _f = || {\n        Err(PayError::Code(8))\n    };\n}",
        2
    ));
}

/// The production sink: a closure-built error propagates to no owner exit,
/// so the error-path probe has no direct sink and propagation reads unknown,
/// while the same payload in the owner keeps its complete witness.
#[test]
fn closure_error_path_has_no_owner_sink_and_unknown_propagation() {
    let read = |body: &str, line: usize| {
        let owner = ok_or_owner(body);
        let expression = body.lines().nth(line - 1).unwrap_or_default().trim();
        let probe = probe(ProbeFamily::ErrorPath, expression, line);
        let sinks = local_flow_sinks(&probe, Some(&owner));
        let witness = super::super::propagation_witness::current_path_witness(&probe, &sinks);
        let evidence = propagation_evidence_with_witness(&probe, &sinks, witness.as_ref());
        (sinks, evidence)
    };
    let (sinks, evidence) = read(UNCALLED_CLOSURE_ERR, 4);
    assert_eq!(sinks.len(), 1, "{sinks:?}");
    assert_eq!(sinks[0].kind, FlowSinkKind::Unknown, "{sinks:?}");
    assert!(
        sinks[0].text.contains("closure or async block"),
        "{sinks:?}"
    );
    assert_eq!(evidence.state, StageState::Unknown, "{}", evidence.summary);

    let direct = "pub fn pay(amount: u32) -> Result<u32, PayError> {\n    if amount > 1000 {\n        return Err(\n            PayError::Code(8),\n        );\n    }\n    Ok(amount)\n}";
    let (sinks, _) = read(direct, 4);
    assert_eq!(sinks.len(), 1, "{sinks:?}");
    assert_eq!(sinks[0].kind, FlowSinkKind::ErrorVariant, "{sinks:?}");
}
