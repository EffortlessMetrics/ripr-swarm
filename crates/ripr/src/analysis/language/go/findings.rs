//! Turn the Go packet into findings: at most two gaps, chosen for how directly
//! a developer can act on them, with everything left out counted in the open.

use super::packet::{Change, SiteKind, TestObservation, Verdict};
use crate::domain::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Gaps reported for one diff. More would bury the first; the rest are counted.
const LEADING_GAPS: usize = 2;
/// Places listed by name on the one finding that carries what is undecided.
const LISTED_PLACES: usize = 8;
const VERIFY_LANGUAGE: &str = "go";

struct Site<'a> {
    module: &'a Path,
    change: &'a Change,
    file: PathBuf,
    gap: FindingCanonicalGap,
}

pub(super) fn project(
    changes: &[(&PathBuf, Change)],
    undecided: &[(PathBuf, String)],
) -> Vec<Finding> {
    let sites = identify(changes);
    let mut gaps: Vec<&Site> = sites
        .iter()
        .filter(|site| rank(site.change).is_some())
        .collect();
    gaps.sort_by_key(|site| rank(site.change));
    let mut leading: Vec<&Site> = Vec::new();
    for site in &gaps {
        // Two places in one function are usually closed by one test.
        if leading.len() < LEADING_GAPS && !leading.iter().any(|led| same_owner(led, site)) {
            leading.push(site);
        }
    }
    let mut findings: Vec<Finding> = leading.iter().map(|site| gap_finding(site)).collect();
    findings.extend(
        sites
            .iter()
            .filter(|site| site.change.verdict == Verdict::Observed)
            .map(observed_finding),
    );
    let withheld: Vec<&&Site> = gaps
        .iter()
        .filter(|site| !leading.iter().any(|led| std::ptr::eq(*led, **site)))
        .collect();
    let unknown: Vec<&Site> = sites
        .iter()
        .filter(|site| site.change.verdict == Verdict::Unknown || is_wording(site.change))
        .collect();
    findings.extend(remainder_finding(&withheld, &unknown, undecided));
    findings
}

fn same_owner(left: &Site, right: &Site) -> bool {
    left.gap.owner == right.gap.owner
}

/// A message whose text changed and nothing else. Few projects pin such text
/// on purpose, so it is never put forward as a gap.
fn is_wording(change: &Change) -> bool {
    change.wording && change.verdict == Verdict::NotObserved
}

/// Position in the queue for the leading gaps; `None` when the change is not a
/// gap. A place no test reaches comes last: line coverage already shows it.
fn rank(change: &Change) -> Option<u8> {
    match change.verdict {
        _ if is_wording(change) => None,
        Verdict::NoInputDiffers => Some(0),
        Verdict::NotObserved => Some(1),
        Verdict::BoundaryNotUsed => Some(2),
        Verdict::NoInputReaches => Some(3),
        Verdict::NoTestReaches => Some(if change.exported { 4 } else { 5 }),
        Verdict::Observed | Verdict::Unknown => None,
    }
}

/// Names each site by the production change alone, so that the same gap keeps
/// its id once a test closes it, and numbers repeats inside one function.
fn identify<'a>(changes: &'a [(&'a PathBuf, Change)]) -> Vec<Site<'a>> {
    let mut repeats: BTreeMap<String, usize> = BTreeMap::new();
    changes
        .iter()
        .map(|(module, change)| {
            let file = module.join(&change.file);
            let shown = slashed(&file);
            let owner = format!("{}::{}", change.package, change.owner);
            let (behavior_kind, probe_kind) = match change.kind {
                SiteKind::Condition | SiteKind::AddedCondition => {
                    ("predicate_boundary", "predicate")
                }
                SiteKind::Value if change.value_type == "error" => ("error_path", "error_path"),
                SiteKind::Value => ("return_value", "return_value"),
                SiteKind::AddedStatement => ("call_or_output_effect", "side_effect"),
                SiteKind::Unmodelled => ("static_unknown", "static_unknown"),
            };
            let mut discriminator: String = change
                .new
                .split_whitespace()
                .collect::<Vec<_>>()
                .join("_")
                .chars()
                .filter(|character| !matches!(character, ':' | '`' | '"' | '\''))
                .take(120)
                .collect();
            let key = format!("gap:go:{shown}:{owner}:{behavior_kind}:{probe_kind}:");
            let count = repeats.entry(format!("{key}{discriminator}")).or_default();
            *count += 1;
            if *count > 1 {
                discriminator.push_str(&format!("#{count}"));
            }
            Site {
                module,
                change,
                gap: FindingCanonicalGap {
                    id: format!("{key}{discriminator}"),
                    language: VERIFY_LANGUAGE.to_string(),
                    file: shown,
                    owner,
                    behavior_kind: behavior_kind.to_string(),
                    probe_kind: probe_kind.to_string(),
                    normalized_discriminator: discriminator,
                },
                file,
            }
        })
        .collect()
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// What a developer reads about one gap.
struct Gap {
    class: ExposureClass,
    miss: RelatedTestMiss,
    cap: ConfidenceCap,
    confidence: f32,
    /// The input or check that no test has.
    value: String,
    reason: String,
    next: String,
    test: Option<TestObservation>,
}

fn describe(change: &Change) -> Gap {
    let owner = &change.owner;
    let chosen = change
        .tests
        .iter()
        .find(|test| test.differs)
        .or_else(|| change.tests.first())
        .or(change.nearest.as_ref())
        .cloned();
    let test = chosen
        .as_ref()
        .map_or("a test", |test| test.test.as_str())
        .to_string();
    let input = change.missing.as_ref().map_or_else(
        || format!("an input for which `{}` matters", change.new),
        |missing| missing.input.clone(),
    );
    let seen = observed_inputs(change);
    let seen = if seen.is_empty() {
        String::new()
    } else {
        format!(" (they use {})", seen.join("; "))
    };
    match change.verdict {
        Verdict::NoInputDiffers => {
            let effect = change
                .missing
                .as_ref()
                .filter(|missing| !missing.effect.is_empty())
                .map(|missing| format!(" There, {}.", missing.effect))
                .unwrap_or_default();
            Gap {
                class: ExposureClass::WeaklyExposed,
                miss: RelatedTestMiss::MissingInput,
                cap: ConfidenceCap::BoundaryInputNotMatched,
                confidence: 0.85,
                reason: format!(
                    "the tests that reach {owner} never use {input}{seen}.{effect} Old and new code act the same for every input they use"
                ),
                next: format!(
                    "Add a case with {input} to {test}, and assert what {owner} should do for it."
                ),
                value: input,
                test: chosen,
            }
        }
        Verdict::BoundaryNotUsed => Gap {
            class: ExposureClass::WeaklyExposed,
            miss: RelatedTestMiss::MissingInput,
            cap: ConfidenceCap::BoundaryInputNotMatched,
            confidence: 0.8,
            reason: format!(
                "tests notice `{}`, but none uses exactly {input}{seen}, so a limit that is off by one would pass",
                change.new
            ),
            next: format!(
                "Add a case with {input} to {test}, and assert what {owner} should do at the limit."
            ),
            value: input,
            test: chosen,
        },
        Verdict::NoInputReaches => Gap {
            class: ExposureClass::WeaklyExposed,
            miss: RelatedTestMiss::MissingInput,
            cap: ConfidenceCap::BoundaryInputNotMatched,
            confidence: 0.8,
            reason: format!(
                "tests call {owner}, but none of their inputs{seen} gets as far as `{}`",
                change.new
            ),
            next: format!(
                "Add a case with {input} to {test}, and assert what {owner} should do for it."
            ),
            value: input,
            test: chosen,
        },
        Verdict::NotObserved => {
            let (check, how) = if change.value_type == "error" {
                (
                    format!("the exact error `{}`", change.new),
                    "assert the exact error with `errors.Is` or `errors.As`, not only that one came back",
                )
            } else {
                (
                    format!("the result of `{}`", change.new),
                    "assert the exact value or effect this line decides",
                )
            };
            let case = chosen
                .as_ref()
                .filter(|test| !test.case.is_empty())
                .map(|test| format!(" ({})", test.case))
                .unwrap_or_default();
            Gap {
                class: ExposureClass::ReachableUnrevealed,
                miss: RelatedTestMiss::AssertionNotObserving,
                cap: ConfidenceCap::ObservationNotConfirmed,
                confidence: 0.8,
                reason: format!(
                    "{test}{case} runs `{}` and gets a different value than before the change, but none of its checks can tell",
                    change.new
                ),
                next: format!("In {test}{case}, {how}."),
                value: check,
                test: chosen,
            }
        }
        _ => Gap {
            class: ExposureClass::NoStaticPath,
            miss: RelatedTestMiss::NoCallPath,
            cap: ConfidenceCap::NoRelatedTest,
            confidence: 0.75,
            value: format!("any test that runs {owner}"),
            reason: format!("no test in this module leads to {owner}"),
            next: format!(
                "Add a test that calls {owner} so that `{}` runs, and assert the result.",
                change.new
            ),
            test: chosen,
        },
    }
}

/// The distinct inputs tests brought to the changed place, as the packet
/// printed them.
fn observed_inputs(change: &Change) -> Vec<String> {
    let mut seen = Vec::new();
    for test in &change.tests {
        if !test.values.is_empty() && !seen.contains(&test.values) {
            seen.push(test.values.clone());
        }
        if seen.len() == 4 {
            break;
        }
    }
    seen
}

fn gap_finding(site: &&Site) -> Finding {
    let change = site.change;
    let gap = describe(change);
    let mut finding = base_finding(site, gap.class, gap.confidence);
    let unreached = change.verdict == Verdict::NoTestReaches;
    let reached = change.verdict != Verdict::NoInputReaches && !unreached;
    let differs = matches!(
        change.verdict,
        Verdict::NotObserved | Verdict::BoundaryNotUsed
    );
    let at_limit = change.verdict == Verdict::BoundaryNotUsed;
    let stage = |state, summary: &str| StageEvidence::new(state, Confidence::High, summary);
    finding.confidence_basis = vec![gap.cap];
    finding.ripr = RiprEvidence {
        reach: stage(
            match (unreached, reached) {
                (true, _) => StageState::No,
                (_, true) => StageState::Yes,
                _ => StageState::Weak,
            },
            if unreached {
                "no test in the module leads to the changed function"
            } else {
                "a test calls the changed function"
            },
        ),
        infect: stage(
            if differs {
                StageState::Yes
            } else {
                StageState::No
            },
            if differs {
                "old and new code give different values for a test input"
            } else {
                "no test input makes old and new code differ"
            },
        ),
        propagate: stage(
            if differs {
                StageState::Yes
            } else {
                StageState::Unknown
            },
            "followed from the changed place through each test",
        ),
        reveal: RevealEvidence {
            observe: if at_limit {
                stage(StageState::Yes, "a check depends on the changed place")
            } else {
                stage(StageState::No, "no check was seen to depend on the change")
            },
            discriminate: if at_limit {
                stage(StageState::Weak, "no check uses the exact limit")
            } else {
                stage(StageState::No, "no check fails with the old behavior")
            },
        },
    };
    finding.missing = vec![gap.reason.clone()];
    finding.activation = ActivationEvidence {
        observed_values: change
            .tests
            .iter()
            .filter(|test| !test.values.is_empty())
            .take(8)
            .map(|test| ValueFact {
                line: test.line,
                text: format!("{} {}", test.test, test.case).trim().to_string(),
                value: test.values.clone(),
                context: if test.case.is_empty() {
                    ValueContext::FunctionArgument
                } else {
                    ValueContext::TableRow
                },
            })
            .collect(),
        missing_discriminators: vec![MissingDiscriminatorFact::equality_spelled(
            gap.value, gap.reason, None,
        )],
    };
    finding.recommended_next_step = Some(gap.next);
    if let Some(test) = gap.test {
        let file = site.module.join(&test.file);
        // A function no test reaches needs a test of its own; the nearest
        // test only shows where it belongs.
        let name = if unreached {
            test_name_for(&change.owner)
        } else {
            test.test.clone()
        };
        let package = match test.package_dir.as_str() {
            "" | "." => ".".to_string(),
            dir => format!("./{dir}"),
        };
        finding.evidence.extend([
            format!("suggested_test_file: {}", slashed(&file)),
            format!("suggested_test_name: {name}"),
            format!("suggested_verify_command: go test -count=1 -run '^{name}$' {package}"),
            "suggested_verify_command_confidence: high".to_string(),
        ]);
        if !site.module.as_os_str().is_empty() {
            finding
                .evidence
                .push(format!("suggested_verify_cwd: {}", slashed(site.module)));
        }
        if !unreached {
            finding.related_tests = vec![related(site, &test, Some(gap.miss))];
        }
    }
    finding
}

fn observed_finding(site: &Site) -> Finding {
    let mut finding = base_finding(site, ExposureClass::Exposed, 0.9);
    let yes = |summary: &str| StageEvidence::new(StageState::Yes, Confidence::High, summary);
    finding.ripr = RiprEvidence {
        reach: yes("a test runs the changed place"),
        infect: yes("old and new code give different values for a test input"),
        propagate: yes("the difference reaches a check in that test"),
        reveal: RevealEvidence {
            observe: yes("a check depends on the change"),
            discriminate: yes("a check would report a failure with the old behavior"),
        },
    };
    finding.related_tests = site
        .change
        .tests
        .iter()
        .find(|test| test.observes)
        .map(|test| vec![related(site, test, None)])
        .unwrap_or_default();
    finding
}

/// One finding for everything ripr did not decide or did not put forward, so
/// that a short report never reads as a clean one.
fn remainder_finding(
    withheld: &[&&Site],
    unknown: &[&Site],
    limits: &[(PathBuf, String)],
) -> Option<Finding> {
    let place = |site: &Site| format!("{}:{}", site.gap.file, site.change.line);
    let mut evidence = Vec::new();
    if !withheld.is_empty() {
        let places: Vec<String> = withheld.iter().map(|site| place(site)).collect();
        evidence.push(format!(
            "{} more possible gaps, not listed as findings: {}",
            withheld.len(),
            listed(&places)
        ));
    }
    let mut reasons: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for site in unknown {
        let reason = if is_wording(site.change) {
            "only the text of a message changed, and no test pins it"
        } else {
            reason_text(&site.change.reason)
        };
        reasons.entry(reason).or_default().push(place(site));
    }
    for (file, kind) in limits {
        reasons
            .entry(reason_text(kind))
            .or_default()
            .push(slashed(file));
    }
    evidence.extend(
        reasons
            .iter()
            .map(|(reason, places)| format!("not decided, {reason}: {}", listed(places))),
    );
    if evidence.is_empty() {
        return None;
    }
    let anchor = unknown
        .first()
        .copied()
        .or(withheld.first().map(|site| **site));
    let (file, line, column) = match anchor {
        Some(site) => (site.file.clone(), site.change.line, site.change.column),
        None => (limits.first()?.0.clone(), 1, 1),
    };
    let undecided = unknown.len() + limits.len();
    let missing = if undecided == 0 {
        evidence.join("; ")
    } else {
        format!("ripr could not decide {undecided} changed places in this diff")
    };
    let id = format!("probe:go:remainder:{}", slashed(&file));
    let mut finding = empty_finding(
        id,
        SourceLocation::new(file, line, column),
        ExposureClass::StaticUnknown,
        0.3,
    );
    finding.probe.expression = missing.clone();
    finding.evidence = evidence;
    finding.missing = vec![missing];
    finding.stop_reasons = vec![StopReason::StaticProbeUnknown];
    if unknown.is_empty() && withheld.is_empty() {
        finding.static_limit_kind = shared_limit_kind(limits);
    }
    finding.recommended_next_step = Some(
        "Nothing to fix here: this counts what the Go analysis left open. Check the listed places by hand if they matter."
            .to_string(),
    );
    Some(finding)
}

/// The canonical limit, when one alone explains every file left out.
fn shared_limit_kind(limits: &[(PathBuf, String)]) -> Option<StaticLimitKind> {
    let kind = |name: &str| match name {
        "go_cgo_boundary" => Some(StaticLimitKind::GoCgoBoundary),
        "go_excluded_by_context" => Some(StaticLimitKind::GoExcludedByContext),
        "go_module_not_found" | "go_package_unresolved" => {
            Some(StaticLimitKind::GoModuleGraphUnresolved)
        }
        "go_package_does_not_parse" => Some(StaticLimitKind::UnsupportedSyntax),
        _ => None,
    };
    let first = kind(&limits.first()?.1)?;
    limits
        .iter()
        .all(|(_, name)| kind(name) == Some(first))
        .then_some(first)
}

fn listed(places: &[String]) -> String {
    let shown = places.iter().take(LISTED_PLACES).cloned();
    let mut text = shown.collect::<Vec<_>>().join(", ");
    if places.len() > LISTED_PLACES {
        text.push_str(&format!(" and {} more", places.len() - LISTED_PLACES));
    }
    text
}

fn reason_text(kind: &str) -> &'static str {
    match kind {
        "called_from_code_not_read" => {
            "a test may reach it through a call that could not be resolved"
        }
        "change_not_evaluated" => "this kind of change is not compared yet",
        "budget" => "the time or step limit was reached",
        "too_large_to_follow" => "a test that reaches it is too large to follow",
        "test_not_followed_exactly" => "a test that reaches it could not be followed exactly",
        "input_value_unknown" => "a test input could not be worked out",
        "unknown_reference_written" => "a test writes through a value that could not be identified",
        "effect_not_followed" => "the effect of the change could not be followed to the checks",
        "new_function_effect" => "it is in a new function and no check clearly depends on it",
        "may_be_equivalent" => "old and new code may do the same thing",
        "go_module_not_found" => "no go.mod was found for the file",
        _ => {
            "the file is outside this build (build tags, cgo, generated code or a package that does not compile)"
        }
    }
}

fn related(site: &Site, test: &TestObservation, miss: Option<RelatedTestMiss>) -> RelatedTest {
    let name = if test.case.is_empty() {
        test.test.clone()
    } else {
        format!("{} ({})", test.test, test.case)
    };
    RelatedTest {
        name,
        file: site.module.join(&test.file),
        line: test.line,
        oracle: None,
        oracle_kind: if miss.is_none() {
            OracleKind::ExactValue
        } else {
            OracleKind::Unknown
        },
        oracle_strength: if miss.is_none() {
            OracleStrength::Strong
        } else {
            OracleStrength::Unknown
        },
        relation_reason: Some(RelationReason::DirectOwnerCall),
        relation_confidence: Some(RelationConfidence::High),
        miss,
        miss_support: None,
        role: RelatedTestRole::default(),
    }
}

fn test_name_for(owner: &str) -> String {
    let mut name = String::from("Test");
    for part in owner.split('.') {
        let mut characters = part.chars();
        if let Some(first) = characters.next() {
            name.extend(first.to_uppercase());
            name.push_str(characters.as_str());
        }
    }
    name
}

fn base_finding(site: &Site, class: ExposureClass, confidence: f32) -> Finding {
    let change = site.change;
    let (family, delta, sink) = match change.kind {
        SiteKind::Condition | SiteKind::AddedCondition => (
            ProbeFamily::Predicate,
            DeltaKind::Control,
            "the branch it selects",
        ),
        SiteKind::Value if change.value_type == "error" => (
            ProbeFamily::ErrorPath,
            DeltaKind::Value,
            "the returned error",
        ),
        SiteKind::Value => (
            ProbeFamily::ReturnValue,
            DeltaKind::Value,
            "the value it produces",
        ),
        SiteKind::AddedStatement => (
            ProbeFamily::SideEffect,
            DeltaKind::Effect,
            "the effect of the statement",
        ),
        SiteKind::Unmodelled => (
            ProbeFamily::StaticUnknown,
            DeltaKind::Unknown,
            "not established",
        ),
    };
    let id = format!(
        "probe:{}:{}:{}:go-{}",
        site.gap.file, change.line, change.column, site.gap.probe_kind
    );
    let mut finding = empty_finding(
        id,
        SourceLocation::new(site.file.clone(), change.line, change.column),
        class,
        confidence,
    );
    finding.probe.owner = Some(SymbolId(format!("go:{}", site.gap.owner)));
    finding.probe.family = family;
    finding.probe.delta = delta;
    finding.probe.before = (!change.old.is_empty()).then(|| change.old.clone());
    finding.probe.after = Some(change.new.clone());
    finding.probe.expression = change.new.clone();
    finding.probe.expected_sinks = vec![sink.to_string()];
    finding.canonical_gap = Some(site.gap.clone());
    finding.owner_kind = Some(if change.owner_kind == "method" {
        OwnerKind::Method
    } else {
        OwnerKind::Function
    });
    finding
        .evidence
        .push(format!("changed code is in {}", site.gap.owner));
    if !change.returns.is_empty() {
        finding
            .evidence
            .push(format!("returns: {}", change.returns.join(", ")));
    }
    finding
}

fn empty_finding(
    id: String,
    location: SourceLocation,
    class: ExposureClass,
    confidence: f32,
) -> Finding {
    let unknown = || {
        StageEvidence::new(
            StageState::Unknown,
            Confidence::Low,
            "not established for this place",
        )
    };
    Finding {
        id: id.clone(),
        canonical_gap: None,
        probe: Probe {
            id: ProbeId(id),
            location,
            owner: None,
            family: ProbeFamily::StaticUnknown,
            delta: DeltaKind::Unknown,
            before: None,
            after: None,
            before_condition: None,
            expression: String::new(),
            expected_sinks: Vec::new(),
            required_oracles: Vec::new(),
        },
        class,
        ripr: RiprEvidence {
            reach: unknown(),
            infect: unknown(),
            propagate: unknown(),
            reveal: RevealEvidence {
                observe: unknown(),
                discriminate: unknown(),
            },
        },
        confidence,
        confidence_basis: Vec::new(),
        evidence: Vec::new(),
        missing: Vec::new(),
        flow_sinks: Vec::new(),
        activation: ActivationEvidence::default(),
        stop_reasons: Vec::new(),
        related_tests_matched_total: None,
        related_tests: Vec::new(),
        recommended_next_step: None,
        language: Some(LanguageId::Go),
        language_status: Some(LanguageStatus::Preview),
        owner_kind: None,
        static_limit_kind: None,
        changed_sink: None,
        observed_sink: None,
        oracle_alignment: None,
        alignment_reason: None,
        superseded_alignment_reason: None,
        source_currentness: SourceCurrentness::CandidateCurrent,
        base_line: None,
        analysis_scope: AnalysisScope::Diff,
    }
}
