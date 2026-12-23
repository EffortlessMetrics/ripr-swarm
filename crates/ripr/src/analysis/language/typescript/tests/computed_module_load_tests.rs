//! A data-driven suite that loads its fixture modules by a computed path
//! (#18359, superstruct): `test/index.test.ts` lists a directory and runs
//! `await import(resolve(dir, name))`, and each fixture imports the struct
//! factory it exercises. No test relates the factory statically, so it read
//! the confident `no_static_path` with the analysis complete. An owner that a
//! module under the loading test's directory imports now reads unknown, with
//! the computed load named. Nothing relates a test or credits an oracle.
//!
//! Every negative changes one element of the positive layout.

use super::*;

const SIZE: &str = "export function size(n: number): number {\n  return n + 1;\n}\n";
const SIZE_LINE: &str = "  return n + 1;";
const INDEX: &str = "export * from \"./s\";\n";
const FIXTURE: &str = "import { size } from \"../../../src\";\nexport const Struct = size(1);\nexport const output = 2;\n";
const LOADER: &str = "import fs from \"fs\";\nimport { resolve } from \"path\";\nimport { expect, it } from \"vitest\";\nconst dir = resolve(__dirname, \"validation/size\");\nit(\"loads a fixture\", async () => {\n  const name = fs.readdirSync(dir)[0];\n  const module = await import(resolve(dir, name));\n  expect(module.Struct).toStrictEqual(module.output);\n});\n";

type Files = Vec<(&'static str, String)>;

fn base() -> Files {
    vec![
        ("src/s.ts", SIZE.to_string()),
        ("src/index.ts", INDEX.to_string()),
        ("test/validation/size/a.ts", FIXTURE.to_string()),
        ("test/index.test.ts", LOADER.to_string()),
    ]
}

fn with(mut files: Files, path: &'static str, source: String) -> Files {
    match files.iter_mut().find(|(name, _)| *name == path) {
        Some(file) => file.1 = source,
        None => files.push((path, source)),
    }
    files
}

fn without(files: Files, path: &str) -> Files {
    files
        .into_iter()
        .filter(|(name, _)| *name != path)
        .collect()
}

fn size_finding(label: &str, files: &Files) -> Result<Finding, String> {
    let root = ts_unique_tempdir(label)?;
    for (path, source) in files {
        ts_write_file(&root.join(path), source)?;
    }
    let line = SIZE
        .lines()
        .position(|line| line == SIZE_LINE)
        .map(|index| index + 1)
        .ok_or_else(|| format!("{label}: the changed line is missing"))?;
    let result = TypeScriptAdapter.analyze_diff(
        &ts_analysis_options(root.clone()),
        &OraclePolicy::default(),
        &[changed_with_lines("src/s.ts", &[(line, SIZE_LINE)])],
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
                .is_some_and(|owner| owner.0.ends_with("::size"))
        })
        .ok_or_else(|| format!("{label}: expected a finding for `size`"))
}

fn names_computed_load(finding: &Finding) -> bool {
    finding
        .missing
        .iter()
        .any(|line| line.contains("loads modules by a computed path"))
}

fn assert_confident_negative(label: &str, files: &Files) -> Result<(), String> {
    let finding = size_finding(label, files)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
    assert!(
        !names_computed_load(&finding),
        "{label}: {:?}",
        finding.missing
    );
    Ok(())
}

#[test]
fn an_owner_a_computed_load_may_reach_reads_unknown() -> Result<(), String> {
    let finding = size_finding("computed-load", &base())?;
    assert!(
        finding.related_tests.is_empty(),
        "{:?}",
        finding.related_tests
    );
    assert_eq!(finding.class, ExposureClass::StaticUnknown);
    assert_eq!(finding.ripr.reach.state, StageState::Unknown);
    let lead = finding.missing.first().cloned().unwrap_or_default();
    assert!(
        lead.contains("`test/index.test.ts` loads modules by a computed path (line 7)")
            && lead.contains("`test/validation/size/a.ts`")
            && lead.contains("imports `size`"),
        "{lead}"
    );
    assert!(
        !finding
            .missing
            .iter()
            .any(|line| line.contains("No statically linked test call")),
        "{:?}",
        finding.missing
    );
    // Its own summary, next step and stop reason, not the unresolved
    // assertion-callback arm's.
    let summary = &finding.ripr.reveal.discriminate.summary;
    assert!(
        summary.contains("loads modules by a computed path"),
        "{summary}"
    );
    assert!(!summary.contains("callback"), "{summary}");
    let step = finding.recommended_next_step.as_deref().unwrap_or_default();
    assert!(
        step.contains("loads modules by a computed path")
            && step.contains("No repair packet is emitted"),
        "{step}"
    );
    assert_eq!(
        finding.stop_reasons,
        vec![crate::domain::StopReason::TransitiveReachUnresolved]
    );
    Ok(())
}

#[test]
fn a_literal_load_keeps_the_confident_negative() -> Result<(), String> {
    assert_confident_negative(
        "literal-load",
        &with(
            base(),
            "test/index.test.ts",
            LOADER.replace(
                "import(resolve(dir, name))",
                "import(\"./validation/size/a\")",
            ),
        ),
    )
}

#[test]
fn a_loadable_module_that_imports_another_name_keeps_the_confident_negative() -> Result<(), String>
{
    let files = with(
        with(
            base(),
            "src/s.ts",
            format!("{SIZE}export function other(n: number): number {{\n  return n;\n}}\n"),
        ),
        "test/validation/size/a.ts",
        FIXTURE.replace("size", "other"),
    );
    assert_confident_negative("other-name", &files)
}

#[test]
fn an_importer_outside_the_loader_directory_keeps_the_confident_negative() -> Result<(), String> {
    let files = with(
        without(base(), "test/validation/size/a.ts"),
        "fixtures/size/a.ts",
        FIXTURE.replace("../../../src", "../../src"),
    );
    assert_confident_negative("outside-dir", &files)
}

#[test]
fn a_loader_at_the_workspace_root_keeps_the_confident_negative() -> Result<(), String> {
    let files = with(
        without(base(), "test/index.test.ts"),
        "index.test.ts",
        LOADER.replace("validation/size", "test/validation/size"),
    );
    assert_confident_negative("root-loader", &files)
}

#[test]
fn a_computed_load_without_a_file_listing_keeps_the_confident_negative() -> Result<(), String> {
    assert_confident_negative(
        "no-listing",
        &with(
            base(),
            "test/index.test.ts",
            LOADER.replace("fs.readdirSync(dir)[0]", "process.env.FIXTURE ?? \"a\""),
        ),
    )
}

#[test]
fn a_test_that_relates_the_owner_is_not_replaced() -> Result<(), String> {
    let files = with(
        base(),
        "test/s.test.ts",
        "import { expect, test } from \"vitest\";\nimport { size } from \"../src/s\";\ntest(\"size\", () => {\n  expect(size(1)).toBe(2);\n});\n".to_string(),
    );
    let finding = size_finding("related", &files)?;
    assert!(!finding.related_tests.is_empty());
    assert!(!names_computed_load(&finding), "{:?}", finding.missing);
    Ok(())
}
