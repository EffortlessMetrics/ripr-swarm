//! Static-limit analysis for the TypeScript preview adapter.
//!
//! Named limitation taxonomy (RIPR-SPEC-0085 §PR4):
//! Each limitation variant emits `typescript_limitation: <name>` as an additive
//! evidence line. Only limitations with a REAL producer are emitted here.
//! Producer status for named limitations owned by this module:
//!
//! - `typescript_table_case_unresolved` — LANDED in table-case oracle hardening
//! - `typescript_dynamic_assertion_unresolved` — LANDED in oracle hardening
//! - `typescript_oracle_helper_gated` — LANDED in helper-gated oracle disclosure
//! - `typescript_target_unresolved` — LANDED in PR 6 (cross-package ownership detection)
//! - `typescript_path_alias_unresolved` — LANDED in RIPR-SPEC-0099 (tsconfig path alias gap)
//! - `typescript_test_extraction_partial` — LANDED in partial test-extraction disclosure
//!   (template-literal titles, tagged-template `.each`, tests generated in
//!   loops/callbacks; detection only — extracting these shapes is follow-up)
//! - `typescript_spy_fabricated_observer` — LANDED in spy-oracle fabrication
//!   disclosure (#4103 shape 4: `vi.spyOn(module, name).mockReturnValue(...)`;
//!   the fabricated value is observed, not the changed sink)

use super::build_output::{BuildOutput, build_output_of};
use super::*;
use crate::analysis::committed_source::is_file_at;

mod closest_import;
mod omitted_assertion;

/// A named TypeScript limitation derived from a real detected TypeScript construct.
///
/// Each limitation carries the taxonomy `name` (the `typescript_limitation: <name>`
/// token), a `sample_source` pointing at the real AST evidence (`file:line`),
/// a `why_not_actionable` rationale, and a `repair_route` pointer to the analyzer
/// backlog. Emitted as additive evidence lines — the existing `static_limit_kind`
/// field is NOT changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptNamedLimitation {
    /// Taxonomy name, e.g. `"typescript_mock_only_observer"`.
    pub(crate) name: &'static str,
    /// `file:line` from the real AST evidence that triggered this limitation.
    pub(crate) sample_source: String,
    /// Human-readable reason why the finding is not actionable.
    pub(crate) why_not_actionable: String,
    /// Pointer to the analyzer backlog slice that would resolve this.
    pub(crate) repair_route: &'static str,
}

impl TypeScriptNamedLimitation {
    /// Emit the four additive evidence lines for this limitation.
    ///
    /// Produces (in order):
    /// - `typescript_limitation: <name>`
    /// - `typescript_limitation_sample: <name> at <sample_source>`
    /// - `typescript_limitation_why: <name> — <why_not_actionable>`
    /// - `typescript_limitation_repair_route: <name> → <repair_route>`
    pub(crate) fn evidence_lines(&self) -> Vec<String> {
        vec![
            format!("typescript_limitation: {}", self.name),
            format!(
                "typescript_limitation_sample: {} at {}",
                self.name, self.sample_source
            ),
            format!(
                "typescript_limitation_why: {} — {}",
                self.name, self.why_not_actionable
            ),
            format!(
                "typescript_limitation_repair_route: {} → {}",
                self.name, self.repair_route
            ),
        ]
    }
}

/// Build the `typescript_test_extraction_partial` named limitation from one
/// concrete detected gap (`TypeScriptTestExtractionGap` produced by
/// `tests_extract::detect_partial_test_extraction`).
///
/// CLASSIFICATION-NEUTRAL, additive disclosure only — like the alias
/// limitation: the test index keeps exactly the tests the extractor
/// supports; this limitation tells consumers the index is partial so a
/// confident `no_static_path` (and the "add a test that calls the changed
/// owner" advice) is known to be possibly false for owners whose only tests
/// use the disclosed shape. It never flips a classification.
pub(crate) fn test_extraction_partial_limitation(
    gap: &TypeScriptTestExtractionGap,
) -> TypeScriptNamedLimitation {
    TypeScriptNamedLimitation {
        name: "typescript_test_extraction_partial",
        sample_source: format!("{}:{}", normalized_path(&gap.file), gap.sample_line),
        why_not_actionable: format!(
            "the recognized test file `{}` registers tests the syntax-first extractor drops ({shape}: `{snippet}`); the test index is partial, so `no_static_path` for owners those tests would exercise can be a false negative and \"add a test that calls the changed owner\" may point at a test that already exists in an unextracted shape",
            normalized_path(&gap.file),
            shape = gap.shape,
            snippet = gap.snippet,
        ),
        repair_route: "analysis/typescript-test-extraction-shapes",
    }
}

/// Build the `typescript_conditional_assertion_credit` named limitation from
/// one concrete detected gap (`TypeScriptConditionalCreditGap` produced by
/// `tests_extract::detect_conditional_assertion_credit`).
///
/// CLASSIFICATION-NEUTRAL, additive disclosure only (#8714): the credited
/// oracle stays credited — this limitation tells consumers the assertion sits
/// under a condition static analysis cannot evaluate, so the oracle may never
/// execute at runtime. It never flips a classification.
pub(crate) fn conditional_assertion_credit_limitation(
    gap: &TypeScriptConditionalCreditGap,
) -> TypeScriptNamedLimitation {
    TypeScriptNamedLimitation {
        name: "typescript_conditional_assertion_credit",
        sample_source: format!("{}:{}", normalized_path(&gap.file), gap.sample_line),
        why_not_actionable: format!(
            "the recognized test file `{}` credits an assertion that sits under the unevaluated condition `{condition}` (e.g. a feature flag or env read); static analysis cannot tell whether that branch runs, so the credited oracle may never execute and the coverage signal can be empty",
            normalized_path(&gap.file),
            condition = gap.condition,
        ),
        repair_route: "analysis/typescript-conditional-assertion-credit",
    }
}

/// Build the `typescript_conditional_assertion_withheld` named limitation from
/// one site whose assertions the collector withheld (#17987): an `if`,
/// early `return` or `switch` on the process environment, a `return` on
/// something else outside the test (#23010), or a loop over an empty array
/// literal (`environment_gate`).
///
/// Fail-closed: the assertions earn no credit, so a finding that consults the
/// test can read `weakly_exposed` where an unconditional assertion would have
/// been credited. Nothing is promoted by it.
pub(crate) fn conditional_assertion_withheld_limitation(
    gap: &TypeScriptConditionalCreditGap,
) -> TypeScriptNamedLimitation {
    // A loop over an empty literal is named in words, not by its condition.
    let why = if super::environment_gate::reads_environment(&gap.condition)
        || gap.condition == super::environment_gate::EMPTY_LOOP
    {
        "depends on the process environment or never runs"
    } else {
        "reads nothing the test set up, such as a clock or a call on fixed values"
    };
    TypeScriptNamedLimitation {
        name: "typescript_conditional_assertion_withheld",
        sample_source: format!("{}:{}", normalized_path(&gap.file), gap.sample_line),
        why_not_actionable: format!(
            "the recognized test file `{}` holds an assertion under `{condition}`, which {why}; static analysis cannot tell that the assertion executes, so it earns no credit",
            normalized_path(&gap.file),
            condition = gap.condition,
        ),
        repair_route: "analysis/typescript-conditional-assertion-credit",
    }
}

/// Build the `typescript_conditional_registration` named limitation from one
/// test registered under an unevaluated `if` condition (#10438).
///
/// The test is indexed so it still reaches its owner, but it may never be
/// registered at runtime, so its assertions earn no credit: a finding that
/// consults it can read `reachable_unrevealed` where an unconditional test
/// would have been credited. Fail-closed; nothing is promoted by it.
pub(crate) fn conditional_registration_limitation(
    gap: &TypeScriptConditionalCreditGap,
) -> TypeScriptNamedLimitation {
    conditional_registration_named(&gap.file, gap.sample_line, &gap.condition)
}

fn conditional_registration_named(
    file: &Path,
    line: usize,
    condition: &str,
) -> TypeScriptNamedLimitation {
    if let Some(focus) = super::focused_registration::focus_named_by(condition) {
        return TypeScriptNamedLimitation {
            name: "typescript_conditional_registration",
            sample_source: format!("{}:{}", normalized_path(file), line),
            why_not_actionable: format!(
                "the recognized test file `{}` holds a focused {focus} registration, so the runner skips the file's other tests; a skipped test is indexed for reach but its assertions earn no credit",
                normalized_path(file),
            ),
            repair_route: "analysis/typescript-conditional-registration",
        };
    }
    TypeScriptNamedLimitation {
        name: "typescript_conditional_registration",
        sample_source: format!("{}:{}", normalized_path(file), line),
        // #17986: a file the `node --test` script leaves out has its own text.
        why_not_actionable: super::node_test_selection::why_not_actionable(file, condition)
            .or_else(|| super::vitest_config_selection::why_not_actionable(file, condition))
            .or_else(|| super::jest_config_selection::why_not_actionable(file, condition))
            .unwrap_or_else(|| format!(
            "the recognized test file `{}` registers a test under the unevaluated condition or loop `{condition}` (e.g. a platform or environment guard, or a loop over data static analysis cannot enumerate); static analysis cannot tell whether, or how many times, that registration runs, so the test is indexed for reach but its assertions earn no credit",
            normalized_path(file),
        )),
        repair_route: "analysis/typescript-conditional-registration",
    }
}

/// Map a `StaticLimitKind` producer to its TS-specific named limitation, if any.
///
/// Only `MockedModule` and `MissingImportGraph` are mapped here because they
/// fire from real TypeScript-specific detected constructs (`jest.mock`/`vi.mock`
/// calls and import-graph calls respectively). The other `StaticLimitKind`
/// variants (`DynamicDispatch`, `Metaprogramming`, `DecoratorIndirection`) are
/// language-agnostic and do not have a TS-specific named limitation in the
/// PR 4 taxonomy.
///
/// `file` and `line` are the changed source location used as the fallback
/// `sample_source` when no mock call site is recorded.
pub(crate) fn named_limitation_for_static_limit(
    limit: &TypeScriptStaticLimit,
    file: &Path,
    line: usize,
    kept_mock_paths: &[String],
    related_candidates: &[TypeScriptRelatedCandidate<'_>],
) -> Option<TypeScriptNamedLimitation> {
    let sample_source = match limit.kind {
        StaticLimitKind::MockedModule => {
            mocked_module_limitation_sample_source(kept_mock_paths, related_candidates, file, line)
        }
        _ => format!("{}:{}", normalized_path(file), line),
    };
    match limit.kind {
        StaticLimitKind::MockedModule => Some(TypeScriptNamedLimitation {
            name: "typescript_mock_only_observer",
            sample_source,
            why_not_actionable: "the related test file uses jest.mock/vi.mock; the adapter cannot resolve what the mock substitutes so the observed behavior is opaque".to_string(),
            repair_route: "analysis/typescript-mock-shape-resolution",
        }),
        StaticLimitKind::MissingImportGraph => Some(TypeScriptNamedLimitation {
            name: "typescript_import_graph_unresolved",
            sample_source,
            why_not_actionable: "the changed line calls an imported symbol whose implementation is not available to the syntax-only adapter; cross-module dispatch is opaque without an import graph".to_string(),
            repair_route: "analysis/typescript-import-graph",
        }),
        _ => None,
    }
}

/// Sample location for a kept `mocked_module` limit: the declaring mock call
/// (`file:line` at the `vi.mock` / `jest.mock` site), not the changed line.
/// When several kept mocks apply, pick the first by `(file, line)`. When no
/// mock call site is known, fall back to the changed line.
pub(crate) fn mocked_module_limitation_sample_source(
    kept_mock_paths: &[String],
    related_candidates: &[TypeScriptRelatedCandidate<'_>],
    fallback_file: &Path,
    fallback_line: usize,
) -> String {
    if kept_mock_paths.is_empty() {
        return format!("{}:{}", normalized_path(fallback_file), fallback_line);
    }
    let kept: std::collections::BTreeSet<&str> =
        kept_mock_paths.iter().map(String::as_str).collect();
    let mut sites: Vec<(String, usize)> = Vec::new();
    for candidate in related_candidates {
        for mock in &candidate.test.mocks_in_file {
            if !kept.contains(mock.specifier.as_str()) || mock.line == 0 {
                continue;
            }
            let file = if mock.file.as_os_str().is_empty() {
                normalized_path(&candidate.test.file)
            } else {
                normalized_path(&mock.file)
            };
            sites.push((file, mock.line));
        }
    }
    sites.sort();
    sites.dedup();
    sites
        .first()
        .map(|(file, line)| format!("{file}:{line}"))
        .unwrap_or_else(|| format!("{}:{}", normalized_path(fallback_file), fallback_line))
}

/// Build the `typescript_owner_extraction_partial` named limitation from one
/// concrete detected gap (`TypeScriptOwnerExtractionGap` produced by
/// `owners::detect_owner_extraction_gap`).
///
/// CLASSIFICATION-NEUTRAL, additive disclosure only (#4104-A): the owner
/// universe keeps exactly the owners the extractor supports; this limitation
/// tells consumers that a changed line inside the disclosed shape produces
/// NO finding, so a zero-finding `analysis_complete: true` result must not
/// be read as "the changed behavior has no owning seam or no tests".
pub(crate) fn owner_extraction_partial_limitation(
    gap: &TypeScriptOwnerExtractionGap,
) -> TypeScriptNamedLimitation {
    TypeScriptNamedLimitation {
        name: "typescript_owner_extraction_partial",
        sample_source: format!("{}:{}", normalized_path(&gap.file), gap.sample_line),
        why_not_actionable: format!(
            "the changed file `{}` contains changed lines inside an owner shape the syntax-first extractor does not index ({shape}: `{snippet}`); those lines produce no finding, so a zero-finding complete result here can mean an unsupported owner shape rather than a seam the current tests discriminate",
            normalized_path(&gap.file),
            shape = gap.shape,
            snippet = gap.snippet,
        ),
        repair_route: "analysis/typescript-owner-extraction-shapes",
    }
}

/// The recovery line for a changed line inside an owner shape the extractor
/// does not index (#17565). No static finding exists for that line, so the
/// action the user can take now is to run the tests that cover it.
pub(crate) fn owner_extraction_partial_recovery(shape: &str) -> String {
    format!(
        "ripr cannot trace into this {shape}, so the changed line has no static finding. Run the tests that cover it to check the change."
    )
}

/// Collect `typescript_relative_import_unresolved` limitations from tests
/// whose RELATIVE import name-matches the owner but resolves to no workspace
/// file (#4104-C).
///
/// Real producer: a renamed/moved module leaves the test's specifier pointing
/// at nothing. The relation layer then correctly excludes the test
/// (`owner_name_shadowed_by_unrelated_import` / no resolvable import), but
/// nothing disclosed WHY, and the generic advice suggested "add trusted
/// related-test matching" that effectively already exists. This limitation
/// names the ghost import so `no_static_path` is known to be a possible
/// false negative.
///
/// Fires when ALL hold for at least one import in an uncredited test:
/// 1. The import source is RELATIVE (`./` or `../`).
/// 2. The imported symbol name matches the owner name (default imports via
///    the local binding name; namespace imports are skipped — they cannot
///    pin a single name).
/// 3. The specifier resolves to NO workspace file (no extension or
///    `/index` variant exists under the resolved path).
///
/// CLASSIFICATION-NEUTRAL: it never flips `no_static_path`; it discloses
/// why the trusted relation is missing.
pub(crate) fn named_limitations_for_relative_import_unresolved(
    owner: &TypeScriptOwner,
    all_tests: &[TypeScriptTest],
    owner_was_credited: impl Fn(&TypeScriptTest) -> bool,
    workspace_root: &Path,
    alias_map: Option<&TsAliasMap>,
) -> Vec<TypeScriptNamedLimitation> {
    all_tests
        .iter()
        // Already credited: no gap to disclose.
        .filter(|test| !owner_was_credited(test))
        .find_map(|test| relative_import_gap(owner, test, workspace_root, alias_map))
        .map(|gap| gap.limitation)
        .into_iter()
        .collect()
}

/// The disclosure for the first of `tests` whose relative import of the owner
/// lands on its package's own build output (#15342). A specifier that resolves
/// to no workspace file is not this kind.
pub(crate) fn build_output_import_limitation<'a>(
    owner: &TypeScriptOwner,
    tests: impl IntoIterator<Item = &'a TypeScriptTest>,
    workspace_root: &Path,
    alias_map: Option<&TsAliasMap>,
) -> Option<TypeScriptNamedLimitation> {
    tests
        .into_iter()
        .filter_map(|test| relative_import_gap(owner, test, workspace_root, alias_map))
        .find(|gap| gap.build_output)
        .map(|gap| gap.limitation)
}

/// A relative import of the owner that static analysis cannot attribute.
struct RelativeImportGap {
    limitation: TypeScriptNamedLimitation,
    /// The specifier lands on the package's own build output, rather than on
    /// no workspace file at all.
    build_output: bool,
}

/// Whether a relative import plausibly targets `owner`.
fn relative_import_name_matches(owner: &TypeScriptOwner, import: &TypeScriptImport) -> bool {
    match &import.imported {
        Some(name) if name == "default" => owner.exported_as_default || import.local == owner.name,
        Some(name) => name == &owner.name,
        // Namespace imports cannot pin a single owner name — skip.
        None => false,
    }
}

/// The first unattributable relative import of the owner in `test`'s file.
fn relative_import_gap(
    owner: &TypeScriptOwner,
    test: &TypeScriptTest,
    workspace_root: &Path,
    alias_map: Option<&TsAliasMap>,
) -> Option<RelativeImportGap> {
    for import in &test.imports_in_file {
        if !is_relative_specifier(&import.source) {
            continue;
        }
        if !relative_import_name_matches(owner, import) {
            continue;
        }
        // An escaping join cannot name an in-workspace package. It
        // still needs the unresolved-import disclosure.
        let base = relative_import_base(&test.file, &import.source);
        let entry = base.as_deref().and_then(|path| {
            let module = normalized_path(path);
            alias_map
                .and_then(|map| map.own_build_entry(&test.file, &module))
                .filter(|_| !file_module_exists(workspace_root, &module))
        });
        let build_output = entry.is_some();
        let why_not_actionable = if let Some(entry) = entry {
            match entry.source.as_deref() {
                Some(source) if normalized_path_eq(&owner.file, source) => format!(
                    "test `{}` imports `{}`, whose package main `{}` is build output outside the source index. RIPR found the tracked source `{}`, but could not attribute this test to it",
                    test.name, import.source, entry.main, source
                ),
                Some(_) => continue,
                None => format!(
                    "test `{}` imports `{}`, whose package main `{}` is build output outside the source index. No unique tracked source entry could be attributed to this import",
                    test.name, import.source, entry.main
                ),
            }
        } else {
            if base.as_deref().is_some_and(|path| {
                relative_import_resolves_to_workspace_file(workspace_root, path)
            }) {
                continue;
            }
            let joined = base.as_deref().map(normalized_path).unwrap_or_default();
            match build_output_of(workspace_root, &joined).1 {
                // Followed to its source: the import is not the gap.
                BuildOutput::Source(_) => continue,
                BuildOutput::Unmapped(cause) => {
                    let (cause, action) = cause.parts();
                    format!(
                        "test `{}` calls `{}` from build output (`{}`) that ripr could not tie to a source file, because {cause}; {action}",
                        test.name, owner.name, import.source
                    )
                }
                BuildOutput::Elsewhere => format!(
                    "test `{}` name-calls owner `{}` via relative specifier `{}`, which resolves to no workspace file (module renamed or moved without updating the import?); the test is therefore excluded from trusted relations, so `no_static_path` for this owner can be a false negative",
                    test.name, owner.name, import.source
                ),
            }
        };
        return Some(RelativeImportGap {
            limitation: TypeScriptNamedLimitation {
                name: "typescript_relative_import_unresolved",
                sample_source: format!("{}:{}", normalized_path(&test.file), test.line),
                why_not_actionable,
                repair_route: "analysis/typescript-relative-import-resolution",
            },
            build_output,
        });
    }
    None
}

/// Whether the relative import hits an indexed-language extension or index file.
fn relative_import_resolves_to_workspace_file(workspace_root: &Path, base: &Path) -> bool {
    // Forward-slash spelling: PathBuf accepts it on every platform and it
    // keeps the candidate list separator-stable.
    let base_str = base.to_string_lossy().replace('\\', "/");
    let extensions = [".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs"];
    let mut candidates: Vec<PathBuf> = vec![base.to_path_buf()];
    for ext in extensions {
        if base_str.is_empty() {
            // `require('..')` from `test/`: the workspace root directory
            // itself, whose only file candidates are its `index` files. An
            // empty base must never become a rooted `/index.js` probe.
            candidates.push(PathBuf::from(format!("index{ext}")));
        } else {
            candidates.push(PathBuf::from(format!("{base_str}{ext}")));
            candidates.push(PathBuf::from(format!("{base_str}/index{ext}")));
        }
    }
    // TypeScript's JS-extension rewrite (moduleResolution node16/bundler):
    // an ESM-style `./util.js` specifier may resolve to the `util.ts` /
    // `util.tsx` source (`.mjs` -> `.mts`, `.cjs` -> `.cts`, `.jsx` ->
    // `.tsx`). Rewritten candidates are APPENDED, never substituted: dotted
    // module names that are not JS-extension spellings (e.g. `./bar.v2`)
    // must keep resolving to `bar.v2.ts` by plain extension-append — a
    // `Path::with_extension`-style replacement would turn `bar.v2` into
    // `bar.ts` and resolve against an unrelated file (review #4138).
    if let Some(name) = base
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        && let Some((stem, ext)) = name.rsplit_once('.')
        && !stem.is_empty()
    {
        let parent = base.parent().unwrap_or(Path::new(""));
        for target in typescript_rewrite_targets(ext) {
            candidates.push(parent.join(format!("{stem}.{target}")));
        }
    }
    candidates
        .iter()
        .any(|candidate| is_file_at(&workspace_root.join(candidate)))
}

/// Collect `typescript_target_unresolved` limitations from tests that reference
/// the owner by name but whose ownership cannot be resolved.
///
/// Real producers:
///
/// 1. **Cross-package exclusion**: a test in a *different* package references
///    the owner by call name (`contains_call_name`) or via an import, and the
///    relation layer did not admit it (`related`). A cross-package test whose
///    import resolves to the owner's file is admitted (#4552) and skipped.
///
/// 2. **Direct-call with no resolvable import**: `contains_call_name` is true
///    in a test outside the owner's file, but no import in that test resolves
///    to the owner source — the adapter cannot confirm ownership.
///
/// INVARIANT: this function is ONLY called when `workspace_root` is `Some`
/// (i.e. when the package-local filter is active).  It is NOT called
/// speculatively.
///
/// `candidates` is the owner's relation-index enumeration, computed once by the
/// caller and shared with the spy-fabrication scan (#10925).
pub(crate) fn named_limitations_for_unresolved_ownership_from_candidates(
    owner: &TypeScriptOwner,
    candidates: &[&TypeScriptTest],
    workspace_root: &Path,
    related: &[TypeScriptRelatedCandidate<'_>],
) -> Vec<TypeScriptNamedLimitation> {
    let mut limitations: Vec<TypeScriptNamedLimitation> = Vec::new();
    let mut saw_target_unresolved = false;

    let package_scope = OwnerPackageScope::new(&owner.file, workspace_root);
    // #10028: a test can only fire here when it references the owner by a
    // body call/name or an owner-matching import — exactly the relation
    // index's keys — so the indexed candidates are a sound superset.
    for &test in candidates {
        if saw_target_unresolved {
            break;
        }
        // A cross-package test the relation layer already admitted through an
        // import anchored to the owner's file (#4552) is resolved ownership.
        if related
            .iter()
            .any(|candidate| std::ptr::eq(candidate.test, test))
        {
            continue;
        }
        // Only consider tests that are NOT in the same package — cross-package
        // ones are the real producer.  Within-package tests are handled by the
        // normal candidate logic.
        if package_scope.contains(&test.file) {
            continue;
        }
        // Check whether this cross-package test actually references the owner
        // by a call or import — i.e. it WOULD have been a candidate if the
        // package-local filter were absent.
        let has_owner_reference = contains_call_name(&test.body_text, &owner.name)
            || test.imports_in_file.iter().any(|import| {
                import_source_matches_owner_text(import, &test.file, owner)
                    && import_references_owner_by_name(import, &test.body_text, owner)
            });

        if !has_owner_reference {
            continue;
        }

        let sample_source = format!("{}:{}", normalized_path(&test.file), test.line);
        limitations.push(TypeScriptNamedLimitation {
            name: "typescript_target_unresolved",
            sample_source,
            why_not_actionable: format!(
                "test `{}` in `{}` references owner `{}` by name but is in a different package \
                 (`{}`); cross-package ownership cannot be resolved without an import graph \
                 — the adapter cannot confirm this test observes the changed source",
                test.name,
                normalized_path(&test.file),
                owner.name,
                normalized_path(&test.file)
                    .split('/')
                    .take(2)
                    .collect::<Vec<_>>()
                    .join("/"),
            ),
            repair_route: "analysis/typescript-cross-package-ownership",
        });
        saw_target_unresolved = true;
    }
    limitations
}

/// Collect `typescript_path_alias_unresolved` limitations from tests whose
/// non-relative imports plausibly target the owner but could not be resolved.
///
/// This is the ALWAYS-ON honesty disclosure per RIPR-SPEC-0099:
///
/// Fires when ALL of the following hold for at least one import in a test:
/// 1. The import source is NON-RELATIVE (does not start with `./` or `../`).
/// 2. The imported symbol name matches the owner's exported name (name-matched).
/// 3. The import source did NOT resolve to the owner file (no credit given).
///
/// Condition (3) covers both the flag-OFF path (no alias map) AND the flag-ON
/// but ambiguous path (alias map present but no unique file found).
///
/// The limitation is CLASSIFICATION-NEUTRAL: it does NOT flip `no_static_path`
/// to `exposed`; it only adds disclosure evidence explaining why the path may
/// be incomplete.  Do NOT emit it for ordinary third-party imports (e.g.
/// `lodash`, `react`) where the imported name does NOT match the owner name.
///
/// `owner_was_credited` is true when the test was already included in
/// `related` (i.e. resolution succeeded); in that case we must NOT emit the
/// limitation for the same import (we would be disclosing a gap that isn't
/// there).
///
/// `alias_map` carries the same map the resolver used (None when the
/// flag is explicitly false OR the flag-ON load fail-closed); its typed
/// `unresolve_cause_for` keeps the advice honest by naming the actual
/// fail-closed cause (absolute baseUrl / no patterns / unmatched pattern /
/// unresolved candidate) instead of a generic message.
///
/// `alias_unavailable` carries the typed flag-ON load gap (#4106-B): when the
/// flag is on and the map is None, the advice names the REAL cause (missing
/// config / unparseable JSON(C) / unsupported `extends` /
/// unreadable config) instead of telling the user to enable a flag that is
/// already enabled. A None map with a None gap means the flag was explicitly set false — the
/// only case where "set the flag back to true" advice is honest.
pub(crate) fn alias_gap_for_unresolved_import(
    owner: &TypeScriptOwner,
    all_tests: &[TypeScriptTest],
    owner_was_credited: impl Fn(&TypeScriptTest) -> bool,
    alias_map: Option<&TsAliasMap>,
    alias_unavailable: Option<&TsAliasMapLoadGap>,
    workspace_root: Option<&Path>,
) -> Option<TsAliasGapDisclosure> {
    for test in closest_import::closest_import_first(owner, all_tests) {
        if owner_was_credited(test) {
            // Already credited — no gap to disclose.
            continue;
        }
        for import in &test.imports_in_file {
            // Only non-relative specifiers are candidates for alias gap.
            if is_relative_specifier(&import.source) {
                continue;
            }
            // Runner imports are never workspace path aliases to a production owner
            // (#16971; token coincidence such as `describe` from `vitest` vs a method
            // named `describe` is not owner-plausible).
            if super::admission::is_runner_module_source(&import.source) {
                continue;
            }
            // Name-matched: the imported symbol must match the owner's name.
            // A default import records `imported: "default"`, which matches NO
            // owner by symbol name — it only plausibly targets the owner when
            // the LOCAL binding name matches (`import applyDiscount from ...`).
            // Without the local-binding check, any `import React from 'react'`
            // in an uncredited test would false-fire this limitation.
            let name_matches = match &import.imported {
                Some(name) if name == "default" => import.local == owner.name,
                Some(name) => name == &owner.name,
                None if import.namespace => {
                    // Namespace import: name match is always possible; accept.
                    true
                }
                None => false,
            };
            // Default-import name check: only if the local binding name matches
            // (enforced in `name_matches` above). For namespace imports, always
            // consider as plausible.
            let plausible_owner_import = if import.namespace {
                // `import * as X from '@/module'` — plausible if X.ownerName is called
                false // namespace imports don't pinpoint a single name — skip
            } else {
                name_matches
            };
            if !plausible_owner_import {
                continue;
            }
            // This import is name-matched and non-relative and did not credit the owner.
            // Cause selection (#4106-B): a present map names its own fail-closed
            // cause; an absent map is either flag-off (the only honest "enable
            // the flag" case) or a typed flag-ON load gap naming the real
            // config problem.
            // A map that carries only workspace package names (#4554) has no
            // tsconfig of its own: its advice is the flag-off / load-gap one.
            // A specifier naming a workspace package (#4769) failed in its
            // own manifest; tsconfig advice would send the user elsewhere.
            // The importer's own package config governs its aliases (#12754):
            // derive the cause, and whether a workspace package is the
            // question, from that governing map rather than the root one.
            let importer_map = alias_map
                .map(|map| super::related_tests::importer_alias_map(map, map.root(), &test.file));
            let nested_map = match &importer_map {
                Some(super::related_tests::ImporterAliasMap::Nested(map)) => Some(map.as_ref()),
                _ => None,
            };
            let nested_unavailable = match (&importer_map, alias_map) {
                (
                    Some(super::related_tests::ImporterAliasMap::NestedUnavailable(dir)),
                    Some(map),
                ) => super::related_tests::unavailable_config_claims(map, dir, &import.source),
                _ => false,
            };
            let package_dir = if nested_unavailable {
                None
            } else {
                match nested_map {
                    Some(map) => map.workspace_package_dir_for(&import.source),
                    None => alias_map.and_then(|map| map.workspace_package_dir_for(&import.source)),
                }
            };
            // A package that neither holds the owner nor depends on the one that
            // does exports another function of the same name (#22910).
            if package_dir.is_some()
                && let Some(map) = nested_map.or(alias_map)
                && !map.workspace_package_may_load(&import.source, &owner.file)
            {
                continue;
            }
            // A tsconfig/import map that resolves the specifier to a concrete workspace
            // module (including a same-named decoy) is not an unresolved alias gap.
            if package_dir.is_none() {
                match super::related_tests::import_source_resolution(
                    &test.file,
                    &import.source,
                    owner,
                    alias_map,
                    workspace_root,
                ) {
                    super::related_tests::ImportSourceResolution::OwnerModule
                    | super::related_tests::ImportSourceResolution::OtherModule => continue,
                    super::related_tests::ImportSourceResolution::Unresolved => {}
                }
            }
            let tsconfig_map = nested_map.or_else(|| alias_map.filter(|map| map.has_tsconfig()));
            // The module is known; the test just never loads it (#20821).
            let replaced_by = test
                .mocks_in_file
                .iter()
                .find(|mock| mock.specifier() == import.source);
            // A workspace package import whose module is known (#20900): the
            // manifest is right, and what is missing is a call to follow.
            let resolved_module = package_dir
                .as_ref()
                .filter(|_| replaced_by.is_none())
                .and_then(|_| {
                    super::related_tests::normalized_relative_import_module(
                        &test.file,
                        &import.source,
                        alias_map,
                        workspace_root,
                    )
                });
            let (cause_text, recovery_hint) = match (tsconfig_map, alias_unavailable) {
                _ if let Some(mock) = replaced_by => (
                    format!(
                        "{} replaces that module for this test (a module mock or a runner alias onto another file)",
                        mock_site(mock, &test.file)
                    ),
                    "add a test that loads the real module, for credit".to_string(),
                ),
                _ if nested_unavailable => (
                    "the importing file's nearest package tsconfig.json/jsconfig.json declares compilerOptions.paths but cannot be followed exactly (an unreadable references entry, a package-name extends form, an unreadable or invalid config, or both tsconfig.json and jsconfig.json declaring paths)".to_string(),
                    "declare compilerOptions.paths together with compilerOptions.baseUrl in that package config, or extend only relative config files inside the workspace, for credit".to_string(),
                ),
                // The test does call it, and no relation was found: a mock or
                // a spy of the owner, or a chain ripr cannot follow. Telling
                // the reader to call it would be untrue.
                _ if resolved_module.is_some()
                    && super::related_tests::contains_test_call_name(test, &import.local) =>
                {
                    (
                        format!(
                            "ripr cannot tell whether the call of `{}` in that test reaches the changed owner (a mock, a spy, a wrapper, a re-export or another function of that name may stand between them)",
                            import.local
                        ),
                        String::new(),
                    )
                }
                _ if let Some(module) = &resolved_module => {
                    // A default import is known to the reader by its local name.
                    let name = match import.imported.as_deref() {
                        Some(name) if name != "default" => name,
                        _ => &import.local,
                    };
                    (
                        format!(
                            "ripr found no call of `{name}` from `{module}` that it can follow in that test"
                        ),
                        "a direct call there, with the real module loaded, lets ripr check whether the test reaches the changed owner".to_string(),
                    )
                }
                _ if package_dir.is_some() => {
                    let manifest = package_dir
                        .map(|dir| normalized_path(&dir.join("package.json")))
                        .unwrap_or_default();
                    (
                        format!(
                            "the specifier names a workspace package whose {manifest} does not map it to exactly one source file in the workspace"
                        ),
                        format!(
                            "add a condition such as `source` to that export in {manifest} pointing at the source file, or import the file by relative path"
                        ),
                    )
                }
                (Some(map), _) => {
                    let (cause, hint) = map.unresolve_cause_for(&import.source).parts();
                    (cause.to_string(), hint.to_string())
                }
                (None, Some(gap)) => gap.parts(),
                (None, None) => {
                    let (cause, hint) = TsAliasUnresolveCause::MapUnavailable.parts();
                    (cause.to_string(), hint.to_string())
                }
            };
            let sample_source = format!("{}:{}", normalized_path(&test.file), test.line);
            let imported = import
                .imported
                .as_deref()
                .unwrap_or(&owner.name)
                .to_string();
            let limitation = TypeScriptNamedLimitation {
                name: "typescript_path_alias_unresolved",
                sample_source,
                why_not_actionable: format!(
                    "test `{}` imports `{}` from non-relative specifier `{}` \
                     which plausibly targets owner `{}` in `{}`, {}{}",
                    test.name,
                    imported,
                    import.source,
                    owner.name,
                    normalized_path(&owner.file),
                    if resolved_module.is_some() {
                        format!("and resolves to a workspace file, but {cause_text}")
                    } else {
                        format!(
                            "but the adapter could not resolve the specifier to a unique workspace file because {cause_text}"
                        )
                    },
                    advice_clause(&recovery_hint),
                ),
                repair_route: "analysis/typescript-tsconfig-path-alias-resolution",
            };
            return Some(TsAliasGapDisclosure {
                limitation,
                test_name: test.name.clone(),
                imported,
                specifier: import.source.clone(),
                resolved: resolved_module.is_some(),
                cause: cause_text,
                recovery_hint,
            });
        }
    }
    None
}

/// `recovery_hint` as a closing clause; nothing when there is no true advice.
fn advice_clause(recovery_hint: &str) -> String {
    if recovery_hint.is_empty() {
        String::new()
    } else {
        format!("; {recovery_hint}")
    }
}

/// Where `mock` is declared, as `file:line`; the file alone without a line.
fn mock_site(mock: &TypeScriptMockRegistration, test_file: &Path) -> String {
    let file = if mock.file.as_os_str().is_empty() {
        normalized_path(test_file)
    } else {
        normalized_path(&mock.file)
    };
    match mock.line {
        0 => format!("`{file}`"),
        line => format!("`{file}:{line}`"),
    }
}

/// The first uncredited, name-matched, non-relative owner import the adapter
/// could not resolve (#4550), with the same typed cause and recovery hint the
/// `typescript_path_alias_unresolved` limitation carries.
///
/// The classifier uses it for the limitation's evidence lines and, when no
/// test reaches the owner, to name the unresolved import in the no-reach
/// `missing` summary and next step instead of claiming no test references
/// the owner. It never changes the exposure class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TsAliasGapDisclosure {
    pub(crate) limitation: TypeScriptNamedLimitation,
    test_name: String,
    imported: String,
    specifier: String,
    /// The specifier resolves; `cause` says what is missing instead (#20900).
    resolved: bool,
    cause: String,
    recovery_hint: String,
}

impl TsAliasGapDisclosure {
    /// No-reach `missing` summary naming the importing test, the specifier
    /// and the typed cause.
    pub(crate) fn no_static_path_missing(&self, owner_name: &str) -> String {
        // A resolved import may well be called, so only the relation is denied.
        let (link, rest) = if self.resolved {
            (
                "resolves to a workspace file, but",
                format!("ripr related no test to `{owner_name}`"),
            )
        } else {
            (
                "ripr did not resolve to a workspace file because",
                format!("no resolved test references `{owner_name}(`"),
            )
        };
        format!(
            "Test `{}` imports `{}` through non-relative specifier `{}`, which {link} {}; {rest}.",
            self.test_name, self.imported, self.specifier, self.cause,
        )
    }

    /// Preview advisory when the unresolved import caps the verdict at
    /// `static_unknown` (#16971).
    pub(crate) fn static_unknown_recommendation(&self) -> String {
        format!(
            "TypeScript preview advisory: test `{}` imports `{}` through non-relative specifier `{}`, which {} {}{}. That evidence cannot show whether a related test reaches the changed owner, so check by hand. No repair packet is emitted.",
            self.test_name,
            self.imported,
            self.specifier,
            if self.resolved {
                "resolves to a workspace file, but"
            } else {
                "ripr did not resolve because"
            },
            self.cause,
            advice_clause(&self.recovery_hint)
        )
    }
}

/// Collect `typescript_spy_fabricated_observer` limitations from tests that
/// spy on the owner and fabricate its return value (#4103 shape 4).
///
/// Real producer: `related_tests::test_fabricates_owner_spy` detects
/// `vi.spyOn(module, 'ownerName')` / `jest.spyOn(...)` combined with a
/// `.mockReturnValue(...)`/`.mockImplementation(...)` family call in the same
/// test body. Assertions on the spied name observe the fabricated value, not
/// the changed sink, so the finding must not present the test as an owner
/// observer; the relation gate already refuses the trusted relation, and this
/// limitation names why.
///
/// `candidates` is the owner's relation-index enumeration, computed once by the
/// caller and shared with the unresolved-ownership scan (#10925).
pub(crate) fn named_limitations_for_spy_fabrication_from_candidates(
    owner: &TypeScriptOwner,
    candidates: &[&TypeScriptTest],
    reexport_index: &ReExportIndex,
) -> Vec<TypeScriptNamedLimitation> {
    let mut limitations: Vec<TypeScriptNamedLimitation> = Vec::new();
    // #10028: spy fabrication names the owner in the test body (the
    // fabricated-call string literal or a default-import binding), so the
    // indexed candidates are a sound superset of potential producers.
    for &test in candidates {
        // #21730: `spyOn(raf, 'default')` replaces the default export of the
        // module `raf` names, not every default-exported function.
        let other_default = |local: &str| {
            reexport_index.is_other_default_spy(test, owner, local)
                || reexport_index.spies_other_own_default(test, owner, local)
        };
        if fabricates_owner_spy_beside(test, owner, &other_default) {
            limitations.push(TypeScriptNamedLimitation {
                name: "typescript_spy_fabricated_observer",
                sample_source: format!("{}:{}", normalized_path(&test.file), test.line),
                why_not_actionable: format!(
                    "test `{}` replaces `{}` via vi.spyOn/jest.spyOn with a fabricated return value; the observed value does not flow from the changed sink",
                    test.name, owner.name
                ),
                repair_route: "analysis/typescript-spy-oracle-resolution",
            });
            break;
        }
        // #15939: the same limitation for a replacement the
        // spy guard does not read (a stub, a member assignment, a spy
        // fabricated in a hook).
        if matches!(
            owner.owner_kind,
            OwnerKind::Method | OwnerKind::ClassMethod | OwnerKind::ModuleFunction
        ) {
            continue;
        }
        if let Some(replacement) = super::function_replacement::owner_replacement_beside(
            test,
            owner,
            reexport_index,
            &other_default,
        ) {
            limitations.push(TypeScriptNamedLimitation {
                name: "typescript_spy_fabricated_observer",
                sample_source: format!("{}:{}", normalized_path(&test.file), test.line),
                why_not_actionable: replaced_owner_reason(replacement, &test.name, &owner.name),
                repair_route: "analysis/typescript-spy-oracle-resolution",
            });
            break;
        }
    }
    limitations
}

/// Why a file-level replacement withholds the owner. Only a replacement
/// that names the owner says the owner is replaced (#21706).
fn replaced_owner_reason(
    replacement: super::function_replacement::OwnerReplacement,
    test: &str,
    owner: &str,
) -> String {
    use super::function_replacement::OwnerReplacement;
    let what = match replacement {
        // #21857: the target or the member name is not read.
        OwnerReplacement::NotRuledOut => {
            return format!(
                "ripr cannot rule out that the file of test `{test}` replaces `{owner}` on its module object (it writes or stubs through an object or a member name that ripr does not read); the observed value may not flow from the changed sink"
            );
        }
        OwnerReplacement::Named => format!(
            "replaces `{owner}` on its module object (a stub, a member assignment or a spy fabricated outside the test body)"
        ),
        OwnerReplacement::Unnamed => format!(
            "replaces the module loader or stubs an object that cannot be identified, which may replace `{owner}`"
        ),
        OwnerReplacement::ModuleTable => {
            format!("writes the module cache with a key that may name the module of `{owner}`")
        }
    };
    format!(
        "the file of test `{test}` {what}; the observed value does not flow from the changed sink"
    )
}

/// Test-only convenience: enumerate the relation-index candidates itself.
#[cfg(test)]
pub(crate) fn named_limitations_for_unresolved_ownership(
    owner: &TypeScriptOwner,
    all_tests: &[TypeScriptTest],
    relation_index: &RelationIndex,
    workspace_root: &Path,
    related: &[TypeScriptRelatedCandidate<'_>],
) -> Vec<TypeScriptNamedLimitation> {
    let candidates = relation_index.candidates(owner, all_tests);
    named_limitations_for_unresolved_ownership_from_candidates(
        owner,
        &candidates,
        workspace_root,
        related,
    )
}

/// Check whether an import source (relative path) resolves to the same module
/// path as the owner file, given the test file's location.
///
/// Use the related-test module identity authority even for this advisory
/// cross-package reference gate; two independent suffix lists could silently
/// disagree on whether the test names this owner.
fn import_source_matches_owner_text(
    import: &TypeScriptImport,
    test_file: &Path,
    owner: &TypeScriptOwner,
) -> bool {
    super::related_tests::import_source_matches_owner(import, test_file, owner, None, None)
}

#[cfg(test)]
mod module_identity_tests;

fn import_references_owner_by_name(
    import: &TypeScriptImport,
    body_text: &str,
    owner: &TypeScriptOwner,
) -> bool {
    if import.namespace {
        contains_member_call_name(body_text, &import.local, &owner.name)
    } else {
        import.imported.as_deref() == Some(owner.name.as_str())
            && contains_call_name(body_text, &import.local)
    }
}

fn contains_member_call_name(body_text: &str, object_name: &str, method_name: &str) -> bool {
    let needle = format!("{object_name}.{method_name}(");
    body_text.match_indices(&needle).any(|(idx, _)| {
        has_member_call_boundary(body_text, idx)
            && !line_prefix_looks_like_comment_or_string(body_text, idx)
            && !inside_block_comment(body_text, idx)
    })
}

/// Collect named oracle-based limitations from oracle-eligible related candidates.
///
/// Scans oracle-eligible related tests for real producers:
///
/// - assertion-helper call wrapping the changed owner call with no direct
///   extracted assertion → `typescript_oracle_helper_gated`
///   Real producer: the test body contains an `assert*` / `expect*` helper call
///   whose argument list includes the changed owner call, but the syntax-first
///   assertion extractor found no supported direct assertion. This is a
///   limitation only; the helper's semantics are not credited.
///
/// - `OracleKind::Snapshot` → `typescript_snapshot_discriminator_unresolved`
///   Real producer: `oracle.rs::oracle_for_matcher` already recognises
///   `toMatchSnapshot`/`toMatchInlineSnapshot` as `OracleKind::Snapshot`.
///
/// - `OracleKind::Unknown` with a non-empty matcher string →
///   `typescript_custom_matcher_unresolved`
///   Real producer: any `expect(x).<matcher>(...)` call whose matcher name is
///   NOT in `oracle.rs`'s recognised set returns `OracleKind::Unknown`. The
///   matcher string is real AST evidence from the oxc-parsed call expression.
///
/// - `has_dynamic_matcher_arg = true` → `typescript_dynamic_assertion_unresolved`
///   Real producer: `oracle.rs::extract_matcher_expected_value` returns
///   `has_dynamic_matcher_arg = true` when the matcher argument is a
///   non-literal dynamic expression (a variable, function call, or computed
///   value). This is a PR 5 addition — the producer now exists.
///
/// - table-form test with `has_dynamic_matcher_arg = true` →
///   `typescript_table_case_unresolved`
///   Real producer: `tests_extract.rs::call_callee_is_active_each_declaration` accepts array-form
///   `test.each(...)` / `it.each(...)` calls and stores the call source in
///   `TypeScriptTest::body_text`. When the matcher expected value is a row
///   variable, syntax-only preview evidence cannot bind the row to a concrete
///   expected value.
///
pub(crate) fn named_limitations_for_oracle_candidates(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    probe_family: &ProbeFamily,
    argument_witnesses: &[bool],
) -> Vec<TypeScriptNamedLimitation> {
    // Only consider oracle-eligible candidates (direct call, imported call, etc.)
    // Heuristic-only (name/proximity) links are not oracle-eligible and cannot
    // produce oracle-based limitation evidence.
    let mut limitations: Vec<TypeScriptNamedLimitation> = Vec::new();
    let mut saw_oracle_helper_gated = false;
    let mut saw_snapshot = false;
    let mut saw_custom_matcher = false;
    let mut saw_match_object_scalar = false;
    let mut saw_table_case = false;
    let mut saw_dynamic_assertion = false;

    let mut saw_conditional_registration = false;

    for (index, candidate) in candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| c.relation.uses_oracle())
    {
        // #10438: a registration under an unevaluated `if` reaches the owner
        // but earns no credit; its emptied assertion list is not a helper-
        // gated or unresolved oracle, so name the real cause instead.
        if let Some(condition) = &candidate.test.conditional_registration {
            if !saw_conditional_registration {
                limitations.push(conditional_registration_named(
                    &candidate.test.file,
                    candidate
                        .test
                        .factory_call_line
                        .unwrap_or(candidate.test.line),
                    condition,
                ));
                saw_conditional_registration = true;
            }
            continue;
        }
        if candidate.test.assertions.is_empty()
            && let Some(gap) = omitted_assertion::limitation(owner, candidate.test)
        {
            saw_custom_matcher |= gap.name == "typescript_custom_matcher_unresolved";
            if !limitations.iter().any(|existing| existing.name == gap.name) {
                limitations.push(gap);
            }
        } else if !saw_oracle_helper_gated
            && candidate.test.assertions.is_empty()
            && let Some((helper_name, helper_line)) =
                oracle_helper_gated_call(owner, candidate.test)
        {
            let sample = format!("{}:{}", normalized_path(&candidate.test.file), helper_line);
            let why = format!(
                "the test calls assertion helper `{helper_name}(...)` around owner `{}`; the adapter cannot inspect the helper body or prove its oracle semantics from the test call site",
                owner.name
            );
            limitations.push(TypeScriptNamedLimitation {
                name: "typescript_oracle_helper_gated",
                sample_source: sample,
                why_not_actionable: why,
                repair_route: "analysis/typescript-oracle-helper-resolution",
            });
            saw_oracle_helper_gated = true;
        }
        for assertion in &candidate.test.assertions {
            // Snapshot limitation: `toMatchSnapshot` / `toMatchInlineSnapshot`
            // A literal inline snapshot pins its value (RIPR-SPEC-0247 rule 3).
            if matches!(assertion.oracle_kind, OracleKind::Snapshot)
                && assertion.oracle_strength.rank() < OracleStrength::Strong.rank()
                && !saw_snapshot
            {
                let sample = format!(
                    "{}:{}",
                    normalized_path(&candidate.test.file),
                    candidate.test.evidence_line(assertion)
                );
                limitations.push(TypeScriptNamedLimitation {
                    name: "typescript_snapshot_discriminator_unresolved",
                    sample_source: sample,
                    why_not_actionable: if assertion.matcher == "snapshot" {
                        "the test uses AVA t.snapshot; the stored snapshot is not read, so it does not establish an expected value for the changed behavior".to_string()
                    } else {
                        "the test uses toMatchSnapshot/toMatchInlineSnapshot; the available snapshot evidence does not establish an expected value for the changed behavior, which may not be caught by a stale snapshot".to_string()
                    },
                    repair_route: "analysis/typescript-snapshot-oracle-hardening",
                });
                saw_snapshot = true;
            }
            // Custom matcher limitation: Unknown oracle with a real, non-empty matcher string.
            // `oracle.rs::oracle_for_matcher` returns `OracleKind::Unknown` for any matcher
            // not in the recognised set. The matcher field is the real AST identifier from the
            // `expect(x).<matcher>(...)` call expression — it is genuine AST evidence, not invented.
            // RIPR-SPEC-0250 rule 4: `toMatchObject(<scalar literal>)` is a
            // recognised matcher whose meaning depends on the runner, so it
            // names its own limitation instead of "unrecognised matcher".
            if matches!(assertion.oracle_kind, OracleKind::Unknown)
                && match_object_scalar_expected(assertion)
                && !saw_match_object_scalar
            {
                let sample = format!(
                    "{}:{}",
                    normalized_path(&candidate.test.file),
                    candidate.test.evidence_line(assertion)
                );
                limitations.push(TypeScriptNamedLimitation {
                    name: "typescript_match_object_scalar_unresolved",
                    sample_source: sample,
                    why_not_actionable: "the test calls `.toMatchObject(...)` with a scalar literal, which Vitest compares for plain equality and Jest rejects with a matcher error, so the adapter cannot tell what it pins".to_string(),
                    repair_route: "analysis/typescript-match-object-scalar-runner",
                });
                saw_match_object_scalar = true;
            } else if matches!(assertion.oracle_kind, OracleKind::Unknown)
                && !assertion.matcher.is_empty()
                && !match_object_scalar_expected(assertion)
                && !saw_custom_matcher
            {
                let sample = format!(
                    "{}:{}",
                    normalized_path(&candidate.test.file),
                    candidate.test.evidence_line(assertion)
                );
                let why = format!(
                    "the test uses an unrecognised matcher `.{}(...)`; the adapter cannot classify its oracle strength without knowing the matcher's semantics",
                    assertion.matcher
                );
                limitations.push(TypeScriptNamedLimitation {
                    name: "typescript_custom_matcher_unresolved",
                    sample_source: sample,
                    why_not_actionable: why,
                    repair_route: "analysis/typescript-custom-matcher-resolution",
                });
                saw_custom_matcher = true;
            }
            // Dynamic assertion limitation: the matcher argument is a non-literal
            // dynamic expression (variable, function call, computed value).
            // Real producer: `oracle.rs::extract_matcher_expected_value` sets
            // `has_dynamic_matcher_arg = true` for such cases (RIPR-SPEC-0085 §PR5).
            // A `toMatchObject(<const>)` argument whose test-body literal was
            // read (RIPR-SPEC-0250 example 5) is resolved, so it is not listed.
            // A dynamic argument only hides a discriminator for this change
            // when the assertion is in the seam's oracle family
            // (RIPR-SPEC-0104): an unresolved error expectation cannot pin a
            // returned value or predicate, and vice versa. That family
            // condition scopes the dynamic-assertion limitation only; the
            // table-case limitation below keeps its original rule.
            if assertion.has_dynamic_matcher_arg
                && argument_witnesses.get(index) != Some(&true)
                && assertion.expected_object_const.is_none()
                && !saw_dynamic_assertion
            {
                if table_case_test(candidate.test) && !saw_table_case {
                    let sample = format!(
                        "{}:{}",
                        normalized_path(&candidate.test.file),
                        candidate.test.evidence_line(assertion)
                    );
                    let why = format!(
                        "the table-driven test `{}` uses a row-derived dynamic value in `.{}(...)`; the adapter cannot statically bind table rows to concrete expected values",
                        candidate.test.name, assertion.matcher
                    );
                    limitations.push(TypeScriptNamedLimitation {
                        name: "typescript_table_case_unresolved",
                        sample_source: sample,
                        why_not_actionable: why,
                        repair_route: "analysis/typescript-table-case-resolution",
                    });
                    saw_table_case = true;
                }
                if ts_oracle_kind_matches_seam(&assertion.oracle_kind, probe_family) {
                    let sample = format!(
                        "{}:{}",
                        normalized_path(&candidate.test.file),
                        candidate.test.evidence_line(assertion)
                    );
                    let why = dynamic_assertion_why(
                        &assertion.matcher,
                        assertion.dynamic_expected_text.as_deref(),
                    );
                    limitations.push(TypeScriptNamedLimitation {
                        name: "typescript_dynamic_assertion_unresolved",
                        sample_source: sample,
                        why_not_actionable: why,
                        repair_route: "analysis/typescript-dynamic-assertion-resolution",
                    });
                    saw_dynamic_assertion = true;
                }
            }
        }
    }
    limitations
}

/// Words an unresolved expected value for the shape it actually has (#15331).
/// Wording only: the assertion stays unresolved and no oracle strength is
/// upgraded. The consumer in `output::typescript_packet_projection` keys off
/// the shape phrases below, so they are one contract.
fn dynamic_assertion_why(matcher: &str, expected_text: Option<&str>) -> String {
    const TAIL: &str = "the adapter cannot statically resolve the expected value and cannot confirm the discriminator pins the changed behavior";
    match expected_text.map(str::trim) {
        Some("undefined") => format!(
            "the matcher `.{matcher}(...)` expects `undefined`, which the adapter does not read as a resolved expected value; {TAIL}"
        ),
        Some(text) if container_holds_identifier(text) => format!(
            "the matcher `.{matcher}(...)` receives an object or array literal that contains variables; {TAIL}"
        ),
        _ => {
            format!("the matcher `.{matcher}(...)` receives a non-literal dynamic argument; {TAIL}")
        }
    }
}

/// True when `text` is an object or array literal with a member value that is
/// a bare identifier on its own (`{ a: x }`, `[x, 1]`, shorthand `{ x }`,
/// spread `...x`), not a key (plain or computed `[k]`), string, number,
/// keyword literal (`true`, `false`, `null`, `undefined`, `NaN`, `Infinity`),
/// call or call argument, member read (`x.y`, `o[k]`), `new` expression or
/// asymmetric matcher such as `expect.any(String)`. A conservative scan
/// tracks which bracket each word sits in; any doubt reads as false, which
/// keeps the generic wording.
fn container_holds_identifier(text: &str) -> bool {
    #[derive(Clone, Copy, PartialEq)]
    enum Ctx {
        Object,
        Array,
        Other,
    }
    fn before(chars: &[char], at: usize) -> (Option<char>, bool) {
        let mut k = at;
        while k > 0 && chars[k - 1].is_whitespace() {
            k -= 1;
        }
        let prev = k.checked_sub(1).and_then(|p| chars.get(p)).copied();
        let spread = k >= 3 && chars[k - 3..k].iter().all(|ch| *ch == '.');
        (prev, spread)
    }
    if !(text.starts_with('{') && text.ends_with('}')
        || text.starts_with('[') && text.ends_with(']'))
    {
        return false;
    }
    let chars: Vec<char> = text.chars().collect();
    let mut stack: Vec<Ctx> = Vec::new();
    let mut i = 0;
    let mut quote: Option<char> = None;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            if c == '\\' {
                i += 1;
            } else if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        let top = stack.last().copied();
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '{' | '[' => {
                let (prev, spread) = before(&chars, i);
                let value_slot = match top {
                    None => true,
                    Some(Ctx::Object) => prev == Some(':') || spread,
                    Some(Ctx::Array) => matches!(prev, Some('[' | ',')) || spread,
                    Some(Ctx::Other) => false,
                };
                stack.push(match (value_slot, c) {
                    (true, '{') => Ctx::Object,
                    (true, _) => Ctx::Array,
                    (false, _) => Ctx::Other,
                });
            }
            '(' => stack.push(Ctx::Other),
            '}' | ']' | ')' => {
                stack.pop();
            }
            _ if c.is_alphabetic() || c == '_' || c == '$' => {
                let start = i;
                while i < chars.len()
                    && (crate::analysis::is_name_letter(chars[i]) || matches!(chars[i], '_' | '$'))
                {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                let (prev, spread) = before(&chars, start);
                let mut j = i;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                let next = chars.get(j).copied();
                let bare = match top {
                    Some(Ctx::Object) => {
                        (prev == Some(':') || spread || matches!(prev, Some('{' | ',')))
                            && matches!(next, Some(',' | '}'))
                    }
                    Some(Ctx::Array) => {
                        (matches!(prev, Some('[' | ',')) || spread)
                            && matches!(next, Some(',' | ']'))
                    }
                    _ => false,
                };
                if bare
                    && !matches!(
                        word.as_str(),
                        "true" | "false" | "null" | "undefined" | "NaN" | "Infinity"
                    )
                {
                    return true;
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    false
}

/// A `toMatchObject` assertion whose resolved expected value is written as a
/// scalar literal (string, number, boolean or `null`), not an object or array.
fn match_object_scalar_expected(assertion: &TypeScriptAssertion) -> bool {
    assertion.matcher == "toMatchObject"
        && !assertion.has_dynamic_matcher_arg
        && assertion
            .expected_value_or_variant
            .as_deref()
            .map(str::trim_start)
            .is_some_and(|text| {
                text.starts_with(['"', '\'', '-', '+'])
                    || text.starts_with(|ch: char| ch.is_ascii_digit())
                    || matches!(text, "true" | "false" | "null")
            })
}

fn table_case_test(test: &TypeScriptTest) -> bool {
    let body = test.body_text.trim_start();
    body.starts_with("test.each(") || body.starts_with("it.each(")
}

fn oracle_helper_gated_call(
    owner: &TypeScriptOwner,
    test: &TypeScriptTest,
) -> Option<(String, usize)> {
    for (offset, line) in test.body_text.lines().enumerate() {
        if !contains_call_name(line, &owner.name) {
            continue;
        }
        let Some(helper_name) = assertion_helper_call_name(line, &owner.name) else {
            continue;
        };
        return Some((
            helper_name,
            test.factory_call_line.unwrap_or(test.line + offset),
        ));
    }
    None
}

fn assertion_helper_call_name(line: &str, owner_name: &str) -> Option<String> {
    let trimmed = line.trim_start();
    if trimmed.starts_with("//") || trimmed.starts_with('*') {
        return None;
    }
    let trimmed = trimmed
        .strip_prefix("await ")
        .or_else(|| trimmed.strip_prefix("return "))
        .or_else(|| trimmed.strip_prefix("void "))
        .unwrap_or(trimmed)
        .trim_start();
    let before_args = trimmed.split_once('(')?.0.trim();
    if before_args.is_empty() || before_args.chars().any(char::is_whitespace) {
        return None;
    }
    let helper_name = before_args
        .rsplit(['.', ':'])
        .find(|part| !part.is_empty())?
        .trim();
    if helper_name == owner_name {
        return None;
    }
    let lower = helper_name.to_ascii_lowercase();
    let helper_shaped = lower.starts_with("assert") || lower.starts_with("expect");
    helper_shaped.then(|| helper_name.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeScriptStaticLimit {
    pub(crate) kind: StaticLimitKind,
    pub(crate) evidence: Vec<String>,
    pub(crate) missing: String,
    pub(crate) repair_route: String,
}

/// A mock path in backticks, or the unresolved marker in words: the marker
/// is not a module path (#4294).
fn display_mock_path(path: &str) -> String {
    if path == UNRESOLVED_MOCK_SPECIFIER {
        "an unresolved specifier".to_string()
    } else {
        format!("`{path}`")
    }
}

pub(super) fn static_limit_for_change(
    line_text: &str,
    owner: &TypeScriptOwner,
    mock_paths: &[String],
    hook_edit: Option<&super::react_hook_edit::HookEdit>,
) -> Option<TypeScriptStaticLimit> {
    let trimmed = line_text.trim();
    if is_computed_member_call(trimmed) {
        return Some(TypeScriptStaticLimit {
            kind: StaticLimitKind::DynamicDispatch,
            evidence: vec![
                "static_limit dynamic_dispatch: changed line uses computed member invocation"
                    .to_string(),
            ],
            missing: "Static limit `dynamic_dispatch`: the TypeScript preview adapter saw a computed member call such as `obj[name](...)`; syntax alone cannot resolve the called behavior. Repair route: inspect the concrete dispatch key or add analyzer support for explicit dispatch-map resolution before issuing a repair packet.".to_string(),
            repair_route: "Repair route: inspect the concrete dispatch key or add analyzer support for explicit dispatch-map resolution before issuing a repair packet.".to_string(),
        });
    }
    if contains_metaprogramming(trimmed) {
        return Some(TypeScriptStaticLimit {
            kind: StaticLimitKind::Metaprogramming,
            evidence: vec![
                "static_limit metaprogramming: changed line uses metaprogramming syntax"
                    .to_string(),
            ],
            missing: "Static limit `metaprogramming`: the TypeScript preview adapter saw Proxy, Reflect, or property-definition metaprogramming syntax and does not infer runtime-created behavior. Repair route: add metaprogramming-aware modeling or keep the finding as human-review-only before issuing a repair packet.".to_string(),
            repair_route: "Repair route: add metaprogramming-aware modeling or keep the finding as human-review-only before issuing a repair packet.".to_string(),
        });
    }
    if owner.decorated || trimmed.starts_with('@') {
        return Some(TypeScriptStaticLimit {
            kind: StaticLimitKind::DecoratorIndirection,
            evidence: vec![format!(
                "static_limit decorator_indirection: owner `{}` uses TypeScript decorators",
                owner.name
            )],
            missing: format!(
                "Static limit `decorator_indirection`: owner `{}` uses TypeScript decorators; syntax-first preview evidence does not resolve decorator-modified call behavior. Repair route: add decorator-aware owner modeling or verify decorator-modified behavior manually before issuing a repair packet.",
                owner.name
            ),
            repair_route: "Repair route: add decorator-aware owner modeling or verify decorator-modified behavior manually before issuing a repair packet.".to_string(),
        });
    }
    if let Some(limit) = mocked_module_limit(mock_paths) {
        return Some(limit);
    }
    let imported = match hook_edit {
        Some(edit) => edit.other_import.as_ref(),
        None => imported_symbol_call(trimmed, &owner.imports),
    };
    if let Some(import) = imported {
        let symbol = if import.namespace {
            format!("{}.*", import.local)
        } else {
            import.local.clone()
        };
        return Some(TypeScriptStaticLimit {
            kind: StaticLimitKind::MissingImportGraph,
            evidence: vec![format!(
                "static_limit missing_import_graph: changed line calls imported symbol `{symbol}`"
            )],
            missing: format!(
                "Static limit `missing_import_graph`: the changed line calls imported symbol `{symbol}` from `{}`; the TypeScript preview adapter does not build a package or import graph for production implementation semantics. Repair route: add import graph support or inspect the imported implementation before issuing a repair packet.",
                import.source
            ),
            repair_route: "Repair route: add import graph support or inspect the imported implementation before issuing a repair packet.".to_string(),
        });
    }
    None
}

/// The `mocked_module` static limit over the related tests' mock paths, or
/// `None` when no related test file mocks anything.
pub(crate) fn mocked_module_limit(mock_paths: &[String]) -> Option<TypeScriptStaticLimit> {
    if mock_paths.is_empty() {
        return None;
    }
    let preview: String = mock_paths
        .iter()
        .map(|path| display_mock_path(path))
        .collect::<Vec<_>>()
        .join(", ");
    Some(TypeScriptStaticLimit {
        kind: StaticLimitKind::MockedModule,
        evidence: mock_paths
            .iter()
            .map(|path| format!("static_limit mocked_module: {}", display_mock_path(path)))
            .collect(),
        missing: format!(
            "Static limit `mocked_module`: related test file mocks {preview} via `vi.mock(...)` / `jest.mock(...)`. The TypeScript preview adapter does not resolve mocked module semantics, so the substitution under test is opaque to static evidence. Repair route: add mock-shape support or validate the real substitution under test before issuing a repair packet."
        ),
        repair_route: "Repair route: add mock-shape support or validate the real substitution under test before issuing a repair packet.".to_string(),
    })
}

/// A changed-line callee whose module a test file mocks (RIPR-SPEC-0243
/// rule 8): the changed line calls `symbol`, imported by the owner file from
/// `source`, and the test file `test_file` mocks that module with `mock`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MockedChangedCallee {
    pub(crate) symbol: String,
    pub(crate) source: String,
    pub(crate) mock: String,
    pub(crate) test_file: PathBuf,
}

impl MockedChangedCallee {
    /// The rule-8 evidence line.
    pub(crate) fn evidence_line(&self) -> String {
        format!(
            "static_limit mocked_module: changed line calls `{}` from `{}`, which {} mocks as {}",
            self.symbol,
            self.source,
            normalized_path(&self.test_file),
            display_mock_path(&self.mock)
        )
    }

    /// The rule-8 `missing` summary that replaces the exposure summary.
    pub(crate) fn missing_summary(&self, owner_name: &str) -> String {
        format!(
            "Related tests reach `{owner_name}` with a strong oracle, but every test file whose assertion would credit the change mocks the module the changed line calls (`{}` from `{}`); the mock can replace the changed value, so static evidence cannot say the assertion observes the change.",
            self.symbol, self.source
        )
    }
}

/// RIPR-SPEC-0243 rule 8: the first changed-line callee whose module every
/// one of `test_files` mocks, or `None` when no single callee is mocked by
/// every file (or `test_files` is empty).
///
/// `test_files` holds one test per test file (`mocks_in_file` is per file).
/// The changed line's callees are the owner file's imports it calls
/// (`imported_symbol_call`, every match rather than the first). A mock
/// specifier resolves from the test file and an import source from the owner
/// file; [`mock_names_import_module`] decides whether both name one module.
pub(crate) fn changed_line_callee_mocked_by_every_file(
    line_text: &str,
    owner: &TypeScriptOwner,
    test_files: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<MockedChangedCallee> {
    let trimmed = line_text.trim();
    let callees: Vec<&TypeScriptImport> = owner
        .imports
        .iter()
        .filter(|import| imported_symbol_call(trimmed, std::slice::from_ref(*import)).is_some())
        .collect();
    if callees.is_empty() || test_files.is_empty() {
        return None;
    }
    // One callee must be mocked by every file: when files mock different
    // callees, each file still runs the others for real.
    callees.iter().find_map(|import| {
        let mut first: Option<MockedChangedCallee> = None;
        for candidate in test_files {
            let test = candidate.test;
            let (_, mock) = test
                .mocks_in_file
                .iter()
                .enumerate()
                .find(|(index, mock)| {
                    mock_names_import_module(
                        mock.specifier(),
                        &test.file,
                        import,
                        &owner.file,
                        alias_map,
                        workspace_root,
                        *index < candidate.local_mock_count,
                    )
                })?;
            if first.is_none() {
                first = Some(MockedChangedCallee {
                    symbol: if import.namespace {
                        format!("{}.*", import.local)
                    } else {
                        import.local.clone()
                    },
                    source: import.source.clone(),
                    mock: mock.specifier().to_string(),
                    test_file: test.file.clone(),
                });
            }
        }
        first
    })
}

/// `true` when the mock specifier `mock` (written in `test_file`) may name
/// the module `import` (written in `owner_file`) loads. Fail-closed: an
/// unreadable specifier matches; an unresolved non-relative specifier
/// in a test file (`file_local`) matches a resolved import whose last path
/// segment it ends with, while one inherited from runner setup needs a
/// resolved path or the same import text; an unresolved import matches the
/// same text; a root-relative specifier matches any whole-segment suffix (the
/// runner's root is not modelled).
pub(crate) fn mock_names_import_module(
    mock: &str,
    test_file: &Path,
    import: &TypeScriptImport,
    owner_file: &Path,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
    file_local: bool,
) -> bool {
    if mock == UNRESOLVED_MOCK_SPECIFIER {
        return true;
    }
    let mocked = normalized_relative_import_module(test_file, mock, alias_map, workspace_root);
    let imported =
        normalized_relative_import_module(owner_file, &import.source, alias_map, workspace_root);
    match (mocked, imported) {
        (Some(mocked), Some(imported)) => {
            // A mock of a directory replaces its `index` module, and the
            // owner may import the directory the test mocks by `index`.
            mocked == imported
                || imported.strip_suffix("/index") == Some(mocked.as_str())
                || mocked.strip_suffix("/index") == Some(imported.as_str())
        }
        (None, Some(imported)) => {
            root_relative_mock_names_module(mock, &imported)
                || imported
                    .strip_suffix("/index")
                    .is_some_and(|module| root_relative_mock_names_module(mock, module))
                // A setup-file package affects every test. With no alias resolution,
                // a matching basename alone cannot identify it as a relative module.
                || (file_local && !mock.starts_with('/') && unresolved_specifier_tail_matches(mock, &imported))
        }
        (None, None) => specifier_text(mock) == specifier_text(&import.source),
        // A relative mock path names a workspace file; an unresolved
        // non-relative import (a package) is not one.
        (Some(_), None) => false,
    }
}

/// `true` when the last path segment of an unresolved non-relative
/// specifier (`@/fees`, `~lib/fees.js`) names the resolved module's file or
/// directory (`src/fees`, `src/fees/index`).
pub(crate) fn unresolved_specifier_tail_matches(mock: &str, module: &str) -> bool {
    let text = specifier_text(mock);
    let Some(tail) = text.rsplit('/').find(|segment| !segment.is_empty()) else {
        return false;
    };
    let tail = strip_module_extension(tail);
    let module = module.strip_suffix("/index").unwrap_or(module);
    module.rsplit('/').next() == Some(tail)
}

/// A specifier with `\` separators, query and fragment normalized away.
fn specifier_text(specifier: &str) -> String {
    let text = specifier.replace('\\', "/");
    text.split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_string()
}

fn strip_module_extension(segment: &str) -> &str {
    for suffix in [".tsx", ".mts", ".cts", ".ts", ".jsx", ".mjs", ".cjs", ".js"] {
        if let Some(stripped) = segment.strip_suffix(suffix) {
            return stripped;
        }
    }
    segment
}

pub(crate) fn contains_metaprogramming(text: &str) -> bool {
    [
        "new Proxy(",
        "Proxy(",
        "Reflect.",
        "Object.defineProperty(",
        "Object.defineProperties(",
    ]
    .iter()
    .any(|shape| contains_unquoted_shape(text, shape))
}

pub(crate) fn imported_symbol_call<'a>(
    line_text: &str,
    imports: &'a [TypeScriptImport],
) -> Option<&'a TypeScriptImport> {
    imports.iter().find(|import| {
        if import.namespace {
            contains_namespace_import_call(line_text, &import.local)
        } else {
            contains_call_name(line_text, &import.local)
        }
    })
}

pub(crate) fn contains_namespace_import_call(line_text: &str, namespace: &str) -> bool {
    let needle = format!("{namespace}.");
    line_text.match_indices(&needle).any(|(idx, _)| {
        has_member_call_boundary(line_text, idx)
            && !line_prefix_looks_like_comment_or_string(line_text, idx)
            && !inside_block_comment(line_text, idx)
            && line_text
                .get(idx + needle.len()..)
                .is_some_and(namespace_tail_has_call)
    })
}

pub(crate) fn namespace_tail_has_call(tail: &str) -> bool {
    let mut saw_name = false;
    for ch in tail.chars() {
        if ch == '(' {
            return saw_name;
        }
        if ch.is_whitespace() || ch == ';' || ch == ',' || ch == ')' || ch == ']' || ch == '}' {
            return false;
        }
        if ch == '?' || ch == '.' {
            continue;
        }
        if is_javascript_identifier_char(ch) {
            saw_name = true;
            continue;
        }
        return false;
    }
    false
}

/// #11256: a predicate comparing a local the owner computes from a call whose
/// arguments mention no owner parameter (`const type = getType(key);` ...
/// `type === "boolean"`) reads a value no call into the owner can set, so a
/// repair asking for "an input on the boundary" cannot be followed and the
/// existing tests may already notice the change through the result. Names the
/// local, or nothing: every other shape keeps its previous reading.
pub(crate) fn derived_boundary_operand_limitation(
    owner: &TypeScriptOwner,
    boundary: &TsPredicateBoundary,
) -> Option<TypeScriptNamedLimitation> {
    let TsPredicateBoundary::Parsed {
        left,
        right,
        nullish: false,
    } = boundary
    else {
        return None;
    };
    let is_identifier = |text: &str| {
        text.chars()
            .next()
            .is_some_and(|ch| ch.is_alphabetic() || ch == '_' || ch == '$')
            && text
                .chars()
                .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$')
            && !matches!(text, "true" | "false" | "null" | "undefined")
    };
    let is_literal = |text: &str| {
        text.starts_with(['"', '\'', '-'])
            || text.starts_with(|ch: char| ch.is_ascii_digit())
            || matches!(text, "true" | "false" | "null")
    };
    let operand = match (left.as_str(), right.as_str()) {
        (name, literal) if is_identifier(name) && is_literal(literal) => name,
        (literal, name) if is_identifier(name) && is_literal(literal) => name,
        _ => return None,
    };
    // Fixed positional signature only: otherwise "no parameter" is unknown.
    owner.arity?;
    if owner.params.iter().any(|param| param == operand) {
        return None;
    }
    let source = owner.source_text.as_deref()?;
    let bindings: Vec<(usize, &str)> = source
        .lines()
        .enumerate()
        .filter_map(|(offset, line)| {
            let text = line.trim();
            let rest = text
                .strip_prefix("const ")
                .or_else(|| text.strip_prefix("let "))?
                .strip_prefix(operand)?
                .strip_prefix(" = ")?;
            Some((offset, rest.trim_end_matches(';').trim()))
        })
        .collect();
    // Every binding of the name (a scoped redeclaration is another binding)
    // must be a call that mentions no owner parameter.
    let mut callees = Vec::new();
    for (_, initializer) in &bindings {
        // `callee(args)` with nothing after the closing parenthesis.
        let open = initializer.find('(')?;
        let callee = initializer.get(..open)?;
        let args = initializer.get(open + 1..)?.strip_suffix(')')?;
        if callee.is_empty()
            || !callee.chars().all(|ch| {
                crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$' || ch == '.'
            })
            || args.contains(['(', ')', '`'])
            || args.contains("...")
        {
            return None;
        }
        let mentions_parameter = args
            .split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'))
            .any(|token| owner.params.iter().any(|param| param == token));
        if mentions_parameter {
            return None;
        }
        callees.push(callee);
    }
    let (offset, _) = *bindings.first()?;
    let callee = callees.first()?;
    Some(TypeScriptNamedLimitation {
        name: "typescript_boundary_operand_derived_unresolved",
        sample_source: format!(
            "{}:{}",
            normalized_path(&owner.file),
            owner.start_line + offset
        ),
        why_not_actionable: format!(
            "the changed comparison reads `{operand}`, which the owner computes with `{callee}(...)` instead of receiving it as a parameter; a test call cannot set it directly, so the adapter cannot tell whether an existing test already notices the change"
        ),
        repair_route: "analysis/typescript-derived-boundary-operand",
    })
}

#[cfg(test)]
mod dynamic_why_tests;
#[cfg(test)]
mod relative_import_default_binding_tests;
