//! Julia preview adapter (opt-in Cargo feature `lang-julia`, diff mode only).
//!
//! It answers one question per changed line: which test call selects this
//! method, does it reach the changed expression with a separating input, and
//! does an assertion read the result? See RIPR-SPEC-0405.
//!
//! - `syntax`: the only file that knows the parser (ADR 0030)
//! - `index`: methods, types and exports of the package
//! - `types`: conservative dispatch; a call selects one method or none
//! - `value`, `machine`: bounded static reading of tests and methods
//! - `oracle`: what an assertion can notice
//! - `classify`: evidence to verdict
//!
//! Julia is never run, and package code is never loaded.

mod classify;
mod index;
mod machine;
mod oracle;
mod project;
mod syntax;
#[cfg(test)]
mod tests;
mod types;
mod value;
mod workspace;

use super::{LanguageAdapter, LanguageDiffResult, LanguageId, LanguageRepoResult, route};
use crate::analysis::AnalysisOptions;
use crate::analysis::diff::ChangedFile;
use crate::analysis::evidence_only::{EvidenceOnlyWording, evidence_only_limitation};
use crate::analysis::workspace::{
    changed_source_files_absent_from_worktree, limitations_for_absent_changed_files,
};
use crate::analysis_outcome::{
    AnalysisLimitation, AnalysisLimitationKind, AnalysisRecovery, AnalysisRecoveryKind,
    AnalysisStage, MAX_ANALYSIS_LIMITATION_DETAIL_CHARS,
};
use crate::config::OraclePolicy;
use crate::domain::{
    ActivationEvidence, AnalysisScope, Confidence, ConfidenceCap, DeltaKind, ExposureClass,
    Finding, FindingCanonicalGap, LanguageStatus, MissingDiscriminatorFact, OracleKind,
    OracleStrength, OwnerKind, Probe, ProbeFamily, ProbeId, RelatedTest, RelatedTestRole,
    RelationConfidence, RelationReason, RevealEvidence, RiprEvidence, SourceCurrentness,
    SourceLocation, StageEvidence, StageState, StaticLimitKind, StopReason, SymbolId,
};
use classify::{Behavior, ChangedLine, Limit, Related, Report, Verdict};
use oracle::Oracle;
use project::{Package, Role};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Why a repository-mode run holds no Julia finding.
const REPO_MODE_REASON: &str =
    "Julia repository mode is not implemented; run `ripr check` on a diff";

/// Related test rows kept on one finding.
const MAX_RELATED: usize = 8;

/// Native Julia source adapter.
pub(crate) struct JuliaAdapter;

impl LanguageAdapter for JuliaAdapter {
    fn accepts_path(&self, path: &Path) -> bool {
        matches!(route(path), Some(LanguageId::Julia))
    }

    fn analyze_diff(
        &self,
        options: &AnalysisOptions,
        _oracle_policy: &OraclePolicy,
        changed_files: &[ChangedFile],
    ) -> Result<LanguageDiffResult, String> {
        let changed: Vec<&ChangedFile> = changed_files
            .iter()
            .filter(|file| self.accepts_path(&file.path))
            .collect();
        if changed.is_empty() {
            return Ok(LanguageDiffResult::default());
        }
        let absent = changed_source_files_absent_from_worktree(
            &options.root,
            changed.iter().map(|file| file.path.as_path()),
        );
        let mut limitations = limitations_for_absent_changed_files(&options.root, &absent)?;
        let present: BTreeMap<PathBuf, &ChangedFile> = changed
            .iter()
            .filter(|file| !absent.contains(&file.path))
            .map(|file| (file.path.clone(), *file))
            .collect();
        let paths: BTreeSet<PathBuf> = present.keys().cloned().collect();
        let workspace = workspace::read_julia_workspace(&options.root, &paths)?;
        if workspace.walk_stopped {
            limitations.push(limitation(
                None,
                "The workspace holds more directory entries than ripr visits, so some Julia files were not read.",
                "Run ripr from the Julia package's own directory.",
            )?);
        }

        let mut packages: BTreeMap<PathBuf, Vec<&ChangedFile>> = BTreeMap::new();
        let mut evidence_only = Vec::new();
        for (path, file) in &present {
            let name = slashed(path);
            if let Some((_, reason)) = workspace
                .refused
                .iter()
                .find(|(refused, _)| refused == path)
            {
                limitations.push(limitation(
                    Some(path),
                    &format!("This changed Julia file was not read: {reason}."),
                    "Review this change by hand.",
                )?);
                continue;
            }
            let root = project::package_root(&options.root, path);
            match project::role(&root, path) {
                Role::Source => packages.entry(root).or_default().push(file),
                Role::Test => evidence_only.push(name),
                Role::Other => limitations.push(limitation(
                    Some(path),
                    "This changed Julia file is outside `src/`, `ext/` and `test/`, so ripr does not know which tests exercise it.",
                    "Review this change by hand.",
                )?),
            }
        }
        if packages.is_empty() && limitations.is_empty() {
            limitations.extend(evidence_only_limitation(
                &EvidenceOnlyWording {
                    language: "Julia",
                    every_file_is: "is a test file",
                    files_are: "are test files",
                },
                &evidence_only,
                &[format!("test: {}", evidence_only.len())],
            )?);
        }

        let mut findings = Vec::new();
        let mut lines = BTreeSet::new();
        for (root, files) in packages {
            crate::analysis::cancellation::checkpoint()?;
            let package = project::load(&options.root, &root, &workspace)?;
            package_findings(
                &package,
                &files,
                &mut findings,
                &mut lines,
                &mut limitations,
            )?;
        }
        Ok(LanguageDiffResult {
            findings,
            changed_files: changed.len(),
            candidate_line_count: lines.len(),
            limitations,
            ..LanguageDiffResult::default()
        })
    }

    fn analyze_repo(
        &self,
        _options: &AnalysisOptions,
        _oracle_policy: &OraclePolicy,
    ) -> Result<LanguageRepoResult, String> {
        Ok(LanguageRepoResult {
            partial_reason: Some(REPO_MODE_REASON.to_string()),
            ..LanguageRepoResult::default()
        })
    }
}

fn package_findings(
    package: &Package,
    files: &[&ChangedFile],
    findings: &mut Vec<Finding>,
    lines: &mut BTreeSet<(String, usize)>,
    limitations: &mut Vec<AnalysisLimitation>,
) -> Result<(), String> {
    let mut changed: BTreeMap<String, Vec<ChangedLine>> = BTreeMap::new();
    for file in files {
        let path = slashed(&file.path);
        if let Some(reason) = package.unread_source(&path) {
            limitations.push(limitation(
                Some(&file.path),
                &format!("This changed Julia file was not analyzed: {reason}."),
                "Check that the file parses, then rerun `ripr check`; otherwise review this change by hand.",
            )?);
            continue;
        }
        let replaced = file.aligned_counterparts();
        let added: Vec<ChangedLine> = file
            .added_lines
            .iter()
            .map(|line| ChangedLine {
                line: line.line,
                before: replaced.get(&line.line).map(|before| before.text.clone()),
            })
            .collect();
        let removed_only = file.removed_lines.len().saturating_sub(replaced.len());
        if added.is_empty() && removed_only > 0 {
            limitations.push(limitation(
                Some(&file.path),
                "This change only deletes Julia lines; ripr reads added and replaced lines.",
                "Check by hand that a test would notice the deleted behavior missing.",
            )?);
        }
        changed.insert(path, added);
    }
    let analysis = classify::analyze(&package.index, &package.suite, &changed);
    let mut unmodelled: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
    for (path, line, reason) in analysis.unmodelled {
        unmodelled.entry((path, reason)).or_default().push(line);
    }
    for ((path, reason), at) in unmodelled {
        let shown: Vec<String> = at.iter().take(8).map(usize::to_string).collect();
        limitations.push(limitation(
            Some(Path::new(&path)),
            &format!("Changed line {}: {reason}.", shown.join(", ")),
            "Review these lines by hand.",
        )?);
    }
    if analysis.exhausted {
        limitations.push(limitation(
            None,
            "ripr stopped reading this Julia test suite at its work limit; affected findings say so.",
            "Use a smaller diff, or run ripr from one package's directory.",
        )?);
    }
    for (path, reason) in &package.unread_tests {
        limitations.push(limitation(
            Some(Path::new(path)),
            &format!("This Julia test file was not read: {reason}."),
            "Findings that could depend on this file are reported as unknown.",
        )?);
    }
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for report in analysis.reports {
        lines.insert((report.file.clone(), report.line));
        findings.push(finding(report, package, &mut seen));
    }
    Ok(())
}

fn limitation(
    path: Option<&Path>,
    detail: &str,
    recovery: &str,
) -> Result<AnalysisLimitation, String> {
    let recovery = AnalysisRecovery::new(AnalysisRecoveryKind::InspectFailure, recovery)?;
    let mut limitation = AnalysisLimitation::new(
        AnalysisLimitationKind::LanguageScopeUnsupported,
        AnalysisStage::LanguageAdapter,
        recovery,
    )
    .with_affected_items(1)?
    .with_detail(
        detail
            .chars()
            .take(MAX_ANALYSIS_LIMITATION_DETAIL_CHARS)
            .collect::<String>(),
    )?;
    if let Some(path) = path {
        limitation = limitation.with_path(slashed(path))?;
    }
    Ok(limitation)
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn finding(report: Report, package: &Package, seen: &mut BTreeMap<String, usize>) -> Finding {
    let class = match report.verdict {
        Verdict::Exposed => ExposureClass::Exposed,
        Verdict::WeaklyExposed => ExposureClass::WeaklyExposed,
        Verdict::ReachableUnrevealed => ExposureClass::ReachableUnrevealed,
        Verdict::NoStaticPath => ExposureClass::NoStaticPath,
        Verdict::InfectionUnknown => ExposureClass::InfectionUnknown,
        Verdict::PropagationUnknown => ExposureClass::PropagationUnknown,
        Verdict::StaticUnknown => ExposureClass::StaticUnknown,
    };
    let (family, delta, kind) = match report.behavior {
        Behavior::Boundary => (ProbeFamily::Predicate, DeltaKind::Control, "boundary"),
        Behavior::Value => (ProbeFamily::ReturnValue, DeltaKind::Value, "value"),
    };
    let owner = format!("julia:{}::{}", report.file, report.owner);
    // Stable while only tests change: no line number and no test fact.
    let stem = format!(
        "gap:julia:{}:{}:{kind}:{}",
        report.file, report.owner, report.expression
    );
    let repeat = seen.entry(stem.clone()).or_insert(0);
    *repeat += 1;
    let gap = if *repeat == 1 {
        stem
    } else {
        format!("{stem}#{repeat}")
    };
    let digest = crate::analysis::seam_cache::fnv1a_64(gap.as_bytes());
    let id = format!(
        "probe:{}:julia_preview:{digest:016x}",
        report.file.replace('/', "_")
    );
    let missing: Vec<MissingDiscriminatorFact> = report
        .missing
        .iter()
        .map(|(value, reason)| {
            MissingDiscriminatorFact::equality_spelled(value.clone(), reason.clone(), None)
        })
        .collect();
    Finding {
        id: id.clone(),
        canonical_gap: Some(FindingCanonicalGap {
            id: gap,
            language: LanguageId::Julia.as_str().to_string(),
            file: report.file.clone(),
            owner: owner.clone(),
            behavior_kind: "changed_behavior".to_string(),
            probe_kind: kind.to_string(),
            normalized_discriminator: report.expression.clone(),
        }),
        probe: Probe {
            id: ProbeId(id),
            location: SourceLocation::new(PathBuf::from(&report.file), report.line, 1),
            owner: Some(SymbolId(owner)),
            family,
            delta,
            before: report.before.clone(),
            after: Some(report.expression.clone()),
            before_condition: None,
            expression: report.expression.clone(),
            expected_sinks: vec!["return value".to_string()],
            required_oracles: vec![
                match report.behavior {
                    Behavior::Boundary => "an assertion on the result where both sides are equal",
                    Behavior::Value => "an assertion on the returned value",
                }
                .to_string(),
            ],
        },
        ripr: stages(&report),
        confidence: match report.verdict {
            Verdict::Exposed | Verdict::WeaklyExposed => 0.6,
            Verdict::ReachableUnrevealed | Verdict::NoStaticPath => 0.5,
            _ => 0.3,
        },
        confidence_basis: vec![ConfidenceCap::SyntaxFirstNoTypeResolution],
        evidence: evidence(&report, package),
        missing: report
            .missing
            .iter()
            .map(|(_, reason)| reason.clone())
            .collect(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence {
            observed_values: Vec::new(),
            missing_discriminators: missing,
        },
        stop_reasons: stop_reasons(&class, &report),
        related_tests_matched_total: Some(report.related.len())
            .filter(|count| *count > MAX_RELATED),
        related_tests: report
            .related
            .iter()
            .take(MAX_RELATED)
            .map(related_test)
            .collect(),
        recommended_next_step: Some(report.next_step.clone()),
        language: Some(LanguageId::Julia),
        language_status: Some(LanguageStatus::Preview),
        owner_kind: Some(OwnerKind::Method),
        static_limit_kind: report.limit.as_ref().and_then(|(limit, _)| match limit {
            Limit::DispatchUnresolved => Some(StaticLimitKind::DynamicDispatch),
            Limit::MacroExpansion => Some(StaticLimitKind::Metaprogramming),
            Limit::OpaqueHelper => Some(StaticLimitKind::OpaqueCustomAssertionHelper),
            Limit::Syntax => Some(StaticLimitKind::UnsupportedSyntax),
            Limit::Values => Some(StaticLimitKind::ActivationBoundaryInputUnresolved),
            Limit::SameResult => None,
        }),
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: SourceCurrentness::CandidateCurrent,
        base_line: None,
        analysis_scope: AnalysisScope::Diff,
        class,
    }
}

fn stop_reasons(class: &ExposureClass, report: &Report) -> Vec<StopReason> {
    let mut reasons: Vec<StopReason> = StopReason::for_unknown_class(class).into_iter().collect();
    if !reasons.is_empty() && matches!(report.limit, Some((Limit::DispatchUnresolved, _))) {
        reasons.push(StopReason::DynamicDispatchUnresolved);
    }
    reasons
}

fn stages(report: &Report) -> RiprEvidence {
    let stage = |state: StageState, text: &str, fallback: &str| {
        let confidence = match state {
            StageState::Yes | StageState::No | StageState::Weak => Confidence::Medium,
            _ => Confidence::Low,
        };
        let text = if text.is_empty() { fallback } else { text };
        StageEvidence::new(state, confidence, text)
    };
    use StageState::{No, Unknown, Weak, Yes};
    let boundary = report.behavior == Behavior::Boundary;
    let (reach, infect, propagate, observe, discriminate) = match report.verdict {
        Verdict::Exposed => (Yes, Yes, Yes, Yes, Yes),
        // Without the equal input the two forms never differ.
        Verdict::WeaklyExposed if boundary && report.missing.is_some() => {
            (Yes, No, Unknown, Yes, No)
        }
        Verdict::WeaklyExposed => (Yes, Yes, Unknown, Weak, Weak),
        Verdict::ReachableUnrevealed => (Yes, Yes, Unknown, No, No),
        Verdict::NoStaticPath => (No, Unknown, Unknown, Unknown, Unknown),
        Verdict::InfectionUnknown => (Yes, Unknown, Unknown, Unknown, Unknown),
        Verdict::PropagationUnknown => (Yes, Yes, Unknown, Yes, Unknown),
        Verdict::StaticUnknown => (Unknown, Unknown, Unknown, Unknown, Unknown),
    };
    RiprEvidence {
        reach: stage(
            reach,
            &report.reach,
            "no test call was resolved to this method",
        ),
        infect: stage(infect, &report.infect, "not established"),
        propagate: stage(
            propagate,
            "",
            match report.verdict {
                Verdict::Exposed => "the changed expression feeds the asserted result",
                _ => "not established",
            },
        ),
        reveal: RevealEvidence {
            observe: stage(observe, &report.reveal, "not established"),
            discriminate: stage(discriminate, &report.reveal, "not established"),
        },
    }
}

fn evidence(report: &Report, package: &Package) -> Vec<String> {
    let mut lines = vec![format!("julia_method: {}", report.owner)];
    if let Some((limit, why)) = &report.limit {
        if let Some(token) = limit.token() {
            lines.push(format!("julia_static_limit: {token}"));
        }
        lines.push(format!("julia_static_limit_why: {why}"));
    }
    lines.extend(
        report
            .other_methods
            .iter()
            .map(|line| format!("julia_other_method: {line}")),
    );
    if let Some(why) = &report.indirect {
        lines.push(format!("julia_indirect_route_unread: {why}"));
    }
    let wants_test = !matches!(report.verdict, Verdict::Exposed | Verdict::StaticUnknown);
    if wants_test {
        if let Some((file, line, testset)) = &report.place {
            lines.push(format!("suggested_test_file: {file}"));
            lines.push(format!("suggested_test_line: {line}"));
            if !testset.is_empty() {
                lines.push(format!("suggested_test_name: {testset}"));
            }
        }
        if let Some(assertion) = &report.suggestion {
            lines.push(format!("suggested_assertion: {assertion}"));
        }
        lines.push(format!(
            "suggested_verify_command: {}",
            package.verify_command()
        ));
        lines.push("suggested_verify_command_confidence: medium".to_string());
    }
    lines
}

fn related_test(related: &Related) -> RelatedTest {
    let (kind, strength) = match &related.oracle {
        None => (OracleKind::Unknown, OracleStrength::None),
        Some(oracle) => match oracle {
            Oracle::Exact => (OracleKind::ExactValue, OracleStrength::Strong),
            Oracle::Approx { loose: false } => (OracleKind::ExactValue, OracleStrength::Strong),
            Oracle::ExactPart => (OracleKind::ExactValue, OracleStrength::Medium),
            Oracle::ValueClass => (OracleKind::RelationalCheck, OracleStrength::Medium),
            Oracle::Approx { loose: true } | Oracle::Relational | Oracle::Shape => {
                (OracleKind::RelationalCheck, OracleStrength::Weak)
            }
            Oracle::Finite | Oracle::TypeOnly => (OracleKind::SmokeOnly, OracleStrength::Smoke),
            Oracle::Throws(expected) if expected.is_empty() => {
                (OracleKind::BroadError, OracleStrength::Weak)
            }
            Oracle::Throws(_) => (OracleKind::ExactErrorVariant, OracleStrength::Medium),
            Oracle::Opaque => (OracleKind::Unknown, OracleStrength::Unknown),
        },
    };
    let note = related
        .oracle
        .as_ref()
        .map_or("no assertion reads the result", Oracle::describe);
    let values = related
        .values
        .as_ref()
        .map_or(String::new(), |values| format!("; compares {values}"));
    RelatedTest {
        name: if related.testset.is_empty() {
            "(top level)".to_string()
        } else {
            related.testset.clone()
        },
        file: PathBuf::from(&related.file),
        line: related.line,
        oracle: Some(format!("{} ({note}{values})", related.assertion)),
        oracle_kind: kind,
        oracle_strength: strength,
        relation_reason: Some(if related.direct {
            RelationReason::DirectOwnerCall
        } else {
            RelationReason::HelperOwnerCall
        }),
        relation_confidence: Some(if related.direct {
            RelationConfidence::High
        } else {
            RelationConfidence::Medium
        }),
        miss: None,
        miss_support: None,
        role: RelatedTestRole::Contributing,
    }
}
