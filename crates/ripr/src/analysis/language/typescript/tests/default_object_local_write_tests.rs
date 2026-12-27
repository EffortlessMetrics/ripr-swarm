//! RIPR-SPEC-0243 rule 5 on the axios `utils` shapes from the real pull
//! request check (#21212): a write to a sibling's own local, a member passed
//! as a value, and a withheld call that still names the reach.

use super::*;

const OWNER: &str = "function merge(base: any, extra: any): any {\n  const out = { ...base };\n  for (const key of Object.keys(extra)) {\n    out[key] = (out[key] ?? 0) + extra[key];\n  }\n  return out;\n}\n";
const CHANGED_LINE: (usize, &str) = (4, "    out[key] = (out[key] ?? 0) + extra[key];");
const CALL: &str =
    "  expect(utils.merge({ a: 1, b: 2 }, { b: 3, c: 4 })).toEqual({ a: 1, b: 5, c: 4 });";

fn merge_finding(label: &str, siblings: &str, test_body: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(
        &root.join("src/utils.ts"),
        &format!("{OWNER}\n{siblings}\n"),
    )?;
    ts_write_file(
        &root.join("tests/utils.test.ts"),
        &format!(
            "import {{ it, expect }} from 'vitest';\nimport utils from '../src/utils';\n\nit('merges', () => {{\n{test_body}\n}});\n"
        ),
    )?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/utils.ts", &[CHANGED_LINE])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    result
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.ends_with("::merge"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `merge`"))
}

#[test]
fn a_write_to_a_siblings_own_local_leaves_the_member_credited() -> Result<(), String> {
    // axios `kindOfTest` reassigns its parameter and `forEach` assigns a
    // `let` of an inner block. Neither write can rebind a top-level member,
    // so a test that also calls these siblings still credits `merge`.
    let siblings = "const kindOf = (type: string) => {\n  type = type.toLowerCase();\n  return (thing: unknown) => typeof thing === type;\n};\nconst isString = kindOf('string');\nfunction each(obj: any, fn: (v: unknown) => void): void {\n  if (obj) {\n    let key;\n    for (let i = 0; i < 1; i++) {\n      key = Object.keys(obj)[i];\n      fn(obj[key]);\n    }\n  }\n}\nfunction find(obj: any, key: string): string | null {\n  let i = 0;\n  try {\n    key = key.toLowerCase();\n  } catch (error) {\n    error = null;\n  }\n  i = i + 1;\n  return key;\n}\n\nexport default { merge, isString, each, find };";
    let body = format!(
        "{CALL}\n  expect(utils.isString('a')).toBe(true);\n  utils.each({{ a: 1 }}, () => undefined);\n  expect(utils.find({{}}, 'A')).toBe('a');"
    );
    let finding = merge_finding("default-object-local-writes", siblings, &body)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_write_outside_the_scope_that_declares_the_name_still_withholds() -> Result<(), String> {
    // Controls: `key` is declared only in a sibling block, and `current` is
    // a top-level binding the object holds. Each write may rebind a member, so `merge` is never `exposed`.
    for (label, siblings) in [
        (
            "default-object-sibling-block",
            "function each(obj: any): unknown {\n  {\n    let key;\n  }\n  key = obj;\n  return key;\n}\n\nexport default { merge, each };",
        ),
        (
            "default-object-top-level-write",
            "let current = (x: unknown) => x;\nfunction each(): void {\n  current = () => 0;\n}\n\nexport default { merge, each, current };",
        ),
    ] {
        let body = format!("  utils.each({{}});\n{CALL}");
        let finding = merge_finding(label, siblings, &body)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn a_called_member_passed_as_a_value_keeps_its_credit() -> Result<(), String> {
    // axios `[...].map(utils.toJSONObject)` beside direct calls.
    let siblings = "function other(): number {\n  return 1;\n}\n\nexport default { merge, other };";
    for (label, extra) in [
        (
            "default-object-value-read",
            "  expect([{}].map(utils.merge)).toHaveLength(1);",
        ),
        (
            "default-object-element-read",
            "  expect([utils.merge].length).toBe(1);",
        ),
        (
            "default-object-read-beside-a-text",
            "  expect([utils.merge, \"é](\"].length).toBe(2);",
        ),
        (
            "default-object-read-before-a-write",
            "  let seen;\n  if (typeof (utils.merge) === \"function\") seen = 1;\n  expect(seen).toBe(1);",
        ),
    ] {
        let body = format!("{CALL}\n{extra}");
        let finding = merge_finding(label, siblings, &body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{label}");
    }
    // A member the file only reads is a use the calls do not cover, and a
    // read that is then called or written through, or that sits in an
    // assignment target, is no plain value.
    for (label, extra) in [
        ("default-object-uncalled-read", "  const f = utils.other;"),
        ("default-object-read-then-call", "  utils.other.call(null);"),
        ("default-object-member-write", "  utils.other = () => 0;"),
        // A destructuring target writes the member it names (review of
        // #21310): the test may call a replacement.
        (
            "default-object-array-target",
            "  [utils.merge] = [() => ({})];",
        ),
        (
            "default-object-array-target-pair",
            "  let q;\n  [utils.merge, q] = [() => ({}), 1];",
        ),
        (
            "default-object-object-target",
            "  ({ a: utils.merge } = { a: () => ({}) });",
        ),
        (
            "default-object-loop-target",
            "  for ([utils.merge] of [[() => ({})]]) {}",
        ),
        // Parentheses around the member, and a `;` inside a nested body.
        (
            "default-object-parenthesized-target",
            "  (utils.merge) = () => ({});",
        ),
        (
            "default-object-parenthesized-element",
            "  [(utils.merge)] = [() => ({})];",
        ),
        (
            "default-object-parenthesized-or",
            "  (utils.merge) &&= () => ({});",
        ),
        (
            "default-object-target-beside-a-body",
            "  let q;\n  [utils.merge, q = () => { return 1; }] = [() => ({})];",
        ),
        (
            "default-object-target-beside-a-text",
            "  let q;\n  [utils.merge, q = \"];\"] = [() => ({})];",
        ),
        (
            "default-object-target-beside-a-template",
            "  let q;\n  [utils.merge, q = `${1}];[(`] = [() => ({})];",
        ),
        (
            "default-object-target-beside-a-pattern",
            "  let q;\n  [utils.merge, q = /[(];/] = [() => ({})];",
        ),
    ] {
        let body = format!("{CALL}\n{extra}");
        let finding = merge_finding(label, siblings, &body)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{label}");
    }
    Ok(())
}

#[test]
fn a_withheld_call_of_the_owner_reads_unknown_with_the_test_named() -> Result<(), String> {
    // axios `utils.isFormData` reads `globalThis`, so rule 5 cannot rule out
    // that it replaces `merge`. The test still calls `utils.merge(`, so the
    // reach is unresolved: `static_unknown` with the test listed, in place
    // of a `no_static_path` that says no test calls it.
    let siblings = "const G = globalThis;\nfunction isFormData(thing: unknown): boolean {\n  return G !== undefined && thing !== null;\n}\n\nexport default { merge, isFormData };";
    let body = format!("  expect(utils.isFormData(1)).toBe(true);\n{CALL}");
    let finding = merge_finding("default-object-withheld-call", siblings, &body)?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(!finding.related_tests.is_empty());
    // Control: a file that never calls the owner gains no related test.
    let other = "  expect(utils.isFormData(1)).toBe(true);";
    let finding = merge_finding("default-object-withheld-no-call", siblings, other)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    Ok(())
}
