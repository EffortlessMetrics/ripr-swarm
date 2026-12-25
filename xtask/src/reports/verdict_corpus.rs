//! Labeled Rust verdict corpus (RIPR-SPEC-0219).
//!
//! Each case pairs a one-line edit in a pinned real crate with a runtime truth
//! label: the edited behavior was mutated and the crate's own test suite was
//! run against every mutant. The harness re-runs `ripr check` on the retained
//! upstream excerpt, projects the anchored findings to one verdict, and scores
//! it against that label. It reports false-verdict and contradiction rates; it
//! does not run mutation testing, and its rates describe this corpus only.

use super::fixtures::{ripr_fixture_binary, ripr_perl_fixture_binary};
use super::mutation_spot_check::analyzer_version;
use crate::normalize_path;
use crate::run::run_output_owned_with_envs;
use coverage::{Ledger, SpecExampleCoverage, SpecExamples};
use oracle::{ExpectedOracle, OracleAccuracy, OracleRow};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const CORPUS_DIR: &str = "fixtures/rust-verdict-corpus";
const CORPUS_SCHEMA: &str = "ripr_verdict_corpus.v1";
const REPORT_SCHEMA: &str = "ripr_verdict_corpus_report.v1";
const DEFAULT_OUT: &str = "target/ripr/reports/verdict-corpus";
const WORK_ROOT: &str = "target/ripr/verdict-corpus";
const CACHE_ENV: &str = "RIPR_CACHE_DIR";

/// The loaded corpus. On disk, `corpus.json` holds only the header below;
/// each subject is `subjects/<subject_id>.json` beside its retained files and
/// each case is `cases/<case_id>.json` beside its diff. Parallel PRs that add
/// cases or subjects therefore add files instead of appending to one shared
/// array, and no corpus-wide version line needs a bump.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Corpus {
    pub(crate) schema_version: String,
    pub(crate) kind: String,
    pub(crate) spec: String,
    pub(crate) description: String,
    pub(crate) label_method: String,
    pub(crate) verdict_projection: String,
    pub(crate) non_claims: Vec<String>,
    /// The pinned program that wrote every case's fact packet. Required for
    /// a Perl corpus and refused in every other (RIPR-SPEC-0245).
    #[serde(default)]
    pub(crate) fact_producer: Option<FactProducer>,
    pub(crate) subjects: Vec<Subject>,
    pub(crate) cases: Vec<Case>,
}

/// What `corpus.json` holds. `split` writes it in this field order.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CorpusHeader {
    schema_version: String,
    kind: String,
    spec: String,
    description: String,
    label_method: String,
    verdict_projection: String,
    non_claims: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fact_producer: Option<FactProducer>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct FactProducer {
    pub(crate) name: String,
    pub(crate) repository: String,
    pub(crate) commit: String,
    pub(crate) command: String,
}

/// A case's committed fact packet, passed to `ripr check --perl-facts`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PerlFacts {
    pub(crate) packet: String,
    pub(crate) sha256: String,
    pub(crate) provenance: PacketProvenance,
    /// What was changed in an edited packet, in words a reviewer can check
    /// against the packet diff. Absent for a producer packet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) edits: Option<String>,
}

/// Where a case's packet came from. A producer packet is the pinned
/// producer's output byte for byte; an edited packet is a producer packet
/// with named facts changed, to reach a packet shape a spec defines that the
/// producer does not emit today. The report keeps their rates apart.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PacketProvenance {
    Producer,
    EditedProducer,
}

impl PacketProvenance {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Producer => "producer",
            Self::EditedProducer => "edited_producer",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Subject {
    pub(crate) subject_id: String,
    #[serde(default, skip_serializing_if = "SubjectOrigin::is_upstream")]
    pub(crate) origin: SubjectOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) upstream: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) commit: Option<String>,
    pub(crate) version_label: String,
    pub(crate) license: String,
    pub(crate) shared_corpus: Option<SharedCorpusRef>,
    pub(crate) retained_files: Vec<RetainedFile>,
}

/// Where a subject's code comes from. An upstream subject is a byte-identical
/// excerpt of a pinned public crate; an authored subject is a small crate
/// written for this corpus to cover a cell the upstream cases leave empty.
/// Both carry runtime truth. The report keeps their rates apart so authored
/// cases, chosen to fill cells, never stand in for real-world rates.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SubjectOrigin {
    #[default]
    Upstream,
    Authored,
}

impl SubjectOrigin {
    fn is_upstream(&self) -> bool {
        *self == SubjectOrigin::Upstream
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            SubjectOrigin::Upstream => "upstream",
            SubjectOrigin::Authored => "authored",
        }
    }
}

/// Authored subjects are this repository's own code, under its license.
pub(crate) const AUTHORED_LICENSE: &str = "MIT OR Apache-2.0";
/// Authored subject ids carry this prefix, and upstream ids may not, so
/// relabeling a vendored excerpt as authored changes its id and every case
/// that names it, which review sees.
pub(crate) const AUTHORED_PREFIX: &str = "authored-";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SharedCorpusRef {
    pub(crate) manifest: String,
    pub(crate) corpus_version: String,
    pub(crate) repo_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RetainedFile {
    pub(crate) path: String,
    pub(crate) sha256: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Case {
    pub(crate) case_id: String,
    pub(crate) subject_id: String,
    pub(crate) diff: String,
    pub(crate) anchor: Anchor,
    pub(crate) edit_kind: EditKind,
    pub(crate) behavior_family: String,
    pub(crate) test_shape: String,
    pub(crate) hard_case: Option<String>,
    pub(crate) truth: Truth,
    pub(crate) expected: Expected,
    pub(crate) reasoning: String,
    pub(crate) labeling_observation: LabelingObservation,
    /// Numbered spec acceptance examples this case labels, as
    /// `RIPR-SPEC-NNNN#K` (see `verdict_corpus_coverage.rs`). Omitted when
    /// empty so split records round-trip (`split_moves_..._without_loss`
    /// compares untyped values, where a missing key differs from `[]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) spec_examples: Vec<String>,
    /// Coverage axes this case counts toward (`[[axis]]` in
    /// `spec-coverage.toml`): the sides of the Rust language and test
    /// ecosystem the corpus is held to cover, apart from spec examples.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) axes: Vec<String>,
    /// The fact packet ripr reads for a Perl case; absent elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) perl_facts: Option<PerlFacts>,
    /// The related-test oracle kind and strength a spec adopts for this case
    /// (see `verdict_corpus_oracle.rs`); scored apart from the verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) expected_oracle: Option<ExpectedOracle>,
    /// Pin limit kinds and missing discriminator values even when a change
    /// to this evidence would leave the class and verdict alone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) record_evidence: bool,
    /// Compare the reach claim with its summary and related-test count.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) record_reach: bool,
}

/// What ripr said when the case was labeled, on the full pinned checkout and
/// on the retained excerpt. Matching excerpt and full-checkout findings is
/// what lets the excerpt stand in for the repository.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LabelingObservation {
    pub(crate) ripr_commit: String,
    pub(crate) full_checkout_verdict: Verdict,
    pub(crate) full_checkout_classifications: Vec<String>,
    pub(crate) excerpt_parity: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Anchor {
    pub(crate) file: String,
    pub(crate) line: usize,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EditKind {
    /// Same behavior, rewritten; mutants of the rewritten expression carry truth.
    BehaviorPreservingRewrite,
    /// The edit itself changes behavior and is its own mutant.
    BehaviorChange,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Truth {
    pub(crate) state: TruthState,
    pub(crate) method: String,
    pub(crate) test_command: String,
    pub(crate) toolchain: String,
    pub(crate) mutants: Vec<Mutant>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TruthState {
    Discriminated,
    PartiallyDiscriminated,
    NotDiscriminated,
}

impl TruthState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Discriminated => "discriminated",
            Self::PartiallyDiscriminated => "partially_discriminated",
            Self::NotDiscriminated => "not_discriminated",
        }
    }

    /// The only verdicts a label may name for this truth. Labels restate the
    /// table so a reader sees it per case; the validator rejects any drift.
    fn ideal(self) -> Verdict {
        match self {
            Self::Discriminated => Verdict::Credited,
            Self::PartiallyDiscriminated | Self::NotDiscriminated => Verdict::Gap,
        }
    }

    fn acceptable(self) -> &'static [Verdict] {
        match self {
            Self::Discriminated => &[Verdict::Credited, Verdict::Limited, Verdict::Silent],
            Self::PartiallyDiscriminated | Self::NotDiscriminated => {
                &[Verdict::Gap, Verdict::Limited]
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Mutant {
    pub(crate) replacement: String,
    /// The anchor line, trimmed, with this mutant applied: what
    /// `verdict-corpus relabel` writes over the edited anchor to replay it.
    /// Empty removes the statement. Required for a behavior-preserving
    /// rewrite; absent for a behavior change, whose mutant is the edit.
    #[serde(default)]
    pub(crate) mutated_line: Option<String>,
    pub(crate) outcome: MutantOutcome,
    /// Omitted on older labels: a failed command named its failing test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) kill_kind: Option<KillKind>,
    pub(crate) failing_test: Option<String>,
    pub(crate) equivalence_review: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum KillKind {
    Test,
    Process,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MutantOutcome {
    TestsFailed,
    TestsPassed,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Expected {
    pub(crate) ideal_verdict: Verdict,
    pub(crate) acceptable_verdicts: Vec<Verdict>,
}

/// One verdict per case, projected from the anchored candidate-current
/// findings the same way the human "Start here" triage reads a finding
/// (`crates/ripr/src/output/human/triage.rs`): `exposed` credits a
/// discriminator, a named static limitation or an unknown/no-path class
/// limits, and any other class routes a gap.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Verdict {
    Credited,
    Gap,
    Limited,
    Silent,
}

impl Verdict {
    fn as_str(self) -> &'static str {
        match self {
            Self::Credited => "credited",
            Self::Gap => "gap",
            Self::Limited => "limited",
            Self::Silent => "silent",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Ideal,
    Abstained,
    FalseActionable,
    FalseExposed,
    FalseSilent,
}

impl Outcome {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ideal => "ideal",
            Self::Abstained => "abstained",
            Self::FalseActionable => "false_actionable",
            Self::FalseExposed => "false_exposed",
            Self::FalseSilent => "false_silent",
        }
    }
}

pub(crate) fn score(truth: TruthState, observed: Verdict) -> Outcome {
    if observed == truth.ideal() {
        return Outcome::Ideal;
    }
    if truth.acceptable().contains(&observed) {
        return Outcome::Abstained;
    }
    match (truth, observed) {
        (TruthState::Discriminated, _) => Outcome::FalseActionable,
        (_, Verdict::Credited) => Outcome::FalseExposed,
        _ => Outcome::FalseSilent,
    }
}

/// Reach-summary suffix `ripr` writes for a workspace-unreferenced owner; the
/// classifier owns the wording (`UNREFERENCED_IN_WORKSPACE`).
const UNREFERENCED_IN_WORKSPACE: &str = "(unreferenced in workspace)";

pub(crate) fn finding_verdict(finding: &Value) -> Verdict {
    let class = finding
        .get("classification")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if class == "exposed" {
        return Verdict::Credited;
    }
    let named_limit = finding
        .get("static_limit_kind")
        .is_some_and(|kind| !kind.is_null());
    // RIPR-SPEC-0219: `no_static_path` on an owner the workspace never names
    // (`(unreferenced in workspace)` on the reach stage, only set when no
    // caller, alias, doctest, macro block or language dispatch can run it
    // unseen) is a plain missing test, so it reads as a gap. A named limit
    // still wins.
    if class == "no_static_path"
        && !named_limit
        && finding
            .pointer("/ripr/reach/summary")
            .and_then(Value::as_str)
            .is_some_and(|summary| summary.ends_with(UNREFERENCED_IN_WORKSPACE))
    {
        return Verdict::Gap;
    }
    if named_limit
        || matches!(
            class,
            "no_static_path" | "infection_unknown" | "propagation_unknown" | "static_unknown"
        )
    {
        return Verdict::Limited;
    }
    Verdict::Gap
}

fn probe_file(finding: &Value) -> String {
    let file = finding
        .pointer("/probe/file")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .replace('\\', "/");
    file.strip_prefix("./").unwrap_or(&file).to_string()
}

/// `packet_driven` is true for a case ripr analyzes from a fact packet.
fn is_candidate_current(finding: &Value, packet_driven: bool) -> bool {
    match finding.get("source_currentness").and_then(Value::as_str) {
        Some("candidate_current") => true,
        // ripr resolves Perl currentness only when the packet's change range
        // meets a diff line on SPEC-0064's one-based reading (#6586); the
        // pinned producer writes zero-based lines (#3221), so its findings
        // stay the explicit unknown `unresolved_subject`. Counting them is
        // this corpus's projection for packet cases, not a currentness claim.
        Some("unresolved_subject") => packet_driven,
        _ => false,
    }
}

/// The binding a changed `let` line declares, when the anchor is one.
/// RIPR-SPEC-0157 moves the probe for a changed single-line `let` to the
/// predicate that uses the binding, so the verdict for that edit sits on the
/// use line, not on the anchor.
/// Patterns (`let Some(x)`, `let Foo { x }`, `let (a, b)`), `ref` and raw
/// identifiers fail closed: only a plain identifier followed by a type, an
/// initializer or the end of the statement names a binding.
pub(crate) fn declared_binding(line: &str) -> Option<String> {
    let rest = line.trim_start().strip_prefix("let ")?.trim_start();
    let rest = rest.strip_prefix("mut ").unwrap_or(rest).trim_start();
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let after = rest[name.len()..].trim_start();
    let plain = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name != "ref"
        && name != "mut"
        && after.starts_with(['=', ':', ';'])
        && !after.starts_with("==");
    plain.then_some(name)
}

/// The initializer of a `let` statement: the text after the first `=` outside
/// the type's angle brackets. Everything before the assignment is pattern and
/// type, where `<` and `>` only bracket generics (`->` aside), so neither an
/// associated-type binding (`Item = u32`), an unspaced `Option<usize>=`, nor
/// an `=` inside the initializer splits it.
fn let_initializer(statement: &str) -> Option<&str> {
    let bytes = statement.as_bytes();
    let mut depth = 0usize;
    let mut at = None;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'<' => depth += 1,
            b'>' if i.checked_sub(1).map(|j| bytes[j]) != Some(b'-') => {
                depth = depth.saturating_sub(1)
            }
            b'=' if depth == 0 => {
                at = Some(i);
                break;
            }
            _ => {}
        }
    }
    let init = statement[at? + 1..].trim_start();
    (!init.is_empty()).then_some(init)
}

/// Whether `evidence` is ripr's retarget relation for the `let` on the
/// anchor line: same binding, and the relation's new initializer is the
/// anchor statement's initializer, so a same-named `let` elsewhere in the
/// diff is not followed. The relation does not escape backticks, so the
/// anchor statement's initializer is matched against the evidence rather
/// than parsed out of it.
fn is_anchor_relation(evidence: &str, anchor_line: &str, binding: &str) -> bool {
    let prefix = format!("binding_predicate_relation: changed binding `{binding}` initializer ");
    let Some(rest) = evidence.strip_prefix(&prefix) else {
        return false;
    };
    let statement = anchor_line.trim().trim_end_matches(';').trim_end();
    let Some(init) = let_initializer(statement) else {
        return false;
    };
    // The producer writes `` `OLD` -> `NEW` `` when the probe carries a
    // distinct old initializer and `` `NEW` `` alone otherwise.
    let tail = format!("`{init}` flows into ");
    rest.starts_with(&tail)
        || rest
            .split_once(&format!("-> {tail}"))
            .is_some_and(|(old, _)| old.starts_with('`') && old.ends_with("` "))
}

/// Findings that speak for the anchored line on the candidate side. Base-side
/// evidence for a removed line is never a candidate verdict. For a `let`
/// anchor this includes the findings ripr retargeted
/// from it (RIPR-SPEC-0157): candidate-current findings in the anchor file
/// whose evidence carries the spec's `binding_predicate_relation` line for
/// this binding and this initializer. Following ripr's own relation keeps a
/// retargeted probe from scoring as silent on the anchor without
/// hand-editing the anchor line. This couples the projection to the wording
/// of that evidence line (`analysis/language/rust/probes.rs`); a wording
/// change stops the following, and a case that retargets then reads silent.
/// A packet-driven case also counts `unresolved_subject` findings (see
/// [`is_candidate_current`]).
pub(crate) fn anchored_findings<'a>(
    check: &'a Value,
    anchor: &Anchor,
    anchor_line: Option<&str>,
    packet_driven: bool,
) -> Vec<&'a Value> {
    let relation = anchor_line.and_then(|line| declared_binding(line).map(|name| (line, name)));
    check
        .get("findings")
        .and_then(Value::as_array)
        .map(|findings| {
            findings
                .iter()
                .filter(|finding| is_candidate_current(finding, packet_driven))
                .filter(|finding| probe_file(finding) == anchor.file)
                .filter(|finding| {
                    finding.pointer("/probe/line").and_then(Value::as_u64)
                        == Some(anchor.line as u64)
                        || relation.as_ref().is_some_and(|(line, name)| {
                            carries_evidence(finding, |e| is_anchor_relation(e, line, name))
                        })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn carries_evidence(finding: &Value, matches: impl Fn(&str) -> bool) -> bool {
    finding
        .get("evidence")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(matches)
}

/// Line-level precedence is this corpus's own policy, not the triage
/// ranking (which orders findings by where to start). A gap anywhere on the
/// line routes repair work, so it outranks credit; credit outranks a
/// limitation because it claims a discriminator exists.
pub(crate) fn case_verdict(findings: &[&Value]) -> Verdict {
    let verdicts: BTreeSet<Verdict> = findings.iter().map(|f| finding_verdict(f)).collect();
    if verdicts.is_empty() {
        Verdict::Silent
    } else if verdicts.contains(&Verdict::Gap) {
        Verdict::Gap
    } else if verdicts.contains(&Verdict::Credited) {
        Verdict::Credited
    } else {
        Verdict::Limited
    }
}

/// Internal contradictions a reader can see inside one finding, independent
/// of any truth label.
pub(crate) fn finding_contradictions(finding: &Value) -> Vec<&'static str> {
    let mut codes = Vec::new();
    let class = finding
        .get("classification")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let total = finding
        .get("related_tests_total")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let listed = finding
        .get("related_tests")
        .and_then(Value::as_array)
        .map_or(0, Vec::len) as u64;
    let stage = |name: &str| {
        finding
            .pointer(&format!("/ripr/{name}/state"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    if stage("reach") == "yes" && total == 0 {
        codes.push("reach_yes_without_related_tests");
    }
    // Since #5424 a `no_static_path` finding lists every test it examined,
    // each with why it misses, so proximity-linked rows are consistent with
    // "no path". Only a listed test whose relation reaches the owner
    // contradicts it.
    if class == "no_static_path" && lists_a_reaching_test(finding) {
        codes.push("no_static_path_with_related_tests");
    }
    if class == "exposed" && stage("discriminate") != "yes" {
        codes.push("exposed_without_discriminator");
    }
    if listed > total {
        codes.push("related_tests_listed_exceed_total");
    }
    codes
}

/// A listed test whose relation reaches the owner makes reach `yes`, which
/// `no_static_path` contradicts. Whether a relation reaches is ripr's own
/// rule (`RelationReason::establishes_reach`, #7531). A relation string ripr
/// does not recognize counts as reaching, so drift surfaces as a
/// contradiction instead of passing unread.
fn lists_a_reaching_test(finding: &Value) -> bool {
    finding
        .get("related_tests")
        .and_then(Value::as_array)
        .is_some_and(|tests| {
            tests.iter().any(|test| {
                test.get("relation_reason")
                    .and_then(Value::as_str)
                    .is_some_and(relation_reaches_owner)
            })
        })
}

/// Findings do not say whether the owner is a function. Diff mode emits
/// `assertion_target_affinity` only for owners without one, where it does
/// reach, so the rule is asked for that owner kind; it is also the reading
/// that counts more rows as reaching.
fn relation_reaches_owner(reason: &str) -> bool {
    serde_json::from_value::<ripr::domain::RelationReason>(Value::from(reason))
        .map_or(true, |reason| reason.establishes_reach(false))
}

const SUMMARY_CLASSES: [&str; 7] = [
    "exposed",
    "weakly_exposed",
    "reachable_unrevealed",
    "no_static_path",
    "infection_unknown",
    "propagation_unknown",
    "static_unknown",
];

/// The summary block and the findings list are two renderings of one result.
pub(crate) fn summary_contradictions(check: &Value) -> Vec<String> {
    let findings = check
        .get("findings")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut codes = Vec::new();
    let summary_total = check.pointer("/summary/findings").and_then(Value::as_u64);
    if summary_total.is_some_and(|total| total != findings.len() as u64) {
        codes.push("summary_findings_count_mismatch".to_string());
    }
    // Under a suppression policy ripr's per-class buckets count unsuppressed
    // findings only, while `findings` lists every finding; buckets plus
    // `suppressed_by_policy` must add back up to the list instead.
    if let Some(suppressed) = check
        .pointer("/summary/suppressed_by_policy")
        .and_then(Value::as_u64)
    {
        let buckets: u64 = SUMMARY_CLASSES
            .iter()
            .filter_map(|class| {
                check
                    .pointer(&format!("/summary/{class}"))
                    .and_then(Value::as_u64)
            })
            .sum();
        if buckets + suppressed != findings.len() as u64 {
            codes.push("summary_suppression_count_mismatch".to_string());
        }
        return codes;
    }
    for class in SUMMARY_CLASSES {
        let counted = findings
            .iter()
            .filter(|f| f.get("classification").and_then(Value::as_str) == Some(class))
            .count() as u64;
        if let Some(stated) = check
            .pointer(&format!("/summary/{class}"))
            .and_then(Value::as_u64)
            && stated != counted
        {
            codes.push(format!("summary_{class}_count_mismatch"));
        }
    }
    codes
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Ratio {
    pub(crate) numerator: usize,
    pub(crate) denominator: usize,
    pub(crate) rate: String,
}

pub(crate) fn ratio(numerator: usize, denominator: usize) -> Ratio {
    // Fixed four-decimal text keeps the golden report byte-stable.
    let rate = if denominator == 0 {
        "n/a".to_string()
    } else {
        let scaled = (numerator as u128 * 1_000_000 / denominator as u128 + 50) / 100;
        format!("{}.{:04}", scaled / 10_000, scaled % 10_000)
    };
    Ratio {
        numerator,
        denominator,
        rate,
    }
}

/// Evidence from the same candidate-current findings as the verdict. Retain
/// empty sets so cases can require the absence of a named limitation.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ObservedEvidence {
    static_limit_kinds: BTreeSet<String>,
    missing_discriminators: BTreeSet<String>,
}

fn observed_evidence(anchored: &[&Value]) -> ObservedEvidence {
    ObservedEvidence {
        static_limit_kinds: anchored
            .iter()
            .filter_map(|finding| finding.get("static_limit_kind")?.as_str())
            .map(str::to_owned)
            .collect(),
        missing_discriminators: anchored
            .iter()
            .filter_map(|finding| {
                finding
                    .pointer("/activation/missing_discriminators")?
                    .as_array()
            })
            .flatten()
            .filter_map(|item| item.get("value")?.as_str())
            .map(str::to_owned)
            .collect(),
    }
}

/// Keep each summary paired with the reach state and count it describes.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub(crate) struct ObservedReach {
    state: String,
    summary: String,
    related_tests_total: u64,
}

fn observed_reach(anchored: &[&Value]) -> Result<BTreeSet<ObservedReach>, String> {
    anchored
        .iter()
        .map(|finding| {
            let read = |path| {
                finding
                    .pointer(path)
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| format!("anchored finding lacks reach evidence at {path}"))
            };
            Ok(ObservedReach {
                state: read("/ripr/reach/state")?,
                summary: read("/ripr/reach/summary")?,
                related_tests_total: finding
                    .get("related_tests_total")
                    .and_then(Value::as_u64)
                    .ok_or("anchored finding lacks related_tests_total")?,
            })
        })
        .collect()
}

/// One scored case. The committed expected state is these rows alone: each
/// carries its own contradiction counts, so the corpus summary is a function
/// of the rows (`summarize`) and no shared summary file is committed.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CaseRow {
    pub(crate) case_id: String,
    pub(crate) subject_id: String,
    pub(crate) origin: SubjectOrigin,
    pub(crate) anchor: String,
    pub(crate) behavior_family: String,
    pub(crate) test_shape: String,
    pub(crate) hard_case: bool,
    pub(crate) truth: TruthState,
    pub(crate) ideal_verdict: Verdict,
    pub(crate) observed_verdict: Verdict,
    /// The verdict includes findings ripr retargeted from a changed `let`
    /// anchor to the predicate that uses it (RIPR-SPEC-0157).
    pub(crate) followed_retarget: bool,
    /// Differs from the verdict recorded at labeling: re-check excerpt parity
    /// against the full pinned checkout before accepting the new verdict.
    pub(crate) changed_since_labeling: bool,
    pub(crate) observed_classifications: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) observed_evidence: Option<ObservedEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) observed_reach: Option<BTreeSet<ObservedReach>>,
    /// Sorted unique machine-readable stop reasons on the anchored findings
    /// (RIPR-SPEC-0411). An explicit empty array means the anchored findings
    /// carried no stop reasons; it is not missing metadata.
    pub(crate) stop_reasons: Vec<String>,
    pub(crate) outcome: Outcome,
    /// The tests catch the change, every spec example the case cites requires
    /// an abstention and the case accepts `limited`: its spec withholds the
    /// only credit that could resolve it, so an abstention here is the
    /// specified behavior, not a miss analyzer work could remove
    /// (RIPR-SPEC-0219, [`abstention_expected`]). Absent when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) abstention_expected: bool,
    pub(crate) contradictions: Vec<String>,
    /// Candidate-current findings anywhere in the case's check.
    pub(crate) findings_scored: usize,
    /// Of those, the findings with at least one contradiction.
    pub(crate) findings_contradicted: usize,
    /// Occurrences per contradiction code, including the per-check
    /// summary-count codes.
    pub(crate) contradiction_counts: BTreeMap<String, usize>,
    /// Where the case's fact packet came from; absent for languages ripr
    /// reads itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) packet_provenance: Option<PacketProvenance>,
    /// The oracle score, only for a case with `expected_oracle`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) oracle: Option<OracleRow>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Report {
    pub(crate) schema_version: String,
    pub(crate) spec: String,
    /// The `--version` line of the ripr build a fresh run executed (version
    /// plus commit, `-dirty` when built from uncommitted source). Absent
    /// from the report the committed rows describe: rows are not a run, and
    /// the required `verdict-corpus check-all` gate is what ties them to the
    /// analyzer of the tree they sit in (#6618).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) analyzer_version: Option<String>,
    pub(crate) cases_total: usize,
    pub(crate) by_truth: BTreeMap<String, usize>,
    pub(crate) by_outcome: BTreeMap<String, usize>,
    pub(crate) by_observed_verdict: BTreeMap<String, usize>,
    pub(crate) false_verdict_rate: Ratio,
    pub(crate) false_actionable_rate: Ratio,
    pub(crate) false_exposed_rate: Ratio,
    pub(crate) false_silent_rate: Ratio,
    pub(crate) ideal_rate: Ratio,
    pub(crate) abstention_rate: Ratio,
    /// Abstained rows that are not [`CaseRow::abstention_expected`]: the
    /// abstentions analyzer work could remove without breaking a spec
    /// example. Same denominator as `abstention_rate`, so the
    /// abstention-expected share is the difference (RIPR-SPEC-0219).
    pub(crate) avoidable_abstention_rate: Ratio,
    /// Discriminated rows whose outcome is an abstention: tests catch the
    /// change, but ripr gives no specific verdict. The denominator is the
    /// discriminated-truth rows, independently of the all-case abstention rate
    /// (#9619).
    pub(crate) missed_credit_rate: Ratio,
    pub(crate) contradiction_rate: Ratio,
    pub(crate) contradictions_by_code: BTreeMap<String, usize>,
    /// Abstained rows again, by what the abstention missed (`gap_missed` or
    /// `credit_missed`, or `no_claim_expected` when the ideal verdict is
    /// itself `limited`/`silent`) and the observed
    /// classification. Every abstained row is acceptable by its case's own
    /// labels; this split shows where a promotion could pay off and which
    /// ones (`gap_missed:no_static_path`) would raise false gaps on real code.
    pub(crate) abstention_by_cause: BTreeMap<String, usize>,
    /// The verdict rates again, per subject origin. Authored cases are chosen
    /// to fill cells, so only the upstream rates describe real-world tests.
    pub(crate) by_origin: BTreeMap<String, OriginRates>,
    /// The verdict rates again, per fact-packet provenance (Perl only). An
    /// edited packet reaches a shape the producer does not emit today, so
    /// only the producer rates describe what a Perl user gets now.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) by_packet_provenance: BTreeMap<String, OriginRates>,
    /// Which numbered spec acceptance examples carry a case. Filled from the
    /// ledger and the spec files, not from ripr's output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) spec_example_coverage: Option<SpecExampleCoverage>,
    /// Related-test oracle kind and strength against `expected_oracle`
    /// labels. Kept apart from the verdict rates, never folded into them;
    /// omitted for a corpus with no labels.
    #[serde(skip_serializing_if = "OracleAccuracy::is_unlabeled")]
    pub(crate) oracle_accuracy: OracleAccuracy,
    /// The operator grid and false-credit trap tables, for a corpus whose
    /// ledger carries a `[grid]` table (`verdict_corpus_grid.rs`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) grid: Option<grid::GridReport>,
    pub(crate) rows: Vec<CaseRow>,
    pub(crate) non_claims: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct OriginRates {
    pub(crate) cases_total: usize,
    pub(crate) by_observed_verdict: BTreeMap<String, usize>,
    pub(crate) false_verdict_rate: Ratio,
    pub(crate) false_actionable_rate: Ratio,
    pub(crate) false_exposed_rate: Ratio,
    pub(crate) false_silent_rate: Ratio,
    pub(crate) ideal_rate: Ratio,
    pub(crate) abstention_rate: Ratio,
    /// Abstained rows that are not [`CaseRow::abstention_expected`]: the
    /// abstentions analyzer work could remove without breaking a spec
    /// example. Same denominator as `abstention_rate`, so the
    /// abstention-expected share is the difference (RIPR-SPEC-0219).
    pub(crate) avoidable_abstention_rate: Ratio,
    /// [`Report::missed_credit_rate`] for this origin's rows only.
    pub(crate) missed_credit_rate: Ratio,
    /// [`Report::abstention_by_cause`] for this origin's rows only.
    pub(crate) abstention_by_cause: BTreeMap<String, usize>,
}

/// Abstained rows whose case does not expect the abstention.
fn avoidable_abstentions<R: std::borrow::Borrow<CaseRow>>(rows: &[R]) -> usize {
    rows.iter()
        .map(std::borrow::Borrow::borrow)
        .filter(|row| row.outcome == Outcome::Abstained && !row.abstention_expected)
        .count()
}

/// Discriminated rows whose acceptable-but-not-ideal outcome hid credit the
/// tests earned. This is not a false-verdict count and never recategorizes the
/// abstention as a wrong outcome.
fn missed_credit<R: std::borrow::Borrow<CaseRow>>(rows: &[R]) -> usize {
    rows.iter()
        .map(std::borrow::Borrow::borrow)
        .filter(|row| row.truth == TruthState::Discriminated && row.outcome == Outcome::Abstained)
        .count()
}

/// Count abstained rows by `<side missed>:<classification>`.
fn abstention_by_cause<R: std::borrow::Borrow<CaseRow>>(rows: &[R]) -> BTreeMap<String, usize> {
    let mut causes = BTreeMap::new();
    for row in rows.iter().map(std::borrow::Borrow::borrow) {
        if row.outcome != Outcome::Abstained {
            continue;
        }
        let side = match row.ideal_verdict {
            Verdict::Credited => "credit_missed",
            Verdict::Gap => "gap_missed",
            Verdict::Limited | Verdict::Silent => "no_claim_expected",
        };
        let class = if row.observed_classifications.is_empty() {
            "none".to_string()
        } else {
            row.observed_classifications.join("+")
        };
        *causes.entry(format!("{side}:{class}")).or_insert(0) += 1;
    }
    causes
}

fn origin_rates(rows: &[&CaseRow]) -> OriginRates {
    let count = |outcome: Outcome| rows.iter().filter(|r| r.outcome == outcome).count();
    let discriminated = rows
        .iter()
        .filter(|r| r.truth == TruthState::Discriminated)
        .count();
    let not_fully = rows.len() - discriminated;
    let (false_actionable, false_exposed, false_silent) = (
        count(Outcome::FalseActionable),
        count(Outcome::FalseExposed),
        count(Outcome::FalseSilent),
    );
    let mut by_observed = BTreeMap::new();
    for row in rows {
        *by_observed
            .entry(row.observed_verdict.as_str().to_string())
            .or_insert(0) += 1;
    }
    OriginRates {
        cases_total: rows.len(),
        by_observed_verdict: by_observed,
        false_verdict_rate: ratio(false_actionable + false_exposed + false_silent, rows.len()),
        false_actionable_rate: ratio(false_actionable, discriminated),
        false_exposed_rate: ratio(false_exposed, not_fully),
        false_silent_rate: ratio(false_silent, not_fully),
        ideal_rate: ratio(count(Outcome::Ideal), rows.len()),
        abstention_rate: ratio(count(Outcome::Abstained), rows.len()),
        avoidable_abstention_rate: ratio(avoidable_abstentions(rows), rows.len()),
        missed_credit_rate: ratio(missed_credit(rows), discriminated),
        abstention_by_cause: abstention_by_cause(rows),
    }
}

/// Per-case scoring. Contradictions are counted per candidate-current
/// finding across the whole check, not only the anchor line: a
/// self-contradicting finding anywhere in the run is an internal ripr
/// inconsistency. Summary-count codes are per check.
pub(crate) fn case_row(
    case: &Case,
    origin: SubjectOrigin,
    check: &Value,
    anchor_line: Option<&str>,
    reject_examples: &BTreeSet<String>,
) -> Result<CaseRow, String> {
    let packet_driven = case.perl_facts.is_some();
    let anchored = anchored_findings(check, &case.anchor, anchor_line, packet_driven);
    let followed_retarget = anchored
        .iter()
        .any(|f| f.pointer("/probe/line").and_then(Value::as_u64) != Some(case.anchor.line as u64));
    let observed = case_verdict(&anchored);
    if let Some(err) = spec_abstention_violation(case, observed, reject_examples) {
        return Err(err);
    }
    let mut classes: Vec<String> = anchored
        .iter()
        .filter_map(|f| f.get("classification").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    classes.sort();
    classes.dedup();
    let mut stop_reasons: Vec<String> = anchored
        .iter()
        .flat_map(|finding| {
            finding
                .get("stop_reasons")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
        })
        .map(str::to_string)
        .collect();
    stop_reasons.sort();
    stop_reasons.dedup();
    let mut contradictions = BTreeSet::new();
    let mut scored = 0;
    let mut contradicted = 0;
    let mut code_counts = BTreeMap::new();
    for finding in check
        .get("findings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|f| is_candidate_current(f, packet_driven))
    {
        scored += 1;
        let codes = finding_contradictions(finding);
        if !codes.is_empty() {
            contradicted += 1;
        }
        for code in codes {
            *code_counts.entry(code.to_string()).or_insert(0) += 1;
            contradictions.insert(code.to_string());
        }
    }
    for code in summary_contradictions(check) {
        *code_counts.entry(code.clone()).or_insert(0) += 1;
        contradictions.insert(code);
    }
    let oracle = case
        .expected_oracle
        .as_ref()
        .map(|expected| oracle::oracle_row(&case.case_id, expected, &anchored))
        .transpose()?;
    Ok(CaseRow {
        case_id: case.case_id.clone(),
        subject_id: case.subject_id.clone(),
        origin,
        anchor: format!("{}:{}", case.anchor.file, case.anchor.line),
        behavior_family: case.behavior_family.clone(),
        test_shape: case.test_shape.clone(),
        hard_case: case.hard_case.is_some(),
        truth: case.truth.state,
        ideal_verdict: case.truth.state.ideal(),
        observed_verdict: observed,
        followed_retarget,
        changed_since_labeling: observed != case.labeling_observation.full_checkout_verdict
            || classes != case.labeling_observation.full_checkout_classifications,
        observed_classifications: classes,
        observed_evidence: case.record_evidence.then(|| observed_evidence(&anchored)),
        observed_reach: case
            .record_reach
            .then(|| observed_reach(&anchored))
            .transpose()
            .map_err(|err| format!("case {}: {err}", case.case_id))?,
        stop_reasons,
        outcome: score(case.truth.state, observed),
        abstention_expected: abstention_expected(case, reject_examples),
        contradictions: contradictions.into_iter().collect(),
        findings_scored: scored,
        findings_contradicted: contradicted,
        contradiction_counts: code_counts,
        packet_provenance: case.perl_facts.as_ref().map(|facts| facts.provenance),
        oracle,
    })
}

/// Whether the case's spec asks for the abstention: the tests catch the
/// change (ideal `credited`), the case cites at least one spec example, every
/// cited example requires an abstention (an `[abstain]`-marked example, or a
/// `Reject` example that pins the outcome as unresolved, not one that only
/// forbids a route to credit; see [`coverage::abstaining_reject_examples`]),
/// and the case lists `limited`
/// among its acceptable verdicts. Such an example withholds credit, so with
/// credit ruled out the only verdicts left are `limited`/`silent`. When the
/// tests miss the change (ideal `gap`), a gap still obeys a Reject example,
/// so that abstention stays avoidable. A gap against an `[abstain]` example is
/// a spec disagreement the run does not refuse: [`spec_abstention_violation`]
/// guards only the credit, the direction that would turn a required
/// abstention into a wrong actionable signal.
pub(crate) fn abstention_expected(case: &Case, reject_examples: &BTreeSet<String>) -> bool {
    case.truth.state.ideal() == Verdict::Credited
        && !case.spec_examples.is_empty()
        && case
            .spec_examples
            .iter()
            .all(|id| reject_examples.contains(id))
        && case
            .expected
            .acceptable_verdicts
            .contains(&Verdict::Limited)
}

/// A case whose cited spec examples all require an abstention cannot read
/// `credited`: either the analyzer broke the spec or an example that also
/// describes a credited row was marked and has to be split (RIPR-SPEC-0219).
/// Both the run and the committed rows refuse it, so a marked example keeps
/// pinning one outcome.
pub(crate) fn spec_abstention_violation(
    case: &Case,
    observed: Verdict,
    reject_examples: &BTreeSet<String>,
) -> Option<String> {
    (observed == Verdict::Credited
        && !case.spec_examples.is_empty()
        && case
            .spec_examples
            .iter()
            .all(|id| reject_examples.contains(id)))
    .then(|| {
        format!(
            "case {} reads `credited`, but every spec example it cites ({}) requires an abstention; split the example or restore the spec's behavior",
            case.case_id,
            case.spec_examples.join(", ")
        )
    })
}

/// `anchor_lines` maps a case id to its anchor line's text, read from the
/// patched run copy. `reject_examples` holds the acceptance examples of the
/// corpus's specs that require an abstention ([`abstention_expected`]).
pub(crate) fn build_report(
    corpus: &Corpus,
    checks: &[(String, Value)],
    anchor_lines: &BTreeMap<String, String>,
    reject_examples: &BTreeSet<String>,
) -> Result<Report, String> {
    let by_id: BTreeMap<&str, &Value> = checks.iter().map(|(id, v)| (id.as_str(), v)).collect();
    let origins: BTreeMap<&str, SubjectOrigin> = corpus
        .subjects
        .iter()
        .map(|s| (s.subject_id.as_str(), s.origin))
        .collect();
    let mut rows = Vec::new();
    for case in &corpus.cases {
        let check = by_id
            .get(case.case_id.as_str())
            .ok_or_else(|| format!("no ripr result for case `{}`", case.case_id))?;
        let origin = origins
            .get(case.subject_id.as_str())
            .copied()
            .ok_or_else(|| {
                format!(
                    "case `{}` names unknown subject `{}`",
                    case.case_id, case.subject_id
                )
            })?;
        rows.push(case_row(
            case,
            origin,
            check,
            anchor_lines.get(&case.case_id).map(String::as_str),
            reject_examples,
        )?);
    }
    Ok(summarize(
        corpus.spec.clone(),
        corpus.non_claims.clone(),
        rows,
    ))
}

/// The aggregate counts and rates over `rows`. Every number is read from the
/// rows, so a summary rebuilt from the committed row files equals the one the
/// run produced.
pub(crate) fn summarize(spec: String, non_claims: Vec<String>, rows: Vec<CaseRow>) -> Report {
    let count = |outcome: Outcome| rows.iter().filter(|r| r.outcome == outcome).count();
    let truth_count =
        |pred: &dyn Fn(TruthState) -> bool| rows.iter().filter(|r| pred(r.truth)).count();
    let discriminated = truth_count(&|t| t == TruthState::Discriminated);
    let not_fully = rows.len() - discriminated;
    let false_actionable = count(Outcome::FalseActionable);
    let false_exposed = count(Outcome::FalseExposed);
    let false_silent = count(Outcome::FalseSilent);
    let mut by_truth = BTreeMap::new();
    let mut by_outcome = BTreeMap::new();
    let mut by_observed = BTreeMap::new();
    let mut findings_scored = 0;
    let mut findings_contradicted = 0;
    let mut by_code = BTreeMap::new();
    for row in &rows {
        *by_truth.entry(row.truth.as_str().to_string()).or_insert(0) += 1;
        *by_outcome
            .entry(row.outcome.as_str().to_string())
            .or_insert(0) += 1;
        *by_observed
            .entry(row.observed_verdict.as_str().to_string())
            .or_insert(0) += 1;
        findings_scored += row.findings_scored;
        findings_contradicted += row.findings_contradicted;
        for (code, n) in &row.contradiction_counts {
            *by_code.entry(code.clone()).or_insert(0) += n;
        }
    }
    let mut by_origin = BTreeMap::new();
    for origin in [SubjectOrigin::Upstream, SubjectOrigin::Authored] {
        let subset: Vec<&CaseRow> = rows.iter().filter(|r| r.origin == origin).collect();
        if !subset.is_empty() {
            by_origin.insert(origin.as_str().to_string(), origin_rates(&subset));
        }
    }
    let mut by_packet_provenance = BTreeMap::new();
    for provenance in [PacketProvenance::Producer, PacketProvenance::EditedProducer] {
        let subset: Vec<&CaseRow> = rows
            .iter()
            .filter(|r| r.packet_provenance == Some(provenance))
            .collect();
        if !subset.is_empty() {
            by_packet_provenance.insert(provenance.as_str().to_string(), origin_rates(&subset));
        }
    }
    Report {
        schema_version: REPORT_SCHEMA.to_string(),
        spec,
        analyzer_version: None,
        cases_total: rows.len(),
        by_truth,
        by_outcome,
        by_observed_verdict: by_observed,
        false_verdict_rate: ratio(false_actionable + false_exposed + false_silent, rows.len()),
        false_actionable_rate: ratio(false_actionable, discriminated),
        false_exposed_rate: ratio(false_exposed, not_fully),
        false_silent_rate: ratio(false_silent, not_fully),
        ideal_rate: ratio(count(Outcome::Ideal), rows.len()),
        abstention_rate: ratio(count(Outcome::Abstained), rows.len()),
        avoidable_abstention_rate: ratio(avoidable_abstentions(&rows), rows.len()),
        missed_credit_rate: ratio(missed_credit(&rows), discriminated),
        contradiction_rate: ratio(findings_contradicted, findings_scored),
        contradictions_by_code: by_code,
        abstention_by_cause: abstention_by_cause(&rows),
        by_origin,
        by_packet_provenance,
        spec_example_coverage: None,
        grid: None,
        oracle_accuracy: oracle::oracle_accuracy(
            rows.iter()
                .filter_map(|r| r.oracle.as_ref().map(|o| o.outcome)),
        ),
        rows,
        non_claims,
    }
}

/// The report the committed expected state describes: the `corpus.json`
/// header's spec and non-claims with every `expected/rows/<case>.json`, in
/// file-name order. Scoreboards and the public proof read the corpus rates
/// through this instead of a committed summary file.
pub(crate) fn expected_report(dir: &Path) -> Result<Report, String> {
    // Definitions establish truth and origin; row copies cannot establish
    // their own eligibility or scoring. This is record consistency, not a
    // fresh analyzer run or the retained-byte validation owned by `validate`.
    let corpus = load_corpus(dir)?;
    let rows_dir = dir.join("expected").join(ROWS_DIR);
    let rows = record_files(&rows_dir, "case_id")?
        .into_iter()
        .map(|value| {
            serde_json::from_value::<CaseRow>(value)
                .map_err(|err| format!("parse a row under {}: {err}", normalize_path(&rows_dir)))
        })
        .collect::<Result<Vec<_>, _>>()?;
    // The rows must cover exactly the corpus's cases: a missing row would
    // otherwise shrink every denominator into a plausible, wrong rate.
    let cases: BTreeMap<_, _> = corpus
        .cases
        .iter()
        .map(|case| (case.case_id.as_str(), case))
        .collect();
    let case_ids: BTreeSet<_> = cases.keys().copied().collect();
    let row_ids: BTreeSet<_> = rows.iter().map(|row| row.case_id.as_str()).collect();
    let missing: Vec<_> = case_ids.difference(&row_ids).collect();
    let extra: Vec<_> = row_ids.difference(&case_ids).collect();
    if !missing.is_empty() || !extra.is_empty() {
        return Err(format!(
            "{} does not match the corpus cases (missing rows: {missing:?}; rows without a case: {extra:?}); run `cargo xtask verdict-corpus check`",
            normalize_path(&rows_dir)
        ));
    }
    let subjects: BTreeMap<_, _> = corpus
        .subjects
        .iter()
        .map(|subject| (subject.subject_id.as_str(), subject))
        .collect();
    // The abstention-expected flag is derived from the case and the specs'
    // examples that require an abstention; a committed row cannot carry a flag its
    // definition does not support (RIPR-SPEC-0219).
    let reject_examples = coverage::abstaining_reject_example_ids_for_corpus(dir)?;
    for row in &rows {
        let case = cases
            .get(row.case_id.as_str())
            .ok_or_else(|| format!("row {} has no case", row.case_id))?;
        let subject = subjects
            .get(case.subject_id.as_str())
            .ok_or_else(|| format!("case {} has no subject `{}`", case.case_id, case.subject_id))?;
        if let Some(err) = spec_abstention_violation(case, row.observed_verdict, &reject_examples) {
            return Err(err);
        }
        if row.subject_id != case.subject_id
            || row.truth != case.truth.state
            || row.origin != subject.origin
            || row.anchor != format!("{}:{}", case.anchor.file, case.anchor.line)
            || row.ideal_verdict != case.expected.ideal_verdict
            || row.ideal_verdict != case.truth.state.ideal()
            || row.packet_provenance != case.perl_facts.as_ref().map(|facts| facts.provenance)
            || row.observed_evidence.is_some() != case.record_evidence
            || row.observed_reach.is_some() != case.record_reach
            || row.outcome != score(case.truth.state, row.observed_verdict)
            || row.abstention_expected != abstention_expected(case, &reject_examples)
        {
            return Err(format!(
                "row {} disagrees with its scoring definition",
                row.case_id
            ));
        }
    }
    Ok(summarize(corpus.spec, corpus.non_claims, rows))
}

pub(crate) fn render_report_json(report: &Report) -> Result<String, String> {
    serde_json::to_string_pretty(report)
        .map(|text| format!("{text}\n"))
        .map_err(|err| format!("render verdict corpus report: {err}"))
}

pub(crate) fn render_report_markdown(report: &Report, language: &str) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "# {} verdict corpus report\n\n",
        language_title(language)
    ));
    out.push_str(&format!(
        "Spec: {}. Cases: {}.\n\n",
        report.spec, report.cases_total
    ));
    if let Some(version) = &report.analyzer_version {
        out.push_str(&format!("Analyzer: {version}.\n\n"));
    }
    out.push_str("| Rate | Count | Rate |\n| --- | --- | --- |\n");
    for (label, ratio) in [
        ("False verdicts (all cases)", &report.false_verdict_rate),
        (
            "False actionable (of discriminated)",
            &report.false_actionable_rate,
        ),
        (
            "False exposed (of not fully discriminated)",
            &report.false_exposed_rate,
        ),
        (
            "False silent (of not fully discriminated)",
            &report.false_silent_rate,
        ),
        ("Ideal verdict", &report.ideal_rate),
        (
            "Abstained (limited or silent where acceptable)",
            &report.abstention_rate,
        ),
        (
            "Avoidable abstentions (abstained, not asked for by a spec example)",
            &report.avoidable_abstention_rate,
        ),
        (
            "Missed credit (discriminated rows that abstain)",
            &report.missed_credit_rate,
        ),
        ("Findings with a contradiction", &report.contradiction_rate),
    ] {
        out.push_str(&format!(
            "| {label} | {}/{} | {} |\n",
            ratio.numerator, ratio.denominator, ratio.rate
        ));
    }
    if !report.abstention_by_cause.is_empty() {
        out.push_str(
            "\nAbstentions by cause. Each is acceptable by its case's labels; `gap_missed:no_static_path` rows are the unsound direction to promote (a no-path finding is not proof of a gap on real code).\n\n",
        );
        let origins: Vec<&String> = if report.by_origin.len() > 1 {
            report.by_origin.keys().collect()
        } else {
            Vec::new()
        };
        out.push_str("| Cause | All |");
        for origin in &origins {
            out.push_str(&format!(" {origin} |"));
        }
        out.push_str("\n| --- | --- |");
        for _ in &origins {
            out.push_str(" --- |");
        }
        out.push('\n');
        for (cause, rows) in &report.abstention_by_cause {
            out.push_str(&format!("| `{cause}` | {rows} |"));
            for origin in &origins {
                let count = report
                    .by_origin
                    .get(*origin)
                    .and_then(|rates| rates.abstention_by_cause.get(cause))
                    .copied()
                    .unwrap_or(0);
                out.push_str(&format!(" {count} |"));
            }
            out.push('\n');
        }
    }
    if report.by_origin.len() > 1 {
        out.push_str(
            "\nBy subject origin. Authored cases are written to fill cells the upstream cases leave empty, so only the upstream rates describe real-world tests.\n\n",
        );
        out.push_str("| Origin | Cases | False verdicts | False actionable | False exposed | False silent | Ideal | Abstained | Missed credit |\n");
        out.push_str("| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
        for (origin, rates) in &report.by_origin {
            let cell = |r: &Ratio| format!("{}/{}", r.numerator, r.denominator);
            out.push_str(&format!(
                "| {origin} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
                rates.cases_total,
                cell(&rates.false_verdict_rate),
                cell(&rates.false_actionable_rate),
                cell(&rates.false_exposed_rate),
                cell(&rates.false_silent_rate),
                cell(&rates.ideal_rate),
                cell(&rates.abstention_rate),
                cell(&rates.missed_credit_rate),
            ));
        }
    }
    if !report.by_packet_provenance.is_empty() {
        out.push_str(
            "\nBy fact-packet provenance. An edited packet changes named producer facts to reach a shape a spec defines that the producer does not emit today, so only the producer rates describe what a Perl user gets now.\n\n",
        );
        out.push_str("| Packet | Cases | False verdicts | False actionable | False exposed | False silent | Ideal | Abstained | Missed credit |\n");
        out.push_str("| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
        for (provenance, rates) in &report.by_packet_provenance {
            let cell = |r: &Ratio| format!("{}/{}", r.numerator, r.denominator);
            out.push_str(&format!(
                "| {provenance} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
                rates.cases_total,
                cell(&rates.false_verdict_rate),
                cell(&rates.false_actionable_rate),
                cell(&rates.false_exposed_rate),
                cell(&rates.false_silent_rate),
                cell(&rates.ideal_rate),
                cell(&rates.abstention_rate),
                cell(&rates.missed_credit_rate),
            ));
        }
    }
    out.push_str(
        "\n| Case | Origin | Truth | Ideal | Observed | Classes | Outcome | Changed since labeling | Contradictions |\n",
    );
    out.push_str("| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
    for row in &report.rows {
        out.push_str(&format!(
            "| `{}` | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            row.case_id,
            row.origin.as_str(),
            row.truth.as_str(),
            row.ideal_verdict.as_str(),
            row.observed_verdict.as_str(),
            if row.observed_classifications.is_empty() {
                "none".to_string()
            } else {
                row.observed_classifications.join(", ")
            },
            row.outcome.as_str(),
            if row.changed_since_labeling {
                "yes"
            } else {
                "no"
            },
            if row.contradictions.is_empty() {
                "none".to_string()
            } else {
                row.contradictions.join(", ")
            },
        ));
    }
    if let Some(coverage) = &report.spec_example_coverage {
        out.push_str(&coverage::render_coverage_markdown(coverage));
    }
    if let Some(grid) = &report.grid {
        out.push_str(&grid::render_grid_markdown(grid));
    }
    let labeled: Vec<(&str, &OracleRow)> = report
        .rows
        .iter()
        .filter_map(|r| r.oracle.as_ref().map(|o| (r.case_id.as_str(), o)))
        .collect();
    if !labeled.is_empty() {
        out.push_str(&oracle::render_oracle_markdown(
            &report.oracle_accuracy,
            &labeled,
        ));
    }
    out.push_str("\nNon-claims:\n\n");
    for claim in &report.non_claims {
        out.push_str(&format!("- {claim}\n"));
    }
    out
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|err| format!("read {}: {err}", normalize_path(path)))
}

fn parse_json(path: &Path) -> Result<Value, String> {
    serde_json::from_str(&read(path)?)
        .map_err(|err| format!("parse {}: {err}", normalize_path(path)))
}

/// Keys the one-file layout kept in `corpus.json`; `split` moves them out.
const SPLIT_KEYS: [&str; 3] = ["corpus_version", "subjects", "cases"];

/// One libtest test name: a path without spaces or commas, or rustdoc's
/// doctest name `<file> - <item> (line <n>)`, which libtest prints as is.
/// A crate-root doctest has no item (`<file> - (line <n>)`), and libtest
/// appends ` - compile fail` to a `compile_fail` doctest. Items whose
/// pretty-printed type holds a space or comma are refused, so a list of
/// names can never pass.
fn is_one_test_name(name: &str) -> bool {
    let plain =
        |part: &str| !part.is_empty() && !part.contains(char::is_whitespace) && !part.contains(',');
    if plain(name) {
        return true;
    }
    let name = name.strip_suffix(" - compile fail").unwrap_or(name);
    let Some((file, rest)) = name.split_once(" - ") else {
        return false;
    };
    let (item_ok, line) = match rest.strip_prefix("(line ") {
        Some(line) => (true, line),
        None => match rest.rsplit_once(" (line ") {
            Some((item, line)) => (plain(item), line),
            None => return false,
        },
    };
    let Some(line) = line.strip_suffix(')') else {
        return false;
    };
    plain(file) && item_ok && !line.is_empty() && line.bytes().all(|b| b.is_ascii_digit())
}

/// A test title outside Rust, such as a jest or `node:test` name, may hold
/// spaces and commas, so the only shape it can be held to is one non-empty
/// trimmed line.
fn is_one_test_title(name: &str) -> bool {
    !name.is_empty() && name == name.trim() && !name.contains(['\n', '\r'])
}

/// Whether a corpus directory keeps the Rust label rules: every directory
/// except `<language>-verdict-corpus` for a listed non-Rust language, so a
/// corpus copied anywhere else keeps the strictest rules.
fn is_rust_corpus(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(CORPUS_SUFFIX))
        .is_none_or(|language| !NON_RUST_LANGUAGES.contains(&language))
}

/// ripr does not read Perl: its findings come from a fact packet an external
/// producer writes (RIPR-SPEC-0064), so every case in the Perl corpus, and no
/// case anywhere else, carries one.
fn is_perl_corpus(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(CORPUS_SUFFIX))
        == Some("perl")
}

/// Corpus languages whose labels record the command they ran instead of a
/// replayable cargo command. Any other directory name keeps the Rust rules,
/// so a misspelled or new language fails closed until it is listed here.
const NON_RUST_LANGUAGES: [&str; 3] = ["typescript", "python", "perl"];

/// The corpus as one JSON value: the `corpus.json` header with `subjects`
/// and `cases` gathered from their per-record files in file-name order.
pub(crate) fn corpus_value(dir: &Path) -> Result<Value, String> {
    let path = dir.join("corpus.json");
    let mut header = parse_json(&path)?;
    let Some(fields) = header.as_object_mut() else {
        return Err(format!("{} is not a JSON object", normalize_path(&path)));
    };
    let legacy: Vec<&str> = SPLIT_KEYS
        .into_iter()
        .filter(|key| fields.contains_key(*key))
        .collect();
    if !legacy.is_empty() {
        return Err(format!(
            "{} still carries `{}`; run `cargo xtask verdict-corpus split` to move subjects and cases into their own files",
            normalize_path(&path),
            legacy.join("`, `")
        ));
    }
    fields.insert(
        "subjects".to_string(),
        Value::Array(record_files(&dir.join("subjects"), "subject_id")?),
    );
    fields.insert(
        "cases".to_string(),
        Value::Array(record_files(&dir.join("cases"), "case_id")?),
    );
    Ok(header)
}

/// File-name order for corpus records. Kept as a helper so a shuffled listing
/// can prove the sort without depending on `read_dir` order (#6945).
fn in_file_name_order(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.sort();
    paths
}

/// Every `<id>.json` directly under `root`, in file-name order.
fn json_record_paths(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::new();
    let entries =
        fs::read_dir(root).map_err(|err| format!("read {}: {err}", normalize_path(root)))?;
    for entry in entries {
        let path = entry
            .map_err(|err| format!("read {}: {err}", normalize_path(root)))?
            .path();
        if path.is_file() && path.extension().is_some_and(|ext| ext == "json") {
            paths.push(path);
        }
    }
    Ok(in_file_name_order(paths))
}

/// Every `<id>.json` directly under `root`, sorted by file name. A file whose
/// `id_field` differs from its name is refused, so an id is unique by
/// construction and a copied file cannot shadow another record.
fn record_files(root: &Path, id_field: &str) -> Result<Vec<Value>, String> {
    let paths = json_record_paths(root)?;
    let mut records = Vec::new();
    for path in paths {
        let record = parse_json(&path)?;
        let stem = path.file_stem().and_then(|stem| stem.to_str());
        let id = record.get(id_field).and_then(Value::as_str);
        if stem != id {
            return Err(format!(
                "{} holds `{id_field}` {}; name the file after its id",
                normalize_path(&path),
                id.map_or("(missing)".to_string(), |id| format!("`{id}`"))
            ));
        }
        records.push(record);
    }
    Ok(records)
}

pub(crate) fn load_corpus(dir: &Path) -> Result<Corpus, String> {
    serde_json::from_value(corpus_value(dir)?).map_err(|err| {
        format!(
            "parse {}: {err}",
            normalize_path(&dir.join("{corpus.json,subjects/*.json,cases/*.json}"))
        )
    })
}

fn pretty<T: Serialize>(value: &T, what: &str) -> Result<String, String> {
    serde_json::to_string_pretty(value)
        .map(|text| format!("{text}\n"))
        .map_err(|err| format!("render {what}: {err}"))
}

/// Move the one-file layout's `subjects` and `cases` arrays into per-record
/// files and drop `corpus_version`. A branch that still appends to the old
/// arrays resolves its conflict by keeping its own `corpus.json` and running
/// this: records that already exist with the same content are skipped, and
/// one that exists with different content is left alone and named.
/// Mutating destinations under `dir` must be real files, never links:
/// `split` writes `subjects/`, `cases/` and back to `corpus.json`, so a
/// repository-controlled symlink at any of them would redirect writes
/// outside the corpus. Missing entries are fine; links are refused.
fn reject_nested_symlinks(dir: &Path) -> Result<(), String> {
    for name in ["corpus.json", "subjects", "cases"] {
        let path = dir.join(name);
        if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_symlink()) {
            return Err(format!(
                "verdict-corpus split: {} is a symlink; refusing to write through it",
                normalize_path(&path)
            ));
        }
    }
    Ok(())
}

fn split(dir: &Path) -> Result<(), String> {
    reject_nested_symlinks(dir)?;
    let path = dir.join("corpus.json");
    let mut raw = parse_json(&path)?;
    let Some(fields) = raw.as_object_mut() else {
        return Err(format!("{} is not a JSON object", normalize_path(&path)));
    };
    let take = |fields: &mut serde_json::Map<String, Value>, key: &str| {
        fields.remove(key).unwrap_or(Value::Array(Vec::new()))
    };
    let parse_err = |err: serde_json::Error| format!("parse {}: {err}", normalize_path(&path));
    let subjects: Vec<Subject> =
        serde_json::from_value(take(fields, "subjects")).map_err(parse_err)?;
    let cases: Vec<Case> = serde_json::from_value(take(fields, "cases")).map_err(parse_err)?;
    fields.remove("corpus_version");
    let header: CorpusHeader = serde_json::from_value(raw).map_err(parse_err)?;
    let mut written = 0;
    let mut differing = Vec::new();
    // `existing` re-reads a present record through its type, so a key a
    // hand-written file leaves out and serde fills with null is not a change.
    let mut place = |target: PathBuf,
                     value: Value,
                     text: String,
                     existing: &dyn Fn(Value) -> Result<Value, serde_json::Error>|
     -> Result<(), String> {
        if target.exists() {
            let typed = existing(parse_json(&target)?)
                .map_err(|err| format!("parse {}: {err}", normalize_path(&target)))?;
            if typed != value {
                differing.push(normalize_path(&target));
            }
            return Ok(());
        }
        // A dangling record symlink fails `exists` above, so this write is
        // the first thing that would follow the link and create the file it
        // names, possibly outside the corpus (#6686 review). Refuse it like
        // the directory-level links `reject_nested_symlinks` refuses.
        if fs::symlink_metadata(&target).is_ok_and(|meta| meta.is_symlink()) {
            return Err(format!(
                "verdict-corpus split: {} is a symlink; refusing to write through it",
                normalize_path(&target)
            ));
        }
        fs::write(&target, text)
            .map_err(|err| format!("write {}: {err}", normalize_path(&target)))?;
        written += 1;
        Ok(())
    };
    let unsafe_ids: Vec<&str> = subjects
        .iter()
        .map(|s| s.subject_id.as_str())
        .chain(cases.iter().map(|c| c.case_id.as_str()))
        .filter(|id| !safe_id(id))
        .collect();
    if !unsafe_ids.is_empty() {
        return Err(format!(
            "verdict-corpus split: `{}` is not a single safe path segment; fix the id before splitting",
            unsafe_ids.join("`, `")
        ));
    }
    for subject in &subjects {
        let to_value = serde_json::to_value(subject).map_err(|err| err.to_string())?;
        place(
            dir.join("subjects")
                .join(format!("{}.json", subject.subject_id)),
            to_value,
            pretty(subject, "subject")?,
            &|raw| serde_json::to_value(serde_json::from_value::<Subject>(raw)?),
        )?;
    }
    for case in &cases {
        let to_value = serde_json::to_value(case).map_err(|err| err.to_string())?;
        place(
            dir.join("cases").join(format!("{}.json", case.case_id)),
            to_value,
            pretty(case, "case")?,
            &|raw| serde_json::to_value(serde_json::from_value::<Case>(raw)?),
        )?;
    }
    println!(
        "verdict-corpus split: wrote {written} record files from {} subjects and {} cases",
        subjects.len(),
        cases.len()
    );
    if differing.is_empty() {
        fs::write(&path, pretty(&header, "corpus header")?)
            .map_err(|err| format!("write {}: {err}", normalize_path(&path)))?;
        Ok(())
    } else {
        // corpus.json keeps its arrays, so this branch's copy of each
        // differing record stays on disk until it is reconciled.
        Err(format!(
            "verdict-corpus split: kept these existing files, which differ from corpus.json's copy; corpus.json is left unchanged so its copy survives. Reconcile each by hand, then run split again:\n- {}",
            differing.join("\n- ")
        ))
    }
}

/// An identifier that becomes one directory name under the run root.
/// A leading dot is refused so no id can name the run's shared `.cache`.
fn safe_id(id: &str) -> bool {
    safe_relative(id) && !id.contains('/') && !id.starts_with('.')
}

fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains(':')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Structural and label-law validation. Runs without building or invoking
/// ripr, so it can sit on the fast path.
pub(crate) fn validate(corpus: &Corpus, dir: &Path) -> Vec<String> {
    let mut violations = Vec::new();
    if corpus.schema_version != CORPUS_SCHEMA {
        violations.push(format!(
            "schema_version `{}` is not `{CORPUS_SCHEMA}`",
            corpus.schema_version
        ));
    }
    if corpus.kind != "ripr_verdict_corpus" {
        violations.push(format!(
            "kind `{}` is not `ripr_verdict_corpus`",
            corpus.kind
        ));
    }
    for (field, value) in [
        ("spec", &corpus.spec),
        ("description", &corpus.description),
        ("label_method", &corpus.label_method),
        ("verdict_projection", &corpus.verdict_projection),
    ] {
        if value.trim().is_empty() {
            violations.push(format!("`{field}` is empty"));
        }
    }
    if corpus.non_claims.is_empty() {
        violations.push("`non_claims` is empty".to_string());
    }
    let mut subjects = BTreeMap::new();
    for subject in &corpus.subjects {
        if subjects
            .insert(subject.subject_id.as_str(), subject)
            .is_some()
        {
            violations.push(format!("duplicate subject `{}`", subject.subject_id));
        }
        violations.extend(subject_violations(subject, dir));
    }
    let cases_by_id: BTreeMap<&str, &Case> = corpus
        .cases
        .iter()
        .map(|case| (case.case_id.as_str(), case))
        .collect();
    let mut ids = BTreeSet::new();
    for case in &corpus.cases {
        if !ids.insert(case.case_id.as_str()) {
            violations.push(format!("duplicate case `{}`", case.case_id));
        }
        if !safe_id(&case.case_id) {
            violations.push(format!(
                "case id `{}` is not a single safe path segment; use letters, digits and dashes",
                case.case_id
            ));
        }
        violations.extend(perl_facts_violations(
            case,
            is_perl_corpus(dir),
            dir,
            &cases_by_id,
        ));
        match subjects.get(case.subject_id.as_str()) {
            Some(subject) => violations.extend(case_violations(case, subject, dir)),
            None => violations.push(format!(
                "case `{}` names unknown subject `{}`",
                case.case_id, case.subject_id
            )),
        }
    }
    violations.extend(fact_producer_violations(
        corpus.fact_producer.as_ref(),
        is_perl_corpus(dir),
    ));
    violations.extend(case_dir_violations(corpus, dir));
    let truths: BTreeSet<TruthState> = corpus.cases.iter().map(|c| c.truth.state).collect();
    for required in [TruthState::Discriminated, TruthState::NotDiscriminated] {
        if !truths.contains(&required) {
            violations.push(format!(
                "corpus has no `{}` case; it cannot measure both error directions",
                required.as_str()
            ));
        }
    }
    violations
}

/// A Perl corpus names the pinned producer of its packets; no other corpus
/// names one.
fn fact_producer_violations(producer: Option<&FactProducer>, is_perl: bool) -> Vec<String> {
    let mut violations = Vec::new();
    match producer {
        None if is_perl => violations.push(
            "a perl corpus names no `fact_producer`; say which pinned producer wrote the packets"
                .to_string(),
        ),
        None => {}
        Some(_) if !is_perl => violations.push(
            "`fact_producer` is for the perl corpus; ripr reads this corpus's language itself"
                .to_string(),
        ),
        Some(producer) => {
            if [&producer.name, &producer.repository, &producer.command]
                .iter()
                .any(|field| field.trim().is_empty())
            {
                violations.push("`fact_producer` has an empty field".to_string());
            }
            if producer.commit.len() != 40
                || !producer
                    .commit
                    .chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
            {
                violations.push(
                    "`fact_producer.commit` is not a 40-character lowercase hex sha".to_string(),
                );
            }
        }
    }
    violations
}

/// A Perl case must carry a packet whose bytes match its pin, under
/// `packets/`; an edited packet must say what was edited and a producer
/// packet must not. No other corpus's case takes a packet.
pub(crate) fn perl_facts_violations(
    case: &Case,
    is_perl: bool,
    dir: &Path,
    cases_by_id: &BTreeMap<&str, &Case>,
) -> Vec<String> {
    let id = &case.case_id;
    let Some(facts) = &case.perl_facts else {
        return if is_perl {
            vec![format!(
                "perl case `{id}` has no `perl_facts`; ripr analyzes Perl only from a fact packet"
            )]
        } else {
            Vec::new()
        };
    };
    if !is_perl {
        return vec![format!(
            "case `{id}` carries `perl_facts` outside the perl corpus"
        )];
    }
    let mut violations = Vec::new();
    if !safe_relative(&facts.packet) || !facts.packet.starts_with("packets/") {
        violations.push(format!(
            "case `{id}` packet `{}` is not a safe path under packets/",
            facts.packet
        ));
        return violations;
    }
    match fs::read(dir.join(&facts.packet)) {
        Ok(bytes) if sha256_hex(&bytes) == facts.sha256 => {}
        Ok(_) => violations.push(format!(
            "case `{id}` packet `{}` does not match its pinned sha256; a changed packet needs the case relabeled before the sha256 is re-pinned",
            facts.packet
        )),
        Err(err) => violations.push(format!(
            "case `{id}` packet `{}` is unreadable: {err}",
            facts.packet
        )),
    }
    let edits = facts.edits.as_deref().map(str::trim).unwrap_or_default();
    match facts.provenance {
        PacketProvenance::EditedProducer if edits.is_empty() => violations.push(format!(
            "case `{id}` has an edited packet but does not say what was edited"
        )),
        PacketProvenance::Producer if !edits.is_empty() => violations.push(format!(
            "case `{id}` names edits but calls its packet the producer's output; mark it edited_producer"
        )),
        _ => {}
    }
    if facts.provenance == PacketProvenance::EditedProducer {
        violations.extend(
            super::verdict_corpus_perl_edit_replay::edited_producer_packet_violations(
                id,
                facts,
                dir,
                cases_by_id,
            ),
        );
    }
    violations
}

/// `cases/` holds exactly one `<id>.json` and one `<id>.diff` per case, so a
/// mistyped record name or a diff without its record cannot drop a case.
fn case_dir_violations(corpus: &Corpus, dir: &Path) -> Vec<String> {
    let ids: BTreeSet<&str> = corpus.cases.iter().map(|c| c.case_id.as_str()).collect();
    let files = match files_under(&dir.join("cases")) {
        Ok(files) => files,
        Err(err) => return vec![err],
    };
    let mut stray: Vec<String> = files
        .iter()
        .filter(|file| {
            let id = file
                .strip_suffix(".json")
                .or_else(|| file.strip_suffix(".diff"));
            id.is_none_or(|id| !ids.contains(id))
        })
        .map(|file| {
            format!("cases/{file} is not a case record or diff; name it `<case_id>.json` or `<case_id>.diff` beside its pair")
        })
        .collect();
    // subjects/ holds `<id>.json` and the `<id>/` excerpt for each subject.
    let subject_ids: BTreeSet<&str> = corpus
        .subjects
        .iter()
        .map(|s| s.subject_id.as_str())
        .collect();
    let root = dir.join("subjects");
    match fs::read_dir(&root) {
        Ok(entries) => {
            for entry in entries {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(err) => {
                        stray.push(format!("read {}: {err}", normalize_path(&root)));
                        continue;
                    }
                };
                let name = entry.file_name().to_string_lossy().into_owned();
                let known = if entry.path().is_dir() {
                    subject_ids.contains(name.as_str())
                } else {
                    name.strip_suffix(".json")
                        .is_some_and(|id| subject_ids.contains(id))
                };
                if !known {
                    stray.push(format!(
                        "subjects/{name} belongs to no subject record; a subject is `subjects/<subject_id>.json` beside `subjects/<subject_id>/`"
                    ));
                }
            }
        }
        Err(err) => stray.push(format!("read {}: {err}", normalize_path(&root))),
    }
    stray.sort();
    stray
}

fn subject_violations(subject: &Subject, dir: &Path) -> Vec<String> {
    let mut violations = Vec::new();
    let id = &subject.subject_id;
    if !safe_id(id) {
        violations.push(format!(
            "subject id `{id}` is not a single safe path segment; use letters, digits and dashes"
        ));
    }
    match subject.origin {
        SubjectOrigin::Upstream => {
            if id.starts_with(AUTHORED_PREFIX) {
                violations.push(format!(
                    "upstream subject `{id}` uses the `{AUTHORED_PREFIX}` id prefix reserved for authored subjects"
                ));
            }
            let commit = subject.commit.as_deref().unwrap_or_default();
            if commit.len() != 40 || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
                violations.push(format!("subject `{id}` commit is not a 40-hex sha"));
            }
            if !subject
                .upstream
                .as_deref()
                .is_some_and(|url| url.starts_with("https://"))
            {
                violations.push(format!("subject `{id}` upstream is not an https URL"));
            }
        }
        SubjectOrigin::Authored => {
            if !id.starts_with(AUTHORED_PREFIX) {
                violations.push(format!(
                    "authored subject `{id}` must be named `{AUTHORED_PREFIX}<name>` so a relabeled upstream excerpt keeps a visible id change"
                ));
            }
            if subject
                .retained_files
                .iter()
                .any(|f| f.path.contains("LICENSE"))
            {
                violations.push(format!(
                    "authored subject `{id}` retains a LICENSE file; authored code is under this repository's license, and a third-party license means vendored code"
                ));
            }
            if subject.upstream.is_some()
                || subject.commit.is_some()
                || subject.shared_corpus.is_some()
            {
                violations.push(format!(
                    "authored subject `{id}` names an upstream, commit or shared corpus entry; authored code has none"
                ));
            }
            if subject.license != AUTHORED_LICENSE {
                violations.push(format!(
                    "authored subject `{id}` license is not `{AUTHORED_LICENSE}`, this repository's license"
                ));
            }
        }
    }
    if subject.license.trim().is_empty() || subject.version_label.trim().is_empty() {
        violations.push(format!("subject `{id}` has no license or version label"));
    }
    if let Some(shared) = &subject.shared_corpus
        && (shared.manifest.trim().is_empty()
            || shared.repo_id.trim().is_empty()
            || shared.corpus_version.trim().is_empty())
    {
        violations.push(format!(
            "subject `{id}` shared corpus reference is incomplete"
        ));
    }
    let root = dir.join("subjects").join(id);
    let mut listed = BTreeSet::new();
    for file in &subject.retained_files {
        if !safe_relative(&file.path) {
            violations.push(format!(
                "subject `{id}` retained path `{}` is unsafe",
                file.path
            ));
            continue;
        }
        listed.insert(file.path.clone());
        match fs::read(root.join(stored_path(&file.path))) {
            Ok(bytes) if sha256_hex(&bytes) == file.sha256 => {}
            Ok(_) => violations.push(match subject.origin {
                SubjectOrigin::Upstream => format!(
                    "subject `{id}` file `{}` does not match its pinned sha256; restore the upstream bytes from {} at {}, or re-pin the sha256 if the pin moved deliberately",
                    file.path,
                    subject.upstream.as_deref().unwrap_or_default(),
                    subject.commit.as_deref().unwrap_or_default()
                ),
                SubjectOrigin::Authored => format!(
                    "authored subject `{id}` file `{}` does not match its pinned sha256; an edit to authored code needs its cases relabeled before the sha256 is re-pinned",
                    file.path
                ),
            }),
            Err(err) => violations.push(format!(
                "subject `{id}` file `{}` is unreadable: {err}",
                file.path
            )),
        }
    }
    if subject.origin == SubjectOrigin::Upstream
        && !subject
            .retained_files
            .iter()
            .any(|f| f.path.contains("LICENSE"))
    {
        violations.push(format!("subject `{id}` retains no LICENSE file"));
    }
    match files_under(&root) {
        Ok(stored) => {
            let mut found = BTreeSet::new();
            for path in stored {
                match logical_path(&path) {
                    Some(logical) => {
                        found.insert(logical);
                    }
                    None => violations.push(format!(
                        "subject `{id}` stores `{path}` as Rust source; rename it to `{path}.txt` so vendored code stays fixture data"
                    )),
                }
            }
            for path in found.difference(&listed) {
                violations.push(format!(
                    "subject `{id}` carries unlisted file `{path}`; list it with its sha256 or remove it"
                ));
            }
        }
        Err(err) => violations.push(err),
    }
    if subject.origin == SubjectOrigin::Authored {
        let mut pins_registry = false;
        for file in &subject.retained_files {
            if Path::new(&file.path)
                .file_name()
                .is_none_or(|name| name != "Cargo.toml")
            {
                continue;
            }
            let Ok(text) = read(&root.join(stored_path(&file.path))) else {
                continue;
            };
            match manifest_pins_registry_crate(&text) {
                Ok(pin) => pins_registry |= pin,
                Err(err) => {
                    violations.push(format!("authored subject `{id}` Cargo.toml is {err}"));
                }
            }
        }
        if pins_registry
            && !subject
                .retained_files
                .iter()
                .any(|file| file.path == "Cargo.lock")
        {
            violations.push(format!(
                "authored subject `{id}` pins a registry crate but retains no Cargo.lock; list the lockfile so relabel can replay with --locked"
            ));
        }
    }
    violations
}

/// True when a manifest pins a crates.io crate by version. Path, git, and
/// workspace-inherited deps do not float on the host registry, so they do
/// not need a retained lockfile. Parse errors are returned instead of
/// treated as "no pin"; a line scan would miss or over-credit TOML.
pub(crate) fn manifest_pins_registry_crate(text: &str) -> Result<bool, String> {
    let value: toml::Value =
        toml::from_str(text).map_err(|err| format!("not valid TOML: {err}"))?;
    let Some(root) = value.as_table() else {
        return Err("root is not a table".to_string());
    };
    Ok(table_pins_registry(root))
}

fn table_pins_registry(table: &toml::Table) -> bool {
    const DEP_KEYS: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];
    for key in DEP_KEYS {
        if let Some(deps) = table.get(key).and_then(toml::Value::as_table)
            && deps.values().any(dep_is_registry_pin)
        {
            return true;
        }
    }
    if let Some(targets) = table.get("target").and_then(toml::Value::as_table) {
        for spec in targets.values() {
            if let Some(cfg) = spec.as_table()
                && table_pins_registry(cfg)
            {
                return true;
            }
        }
    }
    false
}

fn dep_is_registry_pin(value: &toml::Value) -> bool {
    match value {
        toml::Value::String(_) => true,
        toml::Value::Table(dep) => registry_version_pin(dep),
        _ => false,
    }
}

fn registry_version_pin(dep: &toml::Table) -> bool {
    if dep.contains_key("path") || dep.contains_key("git") {
        return false;
    }
    if dep.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
        return false;
    }
    match dep.get("version") {
        Some(toml::Value::String(_)) => true,
        Some(toml::Value::Table(version)) => {
            version.get("workspace").and_then(toml::Value::as_bool) != Some(true)
        }
        _ => false,
    }
}

/// Retained Rust sources are stored as `<name>.rs.txt` so the vendored
/// upstream code is fixture data, not repository Rust: it stays out of the
/// workspace's Rust gates and PR diff-scope budget. The run-owned copy gets
/// the upstream `.rs` name back.
pub(crate) fn stored_path(logical: &str) -> String {
    if logical.ends_with(".rs") {
        format!("{logical}.txt")
    } else {
        logical.to_string()
    }
}

/// The upstream name of a stored file, or `None` for a bare `.rs` file that
/// should have been stored as `.rs.txt`.
pub(crate) fn logical_path(stored: &str) -> Option<String> {
    if let Some(rust) = stored.strip_suffix(".rs.txt") {
        Some(format!("{rust}.rs"))
    } else if stored.ends_with(".rs") {
        None
    } else {
        Some(stored.to_string())
    }
}

fn files_under(root: &Path) -> Result<BTreeSet<String>, String> {
    let mut found = BTreeSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries =
            fs::read_dir(&dir).map_err(|err| format!("read {}: {err}", normalize_path(&dir)))?;
        for entry in entries {
            let entry = entry.map_err(|err| format!("read {}: {err}", normalize_path(&dir)))?;
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(rel) = path.strip_prefix(root) {
                found.insert(normalize_path(rel));
            }
        }
    }
    Ok(found)
}

pub(crate) fn case_violations(case: &Case, subject: &Subject, dir: &Path) -> Vec<String> {
    let mut violations = oracle::expected_violations(case);
    let id = &case.case_id;
    for (field, value) in [
        ("behavior_family", &case.behavior_family),
        ("test_shape", &case.test_shape),
        ("truth.test_command", &case.truth.test_command),
        ("truth.toolchain", &case.truth.toolchain),
        (
            "labeling_observation.ripr_commit",
            &case.labeling_observation.ripr_commit,
        ),
    ] {
        if value.trim().is_empty() {
            violations.push(format!("case `{id}` has an empty `{field}`"));
        }
    }
    // `relabel` replays cargo test commands only, so only a Rust case must
    // name one; another language's labels record the command they ran.
    let rust = is_rust_corpus(dir);
    if rust
        && !case.truth.test_command.trim().is_empty()
        && let Err(err) = super::verdict_corpus_relabel::test_command_args(&case.truth.test_command)
    {
        violations.push(format!("case `{id}` cannot be replayed: {err}"));
    }
    if case.truth.method != "runtime_mutant_kill" {
        violations.push(format!(
            "case `{id}` truth method `{}` is not runtime_mutant_kill",
            case.truth.method
        ));
    }
    if case
        .hard_case
        .as_deref()
        .is_some_and(|note| note.trim().is_empty())
    {
        violations.push(format!(
            "case `{id}` hard_case is present but empty; say why the case is hard or remove the field"
        ));
    }
    if case.labeling_observation.excerpt_parity != "matched" {
        violations.push(format!(
            "case `{id}` excerpt findings were not shown to match the full checkout"
        ));
    }
    if case.reasoning.trim().len() < 40 {
        violations.push(format!(
            "case `{id}` reasoning is missing or too thin to audit"
        ));
    }
    let ideal = case.truth.state.ideal();
    if case.expected.ideal_verdict != ideal {
        violations.push(format!(
            "case `{id}` ideal_verdict `{}` contradicts truth `{}` (must be `{}`)",
            case.expected.ideal_verdict.as_str(),
            case.truth.state.as_str(),
            ideal.as_str()
        ));
    }
    let acceptable: BTreeSet<Verdict> = case.expected.acceptable_verdicts.iter().copied().collect();
    let law: BTreeSet<Verdict> = case.truth.state.acceptable().iter().copied().collect();
    if acceptable != law {
        violations.push(format!(
            "case `{id}` acceptable_verdicts drift from the truth table for `{}`",
            case.truth.state.as_str()
        ));
    }
    let mutants = &case.truth.mutants;
    if mutants.is_empty() {
        violations.push(format!(
            "case `{id}` has no mutant outcome behind its truth"
        ));
    }
    if case.edit_kind == EditKind::BehaviorChange && mutants.len() != 1 {
        violations.push(format!(
            "case `{id}` is a behavior_change with {} mutants; it must list exactly one, the edit itself",
            mutants.len()
        ));
    }
    let failing = mutants
        .iter()
        .filter(|m| m.outcome == MutantOutcome::TestsFailed)
        .count();
    let derived = match failing {
        0 => TruthState::NotDiscriminated,
        k if k == mutants.len() => TruthState::Discriminated,
        _ => TruthState::PartiallyDiscriminated,
    };
    if !mutants.is_empty() && derived != case.truth.state {
        violations.push(format!(
            "case `{id}` truth `{}` does not follow from {failing}/{} mutants that failed the tests (`{}`)",
            case.truth.state.as_str(),
            mutants.len(),
            derived.as_str()
        ));
    }
    for mutant in mutants {
        if mutant.equivalence_review.trim().is_empty() {
            violations.push(format!(
                "case `{id}` mutant `{}` has no equivalence review",
                mutant.replacement
            ));
        }
        let failed = mutant.outcome == MutantOutcome::TestsFailed;
        if !failed && mutant.kill_kind.is_some() {
            violations.push(format!(
                "case `{id}` mutant `{}` records a kill_kind but its tests passed",
                mutant.replacement
            ));
        }
        let named_failure = failed && mutant.kill_kind != Some(KillKind::Process);
        if named_failure != mutant.failing_test.is_some() {
            violations.push(format!(
                "case `{id}` mutant `{}` must name one failing test for a test kill and none for a process kill or passing outcome",
                mutant.replacement
            ));
        }
        if let Some(name) = &mutant.failing_test
            && !(if rust {
                is_one_test_name(name)
            } else {
                is_one_test_title(name)
            })
        {
            violations.push(format!(
                "case `{id}` mutant `{}` failing_test `{name}` is not one test name; name one test that failed and put any other observations in equivalence_review",
                mutant.replacement
            ));
        }
        match (case.edit_kind, mutant.mutated_line.as_deref()) {
            (EditKind::BehaviorPreservingRewrite, None) => violations.push(format!(
                "case `{id}` mutant `{}` has no mutated_line; give the trimmed anchor line with the mutant applied (empty removes the statement) so verdict-corpus relabel can replay it",
                mutant.replacement
            )),
            (EditKind::BehaviorChange, Some(_)) => violations.push(format!(
                "case `{id}` is a behavior_change, whose mutant is the edit itself; remove mutated_line from mutant `{}`",
                mutant.replacement
            )),
            (_, Some(line)) if line.contains('\n') || line != line.trim() => {
                violations.push(format!(
                    "case `{id}` mutant `{}` mutated_line must be one trimmed line",
                    mutant.replacement
                ));
            }
            _ => {}
        }
    }
    // The diff sits beside its record, so no case can borrow another's diff
    // and leave its own unscored.
    let own_diff = format!("cases/{id}.diff");
    if case.diff != own_diff {
        violations.push(format!(
            "case `{id}` diff `{}` is not `{own_diff}`",
            case.diff
        ));
    }
    let mut unsafe_path = false;
    for (field, path) in [("diff", &case.diff), ("anchor.file", &case.anchor.file)] {
        if !safe_relative(path) {
            violations.push(format!(
                "case `{id}` {field} `{path}` is unsafe; use a relative path without `..`"
            ));
            unsafe_path = true;
        }
    }
    if unsafe_path {
        return violations;
    }
    if !subject
        .retained_files
        .iter()
        .any(|f| f.path == case.anchor.file)
    {
        violations.push(format!(
            "case `{id}` anchor file `{}` is not retained by subject `{}`",
            case.anchor.file, subject.subject_id
        ));
    }
    match read(&dir.join(&case.diff)).and_then(|text| parse_patch(&text)) {
        Ok(patches) => {
            // Every patched path must be a retained file, so applying the
            // diff can only touch the run-owned copy of the subject.
            for patch in &patches {
                if !safe_relative(&patch.path)
                    || !subject.retained_files.iter().any(|f| f.path == patch.path)
                {
                    violations.push(format!(
                        "case `{id}` diff patches `{}`, which is unsafe or not retained by subject `{}`; patch only retained files",
                        patch.path, subject.subject_id
                    ));
                }
            }
            let touches = patches.iter().any(|patch| {
                patch.path == case.anchor.file && patch.added_lines().contains(&case.anchor.line)
            });
            if !touches {
                violations.push(format!(
                    "case `{id}` diff does not add line {} of `{}`",
                    case.anchor.line, case.anchor.file
                ));
            }
            let anchor_text = patches
                .iter()
                .filter(|patch| patch.path == case.anchor.file)
                .find_map(|patch| patch.added_line_text(case.anchor.line));
            if let Some(anchor_text) = anchor_text {
                for mutant in mutants {
                    if mutant.mutated_line.as_deref() == Some(anchor_text.trim()) {
                        violations.push(format!(
                            "case `{id}` mutant `{}` mutated_line equals the edited anchor line, so it changes nothing",
                            mutant.replacement
                        ));
                    }
                }
            }
        }
        Err(err) => violations.push(format!("case `{id}` diff: {err}")),
    }
    violations
}

#[derive(Debug)]
pub(crate) struct FilePatch {
    pub(crate) path: String,
    pub(crate) hunks: Vec<Hunk>,
}

#[derive(Debug)]
pub(crate) struct Hunk {
    pub(crate) old_start: usize,
    pub(crate) new_start: usize,
    pub(crate) lines: Vec<(char, String)>,
}

impl FilePatch {
    /// The text the patch adds at new-file `line`, if it adds that line.
    pub(crate) fn added_line_text(&self, line: usize) -> Option<&str> {
        for hunk in &self.hunks {
            let mut at = hunk.new_start;
            for (kind, text) in &hunk.lines {
                match kind {
                    '+' if at == line => return Some(text),
                    '+' | ' ' => at += 1,
                    _ => {}
                }
            }
        }
        None
    }

    pub(crate) fn added_lines(&self) -> BTreeSet<usize> {
        let mut added = BTreeSet::new();
        for hunk in &self.hunks {
            let mut line = hunk.new_start;
            for (kind, _) in &hunk.lines {
                match kind {
                    '+' => {
                        added.insert(line);
                        line += 1;
                    }
                    ' ' => line += 1,
                    _ => {}
                }
            }
        }
        added
    }
}

/// `@@ -a[,b] +c[,d] @@` as (old_start, old_count, new_start, new_count).
fn hunk_header(header: &str) -> Option<(usize, usize, usize, usize)> {
    let body = header.strip_prefix("@@ -")?;
    let (old, rest) = body.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let range = |range: &str| -> Option<(usize, usize)> {
        match range.split_once(',') {
            Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
            None => Some((range.parse().ok()?, 1)),
        }
    };
    let (old_start, old_count) = range(old)?;
    let (new_start, new_count) = range(new)?;
    Some((old_start, old_count, new_start, new_count))
}

/// Minimal unified-diff reader for the corpus's edit-in-place patches: one or
/// more existing files, no renames, creations or deletions. Each hunk body is
/// read to exactly the line counts its header declares, and each hunk's new
/// start must follow from its old start and the earlier hunks' size changes,
/// so an anchor read from `added_lines` names the line the edit really adds.
pub(crate) fn parse_patch(text: &str) -> Result<Vec<FilePatch>, String> {
    let mut patches: Vec<FilePatch> = Vec::new();
    let mut offset: i64 = 0;
    let mut lines = text.lines().enumerate().peekable();
    while let Some((idx, line)) = lines.next() {
        let at = idx + 1;
        if let Some(old) = line.strip_prefix("--- ") {
            let new = lines
                .next()
                .and_then(|(_, l)| l.strip_prefix("+++ "))
                .ok_or_else(|| format!("diff line {at}: `---` header is not followed by `+++`"))?;
            let old = old
                .strip_prefix("a/")
                .ok_or_else(|| format!("diff line {at}: old path `{old}` lacks the `a/` prefix"))?;
            let new = new.strip_prefix("b/").ok_or_else(|| {
                format!(
                    "diff line {}: new path `{new}` lacks the `b/` prefix",
                    at + 1
                )
            })?;
            if old != new {
                return Err(format!(
                    "diff line {at}: rename `{old}` -> `{new}` is not supported; edit one file in place"
                ));
            }
            patches.push(FilePatch {
                path: new.to_string(),
                hunks: Vec::new(),
            });
            offset = 0;
        } else if line.starts_with("@@") {
            let (old_start, old_count, new_start, new_count) = hunk_header(line)
                .ok_or_else(|| format!("diff line {at}: bad hunk header `{line}`"))?;
            // Corpus edits rewrite lines in place; a pure insertion or
            // deletion hunk has shifted start semantics the anchor check
            // cannot pin, so it is refused outright.
            if old_count == 0 || new_count == 0 {
                return Err(format!(
                    "diff line {at}: hunk `{line}` only inserts or only deletes; corpus edits must rewrite at least one line in place"
                ));
            }
            if new_start as i64 != old_start as i64 + offset {
                return Err(format!(
                    "diff line {at}: hunk new start {new_start} does not follow from old start {old_start} and earlier hunks (expected {}); regenerate the diff",
                    old_start as i64 + offset
                ));
            }
            let patch = patches.last_mut().ok_or_else(|| {
                format!("diff line {at}: hunk before any `---`/`+++` file header")
            })?;
            let mut hunk = Hunk {
                old_start,
                new_start,
                lines: Vec::new(),
            };
            let (mut old_seen, mut new_seen) = (0usize, 0usize);
            while old_seen < old_count || new_seen < new_count {
                let Some((body_idx, next)) = lines.next() else {
                    return Err(format!(
                        "diff line {at}: hunk ends early ({old_seen}/{old_count} old and {new_seen}/{new_count} new lines); regenerate the diff"
                    ));
                };
                let kind = next.chars().next().unwrap_or(' ');
                match kind {
                    ' ' => {
                        old_seen += 1;
                        new_seen += 1;
                    }
                    '-' => old_seen += 1,
                    '+' => new_seen += 1,
                    '\\' => continue,
                    _ => {
                        return Err(format!(
                            "diff line {}: `{next}` is not a hunk body line; the hunk header declares more lines than follow",
                            body_idx + 1
                        ));
                    }
                }
                hunk.lines
                    .push((kind, next.get(1..).unwrap_or_default().to_string()));
            }
            if old_seen != old_count || new_seen != new_count {
                return Err(format!(
                    "diff line {at}: hunk body has {old_seen} old and {new_seen} new lines but the header declares {old_count} and {new_count}"
                ));
            }
            if lines.peek().is_some_and(|(_, l)| l.starts_with('\\')) {
                lines.next();
            }
            offset += new_count as i64 - old_count as i64;
            patch.hunks.push(hunk);
        }
    }
    if patches.is_empty() {
        return Err("diff has no `---`/`+++` file patches".to_string());
    }
    Ok(patches)
}

/// Apply one file patch, refusing on any context or removed-line mismatch so
/// a drifted excerpt fails loudly instead of measuring a different edit.
pub(crate) fn apply_patch(original: &str, patch: &FilePatch) -> Result<String, String> {
    let trailing_newline = original.ends_with('\n');
    let source: Vec<&str> = original.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut cursor = 0usize;
    for hunk in &patch.hunks {
        let start = hunk.old_start.saturating_sub(1);
        if start < cursor || start > source.len() {
            return Err(format!(
                "{}: hunk at line {} is out of order",
                patch.path, hunk.old_start
            ));
        }
        out.extend(source[cursor..start].iter().map(|s| (*s).to_string()));
        cursor = start;
        for (kind, text) in &hunk.lines {
            match kind {
                ' ' | '-' => {
                    if source.get(cursor) != Some(&text.as_str()) {
                        return Err(format!(
                            "{}: line {} does not match the patch context",
                            patch.path,
                            cursor + 1
                        ));
                    }
                    if *kind == ' ' {
                        out.push(text.clone());
                    }
                    cursor += 1;
                }
                _ => out.push(text.clone()),
            }
        }
    }
    out.extend(source[cursor..].iter().map(|s| (*s).to_string()));
    let mut text = out.join("\n");
    if trailing_newline {
        text.push('\n');
    }
    Ok(text)
}

/// Copy a stored subject, restoring upstream `.rs` names.
pub(crate) fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    for rel in files_under(from)? {
        let logical = logical_path(&rel).ok_or_else(|| {
            format!(
                "{} is stored as bare Rust source; run validate",
                normalize_path(&from.join(&rel))
            )
        })?;
        let target = to.join(&logical);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("create {}: {err}", normalize_path(parent)))?;
        }
        fs::copy(from.join(&rel), &target)
            .map_err(|err| format!("copy {}: {err}", normalize_path(&target)))?;
    }
    Ok(())
}

/// Copy the retained subject into a fresh run-owned workspace and apply the
/// case edit there; the tracked excerpt is never mutated.
fn materialize(dir: &Path, case: &Case, work_root: &Path) -> Result<(PathBuf, PathBuf), String> {
    let work = work_root.join(&case.case_id);
    match fs::remove_dir_all(&work) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("clear {}: {err}", normalize_path(&work))),
    }
    copy_tree(&dir.join("subjects").join(&case.subject_id), &work)?;
    materialize_edit(dir, case, &work)?;
    let absolute = |p: &Path| {
        std::path::absolute(p).map_err(|err| format!("resolve {}: {err}", normalize_path(p)))
    };
    Ok((absolute(&work)?, absolute(&dir.join(&case.diff))?))
}

/// Apply the case edit to a run-owned tree and return the anchored file.
pub(crate) fn materialize_edit(dir: &Path, case: &Case, work: &Path) -> Result<PathBuf, String> {
    let diff_path = dir.join(&case.diff);
    let context = |err: String| {
        format!(
            "case `{}` ({}): {err}; the retained excerpt and the case diff disagree, so restore the excerpt or regenerate the diff",
            case.case_id,
            normalize_path(&diff_path)
        )
    };
    for patch in parse_patch(&read(&diff_path)?).map_err(context)? {
        // validate() already refuses these; refuse again here so no caller
        // can write outside the run-owned copy.
        if !safe_relative(&patch.path) {
            return Err(context(format!("patch path `{}` is unsafe", patch.path)));
        }
        let target = work.join(&patch.path);
        let patched = apply_patch(&read(&target)?, &patch).map_err(context)?;
        fs::write(&target, patched)
            .map_err(|err| format!("write {}: {err}", normalize_path(&target)))?;
    }
    Ok(work.join(&case.anchor.file))
}

fn run_case(dir: &Path, case: &Case, work_root: &Path) -> Result<(Value, Option<String>), String> {
    run_case_expecting(dir, case, work_root, None)
}

/// `run_case` with the expected language named by the caller. The corpus
/// routes it from the anchor file; a test names another to exercise the live
/// admission against a real producer result.
pub(crate) fn run_case_expecting(
    dir: &Path,
    case: &Case,
    work_root: &Path,
    language: Option<&'static str>,
) -> Result<(Value, Option<String>), String> {
    let (work, diff) = materialize(dir, case, work_root)?;
    let anchored_file = work.join(&case.anchor.file);
    let anchor_line = read(&anchored_file)?
        .lines()
        .nth(case.anchor.line.saturating_sub(1))
        .map(str::to_string);
    let cache = std::path::absolute(work_root.join(".cache").join(&case.case_id))
        .map_err(|err| format!("resolve cache dir: {err}"))?;
    let binary = if case.perl_facts.is_some() {
        ripr_perl_fixture_binary()?
    } else {
        ripr_fixture_binary()?
    };
    let mut args = vec![
        "check".to_string(),
        "--root".to_string(),
        work.to_string_lossy().into_owned(),
        "--diff".to_string(),
        diff.to_string_lossy().into_owned(),
        "--json".to_string(),
    ];
    if let Some(facts) = &case.perl_facts {
        let packet = std::path::absolute(dir.join(&facts.packet))
            .map_err(|err| format!("resolve {}: {err}", facts.packet))?;
        args.push("--perl-facts".to_string());
        args.push(packet.to_string_lossy().into_owned());
    }
    let cache_value = cache.to_string_lossy().into_owned();
    let stdout = run_case_output(&binary, &args, &cache_value)?;
    let mut subject = case_subject(
        case,
        &fs::read(&diff).map_err(|err| format!("read {}: {err}", normalize_path(&diff)))?,
    )?;
    if let Some(language) = language {
        subject.language = language;
    }
    let mut check = case_check_output(&stdout, case, &binary, &subject)?;
    relativize_probe_files(&mut check, &work);
    // ripr may report the canonical root (macOS `/var` is `/private/var`);
    // strip that spelling too so findings still land on their anchors.
    if let Ok(canonical) = fs::canonicalize(&work) {
        relativize_probe_files(&mut check, &canonical);
    }
    Ok((check, anchor_line))
}

/// Parent workers already parallelize cases. Pin each child Rayon pool to one
/// worker without changing the parent pool or another case's cache.
fn run_case_output(binary: &str, args: &[String], cache: &str) -> Result<String, String> {
    run_output_owned_with_envs(
        binary,
        args,
        &[(CACHE_ENV, cache), ("RAYON_NUM_THREADS", "1")],
    )
}

/// What the harness fixed about a live case before ripr ran: the language the
/// corpus dispatches the case to and the exact diff bytes handed to ripr. The
/// returned output is checked against these, never the other way round.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CaseSubject {
    pub(crate) language: &'static str,
    pub(crate) diff_sha256: String,
}

/// The language the anchored source file dispatches to. This is the harness's
/// own routing of the case; ripr's output cannot select its expected identity.
pub(crate) fn expected_language(anchor_file: &str) -> Option<&'static str> {
    let extension = Path::new(anchor_file).extension()?.to_str()?;
    match extension {
        "rs" => Some("rust"),
        "py" => Some("python"),
        "ts" | "tsx" | "mts" | "cts" => Some("typescript"),
        "js" | "jsx" | "mjs" | "cjs" => Some("javascript"),
        "pm" | "pl" | "t" => Some("perl"),
        _ => None,
    }
}

pub(crate) fn case_subject(case: &Case, diff_bytes: &[u8]) -> Result<CaseSubject, String> {
    let language = expected_language(&case.anchor.file).ok_or_else(|| {
        format!(
            "case `{}`: the anchor file `{}` does not dispatch to a known language, so the expected measurement cannot be named",
            case.case_id, case.anchor.file
        )
    })?;
    Ok(CaseSubject {
        language,
        diff_sha256: sha256_hex(diff_bytes),
    })
}

/// Parse one case's `ripr check --json` output. Refuse a failed Perl packet
/// run, then require affirmative producer evidence that the expected language
/// was analyzed for this case's diff before any row can be scored.
pub(crate) fn case_check_output(
    stdout: &str,
    case: &Case,
    binary: &str,
    subject: &CaseSubject,
) -> Result<Value, String> {
    let check: Value = serde_json::from_str(stdout).map_err(|err| {
        format!(
            "case `{}`: ripr check did not emit JSON: {err}",
            case.case_id
        )
    })?;
    if case.perl_facts.is_some() {
        refuse_incomplete_perl_run(&check, &case.case_id, binary)?;
    }
    admit_measurement(&check, &case.case_id, binary, subject)?;
    Ok(check)
}

/// Outcome kinds the bounded corpus contract scores: the analysis ran over the
/// diff and either completed or disclosed its own limitations (which the
/// verdict mapping reads as `limited`). `no_scope`, `no_changed_lines`,
/// `unsupported_input` and `analysis_failed` establish no measurement of a case
/// that declares a changed subject.
const SCOREABLE_OUTCOME_KINDS: [&str; 4] = [
    "complete_with_findings",
    "complete_no_findings",
    "no_behavioral_candidates",
    "partial_with_limitations",
];

/// A parsed `{"findings":[]}`, exit code 0, an enabled configuration or a file
/// count is not evidence that the expected language analyzed this case. A
/// successful `LanguageRun` is omitted by design, so its absence cannot be a
/// completion receipt either. The producer's own `analysis_outcome` supplies
/// the completion kind and the digest of the diff it read; `summary` supplies
/// the languages the diff routed to.
pub(crate) fn admit_measurement(
    check: &Value,
    case_id: &str,
    binary: &str,
    subject: &CaseSubject,
) -> Result<(), String> {
    let unestablished = |why: String| {
        format!(
            "case `{case_id}`: {binary} output does not establish a measurement of the {} adapter: {why}; the case cannot be scored",
            subject.language
        )
    };
    let Some(outcome) = check.pointer("/analysis_outcome/outcome") else {
        return Err(unestablished(
            "it carries no analysis_outcome completion evidence".to_string(),
        ));
    };
    let kind = outcome
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("missing");
    if !SCOREABLE_OUTCOME_KINDS.contains(&kind) {
        return Err(unestablished(format!("the analysis outcome is `{kind}`")));
    }
    let expected_input = format!("sha256:{}", subject.diff_sha256);
    match outcome
        .pointer("/identity/input_identity")
        .and_then(Value::as_str)
    {
        Some(identity) if identity == expected_input => {}
        Some(identity) => {
            return Err(unestablished(format!(
                "its input identity `{identity}` is not this case's diff `{expected_input}`"
            )));
        }
        None => {
            return Err(unestablished(
                "it names no input identity to bind to this case's diff".to_string(),
            ));
        }
    }
    let routed = check
        .pointer("/summary/changed_files_by_language")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            unestablished("it lists no changed_files_by_language for the diff".to_string())
        })?;
    let mut for_language = routed
        .iter()
        .filter(|entry| entry.get("language").and_then(Value::as_str) == Some(subject.language));
    // The adapter's own file count is not read: a packet-driven Perl run
    // analyzes its facts with an honest zero admitted files.
    let (Some(_), None) = (for_language.next(), for_language.next()) else {
        return Err(unestablished(
            "the diff is not routed to that language exactly once".to_string(),
        ));
    };
    // The aggregate outcome can read complete while a sibling language carries
    // the evidence. The producer's per-language row (#11272) says whether the
    // expected language's own adapter ran: it must be present exactly once
    // and evidenced, not skipped, unavailable, failed or out of scope.
    let rows = check
        .pointer("/language_completeness/languages")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            unestablished("it carries no language_completeness projection".to_string())
        })?;
    let mut own = rows
        .iter()
        .filter(|row| row.get("language").and_then(Value::as_str) == Some(subject.language));
    let (Some(row), None) = (own.next(), own.next()) else {
        return Err(unestablished(
            "language_completeness has no single row for that language".to_string(),
        ));
    };
    let status = row
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("missing");
    if !EVIDENCED_LANGUAGE_STATUSES.contains(&status) {
        return Err(unestablished(format!(
            "its language_completeness row is `{status}`"
        )));
    }
    Ok(())
}

/// Per-language completeness statuses that evidence an adapter run over the
/// case: it completed with findings, completed with none, or completed while
/// disclosing its own limits. Every other status (`unavailable`, `invalid`,
/// `failed`, `unsupported`, `not_selected`, `no_current_scope`) means the
/// expected language was not measured.
const EVIDENCED_LANGUAGE_STATUSES: [&str; 3] = ["complete", "complete_zero", "partial"];

/// A non-aborting Perl failure can exit zero with no findings. It is a failed
/// measurement, not a silent verdict. Successful runs may omit language_runs.
/// A partial packet is separate from an incomplete language run and may still
/// produce a bounded finding under the existing corpus limitation rules.
pub(crate) fn refuse_incomplete_perl_run(
    check: &Value,
    case_id: &str,
    binary: &str,
) -> Result<(), String> {
    let Some(runs) = check.get("language_runs") else {
        return Ok(());
    };
    let runs = runs
        .as_array()
        .ok_or_else(|| format!("case `{case_id}`: {binary} emitted malformed language_runs"))?;
    for run in runs {
        let language = run.get("language").and_then(Value::as_str).ok_or_else(|| {
            format!("case `{case_id}`: {binary} emitted a language run without a language")
        })?;
        if language != "perl" {
            continue;
        }
        let status = run
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("missing");
        if status == "ok" {
            continue;
        }
        let reason = run
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("no reason given");
        return Err(format!(
            "case `{case_id}`: {binary} reported the Perl language run `{status}`: {reason}; the packet case cannot be scored"
        ));
    }
    Ok(())
}

/// ripr names probe files by joining them onto the absolute `--root`; the
/// corpus anchors are root-relative, so strip the run-owned workspace prefix.
pub(crate) fn relativize_probe_files(check: &mut Value, root: &Path) {
    let prefix = format!("{}/", normalize_path(root).trim_end_matches('/'));
    if let Some(findings) = check.get_mut("findings").and_then(Value::as_array_mut) {
        for finding in findings {
            if let Some(file) = finding.pointer_mut("/probe/file")
                && let Some(text) = file.as_str()
            {
                let text = text.replace('\\', "/");
                if let Some(rel) = text.strip_prefix(&prefix) {
                    *file = Value::String(rel.to_string());
                }
            }
        }
    }
}

/// Run `ripr check` on each case in parallel. Every case owns its work and
/// cache directories, so runs share nothing; rows keep the corpus order.
fn run_corpus(dir: &Path, corpus: &Corpus, work_root: &Path) -> Result<Report, String> {
    // Build once before fanning out so no case waits on the package lock.
    // Each build that runs a case names itself, so the report records the
    // analyzer that produced these rows rather than one inferred later.
    let mut versions = BTreeSet::new();
    if corpus.cases.iter().any(|case| case.perl_facts.is_some()) {
        versions.insert(analyzer_version(Path::new(&ripr_perl_fixture_binary()?))?);
    }
    if corpus.cases.iter().any(|case| case.perl_facts.is_none()) {
        versions.insert(analyzer_version(Path::new(&ripr_fixture_binary()?))?);
    }
    let results: Vec<Result<(Value, Option<String>), String>> = corpus
        .cases
        .par_iter()
        .map(|case| run_case(dir, case, work_root))
        .collect();
    let mut checks = Vec::new();
    let mut anchor_lines = BTreeMap::new();
    for (case, result) in corpus.cases.iter().zip(results) {
        let (check, anchor_line) = result?;
        if let Some(line) = anchor_line {
            anchor_lines.insert(case.case_id.clone(), line);
        }
        checks.push((case.case_id.clone(), check));
    }
    let reject_examples = coverage::abstaining_reject_example_ids_for_corpus(dir)?;
    let mut report = build_report(corpus, &checks, &anchor_lines, &reject_examples)?;
    report.analyzer_version = run_analyzer_version(versions);
    Ok(report)
}

/// The builds a run executed, one line each; the Perl and default fixture
/// builds normally share one identity, so they collapse to it.
fn run_analyzer_version(versions: BTreeSet<String>) -> Option<String> {
    if versions.is_empty() {
        None
    } else {
        Some(versions.into_iter().collect::<Vec<_>>().join("; "))
    }
}

pub(crate) fn validated_corpus(dir: &Path) -> Result<(Corpus, SpecExampleCoverage), String> {
    let corpus = load_corpus(dir)?;
    let ledger: Ledger = coverage::load_ledger(dir)?;
    let specs: SpecExamples = coverage::scan_specs(Path::new(coverage::SPECS_DIR))?;
    let mut violations = validate(&corpus, dir);
    violations.extend(coverage::coverage_violations(&corpus, &ledger, &specs));
    violations.extend(oracle::oracle_ledger_violations(&corpus, &ledger, &specs));
    let case_ids: BTreeSet<&str> = corpus.cases.iter().map(|c| c.case_id.as_str()).collect();
    violations.extend(known_false::known_false_ledger_violations(
        &case_ids,
        &ledger,
        &coverage::ledger_label(dir),
    ));
    if violations.is_empty() {
        let mut coverage = coverage::spec_example_coverage(&corpus, &ledger, &specs);
        coverage.ledger = coverage::ledger_label(dir);
        Ok((corpus, coverage))
    } else {
        Err(format!(
            "verdict corpus is invalid:\n- {}",
            violations.join("\n- ")
        ))
    }
}

/// Whether a corpus directory declares spec-example coverage via a ledger
/// file. Used in unit tests of the ledgerless structural path; production
/// validation requires the ledger for every committed corpus (#8775).
#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CorpusCoverage {
    Gated,
    Ungated,
}

#[cfg(test)]
pub(crate) fn corpus_coverage_mode(dir: &Path) -> CorpusCoverage {
    if dir.join(coverage::LEDGER_FILE).is_file() {
        CorpusCoverage::Gated
    } else {
        CorpusCoverage::Ungated
    }
}

/// Validate one corpus honoring its coverage declaration: every committed
/// corpus must carry its spec-example ledger (#6686 review for Rust, #7650
/// for Python and TypeScript, #8775 for Perl), so a deleted or renamed
/// ledger fails instead of silently dropping the coverage floor. Every
/// subcommand funnels through here so `--language` behaves the same for
/// `validate`, `report`, `check` and `bless`.
fn validated_corpus_declared(dir: &Path) -> Result<(Corpus, Option<SpecExampleCoverage>), String> {
    validated_corpus(dir).map(|(corpus, coverage)| (corpus, Some(coverage)))
}

/// `validated_corpus` without the coverage half, for tests of a corpus that
/// declares no ledger. Production paths require a ledger; structural
/// validation still applies and only the spec-example gate is skipped.
#[cfg(test)]
pub(crate) fn validated_corpus_without_coverage(dir: &Path) -> Result<Corpus, String> {
    let corpus = load_corpus(dir)?;
    let mut violations = validate(&corpus, dir);
    violations.extend(oracle::ungated_label_violations(&corpus, dir));
    if violations.is_empty() {
        Ok(corpus)
    } else {
        Err(format!(
            "verdict corpus is invalid:\n- {}",
            violations.join("\n- ")
        ))
    }
}

/// Keep only the named cases. Validation still covers the whole corpus.
pub(crate) fn select_cases(corpus: &mut Corpus, ids: &[String]) -> Result<(), String> {
    // An empty selection would score zero cases and pass.
    if ids.is_empty() {
        return Err("verdict-corpus: --cases names no case".to_string());
    }
    let known: BTreeSet<&str> = corpus.cases.iter().map(|c| c.case_id.as_str()).collect();
    let unknown: Vec<&str> = ids
        .iter()
        .map(String::as_str)
        .filter(|id| !known.contains(id))
        .collect();
    if !unknown.is_empty() {
        return Err(format!(
            "verdict-corpus: unknown case `{}`",
            unknown.join("`, `")
        ));
    }
    let wanted: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
    corpus
        .cases
        .retain(|case| wanted.contains(case.case_id.as_str()));
    Ok(())
}

fn first_differing_line(expected: &str, actual: &str) -> String {
    for (index, (e, a)) in expected.lines().zip(actual.lines()).enumerate() {
        if e != a {
            return format!("line {}: expected `{e}`, got `{a}`", index + 1);
        }
    }
    "length differs".to_string()
}

/// The committed expected state: one `rows/<case_id>.json` per case and
/// nothing else. A PR that adds a case adds one row file. The aggregate rates
/// are derived from the rows (`expected_report`), so no line is shared between
/// case PRs.
pub(crate) const ROWS_DIR: &str = "rows";

pub(crate) fn render_row_json(row: &CaseRow) -> Result<String, String> {
    pretty(row, "verdict corpus row")
}

/// Every difference between `report` and the committed expected state. With
/// `whole_corpus` false (a `--cases` run) only the selected rows are
/// compared; the stale-file check needs every case.
pub(crate) fn expected_drift(
    expected_dir: &Path,
    report: &Report,
    whole_corpus: bool,
) -> Result<Vec<String>, String> {
    let mut drift = Vec::new();
    let rows_dir = expected_dir.join(ROWS_DIR);
    for row in &report.rows {
        let path = rows_dir.join(format!("{}.json", row.case_id));
        let actual = render_row_json(row)?;
        match fs::read_to_string(&path) {
            Ok(expected) if expected == actual => {}
            Ok(expected) => drift.push(format!(
                "case `{}`: {} ({})",
                row.case_id,
                if row.changed_since_labeling {
                    "verdict moved; changed since labeling"
                } else {
                    "row moved"
                },
                first_differing_line(&expected, &actual)
            )),
            Err(_) => drift.push(format!(
                "case `{}`: no expected row at {}",
                row.case_id,
                normalize_path(&path)
            )),
        }
    }
    if !whole_corpus {
        return Ok(drift);
    }
    let ids: BTreeSet<&str> = report.rows.iter().map(|r| r.case_id.as_str()).collect();
    for entry in files_under(expected_dir)? {
        // A `summary.json` left from the old layout is stale too: the
        // summary is derived from the rows, never committed.
        let stale = entry
            .strip_prefix("rows/")
            .and_then(|name| name.strip_suffix(".json"))
            .is_none_or(|id| !ids.contains(id));
        if stale {
            drift.push(format!(
                "{} is not part of the expected state; remove it",
                normalize_path(&expected_dir.join(&entry))
            ));
        }
    }
    Ok(drift)
}

/// Replace the expected state with `report`, removing rows of cases that no
/// longer exist.
fn bless(expected_dir: &Path, report: &Report) -> Result<(), String> {
    let rows_dir = expected_dir.join(ROWS_DIR);
    match fs::remove_dir_all(expected_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("clear {}: {err}", normalize_path(expected_dir))),
    }
    fs::create_dir_all(&rows_dir)
        .map_err(|err| format!("create {}: {err}", normalize_path(&rows_dir)))?;
    let write = |path: PathBuf, text: String| {
        fs::write(&path, text).map_err(|err| format!("write {}: {err}", normalize_path(&path)))
    };
    for row in &report.rows {
        write(
            rows_dir.join(format!("{}.json", row.case_id)),
            render_row_json(row)?,
        )?;
    }
    Ok(())
}

/// How a report heading names a corpus language.
fn language_title(language: &str) -> &str {
    match language {
        "rust" => "Rust",
        "typescript" => "TypeScript",
        "python" => "Python",
        "perl" => "Perl",
        other => other,
    }
}

fn write_report(out: &Path, report: &Report, language: &str) -> Result<(), String> {
    fs::create_dir_all(out).map_err(|err| format!("create {}: {err}", normalize_path(out)))?;
    fs::write(out.join("report.json"), render_report_json(report)?)
        .map_err(|err| format!("write report.json: {err}"))?;
    fs::write(
        out.join("report.md"),
        render_report_markdown(report, language),
    )
    .map_err(|err| format!("write report.md: {err}"))?;
    Ok(())
}

/// Refuse an `--out` that is, or sits inside, the expected directory, in any
/// spelling: only `bless` writes there.
fn refuse_expected_out(out: &Path, expected_dir: &Path, language: &str) -> Result<(), String> {
    // Canonicalize the deepest existing ancestor and re-append the rest, so
    // the guard creates nothing before it decides.
    let resolve = |p: &Path| {
        let absolute = std::path::absolute(p)
            .map_err(|err| format!("resolve {}: {err}", normalize_path(p)))?;
        let mut existing = absolute.as_path();
        let mut rest = Vec::new();
        while !existing.exists() {
            let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else {
                break;
            };
            rest.push(name.to_os_string());
            existing = parent;
        }
        let mut resolved = fs::canonicalize(existing)
            .map_err(|err| format!("resolve {}: {err}", normalize_path(existing)))?;
        resolved.extend(rest.iter().rev());
        Ok::<PathBuf, String>(resolved)
    };
    if resolve(out)?.starts_with(resolve(expected_dir)?) {
        return Err(format!(
            "verdict-corpus: --out {} is inside the expected directory; run `cargo xtask verdict-corpus bless{}` to re-bless deliberately when a verdict change is intended",
            normalize_path(out),
            language_flag(language)
        ));
    }
    Ok(())
}

/// Refuse an `--out` inside ANY discovered corpus's expected directory, not
/// just the selected one: with sibling corpora, `--language typescript
/// --out fixtures/rust-verdict-corpus/expected` would otherwise pass the
/// selected guard and let `write_report` pollute the sibling's blessed
/// state, failing the next run on files only `bless` should write.
pub(super) fn refuse_any_expected_out(out: &Path, dir: &Path) -> Result<(), String> {
    // The selected corpus is always guarded, even when sibling discovery
    // fails or this corpus lives outside a fixtures tree.
    refuse_expected_out(out, &dir.join("expected"), &corpus_language(dir)?)?;
    let Some(fixtures) = dir.parent() else {
        return Ok(());
    };
    let Ok(discovered) = corpus_dirs(fixtures) else {
        return Ok(());
    };
    for sibling in discovered.into_iter().flatten() {
        // A sibling that names no usable language cannot be checked,
        // reported, or blessed, so there is no blessed state of its to
        // protect; its error still fails check-all through corpus_dirs.
        // Skipping it here keeps one malformed sibling from aborting every
        // other corpus's run through this shared guard.
        let Ok(language) = corpus_language(&sibling) else {
            continue;
        };
        refuse_expected_out(out, &sibling.join("expected"), &language)?;
    }
    Ok(())
}

const DRIFT_SHOWN: usize = 20;

const FIXTURES_DIR: &str = "fixtures";
const CORPUS_SUFFIX: &str = "-verdict-corpus";

/// The language prefix of a corpus directory: `rust` for
/// `fixtures/rust-verdict-corpus`.
/// The language a corpus directory names. It becomes a path component of
/// the run workspace, which `materialize` deletes and recreates per case, so
/// a name such as `..` or `.cache` that would leave that workspace is refused.
fn corpus_language(dir: &Path) -> Result<String, String> {
    let name = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let language = name.strip_suffix(CORPUS_SUFFIX).unwrap_or(&name);
    if language_name(language) {
        Ok(language.to_string())
    } else {
        Err(format!(
            "{} names no usable language; use `<language>{CORPUS_SUFFIX}`",
            normalize_path(dir)
        ))
    }
}

/// Run-owned workspaces live under one directory per language, so corpora
/// for other languages never share a case work or cache directory.
pub(crate) fn work_root(dir: &Path) -> Result<PathBuf, String> {
    Ok(Path::new(WORK_ROOT).join(corpus_language(dir)?))
}

/// Rust keeps the report path it always had; other languages nest under
/// their name.
pub(crate) fn default_out(dir: &Path) -> Result<PathBuf, String> {
    let language = corpus_language(dir)?;
    Ok(if language == "rust" {
        PathBuf::from(DEFAULT_OUT)
    } else {
        Path::new(DEFAULT_OUT).join(language)
    })
}

/// Every `<language>-verdict-corpus` entry under `fixtures`, sorted. An
/// entry that cannot be a corpus (no `corpus.json`, a symlink, a file, an
/// empty language) is an `Err` in place, so it fails the gate without
/// stopping the other corpora from being checked.
pub(crate) fn corpus_dirs(fixtures: &Path) -> Result<Vec<Result<PathBuf, String>>, String> {
    let entries = fs::read_dir(fixtures)
        .map_err(|err| format!("read {}: {err}", normalize_path(fixtures)))?;
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| format!("read {}: {err}", normalize_path(fixtures)))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(language) = name.strip_suffix(CORPUS_SUFFIX) else {
            continue;
        };
        let shown = normalize_path(&path);
        let is_symlink = fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_symlink());
        let problem = if !safe_id(language) {
            Some(format!(
                "{shown} names no usable language; use `<language>{CORPUS_SUFFIX}`"
            ))
        } else if is_symlink {
            Some(format!(
                "{shown} is a symlink; a corpus is one real directory"
            ))
        } else if !path.is_dir() {
            Some(format!("{shown} is not a directory"))
        } else if !path.join("corpus.json").is_file() {
            Some(format!(
                "{shown} has no corpus.json; restore it or rename the directory"
            ))
        } else {
            None
        };
        found.push((path.clone(), problem.map_or(Ok(path), Err)));
    }
    if found.is_empty() {
        return Err(format!(
            "no *{CORPUS_SUFFIX} directory under {}",
            normalize_path(fixtures)
        ));
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found.into_iter().map(|(_, entry)| entry).collect())
}

/// Check each corpus with `check`, continuing past failures so one run
/// reports every drifted or broken corpus. Returns how many were checked.
pub(crate) fn check_each(
    corpora: Vec<Result<PathBuf, String>>,
    check: impl Fn(&Path) -> Result<(), String>,
) -> Result<usize, String> {
    let mut failures = Vec::new();
    let mut checked = 0;
    for corpus in corpora {
        match corpus {
            Ok(dir) => {
                println!("verdict-corpus: checking {}", normalize_path(&dir));
                checked += 1;
                if let Err(err) = check(&dir) {
                    failures.push(err);
                }
            }
            Err(err) => failures.push(err),
        }
    }
    if failures.is_empty() {
        Ok(checked)
    } else {
        Err(failures.join("\n\n"))
    }
}

/// `report`, or with `check` also the comparison with the expected state.
fn score_corpus(
    dir: &Path,
    check: bool,
    cases: Option<&[String]>,
    out: Option<PathBuf>,
) -> Result<(), String> {
    let (corpus, coverage) = validated_corpus_declared(dir)?;
    score_loaded_corpus(dir, corpus, coverage, check, cases, out)
}

fn score_loaded_corpus(
    dir: &Path,
    mut corpus: Corpus,
    coverage: Option<SpecExampleCoverage>,
    check: bool,
    cases: Option<&[String]>,
    out: Option<PathBuf>,
) -> Result<(), String> {
    let expected_dir = dir.join("expected");
    // The floor gate needs no ripr runs, so fail fast before scoring.
    let floor_note = match (&coverage, check) {
        (Some(coverage), true) => coverage::floor_gate(coverage)?,
        _ => None,
    };
    if let Some(ids) = cases {
        select_cases(&mut corpus, ids)?;
    }
    let out = match out {
        Some(out) => out,
        None => default_out(dir)?,
    };
    refuse_any_expected_out(&out, dir)?;
    let mut report = run_corpus(dir, &corpus, &work_root(dir)?)?;
    report.spec_example_coverage = coverage;
    // Only a ledgered corpus can carry the `[oracle]` gate.
    let ledger = if dir.join(coverage::LEDGER_FILE).is_file() {
        Some(coverage::load_ledger(dir)?)
    } else {
        None
    };
    oracle::arm_gate(
        &mut report.oracle_accuracy,
        coverage::ledger_label(dir),
        ledger.as_ref().and_then(|l| l.oracle.as_ref()),
        cases.is_some(),
    );
    report.grid = ledger.as_ref().and_then(|l| l.grid.as_ref()).map(|gate| {
        grid::grid_report(
            &report.rows,
            gate,
            coverage::ledger_label(dir),
            cases.is_some(),
        )
    });
    write_report(&out, &report, &corpus_language(dir)?)?;
    println!(
        "verdict-corpus: {} cases; false verdicts {} ({}/{}), contradictions {} ({}/{}); wrote {}",
        report.cases_total,
        report.false_verdict_rate.rate,
        report.false_verdict_rate.numerator,
        report.false_verdict_rate.denominator,
        report.contradiction_rate.rate,
        report.contradiction_rate.numerator,
        report.contradiction_rate.denominator,
        normalize_path(&out)
    );
    if let Some(coverage) = &report.spec_example_coverage {
        println!(
            "verdict-corpus: spec examples covered {} ({}/{}), locked {}",
            coverage.coverage.rate,
            coverage.coverage.numerator,
            coverage.coverage.denominator,
            coverage.locked_examples
        );
    }
    if let Some(note) = coverage::axis_note(dir, &corpus, cases.is_some())? {
        println!("verdict-corpus: {note}");
    }
    if let Some(note) = &floor_note {
        println!("{note}");
    }
    if let Some(grid) = &report.grid {
        println!(
            "verdict-corpus: operator grid covers {}/{} cells (floor {}); traps credited {}/{} (ceiling {})",
            grid.covered_cells,
            grid.denominator,
            grid.cell_floor
                .map_or_else(|| "off".to_string(), |f| f.to_string()),
            grid.traps.credited,
            grid.traps.traps,
            grid.false_credit_ceiling
                .map_or_else(|| "off".to_string(), |f| f.to_string()),
        );
    }
    let accuracy = &report.oracle_accuracy;
    if accuracy.labeled > 0 {
        println!(
            "verdict-corpus: oracle accuracy {} ({}/{}), overclaim {} ({}/{}); underclaim {}, kind_mismatch {}, unobserved {}",
            accuracy.oracle_accuracy.rate,
            accuracy.oracle_accuracy.numerator,
            accuracy.oracle_accuracy.denominator,
            accuracy.oracle_overclaim_rate.rate,
            accuracy.oracle_overclaim_rate.numerator,
            accuracy.oracle_overclaim_rate.denominator,
            accuracy.count(oracle::OracleOutcome::Underclaim),
            accuracy.count(oracle::OracleOutcome::KindMismatch),
            accuracy.count(oracle::OracleOutcome::Unobserved),
        );
    }
    if !check {
        return Ok(());
    }
    // The oracle gate needs ripr's output, so it runs after the report is
    // written for the reader to inspect. Its failure is reported with the
    // row drift, never instead of it.
    let gate_failure = match oracle::oracle_gate(accuracy) {
        Ok(Some(note)) => {
            println!("{note}");
            None
        }
        Ok(None) => None,
        Err(failure) => Some(failure),
    };
    let gate_failure = match report.grid.as_ref().map(grid::grid_gate) {
        Some(Ok(Some(note))) => {
            println!("{note}");
            gate_failure
        }
        Some(Err(failure)) => Some(match gate_failure {
            Some(earlier) => format!("{earlier}\n{failure}"),
            None => failure,
        }),
        _ => gate_failure,
    };
    let gate_failure =
        known_false::apply_known_false_gate(dir, cases.is_some(), &report.rows, gate_failure)?;
    let gate_failure = known_false::apply_growth_gate(dir, cases.is_some(), gate_failure)?;
    let drift = expected_drift(&expected_dir, &report, cases.is_none())?;
    if drift.is_empty() {
        return gate_failure.map_or(Ok(()), Err);
    }
    let mut shown: Vec<String> = drift.iter().take(DRIFT_SHOWN).cloned().collect();
    if drift.len() > DRIFT_SHOWN {
        shown.push(format!("... and {} more", drift.len() - DRIFT_SHOWN));
    }
    let drift_failure = format!(
        "verdict-corpus: the report drifted from {}:\n- {}\nRead {}. If the change is intended, re-bless {} (`cargo xtask verdict-corpus bless{}`) and state why each moved row changed in the PR.",
        normalize_path(&expected_dir),
        shown.join("\n- "),
        normalize_path(&out.join("report.md")),
        normalize_path(&expected_dir),
        language_flag(&corpus_language(dir)?)
    );
    Err(match gate_failure {
        Some(gate_failure) => format!("{gate_failure}\n{drift_failure}"),
        None => drift_failure,
    })
}

/// The `--language` argument a command for this corpus needs; empty for
/// Rust, the default corpus.
fn language_flag(language: &str) -> String {
    if language == "rust" {
        String::new()
    } else {
        format!(" --language {language}")
    }
}

/// A corpus language name: lowercase ASCII letters, digits, `-` and `_`.
/// The name is pasted into re-bless commands, so it must need no shell
/// quoting, and it is a directory component.
fn language_name(language: &str) -> bool {
    !language.is_empty()
        && !language.starts_with('-')
        && language
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// The corpus `--language <language>` names: `fixtures/<language>-verdict-corpus`.
/// The name must be usable as a directory component and the corpus must
/// exist, so a typo fails here instead of as a missing `corpus.json`.
pub(crate) fn language_corpus_dir(language: &str) -> Result<PathBuf, String> {
    language_corpus_dir_in(Path::new(FIXTURES_DIR), language)
}

pub(crate) fn language_corpus_dir_in(fixtures: &Path, language: &str) -> Result<PathBuf, String> {
    if !language_name(language) {
        return Err(format!(
            "verdict-corpus: --language `{language}` is not a usable language name"
        ));
    }
    let dir = fixtures.join(format!("{language}{CORPUS_SUFFIX}"));
    // bless and split rewrite files under this directory, so a symlink would
    // let them write outside fixtures/; check-all refuses one the same way.
    if fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_symlink()) {
        return Err(format!(
            "verdict-corpus: --language `{language}`: {} is a symlink; a corpus is one real directory",
            normalize_path(&dir)
        ));
    }
    if !dir.join("corpus.json").is_file() {
        return Err(format!(
            "verdict-corpus: --language `{language}` names no corpus; {} has no corpus.json",
            normalize_path(&dir)
        ));
    }
    Ok(dir)
}

/// The parsed arguments of a `verdict-corpus` command other than `relabel`.
#[derive(Debug, PartialEq)]
pub(crate) struct CorpusArgs {
    pub(crate) sub: String,
    pub(crate) language: Option<String>,
    pub(crate) out: Option<PathBuf>,
    pub(crate) cases: Option<Vec<String>>,
    pub(crate) paths: Option<Vec<String>>,
    pub(crate) paths_file: Option<String>,
}

pub(crate) const KNOWN_CORPUS_LANGUAGES: [&str; 4] = ["rust", "typescript", "python", "perl"];

/// How one changed path affects the verdict-corpus selection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum AffectedPath {
    Language(String),
    All,
    Ignored,
}

/// The corpora selected by a set of changed paths.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum AffectedSelection {
    None,
    Languages(BTreeSet<String>),
    All { widened_by: String },
}

/// Normalize changed paths: forward slashes, no leading `./`, no blanks,
/// commas split, duplicates removed in first-seen order. An empty result
/// is an error naming the missing input, never a silent pass.
pub(crate) fn normalize_affected_paths(raw: &[String]) -> Result<Vec<String>, String> {
    let mut paths: Vec<String> = Vec::new();
    for item in raw {
        for part in item.split(',') {
            let mut path = part.trim().replace('\\', "/");
            while let Some(rest) = path.strip_prefix("./") {
                path = rest.to_string();
            }
            let path = path.trim_matches('/').to_string();
            if !path.is_empty() && path != "." && !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    if paths.is_empty() {
        return Err(
            "verdict-corpus check-affected: no changed paths supplied; pass --paths <p1,p2,...> or --paths-file <file|-> with at least one path"
                .to_string(),
        );
    }
    Ok(paths)
}

/// Classify one normalized changed path; first matching rule wins. Shared
/// and unknown surfaces widen to all corpora, and only the explicit
/// allowlist below is ignored, so an unrecognized path is never skipped.
pub(crate) fn classify_affected_path(path: &str) -> AffectedPath {
    let normalized = normalize_affected_paths(&[path.to_string()])
        .unwrap_or_else(|_| vec![path.replace('\\', "/")]);
    let path = normalized.first().map_or(path, String::as_str);
    let segments: Vec<&str> = path.split('/').collect();
    let basename = segments.last().copied().unwrap_or_default();
    // A corpus for a known language selects it (Perl packets/*.json
    // included); any other *-verdict-corpus widens.
    if segments.first() == Some(&"fixtures")
        && let Some(name) = segments.get(1)
        && let Some(language) = name.strip_suffix(CORPUS_SUFFIX)
    {
        return if KNOWN_CORPUS_LANGUAGES.contains(&language) {
            AffectedPath::Language(language.to_string())
        } else {
            AffectedPath::All
        };
    }
    // One language adapter selects its corpus; the language module,
    // router, adapter, id and any unknown language surface are shared.
    if let Some(rest) = path.strip_prefix("crates/ripr/src/analysis/language/") {
        let first = rest.split('/').next().unwrap_or_default();
        if !rest.contains('/') && first.ends_with(".rs") {
            if let Some(language) = first.strip_suffix(".rs")
                && KNOWN_CORPUS_LANGUAGES.contains(&language)
            {
                return AffectedPath::Language(language.to_string());
            }
            return AffectedPath::All;
        }
        if KNOWN_CORPUS_LANGUAGES.contains(&first) {
            return AffectedPath::Language(first.to_string());
        }
        return AffectedPath::All;
    }
    // The scorer, fixture builders and process runner serve every corpus.
    // A Rust file in those xtask modules can change a non-Rust fixture run.
    if basename.ends_with(".rs")
        && (path.starts_with("xtask/src/reports/verdict_corpus")
            || path.starts_with("xtask/src/reports/fixtures/")
            || path.starts_with("xtask/src/run/")
            || matches!(
                path,
                "xtask/src/reports/fixtures.rs"
                    | "xtask/src/run.rs"
                    | "xtask/src/main.rs"
                    | "xtask/src/command.rs"
                    | "xtask/src/dispatch.rs"
            ))
    {
        return AffectedPath::All;
    }
    // Shared surfaces widen to every corpus. The analyzer crate itself is
    // shared outside its language subtrees (handled above): a crate-root or
    // cross-language helper such as bounded_input feeds every corpus.
    if path.starts_with("crates/ripr/src/")
        || path.starts_with("crates/ripr-contract/")
        || [
            "crates/ripr/src/domain",
            "crates/ripr/src/analysis",
            "crates/ripr/src/output",
            "crates/ripr/src/app",
            "crates/ripr/src/cli",
            "crates/ripr/src/config",
        ]
        .iter()
        .any(|prefix| {
            path == *prefix
                || path.starts_with(&format!("{prefix}/"))
                || path == format!("{prefix}.rs")
        })
        || matches!(basename, "Cargo.toml" | "Cargo.lock" | "build.rs")
        || basename.starts_with("rust-toolchain")
        || segments.contains(&".cargo")
        || path.starts_with("docs/specs/")
        || path.starts_with(".github/")
        || path.starts_with("schemas/")
    {
        return AffectedPath::All;
    }
    // The explicit ignored allowlist, anchored at the repository root so a
    // nested examples/badges/metrics segment in a source tree still selects
    // its language below; everything else defaults to All.
    if path.starts_with("docs/")
        || path.starts_with("editors/")
        || path.starts_with("plugins/")
        || path.starts_with("fixtures/")
        || path.starts_with("examples/")
        || path.starts_with("badges/")
        || path.starts_with("metrics/")
        || basename.starts_with("README")
        || basename.starts_with("CHANGELOG")
    {
        return AffectedPath::Ignored;
    }
    // Source extensions, case-sensitive exactly as production route().
    let extension = basename.rsplit_once('.').map(|(_, ext)| ext);
    match extension {
        Some("rs") => AffectedPath::Language("rust".to_string()),
        Some("py") => AffectedPath::Language("python".to_string()),
        Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs") => {
            AffectedPath::Language("typescript".to_string())
        }
        Some("pm" | "pl" | "t" | "psgi") => AffectedPath::Language("perl".to_string()),
        _ => AffectedPath::All,
    }
}

/// Aggregate changed paths into one selection; the first widening path
/// is named so the run says why every corpus was selected.
pub(crate) fn select_affected(paths: &[String]) -> AffectedSelection {
    let mut languages = BTreeSet::new();
    for path in paths {
        match classify_affected_path(path) {
            AffectedPath::Language(language) => {
                languages.insert(language);
            }
            AffectedPath::All => {
                return AffectedSelection::All {
                    widened_by: path.clone(),
                };
            }
            AffectedPath::Ignored => {}
        }
    }
    if languages.is_empty() {
        AffectedSelection::None
    } else {
        AffectedSelection::Languages(languages)
    }
}

/// Header and footer lines for a check-affected run, around the existing
/// per-corpus `checking` lines from `check_each`. Unselected discovered
/// languages are named as not run, never as passed.
pub(crate) fn affected_lines(
    selection: &AffectedSelection,
    discovered: &[String],
    checked: usize,
) -> Vec<String> {
    let header = match selection {
        AffectedSelection::Languages(languages) => format!(
            "verdict-corpus: check-affected selected: {}",
            languages
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        AffectedSelection::All { widened_by } => {
            format!("verdict-corpus: check-affected selected: all (widened: {widened_by})")
        }
        AffectedSelection::None => "verdict-corpus: check-affected selected: none".to_string(),
    };
    let mut lines = vec![header, format!("verdict-corpus: checked {checked} corpora")];
    let selected: BTreeSet<&str> = match selection {
        AffectedSelection::Languages(languages) => languages.iter().map(String::as_str).collect(),
        AffectedSelection::All { .. } => discovered.iter().map(String::as_str).collect(),
        AffectedSelection::None => BTreeSet::new(),
    };
    let not_run: Vec<&str> = discovered
        .iter()
        .map(String::as_str)
        .filter(|language| !selected.contains(language))
        .collect();
    if !not_run.is_empty() {
        lines.push(format!(
            "verdict-corpus: {} not run (not a pass)",
            not_run.join(", ")
        ));
    }
    lines
}

fn read_affected_paths(parsed: &CorpusArgs) -> Result<Vec<String>, String> {
    let raw: Vec<String> = if let Some(paths) = &parsed.paths {
        paths.clone()
    } else if let Some(file) = &parsed.paths_file {
        let content = if file == "-" {
            use std::io::Read as _;
            let mut content = String::new();
            std::io::stdin()
                .read_to_string(&mut content)
                .map_err(|err| format!("verdict-corpus check-affected: read stdin: {err}"))?;
            content
        } else {
            fs::read_to_string(file).map_err(|err| {
                format!("verdict-corpus check-affected: read --paths-file {file}: {err}")
            })?
        };
        content.lines().map(str::to_string).collect()
    } else {
        return Err(
            "verdict-corpus check-affected: pass exactly one of --paths <p1,p2,...> or --paths-file <file|->"
                .to_string(),
        );
    };
    normalize_affected_paths(&raw)
}

/// Run only the corpora affected by `paths`. Discovered corpora are the
/// denominator: an unknown or malformed discovered corpus widens the run
/// (and its error then fails through `check_each`), while a failure to
/// discover corpora at all propagates.
fn check_affected(paths: &[String]) -> Result<(), String> {
    let discovered = corpus_dirs(Path::new(FIXTURES_DIR))?;
    let mut discovered_languages: Vec<String> = Vec::new();
    let mut widened_by: Option<String> = None;
    for entry in &discovered {
        match entry {
            Ok(dir) => match corpus_language(dir) {
                Ok(language) if KNOWN_CORPUS_LANGUAGES.contains(&language.as_str()) => {
                    if !discovered_languages.contains(&language) {
                        discovered_languages.push(language);
                    }
                }
                _ => {
                    widened_by.get_or_insert_with(|| normalize_path(dir));
                }
            },
            Err(_) => {
                widened_by.get_or_insert_with(|| "fixtures".to_string());
            }
        }
    }
    discovered_languages.sort();
    let selection = match (select_affected(paths), widened_by) {
        (AffectedSelection::All { widened_by }, _) => AffectedSelection::All { widened_by },
        (_, Some(widened_by)) => AffectedSelection::All { widened_by },
        (selection, None) => selection,
    };
    let selected: Vec<Result<PathBuf, String>> = match &selection {
        AffectedSelection::All { .. } => discovered,
        AffectedSelection::None => Vec::new(),
        AffectedSelection::Languages(languages) => discovered
            .into_iter()
            .filter(|entry| {
                entry.as_ref().is_ok_and(|dir| {
                    corpus_language(dir).is_ok_and(|language| languages.contains(&language))
                })
            })
            .collect(),
    };
    let lines = affected_lines(&selection, &discovered_languages, 0);
    println!("{}", lines[0]);
    let checked = check_each(selected, |dir| score_corpus(dir, true, None, None));
    // The selection footer (checked count, not-run disclosure) must print
    // even when a selected corpus fails; the error then still propagates.
    match &checked {
        Ok(count) => {
            for line in &affected_lines(&selection, &discovered_languages, *count)[1..] {
                println!("{line}");
            }
        }
        Err(_) => {
            if let Some(not_run) = lines.iter().find(|line| line.contains("not run")) {
                println!("{not_run}");
            }
        }
    }
    checked.map(|_| ())
}

/// Parse `verdict-corpus` arguments without touching the filesystem. The
/// subcommand may come before or after the options; with none, it is `check`.
pub(crate) fn parse_corpus_args(args: &[String]) -> Result<CorpusArgs, String> {
    let mut iter = args.iter();
    let mut sub: Option<String> = None;
    let mut parsed = CorpusArgs {
        sub: String::new(),
        language: None,
        out: None,
        cases: None,
        paths: None,
        paths_file: None,
    };
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--language" => {
                let language = iter
                    .next()
                    .ok_or("--language needs a corpus language, such as typescript")?;
                if parsed.language.is_some() {
                    return Err(
                        "verdict-corpus: --language is given twice; name one corpus".to_string()
                    );
                }
                parsed.language = Some(language.clone());
            }
            "--out" => {
                parsed.out = Some(PathBuf::from(iter.next().ok_or("--out needs a directory")?));
            }
            "--cases" => {
                let list = iter
                    .next()
                    .ok_or("--cases needs comma-separated case ids")?;
                parsed.cases = Some(
                    list.split(',')
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                        .map(str::to_string)
                        .collect(),
                );
            }
            "--paths" => {
                let list = iter
                    .next()
                    .ok_or("--paths needs comma-separated changed paths")?;
                if parsed.paths.is_some() {
                    return Err("verdict-corpus: --paths is given twice; pass one --paths list or one --paths-file".to_string());
                }
                parsed.paths = Some(
                    list.split(',')
                        .map(str::trim)
                        .filter(|path| !path.is_empty())
                        .map(str::to_string)
                        .collect(),
                );
            }
            "--paths-file" => {
                let file = iter.next().ok_or("--paths-file needs a file path or -")?;
                if parsed.paths_file.is_some() {
                    return Err(
                        "verdict-corpus: --paths-file is given twice; pass one --paths list or one --paths-file"
                            .to_string(),
                    );
                }
                parsed.paths_file = Some(file.clone());
            }
            other if !other.starts_with("--") && sub.is_none() => sub = Some(other.to_string()),
            other => return Err(format!("verdict-corpus: unknown argument `{other}`")),
        }
    }
    parsed.sub = sub.unwrap_or_else(|| "check".to_string());
    let sub = parsed.sub.as_str();
    if sub == "check-all" && parsed.language.is_some() {
        return Err("verdict-corpus check-all checks every corpus; drop --language".to_string());
    }
    if sub == "check-affected" {
        if parsed.language.is_some() {
            return Err(
                "verdict-corpus check-affected takes only --paths or --paths-file; drop --language"
                    .to_string(),
            );
        }
        if parsed.out.is_some() {
            return Err(
                "verdict-corpus check-affected takes only --paths or --paths-file; drop --out"
                    .to_string(),
            );
        }
        if parsed.cases.is_some() {
            return Err(
                "verdict-corpus check-affected takes only --paths or --paths-file; drop --cases"
                    .to_string(),
            );
        }
        if parsed.paths.is_some() == parsed.paths_file.is_some() {
            return Err(
                "verdict-corpus check-affected: pass exactly one of --paths <p1,p2,...> or --paths-file <file|->"
                    .to_string(),
            );
        }
        return Ok(parsed);
    }
    if parsed.paths.is_some() || parsed.paths_file.is_some() {
        return Err(
            "verdict-corpus: --paths and --paths-file apply only to check-affected".to_string(),
        );
    }
    let takes_options = matches!(sub, "report" | "check");
    if !takes_options && (parsed.out.is_some() || parsed.cases.is_some()) {
        return Err(format!(
            "verdict-corpus {sub} takes only --language; `--out` and `--cases` apply to report and check"
        ));
    }
    Ok(parsed)
}

pub(crate) fn verdict_corpus(args: &[String]) -> Result<(), String> {
    if let Some((sub, rest)) = args.split_first()
        && sub == "inventory"
    {
        return super::semantic_inventory::run(rest);
    }
    if args.first().map(String::as_str) == Some("relabel") {
        return super::verdict_corpus_relabel::relabel(&args[1..]);
    }
    let parsed = parse_corpus_args(args)?;
    // check-affected selects its corpora from changed paths, so it must
    // dispatch before the default (Rust) corpus directory is resolved.
    if parsed.sub == "check-affected" {
        let paths = read_affected_paths(&parsed)?;
        return check_affected(&paths);
    }
    let CorpusArgs {
        sub,
        language,
        out,
        cases,
        ..
    } = parsed;
    let sub = sub.as_str();
    let dir_buf = match &language {
        Some(language) => language_corpus_dir(language)?,
        // The default corpus resolves through the same checks as a named
        // one, so a symlinked rust-verdict-corpus is refused here too
        // (#6686 review), not only an explicitly named corpus.
        None => language_corpus_dir("rust")?,
    };
    let dir = dir_buf.as_path();
    let expected_dir = dir.join("expected");
    match sub {
        "validate" => {
            // Option shape is the parser's contract (`parse_corpus_args`
            // already refuses `--out`/`--cases` here); only the coverage
            // declaration branches.
            let (corpus, coverage) = validated_corpus_declared(dir)?;
            match coverage {
                Some(coverage) => {
                    // The floor gate needs no ripr runs, so the cheap CI step
                    // that calls `validate` enforces it too.
                    let floor_note = coverage::floor_gate(&coverage)?;
                    println!(
                        "verdict-corpus: {} cases across {} subjects are valid; spec examples covered {}/{} (locked {})",
                        corpus.cases.len(),
                        corpus.subjects.len(),
                        coverage.coverage.numerator,
                        coverage.coverage.denominator,
                        coverage.locked_examples
                    );
                    if let Some(note) = floor_note {
                        println!("{note}");
                    }
                }
                None => {
                    println!(
                        "verdict-corpus: {} cases across {} subjects are valid",
                        corpus.cases.len(),
                        corpus.subjects.len()
                    );
                }
            }
            Ok(())
        }
        "split" => split(dir),
        "bless" => {
            let (corpus, _coverage) = validated_corpus_declared(dir)?;
            let report = run_corpus(dir, &corpus, &work_root(dir)?)?;
            bless(&expected_dir, &report)?;
            println!(
                "verdict-corpus: blessed {} rows into {}; state why each moved row changed in the PR",
                report.rows.len(),
                normalize_path(&expected_dir)
            );
            Ok(())
        }
        "report" | "check" => score_corpus(dir, sub == "check", cases.as_deref(), out),
        "check-all" => {
            // Every language's corpus scores its rows, found by name so a
            // new corpus is checked without a workflow change. Each committed
            // corpus must carry its spec-example ledger; `score_corpus` fails
            // before running cases when the ledger is missing.
            let checked = check_each(corpus_dirs(Path::new(FIXTURES_DIR))?, |dir| {
                score_corpus(dir, true, None, None)
            })?;
            println!("verdict-corpus: {checked} corpora checked");
            Ok(())
        }
        other => Err(format!(
            "verdict-corpus: unknown subcommand `{other}` (expected validate, check, check-all, check-affected, report, bless, split, or relabel)"
        )),
    }
}

#[path = "verdict_corpus_coverage.rs"]
pub(crate) mod coverage;

#[path = "verdict_corpus_grid.rs"]
pub(crate) mod grid;

#[path = "verdict_corpus_oracle.rs"]
pub(crate) mod oracle;

#[path = "verdict_corpus_known_false.rs"]
pub(crate) mod known_false;

#[cfg(test)]
#[path = "verdict_corpus_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "verdict_corpus_stage_axes_tests.rs"]
mod stage_axes_tests;
