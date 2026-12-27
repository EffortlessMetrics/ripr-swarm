use super::{
    Digest, Sha256, commit_clean_fixture, isolated_fixture_workspace, run_matcher_calibration_in,
    unique_temp_workspace, workspace_root,
};

/// Classification reports pin findings, not the check-JSON canonical
/// next-action projection (#7258). Strip that last member so embedding it
/// on the public CLI path does not force a report-wide golden refresh.
fn strip_check_json_canonical_next_action(bytes: &[u8]) -> Vec<u8> {
    let Ok(value) = std::str::from_utf8(bytes) else {
        return bytes.to_vec();
    };
    let without_routes = strip_finding_routes_member(value);
    let value = without_routes.as_str();
    const MARKER: &str = "\n  \"canonical_next_action\": ";
    let Some(start) = value.rfind(MARKER) else {
        return bytes.to_vec();
    };
    let rest = &value[start + MARKER.len()..];
    let Some(end) = rest.find('\n') else {
        return bytes.to_vec();
    };
    let mut stripped = value[..start].to_string();
    if stripped.ends_with(',') {
        stripped.pop();
    }
    stripped.push_str(&rest[end..]);
    strip_evidence_stages_member(&strip_language_completeness_member(&stripped)).into_bytes()
}

/// The per-finding staged-evidence rows (RIPR-SPEC-0429) are additive to these
/// historical captures: one `evidence_stages` array per finding, emitted beside
/// the `ripr` object with a trailing comma. Dedicated unit, schema and golden
/// tests own that field; here it projects out so the historical bytes stay exact.
fn strip_evidence_stages_member(value: &str) -> String {
    const OPEN: &str = "\n      \"evidence_stages\": [\n";
    const CLOSE: &str = "\n      ],";
    let mut out = value.to_string();
    while let Some(start) = out.find(OPEN) {
        let Some(close_at) = out[start + OPEN.len()..].find(CLOSE) else {
            break;
        };
        let end = start + OPEN.len() + close_at + CLOSE.len();
        out.replace_range(start..end, "");
    }
    out
}

/// The per-finding `finding_routes` projection (#11976) is additive and
/// provenance-bound (its explain commands embed the run root), so these
/// historical captures do not pin it. It is one compact line that precedes the
/// canonical next action; keep the separator that follows it, if any.
fn strip_finding_routes_member(value: &str) -> String {
    const MARKER: &str = ",\n  \"finding_routes\": ";
    let Some(start) = value.find(MARKER) else {
        return value.to_string();
    };
    let rest = &value[start + MARKER.len()..];
    let Some(end) = rest.find('\n') else {
        return value.to_string();
    };
    let keep = if rest[..end].ends_with(',') { "," } else { "" };
    format!("{}{}{}", &value[..start], keep, &rest[end..])
}

/// The per-language completeness projection (#11272) is also additive to these
/// historical captures. After the canonical next action is removed it is the
/// last member: one compact line that follows the findings array's own newline.
fn strip_language_completeness_member(value: &str) -> String {
    const MARKER: &str = ",\n  \"language_completeness\": ";
    let Some(start) = value.rfind(MARKER) else {
        return value.to_string();
    };
    let rest = &value[start + MARKER.len()..];
    let Some(end) = rest.find('\n') else {
        return value.to_string();
    };
    let head = &value[..start];
    let head = head.strip_suffix('\n').unwrap_or(head);
    format!("{head}{}", &rest[end..])
}

// Independent literal oracle for the current presentation contract (#9373).
// These hash-bound reports are historical captures, not current UI goldens.
const BOUNDED_EVIDENCE_LEGEND: &str = concat!(
    "    Stages (static evidence): reach = test path to changed owner; infection = inputs can activate change;\n",
    "      propagation = changed effect reaches output; observation = related test/assertion evidence;\n",
    "      assertion = a test assertion tells intended from wrong behavior\n",
    "    States: yes = evidence found; weak = partial evidence; no = evidence not found; unknown/opaque = analysis limited;\n",
    "      missing = a needed test input or assertion is absent; not established = assertion unconfirmed; not applicable = stage unused\n",
    "    Summary terms: changed behavior = one change point ripr checked; appear noticed by tests = a test appears to notice the change;\n",
    "      partly noticed = tests appear to notice it only partly; reached but not noticed = linked to a test, but nothing appears to notice;\n",
    "      both can rest on a test link ripr could not confirm; the reach stage says which;\n",
    "      no test path = no test path found; unclear = analysis limited, not a verdict;\n",
    "      found = listed for review; suppressed by your settings = hidden by your suppression policy;\n",
    "      base-side = evidence from the old code, not an edit target; candidate line = changed line ripr considers\n",
);

/// The digest's one-line pointer to `--legend`. Later runs print it after the
/// selected Evidence line (#10481); a run that prints the legend block, such
/// as these first-run captures, must not, since it would tell the reader to
/// rerun for the legend already shown.
const BOUNDED_EVIDENCE_POINTER: &str =
    "    Terms: rerun with `--legend` for the stage, state and summary definitions\n";

/// Heading of the first-run legend block, printed once above `Start here:`
/// (#10481, #17835).
const EVIDENCE_TERMS_HEADING: &str = "  Evidence terms:\n";

/// Project the current selected-digest legend surface out of human output:
/// the one `Evidence terms:` block above the selected Evidence line (#17835).
/// Refuse old/malformed output, including a `--legend` pointer beside the
/// block it duplicates, rather than letting normalization hide a missing
/// legend or another rendering change. JSON/full never use this.
fn strip_bounded_evidence_legend(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let value = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
    let mut offset = 0;
    let mut selected_end = None;
    for line in value.split_inclusive('\n') {
        if line.starts_with("  Evidence: reach ")
            && (!line.ends_with('\n') || selected_end.replace(offset + line.len()).is_some())
        {
            return Err("expected exactly one complete selected Evidence line".to_string());
        }
        offset += line.len();
    }
    let start = selected_end.ok_or("missing selected Evidence line")?;
    let block = format!("{EVIDENCE_TERMS_HEADING}{BOUNDED_EVIDENCE_LEGEND}");
    let refused = || {
        "expected no pointer and exactly one literal Evidence terms block before selected Evidence"
            .to_string()
    };
    if value.contains("rerun with `--legend`")
        || value.matches(EVIDENCE_TERMS_HEADING).count() != 1
        || value.matches(BOUNDED_EVIDENCE_LEGEND).count() != 1
        || value.matches("    Stages (static evidence):").count() != 1
        || value.matches("    States: yes =").count() != 1
    {
        return Err(refused());
    }
    let block_at = value[..start].find(&block).ok_or_else(refused)?;
    let mut projected = value[..block_at].to_string();
    projected.push_str(&value[block_at + block.len()..]);
    Ok(projected.into_bytes())
}

#[test]
fn bounded_legend_capture_projection_is_exact_and_preserves_evidence() -> Result<(), String> {
    let before = concat!(
        "  Static exposure: unrevealed (severity: warning, confidence: 0.79)\n",
        "  Evidence: reach yes · infection weak · propagation no · observation no · assertion missing\n",
    );
    let after = "    - reach detail\n    - infection detail\n    - 3 more detail line(s) in --format human-full\n";
    let routes = "\nNext: drill into the top finding:\n  ripr explain x\n";
    let tail = "\nMore:\n  Full evidence: rerun with --format human-full\n";
    let block = format!("{EVIDENCE_TERMS_HEADING}{BOUNDED_EVIDENCE_LEGEND}");
    let retained = format!("{before}{after}{routes}{tail}");
    let current = format!("{block}{before}{after}{routes}{tail}");
    assert_eq!(
        strip_bounded_evidence_legend(current.as_bytes())?,
        retained.as_bytes()
    );

    // These false-credit mutations must survive the projection and still
    // fail the unchanged byte comparison against the canonical report.
    for (old, wrong) in [
        ("observation no", "observation yes"),
        ("assertion missing", "assertion yes"),
        ("Static exposure: unrevealed", "Static exposure: exposed"),
    ] {
        let changed = current.replace(old, wrong);
        let projected = strip_bounded_evidence_legend(changed.as_bytes())?;
        assert!(
            std::str::from_utf8(&projected)
                .map_err(|error| error.to_string())?
                .contains(wrong)
        );
        assert_ne!(projected, retained.as_bytes(), "must retain {wrong}");
    }
    for malformed in [
        retained.clone(),
        current.replace(
            "      assertion = a test assertion tells intended from wrong behavior\n",
            "",
        ),
        current.replace("weak = partial evidence", "weak = proof"),
        // The old layout: the legend inline after Evidence.
        format!("{before}{BOUNDED_EVIDENCE_LEGEND}{after}{routes}{tail}"),
        // The pointer beside the block it duplicates, wherever it sits, and
        // the pointer without the block.
        format!("{block}{before}{BOUNDED_EVIDENCE_POINTER}{after}{routes}{tail}"),
        format!("{block}{before}{after}{BOUNDED_EVIDENCE_POINTER}{routes}{tail}"),
        format!("{before}{BOUNDED_EVIDENCE_POINTER}{after}{routes}{tail}"),
        // Block after the routes (the layout before #17835).
        format!("{before}{after}{routes}{block}{tail}"),
        // Repeated block, repeated legend, repeated Evidence.
        format!("{block}{block}{before}{after}{routes}{tail}"),
        format!("{current}unrelated prose:\n{BOUNDED_EVIDENCE_LEGEND}"),
        format!("{current}{before}"),
        block.clone(),
    ] {
        assert!(
            strip_bounded_evidence_legend(malformed.as_bytes()).is_err(),
            "must refuse missing, changed, misplaced or repeated legend/Evidence: {malformed}"
        );
    }
    Ok(())
}

/// #15313 added two plain-Summary spellings that carry no new count: an
/// " on N candidate line(s)" clause after `checked`, and `No test gap: N
/// listed` for `N found` on an all-clear run. Fold both back so the positional
/// count parse below reads the same numbers.
fn plain_summary_without_15313_wording(body: &str) -> String {
    let mut out = body.to_string();
    if let Some(start) = out.find(" checked on ")
        && let Some(colon) = out[start..].find(':')
    {
        let clause = &out[start + " checked".len()..start + colon];
        if clause.ends_with(" candidate line") || clause.ends_with(" candidate lines") {
            out.replace_range(start + " checked".len()..start + colon, "");
        }
    }
    if let Some(start) = out.find("No test gap: ")
        && let Some(end) = out[start..].find(" listed")
    {
        let count = out[start + "No test gap: ".len()..start + end].to_string();
        out.replace_range(
            start..start + end + " listed".len(),
            &format!("{count} found"),
        );
    }
    out
}

/// Project a Summary line, in the historical or the plain-language spelling,
/// onto one canonical form that still carries every count: changed behaviors,
/// the five class buckets, and the reported / total findings. A count
/// regression on either side still fails the byte comparison.
fn canonical_summary(line: &str) -> String {
    let ints = |text: &str| -> Vec<u64> {
        text.split(|c: char| !c.is_ascii_digit())
            .filter(|part| !part.is_empty())
            .filter_map(|part| part.parse().ok())
            .collect()
    };
    let canonical = |behaviors: u64, buckets: [u64; 5], reported: u64, total: u64| {
        format!(
            "Summary: behaviors={behaviors} buckets={buckets:?} reported={reported} total={total}\n"
        )
    };
    let body = plain_summary_without_15313_wording(line.trim_end_matches('\n'));
    let body = body.as_str();
    // Historical human-full / current human-full: tokens unchanged.
    if body.contains("reachable_unrevealed") {
        let head =
            body.replacen("probe(s), ", "", 1)
                .replacen("changed behavior(s) checked: ", "", 1);
        return format!("{head}\n");
    }
    if body.contains("probes analyzed") {
        let n = ints(body);
        return canonical(0, [0; 5], n[1], n[1]);
    }
    if body.contains(": 0 changed behaviors checked") && !body.contains(" found") {
        return canonical(0, [0; 5], 0, 0);
    }
    if body.contains("unsuppressed") {
        // Historical bounded: `N probe(s) (a exposed, b weak, c unrevealed, d no path[, e unknown]); x of y ...`
        let head = body.split("unsuppressed").next().unwrap_or(body);
        let n = ints(head);
        let has_unknown = head.contains(" unknown");
        let (buckets, tail) = if has_unknown {
            ([n[1], n[2], n[3], n[4], n[5]], &n[6..])
        } else {
            ([n[1], n[2], n[3], n[4], 0], &n[5..])
        };
        return canonical(n[0], buckets, tail[0], tail[1]);
    }
    // Current bounded: `N changed behavior(s) checked: a ..., d no test path[, e unclear]. x found, z suppressed by your settings`
    // Since #20589 a zero bucket is not named, and the found and suppressed
    // counts print only when they differ from the behavior count.
    let before = |words: &str| -> Option<u64> {
        body.split_once(words)
            .and_then(|(head, _)| head.trim_end().rsplit(' ').next())
            .and_then(|count| count.parse().ok())
    };
    let bucket = |words: &str| before(words).unwrap_or(0);
    let behaviors = ints(body)[0];
    let reported = before(" found, ").unwrap_or(behaviors);
    canonical(
        behaviors,
        [
            bucket(" appear noticed by tests"),
            bucket(" partly noticed"),
            bucket(" reached but not noticed"),
            bucket(" no test path"),
            bucket(" unclear"),
        ],
        reported,
        reported + bucket(" suppressed by your settings"),
    )
}

/// Neutralize the human wording that #10691 moved to plain language, on BOTH
/// the current output and the hash-bound historical capture (whose bytes must
/// not change). Only renderer-owned labels are replaced by fixed slots; the
/// Summary keeps every count in a canonical form, and every other line and
/// the byte-exact `check.json` comparison are untouched.
fn neutralize_plain_language_wording(bytes: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::new();
    let mut in_terms = false;
    let mut after_change_type = false;
    for line in text.split_inclusive('\n') {
        if in_terms {
            if line.starts_with("  ") {
                continue;
            }
            in_terms = false;
        }
        if line.starts_with("Terms: ") {
            // human-full: a gloss block follows the Summary in current output.
            in_terms = true;
            continue;
        }
        if after_change_type {
            after_change_type = false;
            // Current output adds one plain type sentence under the heading;
            // the historical capture goes straight to `family:`.
            if !line.starts_with("  family: ") {
                continue;
            }
        }
        if line.starts_with("  Evidence: reach ") {
            // #10692: the fifth stage was labelled `discriminator` in the
            // historical capture and reads `assertion` now; every stage state
            // stays compared.
            out.push_str(&line.replace(" · discriminator ", " · assertion "));
        } else if line.starts_with("Summary: ") {
            out.push_str(&canonical_summary(line));
        } else if line.starts_with("  Counts: ") {
            out.push_str(
                &line
                    .replace("probe(s)", "<behaviors>")
                    .replace("changed behavior(s) checked", "<behaviors>"),
            );
        } else if let Some(rest) = line
            .strip_prefix("  Canonical gap: ")
            .or_else(|| line.strip_prefix("  Gap ID (for scripts): "))
        {
            out.push_str(&format!("  <gap-id-label>: {rest}"));
        } else if let Some(rest) = line
            .strip_prefix("  canonical gap: ")
            .or_else(|| line.strip_prefix("  gap id (for scripts): "))
        {
            out.push_str(&format!("  <gap-id-label>: {rest}"));
        } else if let Some(rest) = line
            .strip_prefix("  Missing discriminator")
            .or_else(|| line.strip_prefix("  Missing check"))
        {
            out.push_str(&format!("  <missing-label>{rest}"));
        } else if line == "Probe\n" || line == "Change type\n" {
            out.push_str("<change-type-heading>\n");
            after_change_type = true;
        } else if line.starts_with("  delta:  ") {
            let head = line
                .split(" (")
                .next()
                .unwrap_or(line)
                .trim_end_matches('\n');
            out.push_str(head);
            out.push('\n');
        } else {
            out.push_str(line);
        }
    }
    out.into_bytes()
}

/// Normalize the two repair-route advisory sentences whose wording moved
/// (#9244) so `RepairRouteRefusal::advisory` owns the boilerplate while the
/// historical capture keeps its original bytes:
///
/// - NoBindingSeam (old capture or current producer text) becomes a fixed slot.
///   Since #10702 the same check-side no-start line may also read the exposed
///   opening ("nothing to repair here ... (exposed)") or the counted
///   "ripr found N seam(s) in this finding's file, but could not tie one"
///   opening. They get DISTINCT slots here; `bind_advisory_transition` then
///   lets the retained no-binding slot become the exposed slot only on a
///   capture whose own Static exposure is exposed, and the counted slot only
///   on one that is not. Any other advisory stays byte-exact.
/// - Not-ready (RouteNotReady) keeps its producer-owned missing-evidence list:
///   the old `(missing evidence: LIST); run ...` form and the current
///   `still missing: LIST; follow ...` form both become
///   `<not-ready missing=LIST>`, so the list is still compared byte-exact and
///   a wrong list fails.
/// - #10701: a changed return value or error variant now starts a repair. A
///   not-ready list that is exactly that single discriminator, and a printed
///   `ripr repair <id> --root ...` start (only in a capture whose canonical
///   gaps are all `return_value` or `error_variant`), both project to
///   `<return-value-or-error-gap>`; any other list stays byte-exact. The
///   start contract lives in `return_value_repair_start.rs`.
///
/// Every other advisory line stays byte-exact. Returns the projected bytes and
/// how many lines were normalized.
const NO_BINDING_SLOT: &str = "  no repair start offered: <no-binding-seam advisory>";
const EXPOSED_SLOT: &str = "  no repair start offered: <exposed advisory>";
const UNTIED_SLOT: &str = "  no repair start offered: <untied-seams advisory>";

/// Whether a human capture's own findings all read `Static exposure: exposed`.
fn capture_is_exposed(normalized: &[u8]) -> bool {
    let text = String::from_utf8_lossy(normalized);
    let mut lines = text
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("Static exposure: "))
        .peekable();
    lines.peek().is_some() && lines.all(|rest| rest.starts_with("exposed"))
}

/// Bind the permitted transition of a retained no-binding advisory to the
/// capture's own evidence (#10702). Only these live rewrites are accepted, and
/// only where the retained capture holds the no-binding slot:
/// - the capture reads exposed: the live exposed slot stands for it, and a
///   counted-untied slot does not;
/// - the capture does not read exposed: the live counted-untied slot stands
///   for it, and an exposed slot does not.
///
/// Everything else (including a rejected live slot) is left as the live
/// producer printed it, so the byte comparison fails.
fn bind_advisory_transition(expected: &[u8], actual: &[u8]) -> Vec<u8> {
    let expected_text = String::from_utf8_lossy(expected);
    if !expected_text.contains(NO_BINDING_SLOT) {
        return actual.to_vec();
    }
    let allowed = if capture_is_exposed(expected) {
        EXPOSED_SLOT
    } else {
        UNTIED_SLOT
    };
    String::from_utf8_lossy(actual)
        .replace(allowed, NO_BINDING_SLOT)
        .into_bytes()
}

fn normalize_moved_repair_advisories(bytes: &[u8]) -> (Vec<u8>, usize) {
    // The hash-bound captures keep the earlier spellings; the live producer
    // prints the plain-language one (#10692).
    const NO_BINDING: [&str; 4] = [
        "  no repair start offered: no seam in the finding's file binds this finding;",
        "  no repair start offered: ripr found no seam in this finding's file to bind it to,",
        "  no repair start offered: ripr found no repairable spot in this finding's file to bind it to,",
        "  no repair start offered: ripr found no spot in this finding's file to bind it to,",
    ];
    const SUBDIRECTORY_WITHHELD_START: &str =
        "  no repair start offered: this root is not the exact Git top-level (";
    const EXPOSED_ADVISORY: &str = "  no repair start offered: nothing to repair here; the related tests already notice this change (exposed)";
    const COUNTED_START: &str = "  no repair start offered: ripr found ";
    const COUNTED_REST: &str =
        " in this finding's file, but could not tie one to this finding's changed line,";
    let counted_untied = |line: &str| -> bool {
        line.strip_prefix(COUNTED_START).is_some_and(|rest| {
            let digits = rest.chars().take_while(char::is_ascii_digit).count();
            let after = &rest[digits..];
            digits > 0
                && (after.starts_with(&format!(" seam{COUNTED_REST}"))
                    || after.starts_with(&format!(" seams{COUNTED_REST}"))
                    || after.starts_with(&format!(" spot{COUNTED_REST}"))
                    || after.starts_with(&format!(" spots{COUNTED_REST}")))
        })
    };
    const OLD_NOT_READY: &str =
        "  no repair start offered: repair route not ready (missing evidence: ";
    const OLD_LIST_END: &str = "); run `";
    const NEW_NOT_READY: &str = "  no repair start offered: ripr cannot build a repair packet for this \
         finding yet because it is still missing: ";
    const NEW_LIST_END: &str = "; follow the Next step above";
    const MOVED_GAP_LISTS: [&str; 4] = [
        "producer-owned missing discriminator fact: return_value",
        "producer-owned missing discriminator fact: error_variant",
        "a test assertion that checks the changed return value",
        "a test assertion that observes the changed error variant",
    ];
    const MOVED_GAP_SLOT: &str = "  no repair start offered: <return-value-or-error-gap>\n";
    let list_between = |line: &str, start: &str, end: &str| -> Option<String> {
        let rest = line.strip_prefix(start)?;
        let list = &rest[..rest.find(end)?];
        if MOVED_GAP_LISTS.contains(&list) {
            return Some(MOVED_GAP_SLOT.to_string());
        }
        Some(format!(
            "  no repair start offered: <not-ready missing={list}>\n"
        ))
    };
    // A printed start is the moved return-value or error-variant slot only in
    // the single-start/single-value-gap shape the bounded screen produces
    // for its selected finding (#10948 item 7): one drill-in block whose
    // route the pipeline bound to the selected finding id
    // (`repair_route_for`). The capture text itself carries no start-to-gap
    // identity — the start names a 16-hex seam hash while the gap line names
    // a canonical gap id — so this projection cannot detect a producer
    // misbinding (gap A beside a start for seam B in the 1/1 shape still
    // masks; see the wrong-gap 1/1 control below). That binding is
    // established producer-side instead
    // (`bounded_human_output_prints_repair_only_for_the_routed_top_finding`:
    // a route for another finding prints no repair line). Every other shape
    // stays byte-exact (fail-closed): a wrong-kind gap, mixed gaps, extra
    // starts, or extra gaps (including equal-count multi-gap captures where
    // a start could name another seam) are never masked. A wrongly started
    // boundary (or any other) seam is never masked either.
    let text = String::from_utf8_lossy(bytes);
    let gaps: Vec<&str> = text
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            // The plain-language neutralization turns the gap label into a slot.
            line.strip_prefix("Canonical gap: ")
                .or_else(|| line.strip_prefix("<gap-id-label>: "))
        })
        .collect();
    let value_gaps = gaps
        .iter()
        .filter(|gap| gap.contains(":return_value:") || gap.contains(":error_variant:"))
        .count();
    // One start only in the single-start/single-value-gap shape the bounded
    // screen produces for its selected finding. Shape only: the text cannot
    // pair the start with its gap (16-hex seam hash vs canonical gap id),
    // so the 1/1 shape masks even when the producer bound the wrong seam —
    // the wrong-gap 1/1 control below locks in that documented blind spot
    // rather than claiming detection. Start-to-gap binding is established
    // producer-side (`repair_route_for` answers only for its own finding
    // id); multi-finding captures stay exact per the equal-count control.
    // The subjects run from a copy below the checkout's Git top-level, where
    // the repair attempt refuses, so the live producer withholds that start
    // and names the top-level instead (#16428). In the same 1/1 shape the
    // withheld start takes the start's slot; any other shape stays exact.
    let is_start_line = |line: &str| {
        (line.starts_with("  ripr repair ") && line.contains(" --root "))
            || line.starts_with(SUBDIRECTORY_WITHHELD_START)
    };
    let value_gaps_only = !gaps.is_empty()
        && value_gaps == 1
        && gaps.len() == 1
        && text.lines().filter(|line| is_start_line(line)).count() == 1;
    let mut normalized = 0;
    let projected = text
        .split_inclusive('\n')
        .map(|line| {
            let replacement = if NO_BINDING.iter().any(|prefix| line.starts_with(prefix)) {
                Some(format!("{NO_BINDING_SLOT}\n"))
            } else if value_gaps_only && is_start_line(line) {
                Some(MOVED_GAP_SLOT.to_string())
            } else if line.starts_with(EXPOSED_ADVISORY) {
                Some(format!("{EXPOSED_SLOT}\n"))
            } else if counted_untied(line) {
                Some(format!("{UNTIED_SLOT}\n"))
            } else {
                list_between(line, OLD_NOT_READY, OLD_LIST_END)
                    .or_else(|| list_between(line, NEW_NOT_READY, NEW_LIST_END))
            };
            match replacement {
                Some(text) => {
                    normalized += 1;
                    text
                }
                None => line.to_string(),
            }
        })
        .collect::<String>()
        // A withheld start prints no spot-id header (#16428); the slot's
        // header goes on both sides so the line after it is the only
        // difference the slot absorbs.
        .replace(
            &format!("  (spot id, for repair)\n{MOVED_GAP_SLOT}"),
            MOVED_GAP_SLOT,
        )
        .into_bytes();
    (projected, normalized)
}

/// A printed start is projected to the moved return-value slot only in the
/// single-start/single-value-gap shape the bounded screen produces for its
/// selected finding; a boundary seam's start stays exact. Masking is shape
/// only (#10948 item 7): a second start, a second gap (even an equal-count
/// one), or a wrong-kind gap beside the value gap all stay exact. The 1/1
/// shape itself cannot detect a producer misbinding — gap A beside a start
/// for seam B still masks, and the wrong-gap 1/1 control locks in that
/// documented blind spot instead of claiming detection. Start-to-gap
/// binding is established producer-side (`repair_route_for` answers only
/// for its own finding id).
#[test]
fn moved_repair_start_projection_masks_only_the_single_shape() {
    let start = "  ripr repair 0123456789abcdef --root /x\n";
    let capture = |gap: &str| format!("  <gap-id-label>: {gap}\n{start}");
    let (value, slots) = normalize_moved_repair_advisories(
        capture("gap:rust:src/lib.rs:f:return_value:r:x").as_bytes(),
    );
    assert_eq!(slots, 1);
    assert!(!String::from_utf8_lossy(&value).contains("ripr repair"));
    for other in [
        "gap:rust:src/lib.rs:f:predicate_boundary:p:x > 1",
        "gap:rust:src/lib.rs:f:match_arm:m:x",
    ] {
        let (kept, slots) = normalize_moved_repair_advisories(capture(other).as_bytes());
        assert_eq!(slots, 0, "{other}");
        assert!(String::from_utf8_lossy(&kept).contains(start), "{other}");
    }
    // #16428: a start withheld below the Git top-level takes the same slot
    // in the same shape, and the spot-id header before the slot drops on
    // both sides; beside a boundary gap it stays exact.
    let withheld = "  no repair start offered: this root is not the exact Git top-level (/x), and a repair attempt starts only there; rerun `ripr check` from /x, then use the start it prints there\n";
    let (headed, slots) = normalize_moved_repair_advisories(
        format!("  <gap-id-label>: gap:rust:src/lib.rs:f:return_value:r:x\n  (spot id, for repair)\n{start}").as_bytes(),
    );
    assert_eq!(slots, 1);
    let (bare, slots) = normalize_moved_repair_advisories(
        format!("  <gap-id-label>: gap:rust:src/lib.rs:f:return_value:r:x\n{withheld}").as_bytes(),
    );
    assert_eq!(slots, 1);
    assert_eq!(headed, bare);
    let (kept, slots) = normalize_moved_repair_advisories(
        format!("  <gap-id-label>: gap:rust:src/lib.rs:f:predicate_boundary:p:x > 1\n{withheld}")
            .as_bytes(),
    );
    assert_eq!(slots, 0);
    assert!(String::from_utf8_lossy(&kept).contains(withheld));
    let (mixed, slots) = normalize_moved_repair_advisories(
        format!(
            "  <gap-id-label>: gap:rust:a.rs:f:return_value:r:x\n  Canonical gap: gap:rust:a.rs:g:predicate_boundary:p:y\n{start}"
        )
        .as_bytes(),
    );
    assert_eq!(slots, 0);
    assert!(String::from_utf8_lossy(&mixed).contains(start));
    // The 1-gap/1-start blind-spot control: a value gap for seam A beside a
    // start line still masks, because the text pairs no start with its own
    // gap (16-hex seam hash vs canonical gap id). This locks in the
    // documented limitation — misbinding detection belongs producer-side
    // (`repair_route_for` answers only for its own finding id), not to this
    // text projection — instead of claiming this test detects it.
    let wrong_gap = capture("gap:rust:other.rs:g:return_value:r:y");
    let (masked, slots) = normalize_moved_repair_advisories(wrong_gap.as_bytes());
    assert_eq!(
        slots, 1,
        "the 1/1 shape masks; identity is not checked here"
    );
    assert!(!String::from_utf8_lossy(&masked).contains("ripr repair"));
    // A start for a different return_value/error_variant seam is never
    // masked by shape: two starts beside one value gap, and one
    // start beside two value gaps, both stay exact. The two-gaps/two-starts
    // equal-count shape stays exact too: the count matches but the capture
    // text pairs no start with its own gap (the start names a 16-hex seam
    // hash, the gap line a canonical gap id), and one of the starts could
    // name another seam.
    let two_starts =
        format!("  <gap-id-label>: gap:rust:src/lib.rs:f:return_value:r:x\n{start}{start}");
    let (kept, slots) = normalize_moved_repair_advisories(two_starts.as_bytes());
    assert_eq!(slots, 0);
    assert_eq!(kept.as_slice(), two_starts.as_bytes());
    let two_gaps = format!(
        "  <gap-id-label>: gap:rust:a.rs:f:return_value:r:x\n  <gap-id-label>: gap:rust:b.rs:g:error_variant:e:y\n{start}"
    );
    let (kept, slots) = normalize_moved_repair_advisories(two_gaps.as_bytes());
    assert_eq!(slots, 0);
    assert!(String::from_utf8_lossy(&kept).contains(start));
    let equal_counts = format!(
        "  <gap-id-label>: gap:rust:a.rs:f:return_value:r:x\n  <gap-id-label>: gap:rust:b.rs:g:error_variant:e:y\n{start}{start}"
    );
    let (kept, slots) = normalize_moved_repair_advisories(equal_counts.as_bytes());
    assert_eq!(
        slots, 0,
        "equal counts do not establish start-to-gap identity"
    );
    assert_eq!(kept.as_slice(), equal_counts.as_bytes());
}

/// Subject setup shares the matcher batch deadline (#16827 review): once it
/// has passed, no Git launch is attempted and the error names the refused
/// operation.
#[test]
fn matcher_subject_setup_starts_no_git_after_the_batch_deadline() -> Result<(), String> {
    let root = unique_temp_workspace("matcher-late-setup");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let result = commit_clean_fixture(&root, Some(std::time::Instant::now()));
    let created = root.join(".git").exists();
    let _ = std::fs::remove_dir_all(&root);
    match result {
        Ok(()) => Err("setup ran after the batch deadline".to_string()),
        Err(error) if error.contains("\"init\"") && error.contains("(not spawned)") => {
            if created {
                return Err("refused setup must not create a repository".to_string());
            }
            Ok(())
        }
        Err(error) => Err(format!("unexpected late setup error shape: {error}")),
    }
}

/// The independent contract is score(1) == 2. Original/wrong sources differ
/// only in the returned offset; their patches each describe the actual source.
/// Discarding a matcher accepts either value, while exact/guarded assertions
/// distinguish them. This exercises the current binary, not constructed facts.
/// Discarded-only subjects have no other observer: reach must survive while
/// their finding and related test receive no oracle, including weak credit.
#[test]
fn discarded_matcher_cli_controls_reject_false_credit_and_retain_consumers() -> Result<(), String> {
    let root = unique_temp_workspace("discarded-matcher-cli-5713");
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let retained = workspace_root()
        .join("target/ripr/reports/discarded-matcher-cli-5713")
        .join(
            root.file_name()
                .ok_or("missing control invocation identity")?,
        );
    // The subjects run in a copy under their own configuration boundary at
    // the same relative path: in place they would inherit the checkout's
    // root `ripr.toml` (#16130), which the canonical reports predate.
    let isolated = isolated_fixture_workspace(
        "discarded-matcher-subjects",
        "fixtures/evidence-promotion-honesty-corpus/discarded-matcher-subjects",
    )?;
    let result = (|| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_mins(2);
        let run = |args: &[&str]| {
            let start = std::time::Instant::now();
            let remaining = deadline.saturating_duration_since(start);
            let budget = remaining.min(std::time::Duration::from_secs(10));
            if budget.is_zero() {
                return Err(format!(
                    "120s matcher batch budget exhausted before {args:?}"
                ));
            }
            run_matcher_calibration_in(isolated.path(), args, budget).map_err(|error| {
                format!(
                    "{args:?} failed after {:?} (child budget {budget:?}, batch remaining at launch {remaining:?}): {error}",
                    start.elapsed()
                )
            })
        };
        let mut binary =
            std::fs::File::open(env!("CARGO_BIN_EXE_ripr")).map_err(|error| error.to_string())?;
        let mut binary_digest = Sha256::new();
        let mut buffer = [0_u8; 65_536];
        loop {
            let count =
                std::io::Read::read(&mut binary, &mut buffer).map_err(|error| error.to_string())?;
            if count == 0 {
                break;
            }
            binary_digest.update(&buffer[..count]);
        }
        let binary_sha256 = format!("{:x}", binary_digest.finalize());
        std::fs::create_dir_all(&retained).map_err(|error| error.to_string())?;
        let cases = [
            ("bare-wildcard", "matches!(value, _);", "discarded"),
            ("bare-exact", "matches!(value, 2);", "discarded"),
            ("bare-guarded", "matches!(value, v if v == 2);", "discarded"),
            (
                "bound-exact",
                "let matched = matches!(value, 2);",
                "discarded",
            ),
            ("wrapped-wildcard", "assert!(matches!(value, _));", "weak"),
            ("wrapped-exact", "assert!(matches!(value, 2));", "strong"),
            (
                "wrapped-guarded",
                "assert!(matches!(value, v if v == 2));",
                "strong",
            ),
        ];
        let mut records = Vec::new();
        for (name, oracle, expected) in cases {
            for (variant, offset) in [("original", 1), ("wrong", 2)] {
                let id = format!("{name}-{variant}");
                let fixture = std::path::PathBuf::from(
                    "fixtures/evidence-promotion-honesty-corpus/discarded-matcher-subjects",
                )
                .join(&id);
                // Repair-route checks query Git at the CLI root. Give each subject
                // its own HEAD so Git never diffs the enclosing RIPR checkout.
                // Setup shares the batch deadline: no Git launch is attempted after it.
                commit_clean_fixture(&isolated.path().join(&fixture), Some(deadline))
                    .map_err(|error| format!("{id}: commit matcher repository: {error}"))?;
                let fixture_path = workspace_root().join(&fixture);
                let source = format!(
                    "pub fn score(value: i32) -> i32 {{\n    value + {offset}\n}}\n\n#[cfg(test)]\nmod tests {{\n    #[test]\n    fn observes_score() {{\n        let value = super::score(1);\n        {oracle}\n    }}\n}}\n"
                );
                let diff = format!(
                    "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn score(value: i32) -> i32 {{\n-    value + {}\n+    value + {offset}\n }}\n",
                    offset - 1
                );
                assert_eq!(
                    std::fs::read_to_string(fixture_path.join("src/lib.rs"))
                        .map_err(|error| error.to_string())?,
                    source,
                    "{id}: canonical input must retain the independent original/wrong stimulus"
                );
                assert_eq!(
                    std::fs::read_to_string(fixture_path.join("diff.patch"))
                        .map_err(|error| error.to_string())?,
                    diff,
                    "{id}: canonical patch must describe its actual source"
                );
                let root_arg = format!(
                    "fixtures/evidence-promotion-honesty-corpus/discarded-matcher-subjects/{id}"
                );
                let patch_arg = format!("{root_arg}/diff.patch");
                let json = run(&[
                    "check", "--root", &root_arg, "--diff", &patch_arg, "--mode", "fast",
                    "--format", "json",
                ])?;
                let human = run(&[
                    "check", "--root", &root_arg, "--diff", &patch_arg, "--mode", "fast",
                    "--format", "human", "--legend",
                ])?;
                let human_full = run(&[
                    "check",
                    "--root",
                    &root_arg,
                    "--diff",
                    &patch_arg,
                    "--mode",
                    "fast",
                    "--format",
                    "human-full",
                ])?;
                let output = retained.join(&id);
                std::fs::create_dir_all(&output).map_err(|error| error.to_string())?;
                assert!(
                    json.stdout.len()
                        + json.stderr.len()
                        + human.stdout.len()
                        + human.stderr.len()
                        + human_full.stdout.len()
                        + human_full.stderr.len()
                        <= 262_144,
                    "{id}: the bounded control must retain at most 256KiB of CLI output"
                );
                for (file, bytes) in [
                    ("input.rs", source.as_bytes()),
                    ("diff.patch", diff.as_bytes()),
                    ("check.json", json.stdout.as_slice()),
                    ("human.txt", human.stdout.as_slice()),
                    ("human-full.txt", human_full.stdout.as_slice()),
                    ("json.stderr", json.stderr.as_slice()),
                    ("human.stderr", human.stderr.as_slice()),
                    ("human-full.stderr", human_full.stderr.as_slice()),
                ] {
                    std::fs::write(output.join(file), bytes).map_err(|error| error.to_string())?;
                }
                assert!(
                    json.status.success(),
                    "{id} JSON: {}",
                    String::from_utf8_lossy(&json.stderr)
                );
                assert!(
                    human.status.success(),
                    "{id} human: {}",
                    String::from_utf8_lossy(&human.stderr)
                );
                assert!(
                    human_full.status.success(),
                    "{id} full human: {}",
                    String::from_utf8_lossy(&human_full.stderr)
                );
                let report: serde_json::Value = serde_json::from_slice(&json.stdout)
                    .map_err(|error| format!("{id}: {error}"))?;
                let canonical = workspace_root()
                    .join("fixtures/evidence-promotion-honesty-corpus/discarded-matcher-reports")
                    .join(&id);
                // The human drill-in lines print the root bound against the
                // producing directory (#3948); the canonical reports were
                // captured from the workspace root, so that prefix projects
                // back to their relative spelling on those lines only, and
                // a host path anywhere else still fails. The #8729 refusal
                // advisory is a drill-in line in the same family — it embeds
                // the bound root through the same repair-command owner — so
                // it projects under the same convention. JSON analysis stays
                // byte-exact after stripping the check-JSON canonical
                // next-action member (#7258); dedicated CLI/schema tests own
                // that field, and these reports are not corpus.json. The
                // current bounded human legend (#9373) is independently
                // pinned and projected out only at its selected-digest slot;
                // historical capture bytes and all other human fields stay exact.
                let bound_prefix = format!(
                    "{}/",
                    isolated.path().display().to_string().replace('\\', "/")
                );
                let project = |bytes: &[u8]| {
                    String::from_utf8_lossy(bytes)
                        .split_inclusive('\n')
                        .map(|line| {
                            if line.starts_with("  ripr ")
                                || line.starts_with("  no repair start offered:")
                            {
                                line.replace(&bound_prefix, "")
                            } else {
                                line.to_string()
                            }
                        })
                        .collect::<String>()
                        .into_bytes()
                };
                for (file, actual) in [
                    ("check.json", json.stdout.clone()),
                    ("human.txt", project(&human.stdout)),
                    ("human-full.txt", project(&human_full.stdout)),
                ] {
                    let expected_bytes = std::fs::read(canonical.join(file))
                        .map_err(|error| format!("{id}: missing canonical {file}: {error}"))?;
                    let actual = if file == "check.json" {
                        strip_check_json_canonical_next_action(&actual)
                    } else if file == "human.txt" {
                        strip_bounded_evidence_legend(&actual)
                            .map_err(|error| format!("{id}: current human legend: {error}"))?
                    } else {
                        actual
                    };
                    // The moved repair-advisory wording is owned by
                    // `RepairRouteRefusal::advisory` (#9244); the historical
                    // human.txt capture keeps its original bytes and only that
                    // slot is compared, present on both sides or neither.
                    let (actual, expected_bytes) = if file == "human-full.txt" {
                        (
                            neutralize_plain_language_wording(&actual),
                            neutralize_plain_language_wording(&expected_bytes),
                        )
                    } else {
                        (actual, expected_bytes)
                    };
                    let (actual, expected_bytes) = if file == "human.txt" {
                        let (actual, expected_bytes) = (
                            neutralize_plain_language_wording(&actual),
                            neutralize_plain_language_wording(&expected_bytes),
                        );
                        let (actual, actual_slots) = normalize_moved_repair_advisories(&actual);
                        let (expected, expected_slots) =
                            normalize_moved_repair_advisories(&expected_bytes);
                        assert_eq!(
                            actual_slots, expected_slots,
                            "{id}: each moved repair advisory must appear on both sides"
                        );
                        (bind_advisory_transition(&expected, &actual), expected)
                    } else {
                        (actual, expected_bytes)
                    };
                    assert_eq!(
                        actual.as_slice(),
                        expected_bytes.as_slice(),
                        "{id}: current {file} producer bytes must match the registered canonical report"
                    );
                }
                let findings = report["findings"].as_array().ok_or("missing findings")?;
                assert_eq!(
                    findings.len(),
                    1,
                    "{id}: changed return seam must remain nonempty"
                );
                let finding = &findings[0];
                assert_eq!(finding["probe"]["family"], "return_value", "{id}");
                let kind = finding["oracle_kind"]
                    .as_str()
                    .ok_or("missing oracle kind")?;
                let strength = finding["oracle_strength"]
                    .as_str()
                    .ok_or("missing oracle strength")?;
                let related = finding["related_tests"]
                    .as_array()
                    .ok_or("missing related tests")?;
                assert_eq!(
                    related.len(),
                    1,
                    "{id}: intended consumer must remain reachable"
                );
                assert_eq!(related[0]["name"], "observes_score", "{id}");
                assert_eq!(related[0]["file"], "src/lib.rs", "{id}");
                assert_eq!(related[0]["line"], 8, "{id}");
                assert_eq!(related[0]["relation_reason"], "direct_owner_call", "{id}");
                assert_eq!(
                    related[0]["oracle_kind"], finding["oracle_kind"],
                    "{id}: kind projection"
                );
                assert_eq!(
                    related[0]["oracle_strength"], finding["oracle_strength"],
                    "{id}: strength projection"
                );
                let human_text =
                    std::str::from_utf8(&human.stdout).map_err(|error| error.to_string())?;
                let human_full_text =
                    std::str::from_utf8(&human_full.stdout).map_err(|error| error.to_string())?;
                assert!(
                    human_text.lines().any(|line| line
                        .trim()
                        .starts_with("Related test: src/lib.rs:8 observes_score")),
                    "{id}: concise output must retain the intended consumer"
                );
                let exposure = human_text
                    .lines()
                    .filter(|line| line.trim().starts_with("Static exposure:"))
                    .collect::<Vec<_>>();
                assert_eq!(
                    exposure.len(),
                    1,
                    "{id}: concise classification must be nonempty"
                );
                // #8165: the bounded line names the class in plain words;
                // the schema token agrees with JSON on human-full.
                let classification = finding["classification"]
                    .as_str()
                    .ok_or("missing classification")?;
                let plain_word = match classification {
                    "exposed" => "exposed",
                    "weakly_exposed" => "weak",
                    "reachable_unrevealed" => "unrevealed",
                    "no_static_path" => "no path",
                    _ => "unknown",
                };
                assert!(
                    exposure[0].contains(plain_word),
                    "{id}: human/JSON classification agreement (plain word)"
                );
                assert!(
                    human_full_text.contains(classification),
                    "{id}: human-full/JSON classification agreement"
                );
                let projection = "- related test src/lib.rs:8 observes_score uses ";
                assert_eq!(
                    human_full_text
                        .lines()
                        .filter(|line| line
                            .trim()
                            .starts_with("- related test src/lib.rs:8 observes_score"))
                        .count(),
                    1,
                    "{id}: full output must retain the intended consumer exactly once"
                );
                match expected {
                    "discarded" => {
                        assert_eq!(
                            finding["classification"], "reachable_unrevealed",
                            "{id}: discarded-only computation retains reach without observation"
                        );
                        assert_eq!(
                            kind, "unknown",
                            "{id}: discarded pattern cannot provide an oracle"
                        );
                        assert_eq!(strength, "none", "{id}: unused boolean cannot fail");
                        for test in related {
                            assert_eq!(
                                test["oracle_strength"], "none",
                                "{id}: related-test projection must agree"
                            );
                            assert_eq!(
                                test["oracle_kind"], "unknown",
                                "{id}: related-test pattern must not leak"
                            );
                            assert_eq!(
                                test["oracle"], "",
                                "{id}: absent oracle serializes as an empty string"
                            );
                            assert_eq!(test["miss"], "no_assertion", "{id}");
                            assert_eq!(test["why"], "has no assertion", "{id}");
                        }
                        assert!(
                            human_full_text
                                .lines()
                                .any(|line| line.trim().starts_with("reachable_unrevealed (")),
                            "{id}: full human output must retain the exact no-observer class"
                        );
                        let no_assertion_row =
                            format!("{projection}no oracle; misses: has no assertion");
                        assert!(
                            human_full_text
                                .lines()
                                .any(|line| line.trim() == no_assertion_row),
                            "{id}: full human output must explain the absent assertion"
                        );
                        for line in human_full_text.lines().map(str::trim) {
                            if line.starts_with("- related test ") {
                                assert_eq!(
                                    line, no_assertion_row,
                                    "{id}: discarded-only test must have no credited human oracle"
                                );
                            }
                            assert!(
                                !line.starts_with("- discriminator yes: Strong oracle found:"),
                                "{id}: false strong human explanation"
                            );
                        }
                    }
                    "weak" => {
                        assert_eq!(finding["classification"], "weakly_exposed", "{id}");
                        assert_eq!(kind, "relational_check", "{id}");
                        assert_eq!(strength, "weak", "{id}");
                        assert!(
                            human_full_text
                                .lines()
                                .any(|line| line.trim().starts_with(&format!(
                                    "{projection}weak relational check oracle: {oracle}"
                                ))),
                            "{id}: full weak oracle projection"
                        );
                    }
                    "strong" => {
                        assert_eq!(finding["classification"], "exposed", "{id}");
                        assert_eq!(kind, "exact_value", "{id}");
                        assert_eq!(strength, "strong", "{id}");
                        assert!(
                            human_full_text
                                .lines()
                                .any(|line| line.trim().starts_with(&format!(
                                    "{projection}strong exact value oracle: {oracle}"
                                ))),
                            "{id}: full strong oracle projection"
                        );
                    }
                    _ => return Err(format!("unsupported expectation {expected}")),
                }
                records.push(serde_json::json!({
                    "id": id,
                    "expected": expected,
                    "source_sha256": format!("{:x}", Sha256::digest(source.as_bytes())),
                    "diff_sha256": format!("{:x}", Sha256::digest(diff.as_bytes())),
                    "json_sha256": format!("{:x}", Sha256::digest(&json.stdout)),
                    "human_sha256": format!("{:x}", Sha256::digest(&human.stdout)),
                    "human_full_sha256": format!("{:x}", Sha256::digest(&human_full.stdout)),
                    "classification": finding["classification"],
                    "oracle_kind": kind,
                    "oracle_strength": strength,
                }));
            }
        }
        assert_eq!(
            records.len(),
            14,
            "the authored control denominator is explicit"
        );
        let receipt = serde_json::json!({
            "kind": "discarded_matcher_current_cli_controls",
            "binary": env!("CARGO_BIN_EXE_ripr"),
            "binary_sha256": binary_sha256,
            "run_id": std::env::var("GITHUB_RUN_ID").ok(),
            "run_attempt": std::env::var("GITHUB_RUN_ATTEMPT").ok(),
            "command": "ripr check --root CASE --diff PATCH --mode fast --format json/human/human-full",
            "command_timeout_seconds": 10,
            "batch_deadline_seconds": 120,
            "post_capture_retained_output_limit_bytes_per_subject": 262144,
            "independent_contract": "score(1) == 2; original returns2, wrong returns3",
            "denominator": "14 authored static CLI subjects; not representative accuracy or fixture runtime execution",
            "discarded_only_subjects": 8,
            "discarded_only_contract": "reachable_unrevealed/unknown/none; related oracle empty, miss no_assertion; human no-assertion explanation and no credited oracle",
            "retained_wrapped_positive_subjects": 6,
            "records": records,
        });
        std::fs::write(
            retained.join("receipt.json"),
            serde_json::to_vec_pretty(&receipt).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        Ok(())
    })();
    let cleanup = std::fs::remove_dir_all(&root).map_err(|error| error.to_string());
    result.and(cleanup)
}

/// #10702: the no-binding slot may become the exposed slot only on an exposed
/// capture and the counted-untied slot only on an unexposed one.
#[test]
fn advisory_transition_is_bound_to_the_captures_own_exposure() {
    let capture = |exposure: &str, slot: &str| {
        format!("  Static exposure: {exposure} (severity: info)\n{slot}\n").into_bytes()
    };
    let bound = |exposure: &str, live_slot: &str| {
        bind_advisory_transition(
            &capture(exposure, NO_BINDING_SLOT),
            &capture(exposure, live_slot),
        ) == capture(exposure, NO_BINDING_SLOT)
    };
    assert!(bound("exposed", EXPOSED_SLOT), "exposed capture -> exposed");
    assert!(
        !bound("exposed", UNTIED_SLOT),
        "counted-untied on an exposed capture is rejected"
    );
    assert!(bound("weakly_exposed", UNTIED_SLOT), "unexposed -> untied");
    assert!(
        !bound("weakly_exposed", EXPOSED_SLOT),
        "an unexposed capture gaining the exposed advisory is rejected"
    );
    // No retained no-binding slot: nothing is rewritten.
    let retained = capture("exposed", EXPOSED_SLOT);
    assert_eq!(
        bind_advisory_transition(&retained, &capture("exposed", UNTIED_SLOT)),
        capture("exposed", UNTIED_SLOT)
    );
}
