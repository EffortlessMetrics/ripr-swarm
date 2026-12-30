#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::super::super::adapter::LanguageAdapter;
use super::super::bounded_read::{ts_file_read_limit, ts_workspace_read_budget};
use super::super::extraction_cache::reset_caches_for_test;
use super::super::fact_prefetch::with_workers;
use super::super::parse::parse_job_sink;
use super::super::tests::{ts_analysis_options, ts_unique_tempdir, ts_write_file};
use super::super::{ChangedFile, LanguageDiffResult, TypeScriptAdapter};
use super::{
    YARN_BUNDLE_CONTENT_SKIPPED_DETAIL_PREFIX, last_yarn_bundle_content_skipped_for_test,
    read_workspace_sources_with_yarn_bundle_skips,
};
use crate::analysis::OraclePolicy;
use crate::analysis::consumed_source::ConsumedRustSources;
use crate::analysis::diff::ChangedLine;
use crate::analysis_outcome::AnalysisLimitationKind;
use crate::config::is_yarn_committed_package_manager_path;
use crate::domain::ExposureClass;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const RELEASE_BUNDLE: &str = ".yarn/releases/yarn-4.0.0.cjs";
const NESTED_PLUGIN: &str = "packages/template/.yarn/plugins/plugin.cjs";
const PRODUCTION: &str = "src/value.ts";
const PRODUCTION_TEST: &str = "tests/value.test.ts";
const RUNNER_TEST: &str = "src/spec.runner.ts";

fn changed_with_lines(path: &str, lines: &[(usize, &str)]) -> ChangedFile {
    ChangedFile {
        path: PathBuf::from(path),
        added_lines: lines
            .iter()
            .map(|(line, text)| ChangedLine {
                line: *line,
                text: (*text).to_string(),
                new_side_line: *line,
            })
            .collect(),
        removed_lines: Vec::new(),
    }
}

fn large_bundle_source(label: &str) -> String {
    let mut source =
        format!("/* {label} */\nvar proto=Object.prototype;var loader=typeof require;\n");
    let quoted_chunk = "\"@yarnpkg/core\",";
    while source.len() < super::YARN_BUNDLE_CONTENT_SKIP_MIN_BYTES + 4_096 {
        source.push_str(quoted_chunk);
    }
    if source.ends_with(',') {
        source.pop();
    }
    source.push(';');
    source
}

fn distribution_bridge_to_release(release_file: &str) -> String {
    let mut source = large_bundle_source("bridge");
    source = format!("module.exports = require(\"./{release_file}\");\n{source}");
    source
}

fn write_fixture(
    root: &std::path::Path,
    production_body: &str,
    test_source: &str,
) -> Result<(), String> {
    ts_write_file(&root.join(PRODUCTION), production_body)?;
    ts_write_file(&root.join(PRODUCTION_TEST), test_source)?;
    ts_write_file(&root.join(RELEASE_BUNDLE), &large_bundle_source("release"))?;
    ts_write_file(&root.join(NESTED_PLUGIN), &large_bundle_source("plugin"))?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"yarn-skip-fixture\",\"private\":true}\n",
    )?;
    Ok(())
}

const DEFAULT_PRODUCTION: &str =
    "export function value(input: number): number {\n  return input + 1;\n}\n";

const DEFAULT_TEST: &str = "import { value } from \"../src/value\";\n\ntest(\"adds one\", () => {\n  expect(value(1)).toBe(2);\n});\n";

fn run_diff_in_root(
    root: &std::path::Path,
    changed: &[ChangedFile],
) -> Result<(LanguageDiffResult, u64), String> {
    let options = ts_analysis_options(root.to_path_buf());
    let (outcome, jobs) = parse_job_sink::count(|| {
        TypeScriptAdapter::analyze_diff_with_read_limits(
            &options,
            changed,
            ts_file_read_limit(),
            ts_workspace_read_budget(),
        )
    });
    outcome.map(|language| (language, jobs))
}

fn run_diff(label: &str, changed: &[ChangedFile]) -> Result<(LanguageDiffResult, u64), String> {
    let root = ts_unique_tempdir(label)?;
    write_fixture(&root, DEFAULT_PRODUCTION, DEFAULT_TEST)?;
    let outcome = run_diff_in_root(&root, changed);
    let _ = std::fs::remove_dir_all(&root);
    outcome
}

fn preview_path_digest(consumed: ConsumedRustSources, path: &str) -> Option<String> {
    let mut carrier = consumed;
    carrier.take_preview_sources().digest(Path::new(path))
}

fn workspace_fixture_files() -> Vec<PathBuf> {
    [PRODUCTION, PRODUCTION_TEST, RELEASE_BUNDLE, NESTED_PLUGIN]
        .iter()
        .map(|path| PathBuf::from(path))
        .collect()
}

fn limitation_discloses_skip(limitations: &[crate::analysis_outcome::AnalysisLimitation]) -> bool {
    limitations.iter().any(|limitation| {
        limitation
            .bounded_detail
            .as_deref()
            .is_some_and(|detail| detail.starts_with(YARN_BUNDLE_CONTENT_SKIPPED_DETAIL_PREFIX))
    })
}

#[test]
fn unchanged_yarn_bundles_skip_content_scan_with_disclosure() -> Result<(), String> {
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    let (result, jobs_with_skip) = run_diff(
        "yarn-skip-unchanged",
        std::slice::from_ref(&production_change),
    )?;
    if last_yarn_bundle_content_skipped_for_test() != 2 {
        return Err(format!(
            "expected two bundle skips, got {}",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    if !limitation_discloses_skip(&result.limitations) {
        return Err(format!(
            "expected yarn bundle skip limitation, got {:?}",
            result.limitations
        ));
    }
    if result.changed_files != 1 || result.findings.is_empty() {
        return Err(format!(
            "ordinary source must still be analyzed, got {} files and {} findings",
            result.changed_files,
            result.findings.len()
        ));
    }
    let (_, jobs_with_scan) = run_diff(
        "yarn-skip-unchanged-scan-bundles",
        &[
            production_change,
            changed_with_lines(RELEASE_BUNDLE, &[(3, "export const touched = 0;")]),
            changed_with_lines(NESTED_PLUGIN, &[(3, "export const touched = 0;")]),
        ],
    )?;
    if jobs_with_skip > jobs_with_scan {
        return Err(format!(
            "unchanged bundles must not add more parse jobs than when both bundles are fully scanned ({jobs_with_skip} vs {jobs_with_scan})"
        ));
    }
    Ok(())
}

#[test]
fn changed_yarn_release_still_scanned() -> Result<(), String> {
    let release_change = changed_with_lines(RELEASE_BUNDLE, &[(3, "export const touched = 0;")]);
    let (result, jobs_changed_release) = run_diff(
        "yarn-skip-changed-release",
        std::slice::from_ref(&release_change),
    )?;
    if last_yarn_bundle_content_skipped_for_test() != 1 {
        return Err(format!(
            "expected one bundle skipped (nested plugin only), got {}",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    if !limitation_discloses_skip(&result.limitations) {
        return Err("expected disclosure for the remaining skipped bundle".to_string());
    }
    let (_, jobs_both_changed) = run_diff(
        "yarn-skip-changed-both",
        &[
            release_change,
            changed_with_lines(NESTED_PLUGIN, &[(3, "export const touched = 0;")]),
        ],
    )?;
    if jobs_changed_release > jobs_both_changed {
        return Err(format!(
            "importer-only skipped bundles must not exceed full scan job count ({jobs_changed_release} vs {jobs_both_changed})"
        ));
    }
    Ok(())
}

#[test]
fn test_importing_yarn_bundle_still_scanned() -> Result<(), String> {
    let import_test = format!(
        "import \"../{NESTED_PLUGIN}\";\nimport {{ value }} from \"../src/value\";\n\ntest(\"still runs\", () => {{\n  expect(value(0)).toBe(1);\n}});\n"
    );
    let root = ts_unique_tempdir("yarn-skip-imported")?;
    write_fixture(&root, DEFAULT_PRODUCTION, &import_test)?;
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    let (result, jobs_with_import) =
        run_diff_in_root(&root, std::slice::from_ref(&production_change))?;
    let _ = std::fs::remove_dir_all(&root);
    if last_yarn_bundle_content_skipped_for_test() != 1 {
        return Err(format!(
            "expected only the release bundle skipped, got {}",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    if !limitation_discloses_skip(&result.limitations) {
        return Err("expected disclosure for the skipped release bundle".to_string());
    }
    let (_, jobs_without_import) = run_diff("yarn-skip-no-import", &[production_change])?;
    if jobs_with_import < jobs_without_import {
        return Err(format!(
            "importing the plugin bundle should not reduce parse work ({jobs_with_import} vs {jobs_without_import})"
        ));
    }
    Ok(())
}

#[test]
fn second_pass_yarn_read_merges_consumed_preview_digest() -> Result<(), String> {
    let root = ts_unique_tempdir("yarn-consumed-merge")?;
    write_fixture(&root, DEFAULT_PRODUCTION, DEFAULT_TEST)?;
    let changed_paths = vec![RELEASE_BUNDLE.to_string()];
    let (workspace_read, _) = read_workspace_sources_with_yarn_bundle_skips(
        &root,
        &workspace_fixture_files(),
        &changed_paths,
        ts_file_read_limit(),
        ts_workspace_read_budget(),
        &[],
    );
    let digest = preview_path_digest(workspace_read.consumed, RELEASE_BUNDLE);
    let bytes = std::fs::read(root.join(RELEASE_BUNDLE)).map_err(|err| err.to_string())?;
    let expected = format!("{:x}", Sha256::digest(bytes));
    let _ = std::fs::remove_dir_all(&root);
    if digest.as_deref() != Some(expected.as_str()) {
        return Err(format!(
            "expected consumed preview digest for the changed release bundle, got {digest:?}"
        ));
    }
    Ok(())
}

#[test]
fn capped_test_import_scan_respects_byte_cap_at_utf8_boundary() -> Result<(), String> {
    const CAP: u64 = 8;
    let source = format!("{}🙂import", "x".repeat(7));
    if source.len() as u64 <= CAP {
        return Err("fixture must exceed the import-scan byte cap".to_string());
    }
    let slices = super::import_scan_slices(&source, CAP);
    let capped = slices
        .first()
        .ok_or_else(|| "import-scan slices must not be empty".to_string())?;
    if capped.len() as u64 > CAP {
        return Err(format!(
            "capped prefix must not exceed {CAP} bytes, got {}",
            capped.len()
        ));
    }
    if !source.is_char_boundary(capped.len()) {
        return Err("capped prefix must end on a UTF-8 scalar boundary".to_string());
    }
    Ok(())
}

#[test]
fn limitation_helper_counts_skipped_files() -> Result<(), String> {
    let limitation = super::yarn_bundle_content_skipped_limitation(2)?
        .ok_or_else(|| "expected a limitation for a positive skip count".to_string())?;
    if limitation.kind != AnalysisLimitationKind::RequestedScopeExcluded {
        return Err(format!(
            "expected requested-scope exclusion disclosure, got {:?}",
            limitation.kind
        ));
    }
    if !limitation.kind.is_advisory_disclosure() {
        return Err("yarn bundle skip must not make analysis partial".to_string());
    }
    if limitation.affected_items != Some(2) {
        return Err(format!(
            "expected affected_items = 2, got {:?}",
            limitation.affected_items
        ));
    }
    Ok(())
}

#[test]
fn unchanged_yarn_bundle_skip_keeps_advisory_limitation_only() -> Result<(), String> {
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    let (result, _) = run_diff(
        "yarn-skip-advisory",
        std::slice::from_ref(&production_change),
    )?;
    if result
        .limitations
        .iter()
        .filter(|limitation| {
            limitation
                .bounded_detail
                .as_deref()
                .is_some_and(|detail| detail.starts_with(YARN_BUNDLE_CONTENT_SKIPPED_DETAIL_PREFIX))
        })
        .any(|limitation| !limitation.kind.is_advisory_disclosure())
    {
        return Err("yarn bundle skip limitation must be advisory".to_string());
    }
    Ok(())
}

fn write_sized_source(
    root: &std::path::Path,
    relative: &str,
    target_bytes: usize,
) -> Result<(), String> {
    let line = "export const padding = 0;\n";
    let repeat = target_bytes.div_ceil(line.len()).max(1);
    let source = line.repeat(repeat);
    ts_write_file(&root.join(relative), &source)
}

#[test]
fn changed_yarn_bundle_read_stays_in_first_pass_under_tight_budget() -> Result<(), String> {
    let root = ts_unique_tempdir("yarn-first-pass-budget")?;
    write_sized_source(&root, "src/filler-a.ts", 40_000)?;
    write_sized_source(&root, RELEASE_BUNDLE, 40_000)?;
    write_sized_source(&root, "src/filler-b.ts", 40_000)?;
    ts_write_file(&root.join(PRODUCTION), DEFAULT_PRODUCTION)?;
    ts_write_file(&root.join(PRODUCTION_TEST), DEFAULT_TEST)?;
    ts_write_file(&root.join(NESTED_PLUGIN), &large_bundle_source("plugin"))?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"yarn-budget-fixture\",\"private\":true}\n",
    )?;
    let workspace_files = vec![
        PathBuf::from("src/filler-a.ts"),
        PathBuf::from(RELEASE_BUNDLE),
        PathBuf::from("src/filler-b.ts"),
        PathBuf::from(PRODUCTION),
        PathBuf::from(NESTED_PLUGIN),
        PathBuf::from(PRODUCTION_TEST),
    ];
    let changed_paths = vec![RELEASE_BUNDLE.to_string()];
    let budget = 85_000u64;
    let (workspace_read, _) = read_workspace_sources_with_yarn_bundle_skips(
        &root,
        &workspace_files,
        &changed_paths,
        ts_file_read_limit(),
        budget,
        &[],
    );
    let _ = std::fs::remove_dir_all(&root);
    if !workspace_read
        .sources
        .contains_key(Path::new(RELEASE_BUNDLE))
    {
        return Err(
            "changed release bundle must be read in discovery order before the budget is spent"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn yarn_release_commonjs_stub_keeps_no_static_path_without_test() -> Result<(), String> {
    const RELEASE_STUB: &str = ".yarn/releases/yarn-4.18.1.cjs";
    const PRICE: &str = "test-d/price.ts";
    let bundle = "const mod = require(\"../../test-d/price\");\nmodule.exports = mod;\n";
    let root = ts_unique_tempdir("yarn-release-require-stub")?;
    ts_write_file(&root.join(RELEASE_STUB), bundle)?;
    ts_write_file(
        &root.join(PRICE),
        "export function price(q: number): number {\n  if (q >= 10) {\n    return 1;\n  }\n  return 0;\n}\n",
    )?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"yarn-require-stub-fixture\",\"private\":true}\n",
    )?;
    let price_change = changed_with_lines(PRICE, &[(2, "  if (q > 10) {")]);
    let (result, _) = run_diff_in_root(&root, std::slice::from_ref(&price_change))?;
    let _ = std::fs::remove_dir_all(&root);
    if last_yarn_bundle_content_skipped_for_test() != 0 {
        return Err(format!(
            "handwritten release stubs must not be content-skipped, got {}",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    if limitation_discloses_skip(&result.limitations) {
        return Err("small handwritten bundles must not disclose a content skip".to_string());
    }
    let no_path = result
        .findings
        .iter()
        .find(|finding| finding.class == ExposureClass::NoStaticPath);
    if no_path.is_none() {
        return Err(format!(
            "price change without tests must stay no_static_path when release bundle is importer-skipped, got {:?}",
            result.findings
        ));
    }
    Ok(())
}

#[test]
fn skipped_yarn_bundles_prefetch_does_not_double_parse() -> Result<(), String> {
    let root = ts_unique_tempdir("yarn-prefetch-no-double-parse")?;
    write_fixture(&root, DEFAULT_PRODUCTION, DEFAULT_TEST)?;
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    let options = ts_analysis_options(root.to_path_buf());
    let count_jobs = |workers: usize| -> Result<u64, String> {
        reset_caches_for_test();
        let (outcome, jobs) = parse_job_sink::count(|| {
            with_workers(workers, || {
                TypeScriptAdapter::analyze_diff_with_read_limits(
                    &options,
                    std::slice::from_ref(&production_change),
                    ts_file_read_limit(),
                    ts_workspace_read_budget(),
                )
            })
        });
        outcome.map(|_| jobs)
    };
    let serial_jobs = count_jobs(1)?;
    let parallel_jobs = count_jobs(2)?;
    let _ = std::fs::remove_dir_all(&root);
    if parallel_jobs > serial_jobs {
        return Err(format!(
            "two-worker lookahead must not add parse jobs for content-skipped bundles (parallel={parallel_jobs}, serial={serial_jobs})"
        ));
    }
    Ok(())
}

#[test]
fn skipped_yarn_bundles_still_hydrated_for_importer_scan() -> Result<(), String> {
    let root = ts_unique_tempdir("yarn-importer-hydrate")?;
    write_fixture(&root, DEFAULT_PRODUCTION, DEFAULT_TEST)?;
    let (workspace_read, plan) = read_workspace_sources_with_yarn_bundle_skips(
        &root,
        &workspace_fixture_files(),
        &[],
        ts_file_read_limit(),
        ts_workspace_read_budget(),
        &[],
    );
    let _ = std::fs::remove_dir_all(&root);
    if plan.skipped_count != 2 {
        return Err(format!(
            "expected two skipped bundles, got {}",
            plan.skipped_count
        ));
    }
    for path in [RELEASE_BUNDLE, NESTED_PLUGIN] {
        if !workspace_read.sources.contains_key(Path::new(path)) {
            return Err(format!(
                "skipped bundle {path} must still be read for importer-graph facts"
            ));
        }
    }
    Ok(())
}

#[test]
fn non_cjs_under_yarn_directories_is_ordinary_source() -> Result<(), String> {
    if is_yarn_committed_package_manager_path(Path::new(".yarn/plugins/price.test.ts")) {
        return Err(".yarn/plugins/price.test.ts must not be treated as a bundle".to_string());
    }
    Ok(())
}

#[test]
fn vitest_file_under_yarn_plugins_still_produces_exposed_finding() -> Result<(), String> {
    let price = "export function price(q: number): number {\n  if (q > 10) {\n    return 1;\n  }\n  return 0;\n}\n";
    let yarn_test = "import { test, expect } from \"vitest\";\nimport { price } from \"../../src/price\";\n\ntest(\"prices\", () => {\n  expect(price(11)).toBe(1);\n});\n";
    let root = ts_unique_tempdir("yarn-vitest-under-plugins")?;
    ts_write_file(&root.join("src/price.ts"), price)?;
    ts_write_file(&root.join(".yarn/plugins/price.test.ts"), yarn_test)?;
    ts_write_file(&root.join(RELEASE_BUNDLE), &large_bundle_source("release"))?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"yarn-vitest-fixture\",\"private\":true,\"devDependencies\":{\"vitest\":\"^2.0.0\"}}\n",
    )?;
    let change = changed_with_lines("src/price.ts", &[(3, "    return 2;")]);
    let options = ts_analysis_options(root.clone());
    let result = TypeScriptAdapter.analyze_diff(
        &options,
        &OraclePolicy::default(),
        std::slice::from_ref(&change),
    );
    let _ = std::fs::remove_dir_all(&root);
    let result = result?;
    if last_yarn_bundle_content_skipped_for_test() != 1 {
        return Err(format!(
            "only the release bundle should be skipped, got {}",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    if result
        .findings
        .iter()
        .any(|finding| finding.class == ExposureClass::NoStaticPath)
    {
        return Err(format!(
            "yarn-directory vitest must not fall back to no_static_path: {:?}",
            result.findings
        ));
    }
    if !result
        .findings
        .iter()
        .any(|finding| finding.class == ExposureClass::Exposed)
    {
        return Err(format!(
            "expected an exposed finding for the changed price helper, got {:?}",
            result.findings
        ));
    }
    Ok(())
}

#[test]
fn extensionless_query_and_percent_encoded_bundle_imports_still_scan() -> Result<(), String> {
    let cases = [
        format!(
            "import \"../{NESTED_PLUGIN}\";\nimport {{ value }} from \"../src/value\";\n\ntest(\"extless\", () => {{ expect(value(0)).toBe(1); }});\n"
        ),
        format!(
            "import /* keep */ \"../{NESTED_PLUGIN}\";\nimport {{ value }} from \"../src/value\";\n\ntest(\"plain\", () => {{ expect(value(0)).toBe(1); }});\n"
        ),
        format!(
            "const plugin = \"../{NESTED_PLUGIN}\";\nimport {{ value }} from \"../src/value\";\n\ntest(\"helper\", () => {{ expect(value(0)).toBe(1); }});\n"
        ),
        format!(
            "import \"../{NESTED_PLUGIN}?raw\";\nimport {{ value }} from \"../src/value\";\n\ntest(\"query\", () => {{ expect(value(0)).toBe(1); }});\n"
        ),
        format!(
            "import \"../packages/template/.yarn/plugins/%70lugin.cjs\";\nimport {{ value }} from \"../src/value\";\n\ntest(\"pct\", () => {{ expect(value(0)).toBe(1); }});\n"
        ),
    ];
    for (index, import_test) in cases.into_iter().enumerate() {
        let case_root = ts_unique_tempdir(&format!("yarn-import-shape-{index}"))?;
        write_fixture(&case_root, DEFAULT_PRODUCTION, &import_test)?;
        let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
        run_diff_in_root(&case_root, std::slice::from_ref(&production_change))?;
        if last_yarn_bundle_content_skipped_for_test() != 1 {
            return Err(format!(
                "import shape {index} should scan the plugin bundle and skip only release; got {} skips",
                last_yarn_bundle_content_skipped_for_test()
            ));
        }
        let _ = std::fs::remove_dir_all(&case_root);
    }
    Ok(())
}

#[test]
fn tight_workspace_read_budget_honors_discovery_order_with_imported_release() -> Result<(), String>
{
    const RELEASE_STUB: &str = ".yarn/releases/yarn-4.18.1.cjs";
    const BUDGET: u64 = 1300;
    let bundle = "x".repeat(1000);
    let filler = format!("{}\r\n", "a".repeat(278));
    if filler.len() != 280 {
        return Err(format!(
            "filler fixture must be 280 bytes, got {}",
            filler.len()
        ));
    }
    let price = "export function price(q: number): number {\n  if (q >= 10) {\n    return 1;\n  }\n  return 0;\n}\n";
    let test_source = format!(
        "import {{ test, expect }} from \"vitest\";\nimport \"../{RELEASE_STUB}\";\nimport {{ price }} from \"../src/price\";\n\ntest(\"price\", () => {{\n  expect(price(10)).toBe(1);\n}});\n"
    );
    let root = ts_unique_tempdir("yarn-tight-read-budget")?;
    ts_write_file(&root.join(RELEASE_STUB), &bundle)?;
    ts_write_file(&root.join("src/filler.ts"), &filler)?;
    ts_write_file(&root.join("src/price.ts"), price)?;
    ts_write_file(&root.join("tests/price.test.ts"), &test_source)?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"yarn-read-budget-fixture\",\"private\":true,\"devDependencies\":{\"vitest\":\"^2.0.0\"}}\n",
    )?;
    let workspace_files = vec![
        PathBuf::from(RELEASE_STUB),
        PathBuf::from("src/filler.ts"),
        PathBuf::from("src/price.ts"),
        PathBuf::from("tests/price.test.ts"),
    ];
    let (workspace_read, plan) = read_workspace_sources_with_yarn_bundle_skips(
        &root,
        &workspace_files,
        &["src/price.ts".to_string()],
        ts_file_read_limit(),
        BUDGET,
        &[],
    );
    let _ = std::fs::remove_dir_all(&root);
    if plan.skipped_count != 0 {
        return Err(format!(
            "imported release bundle must not be content-skipped, got {} skips",
            plan.skipped_count
        ));
    }
    if !workspace_read.sources.contains_key(Path::new(RELEASE_STUB)) {
        return Err("release bundle must be read first in discovery order".to_string());
    }
    if workspace_read
        .sources
        .contains_key(Path::new("src/price.ts"))
        || workspace_read
            .sources
            .contains_key(Path::new("tests/price.test.ts"))
    {
        return Err(format!(
            "tight budget must leave price and test unread after bundle and filler, got keys {:?}",
            workspace_read.sources.keys().collect::<Vec<_>>()
        ));
    }
    Ok(())
}

#[test]
fn runner_included_test_importing_yarn_plugin_still_scanned() -> Result<(), String> {
    let runner_test = format!(
        "import \"../{NESTED_PLUGIN}\";\nimport {{ value }} from \"./value\";\n\ntest(\"runner\", () => {{ expect(value(0)).toBe(1); }});\n"
    );
    let root = ts_unique_tempdir("yarn-runner-import")?;
    ts_write_file(
        &root.join("jest.config.cjs"),
        "module.exports = { testMatch: ['**/spec.runner.ts'] };\n",
    )?;
    ts_write_file(&root.join(RUNNER_TEST), &runner_test)?;
    ts_write_file(&root.join("src/value.ts"), DEFAULT_PRODUCTION)?;
    ts_write_file(&root.join(RELEASE_BUNDLE), &large_bundle_source("release"))?;
    ts_write_file(&root.join(NESTED_PLUGIN), &large_bundle_source("plugin"))?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"yarn-runner-fixture\",\"private\":true}\n",
    )?;
    let production_change = changed_with_lines("src/value.ts", &[(2, "  return input + 2;")]);
    let (result, _) = run_diff_in_root(&root, std::slice::from_ref(&production_change))?;
    let _ = std::fs::remove_dir_all(&root);
    if last_yarn_bundle_content_skipped_for_test() != 1 {
        return Err(format!(
            "runner-included import should scan the plugin and skip only the release bundle; got {} skips",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    if !limitation_discloses_skip(&result.limitations) {
        return Err("expected disclosure for the skipped release bundle".to_string());
    }
    Ok(())
}

#[test]
fn transitive_bridge_import_of_yarn_release_still_scanned() -> Result<(), String> {
    let root = ts_unique_tempdir("yarn-bridge-import")?;
    write_fixture(&root, DEFAULT_PRODUCTION, DEFAULT_TEST)?;
    ts_write_file(
        &root.join("src/bridge.ts"),
        &format!("import \"../{RELEASE_BUNDLE}\";\n"),
    )?;
    let test_source = format!(
        "import \"../src/bridge\";\nimport {{ value }} from \"../src/value\";\n\ntest(\"bridge\", () => {{ expect(value(1)).toBe(2); }});\n"
    );
    ts_write_file(&root.join(PRODUCTION_TEST), &test_source)?;
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    run_diff_in_root(&root, std::slice::from_ref(&production_change))?;
    let _ = std::fs::remove_dir_all(&root);
    if last_yarn_bundle_content_skipped_for_test() != 1 {
        return Err(format!(
            "bridge import must scan the release bundle and skip only the nested plugin; got {} skips",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    Ok(())
}

#[test]
fn four_digit_unicode_escape_in_bundle_import_still_scanned() -> Result<(), String> {
    const RELEASE_STUB: &str = ".yarn/releases/yarn-4.18.1.cjs";
    let import_test = format!(
        "import \"../.yarn/releases/yar\\u006e-4.18.1.cjs\";\nimport {{ value }} from \"../src/value\";\n\ntest(\"unicode\", () => {{ expect(value(0)).toBe(1); }});\n"
    );
    let root = ts_unique_tempdir("yarn-unicode-import")?;
    ts_write_file(&root.join(RELEASE_STUB), &large_bundle_source("release"))?;
    ts_write_file(&root.join(PRODUCTION), DEFAULT_PRODUCTION)?;
    ts_write_file(&root.join(PRODUCTION_TEST), &import_test)?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"yarn-unicode-fixture\",\"private\":true}\n",
    )?;
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    run_diff_in_root(&root, std::slice::from_ref(&production_change))?;
    let _ = std::fs::remove_dir_all(&root);
    if last_yarn_bundle_content_skipped_for_test() != 0 {
        return Err(format!(
            "unicode-escaped release import must scan the bundle, got {} skips",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    Ok(())
}

#[test]
fn tail_import_scan_slice_includes_bundle_specifier() -> Result<(), String> {
    let cap = usize::try_from(super::TEST_IMPORT_SCAN_MAX_BYTES).map_err(|err| err.to_string())?;
    let padding = "x".repeat(cap + 1024);
    let body = format!(r#"{padding}import "../{NESTED_PLUGIN}";"#);
    let slices = super::import_scan_slices(&body, super::TEST_IMPORT_SCAN_MAX_BYTES);
    if slices.len() < 2 {
        return Err(format!(
            "expected head and tail import-scan slices, got {}",
            slices.len()
        ));
    }
    if !slices
        .iter()
        .flat_map(|slice| super::yarn_bundle_test_import_specifiers(slice, true))
        .any(|specifier| specifier.contains("plugin.cjs"))
    {
        return Err("tail import-scan window must still find the nested plugin path".to_string());
    }
    Ok(())
}

#[test]
fn import_after_prefix_cap_still_scanned() -> Result<(), String> {
    let cap = usize::try_from(super::TEST_IMPORT_SCAN_MAX_BYTES).map_err(|err| err.to_string())?;
    let padding = "x".repeat(cap + 1024);
    let import_test = format!(
        "{padding}import \"../{NESTED_PLUGIN}\";\nimport {{ value }} from \"../src/value\";\n\ntest(\"tail\", () => {{ expect(value(0)).toBe(1); }});\n"
    );
    let root = ts_unique_tempdir("yarn-tail-import")?;
    write_fixture(&root, DEFAULT_PRODUCTION, &import_test)?;
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    run_diff_in_root(&root, std::slice::from_ref(&production_change))?;
    let _ = std::fs::remove_dir_all(&root);
    if last_yarn_bundle_content_skipped_for_test() != 1 {
        return Err(format!(
            "tail import must scan the plugin bundle, got {} skips",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    Ok(())
}

#[test]
fn padded_yarn_file_with_string_literal_marker_is_not_content_skipped() -> Result<(), String> {
    const HANDWRITTEN_RELEASE: &str = ".yarn/releases/price.cjs";
    let mut bundle =
        String::from("const pkg = \"@yarnpkg/core\";\nmodule.exports = { price: () => 0 };\n");
    while bundle.len() < super::YARN_BUNDLE_CONTENT_SKIP_MIN_BYTES {
        bundle.push_str("/* pad */\n");
    }
    let root = ts_unique_tempdir("yarn-string-marker-stub")?;
    ts_write_file(&root.join(HANDWRITTEN_RELEASE), &bundle)?;
    ts_write_file(&root.join(PRODUCTION), DEFAULT_PRODUCTION)?;
    ts_write_file(&root.join(PRODUCTION_TEST), DEFAULT_TEST)?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"yarn-string-marker-fixture\",\"private\":true}\n",
    )?;
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    run_diff_in_root(&root, std::slice::from_ref(&production_change))?;
    let _ = std::fs::remove_dir_all(&root);
    if last_yarn_bundle_content_skipped_for_test() != 0 {
        return Err(format!(
            "string-literal @yarnpkg marker must not content-skip, got {} skips",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    Ok(())
}

#[test]
fn utf8_byte_floor_price_bundle_stays_analyzed() -> Result<(), String> {
    const HANDWRITTEN_RELEASE: &str = ".yarn/releases/price.cjs";
    let header =
        "const title = \"café\";\nmodule.exports = { price(q) { return q >= 10 ? 1 : 0; } };\n";
    let mut bundle = header.to_string();
    while bundle.len() < super::YARN_BUNDLE_CONTENT_SKIP_MIN_BYTES {
        bundle.push(' ');
    }
    while bundle.len() > super::YARN_BUNDLE_CONTENT_SKIP_MIN_BYTES {
        bundle.pop();
    }
    let price_test = "const { price } = require(\"../.yarn/releases/price.cjs\");\n\ntest(\"p\", () => { expect(price(10)).toBe(1); });\n";
    let root = ts_unique_tempdir("yarn-utf8-floor")?;
    ts_write_file(&root.join(HANDWRITTEN_RELEASE), &bundle)?;
    ts_write_file(&root.join(PRODUCTION), DEFAULT_PRODUCTION)?;
    ts_write_file(&root.join(PRODUCTION_TEST), price_test)?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"yarn-utf8-floor-fixture\",\"private\":true}\n",
    )?;
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    let (result, _) = run_diff_in_root(&root, std::slice::from_ref(&production_change))?;
    let _ = std::fs::remove_dir_all(&root);
    if last_yarn_bundle_content_skipped_for_test() != 0 {
        return Err(format!(
            "utf-8 padded handwritten bundle must not content-skip, got {} skips",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    if result.findings.is_empty() {
        return Err("utf-8 byte floor must not zero findings".to_string());
    }
    Ok(())
}

#[test]
fn padded_bridge_with_string_marker_keeps_imported_release_indexed() -> Result<(), String> {
    const RELEASE_STUB: &str = ".yarn/releases/yarn-4.18.1.cjs";
    const BRIDGE: &str = ".yarn/releases/bridge.cjs";
    let mut bridge = String::from(
        "const pkg = \"@yarnpkg/core\";\nmodule.exports = require(\"./yarn-4.18.1.cjs\");\n",
    );
    while bridge.len() < super::YARN_BUNDLE_CONTENT_SKIP_MIN_BYTES {
        bridge.push_str("/* pad */\n");
    }
    let import_test = format!(
        "import \"../{BRIDGE}\";\nimport {{ value }} from \"../src/value\";\n\ntest(\"bridge\", () => {{ expect(value(0)).toBe(1); }});\n"
    );
    let root = ts_unique_tempdir("yarn-padded-bridge")?;
    ts_write_file(&root.join(BRIDGE), &bridge)?;
    ts_write_file(&root.join(RELEASE_STUB), &large_bundle_source("release"))?;
    ts_write_file(&root.join(PRODUCTION), DEFAULT_PRODUCTION)?;
    ts_write_file(&root.join(PRODUCTION_TEST), &import_test)?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"yarn-padded-bridge-fixture\",\"private\":true}\n",
    )?;
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    run_diff_in_root(&root, std::slice::from_ref(&production_change))?;
    let _ = std::fs::remove_dir_all(&root);
    if last_yarn_bundle_content_skipped_for_test() != 0 {
        return Err(format!(
            "imported release must stay indexed when bridge is not distribution-shaped, got {} skips",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    Ok(())
}

#[test]
fn distribution_shaped_fixture_has_enough_string_markers() -> Result<(), String> {
    let source = large_bundle_source("release");
    let count = super::yarn_distribution_marker_occurrences_for_test(&source);
    if count < 8 {
        return Err(format!(
            "distribution fixture must carry at least eight @yarnpkg/ string markers, got {count}"
        ));
    }
    let parses = crate::analysis::language::typescript::parse::parse_on_worker(
        std::path::Path::new(".yarn/releases/fixture.cjs"),
        &source,
        |file, text, allocator| {
            let ret = oxc_parser::Parser::new(
                allocator,
                text,
                crate::analysis::language::typescript::source_type_for(file),
            )
            .parse();
            ret.errors.is_empty()
        },
    )?;
    if !parses {
        return Err("distribution fixture must parse cleanly under OXC".to_string());
    }
    Ok(())
}

#[test]
fn block_comment_tokens_do_not_count_as_distribution_markers() -> Result<(), String> {
    const HANDWRITTEN_RELEASE: &str = ".yarn/releases/price.cjs";
    let bundle = concat!(
        "var proto=Object.prototype;var loader=typeof require;\n",
        "const a=/a\\/\";/ /* TOKENS ",
        "\"@yarnpkg/a\",\"@yarnpkg/b\",\"@yarnpkg/c\",\"@yarnpkg/d\",",
        "\"@yarnpkg/e\",\"@yarnpkg/f\",\"@yarnpkg/g\",\"@yarnpkg/h\" ",
        "*/ const b=/\"/;\n"
    );
    let mut padded = bundle.to_string();
    while padded.len() < super::YARN_BUNDLE_CONTENT_SKIP_MIN_BYTES {
        padded.push(' ');
    }
    let root = ts_unique_tempdir("yarn-comment-token-stub")?;
    ts_write_file(&root.join(HANDWRITTEN_RELEASE), &padded)?;
    ts_write_file(&root.join(PRODUCTION), DEFAULT_PRODUCTION)?;
    ts_write_file(&root.join(PRODUCTION_TEST), DEFAULT_TEST)?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"yarn-comment-token-fixture\",\"private\":true}\n",
    )?;
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    run_diff_in_root(&root, std::slice::from_ref(&production_change))?;
    let _ = std::fs::remove_dir_all(&root);
    if last_yarn_bundle_content_skipped_for_test() != 0 {
        return Err(format!(
            "comment-only distribution markers must not content-skip, got {} skips",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    Ok(())
}

#[test]
fn regex_literal_markers_do_not_qualify_as_distribution() -> Result<(), String> {
    const HANDWRITTEN_RELEASE: &str = ".yarn/releases/price.cjs";
    let mut bundle =
        String::from("const checks = [/@yarnpkg/, /@yarnpkg/, /@yarnpkg/, /@yarnpkg/];\n");
    while bundle.len() < super::YARN_BUNDLE_CONTENT_SKIP_MIN_BYTES {
        bundle.push_str("/* pad */\n");
    }
    let root = ts_unique_tempdir("yarn-regex-marker-stub")?;
    ts_write_file(&root.join(HANDWRITTEN_RELEASE), &bundle)?;
    ts_write_file(&root.join(PRODUCTION), DEFAULT_PRODUCTION)?;
    ts_write_file(&root.join(PRODUCTION_TEST), DEFAULT_TEST)?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"yarn-regex-marker-fixture\",\"private\":true}\n",
    )?;
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    run_diff_in_root(&root, std::slice::from_ref(&production_change))?;
    let _ = std::fs::remove_dir_all(&root);
    if last_yarn_bundle_content_skipped_for_test() != 0 {
        return Err(format!(
            "regex-literal markers must not content-skip, got {} skips",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    Ok(())
}

#[test]
fn eligible_bridge_import_keeps_required_release_out_of_skip_set() -> Result<(), String> {
    const RELEASE_STUB: &str = ".yarn/releases/yarn-4.18.1.cjs";
    const BRIDGE: &str = ".yarn/releases/bridge.cjs";
    let import_test = format!(
        "const bridge = require(\"../{BRIDGE}\");\nrequire(\"../src/value\");\n\ntest(\"bridge\", () => {{ expect(bridge).toBeTruthy(); }});\n"
    );
    let root = ts_unique_tempdir("yarn-eligible-bridge-import")?;
    ts_write_file(
        &root.join(BRIDGE),
        &distribution_bridge_to_release("yarn-4.18.1.cjs"),
    )?;
    ts_write_file(&root.join(RELEASE_STUB), &large_bundle_source("release"))?;
    ts_write_file(&root.join(PRODUCTION), DEFAULT_PRODUCTION)?;
    ts_write_file(&root.join(PRODUCTION_TEST), &import_test)?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"yarn-eligible-bridge-fixture\",\"private\":true}\n",
    )?;
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    run_diff_in_root(&root, std::slice::from_ref(&production_change))?;
    let _ = std::fs::remove_dir_all(&root);
    if last_yarn_bundle_content_skipped_for_test() != 0 {
        return Err(format!(
            "eligible bridge import must keep release indexed, got {} skips",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    Ok(())
}

#[test]
fn webpack_comment_only_handwritten_release_is_not_content_skipped() -> Result<(), String> {
    const HANDWRITTEN_RELEASE: &str = ".yarn/releases/price.cjs";
    let bundle = "/* __webpack_require__ */\nmodule.exports = { price: () => 0 };\n";
    let root = ts_unique_tempdir("yarn-webpack-comment-stub")?;
    ts_write_file(&root.join(HANDWRITTEN_RELEASE), bundle)?;
    ts_write_file(&root.join(PRODUCTION), DEFAULT_PRODUCTION)?;
    ts_write_file(&root.join(PRODUCTION_TEST), DEFAULT_TEST)?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"yarn-comment-marker-fixture\",\"private\":true}\n",
    )?;
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    run_diff_in_root(&root, std::slice::from_ref(&production_change))?;
    let _ = std::fs::remove_dir_all(&root);
    if last_yarn_bundle_content_skipped_for_test() != 0 {
        return Err(format!(
            "comment-only webpack marker must not content-skip, got {} skips",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    Ok(())
}

#[test]
fn commonjs_bridge_requiring_release_marks_release_required() -> Result<(), String> {
    const RELEASE_STUB: &str = ".yarn/releases/yarn-4.18.1.cjs";
    const BRIDGE: &str = ".yarn/releases/bridge.cjs";
    let root = ts_unique_tempdir("yarn-cjs-bridge")?;
    ts_write_file(
        &root.join(BRIDGE),
        "module.exports = require(\"./yarn-4.18.1.cjs\");\n",
    )?;
    ts_write_file(&root.join(RELEASE_STUB), &large_bundle_source("release"))?;
    ts_write_file(&root.join(PRODUCTION), DEFAULT_PRODUCTION)?;
    ts_write_file(&root.join(PRODUCTION_TEST), DEFAULT_TEST)?;
    ts_write_file(
        &root.join("package.json"),
        "{\"name\":\"yarn-cjs-bridge-fixture\",\"private\":true}\n",
    )?;
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    run_diff_in_root(&root, std::slice::from_ref(&production_change))?;
    let _ = std::fs::remove_dir_all(&root);
    if last_yarn_bundle_content_skipped_for_test() != 0 {
        return Err(format!(
            "bridge require must keep the release bundle indexed, got {} skips",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    Ok(())
}

#[test]
fn warm_content_skip_does_not_add_parse_jobs_over_no_bundle_control() -> Result<(), String> {
    let production_change = changed_with_lines(PRODUCTION, &[(2, "  return input + 2;")]);
    let root_without = ts_unique_tempdir("yarn-warm-no-bundle")?;
    ts_write_file(&root_without.join(PRODUCTION), DEFAULT_PRODUCTION)?;
    ts_write_file(&root_without.join(PRODUCTION_TEST), DEFAULT_TEST)?;
    ts_write_file(
        &root_without.join(RELEASE_BUNDLE),
        &large_bundle_source("release"),
    )?;
    ts_write_file(&root_without.join(NESTED_PLUGIN), &large_bundle_source("plugin"))?;
    ts_write_file(
        &root_without.join("package.json"),
        "{\"name\":\"yarn-warm-control\",\"private\":true}\n",
    )?;
    reset_caches_for_test();
    let (_, _) = run_diff_in_root(&root_without, std::slice::from_ref(&production_change))?;
    let (_, jobs_warm_without) =
        run_diff_in_root(&root_without, std::slice::from_ref(&production_change))?;
    let root_with = ts_unique_tempdir("yarn-warm-with-bundle")?;
    write_fixture(&root_with, DEFAULT_PRODUCTION, DEFAULT_TEST)?;
    reset_caches_for_test();
    let (_, _) = run_diff_in_root(&root_with, std::slice::from_ref(&production_change))?;
    let (_, jobs_warm_with) =
        run_diff_in_root(&root_with, std::slice::from_ref(&production_change))?;
    let _ = std::fs::remove_dir_all(&root_without);
    let _ = std::fs::remove_dir_all(&root_with);
    if jobs_warm_with != jobs_warm_without {
        return Err(format!(
            "warm skipped bundles must not add parse jobs over the matched bundle control (with={jobs_warm_with}, without={jobs_warm_without})"
        ));
    }
    if last_yarn_bundle_content_skipped_for_test() != 2 {
        return Err(format!(
            "expected two skipped bundles in the warm fixture, got {}",
            last_yarn_bundle_content_skipped_for_test()
        ));
    }
    let root_forced = ts_unique_tempdir("yarn-warm-forced-scan")?;
    write_fixture(&root_forced, DEFAULT_PRODUCTION, DEFAULT_TEST)?;
    let bundle_touch = changed_with_lines(RELEASE_BUNDLE, &[(3, "var forced = 0;")]);
    let forced_changes = [
        production_change.clone(),
        bundle_touch,
        changed_with_lines(NESTED_PLUGIN, &[(3, "var forced = 0;")]),
    ];
    reset_caches_for_test();
    let (_, _) = run_diff_in_root(&root_forced, &forced_changes)?;
    let (_, jobs_warm_forced) = run_diff_in_root(&root_forced, &forced_changes)?;
    let root_unreferenced = ts_unique_tempdir("yarn-warm-unreferenced-release")?;
    write_fixture(&root_unreferenced, DEFAULT_PRODUCTION, DEFAULT_TEST)?;
    ts_write_file(
        &root_unreferenced.join(".yarn/releases/yarn-4.18.1.cjs"),
        &large_bundle_source("unreferenced"),
    )?;
    reset_caches_for_test();
    let (_, _) = run_diff_in_root(&root_unreferenced, std::slice::from_ref(&production_change))?;
    let (_, jobs_warm_unreferenced) =
        run_diff_in_root(&root_unreferenced, std::slice::from_ref(&production_change))?;
    let _ = std::fs::remove_dir_all(&root_unreferenced);
    if jobs_warm_unreferenced != jobs_warm_without {
        return Err(format!(
            "unreferenced real-shaped release must not add warm parse jobs (unreferenced={jobs_warm_unreferenced}, without={jobs_warm_without})"
        ));
    }
    let _ = std::fs::remove_dir_all(&root_forced);
    if jobs_warm_forced <= jobs_warm_without {
        return Err(format!(
            "forcing bundle scan must add parse jobs over absence (forced={jobs_warm_forced}, without={jobs_warm_without})"
        ));
    }
    Ok(())
}
