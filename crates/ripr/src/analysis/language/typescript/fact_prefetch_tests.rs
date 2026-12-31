#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Parallel fact lookahead (#13832): a prefetched derivation is the value the
//! serial loop would have computed, and seeding it is what the loop's own
//! lookup then serves.

use super::extraction_cache::{
    compute_file_facts, file_facts_in_memory, reset_caches_for_test, test_extraction_cached,
    test_extraction_in_memory,
};
use super::fact_prefetch::{PrefetchRequest, derive_window, window, workers};
use super::tests_extract::try_extract_tests_with_expansion;
use std::path::Path;

const OWNER: &str = "import { Level } from './level';\n\
export enum Mode { On, Off }\n\
export function price(input: number): number {\n  return input > 10 ? input * 2 : input;\n}\n\
export function label(level: Level): string {\n  return `${Level.High}:${level}`;\n}\n";

const TEST: &str = "import { price } from '../src/price';\n\
describe('price', () => {\n  it('doubles above ten', () => {\n    expect(price(11)).toBe(22);\n  });\n});\n";

const BROKEN: &str = "export function broken( {\n";

fn requests() -> Vec<PrefetchRequest<'static>> {
    vec![
        PrefetchRequest {
            relative: Path::new("src/price.ts"),
            source: OWNER,
            tests: false,
            store: None,
        },
        PrefetchRequest {
            relative: Path::new("test/price.test.ts"),
            source: TEST,
            tests: true,
            store: None,
        },
        PrefetchRequest {
            relative: Path::new("src/broken.ts"),
            source: BROKEN,
            tests: false,
            store: None,
        },
    ]
}

fn facts_json(relative: &Path, source: &str, root: &Path) -> Result<String, String> {
    let facts = compute_file_facts(relative, source, root, None)?;
    serde_json::to_string(&facts).map_err(|err| err.to_string())
}

#[test]
fn prefetched_facts_and_tests_equal_the_serial_derivation() -> Result<(), String> {
    reset_caches_for_test();
    let root = Path::new("/workspace");
    let requests = requests();
    let mut prefetched = derive_window(&requests, root, None, 2);
    for request in &requests {
        assert!(!file_facts_in_memory(
            request.relative,
            request.source,
            root,
            None
        ));
        prefetched.seed_facts(request.relative, request.source, root, None);
        // Seeding fills the cache the loop's `file_facts_cached` reads.
        assert!(file_facts_in_memory(
            request.relative,
            request.source,
            root,
            None
        ));
        let seeded = super::extraction_cache::file_facts_cached(
            request.relative,
            request.source,
            root,
            None,
        )?;
        let seeded = serde_json::to_string(&*seeded).map_err(|err| err.to_string())?;
        assert_eq!(seeded, facts_json(request.relative, request.source, root)?);
    }
    let test = &requests[1];
    prefetched.seed_tests(test.relative, test.source);
    assert!(test_extraction_in_memory(test.relative, test.source));
    let seeded = test_extraction_cached(test.relative, test.source);
    let serial = try_extract_tests_with_expansion(test.relative, test.source)?;
    let json = |extraction: &super::extraction_cache::TestExtraction| {
        serde_json::to_string(extraction).map_err(|err| err.to_string())
    };
    assert_eq!(json(&seeded)?, json(&serial)?);
    assert!(!seeded.0.is_empty(), "fixture must register a test");
    // Only requested test files are extracted.
    prefetched.seed_tests(requests[0].relative, requests[0].source);
    assert!(!test_extraction_in_memory(
        requests[0].relative,
        requests[0].source
    ));
    reset_caches_for_test();
    Ok(())
}

#[test]
fn the_broken_fixture_derives_a_parse_error_like_the_serial_path() -> Result<(), String> {
    let facts = compute_file_facts(Path::new("src/broken.ts"), BROKEN, Path::new("/w"), None)?;
    assert!(facts.parse_error.is_some());
    Ok(())
}

#[test]
fn a_single_worker_prefetches_nothing_so_the_loop_stays_serial() {
    reset_caches_for_test();
    let root = Path::new("/workspace");
    let requests = requests();
    let mut prefetched = derive_window(&requests, root, None, 1);
    for request in &requests {
        prefetched.seed_facts(request.relative, request.source, root, None);
        assert!(!file_facts_in_memory(
            request.relative,
            request.source,
            root,
            None
        ));
    }
    reset_caches_for_test();
}

#[test]
fn the_window_scales_with_workers_and_never_reaches_zero() {
    assert_eq!(window(0), 1);
    assert_eq!(window(4), 64);
    assert!((1..=8).contains(&workers()));
}

/// Extra owner/test pairs: 4 + 2 * 20 = 44 workspace files, more than one
/// two-worker window (32), so the run crosses a window boundary.
const EXTRA_MODULES: usize = 20;
const WORKSPACE_FILES: usize = 4 + 2 * EXTRA_MODULES;
/// Files that hold no test. The search for any other replaced built-in reads
/// each of them, whatever it holds.
const FILES_WITHOUT_TESTS: usize = 3 + EXTRA_MODULES;

/// Build one fixture workspace; every extra module is a candidate of the
/// prototype-write pass and of the search for a replaced `Math`. It holds several owners, their tests, and one file
/// with a parse error, so the window holds more than one uncached file.
fn build_workspace(label: &str) -> Result<std::path::PathBuf, String> {
    use super::tests::{ts_unique_tempdir, ts_write_file};
    let root = ts_unique_tempdir(label)?;
    ts_write_file(&root.join("src/price.ts"), OWNER)?;
    ts_write_file(
        &root.join("src/level.ts"),
        "export enum Level { Low, High }\n",
    )?;
    ts_write_file(&root.join("src/broken.ts"), BROKEN)?;
    ts_write_file(&root.join("test/price.test.ts"), TEST)?;
    for index in 0..EXTRA_MODULES {
        ts_write_file(
            &root.join(format!("src/extra{index}.ts")),
            &format!(
                "// Taken from the prototype.\nexport function extra{index}(value: number): number {{\n  return value + Math.abs({index});\n}}\n"
            ),
        )?;
        ts_write_file(
            &root.join(format!("test/extra{index}.test.ts")),
            &format!(
                "import {{ extra{index} }} from '../src/extra{index}';\n\
                 it('adds', () => {{\n  expect(extra{index}(1)).toBe({});\n}});\n",
                index + 1
            ),
        )?;
    }
    Ok(root)
}

/// What the lookahead threads did for one run.
#[derive(Debug, PartialEq, Eq)]
struct Lookahead {
    /// Files whose derived facts the loop took.
    derived: usize,
    /// Files whose persisted envelope a worker read for the loop.
    loaded: usize,
    /// Modules the prototype-write pass and the searches for a replaced
    /// built-in read on the workers.
    modules: usize,
}

const NO_LOOKAHEAD: Lookahead = Lookahead {
    derived: 0,
    loaded: 0,
    modules: 0,
};

fn analyze_workspace(root: &Path, workers: usize) -> Result<(String, String, Lookahead), String> {
    use super::fact_prefetch::{LOADED_FOR_TEST, MAPPED_FOR_TEST, SEEDED_FOR_TEST, with_workers};
    reset_caches_for_test();
    for counter in [&SEEDED_FOR_TEST, &LOADED_FOR_TEST, &MAPPED_FOR_TEST] {
        counter.with(|count| count.set(0));
    }
    let changed = super::ChangedFile {
        path: std::path::PathBuf::from("src/price.ts"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 4,
            text: "  return input > 10 ? input * 2 : input;".to_string(),
            new_side_line: 4,
        }],
        removed_lines: Vec::new(),
    };
    let options = super::tests::ts_analysis_options(root.to_path_buf());
    let result = with_workers(workers, || {
        super::TypeScriptAdapter::analyze_diff_with_read_limits(
            &options,
            &[changed],
            1_048_576,
            67_108_864,
        )
    });
    let lookahead = Lookahead {
        derived: SEEDED_FOR_TEST.with(std::cell::Cell::get),
        loaded: LOADED_FOR_TEST.with(std::cell::Cell::get),
        modules: MAPPED_FOR_TEST.with(std::cell::Cell::get),
    };
    reset_caches_for_test();
    let result = result?;
    let root_text = root.to_string_lossy().into_owned();
    let findings = format!("{:?}", result.findings).replace(&root_text, "<root>");
    let stats = format!("{:?}", result.preview_fact_cache).replace(&root_text, "<root>");
    Ok((findings, stats, lookahead))
}

/// The whole adapter run is identical with and without the lookahead, across
/// a window boundary, and the lookahead really served the loop (a no-op
/// prefetch would serve nothing). The warm runs mix envelopes the workers
/// read, recomputed files, and one corrupt envelope the loop discloses.
#[test]
fn the_adapter_run_is_identical_with_and_without_the_lookahead() -> Result<(), String> {
    let serial_root = build_workspace("prefetch-serial")?;
    let parallel_root = build_workspace("prefetch-parallel")?;
    let result = compare_cold_then_warm(&serial_root, &parallel_root);
    let _ = std::fs::remove_dir_all(&serial_root);
    let _ = std::fs::remove_dir_all(&parallel_root);
    result
}

/// Analyze both workspaces, one worker against two; the findings and cache
/// statistics must agree. Returns the statistics and the two-worker lookahead.
fn compare_runs(serial_root: &Path, parallel_root: &Path) -> Result<(String, Lookahead), String> {
    let (serial_findings, serial_stats, serial_lookahead) = analyze_workspace(serial_root, 1)?;
    let (findings, stats, lookahead) = analyze_workspace(parallel_root, 2)?;
    assert!(
        serial_findings.contains("price.ts"),
        "fixture must classify the edit"
    );
    assert_eq!(
        serial_lookahead, NO_LOOKAHEAD,
        "one worker looks nothing up"
    );
    assert_eq!(findings, serial_findings);
    assert_eq!(stats, serial_stats);
    Ok((stats, lookahead))
}

fn compare_cold_then_warm(serial_root: &Path, parallel_root: &Path) -> Result<(), String> {
    use super::tests::ts_write_file;
    // Cold: every workspace file, cleanly parsed or not, is derived ahead.
    let (_, lookahead) = compare_runs(serial_root, parallel_root)?;
    assert_eq!(
        lookahead,
        Lookahead {
            derived: WORKSPACE_FILES,
            loaded: 0,
            modules: 2 * EXTRA_MODULES + FILES_WITHOUT_TESTS,
        }
    );

    // Warm rerun after two edits: the workers read every other envelope.
    for index in [3, 4] {
        let edited = format!(
            "export function extra{index}(value: number): number {{\n  return value + {};\n}}\n",
            index * 10
        );
        for root in [serial_root, parallel_root] {
            ts_write_file(&root.join(format!("src/extra{index}.ts")), &edited)?;
        }
    }
    let (stats, lookahead) = compare_runs(serial_root, parallel_root)?;
    assert!(
        stats.contains("hits: 42"),
        "the warm run must serve persisted facts, got {stats}"
    );
    assert_eq!(
        lookahead,
        Lookahead {
            derived: 2,
            loaded: WORKSPACE_FILES - 2,
            modules: 2 * (EXTRA_MODULES - 2) + FILES_WITHOUT_TESTS,
        }
    );

    // A corrupt envelope is not taken from a worker: the loop reads it again,
    // counts it and derives the file, as the serial run does.
    for root in [serial_root, parallel_root] {
        let store = super::fact_store::TypeScriptFileFactStore::at(root);
        let entry = store.entry_path(Path::new("src/price.ts"), OWNER);
        assert!(entry.is_file(), "the run must have stored {entry:?}");
        std::fs::write(&entry, "{").map_err(|err| err.to_string())?;
    }
    let (stats, lookahead) = compare_runs(serial_root, parallel_root)?;
    assert!(
        stats.contains("corrupt_ignored: 1"),
        "the corrupt entry must be counted, got {stats}"
    );
    assert_eq!(lookahead.loaded, WORKSPACE_FILES - 1);
    Ok(())
}

#[test]
fn mapping_in_parallel_keeps_the_order_and_a_small_batch_stays_on_the_caller() {
    use super::fact_prefetch::{MAPPED_FOR_TEST, map_in_parallel};
    let mapped = |count: usize, workers: usize| {
        MAPPED_FOR_TEST.with(|mapped| mapped.set(0));
        let items: Vec<usize> = (0..count).collect();
        let doubled = map_in_parallel(&items, workers, |item| item * 2);
        assert_eq!(
            doubled,
            items.iter().map(|item| item * 2).collect::<Vec<_>>()
        );
        MAPPED_FOR_TEST.with(std::cell::Cell::get)
    };
    assert_eq!(mapped(100, 4), 100);
    assert_eq!(mapped(100, 1), 0);
    assert_eq!(mapped(7, 4), 0);
    assert_eq!(mapped(0, 4), 0);
}

#[test]
fn a_parallel_search_finds_one_hit_anywhere_and_no_more() {
    use super::fact_prefetch::any_in_parallel;
    let items: Vec<usize> = (0..100).collect();
    for workers in [1, 4] {
        for hit in [0, 57, 99] {
            assert!(any_in_parallel(&items, workers, |item| *item == hit));
        }
        assert!(!any_in_parallel(&items, workers, |item| *item == 100));
        assert!(!any_in_parallel(&[], workers, |_: &usize| true));
    }
}
