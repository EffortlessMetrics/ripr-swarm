/// Advisory LSP codeLens for changed symbols.
///
/// RIPR-SPEC-0100: emits one advisory `CodeLens` per distinct line and title
/// among the `Finding`s whose probe location maps to the requested document
/// URI; identical lenses of one owner share its topmost row (#14362). The
/// click target is the witness-selected related test, which never names a
/// proximity-only test (#5354), so it can name fewer tests than the count.
/// The title cites the finding's `related_tests.len()` from the cached
/// `AnalysisSnapshot` — the same source that feeds `finding.class` — so the
/// count is never fabricated.
///
/// Honesty invariants (enforced by unit tests):
/// - `snapshot == None` → empty Vec (absence of analysis ≠ fabricated 0-count).
/// - Count comes solely from `finding.related_tests.len()`, never from the
///   diagnostic projection or any runtime test runner output.
/// - Static-language vocab only (approved RIPR exposure terms); no runtime
///   mutation-testing vocabulary in any title.
/// - Preview-tier findings (TS / Python — `language_status == Some(Preview)`)
///   have advisory text prefixed with `preview:` and softened so the count is
///   not read as
///   confirmed by a static discriminator.
/// - N == 0 uses "no related tests found" + the class label, not the
///   forbidden unexercised-synonym that belongs to runtime mutation tooling.
use super::actions::related_test_navigation_route;
use super::client_features::ClientFeatureProfile;
use super::uri::{file_uri_for_path, file_uris_match};
use super::{REFRESH_COMMAND, state::AnalysisSnapshot};
use crate::domain::{ExposureClass, Finding, LanguageStatus, RelatedTest, SymbolId};
use std::path::Path;
use std::time::Duration;
use tower_lsp_server::ls_types::{CodeLens, Command, Position, Range, Uri};

/// Deterministic identity of the *visible* lens set for one committed
/// snapshot (#2032, RIPR-SPEC-0138).
///
/// The publish path compares this identity against the last one for which it
/// requested `workspace/codeLens/refresh` and sends the request only when the
/// identity changed. The identity is built from structured inputs only:
/// per-finding (finding id, canonical document URI, lens line, related-test
/// count, classification class, preview/limitation markers) plus the
/// snapshot's input identity. Wall-clock fields (snapshot age, the rendered
/// `· as of Xs ago` title suffix) are deliberately excluded — they change on
/// every snapshot without changing the semantic lens view, so comparing
/// rendered titles would falsely trigger a refresh on every commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct LensViewIdentity {
    input_identity: Option<String>,
    items: Vec<LensViewItem>,
}

impl LensViewIdentity {
    /// The empty visible view: no snapshot is current (root removed,
    /// ambiguous, or analysis state cleared), so every lens should vanish.
    pub(super) fn cleared() -> Self {
        Self {
            input_identity: None,
            items: Vec::new(),
        }
    }
}

#[cfg(test)]
impl LensViewIdentity {
    /// The zero-based rows of the visible lens set, for row-owner tests.
    pub(super) fn rows(&self) -> Vec<u32> {
        self.items.iter().map(|item| item.line).collect()
    }
}

/// One finding's contribution to the visible lens set.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct LensViewItem {
    finding_id: String,
    document_uri: String,
    line: u32,
    related_test_count: usize,
    /// The related test a navigating lens opens, so a changed target is a
    /// lens-view change (`workspace/codeLens/refresh`).
    navigation_target: Option<(String, usize, String)>,
    class: String,
    preview: bool,
    static_limit_kind: Option<String>,
}

/// Compute the lens-view identity for a snapshot. Pure: reads only the
/// snapshot's structured fields, never the wall clock or rendered titles.
// #3282: the identity mirrors the visible lens set, so a change
// touching only non-actionable findings does not trigger a spurious
// workspace/codeLens/refresh.
pub(super) fn lens_view_identity(snapshot: &AnalysisSnapshot) -> LensViewIdentity {
    let mut items: Vec<LensViewItem> = snapshot
        .findings
        .iter()
        .filter(|finding| finding.is_candidate_actionable())
        .map(|finding| {
            let file = &finding.probe.location.file;
            let absolute = if file.is_absolute() {
                file.clone()
            } else {
                snapshot.root.join(file)
            };
            let document_uri = match file_uri_for_path(&absolute) {
                Ok(uri) => uri.as_str().to_string(),
                Err(_) => absolute.display().to_string(),
            };
            let parse_failed = file_parse_failed(snapshot, finding);
            LensViewItem {
                finding_id: if parse_failed {
                    String::new()
                } else {
                    finding.id.clone()
                },
                document_uri,
                line: lens_line(snapshot, finding),
                related_test_count: if parse_failed {
                    0
                } else {
                    finding.related_tests.len()
                },
                navigation_target: lens_navigation_test(snapshot, finding).map(|test| {
                    (
                        test.file.to_string_lossy().into_owned(),
                        test.line,
                        test.name.clone(),
                    )
                }),
                class: if parse_failed {
                    "file_parse_failed".to_string()
                } else {
                    finding.class.as_str().to_string()
                },
                preview: !parse_failed
                    && finding
                        .language_status
                        .as_ref()
                        .is_some_and(|status| *status == LanguageStatus::Preview),
                static_limit_kind: if parse_failed {
                    None
                } else {
                    finding
                        .static_limit_kind
                        .as_ref()
                        .map(|kind| kind.as_str().to_string())
                },
            }
        })
        .collect();
    // Sort so a findings-order change that does not alter the visible set
    // does not read as a lens-view change.
    items.sort();
    items.dedup();
    LensViewIdentity {
        input_identity: snapshot.input_identity_id(),
        items,
    }
}

/// Produce advisory `CodeLens` items for all findings that map to `uri`
/// inside `snapshot`.
///
/// Returns an empty Vec when `snapshot` is `None` — absence of an analysis
/// snapshot is not the same as confirmed absence of related tests.
///
/// The response is bounded: at most [`MAX_CODE_LENSES_PER_FILE`] finding
/// lenses per file, matching the diagnostic per-document item budget. When
/// more findings qualify, the response carries the first
/// [`MAX_CODE_LENSES_PER_FILE`] lenses plus one disclosure lens naming the
/// omitted count and the `ripr/listActionableItems` retrieval route — a
/// truncated lens list must never read as a complete one.
pub(super) fn code_lens_response(
    uri: &Uri,
    snapshot: Option<&AnalysisSnapshot>,
    client_features: &ClientFeatureProfile,
) -> Vec<CodeLens> {
    let Some(snapshot) = snapshot else {
        return Vec::new();
    };
    let age = snapshot.refresh.age();
    let rendered: Vec<(CodeLens, Option<&SymbolId>)> = lens_findings(uri, snapshot)
        .map(|finding| {
            (
                finding_to_code_lens(snapshot, finding, age, client_features),
                finding.probe.owner.as_ref(),
            )
        })
        .collect();
    let mut lenses: Vec<CodeLens> = Vec::new();
    for (lens, owner) in &rendered {
        // Probes on neighbouring changed lines of one function usually read
        // identically, so every lens of an owner that repeats the same title,
        // command and arguments moves to the topmost of those rows (#14362).
        // Hover and diagnostics still cover every finding on its own line.
        let mut lens = lens.clone();
        if owner.is_some() {
            for (other, other_owner) in &rendered {
                if other_owner == owner
                    && other.command == lens.command
                    && other.range.start.line < lens.range.start.line
                {
                    lens.range = other.range;
                }
            }
        }
        // Several probes on one line (a predicate and its returned value) often
        // read identically; one lens per distinct line and title keeps the
        // editor from stacking repeated text, including lenses of different
        // functions that land on the same row.
        if !lenses
            .iter()
            .any(|seen| seen.range == lens.range && seen.command == lens.command)
        {
            lenses.push(lens);
        }
    }
    // Moving a lens up can leave the list out of row order; keep it sorted
    // so clients that render in response order stay top to bottom.
    lenses.sort_by_key(|lens| lens.range.start.line);
    if lenses.len() > MAX_CODE_LENSES_PER_FILE {
        let omitted = lenses.len() - MAX_CODE_LENSES_PER_FILE;
        lenses.truncate(MAX_CODE_LENSES_PER_FILE);
        let range = lenses.last().map(|lens| lens.range).unwrap_or(Range {
            start: Position {
                line: 0,
                character: 0,
            },
            end: Position {
                line: 0,
                character: 0,
            },
        });
        // A command-less lens renders nothing in most clients, so the
        // disclosure carries the refresh command (the documented recovery
        // route for delivery limitations, as in `finding_to_code_lens`'s
        // no-navigation fallback) with a title that names the omission.
        lenses.push(CodeLens {
            range,
            command: Some(Command {
                title: format!(
                    "ripr: +{omitted} more finding(s) not shown (see ripr/listActionableItems)"
                ),
                command: REFRESH_COMMAND.to_string(),
                arguments: None,
            }),
            data: Some(serde_json::json!({
                "kind": "lens_truncation",
                "omitted_count": omitted,
                "retrieval_route": "ripr/listActionableItems",
            })),
        });
    }
    lenses
}

/// Bound on finding lenses served per file in one code-lens response. It
/// matches the diagnostic per-document item budget so the two surfaces stay
/// consistent; excess findings are disclosed, not dropped silently (see
/// [`code_lens_response`]).
pub(super) const MAX_CODE_LENSES_PER_FILE: usize = 50;

/// The findings that produce code lenses for `uri`, in snapshot order. Lenses
/// with an equal range and title collapse, so several findings can share one.
fn lens_findings<'a>(
    uri: &'a Uri,
    snapshot: &'a AnalysisSnapshot,
) -> impl Iterator<Item = &'a Finding> + 'a {
    snapshot
        .findings
        .iter()
        // Candidate-actionable eligibility (#3282, per RIPR-SPEC-0152):
        // a lens anchors an advisory at the finding's recorded line,
        // and a base-deleted finding's recorded line is the projected
        // new-side coordinate — not a candidate position to pin.
        .filter(|finding| finding.is_candidate_actionable())
        .filter(|finding| finding_matches_uri(finding, uri, &snapshot.root))
}

/// The findings whose own lens row is the zero-based `line` of `uri`, so hover
/// on a changed line lists every finding recorded there, even when the lens
/// for those findings is shown once on the function's topmost row.
pub(super) fn lens_findings_at_line<'a>(
    uri: &'a Uri,
    snapshot: &'a AnalysisSnapshot,
    line: u32,
) -> Vec<&'a Finding> {
    lens_findings(uri, snapshot)
        // A file-level uncertainty marker is not a positional summary of
        // raw findings. Do not move their ordinary hover claims to row zero.
        .filter(|finding| !file_parse_failed(snapshot, finding))
        .filter(|finding| lens_line(snapshot, finding) == line)
        .collect()
}

/// The single row owner for code-lens placement, the semantic lens-view
/// identity and unpublished line-hover lookup (#10609, RIPR-SPEC-0100).
///
/// A finding with a captured Rust diagnostic origin uses that origin's editor
/// row, the same numeric row published diagnostics use, so standalone-CR files
/// agree across surfaces. The row is read from the snapshot, never from disk,
/// so a later save cannot move it, and it does not depend on whether a
/// diagnostic was published. Without an origin (non-Rust finding or a producer
/// that captured none) the fallback is the analyzer row; no text search is
/// performed and no exact span is claimed. A lens is always zero-width.
fn lens_line(snapshot: &AnalysisSnapshot, finding: &Finding) -> u32 {
    if file_parse_failed(snapshot, finding) {
        return 0;
    }
    match snapshot.rust_diagnostic_origins.for_finding(finding) {
        Some(origin) => origin.line,
        None => finding.probe.location.line.saturating_sub(1) as u32,
    }
}

/// Build one `CodeLens` for a single finding.
///
/// A row with an honest related-test target opens it through the negotiated
/// navigation command; every other row refreshes saved-workspace analysis
/// through the registered server command. The title keeps the cached advisory
/// distinct from the action. No resolve round-trip is needed.
/// Honest advisory when the Rust adapter recorded a parse failure for this file.
const PARSE_FAILED_LENS_TITLE: &str =
    "ripr: related tests unknown, this file did not parse · fix the syntax error and save";

/// Advisory for a file the nesting budget declined: not a syntax error claim
/// (#13660).
const NESTING_BUDGET_LENS_TITLE: &str = "ripr: related tests unknown, this file is over the parse nesting budget · split the deeply nested expression and save";

/// True when `snapshot.analysis_outcome` carries a language-adapter producer
/// failure limitation for the same portable path as `finding`.
fn file_parse_failed(snapshot: &AnalysisSnapshot, finding: &Finding) -> bool {
    super::diagnostics::file_has_parse_failure(
        &snapshot.root,
        &finding.probe.location.file,
        snapshot.analysis_outcome.as_ref(),
    )
}

/// The related test a lens click may open, or `None` when the row has no
/// honest target. Fail closed: a finding with no static path, no related test,
/// or a file that did not parse never navigates, and neither does a test that
/// is not an existing file inside the workspace root (the same check
/// `ripr.showRelatedTest` applies). Selection is the witness fix site
/// (`DiagnosticWitness::selected_related_test`), so the lens opens the test
/// hover and related information name; a test linked only by proximity is
/// never the target (#5354).
///
/// Containment and `is_file` are filesystem reads, so they run only for the
/// one selected test per lens, never for every related test.
fn lens_navigation_test<'a>(
    snapshot: &AnalysisSnapshot,
    finding: &'a Finding,
) -> Option<&'a RelatedTest> {
    if matches!(finding.class, ExposureClass::NoStaticPath) || file_parse_failed(snapshot, finding)
    {
        return None;
    }
    let test = crate::domain::DiagnosticWitness::selected_related_test(finding)?;
    let path = related_test_path(snapshot, test);
    (super::uri::path_is_within_root(snapshot.root.as_path(), &path) && path.is_file())
        .then_some(test)
}

fn related_test_path(snapshot: &AnalysisSnapshot, test: &RelatedTest) -> std::path::PathBuf {
    if test.file.is_absolute() {
        test.file.clone()
    } else {
        snapshot.root.join(&test.file)
    }
}

/// Words no codeLens title may contain (RIPR-SPEC-0100; `check-static-language`
/// enforces the same vocabulary over tracked prose). The single list for the
/// title name guard and the test vocabulary guard.
const FORBIDDEN_LENS_WORDS: [&str; 7] = [
    "killed",   // ripr-allow: static-language: vocabulary guard list, never emitted
    "survived", // ripr-allow: static-language: vocabulary guard list, never emitted
    "proven",   // ripr-allow: static-language: vocabulary guard list, never emitted
    "adequate", // ripr-allow: static-language: vocabulary guard list, never emitted
    "covered",  // ripr-allow: static-language: vocabulary guard list, never emitted
    "passing",  // ripr-allow: static-language: vocabulary guard list, never emitted
    "untested", // ripr-allow: static-language: vocabulary guard list, never emitted
];

const LENS_TEST_NAME_MAX_CHARS: usize = 48;

/// The label for the opened test: whitespace and control characters collapse
/// to single spaces and the name is cut at a fixed cap with an ellipsis. A name
/// containing forbidden vocabulary (for example `test_passing_case`) is not
/// echoed; the neutral `related test` stands in, and the target is unchanged.
fn lens_test_label(name: &str) -> String {
    let collapsed = name
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let lowered = collapsed.to_lowercase();
    if collapsed.is_empty()
        || FORBIDDEN_LENS_WORDS
            .iter()
            .any(|word| lowered.contains(word))
    {
        return "related test".to_string();
    }
    if collapsed.chars().count() > LENS_TEST_NAME_MAX_CHARS {
        let cut: String = collapsed.chars().take(LENS_TEST_NAME_MAX_CHARS).collect();
        return format!("{}…", cut.trim_end());
    }
    collapsed
}

/// The navigation command for `test`, routed by the shared owner
/// (`related_test_navigation_route`, RIPR-SPEC-0129). `None` when the client
/// has no route or the snapshot cannot bind the server route.
fn lens_navigation_command(
    snapshot: &AnalysisSnapshot,
    test: &RelatedTest,
    client_features: &ClientFeatureProfile,
) -> Option<(&'static str, serde_json::Value)> {
    let uri = file_uri_for_path(&related_test_path(snapshot, test)).ok()?;
    let target = serde_json::json!({
        "uri": uri.as_str(),
        "line": test.line,
        "test_name": test.name.as_str(),
    });
    related_test_navigation_route(target, Some(snapshot), client_features)
        .map(|(command, _action, target)| (command, target))
}

fn finding_to_code_lens(
    snapshot: &AnalysisSnapshot,
    finding: &Finding,
    age: Option<Duration>,
    client_features: &ClientFeatureProfile,
) -> CodeLens {
    let line = lens_line(snapshot, finding);
    let range = Range {
        start: Position { line, character: 0 },
        end: Position { line, character: 0 },
    };
    let body = if file_parse_failed(snapshot, finding) {
        if super::diagnostics::file_parse_failure_is_nesting_budget(
            &snapshot.root,
            &finding.probe.location.file,
            snapshot.analysis_outcome.as_ref(),
        ) {
            NESTING_BUDGET_LENS_TITLE.to_string()
        } else {
            PARSE_FAILED_LENS_TITLE.to_string()
        }
    } else {
        related_test_lens_title(finding, age)
    };
    let navigation = lens_navigation_test(snapshot, finding).and_then(|test| {
        lens_navigation_command(snapshot, test, client_features).map(|route| (test, route))
    });
    let command = match navigation {
        Some((test, (command, target))) => Command {
            title: format!("{body} · open {}", lens_test_label(&test.name)),
            command: command.to_string(),
            arguments: Some(vec![target]),
        },
        None => Command {
            title: format!("{body} · refresh saved workspace"),
            command: REFRESH_COMMAND.to_string(),
            arguments: None,
        },
    };
    CodeLens {
        range,
        command: Some(command),
        data: None,
    }
}

/// Decide whether a `Finding` belongs to the requested document URI.
///
/// Uses `file_uri_for_path` (the same helper used by `diagnostics.rs`) to
/// build the finding's canonical file URI, then compares with
/// `file_uris_match` for cross-platform correctness (Windows drive-letter
/// case insensitivity, percent-encoding normalization).
fn finding_matches_uri(finding: &Finding, uri: &Uri, root: &Path) -> bool {
    let file = &finding.probe.location.file;
    let absolute = if file.is_absolute() {
        file.clone()
    } else {
        root.join(file)
    };
    match file_uri_for_path(&absolute) {
        Ok(finding_uri) => file_uris_match(&finding_uri, uri),
        Err(_) => false,
    }
}

/// Build the advisory lens title for a finding.
///
/// Rules (all vocabulary passes `check-static-language`):
///
/// - Preview tier (`language_status == Some(Preview)`): prefix `preview:`,
///   use softened phrasing — the count may be incomplete for preview adapters.
/// - `NoStaticPath`: `ripr: no static test path found (PLAIN) · static, cached`
///   regardless of file/name-token overlap in `related_tests` (count is not shown
///   as a positive related-test grip).
/// - N > 0 + discriminating class (`Exposed`):
///   `ripr: N related test(s) (exposed) · static, cached`
/// - N > 0 + non-discriminating class (anything except `Exposed`):
///   `ripr: N related test(s), no static check of this change (PLAIN) · static, cached`
/// - N == 0 (non-`NoStaticPath`): `ripr: no related tests found (PLAIN) · static, cached`
///   where `PLAIN` is the same plain vocabulary word (`exposed`, `weak`,
///   `unrevealed`, `no path`, `unknown`) the `ripr check` summary uses, not
///   the schema value (`as_str` stays in JSON / `human-full` / `explain`).
/// - Appends `· as of Xs ago` when the snapshot age is known.
///
/// Vocabulary enforcement: titles must not contain runtime mutation-testing
/// terms (the gate bans those words in all tracked prose). // ripr-allow: static-language: doc describing the vocabulary constraint, not emitting the terms
pub(super) fn related_test_lens_title(finding: &Finding, age: Option<Duration>) -> String {
    let is_preview = finding
        .language_status
        .as_ref()
        .is_some_and(|s| *s == LanguageStatus::Preview);
    let class_label = finding.class.plain_label();
    let count = finding.related_tests.len();

    let related_tests_phrase = |n: usize| {
        if n == 1 {
            "1 related test".to_string()
        } else {
            format!("{n} related tests")
        }
    };

    let body = if is_preview {
        // Preview tier: count may be incomplete; soften claim.
        if matches!(finding.class, ExposureClass::NoStaticPath) {
            format!("preview: no static test path found ({class_label}) · static, cached")
        } else if count == 0 {
            format!("preview: no related tests found ({class_label}) · static, cached")
        } else {
            // #14462: the leading `preview:` already marks the tier.
            format!(
                "preview: {} ({class_label}) · static, cached",
                related_tests_phrase(count)
            )
        }
    } else if matches!(finding.class, ExposureClass::NoStaticPath) {
        format!("ripr: no static test path found ({class_label}) · static, cached")
    } else {
        match count {
            0 => format!("ripr: no related tests found ({class_label}) · static, cached"),
            n if finding.class == ExposureClass::Exposed => format!(
                "ripr: {} (exposed) · static, cached",
                related_tests_phrase(n)
            ),
            n => format!(
                "ripr: {}, no static check of this change ({class_label}) · static, cached",
                related_tests_phrase(n)
            ),
        }
    };

    match age {
        Some(d) => format!("{body} · as of {}s ago", d.as_secs()),
        None => body,
    }
}

/// Check that a generated lens title contains none of the forbidden
/// static-language vocabulary terms. Used by tests.
#[cfg(test)]
pub(super) fn lens_title_is_static_language_clean(title: &str) -> bool {
    let forbidden = FORBIDDEN_LENS_WORDS;
    !forbidden.iter().any(|word| title.contains(word))
}

#[cfg(test)]
mod tests;
