//! A module-private helper whose only callers are function values stored as
//! properties of an exported `const` object literal (#18333). A test that
//! calls `util.dbl(...)` on a named import of `util` reaches the helper
//! through the bounded same-module entry relation, never `exposed`; every
//! shape that could replace the property, or a call of another property,
//! keeps `no_static_path`.

use super::*;

/// Line 1 is the changed helper `twice`; line 2 the helper `bump` only the
/// `inc` method reaches.
const SRC: &str = "const twice = (n: number) => n * 2;\nfunction bump(n: number): number {\n  return n + 1;\n}\nexport const util = {\n  dbl: (n: number) => twice(n),\n  inc(n: number) {\n    return bump(n);\n  },\n  label: 'util',\n};\n";
const TWICE_CHANGED: (usize, &str) = (1, "const twice = (n: number) => n * 3;");
const TEST: &str = "import { test, expect } from 'vitest';\nimport { util } from '../src/num';\n\ntest('dbl', () => {\n  expect(util.dbl(2)).toBe(4);\n});\n";

fn object_entries(source: &str, owner: &str) -> Vec<(String, Option<String>, u8, bool)> {
    extract_owners(Path::new("src/num.ts"), source)
        .into_iter()
        .find(|candidate| candidate.name == owner)
        .map(|candidate| {
            candidate
                .module_entries
                .into_iter()
                .map(|entry| (entry.name, entry.object_property, entry.hops, entry.closure))
                .collect()
        })
        .unwrap_or_default()
}

fn finding_for(
    label: &str,
    source: &str,
    test: &str,
    changed: (usize, &str),
    owner: &str,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/num.ts"), source)?;
    ts_write_file(&root.join("tests/num.test.ts"), test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/num.ts", &[changed])],
    )?;
    let _ = std::fs::remove_dir_all(&root);
    let suffix = format!("::{owner}");
    result
        .findings
        .into_iter()
        .find(|finding| {
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|candidate| candidate.0.ends_with(&suffix))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `{owner}`"))
}

fn changed_source(source: &str, changed: (usize, &str)) -> Result<String, String> {
    let original = source
        .lines()
        .nth(changed.0 - 1)
        .ok_or_else(|| format!("line {} missing", changed.0))?;
    let rewritten = source.replacen(original, changed.1, 1);
    if rewritten == source {
        return Err(format!("fixture line {} not rewritten", changed.0));
    }
    Ok(rewritten)
}

fn entry_reached(finding: &Finding) -> bool {
    finding
        .related_tests
        .iter()
        .any(|test| test.relation_reason == Some(crate::domain::RelationReason::HelperOwnerCall))
}

/// The helper reads `no_static_path`, with no entry relation.
fn assert_withheld(label: &str, source: &str, test: &str) -> Result<(), String> {
    let changed_line = source
        .lines()
        .position(|line| line.contains("n * 2"))
        .ok_or_else(|| format!("{label}: helper line missing"))?
        + 1;
    let changed = (changed_line, TWICE_CHANGED.1);
    let finding = finding_for(
        label,
        &changed_source(source, changed)?,
        test,
        changed,
        "twice",
    )?;
    assert!(
        !entry_reached(&finding),
        "{label}: {:?}",
        finding.related_tests
    );
    assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    Ok(())
}

#[test]
fn fixture_parses_the_intended_owners() {
    let names: Vec<String> = extract_owners(Path::new("src/num.ts"), SRC)
        .into_iter()
        .map(|owner| owner.name)
        .collect();
    for expected in ["twice", "bump", "util"] {
        assert!(names.iter().any(|name| name == expected), "{names:?}");
    }
}

#[test]
fn each_function_property_is_an_entry_of_what_it_calls() {
    assert_eq!(
        object_entries(SRC, "twice"),
        [("util".to_string(), Some("dbl".to_string()), 1, false)]
    );
    // A method shorthand is a function value too.
    assert_eq!(
        object_entries(SRC, "bump"),
        [("util".to_string(), Some("inc".to_string()), 1, false)]
    );
}

#[test]
fn reach_is_bounded_by_the_module_entry_hops() {
    // dbl -> c -> b -> twice: three call edges, inside the bound.
    let three = "const twice = (n: number) => n * 2;\nconst b = (n: number) => twice(n);\nconst c = (n: number) => b(n);\nexport const util = { dbl: (n: number) => c(n) };\n";
    assert_eq!(
        object_entries(three, "twice"),
        [("util".to_string(), Some("dbl".to_string()), 3, false)]
    );
    // One more edge is past MODULE_ENTRY_MAX_HOPS.
    let four = "const twice = (n: number) => n * 2;\nconst a = (n: number) => twice(n);\nconst b = (n: number) => a(n);\nconst c = (n: number) => b(n);\nexport const util = { dbl: (n: number) => c(n) };\n";
    assert!(object_entries(four, "twice").is_empty());
    assert_eq!(MODULE_ENTRY_MAX_HOPS, 3);
}

#[test]
fn object_shapes_that_can_replace_a_property_record_no_entry() -> Result<(), String> {
    for (label, object) in [
        (
            "let",
            "export let util = {\n  dbl: (n: number) => twice(n),\n};\n",
        ),
        (
            "var",
            "export var util = {\n  dbl: (n: number) => twice(n),\n};\n",
        ),
        (
            "spread",
            "const base = {};\nexport const util = {\n  ...base,\n  dbl: (n: number) => twice(n),\n};\n",
        ),
        (
            "computed key",
            "export const util = {\n  ['dbl']: (n: number) => twice(n),\n};\n",
        ),
        (
            "getter",
            "export const util = {\n  get dbl() {\n    return (n: number) => twice(n);\n  },\n};\n",
        ),
        (
            "setter",
            "export const util = {\n  dbl: (n: number) => twice(n),\n  set other(v: any) {\n    void v;\n  },\n};\n",
        ),
        (
            "duplicate key",
            "export const util = {\n  dbl: (n: number) => twice(n),\n  dbl: (n: number) => n,\n};\n",
        ),
        (
            "this in a method",
            "export const util = {\n  dbl: (n: number) => twice(n),\n  reset() {\n    this.dbl = (n: number) => n;\n  },\n};\n",
        ),
        (
            "source assigns the property",
            "export const util = {\n  dbl: (n: number) => twice(n),\n};\nutil.dbl = (n: number) => n;\n",
        ),
        (
            "source Object.assign",
            "export const util = {\n  dbl: (n: number) => twice(n),\n};\nObject.assign(util, { dbl: (n: number) => n });\n",
        ),
        (
            "source passes the object along",
            "export const util = {\n  dbl: (n: number) => twice(n),\n};\nregister(util);\n",
        ),
        (
            "re-exported by specifier",
            "const util = {\n  dbl: (n: number) => twice(n),\n};\nexport { util };\n",
        ),
    ] {
        let source = format!("const twice = (n: number) => n * 2;\n{object}");
        assert!(
            object_entries(&source, "twice")
                .iter()
                .all(|(_, property, _, _)| property.is_none()),
            "{label}: {:?}",
            object_entries(&source, "twice")
        );
        assert_withheld(label, &source, TEST)?;
    }
    Ok(())
}

#[test]
fn test_calling_the_reaching_property_relates_the_helper() -> Result<(), String> {
    for (label, test) in [
        ("named import", TEST.to_string()),
        (
            "renamed import",
            TEST.replace("import { util }", "import { util as u }")
                .replace("util.dbl(", "u.dbl("),
        ),
        (
            "sibling property also read",
            TEST.replace(
                "  expect(util.dbl(2)).toBe(4);",
                "  const inc = util.inc;\n  expect(util.dbl(2)).toBe(4);\n  expect(inc(1)).toBe(2);",
            ),
        ),
        (
            "sibling property also called",
            TEST.replace(
                "expect(util.dbl(2)).toBe(4);",
                "expect(util.dbl(2)).toBe(4);\n  expect(util.inc(1)).toBe(2);",
            ),
        ),
    ] {
        let finding = finding_for(
            label,
            &changed_source(SRC, TWICE_CHANGED)?,
            &test,
            TWICE_CHANGED,
            "twice",
        )?;
        assert!(
            entry_reached(&finding),
            "{label}: {:?}",
            finding.related_tests
        );
        // An exact oracle through an entry is unknown, never `exposed`.
        assert_eq!(finding.class, ExposureClass::StaticUnknown, "{label}");
    }
    Ok(())
}

#[test]
fn method_shorthand_property_relates_its_helper() -> Result<(), String> {
    let changed = (3, "  return n + 2;");
    let test = TEST.replace(
        "expect(util.dbl(2)).toBe(4);",
        "expect(util.inc(1)).toBe(2);",
    );
    let finding = finding_for(
        "method",
        &changed_source(SRC, changed)?,
        &test,
        changed,
        "bump",
    )?;
    assert!(entry_reached(&finding), "{:?}", finding.related_tests);
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    Ok(())
}

/// The helper is never credited above the object owner itself: with a weak
/// oracle both read `weakly_exposed`, and neither reads `exposed`.
#[test]
fn helper_reads_no_stronger_than_the_object_owner() -> Result<(), String> {
    let weak = TEST.replace("toBe(4)", "toBeTruthy()");
    let helper = finding_for(
        "weak-helper",
        &changed_source(SRC, TWICE_CHANGED)?,
        &weak,
        TWICE_CHANGED,
        "twice",
    )?;
    assert!(entry_reached(&helper), "{:?}", helper.related_tests);
    assert_eq!(helper.class, ExposureClass::WeaklyExposed);
    let property = (6, "  dbl: (n: number) => twice(n) + 0,");
    let object = finding_for(
        "weak-object",
        &changed_source(SRC, property)?,
        &weak,
        property,
        "util",
    )?;
    assert_eq!(object.class, ExposureClass::WeaklyExposed);
    for exact in [&helper, &object] {
        assert_ne!(exact.class, ExposureClass::Exposed);
    }
    Ok(())
}

#[test]
fn test_side_replacements_withhold_the_entry() -> Result<(), String> {
    for (label, test) in [
        (
            "test assigns the property",
            TEST.replace(
                "  expect(util.dbl(2)).toBe(4);",
                "  util.dbl = (n: number) => n * 2;\n  expect(util.dbl(2)).toBe(4);",
            ),
        ),
        (
            "test Object.assign",
            TEST.replace(
                "  expect(util.dbl(2)).toBe(4);",
                "  Object.assign(util, { dbl: (n: number) => n * 2 });\n  expect(util.dbl(2)).toBe(4);",
            ),
        ),
        (
            "jest spy",
            TEST.replace(
                "  expect(util.dbl(2)).toBe(4);",
                "  jest.spyOn(util, 'dbl').mockReturnValue(4);\n  expect(util.dbl(2)).toBe(4);",
            ),
        ),
        (
            "vitest spy",
            TEST.replace("import { test, expect }", "import { test, expect, vi }")
                .replace(
                    "  expect(util.dbl(2)).toBe(4);",
                    "  vi.spyOn(util, 'dbl');\n  expect(util.dbl(2)).toBe(4);",
                ),
        ),
        (
            "spy in another test of the file",
            format!(
                "{TEST}\ntest('spy', () => {{\n  jest.spyOn(util, 'dbl').mockReturnValue(0);\n  expect(1).toBe(1);\n}});\n"
            ),
        ),
        (
            "jest mock of the module",
            TEST.replace(
                "import { util } from '../src/num';\n",
                "import { util } from '../src/num';\njest.mock('../src/num');\n",
            ),
        ),
        (
            "vitest mock of the module",
            TEST.replace("import { test, expect }", "import { test, expect, vi }")
                .replace(
                    "import { util } from '../src/num';\n",
                    "import { util } from '../src/num';\nvi.mock('../src/num');\n",
                ),
        ),
        (
            "alias of the object",
            TEST.replace(
                "  expect(util.dbl(2)).toBe(4);",
                "  const alias = util;\n  expect(alias.dbl(2)).toBe(4);",
            ),
        ),
        (
            "second binding of the module",
            TEST.replace(
                "import { util } from '../src/num';\n",
                "import { util } from '../src/num';\nimport * as num from '../src/num';\n",
            )
            .replace(
                "  expect(util.dbl(2)).toBe(4);",
                "  num.util.dbl = (n: number) => n * 2;\n  expect(util.dbl(2)).toBe(4);",
            ),
        ),
        (
            "another property called",
            TEST.replace("expect(util.dbl(2)).toBe(4);", "expect(util.inc(1)).toBe(2);"),
        ),
        (
            "property read, not called",
            TEST.replace(
                "expect(util.dbl(2)).toBe(4);",
                "const f = util.dbl;\n  expect(f(2)).toBe(4);",
            ),
        ),
    ] {
        assert_withheld(label, SRC, &test)?;
    }
    Ok(())
}

/// Call shapes that do not spell `util.dbl(` on the imported binding keep
/// the helper withheld; each is a reviewer-named false-credit candidate.
#[test]
fn other_call_spellings_withhold_the_entry() -> Result<(), String> {
    for (label, test) in [
        (
            "destructured property",
            TEST.replace(
                "  expect(util.dbl(2)).toBe(4);",
                "  const { dbl } = util;\n  expect(dbl(2)).toBe(4);",
            ),
        ),
        (
            "bracket access",
            TEST.replace("util.dbl(2)", "util['dbl'](2)"),
        ),
        (
            "optional call",
            TEST.replace("util.dbl(2)", "util.dbl?.(2)"),
        ),
        (
            "longer property name",
            TEST.replace("util.dbl(2)", "util.dblX(2)"),
        ),
        (
            "local shadow of the import",
            TEST.replace(
                "  expect(util.dbl(2)).toBe(4);",
                "  const util = { dbl: (n: number) => n * 2 };\n  expect(util.dbl(2)).toBe(4);",
            ),
        ),
        (
            "enclosing describe shadow",
            TEST.replace("import { test, expect }", "import { describe, test, expect }")
                .replace(
                    "test('dbl', () => {\n  expect(util.dbl(2)).toBe(4);\n});\n",
                    "describe('d', () => {\n  const util = { dbl: (n: number) => n * 2 };\n  test('dbl', () => {\n    expect(util.dbl(2)).toBe(4);\n  });\n});\n",
                ),
        ),
        (
            "namespace import",
            TEST.replace("import { util } from", "import * as num from")
                .replace("util.dbl(2)", "num.util.dbl(2)"),
        ),
        (
            "default import",
            TEST.replace("import { util } from", "import util from"),
        ),
        (
            "call through .call",
            TEST.replace("util.dbl(2)", "util.dbl.call(null, 2)"),
        ),
        (
            "test Reflect.set",
            TEST.replace(
                "  expect(util.dbl(2)).toBe(4);",
                "  Reflect.set(util, 'dbl', (n: number) => n * 2);\n  expect(util.dbl(2)).toBe(4);",
            ),
        ),
        (
            "test deletes the property",
            TEST.replace(
                "  expect(util.dbl(2)).toBe(4);",
                "  delete (util as any).dbl;\n  expect(util.dbl(2)).toBe(4);",
            ),
        ),
        (
            "call only in a comment",
            TEST.replace(
                "  expect(util.dbl(2)).toBe(4);",
                "  // util.dbl(2)\n  expect(4).toBe(4);",
            ),
        ),
    ] {
        assert_withheld(label, SRC, &test)?;
    }
    Ok(())
}

/// The helper hangs off `dblX`; a test of the shorter-named `dbl` never
/// reaches it.
#[test]
fn a_prefix_named_property_does_not_relate_the_longer_one() -> Result<(), String> {
    let source = "const twice = (n: number) => n * 2;\nexport const util = {\n  dbl: (n: number) => n,\n  dblX: (n: number) => twice(n),\n};\n";
    assert_eq!(
        object_entries(source, "twice"),
        [("util".to_string(), Some("dblX".to_string()), 1, false)]
    );
    assert_withheld("prefix property", source, TEST)
}
