//! Owners reached through an export of ANOTHER module (#13592, unjs/ufo): a
//! test calls `normalize` (module `b`), which calls `decodeThing` imported from
//! module `a`. The same-module caller chain never crossed an import, so the
//! owner read `no_static_path` though the test runs it. The chain now follows
//! the importer's binding through the existing import / re-export identity,
//! inside the same three-hop bound, and reads exactly like a same-module
//! entry: indirect reach, `static_unknown`, never `exposed`, no repair start.
//!
//! Every negative asserts its positive twin first, so the refusal is the
//! single changed element and not a parse or resolution accident.

use super::*;
use crate::analysis::language::typescript::related_tests::ReExportIndex;
use std::collections::HashMap;

mod commonjs;

#[path = "namespace_function_entries.rs"]
mod namespace_function_entries;

#[path = "static_class_imported_helpers.rs"]
mod static_class_imported_helpers;

const A: &str = "export function decodeThing(text: string): string {\n  return decodeURIComponent(text.replace(/%252F/g, \"%2F\"));\n}\n";
const A_LINE: &str = "  return decodeURIComponent(text.replace(/%252F/g, \"%2F\"));";
const B: &str = "import { decodeThing } from \"./a\";\nexport function normalize(p: string): string {\n  return \"/\" + decodeThing(p);\n}\n";
const B_TEST: &str = "import { describe, expect, test } from \"vitest\";\nimport { normalize } from \"../src/b\";\ndescribe(\"normalize\", () => {\n  test(\"decodes\", () => {\n    expect(normalize(\"a%252Fb\")).toBe(\"/a%2Fb\");\n  });\n});\n";

type Files<'a> = Vec<(&'a str, String)>;

fn base() -> Files<'static> {
    vec![
        ("src/a.ts", A.to_string()),
        ("src/b.ts", B.to_string()),
        ("tests/b.test.ts", B_TEST.to_string()),
    ]
}

fn with(mut files: Files<'static>, path: &'static str, source: String) -> Files<'static> {
    match files.iter_mut().find(|(name, _)| *name == path) {
        Some(file) => file.1 = source,
        None => files.push((path, source)),
    }
    files
}

fn finding_at(
    label: &str,
    files: &Files<'_>,
    changed_path: &str,
    changed_line: &str,
    owner: &str,
) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    let mut changed_source = None;
    for (path, source) in files {
        ts_write_file(&root.join(path), source)?;
        if *path == changed_path {
            changed_source = Some(source.as_str());
        }
    }
    let line = changed_source
        .and_then(|source| source.lines().position(|line| line == changed_line))
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: the changed line is missing from {changed_path}"))?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines(changed_path, &[(line, changed_line)])],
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

fn finding(label: &str, files: &Files<'_>) -> Result<Finding, String> {
    finding_at(label, files, "src/a.ts", A_LINE, "decodeThing")
}

fn relates_through_entry(finding: &Finding) -> bool {
    finding
        .related_tests
        .iter()
        .any(|test| test.relation_reason == Some(crate::domain::RelationReason::HelperOwnerCall))
}

/// The owners each non-test file parses to: fixture construction, asserted
/// before any downstream claim.
fn assert_parsed(label: &str, files: &Files<'_>, expected: &[(&str, &str)]) {
    for (path, name) in expected {
        let source = files
            .iter()
            .find(|(file, _)| file == path)
            .map(|(_, source)| source.as_str())
            .unwrap_or_default();
        assert!(
            extract_owners(Path::new(path), source)
                .iter()
                .any(|owner| owner.name == *name),
            "{label}: `{name}` must parse as an owner of {path}"
        );
    }
}

/// The cross-module entries `owner` of `owner_file` resolves to over `files`.
fn cross_entries(
    files: &Files<'_>,
    owner_file: &str,
    owner_name: &str,
) -> Vec<(String, u8, PathBuf)> {
    let workspace_files: Vec<PathBuf> = files.iter().map(|(path, _)| PathBuf::from(path)).collect();
    let sources: HashMap<PathBuf, String> = files
        .iter()
        .map(|(path, source)| (PathBuf::from(path), source.clone()))
        .collect();
    let index = ReExportIndex::build(&workspace_files, &sources, Path::new("."), None, |path| {
        path.starts_with("tests")
    });
    let source = files
        .iter()
        .find(|(path, _)| *path == owner_file)
        .map(|(_, source)| source.as_str())
        .unwrap_or_default();
    let Some(owner) = extract_owners(Path::new(owner_file), source)
        .into_iter()
        .find(|owner| owner.name == owner_name)
    else {
        return Vec::new();
    };
    let mut entries: Vec<(String, u8, PathBuf)> = index
        .cross_module_entries(&owner, None, None)
        .entries
        .into_iter()
        .map(|entry| {
            let file = entry.cross_module.map(|link| link.file).unwrap_or_default();
            (entry.name, entry.hops, file)
        })
        .collect();
    entries.sort();
    entries
}

fn assert_related(label: &str, files: &Files<'_>) -> Result<(), String> {
    let finding = finding(label, files)?;
    assert!(
        relates_through_entry(&finding),
        "{label}: the test reaches `decodeThing` through an importer, related: {:?}",
        finding.related_tests
    );
    assert_eq!(finding.ripr.reach.state, StageState::Yes, "{label}");
    // Indirect reach: never `exposed` however exact the oracle, unknown and
    // not an actionable gap.
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{label}");
    assert_eq!(
        finding.stop_reasons,
        [StopReason::PropagationEvidenceUnknown],
        "{label}"
    );
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("only through cross-module callers")),
        "{label}: missing: {:?}",
        finding.missing
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("repair_packet_ready: true")),
        "{label}: indirect reach never starts a repair: {:?}",
        finding.evidence
    );
    Ok(())
}

fn assert_no_static_path(label: &str, files: &Files<'_>) -> Result<(), String> {
    let finding = finding(label, files)?;
    assert!(
        !relates_through_entry(&finding),
        "{label}: no importer reach is established, related: {:?}",
        finding.related_tests
    );
    assert!(finds_no_call(&finding), "{label}: {:?}", finding.class);
    Ok(())
}

/// The positive twin must relate and the variant must not: the variant's single
/// changed element is the refusal.
fn assert_refused(label: &str, variant: &Files<'_>) -> Result<(), String> {
    assert_related(&format!("{label}-twin"), &base())?;
    assert_parsed(
        label,
        variant,
        &[("src/a.ts", "decodeThing"), ("src/b.ts", "normalize")],
    );
    assert_no_static_path(label, variant)
}

#[test]
fn an_imported_helper_relates_through_the_exported_caller() -> Result<(), String> {
    let files = base();
    assert_parsed(
        "w1",
        &files,
        &[("src/a.ts", "decodeThing"), ("src/b.ts", "normalize")],
    );
    assert_eq!(
        cross_entries(&files, "src/a.ts", "decodeThing"),
        [("normalize".to_string(), 1, PathBuf::from("src/b.ts"))]
    );
    assert_related("w1", &files)?;
    // The summary names the importer export the test calls.
    let finding = finding("w1-summary", &files)?;
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("(`normalize`)")),
        "missing: {:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_verified_importer_in_another_workspace_package_names_the_caller() -> Result<(), String> {
    const LINE: &str = "  if (price >= 100) return price - 10;";
    const OWNER: &str = "wscore/src/index.ts";
    let base = vec![
        ("package.json", r#"{"private":true,"workspaces":["app","wscore"]}"#.into()),
        ("wscore/package.json", r#"{"name":"wscore","exports":"./src/index.ts"}"#.into()),
        ("app/package.json", r#"{"name":"app","dependencies":{"wscore":"workspace:*"}}"#.into()),
        ("other/src/index.ts", "export function discount(price:number) { return price - 10; }".into()),
        (OWNER, format!("export function discount(price: number) {{\n{LINE}\n  return price;\n}}\n")),
        ("app/test/t.test.ts", "import {test,expect} from 'vitest';\nimport {checkout} from '../src/index.ts';\ntest('boundary', () => { expect(checkout(100)).toBe(90); });\n".into()),
    ];
    for (label, import, body, reachable) in [
        (
            "relative",
            "import {discount} from '../../wscore/src/index.ts';",
            "discount(price)",
            true,
        ),
        (
            "renamed",
            "import {discount as apply} from '../../wscore/src/index.ts';",
            "apply(price)",
            true,
        ),
        (
            "workspace-name",
            "import {discount} from 'wscore';",
            "discount(price)",
            true,
        ),
        (
            "unrelated-homonym",
            "import {discount} from '../../other/src/index.ts';",
            "discount(price)",
            false,
        ),
        ("independent", "", "price - 10", false),
        (
            "uncalled",
            "import {discount} from '../../wscore/src/index.ts';",
            "price - 10",
            false,
        ),
        (
            "unresolved",
            "import {discount} from 'unknown';",
            "discount(price)",
            false,
        ),
        (
            "namespace",
            "import * as score from '../../wscore/src/index.ts';",
            "score.discount(price)",
            false,
        ),
    ] {
        let files = with(
            base.clone(),
            "app/src/index.ts",
            format!("{import}\nexport function checkout(price: number) {{\n  return {body};\n}}\n"),
        );
        let finding = finding_at(label, &files, OWNER, LINE, "discount")?;
        if reachable {
            assert_eq!(finding.class, ExposureClass::StaticUnknown, "{label}");
            assert_eq!(finding.ripr.reach.state, StageState::Yes, "{label}");
            assert!(
                finding
                    .missing
                    .iter()
                    .any(|line| line.contains("only through cross-module callers (`checkout`)")),
                "{label}: {:?}",
                finding.missing
            );
        } else {
            assert!(!relates_through_entry(&finding), "{label}");
            if matches!(label, "independent" | "uncalled" | "unrelated-homonym") {
                assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
                assert!(finding.related_tests.is_empty(), "{label}");
            }
        }
    }
    Ok(())
}

#[test]
fn high_position_cross_package_entry_keeps_the_same_scope_when_recomputed() -> Result<(), String> {
    const OWNER: &str = "wscore/src/index.ts";
    let mut source = A.to_string();
    for index in 0..65 {
        source.push_str(&format!(
            "export function a{index:02}(p: string) {{ return decodeThing(p); }}\n"
        ));
    }
    let owner = extract_owners(Path::new(OWNER), &source)
        .into_iter()
        .find(|owner| owner.name == "decodeThing")
        .ok_or("missing decodeThing owner")?;
    assert_eq!(
        owner
            .module_entries
            .iter()
            .filter(|entry| entry.name.starts_with('a'))
            .count(),
        65
    );
    let files = vec![
        (
            "package.json",
            r#"{"private":true,"workspaces":["app","wscore"]}"#.into(),
        ),
        ("wscore/package.json", r#"{"name":"wscore"}"#.into()),
        ("app/package.json", r#"{"name":"app"}"#.into()),
        (OWNER, source),
        (
            "app/src/index.ts",
            B.replace("./a", "../../wscore/src/index.ts"),
        ),
        (
            "app/test/t.test.ts",
            r#"import {test, expect} from 'vitest';
import {normalize} from '../src/index.ts';
import {a00} from '../../wscore/src/index.ts';
test('decodes', () => {
  expect(a00('a')).toBe('a');
  expect(normalize('a%252Fb')).toBe('/a%2Fb!');
});
"#
            .into(),
        ),
    ];
    let finding = finding_at(
        "cross-package-mask-overflow",
        &files,
        OWNER,
        A_LINE,
        "decodeThing",
    )?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(
        finding
            .missing
            .iter()
            .any(|line| line.contains("only through cross-module callers (`normalize`)")),
        "{:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn a_barrel_import_of_the_exported_caller_relates() -> Result<(), String> {
    // w2: the test imports `normalize` from the package barrel; `b` still
    // imports the helper from `./a` directly.
    let files = with(
        with(
            base(),
            "src/index.ts",
            "export * from \"./a\";\nexport * from \"./b\";\n".to_string(),
        ),
        "tests/b.test.ts",
        B_TEST.replace("../src/b", "../src"),
    );
    assert_related("w2", &files)
}

#[test]
fn a_helper_imported_through_a_barrel_relates() -> Result<(), String> {
    let files = with(
        with(
            base(),
            "src/index.ts",
            "export * from \"./a\";\n".to_string(),
        ),
        "src/b.ts",
        B.replace("./a", "./index"),
    );
    assert_eq!(
        cross_entries(&files, "src/a.ts", "decodeThing"),
        [("normalize".to_string(), 1, PathBuf::from("src/b.ts"))]
    );
    assert_related("helper-via-barrel", &files)
}

#[test]
fn a_renamed_import_and_a_renamed_export_relate() -> Result<(), String> {
    let renamed_import = with(
        base(),
        "src/b.ts",
        "import { decodeThing as decode } from \"./a\";\nexport function normalize(p: string): string {\n  return \"/\" + decode(p);\n}\n"
            .to_string(),
    );
    assert_related("renamed-import", &renamed_import)?;
    let renamed_export = with(
        base(),
        "src/a.ts",
        format!(
            "function decodeThing(text: string): string {{\n{A_LINE}\n}}\nexport {{ decodeThing as decodeText }};\n"
        ),
    );
    let renamed_export = with(
        renamed_export,
        "src/b.ts",
        B.replace("{ decodeThing }", "{ decodeText }")
            .replace("decodeThing(p)", "decodeText(p)"),
    );
    assert_related("renamed-export", &renamed_export)
}

#[test]
fn a_default_import_of_the_helper_relates() -> Result<(), String> {
    let files = with(
        with(
            base(),
            "src/a.ts",
            A.replace("export function", "export default function"),
        ),
        "src/b.ts",
        B.replace("{ decodeThing }", "decodeThing"),
    );
    assert_related("default-import", &files)
}

#[test]
fn a_private_helper_of_the_imported_module_relates_through_its_export() -> Result<(), String> {
    // `normalize` -> `parseQuery` (import) -> `decodeThing` (same module):
    // two edges.
    let a = format!(
        "function decodeThing(text: string): string {{\n{A_LINE}\n}}\n\nexport function parseQuery(text: string): string {{\n  return decodeThing(text);\n}}\n"
    );
    let b = B
        .replace("{ decodeThing }", "{ parseQuery }")
        .replace("decodeThing(p)", "parseQuery(p)");
    let files = with(with(base(), "src/a.ts", a), "src/b.ts", b);
    assert_parsed(
        "private-helper",
        &files,
        &[("src/a.ts", "decodeThing"), ("src/b.ts", "normalize")],
    );
    assert_eq!(
        cross_entries(&files, "src/a.ts", "decodeThing"),
        [("normalize".to_string(), 2, PathBuf::from("src/b.ts"))]
    );
    assert_related("private-helper", &files)
}

#[test]
fn a_chain_across_three_modules_relates_within_the_bound() -> Result<(), String> {
    // test -> `entry` (c) -> `normalize` (b) -> `decodeThing` (a): two edges.
    let files = with(
        with(
            base(),
            "src/c.ts",
            "import { normalize } from \"./b\";\nexport function entry(p: string): string {\n  return normalize(p);\n}\n"
                .to_string(),
        ),
        "tests/b.test.ts",
        B_TEST
            .replace("../src/b", "../src/c")
            .replace("normalize", "entry"),
    );
    assert_eq!(
        cross_entries(&files, "src/a.ts", "decodeThing"),
        [
            ("entry".to_string(), 2, PathBuf::from("src/c.ts")),
            ("normalize".to_string(), 1, PathBuf::from("src/b.ts")),
        ]
    );
    assert_related("three-modules", &files)
}

#[test]
fn the_chain_is_bounded_to_three_call_edges() -> Result<(), String> {
    // normalize -> one -> two -> decodeThing is three edges: related.
    let three = "import { decodeThing } from \"./a\";\nfunction two(p: string): string {\n  return decodeThing(p);\n}\nfunction one(p: string): string {\n  return two(p);\n}\nexport function normalize(p: string): string {\n  return \"/\" + one(p);\n}\n".to_string();
    let files = with(base(), "src/b.ts", three.clone());
    assert_eq!(
        cross_entries(&files, "src/a.ts", "decodeThing"),
        [("normalize".to_string(), 3, PathBuf::from("src/b.ts"))]
    );
    assert_related("three-edges", &files)?;
    // One more same-module hop is four edges: refused.
    let four = three
        .replace(
            "function one(p: string): string {\n  return two(p);\n}",
            "function one(p: string): string {\n  return extra(p);\n}\nfunction extra(p: string): string {\n  return two(p);\n}",
        );
    let files = with(base(), "src/b.ts", four);
    assert!(cross_entries(&files, "src/a.ts", "decodeThing").is_empty());
    assert_refused("four-edges", &files)
}

#[test]
fn a_chain_longer_than_three_edges_across_modules_is_refused() -> Result<(), String> {
    // test -> entry (c) -> normalize (b) -> decodeThing (a) with `normalize`
    // reaching the helper through two private hops: 1 + 1 + 2 = four edges.
    let b = "import { decodeThing } from \"./a\";\nfunction two(p: string): string {\n  return decodeThing(p);\n}\nfunction one(p: string): string {\n  return two(p);\n}\nexport function normalize(p: string): string {\n  return one(p);\n}\n";
    let files = with(
        with(
            with(base(), "src/b.ts", b.to_string()),
            "src/c.ts",
            "import { normalize } from \"./b\";\nexport function entry(p: string): string {\n  return normalize(p);\n}\n"
                .to_string(),
        ),
        "tests/b.test.ts",
        B_TEST
            .replace("../src/b", "../src/c")
            .replace("normalize", "entry"),
    );
    let names: Vec<String> = cross_entries(&files, "src/a.ts", "decodeThing")
        .into_iter()
        .map(|(name, _, _)| name)
        .collect();
    assert_eq!(names, ["normalize"], "`entry` is the fourth edge");
    assert_refused("long-chain", &files)
}

#[test]
fn a_shadowed_helper_name_is_refused() -> Result<(), String> {
    // A parameter, a local binding and an inner function each rebind the name.
    for (label, b) in [
        (
            "shadow-param",
            "import { decodeThing } from \"./a\";\nexport function normalize(p: string, decodeThing: (s: string) => string): string {\n  return \"/\" + decodeThing(p);\n}\n",
        ),
        (
            "shadow-local",
            "import { decodeThing } from \"./a\";\nexport function normalize(p: string): string {\n  const decodeThing = (s: string) => s;\n  return \"/\" + decodeThing(p);\n}\n",
        ),
        (
            "shadow-inner-function",
            "import { decodeThing } from \"./a\";\nexport function normalize(p: string): string {\n  function decodeThing(s: string) { return s; }\n  return \"/\" + decodeThing(p);\n}\n",
        ),
        (
            "shadow-callback-param",
            "import { decodeThing } from \"./a\";\nexport function normalize(p: string): string {\n  return [p].map((decodeThing) => decodeThing(p)).join(\"\");\n}\n",
        ),
    ] {
        assert_refused(label, &with(base(), "src/b.ts", b.to_string()))?;
    }
    Ok(())
}

#[test]
fn a_same_named_helper_from_an_unrelated_module_is_refused() -> Result<(), String> {
    // `b` calls the `decodeThing` of `other`, not the changed one of `a`.
    let files = with(
        with(
            base(),
            "src/other.ts",
            "export function decodeThing(text: string): string {\n  return text;\n}\n".to_string(),
        ),
        "src/b.ts",
        B.replace("./a", "./other"),
    );
    assert!(cross_entries(&files, "src/a.ts", "decodeThing").is_empty());
    assert_refused("unrelated-module", &files)?;
    // The unrelated module's own helper IS reached through `normalize`.
    assert_eq!(
        cross_entries(&files, "src/other.ts", "decodeThing"),
        [("normalize".to_string(), 1, PathBuf::from("src/b.ts"))]
    );
    Ok(())
}

#[test]
fn an_ambiguous_star_export_fails_closed() -> Result<(), String> {
    // Two star sources export `decodeThing` with different bindings.
    let files = with(
        with(
            with(
                base(),
                "src/other.ts",
                "export function decodeThing(text: string): string {\n  return text;\n}\n"
                    .to_string(),
            ),
            "src/barrel.ts",
            "export * from \"./a\";\nexport * from \"./other\";\n".to_string(),
        ),
        "src/b.ts",
        B.replace("./a", "./barrel"),
    );
    assert!(cross_entries(&files, "src/a.ts", "decodeThing").is_empty());
    assert_refused("ambiguous-star", &files)
}

#[test]
fn a_mocked_module_on_the_chain_is_refused() -> Result<(), String> {
    // The importer's callee, the importer itself and a barrel in between each
    // replace the code the chain runs; the twin without the mock relates.
    let mocked_helper = B_TEST.replace("describe(", "vi.mock(\"../src/a\");\ndescribe(");
    assert_refused(
        "mock-helper-module",
        &with(base(), "tests/b.test.ts", mocked_helper),
    )?;
    let mocked_importer = B_TEST.replace("describe(", "vi.mock(\"../src/b\");\ndescribe(");
    assert_refused(
        "mock-importer-module",
        &with(base(), "tests/b.test.ts", mocked_importer),
    )?;
    let barrel = with(
        with(
            base(),
            "src/index.ts",
            "export * from \"./a\";\n".to_string(),
        ),
        "src/b.ts",
        B.replace("./a", "./index"),
    );
    assert_related("mock-barrel-twin", &barrel)?;
    let mocked_barrel = with(
        barrel,
        "tests/b.test.ts",
        B_TEST.replace("describe(", "vi.mock(\"../src/index\");\ndescribe("),
    );
    let finding = finding("mock-barrel", &mocked_barrel)?;
    assert!(
        !relates_through_entry(&finding),
        "{:?}",
        finding.related_tests
    );
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn a_fabricating_spy_on_the_chain_is_refused() -> Result<(), String> {
    let spied = "import { describe, expect, test, vi } from \"vitest\";\nimport * as a from \"../src/a\";\nimport { normalize } from \"../src/b\";\ndescribe(\"normalize\", () => {\n  test(\"decodes\", () => {\n    vi.spyOn(a, \"decodeThing\").mockReturnValue(\"a/b\");\n    expect(normalize(\"a%252Fb\")).toBe(\"/a/b\");\n  });\n});\n";
    assert_refused("spy", &with(base(), "tests/b.test.ts", spied.to_string()))
}

#[test]
fn a_fabricating_spy_on_a_renamed_export_is_refused() -> Result<(), String> {
    // `b.ts` binds the owner through its renamed export `decodeText`; a test
    // that fabricates `decodeText` never runs `decodeThing`.
    let renamed = with(
        with(
            base(),
            "src/a.ts",
            format!("{A}export {{ decodeThing as decodeText }};\n"),
        ),
        "src/b.ts",
        "import { decodeText } from \"./a\";\nexport function normalize(p: string): string {\n  return \"/\" + decodeText(p);\n}\n"
            .to_string(),
    );
    assert_related("renamed-twin", &renamed)?;
    let spied = "import { describe, expect, test, vi } from \"vitest\";\nimport * as a from \"../src/a\";\nimport { normalize } from \"../src/b\";\ndescribe(\"normalize\", () => {\n  test(\"decodes\", () => {\n    vi.spyOn(a, \"decodeText\").mockReturnValue(\"a/b\");\n    expect(normalize(\"a%252Fb\")).toBe(\"/a/b\");\n  });\n});\n";
    assert_refused(
        "renamed-spy",
        &with(renamed, "tests/b.test.ts", spied.to_string()),
    )
}

#[test]
fn a_dynamic_or_computed_call_is_refused() -> Result<(), String> {
    for (label, body) in [
        (
            "alias-then-call",
            "  const fn = decodeThing;\n  return \"/\" + fn(p);",
        ),
        ("dot-call", "  return \"/\" + decodeThing.call(null, p);"),
        (
            "computed-lookup",
            "  return \"/\" + ({ decodeThing })[\"decodeThing\"](p);",
        ),
        (
            "passed-as-value",
            "  return [p].map(decodeThing).join(\"\");",
        ),
        (
            "reassigned",
            "  decodeThing = (s: string) => s;\n  return \"/\" + decodeThing(p);",
        ),
    ] {
        let b = format!(
            "import {{ decodeThing }} from \"./a\";\nexport function normalize(p: string): string {{\n{body}\n}}\n"
        );
        assert_refused(label, &with(base(), "src/b.ts", b))?;
    }
    Ok(())
}

#[test]
fn a_name_that_is_only_mentioned_is_refused() -> Result<(), String> {
    for (label, b) in [
        (
            "module-level-mention",
            "import { decodeThing } from \"./a\";\nexport const names = [decodeThing];\nexport function normalize(p: string): string {\n  return \"/\" + p;\n}\n",
        ),
        (
            "string-mention",
            "import { decodeThing } from \"./a\";\nexport function normalize(p: string): string {\n  return \"/decodeThing\" + p;\n}\n",
        ),
        (
            "comment-mention",
            "import { decodeThing } from \"./a\";\nexport function normalize(p: string): string {\n  // decodeThing is applied by the caller\n  return \"/\" + p;\n}\n",
        ),
    ] {
        assert_refused(label, &with(base(), "src/b.ts", b.to_string()))?;
    }
    Ok(())
}

#[test]
fn a_namespace_import_of_the_helper_module_is_not_followed() -> Result<(), String> {
    let b = "import * as a from \"./a\";\nexport function normalize(p: string): string {\n  return \"/\" + a.decodeThing(p);\n}\n";
    assert_refused("namespace-import", &with(base(), "src/b.ts", b.to_string()))
}

#[test]
fn a_helper_no_tested_export_reaches_is_refused() -> Result<(), String> {
    // The test calls an export of `b` that never reaches the helper; the
    // export that does has no test.
    let b = format!("{B}export function other(p: string): string {{\n  return p.trim();\n}}\n");
    let test = B_TEST
        .replace("{ normalize }", "{ other }")
        .replace("normalize(", "other(");
    let files = with(with(base(), "src/b.ts", b), "tests/b.test.ts", test);
    assert_parsed(
        "unreached",
        &files,
        &[("src/a.ts", "decodeThing"), ("src/b.ts", "other")],
    );
    assert_no_static_path("unreached", &files)
}

#[test]
fn an_importer_that_only_a_type_import_names_is_refused() -> Result<(), String> {
    let b = "import type { decodeThing } from \"./a\";\nexport function normalize(p: string): string {\n  return \"/\" + p;\n}\n";
    assert_refused("type-import", &with(base(), "src/b.ts", b.to_string()))
}

#[test]
fn a_direct_owner_test_keeps_its_own_verdict_beside_the_importer_test() -> Result<(), String> {
    // The direct test's weak oracle decides; the importer test's exact value
    // must not lend it strength (the entry reach is only admitted when no test
    // calls the owner itself).
    let direct = "import { describe, expect, test } from \"vitest\";\nimport { decodeThing } from \"../src/a\";\ndescribe(\"decodeThing\", () => {\n  test(\"runs\", () => {\n    expect(decodeThing(\"a\")).toBeDefined();\n  });\n});\n";
    let files = with(base(), "tests/a.test.ts", direct.to_string());
    let finding = finding("direct-beside-importer", &files)?;
    assert!(
        !relates_through_entry(&finding),
        "related: {:?}",
        finding.related_tests
    );
    assert_ne!(finding.class, ExposureClass::Exposed);
    assert_ne!(finding.class, ExposureClass::NoStaticPath);
    Ok(())
}

#[test]
fn a_weak_oracle_behind_an_importer_is_unknown_not_an_actionable_gap() -> Result<(), String> {
    // Same-module entry reach with a weak oracle reads `weakly_exposed`;
    // reach two modules removed is unknown whatever the oracle.
    let weak = B_TEST.replace(
        "expect(normalize(\"a%252Fb\")).toBe(\"/a%2Fb\");",
        "expect(normalize(\"a%252Fb\")).toBeDefined();",
    );
    let files = with(base(), "tests/b.test.ts", weak);
    let finding = finding("weak-oracle", &files)?;
    assert!(
        relates_through_entry(&finding),
        "related: {:?}",
        finding.related_tests
    );
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("repair_packet_ready: true")),
        "evidence: {:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn outbound_calls_are_persisted_with_the_file_facts() {
    // The workspace-level resolution never re-parses an importer: its
    // outbound calls ride in the cached export facts.
    let facts =
        extraction_cache::export_facts_cached(Path::new("src/b.ts"), B, Path::new("."), None)
            .unwrap_or_default();
    let calls: Vec<(String, Vec<String>)> = facts
        .outbound_calls
        .iter()
        .map(|call| {
            (
                call.import.local.clone(),
                call.entries
                    .iter()
                    .map(|entry| entry.name.clone())
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        calls,
        [("decodeThing".to_string(), vec!["normalize".to_string()])]
    );
    let json = serde_json::to_string(&facts).unwrap_or_default();
    let round: ModuleExportFacts = serde_json::from_str(&json).unwrap_or_default();
    assert_eq!(round, facts);
}

/// `count` importer modules `src/mK.ts`, each exporting `getK` that calls
/// `decodeThing`, with one test per importer calling its `getK`.
fn fan_in(count: usize) -> Files<'static> {
    let mut files: Files<'static> = vec![("src/a.ts", A.to_string())];
    for k in 0..count {
        let module: &'static str = Box::leak(format!("src/m{k}.ts").into_boxed_str());
        let test: &'static str = Box::leak(format!("tests/m{k}.test.ts").into_boxed_str());
        files.push((
            module,
            format!(
                "import {{ decodeThing }} from \"./a\";\nexport function get{k}(p: string): string {{\n  return decodeThing(p) + \"{k}\";\n}}\n"
            ),
        ));
        files.push((
            test,
            format!(
                "import {{ expect, test }} from \"vitest\";\nimport {{ get{k} }} from \"../src/m{k}\";\ntest(\"get{k}\", () => {{\n  expect(get{k}(\"a%252Fb\")).toBe(\"a%2Fb{k}\");\n}});\n"
            ),
        ));
    }
    files
}

#[test]
fn fan_in_up_to_the_limit_relates_through_every_importer() -> Result<(), String> {
    let files = fan_in(MAX_CROSS_MODULE_ENTRIES);
    assert_parsed(
        "fan-in-at-limit",
        &files,
        &[("src/a.ts", "decodeThing"), ("src/m0.ts", "get0")],
    );
    assert_eq!(
        cross_entries(&files, "src/a.ts", "decodeThing").len(),
        MAX_CROSS_MODULE_ENTRIES
    );
    let finding = finding("fan-in-at-limit", &files)?;
    assert!(
        relates_through_entry(&finding),
        "related: {:?}",
        finding.related_tests
    );
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    Ok(())
}

#[test]
fn fan_in_past_the_limit_follows_no_importer_and_says_so() -> Result<(), String> {
    // The twin one importer smaller relates (above); one more and no importer
    // is followed, so the relation scan never grows with the importer count.
    let files = fan_in(MAX_CROSS_MODULE_ENTRIES + 1);
    assert_parsed(
        "fan-in-past-limit",
        &files,
        &[("src/a.ts", "decodeThing"), ("src/m0.ts", "get0")],
    );
    assert!(cross_entries(&files, "src/a.ts", "decodeThing").is_empty());
    let finding = finding("fan-in-past-limit", &files)?;
    assert_fan_in_limited("fan-in-past-limit", &finding);
    Ok(())
}

/// An owner over the fan-in limit with no other relation: unknown, not the
/// confident negative `no_static_path`, with the limit as the lead line and
/// its own summary and next step, and no repair start.
fn assert_fan_in_limited(label: &str, finding: &Finding) {
    assert!(
        finding.related_tests.is_empty(),
        "{label}: related: {:?}",
        finding.related_tests
    );
    assert_eq!(finding.class, ExposureClass::StaticUnknown, "{label}");
    assert_eq!(finding.ripr.reach.state, StageState::Unknown, "{label}");
    // #18376: unmodeled reach, not an assertion in an unresolved callback.
    assert_eq!(
        finding.stop_reasons,
        vec![crate::domain::StopReason::TransitiveReachUnresolved],
        "{label}"
    );
    assert_eq!(
        finding.ripr.reveal.observe.state,
        StageState::Unknown,
        "{label}"
    );
    assert_eq!(
        finding.ripr.reveal.discriminate.state,
        StageState::Unknown,
        "{label}"
    );
    assert!(
        finding
            .missing
            .first()
            .is_some_and(|line| line.contains("past the limit ripr follows")),
        "{label}: the limit leads the missing lines: {:?}",
        finding.missing
    );
    assert!(
        !finding
            .missing
            .iter()
            .any(|line| line.contains("No statically linked test call")),
        "{label}: no confident negative: {:?}",
        finding.missing
    );
    assert!(
        finding
            .ripr
            .reveal
            .discriminate
            .summary
            .contains("past the limit ripr follows, so reach through them was not checked"),
        "{label}: {}",
        finding.ripr.reveal.discriminate.summary
    );
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains("reach through them was not checked")
                && step.contains("No repair packet is emitted")),
        "{label}: {:?}",
        finding.recommended_next_step
    );
    assert!(
        !finding
            .evidence
            .iter()
            .any(|line| line.contains("repair_packet_ready: true")),
        "{label}: evidence: {:?}",
        finding.evidence
    );
}

const A_DELETED: &str = "  text = text.trim();";
const A_AFTER_DELETE: &str = "export function decodeThing(text: string): string {\n  return decodeURIComponent(text.replace(/%252F/g, \"%2F\"));\n}\n";

/// A deletion-only change to `decodeThing` (old line 2 removed).
fn deletion_finding(label: &str, files: &Files<'_>) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    for (path, source) in files {
        ts_write_file(&root.join(path), source)?;
    }
    let deleted = ChangedFile {
        path: PathBuf::from("src/a.ts"),
        added_lines: Vec::new(),
        removed_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2,
            text: A_DELETED.to_string(),
            new_side_line: 2,
        }],
    };
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[deleted],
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
                .is_some_and(|owner| owner.0.ends_with("::decodeThing"))
        })
        .ok_or_else(|| format!("{label}: expected a deleted-line finding for `decodeThing`"))
}

#[test]
fn a_deletion_only_change_keeps_the_fan_in_limit() -> Result<(), String> {
    // The deleted-line pass builds the owner context on its own path; it must
    // carry the limit like the added-line pass. Twin at the limit relates.
    let at_limit = with(
        fan_in(MAX_CROSS_MODULE_ENTRIES),
        "src/a.ts",
        A_AFTER_DELETE.to_string(),
    );
    let twin = deletion_finding("fan-in-delete-at-limit", &at_limit)?;
    assert!(
        relates_through_entry(&twin),
        "related: {:?}",
        twin.related_tests
    );
    assert_eq!(twin.class, ExposureClass::StaticUnknown);
    let past = with(
        fan_in(MAX_CROSS_MODULE_ENTRIES + 1),
        "src/a.ts",
        A_AFTER_DELETE.to_string(),
    );
    assert_parsed(
        "fan-in-delete-past-limit",
        &past,
        &[("src/a.ts", "decodeThing"), ("src/m0.ts", "get0")],
    );
    let finding = deletion_finding("fan-in-delete-past-limit", &past)?;
    assert_fan_in_limited("fan-in-delete-past-limit", &finding);
    Ok(())
}

#[test]
fn mixed_same_module_and_cross_module_reach_names_both() -> Result<(), String> {
    // One test reaches `decodeThing` through a same-module export of `a`, the
    // other through `normalize` in `b`: neither scope alone describes it.
    let a = format!(
        "{A}export function viaA(p: string): string {{\n  return decodeThing(p) + \"!\";\n}}\n"
    );
    let a_test = "import { expect, test } from \"vitest\";\nimport { viaA } from \"../src/a\";\ntest(\"viaA\", () => {\n  expect(viaA(\"a%252Fb\")).toBe(\"a%2Fb!\");\n});\n";
    let files = with(
        with(base(), "src/a.ts", a),
        "tests/a.test.ts",
        a_test.to_string(),
    );
    assert_parsed(
        "mixed-reach",
        &files,
        &[
            ("src/a.ts", "decodeThing"),
            ("src/a.ts", "viaA"),
            ("src/b.ts", "normalize"),
        ],
    );
    let finding = finding("mixed-reach", &files)?;
    assert_eq!(
        finding.related_tests.len(),
        2,
        "{:?}",
        finding.related_tests
    );
    assert!(relates_through_entry(&finding));
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert!(
        finding.missing.iter().any(|line| line
            .contains("only through same-module or cross-module callers (`normalize`, `viaA`)")),
        "missing: {:?}",
        finding.missing
    );
    let wording =
        "same-module callers or exported functions of other modules that import and call it";
    assert!(
        finding.ripr.reveal.discriminate.summary.contains(wording),
        "{}",
        finding.ripr.reveal.discriminate.summary
    );
    assert!(
        finding
            .recommended_next_step
            .as_deref()
            .is_some_and(|step| step.contains(wording)),
        "{:?}",
        finding.recommended_next_step
    );
    let text = format!("{finding:?}");
    assert!(
        !text.contains("only through a same-module caller"),
        "{text}"
    );
    assert!(
        !text.contains("only through same-module callers ("),
        "{text}"
    );
    Ok(())
}

#[test]
fn the_reached_entry_mask_refuses_a_position_it_cannot_hold() {
    use crate::analysis::language::typescript::related_tests::entry_position_mask;
    assert_eq!(entry_position_mask(&[]), Some(0));
    assert_eq!(entry_position_mask(&[0, 63]), Some(1 | (1u64 << 63)));
    // Position 64 does not fit: no truncated set, the consumer recomputes.
    assert_eq!(entry_position_mask(&[64]), None);
    assert_eq!(entry_position_mask(&[0, 64]), None);
}

#[test]
fn cross_module_reach_wording_names_the_other_module() -> Result<(), String> {
    let finding = finding("wording", &base())?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    let text = format!("{finding:?}");
    assert!(
        text.contains("an exported function of another module that imports and calls it"),
        "{text}"
    );
    assert!(
        !text.contains("only through a same-module caller"),
        "{text}"
    );
    Ok(())
}

/// The caller `normalize` with `body` in place of its single statement.
fn normalize_with(body: &str) -> Files<'static> {
    with(
        base(),
        "src/b.ts",
        format!(
            "import {{ decodeThing }} from \"./a\";\nexport function normalize(p: string): string {{\n{body}\n}}\n"
        ),
    )
}

#[test]
fn a_comment_or_literal_mention_beside_a_bare_call_keeps_the_edge() -> Result<(), String> {
    // #18983 (unjs/radix3 `findRoute`: `(see \`getMatchParams\`)`): a word in
    // a comment or literal body is no binding use, so the bare call still
    // reads exactly like the comment-free twin.
    assert_related("comment-free-twin", &base())?;
    for (label, body) in [
        (
            "line-comment",
            "  // the decoding comes from a helper (see `decodeThing`)\n  return \"/\" + decodeThing(p);",
        ),
        (
            "trailing-line-comment",
            "  return \"/\" + decodeThing(p); // decodeThing = identity in tests",
        ),
        (
            "block-comment",
            "  /* decodeThing, not decodeURI */\n  return \"/\" + decodeThing(p);",
        ),
        (
            "jsdoc-block-comment",
            "  /**\n   * @see decodeThing\n   */\n  return \"/\" + decodeThing(p);",
        ),
        (
            "string-literal",
            "  const why = \"decodeThing\";\n  return \"/\" + decodeThing(p) + why.slice(0, 0);",
        ),
        (
            "template-literal",
            "  const why = `via decodeThing for ${p.length}`;\n  return \"/\" + decodeThing(p) + why.slice(0, 0);",
        ),
        (
            // A synchronous array-method reference beside a bare call already
            // keeps the edge without the comment; the comment changes nothing.
            "array-method-reference-after-comment",
            "  // see `decodeThing`\n  return [p].map(decodeThing).join(\"\") + decodeThing(p);",
        ),
    ] {
        assert_related(label, &normalize_with(body))?;
    }
    Ok(())
}

#[test]
fn a_real_non_call_use_beside_a_comment_mention_is_still_refused() -> Result<(), String> {
    // Masking removes only comment and literal bodies: a value use in code,
    // including inside a template interpolation, still drops the edge.
    for (label, body) in [
        (
            "deferred-value-after-comment",
            "  // see `decodeThing`\n  void Promise.resolve(p).then(decodeThing);\n  return \"/\" + decodeThing(p);",
        ),
        (
            "assigned-after-comment",
            "  /* decodeThing */\n  const fn = decodeThing;\n  return \"/\" + fn(p) + decodeThing(p);",
        ),
        (
            "template-interpolation-value",
            "  const tag = `${String(decodeThing)}`;\n  return tag + decodeThing(p);",
        ),
        (
            // The division-only mask reads `/"/` as a string start and would
            // hide the rest of the line; the regex-aware mask still sees the
            // alias, and both masks must agree.
            "alias-after-a-quote-in-a-regex",
            "  const q = /\"/; const fn = decodeThing;\n  return \"/\" + fn(p).replace(q, \"\") + decodeThing(p);",
        ),
    ] {
        assert_refused(label, &normalize_with(body))?;
    }
    Ok(())
}

/// #18993: two callers that are the default exports of their modules both
/// carry the entry name `default`, so the reach summary printed
/// "(`default`, `default`)" and told neither the file nor the function. Each
/// is now named by the file that exports it; a named export keeps its name.
#[test]
fn default_export_callers_are_named_by_their_file() -> Result<(), String> {
    const OWNER_SOURCE: &str = "export default function v35(version: number, value: string): string {\n  if (value.length > 3) {\n    return value + version;\n  }\n  return value;\n}\n";
    const OWNER_LINE: &str = "  if (value.length > 3) {";
    let caller = |version: &str| {
        format!(
            "import v35 from \"./v35\";\nexport default function (value: string): string {{\n  return v35({version}, value);\n}}\n"
        )
    };
    let files: Files<'static> = vec![
        ("src/v35.ts", OWNER_SOURCE.to_string()),
        ("src/v3.ts", caller("0x30")),
        ("src/v5.ts", caller("0x50")),
        (
            "tests/v.test.ts",
            "import { expect, test } from \"vitest\";\nimport v3 from \"../src/v3\";\nimport v5 from \"../src/v5\";\ntest(\"v3\", () => {\n  expect(v3(\"abcd\")).toBe(\"abcd48\");\n});\ntest(\"v5\", () => {\n  expect(v5(\"abcd\")).toBe(\"abcd80\");\n});\n"
                .to_string(),
        ),
    ];
    let finding = finding_at(
        "default-export-callers",
        &files,
        "src/v35.ts",
        OWNER_LINE,
        "v35",
    )?;
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    let summary = finding
        .missing
        .iter()
        .find(|line| line.contains("only through cross-module callers"))
        .ok_or_else(|| format!("no reach summary: {:?}", finding.missing))?;
    assert!(
        summary.contains(
            "only through cross-module callers (the default export of `src/v3.ts`, the default export of `src/v5.ts`)"
        ),
        "{summary}"
    );
    assert!(!summary.contains("`default`"), "{summary}");

    // A named export of another module still prints its own name.
    let named = finding_at(
        "named-export-caller",
        &base(),
        "src/a.ts",
        A_LINE,
        "decodeThing",
    )?;
    assert!(
        named
            .missing
            .iter()
            .any(|line| line.contains("only through cross-module callers (`normalize`)")),
        "{:?}",
        named.missing
    );

    // A static method named `default` on an exported class is called on the
    // class, not as the file's default export: it keeps its name.
    let static_member = finding_at(
        "static-method-named-default",
        &with(
            with(
                base(),
                "src/b.ts",
                "import { decodeThing as decode } from './a';\nexport class Codec {\n  static default(p: string) { return decode(p); }\n}\n"
                    .to_string(),
            ),
            "tests/b.test.ts",
            "import { test, expect } from 'vitest';\nimport { Codec as C } from '../src/b';\ntest('decode', () => { expect(C.default('a%252Fb')).toBe('a/b'); });\n"
                .to_string(),
        ),
        "src/a.ts",
        A_LINE,
        "decodeThing",
    )?;
    assert!(
        static_member
            .missing
            .iter()
            .any(|line| line.contains("only through cross-module callers (`default`)")),
        "{:?}",
        static_member.missing
    );
    assert!(
        !static_member
            .missing
            .iter()
            .any(|line| line.contains("default export")),
        "{:?}",
        static_member.missing
    );
    Ok(())
}
