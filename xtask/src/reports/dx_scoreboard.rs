//! `cargo xtask dx-scoreboard` — developer-experience scoreboards.
//!
//! The scoreboards answer "would a developer happily reach for ripr?" with
//! numbers a developer would feel: time to the first useful result, warm
//! check latency and memory, the size and install cost of the generated CI
//! workflow, false or self-contradicting verdicts, and whether printed
//! commands survive being pasted. Each metric belongs to one board (speed,
//! ci, trust, paste, first_run); the rollup counts how many metrics meet the
//! bar declared in `benchmarks/dx_scoreboard/scoreboards.toml`.
//!
//! Two judgments stay separate:
//!
//! - **target**: the bar a developer would feel. Missing it is a gap to
//!   close, reported as `below_target`, and never fails the command.
//! - **regression**: worse than a committed baseline by more than the
//!   metric's margin. With `--gate` this exits nonzero. Wall-time and memory
//!   metrics compare only against a baseline from the same runner class;
//!   measured speed also requires matching recorded build compilers.
//!
//! Metrics measured elsewhere (the hand-checked verdict corpus, the scripted
//! first-run journey) arrive through `--ingest <file>` in the
//! `ripr-dx-scoreboard-input-v1` shape. A metric with no instrument is
//! `not_measured` with its reason; absence is never reported as a pass.
//! Cloning the real-repository corpus is opt-in (`--clone`).
//!
//! The gate is a regression gate, not a completeness gate, so a run with
//! some missing evidence can still pass. The headline stays honest about
//! how much evidence that pass rests on: when `not_measured + uncompared`
//! exceeds half of the selected metrics, the gate status is
//! `pass_with_gaps` instead of plain `pass`, and the headline prints the
//! meets / below / not-measured / failed / uncompared counts.
//! `pass_with_gaps` does not exit nonzero; only `fail` does.

mod compiler;
mod input;
mod measure;
mod muse_plugin;
mod pilot_pairing;
mod population;
mod workloads;

pub(crate) use input::{check_baseline, ratio_sample};

use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Other native gate tests use the same package/target/completion identity
/// checks as the scoreboard's owned Cargo build, without guessing its layout.
#[cfg(test)]
pub(super) fn cargo_build_executable(stdout: &str, manifest: &Path) -> Result<PathBuf, String> {
    compiler::owned_build(stdout, manifest).map(|built| built.path)
}

pub(crate) const SCHEMA_VERSION: &str = "ripr-dx-scoreboard-v1";
const CONFIG_SCHEMA_VERSION: &str = "ripr-dx-scoreboards-v1";
pub(crate) const INPUT_SCHEMA_VERSION: &str = "ripr-dx-scoreboard-input-v1";
/// Receipt written by `cargo xtask first-run` (the scripted new-developer
/// walk); converted on ingest so that harness needs no second output.
const FIRST_RUN_SCHEMA_VERSION: &str = "first_run.v1";
/// Receipt written by the mutation spot-check (real cargo-mutants outcomes
/// joined to ripr seams); converted on ingest.
const MUTATION_SPOT_CHECK_SCHEMA_VERSION: &str = "ripr-mutation-spot-check-v2";
/// v1 spot-check receipts paired mutants with seams by operator text on a
/// shared line. Their `seam_precise` counts and rates describe a different
/// population from v2's canonical joins, so ingest refuses them rather than
/// trending one against the other.
const MUTATION_SPOT_CHECK_V1_SCHEMA_VERSION: &str = "ripr-mutation-spot-check-v1";
/// One JSON object per line from the first-run walk's scoreboard export.
const FIRST_RUN_ROW_SCHEMA_VERSION: &str = "first_run_row.v1";
/// The walk's reading of a verdict that is decisive (not `*_unknown`) and
/// matches what the committed edit's tests catch (`verdict_reading` in
/// `xtask/src/first_run.rs`).
const FIRST_RUN_AGREEING_READING: &str = "agrees with the tests";
const RUST_CORPUS_SMOKE_SCHEMA_VERSION: &str = "ripr-rust-corpus-smoke-v1";
/// Receipt written by `cargo xtask pilot-ranking score` (pilot's top picks
/// judged against the checked-in mutation answer key); converted on ingest.
const PILOT_RANKING_SCHEMA_VERSION: &str = super::pilot_ranking::RECEIPT_SCHEMA_VERSION;
/// Grain marker for `first_run.over_budget_steps`: step occurrences, not
/// breached metric rows. Written into the metric's evidence so it survives
/// ingest into a baseline report's sample detail; a baseline whose samples
/// do not name it counted breached rows and is not compared.
const FIRST_RUN_OVER_BUDGET_GRAIN: &str = "step-occurrences-v1";
/// Row metrics that carry their own per-step time or output-length `budget`.
const FIRST_RUN_BUDGETED: [&str; 2] = ["secs", "stdout_lines"];
/// The generated workflow's size, budgeted on its own so a large `init_ci`
/// file is not read as a slow or noisy step.
const FIRST_RUN_WORKFLOW_LINES: &str = "workflow_lines";
const DEFAULT_CONFIG: &str = "benchmarks/dx_scoreboard/scoreboards.toml";
const DEFAULT_CORPUS_DIR: &str = "target/ripr/dx-scoreboard/corpus";
const DEFAULT_TIMEOUT_MS: u64 = 900_000;
/// Measured warm-check runs per repository after the warm-up run. Three is
/// the smallest count with a median that survives one outlier; the cold
/// instruments stay at one run.
pub(crate) const DEFAULT_WARM_SAMPLES: usize = 3;
/// Upper bound on `--samples` so a typo cannot hold a hosted runner for hours.
const MAX_WARM_SAMPLES: usize = 50;
/// The metric whose peak-memory ceiling a repository's `size_tier` supplies.
pub(crate) const TIER_RSS_METRIC: &str = "speed.warm_check_peak_rss_mb";
const BOARDS: [&str; 9] = [
    "speed",
    "ci",
    "trust",
    "paste",
    "first_run",
    "agent",
    "corpus",
    "ranking",
    "repair",
];

const USAGE: &str = "usage: cargo xtask dx-scoreboard [--config <path>] [--boards <list>] [--repo <id>]... [--include-heavy] [--corpus-dir <dir>] [--clone] [--ripr-bin <path>] [--ingest <file>]... [--baseline <report.json>] [--gate] [--strict-completeness] [--timeout-ms <n>] [--samples <n>]

Measures the developer-experience scoreboards declared in
benchmarks/dx_scoreboard/scoreboards.toml and writes
target/ripr/reports/dx-scoreboard.{json,md}.

  --boards <list>     comma-separated subset of speed,ci,trust,paste,first_run,agent,corpus,ranking,repair
  --repo <id>         limit corpus measurements to these corpus ids
  --include-heavy     also measure corpus entries marked heavy
  --corpus-dir <dir>  where pinned corpus checkouts live
  --clone             allow cloning or fetching missing corpus pins (network)
  --ripr-bin <path>   measure this binary instead of building release ripr
  --ingest <file>     merge metrics measured by another harness
  --baseline <file>   compare against an earlier dx-scoreboard.json
  --samples <n>       measured warm-check runs per repository after the warm-up
                      (default 3, at most 50); speed.warm_check_p50_ms and
                      speed.warm_check_p95_ms are nearest-rank over them, and
                      peak memory is the maximum. Cold instruments stay at one run
  --gate              exit nonzero when a metric regresses past its margin
                      or an instrument or case comparison fails
  --strict-completeness
                      fail closed when any selected metric is not_measured,
                      partially measured, or uncompared (implies --gate)";

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Config {
    schema_version: String,
    /// Optional shared corpus manifest (`benchmarks/rust_corpus/manifest.json`
    /// shape). When set it replaces the inline `[[corpus]]` list: `fast`
    /// tier entries run by default and `full` tier entries run with
    /// `--include-heavy`.
    #[serde(default)]
    corpus_manifest: Option<String>,
    #[serde(default)]
    pub(crate) corpus_version: Option<String>,
    #[serde(default)]
    pub(crate) corpus: Vec<CorpusEntry>,
    #[serde(default)]
    pub(crate) metric: Vec<MetricDef>,
    /// Repository-size tiers with the peak-memory bar each one is held to.
    #[serde(default)]
    pub(crate) size_tier: Vec<SizeTier>,
}

/// A repository-size tier. `peak_rss_mb` is the release-ladder bar for warm
/// `ripr check` peak memory at that size (docs/METRICS.md, R1). A corpus
/// entry naming the tier is held to it as a hard ceiling on
/// `speed.warm_check_peak_rss_mb` unless the entry sets a different
/// ceiling; a looser one needs a dated `memory_ratchet` note.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct SizeTier {
    pub(crate) id: String,
    pub(crate) description: String,
    pub(crate) peak_rss_mb: f64,
    /// Where the bar comes from: `ladder` or `ladder_hard_cap`.
    pub(crate) bar_source: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct CorpusEntry {
    pub(crate) id: String,
    pub(crate) url: String,
    pub(crate) sha: String,
    /// Base for the warm check; `HEAD~1` when absent.
    #[serde(default)]
    pub(crate) base_sha: Option<String>,
    #[serde(default)]
    pub(crate) note: String,
    #[serde(default)]
    pub(crate) heavy: bool,
    /// Language of the pinned change; `rust` when absent. Names which
    /// analyzer path the warm check exercises, so rows for different
    /// languages are read as separate populations.
    #[serde(default)]
    pub(crate) language: Option<String>,
    /// Hard ceilings on this repository's own samples, by metric id: a
    /// measured value above one, or a sample that did not produce a value,
    /// fails `--gate` whatever the baseline holds. A relative regression
    /// margin lets a row creep back over a bar it was cut under; a ceiling
    /// does not, and it does not depend on a same-runner baseline existing.
    #[serde(default)]
    pub(crate) ceilings: BTreeMap<String, f64>,
    /// Static limit a warm check on this row is expected to stop at (for
    /// example `typescript_workspace_discovery_truncated`). The analysis is
    /// `partial_with_limitations` by design, so a sample is admitted only
    /// when it is that partial outcome and a finding names this limit;
    /// a complete result or any other limit fails the row (#12052).
    #[serde(default)]
    pub(crate) expected_partial: Option<String>,
    /// Name of a `[[size_tier]]`; supplies the default peak-memory ceiling.
    #[serde(default)]
    pub(crate) size_tier: Option<String>,
    /// Dated note required when this entry's `speed.warm_check_peak_rss_mb`
    /// ceiling is looser than its tier's bar: current ceiling, ladder bar
    /// and the date it was set.
    #[serde(default)]
    pub(crate) memory_ratchet: Option<String>,
}

/// Languages a corpus entry may declare.
pub(crate) const CORPUS_LANGUAGES: [&str; 4] = ["rust", "python", "typescript", "perl"];

impl CorpusEntry {
    pub(crate) fn language(&self) -> &str {
        self.language.as_deref().unwrap_or("rust")
    }
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct MetricDef {
    pub(crate) id: String,
    pub(crate) board: String,
    pub(crate) title: String,
    pub(crate) unit: String,
    pub(crate) direction: String,
    pub(crate) target: f64,
    pub(crate) regression_pct: f64,
    pub(crate) regression_floor: f64,
    pub(crate) runner_dependent: bool,
    pub(crate) source: String,
    #[serde(default)]
    pub(crate) per_repo: bool,
    #[serde(default)]
    pub(crate) pending_reason: Option<String>,
    /// List a change in the sample details against the baseline for review
    /// without failing the gate (categorical evidence such as verdicts).
    #[serde(default)]
    pub(crate) review_on_change: bool,
    /// Allow `regression_pct` of the baseline plus `regression_floor`
    /// instead of the larger of the two (the first-run walk's own
    /// "1.5x plus 0.5 s" rule).
    #[serde(default)]
    pub(crate) regression_additive: bool,
    /// A lower-is-better pooled count of picks (for example refuted picks)
    /// may also rise by the number of picks the run admitted beyond the
    /// baseline's. A bigger judged set adds picks of every verdict, so an
    /// absolute count trips on growth that improves precision; the margin
    /// stays zero when the pick count is flat or falls, and the precision
    /// and share gates still judge the mix of the new picks.
    #[serde(default)]
    pub(crate) pick_growth_allowance: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Options {
    config: PathBuf,
    boards: Vec<String>,
    pub(crate) repos: Vec<String>,
    pub(crate) include_heavy: bool,
    pub(crate) corpus_dir: PathBuf,
    pub(crate) clone: bool,
    pub(crate) ripr_bin: Option<PathBuf>,
    ingest: Vec<PathBuf>,
    baseline: Option<PathBuf>,
    gate: bool,
    strict_completeness: bool,
    pub(crate) timeout_ms: u64,
    /// Measured warm-check runs per repository after the warm-up run.
    pub(crate) samples: usize,
}

/// One observation of a metric, optionally for one corpus repository.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Sample {
    pub(crate) metric: String,
    pub(crate) repo: Option<SampleRepo>,
    pub(crate) outcome: SampleOutcome,
    pub(crate) detail: String,
}

/// Identity attached to a repository sample. Pilot ranking pools one corpus
/// under one scoring rule; other instruments only name the repository.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SampleRepo {
    name: String,
    scoring_rule_id: Option<String>,
}

impl SampleRepo {
    fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            scoring_rule_id: None,
        }
    }
}

impl Sample {
    fn repo_name(&self) -> Option<&str> {
        self.repo.as_ref().map(|repo| repo.name.as_str())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SampleOutcome {
    /// The instrument produced a number.
    Value(f64),
    /// A committed verdict rate with its case identities and contributions.
    Corpus(population::Population),
    /// The instrument ran but the product did not reach a useful result
    /// (for example pilot exited nonzero). The elapsed number is kept for
    /// context but the sample can never meet its target.
    Incomplete(f64),
    /// The instrument itself could not run (missing corpus, spawn failure).
    NotMeasured,
    /// The instrument broke in a way that hides the product's behavior.
    Failed,
}

/// Whether this object is a dimensioned case contribution. Those records are
/// generated evidence and carry several tuple fields, so they use one JSON
/// line per case instead of one line per scalar; legacy undimensioned
/// contributions keep the established pretty layout byte for byte.
fn compact_population_contribution(value: &Value) -> bool {
    value.get("case_id").is_some()
        && value.get("definition_sha256").is_some()
        && value.get("numerator").is_some()
        && value.get("denominator").is_some()
        && value.get("origin").is_some()
        && value.get("truth").is_some()
        && value.get("outcome").is_some()
        && value.get("abstention_expected").is_some()
        && value.get("classification_cluster").is_some()
        && value.get("stop_reasons").is_some()
}

fn write_scoreboard_json(value: &Value, indent: usize, out: &mut String) -> Result<(), String> {
    let padding = "  ".repeat(indent);
    match value {
        Value::Array(values) if values.is_empty() => out.push_str("[]"),
        Value::Array(values) => {
            out.push('[');
            for (index, item) in values.iter().enumerate() {
                out.push('\n');
                out.push_str(&padding);
                out.push_str("  ");
                write_scoreboard_json(item, indent + 1, out)?;
                if index + 1 != values.len() {
                    out.push(',');
                }
            }
            out.push('\n');
            out.push_str(&padding);
            out.push(']');
        }
        Value::Object(map) if map.is_empty() => out.push_str("{}"),
        Value::Object(map) => {
            if compact_population_contribution(value) {
                out.push_str(
                    &serde_json::to_string(value)
                        .map_err(|err| format!("serialize case population contribution: {err}"))?,
                );
                return Ok(());
            }
            out.push('{');
            let len = map.len();
            for (index, (key, item)) in map.iter().enumerate() {
                out.push('\n');
                out.push_str(&padding);
                out.push_str("  ");
                out.push_str(
                    &serde_json::to_string(key)
                        .map_err(|err| format!("serialize object key: {err}"))?,
                );
                out.push_str(": ");
                write_scoreboard_json(item, indent + 1, out)?;
                if index + 1 != len {
                    out.push(',');
                }
            }
            out.push('\n');
            out.push_str(&padding);
            out.push('}');
        }
        scalar => out.push_str(
            &serde_json::to_string(scalar)
                .map_err(|err| format!("serialize scalar scoreboard value: {err}"))?,
        ),
    }
    Ok(())
}

/// Pretty report JSON, except dimensioned generated population contributions
/// are one object per line. This keeps corpus evidence reviewable without
/// multiplying every added metadata field by hundreds or thousands of rows.
fn scoreboard_json_text(value: &Value) -> Result<String, String> {
    let mut out = String::new();
    write_scoreboard_json(value, 0, &mut out)?;
    Ok(out)
}

pub(crate) fn dx_scoreboard(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let options = parse_options(args)?;
    let config = load_config(&options.config)?;
    let mut samples = Vec::new();
    let mut muse_runs = std::collections::BTreeSet::new();
    for path in &options.ingest {
        samples.extend(load_ingest(path, &config, &mut muse_runs)?);
    }
    samples.extend(file_samples(&config, &options.boards)?);
    let mut context = measure::measure(&config, &options, &mut samples)?;
    record_ingested_identity(&mut context, &options.ingest);
    let baseline = match &options.baseline {
        Some(path) => Some(check_baseline(read_json(path)?).map_err(|err| {
            format!(
                "{}: {err}; pass a dx-scoreboard.json report as --baseline",
                path.display()
            )
        })?),
        None => None,
    };
    let report = build_report_with_options(
        &config,
        &options.boards,
        &samples,
        &context,
        baseline.as_ref(),
        options.gate,
        options.strict_completeness,
    );
    let json_text = scoreboard_json_text(&report)?;
    crate::write_report("dx-scoreboard.json", &format!("{json_text}\n"))?;
    let markdown = render_markdown(&report);
    crate::write_report("dx-scoreboard.md", &markdown)?;
    println!("Wrote target/ripr/reports/dx-scoreboard.json");
    println!("Wrote target/ripr/reports/dx-scoreboard.md");
    let counts = &report["gate"]["counts"];
    println!(
        "Rollup: {} meet target, {} below target, {} not measured, {} failed, {} not compared. Gate: {}.",
        counts["meets_target"],
        counts["below_target"],
        counts["not_measured"],
        counts["failed"],
        counts["uncompared"],
        report["gate"]["status"].as_str().unwrap_or("not_run"),
    );
    publish_to_actions(&json_text, &markdown);
    if (options.gate || options.strict_completeness)
        && report["gate"]["status"].as_str() == Some("fail")
    {
        return Err(gate_failure_message(&report));
    }
    Ok(())
}

/// On GitHub Actions the report also goes to the run summary and, in a
/// collapsed group, to the job log. Artifacts are not reachable from every
/// reader, and a hosted-runner baseline is rebuilt from this JSON.
fn publish_to_actions(json_text: &str, markdown: &str) {
    let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY") else {
        return;
    };
    // A summary write failure must not replace the gate decision; the
    // reports are already on disk and uploaded.
    if let Err(err) = append_step_summary(Path::new(&summary), markdown) {
        eprintln!("dx-scoreboard: step summary not written: {err}");
    }
    // Report details carry child stderr; stop-commands keeps any `##[...]`
    // text in it from being read as a workflow command.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let token = format!("dx-scoreboard-{}-{nanos}", std::process::id());
    println!("::group::dx-scoreboard.json");
    println!("::stop-commands::{token}");
    println!("{json_text}");
    println!("::{token}::");
    println!("::endgroup::");
}

pub(crate) fn append_step_summary(path: &Path, markdown: &str) -> Result<(), String> {
    use std::io::Write as _;
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|err| format!("open step summary {}: {err}", path.display()))?;
    file.write_all(markdown.as_bytes())
        .map_err(|err| format!("write step summary {}: {err}", path.display()))
}

pub(crate) fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        config: PathBuf::from(DEFAULT_CONFIG),
        boards: BOARDS.iter().map(|board| (*board).to_string()).collect(),
        repos: Vec::new(),
        include_heavy: false,
        corpus_dir: PathBuf::from(DEFAULT_CORPUS_DIR),
        clone: false,
        ripr_bin: None,
        ingest: Vec::new(),
        baseline: None,
        gate: false,
        strict_completeness: false,
        timeout_ms: DEFAULT_TIMEOUT_MS,
        samples: DEFAULT_WARM_SAMPLES,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let mut value = |flag: &str| {
            iter.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value\n{USAGE}"))
        };
        match arg.as_str() {
            "--config" => options.config = PathBuf::from(value("--config")?),
            "--boards" => {
                let list = value("--boards")?;
                let mut boards = Vec::new();
                for board in list.split(',').map(str::trim).filter(|b| !b.is_empty()) {
                    if !BOARDS.contains(&board) {
                        return Err(format!(
                            "unknown board `{board}`; expected one of {}",
                            BOARDS.join(", ")
                        ));
                    }
                    boards.push(board.to_string());
                }
                if boards.is_empty() {
                    return Err("--boards needs at least one board".to_string());
                }
                options.boards = boards;
            }
            "--repo" => options.repos.push(value("--repo")?),
            "--include-heavy" => options.include_heavy = true,
            "--corpus-dir" => options.corpus_dir = PathBuf::from(value("--corpus-dir")?),
            "--clone" => options.clone = true,
            "--ripr-bin" => options.ripr_bin = Some(PathBuf::from(value("--ripr-bin")?)),
            "--ingest" => options.ingest.push(PathBuf::from(value("--ingest")?)),
            "--baseline" => options.baseline = Some(PathBuf::from(value("--baseline")?)),
            "--gate" => options.gate = true,
            "--strict-completeness" => options.strict_completeness = true,
            "--timeout-ms" => {
                let raw = value("--timeout-ms")?;
                options.timeout_ms =
                    raw.parse::<u64>()
                        .ok()
                        .filter(|ms| *ms > 0)
                        .ok_or_else(|| {
                            format!("--timeout-ms must be a positive integer, got `{raw}`")
                        })?;
            }
            "--samples" => {
                let raw = value("--samples")?;
                options.samples = raw
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=MAX_WARM_SAMPLES).contains(n))
                    .ok_or_else(|| {
                        format!(
                            "--samples must be an integer from 1 to {MAX_WARM_SAMPLES}, got `{raw}`"
                        )
                    })?;
            }
            other => return Err(format!("unknown dx-scoreboard argument: {other}\n{USAGE}")),
        }
    }
    Ok(options)
}

pub(crate) fn load_config(path: &Path) -> Result<Config, String> {
    let text = fs::read_to_string(path)
        .map_err(|err| format!("read dx scoreboard config {}: {err}", path.display()))?;
    let mut config = parse_config(&text).map_err(|err| format!("{}: {err}", path.display()))?;
    if let Some(manifest) = config.corpus_manifest.clone() {
        let value = read_json(Path::new(&manifest))?;
        let (version, corpus) =
            corpus_from_manifest(&value).map_err(|err| format!("{manifest}: {err}"))?;
        validate_corpus(&corpus).map_err(|err| format!("{manifest}: {err}"))?;
        config.corpus_version = Some(version);
        config.corpus = corpus;
    }
    Ok(config)
}

/// Read the shared Rust corpus manifest (`ripr_rust_corpus_manifest`).
pub(crate) fn corpus_from_manifest(value: &Value) -> Result<(String, Vec<CorpusEntry>), String> {
    if value["kind"].as_str() != Some("ripr_rust_corpus_manifest") {
        return Err("kind must be `ripr_rust_corpus_manifest`".to_string());
    }
    let version = value["corpus_version"]
        .as_str()
        .ok_or("manifest needs a corpus_version")?
        .to_string();
    let mut corpus = Vec::new();
    for repo in value["repos"]
        .as_array()
        .ok_or("manifest needs a repos array")?
    {
        let field = |key: &str| {
            repo[key]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("manifest repo is missing `{key}`"))
        };
        corpus.push(CorpusEntry {
            id: field("id")?,
            url: field("url")?,
            sha: field("sha")?,
            base_sha: repo["base_sha"].as_str().map(str::to_string),
            note: repo["why"].as_str().unwrap_or_default().to_string(),
            heavy: repo["tier"].as_str() != Some("fast"),
            // The shared manifest carries no ceilings; they are set per
            // entry in the inline list only.
            ceilings: BTreeMap::new(),
            expected_partial: None,
            size_tier: None,
            memory_ratchet: None,
            // A present non-string value is an error, not an absent field:
            // reading it as absent would file the entry under `rust`.
            language: match &repo["language"] {
                Value::Null => None,
                Value::String(language) => Some(language.clone()),
                other => {
                    return Err(format!(
                        "manifest repo `language` must be a string, got {other}"
                    ));
                }
            },
        });
    }
    Ok((version, corpus))
}

/// Unique ids and full commit pins, for inline entries and manifest entries
/// alike: a branch name or short sha would let a moving upstream change the
/// measurement.
pub(crate) fn validate_corpus(corpus: &[CorpusEntry]) -> Result<(), String> {
    let mut seen = BTreeMap::new();
    let full_sha = |sha: &str| sha.len() == 40 && sha.chars().all(|c| c.is_ascii_hexdigit());
    for entry in corpus {
        if seen.insert(entry.id.as_str(), ()).is_some() {
            return Err(format!("duplicate corpus id `{}`", entry.id));
        }
        if !CORPUS_LANGUAGES.contains(&entry.language()) {
            return Err(format!(
                "corpus `{}` names unknown language `{}`; expected one of {}",
                entry.id,
                entry.language(),
                CORPUS_LANGUAGES.join(", ")
            ));
        }
        if entry.expected_partial.as_deref().is_some_and(|limit| {
            limit.is_empty()
                || !limit
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        }) {
            return Err(format!(
                "corpus `{}` expected_partial must name a static limit or typed limitation kind in snake_case",
                entry.id
            ));
        }
        if let Some(limit) = entry.expected_partial.as_deref()
            && measure::typed_cause_of_static_limit(limit).is_none()
        {
            return Err(format!(
                "corpus `{}` expected_partial `{limit}` has no known typed cause",
                entry.id
            ));
        }
        if !full_sha(&entry.sha)
            || entry
                .base_sha
                .as_deref()
                .is_some_and(|base| !full_sha(base))
        {
            return Err(format!(
                "corpus `{}` must pin a full 40-character commit sha",
                entry.id
            ));
        }
    }
    Ok(())
}

pub(crate) fn parse_config(text: &str) -> Result<Config, String> {
    let mut config: Config =
        toml::from_str(text).map_err(|err| format!("parse dx scoreboard config: {err}"))?;
    if config.schema_version != CONFIG_SCHEMA_VERSION {
        return Err(format!(
            "schema_version must be `{CONFIG_SCHEMA_VERSION}`, got `{}`",
            config.schema_version
        ));
    }
    validate_corpus(&config.corpus)?;
    let mut seen = BTreeMap::new();
    for metric in &config.metric {
        if seen.insert(format!("metric:{}", metric.id), ()).is_some() {
            return Err(format!("duplicate metric id `{}`", metric.id));
        }
        if !BOARDS.contains(&metric.board.as_str()) {
            return Err(format!(
                "metric `{}` names unknown board `{}`",
                metric.id, metric.board
            ));
        }
        if !metric.id.starts_with(&format!("{}.", metric.board)) {
            return Err(format!(
                "metric `{}` must be prefixed with its board `{}.`",
                metric.id, metric.board
            ));
        }
        if metric.direction != "lower_is_better" && metric.direction != "higher_is_better" {
            return Err(format!(
                "metric `{}` direction must be lower_is_better or higher_is_better",
                metric.id
            ));
        }
        if metric.pick_growth_allowance
            && (metric.direction != "lower_is_better" || !metric.source.starts_with("ingest:"))
        {
            return Err(format!(
                "metric `{}` pick_growth_allowance needs a lower_is_better ingested metric",
                metric.id
            ));
        }
        if metric.regression_pct < 0.0 || metric.regression_floor < 0.0 {
            return Err(format!(
                "metric `{}` regression margins must be >= 0",
                metric.id
            ));
        }
        let source_ok = metric.source == "measured"
            || metric.source == "pending"
            || metric.source.starts_with("ingest:")
            || metric.source.starts_with("file:")
            || metric.source.starts_with("verdict-corpus:");
        if !source_ok {
            return Err(format!(
                "metric `{}` has unknown source `{}`",
                metric.id, metric.source
            ));
        }
        if metric.source == "pending" && metric.pending_reason.is_none() {
            return Err(format!(
                "pending metric `{}` must say why in pending_reason",
                metric.id
            ));
        }
    }
    apply_size_tiers(&mut config)?;
    validate_ceilings(&config)?;
    Ok(config)
}

/// Resolve each entry's `size_tier` into its peak-memory ceiling. An entry
/// with no explicit ceiling takes the tier bar. An explicit ceiling tighter
/// than or equal to the bar stands. A looser one is a ratchet toward the
/// bar and must say so, with a date, in `memory_ratchet`; a ratchet note on
/// an entry that meets its bar is stale and refused.
fn apply_size_tiers(config: &mut Config) -> Result<(), String> {
    let mut tiers = BTreeMap::new();
    for tier in &config.size_tier {
        if tiers.insert(tier.id.clone(), tier.clone()).is_some() {
            return Err(format!("duplicate size_tier `{}`", tier.id));
        }
        if tier.description.trim().is_empty() {
            return Err(format!("size_tier `{}` needs a description", tier.id));
        }
        if !tier.peak_rss_mb.is_finite() || tier.peak_rss_mb <= 0.0 {
            return Err(format!(
                "size_tier `{}` peak_rss_mb must be a positive number",
                tier.id
            ));
        }
        if !["ladder", "ladder_hard_cap"].contains(&tier.bar_source.as_str()) {
            return Err(format!(
                "size_tier `{}` bar_source must be `ladder` or `ladder_hard_cap`",
                tier.id
            ));
        }
    }
    for entry in &mut config.corpus {
        let Some(tier_id) = entry.size_tier.clone() else {
            if entry.memory_ratchet.is_some() {
                return Err(format!(
                    "corpus `{}` sets memory_ratchet without a size_tier",
                    entry.id
                ));
            }
            continue;
        };
        let Some(tier) = tiers.get(&tier_id) else {
            return Err(format!(
                "corpus `{}` names unknown size_tier `{tier_id}`",
                entry.id
            ));
        };
        match entry.ceilings.get(TIER_RSS_METRIC).copied() {
            None => {
                if entry.memory_ratchet.is_some() {
                    return Err(format!(
                        "corpus `{}` has a memory_ratchet note but no explicit `{TIER_RSS_METRIC}` ceiling",
                        entry.id
                    ));
                }
                entry
                    .ceilings
                    .insert(TIER_RSS_METRIC.to_string(), tier.peak_rss_mb);
            }
            Some(ceiling) if ceiling > tier.peak_rss_mb => {
                let note = entry.memory_ratchet.as_deref().unwrap_or_default();
                let dated = note
                    .split(|c: char| !(c.is_ascii_digit() || c == '-'))
                    .any(|word| {
                        word.len() == 10 && word.as_bytes()[4] == b'-' && word.as_bytes()[7] == b'-'
                    });
                if !dated || !note.contains(&format!("{ceiling}")) {
                    return Err(format!(
                        "corpus `{}` ceiling {ceiling} MB exceeds size_tier `{tier_id}` bar {} MB; memory_ratchet must state the current ceiling and a YYYY-MM-DD date",
                        entry.id, tier.peak_rss_mb
                    ));
                }
            }
            Some(_) => {
                if entry.memory_ratchet.is_some() {
                    return Err(format!(
                        "corpus `{}` meets its size_tier `{tier_id}` bar, so its memory_ratchet note is stale",
                        entry.id
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Each corpus ceiling must name a measured per-repository metric where
/// lower is better, with a positive bound, so a typo cannot leave a row
/// silently unguarded.
fn validate_ceilings(config: &Config) -> Result<(), String> {
    for entry in &config.corpus {
        for (metric_id, ceiling) in &entry.ceilings {
            let Some(metric) = config.metric.iter().find(|metric| &metric.id == metric_id) else {
                return Err(format!(
                    "corpus `{}` sets a ceiling on unknown metric `{metric_id}`",
                    entry.id
                ));
            };
            if !metric.per_repo
                || metric.direction != "lower_is_better"
                || metric.source != "measured"
            {
                return Err(format!(
                    "corpus `{}` ceiling on `{metric_id}` needs a measured per-repo lower_is_better metric",
                    entry.id
                ));
            }
            if !ceiling.is_finite() || *ceiling <= 0.0 {
                return Err(format!(
                    "corpus `{}` ceiling on `{metric_id}` must be a positive number",
                    entry.id
                ));
            }
        }
    }
    Ok(())
}

/// The ceilinged samples this run breached: a value above its row's
/// ceiling, a sample of a ceilinged row that produced no value, or a row this
/// run selected that has no sample of its ceilinged metric at all. A row is
/// selected when the run recorded it in its corpus or holds any sample of
/// it. Rows this run did not select (a heavy row without `--include-heavy`)
/// are not breaches; their absence is visible in the per-repo view.
fn ceiling_breaches(
    config: &Config,
    boards: &[String],
    samples: &[Sample],
    context: &RunContext,
) -> Vec<Value> {
    let mut breaches = Vec::new();
    for entry in &config.corpus {
        let of_row = |sample: &&Sample| sample.repo_name() == Some(entry.id.as_str());
        let selected = context
            .corpus
            .iter()
            .any(|row| row["id"].as_str() == Some(entry.id.as_str()))
            || samples.iter().any(|sample| of_row(&sample));
        for (metric_id, ceiling) in &entry.ceilings {
            let in_run = config
                .metric
                .iter()
                .any(|metric| &metric.id == metric_id && boards.contains(&metric.board));
            if !in_run {
                continue;
            }
            let mut sampled = false;
            for sample in samples
                .iter()
                .filter(|sample| &sample.metric == metric_id)
                .filter(of_row)
            {
                sampled = true;
                let reason = match &sample.outcome {
                    SampleOutcome::Value(value) if value <= ceiling => continue,
                    SampleOutcome::Value(value) => format!("{value} exceeds ceiling {ceiling}"),
                    SampleOutcome::Incomplete(_) => {
                        format!("did not complete, so ceiling {ceiling} is not established")
                    }
                    _ => format!("produced no value, so ceiling {ceiling} is not established"),
                };
                breaches.push(json!({
                    "metric": metric_id,
                    "repo": entry.id,
                    "ceiling": ceiling,
                    "value": match sample.outcome {
                        SampleOutcome::Value(value) => json!(value),
                        _ => Value::Null,
                    },
                    "reason": reason,
                }));
            }
            // A selected row whose ceilinged metric has no sample is a
            // missing measurement, not a pass.
            if selected && !sampled {
                breaches.push(json!({
                    "metric": metric_id,
                    "repo": entry.id,
                    "ceiling": ceiling,
                    "value": Value::Null,
                    "reason": format!(
                        "was selected but produced no sample, so ceiling {ceiling} is not established"
                    ),
                }));
            }
        }
    }
    breaches
}

/// Read a `ripr-dx-scoreboard-input-v1` file produced by another harness.
/// Every metric id must exist and declare `ingest:<source>` for the file's
/// `source`, so a harness cannot overwrite a number this command measures.
pub(crate) fn load_ingest(
    path: &Path,
    config: &Config,
    muse_runs: &mut std::collections::BTreeSet<String>,
) -> Result<Vec<Sample>, String> {
    let text = fs::read_to_string(path).map_err(|err| format!("read {}: {err}", path.display()))?;
    let value = parse_ingest_text(&text).map_err(|err| format!("{}: {err}", path.display()))?;
    let mut samples =
        parse_ingest(&value, config).map_err(|err| format!("{}: {err}", path.display()))?;
    muse_plugin::register_run(&value, muse_runs)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    if value["schema_version"].as_str() == Some(muse_plugin::SCHEMA_VERSION)
        && let Some(first) = samples.first_mut()
    {
        use sha2::{Digest, Sha256};
        first.detail.push_str(&format!(
            "; input_receipt={} sha256={:x}",
            path.display(),
            Sha256::digest(text.as_bytes())
        ));
    }
    Ok(samples)
}

/// Accept one JSON document, or JSON Lines whose every row is
/// `first_run_row.v1`; rows are wrapped as `{schema_version, rows}`.
pub(crate) fn parse_ingest_text(text: &str) -> Result<Value, String> {
    let is_row = |value: &Value| value["schema"].as_str() == Some(FIRST_RUN_ROW_SCHEMA_VERSION);
    if let Ok(value) = serde_json::from_str::<Value>(text)
        && !is_row(&value)
    {
        if value["schema_version"].as_str() == Some(muse_plugin::SCHEMA_VERSION) {
            muse_plugin::validate_text(text)?;
        }
        return Ok(value);
    }
    let mut rows = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let row: Value =
            serde_json::from_str(line).map_err(|err| format!("parse line {}: {err}", index + 1))?;
        if !is_row(&row) {
            return Err(format!(
                "line {} is not a `{FIRST_RUN_ROW_SCHEMA_VERSION}` row",
                index + 1
            ));
        }
        rows.push(row);
    }
    if rows.is_empty() {
        return Err("ingest file is empty".to_string());
    }
    Ok(json!({"schema_version": FIRST_RUN_ROW_SCHEMA_VERSION, "rows": rows}))
}

/// The ripr build and install route a first-run ingest file names. A run that
/// only ingests (the nightly `first-run-install` lane) measures no binary of
/// its own, so without this the report records an empty identity and a
/// committed baseline cannot say which ripr it describes. The route is a label
/// derived from the walk's install step, not the receipt's `binary`, which for
/// the archive route is a path inside one run's output directory. A failed
/// install reports its version as `unavailable`, which names no ripr.
pub(crate) fn ingested_identity(value: &Value) -> Option<(String, String)> {
    let version_of = |v: &Value| {
        v.as_str()
            .filter(|t| !t.is_empty() && *t != "unavailable")
            .map(str::to_string)
    };
    let route_of = |steps: &mut dyn Iterator<Item = Option<&str>>| {
        let mut found = None;
        for step in steps.flatten() {
            match step {
                "install_published" => return Some("cargo install ripr --locked"),
                "install_archive" => found = Some("prebuilt release archive"),
                _ => {}
            }
        }
        found
    };
    let (version, route) = match value["schema_version"].as_str() {
        Some(FIRST_RUN_SCHEMA_VERSION) => (
            version_of(&value["ripr"])?,
            route_of(
                &mut value["setup"]
                    .as_array()?
                    .iter()
                    .map(|s| s["step"].as_str()),
            )?,
        ),
        Some(FIRST_RUN_ROW_SCHEMA_VERSION) => {
            let rows = value["rows"].as_array()?;
            (
                rows.iter().find_map(|row| version_of(&row["ripr"]))?,
                route_of(&mut rows.iter().map(|row| row["step"].as_str()))?,
            )
        }
        _ => return None,
    };
    Some((version, route.to_string()))
}

/// Fill an empty analyzer version and binary from the first ingest file that
/// names them. A measured identity is never replaced.
fn record_ingested_identity(context: &mut RunContext, ingest: &[PathBuf]) {
    if !context.analyzer_version.is_empty() || !context.binary.is_empty() {
        return;
    }
    let found = ingest.iter().find_map(|path| {
        let text = fs::read_to_string(path).ok()?;
        ingested_identity(&parse_ingest_text(&text).ok()?)
    });
    if let Some((version, binary)) = found {
        context.analyzer_version = version;
        context.binary = binary;
    }
}

pub(crate) fn parse_ingest(value: &Value, config: &Config) -> Result<Vec<Sample>, String> {
    if value["schema_version"].as_str() == Some(muse_plugin::SCHEMA_VERSION) {
        let converted = muse_plugin::to_input(value)?;
        let samples = parse_ingest(&converted, config)?;
        return muse_plugin::complete_projection(value, config, samples);
    }
    if value["schema_version"].as_str() == Some(FIRST_RUN_SCHEMA_VERSION) {
        let converted = first_run_to_input(value)?;
        return parse_ingest(&converted, config);
    }
    if value["schema_version"].as_str() == Some(MUTATION_SPOT_CHECK_SCHEMA_VERSION) {
        let converted = mutation_spot_check_to_input(value)?;
        let converted = project_declared_optional_rows(converted, config);
        return parse_ingest(&converted, config);
    }
    if value["schema_version"].as_str() == Some(MUTATION_SPOT_CHECK_V1_SCHEMA_VERSION) {
        return Err(format!(
            "{MUTATION_SPOT_CHECK_V1_SCHEMA_VERSION} receipts scored operator-text pairings, which {MUTATION_SPOT_CHECK_SCHEMA_VERSION} replaced with canonical seam_id and span-containment joins; re-run `cargo xtask mutation-spot-check` to produce a comparable receipt"
        ));
    }
    if value["schema_version"].as_str() == Some(FIRST_RUN_ROW_SCHEMA_VERSION) {
        let converted = first_run_rows_to_input(value)?;
        return parse_ingest(&converted, config);
    }
    if value["schema_version"].as_str() == Some(RUST_CORPUS_SMOKE_SCHEMA_VERSION) {
        let converted = rust_corpus_smoke_to_input(value)?;
        return parse_ingest(&converted, config);
    }
    if value["schema_version"].as_str() == Some(PILOT_RANKING_SCHEMA_VERSION) {
        let converted = pilot_ranking_to_input(value)?;
        return parse_ingest(&converted, config);
    }
    if value["schema_version"].as_str() == Some(super::REPORT_SCHEMA_VERSION) {
        let converted = super::repair_funnel_to_input(value)?;
        return parse_ingest(&converted, config);
    }
    if value["schema_version"].as_str() != Some(INPUT_SCHEMA_VERSION) {
        return Err(format!(
            "schema_version must be one of `{INPUT_SCHEMA_VERSION}`, `{FIRST_RUN_SCHEMA_VERSION}`, `{MUTATION_SPOT_CHECK_SCHEMA_VERSION}`, `{RUST_CORPUS_SMOKE_SCHEMA_VERSION}`, `{PILOT_RANKING_SCHEMA_VERSION}`, `{}`, `{}`, or `{FIRST_RUN_ROW_SCHEMA_VERSION}` JSON Lines",
            muse_plugin::SCHEMA_VERSION,
            super::REPORT_SCHEMA_VERSION
        ));
    }
    let source = value["source"]
        .as_str()
        .filter(|source| !source.is_empty())
        .ok_or("ingest file needs a non-empty `source`")?;
    let scoring_rule_id = if source == "pilot-ranking" {
        value["scoring_rule_id"].as_str()
    } else {
        None
    };
    let evidence_default = value["evidence"].as_str().unwrap_or_default();
    let rows = value["metrics"]
        .as_array()
        .ok_or("ingest file needs a `metrics` array")?;
    let mut samples = Vec::new();
    for row in rows {
        let id = row["id"]
            .as_str()
            .ok_or("ingest metric row needs an `id`")?;
        ingest_metric(id, source, config)?;
        let number = row["value"]
            .as_f64()
            .filter(|number| number.is_finite())
            .ok_or_else(|| format!("ingest metric `{id}` needs a finite numeric `value`"))?;
        // Every scoreboard metric is a duration, count or rate; a negative
        // one is a broken receipt and must not read as a fast pass.
        if number < 0.0 {
            return Err(format!(
                "ingest metric `{id}` has negative value {number}; fix the harness that wrote it"
            ));
        }
        let completed = match &row["completed"] {
            Value::Null => true,
            Value::Bool(done) => *done,
            _ => {
                return Err(format!(
                    "ingest metric `{id}` `completed` must be true or false"
                ));
            }
        };
        let detail = row["evidence"]
            .as_str()
            .unwrap_or(evidence_default)
            .to_string();
        samples.push(Sample {
            metric: id.to_string(),
            repo: row["repo"].as_str().map(|name| SampleRepo {
                name: name.to_owned(),
                scoring_rule_id: scoring_rule_id.map(str::to_owned),
            }),
            outcome: if completed {
                SampleOutcome::Value(number)
            } else {
                SampleOutcome::Incomplete(number)
            },
            detail: format!("ingested from {source}: {detail}"),
        });
    }
    Ok(samples)
}

/// Both numeric rows and explicit native missing observations use this owner.
fn ingest_metric<'a>(id: &str, source: &str, config: &'a Config) -> Result<&'a MetricDef, String> {
    let def = config
        .metric
        .iter()
        .find(|metric| metric.id == id)
        .ok_or_else(|| {
            format!(
                "ingest names unknown metric `{id}`; declare it in \
                 benchmarks/dx_scoreboard/scoreboards.toml or drop it from the receipt"
            )
        })?;
    if def.source != format!("ingest:{source}") {
        return Err(format!(
            "metric `{id}` is sourced from `{}`, not `ingest:{source}`",
            def.source
        ));
    }
    Ok(def)
}

/// Convert a `first_run.v1` receipt into scoreboard input rows:
///
/// - time to first useful result per case: the install step (when the walk
///   timed one) plus every step through the first `check` that exited 0.
///   A receipt without an install step leaves this metric not measured,
///   because install dominates the journey and must not silently drop out.
/// - friction events: every friction string in setup and cases.
/// - unknown verdicts: cases whose verdict is a `*_unknown` class.
pub(crate) fn first_run_to_input(value: &Value) -> Result<Value, String> {
    let setup = value["setup"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    // An empty array is the install-failed walk; a missing or non-array value
    // is a malformed receipt and must not pass as one.
    let cases = value["cases"]
        .as_array()
        .map(Vec::as_slice)
        .ok_or("first_run.v1 receipt needs a cases array")?;
    let install_steps: Vec<&Value> = setup
        .iter()
        .filter(|step| step["step"].as_str().is_some_and(is_source_install_step))
        .collect();
    let install_secs: Option<f64> = install_steps
        .iter()
        .filter_map(|step| step["secs"].as_f64())
        .reduce(|a, b| a + b);
    // A walk whose install failed writes no cases but keeps the timed install
    // step; that receipt still carries the install sample.
    if cases.is_empty() && install_steps.is_empty() {
        return Err("first_run.v1 receipt needs a non-empty cases array".to_string());
    }
    // A partial sum would let a slow install look fast, so one untimed
    // install step leaves the row incomplete.
    let install_timed = install_steps.iter().all(|step| step["secs"].is_number());
    let install_failed = install_steps
        .iter()
        .find(|step| step["exit"].as_i64().is_some_and(|code| code != 0));
    let ripr = value["ripr"].as_str().unwrap_or("unknown ripr");
    let friction_in = |steps: &[Value]| -> usize {
        steps
            .iter()
            .map(|step| step["friction"].as_array().map_or(0, Vec::len))
            .sum()
    };
    let mut friction = friction_in(setup);
    let mut unknown = 0_usize;
    let mut decisive = 0_usize;
    let mut read = 0_usize;
    let mut rows = Vec::new();
    for case in cases {
        let name = case["case"].as_str().unwrap_or("case");
        if let Some(reading) = case["verdict_reading"].as_str() {
            read += 1;
            decisive += usize::from(reading == FIRST_RUN_AGREEING_READING);
        }
        let steps = case["steps"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        friction += friction_in(steps);
        if case["verdict"]
            .as_str()
            .is_some_and(|v| v.ends_with("_unknown"))
        {
            unknown += 1;
        }
        let Some(install) = install_secs else {
            continue;
        };
        let mut elapsed = install;
        let mut reached = false;
        for step in steps {
            elapsed += step["secs"].as_f64().unwrap_or(0.0);
            if step["step"].as_str() == Some("check") && step["exit"].as_i64() == Some(0) {
                reached = true;
                break;
            }
        }
        rows.push(json!({
            "id": "first_run.time_to_first_useful_result_s",
            "repo": name,
            "value": elapsed,
            "completed": reached,
        }));
    }
    // An install step with no duration at all is an incomplete sample, not an
    // absent one, so a previously timed install cannot silently drop out.
    if !install_steps.is_empty() {
        rows.push(json!({
            "id": "first_run.install_seconds",
            "value": install_secs.unwrap_or(0.0),
            "completed": install_timed && install_secs.is_some() && install_failed.is_none(),
        }));
    }
    if cases.is_empty() {
        // Install-only walk: case-dependent metrics stay absent.
        return Ok(json!({
            "schema_version": INPUT_SCHEMA_VERSION,
            "source": "first-run",
            "evidence": format!("first_run.v1 receipt for {ripr}, install only (no cases ran)"),
            "metrics": rows,
        }));
    }
    rows.push(json!({"id": "first_run.friction_events", "value": friction}));
    rows.push(json!({"id": "first_run.unknown_verdicts", "value": unknown}));
    // A receipt from before `verdict_reading` (or one missing a case's
    // reading) leaves the metric unmeasured: a count over fewer readings than
    // cases would read as a false drop.
    if read == cases.len() {
        rows.push(json!({"id": "first_run.decisive_verdicts", "value": decisive}));
    }
    Ok(json!({
        "schema_version": INPUT_SCHEMA_VERSION,
        "source": "first-run",
        "evidence": format!(
            "first_run.v1 receipt for {ripr}, {} case(s){}",
            cases.len(),
            if install_secs.is_some() { "" } else { "; no install step timed" }
        ),
        "metrics": rows,
    }))
}

/// The released-archive route (`install_archive`) is its own sample. Its
/// seconds must not be added to, or gated against, the source-install baseline
/// (#5311): a download and a compile are different routes.
fn is_source_install_step(name: &str) -> bool {
    name.contains("install") && name != "install_archive"
}

/// Convert `first_run_row.v1` rows (keyed by case, step and metric) into
/// scoreboard rows. The walk's own gates map onto the scoreboard gate:
///
/// - failed steps: `exit` rows that are not 0, and steps with rows but no
///   `exit` row (a walk cut off mid-step);
/// - over-budget steps: step occurrences with a `secs` or `stdout_lines`
///   row over the row's `budget` (one occurrence breaching both budgets
///   counts once, with both rows kept as evidence; the evidence names the
///   `step-occurrences-v1` grain so a breached-row-grain baseline is not
///   compared against it);
/// - over-budget workflows: `workflow_lines` rows over the row's `budget`,
///   counted apart because file size says nothing about step speed;
/// - walk seconds per case (setup excluded), compared per case at 50% plus
///   0.5 s, the walk's 1.5x-plus-0.5 s rule applied to each case's total
///   rather than to every step;
/// - friction events: the sum of `friction_count`, gated on any rise;
/// - unknown verdicts: `verdict` rows of an `*_unknown` class. The verdict
///   list is the sample detail, so a change is listed for review and does not
///   fail the gate;
/// - install seconds: the timed install steps in `_setup`, gated against the
///   baseline so a slower compile or download is a regression on its own;
/// - time to first useful result per case: install plus every step through
///   the first `check` that exited 0, only when the walk timed an install.
///
/// Rows fail closed: a row without case, step and metric, or a numeric metric
/// whose value is not a number, rejects the whole file rather than counting
/// as zero. A whole case missing from a truncated file is not detectable here.
pub(crate) fn first_run_rows_to_input(value: &Value) -> Result<Value, String> {
    let rows = value["rows"]
        .as_array()
        .ok_or("first_run_row.v1 input needs rows")?;
    let ripr = rows
        .first()
        .and_then(|row| row["ripr"].as_str())
        .unwrap_or("unknown ripr");

    // Step occurrences in walk order, built from `secs` and `exit` rows only:
    // summary rows (a verdict, the workflow size) may come out of order. A
    // second `secs` or `exit` for the same case and step starts a new
    // occurrence, so a failed check followed by a passing one stays separate.
    struct Step {
        case: String,
        step: String,
        secs: Option<f64>,
        exit: Option<f64>,
    }
    let mut steps: Vec<Step> = Vec::new();
    let mut over = Vec::new();
    // Budgeted rows grouped by step occurrence, keyed by occurrence
    // ordinal for the case and step. Exported rows are
    // occurrence-sequential (`secs`, `exit`, `stdout_lines` per
    // occurrence), so the nth `secs` row starts occurrence n and a
    // `stdout_lines` row belongs to the latest occurrence started for
    // that step (its own ordinal when it precedes any `secs` row). A
    // missing `stdout_lines` row therefore cannot shift the next
    // occurrence's output onto an earlier occurrence that only breached
    // its time budget.
    struct BudgetOccurrence {
        case: String,
        step: String,
        occurrence: usize,
        breached: bool,
    }
    struct BudgetCounter {
        case: String,
        step: String,
        secs: usize,
        stdout: usize,
    }
    let mut over_occurrences: Vec<BudgetOccurrence> = Vec::new();
    let mut budget_counters: Vec<BudgetCounter> = Vec::new();
    let mut over_workflow = Vec::new();
    let mut friction = 0.0;
    let mut verdicts = Vec::new();
    let mut readings = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let line = index + 1;
        let text = |key: &str| {
            row[key]
                .as_str()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("row {line}: needs a non-empty `{key}`"))
        };
        let (case, step, metric) = (text("case")?, text("step")?, text("metric")?);
        let numeric = matches!(
            metric,
            "exit" | "secs" | "stdout_lines" | "friction_count" | "workflow_lines"
        );
        let number = row["value"].as_f64().filter(|v| v.is_finite());
        if numeric && number.is_none() {
            return Err(format!(
                "row {line} ({case}/{step} {metric}): value must be a number"
            ));
        }
        if !row["budget"].is_null() && !row["budget"].is_number() {
            return Err(format!(
                "row {line} ({case}/{step} {metric}): budget must be a number or null"
            ));
        }
        let value = number.unwrap_or(0.0);
        // A negative duration or count would shorten the journey it is
        // summed into and read as a pass.
        if numeric && metric != "exit" && value < 0.0 {
            return Err(format!(
                "row {line} ({case}/{step} {metric}): value {value} is negative; fix the harness that wrote it"
            ));
        }
        if metric == "secs" || metric == "exit" {
            // Pair with the earliest run of this step still missing this
            // metric, so rows for repeated runs may arrive in any order.
            let open = steps.iter().position(|s| {
                s.case == case
                    && s.step == step
                    && if metric == "secs" {
                        s.secs.is_none()
                    } else {
                        s.exit.is_none()
                    }
            });
            let index = open.unwrap_or_else(|| {
                steps.push(Step {
                    case: case.to_string(),
                    step: step.to_string(),
                    secs: None,
                    exit: None,
                });
                steps.len() - 1
            });
            if let Some(current) = steps.get_mut(index) {
                if metric == "secs" {
                    current.secs = Some(value);
                } else {
                    current.exit = Some(value);
                }
            }
        }
        match metric {
            "friction_count" => friction += value,
            "secs" | "exit" => {}
            "verdict" => {
                let class = row["value"].as_str().ok_or_else(|| {
                    format!("row {line} ({case}/{step} verdict): value must be a class name")
                })?;
                verdicts.push(format!("{case}={class}"));
            }
            "verdict_reading" => {
                let reading = row["value"].as_str().ok_or_else(|| {
                    format!("row {line} ({case}/{step} verdict_reading): value must be a reading")
                })?;
                readings.push(format!("{case}={reading}"));
            }
            _ => {}
        }
        if FIRST_RUN_BUDGETED.contains(&metric) {
            let breached = row["budget"].as_f64().is_some_and(|budget| value > budget);
            let counter_index = budget_counters
                .iter()
                .position(|counter| counter.case == case && counter.step == step)
                .unwrap_or_else(|| {
                    budget_counters.push(BudgetCounter {
                        case: case.to_string(),
                        step: step.to_string(),
                        secs: 0,
                        stdout: 0,
                    });
                    budget_counters.len() - 1
                });
            let occurrence = budget_counters.get_mut(counter_index).map_or(0, |counter| {
                if metric == "secs" {
                    let occurrence = counter.secs;
                    counter.secs += 1;
                    occurrence
                } else {
                    let occurrence = if counter.secs > 0 {
                        counter.secs - 1
                    } else {
                        counter.stdout
                    };
                    counter.stdout += 1;
                    occurrence
                }
            });
            let index = over_occurrences
                .iter()
                .position(|seen| {
                    seen.case == case && seen.step == step && seen.occurrence == occurrence
                })
                .unwrap_or_else(|| {
                    over_occurrences.push(BudgetOccurrence {
                        case: case.to_string(),
                        step: step.to_string(),
                        occurrence,
                        breached: false,
                    });
                    over_occurrences.len() - 1
                });
            if let Some(seen) = over_occurrences.get_mut(index) {
                seen.breached |= breached;
            }
            if breached && let Some(budget) = row["budget"].as_f64() {
                over.push(format!("{case}/{step} {metric} {value} > {budget}"));
            }
        }
        if metric == FIRST_RUN_WORKFLOW_LINES
            && let Some(budget) = row["budget"].as_f64()
            && value > budget
        {
            over_workflow.push(format!("{case}/{step} {metric} {value} > {budget}"));
        }
    }
    let cases: Vec<String> =
        steps
            .iter()
            .filter(|s| s.case != "_setup")
            .fold(Vec::new(), |mut cases, s| {
                if !cases.contains(&s.case) {
                    cases.push(s.case.clone());
                }
                cases
            });
    let failed: Vec<String> = steps
        .iter()
        .filter_map(|s| match s.exit {
            Some(code) => (code != 0.0).then(|| format!("{}/{} exit {code}", s.case, s.step)),
            None => Some(format!("{}/{} no exit recorded", s.case, s.step)),
        })
        .collect();
    let install: Option<f64> = steps
        .iter()
        .filter(|s| s.case == "_setup" && is_source_install_step(&s.step))
        .map(|s| s.secs.unwrap_or(0.0))
        .reduce(|a, b| a + b);
    let install_timed = steps
        .iter()
        .filter(|s| s.case == "_setup" && is_source_install_step(&s.step))
        .all(|s| s.secs.is_some());
    let install_ok = steps
        .iter()
        .filter(|s| s.case == "_setup" && is_source_install_step(&s.step))
        .all(|s| s.exit == Some(0.0));
    // A walk whose install failed writes no case rows; its install timing and
    // failed step are still worth ingesting.
    if cases.is_empty() && install.is_none() {
        return Err("first_run_row.v1 input has no case rows outside _setup".to_string());
    }
    let list = |items: &[String]| {
        if items.is_empty() {
            "none".to_string()
        } else {
            items.join(", ")
        }
    };
    let unknown = verdicts.iter().filter(|v| v.ends_with("_unknown")).count();
    let mut out = vec![
        json!({"id": "first_run.failed_steps", "value": failed.len(), "evidence": list(&failed)}),
        json!({"id": "first_run.over_budget_steps", "value": over_occurrences.iter().filter(|occurrence| occurrence.breached).count(), "evidence": format!("{FIRST_RUN_OVER_BUDGET_GRAIN}: {}", list(&over))}),
        json!({"id": "first_run.over_budget_workflows", "value": over_workflow.len(), "evidence": list(&over_workflow)}),
    ];
    // An install-only walk ran no cases, so a zero here would read as "no
    // friction, no unknown verdicts" rather than "not measured".
    if !cases.is_empty() {
        out.push(json!({"id": "first_run.friction_events", "value": friction}));
        out.push(json!({"id": "first_run.unknown_verdicts", "value": unknown, "evidence": format!("verdicts: {}", list(&verdicts))}));
        // Rows from a walk that predates `verdict_reading` carry none, so the
        // count is left unmeasured rather than read as zero decisive verdicts;
        // a cut-off file with fewer readings than cases is an incomplete
        // sample, not a lower count.
        if !readings.is_empty() {
            let decisive = readings
                .iter()
                .filter(|reading| reading.ends_with(&format!("={FIRST_RUN_AGREEING_READING}")))
                .count();
            let mut row = json!({"id": "first_run.decisive_verdicts", "value": decisive, "evidence": format!("readings: {}", list(&readings))});
            if readings.len() < cases.len() {
                row["completed"] = json!(false);
            }
            out.push(row);
        }
    }
    if let Some(install) = install {
        // The install alone, so a slower compile is visible even when the
        // walk after it stays fast.
        out.push(json!({
            "id": "first_run.install_seconds",
            "value": install,
            "completed": install_timed && install_ok,
        }));
    }
    for case in &cases {
        let mine: Vec<&Step> = steps.iter().filter(|s| &s.case == case).collect();
        // A step without a `secs` row has no duration; summing it as zero
        // would make the walk look faster, so the sample stays incomplete.
        let untimed: Vec<&str> = mine
            .iter()
            .filter(|s| s.secs.is_none())
            .map(|s| s.step.as_str())
            .collect();
        let walk: f64 = mine.iter().filter_map(|s| s.secs).sum();
        let mut row = json!({"id": "first_run.walk_secs", "repo": case, "value": walk});
        if !untimed.is_empty() {
            row["completed"] = json!(false);
            row["evidence"] = json!(format!("no secs row for: {}", untimed.join(", ")));
        }
        out.push(row);
        if let Some(install) = install {
            let mut elapsed = install;
            let mut reached = false;
            let mut timed = install_timed;
            for step in &mine {
                timed &= step.secs.is_some();
                elapsed += step.secs.unwrap_or(0.0);
                if step.step == "check" && step.exit == Some(0.0) {
                    reached = true;
                    break;
                }
            }
            out.push(json!({
                "id": "first_run.time_to_first_useful_result_s",
                "repo": case,
                "value": elapsed,
                "completed": reached && timed,
            }));
        }
    }
    Ok(json!({
        "schema_version": INPUT_SCHEMA_VERSION,
        "source": "first-run",
        "evidence": format!(
            "first_run_row.v1 rows for {ripr}, {} case(s){}",
            cases.len(),
            if install.is_some() { "" } else { "; no install step timed" }
        ),
        "metrics": out,
    }))
}

/// Convert a `ripr-rust-corpus-smoke-v1` receipt (`cargo xtask rust-corpus
/// smoke`) into per-repository scoreboard rows:
///
/// - `corpus.not_analyzed`: 0 when the diff-scoped check reached `analyzed`,
///   1 when it failed closed, timed out or broke. A repository that flips from
///   0 to 1 against the baseline is a per-repository regression.
/// - `corpus.check_ms`: wall time of an analyzed run. A run that did not
///   analyze has no comparable time, so its sample is incomplete.
///
/// A repository the smoke could not run (`not_fetched`, `spawn_failed`) is an
/// instrument gap, not a verdict: every row for it is incomplete, which the
/// gate treats as lost completion against a baseline that analyzed it.
pub(crate) fn rust_corpus_smoke_to_input(value: &Value) -> Result<Value, String> {
    let repos = value["repos"]
        .as_array()
        .filter(|repos| !repos.is_empty())
        .ok_or("rust-corpus smoke receipt needs a non-empty repos array")?;
    let corpus_version = value["corpus_version"].as_str().unwrap_or("unknown");
    let tier = value["tier"].as_str().unwrap_or("unknown");
    let mut rows = Vec::new();
    for (index, repo) in repos.iter().enumerate() {
        let id = repo["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| format!("rust-corpus smoke repo {} needs an id", index + 1))?;
        let status = repo["status"]
            .as_str()
            .ok_or_else(|| format!("rust-corpus smoke repo `{id}` needs a status"))?;
        let duration = repo["duration_ms"]
            .as_f64()
            .filter(|ms| ms.is_finite() && *ms >= 0.0);
        if status == "analyzed" && duration.is_none() {
            return Err(format!(
                "rust-corpus smoke repo `{id}` is analyzed but has no valid duration_ms; rerun `cargo xtask rust-corpus smoke`"
            ));
        }
        let ms = duration.unwrap_or(0.0);
        let row = |metric: &str, number: f64, completed: bool, evidence: String| {
            json!({
                "id": metric,
                "repo": id,
                "value": number,
                "completed": completed,
                "evidence": evidence,
            })
        };
        if matches!(status, "not_fetched" | "spawn_failed") {
            let reason = repo["reason"].as_str().unwrap_or(status);
            let evidence = format!("{status}: {reason}");
            rows.push(row("corpus.not_analyzed", 1.0, false, evidence.clone()));
            rows.push(row("corpus.check_ms", 0.0, false, evidence));
            continue;
        }
        let analyzed = status == "analyzed";
        rows.push(row(
            "corpus.not_analyzed",
            if analyzed { 0.0 } else { 1.0 },
            true,
            status.to_string(),
        ));
        // Only an analyzed run's time is comparable; a fail-closed run's time
        // stays in the evidence so it cannot regress (or mask) the aggregate.
        rows.push(row(
            "corpus.check_ms",
            if analyzed { ms } else { 0.0 },
            analyzed,
            if analyzed {
                format!("`ripr check --base <pinned base>` in {ms:.0} ms")
            } else {
                format!("{status} after {ms:.0} ms; no analyzed run to time")
            },
        ));
    }
    Ok(json!({
        "schema_version": INPUT_SCHEMA_VERSION,
        "source": "rust-corpus-smoke",
        "evidence": format!(
            "ripr-rust-corpus-smoke-v1 receipt, corpus {corpus_version}, tier {tier}, {} repositories",
            repos.len()
        ),
        "metrics": rows,
    }))
}

/// v1 spot-check rows measured operator-text pairings, a different population
/// from v2's canonical joins, so a baseline row compares only when every one
/// of its samples names the v2 receipt (each row's evidence does).
fn from_spot_check_v2(base_row: &Value) -> bool {
    base_row["samples"].as_array().is_some_and(|samples| {
        !samples.is_empty()
            && samples.iter().all(|sample| {
                sample["detail"]
                    .as_str()
                    .is_some_and(|detail| detail.contains(MUTATION_SPOT_CHECK_SCHEMA_VERSION))
            })
    })
}

/// A baseline row counts step occurrences only when every one of its
/// samples names that grain in its evidence. A row recorded before the
/// grain marker counted breached metric rows, so it names nothing.
fn from_step_occurrence_grain(base_row: &Value) -> bool {
    base_row["samples"].as_array().is_some_and(|samples| {
        !samples.is_empty()
            && samples.iter().all(|sample| {
                sample["detail"]
                    .as_str()
                    .is_some_and(|detail| detail.contains(FIRST_RUN_OVER_BUDGET_GRAIN))
            })
    })
}

/// Opens the population suffix on every spot-check row's evidence. Everything
/// before it is text this module writes, so the first occurrence is the
/// marker, and everything after it is one JSON array.
const POPULATION_MARKER: &str = " population=";

/// One repository of a spot-check population, as a structured value so
/// distinct argument vectors stay distinct: its name, checkout revision,
/// cargo-mutants version, the digest of the mutant set the rates were
/// computed over, and the cargo-mutants arguments (`null` when a supplied
/// `mutants.out` did not record them).
fn population_member(repo: &Value) -> Option<Value> {
    let name = repo["name"].as_str().filter(|name| !name.is_empty())?;
    let revision = repo["revision"]
        .as_str()
        .filter(|revision| !revision.is_empty())?;
    let mutant_set = repo["mutant_set_sha256"]
        .as_str()
        .filter(|digest| !digest.is_empty())?;
    let args = match &repo["cargo_mutants_args"] {
        Value::Null => Value::Null,
        Value::Array(args) if args.iter().all(Value::is_string) => Value::Array(args.clone()),
        _ => return None,
    };
    let version = match &repo["cargo_mutants_version"] {
        Value::Null => Value::Null,
        Value::String(version) if !version.is_empty() => json!(version),
        _ => return None,
    };
    // A shorter timeout turns slow caught mutants into timeouts, which are
    // unscoreable, so it moves the pooled rate like a selection change.
    let timeout = match &repo["mutant_timeout_secs"] {
        Value::Null => Value::Null,
        Value::Number(secs) if secs.as_u64().is_some_and(|secs| secs > 0) => json!(secs),
        _ => return None,
    };
    Some(json!({
        "name": name,
        "revision": revision,
        "cargo_mutants_version": version,
        "mutant_set_sha256": mutant_set,
        "cargo_mutants_args": args,
        "mutant_timeout_secs": timeout,
    }))
}

/// The population a spot-check row was measured over, decoded from the
/// evidence of each of its samples. `None` when a sample predates the suffix,
/// does not decode, or disagrees with another sample, so none of those can
/// pass as a known population.
fn has_unknown_cargo_mutants_version(population: Option<&Value>) -> bool {
    population.and_then(Value::as_array).is_some_and(|members| {
        members
            .iter()
            .any(|member| member["cargo_mutants_version"].is_null())
    })
}

fn spot_check_population(row: &Value) -> Option<Value> {
    let samples = row["samples"].as_array()?;
    let mut populations = samples.iter().map(|sample| {
        let detail = sample["detail"].as_str()?;
        let start = detail.find(POPULATION_MARKER)? + POPULATION_MARKER.len();
        serde_json::from_str::<Value>(&detail[start..])
            .ok()
            .filter(Value::is_array)
    });
    let first = populations.next()??;
    populations
        .all(|population| population.as_ref() == Some(&first))
        .then_some(first)
}

/// Convert a `ripr-pilot-ranking-v1` receipt (`cargo xtask pilot-ranking
/// score`) into pooled `ranking` rows: precision of pilot's top 5 and top 10,
/// the share of top-10 picks a label could judge, the share of top-10 picks
/// whose function no higher pick named, and the number of top-10 picks.
///
/// Scored share sits beside precision because precision can rise by making
/// picks unjudgeable, and the pick count because it can rise by ranking
/// fewer seams. A receipt that lost or skipped a repository measured a
/// different population than its baseline, so every row is incomplete (lost
/// completion to the gate) rather than a rate compared as like for like.
pub(crate) fn pilot_ranking_to_input(value: &Value) -> Result<Value, String> {
    let version = value["corpus_version"]
        .as_str()
        .filter(|v| !v.trim().is_empty());
    let corpus = version.unwrap_or("unknown");
    let unavailable = value["unavailable_repos"]
        .as_u64()
        .ok_or("pilot-ranking receipt needs unavailable_repos as a non-negative integer")?;
    let total = value["repos_total"]
        .as_u64()
        .filter(|total| *total > 0 && unavailable <= *total)
        .ok_or(
            "pilot-ranking receipt needs a positive repos_total no smaller than unavailable_repos",
        )?;
    let complete = unavailable == 0 && value["status"].as_str() == Some("complete");
    let mut rows = Vec::new();
    for (metric, cut, field) in [
        ("ranking.pilot_precision_top5", "top5", "precision"),
        ("ranking.pilot_precision_top10", "top10", "precision"),
        ("ranking.pilot_scored_share_top10", "top10", "scored_share"),
        (
            "ranking.pilot_distinct_function_share_top10",
            "top10",
            "distinct_function_share",
        ),
        ("ranking.pilot_picks_top10", "top10", "picks"),
        ("ranking.pilot_confirmed_top5", "top5", "confirmed"),
        ("ranking.pilot_refuted_top5", "top5", "refuted"),
        ("ranking.pilot_confirmed_top10", "top10", "confirmed"),
        ("ranking.pilot_refuted_top10", "top10", "refuted"),
    ] {
        let entry = &value["pooled"][cut];
        let count = |key: &str| {
            entry[key]
                .as_u64()
                .ok_or_else(|| format!("pilot-ranking pooled.{cut} needs {key}"))
        };
        let (picks, confirmed, refuted) = (count("picks")?, count("confirmed")?, count("refuted")?);
        let distinct = count("distinct_functions")?;
        // How much of this cut's precision rests on the coarse line and owner
        // tiers. The split must account for exactly the cut's judged picks.
        let tiers = match entry.get("by_tier") {
            None => String::new(),
            Some(by_tier) => {
                let mut judged = 0;
                let mut parts = Vec::new();
                for tier in ["seam", "line", "owner"] {
                    let tally = |verdict: &str| by_tier[tier][verdict].as_u64().unwrap_or(0);
                    let (tier_confirmed, tier_judged) =
                        (tally("confirmed"), tally("confirmed") + tally("refuted"));
                    judged += tier_judged;
                    parts.push(format!("{tier} {tier_confirmed}/{tier_judged}"));
                }
                if judged != confirmed + refuted {
                    return Err(format!(
                        "pilot-ranking pooled.{cut}.by_tier judges {judged} picks, not the cut's {}",
                        confirmed + refuted
                    ));
                }
                format!(" (by tier: {})", parts.join(", "))
            }
        };
        if confirmed + refuted > picks || distinct > picks {
            return Err(format!(
                "pilot-ranking pooled.{cut} counts more confirmed, refuted or distinct picks than its {picks} picks"
            ));
        }
        // The rate is derived from the validated counts, so a receipt whose
        // stated ratio disagrees with its own counts cannot pass the gate.
        let ratio = |numerator: u64, denominator: u64| {
            (denominator > 0).then(|| numerator as f64 / denominator as f64)
        };
        let counted = matches!(field, "picks" | "confirmed" | "refuted");
        let rate = match field {
            "picks" => Some(picks as f64),
            "confirmed" => Some(confirmed as f64),
            "refuted" => Some(refuted as f64),
            "precision" => ratio(confirmed, confirmed + refuted),
            "scored_share" => ratio(confirmed + refuted, picks),
            _ => ratio(distinct, picks),
        };
        if !counted {
            let stated = entry[field].as_f64();
            let agrees = match (stated, rate) {
                (None, None) => entry[field].is_null(),
                (Some(stated), Some(rate)) => (stated - rate).abs() < 1e-9,
                _ => false,
            };
            if !agrees {
                return Err(format!(
                    "pilot-ranking pooled.{cut}.{field} is {}, but its counts give {}",
                    entry[field],
                    rate.map_or_else(|| "null".to_string(), |rate| rate.to_string())
                ));
            }
        }
        let mut evidence = if field == "distinct_function_share" {
            format!("{distinct} distinct functions in {picks} picks")
        } else {
            format!("{confirmed} confirmed, {refuted} refuted of {picks} picks{tiers}")
        };
        evidence.push_str(&format!(
            " over {} of {total} repositories, corpus {corpus}",
            total - unavailable
        ));
        if !complete {
            evidence.push_str(&format!(
                "; {unavailable} repositories unavailable or not selected, so this run is not comparable"
            ));
        }
        // The corpus identity is the row's repository, so a baseline taken
        // on another answer key shares no repository with this run and is
        // reported uncompared instead of compared as the same population.
        rows.push(json!({
            "id": metric,
            "repo": version.map(|v| format!("pilot-ranking corpus {v}")),
            "value": rate.unwrap_or(0.0),
            "completed": complete && rate.is_some(),
            "evidence": evidence,
        }));
    }
    Ok(json!({
        "schema_version": INPUT_SCHEMA_VERSION,
        "source": "pilot-ranking",
        "scoring_rule_id": value["scoring_rule_id"],
        "evidence": format!("ripr-pilot-ranking-v1 receipt, corpus {corpus}, {total} repositories"),
        "metrics": rows,
    }))
}

/// The repositories a pilot precision covers, so a row measured over a
/// different population than its baseline says so in its evidence.
fn pilot_repos(pilot: &Value) -> String {
    let names = pilot["repos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|repo| repo["name"].as_str())
        .collect::<Vec<_>>();
    if names.is_empty() {
        "unrecorded repositories".to_string()
    } else {
        names.join(", ")
    }
}

/// Scored pilot recommendations per judge tier, so the scoreboard row shows
/// how much of its precision rests on the coarse `line` and `owner` tiers.
fn pilot_tier_split(pilot: &Value) -> String {
    ["seam", "line", "owner"]
        .iter()
        .map(|tier| {
            let count = |verdict: &str| {
                pilot
                    .pointer(&format!("/by_tier/{tier}/{verdict}"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
            };
            format!(
                "{tier} {}/{}",
                count("confirmed"),
                count("confirmed") + count("refuted")
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Convert a `ripr-mutation-spot-check-v2` receipt into scoreboard rows:
///
/// - discriminator claim agreement: when ripr says a test discriminates the
///   seam, the share of canonical precise mutants a real run caught;
/// - gap claim agreement: when ripr says no test discriminates, the share of
///   canonical precise mutants a real run missed (the rest are false gaps);
/// - join coverage: canonical precise records over every runtime record,
///   because agreement rates only speak for the mutants that could be joined
///   to a seam by `seam_id` or span containment;
/// - pilot top-recommendation precision: of `ripr pilot`'s top seams that a
///   real mutant scores, the share where a mutant was missed (receipts written
///   before the pilot section existed simply omit the row);
/// - recall of missed: of runtime-missed mutants, the share ripr flagged
///   ungripped (strict) and the share flagged as a gap or honest unknown
///   (`ungripped`, `weakly_gripped`, `activation_unknown`, `opaque`), computed
///   from the receipt's `recall_of_missed` counts (#12900);
/// - no-seam coverage: of every recorded mutant, the share with no containing
///   static seam, computed from the receipt's `seam_coverage` counts (#12900).
///   Receipts written before those sections existed simply omit the rows.
///
/// Rates pool every repository, so each row's evidence ends with the
/// population it measured (every repository's name, revision, cargo-mutants
/// version, mutant-set digest and arguments). A baseline over a different population is not
/// compared: swapping a repository moves a pooled rate without any verdict
/// changing (#6311).
pub(crate) fn mutation_spot_check_to_input(value: &Value) -> Result<Value, String> {
    let families = value["scored_families"]
        .as_object()
        .ok_or("mutation spot-check receipt needs a scored_families object")?;
    let mut rows = Vec::new();
    for (family, metric) in [
        (
            "claims_discriminator",
            "trust.discriminator_claim_agreement",
        ),
        ("claims_no_discriminator", "trust.gap_claim_agreement"),
    ] {
        let entry = families
            .get(family)
            .ok_or_else(|| format!("mutation spot-check needs scored family `{family}`"))?;
        let scored = entry["mutants_scored"]
            .as_u64()
            .ok_or_else(|| format!("mutation spot-check `{family}` needs mutants_scored"))?;
        if scored == 0 {
            continue;
        }
        let rate = entry["agreement_rate"]
            .as_f64()
            .filter(|rate| (0.0..=1.0).contains(rate))
            .ok_or_else(|| {
                format!("mutation spot-check `{family}` needs agreement_rate between 0 and 1")
            })?;
        rows.push(json!({
            "id": metric,
            "value": rate,
            "evidence": format!(
                "{MUTATION_SPOT_CHECK_SCHEMA_VERSION}: {scored} canonical precise mutants scored"
            ),
        }));
    }
    let repos = value["repos"]
        .as_array()
        .filter(|repos| !repos.is_empty())
        .ok_or("mutation spot-check receipt needs a non-empty repos array")?;
    let (mut joined, mut mutants) = (0_u64, 0_u64);
    let mut population = Vec::new();
    for (index, repo) in repos.iter().enumerate() {
        population.push(population_member(repo).ok_or_else(|| {
            format!(
                "mutation spot-check repo {} needs a name, revision, mutant_set_sha256 and cargo_mutants_args (an array of strings, or null when unrecorded), so its rates can be tied to the population they measured",
                index + 1
            )
        })?);
        let precise = repo["pairings"]["canonical_precise"].as_u64();
        let total = repo["pairings"]["records_total"].as_u64();
        let (Some(precise), Some(total)) = (precise, total) else {
            return Err(format!(
                "mutation spot-check repo {} needs pairings.canonical_precise and pairings.records_total",
                index + 1
            ));
        };
        if repo["calibration_metrics"]["mutants_total"].as_u64() != Some(total) {
            return Err(format!(
                "mutation spot-check repo {} accounts for {total} records but calibration_metrics.mutants_total differs",
                index + 1
            ));
        }
        if precise > total {
            return Err(format!(
                "mutation spot-check repo {} joins {precise} of only {total} mutants",
                index + 1
            ));
        }
        joined += precise;
        mutants += total;
    }
    // Older receipts carry no pilot section; a present one must say how many
    // recommendations it scored, so a malformed receipt fails instead of
    // reading as not measured.
    let pilot = &value["pilot_top_recommendations"];
    let scored = if pilot.is_null() {
        0
    } else {
        pilot["scored"].as_u64().ok_or(
            "mutation spot-check pilot_top_recommendations needs scored as a non-negative integer",
        )?
    };
    // A run that lost a repository's pilot ranking measured a different
    // population than the baseline, so it publishes no pilot row rather
    // than a precision the regression gate would compare as like for like.
    let unavailable = match &pilot["unavailable_repos"] {
        Value::Null => 0,
        count => count.as_u64().ok_or(
            "mutation spot-check pilot_top_recommendations needs unavailable_repos as a non-negative integer",
        )?,
    };
    if scored > 0 && unavailable == 0 {
        let precision = pilot["precision"]
            .as_f64()
            .filter(|rate| (0.0..=1.0).contains(rate))
            .ok_or(
                "mutation spot-check pilot_top_recommendations needs precision between 0 and 1",
            )?;
        rows.push(json!({
            "id": "trust.pilot_top_recommendation_precision",
            "value": precision,
            "evidence": format!(
                "{MUTATION_SPOT_CHECK_SCHEMA_VERSION}: {scored} pilot recommendations scored ({}) over {}",
                pilot_tier_split(pilot),
                pilot_repos(pilot)
            ),
        }));
    }
    if mutants > 0 {
        rows.push(json!({
            "id": "trust.mutation_join_coverage",
            "value": joined as f64 / mutants as f64,
            "evidence": format!(
                "{MUTATION_SPOT_CHECK_SCHEMA_VERSION}: {joined} of {mutants} mutants joined canonically and scoreable"
            ),
        }));
    }
    // Recall-of-missed and no-seam rows are generated from the receipt's own
    // counts, never copied from its rounded shares: a hand-derived share that
    // disagrees with the counts fails ingest instead of trending (#12900).
    let ungripped_row = spot_check_ratio(
        &value["recall_of_missed"],
        "ungripped_missed",
        "missed_total",
        "ungripped_share_of_missed",
        "recall_of_missed",
    )?;
    let flagged_row = spot_check_ratio(
        &value["recall_of_missed"],
        "flagged_or_unknown_missed",
        "missed_total",
        "flagged_or_unknown_share_of_missed",
        "recall_of_missed",
    )?;
    // The producer's flagged-or-unknown class includes ungripped, so a
    // receipt that counts more ungripped than flagged-or-unknown is
    // contradictory even when each ratio is internally consistent.
    if let (Some((_, ungripped, _)), Some((_, flagged, _))) = (ungripped_row, flagged_row)
        && ungripped > flagged
    {
        return Err(format!(
            "mutation spot-check `recall_of_missed` counts {ungripped} ungripped of {flagged} flagged-or-unknown; the flagged-or-unknown class includes ungripped, so it cannot be smaller"
        ));
    }
    if let Some((share, ungripped, missed)) = ungripped_row {
        rows.push(json!({
            "id": "trust.mutation_recall_of_missed",
            "value": share,
            "evidence": format!(
                "{MUTATION_SPOT_CHECK_SCHEMA_VERSION}: {ungripped} of {missed} runtime-missed mutants flagged ungripped"
            ),
        }));
    }
    if let Some((share, flagged, missed)) = flagged_row {
        rows.push(json!({
            "id": "trust.mutation_recall_flagged_or_unknown",
            "value": share,
            "evidence": format!(
                "{MUTATION_SPOT_CHECK_SCHEMA_VERSION}: {flagged} of {missed} runtime-missed mutants flagged as a gap or honest unknown"
            ),
        }));
    }
    if let Some((share, no_seam, total)) = spot_check_ratio(
        &value["seam_coverage"],
        "no_containing_seam",
        "mutants_total",
        "no_containing_seam_share",
        "seam_coverage",
    )? {
        rows.push(json!({
            "id": "trust.mutation_no_seam_share",
            "value": share,
            "evidence": format!(
                "{MUTATION_SPOT_CHECK_SCHEMA_VERSION}: {no_seam} of {total} mutants have no containing static seam"
            ),
        }));
    }
    // Rates pool every repository, and a repository run with extra
    // cargo-mutants arguments is not a default run, so every row says how
    // many were: ingest publishes a row's own evidence, not the top-level one.
    let with_args = repos
        .iter()
        .filter(|repo| {
            repo["cargo_mutants_args"]
                .as_array()
                .is_some_and(|args| !args.is_empty())
        })
        .count();
    let caveat = if with_args > 0 {
        format!(
            " ({with_args} of {} repositories ran with cargo-mutants arguments; their rates reflect those arguments, not a default run)",
            repos.len()
        )
    } else {
        String::new()
    };
    population.sort_by_key(Value::to_string);
    let population = format!("{POPULATION_MARKER}{}", Value::Array(population));
    for row in &mut rows {
        if let Some(Value::String(evidence)) = row.get_mut("evidence") {
            evidence.push_str(&caveat);
            evidence.push_str(&population);
        }
    }
    let evidence = format!(
        "{MUTATION_SPOT_CHECK_SCHEMA_VERSION} receipt, {} repositories{caveat}",
        repos.len()
    );
    Ok(json!({
        "schema_version": INPUT_SCHEMA_VERSION,
        "source": "mutation-spot-check",
        "evidence": evidence,
        "metrics": rows,
    }))
}

/// The three trust rows #12900 generates from a spot-check receipt. A
/// `--config` written before they existed never declared them, and ingest
/// rejects an undeclared metric, so a receipt that carries the new sections
/// would otherwise fail to load against an older configuration.
const GENERATED_RECALL_ROWS: [&str; 3] = [
    "trust.mutation_recall_of_missed",
    "trust.mutation_recall_flagged_or_unknown",
    "trust.mutation_no_seam_share",
];

/// Drop a generated #12900 row the selected configuration does not declare.
///
/// Only these three rows are optional. Every other row a receipt names stays
/// in the projection, so an undeclared metric still fails ingest instead of
/// disappearing from the scoreboard.
fn project_declared_optional_rows(mut input: Value, config: &Config) -> Value {
    let Some(rows) = input["metrics"].as_array_mut() else {
        return input;
    };
    rows.retain(|row| {
        let Some(id) = row["id"].as_str() else {
            return true;
        };
        !GENERATED_RECALL_ROWS.contains(&id) || config.metric.iter().any(|metric| metric.id == id)
    });
    input
}

/// One generated ratio from a spot-check receipt section's counts.
/// Returns `(share, numerator, denominator)`, or `None` when the section is
/// absent (older receipts omit the row) or both counts are zero (no figure
/// is claimed). A present section with missing, impossible (including a
/// positive numerator over a zero denominator) or share-inconsistent counts
/// is an error, never a silent omission.
fn spot_check_ratio(
    section: &Value,
    numerator_key: &str,
    denominator_key: &str,
    share_key: &str,
    section_name: &str,
) -> Result<Option<(f64, u64, u64)>, String> {
    if section.is_null() {
        return Ok(None);
    }
    if !section.is_object() {
        return Err(format!(
            "mutation spot-check `{section_name}` must be a JSON object"
        ));
    }
    let count = |key: &str| {
        section[key].as_u64().ok_or_else(|| {
            format!("mutation spot-check `{section_name}` needs {key} as a non-negative integer")
        })
    };
    let numerator = count(numerator_key)?;
    let denominator = count(denominator_key)?;
    if numerator > denominator {
        return Err(format!(
            "mutation spot-check `{section_name}` counts {numerator} of only {denominator} for {numerator_key}"
        ));
    }
    if denominator == 0 {
        return Ok(None);
    }
    let share = numerator as f64 / denominator as f64;
    // The receipt's stored share is rounded to three decimals; a larger gap
    // means the share was hand-derived from different counts.
    if let Some(stored) = section[share_key].as_f64() {
        if !(0.0..=1.0).contains(&stored) || (stored - share).abs() > 0.001 {
            return Err(format!(
                "mutation spot-check `{section_name}` {share_key} {stored} disagrees with {numerator}/{denominator}"
            ));
        }
    } else {
        return Err(format!(
            "mutation spot-check `{section_name}` needs {share_key} between 0 and 1"
        ));
    }
    Ok(Some((share, numerator, denominator)))
}

/// Metrics read from committed receipts (`file:<path>#<json.path>`) or from
/// a verdict corpus (`verdict-corpus:<corpus dir>#<rate>`). Row rates come
/// from `expected_report()` as `verdict-corpus check` derives them.
/// `spec_example_coverage.coverage` is produced from the corpus cases, the
/// ledger, and `docs/specs` instead: `expected_report()` leaves that field
/// empty so tempdir corpora stay hermetic (#7134). The referenced object
/// uses the judged-panel `{numerator, denominator}` shape; a zero
/// denominator is `not_measured`, not a perfect rate.
fn file_samples(config: &Config, boards: &[String]) -> Result<Vec<Sample>, String> {
    let mut samples = Vec::new();
    let mut corpus_records = BTreeMap::new();
    for metric in &config.metric {
        if !boards.contains(&metric.board) {
            continue;
        }
        if let Some(reference) = metric.source.strip_prefix("verdict-corpus:") {
            samples.push(verdict_corpus_sample(
                metric,
                reference,
                &mut corpus_records,
            ));
            continue;
        }
        let Some(reference) = metric.source.strip_prefix("file:") else {
            continue;
        };
        let (path, pointer) = reference.split_once('#').unwrap_or((reference, ""));
        let sample = match fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str::<Value>(&text) {
                Ok(json) => ratio_sample(&metric.id, path, pointer, &json),
                Err(err) => Sample {
                    metric: metric.id.clone(),
                    repo: None,
                    outcome: SampleOutcome::Failed,
                    detail: format!("{path} is not JSON: {err}"),
                },
            },
            Err(err) => Sample {
                metric: metric.id.clone(),
                repo: None,
                outcome: SampleOutcome::NotMeasured,
                detail: match &metric.pending_reason {
                    Some(reason) => format!("{path} unreadable: {err}; {reason}"),
                    None => format!("{path} unreadable: {err}"),
                },
            },
        };
        samples.push(sample);
    }
    Ok(samples)
}

fn verdict_corpus_sample(
    metric: &MetricDef,
    reference: &str,
    cache: &mut BTreeMap<String, Result<population::Records, String>>,
) -> Sample {
    let (dir, pointer) = reference.split_once('#').unwrap_or((reference, ""));
    // A missing corpus is not measured; a corpus that exists but whose rows
    // do not parse is a failed instrument, as an unparsable `file:` receipt is.
    if !Path::new(dir).join("corpus.json").is_file() {
        let err = format!("{dir}/corpus.json is missing");
        return Sample {
            metric: metric.id.clone(),
            repo: None,
            outcome: SampleOutcome::NotMeasured,
            detail: match &metric.pending_reason {
                Some(reason) => format!("{err}; {reason}"),
                None => err,
            },
        };
    }
    // Coverage is not on `expected_report()`: that path stays row-rate-only
    // so tempdir corpora do not scan `docs/specs`. The board calls the
    // coverage owner with specs resolved from the corpus tree (#7134).
    if pointer == "spec_example_coverage.coverage" || pointer.starts_with("spec_example_coverage.")
    {
        return spec_example_coverage_sample(metric, dir, pointer);
    }
    let records = cache
        .entry(dir.to_string())
        .or_insert_with(|| population::Records::load(Path::new(dir)));
    let population = records
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|records| records.population(pointer));
    match population {
        Ok(population) => {
            let (n, d) = match population.totals() {
                Ok(totals) => totals,
                Err(err) => {
                    return Sample {
                        metric: metric.id.clone(),
                        repo: None,
                        outcome: SampleOutcome::Failed,
                        detail: err,
                    };
                }
            };
            Sample {
                metric: metric.id.clone(),
                repo: None,
                outcome: SampleOutcome::Corpus(population),
                detail: format!(
                    "{dir} {pointer}: {n}/{d}; committed expected records, not fresh analyzer execution"
                ),
            }
        }
        Err(err) => Sample {
            metric: metric.id.clone(),
            repo: None,
            outcome: SampleOutcome::Failed,
            detail: err,
        },
    }
}

fn spec_example_coverage_sample(metric: &MetricDef, dir: &str, pointer: &str) -> Sample {
    match super::verdict_corpus::coverage::spec_example_coverage_for_corpus(Path::new(dir))
        .and_then(|coverage| {
            serde_json::to_value(&coverage)
                .map_err(|err| format!("render {dir} spec_example_coverage: {err}"))
        }) {
        Ok(coverage) => ratio_sample(
            &metric.id,
            dir,
            pointer,
            &json!({ "spec_example_coverage": coverage }),
        ),
        Err(err) => Sample {
            metric: metric.id.clone(),
            repo: None,
            outcome: SampleOutcome::Failed,
            detail: err,
        },
    }
}

/// Host facts the report records next to its numbers.
#[derive(Debug, Clone, Default)]
pub(crate) struct RunContext {
    pub(crate) revision: String,
    pub(crate) analyzer_version: String,
    pub(crate) runner_class: String,
    /// Recorded by the Cargo build supplying this run's binary. An explicit
    /// --ripr-bin remains unrecorded.
    pub(crate) rustc: Option<String>,
    pub(crate) binary: String,
    pub(crate) corpus: Vec<Value>,
}

#[cfg(test)]
pub(crate) fn build_report(
    config: &Config,
    boards: &[String],
    samples: &[Sample],
    context: &RunContext,
    baseline: Option<&Value>,
    gate: bool,
) -> Value {
    build_report_with_options(config, boards, samples, context, baseline, gate, false)
}

pub(crate) fn build_report_with_options(
    config: &Config,
    boards: &[String],
    samples: &[Sample],
    context: &RunContext,
    baseline: Option<&Value>,
    gate: bool,
    strict_completeness: bool,
) -> Value {
    let mut metrics = Vec::new();
    // Muse rows describe one supplied trial; without a Muse record they would
    // only dilute every other agent-board report's completeness count.
    let muse = |def: &MetricDef| def.source == "ingest:muse-plugin";
    let muse_ingested = config
        .metric
        .iter()
        .any(|def| muse(def) && samples.iter().any(|s| s.metric == def.id));
    for def in config
        .metric
        .iter()
        .filter(|def| boards.contains(&def.board) && (muse_ingested || !muse(def)))
    {
        let mine: Vec<&Sample> = samples.iter().filter(|s| s.metric == def.id).collect();
        let mut row = metric_row(def, &mine);
        row["baseline"] = compare_with_baseline(def, &row, context, baseline);
        if def.review_on_change {
            // Categorical evidence is judged by a person, so a worse count
            // is listed with the change and never trips the gate.
            if row["baseline"]["regressed"].as_bool() == Some(true) {
                row["baseline"]["regressed"] = json!(false);
                row["baseline"]["worse"] = json!(true);
            }
            if let Some(change) = review_change(&row, baseline) {
                row["baseline"]["review"] = change;
            }
        }
        metrics.push(row);
    }

    let mut board_rows = Vec::new();
    for board in boards {
        let rows: Vec<&Value> = metrics
            .iter()
            .filter(|row| row["board"].as_str() == Some(board.as_str()))
            .collect();
        let counts = status_counts(&rows);
        board_rows.push(json!({
            "id": board,
            "status": board_status(&counts),
            "counts": counts,
            "metrics": rows.iter().map(|row| row["id"].clone()).collect::<Vec<_>>(),
        }));
    }
    let all: Vec<&Value> = metrics.iter().collect();
    let rollup = status_counts(&all);
    let repos = repo_view(config, &metrics);

    let regressions: Vec<Value> = metrics
        .iter()
        .filter(|row| row["baseline"]["regressed"].as_bool() == Some(true))
        .map(|row| {
            let comparison = &row["baseline"];
            let mut entry = json!({
                "metric": row["id"],
                "reason": comparison["reason"],
                "regressed_repos": comparison["regressed_repos"],
            });
            if comparison["current"].is_number() {
                entry["baseline"] = comparison["value"].clone();
                entry["current"] = comparison["current"].clone();
                entry["allowed_worsening"] = comparison["allowed_worsening"].clone();
            }
            entry
        })
        .collect();
    // Metrics the baseline measured that this run could not compare, such as
    // ingested metrics without a receipt: listed so the gate's reach is
    // visible instead of silently passing them.
    let uncompared: Vec<Value> = metrics
        .iter()
        .filter(|_| baseline.is_some())
        .filter(|row| {
            row["baseline"]["comparable"] == false
                && row["baseline"]["comparison_failed"] != true
                && row["baseline"]["review"].is_null()
                && (!row["baseline"]["value"].is_null() || !row["value"].is_null())
        })
        .map(|row| json!({"metric": row["id"], "reason": row["baseline"]["reason"]}))
        .chain(metrics.iter().filter_map(|row| {
            let missing: Vec<&str> = row["baseline"]["missing_repos"]
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .collect();
            (!missing.is_empty()).then(|| {
                json!({
                    "metric": row["id"],
                    "reason": format!(
                        "baseline repositories not measured this run: {}",
                        missing.join(", ")
                    ),
                })
            })
        }))
        .chain(metrics.iter().flat_map(|row| {
            row["baseline"]["uncompared_repos"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(move |entry| {
                    Some(json!({
                        "metric": row["id"],
                        "reason": format!(
                            "repository {}: {}",
                            entry["repo"].as_str()?,
                            entry["reason"].as_str()?,
                        ),
                    }))
                })
        }))
        .collect();
    let review: Vec<Value> = metrics
        .iter()
        .filter(|row| !row["baseline"]["review"].is_null())
        .map(|row| json!({"metric": row["id"], "change": row["baseline"]["review"]}))
        .collect();
    let failed: Vec<Value> = metrics
        .iter()
        .filter(|row| row["status"].as_str() == Some("failed"))
        .map(|row| row["id"].clone())
        .collect();
    let comparison_failures: Vec<Value> = metrics
        .iter()
        .filter(|row| row["baseline"]["comparison_failed"] == true)
        .map(|row| json!({"metric": row["id"], "reason": row["baseline"]["reason"]}))
        .collect();
    let ceiling_breaches = ceiling_breaches(config, boards, samples, context);
    // Boards whose selected metrics produced no evidence at all this run:
    // nothing comparable with the baseline and no measured value (e.g. an
    // ingest board run without its receipt). A measured-but-incomparable
    // metric (runner class, population, or grain mismatch) is listed as
    // uncompared and does not count here — that pass is a pinned contract.
    // A gate that passes when nothing it selected was even measured is a
    // false pass, so a run where every selected metric is value-less fails
    // and names those boards.
    let zero_evidence_boards: Vec<Value> = boards
        .iter()
        .filter(|board| {
            let rows: Vec<&Value> = metrics
                .iter()
                .filter(|row| row["board"].as_str() == Some(board.as_str()))
                .collect();
            !rows.is_empty()
                && rows
                    .iter()
                    .all(|row| row["baseline"]["comparable"] != true && row["value"].is_null())
        })
        .map(|board| json!(board))
        .collect();
    let no_comparable_evidence = baseline.is_some()
        && !metrics.is_empty()
        && metrics
            .iter()
            .all(|row| row["baseline"]["comparable"] != true && row["value"].is_null());
    // The field names the boards the gate failed for, so it is populated
    // only in that case. A mixed run that passes keeps it empty rather than
    // printing a no-evidence board beside a passing gate; per-board failure
    // would also fail the nightly, which selects every board without the
    // ingest receipts several boards need.
    let zero_evidence_boards = if gate && no_comparable_evidence {
        zero_evidence_boards
    } else {
        Vec::new()
    };
    // Headline honesty: a passing regression gate whose evidence is mostly
    // missing must not read as a plain pass. The gap count is the sum the
    // headline prints (`not_measured` from the rollup plus the gate's
    // `uncompared` list; a metric can appear in both, which is why the
    // headline prints each count rather than a distinct-metric gap total).
    let gate_enabled = gate || strict_completeness;
    let not_measured = rollup["not_measured"].as_u64().unwrap_or(0);
    let partial_count = metrics.iter().filter(|row| partially_measured(row)).count() as u64;
    let mut completeness_failures = Vec::new();
    if strict_completeness {
        if not_measured > 0 {
            completeness_failures.push(format!(
                "{not_measured} selected metric(s) are not_measured"
            ));
        }
        if partial_count > 0 {
            completeness_failures.push(format!(
                "{partial_count} selected metric(s) are partially measured"
            ));
        }
        if baseline.is_some() && !uncompared.is_empty() {
            completeness_failures.push(format!(
                "{} selected metric(s) could not be compared with the baseline",
                uncompared.len()
            ));
        }
    }
    let gate_counts = json!({
        "meets_target": rollup["meets_target"],
        "below_target": rollup["below_target"],
        "not_measured": not_measured,
        "failed": failed.len() as u64,
        "uncompared": uncompared.len() as u64,
        "total": metrics.len() as u64,
    });
    let gate_status = if !gate_enabled {
        "not_run"
    } else if !ceiling_breaches.is_empty() || !completeness_failures.is_empty() {
        "fail"
    } else if baseline.is_none() {
        if failed.is_empty() {
            "no_baseline"
        } else {
            "fail"
        }
    } else if no_comparable_evidence {
        "fail"
    } else if regressions.is_empty() && failed.is_empty() && comparison_failures.is_empty() {
        gate_pass_status(metrics.len() as u64, not_measured, uncompared.len() as u64)
    } else {
        "fail"
    };
    let rebaseline_required: Vec<Value> = comparison_failures
        .iter()
        .filter(|item| {
            !item["reason"]
                .as_str()
                .is_some_and(|reason| reason.starts_with("current: "))
        })
        .cloned()
        .collect();
    let failure_kind = if gate_status != "fail" {
        Value::Null
    } else if !regressions.is_empty() {
        json!("regression")
    } else if !rebaseline_required.is_empty()
        && rebaseline_required.len() == comparison_failures.len()
        && failed.is_empty()
        && ceiling_breaches.is_empty()
    {
        json!("rebaseline_required")
    } else if !completeness_failures.is_empty() {
        json!("completeness_failed")
    } else if !ceiling_breaches.is_empty() {
        json!("ceiling_breach")
    } else if !failed.is_empty() {
        json!("instrument_failure")
    } else if no_comparable_evidence {
        json!("no_comparable_evidence")
    } else {
        json!("comparison_failed")
    };

    json!({
        "schema_version": SCHEMA_VERSION,
        "tool": "ripr",
        "report": "dx-scoreboard",
        "revision": context.revision,
        "analyzer_version": context.analyzer_version,
        "runner_class": context.runner_class,
        "rustc": context.rustc,
        "binary": context.binary,
        "corpus_version": config.corpus_version,
        "corpus": context.corpus,
        "rollup": rollup,
        "boards": board_rows,
        "repos": repos,
        "metrics": metrics,
        "gate": {
            "enabled": gate_enabled,
            "strict_completeness": strict_completeness,
            "status": gate_status,
            "failure_kind": failure_kind,
            "counts": gate_counts,
            "baseline_revision": baseline.map(|b| b["revision"].clone()).unwrap_or(Value::Null),
            "baseline_runner_class": baseline.map(|b| b["runner_class"].clone()).unwrap_or(Value::Null),
            "baseline_rustc": baseline.map(|b| b["rustc"].clone()).unwrap_or(Value::Null),
            "regressions": regressions,
            "failed_instruments": failed,
            "failed_comparisons": comparison_failures,
            "rebaseline_required": rebaseline_required,
            "completeness_failures": completeness_failures,
            "ceiling_breaches": ceiling_breaches,
            "zero_evidence_boards": zero_evidence_boards,
            "review": review,
            "uncompared": uncompared,
        },
        "claim_boundary": "Numbers hold for the recorded revision, binary, runner class, build compiler and pinned corpus only. Targets are proposed bars, not product guarantees. Wall-time and memory metrics require the same runner class; measured speed also requires a matching recorded build compiler. Supplied binaries and historical reports without compiler evidence remain uncompared for measured speed. Peak memory is sampled from /proc every 10 ms on Linux and is a lower bound. Static verdict metrics do not claim runtime mutation outcomes.",
    })
}

/// For a `review_on_change` metric, the sample details and values now and in
/// the baseline when either differs. Listed for a person to judge; never a
/// failure.
fn review_change(row: &Value, baseline: Option<&Value>) -> Option<Value> {
    let base_row = baseline?["metrics"]
        .as_array()?
        .iter()
        .find(|r| r["id"] == row["id"])?;
    let details = |r: &Value| -> Vec<String> {
        r["samples"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| s["detail"].as_str().unwrap_or("").to_string())
            .collect()
    };
    // Values too: a count can move while the evidence text stays the same.
    let values = |r: &Value| -> Vec<Value> {
        r["samples"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| s["value"].clone())
            .collect()
    };
    let (before, after) = (details(base_row), details(row));
    let (before_values, after_values) = (values(base_row), values(row));
    (before != after || before_values != after_values).then(|| {
        json!({
            "baseline": before,
            "current": after,
            "baseline_values": before_values,
            "current_values": after_values,
        })
    })
}

/// Per-repository view: every per-repo sample for one corpus entry, so a
/// target repository we intend to integrate with reads as its own board.
fn repo_view(config: &Config, metrics: &[Value]) -> Vec<Value> {
    let mut repos = Vec::new();
    for entry in &config.corpus {
        let mut rows = Vec::new();
        for metric in metrics {
            for sample in metric["samples"].as_array().into_iter().flatten() {
                if sample["repo"].as_str() == Some(entry.id.as_str()) {
                    rows.push(json!({
                        "metric": metric["id"],
                        "title": metric["title"],
                        "unit": metric["unit"],
                        "target": metric["target"],
                        "value": sample["value"],
                        "status": sample["status"],
                    }));
                }
            }
        }
        let refs: Vec<&Value> = rows.iter().collect();
        let counts = status_counts(&refs);
        repos.push(json!({
            "id": entry.id,
            "sha": entry.sha,
            "language": entry.language(),
            "note": entry.note,
            "status": if rows.is_empty() { "not_measured" } else { board_status(&counts) },
            "counts": counts,
            "metrics": rows,
        }));
    }
    repos
}

fn metric_row(def: &MetricDef, samples: &[&Sample]) -> Value {
    let base = json!({
        "id": def.id,
        "board": def.board,
        "title": def.title,
        "unit": def.unit,
        "direction": def.direction,
        "target": def.target,
        "source": def.source,
        "runner_dependent": def.runner_dependent,
        "per_repo": def.per_repo,
    });
    let mut row = base;
    let per_repo: Vec<Value> = samples
        .iter()
        .map(|sample| {
            let (value, status) = sample_value_status(def, &sample.outcome);
            let mut rendered = json!({
                "repo": sample.repo_name(),
                "value": value,
                "status": status,
                "detail": sample.detail,
            });
            if let Some(rule) = sample
                .repo
                .as_ref()
                .and_then(|repo| repo.scoring_rule_id.as_ref())
            {
                rendered["scoring_rule_id"] = json!(rule);
            }
            if let SampleOutcome::Corpus(population) = &sample.outcome {
                rendered["population"] = json!(population);
            }
            rendered
        })
        .collect();

    if def.source == "pending" && samples.is_empty() {
        row["status"] = json!("not_measured");
        row["value"] = Value::Null;
        row["reason"] = json!(def.pending_reason.clone().unwrap_or_default());
        row["samples"] = json!(per_repo);
        return row;
    }
    if samples.is_empty() {
        row["status"] = json!("not_measured");
        row["value"] = Value::Null;
        row["reason"] = json!(if def.source.starts_with("ingest:") {
            format!("no --ingest file supplied for `{}`", def.source)
        } else {
            "no sample was taken on this run".to_string()
        });
        row["samples"] = json!(per_repo);
        return row;
    }

    // A failed instrument dominates; otherwise the metric's value is the
    // worst measured sample, because a developer feels the slowest repo.
    let any_failed = samples
        .iter()
        .any(|s| matches!(s.outcome, SampleOutcome::Failed));
    let any_incomplete = samples
        .iter()
        .any(|s| matches!(s.outcome, SampleOutcome::Incomplete(_)));
    let measured: Vec<f64> = samples
        .iter()
        .filter_map(|s| match &s.outcome {
            SampleOutcome::Value(v) | SampleOutcome::Incomplete(v) => Some(*v),
            SampleOutcome::Corpus(population) => population.value(),
            SampleOutcome::NotMeasured | SampleOutcome::Failed => None,
        })
        .collect();
    let unmeasured = samples
        .iter()
        .filter(|s| matches!(s.outcome, SampleOutcome::NotMeasured))
        .count();
    let worst = measured
        .iter()
        .copied()
        .reduce(|a, b| if is_worse(def, b, a) { b } else { a });

    let status = if any_failed {
        "failed"
    } else if let Some(value) = worst {
        if any_incomplete || !meets_target(def, value) {
            "below_target"
        } else {
            "meets_target"
        }
    } else {
        "not_measured"
    };
    row["status"] = json!(status);
    row["value"] = worst.map_or(Value::Null, |v| json!(round(v)));
    row["partial"] = json!(unmeasured > 0 && worst.is_some());
    if status == "not_measured" {
        row["reason"] = json!(
            samples
                .iter()
                .map(|s| s.detail.clone())
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
    row["samples"] = json!(per_repo);
    row
}

fn sample_value_status(def: &MetricDef, outcome: &SampleOutcome) -> (Value, &'static str) {
    match outcome {
        SampleOutcome::Corpus(population) => match population.value() {
            Some(value) => sample_value_status(def, &SampleOutcome::Value(value)),
            None => (Value::Null, "not_measured"),
        },
        SampleOutcome::Value(v) => (
            json!(round(*v)),
            if meets_target(def, *v) {
                "meets_target"
            } else {
                "below_target"
            },
        ),
        SampleOutcome::Incomplete(v) => (json!(round(*v)), "incomplete"),
        SampleOutcome::NotMeasured => (Value::Null, "not_measured"),
        SampleOutcome::Failed => (Value::Null, "failed"),
    }
}

pub(crate) fn meets_target(def: &MetricDef, value: f64) -> bool {
    if def.direction == "higher_is_better" {
        value >= def.target
    } else {
        value <= def.target
    }
}

fn is_worse(def: &MetricDef, candidate: f64, current: f64) -> bool {
    if def.direction == "higher_is_better" {
        candidate < current
    } else {
        candidate > current
    }
}

fn round(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

/// Allowed worsening against one baseline value: the larger of
/// `regression_pct` of the baseline and `regression_floor` (so noise on small
/// numbers cannot trip the gate and a large relative slide still does), or
/// their sum for `regression_additive` metrics.
fn allowed_worsening(def: &MetricDef, base: f64) -> f64 {
    let relative = base.abs() * def.regression_pct / 100.0;
    if def.regression_additive {
        relative + def.regression_floor
    } else {
        relative.max(def.regression_floor)
    }
}

fn worsening(def: &MetricDef, base: f64, current: f64) -> f64 {
    if def.direction == "higher_is_better" {
        base - current
    } else {
        current - base
    }
}

/// Repositories whose own sample worsened past the margin against the same
/// repository's baseline sample. The metric value is the worst sample, so
/// without this a regression on any repository but the worst would pass.
fn repo_regressions(
    def: &MetricDef,
    row: &Value,
    base_row: &Value,
    workloads: &workloads::WorkloadPairs,
) -> Vec<Value> {
    let base = completed_repo_values(base_row);
    completed_repo_values(row)
        .into_iter()
        .filter(|(repo, _)| workloads.includes(repo))
        .filter_map(|(repo, current)| {
            let (_, before) = base.iter().find(|(id, _)| *id == repo)?;
            let allowed =
                allowed_worsening(def, *before) + repo_pick_growth(def, row, base_row, &repo);
            (worsening(def, *before, current) > allowed).then(|| {
                json!({
                    "repo": repo,
                    "baseline": before,
                    "current": current,
                    "allowed_worsening": allowed,
                })
            })
        })
        .collect()
}

/// The pick count a pilot-ranking row's evidence carries
/// (`... refuted of 39 picks ...`), the one place the run records how many
/// picks its counts were taken over.
pub(crate) fn evidence_picks(detail: &str) -> Option<u64> {
    let rest = detail.split_once(" refuted of ")?.1;
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if !rest[digits..].starts_with(" picks") {
        return None;
    }
    rest[..digits].parse().ok()
}

/// Picks one repository's sample was counted over, when its evidence says.
fn sample_picks(row: &Value, repo: &str) -> Option<u64> {
    row["samples"]
        .as_array()?
        .iter()
        .find(|s| s["repo"].as_str() == Some(repo) && s["status"] != "incomplete")
        .and_then(|s| evidence_picks(s["detail"].as_str()?))
}

/// How many more picks this run counted than the baseline for one
/// repository, for a `pick_growth_allowance` metric. Zero when either side
/// does not say or the pick count did not grow, so legacy evidence stays
/// strict.
fn repo_pick_growth(def: &MetricDef, row: &Value, base_row: &Value, repo: &str) -> f64 {
    if !def.pick_growth_allowance {
        return 0.0;
    }
    match (sample_picks(row, repo), sample_picks(base_row, repo)) {
        (Some(now), Some(before)) => now.saturating_sub(before) as f64,
        _ => 0.0,
    }
}

/// The growth margin shown for the metric's compared worst: the smallest
/// growth over the repositories both runs completed. `None` when no
/// repository completed in both, so no per-repository verdict exists. The
/// margin is for display only; a metric with `pick_growth_allowance` fails on
/// its own repositories' verdicts, so an unchanged repository cannot revoke
/// another's allowance.
fn pick_growth(
    def: &MetricDef,
    row: &Value,
    base_row: &Value,
    workloads: &workloads::WorkloadPairs,
) -> Option<f64> {
    let base = completed_repo_values(base_row);
    completed_repo_values(row)
        .iter()
        .filter(|(repo, _)| workloads.includes(repo))
        .filter(|(repo, _)| base.iter().any(|(id, _)| id == repo))
        .map(|(repo, _)| repo_pick_growth(def, row, base_row, repo))
        .reduce(f64::min)
}

/// Per-repository values of the samples that completed. An incomplete
/// sample's value is a placeholder (a fail-closed corpus repository records 0
/// ms), so comparing it would read a repository that starts completing again
/// as a regression. Losing completion is judged by `repo_completion_losses`.
fn completed_repo_values(r: &Value) -> Vec<(String, f64)> {
    r["samples"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["status"] != "incomplete")
        .filter_map(|s| Some((s["repo"].as_str()?.to_string(), s["value"].as_f64()?)))
        .collect()
}

/// Repositories that completed in this run but not in the baseline. They have
/// no comparable baseline value, so they are listed rather than dropped.
fn recovered_repos(
    row: &Value,
    base_row: &Value,
    workloads: &workloads::WorkloadPairs,
) -> Vec<String> {
    let completed_base = completed_repo_values(base_row);
    let base_repos: Vec<&str> = base_row["samples"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s["repo"].as_str())
        .collect();
    completed_repo_values(row)
        .into_iter()
        .map(|(repo, _)| repo)
        .filter(|repo| {
            workloads.includes(repo)
                && base_repos.contains(&repo.as_str())
                && !completed_base.iter().any(|(id, _)| id == repo)
        })
        .collect()
}

/// Repositories that did not complete in this run although their baseline
/// sample did not stop short either: a repository that completed, or one with
/// no completed baseline sample (new to the corpus, or unmeasured then).
/// Checked per repository because another repository may already have been
/// incomplete in the baseline.
fn repo_completion_losses(
    row: &Value,
    base_row: &Value,
    workloads: &workloads::WorkloadPairs,
) -> Vec<Value> {
    let statuses = |r: &Value| -> Vec<(String, String)> {
        r["samples"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| {
                Some((
                    s["repo"].as_str()?.to_string(),
                    s["status"].as_str()?.to_string(),
                ))
            })
            .collect()
    };
    let base = statuses(base_row);
    statuses(row)
        .into_iter()
        .filter(|(_, status)| status == "incomplete")
        .filter_map(|(repo, _)| {
            let before = base
                .iter()
                .find(|(id, _)| *id == repo)
                .map(|(_, b)| b.as_str());
            let reason = match before {
                Some("incomplete") if workloads.includes(&repo) => return None,
                Some("incomplete") => {
                    "did not complete; baseline workload identity is unavailable or different"
                }
                Some("meets_target" | "below_target") => "did not complete where the baseline did",
                Some(_) => "did not complete; the baseline has no completed sample for it",
                None => "new in this run and did not complete; no baseline sample",
            };
            Some(json!({"repo": repo, "reason": reason}))
        })
        .collect()
}

/// Worst baseline and current values over common repositories, and the
/// repositories new in this run.
type CommonWorst = (Option<(f64, f64)>, Vec<String>);

/// Worst baseline and current values over the repositories both reports
/// measured to completion, plus the repositories only this run measured. A repository new to
/// the corpus is not a regression, so it must not move the compared worst.
/// `None` when the samples carry no repositories.
fn common_repo_worst(
    def: &MetricDef,
    row: &Value,
    base_row: &Value,
    workloads: &workloads::WorkloadPairs,
) -> Option<CommonWorst> {
    let values = |r: &Value| -> Vec<(String, f64)> {
        r["samples"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| Some((s["repo"].as_str()?.to_string(), s["value"].as_f64()?)))
            .collect()
    };
    let (current, base) = (values(row), values(base_row));
    if current.is_empty() && base.is_empty() {
        return None;
    }
    let worst = |items: &mut dyn Iterator<Item = f64>| {
        items.reduce(|a, b| if is_worse(def, b, a) { b } else { a })
    };
    let completed_base = completed_repo_values(base_row);
    let common: Vec<(f64, f64)> = completed_repo_values(row)
        .iter()
        .filter(|(repo, _)| workloads.includes(repo))
        .filter_map(|(repo, now)| {
            completed_base
                .iter()
                .find(|(id, _)| id == repo)
                .map(|(_, before)| (*before, *now))
        })
        .collect();
    let pair =
        worst(&mut common.iter().map(|(b, _)| *b)).zip(worst(&mut common.iter().map(|(_, c)| *c)));
    let new_repos = current
        .iter()
        .filter(|(repo, _)| !base.iter().any(|(id, _)| id == repo))
        .map(|(repo, _)| repo.clone())
        .collect();
    Some((pair, new_repos))
}

/// Compare one metric with the same metric in an earlier report, as the
/// worst value and per repository.
pub(crate) fn compare_with_baseline(
    def: &MetricDef,
    row: &Value,
    context: &RunContext,
    baseline: Option<&Value>,
) -> Value {
    if def.source == "ingest:muse-plugin" {
        return json!({
            "comparable": false,
            "reason": "Muse plugin v1 records one supplied trial; baseline trend and efficacy comparisons are not defined",
        });
    }
    let Some(baseline) = baseline else {
        return json!({"comparable": false, "reason": "no baseline supplied"});
    };
    let base_row = baseline["metrics"].as_array().and_then(|rows| {
        rows.iter()
            .find(|r| r["id"].as_str() == Some(def.id.as_str()))
    });
    let Some(base_row) = base_row else {
        if population::is_case_rate(def) {
            return population::failure(
                "metric absent from baseline; case identity evidence is required",
            );
        }
        return json!({"comparable": false, "reason": "metric absent from baseline"});
    };
    if population::is_case_rate(def) {
        let matches = baseline["metrics"].as_array().map_or(0, |rows| {
            rows.iter().filter(|row| row["id"] == def.id).count()
        });
        if matches != 1 {
            return population::failure("duplicate baseline metric evidence");
        }
        return population::compare(def, row, base_row);
    }
    if def.source == "ingest:pilot-ranking" {
        if baseline["metrics"]
            .as_array()
            .is_some_and(|rows| rows.iter().filter(|r| r["id"] == def.id).count() != 1)
        {
            return json!({"comparable": false, "value": base_row["value"],
                "reason": "duplicate pilot ranking metric in baseline"});
        }
        return pilot_pairing::compare(def, row, base_row, context, baseline);
    }
    if def.source == "ingest:mutation-spot-check" {
        if !from_spot_check_v2(base_row) {
            return json!({
                "comparable": false,
                "value": base_row["value"],
                "reason": format!(
                    "baseline was not ingested from a {MUTATION_SPOT_CHECK_SCHEMA_VERSION} receipt"
                ),
            });
        }
        // A pooled rate over other repositories, revisions or cargo-mutants
        // runs is a different population, not a trend.
        let before = spot_check_population(base_row);
        let now = spot_check_population(row);
        // An unrecorded cargo-mutants version could hide an instrument
        // change, so it matches nothing, not even another unrecorded one.
        if before.is_none() || before != now || has_unknown_cargo_mutants_version(now.as_ref()) {
            return json!({
                "comparable": false,
                "value": base_row["value"],
                "reason": format!(
                    "baseline measured population {}; this run measured {}",
                    before.map_or_else(|| "unrecorded".to_string(), |p| p.to_string()),
                    now.map_or_else(|| "unrecorded".to_string(), |p| p.to_string()),
                ),
            });
        }
    }
    if def.id == "first_run.over_budget_steps" && !from_step_occurrence_grain(base_row) {
        return json!({
            "comparable": false,
            "value": base_row["value"],
            "reason": format!(
                "baseline counted breached metric rows, before the {FIRST_RUN_OVER_BUDGET_GRAIN} step-occurrence grain; re-run the first-run walk and record a new baseline to compare this metric"
            ),
        });
    }
    compare_sample_rows(def, row, base_row, context, baseline)
}

fn compare_sample_rows(
    def: &MetricDef,
    row: &Value,
    base_row: &Value,
    context: &RunContext,
    baseline: &Value,
) -> Value {
    // Samples with a repository are judged per repository below.
    let incomplete = |r: &Value| {
        r["samples"].as_array().is_some_and(|samples| {
            samples
                .iter()
                .any(|s| s["status"] == "incomplete" && s["repo"].is_null())
        })
    };
    // A run that stops completing is broken on every runner class, and its
    // elapsed time can look faster than the baseline, so check it first, per
    // repository as well as for the metric.
    let workloads = workloads::pair(def, row, base_row, context, baseline);
    let missing = missing_repos(row, base_row);
    let lost = repo_completion_losses(row, base_row, &workloads);
    let compiler_issue = (def.board == "speed" && def.source == "measured")
        .then(|| compiler::comparison_issue(context.rustc.as_deref(), baseline["rustc"].as_str()))
        .flatten();
    if !lost.is_empty() || (incomplete(row) && !incomplete(base_row)) {
        // Repositories that completed but got worse would otherwise be hidden
        // behind the lost completion; list them too where values compare.
        let mut lost = lost;
        if compiler_issue.is_none()
            && (!def.runner_dependent
                || baseline["runner_class"].as_str() == Some(context.runner_class.as_str()))
        {
            for regression in repo_regressions(def, row, base_row, &workloads) {
                if !lost.iter().any(|entry| entry["repo"] == regression["repo"]) {
                    lost.push(regression);
                }
            }
        }
        return workloads.retain_exclusions(json!({
            "comparable": true,
            "delta": Value::Null,
            "regressed": true,
            "reason": "a sample did not complete; no aggregate value comparison",
            "regressed_repos": lost,
            "missing_repos": missing,
            "recovered_repos": recovered_repos(row, base_row, &workloads),
        }));
    }
    if def.runner_dependent
        && baseline["runner_class"].as_str() != Some(context.runner_class.as_str())
    {
        return workloads.retain_exclusions(json!({
            "comparable": false,
            "value": base_row["value"],
            "reason": format!(
                "runner class differs (baseline `{}`, current `{}`)",
                baseline["runner_class"].as_str().unwrap_or("unknown"),
                context.runner_class
            ),
            "missing_repos": missing,
        }));
    }
    if let Some(reason) = compiler_issue {
        return workloads.retain_exclusions(json!({
            "comparable": false,
            "value": base_row["value"],
            "reason": reason,
            "missing_repos": missing,
        }));
    }
    let (values, new_repos) = match common_repo_worst(def, row, base_row, &workloads) {
        Some((pair, new_repos)) => (pair, new_repos),
        None if workloads.enforced() => (None, Vec::new()),
        None => (
            base_row["value"].as_f64().zip(row["value"].as_f64()),
            Vec::new(),
        ),
    };
    let recovered = recovered_repos(row, base_row, &workloads);
    let Some((base, current)) = values else {
        return workloads.retain_exclusions(json!({
            "comparable": false,
            "value": base_row["value"],
            "reason": if workloads.enforced() {
                "no repository with matching workload identity completed in both reports"
            } else if new_repos.is_empty() && recovered.is_empty() {
                "baseline or current value is missing"
            } else {
                "no repository completed in both reports"
            },
            "new_repos": new_repos,
            "missing_repos": missing,
            "recovered_repos": recovered,
        }));
    };
    let growth = pick_growth(def, row, base_row, &workloads);
    let allowed = allowed_worsening(def, base) + growth.unwrap_or(0.0);
    let by_repo = repo_regressions(def, row, base_row, &workloads);
    // Each repository's own verdict decides a growth-allowance metric: the
    // worst values compared above can come from different repositories.
    let aggregate_regressed =
        !(def.pick_growth_allowance && growth.is_some()) && worsening(def, base, current) > allowed;
    let regressed = aggregate_regressed || !by_repo.is_empty();
    let mut comparison = json!({
        "comparable": true,
        "value": base,
        "delta": round(current - base),
        "allowed_worsening": allowed,
        "regressed": regressed,
        "regressed_repos": by_repo,
        "new_repos": new_repos,
        "missing_repos": missing,
        "recovered_repos": recovered,
    });
    if aggregate_regressed {
        comparison["current"] = json!(current);
        if comparison["delta"] == 0.0 {
            comparison["delta"] = json!(current - base);
        }
    } else if regressed {
        comparison["reason"] = json!("a repository exceeded its own regression allowance");
    }
    workloads.retain_exclusions(comparison)
}

/// Repositories the baseline measured that this run has no value for. Their
/// absence cannot regress the aggregate, so they are listed instead of being
/// silently passed.
fn missing_repos(row: &Value, base_row: &Value) -> Vec<String> {
    let measured = |r: &Value| -> Vec<String> {
        r["samples"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| !s["value"].is_null())
            .filter_map(|s| s["repo"].as_str().map(str::to_string))
            .collect()
    };
    let now = measured(row);
    measured(base_row)
        .into_iter()
        .filter(|repo| !now.contains(repo))
        .collect()
}

fn status_counts(rows: &[&Value]) -> Value {
    let mut counts = BTreeMap::from([
        ("meets_target", 0_u64),
        ("partial", 0),
        ("below_target", 0),
        ("not_measured", 0),
        ("failed", 0),
        ("regressed", 0),
        ("comparison_failed", 0),
    ]);
    for row in rows {
        // Keep the metric's target judgment, but do not advertise an
        // incompletely measured cohort as wholly meeting its target.
        let status = if row["status"] == "meets_target" && partially_measured(row) {
            Some("partial")
        } else {
            row["status"].as_str()
        };
        if let Some(status) = status
            && let Some(slot) = counts.get_mut(status)
        {
            *slot += 1;
        }
        if row["baseline"]["regressed"].as_bool() == Some(true)
            && let Some(slot) = counts.get_mut("regressed")
        {
            *slot += 1;
        }
        if row["baseline"]["comparison_failed"] == true
            && let Some(slot) = counts.get_mut("comparison_failed")
        {
            *slot += 1;
        }
    }
    json!(counts)
}

/// The passing gate status for a run with no regression, failure or
/// ceiling breach. Plain `pass` requires the missing-evidence counts the
/// headline prints (`not_measured + uncompared`) to stay at or below half
/// of the selected metrics; past that threshold the pass rests on a
/// minority of the board and reads `pass_with_gaps`. Either status exits
/// zero: this names the evidence, it does not turn the regression gate
/// into a completeness gate.
pub(crate) fn gate_pass_status(total: u64, not_measured: u64, uncompared: u64) -> &'static str {
    if total > 0 && (not_measured + uncompared) * 2 > total {
        "pass_with_gaps"
    } else {
        "pass"
    }
}

fn board_status(counts: &Value) -> &'static str {
    let get = |key: &str| counts[key].as_u64().unwrap_or(0);
    if get("failed") > 0 || get("regressed") > 0 || get("comparison_failed") > 0 {
        "attention"
    } else if get("below_target") > 0 {
        "gaps"
    } else if get("partial") > 0 {
        "partial"
    } else if get("meets_target") == 0 {
        "not_measured"
    } else if get("not_measured") > 0 {
        "partial"
    } else {
        "meets_target"
    }
}

/// Completeness of the selected numeric measurement, independent of its target
/// or regression judgment. Older receipts may omit the optional partial flag.
pub(crate) fn partially_measured(metric: &Value) -> bool {
    metric["partial"] == true && metric["value"].as_f64().is_some()
}

fn repo_regression_message(repo: &Value) -> String {
    let id = repo["repo"].as_str().unwrap_or("?");
    if let Some(reason) = repo["reason"].as_str() {
        format!("{id}: {reason}")
    } else {
        format!(
            "{id}: baseline {} -> current {} (allowed worsening {})",
            repo["baseline"], repo["current"], repo["allowed_worsening"],
        )
    }
}

fn gate_failure_message(report: &Value) -> String {
    let header = match report["gate"]["failure_kind"].as_str() {
        Some(kind) => format!("dx-scoreboard gate failed ({kind}):"),
        None => "dx-scoreboard gate failed:".to_string(),
    };
    let mut lines = vec![header];
    for regression in report["gate"]["regressions"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let metric = regression["metric"].as_str().unwrap_or("?");
        if let Some(reason) = regression["reason"].as_str() {
            lines.push(format!("  regressed {metric}: {reason}"));
        } else {
            lines.push(format!(
                "  regressed {metric}: baseline {} -> current {} (allowed worsening {})",
                regression["baseline"], regression["current"], regression["allowed_worsening"],
            ));
        }
        for repo in regression["regressed_repos"]
            .as_array()
            .into_iter()
            .flatten()
        {
            lines.push(format!("    {}", repo_regression_message(repo)));
        }
    }
    for metric in report["gate"]["failed_instruments"]
        .as_array()
        .into_iter()
        .flatten()
    {
        lines.push(format!(
            "  instrument failed: {}",
            metric.as_str().unwrap_or("?")
        ));
    }
    for item in report["gate"]["failed_comparisons"]
        .as_array()
        .into_iter()
        .flatten()
    {
        lines.push(format!(
            "  comparison failed {}: {}",
            item["metric"].as_str().unwrap_or("?"),
            item["reason"].as_str().unwrap_or("missing evidence")
        ));
    }
    for breach in report["gate"]["ceiling_breaches"]
        .as_array()
        .into_iter()
        .flatten()
    {
        lines.push(format!(
            "  ceiling breached {} on {}: {}",
            breach["metric"].as_str().unwrap_or("?"),
            breach["repo"].as_str().unwrap_or("?"),
            breach["reason"].as_str().unwrap_or("?")
        ));
    }
    for board in report["gate"]["zero_evidence_boards"]
        .as_array()
        .into_iter()
        .flatten()
    {
        lines.push(format!(
            "  no measured evidence for board {}: no selected metric was measured this run or could be compared with the baseline",
            board.as_str().unwrap_or("?")
        ));
    }
    for item in report["gate"]["completeness_failures"]
        .as_array()
        .into_iter()
        .flatten()
    {
        lines.push(format!(
            "  completeness failed: {}",
            item.as_str().unwrap_or("incomplete evidence")
        ));
    }
    if report["gate"]["failure_kind"].as_str() == Some("rebaseline_required") {
        lines.push(
            "  action: re-baseline required (baseline is incompatible or missing population/grain identity; not a product regression)"
                .to_string(),
        );
    }
    lines.push("see target/ripr/reports/dx-scoreboard.md".to_string());
    lines.join("\n")
}

pub(crate) fn render_markdown(report: &Value) -> String {
    let mut out = String::new();
    out.push_str("# ripr developer-experience scoreboards\n\n");
    let rollup = &report["rollup"];
    let partial_count = rollup["partial"].as_u64().unwrap_or(0);
    let partial_note = if partial_count == 0 {
        String::new()
    } else {
        format!(", {partial_count} partially measured")
    };
    out.push_str(&format!(
        "Revision `{}` · {} · runner `{}` · {}\n\n",
        report["revision"].as_str().unwrap_or("unknown"),
        report["analyzer_version"].as_str().unwrap_or("unknown"),
        report["runner_class"].as_str().unwrap_or("unknown"),
        compiler::description(report["rustc"].as_str()),
    ));
    out.push_str(&format!(
        "**Rollup:** {} meet target{partial_note}, {} below target, {} not measured, {} failed, {} regressed, {} not compared. Gate: `{}`.\n\n",
        rollup["meets_target"],
        rollup["below_target"],
        rollup["not_measured"],
        rollup["failed"],
        rollup["regressed"],
        report["gate"]["counts"]["uncompared"],
        report["gate"]["status"].as_str().unwrap_or("not_run"),
    ));
    if let Some(kind) = report["gate"]["failure_kind"].as_str() {
        out.push_str(&format!("**Failure kind:** `{kind}`\n\n"));
    }
    for item in report["gate"]["completeness_failures"]
        .as_array()
        .into_iter()
        .flatten()
    {
        out.push_str(&format!(
            "\n**Completeness failed:** {}\n",
            item.as_str().unwrap_or("incomplete evidence")
        ));
    }
    let review = report["gate"]["review"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    for breach in report["gate"]["ceiling_breaches"]
        .as_array()
        .into_iter()
        .flatten()
    {
        out.push_str(&format!(
            "\n**Ceiling breached** `{}` on `{}`: {}\n",
            breach["metric"].as_str().unwrap_or("?"),
            breach["repo"].as_str().unwrap_or("?"),
            breach["reason"].as_str().unwrap_or("?")
        ));
    }
    for item in report["gate"]["failed_comparisons"]
        .as_array()
        .into_iter()
        .flatten()
    {
        out.push_str(&format!(
            "\n**Comparison failed** `{}`: {}\n",
            item["metric"].as_str().unwrap_or("?"),
            item["reason"].as_str().unwrap_or("missing evidence")
        ));
    }
    for board in report["gate"]["zero_evidence_boards"]
        .as_array()
        .into_iter()
        .flatten()
    {
        out.push_str(&format!(
            "\n**No measured evidence** for board `{}`: no selected metric was measured this run or could be compared with the baseline.\n",
            board.as_str().unwrap_or("?")
        ));
    }
    let uncompared = report["gate"]["uncompared"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if report["gate"]["enabled"] == true && !uncompared.is_empty() {
        out.push_str("**Not compared with the baseline (outside this gate run):**\n\n");
        for item in uncompared {
            out.push_str(&format!(
                "- `{}`: {}\n",
                item["metric"].as_str().unwrap_or("?"),
                item["reason"].as_str().unwrap_or("not compared"),
            ));
        }
        out.push('\n');
    }
    if !review.is_empty() {
        out.push_str("**For review (does not fail the gate):**\n\n");
        for item in review {
            let change = &item["change"];
            // Show the evidence when it changed, else the values that moved.
            let (before, after) = if change["baseline"] == change["current"] {
                (&change["baseline_values"], &change["current_values"])
            } else {
                (&change["baseline"], &change["current"])
            };
            out.push_str(&format!(
                "- `{}` changed: baseline {before} → current {after}\n",
                item["metric"].as_str().unwrap_or("?"),
            ));
        }
        out.push('\n');
    }
    if partial_count > 0 {
        out.push_str("| Board | Status | Meets | Partial | Below | Not measured |\n|---|---|---:|---:|---:|---:|\n");
    } else {
        out.push_str(
            "| Board | Status | Meets | Below | Not measured |\n|---|---|---:|---:|---:|\n",
        );
    }
    for board in report["boards"].as_array().into_iter().flatten() {
        let partial_cell = if partial_count > 0 {
            format!(" {} |", board["counts"]["partial"].as_u64().unwrap_or(0))
        } else {
            String::new()
        };
        out.push_str(&format!(
            "| {} | {} | {} |{partial_cell} {} | {} |\n",
            board["id"].as_str().unwrap_or("?"),
            board["status"].as_str().unwrap_or("?"),
            board["counts"]["meets_target"],
            board["counts"]["below_target"],
            board["counts"]["not_measured"],
        ));
    }
    let repos: Vec<&Value> = report["repos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|repo| repo["status"].as_str() != Some("not_measured"))
        .collect();
    if !repos.is_empty() {
        out.push_str("\n## By repository\n\n| Repository | Metric | Value | Target | Status |\n|---|---|---:|---:|---|\n");
        for repo in repos {
            for metric in repo["metrics"].as_array().into_iter().flatten() {
                out.push_str(&format!(
                    "| {} | `{}` | {} | {} | {} |\n",
                    repo["id"].as_str().unwrap_or("?"),
                    metric["metric"].as_str().unwrap_or("?"),
                    display_value(&metric["value"]),
                    display_value(&metric["target"]),
                    metric["status"].as_str().unwrap_or("?"),
                ));
            }
        }
    }
    for board in report["boards"].as_array().into_iter().flatten() {
        let id = board["id"].as_str().unwrap_or("?");
        out.push_str(&format!("\n## {id}\n\n"));
        out.push_str("| Metric | Value | Target | Status | Baseline |\n|---|---:|---:|---|---|\n");
        for metric in report["metrics"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["board"].as_str() == Some(id))
        {
            out.push_str(&format!(
                "| {} (`{}`) | {} | {} {} | {} | {} |\n",
                metric["title"].as_str().unwrap_or("?"),
                metric["id"].as_str().unwrap_or("?"),
                display_value(&metric["value"]),
                comparator(metric),
                display_value(&metric["target"]),
                display_status(metric),
                baseline_cell(&metric["baseline"]),
            ));
        }
        for metric in report["metrics"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["board"].as_str() == Some(id))
        {
            let samples = metric["samples"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let reason = metric["reason"].as_str();
            if samples.is_empty() && reason.is_none() {
                continue;
            }
            out.push_str(&format!(
                "\n`{}` ({}):\n",
                metric["id"].as_str().unwrap_or("?"),
                metric["unit"].as_str().unwrap_or("")
            ));
            if let Some(reason) = reason
                && samples.is_empty()
            {
                out.push_str(&format!("- not measured: {reason}\n"));
            }
            for sample in samples {
                out.push_str(&format!(
                    "- {}: {} ({}) {}\n",
                    sample["repo"].as_str().unwrap_or("all"),
                    display_value(&sample["value"]),
                    sample["status"].as_str().unwrap_or("?"),
                    sample["detail"].as_str().unwrap_or(""),
                ));
            }
        }
    }
    out.push_str(&format!(
        "\n## Claim boundary\n\n{}\n",
        report["claim_boundary"].as_str().unwrap_or("")
    ));
    out
}

fn comparator(metric: &Value) -> &'static str {
    if metric["direction"].as_str() == Some("higher_is_better") {
        "≥"
    } else {
        "≤"
    }
}

fn display_status(metric: &Value) -> String {
    let status = metric["status"].as_str().unwrap_or("?");
    if partially_measured(metric) {
        format!("{status} (partially measured)")
    } else {
        status.to_string()
    }
}

fn display_value(value: &Value) -> String {
    match value {
        Value::Null => "—".to_string(),
        Value::Number(number) => match number.as_f64() {
            Some(n) if n.abs() >= 10.0 || n.fract().abs() < f64::EPSILON => format!("{n:.0}"),
            Some(n) => format!("{n:.3}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string(),
            None => number.to_string(),
        },
        other => other.to_string(),
    }
}

/// `; <label>: a, b` for the repositories a baseline comparison lists under
/// `key`, or nothing when it lists none.
fn repo_note(baseline: &Value, key: &str, label: &str) -> String {
    let repos: Vec<&str> = baseline[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if repos.is_empty() {
        String::new()
    } else {
        format!("; {label}: {}", repos.join(", "))
    }
}

fn ratio_text(value: &Value) -> String {
    format!(
        "{}/{}",
        value["numerator"].as_u64().unwrap_or_default(),
        value["denominator"].as_u64().unwrap_or_default()
    )
}

fn segment_lines(baseline: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    for dimension in [
        "origin",
        "classification_cluster",
        "stop_reason_cluster",
        "origin_stop_reason_cluster",
    ] {
        let Some(segments) = baseline["segments"][dimension].as_object() else {
            continue;
        };
        for (name, segment) in segments {
            lines.push(format!(
                "{dimension} {name}: common {} → {}; added {}; removed {}",
                ratio_text(&segment["common"]["baseline"]),
                ratio_text(&segment["common"]["current"]),
                ratio_text(&segment["added"]),
                ratio_text(&segment["removed"]),
            ));
        }
    }
    lines
}

fn baseline_cell(baseline: &Value) -> String {
    if !baseline["common"].is_null() {
        let mut cell = format!(
            "common {} cases: {}/{} → {}/{} {}; added {} ({}/{}), removed {}, changed definitions {}",
            baseline["common"]["cases_total"],
            baseline["common"]["baseline"]["numerator"],
            baseline["common"]["baseline"]["denominator"],
            baseline["common"]["current"]["numerator"],
            baseline["common"]["current"]["denominator"],
            if baseline["comparable"] != true {
                baseline["reason"]
                    .as_str()
                    .unwrap_or("comparison failed")
                    .to_string()
            } else if baseline["regressed"] == true {
                format!(
                    "**regressed** (allowed worsening {})",
                    baseline["allowed_worsening"]
                )
            } else {
                "ok".to_string()
            },
            baseline["new_cases"].as_array().map_or(0, Vec::len),
            baseline["added"]["numerator"],
            baseline["added"]["denominator"],
            baseline["removed_cases"].as_array().map_or(0, Vec::len),
            baseline["changed_definitions"]
                .as_array()
                .map_or(0, Vec::len)
        );
        for line in segment_lines(baseline) {
            cell.push_str("<br>");
            cell.push_str(&line);
        }
        return cell;
    }
    if baseline["comparable"].as_bool() == Some(true) {
        let verdict = if baseline["regressed"].as_bool() == Some(true) {
            "**regressed**"
        } else if baseline["worse"].as_bool() == Some(true) {
            "worse, for review"
        } else {
            "ok"
        };
        let new_note = repo_note(baseline, "new_repos", "not in baseline")
            + &repo_note(baseline, "recovered_repos", "completed again")
            + &workloads::comparison_note(baseline);
        let base = display_value(&baseline["value"]);
        let mut summary = if let Some(reason) = baseline["reason"].as_str() {
            reason.to_owned()
        } else if baseline["current"].is_number() && base == display_value(&baseline["current"]) {
            format!(
                "{} → {} (allowed worsening {}) {verdict}",
                baseline["value"], baseline["current"], baseline["allowed_worsening"]
            )
        } else {
            format!("{base} (Δ {}) {verdict}", display_value(&baseline["delta"]))
        };
        for repo in baseline["regressed_repos"].as_array().into_iter().flatten() {
            summary.push_str("; ");
            summary.push_str(&repo_regression_message(repo));
        }
        summary + &new_note
    } else {
        baseline["reason"]
            .as_str()
            .unwrap_or("not compared")
            .to_string()
            + &repo_note(baseline, "new_repos", "not in baseline")
            + &repo_note(baseline, "recovered_repos", "completed again")
            + &workloads::comparison_note(baseline)
    }
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|err| format!("read {}: {err}", path.display()))?;
    serde_json::from_str(&text).map_err(|err| format!("parse {}: {err}", path.display()))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod population_tests;

#[cfg(test)]
mod eval_guard_tests {
    use super::*;

    fn test_metric(id: &str, board: &str, source: &str) -> MetricDef {
        MetricDef {
            id: id.to_string(),
            board: board.to_string(),
            title: id.to_string(),
            unit: "ms".to_string(),
            direction: "lower_is_better".to_string(),
            target: 100.0,
            regression_pct: 10.0,
            regression_floor: 5.0,
            runner_dependent: false,
            source: source.to_string(),
            per_repo: false,
            pending_reason: None,
            review_on_change: false,
            regression_additive: false,
            pick_growth_allowance: false,
        }
    }

    fn test_config(metrics: Vec<MetricDef>) -> Config {
        Config {
            schema_version: CONFIG_SCHEMA_VERSION.to_string(),
            corpus_manifest: None,
            corpus_version: None,
            corpus: Vec::new(),
            metric: metrics,
            size_tier: Vec::new(),
        }
    }

    fn test_context() -> RunContext {
        RunContext {
            revision: "rev-now".to_string(),
            analyzer_version: "0.11.0".to_string(),
            runner_class: "linux-x64".to_string(),
            // Both sides of these completeness controls use the same compiler.
            rustc: Some("rustc-v1|1.95.0|59807616e1fa2540724bfbac14d7976d7e4a3860|x86_64-unknown-linux-gnu|22.1.2".to_string()),
            binary: "ripr".to_string(),
            corpus: Vec::new(),
        }
    }

    #[test]
    fn parse_options_accepts_strict_completeness() -> Result<(), String> {
        let parsed = parse_options(&["--strict-completeness".to_string()])?;
        assert!(parsed.strict_completeness);
        let default_parsed = parse_options(&[])?;
        assert!(!default_parsed.strict_completeness);
        Ok(())
    }

    #[test]
    fn strict_completeness_fails_closed_on_not_measured_partial_and_uncompared() {
        let m1 = test_metric("speed.a", "speed", "measured");
        let mut m2 = test_metric("speed.b", "speed", "measured");
        m2.per_repo = true;
        let config = test_config(vec![m1, m2]);
        let boards = vec!["speed".to_string()];
        let context = test_context();

        // 1. not_measured fails under --strict-completeness even without --gate.
        let one_measured = vec![Sample {
            metric: "speed.a".to_string(),
            repo: None,
            outcome: SampleOutcome::Value(50.0),
            detail: "ok".to_string(),
        }];
        let baseline = build_report(&config, &boards, &one_measured, &context, None, false);
        let non_strict = build_report_with_options(
            &config,
            &boards,
            &one_measured,
            &context,
            Some(&baseline),
            true,
            false,
        );
        assert_eq!(non_strict["gate"]["status"], "pass");
        let strict_not_measured = build_report_with_options(
            &config,
            &boards,
            &one_measured,
            &context,
            Some(&baseline),
            false,
            true,
        );
        assert_eq!(strict_not_measured["gate"]["status"], "fail");
        assert_eq!(
            strict_not_measured["gate"]["failure_kind"],
            "completeness_failed"
        );
        assert!(gate_failure_message(&strict_not_measured).contains("completeness failed"));

        // 2. partially measured metric fails under --strict-completeness.
        let partial_samples = vec![
            Sample {
                metric: "speed.a".to_string(),
                repo: None,
                outcome: SampleOutcome::Value(50.0),
                detail: "ok".to_string(),
            },
            Sample {
                metric: "speed.b".to_string(),
                repo: Some(SampleRepo::named("repo-1")),
                outcome: SampleOutcome::Value(50.0),
                detail: "ok".to_string(),
            },
            Sample {
                metric: "speed.b".to_string(),
                repo: Some(SampleRepo::named("repo-2")),
                outcome: SampleOutcome::NotMeasured,
                detail: "missing".to_string(),
            },
        ];
        let strict_partial = build_report_with_options(
            &config,
            &boards,
            &partial_samples,
            &context,
            None,
            false,
            true,
        );
        assert_eq!(strict_partial["gate"]["status"], "fail");
        assert_eq!(
            strict_partial["gate"]["failure_kind"],
            "completeness_failed"
        );

        // 2b. below_target partially measured metric also fails under --strict-completeness.
        let below_target_partial = vec![
            Sample {
                metric: "speed.a".to_string(),
                repo: None,
                outcome: SampleOutcome::Value(50.0),
                detail: "ok".to_string(),
            },
            Sample {
                metric: "speed.b".to_string(),
                repo: Some(SampleRepo::named("repo-1")),
                outcome: SampleOutcome::Value(150.0),
                detail: "below target".to_string(),
            },
            Sample {
                metric: "speed.b".to_string(),
                repo: Some(SampleRepo::named("repo-2")),
                outcome: SampleOutcome::NotMeasured,
                detail: "missing".to_string(),
            },
        ];
        let strict_below_partial = build_report_with_options(
            &config,
            &boards,
            &below_target_partial,
            &context,
            None,
            false,
            true,
        );
        assert_eq!(strict_below_partial["gate"]["status"], "fail");
        assert_eq!(
            strict_below_partial["gate"]["failure_kind"],
            "completeness_failed"
        );

        // 3. Complete + comparable passes under --strict-completeness.
        let complete_config = test_config(vec![
            test_metric("speed.a", "speed", "measured"),
            test_metric("speed.b", "speed", "measured"),
        ]);
        let complete_samples = vec![
            Sample {
                metric: "speed.a".to_string(),
                repo: None,
                outcome: SampleOutcome::Value(50.0),
                detail: "ok".to_string(),
            },
            Sample {
                metric: "speed.b".to_string(),
                repo: None,
                outcome: SampleOutcome::Value(50.0),
                detail: "ok".to_string(),
            },
        ];
        let full_baseline = build_report(
            &complete_config,
            &boards,
            &complete_samples,
            &context,
            None,
            false,
        );
        let strict_pass = build_report_with_options(
            &complete_config,
            &boards,
            &complete_samples,
            &context,
            Some(&full_baseline),
            true,
            true,
        );
        assert_eq!(
            strict_pass["gate"]["status"], "pass",
            "{}",
            strict_pass["gate"]
        );
        assert!(strict_pass["gate"]["failure_kind"].is_null());
    }

    #[test]
    fn distinguishes_rebaseline_required_from_regression() {
        let mut case_metric = test_metric(
            "trust.abstention",
            "trust",
            "verdict-corpus:fixtures/corpus.json#abstention_rate",
        );
        case_metric.direction = "higher_is_better".to_string();
        case_metric.target = 0.8;
        let speed_metric = test_metric("speed.a", "speed", "measured");
        let config = test_config(vec![case_metric, speed_metric]);
        let boards = vec!["trust".to_string(), "speed".to_string()];
        let context = test_context();

        let base_samples = vec![
            Sample {
                metric: "trust.abstention".to_string(),
                repo: None,
                outcome: SampleOutcome::Corpus(population::Population {
                    schema_version: population::SCHEMA.to_string(),
                    rate: "abstention_rate".to_string(),
                    cases: vec![population::Contribution {
                        case_id: "c1".to_string(),
                        definition_sha256: "a".repeat(64),
                        numerator: 1,
                        denominator: 1,
                        origin: None,
                        truth: None,
                        outcome: None,
                        abstention_expected: None,
                        classification_cluster: None,
                        stop_reasons: None,
                    }],
                }),
                detail: "ok".to_string(),
            },
            Sample {
                metric: "speed.a".to_string(),
                repo: None,
                outcome: SampleOutcome::Value(50.0),
                detail: "ok".to_string(),
            },
        ];
        let baseline = build_report(&config, &boards, &base_samples, &context, None, false);

        // Changed case definition with no common unchanged cases => rebaseline_required, not regression.
        let changed_def_samples = vec![
            Sample {
                metric: "trust.abstention".to_string(),
                repo: None,
                outcome: SampleOutcome::Corpus(population::Population {
                    schema_version: population::SCHEMA.to_string(),
                    rate: "abstention_rate".to_string(),
                    cases: vec![population::Contribution {
                        case_id: "c1".to_string(),
                        definition_sha256: "b".repeat(64),
                        numerator: 1,
                        denominator: 1,
                        origin: None,
                        truth: None,
                        outcome: None,
                        abstention_expected: None,
                        classification_cluster: None,
                        stop_reasons: None,
                    }],
                }),
                detail: "ok".to_string(),
            },
            Sample {
                metric: "speed.a".to_string(),
                repo: None,
                outcome: SampleOutcome::Value(50.0),
                detail: "ok".to_string(),
            },
        ];
        let rebaseline_report = build_report(
            &config,
            &boards,
            &changed_def_samples,
            &context,
            Some(&baseline),
            true,
        );
        assert_eq!(rebaseline_report["gate"]["status"], "fail");
        assert_eq!(
            rebaseline_report["gate"]["failure_kind"],
            "rebaseline_required"
        );
        assert!(
            rebaseline_report["gate"]["regressions"]
                .as_array()
                .is_some_and(Vec::is_empty)
        );
        assert!(
            rebaseline_report["gate"]["rebaseline_required"]
                .as_array()
                .is_some_and(|items| items.len() == 1)
        );
        let msg = gate_failure_message(&rebaseline_report);
        assert!(msg.contains("rebaseline_required"), "{msg}");
        assert!(msg.contains("comparison failed trust.abstention"), "{msg}");

        // Actual speed regression with unchanged case definition => regression.
        let regressed_samples = vec![
            base_samples[0].clone(),
            Sample {
                metric: "speed.a".to_string(),
                repo: None,
                outcome: SampleOutcome::Value(90.0),
                detail: "slower".to_string(),
            },
        ];
        let regression_report = build_report(
            &config,
            &boards,
            &regressed_samples,
            &context,
            Some(&baseline),
            true,
        );
        assert_eq!(regression_report["gate"]["status"], "fail");
        assert_eq!(regression_report["gate"]["failure_kind"], "regression");
        assert!(
            regression_report["gate"]["regressions"]
                .as_array()
                .is_some_and(|items| items.len() == 1)
        );
        assert!(
            regression_report["gate"]["rebaseline_required"]
                .as_array()
                .is_some_and(Vec::is_empty)
        );
        assert!(gate_failure_message(&regression_report).contains("regression"));

        // Current-run missing case population => comparison_failed, not rebaseline_required.
        let missing_current_samples = vec![
            Sample {
                metric: "trust.abstention".to_string(),
                repo: None,
                outcome: SampleOutcome::NotMeasured,
                detail: "missing current receipt".to_string(),
            },
            base_samples[1].clone(),
        ];
        let current_failed_report = build_report(
            &config,
            &boards,
            &missing_current_samples,
            &context,
            Some(&baseline),
            true,
        );
        assert_eq!(current_failed_report["gate"]["status"], "fail");
        assert_eq!(
            current_failed_report["gate"]["failure_kind"],
            "comparison_failed"
        );
        assert!(
            current_failed_report["gate"]["rebaseline_required"]
                .as_array()
                .is_some_and(Vec::is_empty)
        );
    }
}
