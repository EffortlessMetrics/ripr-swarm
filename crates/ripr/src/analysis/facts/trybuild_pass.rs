//! Trybuild pass-file oracle registration (#6646).
//!
//! When a qualified integration-test runner names pass fixtures with a
//! literal selection, ripr registers each matched pass file's `fn main`
//! assertions as test evidence. `compile_fail` selections and stderr pins
//! stay out of reach/credit; advisory disclosure for changed fixtures is
//! unchanged.

use super::model::{RustIndex, TestFact};
use crate::analysis::path_glob::path_glob_matches;
use crate::analysis::syntax::ra::{LineIndex, summarize_file_with_parser};
use crate::analysis::syntax::{
    TrybuildProfile, TrybuildSelection, parse_clean_source_file, trybuild_selections,
};
use crate::analysis::trybuild_fixtures::manifest_declares_trybuild;
use crate::analysis::workspace::normalize_path;
use ra_ap_syntax::AstNode;
use ra_ap_syntax::ast::{self, HasAttrs, HasName};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

pub(crate) const SYNTHETIC_PASS_TEST_NAME: &str = "ripr_trybuild_pass";

/// Why a runner selection could not be resolved to pass files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrybuildPassLimitation {
    pub(crate) code: &'static str,
    pub(crate) runner: PathBuf,
    pub(crate) line: usize,
    pub(crate) detail: String,
}

/// Register synthetic tests for trybuild-selected pass files.
pub(super) fn register_trybuild_pass_tests(
    index: &mut RustIndex,
    workspace_root: &Path,
) -> Result<Vec<TrybuildPassLimitation>, String> {
    let mut limitations = Vec::new();
    index.trybuild_pass_runners.clear();
    let runners: Vec<PathBuf> = index
        .files
        .keys()
        .filter(|path| is_trybuild_runner(path))
        .cloned()
        .collect();
    let mut registered: BTreeSet<(PathBuf, usize, String)> = index
        .tests()
        .iter()
        .map(|test| (test.file.clone(), test.start_line, test.name.clone()))
        .collect();
    // Every integration test file is a possible runner, and a package's files
    // share one manifest, so it is read once per package (#8629).
    let mut declares_trybuild: BTreeMap<String, bool> = BTreeMap::new();
    for runner in runners {
        crate::analysis::cancellation::checkpoint()?;
        let Some(file) = index.files.get(&runner) else {
            continue;
        };
        let Some(crate_dir) = package_crate_dir(&runner) else {
            continue;
        };
        let declares = *declares_trybuild
            .entry(crate_dir.clone())
            .or_insert_with(|| manifest_declares_trybuild(workspace_root, &crate_dir));
        if !declares {
            continue;
        };
        let selections = trybuild_selections(&file.source);
        if selections.is_empty() {
            continue;
        }
        for selection in selections {
            match selection.profile {
                TrybuildProfile::CompileFail => {}
                TrybuildProfile::Pass => {
                    if selection.pattern.is_none() {
                        limitations.push(TrybuildPassLimitation {
                            code: "trybuild_unresolved_pass_selection",
                            runner: runner.clone(),
                            line: selection.line,
                            detail: "trybuild pass selection is not a literal path or glob; pass a literal path or glob in `.pass(...)`, such as `tests/ui/pass_*.rs`"
                                .to_string(),
                        });
                        continue;
                    }
                    match resolve_pass_fixtures(index, workspace_root, &crate_dir, &selection) {
                        Ok(paths) => {
                            if paths.is_empty() {
                                limitations.push(TrybuildPassLimitation {
                                    code: "trybuild_zero_pass_fixtures",
                                    runner: runner.clone(),
                                    line: selection.line,
                                    detail: format!(
                                        "trybuild pass selection `{}` matched no fixtures under the qualified package",
                                        selection
                                            .pattern
                                            .as_deref()
                                            .unwrap_or("<missing>")
                                    ),
                                });
                            }
                            for fixture in paths {
                                let Some(test) = synthetic_test_from_pass_fixture(
                                    index,
                                    workspace_root,
                                    &fixture,
                                )?
                                else {
                                    continue;
                                };
                                index
                                    .trybuild_pass_runners
                                    .entry(test.file.clone())
                                    .or_default()
                                    .insert(runner.clone());
                                let key = (test.file.clone(), test.start_line, test.name.clone());
                                if !registered.insert(key) {
                                    continue;
                                }
                                let file_path = test.file.clone();
                                let id = index.test_facts.allocate(test);
                                index.test_order.push(id);
                                if let Some(owner) = index.files.get_mut(&file_path) {
                                    owner.tests.push(id);
                                }
                            }
                        }
                        Err(detail) => limitations.push(TrybuildPassLimitation {
                            code: "trybuild_unresolved_pass_selection",
                            runner: runner.clone(),
                            line: selection.line,
                            detail,
                        }),
                    }
                }
            }
        }
    }
    for path in index
        .files
        .keys()
        .filter(|path| index.files.get(*path).is_some_and(|f| !f.tests.is_empty()))
        .cloned()
        .collect::<Vec<_>>()
    {
        if let Some(owner) = index.files.get_mut(&path) {
            owner.tests.sort_by(|&left, &right| {
                let left = &index.test_facts[left];
                let right = &index.test_facts[right];
                left.start_line
                    .cmp(&right.start_line)
                    .then(left.end_line.cmp(&right.end_line))
                    .then(left.name.cmp(&right.name))
            });
        }
    }
    Ok(limitations)
}

fn is_trybuild_runner(path: &Path) -> bool {
    tests_integration_runner(path).is_some()
}

fn package_crate_dir(runner: &Path) -> Option<String> {
    tests_integration_runner(runner).map(|(crate_dir, _)| crate_dir)
}

/// Workspace-relative `.../tests/<runner>.rs` integration-test harness file.
fn tests_integration_runner(path: &Path) -> Option<(String, String)> {
    let normalized = normalize_path(path);
    let components: Vec<&str> = Path::new(&normalized)
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    if components.len() < 2 {
        return None;
    }
    let file = components[components.len() - 1];
    if components[components.len() - 2] != "tests" || !file.ends_with(".rs") {
        return None;
    }
    let crate_dir = if components.len() == 2 {
        String::new()
    } else {
        components[..components.len() - 2].join("/")
    };
    Some((crate_dir, normalized))
}

fn resolve_pass_fixtures(
    index: &RustIndex,
    workspace_root: &Path,
    crate_dir: &str,
    selection: &TrybuildSelection,
) -> Result<Vec<PathBuf>, String> {
    let Some(pattern) = selection.pattern.as_deref() else {
        return Err(
            "trybuild pass selection is not a literal path or glob; pass a literal path or glob in `.pass(...)`, such as `tests/ui/pass_*.rs`"
                .to_string(),
        );
    };
    if pattern.contains('$') || pattern.contains('{') {
        return Err(format!(
            "trybuild pass selection `{pattern}` is not a literal path or glob; pass a literal path or glob in `.pass(...)`, such as `tests/ui/pass_*.rs`"
        ));
    }
    if !pattern.starts_with("tests/ui/") {
        return Err(format!(
            "trybuild pass selection `{pattern}` is outside the qualified `tests/ui/` package profile; use a path under `tests/ui/`, such as `tests/ui/pass_*.rs`"
        ));
    }
    let mut matched = Vec::new();
    for path in index.files.keys() {
        if pattern_selects(pattern, crate_dir, path) {
            matched.push(path.clone());
        }
    }
    matched.sort();
    matched.dedup();
    if matched.is_empty()
        && crate::analysis::trybuild_fixtures::fixture_crate_dir(Path::new(pattern)).is_some()
    {
        let candidate = workspace_root.join(if crate_dir.is_empty() {
            pattern.to_string()
        } else {
            format!("{crate_dir}/{pattern}")
        });
        if candidate.is_file()
            && index
                .files
                .contains_key(&normalize_path_rel(&candidate, workspace_root))
        {
            matched.push(normalize_path_rel(&candidate, workspace_root));
        }
    }
    Ok(matched)
}

/// Whether `pattern`, given to a runner of the package at `crate_dir`, names
/// the file at `path` below that package's `tests/ui/`.
fn pattern_selects(pattern: &str, crate_dir: &str, path: &Path) -> bool {
    let normalized = normalize_path(path);
    let relative = if crate_dir.is_empty() {
        Some(normalized.as_str())
    } else {
        normalized
            .strip_prefix(crate_dir)
            .and_then(|rest| rest.strip_prefix('/'))
    };
    relative.is_some_and(|relative| {
        relative.starts_with("tests/ui/")
            && relative.ends_with(".rs")
            && path_glob_matches(pattern, relative)
    })
}

/// The files of `files` that a trybuild runner among them selects with
/// `.pass(..)`. trybuild compiles and runs such a file although no Cargo
/// target's module tree loads it (#23047).
pub(crate) fn runner_selected_pass_files(
    workspace_root: &Path,
    files: &[(&Path, &[u8])],
) -> BTreeSet<PathBuf> {
    let mut selected = BTreeSet::new();
    for (runner, bytes) in files {
        let Some(crate_dir) = package_crate_dir(runner) else {
            continue;
        };
        let Ok(source) = std::str::from_utf8(bytes) else {
            continue;
        };
        if !source.contains("trybuild")
            || !crate::analysis::trybuild_fixtures::manifest_declares_trybuild(
                workspace_root,
                &crate_dir,
            )
        {
            continue;
        }
        for selection in trybuild_selections(source) {
            let (TrybuildProfile::Pass, Some(pattern)) = (selection.profile, selection.pattern)
            else {
                continue;
            };
            selected.extend(
                files
                    .iter()
                    .filter(|(path, _)| pattern_selects(&pattern, &crate_dir, path))
                    .map(|(path, _)| path.to_path_buf()),
            );
        }
    }
    selected
}

fn normalize_path_rel(path: &Path, workspace_root: &Path) -> PathBuf {
    path.strip_prefix(workspace_root)
        .map(normalize_path)
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(normalize_path(path)))
}

fn synthetic_test_from_pass_fixture(
    index: &RustIndex,
    workspace_root: &Path,
    fixture: &Path,
) -> Result<Option<TestFact>, String> {
    let Some(file) = index.files.get(fixture) else {
        return Ok(None);
    };
    let Some(main) = pass_fn_main(&file.source)? else {
        return Ok(None);
    };
    let lines = LineIndex::new(&file.source);
    let main_line = main
        .fn_token()
        .map(|token| lines.line(token.text_range().start()))
        .ok_or_else(|| "trybuild pass fixture main missing fn token".to_string())?;
    let Some(body) = main.body() else {
        return Ok(None);
    };
    let mut synthetic = String::new();
    synthetic.push_str("#[test]\nfn ");
    synthetic.push_str(SYNTHETIC_PASS_TEST_NAME);
    synthetic.push_str("() {\n");
    synthetic.push_str(&body.to_string());
    synthetic.push_str("\n}\n");
    let Ok(facts) = summarize_file_with_parser(fixture, &synthetic) else {
        return Ok(None);
    };
    let Some(mut test) = facts
        .tests
        .into_iter()
        .find(|test| test.name == SYNTHETIC_PASS_TEST_NAME)
    else {
        return Ok(None);
    };
    let header_lines = 2;
    remap_pinned_lines(&mut test, main_line, header_lines);
    test.file = fixture.to_path_buf();
    let _ = workspace_root;
    Ok(Some(test))
}

fn pass_fn_main(source: &str) -> Result<Option<ast::Fn>, String> {
    let Some(parsed) = parse_clean_source_file(source) else {
        return Ok(None);
    };
    let main = parsed
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .find(|function| {
            function.name().is_some_and(|name| name.text() == "main") && {
                !function.attrs().any(|attr| {
                    attr.syntax()
                        .text()
                        .to_string()
                        .replace([' ', '\n', '\t'], "")
                        .starts_with("#[test")
                })
            }
        });
    Ok(main)
}

/// Project named trybuild pass-selection limits for CLI/JSON/MCP (#6646).
pub(crate) fn analysis_limitations_from(
    limitations: &[TrybuildPassLimitation],
) -> Result<Vec<crate::analysis_outcome::AnalysisLimitation>, String> {
    use crate::analysis_outcome::{
        AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
        AnalysisStage, MAX_ANALYSIS_LIMITATION_DETAIL_CHARS,
    };
    let mut out = Vec::with_capacity(limitations.len());
    for row in limitations {
        let runner = row.runner.to_string_lossy().replace('\\', "/");
        let detail = format!("{}: {} ({}:{})", row.code, row.detail, runner, row.line)
            .chars()
            .take(MAX_ANALYSIS_LIMITATION_DETAIL_CHARS)
            .collect::<String>();
        let mut limitation = AnalysisLimitation::new(
            AnalysisLimitationKind::LanguageScopeUnsupported,
            AnalysisStage::LanguageAdapter,
            AnalysisRecovery::new(
                AnalysisRecoveryKind::InspectFailure,
                "Name pass fixtures with a literal path or glob under tests/ui in a qualified trybuild runner, or add a conventional #[test] oracle.",
            )?,
        )
        .with_detail(detail)?;
        if let Ok(with_path) = limitation.clone().with_path(&runner) {
            limitation = with_path;
        }
        out.push(limitation);
    }
    Ok(out)
}

fn remap_pinned_lines(test: &mut TestFact, main_line: usize, header_lines: usize) {
    let remap = |line: usize| {
        if line <= header_lines {
            main_line
        } else {
            main_line + line - header_lines - 1
        }
    };
    for call in &mut test.calls {
        call.line = remap(call.line);
    }
    for assertion in &mut test.assertions {
        assertion.line = remap(assertion.line);
    }
    for literal in &mut test.literals {
        literal.line = remap(literal.line);
    }
    test.start_line = main_line;
    test.end_line = main_line.saturating_add(test.end_line.saturating_sub(header_lines));
}

#[cfg(test)]
#[path = "trybuild_pass/tests.rs"]
mod tests;
