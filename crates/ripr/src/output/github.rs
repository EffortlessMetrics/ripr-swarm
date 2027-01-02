use crate::app::CheckOutput;
use crate::config::RiprConfig;
use crate::domain::{ExposureClass, Finding, LanguageId, LanguageStatus};
use crate::output::next_step::self_contained_next_step;
use crate::output::path::CheckoutAnchor;
use crate::output::perl_gap_record_projection::perl_preview_projection_for;
use crate::output::preview_actionability::preview_actionability_for;
use crate::output::python_repair_card::{
    python_finding_is_heuristic_only, python_repair_card, python_repair_route,
};
use crate::output::typescript_preview_card::typescript_preview_card;
use crate::output::workflow_escape::{
    escape_data, escape_property, escape_property_pre_encoded, path_is_unplaceable,
    stable_path_has_non_utf8_marker, unplaced_location_prefix, unplaced_non_utf8_location_prefix,
};

/// Render findings as GitHub Actions workflow command annotations.
///
/// Each finding is emitted as one escaped annotation line so newlines and
/// punctuation survive GitHub's workflow-command parser.
pub fn render(output: &CheckOutput) -> String {
    render_with_config(output, &RiprConfig::default())
}

pub(crate) fn render_with_config(output: &CheckOutput, config: &RiprConfig) -> String {
    render_with_config_anchored(output, config, &CheckoutAnchor::unknown())
}

/// [`render_with_config`] with each `file=` resolved from the checkout top
/// level through `anchor`, the spelling `GITHUB_WORKSPACE` resolves. An
/// unknown anchor keeps the root-relative spelling.
pub(crate) fn render_with_config_anchored(
    output: &CheckOutput,
    config: &RiprConfig,
    anchor: &CheckoutAnchor,
) -> String {
    let mut annotations = String::new();
    let mut per_level = std::collections::BTreeMap::<&'static str, usize>::new();
    // Findings suppressed by an explicit `--suppression-policy` (#1441) are
    // not annotated: filtering PR-annotation noise on accepted surfaces is
    // the purpose of the policy. The JSON surface keeps them visible. When
    // every finding is omitted this way, emit a denominator notice (#4393)
    // rather than an empty stream.
    let suppressed_ids: std::collections::BTreeSet<&str> = output
        .suppression
        .iter()
        .flat_map(|outcome| {
            outcome
                .suppressed
                .iter()
                .map(|entry| entry.finding_id.as_str())
        })
        .collect();
    // #13819: a finding whose changed owner carries `#[mutants::skip]` is
    // withheld the same way and counted under its own reason.
    let withheld_ids: std::collections::BTreeSet<&str> = output
        .owner_opt_outs
        .iter()
        .map(|opt_out| opt_out.finding_id.as_str())
        .collect();
    let mut suppressed = 0usize;
    let mut withheld = 0usize;
    let mut not_current = 0usize;
    let mut folded = 0usize;
    let same_line = same_line_folds(output, anchor, &suppressed_ids, &withheld_ids);
    for (index, finding) in output.findings.iter().enumerate() {
        if suppressed_ids.contains(finding.id.as_str()) {
            suppressed += 1;
            continue;
        }
        if withheld_ids.contains(finding.id.as_str()) {
            withheld += 1;
            continue;
        }
        // Candidate-actionable eligibility (#3281): annotations are current
        // PR obligations; base-side evidence and unresolved subjects remain
        // visible on the check JSON and human surfaces.
        if !finding.is_candidate_actionable() {
            not_current += 1;
            continue;
        }
        // The shared effective severity (#17756): an unconfirmed reach claim
        // is a `notice`, the level the human report prints as `note`.
        let Some(annotation_level) =
            crate::output::finding_severity::effective_finding_severity(finding, config)
                .github_annotation_level()
        else {
            continue;
        };
        // After the severity filter, like SARIF's fold: a class configured
        // off is neither annotated nor counted as folded.
        let (also_covers, other_gaps) = match same_line.get(&index) {
            Some(SameLine::Folded) => {
                folded += 1;
                continue;
            }
            Some(SameLine::Keeps { count, other_gaps }) => (*count, other_gaps.as_slice()),
            None => (0, &[][..]),
        };
        let title = finding_annotation_title(&finding.class);
        let reconciled = self_contained_next_step(finding);
        let mut message = if reconciled.is_empty() {
            "Static RIPR exposure finding".to_string()
        } else {
            reconciled
        };
        let stop_reasons = finding.effective_stop_reasons();
        if !stop_reasons.is_empty() {
            let reasons = stop_reasons
                .iter()
                .map(|reason| reason.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            end_sentence(&mut message);
            message.push_str(" Stop reason: ");
            message.push_str(&reasons);
        }
        if also_covers > 0 {
            end_sentence(&mut message);
            message.push_str(&format!(
                " Also covers {also_covers} more {} of this change on this line.",
                if also_covers == 1 { "probe" } else { "probes" }
            ));
        }
        // #17796: the shared accessor, so a TypeScript preview gap id is named
        // here as it is in check JSON and human output.
        if let Some(gap_id) =
            crate::output::typescript_packet_projection::finding_canonical_gap_id(finding)
        {
            end_sentence(&mut message);
            message.push_str(" Canonical gap: `");
            message.push_str(&crate::output::human::cap_rendered_identity(&gap_id));
            message.push('`');
        }
        // A folded probe's own gap id stays on the line (RIPR-SPEC-0008).
        for gap in other_gaps {
            end_sentence(&mut message);
            message.push_str(" Also canonical gap: `");
            message.push_str(&crate::output::human::cap_rendered_identity(gap));
            message.push('`');
        }
        if let Some(actionability) = preview_actionability_for(finding) {
            end_sentence(&mut message);
            message.push_str(" Preview actionability: ");
            message.push_str(&actionability.gap_state);
            message.push('/');
            message.push_str(&actionability.actionability_category);
            message.push_str(advisory_packet_suffix(actionability.repair_packet_ready));
        }
        if let Some(card) = python_repair_card(finding) {
            end_sentence(&mut message);
            message.push_str(" Python repair card: missing discriminator `");
            message.push_str(&card.missing_discriminator);
            message.push_str(
                match crate::output::python_repair_card::python_new_test_beside(finding) {
                    // The named test stays as it is (#22006, #21206).
                    Some(_) => "`; add a new test beside `",
                    None => "`; add or strengthen `",
                },
            );
            message.push_str(&card.suggested_test_name);
            message.push_str("` in `");
            message.push_str(&card.suggested_test_file);
            message.push_str("`; verify `");
            message.push_str(&card.verify_command);
            if let Some(cwd) = &card.verify_cwd {
                message.push_str("` from `");
                message.push_str(cwd);
                message.push_str("/` (preview advisory).");
            } else {
                message.push_str("` (preview advisory).");
            }
        } else if let Some(no_action) = python_no_action_annotation(finding) {
            end_sentence(&mut message);
            message.push_str(&no_action);
        } else if let Some(route) = python_repair_route(finding) {
            // #17795: a card-less weak Python finding still has the
            // producer's suggested test and verify command, which human and
            // JSON print; name them instead of only the generic fallback.
            message.push_str(" Python repair route:");
            if let Some(missing) = &route.missing_check {
                message.push_str(" missing check: ");
                message.push_str(missing.trim_end_matches('.'));
                message.push(';');
            }
            message.push_str(" strengthen `");
            message.push_str(route.test_name);
            message.push_str("` in `");
            message.push_str(route.test_file);
            message.push_str("`; verify `");
            message.push_str(route.verify_command);
            if let Some(cwd) = route.verify_cwd {
                message.push_str("` from `");
                message.push_str(cwd);
                message.push_str("/`");
            } else {
                message.push('`');
            }
            message.push_str(
                " (preview advisory; no concrete missing value is named, so no repair card).",
            );
        }
        if let Some(card) = typescript_preview_card(finding) {
            end_sentence(&mut message);
            message.push_str(" TypeScript preview card: owner `");
            message.push_str(&card.owner);
            message.push_str("`, oracle ");
            message.push_str(&card.oracle_kind);
            message.push('/');
            message.push_str(&card.oracle_strength);
            message.push_str(", suggested shape `");
            message.push_str(&card.suggested_assertion_shape);
            message.push('`');
            message.push_str(advisory_packet_suffix(card.repair_packet_ready));
            for (index, grip) in card.bun_cross_language_grips.iter().enumerate() {
                if card.bun_cross_language_grips.len() == 1 {
                    message.push_str(" Bun cross-language grip: ");
                } else {
                    message.push_str(" Bun cross-language grip ");
                    message.push_str(&(index + 1).to_string());
                    message.push('/');
                    message.push_str(&card.bun_cross_language_grips.len().to_string());
                    message.push_str(": ");
                }
                message.push_str(&grip.state);
                message.push_str("; Rust seam `");
                message.push_str(&grip.rust_file);
                message.push(':');
                message.push_str(&grip.rust_owner);
                message.push('`');
                message.push_str("; action `");
                message.push_str(&grip.action);
                message.push_str("`; suggested test file `");
                message.push_str(&grip.suggested_test_file);
                message.push_str("` (preview advisory).");
                if let Some(placement) = &grip.placement {
                    message.push_str(" TypeScript placement: rank ");
                    message.push_str(&placement.rank.to_string());
                    message.push_str(" `");
                    message.push_str(&placement.suggested_test_file);
                    message.push_str("`; reason `");
                    message.push_str(&placement.reason);
                    message.push_str("` (preview advisory).");
                }
            }
        }
        if let Some((card, _)) = perl_preview_projection_for(finding) {
            end_sentence(&mut message);
            message.push_str(" Perl preview card: missing discriminator `");
            message.push_str(&card.missing_discriminator);
            message.push_str("`; add `");
            message.push_str(&card.suggested_assertion);
            message.push_str("` at `");
            message.push_str(&card.suggested_test_location);
            message.push_str("`; verify `");
            message.push_str(&card.verify_command);
            message.push_str("` (preview advisory; no repair packet).");
        }
        *per_level.entry(annotation_level).or_default() += 1;
        // GitHub workflow-command `line` is 1-indexed (documented default 1).
        // A line-0 probe is unlocated — the same class SARIF already omits
        // `region` for (#2407). Omit `,line=` so the command does not emit
        // out-of-contract `line=0` (#5089). This does not claim GitHub UI
        // file-level placement; omitted `line` may still default to 1.
        let line_property = match finding.probe.location.line {
            0 => String::new(),
            line => format!(",line={line}"),
        };
        // `file` arrives via the anchored `repository_display_path` (stable
        // text, `%` pre-encoded); `title` is raw text.
        let display_path = anchor.display_path(&output.root, &finding.probe.location.file);
        let (placement, message) = if stable_path_has_non_utf8_marker(&display_path) {
            // `%XX` is not decoded by the runner, so `file=` would name a
            // different file (#13961). Omit placement; name the path.
            (
                String::new(),
                format!(
                    "{}{message}",
                    unplaced_non_utf8_location_prefix(
                        // Keep `%25` (a literal `%`) distinct from a `%XX`
                        // byte marker; `escape_data` encodes each `%` once.
                        &display_path,
                        &finding.probe.location.line.to_string()
                    )
                ),
            )
        } else if path_is_unplaceable(&display_path) {
            // A property cannot carry a control or bidi character, so omit
            // `file=`/`line=` and name the escaped location in the message.
            (
                String::new(),
                format!(
                    "{}{message}",
                    unplaced_location_prefix(
                        // The stable path encodes a literal `%` as `%25`;
                        // `escape_data` encodes it once more, so show the
                        // `%` itself. `%XX` markers for non-UTF-8 bytes stay.
                        &display_path.replace("%25", "%"),
                        &finding.probe.location.line.to_string()
                    )
                ),
            )
        } else {
            (
                format!(
                    "file={}{line_property},",
                    escape_property_pre_encoded(&display_path)
                ),
                message,
            )
        };
        annotations.push_str(&format!(
            "::{annotation_level} {placement}title={}::{}\n",
            escape_property(&title),
            escape_data(&message)
        ));
    }
    // Disclosures lead the stream: GitHub keeps only the first
    // `GITHUB_ANNOTATIONS_PER_LEVEL` annotations of each level per step, so
    // a trailing notice is the first line dropped on a busy run.
    let mut out = String::new();
    // RIPR-SPEC-0116 amendment: name the analyzed base and head first, so a
    // PR check states whether it read committed history or the working
    // tree. Absent for diff-file, stdin and candidate-tree inputs.
    if let Some(revisions) = output.analyzed_revisions.as_ref() {
        *per_level.entry("notice").or_default() += 1;
        out.push_str(&format!(
            "::notice title=ripr analyzed::{}\n",
            escape_data(&format!(
                "base {}; head {}",
                crate::output::analyzed_revisions::base_label(revisions),
                crate::output::analyzed_revisions::head_label(revisions)
            ))
        ));
    }
    let incomplete = output
        .analysis_outcome
        .as_ref()
        .filter(|outcome| !outcome.kind.is_complete());
    // #4952: a complete outcome can still carry advisory limitations
    // (EolOnlyChurn). Human, JSON, and SARIF disclose them; without this
    // notice the GitHub stream would be the one surface that stays silent.
    let complete_with_limitations = output
        .analysis_outcome
        .as_ref()
        .filter(|outcome| outcome.kind.is_complete() && outcome.has_advisory_limitations());
    // #5011: an empty stream is only "clean" when nothing was left
    // unanalyzed. Run states the human and JSON surfaces disclose as NOT
    // clean (uncommitted working-tree edits, missing analysis scope,
    // preview-language files detected but not analyzed) downgrade the
    // empty-stream notice to warnings naming the unanalyzed surface and
    // the remedy route. These lead the stream like the other disclosures.
    let state_warnings: Vec<String> = unanalyzed_state_notes(output)
        .iter()
        .map(UnanalyzedStateNote::warning_annotation)
        .collect();
    if let Some(outcome) = incomplete {
        *per_level.entry("warning").or_default() += 1;
        out.push_str(&incomplete_outcome_warning(
            outcome,
            output.findings.is_empty(),
        ));
    } else {
        if let Some(outcome) = complete_with_limitations {
            *per_level.entry("notice").or_default() += 1;
            out.push_str(&complete_outcome_limitation_notice(outcome));
        }
        if let Some(message) = (state_warnings.is_empty())
            .then(|| nothing_analyzed_message(output))
            .flatten()
        {
            *per_level.entry("warning").or_default() += 1;
            out.push_str(&format!(
                "::warning title=ripr nothing analyzed::{message}\n"
            ));
        } else if output.findings.is_empty() && state_warnings.is_empty() {
            out.push_str(&no_findings_notice(output));
        }
    }
    for warning in &state_warnings {
        *per_level.entry("warning").or_default() += 1;
        out.push_str(warning);
    }
    if !output.findings.is_empty() && (suppressed > 0 || withheld > 0 || not_current > 0) {
        out.push_str(&unannotated_denominator_notice(
            output,
            Unannotated {
                suppressed,
                withheld,
                not_current,
                folded,
            },
        ));
    }
    if let Some(notice) = display_limit_notice(&per_level) {
        out.push_str(&notice);
    }
    out.push_str(&annotations);
    out
}

/// Render a refusal as one GitHub Actions error annotation (#7332). The
/// format's natural refusal shape: the stream stays parseable workflow
/// commands, GitHub surfaces the line as a step annotation, and the typed
/// identity plus repair route ride in the escaped data so a log parser can
/// branch on them. Never zero bytes: an empty GitHub-format stream would
/// read as "nothing to annotate", which a refusal is not.
pub(crate) fn render_refusal(notice: &crate::core_error::RefusalNotice) -> String {
    let text = format!(
        "run refused: run_status={}; repair_route={}; {}",
        notice.identity, notice.repair_route, notice.message
    );
    format!("::error title=ripr refusal::{}\n", escape_data(&text))
}

/// A complete analysis can still carry advisory limitations (EolOnlyChurn,
/// #4952). They are disclosures, not scope reductions, so they render as a
/// notice — and must render at all: every other surface shows them, and a
/// GitHub stream that omits the only limitation a reviewer would see on the
/// human report is a silent divergence.
fn complete_outcome_limitation_notice(
    outcome: &crate::analysis_outcome::AnalysisOutcome,
) -> String {
    format!(
        "::notice title=ripr analysis limitations::{}\n",
        escape_data(&complete_outcome_limitation_message(outcome))
    )
}

/// #13658: the not-clean "nothing analyzed" state of a complete run with no
/// findings, shared by the `github` warning and the `missed-txt` comment
/// (#17736) so the two formats cannot disagree on when an empty result is
/// clean. `None` when the run examined source or produced findings.
pub(crate) fn nothing_analyzed_message(
    output: &CheckOutput,
) -> Option<std::borrow::Cow<'static, str>> {
    use std::borrow::Cow;
    if !output.findings.is_empty() {
        return None;
    }
    let no_scope = output.analysis_outcome.as_ref().is_some_and(|outcome| {
        outcome.kind == crate::analysis_outcome::AnalysisOutcomeKind::NoScope
    });
    let deleted = crate::analysis::deleted_files_scope_fact(output.analysis_outcome.as_ref());
    if no_scope {
        // #18054: a deletion-only diff is a valid diff with a real change;
        // "check the diff format" would send the reader to the wrong cause.
        if let Some(deleted) = deleted {
            return Some(Cow::Owned(format!(
                "Nothing was in scope: {deleted} (deleted behavior has no new-side code to analyze), so zero findings is not a clean result. Review the removed behavior and the tests that covered it."
            )));
        }
        // Nothing was in scope (empty or unparseable --diff); "No static
        // exposure findings" would read as an all-clear.
        return Some(Cow::Borrowed(
            "Nothing was in scope, so zero findings is not a clean result. Check that the diff is a valid unified diff or pass --base REV.",
        ));
    }
    // No analyzable source (for example a docs-only diff) examined no
    // behavior, the human "Nothing to check" state.
    crate::output::human::no_source_examined(output).then_some(Cow::Borrowed(
        "No changed source was analyzed (no analyzable source in scope). This is NOT a clean result; no behavior was examined.",
    ))
}

/// The all-clear notice for a complete run with no findings. #18054: when the
/// diff also deleted files, the all-clear covers only the remaining files.
fn no_findings_notice(output: &CheckOutput) -> String {
    match crate::analysis::deleted_files_scope_fact(output.analysis_outcome.as_ref()) {
        Some(deleted) => format!(
            "::notice title=ripr::No static exposure findings found in the remaining changed files; {deleted}, so their removed behavior was not checked\n"
        ),
        None => "::notice title=ripr::No static exposure findings found\n".to_string(),
    }
}

/// Raw limitation disclosure for a complete outcome, shared with `missed-txt`.
pub(crate) fn complete_outcome_limitation_message(
    outcome: &crate::analysis_outcome::AnalysisOutcome,
) -> String {
    let mut message = format!(
        "Analysis outcome: {} (analysis complete; advisory limitation(s) follow).",
        outcome.kind.as_str()
    );
    // #13894: the requested-scope note is informational and stays out of the
    // quiet PR stream; only real advisory limitations are repeated here.
    for limitation in outcome
        .limitations
        .iter()
        .filter(|limitation| !limitation.kind.is_requested_scope_note())
    {
        message.push_str(&format!(
            " Limitation: {}: {}",
            limitation.kind.as_str(),
            limitation.recovery.detail
        ));
    }
    message
}

/// An incomplete analysis must not read as a clean one in a PR check: the
/// annotation stream is often the only thing a reviewer sees, so it names
/// the outcome and each limitation's recovery, as the human report does.
fn incomplete_outcome_warning(
    outcome: &crate::analysis_outcome::AnalysisOutcome,
    no_findings: bool,
) -> String {
    let scope = if no_findings {
        "Zero findings is not a clean result because the analyzed scope is incomplete."
    } else {
        "The findings cover only the analyzed scope; behavior outside it has no finding."
    };
    let mut message = format!(
        "Analysis outcome: {} (analysis incomplete). {scope}",
        outcome.kind.as_str()
    );
    message.push_str(&incomplete_outcome_limitations(outcome));
    format!(
        "::warning title=ripr analysis incomplete::{}\n",
        escape_data(&message)
    )
}

/// Each limitation of an incomplete outcome with its recovery, as
/// ` Limitation: <kind>: <detail>` segments. Shared with `missed-txt`.
pub(crate) fn incomplete_outcome_limitations(
    outcome: &crate::analysis_outcome::AnalysisOutcome,
) -> String {
    let mut text = String::new();
    for limitation in &outcome.limitations {
        text.push_str(&format!(
            " Limitation: {}: {}",
            limitation.kind.as_str(),
            limitation.recovery.detail
        ));
    }
    text
}

/// Close the annotation's current sentence before the next labelled segment
/// (`Stop reason:`, `Canonical gap:`, ...) so segments do not run together on
/// one line (#17342). A segment that already ends a sentence is left as is.
/// Gap ids contain `.`, so the `Canonical gap:` segments quote the id in
/// backticks, as the annotation already quotes owners and files: the closing
/// period then follows the backtick and copying the id does not pick it up.
fn end_sentence(message: &mut String) {
    if !message.is_empty() && !message.ends_with(['.', '!', '?']) {
        message.push('.');
    }
}

/// The preview suffix must track the shared validator's own verdict, as the
/// human and JSON surfaces do (#5014): an approved packet is complete (the
/// preview stays advisory), a blocked one has no repair packet. Claiming
/// "no repair packet" for a validator-approved packet would route the
/// operator to a manual step the packet was built to avoid.
fn advisory_packet_suffix(repair_packet_ready: bool) -> &'static str {
    if repair_packet_ready {
        " (advisory preview; complete repair packet)."
    } else {
        " (advisory preview; no repair packet)."
    }
}

/// The annotation title for a finding: the author-facing class title SARIF
/// shows, with the class token after it for scripts (#17913). A first-time
/// reader of the Files tab sees "Static analysis could not judge this
/// change", not `static_unknown`.
pub(crate) fn finding_annotation_title(class: &ExposureClass) -> String {
    format!(
        "{} (ripr {})",
        crate::output::sarif::finding_class_title(class),
        class.as_str()
    )
}

/// One unanalyzed-state disclosure: the GitHub annotation title suffix and
/// the raw (unescaped) message. Shared by the `github` and `missed-txt`
/// renderers so the set of not-clean states has a single owner.
pub(crate) struct UnanalyzedStateNote {
    pub(crate) title: &'static str,
    pub(crate) message: String,
}

impl UnanalyzedStateNote {
    fn warning_annotation(&self) -> String {
        format!(
            "::warning title=ripr {}::{}\n",
            self.title,
            escape_data(&self.message)
        )
    }
}

/// Run states the human and JSON surfaces disclose as NOT clean, so an
/// empty GitHub stream must not read as all-clear either (#5011). Each
/// warning names the unanalyzed surface and the remedy route, mirroring
/// the human notes; the preview-advisory arm reuses the JSON surface's
/// shared `why` strings so the machine surfaces cannot drift.
pub(crate) fn unanalyzed_state_notes(output: &CheckOutput) -> Vec<UnanalyzedStateNote> {
    let mut warnings = Vec::new();
    if output.unanalyzed_working_tree {
        // #5258: mirrors the human note's wording decision — untracked
        // files need the staging repair, not `--worktree`. #7467: ignored
        // files need the force intent-to-add repair (`git add -N` refuses
        // them); the ignored sentence is appended, never interleaved, so
        // the untracked-only message below stays byte-identical.
        let message = if output.untracked_working_tree_source_paths.is_empty()
            && output.ignored_working_tree_source_paths.is_empty()
        {
            "Uncommitted source and test changes were not analyzed; this run read each file as committed at HEAD. An empty result here does NOT mean those changes are covered; drop `--committed` (or pass `--worktree`) to include staged and unstaged tracked edits (for example `ripr check --worktree`).".to_string()
        } else {
            let mut message =
                "Uncommitted source and test changes were not analyzed; this run read each \
                 file as committed at HEAD, and `--worktree` adds staged and unstaged tracked \
                 edits only."
                    .to_string();
            if !output.untracked_working_tree_source_paths.is_empty() {
                let listing = crate::output::analyzed_revisions::name_paths(
                    &output.untracked_working_tree_source_paths,
                    str::to_string,
                );
                message.push_str(&format!(
                    " Untracked files ({listing}) are not in either diff yet; stage them first \
                     (`git add <paths>`, or `git add -N <paths>` intent-to-add makes a new file \
                     visible to `--worktree`) and rerun `ripr check --worktree`, or pass \
                     `--diff PATH`."
                ));
            }
            if !output.ignored_working_tree_source_paths.is_empty() {
                let listing = crate::output::analyzed_revisions::name_paths(
                    &output.ignored_working_tree_source_paths,
                    str::to_string,
                );
                message.push_str(&format!(
                    " Gitignored files ({listing}) are invisible to both; stage them first with \
                     `git add -f` (`git add -f -N <paths>` force intent-to-add makes a new file \
                     visible to `--worktree`) and rerun `ripr check --worktree`, or pass \
                     `--diff PATH`."
                ));
            }
            message.push_str(" An empty result here does NOT mean those changes are covered.");
            message
        };
        // #5398 review: the message carries repository-supplied path names,
        // so it is workflow-command-escaped like the no-scope warning below —
        // a path containing a newline or `%` sequence must not start another
        // workflow command.
        warnings.push(UnanalyzedStateNote {
            title: "unanalyzed working tree",
            message,
        });
    }
    // RIPR-SPEC-0116: a working-tree read names the untracked routed files
    // its diff does not contain; `--worktree` is already in effect, so the
    // remedy is intent-to-add or staging.
    if !output.unanalyzed_working_tree
        && crate::output::analyzed_revisions::is_working_tree_read(output)
    {
        // #20437: a file whose tests were read is not "not analyzed".
        let reading = crate::output::analyzed_revisions::untracked_reading(
            &output.findings,
            &output.untracked_working_tree_source_paths,
        );
        if let Some(mut message) = crate::output::analyzed_revisions::working_tree_untracked_message(
            &reading.rest,
            str::to_string,
        ) {
            // The shared sentence is about changed behavior; where a test in
            // one of these files may count, say both and title neither alone.
            let title = if reading.rest_may_hold_tests {
                message.push_str(&format!(
                    " Note that {}.",
                    crate::output::analyzed_revisions::UNTRACKED_MAY_HOLD_TESTS
                ));
                "untracked files not analyzed as changed code"
            } else {
                "untracked files not analyzed"
            };
            warnings.push(UnanalyzedStateNote { title, message });
        }
        if let Some(message) = crate::output::analyzed_revisions::untracked_tests_read_message(
            &reading,
            str::to_string,
        ) {
            warnings.push(UnanalyzedStateNote {
                title: "untracked tests read",
                message,
            });
        }
    }
    // #7467: a run that excluded gitignored routed files names them, on a
    // working-tree read and on a committed-history read alike — neither diff
    // analyzes them. The unanalyzed-working-tree message above already names
    // them when it fired, so this arm stays silent there.
    if !output.unanalyzed_working_tree && !output.ignored_working_tree_source_paths.is_empty() {
        let message = if crate::output::analyzed_revisions::is_working_tree_read(output) {
            crate::output::analyzed_revisions::working_tree_ignored_message(
                &output.ignored_working_tree_source_paths,
                str::to_string,
            )
        } else {
            crate::output::analyzed_revisions::committed_history_ignored_message(
                &output.ignored_working_tree_source_paths,
                str::to_string,
            )
        };
        if let Some(message) = message {
            warnings.push(UnanalyzedStateNote {
                title: "gitignored files not analyzed",
                message,
            });
        }
    }
    if output.no_scope_provided {
        let message = if let Some(base) = output.base.as_deref()
            && crate::output::analyzed_revisions::is_working_tree_read(output)
        {
            format!(
                "The working tree has no analyzable changed files against `{base}` (diff from the merge base of `{base}` and HEAD to the working tree), so there was nothing to analyze. Deleted files, submodule pointer changes and files ripr does not analyze are not counted, so this empty result does NOT mean no behavior changed and does NOT mean your changes are covered."
            )
        } else if let Some(base) = output.base.as_deref() {
            format!(
                "`{base}...HEAD` has no analyzable changed files, so there was nothing to analyze; the compared base was `{base}`. Deleted files, submodule pointer changes and files ripr does not analyze are not counted, so this empty result does NOT mean no behavior changed and does NOT mean your changes are covered."
            )
        } else {
            format!(
                "No analysis scope was provided — `ripr check` is diff-first. Run `{}` with BASE set to an existing ref to analyze your changes, or `{}` for whole-repository exploration. An empty result here does NOT mean your changed behavior is covered.",
                crate::domain::NO_SCOPE_BASE_COMMAND,
                crate::domain::WHOLE_REPO_PILOT_COMMAND,
            )
        };
        warnings.push(UnanalyzedStateNote {
            title: "no analysis scope",
            message,
        });
    }
    for advisory in &output.preview_language_advisories {
        if advisory.analyzed(&output.language_runs) {
            continue;
        }
        let why = advisory.unaudited_why(&output.language_runs);
        let (_language, file_language) = crate::output::human::advisory_language_names(advisory);
        let file_label = if advisory.file_count == 1 {
            "file"
        } else {
            "files"
        };
        let message = format!(
            "{} {} {} in scope: {}",
            advisory.file_count, file_language, file_label, why
        );
        warnings.push(UnanalyzedStateNote {
            title: "preview advisory",
            message,
        });
    }
    warnings
}

/// GitHub Actions displays at most this many annotations of each level
/// (error, warning, notice) per step and drops the rest without a trace.
/// See actions/toolkit docs/problem-matchers.md "Limitations".
const GITHUB_ANNOTATIONS_PER_LEVEL: usize = 10;

/// Name the annotations GitHub will not display, so a truncated run does
/// not read as a complete one. Counted against the display budget itself,
/// the limit applies to this notice too, which is why it is emitted first.
fn display_limit_notice(
    per_level: &std::collections::BTreeMap<&'static str, usize>,
) -> Option<String> {
    let over = per_level
        .iter()
        .filter(|(_, count)| **count > GITHUB_ANNOTATIONS_PER_LEVEL)
        .map(|(level, count)| format!("{count} {level}"))
        .collect::<Vec<_>>();
    if over.is_empty() {
        return None;
    }
    let message = format!(
        "Emitted {} annotations; GitHub displays at most {GITHUB_ANNOTATIONS_PER_LEVEL} per level in one step, so some are not shown. {LIST_EVERY_FINDING}",
        over.join(" and ")
    );
    Some(format!("::notice title=ripr::{}\n", escape_data(&message)))
}

/// The command that lists every finding of a run, for the notices that leave
/// some out here and in `missed_txt`. `--format json` is not it: its findings
/// array has a byte budget and drops the lowest-priority findings over it
/// (#21372). `human-full` has none, and lists suppressed and opted-out findings
/// in blocks of their own.
pub(super) const LIST_EVERY_FINDING: &str =
    "Run `ripr check --format human-full` to list every finding.";

/// Counts of findings the annotation stream leaves out, by reason.
struct Unannotated {
    suppressed: usize,
    withheld: usize,
    not_current: usize,
    folded: usize,
}

/// A finding's part in a same-line fold.
enum SameLine {
    /// Annotated, standing for `count` more findings on its line, whose
    /// canonical gap ids other than the kept finding's are `other_gaps`.
    Keeps {
        count: usize,
        other_gaps: Vec<String>,
    },
    /// Not annotated: another finding on its line stands for it.
    Folded,
}

/// One annotation per changed line and class (#14302), the same groups the
/// SARIF renderer folds (#11219): two probes of one class on one line (for
/// example the `predicate` and `return_value` probes of `a.len() == 0`) are
/// one edit to the reviewer, yet each used to print its own annotation and
/// spend GitHub's per-step display budget. A finding with its own repair
/// card or preview actionability never folds, and the kept annotation lists
/// every folded canonical gap id, so the fold drops no gap identity; each
/// folded probe's own next step stays in `ripr check --format json`. Only
/// annotated findings group:
/// suppressed, withheld and not-current findings keep their own counts. The
/// kept finding is the one SARIF keeps (its fingerprint order, so a
/// reorder never changes it); unlocated (line 0) findings never fold.
fn same_line_folds<'a>(
    output: &'a CheckOutput,
    anchor: &CheckoutAnchor,
    suppressed_ids: &std::collections::BTreeSet<&str>,
    withheld_ids: &std::collections::BTreeSet<&str>,
) -> std::collections::BTreeMap<usize, SameLine> {
    // Grouped by the rendered `file=` text, so two spellings of one file
    // (absolute and repository-relative) share a line, as in SARIF.
    type Key<'k> = (&'k str, String, usize);
    let mut groups = std::collections::BTreeMap::<Key<'a>, Vec<(usize, &'a Finding)>>::new();
    for (index, finding) in output.findings.iter().enumerate() {
        let line = finding.probe.location.line;
        if line == 0
            || suppressed_ids.contains(finding.id.as_str())
            || withheld_ids.contains(finding.id.as_str())
            || !finding.is_candidate_actionable()
            || carries_own_guidance(finding)
        {
            continue;
        }
        groups
            .entry((
                finding.class.as_str(),
                anchor.display_path(&output.root, &finding.probe.location.file),
                line,
            ))
            .or_default()
            .push((index, finding));
    }
    let mut roles = std::collections::BTreeMap::new();
    for mut group in groups.into_values() {
        if group.len() < 2 {
            continue;
        }
        // SARIF keeps the smallest `rule|finding id|probe id|file`
        // fingerprint; rule and file are shared within a group, so the same
        // `|`-joined text picks the same finding (a bare tuple order differs
        // when one id is a prefix of another).
        group.sort_by_cached_key(|(_, finding)| format!("{}|{}", finding.id, finding.probe.id.0));
        let mut members = group.into_iter();
        let Some((keeper_index, keeper)) = members.next() else {
            continue;
        };
        // #17796: the shared accessor, so folded TypeScript preview gap ids are
        // named like any other canonical gap.
        let keeper_gap =
            crate::output::typescript_packet_projection::finding_canonical_gap_id(keeper);
        let mut count = 0usize;
        let mut other_gaps: Vec<String> = Vec::new();
        // Roles are keyed by each finding's place in `output.findings`, not
        // its id, so a repeated id can neither block nor cross a fold.
        for (index, member) in members {
            roles.insert(index, SameLine::Folded);
            count += 1;
            if let Some(gap_id) =
                crate::output::typescript_packet_projection::finding_canonical_gap_id(member)
                && Some(&gap_id) != keeper_gap.as_ref()
                && !other_gaps.contains(&gap_id)
            {
                other_gaps.push(gap_id);
            }
        }
        roles.insert(keeper_index, SameLine::Keeps { count, other_gaps });
    }
    roles
}

/// Whether a finding's annotation carries guidance of its own beyond its
/// class and location: a preview actionability state or a language repair
/// card. Folding such a finding would drop that guidance, so it keeps its own
/// annotation.
fn carries_own_guidance(finding: &Finding) -> bool {
    preview_actionability_for(finding).is_some()
        || python_repair_card(finding).is_some()
        || python_no_action_annotation(finding).is_some()
        || typescript_preview_card(finding).is_some()
        || perl_preview_projection_for(finding).is_some()
}

/// Denominator for findings the annotation stream deliberately omits (#4393).
///
/// Without it, a run whose findings are all policy-suppressed or all
/// base-side prints nothing, which a reader cannot tell apart from a clean
/// run. The omitted findings stay unannotated; this line only counts them.
fn unannotated_denominator_notice(output: &CheckOutput, unannotated: Unannotated) -> String {
    let Unannotated {
        suppressed,
        withheld,
        not_current,
        folded,
    } = unannotated;
    let total = output.findings.len();
    let annotated = total - suppressed - withheld - not_current - folded;
    let mut parts = Vec::new();
    if suppressed > 0 {
        let policy = output
            .suppression
            .as_ref()
            .map(|outcome| outcome.policy_path.as_str())
            .unwrap_or_default();
        parts.push(format!("{suppressed} suppressed by policy {policy}"));
    }
    if withheld > 0 {
        let reason = output
            .owner_opt_outs
            .first()
            .map(|opt_out| opt_out.reason.as_str())
            .unwrap_or_default();
        parts.push(format!(
            "{withheld} withheld by owner opt-out ({reason}: the changed function or an enclosing scope carries #[mutants::skip])"
        ));
    }
    if not_current > 0 {
        parts.push(format!(
            "{not_current} not current in this change (base-side or unresolved evidence)"
        ));
    }
    if folded > 0 {
        parts.push(format!(
            "{folded} folded into an annotation of the same class on the same line"
        ));
    }
    let message = format!(
        "Annotated {annotated} of {total} static exposure finding(s); {}. {LIST_EVERY_FINDING}",
        parts.join("; ")
    );
    format!("::notice title=ripr::{}\n", escape_data(&message))
}

fn python_no_action_annotation(finding: &Finding) -> Option<String> {
    if finding.language != Some(LanguageId::Python)
        || finding.language_status != Some(LanguageStatus::Preview)
    {
        return None;
    }
    if let Some(no_action_kind) = python_ordinary_no_action_kind(finding) {
        return Some(format!(
            " Python no-action: {no_action_kind}; {} No repair card or agent packet emitted (preview advisory).",
            python_ordinary_no_action_reason(no_action_kind)
        ));
    }

    let static_limit_kind = finding.static_limit_kind?;
    let static_limit_kind = static_limit_kind.as_str();
    Some(format!(
        " Python no-action: static_limit `{static_limit_kind}`; {} No repair card or agent packet emitted (preview advisory).",
        python_static_limit_detail(finding, static_limit_kind)
    ))
}

fn python_ordinary_no_action_kind(finding: &Finding) -> Option<&'static str> {
    match &finding.class {
        ExposureClass::Exposed => Some("already_observed"),
        ExposureClass::NoStaticPath => Some("no_related_test"),
        ExposureClass::WeaklyExposed if python_finding_is_heuristic_only(finding) => {
            Some("heuristic_only")
        }
        _ => None,
    }
}

fn python_ordinary_no_action_reason(no_action_kind: &str) -> &'static str {
    match no_action_kind {
        "already_observed" => {
            "Current Python test evidence already observes the changed behavior; no missing proof was routed."
        }
        "no_related_test" => {
            "No related Python test was statically linked, so RIPR cannot choose a safe edit target."
        }
        "heuristic_only" => {
            "Only heuristic Python related-test proximity was found, so bounded repair routing would overclaim."
        }
        _ => "Python preview did not find a bounded repair route.",
    }
}

fn python_static_limit_detail(finding: &Finding, static_limit_kind: &str) -> String {
    finding
        .missing
        .iter()
        .find_map(|detail| non_empty(detail).map(ToString::to_string))
        .or_else(|| {
            finding
                .evidence
                .iter()
                .find(|detail| {
                    detail.contains("static_limit") || detail.contains(static_limit_kind)
                })
                .cloned()
        })
        .unwrap_or_else(|| {
            format!(
                "Python preview reported static limit `{static_limit_kind}` without a bounded repair route."
            )
        })
}

fn non_empty(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

#[cfg(test)]
mod tests;
