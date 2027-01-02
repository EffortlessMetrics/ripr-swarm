//! `ripr agent stub`: resolve one gap to a compiling Rust test stub and,
//! when asked, write it.
//!
//! The producer is `analysis::test_stub`; this use case owns seam selection
//! (by seam id or by the `file:line` a `ripr check` finding prints), the
//! source read the producer works from, and the guarded write.
//!
//! It also owns the decision `ripr check` prints under its selected finding
//! (#5471): the route is printed only when this same resolver produces a
//! stub for that location, so the printed command and its answer cannot
//! disagree.

use crate::agent::loop_commands::{bound_root, display_path, root_path_display, shell_arg};
use crate::analysis;
use crate::analysis::ClassifiedSeam;
use crate::analysis::owner_fn_line_span;
use crate::analysis::repair_route::repair_packet_eligibility;
use crate::analysis::seams::{
    CrlfPairPositions, ExpectedSink, RepoSeam, RequiredDiscriminator, SeamGripClass, SeamKind,
};
use crate::analysis::test_stub::{
    ConditionChange, OldSide, RustTestStub, TestStubPlacement, TestStubRefusal,
    normalize_components, old_side, package_edition, rust_test_stub,
    rust_test_stub_for_classified_seam, rust_test_stub_for_selected_classified_seam,
    rust_test_stub_replacing, was_scope,
};
use crate::analysis_outcome::ChangedLineIndex;
use crate::app::CheckOutput;
use crate::app::agent_brief::AgentBriefPolicy;
use crate::config::RiprConfig;
use crate::domain::{ExposureClass, Finding, LanguageId};
use crate::output::agent_seam_packets::{
    recommended_test_for, recommended_test_is_repair_edit_target,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Which gap the caller means.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum TestStubSelector {
    SeamId(String),
    /// `file:line`, as `ripr check` prints a finding location. `kind` is
    /// the finding's probe family (`--kind`), when the caller has one.
    At {
        file: String,
        line: usize,
        kind: Option<String>,
    },
}

impl TestStubSelector {
    /// Attach `--kind FAMILY` to an `--at` selector. The family is the probe
    /// family `ripr check` reports (`predicate`, `return_value`,
    /// `error_path`, `match_arm`, ...); a name with no seam kind is refused.
    pub(crate) fn with_kind(self, family: &str) -> Result<Self, String> {
        let Self::At { file, line, .. } = self else {
            return Err("agent stub --kind applies to --at only".to_string());
        };
        if analysis::seam_kind_for_probe_family(family).is_none() {
            return Err(format!(
                "--kind expects a probe family such as predicate, return_value, error_path, match_arm, call_deletion, field_construction, or side_effect, got {family:?}"
            ));
        }
        Ok(Self::At {
            file,
            line,
            kind: Some(family.to_string()),
        })
    }

    pub(crate) fn parse_at(value: &str) -> Result<Self, String> {
        let (file, line) = value.rsplit_once(':').ok_or_else(|| {
            format!("--at expects FILE:LINE (for example src/lib.rs:12), got {value:?}")
        })?;
        // `src/lib.rs:1:2` would split on the last `:` into a bogus path
        // `src/lib.rs:1`; the line is the only `:`-suffixed number.
        if let Some((_, tail)) = file.rsplit_once(':')
            && !tail.is_empty()
            && tail.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(format!(
                "--at expects FILE:LINE (for example src/lib.rs:12) with a single line number, got {value:?}"
            ));
        }
        let line = line.parse::<usize>().map_err(|_parse_err| {
            format!("--at expects FILE:LINE with a line number, got {value:?}")
        })?;
        if file.trim().is_empty() || line == 0 {
            return Err(format!("--at expects FILE:LINE, got {value:?}"));
        }
        Ok(Self::At {
            file: file.to_string(),
            line,
            kind: None,
        })
    }
}

/// The condition a seam's comparison replaced, as each caller knows it
/// (#21814).
#[derive(Clone, Copy, Debug)]
pub(crate) enum OldCondition<'a> {
    /// Nothing is known: the stub writes the new boundary.
    Unstated,
    /// `ripr agent stub --was CONDITION`.
    Stated(&'a str),
    /// `ripr check`: read from the finding's change once the seam is known.
    From(ConditionChange<'a>),
}

impl<'a> OldCondition<'a> {
    fn side(self, seam: &RepoSeam, source: &str) -> OldSide {
        match self {
            Self::Unstated if seam.kind() != SeamKind::PredicateBoundary => OldSide::NoOldCode,
            Self::Unstated => OldSide::Unknown,
            Self::Stated(was) => OldSide::Was(was.to_string()),
            Self::From(change) => old_side(change, seam, source),
        }
    }

    fn of_finding(
        root: &'a Path,
        finding: &'a Finding,
        changed: Option<&'a ChangedLineIndex>,
    ) -> Self {
        let probe = &finding.probe;
        let constant = probe
            .changed_const_name()
            .map(|name| (name, probe.before.as_deref().unwrap_or_default()));
        Self::From(ConditionChange {
            root,
            constant,
            diff: changed,
        })
    }
}

fn was_of(side: &OldSide) -> Option<&str> {
    match side {
        OldSide::Was(was) => Some(was),
        OldSide::Unknown | OldSide::NoOldCode => None,
    }
}

#[derive(Debug)]
pub(crate) struct TestStubResolution {
    pub(crate) seam_id: String,
    pub(crate) owner: String,
    /// The owner file text the stub was computed from; the write re-reads
    /// and refuses when the file changed in between.
    pub(crate) source: String,
    pub(crate) outcome: Result<RustTestStub, TestStubRefusal>,
    /// Inventory grip class when classification named this seam.
    /// `--at --kind` selects from a file parse without classifying; the
    /// use case looks up the selected entry afterward for placement, guard
    /// behavior and disclosure (#13383). `None` when it did not find the seam.
    pub(crate) grip_class: Option<SeamGripClass>,
    /// Set when `--at FILE:LINE` named a line that holds no gap and the
    /// nearest gap in the same function was stubbed instead (#6298), so the
    /// substitution is stated rather than left to the generated comment.
    /// `return_value` never substitutes (#8444 item 2); this note is for
    /// other `--kind` families only.
    pub(crate) at_note: Option<String>,
    /// Set when the substituted seam does not cover the requested `--at`
    /// line at all, so the stub is for another target. The CLI refuses it as
    /// `no_gap_at_line` unless `--nearest` was passed (#11978). A multi-line
    /// seam containing the requested line is not off target.
    pub(crate) at_off_target: bool,
    /// The repair journey this stub feeds (#8727): the documented
    /// `ripr agent repair` start for the same seam plus the repair packet's
    /// admitted edit surface, projected from the classified entry that
    /// produced the stub. `None` when the route cannot be established
    /// honestly — no classified entry was found for the selected shape,
    /// or the fail-closed repair-route flip does not hold —
    /// so no route is invented.
    pub(crate) next_repair: Option<StubNextRepair>,
    /// The line of the seam this resolution stubs. It differs from a
    /// requested `--at` line when the nearest gap was substituted.
    pub(crate) seam_line: usize,
    /// The source text of the seam this resolution stubs.
    pub(crate) seam_expression: String,
    /// Set when a related test already reaches the boundary and only its
    /// assertion is weak (#10683): `check`'s wording plus that test. The CLI
    /// reports this instead of a second test skeleton.
    pub(crate) weak_oracle_guidance: Option<String>,
    /// #21814: the stub's inputs sit on the new boundary because the old
    /// condition was not stated, so they may not tell the two versions apart.
    pub(crate) old_condition_unknown: bool,
    /// What `--was` was compared with, when that may not be what changed.
    pub(crate) was_scope: Option<String>,
}

/// The repair journey one generated stub feeds (#8727). Both placements are
/// independent derivations over the same classified seam: the stub's
/// placement comes from the stub producer's owner-shape rules, the admitted
/// surface from the repair packet's recommended-test authority. Comparing
/// them at generation time turns the before phase's later dirty-premise
/// refusal into a stated, named choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StubNextRepair {
    /// The documented start of the repair transaction for the same seam.
    pub(crate) start_command: String,
    /// The file the repair packet admits as its edit surface; the stub's
    /// test must land here for the repair's before phase to accept the edit.
    pub(crate) allowed_edit_surface: String,
    /// Set when the stub's chosen placement file differs from the packet's
    /// admitted surface: writing the stub where the stub says would make the
    /// repair's before phase refuse the edit at the dirty-premise gate.
    pub(crate) placement_divergence: Option<StubPlacementDivergence>,
}

/// Two independently derived placements that disagree at stub generation
/// time, both named so the user can place the test where the repair admits
/// it instead of discovering the refusal after the write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StubPlacementDivergence {
    /// Where the stub is placed: an inline test module of a production file,
    /// or an integration test file.
    pub(crate) stub_file: String,
    /// The only file the repair packet's edit cage admits.
    pub(crate) packet_file: String,
}

#[derive(Debug)]
pub(crate) enum TestStubError {
    /// The selector named no gap ripr can stub; the message says where to
    /// look instead.
    NotFound(String),
    /// Several candidate files or disjoint tied seams match the selector;
    /// no seam was selected and the message names how to disambiguate.
    Ambiguous {
        message: String,
        seam_ids: Vec<String>,
    },
    /// Stub generation supports Rust source paths only. This says nothing
    /// about whether another language's check finding exists or is exposed.
    UnsupportedLanguage(String),
    Operational(String),
}

#[cfg(test)]
pub(crate) fn resolve_test_stub(
    root: &Path,
    config: &RiprConfig,
    selector: &TestStubSelector,
) -> Result<TestStubResolution, TestStubError> {
    resolve_test_stub_replacing(root, config, selector, None)
}

/// The stub for the gap `selector` names. `was` is the condition its changed
/// comparison replaced (`ripr agent stub --was`, #21814).
pub(crate) fn resolve_test_stub_replacing(
    root: &Path,
    config: &RiprConfig,
    selector: &TestStubSelector,
    was: Option<&str>,
) -> Result<TestStubResolution, TestStubError> {
    let old = was.map_or(OldCondition::Unstated, OldCondition::Stated);
    match selector {
        // A seam id is repo-wide, so it is located by the uncapped seam walk
        // and then classified with its own file, the same file-scoped
        // classification `ripr check` validates the printed command against
        // (#14369). The capped workspace inventory held only a prefix of a
        // large repository, so a changed seam past it was "not found" after a
        // repo-wide evidence walk.
        TestStubSelector::SeamId(id) => {
            let not_found = || TestStubError::NotFound(format!("seam_id {id} was not found"));
            let location = analysis::locate_seam_file_at_with_config(root, config, id)
                .map_err(TestStubError::Operational)?
                .ok_or_else(not_found)?;
            let scoped =
                analysis::inventory_file_guidance_at_with_config(root, config, &location.file)
                    .map_err(TestStubError::Operational)?;
            scoped
                .require_complete_evidence("test stub")
                .map_err(TestStubError::Operational)?;
            let entry = scoped
                .classified
                .iter()
                .find(|entry| entry.seam.id().as_str() == id)
                .ok_or_else(not_found)?;
            let source = read_owner_source(root, &entry.seam)?;
            let mut resolution = resolution_for(root, config, entry, source, old, None);
            // `ripr agent repair --phase before` still reads the capped
            // workspace inventory, so a repair start for a seam past the cap
            // would be refused: the route cannot be established, so it is
            // omitted (RIPR-SPEC-0287) while the stub itself stands.
            if !location.within_inventory_limit {
                resolution.next_repair = None;
            }
            Ok(resolution)
        }
        TestStubSelector::At { file, line, kind } => {
            let mut seam_index = None;
            let mut resolution = resolve_at_location(
                root,
                config,
                file,
                *line,
                kind.as_deref(),
                &mut seam_index,
                old,
            )?;
            resolution = reuse_classified_at_entry(
                root,
                config,
                file,
                kind.as_deref(),
                resolution,
                old,
                None,
            );
            // #14377: the same capped before phase reads an `--at` stub's
            // seam, so its repair start is kept only when the seam is inside
            // the workspace seam cap. A seam the uncapped walk cannot place,
            // or a walk that fails, establishes no route either; the stub
            // itself stands (RIPR-SPEC-0287).
            if resolution.next_repair.is_some()
                && !analysis::locate_seam_file_at_with_config(root, config, &resolution.seam_id)
                    .ok()
                    .flatten()
                    .is_some_and(|location| location.within_inventory_limit)
            {
                resolution.next_repair = None;
            }
            Ok(resolution)
        }
    }
}

/// Apply the exact classified entry after shape selection succeeds. Both the
/// explicit command and check's printed route share placement and refusals;
/// classification never changes which seam was selected.
fn reuse_classified_at_entry(
    root: &Path,
    config: &RiprConfig,
    file: &str,
    kind: Option<&str>,
    mut resolution: TestStubResolution,
    old: OldCondition<'_>,
    changed: Option<&ChangedLineIndex>,
) -> TestStubResolution {
    let Some(entry) = inventory_entry_facts(root, config, file, &resolution.seam_id) else {
        return resolution;
    };
    // Selection and its ambiguity/refusal checks stay with the shape resolver.
    // Reuse the exact classified owner afterward so placement and the
    // pre-write divergence guard agree with --seam-id and unkinded --at
    // (#13383). A refused shape must not become a ready stub.
    if kind.is_some() && resolution.outcome.is_ok() && entry.class.is_headline_eligible() {
        let at_note = resolution.at_note.take();
        let at_off_target = resolution.at_off_target;
        resolution = resolution_for(root, config, &entry, resolution.source, old, changed);
        resolution.at_note = at_note;
        resolution.at_off_target = at_off_target;
    } else {
        if kind.is_some() && resolution.outcome.is_ok() {
            // An earlier write can strengthen the seam. Keep the classified
            // target so replay still finds that stub, without inventing a
            // repair route for an optional scaffold on a non-gap.
            let side = old.side(&entry.seam, &resolution.source);
            resolution.outcome = rust_test_stub_for_selected_classified_seam(
                root,
                &entry,
                &resolution.source,
                was_of(&side),
            );
        }
        resolution.grip_class.get_or_insert(entry.class);
        resolution.weak_oracle_guidance = resolution.weak_oracle_guidance.take().or_else(|| {
            super::task_first::weak_oracle_guidance(
                &entry,
                changed,
                Some(resolution.source.as_str()),
            )
        });
    }
    resolution
}

/// A validated probe-family spelling paired with its selection kind.
#[derive(Clone, Copy)]
struct AtKind<'a> {
    family: &'a str,
    seam_kind: SeamKind,
}

/// The one `--at FILE:LINE` resolver, shared by `ripr agent stub --at` and
/// the route `ripr check` prints (#5471).
///
/// With `kind` (the finding's probe family, `--kind`) and a `file` under
/// `root`, the candidates are that file's seams from a parse of the file
/// alone, without using a workspace index, test evidence, or classification
/// to select the seam. After selection the exact classified entry owns
/// placement and its refusals, including integration files and unresolved
/// cross-language targets, so the route and command cannot disagree. Only seams of the
/// matching seam kind are tried, in line-then-nearest order, so a line
/// holding a boundary and an error variant stubs the one `check` reported
/// and never a seam of another kind.
///
/// Without `kind` nothing has vouched for the location, so a file under
/// `root` is classified in a scan scoped to that file and only its reported
/// gaps are tried: a bare `--at` never stubs a seam the tests already pin.
///
/// A suffix that names no file under `root` (`src/lib.rs` for
/// `crates/a/src/lib.rs`) keeps the repo-wide classified lookup so its
/// more-than-one-file refusal still applies; `check` never prints that form.
fn resolve_at_location(
    root: &Path,
    config: &RiprConfig,
    file: &str,
    line: usize,
    kind: Option<&str>,
    seam_index: &mut Option<analysis::FileSeamIndex>,
    old: OldCondition<'_>,
) -> Result<TestStubResolution, TestStubError> {
    let path = Path::new(file);
    let source_language = analysis::route(path);
    if source_language != Some(LanguageId::Rust) {
        // The router groups TS/JS under one adapter; preserve the source
        // language name without duplicating its extension inventory.
        let language = if path
            .extension()
            .and_then(std::ffi::OsStr::to_str)
            .and_then(analysis::ts_js_source_kind)
            == Some(analysis::TsJsSourceKind::JavaScript)
        {
            Some(LanguageId::JavaScript)
        } else {
            source_language
        };
        let language = language.map(LanguageId::display_name).unwrap_or("non-Rust");
        let root = shell_arg(&bound_root(&root.to_string_lossy()));
        return Err(TestStubError::UnsupportedLanguage(format!(
            "stub generation supports Rust files only; {file} is a {language} path. For a reported gap, use its `ripr check` test file/node and verify command when available. Add or strengthen the test by hand, run the verify command or your repository's test command, then rerun `ripr check --root {root}` to refresh the finding."
        )));
    }
    let kind = kind.and_then(|family| {
        analysis::seam_kind_for_probe_family(family).map(|seam_kind| AtKind { family, seam_kind })
    });
    match (scoped_file(root, file), kind) {
        (Some(relative), Some(_)) => {
            let seams = analysis::scoped_file_seams(root, config, &relative, seam_index)
                .map_err(TestStubError::Operational)?;
            let candidates = seams.iter().map(AtCandidate::Shape).collect::<Vec<_>>();
            resolve_at(root, config, candidates, file, line, kind, old)
        }
        (Some(relative), None) => {
            let scoped = analysis::inventory_diff_scoped_classified_seams_at_with_config(
                root,
                config,
                &[relative],
                &[],
            )
            .map_err(TestStubError::Operational)?;
            // Stand-in seams from a failed evidence warm must not become a
            // stub target (#13340).
            scoped
                .require_complete_evidence("test stub")
                .map_err(TestStubError::Operational)?;
            resolve_at(
                root,
                config,
                classified_candidates(&scoped.classified),
                file,
                line,
                kind,
                old,
            )
        }
        (None, _) => {
            let (classified, _) = analysis::inventory_classified_seams_at_with_config(root, config)
                .map_err(TestStubError::Operational)?;
            resolve_at(
                root,
                config,
                classified_candidates(&classified),
                file,
                line,
                kind,
                old,
            )
        }
    }
}

/// One `--at` candidate: a seam shape from a single-file parse, or a
/// classified seam from the repo-wide inventory.
#[derive(Clone, Copy)]
enum AtCandidate<'a> {
    Shape(&'a RepoSeam),
    Classified(&'a ClassifiedSeam),
}

impl<'a> AtCandidate<'a> {
    fn seam(self) -> &'a RepoSeam {
        match self {
            Self::Shape(seam) => seam,
            Self::Classified(entry) => &entry.seam,
        }
    }

    fn resolution(
        self,
        root: &Path,
        config: &RiprConfig,
        source: String,
        old: OldCondition<'_>,
    ) -> TestStubResolution {
        match self {
            Self::Shape(seam) => {
                let side = old.side(seam, &source);
                let outcome =
                    rust_test_stub_replacing(seam, None, &source, Some(root), was_of(&side));
                let was_scope = was_of(&side).and_then(|was| was_scope(seam, &source, was));
                TestStubResolution {
                    seam_id: seam.id().as_str().to_string(),
                    owner: seam.owner().to_string(),
                    source,
                    outcome,
                    grip_class: None,
                    at_note: None,
                    at_off_target: false,
                    // A file-parse selection carries no classified entry, so
                    // the repair packet's surface cannot be established; no
                    // route is invented (#8727).
                    next_repair: None,
                    seam_line: seam.display_line(),
                    seam_expression: seam.expression().to_string(),
                    weak_oracle_guidance: None,
                    old_condition_unknown: side == OldSide::Unknown,
                    was_scope,
                }
            }
            Self::Classified(entry) => resolution_for(root, config, entry, source, old, None),
        }
    }
}

/// The reported gaps of a classified inventory as `--at` candidates.
fn classified_candidates(classified: &[ClassifiedSeam]) -> Vec<AtCandidate<'_>> {
    classified
        .iter()
        .filter(|entry| entry.class.is_headline_eligible())
        .map(AtCandidate::Classified)
        .collect()
}

/// `file` as a root-relative path when it names a regular file under
/// `root`; `None` otherwise. Both sides are canonicalized, so `..` or a
/// symlink cannot point `--at` (and `--write`) at a file outside the root.
fn scoped_file(root: &Path, file: &str) -> Option<PathBuf> {
    let normalized = file.replace('\\', "/");
    // `ripr check` prints the locator in stable path text (#16050), so
    // `src/a%5Cb.rs` names the Unix file `src/a\b.rs`. Decode after the
    // separator fold, or a sibling file literally named `src/a%5Cb.rs` would
    // capture the scope (#16087).
    let decoded = crate::analysis::decode_stable_path_text(normalized.trim_start_matches("./"));
    // A decoded backslash is a Unix file-name byte. The per-file seam
    // readers fold it into a separator, so such a file takes the repo-wide
    // route, which compares stable identities (#15908).
    if decoded.as_os_str().as_encoded_bytes().contains(&b'\\') {
        return None;
    }
    let path = decoded.as_path();
    let canonical_root = root.canonicalize().ok()?;
    let target = if path.is_absolute() {
        path.canonicalize().ok()?
    } else {
        root.join(path).canonicalize().ok()?
    };
    let relative = target.strip_prefix(&canonical_root).ok()?.to_path_buf();
    (!relative.as_os_str().is_empty() && target.is_file()).then_some(relative)
}

/// What a produced stub already knows about its test: the inputs ripr wrote
/// from the changed comparison, as `name = value`, in the stub's order
/// (#20283). Raw repository text; a renderer spells it terminal-safe.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StubPreview {
    pub(crate) derived_inputs: Vec<String>,
}

impl StubPreview {
    fn of(stub: &RustTestStub) -> Self {
        Self {
            derived_inputs: stub.derived_inputs.clone(),
        }
    }
}

/// One validated choice on a line where `--at` would refuse.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StubChoice {
    /// A command needs `--was` only if the old condition changes its inputs.
    pub(crate) was: Option<String>,
    /// None when the resolver could not establish the old side. A stub
    /// with a known old side may still have no concrete inputs.
    pub(crate) known_preview: Option<StubPreview>,
}

impl StubChoice {
    /// #22054: give human advice only for a single known change. An added
    /// guard can change two comparisons even if only one needs `--was`.
    pub(crate) fn only_changed(choices: &[(String, Self)]) -> Option<(&str, &str, &StubPreview)> {
        let mut known = choices.iter().filter_map(|(id, choice)| {
            Some((
                id.as_str(),
                choice.was.as_deref(),
                choice.known_preview.as_ref()?,
            ))
        });
        let (id, was, preview) = known.next()?;
        if known.next().is_some() {
            return None;
        }
        Some((id, was?, preview))
    }
}

/// What `ripr check` prints under its selected finding for the test-stub
/// route (#5471).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StubRouteDecision {
    /// The shared resolver produces a stub here: print
    /// `ripr agent stub --at FILE:LINE --kind FAMILY`.
    Stub {
        file: String,
        line: usize,
        kind: &'static str,
        /// The inputs the stub this command prints already holds, so
        /// `check` can name them without a second command (#20283).
        preview: StubPreview,
        /// The old condition the command names with `--was`, when the stub
        /// needs it to pick its inputs (#21814).
        was: Option<String>,
    },
    /// The shared resolver refuses: print its reason instead of a command
    /// that would only refuse.
    Refused { reason: String },
    /// An existing test already reaches the gap and only needs a stronger
    /// assertion; the guidance names that test, so it is already the next
    /// step and no hand-written-test step is added after it (#10710).
    WeakOracle { guidance: String },
    /// Validated commands in resolver order. Even if the human advice can
    /// name the changed comparison, no seam or repair is selected.
    Ambiguous {
        reason: String,
        choices: Vec<(String, StubChoice)>,
    },
    /// Several seams share the finding's line and ripr could not check which
    /// of them produces a stub (too many to validate, the inventory could not
    /// be classified, or a seam was missing from it). No command is printed;
    /// the plain reason lists no unvalidated seam IDs.
    Withheld { reason: String },
    /// Several seams share the finding's line, but exactly one of them
    /// produces a stub (#10710): print `ripr agent stub --seam-id ID`, the
    /// command that was just resolved to a stub.
    SeamStub {
        seam_id: String,
        was: Option<String>,
    },
}

/// The most ambiguous seams checked for a stub before the choices are
/// withheld.
const AMBIGUOUS_VALIDATION_LIMIT: usize = 8;

/// What `ripr agent stub --seam-id <id>` does for one seam. A weak-oracle
/// result is its own outcome: the stub refuses because an existing test needs
/// its assertion fixed, which is not a "write one by hand" refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SeamStubOutcome {
    Stub(StubChoice),
    Refused(String),
    WeakOracle(String),
    /// The seam is not in the classified inventory, which `agent stub` words
    /// as "not found"; nothing is claimed about whether it is a gap.
    Missing,
}

/// The resolver's ambiguity message without its unvalidated `pass one of:
/// --seam-id ...` tail: only validated seam IDs may be named on screen.
fn plain_ambiguity_reason(reason: &str) -> String {
    reason
        .split("; pass one of")
        .next()
        .unwrap_or(reason)
        .trim()
        .to_string()
}

/// The reason for an ambiguity ripr could not narrow to a validated stub.
fn withheld_ambiguity(reason: &str) -> StubRouteDecision {
    StubRouteDecision::Withheld {
        reason: format!(
            "{}; ripr could not check which of them your change touches",
            plain_ambiguity_reason(reason)
        ),
    }
}

/// What `ripr agent stub --seam-id <id>` does for one seam. This is the resolution `agent stub` runs for a seam
/// ID (`resolution_for` over the classified inventory), not a second
/// validator, so a command printed on `Ok` is a command that succeeds.
fn seam_stub_outcome(
    root: &Path,
    config: &RiprConfig,
    entry: &ClassifiedSeam,
    old: OldCondition<'_>,
) -> SeamStubOutcome {
    let source = match read_owner_source(root, &entry.seam) {
        Ok(source) => source,
        Err(error) => return SeamStubOutcome::Refused(format!("{error:?}")),
    };
    let resolution = resolution_for(root, config, entry, source, old, None);
    // The weak-oracle guidance wins, as it does in `agent stub` itself.
    match (resolution.weak_oracle_guidance, resolution.outcome) {
        (Some(guidance), _) => SeamStubOutcome::WeakOracle(guidance),
        (None, Err(refusal)) => SeamStubOutcome::Refused(refusal.reason().to_string()),
        (None, Ok(stub)) => SeamStubOutcome::Stub(StubChoice {
            known_preview: (!resolution.old_condition_unknown).then(|| StubPreview::of(&stub)),
            was: stub.replaced_condition,
        }),
    }
}

/// Fold the per-seam outcomes into one route decision. When no seam produces
/// a stub, all-weak-oracle candidates are a `WeakOracle` decision (strengthen
/// the existing test; no hand-written step follows), otherwise the first
/// hard refusal is shown.
fn fold_seam_outcomes(
    outcomes: Vec<(String, SeamStubOutcome)>,
    reason: String,
    narrowed: bool,
) -> StubRouteDecision {
    let mut stubbable = Vec::new();
    let mut first_refusal = None;
    let mut first_weak = None;
    for (seam_id, outcome) in outcomes {
        match outcome {
            SeamStubOutcome::Stub(choice) => stubbable.push((seam_id, choice)),
            SeamStubOutcome::Refused(why) => {
                first_refusal.get_or_insert(why);
            }
            SeamStubOutcome::WeakOracle(guidance) => {
                first_weak.get_or_insert(guidance);
            }
            SeamStubOutcome::Missing => {}
        }
    }
    match stubbable.len() {
        0 => match (first_weak, first_refusal) {
            (Some(guidance), None) => StubRouteDecision::WeakOracle { guidance },
            (_, Some(why)) => StubRouteDecision::Refused { reason: why },
            (None, None) => withheld_ambiguity(&reason),
        },
        // Only a seam tied to the finding's changed expression is printed as
        // the one command. When the expression did not pick a seam, a lone
        // survivor is still just one of the seams on the line (it may be the
        // unchanged field), so it stays a choice.
        1 if narrowed => {
            let (seam_id, choice) = stubbable.swap_remove(0);
            StubRouteDecision::SeamStub {
                seam_id,
                was: choice.was,
            }
        }
        _ => StubRouteDecision::Ambiguous {
            reason: plain_ambiguity_reason(&reason),
            choices: stubbable,
        },
    }
}

/// Narrow the choices on an ambiguous line to the changed expression when
/// exactly one seam matches it (#10710). Classification is deferred until
/// the displayed findings for this check have supplied their candidates.
fn ambiguous_line(
    root: &Path,
    config: &RiprConfig,
    file: &str,
    expression: &str,
    reason: String,
    seam_ids: Vec<String>,
    seam_index: &mut Option<analysis::FileSeamIndex>,
) -> AmbiguousLine<'static> {
    let squash = |text: &str| text.split_whitespace().collect::<String>();
    let wanted = squash(expression);
    let mut candidates = seam_ids.clone();
    let mut narrowed = false;
    if let Some(relative) = scoped_file(root, file)
        && let Ok(seams) = analysis::scoped_file_seams(root, config, &relative, seam_index)
    {
        let mut matching = seams.iter().filter(|seam| {
            seam_ids.iter().any(|id| id == seam.id().as_str())
                && squash(seam.expression()) == wanted
        });
        if let (Some(seam), None) = (matching.next(), matching.next()) {
            candidates = vec![seam.id().as_str().to_string()];
            narrowed = true;
        }
    }
    AmbiguousLine {
        file: scoped_file(root, file),
        candidates,
        narrowed,
        reason,
        old: OldCondition::Unstated,
    }
}

struct AmbiguousLine<'a> {
    file: Option<PathBuf>,
    candidates: Vec<String>,
    narrowed: bool,
    reason: String,
    old: OldCondition<'a>,
}

impl AmbiguousLine<'_> {
    fn eligible(&self) -> bool {
        self.candidates.len() <= AMBIGUOUS_VALIDATION_LIMIT
    }

    fn decide(self, validated: Option<&BTreeMap<String, SeamStubOutcome>>) -> StubRouteDecision {
        let Some(validated) = validated.filter(|_| self.eligible()) else {
            return withheld_ambiguity(&self.reason);
        };
        let outcomes = self
            .candidates
            .into_iter()
            .map(|id| {
                let outcome = validated
                    .get(&id)
                    .cloned()
                    .unwrap_or(SeamStubOutcome::Missing);
                (id, outcome)
            })
            .collect();
        fold_seam_outcomes(outcomes, self.reason, self.narrowed)
    }
}

enum PendingStubDecision<'a> {
    Known(StubRouteDecision),
    Ambiguous(AmbiguousLine<'a>),
}

struct PendingStubRoute<'a> {
    finding_id: String,
    hidden: bool,
    decision: PendingStubDecision<'a>,
}

// One evidence evaluation per file, irrespective of how many displayed rows
// need a subset of its seams. Keep each row's original order when folding.
fn finish_stub_routes(
    root: &Path,
    config: &RiprConfig,
    plans: Vec<PendingStubRoute<'_>>,
    mut classify: impl FnMut(Option<&Path>, &BTreeSet<String>) -> Result<Vec<ClassifiedSeam>, String>,
) -> Vec<StubRoute> {
    let mut choices = BTreeMap::<Option<PathBuf>, BTreeSet<String>>::new();
    // The change that names each seam's old side: the first row that lists it.
    let mut changes = BTreeMap::<String, OldCondition<'_>>::new();
    for plan in &plans {
        if let PendingStubDecision::Ambiguous(line) = &plan.decision
            && line.eligible()
        {
            choices
                .entry(line.file.clone())
                .or_default()
                .extend(line.candidates.iter().cloned());
            for id in &line.candidates {
                changes.entry(id.clone()).or_insert(line.old);
            }
        }
    }
    let by_file: BTreeMap<_, _> = choices
        .into_iter()
        .filter_map(|(file, ids)| {
            let inventory = classify(file.as_deref(), &ids).ok()?;
            // Upper layers need only these compact verdicts. Drop the complete
            // classified payload before preparing another file and resolve each
            // repeated ID once, preserving the first inventory match.
            let mut outcomes = BTreeMap::new();
            for entry in inventory {
                let id = entry.seam.id().as_str();
                if ids.contains(id) {
                    let old = changes.get(id).copied().unwrap_or(OldCondition::Unstated);
                    outcomes
                        .entry(id.to_owned())
                        .or_insert_with(|| seam_stub_outcome(root, config, &entry, old));
                }
            }
            Some((file, outcomes))
        })
        .collect();
    plans
        .into_iter()
        .filter_map(|plan| {
            let decision = match plan.decision {
                PendingStubDecision::Known(decision) => decision,
                PendingStubDecision::Ambiguous(line) => {
                    let validated = by_file.get(&line.file);
                    line.decide(validated)
                }
            };
            if plan.hidden
                && matches!(
                    decision,
                    StubRouteDecision::Refused { .. } | StubRouteDecision::Withheld { .. }
                )
            {
                return None;
            }
            Some(StubRoute {
                finding_id: plan.finding_id,
                decision,
            })
        })
        .collect()
}

fn classify_stub_choices(
    root: &Path,
    config: &RiprConfig,
    file: Option<&Path>,
    ids: &BTreeSet<String>,
) -> Result<Vec<ClassifiedSeam>, String> {
    match file {
        Some(file) => {
            let inventory = analysis::inventory_stub_choices(root, config, file, ids)?;
            inventory.require_complete_evidence("test stub")?;
            Ok(inventory.classified)
        }
        None => analysis::inventory_classified_seams_at_with_config(root, config)
            .map(|(classified, _)| classified),
    }
}

/// One finding's route through the same batched completion `ripr check`
/// uses; `stub_route_mcp_projection` is the production caller.
fn stub_route_for_finding(
    root: &Path,
    config: &RiprConfig,
    finding: &Finding,
    changed: Option<&ChangedLineIndex>,
    seam_index: &mut Option<analysis::FileSeamIndex>,
) -> Option<StubRoute> {
    let plan = PendingStubRoute {
        finding_id: finding.id.clone(),
        hidden: false,
        decision: plan_stub_decision(root, config, finding, changed, false, seam_index)?,
    };
    finish_stub_routes(root, config, vec![plan], |file, ids| {
        classify_stub_choices(root, config, file, ids)
    })
    .pop()
}

/// A route decision bound to the finding it was computed for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StubRoute {
    pub(crate) finding_id: String,
    pub(crate) decision: StubRouteDecision,
}

/// The `FILE:LINE` and probe family a stub route names for `finding`, the
/// file relative to `root` because `--at` resolves against `--root`. `None`
/// when the finding is not a non-exposed Rust gap in a family the stub
/// producer handles.
pub(crate) fn stub_route_location(
    finding: &Finding,
    root: &Path,
) -> Option<(String, usize, &'static str)> {
    let location = &finding.probe.location.file;
    let eligible = finding.class != ExposureClass::Exposed
        && finding.probe.offers_stub_route()
        && location.extension().and_then(|ext| ext.to_str()) == Some("rs");
    if !eligible {
        return None;
    }
    let relative = location.strip_prefix(root).unwrap_or(location);
    let file = crate::output::path::display_path(relative);
    Some((
        file.trim_start_matches("./").to_string(),
        finding.probe.location.line,
        finding.probe.family.as_str(),
    ))
}

/// The selector arguments (`--at FILE:LINE --kind FAMILY`, or
/// `--seam-id ID` when the location alone cannot pick one seam) for a stub
/// command pointing at `seam`. A line that holds several seams of one kind
/// (`Config { retries: 5, verbose: false }`) makes `--at` refuse with an
/// ambiguity, so a hint built from the location would fail when run; the
/// seam's own id always names the changed one.
pub(crate) fn stub_selector_args(
    root: Option<&Path>,
    seam: &analysis::seams::RepoSeam,
    family: &str,
) -> String {
    match stub_selector(root, seam, family) {
        TestStubSelector::SeamId(id) => format!("--seam-id {}", shell_arg(&id)),
        TestStubSelector::At { file, line, kind } => {
            let at = shell_arg(&format!("{file}:{line}"));
            match kind {
                Some(kind) => format!("--at {at} --kind {kind}"),
                None => format!("--at {at}"),
            }
        }
    }
}

/// The selector [`stub_selector_args`] prints. The ambiguity probe runs the
/// same resolver, with the same loaded configuration, that `agent stub` runs;
/// a configuration that cannot be loaded falls back to the defaults, and a
/// probe that finds no seams keeps the location form.
pub(crate) fn stub_selector(
    root: Option<&Path>,
    seam: &analysis::seams::RepoSeam,
    family: &str,
) -> TestStubSelector {
    let file = analysis::stable_path_text(seam.file());
    let line = seam.display_line();
    let ambiguous = root.is_some_and(|root| {
        let config = crate::config::load_for_root(root).unwrap_or_default();
        matches!(
            resolve_at_location(
                root,
                &config,
                &file,
                line,
                Some(family),
                &mut None,
                OldCondition::Unstated,
            ),
            Err(TestStubError::Ambiguous { .. })
        )
    });
    if ambiguous {
        TestStubSelector::SeamId(seam.id().as_str().to_string())
    } else {
        TestStubSelector::At {
            file,
            line,
            kind: Some(family.to_string()),
        }
    }
}

/// Whether `ripr agent stub --at` refuses the selector [`stub_selector_args`]
/// prints for `seam` as `no_gap_at_line`: its own shape is refused and another
/// seam of the kind in the function stubs instead (#11978). Printing that
/// command would offer a next step that refuses.
pub(crate) fn stub_selector_is_off_target(
    root: &Path,
    seam: &analysis::seams::RepoSeam,
    family: &str,
) -> bool {
    let TestStubSelector::At { file, line, kind } = stub_selector(Some(root), seam, family) else {
        return false;
    };
    let config = crate::config::load_for_root(root).unwrap_or_default();
    resolve_at_location(
        root,
        &config,
        &file,
        line,
        kind.as_deref(),
        &mut None,
        OldCondition::Unstated,
    )
    .is_ok_and(|resolution| resolution.at_off_target)
}

/// How a finding's MCP stub route command selects its seam.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StubRouteSeamChoice {
    /// `--at FILE:LINE --kind FAMILY` picks one seam.
    Location,
    /// `--at` must name `line` and `kind`, the ones `ripr check` prints, not
    /// the finding's own (#11978): the gap is another line's. A changed
    /// constant's consumer differs in both: its own family,
    /// `static_unknown`, is not a `--kind` value.
    Line { line: usize, kind: &'static str },
    /// `--at` would refuse as ambiguous; exactly one seam on the line produces
    /// a stub (`StubRouteDecision::SeamStub`, the route `ripr check` renders),
    /// so the command names `--seam-id ID`.
    SeamId(String),
    /// `--at` would refuse as ambiguous and no single seam id is validated,
    /// so no runnable stub command exists.
    Unrunnable,
}

fn stub_route_decision_was(decision: &StubRouteDecision) -> Option<String> {
    match decision {
        StubRouteDecision::Stub { was, .. } | StubRouteDecision::SeamStub { was, .. } => {
            was.clone()
        }
        _ => None,
    }
}

fn stub_route_seam_choice_from_decision(
    root: &Path,
    config: &RiprConfig,
    finding: &Finding,
    decision: Option<&StubRouteDecision>,
    seam_index: &mut Option<analysis::FileSeamIndex>,
) -> StubRouteSeamChoice {
    match decision {
        Some(StubRouteDecision::SeamStub { seam_id, .. }) => {
            StubRouteSeamChoice::SeamId(seam_id.clone())
        }
        Some(StubRouteDecision::Ambiguous { .. } | StubRouteDecision::Withheld { .. }) => {
            StubRouteSeamChoice::Unrunnable
        }
        decision => {
            // A refused or weak-oracle fold, and a route the resolver could
            // not build (an ambiguity that names no seam ids), can also come
            // from an ambiguous line; re-ask the `--at` resolver about the
            // finding's own line. Any off-target answer there fails closed,
            // whatever the route decided (#11978).
            let Some((file, at, kind)) = stub_route_location(finding, root) else {
                return StubRouteSeamChoice::Location;
            };
            let own = resolve_at_location(
                root,
                config,
                &file,
                at,
                Some(kind),
                seam_index,
                OldCondition::Unstated,
            );
            match &own {
                Err(TestStubError::Ambiguous { .. }) => return StubRouteSeamChoice::Unrunnable,
                Ok(resolution) if resolution.at_off_target => {
                    return StubRouteSeamChoice::Unrunnable;
                }
                _ => {}
            }
            match decision {
                Some(StubRouteDecision::Stub {
                    line,
                    kind: stub_kind,
                    ..
                }) if *line != at => StubRouteSeamChoice::Line {
                    line: *line,
                    kind: stub_kind,
                },
                _ => StubRouteSeamChoice::Location,
            }
        }
    }
}

/// The route decision `ripr check` would print for one finding (#22115).
#[cfg(test)]
pub(crate) fn stub_route_decision_for_finding(
    root: &Path,
    finding: &Finding,
    changed: Option<&ChangedLineIndex>,
) -> Option<StubRouteDecision> {
    let config = crate::config::load_for_root(root).unwrap_or_default();
    let mut index = None;
    stub_route_for_finding(root, &config, finding, changed, &mut index).map(|route| route.decision)
}

/// The selector and `--was` value MCP reads from the same route
/// `ripr check` renders (#22115).
pub(crate) fn stub_route_mcp_projection(
    root: &Path,
    finding: &Finding,
    changed: Option<&ChangedLineIndex>,
) -> (StubRouteSeamChoice, Option<String>) {
    let config = crate::config::load_for_root(root).unwrap_or_default();
    let mut index = None;
    // A changed constant has no seam of its own, so only a consumer's stub is
    // a command: the location form would name `--kind static_unknown`, which
    // `agent stub` rejects (#11978).
    if finding.probe.changed_const_name().is_some() {
        let route = stub_route_for_finding(root, &config, finding, changed, &mut index);
        return match route.map(|route| route.decision) {
            Some(StubRouteDecision::Stub {
                line, kind, was, ..
            }) => (StubRouteSeamChoice::Line { line, kind }, was),
            _ => (StubRouteSeamChoice::Unrunnable, None),
        };
    }
    // One seam on the line: the shape of the changed file alone names the
    // threshold `--was` states. The whole route classifies the package, so
    // only an ambiguous line, whose seam it picks, pays for that.
    if let Some((file, line, kind)) = stub_route_location(finding, root) {
        let old = OldCondition::of_finding(root, finding, changed);
        match resolve_at_location(root, &config, &file, line, Some(kind), &mut index, old) {
            // The gap is another line's: `agent stub` refuses that without
            // `--nearest`, so no command is named (#11978).
            Ok(resolution) if resolution.at_off_target => {
                return (StubRouteSeamChoice::Unrunnable, None);
            }
            // A line inside a multi-line gap: the whole route names the line.
            Ok(resolution) if resolution.at_note.is_some() => {}
            Ok(resolution) => {
                let was = resolution
                    .outcome
                    .ok()
                    .and_then(|stub| stub.replaced_condition);
                return (StubRouteSeamChoice::Location, was);
            }
            Err(TestStubError::Ambiguous { .. }) => {}
            Err(_) => return (StubRouteSeamChoice::Location, None),
        }
    }
    let route = stub_route_for_finding(root, &config, finding, changed, &mut index);
    let decision = route.as_ref().map(|route| &route.decision);
    let was = decision.and_then(stub_route_decision_was);
    let choice = stub_route_seam_choice_from_decision(root, &config, finding, decision, &mut index);
    (choice, was)
}

/// The route decision for one finding, from the resolver
/// `ripr agent stub --at` runs. `None` when the finding gets no route or the
/// resolver finds no seam there; nothing is printed then.
fn plan_stub_decision<'a>(
    root: &'a Path,
    config: &RiprConfig,
    finding: &'a Finding,
    changed: Option<&'a ChangedLineIndex>,
    hidden: bool,
    seam_index: &mut Option<analysis::FileSeamIndex>,
) -> Option<PendingStubDecision<'a>> {
    let old = OldCondition::of_finding(root, finding, changed);
    let (file, line, kind) = stub_route_location(finding, root)?;
    if hidden {
        // Hidden rows offer only syntax ambiguities from a single scoped file.
        analysis::seam_kind_for_probe_family(kind)?;
        scoped_file(root, &file)?;
    } else if let Some(name) = finding.probe.changed_const_name() {
        return const_consumer_route(
            &mut ConstConsumerRouteEnv {
                root,
                config,
                seam_index,
                old,
                changed,
            },
            &file,
            line,
            name,
        )
        .map(PendingStubDecision::Known);
    }
    let resolution =
        match resolve_at_location(root, config, &file, line, Some(kind), seam_index, old) {
            Ok(resolution) if !hidden => resolution,
            Err(TestStubError::Ambiguous { message, seam_ids }) if !seam_ids.is_empty() => {
                return Some(PendingStubDecision::Ambiguous(AmbiguousLine {
                    old,
                    ..ambiguous_line(
                        root,
                        config,
                        &file,
                        &finding.probe.expression,
                        message,
                        seam_ids,
                        seam_index,
                    )
                }));
            }
            _ => return None,
        };
    let mut resolution =
        reuse_classified_at_entry(root, config, &file, Some(kind), resolution, old, changed);
    // #10683: the classified reuse above retains weak-oracle guidance and
    // refreshes it from a complete file inventory, including a second,
    // stronger observer. Never advertise a stub command it will refuse.
    if let Some(guidance) = resolution.weak_oracle_guidance.take() {
        return Some(PendingStubDecision::Known(StubRouteDecision::WeakOracle {
            guidance,
        }));
    }
    // #21814: with the old condition unread, the new boundary may pass on
    // both versions, so `check` names the command without a value.
    let preview = |stub: &RustTestStub| {
        if resolution.old_condition_unknown {
            StubPreview::default()
        } else {
            StubPreview::of(stub)
        }
    };
    let decision = match resolution.outcome {
        // `--at` stubs the nearest gap when the finding's line holds none
        // (#6298). Print the line that stub is for, and only when asking for
        // that line resolves to the same seam, so the command shown is the
        // command that produces the stub it promises (#8444).
        // #20570: the nearest gap can be an unchanged line the tests already
        // check (rust-hex: a changed `val(..)?` call routed to the
        // `return Err(OddLength)` above it). A stub for it passes on the old
        // and the new code alike, so name that instead of offering it.
        Ok(_)
            if resolution.at_note.is_some()
                && resolution.grip_class == Some(SeamGripClass::StronglyGripped)
                && !same_code(&resolution.seam_expression, &finding.probe.expression) =>
        {
            StubRouteDecision::Refused {
                reason: checked_neighbor_reason(&file, resolution.seam_line),
            }
        }
        Ok(ref stub) if resolution.at_note.is_some() => {
            let seam_line = verified_seam_line(root, config, &file, kind, &resolution, seam_index)?;
            StubRouteDecision::Stub {
                file,
                line: seam_line,
                kind,
                preview: preview(stub),
                was: stub.replaced_condition.clone(),
            }
        }
        Ok(ref stub) => StubRouteDecision::Stub {
            file,
            line,
            kind,
            preview: preview(stub),
            was: stub.replaced_condition.clone(),
        },
        Err(refusal) => StubRouteDecision::Refused {
            reason: refusal.reason().to_string(),
        },
    };
    Some(PendingStubDecision::Known(decision))
}

/// Whether one of two expressions contains the other, whitespace aside: a
/// changed payload line inside a split `return Err(..)` and the seam for that
/// return are the same code, not neighbors.
fn same_code(seam: &str, changed: &str) -> bool {
    let squeezed = |text: &str| text.split_whitespace().collect::<String>();
    let (seam, changed) = (squeezed(seam), squeezed(changed));
    seam.contains(&changed) || changed.contains(&seam)
}

/// Why `check` offers no stub when the changed line holds no stub target and
/// the nearest one in the function is already discriminated by tests.
fn checked_neighbor_reason(file: &str, seam_line: usize) -> String {
    format!(
        "the changed line has no spot a stub can target, and the nearest one in this function ({file}:{seam_line}) is one existing tests already appear to check, so a stub there would not check your change"
    )
}

/// The line to print for a substituted `--at` resolution: the seam's own line,
/// only when asking for that line resolves to the same seam without a
/// substitution note, so the printed command produces the stub it promises
/// (#8444).
fn verified_seam_line(
    root: &Path,
    config: &RiprConfig,
    file: &str,
    kind: &str,
    resolution: &TestStubResolution,
    seam_index: &mut Option<analysis::FileSeamIndex>,
) -> Option<usize> {
    let seam_line = resolution.seam_line;
    let old = OldCondition::Unstated;
    resolve_at_location(root, config, file, seam_line, Some(kind), seam_index, old)
        .is_ok_and(|exact| exact.seam_id == resolution.seam_id && exact.at_note.is_none())
        .then_some(seam_line)
}

/// Seam kinds a constant's consumer is tried as, most common first.
const CONSUMER_KINDS: [&str; 4] = ["return_value", "predicate", "error_path", "match_arm"];

/// When the constant is a comparison limit on the use line, try predicate
/// first and keep `return_value` as the last fallback (#22282).
const CONSUMER_KINDS_COMPARISON_LIMIT: [&str; 4] =
    ["predicate", "error_path", "match_arm", "return_value"];

/// The most consuming functions of a changed constant tried for a stub.
const CONSUMER_FN_LIMIT: usize = 6;

struct ConstConsumerRouteEnv<'a> {
    root: &'a Path,
    config: &'a RiprConfig,
    seam_index: &'a mut Option<analysis::FileSeamIndex>,
    old: OldCondition<'a>,
    changed: Option<&'a ChangedLineIndex>,
}

/// A changed `const`/`static` has no seam, so the route goes to the first
/// function in the same file that names it: a stub for that function is the
/// place to pin the constant's effect. The first consumer that yields a stub
/// wins; otherwise the first refusal names why. `None` when no consumer is
/// found or none resolves, so nothing is printed.
fn const_consumer_route(
    env: &mut ConstConsumerRouteEnv<'_>,
    file: &str,
    const_line: usize,
    name: &str,
) -> Option<StubRouteDecision> {
    let raw = std::fs::read_to_string(env.root.join(file)).ok()?;
    let source = analysis::rust_source_text(raw.as_bytes()).text;
    let lines = source.lines().collect::<Vec<_>>();
    let code = code_lines_of(&source);
    // Test modules (the parser's governed `cfg(test)` inventory) are never
    // stub targets; an unparsed file has no consumer to find anyway.
    let test_start = analysis::governed_cfg_test_modules(&source)?
        .iter()
        .map(|module| source[..module.item_start].matches('\n').count() + 1)
        .min()
        .unwrap_or(lines.len() + 1);
    // The same name declared twice (an associated const per impl, a const
    // generic, a local `const`) cannot be told apart by spelling: no route.
    if code
        .iter()
        .filter(|text| declares_constant(text, name))
        .count()
        > 1
    {
        return None;
    }
    let mut seen_fns: Vec<(usize, usize)> = Vec::new();
    let mut tried = 0;
    let mut first_refusal = None;
    for index in 0..lines.len() {
        let line = index + 1;
        if line == const_line
            || line >= test_start
            || !code
                .get(index)
                .is_some_and(|code| names_identifier(code, name))
        {
            continue;
        }
        if seen_fns
            .iter()
            .any(|&(start, end)| (start..=end).contains(&line))
        {
            continue;
        }
        let Some(span) = owner_fn_line_span(&source, line) else {
            continue;
        };
        seen_fns.push(span);
        if is_test_fn(&lines, span.0) {
            continue;
        }
        tried += 1;
        if tried > CONSUMER_FN_LIMIT {
            break;
        }
        let code_line = code.get(index).map(String::as_str).unwrap_or("");
        // A comparison whose limit moved: only the predicate stub looks for an
        // input that tells the old limit from the new one (#22282).
        let limit_moved = resolve_at_location(
            env.root,
            env.config,
            file,
            line,
            Some("predicate"),
            env.seam_index,
            env.old,
        )
        .is_ok_and(|resolution| resolution.outcome.is_ok() && !resolution.old_condition_unknown);
        let kinds = if limit_moved {
            &CONSUMER_KINDS_COMPARISON_LIMIT[..1]
        } else {
            consumer_kinds_for_const_use(code_line, name)
        };
        for kind in kinds {
            let Ok(resolution) = resolve_at_location(
                env.root,
                env.config,
                file,
                line,
                Some(kind),
                env.seam_index,
                env.old,
            ) else {
                continue;
            };
            let mut resolution = reuse_classified_at_entry(
                env.root,
                env.config,
                file,
                Some(kind),
                resolution,
                env.old,
                env.changed,
            );
            if let Some(guidance) = resolution.weak_oracle_guidance.take() {
                return Some(StubRouteDecision::WeakOracle { guidance });
            }
            match resolution.outcome {
                Ok(ref stub) => {
                    let was = stub.replaced_condition.clone();
                    // The reference line may not hold the seam; print the
                    // seam's own line, or skip a consumer that cannot be
                    // reproduced exactly (#8444).
                    let stub_line = if resolution.at_note.is_some() {
                        match verified_seam_line(
                            env.root,
                            env.config,
                            file,
                            kind,
                            &resolution,
                            env.seam_index,
                        ) {
                            Some(seam_line) => seam_line,
                            None => continue,
                        }
                    } else {
                        line
                    };
                    return Some(StubRouteDecision::Stub {
                        file: file.to_string(),
                        line: stub_line,
                        kind,
                        // This resolution is shape-only. The printed
                        // command also consults the classified entry and
                        // can place the stub where a private constant is
                        // not nameable, so no input is promised (#20283).
                        preview: StubPreview::default(),
                        was,
                    });
                }
                Err(refusal) => {
                    first_refusal.get_or_insert(StubRouteDecision::Refused {
                        reason: refusal.reason().to_string(),
                    });
                }
            }
        }
    }
    first_refusal
}

/// Kind order for one line that names a changed constant in a consumer.
fn consumer_kinds_for_const_use(code_line: &str, name: &str) -> &'static [&'static str] {
    if constant_is_direct_comparison_operand(code_line, name) {
        &CONSUMER_KINDS_COMPARISON_LIMIT
    } else {
        &CONSUMER_KINDS
    }
}

/// Whether `>` before `(` closes a turbofish (`path::<Type>(`) rather than
/// starting a parenthesized comparison operand (`MAX>(v)`).
fn comparison_close_angle_is_turbofish(before: &str) -> bool {
    before
        .rfind("::<")
        .is_some_and(|start| !before[start + 3..].contains(';'))
}

/// Whether `name` is a direct operand of a comparison on `text`, not merely
/// mentioned (for example in `v + MAX`).
fn constant_is_direct_comparison_operand(text: &str, name: &str) -> bool {
    let mut index = 0;
    while index < text.len() {
        let Some(op_len) = comparison_operator_at(text, index) else {
            index += 1;
            continue;
        };
        let left = &text[..index];
        let right = &text[index + op_len..];
        if comparison_side_names_constant(left, true, name)
            || comparison_side_names_constant(right, false, name)
        {
            return true;
        }
        index += op_len;
    }
    false
}

/// The byte length of a relational or equality operator at `at`, or `None` for
/// `->`, `=>`, and other non-comparison uses of these characters.
fn comparison_operator_at(text: &str, at: usize) -> Option<usize> {
    let rest = text.get(at..)?;
    if rest.starts_with(">>") || rest.starts_with("<<") {
        return None;
    }
    if rest.starts_with(">=")
        || rest.starts_with("<=")
        || rest.starts_with("==")
        || rest.starts_with("!=")
    {
        return Some(2);
    }
    if rest.starts_with('>') {
        if rest.as_bytes().get(1) == Some(&b'(') && comparison_close_angle_is_turbofish(&text[..at])
        {
            return None;
        }
        if at > 0 {
            let prev = text.as_bytes()[at - 1];
            if prev == b'-' || prev == b'=' || prev == b'>' || prev == b'<' {
                return None;
            }
        }
        return Some(1);
    }
    if rest.starts_with('<') {
        if at > 0 {
            let prev = text.as_bytes()[at - 1];
            if prev == b'<' || prev == b':' {
                return None;
            }
        }
        return Some(1);
    }
    None
}

fn comparison_side_names_constant(side: &str, left_operand: bool, name: &str) -> bool {
    let Some(segment) = comparison_side_segment(side, left_operand) else {
        return false;
    };
    if segment_contains_binary_arithmetic(segment) {
        return false;
    }
    let token = if left_operand {
        last_identifier(segment)
    } else {
        first_identifier(segment)
    };
    let Some(token) = token else {
        return false;
    };
    direct_comparison_operand_name(token, name)
}

fn comparison_side_segment(side: &str, left_operand: bool) -> Option<&str> {
    if left_operand {
        let segment = side
            .rsplit("||")
            .next()?
            .rsplit("&&")
            .next()?
            .split("=>")
            .next()?
            .trim_end_matches([';', '{', '}', ')', ','])
            .trim_end();
        let segment = segment.strip_prefix("return ").unwrap_or(segment);
        let segment = strip_let_binding_prefix(segment).unwrap_or(segment);
        (!segment.is_empty()).then_some(segment)
    } else {
        let segment = side
            .trim_start()
            .split("||")
            .next()?
            .split("&&")
            .next()?
            .split(';')
            .next()?
            .split('{')
            .next()?
            .split("=>")
            .next()?
            .trim_end_matches([',', ')', ';'])
            .trim();
        let segment = segment
            .strip_prefix("if ")
            .or_else(|| segment.strip_prefix("else if "))
            .or_else(|| segment.strip_prefix("_ if "))
            .or_else(|| segment.strip_prefix("return "))
            .unwrap_or(segment)
            .trim_start_matches('(')
            .trim();
        let segment = strip_let_binding_prefix(segment).unwrap_or(segment).trim();
        (!segment.is_empty()).then_some(segment)
    }
}

fn strip_let_binding_prefix(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("let ")?;
    let (_, rhs) = rest.split_once('=')?;
    Some(rhs.trim())
}

fn last_identifier(text: &str) -> Option<&str> {
    let mut end = text.len();
    while end > 0 && text.as_bytes()[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 {
        let byte = text.as_bytes()[start - 1];
        if byte.is_ascii_alphanumeric() || byte == b'_' {
            start -= 1;
        } else if byte == b':' && start >= 2 && text.as_bytes()[start - 2] == b':' {
            start -= 2;
            while start > 0 {
                let prefix = text.as_bytes()[start - 1];
                if prefix.is_ascii_alphanumeric() || prefix == b'_' {
                    start -= 1;
                } else {
                    break;
                }
            }
            break;
        } else {
            break;
        }
    }
    (start < end).then(|| &text[start..end])
}

fn first_identifier(text: &str) -> Option<&str> {
    let start = text
        .char_indices()
        .find(|(_, ch)| ch.is_ascii_alphanumeric() || *ch == '_')
        .map(|(index, _)| index)?;
    let mut end = start;
    if text
        .get(start..)
        .is_some_and(|rest| rest.starts_with("Self::"))
    {
        end = start + "Self::".len();
    }
    while let Some(ch) = text[end..].chars().next() {
        if ch == '_' || ch.is_ascii_alphanumeric() || ch == ':' {
            end += ch.len_utf8();
        } else {
            break;
        }
    }
    (end > start).then(|| &text[start..end])
}

fn direct_comparison_operand_name(operand: &str, name: &str) -> bool {
    operand.strip_prefix("Self::").unwrap_or(operand).trim() == name
}

fn segment_contains_binary_arithmetic(segment: &str) -> bool {
    segment.contains("<<")
        || segment.contains(">>")
        || segment.contains(['+', '*', '/', '%'])
        || segment.char_indices().any(|(index, ch)| {
            ch == '-'
                && !segment[index + 1..].starts_with('>')
                && segment[..index]
                    .trim_end()
                    .chars()
                    .last()
                    .is_some_and(|prev| prev.is_ascii_alphanumeric() || prev == '_' || prev == ')')
        })
}

/// `source` with string, char and raw-string literals and comments blanked,
/// keeping every newline so line numbers hold. Block comments nest and
/// strings, raw strings and block comments may span lines; a leading `*` is
/// code (a dereference) unless a block comment is open. A `'` that opens no
/// char literal is a lifetime and stays.
fn code_lines_of(source: &str) -> Vec<String> {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let (mut block_depth, mut in_string, mut in_line_comment) = (0usize, false, false);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '\n' {
            in_line_comment = false;
            out.push('\n');
        } else if in_line_comment {
            out.push(' ');
        } else if block_depth > 0 {
            if c == '*' && next == Some('/') {
                block_depth -= 1;
                out.push_str("  ");
                i += 1;
            } else if c == '/' && next == Some('*') {
                block_depth += 1;
                out.push_str("  ");
                i += 1;
            } else {
                out.push(' ');
            }
        } else if in_string {
            if c == '\\' && next.is_some_and(|next| next != '\n') {
                out.push_str("  ");
                i += 1;
            } else {
                in_string = c != '"';
                out.push(' ');
            }
        } else if c == '"' {
            in_string = true;
            out.push(' ');
        } else if c == '/' && next == Some('/') {
            in_line_comment = true;
            out.push_str("  ");
            i += 1;
        } else if c == '/' && next == Some('*') {
            block_depth += 1;
            out.push_str("  ");
            i += 1;
        } else if let Some(end) = raw_string_end(&chars, i).or_else(|| char_literal_end(&chars, i))
        {
            for &blanked in &chars[i..end] {
                out.push(if blanked == '\n' { '\n' } else { ' ' });
            }
            i = end - 1;
        } else {
            out.push(c);
        }
        i += 1;
    }
    out.lines().map(str::to_string).collect()
}

/// The exclusive end of a raw string (`r"…"`, `r#"…"#`, `br"…"`) starting at
/// `at`, running to the end of the source when it never closes.
fn raw_string_end(chars: &[char], at: usize) -> Option<usize> {
    let after_prefix = match (chars[at], chars.get(at + 1)) {
        ('r', _) => at + 1,
        ('b', Some('r')) => at + 2,
        _ => return None,
    };
    if at > 0 && (chars[at - 1].is_alphanumeric() || chars[at - 1] == '_') {
        return None;
    }
    let hashes = chars[after_prefix..]
        .iter()
        .take_while(|&&c| c == '#')
        .count();
    if chars.get(after_prefix + hashes) != Some(&'"') {
        return None;
    }
    let body = after_prefix + hashes + 1;
    let closer = (body..chars.len()).find(|&k| {
        chars[k] == '"' && (1..=hashes).all(|offset| chars.get(k + offset) == Some(&'#'))
    });
    Some(closer.map_or(chars.len(), |k| k + 1 + hashes))
}

/// The exclusive end of a char literal (`'x'`, `'\\''`, `'\\u{1F600}'`)
/// starting at `at`; `None` for a lifetime.
fn char_literal_end(chars: &[char], at: usize) -> Option<usize> {
    if chars[at] != '\'' {
        return None;
    }
    match (chars.get(at + 1)?, chars.get(at + 2)) {
        ('\\', _) => (at + 3..chars.len().min(at + 12))
            .find(|&k| chars[k] == '\'')
            .map(|k| k + 1),
        (c, Some('\'')) if *c != '\'' && *c != '\n' => Some(at + 3),
        _ => None,
    }
}

/// Whether the function starting at `start` (1-based) is a test: one of the
/// attribute lines directly above it names `test`, `rstest` or `test_case`.
fn is_test_fn(lines: &[&str], start: usize) -> bool {
    let above = start.saturating_sub(1).min(lines.len());
    lines[..above]
        .iter()
        .rev()
        .take(8)
        .map(|text| text.trim())
        .take_while(|text| {
            !text.is_empty()
                && (text.starts_with("#[")
                    || text.starts_with("//")
                    || !text.ends_with(['{', '}', ';']))
        })
        .filter(|text| text.starts_with("#["))
        .any(|text| {
            let path = text[2..].split(['(', ']', '=']).next().unwrap_or("").trim();
            matches!(
                path.rsplit("::").next(),
                Some("test" | "rstest" | "test_case")
            )
        })
}

/// Whether `text` declares `name` as a `const` or `static`, as an item, a
/// local or a const generic parameter.
fn declares_constant(text: &str, name: &str) -> bool {
    let words = text
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    words
        .windows(2)
        .any(|window| matches!(window, ["const" | "static", declared] if *declared == name))
        || words
            .windows(3)
            .any(|window| matches!(window, ["static", "mut", declared] if *declared == name))
}

/// Whether `text` reads `name` as a whole identifier: not a field access (a
/// range `0..CAP` is a read), and
/// not behind a path other than `Self::`, `self::`, `crate::` or `super::`
/// (another module's or type's item of the same spelling).
fn names_identifier(text: &str, name: &str) -> bool {
    let is_ident = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(name).any(|(at, _)| {
        let before = &text[..at];
        if before.chars().next_back().is_some_and(is_ident)
            || text[at + name.len()..].chars().next().is_some_and(is_ident)
        {
            return false;
        }
        if before.ends_with('.') && !before.ends_with("..") {
            return false;
        }
        match before.strip_suffix("::") {
            Some(path) => {
                let segment = path
                    .rsplit(|c: char| !is_ident(c))
                    .next()
                    .unwrap_or_default();
                matches!(segment, "Self" | "self" | "crate" | "super")
            }
            None => true,
        }
    })
}

/// Resolve the selected route plus typed ambiguities for the eligible rows
/// from the first 20 omitted findings in report order, the stub-route cutoff
/// rather than the displayed Hidden window. Uses the stub command's root
/// config, disk guard and resolver. A shared seam index is reused when it
/// covers a file; alternating files may replace it.
pub(crate) fn check_stub_routes(
    root: &Path,
    check_config: &RiprConfig,
    output: &CheckOutput,
    seam_index: &mut Option<analysis::FileSeamIndex>,
) -> Vec<StubRoute> {
    let (selected, hidden) = crate::output::human::stub_route_subjects(output, check_config);
    if selected.is_none() && hidden.is_empty() {
        return Vec::new();
    }
    let Ok(config) = crate::config::load_for_root(root) else {
        return Vec::new();
    };
    // Every complete-workspace lookup below (entry facts, stub choices)
    // reads the same corpus: build its index once for the whole pass.
    analysis::with_shared_complete_preparation(|| {
        stub_routes_for_subjects(
            root,
            &config,
            selected,
            hidden,
            output
                .analysis_outcome
                .as_ref()
                .and_then(|outcome| outcome.changed_lines.as_ref()),
            seam_index,
        )
    })
}

fn stub_routes_for_subjects(
    root: &Path,
    config: &RiprConfig,
    selected: Option<&Finding>,
    hidden: Vec<&Finding>,
    changed: Option<&ChangedLineIndex>,
    seam_index: &mut Option<analysis::FileSeamIndex>,
) -> Vec<StubRoute> {
    let plans = selected
        .into_iter()
        .map(|finding| (finding, false))
        .chain(hidden.into_iter().map(|finding| (finding, true)))
        .filter_map(|(finding, hidden)| {
            let (file, line, _) = stub_route_location(finding, root)?;
            if !finding_text_is_on_disk(root, &file, line, &finding.probe.expression) {
                return None;
            }
            Some(PendingStubRoute {
                finding_id: finding.id.clone(),
                hidden,
                decision: plan_stub_decision(root, config, finding, changed, hidden, seam_index)?,
            })
        })
        .collect();
    let routes = finish_stub_routes(root, config, plans, |file, ids| {
        classify_stub_choices(root, config, file, ids)
    });
    // `ripr check` runs this lookup under what is left of its time budget. A
    // stub's syntax can resolve while the existing-test lookup behind it
    // (#10683) is stopped and reads as "no weak test", so routes finished
    // under a stopped lookup are withheld: a command named here might be one
    // `agent stub` refuses.
    if crate::analysis::cancellation::current_abort_kind().is_some() {
        return Vec::new();
    }
    routes
}

/// Whether the finding's expression is still written on disk where the
/// resolver will look. A `--diff` patch (a file or stdin) can disagree with
/// the checkout, and a removed-only finding names text the disk no longer
/// holds; the resolver reads the disk, so either would route to a seam the
/// finding never named.
///
/// After whitespace normalization at token boundaries, the expression must
/// equal one syntax node at the finding's line or a neighbor (hunk headers
/// can be one line off), or open one of those lines (a finding expression is
/// often a line fragment such as `None =>` or `if x > 3 {`). Never a
/// substring of the owner function: `n > cap` is not `n > capacity`, `a > 10`
/// neither is a node of nor opens `b - a > 10`, and the same text on a
/// distant line of the function does not vouch for this one (#17996,
/// #6689 item 8).
fn finding_text_is_on_disk(root: &Path, file: &str, line: usize, expression: &str) -> bool {
    let wanted = normalize_tokens(expression);
    if wanted.is_empty() || line == 0 {
        return false;
    }
    let Ok(source) = std::fs::read_to_string(root.join(file)) else {
        return false;
    };
    // An expression read off a list element or statement keeps its trailing
    // `,` or `;`, which an expression node does not.
    let bare = wanted.trim_end_matches([',', ';']);
    if analysis::syntax_node_texts_near_line(&source, line).is_some_and(|nodes| {
        nodes.iter().any(|node| {
            let node = normalize_tokens(node);
            node == wanted || node == bare
        })
    }) {
        return true;
    }
    let lines = source.lines().collect::<Vec<_>>();
    let span = expression.lines().count().max(1);
    [line.saturating_sub(1).max(1), line, line + 1]
        .into_iter()
        .filter_map(|start| lines.get(start - 1..start - 1 + span))
        .any(|window| opens_with_tokens(&normalize_tokens(&window.join(" ")), &wanted))
}

/// Whether normalized `text` starts with normalized `wanted` and the match
/// ends where the expression ends. A fragment that itself ends in an opener
/// or separator (`if x > 3 {`, `None =>`, `f(`) may be followed by anything;
/// otherwise the rest of the line must be empty or start with a closer,
/// separator, `=>` or a comment. So `n > cap` does not open `n > capacity`,
/// `n >` does not open `n >= cap`, and `a > 10` opens neither `a > 10 + b`,
/// `a > 10.5` nor `a > 10.max(b)` (#17996).
fn opens_with_tokens(text: &str, wanted: &str) -> bool {
    let Some(rest) = text.strip_prefix(wanted) else {
        return false;
    };
    if rest.is_empty() {
        return true;
    }
    let fragment_is_open = ["{", "=>", ",", ";", "(", "["]
        .iter()
        .any(|end| wanted.ends_with(end))
        || wanted
            .strip_suffix("else")
            .is_some_and(|head| !head.ends_with(|c: char| c.is_alphanumeric() || c == '_'));
    if fragment_is_open {
        return !(wanted.ends_with("else")
            && rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'));
    }
    [";", ",", ")", "]", "}", "{", "=>", "//", "/*"]
        .iter()
        .any(|end| rest.starts_with(end))
}

/// `text` with each whitespace run dropped, except where it separates two
/// identifier characters (`let x`, `a as u8`), where it stays one space so
/// `a b` and `ab` differ. String, raw-string and character literals are
/// copied byte for byte, so `x == "a  b"` and `x == "a b"` stay different
/// (#17996).
fn normalize_tokens(text: &str) -> String {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let chars = text.chars().collect::<Vec<_>>();
    let mut out = String::new();
    let mut pending_space = false;
    let mut index = 0;
    while let Some(&c) = chars.get(index) {
        if c.is_whitespace() {
            pending_space = true;
            index += 1;
            continue;
        }
        if pending_space && is_word(c) && out.chars().next_back().is_some_and(is_word) {
            out.push(' ');
        }
        pending_space = false;
        let literal_end = raw_string_end(&chars, index)
            .or_else(|| string_literal_end(&chars, index))
            .or_else(|| char_literal_end(&chars, index));
        match literal_end {
            Some(end) => {
                out.extend(chars.get(index..end).unwrap_or_default());
                index = end;
            }
            None => {
                out.push(c);
                index += 1;
            }
        }
    }
    out
}

/// The exclusive end of an ordinary string literal (`"…"`, `b"…"`) whose
/// opening `"` is at `at`, running to the end of the text when it never
/// closes.
fn string_literal_end(chars: &[char], at: usize) -> Option<usize> {
    if chars.get(at) != Some(&'"') {
        return None;
    }
    let mut index = at + 1;
    while let Some(&c) = chars.get(index) {
        match c {
            '\\' => index += 2,
            '"' => return Some(index + 1),
            _ => index += 1,
        }
    }
    Some(chars.len())
}

/// Byte offset of the start of a 1-based `line` in `source`.
fn byte_offset_of_line(source: &str, line: usize) -> Option<usize> {
    if line == 0 {
        return None;
    }
    let mut current = 1usize;
    for (index, ch) in source.char_indices() {
        if current == line {
            return Some(index);
        }
        if ch == '\n' {
            current += 1;
        }
    }
    (current == line).then_some(source.len())
}

/// When `--kind return_value` names a probe line that holds no inventory seam,
/// build a stub for the return on that line instead of substituting the
/// nearest gap (#8444 item 2).
fn return_value_direct_at_probe_line(
    root: &Path,
    candidates: &[AtCandidate<'_>],
    file: &str,
    line: usize,
    source: &str,
) -> Option<TestStubResolution> {
    let (fn_start, fn_end) = owner_fn_line_span(source, line)?;
    let owner = candidates.iter().find_map(|candidate| {
        let seam_line = candidate.seam().display_line();
        (fn_start <= seam_line && seam_line <= fn_end).then(|| candidate.seam().owner().to_string())
    })?;
    let raw_line = source.lines().nth(line.saturating_sub(1))?;
    let trimmed = raw_line.trim();
    if trimmed.is_empty() || matches!(trimmed, "}" | ")" | "};" | "),") {
        return None;
    }
    if trimmed.starts_with("let ")
        || trimmed.starts_with("const ")
        || trimmed.starts_with("use ")
        || (trimmed.ends_with(';') && !trimmed.starts_with("return"))
    {
        return None;
    }
    let expression = trimmed
        .trim_end_matches(',')
        .trim()
        .trim_end_matches(';')
        .trim();
    if expression.is_empty() {
        return None;
    }
    let line_start = byte_offset_of_line(source, line)?;
    let needle = trimmed.trim_end_matches(';').trim_end_matches(',');
    let trimmed_start = source[line_start..]
        .find(needle.trim_start())
        .map(|index| line_start + index)?;
    let crlf_pairs = CrlfPairPositions::build(source);
    let seam = RepoSeam::new_in_source(
        file,
        owner,
        SeamKind::ReturnValue,
        trimmed_start,
        line,
        expression,
        RequiredDiscriminator::ReturnValue {
            description: expression.to_string(),
        },
        ExpectedSink::ReturnValue,
        &crlf_pairs,
    );
    let outcome = if analysis::line_is_help_text(source, line) {
        Err(TestStubRefusal::HelpText)
    } else {
        rust_test_stub(&seam, None, source, Some(root))
    };
    Some(TestStubResolution {
        seam_id: seam.id().as_str().to_string(),
        owner: seam.owner().to_string(),
        source: source.to_string(),
        outcome,
        grip_class: None,
        at_note: None,
        at_off_target: false,
        next_repair: None,
        seam_line: line,
        seam_expression: expression.to_string(),
        weak_oracle_guidance: None,
        old_condition_unknown: false,
        was_scope: None,
    })
}

/// A `ripr check` finding line is the changed line, which is not always a
/// seam's own line. Candidates are the seams on that line, then the seams in
/// the same function nearest first, only those of seam kind `kind` when it
/// is given; the first one that yields a stub wins, and when none does, the
/// first candidate's refusal names why.
///
/// `return_value` is special (#8444 item 2): only seams on the requested line
/// are tried. A line with no `return_value` gap gets a direct stub for that
/// line's return probe or an explicit refusal, never a nearest-gap substitute.
fn resolve_at(
    root: &Path,
    config: &RiprConfig,
    candidates: Vec<AtCandidate<'_>>,
    file: &str,
    line: usize,
    kind: Option<AtKind<'_>>,
    old: OldCondition<'_>,
) -> Result<TestStubResolution, TestStubError> {
    // An empty list says nothing about its source; only the `--kind` path
    // gathers shape candidates, so without a kind it was a gap list.
    let noun = match (candidates.first(), kind) {
        (Some(AtCandidate::Classified(_)), _) | (None, None) => "reported gap",
        _ => "seam ripr can stub",
    };
    let in_file = candidates
        .into_iter()
        .filter(|candidate| paths_match(candidate.seam().file(), file))
        .collect::<Vec<_>>();
    let mut files = in_file
        .iter()
        .map(|candidate| candidate.seam().file().to_string_lossy().replace('\\', "/"))
        .collect::<Vec<_>>();
    files.sort();
    files.dedup();
    if files.len() > 1 {
        // A suffix like `src/lib.rs` can name several crates' files; reading
        // one file and applying another file's seam offsets would build a
        // stub for the wrong function.
        return Err(TestStubError::Ambiguous {
            message: format!(
                "{file} matches more than one file with gaps ({}); pass one of those paths or a seam ID",
                files.join(", ")
            ),
            seam_ids: Vec::new(),
        });
    }
    let Some(first) = in_file.first() else {
        // Name the parse failure: a file ripr cannot parse has no seams,
        // which is a static limit, not evidence that nothing changed.
        // Read the path the lookup scoped to: the raw `--at` text can differ
        // from it (`src\lib.rs`, `./src/lib.rs`, a `%`-encoded name).
        let read_path = scoped_file(root, file).unwrap_or_else(|| PathBuf::from(file));
        let unparsed = std::fs::read_to_string(root.join(read_path))
            .is_ok_and(|source| !analysis::rust_source_parses_cleanly(&source));
        let why = if unparsed {
            "; the file did not parse cleanly as current-edition Rust, so ripr has no seams for it"
        } else {
            ""
        };
        return Err(TestStubError::NotFound(format!(
            "no {noun} is in {file}{why}"
        )));
    };
    let source = read_owner_source(root, first.seam())?;
    let span = owner_fn_line_span(&source, line);
    let mut candidates = in_file
        .iter()
        .copied()
        .filter(|candidate| {
            let seam_line = candidate.seam().display_line();
            seam_line == line
                || span.is_some_and(|(start, end)| start <= seam_line && seam_line <= end)
        })
        .collect::<Vec<_>>();
    // With `--kind`, only a seam of the finding's kind speaks for it:
    // another kind's stub targets a different behavior (#6298) and its
    // refusal names the wrong blocker.
    if let Some(kind) = kind {
        candidates.retain(|candidate| candidate.seam().kind() == kind.seam_kind);
    }
    let return_value_exact_line =
        kind.is_some_and(|selected| selected.seam_kind == SeamKind::ReturnValue);
    if return_value_exact_line {
        candidates.retain(|candidate| candidate.seam().display_line() == line);
    }
    // A seam's `display_line` is where its expression starts, while `--at`
    // names the changed line. A predicate written across two lines starts on
    // the first one, so the seam that *contains* the named line is the one
    // the finding means, and a seam that merely starts there is not (#18472).
    let contains_named_line = |candidate: &AtCandidate<'_>| {
        candidate
            .seam()
            .span()
            .is_some_and(|span| span.start_line < line && line <= span.end_line)
    };
    candidates.sort_by_key(|candidate| {
        (
            !contains_named_line(candidate),
            candidate.seam().display_line().abs_diff(line),
        )
    });
    // A single-file parse lists every seam, not only the reported gaps, so
    // two disjoint seams of one kind that rank equally (`a > 10 && b > 20`)
    // cannot be told apart by `--at` and `--kind`. Picking the first could
    // stub a boundary the tests already pin, so refuse and name the seam
    // IDs. Nested seams (`return Err(E)` around `E`) are one behavior.
    if let [lead, rest @ ..] = candidates.as_slice()
        && matches!(lead, AtCandidate::Shape(_))
    {
        let rank = |candidate: &AtCandidate<'_>| {
            (
                candidate.seam().kind(),
                !contains_named_line(candidate),
                candidate.seam().display_line().abs_diff(line),
            )
        };
        let tied = std::iter::once(lead)
            .chain(
                rest.iter()
                    .filter(|candidate| rank(candidate) == rank(lead)),
            )
            .map(|candidate| candidate.seam())
            .collect::<Vec<_>>();
        // A one-line compound condition also has a seam for the whole
        // condition, starting where its first operand starts (#16996). It
        // encloses that operand's seam, so it is not another disjoint choice:
        // the line still holds one seam per operand, and naming the whole
        // condition would let a choice skip the operand the change touched.
        // Drop only such same-origin enclosing seams; a nested seam that
        // starts elsewhere keeps its existing treatment.
        let tied = tied
            .iter()
            .copied()
            .filter(|outer| {
                !tied.iter().any(|inner| {
                    inner.id() != outer.id()
                        && inner.byte_offset() == outer.byte_offset()
                        && inner.expression().len() < outer.expression().len()
                        && seam_spans_nest(outer, inner)
                })
            })
            .collect::<Vec<_>>();
        let disjoint = tied.iter().enumerate().any(|(index, a)| {
            tied[index + 1..]
                .iter()
                .any(|b| !seam_spans_nest(a, b) && !seam_spans_nest(b, a))
        });
        if disjoint {
            let ids = tied
                .iter()
                .map(|seam| format!("--seam-id {}", seam.id().as_str()))
                .collect::<Vec<_>>();
            return Err(TestStubError::Ambiguous {
                message: format!(
                    "{file}:{} holds more than one {} seam, so --at cannot pick one; pass one of: {}",
                    lead.seam().display_line(),
                    lead.seam().kind().as_str(),
                    ids.join(", ")
                ),
                seam_ids: tied
                    .iter()
                    .map(|seam| seam.id().as_str().to_string())
                    .collect(),
            });
        }
    }
    let mut first_refusal = None;
    for candidate in candidates.iter().copied() {
        let seam_line = candidate.seam().display_line();
        let mut resolution = candidate.resolution(root, config, source.clone(), old);
        // A finding line is the changed line, which need not hold a gap of
        // its own; when the stub is for a different line, say so (#6298).
        // `return_value` keeps only on-line candidates (#8444 item 2).
        let on_named_line = seam_line == line || contains_named_line(&candidate);
        if !return_value_exact_line && !on_named_line {
            resolution.at_note = Some(format!(
                "note: {file}:{line} has no stubbable gap; this stub is for the nearest one in `{}`, {file}:{seam_line}",
                resolution.owner
            ));
            resolution.at_off_target = true;
        }
        // An exact predicate selector has enough evidence to explain why its
        // input cannot distinguish the operators. A different line's stub
        // would discard that answer and write a test for a different predicate.
        if resolution.outcome.is_ok()
            || ((kind.is_some() || matches!(old, OldCondition::Stated(_)))
                && on_named_line
                && resolution
                    .outcome
                    .as_ref()
                    .is_err_and(|refusal| TestStubRefusal::INDISTINGUISHABLE.contains(refusal)))
        {
            return Ok(resolution);
        }
        first_refusal.get_or_insert(resolution);
    }
    if return_value_exact_line {
        let on_line_return_value = !candidates.is_empty();
        if !on_line_return_value
            && let Some(resolution) =
                return_value_direct_at_probe_line(root, &in_file, file, line, &source)
        {
            return Ok(resolution);
        }
    }
    if let Some(resolution) = first_refusal {
        return Ok(resolution);
    }
    let mut nearby = in_file;
    if let Some(kind) = kind {
        nearby.retain(|candidate| candidate.seam().kind() == kind.seam_kind);
    }
    nearby.sort_by_key(|candidate| candidate.seam().display_line().abs_diff(line));
    let listed = nearby
        .iter()
        .take(5)
        .map(|candidate| {
            format!(
                "{file}:{} (--seam-id {})",
                candidate.seam().display_line(),
                candidate.seam().id().as_str()
            )
        })
        .collect::<Vec<_>>();
    let nearest = if listed.is_empty() {
        "none".to_string()
    } else {
        listed.join(", ")
    };
    let missing = match kind {
        Some(kind) => format!(
            "no {} {noun} is in the function at {file}:{line}",
            kind.family
        ),
        // These candidates are the whole-code gaps. `ripr check` also judges
        // changed lines that hold no such spot (#15278), so "no gap is here"
        // would deny a finding it just printed for this line.
        None => format!(
            "no gap ripr can stub is in the function at {file}:{line}; `ripr check` can still report a changed line there, and its next step then says how to test it"
        ),
    };
    Err(TestStubError::NotFound(format!(
        "{missing}; nearest: {nearest}"
    )))
}

/// Whether `inner`'s source span lies within `outer`'s.
fn seam_spans_nest(outer: &RepoSeam, inner: &RepoSeam) -> bool {
    // An arm's display text starts at the pattern, but its identity offset
    // points at the arrow. Use parser ranges when both arms have them.
    if outer.kind() == SeamKind::MatchArm && outer.span().is_some() && inner.span().is_some() {
        return outer.strictly_encloses(inner);
    }
    outer.byte_offset() <= inner.byte_offset()
        && inner.byte_offset() + inner.expression().len()
            <= outer.byte_offset() + outer.expression().len()
}

/// The owner file as the seam index reads it (BOM dropped, `\r\n` read as
/// `\n`), so seam byte offsets land on the text they name in a CRLF
/// checkout too (#14230). [`write_test_stub`] maps offsets back to bytes.
fn read_owner_source(root: &Path, seam: &RepoSeam) -> Result<String, TestStubError> {
    std::fs::read_to_string(root.join(seam.file()))
        .map(|raw| analysis::rust_source_text(raw.as_bytes()).text.into_owned())
        .map_err(|error| {
            TestStubError::Operational(format!(
                "failed to read {}: {error}; check that the file still exists and is readable, then rerun",
                seam.file().display()
            ))
        })
}

fn resolution_for(
    root: &Path,
    config: &RiprConfig,
    entry: &ClassifiedSeam,
    source: String,
    old: OldCondition<'_>,
    changed: Option<&ChangedLineIndex>,
) -> TestStubResolution {
    let side = old.side(&entry.seam, &source);
    let outcome = rust_test_stub_for_classified_seam(root, entry, &source, was_of(&side));
    let was_scope = was_of(&side).and_then(|was| was_scope(&entry.seam, &source, was));
    let next_repair = outcome
        .as_ref()
        .ok()
        .and_then(|stub| next_repair_for(root, config, entry, stub));
    let weak_oracle_guidance =
        super::task_first::weak_oracle_guidance(entry, changed, Some(source.as_str()));
    TestStubResolution {
        seam_id: entry.seam.id().as_str().to_string(),
        owner: entry.seam.owner().to_string(),
        source,
        outcome,
        grip_class: Some(entry.class),
        at_note: None,
        at_off_target: false,
        next_repair,
        seam_line: entry.seam.display_line(),
        seam_expression: entry.seam.expression().to_string(),
        weak_oracle_guidance,
        old_condition_unknown: side == OldSide::Unknown,
        was_scope,
    }
}

/// The repair journey projection for one produced stub (#8727), or `None`
/// when the repair route cannot be established honestly. The fail-closed
/// flip is the same one the pilot's offered repair start uses
/// (`repair_packet_eligibility` plus `recommended_test_is_repair_edit_target`):
/// when it does not hold, the before phase would only refuse, so no start
/// command is offered. The packet renderer also refuses policy-omitted seams
/// (`AgentBriefPolicy::omission_reason_for_class`, applied in
/// `render_agent_packet_for_seam_with_report` before any packet is produced),
/// so a seam whose class is configured off gets no start command either —
/// the offered journey must not be one the packet would refuse. The surface
/// names the same `recommended_test_for` derivation the packet render writes
/// into `allowed_edit_surface` (or the edit cage's `recommended_test.file`
/// fallback), so it is the file the before-phase cage actually admits.
fn next_repair_for(
    root: &Path,
    config: &RiprConfig,
    entry: &ClassifiedSeam,
    stub: &RustTestStub,
) -> Option<StubNextRepair> {
    if AgentBriefPolicy::from_config(config)
        .omission_reason_for_class(entry.class, Some(entry.seam.file()))
        .is_some()
    {
        return None;
    }
    if !repair_packet_eligibility(entry).eligible()
        || !recommended_test_is_repair_edit_target(entry)
    {
        return None;
    }
    let surface = recommended_test_for(entry).file;
    // Compare as paths, not strings: the placement is a checkout-relative
    // path whose separators follow the host, the surface a stable `/`-joined
    // derivation, and both may sit under any worktree root.
    let placement_divergence =
        (!stub.placement.file().ends_with(&surface)).then(|| StubPlacementDivergence {
            stub_file: display_path(stub.placement.file()),
            packet_file: surface.clone(),
        });
    Some(StubNextRepair {
        start_command: format!(
            "ripr agent repair --root {} --seam-id {} --phase before",
            // Render the root with `root_path_display` before binding it, as
            // the CLI recovery paths do: `display_path` would rewrite a
            // literal backslash in a Unix checkout into a separator and the
            // pasted command would target another directory (#4287).
            shell_arg(&bound_root(&root_path_display(root))),
            shell_arg(entry.seam.id().as_str()),
        ),
        allowed_edit_surface: surface,
        placement_divergence,
    })
}

#[cfg(test)]
std::thread_local! {
    static INVENTORY_ENTRY_FACTS_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Test seam for #15996: the check budget running out exactly when the
    /// existing-test lookup starts, after the stub's syntax has resolved.
    static DEADLINE_AT_INVENTORY_ENTRY_FACTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What `ripr check` reads on the changed lines of a stubbed seam the
/// inventory reads as strongly gripped (#15278). The stub's disclosure says
/// "existing tests already discriminate it" from the whole-seam inventory;
/// when check reads the changed code there as a gap or a limit, that sentence
/// contradicts it. The seam's file is classified so the finding binds through
/// the same location join the repair start uses, but only once the change
/// check reads touches that file (#16082): a change elsewhere cannot touch
/// the seam, so it costs no classification. Any step that cannot be
/// established leaves the inventory's reading as it is.
pub(crate) fn check_reading_of_gripped_stub_seam(
    root: &Path,
    config: &RiprConfig,
    seam_id: &str,
) -> super::task_first::CheckReadingOfGrippedSeam {
    use super::task_first::CheckReadingOfGrippedSeam;
    let Ok(Some(location)) = analysis::locate_seam_file_at_with_config(root, config, seam_id)
    else {
        return CheckReadingOfGrippedSeam::Stands;
    };
    let Some(change) =
        super::task_first::live_check_diff_files_touching(root, None, &location.file)
    else {
        return CheckReadingOfGrippedSeam::Stands;
    };
    let Ok(scoped) = analysis::inventory_file_guidance_at_with_config(root, config, &location.file)
    else {
        return CheckReadingOfGrippedSeam::Stands;
    };
    let Some(entry) = scoped
        .classified
        .iter()
        .find(|entry| entry.seam.id().as_str() == seam_id)
    else {
        return CheckReadingOfGrippedSeam::Stands;
    };
    if entry.class != SeamGripClass::StronglyGripped {
        return CheckReadingOfGrippedSeam::Stands;
    }
    super::task_first::check_reading_of_gripped_seam(
        root,
        None,
        config,
        entry,
        &scoped.classified,
        change,
    )
}

/// Classified entry for a seam selected from a file parse (`--at --kind`).
/// Classification is not used to pick the seam (#5471); this lookup is
/// reused for placement and repair-route guards after successful selection,
/// as well as disclosure and the weak-oracle pointer (#10683). A failed or
/// empty inventory leaves `None` and cannot establish a repair route.
fn inventory_entry_facts(
    root: &Path,
    config: &RiprConfig,
    file: &str,
    seam_id: &str,
) -> Option<ClassifiedSeam> {
    #[cfg(test)]
    INVENTORY_ENTRY_FACTS_CALLS.with(|count| count.set(count.get() + 1));
    #[cfg(test)]
    if DEADLINE_AT_INVENTORY_ENTRY_FACTS.with(std::cell::Cell::get)
        && let Some(token) = crate::analysis::cancellation::current_token()
    {
        token.cancel(crate::analysis::cancellation::AnalysisAbortKind::DeadlineExceeded);
    }
    let relative = scoped_file(root, file)?;
    // Only the selected seam receives evidence (#13884): its entry equals the
    // whole-file inventory's, and the file's other seams are not classified
    // merely to be discarded.
    let scoped =
        analysis::inventory_diff_scoped_seam_at_with_config(root, config, &[relative], seam_id)
            .ok()?;
    // Disclosure only: a failed warm's stand-in class is not a real class.
    scoped.require_complete_evidence("test stub").ok()?;
    scoped
        .classified
        .iter()
        .find(|entry| entry.seam.id().as_str() == seam_id)
        .cloned()
}

/// Exact or path-suffix match in either direction, after normalizing
/// separators and a leading `./`, the same leniency `ripr explain` applies.
fn paths_match(stored: &Path, wanted: &str) -> bool {
    let normalize = |text: &str| {
        text.replace('\\', "/")
            .trim_start_matches("./")
            .trim_matches('/')
            .to_string()
    };
    let stored = normalize(&analysis::stable_path_text(stored));
    let wanted = normalize(wanted);
    !stored.is_empty()
        && !wanted.is_empty()
        && (stored == wanted
            || stored.ends_with(&format!("/{wanted}"))
            || wanted.ends_with(&format!("/{stored}")))
}

/// 1-based line of a byte offset in `source`.
pub(crate) fn line_of_offset(source: &str, offset: usize) -> usize {
    source
        .get(..offset)
        .map(|prefix| prefix.matches('\n').count() + 1)
        .unwrap_or(1)
}

/// Apply the stub: insert into the owner file, or create the new
/// integration file. Refuses when the owner file changed since the stub was
/// computed, or the new file already exists.
pub(crate) fn write_test_stub(
    root: &Path,
    resolution: &TestStubResolution,
    stub: &RustTestStub,
) -> Result<PathBuf, String> {
    let relative = stub.placement.file();
    // A committed `tests -> /elsewhere` link must not redirect the write or
    // the directory creation (#11477 item 4), and neither may a directory
    // swapped for a link after that check (#6688): the parent is opened once
    // inside the root and every later step goes through that handle.
    let create_parents = matches!(stub.placement, TestStubPlacement::NewIntegrationFile { .. });
    let target =
        crate::atomic_file::ContainedFile::open(root, relative, create_parents, "test stub")?;
    let read_current = || {
        target.read_to_string().map_err(|error| {
            format!(
                "failed to read {}: {error}; check that the file still exists and is readable, then rerun",
                target.display()
            )
        })
    };
    let failed_write =
        |error: std::io::Error| format!("failed to write test stub {}: {error}", target.display());
    match &stub.placement {
        TestStubPlacement::ExistingInlineModule { offset, .. }
        | TestStubPlacement::NewInlineModule { offset, .. } => {
            let current = read_current()?;
            if analysis::rust_source_text(current.as_bytes()).text != resolution.source {
                return Err(format!(
                    "{} changed after the stub was computed; rerun `ripr agent stub`",
                    relative.display()
                ));
            }
            // `offset` is in the index's reading; splice at the same place in
            // the bytes on disk, past any BOM and `\r` the reading dropped.
            let raw_offset = analysis::rust_source_raw_offset(current.as_bytes(), *offset);
            let (head, tail) = current.split_at_checked(raw_offset).ok_or_else(|| {
                format!(
                    "stub offset {offset} is outside {}; rerun `ripr agent stub`",
                    relative.display()
                )
            })?;
            let text = match_line_endings(&stub.text, &current);
            let updated = format!("{head}{text}{tail}");
            target.replace(updated.as_bytes()).map_err(failed_write)?;
        }
        TestStubPlacement::ExistingIntegrationFile { .. } => {
            let current = read_current()?;
            let separator = if current.ends_with('\n') || current.is_empty() {
                ""
            } else if is_predominantly_crlf(&current) {
                "\r\n"
            } else {
                "\n"
            };
            let text = match_line_endings(&stub.text, &current);
            let updated = format!("{current}{separator}{text}");
            target.replace(updated.as_bytes()).map_err(failed_write)?;
        }
        TestStubPlacement::NewIntegrationFile { .. } => {
            target
                .create_new(stub.text.as_bytes())
                .map_err(|error| {
                    format!(
                        "failed to create {}: {error}; if the file now exists, rerun `ripr agent stub` to append to it",
                        relative.display()
                    )
                })?;
        }
    }
    Ok(relative.to_path_buf())
}

/// The revalidated disposition of a stub that resolved as `already_present`
/// when `--write` would otherwise skip the file edit (#8990 review X3).
#[derive(Debug)]
pub(crate) enum AlreadyPresentRevalidation {
    /// Current bytes still hold the identical stub: the write stays a no-op.
    /// Carries the fresh resolution, so the report names the placement and
    /// run command the re-read found rather than the pre-edit ones.
    Current(Box<TestStubResolution>),
    /// The placement no longer holds the stub: this fresh resolution's stub
    /// is not `already_present`, so the caller writes it through the normal
    /// guarded path instead of reporting success from bytes the resolver
    /// read before a concurrent edit.
    Rewrite(Box<TestStubResolution>),
}

/// Re-resolve a seam whose stub resolved as `already_present`, immediately
/// before the CLI skips the write on that strength (#8990 review X3). The
/// first resolution read the placement file before this moment; a concurrent
/// editor can add or remove the stub in between, and the idempotent report
/// must never claim "already written" from bytes that were not re-read. A
/// seam that no longer resolves is a changed workspace, not a vanished
/// claim: the caller refuses with the rerun message, the same shape
/// `write_test_stub` uses for an owner file that changed after resolution.
pub(crate) fn revalidate_already_present_stub(
    root: &Path,
    config: &RiprConfig,
    selector: &TestStubSelector,
    was: Option<&str>,
) -> Result<AlreadyPresentRevalidation, String> {
    let fresh = resolve_test_stub_replacing(root, config, selector, was).map_err(|error| match error {
        TestStubError::Operational(message)
        | TestStubError::NotFound(message)
        | TestStubError::Ambiguous { message, .. }
        | TestStubError::UnsupportedLanguage(message) => {
            format!("{message}; the workspace changed after the stub was computed, so rerun `ripr agent stub`")
        }
    })?;
    match &fresh.outcome {
        Ok(stub) if stub.already_present => {
            Ok(AlreadyPresentRevalidation::Current(Box::new(fresh)))
        }
        Ok(_) => Ok(AlreadyPresentRevalidation::Rewrite(Box::new(fresh))),
        Err(refusal) => Err(format!(
            "the workspace changed after the stub was computed ({}: {}); rerun `ripr agent stub`",
            refusal.as_str(),
            refusal.reason()
        )),
    }
}

/// The stub is produced with `\n` line breaks. Splice it into a file that
/// is predominantly CRLF with CRLF breaks so the write does not leave mixed
/// line endings behind.
fn match_line_endings(text: &str, file: &str) -> String {
    if is_predominantly_crlf(file) {
        text.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        text.to_string()
    }
}

/// Whether most line breaks in `file` are CRLF (#17162).
fn is_predominantly_crlf(file: &str) -> bool {
    let crlf = file.matches("\r\n").count();
    let lf = file.matches('\n').count();
    crlf > 0 && crlf * 2 > lf
}

/// The root-relative manifest of the Cargo package that will own the stub:
/// the nearest `Cargo.toml` with a `[package]` table at or above the stub's
/// file, bounded by `root`. `None` when no package owns it, so no run command
/// is offered rather than one that would test a different package.
///
/// Only a missing manifest continues the walk: one that exists but cannot be
/// read (oversized, not a regular file, unreadable) ends it with `None`, so a
/// parent package is never named for a member it does not own.
pub(crate) fn package_manifest_for(root: &Path, stub: &RustTestStub) -> Option<PathBuf> {
    package_manifest_for_file(root, stub.placement.file())
}

/// Path form of [`package_manifest_for`] for a root-relative file that is not
/// spelled as a stub placement (for example a proposed packet test file).
pub(crate) fn package_manifest_for_file(root: &Path, file: &Path) -> Option<PathBuf> {
    for dir in file.ancestors().skip(1) {
        let manifest = dir.join("Cargo.toml");
        let text = match crate::bounded_input::read_metadata_toml(root.join(&manifest)) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        let Ok(parsed) = text.parse::<toml::Table>() else {
            continue;
        };
        if parsed.contains_key("package") {
            return Some(manifest);
        }
    }
    None
}

/// The cargo target name that runs the integration file `stub` is placed in:
/// an explicit `[[test]]` entry whose `path` is that file (its `name` wins, so
/// `name = "pricing"` for `tests/discount.rs` yields `pricing`), otherwise the
/// auto-discovered name (`tests/<stem>.rs` or `tests/<dir>/main.rs`) when
/// `autotests` is not disabled. `None` when the name cannot be established:
/// non-integration placement, no owning package, an unparsable manifest,
/// `autotests = false` without an explicit entry, an explicit entry that
/// shadows the inferred name, or `required-features` that a bare
/// `cargo test --test` would not enable.
#[cfg(test)]
fn integration_target_name(root: &Path, manifest: &Path, stub: &RustTestStub) -> Option<String> {
    match integration_target_lookup(root, manifest, stub) {
        TargetLookup::Name(name) => Some(name),
        TargetLookup::NotRegistered | TargetLookup::Unresolved => None,
    }
}

/// Outcome of resolving an integration file's cargo test target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TargetLookup {
    /// The file is the target with this name.
    Name(String),
    /// Manifest evidence shows the file is not registered under a name ripr
    /// can establish (discovery disabled, outside `tests/`, or a shadowed
    /// name). Ambiguous layouts are `Unresolved`, not this.
    NotRegistered,
    /// The manifest, edition or an entry could not be resolved, or the target
    /// is registered but not runnable by a bare command.
    Unresolved,
}

pub(crate) fn integration_target_lookup(
    root: &Path,
    manifest: &Path,
    stub: &RustTestStub,
) -> TargetLookup {
    lookup_inner(root, manifest, stub).unwrap_or(TargetLookup::Unresolved)
}

fn lookup_inner(root: &Path, manifest: &Path, stub: &RustTestStub) -> Option<TargetLookup> {
    use TargetLookup::{Name, NotRegistered, Unresolved};
    let (TestStubPlacement::NewIntegrationFile { file }
    | TestStubPlacement::ExistingIntegrationFile { file }) = &stub.placement
    else {
        return Some(Unresolved);
    };
    let text = crate::bounded_input::read_metadata_toml(root.join(manifest)).ok()?;
    let parsed = text.parse::<toml::Table>().ok()?;
    let package = parsed.get("package")?.as_table()?;
    let package_dir = manifest.parent().unwrap_or(Path::new(""));
    let relative = normalize_components(file.strip_prefix(package_dir).ok()?)?;
    let explicit: Vec<&toml::Table> = parsed
        .get("test")
        .and_then(toml::Value::as_array)
        .map(|entries| entries.iter().filter_map(toml::Value::as_table).collect())
        .unwrap_or_default();
    let entry_name = |entry: &toml::Table| -> Option<String> {
        entry
            .get("name")
            .and_then(toml::Value::as_str)
            .map(ToOwned::to_owned)
    };
    // Cargo prefers tests/<n>.rs over tests/<n>/main.rs when both exist.
    let sibling_file_exists = |name: &str| {
        root.join(package_dir)
            .join("tests")
            .join(format!("{name}.rs"))
            .is_file()
    };
    let dir_main_exists = |name: &str| {
        root.join(package_dir)
            .join("tests")
            .join(name)
            .join("main.rs")
            .is_file()
    };
    // A present `path` is the only candidate (an unusable one matches
    // nothing); the name-based default applies only when `path` is absent.
    let entry_matches = |entry: &toml::Table| -> bool {
        match entry.get("path") {
            Some(path) => path
                .as_str()
                .and_then(|path| normalize_components(Path::new(path)))
                .is_some_and(|path| path == relative),
            None => entry_name(entry).is_some_and(|name| {
                relative == format!("tests/{name}.rs")
                    || relative == format!("tests/{name}/main.rs")
            }),
        }
    };
    let runnable = |entry: &toml::Table| {
        // `harness = false` targets are not run by a plain test command.
        entry
            .get("harness")
            .and_then(toml::Value::as_bool)
            .unwrap_or(true)
    };
    let enabled = |entry: &toml::Table| {
        entry
            .get("required-features")
            .and_then(toml::Value::as_array)
            .is_none_or(Vec::is_empty)
    };
    if let Some(entry) = explicit.iter().find(|entry| entry_matches(entry)) {
        // Cargo drops a name-only entry when both layouts exist.
        if entry.get("path").is_none()
            && entry_name(entry)
                .is_some_and(|name| sibling_file_exists(&name) && dir_main_exists(&name))
        {
            return Some(Unresolved);
        }
        return Some(
            match entry_name(entry)
                .filter(|name| !name.trim().is_empty())
                .filter(|_| enabled(entry) && runnable(entry))
            {
                Some(name) => Name(name),
                None => Unresolved,
            },
        );
    }
    // Cargo's default for `autotests`: on for edition 2018+, but in edition
    // 2015 any explicit `[[test]]` turns legacy auto-discovery off unless
    // `autotests = true` is written. Uncertain edition fails closed.
    let autotests = match package.get("autotests") {
        None => explicit.is_empty() || package_edition(root, manifest, package)? >= 2018,
        Some(value) => value.as_bool()?,
    };
    if !autotests {
        return Some(NotRegistered);
    }
    let Some(tail) = relative.strip_prefix("tests/") else {
        return Some(NotRegistered);
    };
    let inferred = match tail.split('/').collect::<Vec<_>>()[..] {
        [name] if name.ends_with(".rs") => name.trim_end_matches(".rs"),
        [dir, "main.rs"] => dir,
        _ => return Some(NotRegistered),
    };
    // Both tests/<n>.rs and tests/<n>/main.rs: cargo reports a duplicate target.
    if sibling_file_exists(inferred) && dir_main_exists(inferred) {
        return Some(Unresolved);
    }
    // An explicit entry with the inferred name but another path replaces the
    // auto-discovered target, so this file is not reachable under that name.
    if inferred.is_empty()
        || explicit
            .iter()
            .any(|entry| entry_name(entry).as_deref() == Some(inferred))
    {
        return Some(NotRegistered);
    }
    Some(Name(inferred.to_string()))
}

/// The command that runs just this test after the stub is in place.
/// `manifest` is the package manifest as the caller should spell it and
/// `target` the effective cargo test target from [`integration_target_name`].
/// `None` when an integration stub's target name is not established: a
/// command naming the file stem could fail, so none is offered.
/// The `[[test]]` entry that registers a stub's integration file when
/// [`integration_target_lookup`] found it `NotRegistered` (#16061): test
/// auto-discovery is off for the package (edition 2015 with an explicit
/// `[[test]]`, or `autotests = false`), so Cargo never builds the file until
/// it is declared. Offered only for a flat `tests/<name>.rs` file whose stem
/// is a plain target name that no explicit entry already uses; anything else
/// stays `None`, and the caller keeps its fail-closed line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TestTargetRegistration {
    /// The target name, the file's stem.
    pub(crate) name: String,
    /// The file relative to the package directory, as `path` is written.
    pub(crate) path: String,
}

impl TestTargetRegistration {
    /// The entry as TOML lines, ready to paste into the manifest.
    pub(crate) fn toml_lines(&self) -> [String; 3] {
        [
            "[[test]]".to_string(),
            format!("name = \"{}\"", self.name),
            format!("path = \"{}\"", self.path),
        ]
    }
}

pub(crate) fn test_target_registration(
    root: &Path,
    manifest: &Path,
    stub: &RustTestStub,
) -> Option<TestTargetRegistration> {
    if integration_target_lookup(root, manifest, stub) != TargetLookup::NotRegistered {
        return None;
    }
    let (TestStubPlacement::NewIntegrationFile { file }
    | TestStubPlacement::ExistingIntegrationFile { file }) = &stub.placement
    else {
        return None;
    };
    let package_dir = manifest.parent().unwrap_or(Path::new(""));
    let relative = normalize_components(file.strip_prefix(package_dir).ok()?)?;
    let name = relative.strip_prefix("tests/")?.strip_suffix(".rs")?;
    let plain = !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
    if !plain {
        return None;
    }
    let parsed = crate::bounded_input::read_metadata_toml(root.join(manifest))
        .ok()?
        .parse::<toml::Table>()
        .ok()?;
    let taken = parsed
        .get("test")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_table)
        .any(|entry| entry.get("name").and_then(toml::Value::as_str) == Some(name));
    (!taken).then(|| TestTargetRegistration {
        name: name.to_string(),
        path: relative.clone(),
    })
}

/// `package` adds an explicit `-p` (#17235) for a manifest whose package
/// Cargo would not select by default: see [`package_outside_default_members`].
pub(crate) fn run_command(
    manifest: &str,
    package: Option<&str>,
    stub: &RustTestStub,
    target: Option<&str>,
) -> Option<String> {
    let select = package
        .map(|package| format!(" -p {}", shell_arg(package)))
        .unwrap_or_default();
    match &stub.placement {
        TestStubPlacement::NewIntegrationFile { .. }
        | TestStubPlacement::ExistingIntegrationFile { .. } => Some(format!(
            "cargo test --manifest-path {manifest}{select} --test {} {}",
            shell_arg(target?),
            stub.test_name
        )),
        _ => Some(format!(
            "cargo test --manifest-path {manifest}{select} {}",
            stub.test_name
        )),
    }
}

/// The package name to pass as `-p` when running through `manifest` (#17235).
/// A manifest that defines both a package and a workspace selects the
/// workspace's `default-members` when no package is named; if that list
/// leaves the root package out, a run would not reach the root package's
/// tests. `None` when Cargo already selects the package (no `[workspace]`,
/// no `default-members`, or a list that names the root) or when the manifest
/// cannot be read.
pub(crate) fn package_outside_default_members(root: &Path, manifest: &Path) -> Option<String> {
    let parsed = crate::bounded_input::read_metadata_toml(root.join(manifest))
        .ok()?
        .parse::<toml::Table>()
        .ok()?;
    let name = parsed.get("package")?.as_table()?.get("name")?.as_str()?;
    let defaults = parsed
        .get("workspace")?
        .as_table()?
        .get("default-members")?
        .as_array()?;
    let names_root = defaults.iter().any(|member| {
        member
            .as_str()
            .and_then(|member| normalize_components(Path::new(member)))
            .is_some_and(|member| member.is_empty())
    });
    (!names_root && !name.is_empty()).then(|| name.to_string())
}

/// The suggested `cargo test` command for a new Rust test `test_name` in
/// root-relative `test_file` (#22077). Selecting the owning package manifest
/// (and `-p` when the root package is outside `default-members`) keeps a run
/// from the repository root from executing 0 tests in another default package.
/// Falls back to the bare filter when no owning package manifest is readable,
/// or when the file path is not root-relative; the command remains advisory
/// until the proposed test exists (`suggested_test_command_status`).
pub(crate) fn suggested_new_test_run_command(
    root: &Path,
    test_file: &str,
    test_name: &str,
) -> String {
    let filter = shell_arg(test_name);
    // `recommended_test.file` uses stable/display path escaping (`%25` for a
    // literal `%`, `%5C` for a Unix backslash), so decode with the shared owner
    // before looking up `Cargo.toml` on disk.
    let decoded_file = crate::analysis::decode_stable_path_text(test_file);
    let file_path = decoded_file.strip_prefix(".").unwrap_or(&decoded_file);
    if file_path.is_absolute()
        || file_path.components().any(|component| {
            !matches!(
                component,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
    {
        return format!("cargo test {filter}");
    }
    let Some(manifest) = package_manifest_for_file(root, file_path).filter(|path| {
        path.components().all(|component| {
            matches!(
                component,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
    }) else {
        return format!("cargo test {filter}");
    };
    // A non-UTF-8 Unix manifest path cannot be spelled losslessly in a UTF-8
    // command string here; keep the bare-filter fallback instead of U+FFFD.
    if manifest.to_str().is_none() {
        return format!("cargo test {filter}");
    }
    // Preserve literal Unix backslashes (`%5C` in the stable path) while
    // normalizing Windows separators, matching other manifest renderers.
    let manifest_text = root_path_display(&manifest);
    let clean_manifest = manifest_text.strip_prefix("./").unwrap_or(&manifest_text);
    // A leading `-` makes Cargo read the `--manifest-path` value as a flag.
    let manifest_display = if clean_manifest.starts_with('-') {
        format!("./{clean_manifest}")
    } else {
        clean_manifest.to_string()
    };
    let manifest_arg = shell_arg(&manifest_display);
    let package = package_outside_default_members(root, &manifest);
    let select = package
        .map(|name| format!(" -p {}", shell_arg(&name)))
        .unwrap_or_default();
    format!("cargo test --manifest-path {manifest_arg}{select} {filter}")
}

/// The native command that runs one named Rust test in `test_file` (#14320),
/// spelled exactly as `ripr agent stub` spells its run command: an
/// integration file runs as `--test TARGET NAME` once its cargo target name
/// is established and plain. `None` for everything else, including inline
/// module tests: whether a by-name run reaches an inline file depends on
/// `[lib] test`, `cfg` and feature gates, and `#[path]` resolution that a
/// static walk cannot settle, so no command is offered rather than one that
/// runs 0 tests and exits 0.
pub(crate) fn focused_test_run_command(
    root: &Path,
    test_file: &str,
    test_name: &str,
) -> Option<String> {
    let plain_name = !test_name.is_empty()
        && test_name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !plain_name {
        return None;
    }
    let resolved = focused_integration_target(root, test_file)?;
    let integration = RustTestStub {
        placement: TestStubPlacement::ExistingIntegrationFile {
            file: resolved.file,
        },
        test_name: test_name.to_string(),
        text: String::new(),
        already_present: false,
        fill_ins: Vec::new(),
        derived_inputs: Vec::new(),
        receiver_setup: None,
        input_setup: None,
        replaced_condition: None,
    };
    let package = package_outside_default_members(root, &resolved.manifest);
    run_command(
        &resolved.manifest_arg,
        package.as_deref(),
        &integration,
        Some(&resolved.target),
    )
}

/// The command that produces a new-test proposal's focused result (#16186):
/// libtest JSON events for every test in the proposed integration file's own
/// cargo target, run through its package manifest so a workspace member that
/// is not a default member is still the package that runs. No test-name
/// filter: the name the agent writes may differ from the suggested one, and
/// a filter that matched nothing would yield a result with no counted test.
/// Libtest JSON is unstable, so the command selects a nightly toolchain.
/// `None` under the same conditions as [`focused_test_run_command`], so an
/// inline test keeps the generic guidance.
///
/// The package is named explicitly (`-p`): a workspace root manifest that
/// also defines a package selects the workspace's default members, not that
/// package, when no package is given. A proposed flat file whose sibling
/// directory target (`tests/NAME/main.rs`) already exists gets no command:
/// creating the file makes that target name ambiguous to Cargo.
pub(crate) fn focused_result_run_command(root: &Path, test_file: &str) -> Option<String> {
    let resolved = focused_integration_target(root, test_file)?;
    let file = root.join(&resolved.file);
    if !file.exists() && file.with_extension("").join("main.rs").is_file() {
        return None;
    }
    let text = crate::bounded_input::read_metadata_toml(root.join(&resolved.manifest)).ok()?;
    let parsed = text.parse::<toml::Table>().ok()?;
    let package = parsed.get("package")?.as_table()?.get("name")?.as_str()?;
    if package.is_empty() {
        return None;
    }
    Some(format!(
        "cargo +nightly test --manifest-path {} -p {} --test {} -- -Z unstable-options --format json",
        resolved.manifest_arg,
        shell_arg(package),
        resolved.target
    ))
}

/// A Rust integration test file's resolved package manifest and plain cargo
/// target name.
struct FocusedIntegrationTarget {
    /// The file as the stub placement spells it.
    file: PathBuf,
    /// The package manifest, relative to the root.
    manifest: PathBuf,
    /// The manifest as a shell-ready argument.
    manifest_arg: String,
    target: String,
}

/// The shell-ready manifest and plain cargo target name of a Rust
/// integration test file, with the file as the stub placement spells it.
fn focused_integration_target(root: &Path, test_file: &str) -> Option<FocusedIntegrationTarget> {
    let spelled = test_file.replace('\\', "/");
    let file = PathBuf::from(spelled.strip_prefix("./").unwrap_or(&spelled));
    if file.extension().and_then(std::ffi::OsStr::to_str) != Some("rs") {
        return None;
    }
    let integration = RustTestStub {
        placement: TestStubPlacement::ExistingIntegrationFile { file: file.clone() },
        test_name: String::new(),
        text: String::new(),
        already_present: false,
        fill_ins: Vec::new(),
        derived_inputs: Vec::new(),
        receiver_setup: None,
        input_setup: None,
        replaced_condition: None,
    };
    let manifest = package_manifest_for(root, &integration)?;
    let target = match integration_target_lookup(root, &manifest, &integration) {
        // A manifest `[[test]] name` is printed into a copyable command, so
        // only a plain cargo target name is offered; anything else fails
        // closed instead of being run by the developer's shell.
        TargetLookup::Name(name)
            if !name.starts_with('-')
                && !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') =>
        {
            name
        }
        _ => return None,
    };
    let joined = root.join(&manifest);
    // A literal `\` in a Unix checkout root is part of the path, so the
    // manifest renders natively, as the repair start command renders it.
    let display = root_path_display(joined.strip_prefix(".").unwrap_or(&joined));
    Some(FocusedIntegrationTarget {
        file,
        manifest,
        manifest_arg: shell_arg(&display),
        target,
    })
}

#[cfg(test)]
mod tests;

#[cfg(all(test, feature = "lang-rust"))]
#[path = "test_stub_inventory_tests.rs"]
mod inventory_lookup_tests;

#[cfg(all(test, feature = "lang-rust"))]
#[path = "const_consumer_route_tests.rs"]
mod const_consumer_route_tests;
