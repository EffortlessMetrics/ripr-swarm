//! Case populations for committed verdict rates. These are record comparisons,
//! not fresh analyzer or runtime mutation measurements.

use super::super::verdict_corpus::oracle;
use super::super::verdict_corpus::{self, CaseRow, PacketProvenance, SubjectOrigin};
use super::{MetricDef, allowed_worsening, round};
use num_bigint::BigUint;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::{fs, path::Path};

pub(super) const SCHEMA: &str = "ripr-verdict-case-population-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PopulationSlice {
    All,
    Packet(PacketProvenance),
    Origin(SubjectOrigin),
}

impl PopulationSlice {
    fn includes(self, row: &CaseRow) -> bool {
        match self {
            Self::All => true,
            Self::Packet(provenance) => row.packet_provenance == Some(provenance),
            Self::Origin(origin) => row.origin == origin,
        }
    }

    fn is_all(self) -> bool {
        self == Self::All
    }
}

/// Accept only projections whose denominator semantics the corpus owner
/// exposes. Unknown paths must not become excluded (zero) contributions.
fn projection(rate: &str) -> Result<(PopulationSlice, &str), String> {
    let unsupported = || format!("unsupported case rate `{rate}`");
    if let Some(leaf) = rate.strip_prefix("oracle_accuracy.") {
        return match leaf {
            "oracle_accuracy" | "oracle_overclaim_rate" => Ok((PopulationSlice::All, leaf)),
            _ => Err(unsupported()),
        };
    }
    let (slice, leaf) = if let Some(path) = rate.strip_prefix("by_packet_provenance.") {
        let (cohort, leaf) = path.split_once('.').ok_or_else(unsupported)?;
        let provenance = match cohort {
            "producer" => PacketProvenance::Producer,
            "edited_producer" => PacketProvenance::EditedProducer,
            _ => return Err(unsupported()),
        };
        (PopulationSlice::Packet(provenance), leaf)
    } else if let Some(path) = rate.strip_prefix("by_origin.") {
        let (cohort, leaf) = path.split_once('.').ok_or_else(unsupported)?;
        let origin = match cohort {
            "upstream" => SubjectOrigin::Upstream,
            "authored" => SubjectOrigin::Authored,
            _ => return Err(unsupported()),
        };
        (PopulationSlice::Origin(origin), leaf)
    } else {
        (PopulationSlice::All, rate)
    };
    match leaf {
        "abstention_rate"
        | "avoidable_abstention_rate"
        | "missed_credit_rate"
        | "ideal_rate"
        | "false_verdict_rate"
        | "false_actionable_rate"
        | "false_exposed_rate"
        | "false_silent_rate" => Ok((slice, leaf)),
        "contradiction_rate" if slice.is_all() => Ok((slice, leaf)),
        _ => Err(unsupported()),
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Population {
    pub(super) schema_version: String,
    pub(super) rate: String,
    pub(super) cases: Vec<Contribution>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Contribution {
    pub(super) case_id: String,
    pub(super) definition_sha256: String,
    pub(super) numerator: u64,
    pub(super) denominator: u64,
    /// Case dimensions used only to report fixed-cohort and added-case slices.
    /// They are additive evidence: older baselines predate them, and comparison
    /// never fabricates a slice when they are absent. `None` means the evidence
    /// is missing; an explicit empty classification or stop-reason vector is an
    /// observed empty tuple.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) truth: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) abstention_expected: Option<bool>,
    /// The sorted exposure-classification tuple.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) classification_cluster: Option<Vec<String>>,
    /// The sorted RIPR-SPEC-0411 stop-reason tuple on the anchored findings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) stop_reasons: Option<Vec<String>>,
}

fn cluster_key(values: &[String], empty: &str) -> String {
    if values.is_empty() {
        empty.to_string()
    } else {
        values.join("+")
    }
}

impl Contribution {
    pub(super) fn has_dimensions(&self) -> bool {
        self.origin.is_some()
            && self.truth.is_some()
            && self.outcome.is_some()
            && self.abstention_expected.is_some()
            && self.classification_cluster.is_some()
            && self.stop_reasons.is_some()
    }

    fn has_any_dimension(&self) -> bool {
        self.origin.is_some()
            || self.truth.is_some()
            || self.outcome.is_some()
            || self.abstention_expected.is_some()
            || self.classification_cluster.is_some()
            || self.stop_reasons.is_some()
    }

    fn classification_cluster_key(&self) -> Option<String> {
        self.classification_cluster
            .as_deref()
            .map(|values| cluster_key(values, "no_classifications"))
    }

    fn stop_reason_cluster_key(&self) -> Option<String> {
        self.stop_reasons
            .as_deref()
            .map(|values| cluster_key(values, "no_stop_reasons"))
    }
}

impl Population {
    pub(super) fn totals(&self) -> Result<(u64, u64), String> {
        if self.schema_version != SCHEMA || self.cases.is_empty() {
            return Err("missing or unsupported case population evidence".to_string());
        }
        let (slice, leaf) = projection(&self.rate)?;
        let mut ids = BTreeSet::new();
        let (mut numerator, mut denominator) = (0_u64, 0_u64);
        for case in &self.cases {
            let denominator_valid = match leaf {
                "abstention_rate"
                | "avoidable_abstention_rate"
                | "ideal_rate"
                | "false_verdict_rate" => {
                    case.denominator == 1 || (!slice.is_all() && case.denominator == 0)
                }
                "missed_credit_rate"
                | "false_actionable_rate"
                | "false_exposed_rate"
                | "false_silent_rate"
                | "oracle_accuracy"
                | "oracle_overclaim_rate" => case.denominator <= 1,
                "contradiction_rate" => true,
                _ => return Err(format!("unsupported case rate `{}`", self.rate)),
            };
            if case.case_id.trim().is_empty() || !ids.insert(&case.case_id) {
                return Err(format!("missing or duplicate case id `{}`", case.case_id));
            }
            if case.definition_sha256.len() != 64
                || !case
                    .definition_sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit())
                || case.numerator > case.denominator
                || !denominator_valid
            {
                return Err(format!(
                    "invalid definition or contribution for `{}`",
                    case.case_id
                ));
            }
            if case.has_any_dimension() && !case.has_dimensions() {
                return Err(format!(
                    "incomplete slice dimensions for `{}`",
                    case.case_id
                ));
            }
            if case.has_dimensions() {
                let valid_token = |token: &str| {
                    !token.is_empty()
                        && token.bytes().all(|byte| {
                            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'
                        })
                };
                let valid_cluster = |values: &[String]| {
                    values.iter().all(|value| valid_token(value))
                        && values.windows(2).all(|pair| pair[0] < pair[1])
                };
                let valid_wire_values = |values: &[String], is_stop_reason: bool| {
                    values.iter().all(|value| {
                        if is_stop_reason {
                            serde_json::from_value::<ripr::domain::StopReason>(json!(value)).is_ok()
                        } else {
                            serde_json::from_value::<ripr::domain::ExposureClass>(json!(value))
                                .is_ok()
                        }
                    })
                };
                let valid = serde_json::from_value::<SubjectOrigin>(json!(
                    case.origin.as_deref().unwrap_or_default()
                ))
                .is_ok()
                    && serde_json::from_value::<verdict_corpus::TruthState>(json!(
                        case.truth.as_deref().unwrap_or_default()
                    ))
                    .is_ok()
                    && serde_json::from_value::<verdict_corpus::Outcome>(json!(
                        case.outcome.as_deref().unwrap_or_default()
                    ))
                    .is_ok()
                    && valid_cluster(case.classification_cluster.as_deref().unwrap_or_default())
                    && valid_cluster(case.stop_reasons.as_deref().unwrap_or_default())
                    && valid_wire_values(
                        case.classification_cluster.as_deref().unwrap_or_default(),
                        false,
                    )
                    && valid_wire_values(case.stop_reasons.as_deref().unwrap_or_default(), true);
                if !valid {
                    return Err(format!("invalid slice dimension for `{}`", case.case_id));
                }
            }
            numerator = numerator
                .checked_add(case.numerator)
                .ok_or("numerator overflow")?;
            denominator = denominator
                .checked_add(case.denominator)
                .ok_or("denominator overflow")?;
        }
        Ok((numerator, denominator))
    }

    pub(super) fn value(&self) -> Option<f64> {
        let (n, d) = self.totals().ok()?;
        (d > 0).then(|| n as f64 / d as f64)
    }
}

/// Loaded once per corpus during a scoreboard run. Definition validation and
/// byte hashing are shared by all rates over that corpus.
pub(super) struct Records {
    rows: Vec<(CaseRow, String, String)>,
    report: Value,
}

/// Validate the stored oracle observation through its owner. The row does not
/// retain finding file/line identities or JSON truncation counts, so this is
/// record consistency, not a replay of the original analyzer findings.
fn oracle_definition_hash(
    case: &verdict_corpus::Case,
    row: &CaseRow,
    verdict_hash: &str,
) -> Result<String, String> {
    match (&case.expected_oracle, &row.oracle) {
        (None, None) => {}
        (Some(expected), Some(recorded)) => {
            if serde_json::to_value(expected).map_err(|err| err.to_string())?
                != serde_json::to_value(&recorded.expected).map_err(|err| err.to_string())?
            {
                return Err(format!(
                    "oracle row {} disagrees with its case label",
                    row.case_id
                ));
            }
            let observations: Vec<_> = recorded.observed_all.iter().map(|seen| {
                json!({"name":seen.test, "oracle_kind":seen.kind, "oracle_strength":seen.strength})
            }).collect();
            let findings = json!({"related_tests":observations});
            let verified = oracle::oracle_row(&row.case_id, expected, &[&findings])?;
            if serde_json::to_value(&verified).map_err(|err| err.to_string())?
                != serde_json::to_value(recorded).map_err(|err| err.to_string())?
            {
                return Err(format!(
                    "oracle row {} disagrees with its stored observations",
                    row.case_id
                ));
            }
        }
        _ => {
            return Err(format!(
                "oracle row {} has missing or unexpected label evidence",
                row.case_id
            ));
        }
    }
    // Oracle labels change oracle eligibility/scoring, not the verdict's
    // scoring definition. Spec citations are annotations, not oracle inputs.
    let definition = json!({
        "verdict_definition":verdict_hash,
        "oracle":case.expected_oracle.as_ref().map(|expected| json!({
            "kind":expected.kind, "strength":expected.strength, "test":expected.test,
        })),
    });
    Ok(verdict_corpus::sha256_hex(
        definition.to_string().as_bytes(),
    ))
}

impl Records {
    pub(super) fn load(dir: &Path) -> Result<Self, String> {
        let corpus = verdict_corpus::load_corpus(dir)?;
        let violations = verdict_corpus::validate(&corpus, dir);
        if !violations.is_empty() {
            return Err(format!(
                "invalid verdict corpus {}: {}",
                dir.display(),
                violations.join("; ")
            ));
        }
        let report = verdict_corpus::expected_report(dir)?;
        // `expected_report` re-derives each row's abstention-expected flag from
        // its case and the specs (RIPR-SPEC-0219), so the avoidable population
        // below reads a checked flag.
        let report_json = serde_json::to_value(&report).map_err(|err| err.to_string())?;
        let mut subjects = BTreeMap::new();
        for subject in &corpus.subjects {
            let mut files = Vec::new();
            for file in &subject.retained_files {
                // Successful authoritative validation above already hashed the
                // actual bytes and proved equality with this same corpus pin.
                files.push(json!({"path": file.path, "sha256": file.sha256}));
            }
            files.sort_by_key(|file| file["path"].as_str().unwrap_or_default().to_string());
            subjects.insert(
                subject.subject_id.as_str(),
                json!({
                    "origin": subject.origin.as_str(), "upstream": subject.upstream,
                    "commit": subject.commit, "files": files,
                }),
            );
        }
        let cases: BTreeMap<_, _> = corpus
            .cases
            .iter()
            .map(|case| (case.case_id.as_str(), case))
            .collect();
        let mut rows = Vec::new();
        for row in report.rows {
            let case = cases
                .get(row.case_id.as_str())
                .ok_or_else(|| format!("row {} has no case", row.case_id))?;
            let identity = subjects
                .get(case.subject_id.as_str())
                .ok_or_else(|| format!("case {} has no subject", case.case_id))?;
            // expected_report has already checked verdict metadata against
            // these definitions for every consumer, including public proof.
            let diff_path = dir.join(&case.diff);
            let diff = fs::read(&diff_path)
                .map_err(|err| format!("read {}: {err}", diff_path.display()))?;
            let mut acceptable: Vec<_> = case
                .expected
                .acceptable_verdicts
                .iter()
                .map(|v| json!(v))
                .collect();
            acceptable.sort_by_key(Value::to_string);
            // Replay scaffolding and labeling annotations are provenance, not
            // scoring semantics. In particular legacy mutants lack mutated_line.
            let mut mutants: Vec<_> = case
                .truth
                .mutants
                .iter()
                .map(|m| json!({"replacement": m.replacement, "outcome": m.outcome}))
                .collect();
            mutants.sort_by_key(Value::to_string);
            let mut definition = json!({
                "schema": corpus.schema_version, "projection": corpus.verdict_projection,
                "case_id": case.case_id, "subject_id": case.subject_id,
                "anchor": case.anchor, "edit_kind": case.edit_kind,
                "truth": case.truth.state, "ideal": case.expected.ideal_verdict,
                "acceptable": acceptable, "mutants": mutants,
                "diff_sha256": verdict_corpus::sha256_hex(&diff), "subject": identity,
            });
            if let Some(facts) = &case.perl_facts {
                // Authoritative validation verified these actual packet bytes
                // against the same pin. Add no null keys to non-Perl identities,
                // preserving the recorded Rust baseline's definition hashes.
                definition["perl_facts"] = json!({
                    "sha256": facts.sha256, "provenance": facts.provenance,
                    "producer": corpus.fact_producer,
                });
            }
            let hash = verdict_corpus::sha256_hex(definition.to_string().as_bytes());
            let oracle_hash = oracle_definition_hash(case, &row, &hash)?;
            rows.push((row, hash, oracle_hash));
        }
        Ok(Self {
            rows,
            report: report_json,
        })
    }

    pub(super) fn population(&self, rate: &str) -> Result<Population, String> {
        let (slice, leaf) = projection(rate)?;
        let oracle_rate = rate.starts_with("oracle_accuracy.");
        let ratio = rate
            .split('.')
            .fold(&self.report, |value, part| &value[part]);
        let expected_n = ratio["numerator"]
            .as_u64()
            .ok_or_else(|| format!("missing corpus rate `{rate}`"))?;
        let expected_d = ratio["denominator"]
            .as_u64()
            .ok_or_else(|| format!("missing corpus rate `{rate}`"))?;
        let mut cases = Vec::new();
        for (row, hash, oracle_hash) in &self.rows {
            // The corpus owner supplies denominators, including zero-eligible
            // contributions and per-finding contradiction counts.
            let selected = slice.includes(row);
            let single = verdict_corpus::summarize(
                String::new(),
                Vec::new(),
                if selected {
                    vec![row.clone()]
                } else {
                    Vec::new()
                },
            );
            let single = if oracle_rate {
                // The parent report omits oracle_accuracy on an unlabeled
                // subset; the owner's direct summary still supplies 0/0.
                serde_json::to_value(single.oracle_accuracy)
            } else {
                serde_json::to_value(single)
            }
            .map_err(|err| err.to_string())?;
            let n = single[leaf]["numerator"]
                .as_u64()
                .ok_or_else(|| format!("unsupported case rate `{rate}`"))?;
            let d = single[leaf]["denominator"]
                .as_u64()
                .ok_or_else(|| format!("unsupported case rate `{rate}`"))?;
            // The avoidable rate also depends on the derived flag, so its case
            // identity binds it: a case whose spec citation comes to require
            // an abstention is a changed definition, not an analyzer
            // improvement.
            let avoidable_hash;
            let definition_hash = if oracle_rate {
                oracle_hash
            } else if leaf == "avoidable_abstention_rate" && row.abstention_expected {
                avoidable_hash = verdict_corpus::sha256_hex(
                    json!({"definition": hash, "abstention_expected": true})
                        .to_string()
                        .as_bytes(),
                );
                &avoidable_hash
            } else {
                hash
            };
            cases.push(Contribution {
                case_id: row.case_id.clone(),
                definition_sha256: definition_hash.clone(),
                numerator: n,
                denominator: d,
                origin: Some(row.origin.as_str().to_string()),
                truth: Some(row.truth.as_str().to_string()),
                outcome: Some(row.outcome.as_str().to_string()),
                abstention_expected: Some(row.abstention_expected),
                classification_cluster: Some(row.observed_classifications.clone()),
                stop_reasons: Some(row.stop_reasons.clone()),
            });
        }
        let population = Population {
            schema_version: SCHEMA.to_string(),
            rate: rate.to_string(),
            cases,
        };
        let (n, d) = population.totals()?;
        if (n, d) != (expected_n, expected_d) {
            return Err(format!(
                "{rate} case contributions disagree with the corpus summary"
            ));
        }
        Ok(population)
    }
}

pub(super) fn is_case_rate(def: &MetricDef) -> bool {
    def.source
        .strip_prefix("verdict-corpus:")
        .is_some_and(|reference| {
            !reference
                .split_once('#')
                .is_some_and(|(_, rate)| rate.starts_with("spec_example_coverage."))
        })
}

fn read(row: &Value, rate: &str) -> Result<Population, String> {
    let samples = row["samples"]
        .as_array()
        .ok_or("missing case population sample")?;
    if samples.len() != 1 || !samples[0]["repo"].is_null() {
        return Err("missing or duplicate case population samples".to_string());
    }
    let population: Population = serde_json::from_value(samples[0]["population"].clone())
        .map_err(|err| format!("missing or invalid case population evidence: {err}; identity must come from the recorded baseline, not a refreshed rate"))?;
    population.totals()?;
    if population.rate != rate {
        return Err(format!(
            "population rate `{}` differs from `{rate}`",
            population.rate
        ));
    }
    let value = population
        .value()
        .ok_or("no eligible cases in the whole population")?;
    if samples[0]["value"].as_f64() != Some(round(value))
        || row["value"].as_f64() != Some(round(value))
    {
        return Err("case contributions disagree with the recorded value".to_string());
    }
    Ok(population)
}

pub(super) fn failure(reason: impl Into<String>) -> Value {
    json!({"comparable": false, "comparison_failed": true, "reason": reason.into()})
}

fn contribution_totals(cases: &[&Contribution]) -> Value {
    let n: u64 = cases.iter().map(|case| case.numerator).sum();
    let d: u64 = cases.iter().map(|case| case.denominator).sum();
    json!({"numerator": n, "denominator": d, "value": (d > 0).then(|| round(n as f64 / d as f64))})
}

fn slice_totals(cases: &[&Contribution]) -> Value {
    let mut totals = contribution_totals(cases);
    totals["cases_total"] = json!(cases.len());
    totals
}

fn dimension_key(case: &Contribution, dimension: &str) -> Option<String> {
    if !case.has_dimensions() {
        return None;
    }
    let origin = case.origin.as_deref()?;
    match dimension {
        "origin" => Some(origin.to_string()),
        "classification_cluster" => case.classification_cluster_key(),
        "stop_reason_cluster" => case.stop_reason_cluster_key(),
        "origin_stop_reason_cluster" => case
            .stop_reason_cluster_key()
            .map(|cluster| format!("{origin}:{cluster}")),
        _ => None,
    }
}

/// Fixed-cohort slice rates. A common case stays anchored to the slice its
/// baseline evidence assigned it, so movement out of a stop-reason cluster
/// improves that cohort instead of shrinking its denominator. Added cases use
/// their current slice and removed cases their baseline slice; neither enters
/// the fixed-cohort comparison.
fn slice_segments(
    common_pairs: &[(&Contribution, &Contribution)],
    additions: &[&Contribution],
    removals: &[&Contribution],
) -> Value {
    let mut dimensions = json!({});
    for dimension in [
        "origin",
        "classification_cluster",
        "stop_reason_cluster",
        "origin_stop_reason_cluster",
    ] {
        let mut cohort_keys = BTreeMap::new();
        for (index, (baseline, _)) in common_pairs.iter().enumerate() {
            if let Some(key) = dimension_key(baseline, dimension) {
                cohort_keys.entry(key).or_insert_with(Vec::new).push(index);
            }
        }
        let mut added_groups: BTreeMap<String, Vec<&Contribution>> = BTreeMap::new();
        let mut removed_groups: BTreeMap<String, Vec<&Contribution>> = BTreeMap::new();
        for (cases, groups) in [
            (additions, &mut added_groups),
            (removals, &mut removed_groups),
        ] {
            for case in cases.iter().copied() {
                if let Some(key) = dimension_key(case, dimension) {
                    groups.entry(key).or_default().push(case);
                }
            }
        }
        let keys: BTreeSet<String> = cohort_keys
            .keys()
            .chain(added_groups.keys())
            .chain(removed_groups.keys())
            .cloned()
            .collect();
        let mut segments = json!({});
        for key in keys {
            let empty_indexes = Vec::new();
            let indexes = cohort_keys.get(&key).unwrap_or(&empty_indexes);
            let baseline: Vec<&Contribution> =
                indexes.iter().map(|index| common_pairs[*index].0).collect();
            let current: Vec<&Contribution> =
                indexes.iter().map(|index| common_pairs[*index].1).collect();
            let empty = Vec::new();
            let added = added_groups.get(&key).unwrap_or(&empty);
            let removed = removed_groups.get(&key).unwrap_or(&empty);
            let empty_slice = |cases: &Vec<&Contribution>| {
                cases
                    .iter()
                    .all(|case| case.numerator == 0 && case.denominator == 0)
            };
            if [&baseline, &current, added, removed]
                .into_iter()
                .all(empty_slice)
            {
                continue;
            }
            segments[key] = json!({
                "common": {
                    "baseline": slice_totals(&baseline),
                    "current": slice_totals(&current),
                },
                "added": slice_totals(added),
                "removed": slice_totals(removed),
            });
        }
        dimensions[dimension] = segments;
    }
    dimensions
}

pub(super) fn compare(def: &MetricDef, row: &Value, base_row: &Value) -> Value {
    let rate = def
        .source
        .split_once('#')
        .map(|(_, rate)| rate)
        .unwrap_or_default();
    let before = match read(base_row, rate) {
        Ok(population) => population,
        Err(err) => return failure(format!("baseline: {err}")),
    };
    let now = match read(row, rate) {
        Ok(population) => population,
        Err(err) => return failure(format!("current: {err}")),
    };
    let before: BTreeMap<_, _> = before
        .cases
        .iter()
        .map(|case| (case.case_id.as_str(), case))
        .collect();
    let now: BTreeMap<_, _> = now
        .cases
        .iter()
        .map(|case| (case.case_id.as_str(), case))
        .collect();
    let mut common_pairs = Vec::new();
    let mut changed = Vec::new();
    for (id, case) in &before {
        if let Some(current) = now.get(id) {
            if case
                .definition_sha256
                .eq_ignore_ascii_case(&current.definition_sha256)
            {
                if rate != "contradiction_rate" && case.denominator != current.denominator {
                    return failure(format!(
                        "eligible denominator changed for unchanged case `{id}`"
                    ));
                }
                common_pairs.push((*case, *current));
            } else {
                changed.push(*id);
            }
        }
    }
    let common_before: Vec<&Contribution> = common_pairs.iter().map(|(case, _)| *case).collect();
    let common_now: Vec<&Contribution> = common_pairs.iter().map(|(_, case)| *case).collect();
    let additions: Vec<_> = now
        .values()
        .filter(|case| !before.contains_key(case.case_id.as_str()))
        .copied()
        .collect();
    let removals: Vec<_> = before
        .values()
        .filter(|case| !now.contains_key(case.case_id.as_str()))
        .copied()
        .collect();
    let old = contribution_totals(&common_before);
    let new = contribution_totals(&common_now);
    let mut result = json!({
        "common": {"cases_total": common_now.len(), "baseline": old, "current": new},
        "new_cases": additions.iter().map(|case| &case.case_id).collect::<Vec<_>>(),
        "removed_cases": removals.iter().map(|case| &case.case_id).collect::<Vec<_>>(),
        "changed_definitions": changed,
        "added": contribution_totals(&additions), "removed": contribution_totals(&removals),
    });
    let dimensioned = common_before
        .iter()
        .chain(common_now.iter())
        .chain(additions.iter())
        .chain(removals.iter())
        .all(|case| case.has_dimensions());
    if dimensioned {
        result["segments"] = slice_segments(&common_pairs, &additions, &removals);
    } else {
        result["segments_unavailable"] = json!(
            "case slice dimensions are absent from at least one population; no origin or stop-reason comparison is fabricated"
        );
    }
    let (Some(base), Some(current)) = (old["value"].as_f64(), new["value"].as_f64()) else {
        result["comparable"] = json!(false);
        result["comparison_failed"] = json!(true);
        result["reason"] = json!(
            "no eligible unchanged common cases; additions, removals and changed definitions cannot substitute for comparison evidence"
        );
        return result;
    };
    // Gate on unrounded fractions; rounding is presentation only.
    let fraction = |v: &Value| {
        v["numerator"].as_f64().unwrap_or_default() / v["denominator"].as_f64().unwrap_or(1.0)
    };
    let allowed = allowed_worsening(def, fraction(&old));
    result["comparable"] = json!(true);
    result["allowed_worsening"] = json!(allowed);
    // Cross-multiply contributions and normalized decimal margins exactly.
    // Floating subtraction or scaling can falsely reject equality at a margin.
    let sum = |cases: &[&Contribution]| -> (u128, u128) {
        (
            cases.iter().map(|case| u128::from(case.numerator)).sum(),
            cases.iter().map(|case| u128::from(case.denominator)).sum(),
        )
    };
    let ((bn, bd), (cn, cd)) = (sum(&common_before), sum(&common_now));
    let before = bn * cd;
    let after = cn * bd;
    let worsening = if def.direction == "higher_is_better" {
        before.saturating_sub(after)
    } else {
        after.saturating_sub(before)
    };
    match exceeds_margin(def, worsening, before, bd * cd) {
        Ok(regressed) => result["regressed"] = json!(regressed),
        Err(reason) => {
            result["comparable"] = json!(false);
            result["comparison_failed"] = json!(true);
            result["reason"] = json!(reason);
        }
    }
    if result["regressed"] == true && old["value"] == new["value"] {
        // The gate judged exact counts. Publishing these rounded rates as a
        // numeric regression would make a genuine change look like equality.
        result["reason"] = json!(format!(
            "common cases regressed from {bn}/{bd} to {cn}/{cd} (allowed worsening {allowed})"
        ));
    } else {
        result["value"] = json!(base);
        result["delta"] = json!(round(fraction(&new) - fraction(&old)));
        result["current"] = json!(current);
    }
    result
}

/// Interpret each parsed margin's shortest round-tripping decimal exactly.
/// This preserves the configured margin rather than inventing an epsilon.
fn decimal_fraction(value: f64) -> Result<(BigUint, BigUint), String> {
    if !value.is_finite() || value < 0.0 {
        return Err("case comparison requires finite nonnegative margins".to_string());
    }
    if value == 0.0 {
        return Ok((BigUint::from(0_u8), BigUint::from(1_u8)));
    }
    let text = value.to_string();
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let numerator = format!("{whole}{fraction}")
        .parse::<BigUint>()
        .map_err(|err| format!("cannot represent case comparison margin `{text}`: {err}"))?;
    let places = u32::try_from(fraction.len()).map_err(|err| err.to_string())?;
    Ok((numerator, BigUint::from(10_u8).pow(places)))
}

fn exceeds_margin(
    def: &MetricDef,
    worsening: u128,
    before: u128,
    scale: u128,
) -> Result<bool, String> {
    let (floor_n, floor_d) = decimal_fraction(def.regression_floor)?;
    let (pct_n, pct_d) = decimal_fraction(def.regression_pct)?;
    let percent_scale = pct_d * BigUint::from(100_u8);
    let worsening = BigUint::from(worsening) * &floor_d * &percent_scale;
    let floor = floor_n * BigUint::from(scale) * &percent_scale;
    let percentage = pct_n * BigUint::from(before) * floor_d;
    let allowed = if def.regression_additive {
        floor + percentage
    } else {
        floor.max(percentage)
    };
    Ok(worsening > allowed)
}
