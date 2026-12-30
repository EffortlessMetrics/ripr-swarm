//! #22501. A braced guard and its inline spelling can be the same exit.
//! Pin the current predicate and its evidence through the public command.

use super::added_guard::{inspect, inspect_after};
use serde_json::Value;

const INLINE: &str = "  if (v > 10) return 1;";
const BRACED: &str = "  if (v > 11) {\n    return 1;\n  }";

fn predicate(old: &str, new: &str, tail: &str, test: &str) -> Result<Value, String> {
    let rows = inspect(old, new, tail, test)?;
    let [finding] = rows.as_slice() else {
        return Err(format!("one comparison expected, got {rows:?}"));
    };
    assert_eq!(finding["source_currentness"], "candidate_current");
    assert_eq!(finding["probe"]["family"], "predicate");
    assert_eq!(finding["probe"]["line"], 2);
    assert_eq!(
        finding["probe"]["expression"],
        new.lines().next().unwrap_or_default()
    );
    let text = finding.to_string();
    for misleading in ["new guarded return", "added guard", "enters the guard"] {
        assert!(!text.contains(misleading), "{text}");
    }
    Ok(finding.clone())
}

fn no_credit(f: &Value) {
    assert_ne!(f["classification"], "exposed", "{f}");
    assert_ne!(f["ripr"]["discriminate"]["state"], "yes", "{f}");
}

fn no_packet(f: &Value) {
    assert!(f["typescript_repair_packet"].is_null(), "{f}");
    assert_eq!(f["preview_actionability"]["repair_packet_ready"], false);
    assert_eq!(f["missing_discriminators"], serde_json::json!([]));
}

#[test]
fn the_same_return_is_not_an_independent_edit() -> Result<(), String> {
    let above = "expect(f(12)).toBe(1);";
    let f = predicate(INLINE, BRACED, "0", above)?;
    no_credit(&f);
    assert_eq!(f["missing_discriminators"][0]["value"], "v == 11");
    assert_eq!(
        f["typescript_repair_packet"]["assertion_shape"],
        "expect(f(11)).toBe(expected)"
    );

    let flip = "  if (v >= 11) return 1;";
    no_credit(&predicate(flip, BRACED, "0", above)?);
    for test in [above, "expect(f(11)).toBe(0);"] {
        let equivalent = predicate("  if (11 < v) return 1;", BRACED, "0", test)?;
        no_credit(&equivalent);
        no_packet(&equivalent);
    }
    Ok(())
}

#[test]
fn joining_the_guard_does_not_leave_a_deleted_predicate() -> Result<(), String> {
    let block = "  if (v > 10) {\n    return 1;\n  }";
    let inline = "  if (v > 11) return 1;";
    let f = predicate(block, inline, "0", "expect(f(10)).toBe(0);")?;
    no_credit(&f);
    assert_ne!(f["missing_discriminators"][0]["value"], "v == 10");
    let f = predicate(block, inline, "0", "expect(f(11)).toBe(0);")?;
    assert_eq!(f["classification"], "exposed", "{f}");
    no_packet(&f);
    Ok(())
}

#[test]
fn an_assertion_must_distinguish_the_actual_two_guards() -> Result<(), String> {
    let first = "expect(f(12)).toBe(1);";
    let split = "expect(f(11)).toBe(0);";
    for old in [INLINE, "  if (v >= 11) return 1;"] {
        for (index, tests) in [
            (1, format!("{first}\n\n{split}")),
            (0, format!("{split}\n\n{first}")),
        ] {
            let f = predicate(old, BRACED, "0", &tests)?;
            assert_eq!(f["classification"], "exposed", "{f}");
            assert_eq!(f["related_tests"][0]["name"], format!("check{index}"));
            assert_eq!(f["related_tests"][0]["oracle_kind"], "exact_value");
            no_packet(&f);
        }
        let wrong = predicate(old, BRACED, "0", "expect(f(11)).toBe(8);")?;
        no_credit(&wrong);
        no_packet(&wrong);
    }
    let same = predicate(INLINE, BRACED, "1", "expect(f(11)).toBe(1);")?;
    no_credit(&same);
    no_packet(&same);
    Ok(())
}

#[test]
fn an_inclusive_edit_uses_the_old_limit_when_it_separates() -> Result<(), String> {
    let old = "  if (v >= 10) return 1;";
    let new = "  if (v >= 11) {\n    return 1;\n  }";
    let f = predicate(old, new, "0", "expect(f(11)).toBe(1);")?;
    no_credit(&f);
    assert_ne!(f["missing_discriminators"][0]["value"], "v == 11");
    let f = predicate(old, new, "0", "expect(f(10)).toBe(0);")?;
    assert_eq!(f["classification"], "exposed", "{f}");
    no_packet(&f);
    Ok(())
}

#[test]
fn a_changed_arm_keeps_its_own_observation() -> Result<(), String> {
    for header in ["v > 10", "v > 11"] {
        let block = format!("  if ({header}) {{\n    return 4;\n  }}");
        let rows = inspect(INLINE, &block, "0", "expect(f(12)).toBe(4);")?;
        assert!(
            rows.iter().any(|f| {
                f["probe"]["family"] == "return_value"
                    && f["probe"]["line"] == 3
                    && f["classification"] == "exposed"
            }),
            "{rows:?}"
        );
    }
    Ok(())
}

#[test]
fn an_edited_arm_keeps_an_already_visible_predicate() -> Result<(), String> {
    let prefix = "  \u{feff}/* a */ /* b */ ";
    let inline = |n, arm| format!("{prefix}if (v > {n}) return {arm};");
    let block = |n, arm| format!("{prefix}if (v > {n}) {{\n    return {arm};\n  }}");
    for (old, new) in [(inline(10, 1), block(11, 2)), (block(10, 1), inline(11, 2))] {
        let rows = inspect(&old, &new, "0", "expect(f(12)).toBe(2);")?;
        assert!(rows.iter().any(|f| {
            f["source_currentness"] == "candidate_current"
                && f["probe"]["family"] == "predicate"
                && f["probe"]["line"] == 2
        }));
        assert!(rows.iter().any(|f| {
            f["probe"]["family"] == "return_value" && f["classification"] == "exposed"
        }));
    }
    Ok(())
}

#[test]
fn recognizing_the_same_exit_does_not_require_a_computable_input() -> Result<(), String> {
    let above = "expect(f(12)).toBe(1);";
    for (old, new, tail) in [
        ("  if (v > 5 + 5) return 1;", BRACED, "0"),
        (INLINE, "  if (v > 5 + 6) {\n    return 1;\n  }", "0"),
        ("  if (v > 10.) return 1;", BRACED, "0"),
        (INLINE, BRACED, "Math.abs(v)"),
    ] {
        for (from, to) in [(old, new), (new, old)] {
            let f = predicate(from, to, tail, above)?;
            no_credit(&f);
            no_packet(&f);
        }
    }
    for limit in ["1e309", "9007199254740993"] {
        let block = BRACED.replace("11", limit);
        let f = predicate(INLINE, &block, "0", "expect(f(10)).toBe(0);")?;
        no_credit(&f);
        no_packet(&f);
    }
    for prefix in ["\n  if (v >= 0) return 1;", "\n  v += 1;"] {
        let rows = inspect_after(prefix, INLINE, BRACED, "0", "expect(f(11)).toBe(1);")?;
        let [f] = rows.as_slice() else {
            return Err(format!(
                "one comparison after prefix expected, got {rows:?}"
            ));
        };
        assert_eq!(f["probe"]["family"], "predicate");
        no_credit(f);
        no_packet(f);
    }
    Ok(())
}

#[test]
fn comments_on_the_braces_preserve_the_pair() -> Result<(), String> {
    for block in [
        BRACED.replace('{', "{ // limit"),
        format!("{BRACED} // limit"),
    ] {
        no_credit(&predicate(INLINE, &block, "0", "expect(f(12)).toBe(1);")?);
        let changed = predicate(INLINE, &block, "0", "expect(f(11)).toBe(0);")?;
        assert_eq!(changed["classification"], "exposed", "{changed}");
        no_packet(&changed);
    }
    Ok(())
}

#[test]
fn a_known_call_can_separate_constant_expressions_without_repair_advice() -> Result<(), String> {
    let old = "  if (v > 5 + 5) return 1;";
    let new = "  if (v > 5 + 6) {\n    return 1;\n  }";
    for (from, to) in [(old, BRACED), (INLINE, new), (old, new)] {
        let f = predicate(from, to, "0", "expect(f(11)).toBe(0);")?;
        assert_eq!(f["classification"], "exposed", "{f}");
        no_packet(&f);
    }
    let old = INLINE.replace("return 1;", "return 1 as const;");
    let new = BRACED.replace("return 1;", "return 1 as const;");
    let f = predicate(&old, &new, "0", "expect(f(11)).toBe(0);")?;
    assert_eq!(f["classification"], "exposed", "{f}");
    no_packet(&f);
    let indirect = "  if (v > Math.floor(10)) return 1;";
    let f = predicate(indirect, BRACED, "0", "expect(f(11)).toBe(0);")?;
    no_credit(&f);
    no_packet(&f);
    Ok(())
}

#[test]
fn comments_and_large_literals_do_not_make_an_unchanged_exit_an_edit() -> Result<(), String> {
    let below = "expect(f(10)).toBe(0);";
    let block = "  if (v > 10) {\n    /* kept */ return 1;\n  }";
    let inline = "  if (v > 11) return 1;";
    no_credit(&predicate(block, inline, "0", below)?);
    let f = predicate(block, inline, "0", "expect(f(11)).toBe(0);")?;
    assert_eq!(f["classification"], "exposed", "{f}");
    no_packet(&f);
    let old = INLINE.replace("return 1;", "return 9007199254740992;");
    let new = BRACED.replace("return 1;", "return 9007199254740992;");
    let old_block = new.replace("v > 11", "v > 10");
    let new_inline = old.replace("v > 10", "v > 11");
    for (a, b, test) in [
        (&old, &new, "expect(f(12)).toBe(9007199254740992);"),
        (&old_block, &new_inline, below),
    ] {
        let f = predicate(a, b, "0", test)?;
        no_credit(&f);
        no_packet(&f);
    }
    Ok(())
}

#[test]
fn a_leading_comment_keeps_the_current_guard_visible() -> Result<(), String> {
    for (old, new) in [
        (INLINE, "  /* limit */ if (v > 11) {\n    return 1;\n  }"),
        (
            "  /* limit */ if (v > 10) {\n    /* same */ return 1;\n  }",
            "  /* limit */ if (v > 11) return 1;",
        ),
    ] {
        no_credit(&predicate(old, new, "0", "expect(f(12)).toBe(1);")?);
        let changed = predicate(old, new, "0", "expect(f(11)).toBe(0);")?;
        assert_eq!(changed["classification"], "exposed", "{changed}");
        no_packet(&changed);
    }
    Ok(())
}

#[test]
fn consecutive_block_comments_do_not_restore_credit_for_the_same_exit() -> Result<(), String> {
    for (previous, current) in [
        ("", "/* a */ /* b */ "),
        ("/* a *//* b */", ""),
        ("/* a */ /* b */ ", "/**/ /* b *//* c */"),
        ("/* a */", "\u{feff}/* a */ /* b */ "),
        ("\u{feff}/* a */\u{feff}/* b */", "/**/ /* b */\u{feff}"),
    ] {
        let old_inline = format!("  {previous}if (v > 10) return 1;");
        let new_block = format!("  {current}if (v > 11) {{\n    return 1;\n  }}");
        let above = predicate(&old_inline, &new_block, "0", "expect(f(12)).toBe(1);")?;
        no_credit(&above);
        assert_eq!(above["missing_discriminators"][0]["value"], "v == 11");
        assert_eq!(
            above["typescript_repair_packet"]["assertion_shape"],
            "expect(f(11)).toBe(expected)"
        );
        let old_block = format!("  {previous}if (v > 10) {{\n    return 1;\n  }}");
        let new_inline = format!("  {current}if (v > 11) return 1;");
        let below = predicate(&old_block, &new_inline, "0", "expect(f(10)).toBe(0);")?;
        no_credit(&below);
        no_packet(&below);
        for (old, new) in [(&old_inline, &new_block), (&old_block, &new_inline)] {
            let split = predicate(old, new, "0", "expect(f(11)).toBe(0);")?;
            assert_eq!(split["classification"], "exposed", "{split}");
            no_packet(&split);
        }
    }
    Ok(())
}

/// #22886: the line reads as the same code without the comment, and shows the
/// text as it is written. New indentation changes the reading as little.
#[test]
fn a_comment_in_front_of_a_changed_line_leaves_its_reading_alone() -> Result<(), String> {
    for (old, new, tail) in [
        (INLINE, "if (v > 11) return 1;", "0"),
        ("  return v + 2;", "return v + 1;", ""),
        ("  const k = v > 10;", "const k = v > 12;", "k ? 1 : 0"),
        ("  return v > 10 ? 1 : 0;", "return v > 11 ? 1 : 0;", ""),
        (
            "  if (v > 10) throw new Error('a');",
            "if (v > 11) throw new Error('a');",
            "0",
        ),
    ] {
        for assertions in ["expect(f(50)).toBe(1);", "expect(f(11)).toBe(0);"] {
            let uncommented = format!("  {new}");
            let bare = inspect(old, &uncommented, tail, assertions)?;
            for comment in ["/* limit */ ", "/* a *//* b */ ", "\u{feff}/* a */", "    "] {
                let line = format!("  {comment}{new}");
                let rows = inspect(old, &line, tail, assertions)?;
                assert_eq!(rows.len(), bare.len(), "{line}");
                for (row, bare) in rows.iter().zip(&bare) {
                    // Another expression is a part of the line (`throw ..`).
                    let shown = &bare["probe"]["expression"];
                    let expected = if *shown == uncommented {
                        &Value::from(line.as_str())
                    } else {
                        shown
                    };
                    assert_eq!(&row["probe"]["expression"], expected, "{line}");
                    assert_eq!(row["probe"]["family"], bare["probe"]["family"], "{line}");
                    assert_eq!(row["classification"], bare["classification"], "{line}");
                    assert_eq!(
                        row["missing_discriminators"], bare["missing_discriminators"],
                        "{line}"
                    );
                }
            }
        }
    }
    Ok(())
}
