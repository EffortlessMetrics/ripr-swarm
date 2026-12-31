//! #15306: a changed literal return of one arm of a literal-return lookup.

use super::*;

fn owner(source: &str) -> TypeScriptOwner {
    TypeScriptOwner {
        name: "dir".to_string(),
        file: PathBuf::from("src/dir.ts"),
        start_line: 10,
        end_line: 10 + source.lines().count(),
        source_text: Some(source.to_string()),
        ..test_owner("dir", "src/dir.ts")
    }
}

const SWITCH: &str = "export function dir(n: number): string {\n  switch (n) {\n    case 1:\n      return 'uno';\n    case 2:\n      return 'two';\n    default:\n      return 'other';\n  }\n}\n";

#[test]
fn a_switch_arm_literal_return_is_located_with_its_old_value() {
    let change = literal_arm_return(
        &owner(SWITCH),
        13,
        "      return 'uno';",
        Some("      return 'one';"),
    );
    assert_eq!(
        change,
        Some(LiteralArmReturn {
            old_value: ArmConstant::Text("one".to_string()),
            old_text: "'one'".to_string(),
            new_value: ArmConstant::Text("uno".to_string()),
            new_value_shared: false,
            sole_literal: true,
            line: 13,
            line_text: "      return 'uno';".to_string(),
        })
    );
}

/// Another return that repeats the old literal, computes its value or is
/// unreadable, and an arm that now returns `undefined`, leave the arm located
/// but not the only source of its literal.
#[test]
fn an_arm_beside_a_shared_or_computed_return_is_located_as_not_sole() {
    let located = |source: &str, new: &str| {
        literal_arm_return(
            &owner(source),
            13,
            &format!("      return {new};"),
            Some("      return 'one';"),
        )
        .map(|change| (change.sole_literal, change.new_value_shared))
    };
    assert_eq!(located(SWITCH, "'uno'"), Some((true, false)));
    for other in ["'one'", "String(n)", "5n"] {
        assert_eq!(
            located(&SWITCH.replace("'other'", other), "'uno'"),
            Some((false, false)),
            "{other}"
        );
    }
    assert_eq!(
        located(&SWITCH.replace("'uno'", "undefined"), "undefined"),
        Some((false, false))
    );
}

#[test]
fn a_single_return_owner_and_a_line_mismatch_are_refused() {
    let single = "export function dir(n: number): string {\n  return 'uno';\n}\n";
    assert_eq!(
        literal_arm_return(
            &owner(single),
            11,
            "  return 'uno';",
            Some("  return 'one';")
        ),
        None
    );
    // The changed line must be the return the parse finds there.
    assert_eq!(
        literal_arm_return(
            &owner(SWITCH),
            12,
            "      return 'uno';",
            Some("      return 'one';")
        ),
        None
    );
}

#[test]
fn nested_function_returns_are_not_the_owners_and_semicolons_are_optional() {
    let source = "export const dir = (n: number) => {\n  const f = () => compute(n)\n  if (n > 0) return 'pos'\n  if (n < 0) return 'neg'\n  return 'zero'\n}\n";
    let change = literal_arm_return(
        &owner(source),
        13,
        "  if (n < 0) return 'neg'",
        Some("  if (n < 0) return 'negative'"),
    );
    // `if (...) return` on one line is not a plain return line.
    assert_eq!(change, None);
    let change = literal_arm_return(&owner(source), 14, "  return 'zero'", Some("  return 'z'"));
    assert_eq!(
        change.map(|change| change.old_value),
        Some(ArmConstant::Text("z".to_string()))
    );
}

#[test]
fn a_generator_or_concise_arrow_owner_is_refused() {
    let generator =
        "export function* dir(n: number) {\n  if (n) {\n    return 1;\n  }\n  return 2;\n}\n";
    assert_eq!(
        literal_arm_return(
            &owner(generator),
            12,
            "    return 1;",
            Some("    return 3;")
        ),
        None
    );
    let concise = "export const dir = (n: number) => n ? 1 : 2;\n";
    assert_eq!(
        literal_arm_return(&owner(concise), 10, "return 3;", Some("return 1;")),
        None
    );
}

#[test]
fn a_source_that_starts_after_the_owner_line_or_binds_undefined_is_refused() {
    // An owner span that disagrees with its recorded text (one line longer)
    // would offset into another line: the changed text is not there.
    let mut shifted = owner(SWITCH);
    shifted.end_line += 1;
    assert_eq!(
        literal_arm_return(
            &shifted,
            13,
            "      return 'uno';",
            Some("      return 'one';")
        ),
        None
    );
    // A parameter named `undefined` makes `return undefined` its value.
    let bound = "export function dir(n: number, undefined: number): unknown {\n  if (n === 1) {\n    return undefined;\n  }\n  return 2;\n}\n";
    assert_eq!(
        literal_arm_return(
            &owner(bound),
            12,
            "    return undefined;",
            Some("    return 1;")
        ),
        None
    );
}

#[test]
fn an_undefined_return_is_refused_only_with_a_proven_binding() {
    // A module-level binding and a comment between `const` and the name both
    // shadow the global; the recorded source cannot prove which one a
    // `return undefined` reads, so the rule declines instead of treating the
    // identifier as a scalar.
    for source in [
        "const undefined = 1;\nexport function dir(n: number): unknown {\n  if (n === 1) {\n    return undefined;\n  }\n  return 2;\n}\n",
        "const /* shadow */ undefined = 1;\nexport function dir(n: number): unknown {\n  if (n === 1) {\n    return undefined;\n  }\n  return 2;\n}\n",
    ] {
        assert_eq!(
            literal_arm_return(
                &owner(source),
                13,
                "    return undefined;",
                Some("    return 1;")
            ),
            None
        );
    }
    // Without a binding the `undefined` return is an unreadable other arm,
    // not a reason to disable the rule: the changed arm is still located.
    let global = "export function dir(n: number): unknown {\n  if (n === 1) {\n    return 7;\n  }\n  return undefined;\n}\n";
    assert!(
        literal_arm_return(&owner(global), 12, "    return 7;", Some("    return 5;")).is_some()
    );
    // A parameter named `undefined` shadows the global for a return at the
    // owner's level, so the changed arm's literal is not provably the only
    // source of its value.
    let parameter = "export function dir(n: number, undefined: number): unknown {\n  if (n === 1) {\n    return 7;\n  }\n  return undefined;\n}\n";
    assert_eq!(
        literal_arm_return(
            &owner(parameter),
            12,
            "    return 7;",
            Some("    return 5;")
        ),
        None
    );
    // A catch parameter named `undefined` binds inside the catch block, so a
    // `return undefined` there reads it rather than the global.
    let caught = "export function dir(n: number): unknown {\n  try {\n    if (n === 1) {\n      return 7;\n    }\n  } catch (undefined) {\n    return undefined;\n  }\n  return 2;\n}\n";
    assert_eq!(
        literal_arm_return(
            &owner(caught),
            13,
            "      return 7;",
            Some("      return 5;")
        )
        .map(|change| change.sole_literal),
        Some(false)
    );
    // The catch binding is scoped to its clause: a `return undefined` after
    // the catch reads the global, so the changed arm is still located.
    assert!(
        literal_arm_return(
            &owner(CAUGHT_THEN_ARMS),
            17,
            "    return 'uno';",
            Some("    return 'one';")
        )
        .is_some(),
        "a return after the catch must not inherit its `undefined` binding"
    );
    // A bare `return;` inside the matching catch reads no identifier, so it
    // stays the global-undefined fallback rather than an unreadable arm.
    let bare = CAUGHT_THEN_ARMS.replace("void undefined;", "return;");
    assert!(
        literal_arm_return(
            &owner(&bare),
            17,
            "    return 'uno';",
            Some("    return 'one';")
        )
        .is_some(),
        "a bare return inside the catch is not a read of the caught binding"
    );
    // The explicit identifier inside that same catch reads the caught value.
    let explicit = CAUGHT_THEN_ARMS.replace("void undefined;", "return undefined;");
    assert_eq!(
        literal_arm_return(
            &owner(&explicit),
            17,
            "    return 'uno';",
            Some("    return 'one';")
        )
        .map(|change| change.sole_literal),
        Some(false)
    );
    // Numeric control: the same shape with numbers still locates the arm.
    let numeric = "export function dir(n: number): number {\n  if (n === 1) {\n    return 7;\n  }\n  return 2;\n}\n";
    assert!(
        literal_arm_return(&owner(numeric), 12, "    return 7;", Some("    return 5;")).is_some()
    );
}

#[test]
fn a_bigint_return_is_not_a_readable_scalar() {
    // `5n` and `5` are different values: an arm returning `5n` is an
    // unreadable return, so the changed `5` may not be alone.
    let source = "export function dir(n: number): unknown {\n  if (n === 1) {\n    return 7;\n  }\n  return 5n;\n}\n";
    assert_eq!(
        literal_arm_return(&owner(source), 12, "    return 7;", Some("    return 5;"))
            .map(|change| change.sole_literal),
        Some(false)
    );
    assert_eq!(
        literal_arm_return(
            &owner(&SWITCH.replace("'uno'", "1n")),
            13,
            "      return 1n;",
            Some("      return 'one';")
        ),
        None
    );
}

#[test]
fn an_arrow_owner_whose_text_starts_on_a_later_line_locates_the_return() {
    // `export const dir =` is line 10; the arrow's own text starts on line 11,
    // so the changed line must be offset from the text's origin, not from the
    // declaration's first line.
    let source = "(n: number): string => {\n  switch (n) {\n    case 1:\n      return 'uno';\n    case 2:\n      return 'two';\n    default:\n      return 'other';\n  }\n}";
    let mut owner = owner(source);
    owner.start_line = 10;
    owner.end_line = 20;
    let change = literal_arm_return(
        &owner,
        14,
        "      return 'uno';",
        Some("      return 'one';"),
    );
    assert!(
        change.is_some(),
        "the return on the arrow text's fourth line must be located"
    );
}

#[test]
fn a_class_method_owner_parses_inside_a_class_wrapper() {
    let method = "dir(n: number): number {\n    if (n === 1) {\n      return 10;\n    }\n    return 20;\n  }\n";
    let change = literal_arm_return(
        &owner(method),
        12,
        "      return 10;",
        Some("      return 11;"),
    );
    assert_eq!(
        change.map(|change| change.old_value),
        Some(ArmConstant::Number(11.0))
    );
}

/// An owner with an early exit and a computed result.
const MEAN: &str = "export function dir(xs: number[]): any {\n  const n = xs.length;\n  if (n === 0) {\n    return 0;\n  }\n  let total = 0;\n  for (const x of xs) {\n    total += x;\n  }\n  return n > 2 ? [total, n] : total / n;\n}\n";
const DIR: &str = "export function dir(n: number): string {\n  switch (n) {\n    case 1:\n      return 'one';\n    case 2:\n      return 'two';\n    default:\n      return 'other';\n  }\n}\n";

/// A catch that binds `undefined`, then two literal arms and a global
/// `return undefined;` fallback after the catch (#15306 residual).
const CAUGHT_THEN_ARMS: &str = "export function dir(n: number): string | undefined {\n  try {\n    if (n === 0) throw 'caught';\n  } catch (undefined) {\n    void undefined;\n  }\n  if (n === 1) {\n    return 'uno';\n  }\n  if (n === 2) {\n    return 'two';\n  }\n  return undefined;\n}\n";

/// Runs the TypeScript adapter on one changed line of `src/dir.ts` with one
/// test file, returning the finding on that line.
fn finding_at(
    label: &str,
    source: &str,
    line: usize,
    removed: &str,
    added: &str,
    test: &str,
) -> Result<Finding, String> {
    finding_beside(label, source, line, (removed, added), test, &[])
}

/// [`finding_at`] in a package that also holds `others`.
fn finding_beside(
    label: &str,
    source: &str,
    line: usize,
    (removed, added): (&str, &str),
    test: &str,
    others: &[(&str, &str)],
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    let changed_source = source.replacen(removed.trim(), added.trim(), 1);
    ts_write_file(&root.join("src/dir.ts"), &changed_source)?;
    ts_write_file(&root.join("tests/dir.test.ts"), test)?;
    for (path, text) in others {
        ts_write_file(&root.join(path), text)?;
    }
    let changed = ChangedFile {
        path: PathBuf::from("src/dir.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: added.to_string(),
            new_side_line: line,
        }],
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line,
            text: removed.to_string(),
            new_side_line: line,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed],
    );
    let _ = std::fs::remove_dir_all(&root);
    result?
        .findings
        .into_iter()
        .find(|finding| finding.probe.location.line == line)
        .ok_or_else(|| format!("{label}: expected a finding on the changed line"))
}

/// A suite whose title is template text, which the entered-guard reading of
/// the tested calls does not see past, so these tests reach the arm rule.
fn vitest(body: &str) -> String {
    vitest_titled("`dir`", body)
}

fn vitest_titled(title: &str, body: &str) -> String {
    format!(
        "import {{ describe, it, expect }} from 'vitest';\nimport {{ dir }} from '../src/dir';\n\ndescribe({title}, () => {{\n  it('maps', () => {{\n{body}  }});\n}});\n"
    )
}

/// #17885: a suite titled with the owner's name does not hide the tested
/// calls. `dir(2)` never enters `case 1`, so that arm's line never runs, also
/// where the arm rule cannot apply because another arm returns the old value.
#[test]
fn a_suite_titled_with_the_owner_shows_the_arm_is_never_entered() -> Result<(), String> {
    for (label, source) in [
        ("arm-titled", DIR.to_string()),
        (
            "arm-titled-duplicate",
            DIR.replace("return 'other';", "return 'one';"),
        ),
    ] {
        for (input, expected, class) in [
            (2, "two", ExposureClass::ReachableUnrevealed),
            (1, "uno", ExposureClass::Exposed),
        ] {
            let finding = finding_at(
                label,
                &source,
                4,
                "      return 'one';",
                "      return 'uno';",
                &vitest_titled(
                    "'dir'",
                    &format!("    expect(dir({input})).toBe('{expected}');\n"),
                ),
            )?;
            assert_eq!(
                finding.class, class,
                "{label} {input}: {:?}",
                finding.missing
            );
        }
    }
    Ok(())
}

/// geolib `getCompassDirection`: the only exact assertion expects another
/// arm's result, so changing the `case 1` arm passes the suite.
#[test]
fn an_arm_no_assertion_expects_is_not_exposed_and_names_the_arm() -> Result<(), String> {
    for (label, line, removed, added) in [
        ("arm-case", 4, "      return 'one';", "      return 'uno';"),
        (
            "arm-default",
            8,
            "      return 'other';",
            "      return 'o';",
        ),
    ] {
        let finding = finding_at(
            label,
            DIR,
            line,
            removed,
            added,
            &vitest("    expect(dir(2)).toBe('two');\n"),
        )?;
        assert_eq!(finding.class, ExposureClass::InfectionUnknown, "{label}");
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("expect other arms' results (`'two'`)")),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// A global `return undefined;` fallback is an unreadable other arm, not a
/// reason to disable the rule: the changed arm is still withheld.
#[test]
fn a_global_undefined_fallback_keeps_the_arm_withheld() -> Result<(), String> {
    let source = "export function dir(n: number): string | undefined {\n  switch (n) {\n    case 1:\n      return 'one';\n    case 2:\n      return 'two';\n    default:\n      return 'other';\n  }\n  return undefined;\n}\n";
    let finding = finding_at(
        "arm-undefined-fallback",
        source,
        4,
        "      return 'one';",
        "      return 'uno';",
        &vitest("    expect(dir(2)).toBe('two');\n"),
    )?;
    assert_eq!(finding.class, ExposureClass::InfectionUnknown);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("expect other arms' results (`'two'`)")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// The discriminating positive: the assertion that expects the arm's old
/// result keeps `exposed`, written with either quote.
#[test]
fn an_assertion_expecting_the_arms_old_result_keeps_exposed() -> Result<(), String> {
    for (label, body) in [
        ("arm-pinned", "    expect(dir(1)).toBe('one');\n"),
        (
            "arm-pinned-double",
            "    expect(dir(2)).toBe('two');\n    expect(dir(1)).toEqual(\"one\");\n",
        ),
        // A derived local still names the old value: kept, never ruled out.
        (
            "arm-pinned-local",
            "    const label = dir(1);\n    expect(label).toBe('one');\n",
        ),
        // The old result inside a wrapping object or array is still pinned.
        (
            "arm-pinned-object",
            "    expect(dir(2)).toBe('two');\n    expect({ d: dir(1) }).toEqual({ d: 'one' });\n",
        ),
        (
            "arm-pinned-array",
            "    expect(dir(2)).toBe('two');\n    expect([dir(1), dir(2)]).toEqual(['one', 'two']);\n",
        ),
    ] {
        let finding = finding_at(
            label,
            DIR,
            4,
            "      return 'one';",
            "      return 'uno';",
            &vitest(body),
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// An exact assertion on the selected arm that expects its new result also
/// tells the versions apart (#12991 `switch_literal_return_controls`): the
/// base returns the old literal there. An assertion expecting an unchanged
/// arm's distinct result still removes the credit.
#[test]
fn an_assertion_expecting_the_arms_new_result_keeps_exposed() -> Result<(), String> {
    for (label, body) in [
        ("arm-new-direct", "    expect(dir(1)).toBe('uno');\n"),
        (
            "arm-new-with-other",
            "    expect(dir(2)).toBe('two');\n    expect(dir(1)).toEqual(\"uno\");\n",
        ),
        (
            "arm-new-object",
            "    expect(dir(2)).toBe('two');\n    expect({ d: dir(1) }).toEqual({ d: 'uno' });\n",
        ),
    ] {
        let finding = finding_at(
            label,
            DIR,
            4,
            "      return 'one';",
            "      return 'uno';",
            &vitest(body),
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    let finding = finding_at(
        "arm-new-absent",
        DIR,
        4,
        "      return 'one';",
        "      return 'uno';",
        &vitest("    expect(dir(2)).toBe('two');\n    expect(dir(3)).toBe('other');\n"),
    )?;
    assert_eq!(finding.class, ExposureClass::InfectionUnknown);
    Ok(())
}

/// The arm rule left the finding alone. A rule that reads which calls enter
/// the arm (#21282) may still withdraw the credit of a test that never does.
fn assert_arm_rule_left(label: &str, finding: &Finding) {
    assert!(
        matches!(
            finding.class,
            ExposureClass::Exposed | ExposureClass::WeaklyExposed
        ),
        "{label}: {:?} {:?}",
        finding.class,
        finding.missing
    );
    assert!(
        !finding
            .missing
            .iter()
            .any(|line| line.contains("expect other arms' results")),
        "{label}: {:?}",
        finding.missing
    );
}

/// An exit no assertion can return through earns no credit. Where a test may
/// still see the edit, the arm rule is silent; another rule that reads the
/// tested inputs may decide the class.
fn assert_exit_credit(label: &str, finding: &Finding, seen: bool) {
    let arm_rule = finding
        .missing
        .iter()
        .any(|line| line.contains("expect other arms' results"));
    let as_expected = if seen {
        !arm_rule
    } else {
        finding.class != ExposureClass::Exposed
    };
    assert!(
        as_expected,
        "{label}: {:?} {:?}",
        finding.class, finding.missing
    );
}

/// The paired truth table when the new literal is shared: `gold` stays 7
/// while `silver` moves 5 -> 7. `silver` expecting 5 passes on the base
/// only and `silver` expecting 7 on the candidate only, so both keep
/// `exposed`; `gold` expecting 7 passes on both, so its credit is removed
/// because the call provably leaves the changed arm closed. A selector the
/// reader cannot evaluate keeps the verdict.
#[test]
fn a_shared_new_result_is_credited_only_on_the_selected_arm() -> Result<(), String> {
    const PRICE: &str = "export function dir(kind: string): number {\n  switch (kind) {\n    case 'gold':\n      return 7;\n    case 'silver':\n      return 5;\n    default:\n      return 0;\n  }\n}\n";
    let run = |label: &str, body: &str| {
        finding_at(
            label,
            PRICE,
            6,
            "      return 5;",
            "      return 7;",
            &vitest(body),
        )
    };
    for (label, body) in [
        ("shared-silver-old", "    expect(dir('silver')).toBe(5);\n"),
        ("shared-silver-new", "    expect(dir('silver')).toBe(7);\n"),
        (
            "shared-silver-local",
            "    const result = dir('silver');\n    expect(result).toBe(7);\n",
        ),
        ("shared-computed", "    expect(dir(pick())).toBe(7);\n"),
        ("shared-spread", "    expect(dir(...['gold'])).toBe(7);\n"),
        (
            "shared-double-quote",
            "    expect(dir(\"silver\")).toBe(7);\n",
        ),
        (
            "shared-gold-and-silver",
            "    expect(dir('gold')).toBe(7);\n    expect(dir('silver')).toBe(7);\n",
        ),
    ] {
        let finding = run(label, body)?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    // A comma inside a block or line comment is not an argument slot: the
    // argument list stays unreadable, so the shared-result exclusion does not
    // apply. `gold` never enters the `silver` arm, which another rule may read.
    for (label, body) in [
        (
            "shared-comment-comma",
            "    expect(dir('gold' /* , 'silver' */)).toBe(7);\n",
        ),
        (
            "shared-line-comment-comma",
            "    expect(dir('gold' // , 'silver'\n    )).toBe(7);\n",
        ),
    ] {
        assert_arm_rule_left(label, &run(label, body)?);
    }
    for (label, body) in [
        ("shared-gold", "    expect(dir('gold')).toBe(7);\n"),
        (
            "shared-gold-local",
            "    const result = dir('gold');\n    expect(result).toBe(7);\n",
        ),
        (
            "shared-gold-and-default",
            "    expect(dir('gold')).toBe(7);\n    expect(dir('bronze')).toBe(0);\n",
        ),
    ] {
        let finding = run(label, body)?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{label}: {:?}",
            finding.missing
        );
        // The literal-arm rule itself removed the credit, naming the
        // unchanged arm's result the assertion expects.
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("expect other arms' results (") && line.contains("`7`")),
            "{label}: {:?}",
            finding.missing
        );
    }
    // A comment inside the arguments keeps the verdict.
    let finding = run(
        "shared-comment-arguments",
        "    expect(dir('silver' /* , 'gold' */)).toBe(7);\n",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    // A changed `default` arm reads no selecting condition, so a call to
    // another arm expecting the shared new literal is not this rule's to judge.
    let finding = finding_at(
        "shared-default-arm",
        PRICE,
        8,
        "      return 0;",
        "      return 7;",
        &vitest("    expect(dir('gold')).toBe(7);\n"),
    )?;
    assert_arm_rule_left("shared-default-arm", &finding);
    Ok(())
}

/// A recursive owner can re-enter the changed arm from inside a call that
/// skips it: `dir('gold')` reads `dir('silver')`, so `gold` expecting the
/// shared new result 7 tells the versions apart (1 on the base).
#[test]
fn a_recursive_owner_keeps_a_shared_new_result() -> Result<(), String> {
    const SOURCE: &str = "export function dir(kind: string): number {\n  if (kind === 'gold') {\n    if (dir('silver') === 7) {\n      return 7;\n    }\n    return 1;\n  }\n  if (kind === 'silver') {\n    return 5;\n  }\n  return 0;\n}\n";
    let finding = finding_at(
        "shared-recursive",
        SOURCE,
        9,
        "    return 5;",
        "    return 7;",
        &vitest("    expect(dir('gold')).toBe(7);\n"),
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// A recursive owner can re-enter the changed arm with another input, so a
/// call that leaves the arm closed does not prove the shared new result came
/// from the unchanged arm: the verdict is kept.
#[test]
fn a_reentrant_owner_keeps_the_verdict_for_a_shared_new_result() -> Result<(), String> {
    const REENTRANT: &str = "export function dir(kind: string): number {\n  if (kind === 'again') {\n    dir('silver');\n  }\n  switch (kind) {\n    case 'gold':\n      return 7;\n    case 'silver':\n      return 5;\n    default:\n      return 0;\n  }\n}\n";
    let finding = finding_at(
        "shared-reentrant",
        REENTRANT,
        8,
        "      return 5;",
        "      return 7;",
        &vitest("    expect(dir('gold')).toBe(7);\n"),
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::Exposed,
        "{:?}",
        finding.missing
    );
    Ok(())
}

/// An arrow owner whose arrow starts on the line after `export const dir =`
/// records its source from the arrow, one line after the owner's first
/// line. The changed return has a neighboring return on the next line, so
/// an off-by-one read would land on `return 'two'` and refuse the rule; the
/// rule instead locates the changed return and reads the same as the owner
/// written on one line.
#[test]
fn an_arrow_on_the_next_line_locates_the_changed_return() -> Result<(), String> {
    const BODY: &str = "    if (n === 1)\n      return 'one';\n    return 'two';\n  };\n";
    for (label, source, line) in [
        (
            "arm-arrow-next-line",
            format!("export const dir =\n  (n: number): string => {{\n{BODY}"),
            4,
        ),
        (
            "arm-arrow-same-line",
            format!("export const dir = (n: number): string => {{\n{BODY}"),
            3,
        ),
    ] {
        let finding = finding_at(
            label,
            &source,
            line,
            "      return 'one';",
            "      return 'uno';",
            &vitest("    expect(dir(2)).toBe('two');\n"),
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            finding
                .missing
                .iter()
                .any(|line| line.contains("expect other arms' results (`'two'`)")),
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// Both consumers of the changed line (the return locator and the selector
/// reader) use the arrow text's origin. Neighboring arms return the same
/// candidate text `return 7;` with opposite selector outcomes: `silver`
/// takes the changed arm, `gold` the unchanged one. A selector read skewed
/// onto the neighbor would credit `gold` and withdraw `silver`.
#[test]
fn a_multiline_arrow_reads_the_changed_arms_own_selector() -> Result<(), String> {
    const BODY: &str = "    if (kind === 'silver') {\n      return 5;\n    }\n    if (kind === 'gold') {\n      return 7;\n    }\n    return 0;\n  };\n";
    for (label, head, line) in [
        (
            "selector-next-line",
            "export const dir =\n  (kind: string): number => {\n",
            4,
        ),
        (
            "selector-same-line",
            "export const dir = (kind: string): number => {\n",
            3,
        ),
    ] {
        let source = format!("{head}{BODY}");
        let run = |suffix: &str, body: &str| {
            finding_at(
                &format!("{label}-{suffix}"),
                &source,
                line,
                "      return 5;",
                "      return 7;",
                &vitest(body),
            )
        };
        let gold = run("gold", "    expect(dir('gold')).toBe(7);\n")?;
        assert_eq!(
            gold.class,
            ExposureClass::InfectionUnknown,
            "{label}: {:?}",
            gold.missing
        );
        let silver = run("silver", "    expect(dir('silver')).toBe(7);\n")?;
        assert_eq!(
            silver.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            silver.missing
        );
    }
    Ok(())
}

/// A regex literal or a comment holding commas must not move the selector
/// slot: the second argument still selects the changed arm, so the shared new
/// result is the changed arm's own and the verdict is kept.
#[test]
fn a_regex_or_comment_comma_does_not_move_the_selector_slot() -> Result<(), String> {
    const TWO_PARAMS: &str = "export function dir(pattern: string, kind: string): number {\n  switch (kind) {\n    case 'gold':\n      return 7;\n    case 'silver':\n      return 5;\n    default:\n      return 0;\n  }\n}\n";
    for (label, body) in [
        (
            "slot-regex",
            "    expect(dir(/x, 'gold', y/, 'silver')).toBe(7);\n",
        ),
        (
            "slot-comment",
            "    expect(dir(0 /*/, 'gold', ignored */, 'silver')).toBe(7);\n",
        ),
        // Spaced division is division, not a regex opener: the later `/tail/`
        // must not be swallowed, so 'silver' stays the second argument.
        (
            "slot-spaced-division",
            "    expect(dir(8 / 2, 'silver', /tail/, 'gold')).toBe(7);\n",
        ),
    ] {
        let finding = finding_at(
            label,
            TWO_PARAMS,
            6,
            "      return 5;",
            "      return 7;",
            &vitest(body),
        )?;
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// Unreadable expected sides keep the existing verdict: an `it.each` row
/// value, a snapshot, and a structural matcher on the owner's result.
#[test]
fn an_unreadable_expected_side_keeps_the_verdict() -> Result<(), String> {
    // An it.each table row expecting the arm's old result pins it.
    let each = |rows: &str| {
        format!(
            "import {{ it, expect }} from 'vitest';\nimport {{ dir }} from '../src/dir';\n\nit.each([{rows}])('dir(%i)', (n, want) => {{\n  expect(dir(n)).toBe(want);\n}});\n"
        )
    };
    let pinned = finding_at(
        "arm-each-pinned",
        DIR,
        4,
        "      return 'one';",
        "      return 'uno';",
        &each("[1, 'one'], [2, 'two']"),
    )?;
    assert_eq!(
        pinned.class,
        ExposureClass::Exposed,
        "it.each pinned: {:?}",
        pinned.missing
    );
    // Rows expecting only other arms' results leave it unpinned.
    let unpinned = finding_at(
        "arm-each-unpinned",
        DIR,
        4,
        "      return 'one';",
        "      return 'uno';",
        &each("[2, 'two'], [3, 'other']"),
    )?;
    assert!(
        unpinned
            .missing
            .iter()
            .any(|line| line.contains("expect other arms' results")),
        "it.each unpinned: {:?}",
        unpinned.missing
    );
    let snapshot = finding_at(
        "arm-snapshot",
        DIR,
        4,
        "      return 'one';",
        "      return 'uno';",
        &vitest("    expect(dir(2)).toMatchInlineSnapshot(`\"two\"`);\n"),
    )?;
    assert!(
        !snapshot
            .missing
            .iter()
            .any(|line| line.contains("expect other arms' results")),
        "snapshot: {:?}",
        snapshot.missing
    );
    // A member of the owner's result, directly or through a local, observes
    // the changed arm without spelling its old result.
    for (label, body) in [
        (
            "arm-derived-member",
            "    expect(dir(2)).toBe('two');\n    expect(dir(1).length).toBe(3);\n",
        ),
        (
            "arm-derived-local",
            "    expect(dir(2)).toBe('two');\n    const got = dir(1);\n    expect(got.length).toBe(3);\n",
        ),
        (
            "arm-derived-destructured",
            "    expect(dir(2)).toBe('two');\n    const { length } = dir(1);\n    expect(length).toBe(3);\n",
        ),
    ] {
        let finding = finding_at(
            label,
            DIR,
            4,
            "      return 'one';",
            "      return 'once';",
            &vitest(body),
        )?;
        // `'once'` is a different length from `'one'`, so the derived
        // `.length` assertions separate the two versions and the change is
        // detected; `'uno'` (also length 3) could not show that.
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
        assert!(
            !finding
                .missing
                .iter()
                .any(|line| line.contains("expect other arms' results")),
            "{label}: {:?}",
            finding.missing
        );
        assert_eq!(
            finding.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            finding.missing
        );
    }
    Ok(())
}

/// An exact assertion that expects neither literal passed through another
/// return, whatever the owner's other returns look like: a repeated literal, a
/// computed value, or an arm that now returns `undefined`.
#[test]
fn an_arm_beside_a_repeated_or_computed_return_needs_its_own_assertion() -> Result<(), String> {
    for (label, source, added) in [
        (
            "arm-duplicate",
            DIR.replace("return 'other';", "return 'one';"),
            "'uno'",
        ),
        (
            "arm-computed",
            DIR.replace("return 'other';", "return String(n);"),
            "'uno'",
        ),
        ("arm-undefined", DIR.to_string(), "undefined"),
    ] {
        let run = |suffix: &str, body: &str| {
            finding_at(
                &format!("{label}-{suffix}"),
                &source,
                4,
                "      return 'one';",
                &format!("      return {added};"),
                &vitest(body),
            )
        };
        let unseen = run("other", "    expect(dir(2)).toBe('two');\n")?;
        assert_ne!(
            unseen.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            unseen.missing
        );
        assert!(
            unseen.missing.iter().any(|line| {
                line.contains("expect other arms' results (`'two'`)")
                    || line.contains("whether any test input reaches this return")
            }),
            "{label}: {:?}",
            unseen.missing
        );
        let seen = run(
            "own",
            "    expect(dir(2)).toBe('two');\n    expect(dir(1)).toBe('one');\n",
        )?;
        assert_eq!(
            seen.class,
            ExposureClass::Exposed,
            "{label}: {:?}",
            seen.missing
        );
    }
    Ok(())
}

/// An early exit of an owner that computes its result. The first two bodies
/// compare whole results that are neither literal, so no call returned through
/// the changed line. Each of the others can see the edit.
#[test]
fn an_early_exit_is_credited_only_by_an_assertion_that_can_return_through_it() -> Result<(), String>
{
    for (label, body, seen) in [
        ("exit-scalar", "    expect(dir([2, 4])).toBe(3);\n", false),
        (
            "exit-array",
            "    expect(dir([1, 2, 3])).toEqual([6, 3]);\n",
            false,
        ),
        (
            "exit-throw-check",
            "    expect(dir([2, 4])).toBe(3);\n    expect(() => dir(null as any)).toThrow();\n",
            false,
        ),
        (
            "exit-old",
            "    expect(dir([2, 4])).toBe(3);\n    expect(dir([])).toBe(0);\n",
            true,
        ),
        (
            "exit-new",
            "    expect(dir([2, 4])).toBe(3);\n    expect(dir([])).toBe(-1);\n",
            true,
        ),
        (
            "exit-named-value",
            "    const none = Number('0');\n    expect(dir([])).toBe(none);\n",
            true,
        ),
        (
            "exit-argument",
            "    expect(dir([dir([]), 4])).toBe(2);\n",
            true,
        ),
        (
            "exit-argument-local",
            "    const none = dir([]);\n    expect(dir([none, 4])).toBe(2);\n",
            true,
        ),
        (
            "exit-expected-call",
            "    expect(dir([1, 2, 3])).toEqual([6, dir([]) + 3]);\n",
            true,
        ),
        (
            "exit-weak-check",
            "    expect(dir([2, 4])).toBe(3);\n    expect(dir([])).toBeFalsy();\n",
            true,
        ),
        (
            "exit-other-test",
            "    expect(dir([2, 4])).toBe(3);\n  });\n  const run = (xs: number[]) => dir(xs);\n  it('is empty', () => {\n    expect(run([])).toBe(0);\n",
            true,
        ),
        (
            "exit-array-member",
            "    expect(dir([])).toBe([0].length - 1);\n",
            true,
        ),
    ] {
        let finding = finding_at(
            label,
            MEAN,
            4,
            "    return 0;",
            "    return -1;",
            &vitest(body),
        )?;
        assert_eq!(
            finding.class == ExposureClass::Exposed,
            seen,
            "{label}: {:?} {:?}",
            finding.class,
            finding.missing
        );
    }
    Ok(())
}

/// A second test file can hold the assertion that notices the exit. It counts
/// however the file loads the owner; a file that cannot load it changes
/// nothing (type-detect's suite names its default import `type`).
#[test]
fn an_early_exit_is_kept_when_another_test_file_can_load_the_owner() -> Result<(), String> {
    let with_default = format!("{MEAN}export default dir;\n");
    let wrapper = "import { dir } from './dir';\nexport const run = (xs: number[]) => dir(xs);\n";
    let barrel = "export { dir as size } from './dir';\nexport const run = () => 0;\n";
    let apart = "export const run = (xs: number[]) => xs.length;\n";
    for (label, source, module, import, check, seen) in [
        (
            "exit-file-wrapper",
            MEAN,
            wrapper,
            "{ run } from '../src/more'",
            "expect(run([])).toBe(0);",
            true,
        ),
        (
            "exit-file-barrel",
            MEAN,
            barrel,
            "{ size } from '../src/more'",
            "expect(size([])).toBe(0);",
            true,
        ),
        (
            "exit-file-named-type",
            with_default.as_str(),
            apart,
            "type from '../src/dir'",
            "expect(type([]) === 0).toBe(true);",
            true,
        ),
        (
            "exit-file-unread-alias",
            MEAN,
            apart,
            "{ dir as size } from '../src/dir'",
            "expect(size([]) === 0).toBe(true);",
            true,
        ),
        (
            "exit-file-missing-module",
            MEAN,
            apart,
            "{ run } from '../dist/dir'",
            "expect(run([])).toBe(0);",
            true,
        ),
        (
            "exit-file-type-only",
            MEAN,
            wrapper,
            "type { run } from '../src/more'",
            "expect([].length).toBe(0);",
            false,
        ),
        (
            "exit-file-barrel-apart",
            MEAN,
            barrel,
            "{ run } from '../src/more'",
            "expect(run()).toBe(0);",
            false,
        ),
        (
            "exit-file-apart",
            MEAN,
            apart,
            "{ run } from '../src/more'",
            "expect(run([])).toBe(0);",
            false,
        ),
    ] {
        let other = format!(
            "import {{ it, expect }} from 'vitest';\nimport {import};\nit('is empty', () => {{\n  {check}\n}});\n"
        );
        let finding = finding_beside(
            label,
            source,
            4,
            ("    return 0;", "    return -1;"),
            &vitest("    expect(dir([2, 4])).toBe(3);\n"),
            &[("src/more.ts", module), ("tests/more.test.ts", &other)],
        )?;
        assert_exit_credit(label, &finding, seen);
    }
    Ok(())
}

/// Ways to the owner that following imports forward misses. Each second file
/// holds the check that notices the edit.
#[test]
fn an_exit_is_kept_when_a_test_may_reach_the_owner_by_an_unread_path() -> Result<(), String> {
    let wrapper = "import { dir } from './dir';\nexport const run = (xs: number[]) => dir(xs);\n";
    let import = |text: &str| format!("import {{ it, expect, vi }} from 'vitest';\n{text}");
    let checks =
        |call: &str| format!("it('is empty', async () => {{\n  expect({call}).toBe(0);\n}});\n");
    for (label, module, extra, test, seen) in [
        (
            "path-barrel-wrapper",
            "export { dir } from './dir';\n",
            "import { dir } from './more';\nexport const run = (xs: number[]) => dir(xs);\n",
            import("import { run } from '../src/top';\n") + &checks("run([])"),
            true,
        ),
        (
            "path-alias",
            wrapper,
            "",
            import("import { run } from '$lib/more';\n") + &checks("run([])"),
            true,
        ),
        (
            "path-commented-import",
            wrapper,
            "",
            import("") + &checks("(await import(/* c */ '../src/more')).run([])"),
            true,
        ),
        (
            "path-actual",
            wrapper,
            "",
            import("") + &checks("(await vi.importActual<any>('../src/more')).run([])"),
            true,
        ),
        (
            "path-glob",
            wrapper,
            "",
            import("const all: any = (import.meta as any).glob('../src/*.ts', { eager: true });\n")
                + &checks("all['../src/more.ts'].run([])"),
            true,
        ),
        (
            "path-script",
            wrapper,
            "",
            import("import { execFileSync } from 'node:child_process';\n")
                + &checks("Number(execFileSync('node', ['src/more.ts']))"),
            true,
        ),
        (
            "path-spread",
            "module.exports = { ...require('./dir') };\n",
            "",
            import("const all = require('../src/more');\n") + &checks("all.dir([])"),
            true,
        ),
        (
            "path-title-only",
            wrapper,
            "",
            import("") + "it('more', () => {\n  expect('dir'.length).toBe(3);\n});\n",
            false,
        ),
    ] {
        let finding = finding_beside(
            label,
            MEAN,
            4,
            ("    return 0;", "    return -1;"),
            &vitest("    expect(dir([2, 4])).toBe(3);\n"),
            &[
                ("src/more.ts", module),
                ("src/top.ts", extra),
                ("tests/more.test.ts", &test),
            ],
        )?;
        assert_exit_credit(label, &finding, seen);
    }
    Ok(())
}

/// The same proofs hold for an owner that returns only literals: a comparator
/// checked by sign, a second route in the same file, a module-level call the
/// tests share, and a loose check of another type.
#[test]
fn a_literal_only_owner_keeps_an_exit_a_weaker_check_sees() -> Result<(), String> {
    const ORDER: &str = "export function dir(a: number, b: number): number {\n  if (a < b) {\n    return -1;\n  }\n  if (a > b) {\n    return 1;\n  }\n  return 0;\n}\n";
    for (label, body, seen) in [
        (
            "order-sign",
            "    expect(dir(1, 2)).toBeLessThan(0);\n    expect(dir(1, 1)).toBe(0);\n",
            true,
        ),
        (
            "order-sort",
            "    expect(dir(1, 1)).toBe(0);\n    expect([2, 1].sort(dir)).toEqual([1, 2]);\n",
            true,
        ),
        (
            "order-shared-call",
            "    expect(one).toBe(0);\n  });\n  const one = dir(1, 1);\n  it('again', () => {\n    expect(one).toBe(0);\n  });\n  it('back in', () => {\n    const z = dir(1, 2);\n    expect(dir(z, -1)).toBe(0);\n",
            true,
        ),
        (
            "order-only-equal",
            "    expect(dir(1, 1)).toBe(0);\n",
            false,
        ),
    ] {
        let finding = finding_at(
            label,
            ORDER,
            3,
            "    return -1;",
            "    return -5;",
            &vitest(body),
        )?;
        assert_exit_credit(label, &finding, seen);
    }
    let beside = "import * as all from '../src/dir';\n";
    let test =
        vitest("    expect(dir([2, 4])).toBe(3);\n    expect((all as any)['dir']([])).toBe(0);\n");
    let finding = finding_at(
        "exit-computed-member",
        MEAN,
        4,
        "    return 0;",
        "    return -1;",
        &format!("{beside}{test}"),
    )?;
    assert_exit_credit("exit-computed-member", &finding, true);
    Ok(())
}

/// A recursive owner builds the asserted value from its own changed exit,
/// directly or through a sibling, so an assertion that expects neither
/// literal still tells the versions apart: `dir(3)` is 6 on the base and 12
/// after the edit.
#[test]
fn a_recursive_owner_keeps_an_exit_its_own_calls_reach() -> Result<(), String> {
    for (label, source, line) in [
        (
            "exit-arrow",
            "export const dir = (n: number): number => {\n  if (n <= 0) {\n    return 1;\n  }\n  return n * dir(n - 1);\n};\n",
            3,
        ),
        (
            "exit-inner-name",
            "export const dir = function fact(n: number): number {\n  if (n <= 0) {\n    return 1;\n  }\n  return n * fact(n - 1);\n};\n",
            3,
        ),
        (
            "exit-declarator",
            "const one = 1, next = (n: number): number => dir(n - one);\nexport function dir(n: number): number {\n  if (n <= 0) {\n    return 1;\n  }\n  return n * next(n);\n}\n",
            4,
        ),
        (
            "exit-destructured",
            "const { next } = { next: (n: number): number => dir(n - 1) };\nexport function dir(n: number): number {\n  if (n <= 0) {\n    return 1;\n  }\n  return n * next(n);\n}\n",
            4,
        ),
        (
            "exit-namespace",
            "namespace Step { export const next = (n: number): number => dir(n - 1); }\nexport function dir(n: number): number {\n  if (n <= 0) {\n    return 1;\n  }\n  return n * Step.next(n);\n}\n",
            4,
        ),
        (
            "exit-recursive",
            "export function dir(n: number): number {\n  if (n <= 0) {\n    return 1;\n  }\n  return n * dir(n - 1);\n}\n",
            3,
        ),
        (
            "exit-mutual",
            "const next = (n: number): number => dir(n - 1);\nexport function dir(n: number): number {\n  if (n <= 0) {\n    return 1;\n  }\n  return n * next(n);\n}\n",
            4,
        ),
    ] {
        let finding = finding_at(
            label,
            source,
            line,
            "    return 1;",
            "    return 2;",
            &vitest("    expect(dir(3)).toBe(6);\n"),
        )?;
        assert_arm_rule_left(label, &finding);
    }
    Ok(())
}

/// #15306 residual: a catch binding `undefined` no longer turns the rule off
/// for the whole owner. The input-2 assertion expects `'two'` and earns no
/// credit for the changed `n === 1` arm, whether the catch only reads the
/// binding or returns it.
#[test]
fn a_catch_bound_undefined_does_not_credit_another_arm() -> Result<(), String> {
    let base = CAUGHT_THEN_ARMS.replace("'uno'", "'one'");
    let test = vitest("    expect(dir(2)).toBe('two');\n");
    let after = finding_at(
        "arm-after-catch",
        &base,
        8,
        "    return 'one';",
        "    return 'uno';",
        &test,
    )?;
    assert_eq!(after.class, ExposureClass::InfectionUnknown);
    assert!(
        after
            .missing
            .iter()
            .any(|line| line.contains("expect other arms' results (`'two'`)")),
        "{:?}",
        after.missing
    );
    let bound = base.replace("void undefined;", "return undefined;");
    let inside = finding_at(
        "arm-catch-bound",
        &bound,
        8,
        "    return 'one';",
        "    return 'uno';",
        &test,
    )?;
    assert_eq!(inside.class, ExposureClass::InfectionUnknown);
    Ok(())
}
