#[cfg(feature = "lang-typescript")]
use crate::analysis::targeted_typescript_findings_for_scope;
use crate::analysis::{
    TargetedTestInventoryError, canonical_gap::canonical_gap_identity,
    inventory_changed_test_classified_seams_at_with_config_node,
    inventory_classified_seams_at_with_config, seam_cache::stable_input_hash,
    workspace_cache_key_at_with_config,
};
use crate::app::repair_route_readiness;
use crate::cli::commands_context::{
    config_load_refusal, ensure_command_root, load_root_input_and_config, refuse_json_envelope,
};
use crate::cli::help;
use crate::cli::parse::{expect_value, reconcile_root};
use crate::cli::suggest::unknown_argument;
use crate::core_error::CoreError;
use crate::domain::{CommandExecutionMode, CommandSpec, CommandSpecDigest};
use crate::output::gap_decision_ledger::{GapRecord, parse_gap_record_source_json};
use crate::output::gap_source_subject::{self, SourceSubjectCheck, same_root};
use crate::output::outcome::{TargetedRerunStaticSeam, targeted_rerun_movement_from_json};
#[cfg(feature = "lang-typescript")]
use crate::output::typescript_packet_projection::typescript_canonical_gap_id;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
struct RerunOptions {
    root: PathBuf,
    /// `--root` was typed, so the root is used as given (#8872).
    root_explicit: bool,
    selector: RerunSelector,
    json: bool,
    out: Option<PathBuf>,
    before: Option<PathBuf>,
    check_parity: bool,
}

/// The `ripr rerun --json` report version, published as
/// `schemas/ripr/rerun.schema.json` and pinned there by the output-contract
/// version gate (#3920).
const TARGETED_RERUN_SCHEMA_VERSION: &str = "ripr-targeted-rerun-v1";

/// The `ripr rerun --json` refusal envelope keys its document with the
/// targeted rerun report's schema version (#7331). The version gate checks
/// this constant and `TARGETED_RERUN_SCHEMA_VERSION` each against its own
/// published schema and documentation row; it does not compare the two, so a
/// report-only version bump must update this mirror by hand.
const TARGETED_RERUN_REFUSAL_SCHEMA_VERSION: &str = "ripr-targeted-rerun-v1";

#[derive(Debug, PartialEq, Eq)]
enum RerunSelector {
    ChangedTest {
        file: PathBuf,
        node: Option<String>,
    },
    Gap {
        canonical_gap_id: String,
        gap_ledger: PathBuf,
    },
}

#[derive(Serialize)]
struct TargetedRerunReport {
    schema_version: &'static str,
    state: &'static str,
    selector: TargetedRerunSelector,
    cache: TargetedRerunCache,
    seams: Vec<TargetedRerunSeam>,
    #[serde(skip_serializing_if = "Option::is_none")]
    movement: Option<TargetedRerunMovement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parity: Option<TargetedRerunParity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    route: Option<TargetedRerunRoute>,
    #[serde(skip_serializing_if = "Option::is_none")]
    limitation: Option<TargetedRerunLimitation>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    scope_limitations: Vec<TargetedRerunScopeLimitation>,
    authority_boundary: &'static str,
    #[serde(skip)]
    parity_scope: Option<ResolvedRerunScope>,
}

#[derive(Serialize)]
struct TargetedRerunSelector {
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    changed_test: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    canonical_gap_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gap_ledger: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    matched_record_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recomputed_scope_count: Option<usize>,
    selected_test_count: usize,
    direct_call_names: Vec<String>,
}

#[derive(Debug, Serialize)]
struct TargetedRerunCache {
    schema_version: &'static str,
    reuse_state: &'static str,
    file_fact_status: String,
    hits: usize,
    misses: usize,
    corrupt_ignored: usize,
    stores: usize,
    store_errors: usize,
    /// Bounded `{path, stage, error}` rows behind `store_errors` (#9503);
    /// retained rows plus `store_failures_dropped` equal `store_errors`.
    store_failures: Vec<serde_json::Value>,
    store_failures_dropped: usize,
    recomputation_reasons: Vec<String>,
    invalidation_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_fingerprint: Option<TargetedRerunInputFingerprint>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
struct TargetedRerunInputFingerprint {
    schema_version: String,
    analyzer_version: String,
    workspace_root_hash: String,
    files_content_hash: String,
    cfg_features_hash: String,
    config_hash: String,
    test_intent_hash: String,
    suppressions_hash: String,
    workspace_manifests_hash: String,
    lockfile_hash: String,
    toolchain_hash: String,
    seam_limit_key: String,
    selector_ledger_hash: String,
    #[serde(default)]
    graph_provenance: TargetedRerunGraphProvenance,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
struct TargetedRerunGraphProvenance {
    package_graph_status: String,
    package_graph_hash: Option<String>,
    package_graph_detail: Option<String>,
    feature_graph_status: String,
    feature_graph_hash: Option<String>,
    feature_graph_detail: Option<String>,
    external_dependency_graph_status: String,
    external_dependency_graph_detail: String,
    /// #2969 slice B: the forward/reverse path-dependency adjacency built
    /// from captured edges, disclosed per manifest with its build status.
    /// Disclosure only: this section still does not contribute to
    /// `input_changed` naming or parity input mismatches. Slice C (#2970)
    /// gave the graph its first analysis consumer — reverse-dependency
    /// diff-scope expansion in the Rust adapter — which rebuilds the
    /// adjacency from current provenance on every run, so hash-stability
    /// naming for this section remains deliberately deferred rather than
    /// implied by that consumption. `serde(default)` keeps before artifacts
    /// written before this section deserializable.
    #[serde(default)]
    path_dependency_graph: TargetedRerunPathDependencyGraph,
}

/// Per-manifest forward/reverse neighbor lists, sorted.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
struct TargetedRerunPathDependencyNeighbors {
    forward: Vec<String>,
    reverse: Vec<String>,
}

/// Serialized path-dependency adjacency disclosure. `status` is `complete`,
/// `limited`, or `unavailable`; an empty adjacency with status `complete`
/// means no path dependencies were declared, never an omitted analysis.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
struct TargetedRerunPathDependencyGraph {
    status: String,
    detail: Option<String>,
    edge_count: usize,
    connected_edge_count: usize,
    /// Forward and reverse neighbors per participating manifest, keyed by
    /// repo-relative manifest path, sorted. Crates with no path-dependency
    /// edges are absent: they are isolated from the path-dep graph.
    adjacency: BTreeMap<String, TargetedRerunPathDependencyNeighbors>,
}

impl From<&crate::analysis::seam_cache::path_dependencies::WorkspaceGraphProvenance>
    for TargetedRerunPathDependencyGraph
{
    fn from(
        provenance: &crate::analysis::seam_cache::path_dependencies::WorkspaceGraphProvenance,
    ) -> Self {
        let adjacency = crate::analysis::PathDependencyAdjacency::build(provenance);
        Self {
            status: adjacency.status().as_str().to_string(),
            detail: adjacency.detail().map(str::to_string),
            edge_count: adjacency.edge_count(),
            connected_edge_count: adjacency.connected_edge_count(),
            adjacency: adjacency
                .nodes()
                .iter()
                .map(|manifest| {
                    (
                        manifest.clone(),
                        TargetedRerunPathDependencyNeighbors {
                            forward: adjacency
                                .forward_neighbors(manifest)
                                .map(|set| set.iter().cloned().collect())
                                .unwrap_or_default(),
                            reverse: adjacency
                                .reverse_neighbors(manifest)
                                .map(|set| set.iter().cloned().collect())
                                .unwrap_or_default(),
                        },
                    )
                })
                .collect(),
        }
    }
}

impl From<&crate::analysis::seam_cache::RepoSeamCacheKey> for TargetedRerunInputFingerprint {
    fn from(key: &crate::analysis::seam_cache::RepoSeamCacheKey) -> Self {
        Self {
            schema_version: key.schema_version.clone(),
            analyzer_version: key.analyzer_version.clone(),
            workspace_root_hash: key.workspace_root_hash.clone(),
            files_content_hash: key.files_content_hash.clone(),
            cfg_features_hash: key.cfg_features_hash.clone(),
            config_hash: key.config_hash.clone(),
            test_intent_hash: key.test_intent_hash.clone(),
            suppressions_hash: key.suppressions_hash.clone(),
            workspace_manifests_hash: key.workspace_manifests_hash.clone(),
            lockfile_hash: key.lockfile_hash.clone(),
            toolchain_hash: key.toolchain_hash.clone(),
            seam_limit_key: key.seam_limit_key.clone(),
            selector_ledger_hash: "not_applicable".to_string(),
            graph_provenance: TargetedRerunGraphProvenance::default(),
        }
    }
}

impl From<&crate::analysis::seam_cache::path_dependencies::WorkspaceGraphProvenance>
    for TargetedRerunGraphProvenance
{
    fn from(
        provenance: &crate::analysis::seam_cache::path_dependencies::WorkspaceGraphProvenance,
    ) -> Self {
        Self {
            package_graph_status: provenance.package_graph_status.clone(),
            package_graph_hash: provenance.package_graph_hash.clone(),
            package_graph_detail: provenance.package_graph_detail.clone(),
            feature_graph_status: provenance.feature_graph_status.clone(),
            feature_graph_hash: provenance.feature_graph_hash.clone(),
            feature_graph_detail: provenance.feature_graph_detail.clone(),
            external_dependency_graph_status: provenance.external_dependency_graph_status.clone(),
            external_dependency_graph_detail: provenance.external_dependency_graph_detail.clone(),
            path_dependency_graph: TargetedRerunPathDependencyGraph::from(provenance),
        }
    }
}

fn input_fingerprint_for(
    root: &Path,
    key: &crate::analysis::seam_cache::RepoSeamCacheKey,
) -> TargetedRerunInputFingerprint {
    let mut fingerprint: TargetedRerunInputFingerprint = key.into();
    fingerprint.graph_provenance =
        (&crate::analysis::seam_cache::path_dependencies::workspace_graph_provenance(root)).into();
    fingerprint
}

#[derive(Clone, Serialize)]
struct TargetedRerunSeam {
    canonical_gap_id: Option<String>,
    seam_id: String,
    file: String,
    line: usize,
    owner: String,
    static_class: String,
    repair_route_readiness: crate::analysis::repair_route::RepairRouteReadiness,
    related_tests: Vec<TargetedRerunRelatedTest>,
    missing_discriminators: Vec<TargetedRerunMissingDiscriminator>,
}

#[derive(Clone, Serialize, PartialEq, Eq)]
struct TargetedRerunRelatedTest {
    test_name: String,
    file: String,
    line: usize,
    oracle_kind: String,
    oracle_strength: String,
    evidence_summary: String,
    relation_reason: String,
    relation_confidence: String,
}

#[derive(Clone, Serialize, PartialEq, Eq)]
struct TargetedRerunMissingDiscriminator {
    value: String,
    reason: String,
}

#[derive(Serialize)]
struct TargetedRerunMovement {
    state: &'static str,
    before: String,
    before_seam_count: usize,
    matched_seam_count: usize,
}

#[derive(Serialize)]
struct TargetedRerunParity {
    state: &'static str,
    basis: &'static str,
    targeted_seam_count: usize,
    full_selected_seam_count: usize,
    selected_seam_count: usize,
    matched_seam_count: usize,
    missing_from_targeted: Vec<String>,
    unexpected_in_targeted: Vec<String>,
    differing: Vec<TargetedRerunParityMismatch>,
    mismatches: Vec<TargetedRerunParityMismatch>,
    input_mismatches: Vec<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
struct TargetedRerunParityMismatch {
    seam_id: String,
    fields: Vec<&'static str>,
}

#[derive(Serialize)]
struct TargetedRerunRoute {
    verify_commands: Vec<String>,
    receipt_command: Option<String>,
    /// FIX #1617 slice 3: producer-owned typed routes carried beside the
    /// legacy display strings — the machine-facing authority. Deduplicated
    /// by semantic digest (same-id specs with different arguments both
    /// survive); only present when the matching ledger records carry typed
    /// specs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    verify_command_specs: Vec<CommandSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    receipt_command_spec: Option<CommandSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    receipt_command_conflict: Option<TargetedRerunLimitation>,
}

#[derive(Serialize)]
struct TargetedRerunLimitation {
    kind: &'static str,
    message: String,
}

#[derive(Serialize)]
struct TargetedRerunScopeLimitation {
    kind: &'static str,
    record_index: usize,
    message: String,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct GapRerunScope {
    file: PathBuf,
    owner: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct ResolvedRerunScope {
    canonical_gap_id: Option<String>,
    explicit_seam_ids: BTreeSet<String>,
    files: BTreeSet<PathBuf>,
    owners: BTreeSet<String>,
    changed_test: Option<PathBuf>,
    direct_call_names: BTreeSet<String>,
}

pub(super) fn run(args: &[String]) -> Result<(), String> {
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--help" | "-h"))
    {
        help::print_rerun_help();
        return Ok(());
    }
    let options = parse_options(args)?;
    run_refusing(options)
}

/// The parsed-invocation body of `rerun` (#7331): every failure below the
/// argv parser routes through `refuse`, which writes the shared refusal
/// envelope to stdout on `--json` runs before the prose error reaches
/// stderr. Argv usage errors above stay prose-only.
fn run_refusing(mut options: RerunOptions) -> Result<(), String> {
    let json = options.json;
    // #8872: same implicit root `ripr check` uses; `--root .` opts out. A
    // failure here is a post-argv failure, so a `--json` run still gets the
    // refusal envelope (#7331). A member-relative `--changed-test` file that
    // exists binds to the invocation directory; one that does not is passed
    // through so the named-limitation report (RIPR-SPEC-0123) stays reachable.
    let typed_root = options.root.clone();
    let resolved =
        super::commands::resolve_implicit_command_root(&mut options.root, options.root_explicit);
    let prefix = match resolved {
        Ok(prefix) => prefix,
        Err(error) => {
            return Err(if json {
                refuse_json_envelope(
                    TARGETED_RERUN_REFUSAL_SCHEMA_VERSION,
                    "diff",
                    None,
                    &typed_root,
                    None,
                    CoreError::from(error),
                )
            } else {
                error
            });
        }
    };
    if let RerunSelector::ChangedTest { file, .. } = &mut options.selector {
        let typed = file.to_string_lossy().into_owned();
        if let Ok(bound) =
            super::commands::bind_member_selector_file(prefix.as_deref(), &options.root, &typed)
        {
            *file = PathBuf::from(bound);
        }
    }
    let refuse = |error: CoreError| -> String {
        if !json {
            return error.to_string();
        }
        refuse_json_envelope(
            TARGETED_RERUN_REFUSAL_SCHEMA_VERSION,
            "diff",
            None,
            &options.root,
            None,
            error,
        )
    };
    ensure_command_root(&options.root, "rerun")
        .map_err(|err| refuse(CoreError::repository_root_unusable(err)))?;
    let (input, config) = load_root_input_and_config(&options.root)
        .map_err(|err| refuse(config_load_refusal(&options.root, err)))?;
    let mut report = match options.selector {
        RerunSelector::ChangedTest { file, node } => {
            rerun_changed_test(&input.root, &config, &file, node.as_deref())
                .map_err(|err| refuse(CoreError::from(err)))?
        }
        RerunSelector::Gap {
            canonical_gap_id,
            gap_ledger,
        } => rerun_gap(&input.root, &config, &canonical_gap_id, &gap_ledger).map_err(&refuse)?,
    };
    if options.check_parity {
        apply_full_pipeline_parity(&mut report, &input.root, &config)
            .map_err(|err| refuse(CoreError::from(err)))?;
    }
    if let Some(before) = options.before.as_deref() {
        apply_before(&mut report, before);
    }
    let rendered = if options.json {
        serde_json::to_string_pretty(&report).map_err(|err| {
            refuse(CoreError::from(format!(
                "serialize targeted rerun report failed: {err}"
            )))
        })?
    } else {
        render_human(&report)
    };
    if let Some(out) = options.out {
        // #19644: a typed relative `--out` is judged against the resolved
        // root before it is joined, so a committed `.ripr` or `target` link
        // under a root found from a subdirectory cannot redirect the write.
        let out = super::commands::anchor_contained_output(&input.root, &out)
            .map_err(|err| refuse(CoreError::from(err)))?;
        write_text_file(&out, &rendered).map_err(|err| refuse(CoreError::from(err)))?;
        println!("Wrote {}", crate::output::path::human_path(&out));
    } else {
        println!("{rendered}");
    }
    Ok(())
}

fn parse_options(args: &[String]) -> Result<RerunOptions, String> {
    let mut root = PathBuf::from(".");
    let mut root_explicit = false;
    let mut changed_test = None;
    let mut canonical_gap_id = None;
    let mut gap_ledger = None;
    let mut json = false;
    let mut out = None;
    let mut before = None;
    let mut check_parity = false;
    let mut index = 0usize;
    while index < args.len() {
        match args[index].as_str() {
            "--root" => {
                index += 1;
                let reconciled = reconcile_root(
                    &root,
                    root_explicit,
                    expect_value(args, index, "--root")?,
                    "rerun",
                )?;
                root = reconciled;
                root_explicit = true;
            }
            "--changed-test" => {
                index += 1;
                if changed_test.is_some() || canonical_gap_id.is_some() {
                    return Err(crate::cli::usage_refusal::conflicting_flags(
                        "--changed-test",
                        "rerun accepts exactly one selector",
                    ));
                }
                changed_test = Some(expect_value(args, index, "--changed-test")?.to_string());
            }
            "--gap" => {
                index += 1;
                if changed_test.is_some() || canonical_gap_id.is_some() {
                    return Err(crate::cli::usage_refusal::conflicting_flags(
                        "--gap",
                        "rerun accepts exactly one selector",
                    ));
                }
                canonical_gap_id = Some(expect_value(args, index, "--gap")?.to_string());
            }
            "--gap-ledger" => {
                index += 1;
                gap_ledger = Some(PathBuf::from(expect_value(args, index, "--gap-ledger")?));
            }
            "--json" => json = true,
            "--out" => {
                index += 1;
                out = Some(PathBuf::from(expect_value(args, index, "--out")?));
            }
            "--before" => {
                index += 1;
                before = Some(PathBuf::from(expect_value(args, index, "--before")?));
            }
            "--check-parity" => check_parity = true,
            other => return Err(unknown_argument("rerun", other)),
        }
        index += 1;
    }
    let selector = match (changed_test, canonical_gap_id, gap_ledger) {
        (Some(changed_test), None, None) => {
            let (file, node) = parse_changed_test_selector(&changed_test)?;
            RerunSelector::ChangedTest { file, node }
        }
        (Some(_), None, Some(_)) => {
            // A conflict, not a missing flag: adding the `--gap` the message
            // names would conflict with `--changed-test`, so the token is the
            // ledger to drop (#14925).
            return Err(crate::cli::usage_refusal::conflicting_flags(
                "--gap-ledger",
                "rerun --gap-ledger requires --gap; add `--gap` to the command",
            ));
        }
        (None, Some(canonical_gap_id), Some(gap_ledger)) => RerunSelector::Gap {
            canonical_gap_id,
            gap_ledger,
        },
        (None, Some(_), None) => {
            let bound = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
            let root = crate::agent::loop_commands::shell_arg(&bound);
            // #18181: the producer writes a relative `--out` under its `--root`,
            // while `--gap-ledger` is read as typed from the current directory,
            // so the retry names the ledger by its root-anchored path.
            let ledger =
                crate::agent::loop_commands::shell_arg(&format!("{bound}/gap-ledger.json"));
            return Err(crate::cli::usage_refusal::missing_required(
                "--gap-ledger",
                &format!(
                    "rerun --gap requires --gap-ledger <path>.\n\
                 Rust: run `ripr check --root {root} --format repo-exposure-json` and save stdout as repo-exposure.json, then run `ripr reports gap-ledger --root {root} --repo-exposure repo-exposure.json --out gap-ledger.json`.\n\
                 TypeScript: repeat the check that produced the gap with --json, save stdout as check.json, then run `ripr reports gap-ledger --root {root} --check-output check.json --out gap-ledger.json`.\n\
                 Command forms: Bash. Keep the same root and source scope; the ledger must contain the selected canonical gap ID. A relative `--out` is written under `--root`. Producing a ledger does not translate IDs absent from it; retry with `--gap-ledger {ledger}`."
                ),
            ));
        }
        (None, None, Some(_)) => {
            return Err(crate::cli::usage_refusal::missing_required(
                "--gap",
                "rerun --gap-ledger requires --gap; add `--gap` to the command",
            ));
        }
        (None, None, None) => {
            return Err(crate::cli::usage_refusal::missing_required(
                "--changed-test",
                "rerun requires --changed-test <path> or --gap <canonical-gap-id> --gap-ledger <path>; pass one selector, for example `--changed-test tests/a.rs`",
            ));
        }
        (Some(_), Some(_), _) => return Err("rerun accepts exactly one selector".to_string()),
    };
    Ok(RerunOptions {
        root,
        root_explicit,
        selector,
        json,
        out,
        before,
        check_parity,
    })
}

fn rerun_changed_test(
    root: &Path,
    config: &crate::config::RiprConfig,
    changed_test: &Path,
    test_node: Option<&str>,
) -> Result<TargetedRerunReport, String> {
    let changed_test = normalize_changed_test(root, changed_test)?;
    let selector = |selected_test_count, direct_call_names| TargetedRerunSelector {
        kind: "changed_test",
        changed_test: Some(match test_node {
            Some(test_node) => format!("{}::{test_node}", display_path(&changed_test)),
            None => display_path(&changed_test),
        }),
        canonical_gap_id: None,
        gap_ledger: None,
        matched_record_count: None,
        recomputed_scope_count: None,
        selected_test_count,
        direct_call_names,
    };
    // RIPR-SPEC-0123: an unknown, ownerless, or ambiguous selector is a named
    // limitation with no seams, never an error or a broader scan.
    let inventory = match inventory_changed_test_classified_seams_at_with_config_node(
        root,
        config,
        &changed_test,
        test_node,
    ) {
        Ok(inventory) => inventory,
        Err(TargetedTestInventoryError::Selector {
            kind,
            message,
            selected_test_count,
            cache,
        }) => {
            // The index (and its file-fact cache) already ran; disclose that
            // work instead of reporting a cache that never ran.
            let mut report =
                limited_report(selector(selected_test_count, Vec::new()), kind, message);
            report.cache = cache_from(&cache.file_fact_cache, []);
            report.cache.input_fingerprint =
                Some(input_fingerprint_for(root, &cache.workspace_cache_key));
            return Ok(report);
        }
        Err(TargetedTestInventoryError::Analysis(message)) => return Err(message),
    };
    let direct_call_names = inventory.direct_call_names.clone();
    let mut report = report(
        "current_state_only",
        selector(inventory.selected_test_count, inventory.direct_call_names),
        cache_from(
            &inventory.file_fact_cache,
            ["selected_test_scope_recomputed"],
        ),
        seams_from(&inventory.classified),
        None,
        None,
        Vec::new(),
    );
    report.cache.input_fingerprint =
        Some(input_fingerprint_for(root, &inventory.workspace_cache_key));
    report.parity_scope = Some(ResolvedRerunScope {
        files: inventory
            .classified
            .iter()
            .map(|entry| entry.seam.file().to_path_buf())
            .collect(),
        owners: inventory
            .classified
            .iter()
            .map(|entry| entry.seam.owner().to_string())
            .collect(),
        changed_test: Some(changed_test),
        direct_call_names: direct_call_names.iter().cloned().collect(),
        ..ResolvedRerunScope::default()
    });
    Ok(report)
}

fn rerun_gap(
    root: &Path,
    config: &crate::config::RiprConfig,
    canonical_gap_id: &str,
    gap_ledger: &Path,
) -> Result<TargetedRerunReport, crate::core_error::CoreError> {
    // The ledger is an explicit input artifact. Like other CLI inputs, a
    // relative path is resolved from the invocation directory, not from
    // `--root`; only `--out` is rooted under the selected workspace.
    let gap_ledger = gap_ledger.to_path_buf();
    let mut selector = TargetedRerunSelector {
        kind: "canonical_gap",
        changed_test: None,
        canonical_gap_id: Some(canonical_gap_id.to_string()),
        gap_ledger: Some(display_path(&gap_ledger)),
        matched_record_count: Some(0),
        recomputed_scope_count: Some(0),
        selected_test_count: 0,
        direct_call_names: Vec::new(),
    };
    // A named ledger that cannot be read or parsed is an input the command
    // could not use, like an unreadable `--changed-test`: exit 2, not a
    // `limited` report with exit 0 (#4727). A readable ledger that does not
    // resolve the gap stays a named `limited` outcome below. The failure is
    // typed `gap_ledger_unusable` so a `--json` refusal names the family
    // instead of the honest fallback (#7331); the message stays the stderr
    // diagnostic verbatim.
    // The selector hash covers the ledger as written; the parse reads the
    // same bytes decoded, so a PowerShell 5.1 spelling (UTF-16 or a UTF-8
    // mark) parses as the UTF-8 file (#15936).
    let (ledger_bytes, contents) =
        crate::bounded_input::read_regular_artifact_bytes_and_text(&gap_ledger).map_err(|err| {
            crate::core_error::CoreError::gap_ledger_unusable(format!(
                "read gap ledger {} failed: {}; check the path passed to `--gap-ledger`",
                gap_ledger.display(),
                crate::bounded_input::read_failure_detail(&err)
            ))
        })?;
    let source = parse_gap_record_source_json(&contents).map_err(|err| {
        crate::core_error::CoreError::gap_ledger_unusable(format!(
            "parse gap ledger {} failed: {err}",
            gap_ledger.display()
        ))
    })?;
    if let Some(ledger_root) = source
        .root
        .as_deref()
        .filter(|value| Path::new(value).is_absolute())
    {
        if !same_root(root, Path::new(ledger_root)) {
            return Ok(limited_report(
                selector,
                "stale_gap_ledger",
                format!(
                    "gap ledger root `{ledger_root}` does not match rerun root `{}`",
                    crate::output::path::human_path(root)
                ),
            ));
        }
    } else {
        // Legacy relative/missing roots cannot recover the producer's CWD.
        // Admit them only through the existing source-subject authority,
        // before resolving records or recomputing scopes. Absolute roots
        // retain targeted recomputation after edits, not a revision policy.
        let mut required = BTreeSet::new();
        for record in &source.records {
            let value = serde_json::to_value(record).map_err(|error| {
                CoreError::gap_ledger_unusable(format!("read gap ledger subject failed: {error}"))
            })?;
            required.extend(gap_source_subject::gap_record_subject_paths(root, &value));
        }
        match gap_source_subject::check_source_subject(
            root,
            source.source_subject.as_ref(),
            &required,
        ) {
            SourceSubjectCheck::Current => {}
            SourceSubjectCheck::Stale(path) => {
                return Ok(limited_report(
                    selector,
                    "stale_subject",
                    format!(
                        "unbound gap ledger source file `{path}` does not match the selected root"
                    ),
                ));
            }
            SourceSubjectCheck::Unverifiable(reason) => {
                return Ok(limited_report(
                    selector,
                    "unverifiable_subject",
                    format!(
                        "gap ledger has no bound absolute root: {reason}; regenerate the ledger for the selected root"
                    ),
                ));
            }
        }
    }
    let records = match resolve_gap_records(source.records, canonical_gap_id) {
        Ok(records) => records,
        Err(limitation) => {
            return Ok(limited_report(
                selector,
                limitation.kind,
                limitation.message,
            ));
        }
    };
    selector.matched_record_count = Some(records.len());
    let (scopes, mut scope_limitations) = scopes_from_gap_records(&records);
    selector.recomputed_scope_count = Some(scopes.len());
    if scopes.is_empty() {
        return Ok(limited_report_with_scope_limitations(
            selector,
            "canonical_gap_unresolved",
            format!("no anchored scope is available for canonical gap `{canonical_gap_id}`"),
            scope_limitations,
        ));
    }

    let mut cache = crate::analysis::seam_cache::FileFactCacheStats::default();
    let mut input_fingerprint = None;
    let mut seams = BTreeMap::<String, TargetedRerunSeam>::new();
    let mut shared_rust_preparation: Option<
        crate::analysis::PreparedDiffScopedClassifiedWorkspace,
    > = None;
    let mut shared_rust_cache_stats_recorded = false;
    for scope in scopes {
        #[cfg(feature = "lang-typescript")]
        if is_typescript_scope(&scope) {
            let current = targeted_typescript_findings_for_scope(
                root,
                config,
                &scope.file,
                anchor_line_for_scope(&records, &scope),
            )?;
            let scope_seams = current
                .iter()
                .filter(|finding| {
                    typescript_canonical_gap_id(&finding.id) == canonical_gap_id
                        || record_evidence_ids_for_scope(&records, &scope).contains(&finding.id)
                })
                .collect::<Vec<_>>();
            if scope_seams.is_empty() {
                // The anchor line is the weak identity: source inserted or
                // deleted above the gap shifts it and the anchored line no
                // longer classifies. Second chance: classify the whole file
                // and resolve by the ledger's owner name, which does not move
                // with line edits. Exactly one owner match selects with an
                // explicit adjustment disclosure; zero or many fail closed.
                // The owner fallback only applies when the ledger gap is a
                // well-formed TypeScript canonical id (evidence the gap once
                // existed as a real finding); a fabricated or foreign id must
                // still fail closed.
                let owner_matches = match anchor_owner_for_scope(&records, &scope).filter(|_| {
                    canonical_gap_id
                        .strip_prefix(TYPESCRIPT_CANONICAL_GAP_PREFIX)
                        .is_some_and(|fingerprint| {
                            !fingerprint.is_empty()
                                && fingerprint.bytes().all(|byte| byte.is_ascii_hexdigit())
                        })
                }) {
                    Some(owner) => {
                        targeted_typescript_findings_for_scope(root, config, &scope.file, None)?
                            .into_iter()
                            .filter(|finding| {
                                finding.probe.owner.as_ref().is_some_and(|probe_owner| {
                                    // The probe owner is a qualified SymbolId
                                    // (`typescript:<file>::<name>`); the ledger
                                    // anchor carries the bare owner name.
                                    probe_owner.0.rsplit("::").next() == Some(owner.as_str())
                                })
                            })
                            .collect::<Vec<_>>()
                    }
                    None => Vec::new(),
                };
                // Multiple findings per owner is the common case (each changed
                // line classifies). Select the closest line to the stale anchor
                // deterministically and disclose every candidate line; zero
                // candidates fail closed.
                let anchor_line = anchor_line_for_scope(&records, &scope);
                let distance_key = |finding: &crate::domain::Finding| {
                    (
                        anchor_line
                            .map(|line| finding.probe.location.line.abs_diff(line as usize))
                            .unwrap_or(usize::MAX),
                        finding.probe.location.line,
                    )
                };
                let selected = owner_matches
                    .iter()
                    .min_by_key(|finding| distance_key(finding));
                if let Some(finding) = selected {
                    // Candidates are disclosed in selection order so the
                    // selected line always appears inside the capped list.
                    let mut ranked = owner_matches.clone();
                    ranked.sort_by_key(distance_key);
                    let candidate_lines = ranked
                        .iter()
                        .map(|candidate| candidate.probe.location.line.to_string())
                        .take(8)
                        .collect::<Vec<_>>()
                        .join(", ");
                    for record_index in record_indexes_for_scope(&records, &scope) {
                        scope_limitations.push(TargetedRerunScopeLimitation {
                            kind: "gap_scope_anchor_adjusted",
                            record_index,
                            message: format!(
                                "anchor for canonical gap `{canonical_gap_id}` no longer matches a classified seam; resolved by owner at current line {} (candidates: {candidate_lines})",
                                finding.probe.location.line
                            ),
                        });
                    }
                    let seam = typescript_seam_from_finding(finding, canonical_gap_id);
                    seams.entry(seam.seam_id.clone()).or_insert(seam);
                } else {
                    push_scope_unresolved(
                        &mut scope_limitations,
                        &records,
                        &scope,
                        canonical_gap_id,
                    );
                }
                continue;
            }
            for finding in scope_seams {
                let seam = typescript_seam_from_finding(finding, canonical_gap_id);
                seams.entry(seam.seam_id.clone()).or_insert(seam);
            }
            continue;
        }

        let changed_files = vec![scope.file.clone()];
        let changed_owner_names = scope.owner.iter().cloned().collect::<Vec<_>>();
        let absent_changed_files = crate::analysis::changed_source_files_absent_from_worktree(
            root,
            changed_files.iter().map(PathBuf::as_path),
        );
        let cache_stats = if shared_rust_preparation.is_some() {
            crate::analysis::DiffScopedCacheStatsAttribution::Omit
        } else {
            crate::analysis::DiffScopedCacheStatsAttribution::Preparation
        };
        let inventory = if let Some(prepared) = shared_rust_preparation.as_ref() {
            crate::analysis::evaluate_diff_scoped_classified_seams_from_prepared(
                prepared,
                crate::analysis::PreparedDiffScopedEvaluationInput::canonical_gap_rerun_scope(
                    &changed_files,
                    &changed_owner_names,
                    absent_changed_files,
                    cache_stats,
                ),
            )?
        } else {
            let prepared =
                crate::analysis::prepare_diff_scoped_classified_workspace(root, config, None)?;
            let inventory = crate::analysis::evaluate_diff_scoped_classified_seams_from_prepared(
                &prepared,
                crate::analysis::PreparedDiffScopedEvaluationInput::canonical_gap_rerun_scope(
                    &changed_files,
                    &changed_owner_names,
                    absent_changed_files,
                    cache_stats,
                ),
            )?;
            shared_rust_preparation = Some(prepared);
            inventory
        };
        // A failed evidence warm leaves opaque stand-ins for every seam; a gap
        // must not be selected from them (#13340).
        inventory.require_complete_evidence("scoped gap rerun")?;
        if !shared_rust_cache_stats_recorded {
            add_cache_stats(&mut cache, &inventory.file_fact_cache);
            shared_rust_cache_stats_recorded = true;
        }
        input_fingerprint
            .get_or_insert_with(|| input_fingerprint_for(root, &inventory.workspace_cache_key));
        let scoped_record_seam_ids = seam_ids_for_scope(&records, &scope);
        let scope_seams = inventory
            .classified
            .iter()
            .filter(|entry| {
                entry_matches_selected_gap(
                    canonical_gap_identity(entry).map(|identity| identity.id),
                    entry.seam.id().as_str(),
                    canonical_gap_id,
                    &scoped_record_seam_ids,
                )
            })
            .collect::<Vec<_>>();
        if scope_seams.is_empty() {
            push_scope_unresolved(&mut scope_limitations, &records, &scope, canonical_gap_id);
            continue;
        }
        for entry in scope_seams {
            let seam = seam_from_with_selected_gap(entry, canonical_gap_id);
            seams.entry(seam.seam_id.clone()).or_insert(seam);
        }
    }
    if seams.is_empty() {
        return Ok(limited_report_with_scope_limitations(
            selector,
            "canonical_gap_unresolved",
            format!(
                "no current seam matched canonical gap `{canonical_gap_id}` from the supplied ledger"
            ),
            scope_limitations,
        ));
    }
    let mut report = report(
        "current_state_only",
        selector,
        cache_from(&cache, ["selected_gap_scopes_recomputed"]),
        seams.into_values().collect(),
        Some(route_from_gap_records(&records)),
        None,
        scope_limitations,
    );
    report.cache.input_fingerprint = input_fingerprint;
    if let Some(fingerprint) = report.cache.input_fingerprint.as_mut() {
        fingerprint.selector_ledger_hash = stable_input_hash(&ledger_bytes);
    }
    report.parity_scope = Some(ResolvedRerunScope {
        canonical_gap_id: Some(canonical_gap_id.to_string()),
        explicit_seam_ids: records
            .iter()
            .filter_map(|(_, record)| record.seam_id.clone())
            .collect(),
        files: scopes_from_gap_records(&records)
            .0
            .into_iter()
            .map(|scope| scope.file)
            .collect(),
        owners: records
            .iter()
            .filter_map(|(_, record)| record.anchor.as_ref()?.owner.clone())
            .collect(),
        ..ResolvedRerunScope::default()
    });
    Ok(report)
}

fn push_scope_unresolved(
    scope_limitations: &mut Vec<TargetedRerunScopeLimitation>,
    records: &[(usize, GapRecord)],
    scope: &GapRerunScope,
    canonical_gap_id: &str,
) {
    for record_index in record_indexes_for_scope(records, scope) {
        scope_limitations.push(TargetedRerunScopeLimitation {
            kind: "gap_scope_unresolved",
            record_index,
            message: format!(
                "anchored scope {} no longer contains canonical gap `{canonical_gap_id}`",
                display_scope(scope)
            ),
        });
    }
}

#[cfg(feature = "lang-typescript")]
fn is_typescript_scope(scope: &GapRerunScope) -> bool {
    // #4116: consume the shared TS/JS extension authority so a targeted
    // rerun scope on .mts/.cts/.mjs/.cjs selects the same seam surface the
    // router already admitted.
    scope
        .file
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(crate::analysis::is_ts_js_source_extension)
}

#[cfg(feature = "lang-typescript")]
const TYPESCRIPT_CANONICAL_GAP_PREFIX: &str = "gap:typescript:typescript_preview:";

#[cfg(feature = "lang-typescript")]
fn anchor_owner_for_scope(records: &[(usize, GapRecord)], scope: &GapRerunScope) -> Option<String> {
    // One file can carry several ledger records with different owners: the
    // scope identity (explicit owner) decides which record's anchor owns the
    // fallback. File-only matching is the last resort.
    records.iter().find_map(|(_, record)| {
        let anchor = record.anchor.as_ref()?;
        let file = anchor.file.as_deref()?.trim();
        if Path::new(file) == scope.file
            && scope
                .owner
                .as_deref()
                .is_none_or(|scope_owner| anchor.owner.as_deref() == Some(scope_owner))
        {
            anchor.owner.clone()
        } else {
            None
        }
    })
}

#[cfg(feature = "lang-typescript")]
fn anchor_line_for_scope(records: &[(usize, GapRecord)], scope: &GapRerunScope) -> Option<u64> {
    // Owner-aware like anchor_owner_for_scope: with several records for one
    // file, distances must be measured against THIS scope's anchor line.
    records.iter().find_map(|(_, record)| {
        let anchor = record.anchor.as_ref()?;
        let file = anchor.file.as_deref()?.trim();
        if Path::new(file) == scope.file
            && scope
                .owner
                .as_deref()
                .is_none_or(|scope_owner| anchor.owner.as_deref() == Some(scope_owner))
        {
            anchor.line
        } else {
            None
        }
    })
}

#[cfg(feature = "lang-typescript")]
fn record_evidence_ids_for_scope(
    records: &[(usize, GapRecord)],
    scope: &GapRerunScope,
) -> BTreeSet<String> {
    records
        .iter()
        .filter(|(_, record)| {
            record
                .anchor
                .as_ref()
                .and_then(|anchor| anchor.file.as_deref())
                .is_some_and(|file| Path::new(file.trim()) == scope.file)
        })
        .flat_map(|(_, record)| record.evidence_ids.iter().cloned())
        .collect()
}

#[cfg(feature = "lang-typescript")]
fn typescript_seam_from_finding(
    finding: &crate::domain::Finding,
    canonical_gap_id: &str,
) -> TargetedRerunSeam {
    TargetedRerunSeam {
        canonical_gap_id: Some(canonical_gap_id.to_string()),
        seam_id: finding.id.clone(),
        file: display_path(&finding.probe.location.file),
        line: finding.probe.location.line,
        owner: finding
            .probe
            .owner
            .as_ref()
            .map(|owner| owner.0.clone())
            .unwrap_or_else(|| "typescript:<unknown>".to_string()),
        static_class: finding.class.as_str().to_string(),
        // Preview-language reruns are advisory before/after comparisons, never
        // repair-ready: fail closed into StaticLimitation with the adapter's
        // own evidence split rather than fabricating readiness.
        repair_route_readiness: crate::analysis::repair_route::RepairRouteReadiness {
            state: crate::analysis::repair_route::RepairRouteState::StaticLimitation,
            seam_id: finding.id.clone(),
            canonical_gap_id: Some(canonical_gap_id.to_string()),
            required_evidence: finding
                .evidence
                .iter()
                .chain(finding.missing.iter())
                .cloned()
                .collect(),
            present_evidence: finding.evidence.clone(),
            missing_evidence: finding.missing.clone(),
            target_selection: crate::analysis::repair_route::RepairTargetSelection::Missing,
            test_target: None,
            proposed_oracle: None,
            current_oracle: None,
            authority_boundary: crate::analysis::repair_route::REPAIR_ROUTE_AUTHORITY_BOUNDARY,
        },
        related_tests: finding
            .related_tests
            .iter()
            .map(|test| TargetedRerunRelatedTest {
                test_name: test.name.clone(),
                file: display_path(&test.file),
                line: test.line,
                oracle_kind: test.oracle_kind.as_str().to_string(),
                oracle_strength: test.oracle_strength.as_str().to_string(),
                evidence_summary: test.oracle.clone().unwrap_or_default(),
                relation_reason: test
                    .relation_reason
                    .map(|reason| reason.as_str().to_string())
                    .unwrap_or_default(),
                relation_confidence: test
                    .relation_confidence
                    .map(|confidence| confidence.as_str().to_string())
                    .unwrap_or_default(),
            })
            .collect(),
        missing_discriminators: finding
            .missing
            .iter()
            .map(|value| TargetedRerunMissingDiscriminator {
                value: value.clone(),
                reason: value.clone(),
            })
            .collect(),
    }
}

fn entry_matches_selected_gap(
    current_canonical_gap_id: Option<String>,
    seam_id: &str,
    selected_canonical_gap_id: &str,
    selected_seam_ids: &BTreeSet<String>,
) -> bool {
    current_canonical_gap_id.as_deref() == Some(selected_canonical_gap_id)
        || selected_seam_ids.contains(seam_id)
}

fn seam_ids_for_scope(records: &[(usize, GapRecord)], scope: &GapRerunScope) -> BTreeSet<String> {
    records
        .iter()
        .filter_map(|(_, record)| {
            let anchor = record.anchor.as_ref()?;
            let file = anchor.file.as_deref()?.trim();
            if file.is_empty() {
                return None;
            }
            let owner = anchor
                .owner
                .as_deref()
                .map(str::trim)
                .filter(|owner| !owner.is_empty())
                .map(str::to_string);
            (GapRerunScope {
                file: PathBuf::from(file),
                owner,
            } == *scope)
                .then(|| record.seam_id.clone())
                .flatten()
        })
        .collect()
}

fn resolve_gap_records(
    records: Vec<GapRecord>,
    canonical_gap_id: &str,
) -> Result<Vec<(usize, GapRecord)>, TargetedRerunLimitation> {
    let matches = records
        .into_iter()
        .enumerate()
        .filter(|(_, record)| record.canonical_gap_id == canonical_gap_id)
        .collect::<Vec<_>>();
    if matches.is_empty() {
        Err(TargetedRerunLimitation {
            kind: "canonical_gap_unresolved",
            message: format!("no gap ledger record has canonical_gap_id `{canonical_gap_id}`"),
        })
    } else {
        Ok(matches)
    }
}

fn scopes_from_gap_records(
    records: &[(usize, GapRecord)],
) -> (BTreeSet<GapRerunScope>, Vec<TargetedRerunScopeLimitation>) {
    let mut scopes = BTreeSet::new();
    let mut limitations = Vec::new();
    for (record_index, record) in records {
        let Some(anchor) = record.anchor.as_ref() else {
            limitations.push(TargetedRerunScopeLimitation {
                kind: "gap_anchor_unresolved",
                record_index: *record_index,
                message: "gap ledger record has no source anchor".to_string(),
            });
            continue;
        };
        let Some(file) = anchor
            .file
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            limitations.push(TargetedRerunScopeLimitation {
                kind: "gap_anchor_unresolved",
                record_index: *record_index,
                message: "gap ledger record has no anchored file".to_string(),
            });
            continue;
        };
        scopes.insert(GapRerunScope {
            file: PathBuf::from(file),
            owner: anchor
                .owner
                .as_deref()
                .map(str::trim)
                .filter(|owner| !owner.is_empty())
                .map(str::to_string),
        });
    }
    (scopes, limitations)
}

fn record_indexes_for_scope(records: &[(usize, GapRecord)], scope: &GapRerunScope) -> Vec<usize> {
    records
        .iter()
        .filter_map(|(record_index, record)| {
            let anchor = record.anchor.as_ref()?;
            let file = anchor.file.as_deref()?.trim();
            if file.is_empty() {
                return None;
            }
            let owner = anchor
                .owner
                .as_deref()
                .map(str::trim)
                .filter(|owner| !owner.is_empty())
                .map(str::to_string);
            (GapRerunScope {
                file: PathBuf::from(file),
                owner,
            } == *scope)
                .then_some(*record_index)
        })
        .collect()
}

fn route_from_gap_records(records: &[(usize, GapRecord)]) -> TargetedRerunRoute {
    let verify_commands = stable_unique(
        records
            .iter()
            .flat_map(|(_, record)| record.verification_commands.iter().cloned()),
    );
    let receipt_commands = stable_unique(records.iter().filter_map(|(_, record)| {
        record
            .receipt_command
            .as_deref()
            .map(str::trim)
            .filter(|command| !command.is_empty())
            .map(str::to_string)
    }));
    let receipt_command = (receipt_commands.len() == 1).then(|| receipt_commands[0].clone());
    let receipt_command_conflict = (receipt_commands.len() > 1).then(|| TargetedRerunLimitation {
        kind: "receipt_command_conflict",
        message: format!(
            "{} distinct receipt commands were supplied by matching gap ledger records",
            receipt_commands.len()
        ),
    });
    // FIX #1617 slice 3: typed specs ride beside the legacy strings. The
    // specs are producer-owned and already validated at ledger
    // deserialization; dedup by semantic digest keeps distinct invocations
    // that reuse a command id.
    let verify_command_specs = stable_unique_specs(
        records
            .iter()
            .filter_map(|(_, record)| record.command_specs.as_ref())
            .flat_map(|specs| specs.verify.iter().cloned()),
    );
    let mut receipt_specs = stable_unique_specs(
        records
            .iter()
            .filter_map(|(_, record)| record.command_specs.as_ref())
            .flat_map(|specs| specs.receipt.iter().cloned()),
    );
    // FIX (round-1 review): a typed receipt spec is only unambiguous when
    // exactly one distinct receipt route matches AND the legacy string side
    // agrees on a single route. A conflicting set must not keep a machine
    // route while the string side discloses the conflict; records with no
    // legacy receipt route stay legacy-string-only.
    let receipt_command_spec = if receipt_command.is_some() && receipt_specs.len() == 1 {
        Some(receipt_specs.remove(0))
    } else {
        None
    };
    TargetedRerunRoute {
        verify_commands,
        receipt_command,
        verify_command_specs,
        receipt_command_spec,
        receipt_command_conflict,
    }
}

/// FIX (round-1 review): producers reuse command ids across argument sets
/// (the agent receipt specs all use `ripr:agent:receipt`), so distinct typed
/// invocations must not collapse. Dedupe by the full semantic identity —
/// the sha256 digest over the serialized spec with its display emptied
/// (#3999), so specs differing only in display merge — keeping the first
/// occurrence. A spec whose digest cannot be computed has no stable
/// identity and stays legacy-string-only (fail closed).
fn stable_unique_specs(specs: impl IntoIterator<Item = CommandSpec>) -> Vec<CommandSpec> {
    let mut seen = BTreeSet::new();
    let mut unique = Vec::new();
    for spec in specs {
        let Ok(digest) = spec.command_spec_sha256() else {
            continue;
        };
        if seen.insert(digest) {
            unique.push(spec);
        }
    }
    unique
}

fn execution_mode_label(mode: CommandExecutionMode) -> &'static str {
    match mode {
        CommandExecutionMode::Direct => "direct",
        CommandExecutionMode::ShellRequired => "shell_required",
        CommandExecutionMode::Manual => "manual",
    }
}

fn stable_unique(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    values
        .into_iter()
        .filter(|value| seen.insert(value.clone()))
        .collect()
}

fn add_cache_stats(
    target: &mut crate::analysis::seam_cache::FileFactCacheStats,
    source: &crate::analysis::seam_cache::FileFactCacheStats,
) {
    target.hits += source.hits;
    target.misses += source.misses;
    target.corrupt_ignored += source.corrupt_ignored;
    target.stores += source.stores;
    target.store_errors += source.store_errors;
    for failure in source.store_failures.iter().cloned() {
        if target.store_failures.len() < crate::analysis::seam_cache::MAX_STORE_FAILURE_ROWS {
            target.store_failures.push(failure);
        } else {
            target.store_failures_dropped += 1;
        }
    }
    target.store_failures_dropped += source.store_failures_dropped;
}

fn display_scope(scope: &GapRerunScope) -> String {
    match scope.owner.as_deref() {
        Some(owner) => format!("{}::{owner}", display_path(&scope.file)),
        None => display_path(&scope.file),
    }
}

fn report(
    state: &'static str,
    selector: TargetedRerunSelector,
    cache: TargetedRerunCache,
    seams: Vec<TargetedRerunSeam>,
    route: Option<TargetedRerunRoute>,
    limitation: Option<TargetedRerunLimitation>,
    scope_limitations: Vec<TargetedRerunScopeLimitation>,
) -> TargetedRerunReport {
    TargetedRerunReport {
        schema_version: TARGETED_RERUN_SCHEMA_VERSION,
        state,
        selector,
        cache,
        seams,
        movement: None,
        parity: None,
        route,
        limitation,
        scope_limitations,
        authority_boundary: "static evidence only; no before snapshot was supplied, so gap movement is not inferred",
        parity_scope: None,
    }
}

fn apply_full_pipeline_parity(
    report: &mut TargetedRerunReport,
    root: &Path,
    config: &crate::config::RiprConfig,
) -> Result<(), String> {
    if report.state == "limited" {
        return Ok(());
    }
    let (full, limit_info) = inventory_classified_seams_at_with_config(root, config)?;
    let mut input_mismatches = match workspace_cache_key_at_with_config(root, config) {
        Ok(full_key) => {
            let full_fingerprint = input_fingerprint_for(root, &full_key);
            report.cache.input_fingerprint.as_ref().map_or_else(
                || vec!["input_fingerprint"],
                |targeted| input_fingerprint_changes(targeted, &full_fingerprint),
            )
        }
        Err(_) => vec!["input_fingerprint_unavailable"],
    };
    if let Some(fingerprint) = report.cache.input_fingerprint.as_ref() {
        for field in graph_provenance_unavailable_fields(fingerprint) {
            if !input_mismatches.contains(&field) {
                input_mismatches.push(field);
            }
        }
    }
    let full_by_id = full
        .iter()
        .map(seam_from)
        .map(|seam| (seam.seam_id.clone(), seam))
        .collect::<BTreeMap<_, _>>();
    let scope = report.parity_scope.clone().unwrap_or_default();
    let expected_full = full_by_id
        .values()
        .filter(|seam| seam_matches_resolved_scope(seam, &scope))
        .map(|seam| (seam.seam_id.clone(), seam))
        .collect::<BTreeMap<_, _>>();
    let comparison = compare_selector_scoped_seams(&report.seams, &expected_full);
    let mismatch_count = comparison.mismatches.len();
    let has_mismatches = mismatch_count > 0;
    report.parity = Some(TargetedRerunParity {
        state: if limit_info.is_none() && !has_mismatches && input_mismatches.is_empty() {
            "matched"
        } else {
            "limited"
        },
        basis: "selected_classified_seams",
        targeted_seam_count: report.seams.len(),
        full_selected_seam_count: expected_full.len(),
        selected_seam_count: report.seams.len(),
        matched_seam_count: comparison.matched_seam_count,
        missing_from_targeted: comparison.missing_from_targeted,
        unexpected_in_targeted: comparison.unexpected_in_targeted,
        differing: comparison.differing,
        mismatches: comparison.mismatches,
        input_mismatches,
    });
    if let Some(limit_info) = limit_info {
        report.state = "limited";
        report.limitation = Some(TargetedRerunLimitation {
            kind: "full_pipeline_parity_incomplete",
            message: format!(
                "full pipeline analyzed {} of {} seams under the configured limit; parity is inconclusive",
                limit_info.analyzed, limit_info.total
            ),
        });
    } else if has_mismatches {
        report.state = "limited";
        report.limitation = Some(TargetedRerunLimitation {
            kind: "full_pipeline_parity_mismatch",
            message: format!(
                "{} selected seam(s) differed from the full pipeline; targeted evidence is not a successful parity result",
                mismatch_count
            ),
        });
    } else if report
        .parity
        .as_ref()
        .is_some_and(|parity| !parity.input_mismatches.is_empty())
    {
        report.state = "limited";
        report.limitation = Some(TargetedRerunLimitation {
            kind: "full_pipeline_parity_input_mismatch",
            message:
                "targeted and full pipeline workspace input fingerprints differed; parity is inconclusive"
                    .to_string(),
        });
    }
    Ok(())
}

fn seam_matches_resolved_scope(seam: &TargetedRerunSeam, scope: &ResolvedRerunScope) -> bool {
    if scope.explicit_seam_ids.contains(&seam.seam_id) {
        return true;
    }
    if let Some(canonical_gap_id) = scope.canonical_gap_id.as_deref() {
        return seam.canonical_gap_id.as_deref() == Some(canonical_gap_id);
    }
    if scope.changed_test.is_none() {
        return false;
    }
    let owner_name = seam.owner.rsplit("::").next().unwrap_or(&seam.owner);
    scope.direct_call_names.contains(owner_name)
        || scope.owners.contains(&seam.owner)
        || (scope.direct_call_names.is_empty()
            && scope.owners.is_empty()
            && scope.files.contains(Path::new(&seam.file)))
}

#[derive(Debug, Default)]
struct SelectorScopedParityComparison {
    matched_seam_count: usize,
    missing_from_targeted: Vec<String>,
    unexpected_in_targeted: Vec<String>,
    differing: Vec<TargetedRerunParityMismatch>,
    mismatches: Vec<TargetedRerunParityMismatch>,
}

fn compare_selector_scoped_seams(
    targeted: &[TargetedRerunSeam],
    expected_full: &BTreeMap<String, &TargetedRerunSeam>,
) -> SelectorScopedParityComparison {
    let targeted_by_id = targeted
        .iter()
        .map(|seam| (seam.seam_id.clone(), seam))
        .collect::<BTreeMap<_, _>>();
    let missing_from_targeted = expected_full
        .keys()
        .filter(|seam_id| !targeted_by_id.contains_key(*seam_id))
        .cloned()
        .collect::<Vec<_>>();
    let unexpected_in_targeted = targeted_by_id
        .keys()
        .filter(|seam_id| !expected_full.contains_key(*seam_id))
        .cloned()
        .collect::<Vec<_>>();
    let differing = targeted_by_id
        .iter()
        .filter_map(|(seam_id, targeted)| {
            let full = expected_full.get(seam_id)?;
            let fields = parity_mismatch_fields(targeted, full);
            (!fields.is_empty()).then(|| TargetedRerunParityMismatch {
                seam_id: seam_id.clone(),
                fields,
            })
        })
        .collect::<Vec<_>>();
    let mut mismatches = missing_from_targeted
        .iter()
        .map(|seam_id| TargetedRerunParityMismatch {
            seam_id: seam_id.clone(),
            fields: vec!["missing_from_targeted"],
        })
        .collect::<Vec<_>>();
    mismatches.extend(
        unexpected_in_targeted
            .iter()
            .map(|seam_id| TargetedRerunParityMismatch {
                seam_id: seam_id.clone(),
                fields: vec!["unexpected_in_targeted"],
            }),
    );
    mismatches.extend(differing.clone());
    let matched_seam_count = expected_full
        .keys()
        .filter(|seam_id| {
            targeted_by_id
                .get(*seam_id)
                .zip(expected_full.get(*seam_id))
                .is_some_and(|(targeted, full)| parity_mismatch_fields(targeted, full).is_empty())
        })
        .count();
    SelectorScopedParityComparison {
        matched_seam_count,
        missing_from_targeted,
        unexpected_in_targeted,
        differing,
        mismatches,
    }
}

fn graph_provenance_unavailable_fields(
    fingerprint: &TargetedRerunInputFingerprint,
) -> Vec<&'static str> {
    let mut fields = Vec::new();
    if fingerprint.graph_provenance.package_graph_status != "complete" {
        fields.push("package_graph_provenance_unavailable");
    }
    if fingerprint.graph_provenance.feature_graph_status != "complete" {
        fields.push("feature_graph_provenance_unavailable");
    }
    fields
}

fn parity_mismatch_fields(
    targeted: &TargetedRerunSeam,
    full: &TargetedRerunSeam,
) -> Vec<&'static str> {
    let mut fields = Vec::new();
    if targeted.canonical_gap_id != full.canonical_gap_id {
        fields.push("canonical_gap_id");
    }
    if targeted.static_class != full.static_class {
        fields.push("static_class");
    }
    if targeted.file != full.file {
        fields.push("file");
    }
    if targeted.line != full.line {
        fields.push("line");
    }
    if targeted.owner != full.owner {
        fields.push("owner");
    }
    if targeted.repair_route_readiness != full.repair_route_readiness {
        fields.push("repair_route_readiness");
    }
    if targeted.related_tests != full.related_tests {
        fields.push("related_tests");
    }
    if targeted.missing_discriminators != full.missing_discriminators {
        fields.push("missing_discriminators");
    }
    fields
}

fn apply_before(report: &mut TargetedRerunReport, before: &Path) {
    if report.state == "limited" {
        return;
    }
    let before_text = match crate::bounded_input::read_regular_artifact_text(before) {
        Ok(text) => text,
        Err(err) => {
            set_before_limitation(
                report,
                "before_artifact_unavailable",
                format!(
                    "read explicit before artifact {} failed: {err}",
                    before.display()
                ),
            );
            return;
        }
    };
    disclose_before_input_changes(report, &before_text);
    let current = report
        .seams
        .iter()
        .map(|seam| TargetedRerunStaticSeam {
            seam_id: seam.seam_id.clone(),
            seam_kind: "unknown".to_string(),
            file: seam.file.clone(),
            line: seam.line,
            static_class: seam.static_class.clone(),
        })
        .collect::<Vec<_>>();
    match targeted_rerun_movement_from_json(&before_text, &current) {
        Ok(movement) => {
            report.state = movement.state;
            report.movement = Some(TargetedRerunMovement {
                state: movement.state,
                before: display_path(before),
                before_seam_count: movement.before_seam_count,
                matched_seam_count: movement.matched_seam_count,
            });
            if let Some(message) = movement.limitation {
                report.limitation = Some(TargetedRerunLimitation {
                    kind: "movement_indeterminate",
                    message,
                });
            }
            report.authority_boundary = "static before/after evidence only; movement does not establish runtime mutation behavior, correctness, coverage adequacy, or complete test quality";
        }
        Err(err) => set_before_limitation(report, "before_artifact_incompatible", err),
    }
}

fn disclose_before_input_changes(report: &mut TargetedRerunReport, before_text: &str) {
    let Ok(value) = serde_json::from_str::<Value>(before_text) else {
        return;
    };
    let Some(before_value) = value
        .get("cache")
        .and_then(|cache| cache.get("input_fingerprint"))
    else {
        return;
    };
    let Ok(before) = serde_json::from_value::<TargetedRerunInputFingerprint>(before_value.clone())
    else {
        return;
    };
    let Some(current) = report.cache.input_fingerprint.as_ref() else {
        return;
    };
    let changed = input_fingerprint_changes(&before, current);
    if changed.is_empty() {
        return;
    }
    report.cache.invalidation_status = "workspace_input_changed".to_string();
    report.cache.recomputation_reasons.extend(
        changed
            .into_iter()
            .map(|field| format!("input_changed:{field}")),
    );
}

fn input_fingerprint_changes(
    before: &TargetedRerunInputFingerprint,
    current: &TargetedRerunInputFingerprint,
) -> Vec<&'static str> {
    let fields = [
        (
            "schema_version",
            &before.schema_version,
            &current.schema_version,
        ),
        (
            "analyzer_version",
            &before.analyzer_version,
            &current.analyzer_version,
        ),
        (
            "workspace_root_hash",
            &before.workspace_root_hash,
            &current.workspace_root_hash,
        ),
        (
            "files_content_hash",
            &before.files_content_hash,
            &current.files_content_hash,
        ),
        (
            "cfg_features_hash",
            &before.cfg_features_hash,
            &current.cfg_features_hash,
        ),
        ("config_hash", &before.config_hash, &current.config_hash),
        (
            "test_intent_hash",
            &before.test_intent_hash,
            &current.test_intent_hash,
        ),
        (
            "suppressions_hash",
            &before.suppressions_hash,
            &current.suppressions_hash,
        ),
        (
            "workspace_manifests_hash",
            &before.workspace_manifests_hash,
            &current.workspace_manifests_hash,
        ),
        (
            "lockfile_hash",
            &before.lockfile_hash,
            &current.lockfile_hash,
        ),
        (
            "toolchain_hash",
            &before.toolchain_hash,
            &current.toolchain_hash,
        ),
        (
            "seam_limit_key",
            &before.seam_limit_key,
            &current.seam_limit_key,
        ),
        (
            "selector_ledger_hash",
            &before.selector_ledger_hash,
            &current.selector_ledger_hash,
        ),
    ];
    let mut changed = fields
        .into_iter()
        .filter_map(|(name, before, current)| (before != current).then_some(name))
        .collect::<Vec<_>>();
    let package_graph_changed = before.graph_provenance.package_graph_status
        != current.graph_provenance.package_graph_status
        || before.graph_provenance.package_graph_hash
            != current.graph_provenance.package_graph_hash
        || before.graph_provenance.package_graph_detail
            != current.graph_provenance.package_graph_detail;
    if package_graph_changed && !changed.contains(&"package_graph_provenance") {
        changed.push("package_graph_provenance");
    }
    let feature_graph_changed = before.graph_provenance.feature_graph_status
        != current.graph_provenance.feature_graph_status
        || before.graph_provenance.feature_graph_hash
            != current.graph_provenance.feature_graph_hash
        || before.graph_provenance.feature_graph_detail
            != current.graph_provenance.feature_graph_detail;
    if feature_graph_changed && !changed.contains(&"feature_graph_provenance") {
        changed.push("feature_graph_provenance");
    }
    if before.graph_provenance.external_dependency_graph_status
        != current.graph_provenance.external_dependency_graph_status
        || before.graph_provenance.external_dependency_graph_detail
            != current.graph_provenance.external_dependency_graph_detail
    {
        changed.push("external_dependency_graph_provenance");
    }
    changed
}

fn set_before_limitation(report: &mut TargetedRerunReport, kind: &'static str, message: String) {
    report.state = "limited";
    report.limitation = Some(TargetedRerunLimitation { kind, message });
    report.authority_boundary = "static evidence only; explicit before-state movement was unavailable, so no improvement, closure, unchanged, or regression claim is made";
}

fn limited_report(
    selector: TargetedRerunSelector,
    kind: &'static str,
    message: String,
) -> TargetedRerunReport {
    report(
        "limited",
        selector,
        TargetedRerunCache {
            schema_version: crate::analysis::seam_cache::FILE_FACT_CACHE_SCHEMA_VERSION,
            reuse_state: "not_run",
            file_fact_status: "not_run".to_string(),
            hits: 0,
            misses: 0,
            corrupt_ignored: 0,
            stores: 0,
            store_errors: 0,
            store_failures: Vec::new(),
            store_failures_dropped: 0,
            recomputation_reasons: Vec::new(),
            invalidation_status: "not_available".to_string(),
            input_fingerprint: None,
        },
        Vec::new(),
        None,
        Some(TargetedRerunLimitation { kind, message }),
        Vec::new(),
    )
}

fn limited_report_with_scope_limitations(
    selector: TargetedRerunSelector,
    kind: &'static str,
    message: String,
    scope_limitations: Vec<TargetedRerunScopeLimitation>,
) -> TargetedRerunReport {
    let mut report = limited_report(selector, kind, message);
    report.scope_limitations = scope_limitations;
    report
}

/// Published store-failure projection: at most `MAX_STORE_FAILURE_ROWS` rows,
/// with any retained row past the cap added to the existing dropped count so
/// `rows + dropped == store_errors` holds. The raw stats are not mutated.
fn published_store_failures(
    cache: &crate::analysis::seam_cache::FileFactCacheStats,
) -> (Vec<serde_json::Value>, usize) {
    let mut rows = crate::analysis::file_fact_store_failure_rows(cache);
    let cap = crate::analysis::seam_cache::MAX_STORE_FAILURE_ROWS;
    let excess = rows.len().saturating_sub(cap);
    rows.truncate(cap);
    (rows, cache.store_failures_dropped + excess)
}

fn cache_from(
    cache: &crate::analysis::seam_cache::FileFactCacheStats,
    selected_scope_reasons: impl IntoIterator<Item = &'static str>,
) -> TargetedRerunCache {
    let mut recomputation_reasons = selected_scope_reasons
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();
    if cache.corrupt_ignored > 0 {
        recomputation_reasons.push("corrupt_file_fact_ignored".to_string());
    }
    if cache.store_errors > 0 {
        recomputation_reasons.push("file_fact_store_error".to_string());
    }
    recomputation_reasons.extend(
        cache
            .invalidated_files
            .iter()
            .map(|path| format!("file_content_changed:{}", display_path(path))),
    );
    let (store_failures, store_failures_dropped) = published_store_failures(cache);
    TargetedRerunCache {
        schema_version: crate::analysis::seam_cache::FILE_FACT_CACHE_SCHEMA_VERSION,
        reuse_state: if cache.misses == 0 && cache.corrupt_ignored == 0 {
            "reused_file_facts"
        } else if cache.hits == 0 {
            "recomputed_file_facts"
        } else {
            "mixed_file_fact_reuse"
        },
        file_fact_status: cache.status_label(),
        hits: cache.hits,
        misses: cache.misses,
        corrupt_ignored: cache.corrupt_ignored,
        stores: cache.stores,
        store_errors: cache.store_errors,
        store_failures,
        store_failures_dropped,
        recomputation_reasons,
        invalidation_status: if cache.invalidated_files.is_empty() {
            "not_available".to_string()
        } else {
            "file_content_changed".to_string()
        },
        input_fingerprint: None,
    }
}

fn seams_from(entries: &[crate::analysis::ClassifiedSeam]) -> Vec<TargetedRerunSeam> {
    entries.iter().map(seam_from).collect()
}

fn seam_from(entry: &crate::analysis::ClassifiedSeam) -> TargetedRerunSeam {
    let repair_route_readiness = repair_route_readiness(entry);
    TargetedRerunSeam {
        canonical_gap_id: canonical_gap_identity(entry).map(|identity| identity.id),
        seam_id: entry.seam.id().as_str().to_string(),
        file: display_path(entry.seam.file()),
        line: entry.seam.display_line(),
        owner: entry.seam.owner().to_string(),
        static_class: entry.class.as_str().to_string(),
        repair_route_readiness,
        related_tests: entry
            .evidence
            .related_tests
            .iter()
            .map(|test| TargetedRerunRelatedTest {
                test_name: test.test_name.clone(),
                file: display_path(&test.file),
                line: test.line,
                oracle_kind: test.oracle_kind.as_str().to_string(),
                oracle_strength: test.oracle_strength.as_str().to_string(),
                evidence_summary: test.evidence_summary.clone(),
                relation_reason: test.relation_reason.as_str().to_string(),
                relation_confidence: test.relation_confidence.as_str().to_string(),
            })
            .collect(),
        missing_discriminators: entry
            .evidence
            .missing_discriminators
            .iter()
            .map(|fact| TargetedRerunMissingDiscriminator {
                value: fact.value.clone(),
                reason: fact.reason.clone(),
            })
            .collect(),
    }
}

fn seam_from_with_selected_gap(
    entry: &crate::analysis::ClassifiedSeam,
    canonical_gap_id: &str,
) -> TargetedRerunSeam {
    let mut seam = seam_from(entry);
    seam.canonical_gap_id = Some(canonical_gap_id.to_string());
    seam
}

fn normalize_changed_test(root: &Path, changed_test: &Path) -> Result<PathBuf, String> {
    if changed_test.is_absolute() {
        return changed_test
            .strip_prefix(root)
            .map(PathBuf::from)
            .map_err(|_prefix_error| {
                format!(
                    "rerun changed test {} is outside root {}; pass a test path under that root, or change `--root`",
                    crate::output::path::human_path(changed_test),
                    crate::output::path::human_path(root)
                )
            });
    }
    Ok(changed_test.to_path_buf())
}

fn parse_changed_test_selector(selector: &str) -> Result<(PathBuf, Option<String>), String> {
    let (file, node) = selector
        .split_once("::")
        .map_or((selector, None), |(file, node)| (file, Some(node)));
    if file.trim().is_empty() {
        return Err(
            "rerun --changed-test requires a file path; pass the path right after --changed-test"
                .to_string(),
        );
    }
    let node = node
        .map(str::trim)
        .filter(|node| !node.is_empty())
        .map(str::to_string);
    if selector.contains("::") && node.is_none() {
        return Err("rerun --changed-test test node must not be empty; pass `--changed-test <file>::<test-name>`, or `--changed-test <file>` alone".to_string());
    }
    Ok((PathBuf::from(file), node))
}

fn display_path(path: &Path) -> String {
    crate::output::path::fold_verbatim_on_host(path.to_string_lossy().replace('\\', "/"))
}

fn write_text_file(path: &Path, rendered: &str) -> Result<(), String> {
    // A root of `.` keeps the typed spelling, which is judged against the
    // current directory here.
    crate::atomic_file::ensure_relative_output_contained(path)?;
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("create {} failed: {err}; check you can create directories there, or pass a different `--out`", parent.display()))?;
    }
    crate::output::file_write::write(path, rendered.as_bytes()).map_err(|err| {
        format!(
            "write {} failed: {err}; check you can write there, or pass a different `--out`",
            path.display()
        )
    })
}

fn render_human(report: &TargetedRerunReport) -> String {
    let mut lines = vec![
        format!("State: {}", report.state),
        format!("Selector: {}", report.selector.kind),
        format!("Selected tests: {}", report.selector.selected_test_count),
        format!(
            "Direct call names: {}",
            report.selector.direct_call_names.join(", ")
        ),
        format!(
            "File-fact cache: {} (hits {}, misses {})",
            report.cache.file_fact_status, report.cache.hits, report.cache.misses
        ),
        "Recomputed seams:".to_string(),
    ];
    if let Some(changed_test) = report.selector.changed_test.as_deref() {
        lines.push(format!("Changed test: {changed_test}"));
    }
    if let Some(canonical_gap_id) = report.selector.canonical_gap_id.as_deref() {
        lines.push(format!("Canonical gap: {canonical_gap_id}"));
    }
    if let Some(gap_ledger) = report.selector.gap_ledger.as_deref() {
        lines.push(format!("Gap ledger: {gap_ledger}"));
    }
    if let Some(matched_record_count) = report.selector.matched_record_count {
        lines.push(format!("Matched ledger records: {matched_record_count}"));
    }
    if let Some(recomputed_scope_count) = report.selector.recomputed_scope_count {
        lines.push(format!("Recomputed scopes: {recomputed_scope_count}"));
    }
    lines.extend(report.seams.iter().map(|seam| {
        format!(
            "  - [{}] {}:{} {} ({})",
            seam.static_class, seam.file, seam.line, seam.owner, seam.seam_id
        )
    }));
    if let Some(movement) = report.movement.as_ref() {
        lines.push(format!("Movement: {}", movement.state));
        lines.push(format!("Before: {}", movement.before));
    }
    if let Some(route) = report.route.as_ref() {
        if !route.verify_commands.is_empty() {
            lines.push(format!("Verify: {}", route.verify_commands.join(" && ")));
        }
        for spec in &route.verify_command_specs {
            lines.push(format!(
                "Verify (typed, {}): `{}`",
                execution_mode_label(spec.execution_mode),
                spec.display
            ));
        }
        if let Some(receipt_command) = route.receipt_command.as_deref() {
            lines.push(format!("Receipt: {receipt_command}"));
        }
        if let Some(spec) = route.receipt_command_spec.as_ref() {
            lines.push(format!(
                "Receipt (typed, {}): `{}`",
                execution_mode_label(spec.execution_mode),
                spec.display
            ));
        }
        if let Some(conflict) = route.receipt_command_conflict.as_ref() {
            lines.push(format!(
                "Route limitation ({}): {}",
                conflict.kind, conflict.message
            ));
        }
    }
    if let Some(limitation) = report.limitation.as_ref() {
        lines.push(format!(
            "Limitation ({}): {}",
            limitation.kind, limitation.message
        ));
    }
    for limitation in &report.scope_limitations {
        lines.push(format!(
            "Scope limitation #{} ({}): {}",
            limitation.record_index, limitation.kind, limitation.message
        ));
    }
    lines.push(format!("Boundary: {}", report.authority_boundary));
    // Paths, call names, seam owners and ledger commands are repository text:
    // each entry stays on its own line. The JSON report keeps the raw values.
    lines
        .iter()
        .map(|line| crate::terminal_text::single_line(line))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests;
