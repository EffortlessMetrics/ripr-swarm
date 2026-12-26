//! A module-private `const` that a tested exported function references
//! outside the #13592 B2 read-only allowlist (#18675, unjs/scule
//! `splitByCase`: `const splitters = separators ?? STR_SPLITTERS;` and then
//! `(splitters as unknown as string).includes(char)`). The alias may be
//! mutated, so the value is no followable value node, but the reader may
//! observe it: the reader is a closure entry, so a test that calls it reads
//! `static_unknown`, never the confident `no_static_path` and never
//! `exposed` or `weakly_exposed`.

use super::*;

const SPLIT_LINE: &str = "const SPLITTERS = [\"-\", \"_\", \".\"] as const;";
const COALESCE_READER: &str = "export function split(str: string, separators?: readonly string[]): string[] {\n  const splitters = separators ?? SPLITTERS;\n  const parts: string[] = [];\n  let buff = \"\";\n  for (const char of str) {\n    if ((splitters as unknown as string).includes(char)) {\n      parts.push(buff);\n      buff = \"\";\n      continue;\n    }\n    buff += char;\n  }\n  parts.push(buff);\n  return parts;\n}\n";
const DEFAULT_READER: &str = "export function split(str: string, splitters: readonly string[] = SPLITTERS): string[] {\n  return [...str].filter((char) => !splitters.includes(char));\n}\n";
const CAST_READER: &str = "export function split(str: string): string[] {\n  return [...str].filter((char) => !(SPLITTERS as readonly string[]).includes(char));\n}\n";
const EXACT_TEST: &str = "import { it, expect } from 'vitest';\nimport { split } from '../src/c';\n\nit('splits on dots', () => {\n  expect(split('foo.bar')).toEqual(['foo', 'bar']);\n});\n";

fn source(reader: &str) -> String {
    format!("{SPLIT_LINE}\n{reader}")
}

fn splitter_entries(source: &str) -> Vec<(String, bool)> {
    extract_owners(Path::new("src/c.ts"), source)
        .into_iter()
        .find(|candidate| candidate.name == "SPLITTERS")
        .map(|candidate| {
            candidate
                .module_entries
                .into_iter()
                .map(|entry| (entry.name, entry.closure))
                .collect()
        })
        .unwrap_or_default()
}

fn splitter_finding(label: &str, source: &str, test: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/c.ts"), source)?;
    ts_write_file(&root.join("tests/c.test.ts"), test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/c.ts", &[(1, SPLIT_LINE)])],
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
                .is_some_and(|owner| owner.0.ends_with("::SPLITTERS"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `SPLITTERS`"))
}

#[test]
fn every_aliasing_reader_is_a_closure_entry() {
    for (label, reader) in [
        ("nullish alias", COALESCE_READER),
        ("default parameter", DEFAULT_READER),
        ("cast", CAST_READER),
    ] {
        assert_eq!(
            splitter_entries(&source(reader)),
            [("split".to_string(), true)],
            "{label}"
        );
    }
}

#[test]
fn a_called_aliasing_reader_reads_unknown_never_a_credit() -> Result<(), String> {
    let weak = EXACT_TEST.replace(".toEqual(['foo', 'bar'])", ".toBeDefined()");
    for (label, reader) in [
        ("nullish", COALESCE_READER),
        ("default", DEFAULT_READER),
        ("cast", CAST_READER),
    ] {
        for (oracle, test) in [("exact", EXACT_TEST), ("weak", weak.as_str())] {
            let finding = splitter_finding(&format!("private-{oracle}"), &source(reader), test)?;
            assert!(
                !finding.related_tests.is_empty(),
                "{label}/{oracle}: the reader's test relates"
            );
            assert_eq!(
                finding.class,
                ExposureClass::StaticUnknown,
                "{label}/{oracle}: {:?}",
                finding.missing
            );
        }
    }
    Ok(())
}

#[test]
fn an_uncalled_aliasing_reader_keeps_no_static_path() -> Result<(), String> {
    let other = "import { it, expect } from 'vitest';\nimport { other } from '../src/other';\n\nit('x', () => {\n  expect(other()).toBe(1);\n});\n";
    let finding = splitter_finding("private-uncalled", &source(COALESCE_READER), other)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    Ok(())
}

#[test]
fn an_unexported_reader_or_a_shadowing_parameter_relates_nothing() {
    let private = source(COALESCE_READER).replace("export function split", "function split");
    assert!(splitter_entries(&private).is_empty(), "unexported reader");
    let shadowed = source(
        "export function split(str: string, SPLITTERS: readonly string[]): string[] {\n  const splitters = SPLITTERS;\n  return [...str].filter((char) => !splitters.includes(char));\n}\n",
    );
    assert!(
        splitter_entries(&shadowed).is_empty(),
        "shadowing parameter"
    );
}

#[test]
fn a_same_name_rebinding_in_the_module_fails_closed() {
    // A bare rebinding of the name anywhere in the module may make the
    // reader see another value, so the closure edge is removed: the finding
    // falls back to `no_static_path`.
    let rebinding = format!(
        "{}export function reset(): number {{\n  let SPLITTERS = 1;\n  SPLITTERS = 2;\n  return SPLITTERS;\n}}\n",
        source(COALESCE_READER)
    );
    assert!(splitter_entries(&rebinding).is_empty());
}

#[test]
fn an_allowlisted_read_keeps_its_value_read_edge() {
    // `SPLITTERS.includes(c)` is a read-only use: the #13592 B2 value edge
    // (not a closure entry) is unchanged.
    let read = source(
        "export function split(str: string): string[] {\n  return [...str].filter((char) => !SPLITTERS.includes(char));\n}\n",
    );
    assert_eq!(splitter_entries(&read), [("split".to_string(), false)]);
}

#[test]
fn an_export_list_or_dynamic_code_adds_no_closure_entry() {
    // The name leaves the module another way, or `eval` may do anything with
    // it, so the value stays with the read-only rule, which refuses an alias.
    for (label, extra) in [
        ("export list", "export { SPLITTERS };\n"),
        ("renamed export", "export { SPLITTERS as splitters };\n"),
        ("default export", "export default SPLITTERS;\n"),
        ("dynamic code", "eval(data);\n"),
    ] {
        let source = format!("{}{extra}", source(COALESCE_READER));
        assert!(splitter_entries(&source).is_empty(), "{label}");
    }
}
