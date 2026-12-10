//! An exported `const` value read by an exported function of its module, in
//! the body or as a default parameter (#18431, change-case `titleCase`'s
//! `SMALL_WORDS`). Another module may import and mutate an exported value,
//! and a default parameter aliases it, so it is never a followable value node
//! (#13592 B2). Its reader is a closure entry instead: a test that calls the
//! reader reads `static_unknown`, never the confident `no_static_path` and
//! never `exposed` or `weakly_exposed`.

use super::*;

const SMALL_LINE: &str = "export const SMALL = new Set([\"a\", \"an\"]);";
const BODY_READER: &str =
    "export function title(input: string): boolean {\n  return SMALL.has(input);\n}\n";
const DEFAULT_READER: &str = "export function title(input: string, small = SMALL): boolean {\n  return small.has(input);\n}\n";
const OPTIONS_READER: &str = "export function title(input: string, options: { small?: Set<string> } = {}): boolean {\n  const { small = SMALL } = options;\n  return small.has(input);\n}\n";
const EXACT_TEST: &str = "import { it, expect } from 'vitest';\nimport { title } from '../src/c';\n\nit('keeps small words', () => {\n  expect(title('a')).toBe(true);\n});\n";

fn source(reader: &str) -> String {
    format!("{SMALL_LINE}\n{reader}")
}

fn small_entries(source: &str) -> Vec<(String, bool)> {
    extract_owners(Path::new("src/c.ts"), source)
        .into_iter()
        .find(|candidate| candidate.name == "SMALL")
        .map(|candidate| {
            candidate
                .module_entries
                .into_iter()
                .map(|entry| (entry.name, entry.closure))
                .collect()
        })
        .unwrap_or_default()
}

fn small_finding(label: &str, source: &str, test: &str) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/c.ts"), source)?;
    ts_write_file(&root.join("tests/c.test.ts"), test)?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/c.ts", &[(1, SMALL_LINE)])],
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
                .is_some_and(|owner| owner.0.ends_with("::SMALL"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `SMALL`"))
}

#[test]
fn every_reader_shape_is_a_closure_entry() {
    for (label, reader) in [
        ("body", BODY_READER),
        ("default parameter", DEFAULT_READER),
        ("destructured option default", OPTIONS_READER),
    ] {
        assert_eq!(
            small_entries(&source(reader)),
            [("title".to_string(), true)],
            "{label}"
        );
    }
}

#[test]
fn a_called_reader_reads_unknown_never_a_credit() -> Result<(), String> {
    let weak = EXACT_TEST.replace(".toBe(true)", ".toBeDefined()");
    for (label, reader) in [
        ("body", BODY_READER),
        ("default", DEFAULT_READER),
        ("options", OPTIONS_READER),
    ] {
        for (oracle, test) in [("exact", EXACT_TEST), ("weak", weak.as_str())] {
            let finding = small_finding(&format!("exported-{oracle}"), &source(reader), test)?;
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
fn an_uncalled_reader_keeps_no_static_path() -> Result<(), String> {
    let other = "import { it, expect } from 'vitest';\nimport { other } from '../src/other';\n\nit('x', () => {\n  expect(other()).toBe(1);\n});\n";
    let finding = small_finding("exported-uncalled", &source(DEFAULT_READER), other)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert!(finding.related_tests.is_empty());
    // Not exported: an alias through a default parameter is no read-only
    // use, so the reader is a closure entry here too (#18675).
    let unexported = source(DEFAULT_READER).replacen("export const SMALL", "const SMALL", 1);
    assert_eq!(small_entries(&unexported), [("title".to_string(), true)]);
    Ok(())
}

#[test]
fn a_reader_the_module_does_not_export_relates_nothing() {
    let private = source(BODY_READER).replace("export function title", "function title");
    assert!(small_entries(&private).is_empty());
}

#[test]
fn a_shadowing_binding_or_a_member_of_the_same_name_relates_nothing() {
    for (label, reader) in [
        (
            "parameter",
            "export function title(input: string, SMALL: Set<string>): boolean {\n  return SMALL.has(input);\n}\n",
        ),
        (
            "local",
            "export function title(input: string): boolean {\n  const SMALL = new Set([\"x\"]);\n  return SMALL.has(input);\n}\n",
        ),
        (
            "member",
            "export function title(input: string, opts: { SMALL: Set<string> }): boolean {\n  return opts.SMALL.has(input);\n}\n",
        ),
    ] {
        assert!(small_entries(&source(reader)).is_empty(), "{label}");
    }
}

#[test]
fn an_export_list_keeps_the_read_only_value_rule() {
    // `export { SMALL }` is not an `export const`: the #13592 B2 value rule
    // still decides, as before this change.
    let listed = format!("{}\nexport {{ SMALL }};\n", source(BODY_READER)).replacen(
        "export const SMALL",
        "const SMALL",
        1,
    );
    let entries = small_entries(&listed);
    assert!(
        entries.iter().all(|(name, _)| name == "title"),
        "{entries:?}"
    );
}

#[test]
fn a_type_text_or_non_const_mention_relates_nothing() {
    for (label, text) in [
        (
            "type position",
            source(
                "export function title(input: typeof SMALL): boolean {\n  return input.size > 0;\n}\n",
            ),
        ),
        (
            "string and comment",
            source(
                "export function title(input: string): boolean {\n  // SMALL is read elsewhere\n  return input === \"SMALL\";\n}\n",
            ),
        ),
        (
            "export let",
            source(BODY_READER).replacen("export const SMALL", "export let SMALL", 1),
        ),
        (
            "export var",
            source(BODY_READER).replacen("export const SMALL", "export var SMALL", 1),
        ),
    ] {
        assert!(small_entries(&text).is_empty(), "{label}");
    }
}

#[test]
fn a_same_name_rebinding_in_the_module_fails_closed() {
    // A bare rebinding of the name anywhere in the module may make the
    // reader see another value, so the closure edge is removed rather than
    // kept: the finding falls back to `no_static_path`.
    let rebinding = format!(
        "{}export function reset(): number {{\n  let SMALL = 1;\n  SMALL = 2;\n  return SMALL;\n}}\n",
        source(BODY_READER)
    );
    assert!(small_entries(&rebinding).is_empty());
    // A mutation through the value is no rebinding: the reader stays a
    // closure entry, which never reads stronger than unknown.
    let mutated = format!(
        "{}export function add(word: string): void {{\n  SMALL.add(word);\n}}\n",
        source(BODY_READER)
    );
    let entries = small_entries(&mutated);
    assert!(
        entries
            .iter()
            .any(|(name, closure)| name == "title" && *closure),
        "{entries:?}"
    );
    assert!(entries.iter().all(|(_, closure)| *closure), "{entries:?}");
}
