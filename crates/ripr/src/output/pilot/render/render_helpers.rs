use crate::analysis::ClassifiedSeam;
use crate::output::agent_seam_packets::{
    suggested_assertion_for_classified_seam, targeted_test_brief_for_classified_seam,
    targeted_test_brief_outline_for_classified_seam,
};
use crate::output::json::escape as json_escape;
use crate::output::path::{display_path, display_path_text};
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
/// into ...") and the collection-contents check (a full sentence with its own
/// by-hand step) do not, so they are skipped rather than spliced in (#17340
/// review).
fn fits_still_needs_line(evidence: &str) -> bool {
    evidence != crate::analysis::repair_route::COLLECTION_CONTENTS_CHECK_EVIDENCE
        && evidence != "incomplete evidence stage: opaque"
}

/// The hand step that replaces a repair start when the top seam has no
/// repair target: a test in the seam's own crate. Never a pilot rerun, which
/// would only rank the same seam again.
pub(super) fn no_repair_target_hand_step(entry: &ClassifiedSeam) -> String {
    format!(
        "add a test for `{}` in the crate that owns {}",
        entry.seam.owner(),
        display_path(entry.seam.file())
    )
}

pub(super) fn push_top_seam_json(out: &mut String, entry: &ClassifiedSeam) {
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
        "      \"targeted_test_brief\": \"{}\"\n",
        json_escape(&targeted_test_brief_for_classified_seam(entry))
    ));
    out.push_str("    }");
}

pub(super) fn push_markdown_recommendation(out: &mut String, entry: &ClassifiedSeam) {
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

pub(super) fn why_line(entry: &ClassifiedSeam) -> String {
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
    let summary = entry.evidence.discriminate.summary.trim();
    if !summary.is_empty() {
        return format!("static discriminator summary: {summary}");
    }
    format!("{} static seam evidence", entry.class.as_str())
}

pub(super) fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}
