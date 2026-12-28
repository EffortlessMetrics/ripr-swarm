//! Turn the Go packet into findings: at most two gaps, chosen for how directly
//! a developer can act on them, with everything left out counted in the open.

use super::packet::{Change, SiteKind, TestObservation, Verdict};
use crate::analysis::language::{COUNTED_GAP_PREFIX, UNDECIDED_GAP_PREFIX};
use crate::domain::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Gaps reported for one diff. More would bury the first; the rest are counted.
const LEADING_GAPS: usize = 2;
/// Places listed by name on the one finding that carries what is undecided.
const LISTED_PLACES: usize = 8;
const VERIFY_LANGUAGE: &str = "go";

/// A changed place, or with line 0 a whole changed file, that the packet
/// reports without an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Undecided {
    pub(super) file: PathBuf,
    pub(super) line: usize,
    pub(super) kind: String,
}

struct Site<'a> {
    module: &'a Path,
    change: &'a Change,
    file: PathBuf,
    gap: FindingCanonicalGap,
}

pub(super) fn project(changes: &[(PathBuf, Change)], undecided: &[Undecided]) -> Vec<Finding> {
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
            .filter_map(|site| vouching(site.change).map(|test| observed_finding(site, test))),
    );
    let withheld: Vec<&&Site> = gaps
        .iter()
        .filter(|site| !leading.iter().any(|led| std::ptr::eq(*led, **site)))
        .collect();
    let unknown: Vec<&Site> = sites
        .iter()
        .filter(|site| match site.change.verdict {
            Verdict::Unknown => true,
            // Without a test to name, "noticed" has nothing to stand on.
            Verdict::Observed => vouching(site.change).is_none(),
            _ => is_wording(site.change),
        })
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

/// The test that vouches for a noticed change: the most precise check first,
/// and a direct call between equals.
fn vouching(change: &Change) -> Option<&TestObservation> {
    change
        .tests
        .iter()
        .filter(|test| change.verdict == Verdict::Observed && test.observes)
        .min_by_key(|test| (check(test).1 != OracleStrength::Strong, !test.direct))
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
fn identify<'a>(changes: &'a [(PathBuf, Change)]) -> Vec<Site<'a>> {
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

/// A place as `file:line`, or the file alone when all of it is meant.
pub(super) fn place_text(file: &Path, line: usize) -> String {
    match line {
        0 => slashed(file),
        line => format!("{}:{line}", slashed(file)),
    }
}

pub(super) fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// What a developer reads about one gap.
struct Gap {
    class: ExposureClass,
    miss: RelatedTestMiss,
    /// The evidence that is missing. `None` for a definite answer.
    cap: Option<ConfidenceCap>,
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
        .cloned()
        .map(|mut test| {
            // A row that sees no difference is not where a check is missing.
            if change.verdict == Verdict::NotObserved && !test.differs {
                test.case.clear();
            }
            test
        });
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
                cap: Some(ConfidenceCap::BoundaryInputNotMatched),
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
            cap: Some(ConfidenceCap::BoundaryInputNotMatched),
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
            cap: Some(ConfidenceCap::BoundaryInputNotMatched),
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
            let sees = if change.kind == SiteKind::Value {
                format!("gets a different value from `{}`", change.new)
            } else {
                format!("runs `{}` and gets a different value", change.new)
            };
            let case = chosen
                .as_ref()
                .filter(|test| !test.case.is_empty())
                .map(|test| format!(" ({})", test.case))
                .unwrap_or_default();
            let asserts = chosen.as_ref().is_some_and(|test| test.asserts);
            Gap {
                class: ExposureClass::ReachableUnrevealed,
                miss: if asserts {
                    RelatedTestMiss::AssertionNotObserving
                } else {
                    RelatedTestMiss::NoAssertion
                },
                cap: None,
                confidence: 0.8,
                reason: format!(
                    "{test}{case} {sees} than before the change, but {}",
                    if asserts {
                        "none of its checks can tell"
                    } else {
                        "it has no check that can fail"
                    }
                ),
                next: format!("In {test}{case}, {how}."),
                value: check,
                test: chosen,
            }
        }
        _ => Gap {
            class: ExposureClass::NoStaticPath,
            miss: RelatedTestMiss::NoCallPath,
            cap: Some(ConfidenceCap::NoRelatedTest),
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
    finding.confidence_basis = gap.cap.into_iter().collect();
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
        // Only the list of names in use shows that a new name is free.
        let (name, confidence) = match (&change.taken_test_names, unreached) {
            (_, false) => (test.test.clone(), "high"),
            (Some(taken), true) => (free_test_name(&change.owner, taken), "high"),
            (None, true) => (test_name_for(&change.owner), "medium"),
        };
        let package = match test.package_dir.as_str() {
            "" | "." => ".".to_string(),
            dir => format!("./{dir}"),
        };
        finding.evidence.extend([
            format!("suggested_test_file: {}", slashed(&file)),
            format!("suggested_test_name: {name}"),
            format!("suggested_verify_command: go test -count=1 -run '^{name}$' {package}"),
            format!("suggested_verify_command_confidence: {confidence}"),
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

fn observed_finding(site: &Site, test: &TestObservation) -> Finding {
    let strength = check(test).1;
    let confidence = if strength == OracleStrength::Strong {
        0.9
    } else {
        0.8
    };
    let mut finding = base_finding(site, ExposureClass::Exposed, confidence);
    // A check of a kind the packet does not name is not known to be weak.
    if strength == OracleStrength::Weak {
        finding.confidence_basis = vec![ConfidenceCap::OracleBelowStrong];
    }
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
    finding.related_tests = vec![related(site, test, None)];
    finding
}

/// One finding for everything ripr did not decide or did not put forward, so
/// that a short report never reads as a clean one.
fn remainder_finding(
    withheld: &[&&Site],
    unknown: &[&Site],
    limits: &[Undecided],
) -> Option<Finding> {
    let place = |site: &Site| place_text(&site.file, site.change.line);
    let mut evidence = Vec::new();
    if !withheld.is_empty() {
        let places: Vec<String> = withheld.iter().map(|site| place(site)).collect();
        evidence.push(format!(
            "{}: {}",
            withheld_text(withheld.len()),
            listed(&places)
        ));
    }
    let mut reasons: BTreeMap<&str, BTreeSet<(&Path, usize)>> = BTreeMap::new();
    for site in unknown {
        let reason = if is_wording(site.change) {
            "only the text of a message changed, and no test pins it"
        } else {
            match site.change.verdict {
                Verdict::Observed => "a test notices it, but ripr could not name which one",
                _ => reason_text(&site.change.reason),
            }
        };
        reasons
            .entry(reason)
            .or_default()
            .insert((&site.file, site.change.line));
    }
    for limit in limits {
        reasons
            .entry(reason_text(&limit.kind))
            .or_default()
            .insert((&limit.file, limit.line));
    }
    evidence.extend(reasons.iter().map(|(reason, places)| {
        let places: Vec<String> = places
            .iter()
            .map(|(file, line)| place_text(file, *line))
            .collect();
        format!("not decided, {reason}: {}", listed(&places))
    }));
    if evidence.is_empty() {
        return None;
    }
    evidence.extend(
        withheld
            .iter()
            .map(|site| format!("{COUNTED_GAP_PREFIX}{}", site.gap.id)),
    );
    evidence.extend(
        unknown
            .iter()
            .map(|site| format!("{UNDECIDED_GAP_PREFIX}{}", site.gap.id)),
    );
    let anchor = unknown
        .first()
        .copied()
        .or(withheld.first().map(|site| **site));
    let (file, line, column) = match anchor {
        Some(site) => (site.file.clone(), site.change.line, site.change.column),
        None => {
            let limit = limits.first()?;
            (limit.file.clone(), limit.line.max(1), 1)
        }
    };
    // One line can be undecided for two reasons; it is one place.
    let open: BTreeSet<(&PathBuf, usize)> = unknown
        .iter()
        .map(|site| (&site.file, site.change.line))
        .chain(limits.iter().map(|limit| (&limit.file, limit.line)))
        .collect();
    let whole_files = open.iter().filter(|(_, line)| *line == 0).count();
    let places = open.len() - whole_files;
    let mut parts = Vec::new();
    if places > 0 {
        parts.push(counted(places, "changed place", "changed places"));
    }
    if whole_files > 0 {
        parts.push(counted(whole_files, "changed file", "changed files"));
    }
    let undecided = (!parts.is_empty())
        .then(|| format!("ripr could not decide {} in this diff", parts.join(" and ")));
    // Gaps left out of the list are part of the summary too, so that no
    // reader takes the short list for the whole.
    let missing = undecided
        .into_iter()
        .chain((!withheld.is_empty()).then(|| withheld_text(withheld.len())))
        .collect::<Vec<_>>()
        .join("; ");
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
    let step = if parts.is_empty() {
        "ripr lists two gaps at a time; close those first, or add tests for these places too."
    } else {
        "ripr did not decide these places; check that a test covers them."
    };
    finding.recommended_next_step = Some(step.to_string());
    Some(finding)
}

fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn withheld_text(count: usize) -> String {
    format!(
        "{}, not listed as {}",
        counted(count, "more possible gap", "more possible gaps"),
        if count == 1 { "a finding" } else { "findings" }
    )
}

/// The canonical limit, when one alone explains every file left out.
fn shared_limit_kind(limits: &[Undecided]) -> Option<StaticLimitKind> {
    let kind = |name: &str| match name {
        "go_cgo_boundary" => Some(StaticLimitKind::GoCgoBoundary),
        "go_excluded_by_context" => Some(StaticLimitKind::GoExcludedByContext),
        "go_module_not_found" | "go_package_unresolved" => {
            Some(StaticLimitKind::GoModuleGraphUnresolved)
        }
        "go_package_does_not_parse" => Some(StaticLimitKind::UnsupportedSyntax),
        _ => None,
    };
    let first = kind(&limits.first()?.kind)?;
    limits
        .iter()
        .all(|limit| kind(&limit.kind) == Some(first))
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

pub(super) fn reason_text(kind: &str) -> &'static str {
    match kind {
        "called_from_code_not_read" => {
            "a test may reach it through a call that could not be resolved"
        }
        "change_not_evaluated" | "go_change_not_evaluated" => {
            "this kind of change is not compared yet"
        }
        "budget" => "the time or step limit was reached",
        "too_large_to_follow" => "a test that reaches it is too large to follow",
        "go_package_does_not_type_check" => {
            "a package of the module does not type-check in this build, so tests may be unable to run"
        }
        "go_import_cycle" => {
            "packages of the module import each other in a cycle, so tests may be unable to run"
        }
        "changes_act_together" => {
            "several changes act together, so one alone does not show what tests notice"
        }
        "go_dependency_missing" => "a module that a package needs is not in the module cache",
        "go_module_failed" => "the Go analysis of its module failed",
        "test_not_followed_exactly" => "a test that reaches it could not be followed exactly",
        "tests_in_another_module" => {
            "tests in another module of this repository may call this code, and they were not read"
        }
        "test_may_not_run" => "TestMain or a skip may stop the tests before they run",
        "test_fails_now" => "a test that reaches it fails with the new code",
        "tests_left_out_of_build" => {
            "tests that reach it are left out of this build by build tags or file names"
        }
        "input_value_unknown" => "a test input could not be worked out",
        "unknown_reference_written" => "a test writes through a value that could not be identified",
        "effect_not_followed" => "the effect of the change could not be followed to the checks",
        "new_function_effect" => "it is in a new function and no check clearly depends on it",
        "fuzz_corpus_not_read" => "a fuzz test that reaches it has saved inputs that are not read",
        "test_starts_a_program" => "a test starts another program, which may run the changed code",
        "tests_share_state" => "an earlier test may change what a later test sees",
        "unsupported_feature" => "the code uses a Go feature that is not followed",
        "may_be_equivalent" => "old and new code may do the same thing",
        "go_module_not_found" => "no go.mod was found for the file",
        "go_cgo_boundary" => "the file uses cgo",
        "go_excluded_by_context" => "build tags or the file name leave the file out of this build",
        "go_generated_source" => "the file is generated",
        "go_package_unresolved" => "`go list` does not name a package for the file",
        "go_package_does_not_parse" => "a file of the package does not parse",
        "go_previous_version_unparsed" => {
            "the previous version of the file could not be rebuilt from the diff"
        }
        _ => "the Go analysis left it open",
    }
}

fn related(site: &Site, test: &TestObservation, miss: Option<RelatedTestMiss>) -> RelatedTest {
    let name = if test.case.is_empty() {
        test.test.clone()
    } else {
        format!("{} ({})", test.test, test.case)
    };
    let relation = if test.direct {
        RelationReason::DirectOwnerCall
    } else {
        RelationReason::HelperOwnerCall
    };
    // A test that was followed into the change is certain to run the
    // function; one known only from the call graph is not.
    let confidence = if test.direct || test.reaches {
        relation.confidence()
    } else {
        RelationConfidence::Medium
    };
    let (oracle_kind, oracle_strength) = match (&miss, test.asserts) {
        (None, _) => check(test),
        (Some(_), true) => (OracleKind::Unknown, OracleStrength::Unknown),
        (Some(_), false) => (OracleKind::Unknown, OracleStrength::None),
    };
    // The packet has no source text of a check, only that there is one.
    let oracle = (miss.is_none() || test.asserts).then(|| {
        match test.check.as_str() {
            "exact_value" => "a check of the exact value",
            "error_identity" => "a check of which error it is",
            "error_exists" => "a check that there is an error, or none",
            "relation" => "a comparison that other values pass too",
            _ => "a check in this test",
        }
        .to_string()
    });
    RelatedTest {
        name,
        file: site.module.join(&test.file),
        line: test.line,
        oracle,
        oracle_kind,
        oracle_strength,
        relation_reason: Some(relation),
        relation_confidence: Some(confidence),
        miss,
        miss_support: None,
        role: RelatedTestRole::default(),
    }
}

/// The check that fails with the old behavior, graded as in Spec 0414's
/// oracle model. A check the packet does not name earns no grade.
fn check(test: &TestObservation) -> (OracleKind, OracleStrength) {
    match test.check.as_str() {
        "exact_value" => (OracleKind::ExactValue, OracleStrength::Strong),
        "error_identity" => (OracleKind::ExactErrorVariant, OracleStrength::Strong),
        "error_exists" => (OracleKind::BroadError, OracleStrength::Weak),
        "relation" => (OracleKind::RelationalCheck, OracleStrength::Weak),
        _ => (OracleKind::Unknown, OracleStrength::Unknown),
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

/// A test name for `owner` that the package does not use yet.
fn free_test_name(owner: &str, taken: &[String]) -> String {
    let plain = test_name_for(owner);
    let is_free = |name: &String| !taken.contains(name);
    if is_free(&plain) {
        return plain;
    }
    let changed = format!("{plain}Change");
    // One of these is free: there are more of them than names in use.
    std::iter::once(changed.clone())
        .chain((2..=taken.len() + 1).map(|number| format!("{changed}{number}")))
        .find(is_free)
        .unwrap_or(changed)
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
    finding.owner_kind = match change.owner_kind.as_str() {
        "function" => Some(OwnerKind::Function),
        "method" => Some(OwnerKind::Method),
        // A package variable: the shared vocabulary has no word for it.
        _ => None,
    };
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
