use crate::domain::{Finding, MISSING_DISCRIMINATOR_VALUE_PREFIX};
use crate::output::path::display_path;
use crate::output::preview_actionability::{
    is_preview_actionability_evidence_line, is_preview_actionability_missing_summary,
};

/// #4320: the human evidence window shows at most this many related tests per
/// finding (`--format json` carries more plus `related_tests_total`). Number of
/// reaching tests is core exposure evidence, so a window that does not say it
/// is a window reads as the whole evidence.
pub(super) const MAX_RELATED_TESTS_SHOWN: usize = 5;

/// #4320: the human evidence window shows at most this many observed values
/// per finding (`--format json` keeps its own ranked 32-value window and
/// discloses the pre-cap count as `observed_values_total`). Observed values
/// are the raw material for writing the missing-discriminator test, so an
/// unmarked cap can hide the one boundary value the reader needs.
const MAX_OBSERVED_VALUES_SHOWN: usize = 8;

/// #7476: which wording the evidence-window truncation pointers use for the
/// fuller machine-readable list. `ripr check` accepts `--format json`, so its
/// pointer names the flag; `ripr explain` rejects that flag, so its pointer
/// names check in prose instead of a command the reader cannot run there.
/// The wording is selected while the lines are built, so quoted source
/// fragments and evidence text are never rewritten after rendering.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum JsonPointerWording {
    /// `ripr check` / `human-full`: the pointer names the accepted flag.
    CheckFlag,
    /// `ripr explain`: the pointer names `ripr check` as prose, so a
    /// printed-command paste does not try to run it under explain.
    ExplainNamesCheck,
}

/// Exact producer facts accompany the existing display projection. Window
/// disclosures stay local. Serialization is used only by CLI sharing; legacy
/// rendering does not pay for a second projection or serialized finding copies.
#[derive(serde::Serialize)]
enum EvidenceSource<'a> {
    Stage(&'static str, &'a crate::domain::StageEvidence),
    Discriminator(
        &'a crate::domain::StageEvidence,
        &'a crate::domain::ExposureClass,
        &'a [crate::domain::MissingDiscriminatorFact],
    ),
    Flow(&'a crate::domain::FlowSinkFact),
    Related(
        &'a crate::domain::RelatedTest,
        &'a [crate::domain::MissingDiscriminatorFact],
    ),
    Value(&'a crate::domain::ValueFact),
    Literal(&'a str),
    Window,
}

pub(super) struct EvidenceEntry {
    pub text: String,
    pub key: Option<Vec<u8>>,
}

/// The producer's fixed class-limitation sentence for `propagation_unknown`
/// (`analysis/classify/decision.rs`), which names an "observable sink". The
/// JSON `missing` list keeps that sentence byte-for-byte; the human surfaces
/// say the same thing without the internal noun (#10691).
pub(crate) const PROPAGATION_UNKNOWN_PRODUCER_SENTENCE: &str =
    "No clear propagation path from changed behavior to an observable sink";

/// Fixed producer phrases that name internal nouns (probe, observable sink).
/// The producers keep them byte-for-byte for JSON and receipts; the human
/// surfaces substitute plain words (#10691). A display mapping only: it
/// decides nothing, and text containing none of these phrases is unchanged.
const PLAIN_PHRASES: &[(&str, &str)] = &[
    (
        PROPAGATION_UNKNOWN_PRODUCER_SENTENCE,
        "ripr could not follow the changed value to something a test can check (a return value or side effect)",
    ),
    (
        "no assertion text references this probe's changed expression",
        "no assertion text references the changed expression",
    ),
    (
        "not mapped to a high-confidence probe family",
        "not mapped to a high-confidence change type",
    ),
    (
        "owner, related-test, oracle, and probe evidence",
        "owner, related-test, oracle, and changed-behavior evidence",
    ),
];

/// The classifier's fixed "nothing strong enough notices this" entry. JSON
/// `missing`, `--format human-full` and the matching keys in this module keep
/// its wording byte-for-byte; the default human lines say the same thing with
/// the plain word for what a test supplies. Applied only where the default
/// digest and the Hidden list print a `missing` entry.
const STRONG_DISCRIMINATOR_ENTRY: &str = "No strong discriminator was detected";
const STRONG_ASSERTION_ENTRY: &str = "No strong assertion was detected";
/// The error-path family's entry, plain-worded the same way.
const ERROR_VARIANT_DISCRIMINATOR_ENTRY: &str = "No exact error variant discriminator was detected";
const ERROR_VARIANT_ASSERTION_ENTRY: &str = "No assertion of the exact error variant was detected";

/// Other fixed classifier and adapter phrases that name the internal noun
/// "discriminator" (#11619). JSON `missing` and `--format human-full` keep
/// them byte-for-byte; the default digest and Hidden list say what a test
/// would assert instead. A display mapping only: it decides nothing.
const PLAIN_MISSING_PHRASES: &[(&str, &str)] = &[
    (STRONG_DISCRIMINATOR_ENTRY, STRONG_ASSERTION_ENTRY),
    (
        ERROR_VARIANT_DISCRIMINATOR_ENTRY,
        ERROR_VARIANT_ASSERTION_ENTRY,
    ),
    (
        "an exact-value assertion for the changed discriminator",
        "an exact-value assertion for the changed value",
    ),
    (
        "already observes the changed discriminator",
        "already checks the changed value",
    ),
    (
        "generated cases include the changed discriminator",
        "generated cases include the changed value",
    ),
];

pub(crate) fn plain_default_missing(text: &str) -> String {
    let mut plain = text.to_string();
    for (internal, replacement) in PLAIN_MISSING_PHRASES {
        if plain.contains(internal) {
            plain = plain.replace(internal, replacement);
        }
    }
    plain
}

/// The next-step phrases `exact_oracle_gap_next_step` uses when a related test
/// already carries an admitted exact assertion.
const EXACT_ASSERTION_PRESENT_PHRASES: [&str; 2] = [
    "already has an exact assertion",
    "already asserts an exact value",
];

/// The phrase of the `asserted_error_next_step` step (#15274): a related test
/// asserts exactly the changed error, so "No assertion of the exact error
/// variant was detected" would contradict it. The older steps above ask for
/// another input's exact error, which that line does not contradict.
const CHANGED_ERROR_ASSERTED_PHRASE: &str = "which this line returns, but ripr could not confirm";
/// #20742: a related test asserts an exact error of the changed variant, so
/// neither "no assertion of the exact error" nor "no strong assertion" holds.
const CHANGED_VARIANT_ASSERTED_PHRASE: &str =
    "error, but ripr could not confirm that the changed line returned it";

/// The banned snake_case state tokens (#10697). A classifier may lead a
/// `missing` entry with one as a label (`propagation_unknown: changed value
/// sinks ...`). JSON `missing` and `human-full` keep that label byte-for-byte;
/// the default human line drops it and keeps the prose that follows, the same
/// way [`plain_probe_family`] maps the catch-all family to `unclear`.
const STATE_TOKEN_PREFIXES: [&str; 6] = [
    "weakly_exposed: ",
    "reachable_unrevealed: ",
    "no_static_path: ",
    "infection_unknown: ",
    "propagation_unknown: ",
    "static_unknown: ",
];

/// Drop a leading `<state token>: ` label from a default human line. Only the
/// exact token-plus-separator form is rewritten; any other text is unchanged.
fn strip_state_token_prefix(text: &str) -> &str {
    for prefix in STATE_TOKEN_PREFIXES {
        if let Some(rest) = text.strip_prefix(prefix) {
            return rest;
        }
    }
    text
}

/// #13037: [`plain_default_missing`] for one finding. When the finding's own
/// next step says a related test already has an exact assertion, "No strong
/// assertion was detected" would contradict it, so the default line says what
/// is actually missing: the link from that assertion to the changed value.
/// JSON `missing` and `human-full` keep the classifier wording byte-for-byte.
pub(crate) fn plain_default_missing_for(finding: &crate::domain::Finding, text: &str) -> String {
    let text = strip_state_token_prefix(text);
    let exact_assertion_present = finding
        .recommended_next_step
        .as_deref()
        .is_some_and(|step| {
            EXACT_ASSERTION_PRESENT_PHRASES
                .iter()
                .any(|phrase| step.contains(phrase))
        });
    let changed_error_asserted = finding
        .recommended_next_step
        .as_deref()
        .is_some_and(|step| step.contains(CHANGED_ERROR_ASSERTED_PHRASE));
    let changed_variant_asserted = finding
        .recommended_next_step
        .as_deref()
        .is_some_and(|step| step.contains(CHANGED_VARIANT_ASSERTED_PHRASE));
    for (contradicted, entry) in [
        (
            exact_assertion_present || changed_variant_asserted,
            STRONG_DISCRIMINATOR_ENTRY,
        ),
        (
            changed_error_asserted || changed_variant_asserted,
            ERROR_VARIANT_DISCRIMINATOR_ENTRY,
        ),
    ] {
        if contradicted && text.contains(entry) {
            return text.replace(entry, "No assertion was tied to the changed value");
        }
    }
    plain_default_missing(text)
}

/// The change-type token the default human lists print after `kind:`. Every
/// family keeps its stable snake_case spelling except the catch-all, whose
/// raw token is the banned state word; JSON and `human-full` keep it.
pub(crate) fn plain_probe_family(family: &crate::domain::ProbeFamily) -> &'static str {
    match family {
        crate::domain::ProbeFamily::StaticUnknown => "unclear",
        other => other.as_str(),
    }
}

pub(crate) fn plain_internal_wording(text: &str) -> String {
    let mut plain = text.to_string();
    for (internal, replacement) in PLAIN_PHRASES {
        if plain.contains(internal) {
            plain = plain.replace(internal, replacement);
        }
    }
    plain_static_limit_labels(&plain)
}

/// The producer prefix that names a Python static limitation by its wire
/// token (`Static limit `missing_import_graph`: ...`).
const STATIC_LIMIT_LABEL_PREFIX: &str = "Static limit `";

/// Plain words for a static-limitation wire token in human text. JSON
/// `static_limit_kind`, `missing` and `evidence` keep the token; a reader of
/// `ripr check` gets what ripr could not see instead of a snake_case code.
/// Tokens without an entry fall back to their words with spaces.
pub(crate) fn plain_static_limit(token: &str) -> String {
    let plain = match token {
        "dynamic_dispatch" => "call target chosen at run time",
        "metaprogramming" => "code generated at run time",
        "missing_import_graph" => "imports not followed",
        "decorator_indirection" => "a decorator or framework wrapper in between",
        "test_activation_unresolved" => "a skip mark or collection setting on the test",
        "dynamic_route_registration" => "route registered at run time",
        "mocked_module" => "a test mocks or replaces the module",
        "opaque_custom_assertion_helper" => "a custom assertion helper ripr cannot read",
        "property_based_test" => "test inputs generated at run time",
        "unresolved_pytest_fixture" => "a pytest fixture ripr cannot read",
        "unsupported_syntax" => "syntax ripr does not model",
        // Not a `StaticLimitKind`: the Python caller walk names its own limit.
        "python_transitive_reach_unresolved" => "call chain from the tests not followed",
        other => return other.replace('_', " "),
    };
    plain.to_string()
}

/// Rewrite each `Static limit `token`` producer label to `Analysis limit
/// (plain words)`. Display only: the text after the label is unchanged.
fn plain_static_limit_labels(text: &str) -> String {
    if !text.contains(STATIC_LIMIT_LABEL_PREFIX) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(STATIC_LIMIT_LABEL_PREFIX) {
        let after = &rest[start + STATIC_LIMIT_LABEL_PREFIX.len()..];
        let Some(end) = after.find('`') else {
            break;
        };
        let token = &after[..end];
        if token.is_empty()
            || !token
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
        {
            out.push_str(&rest[..start + STATIC_LIMIT_LABEL_PREFIX.len()]);
            rest = after;
            continue;
        }
        out.push_str(&rest[..start]);
        out.push_str(&format!("Analysis limit ({})", plain_static_limit(token)));
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Render-only plain wording for a repair-route stop condition (#12214).
///
/// The Python producer states "the missing discriminator" in its stop
/// conditions; that exact string is part of the JSON and agent contract and
/// stays byte-identical there. Editor text (hover, code-action packet, test
/// skeleton comment) shows the glossary word instead. Only the one known
/// producer form is rewritten; any other condition passes through unchanged.
pub(crate) fn plain_stop_condition(text: &str) -> String {
    const PYTHON_AMBIGUOUS: &str =
        "Stop if the expected value for the missing discriminator is ambiguous.";
    if text == PYTHON_AMBIGUOUS {
        return "Stop if the expected value for the missing check is ambiguous.".to_string();
    }
    text.to_string()
}

/// Render-only plain wording for repair-card steps and next-action stops (#12214).
///
/// Producers in `output/python_repair_card.rs` and `app/repair_card.rs` keep
/// the internal nouns for JSON, SARIF and agent DTOs. Human card surfaces
/// substitute the glossary words (`spot`, `missing check`) on known producer
/// phrases only; command spellings such as `--seam-id` stay unchanged.
pub(crate) fn plain_repair_card_user_wording(text: &str) -> String {
    let mut plain = plain_stop_condition(text);
    const REPLACEMENTS: &[(&str, &str)] = &[
        (
            "no finding names this seam in the current analysis",
            "no finding names this spot in the current analysis",
        ),
        (
            "repair-packet eligibility for this seam",
            "repair-packet eligibility for this spot",
        ),
        (
            "repair readiness for this seam",
            "repair readiness for this spot",
        ),
        (
            "but the seam is repair-ready",
            "but the spot is repair-ready",
        ),
        ("printed for this seam", "printed for this spot"),
    ];
    for (internal, replacement) in REPLACEMENTS {
        if plain.contains(internal) {
            plain = plain.replace(internal, replacement);
        }
    }
    plain
}

/// #9244: the producer's reveal-stage summaries carry the machine marker
/// `observation_unverified`, which consumers of the stage summary in JSON key
/// on. The human window already says the same thing in words ("Discriminator
/// unconfirmed: ..."), so it drops the marker. The JSON stage summary is
/// untouched.
///
/// Only the producer-appended forms are recognized, each at its fixed
/// position; no substring or token scanning is done, so source text the
/// summary embeds (identifiers, quoted literals, backticks of any parity) is
/// never modified. The forms are the ones the producers emit:
/// - the trailing ` (observation_unverified)` suffix (Rust reveal stage and
///   classifier evidence);
/// - the Python adapter's fixed `... not observed (observation_unverified). `
///   sentence and its fixed `... unexecuted (observation_unverified). Add a
///   test input ...` tail;
/// - the TypeScript adapter's exact strong-oracle-no-flow summary.
pub(crate) fn plain_observation_wording(text: &str) -> String {
    const MARKER: &str = " (observation_unverified)";
    const PYTHON_PREFIX: &str = "A strong Python oracle reaches `";
    const PYTHON_METHOD_CALL: &str =
        "so the edited value is not observed (observation_unverified). ";
    const PYTHON_UNEXECUTED_TAIL: &str =
        " (observation_unverified). Add a test input that satisfies the guarding condition.";
    const TYPESCRIPT_NO_FLOW: &str = "TypeScript preview adapter: strong oracle found but no assertion's observed_expression flows from the changed sub-expression; observation_unverified — discriminate unknown.";
    if let Some(head) = text.strip_suffix(MARKER) {
        return head.to_string();
    }
    if text == TYPESCRIPT_NO_FLOW {
        return TYPESCRIPT_NO_FLOW
            .replace("observation_unverified", "the observation is unconfirmed");
    }
    if text.starts_with(PYTHON_PREFIX) {
        if let Some(head) = text.strip_suffix(PYTHON_UNEXECUTED_TAIL) {
            return format!("{head}. Add a test input that satisfies the guarding condition.");
        }
        return text.replacen(
            PYTHON_METHOD_CALL,
            "so the edited value is not observed. ",
            1,
        );
    }
    text.to_string()
}

pub(super) fn evidence_path_lines(finding: &Finding, wording: JsonPointerWording) -> Vec<String> {
    evidence_path_lines_with_files(finding, wording, None)
}

/// The files of the source values a finding's block shows, in value order.
/// `None` when the run recorded no unambiguous files for this finding.
pub(crate) fn shown_value_files<'a>(
    origins: &'a crate::value_origins::ValueOrigins,
    finding: &Finding,
) -> Option<Vec<Option<&'a std::path::Path>>> {
    origins.leading_files(finding, MAX_OBSERVED_VALUES_SHOWN)
}

/// `files` holds one entry per shown source value, from [`shown_value_files`].
pub(super) fn evidence_path_lines_with_files(
    finding: &Finding,
    wording: JsonPointerWording,
    files: Option<&[Option<&std::path::Path>]>,
) -> Vec<String> {
    evidence_path(finding, wording, files, |text, _| text)
}
pub(super) fn evidence_path_entries(
    finding: &Finding,
    with_keys: bool,
    files: Option<&[Option<&std::path::Path>]>,
) -> Vec<EvidenceEntry> {
    evidence_path(
        finding,
        JsonPointerWording::CheckFlag,
        files,
        |text, source| {
            // Multi-line literals retain their existing rendering locally and cannot
            // forge a catalogue definition or generated reference.
            let key = if !with_keys
                || matches!(source, EvidenceSource::Window)
                || text.contains(['\n', '\r'])
            {
                None
            } else {
                serde_json::to_vec(&(source, &text)).ok()
            };
            EvidenceEntry { text, key }
        },
    )
}

fn evidence_path<T>(
    finding: &Finding,
    wording: JsonPointerWording,
    files: Option<&[Option<&std::path::Path>]>,
    mut project: impl FnMut(String, EvidenceSource<'_>) -> T,
) -> Vec<T> {
    let mut lines = vec![
        project(
            format!(
                "reach {}: {}",
                finding.ripr.reach.state.as_str(),
                finding.ripr.reach.summary
            ),
            EvidenceSource::Stage("reach", &finding.ripr.reach),
        ),
        project(
            format!(
                "infection {}: {}",
                finding.ripr.infect.state.as_str(),
                finding.ripr.infect.summary
            ),
            EvidenceSource::Stage("infection", &finding.ripr.infect),
        ),
        project(
            format!(
                "propagation {}: {}",
                finding.ripr.propagate.state.as_str(),
                finding.ripr.propagate.summary
            ),
            EvidenceSource::Stage("propagation", &finding.ripr.propagate),
        ),
        project(
            format!(
                "observation {}: {}",
                finding.ripr.reveal.observe.state.as_str(),
                plain_observation_wording(&finding.ripr.reveal.observe.summary)
            ),
            EvidenceSource::Stage("observation", &finding.ripr.reveal.observe),
        ),
        project(
            crate::output::discriminator_line::discriminator_evidence_line_with_summary(
                finding,
                &plain_observation_wording(&finding.ripr.reveal.discriminate.summary),
            ),
            EvidenceSource::Discriminator(
                &finding.ripr.reveal.discriminate,
                &finding.class,
                &finding.activation.missing_discriminators,
            ),
        ),
    ];

    for sink in &finding.flow_sinks {
        let mut line = crate::output::flow_sink_line::flow_sink_evidence_line(sink);
        // #8744: `unknown sink` is the one unglossed internal term in the
        // explain vocabulary; the human window states its meaning beside the
        // row instead of leaving the consumer to guess whether it is a ripr
        // limit, a code property, or an instruction.
        if let Some(meaning) = crate::output::flow_sink_line::flow_sink_kind_meaning(&sink.kind) {
            line.push_str(" — ");
            line.push_str(meaning);
        }
        lines.push(project(line, EvidenceSource::Flow(sink)));
    }

    // A test judged by several retained assertion rows used to repeat its
    // miss sentence once per row, so the explain context carried the same
    // sentence N times (agent-efficiency study, Nov 2-4: the observation
    // hedge appeared 8x across 4 tests). The first row of a test states
    // `<label>: <reason>`; later rows of the same test keep the label alone —
    // the reason is one fact about one test. Distinct reasons per row stay,
    // and `ripr explain`'s verdict block references the row instead of
    // re-stating any of this. In `explain`, a test whose reason is the one the
    // row directly above states points at it (#20589); `human-full` keeps the
    // sentence per test.
    let mut stated_reasons: std::collections::BTreeMap<(String, usize, String), Vec<String>> =
        std::collections::BTreeMap::new();
    let full_reason = |test: &crate::domain::RelatedTest| -> Option<String> {
        crate::output::related_test_miss::related_test_miss_reason(test, &finding.probe.family).map(
            |why| {
                let label = crate::output::related_test_miss::related_test_miss_label(test);
                format!("{label}: {why}")
            },
        )
    };
    let mut reason_text = |index: usize, test: &crate::domain::RelatedTest| -> Option<String> {
        let reason = full_reason(test)?;
        let key = (
            test.file.to_string_lossy().into_owned(),
            test.line,
            test.name.clone(),
        );
        let label = crate::output::related_test_miss::related_test_miss_label(test);
        let stated = stated_reasons.entry(key).or_default();
        if stated.contains(&reason) {
            return Some(label.to_string());
        }
        stated.push(reason.clone());
        let row_above = index
            .checked_sub(1)
            .and_then(|above| finding.related_tests.get(above));
        if wording == JsonPointerWording::ExplainNamesCheck
            && row_above.and_then(full_reason).as_ref() == Some(&reason)
        {
            return Some(format!("{label}: same reason as above"));
        }
        Some(reason)
    };
    for (index, test) in finding
        .related_tests
        .iter()
        .take(MAX_RELATED_TESTS_SHOWN)
        .enumerate()
    {
        let why = reason_text(index, test);
        if let Some(why) = why.as_deref().filter(|_| test.is_examined_only()) {
            // #5344: an examined test with no matched oracle says why it
            // misses, then shows the assertion it was judged by, so the
            // claim can be checked in the source.
            let mut line = format!(
                "related test {}:{} {} {why}",
                crate::output::path::prose_path_text(&display_path(&test.file)),
                test.line,
                crate::output::path::prose_path_text(&test.name),
            );
            if let Some(oracle) = &test.oracle {
                line.push_str(&format!(
                    "; checked `{}`",
                    crate::output::related_test_miss::checked_assertion_text(oracle)
                ));
            }
            lines.push(project(
                line,
                EvidenceSource::Related(
                    test,
                    match test.miss {
                        Some(
                            crate::domain::RelatedTestMiss::MissingInput
                            | crate::domain::RelatedTestMiss::MissingExactAssertion,
                        ) => &finding.activation.missing_discriminators,
                        _ => &[],
                    },
                ),
            ));
            continue;
        }
        let mut line = format!(
            "related test {}:{} {} uses {}",
            crate::output::path::prose_path_text(&display_path(&test.file)),
            test.line,
            crate::output::path::prose_path_text(&test.name),
            crate::output::related_test_miss::oracle_projection(
                &test.oracle_strength,
                &test.oracle_kind,
                test.oracle.is_some()
            )
        );
        if let Some(oracle) = &test.oracle {
            line.push_str(&format!(
                ": {}",
                crate::output::related_test_miss::single_line_evidence_text(oracle)
            ));
        }
        // A matched row keeps its oracle projection and adds the reason it
        // still misses, so the oracle kind and strength stay readable.
        if let Some(why) = why {
            let kept = line.trim_end_matches(';').len();
            line.truncate(kept);
            line.push_str(&format!("; {why}"));
        }
        lines.push(project(
            line,
            EvidenceSource::Related(
                test,
                match test.miss {
                    Some(
                        crate::domain::RelatedTestMiss::MissingInput
                        | crate::domain::RelatedTestMiss::MissingExactAssertion,
                    ) => &finding.activation.missing_discriminators,
                    _ => &[],
                },
            ),
        ));
    }
    let related_tests_total = finding.related_tests_total();
    let related_tests_shown = finding.related_tests.len().min(MAX_RELATED_TESTS_SHOWN);
    if related_tests_total > related_tests_shown {
        let kept = finding.related_tests.len();
        let json_pointer = if kept > related_tests_shown {
            match wording {
                JsonPointerWording::CheckFlag => "; more in --format json",
                // #18348: `explain` lists every kept row under "Why this
                // verdict" below, so point there rather than at check JSON.
                // When ripr kept fewer rows than it matched, only the kept
                // ones are listed there, so say so. No count: these are
                // assertion rows, and Why this verdict groups them by test.
                JsonPointerWording::ExplainNamesCheck if kept == related_tests_total => {
                    "; the rest are under Why this verdict"
                }
                JsonPointerWording::ExplainNamesCheck => {
                    "; the rest ripr kept are under Why this verdict"
                }
            }
        } else {
            ""
        };
        lines.push(project(format!(
            "related tests (showing {related_tests_shown} of {related_tests_total}{json_pointer})"
        ), EvidenceSource::Window));
    }

    let observed_values_total = finding.activation.observed_values.len();
    let shown_values = finding
        .activation
        .observed_values
        .iter()
        .take(MAX_OBSERVED_VALUES_SHOWN)
        .collect::<Vec<_>>();
    // #8389: a bare `at line N` is only ambiguous when the shown window mixes
    // facts from more than one test file; then each line names its file.
    let files = files.unwrap_or_default();
    let name_files = files
        .iter()
        .flatten()
        .collect::<std::collections::BTreeSet<_>>()
        .len()
        > 1;
    // #15421: `ripr explain` prints the Weakness reason's `observed <name>
    // values: ...` right below, so a function-argument row it already lists is
    // the same fact twice. Skipped only in explain wording and only while the
    // window is not truncated, so `showing N of M` stays true.
    let skip_restated = wording == JsonPointerWording::ExplainNamesCheck
        && observed_values_total <= MAX_OBSERVED_VALUES_SHOWN;
    // A skipped row still counts as a source-value row for the literal
    // evidence fallback below, so dropping it never brings the literals back.
    let mut skipped_restated = false;
    let mut rows: Vec<(&crate::domain::ValueFact, Option<&std::path::Path>)> = Vec::new();
    for (index, value) in shown_values.into_iter().enumerate() {
        if skip_restated
            && value_restated_by_discriminator(value, &finding.activation.missing_discriminators)
        {
            skipped_restated = true;
            continue;
        }
        let file = files.get(index).copied().flatten().filter(|_| name_files);
        rows.push((value, file));
    }
    if wording == JsonPointerWording::ExplainNamesCheck {
        // #20589: `explain` prints one row per kind of value and test file.
        for group in crate::output::observed_values::by_context_and_file(&rows) {
            lines.push(project(
                crate::output::observed_values::human_source_values_line(&group),
                EvidenceSource::Window,
            ));
        }
    } else {
        for (value, file) in rows {
            lines.push(project(
                crate::output::observed_values::source_value_evidence_line_with_file(value, file),
                EvidenceSource::Value(value),
            ));
        }
    }
    if observed_values_total > MAX_OBSERVED_VALUES_SHOWN {
        // #4320 review: the pointer must not promise more than the target
        // carries. `--format json` holds every value only up to its own
        // ranked cap of 32; beyond that, both formats are windows and the
        // wording says so instead of claiming a full list.
        let json_cap = crate::output::observed_values::MAX_OBSERVED_VALUES_PER_FINDING;
        let json_window = match wording {
            JsonPointerWording::CheckFlag => {
                if observed_values_total > json_cap {
                    format!("--format json keeps a ranked {json_cap}")
                } else {
                    "full list in --format json".to_string()
                }
            }
            JsonPointerWording::ExplainNamesCheck => {
                if observed_values_total > json_cap {
                    format!("ripr check, using its JSON format, keeps a ranked {json_cap}")
                } else {
                    "full list via ripr check, using its JSON format".to_string()
                }
            }
        };
        lines.push(project(format!(
            "source values (showing {MAX_OBSERVED_VALUES_SHOWN} of {observed_values_total} read from related tests; {json_window})"
        ), EvidenceSource::Window));
    }

    if lines.len() == 5 && !skipped_restated && !finding.evidence.is_empty() {
        lines.extend(
            finding
                .evidence
                .iter()
                .filter(|line| !is_preview_actionability_evidence_line(line))
                .map(|line| project(limitation_row(line), EvidenceSource::Literal(line))),
        );
    } else if let Some(line) = finding
        .evidence
        .iter()
        .find(|line| line.starts_with(crate::domain::ASSERTION_NOT_CREDITED_PREFIX))
    {
        // #14038: the literal evidence is skipped once flow, related-test or
        // source-value rows exist, which also dropped the one line saying why
        // an assertion was not credited. The standard report prints it; keep
        // it here so the full report and `explain` name the same reason.
        // The note quotes source that can span lines; collapse it like the
        // standard report does so no continuation lands at column 0.
        let spelled = crate::output::next_step::with_names_on_one_line(
            std::path::Path::new("."),
            finding,
            line,
        );
        let collapsed = spelled.split_whitespace().collect::<Vec<_>>().join(" ");
        lines.push(project(collapsed, EvidenceSource::Literal(line)));
    }

    lines
}

/// An evidence entry as its row. A TypeScript limitation entry is one sentence
/// of ripr's own that quotes a file name or import specifier, so a line break
/// there is spelled (#17514). Other entries can quote multi-line source.
fn limitation_row(line: &str) -> String {
    if line.starts_with("typescript_limitation_sample: ")
        || line.starts_with("typescript_limitation_why: ")
    {
        crate::output::path::prose_path_text(line)
    } else {
        line.to_string()
    }
}

/// Whether a missing-discriminator reason already lists this function-argument
/// fact as `observed <name> values: ..., <value>`. The fact's `name = value`
/// spelling is the typed ValueFact value; the reason is the producer's prose,
/// which carries no typed observed-value list, so only its fixed
/// `observed <name> values:` segment is read, up to the next `;`.
fn value_restated_by_discriminator(
    fact: &crate::domain::ValueFact,
    discriminators: &[crate::domain::MissingDiscriminatorFact],
) -> bool {
    if fact.context != crate::domain::ValueContext::FunctionArgument {
        return false;
    }
    let Some((name, value)) = fact.value.split_once(" = ") else {
        return false;
    };
    let (name, value) = (name.trim(), value.trim());
    if name.is_empty() || value.is_empty() {
        return false;
    }
    let needle = format!("observed {name} values: ");
    discriminators.iter().any(|discriminator| {
        discriminator
            .reason
            .match_indices(&needle)
            .any(|(start, _)| {
                let rest = &discriminator.reason[start + needle.len()..];
                let segment = rest.split(';').next().unwrap_or(rest);
                segment
                    .trim_end_matches('.')
                    .split(", ")
                    .any(|item| item.trim() == value)
            })
    })
}

pub(super) fn weakness_lines(finding: &Finding) -> Vec<String> {
    let discriminator_values: Vec<&str> = finding
        .activation
        .missing_discriminators
        .iter()
        .map(|fact| fact.value.as_str())
        .collect();
    let mut lines = finding
        .missing
        .iter()
        .filter(|missing| {
            !is_duplicate_discriminator_missing(missing, &discriminator_values)
                && !is_preview_actionability_missing_summary(missing)
                && !restates_no_static_path_evidence(finding, missing)
        })
        // #9929: the Python adapter's reason text carries the producer marker
        // `(observation_unverified)`; the human list drops it, JSON `missing`
        // keeps it.
        .map(|missing| plain_internal_wording(&plain_observation_wording(missing)))
        .collect::<Vec<_>>();
    // #11926: only the `missing` sentences present before this loop can state a
    // discriminator; bullets this loop pushes must never suppress a later one.
    let stated = lines.len();
    for discriminator in &finding.activation.missing_discriminators {
        // The Python adapter's `missing` sentence already carries the
        // discriminator's reason (and its observed values). Restating it on a
        // second bullet prints the same facts twice, so the bullet is dropped
        // when one of those sentences contains the full reason and the value
        // as a whole token (`n == 1` is not found inside `n == 10`). JSON
        // `missing` and `missing_discriminators` are unchanged.
        if !discriminator.reason.is_empty()
            && !discriminator.value.is_empty()
            && lines[..stated].iter().any(|line| {
                line.contains(discriminator.reason.as_str())
                    && contains_whole_token(line, discriminator.value.as_str())
            })
        {
            continue;
        }
        lines.push(format!(
            "missing discriminator {}: {}",
            discriminator.value, discriminator.reason
        ));
    }
    lines
}

/// Whether `needle` occurs in `haystack` not flanked by identifier characters,
/// so `n == 1` does not match inside `n == 10`.
fn contains_whole_token(haystack: &str, needle: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    haystack.match_indices(needle).any(|(start, matched)| {
        let before = haystack[..start].chars().next_back();
        let after = haystack[start + matched.len()..].chars().next();
        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

/// Whether a `missing` entry only restates a stage line the Evidence block
/// already prints for this finding. A `no_static_path` finding carries three
/// generic entries ("No static test path reaches the changed owner", "No
/// relevant oracle was detected", "No strong discriminator was detected"),
/// and its Evidence block says `reach no`, `observation no` and
/// `discriminator no` in the same words, so listing them again reads one fact
/// (no test reaches this code) as several problems (#9033). An entry is
/// dropped only while its own stage reads `no`; any other stage state keeps
/// the entry. The entries stay in the JSON `missing` list, and a distinct
/// entry such as the missing boundary input is never dropped.
pub(super) fn restates_no_static_path_evidence(finding: &Finding, missing: &str) -> bool {
    if finding.class != crate::domain::ExposureClass::NoStaticPath {
        return false;
    }
    let stage = match missing {
        "No static test path reaches the changed owner" => &finding.ripr.reach,
        "No relevant oracle was detected" => &finding.ripr.reveal.observe,
        "No strong discriminator was detected" => &finding.ripr.reveal.discriminate,
        _ => return false,
    };
    stage.state == crate::domain::StageState::No
}

fn is_duplicate_discriminator_missing(missing: &str, discriminator_values: &[&str]) -> bool {
    let Some(value) = missing.strip_prefix(MISSING_DISCRIMINATOR_VALUE_PREFIX) else {
        return false;
    };
    discriminator_values.contains(&value)
}

#[cfg(test)]
mod tests;
