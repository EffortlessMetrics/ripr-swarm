use crate::analysis::ClassifiedSeam;
use crate::output::agent_seam_packets::{
    suggested_assertion_for_classified_seam, targeted_test_brief_for_classified_seam,
    targeted_test_brief_outline_for_classified_seam,
};
use crate::output::evidence_record::RepairStartVeto;
use crate::output::json::escape as json_escape;
use crate::output::path::{display_path, display_path_text};
use crate::output::pilot::commands::{PilotRepairIneligibilityReason, repair_ineligibility};
use std::path::Path;

/// Human text for a top seam with no repair target. The typed producer reason
/// (`recommended_test.reason`) stays in the JSON packets; people reading the
/// terminal or the brief get what it means for them instead (#4216 row 3).
/// `ripr agent repair` needs a test in the seam's own package, so a test that
/// reaches the seam from another crate is not a target.
pub(super) const NO_REPAIR_TARGET_FOCUSED_TEST: &str = "none: this seam has no test target that `ripr agent repair` can use (for example, the only tests are inline `#[cfg(test)]` in a file outside the test-surface paths, the only tests are in another crate, or static evidence names no exact discriminator), so it will not start a repair attempt here";

/// #17340: what the seam's repair route still lacks, in plain words, when that
/// and not only test placement is why no test can be shaped. Pilot used to
/// print only the generic placement example ("the only tests are inline
/// `#[cfg(test)]` ...") even on a crate whose `tests/` directory holds a
/// direct caller. `None` keeps that generic placement text.
pub(super) fn missing_route_evidence(entry: &ClassifiedSeam) -> Option<String> {
    plain_route_needs(
        &crate::analysis::repair_route::repair_packet_eligibility(entry)
            .readiness
            .missing_evidence,
    )
}

/// The first missing-evidence string the shared humanizer actually puts in
/// plain words, plus a note when a test location is missing as well. Only the
/// first is named, to keep the line short; `ripr explain` lists the rest. An
/// internal code it passes through unchanged (`safe test target`,
/// `producer-owned test symbol`, `new test proposal blocked: ...`) is never
/// printed: with nothing plain to name, the generic placement text stays. Pilot
/// ranks the whole repository, so "the changed ..." reads "the ...".
pub(super) fn plain_route_needs(missing: &[String]) -> Option<String> {
    let needed = missing.iter().find_map(|evidence| {
        if !fits_still_needs_line(evidence) {
            return None;
        }
        let plain = crate::analysis::repair_route::humanize_evidence(evidence);
        (plain != *evidence).then(|| plain.replace("the changed ", "the "))
    })?;
    let placement_missing = missing.iter().any(|evidence| {
        evidence == crate::analysis::repair_route::SAFE_TEST_TARGET_EVIDENCE
            || evidence.starts_with("new test proposal blocked")
    });
    Some(if placement_missing {
        format!("{needed}, and a test location it can use")
    } else {
        needed
    })
}

/// Whether the humanized phrase for `evidence` reads as the object of "it
/// still needs ...; add one by hand". The opaque stage ("code ripr cannot see
/// into ..."), the collection-contents check (a full sentence with its own
/// by-hand step) and an unconfirmed activation stage (what ripr could not
/// confirm, not what to add) do not, so they are skipped rather than spliced
/// in (#17340 review, #12257).
fn fits_still_needs_line(evidence: &str) -> bool {
    evidence != crate::analysis::repair_route::COLLECTION_CONTENTS_CHECK_EVIDENCE
        && evidence != "incomplete evidence stage: opaque"
        && evidence != crate::analysis::repair_route::UNCONFIRMED_ACTIVATION_EVIDENCE
}

/// The hand step that replaces a repair start when the top seam has no
/// repair target: a test in the seam's own crate. Never a pilot rerun, which
/// would only rank the same seam again.
pub(super) fn no_repair_target_hand_step(entry: &ClassifiedSeam) -> String {
    if unreached_program_entry(entry) {
        return format!(
            "if no test runs the program on it yet, add one under `tests/` that reaches {}:{} and checks the program's output or exit code, or move that code into a function and test it",
            display_path(entry.seam.file()),
            entry.seam.display_line()
        );
    }
    format!(
        "add a test for `{}` in the crate that owns {}",
        entry.seam.owner(),
        display_path(entry.seam.file())
    )
}

/// Whether configuration, not a missing target, is why pilot offers no repair
/// start for `entry` (#18941): the one gate's own reason, not a second check.
pub(super) fn configured_off_gap(entry: &ClassifiedSeam, gate: RepairStartVeto<'_>) -> bool {
    repair_ineligibility(entry, gate)
        .is_some_and(|gate| gate.reason == PilotRepairIneligibilityReason::ConfiguredOff)
}

/// Whether pilot withholds the start because `ripr check` finds no test path to
/// the changed code (#22136).
pub(super) fn no_test_path_gap(entry: &ClassifiedSeam, gate: RepairStartVeto<'_>) -> bool {
    repair_ineligibility(entry, gate)
        .is_some_and(|gate| gate.reason == PilotRepairIneligibilityReason::CheckFindsNoTestPath)
}

/// Plain words for [`no_test_path_gap`].
pub(super) const NO_TEST_PATH_START_NOTE: &str = "not available (`ripr check` does not confirm any test that reaches this changed code, so `ripr agent repair` will not start here); write a new test for it by hand";

/// Plain words for a gap whose repair start configuration turns off. The
/// reader can change the setting, so its key is named. The cause can be the
/// repository-wide `[severity.seams]` value or an override for the gap's
/// file or crate, and the note says so instead of guessing which.
///
/// Callers pass pilot-ranked seams only. Their classes are all visible in
/// agent results, so the policy's one other omission (a class that is never
/// an agent result) cannot be what [`configured_off_gap`] saw.
pub(super) fn configured_off_start_note(entry: &ClassifiedSeam) -> String {
    format!(
        "not available (`ripr.toml` turns this kind of gap off for agent results: `{}` under `[severity.seams]`, or an override for this file or crate, so `ripr agent repair` will not start here); add the test by hand, or change that setting and rerun `ripr pilot`",
        entry.class.as_str()
    )
}

pub(super) fn push_top_seam_json(
    out: &mut String,
    entry: &ClassifiedSeam,
    gate: RepairStartVeto<'_>,
) {
    out.push_str("    {\n");
    out.push_str(&format!(
        "      \"seam_id\": \"{}\",\n",
        json_escape(entry.seam.id().as_str())
    ));
    out.push_str(&format!(
        "      \"file\": \"{}\",\n",
        json_escape(&display_path(entry.seam.file()))
    ));
    out.push_str(&format!("      \"line\": {},\n", entry.seam.display_line()));
    out.push_str(&format!(
        "      \"kind\": \"{}\",\n",
        entry.seam.kind().as_str()
    ));
    out.push_str(&format!(
        "      \"owner\": \"{}\",\n",
        json_escape(entry.seam.owner())
    ));
    out.push_str(&format!(
        "      \"grip_class\": \"{}\",\n",
        entry.class.as_str()
    ));
    out.push_str(&format!(
        "      \"why\": \"{}\",\n",
        json_escape(&why_line(entry))
    ));
    out.push_str("      \"missing_discriminator\": ");
    if let Some(missing) = entry.evidence.missing_discriminators.first() {
        out.push_str(&format!(
            "{{\"value\": \"{}\", \"reason\": \"{}\"}}",
            json_escape(&missing.value),
            json_escape(&missing.reason)
        ));
    } else {
        out.push_str("null");
    }
    out.push_str(",\n");
    out.push_str(&format!(
        "      \"related_test_present\": {},\n",
        !entry.evidence.related_tests.is_empty()
    ));
    out.push_str(&format!(
        "      \"suggested_assertion_present\": {},\n",
        suggested_assertion_for_classified_seam(entry).is_some()
    ));
    out.push_str(&format!(
        "      \"targeted_test_brief\": \"{}\",\n",
        json_escape(&targeted_test_brief_for_classified_seam(entry))
    ));
    // #11977: whether pilot offers a repair start for this row, from the one
    // gate behind the offered route and the ranking, with its reason.
    match repair_ineligibility(entry, gate) {
        None => {
            out.push_str("      \"repair_eligible\": true,\n");
            out.push_str("      \"repair_ineligibility\": null\n");
        }
        Some(ineligibility) => {
            let missing = ineligibility
                .missing_evidence
                .iter()
                .map(|fact| format!("\"{}\"", json_escape(fact)))
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str("      \"repair_eligible\": false,\n");
            out.push_str(&format!(
                "      \"repair_ineligibility\": {{\"reason\": \"{}\", \"missing_evidence\": [{missing}]}}\n",
                ineligibility.reason.as_str()
            ));
        }
    }
    out.push_str("    }");
}

pub(super) fn push_markdown_recommendation(
    out: &mut String,
    entry: &ClassifiedSeam,
    gate: RepairStartVeto<'_>,
) {
    let outline = targeted_test_brief_outline_for_classified_seam(entry);
    out.push_str(&format!(
        "- Inspected seam: `{}` {}:{} `{}` in `{}` ({})\n",
        entry.seam.id().as_str(),
        display_path(entry.seam.file()),
        entry.seam.display_line(),
        entry.seam.kind().as_str(),
        entry.seam.owner(),
        entry.class.human_label()
    ));
    out.push_str(&format!("- Why it matters: {}\n", why_line(entry)));
    if outline.is_not_applicable() {
        match missing_route_evidence(entry) {
            Some(needed) => out.push_str(&format!(
                "- Focused test: none that `ripr agent repair` can shape yet: it still needs {needed}; add one by hand\n"
            )),
            None => out.push_str(&format!(
                "- Focused test: {NO_REPAIR_TARGET_FOCUSED_TEST}\n"
            )),
        }
    } else {
        out.push_str(&format!(
            "- Focused test: add `{}` in `{}`\n",
            outline.suggested_name,
            display_path_text(&outline.suggested_file)
        ));
    }
    if configured_off_gap(entry, gate) {
        out.push_str(&format!(
            "- Repair start: {}\n",
            configured_off_start_note(entry)
        ));
    } else if no_test_path_gap(entry, gate) {
        out.push_str(&format!("- Repair start: {NO_TEST_PATH_START_NOTE}\n"));
    }
    if let Some(value) = outline.candidate_value.as_ref() {
        out.push_str(&format!("- Candidate value: `{value}`\n"));
    }
    out.push_str(&format!(
        "- Assertion shape: `{}`\n",
        outline.assertion_shape
    ));
    crate::output::placeholder_assertion::push_fill_in_note(out, "  ", &outline.assertion_shape);
    out.push_str("- Detailed work order:\n\n");
    out.push_str("```text\n");
    out.push_str(&targeted_test_brief_for_classified_seam(entry));
    out.push_str("```\n");
}

pub(super) fn push_path_field(out: &mut String, name: &str, path: &Path, trailing: bool) {
    out.push_str(&format!(
        "    \"{}\": \"{}\"{}\n",
        name,
        json_escape(&display_path(path)),
        if trailing { "," } else { "" }
    ));
}

/// The owning function's name when no test reaches the seam.
pub(super) fn unreached_owner_name(entry: &ClassifiedSeam) -> Option<&str> {
    if entry.class != crate::analysis::seams::SeamGripClass::Ungripped {
        return None;
    }
    entry
        .seam
        .owner()
        .rsplit("::")
        .next()
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

/// Whether the unreached code is the `main` of a binary (#23143): a test runs
/// that program, it does not call its `main`, and pilot does not match such a
/// test to the code. The words must hold whether or not one exists.
pub(super) fn unreached_program_entry(entry: &ClassifiedSeam) -> bool {
    unreached_owner_name(entry).is_some()
        && crate::analysis::language::is_program_entry(entry.seam.owner(), entry.seam.file())
}

/// #15278: with no test reaching the code, the related-test oracle summary
/// describes tests that never run it; say what is missing instead. Shared by
/// the terminal and the Markdown/JSON "why" so an ungripped seam never reads
/// "a related test checks this" in one of them (#17340).
pub(super) fn unreached_why(entry: &ClassifiedSeam) -> Option<String> {
    if unreached_program_entry(entry) {
        return Some("a test runs this program, it does not call `main`, and pilot does not match such tests to the code in it".to_string());
    }
    unreached_owner_name(entry).map(|name| {
        format!("no test is seen calling `{name}`, so no assertion can notice a change here")
    })
}

pub(super) fn why_line(entry: &ClassifiedSeam) -> String {
    if let Some(reason) = unreached_why(entry) {
        return reason;
    }
    if let Some(missing) = entry.evidence.missing_discriminators.first() {
        return format!(
            // #4381: name the value with the shared canonical label rather
            // than a per-surface retype of it.
            "{}: {} ({})",
            crate::output::gap_vocabulary::MISSING_DISCRIMINATOR_LABEL,
            missing.value,
            missing.reason
        );
    }
    if let Some(reading) = plain_discriminator_reading(entry) {
        return reading;
    }
    let summary = entry.evidence.discriminate.summary.trim();
    if !summary.is_empty() {
        return format!("static discriminator summary: {summary}");
    }
    format!("{} static seam evidence", entry.class.as_str())
}

/// The strongest-oracle discriminate summary in plain words (#17340), read by
/// the producer that wrote it. `None` for any other summary.
pub(super) fn plain_discriminator_reading(entry: &ClassifiedSeam) -> Option<String> {
    crate::analysis::test_grip_evidence::plain_strongest_oracle_reading(
        &entry.evidence.discriminate.summary,
        &entry.evidence.discriminate.state,
        seam_kind_label(entry.seam.kind()),
    )
}

/// The plain name of a seam kind, for people rather than for scripts.
pub(super) fn seam_kind_label(kind: crate::analysis::seams::SeamKind) -> &'static str {
    use crate::analysis::seams::SeamKind as Kind;
    match kind {
        Kind::PredicateBoundary => "comparison",
        Kind::ErrorVariant => "error value",
        Kind::ReturnValue => "return value",
        Kind::FieldConstruction => "struct field",
        Kind::SideEffect => "side effect",
        Kind::MatchArm => "match branch",
        Kind::CallPresence => "call",
    }
}

pub(super) fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}
