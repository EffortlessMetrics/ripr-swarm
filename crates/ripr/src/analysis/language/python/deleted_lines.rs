//! Removed-only Python probes (#7587, RIPR-SPEC-0156).
//!
//! A deleted behavior line that no added line pairs with left no record at
//! all: a pure deletion, or a code line whose comment pairs by content with a
//! re-added comment, read as "no behavioral candidates". The Rust adapter keeps
//! such a line as a removed-only probe whose `source_currentness` says it is
//! base-side evidence (`currentness_matrix_tail`); this module does the same
//! for Python. A base-side record is never a candidate edit target, so every
//! counted, gated, annotated and diagnostic surface skips it (#3281).

use super::classify::{
    ChangeSite, OldGuardView, classify_change_for_owner_with_value_origins,
    is_python_declaration_line,
};
use super::no_behavior::is_python_no_behavior_line_at;
use super::related_tests::RelatedCandidateMemo;
use super::{
    ChangedFile, Finding, PythonNoBehaviorContext, PythonOwner, PythonTest, is_python_import_line,
    is_python_structural_line, line_is_in_ranges, normalize_python_expression, normalized_path,
};
use crate::analysis::diff::ChangedLine;
use crate::analysis::probes::{collision_ordinals, collision_rank_key};
use crate::domain::{Probe, SourceCurrentness};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

/// The probe id before any `.N` collision ordinal; a fingerprint is hex, so a
/// dot followed by digits is always an ordinal.
fn base_probe_id(id: &str) -> &str {
    match id.rsplit_once('.') {
        Some((base, ordinal))
            if !ordinal.is_empty() && ordinal.bytes().all(|b| b.is_ascii_digit()) =>
        {
            base
        }
        _ => id,
    }
}

/// A deleted-line finding awaiting its collision ordinal.
struct PendingDeleted {
    finding: Finding,
    original_probe: Probe,
    origins: crate::value_origins::ValueOrigins,
    key: [u8; 32],
}

/// What the old side of one changed file says about its removed lines.
pub(super) struct OldSideRanges<'a> {
    pub(super) docstrings: &'a [RangeInclusive<usize>],
    /// Removed string data, including a value replaced by a docstring (#21928).
    pub(super) literal_edits: &'a BTreeMap<usize, super::multiline_separator::LiteralEdit>,
    pub(super) imports: &'a [RangeInclusive<usize>],
    /// Bodies of `if TYPE_CHECKING:` in the old file: they never ran, so a
    /// line deleted from one deleted no behavior (#14156).
    pub(super) type_checking_only: &'a [RangeInclusive<usize>],
    /// Lines of a statement that only lost, gained or retyped a `typing.cast`
    /// (#21934).
    pub(super) cast_only: &'a BTreeSet<usize>,
    /// Old-side lines that start inside an open bracket, where a bare string
    /// is an argument rather than a docstring (#13875). `None` when the old
    /// file could not be lexed: every line then counts as inside brackets,
    /// so its string lines stay analyzed.
    pub(super) brackets: Option<&'a [RangeInclusive<usize>]>,
    /// The old file, rebuilt from the diff; `None` when the diff and the
    /// candidate file disagree.
    pub(super) source: Option<&'a str>,
    /// The owners of the old file, collected once for the file.
    pub(super) owners: &'a [PythonOwner],
}

/// The candidate source of the changed file, when it was read.
pub(super) type NewSource<'a> = Option<&'a str>;

/// One base-side finding per removed behavior line that no added line pairs
/// with. `counterparts` is the file's one pairing
/// (`ChangedFile::aligned_counterparts`); `findings` holds the file's
/// candidate-side findings so a repeated probe id numbers after them.
#[allow(
    clippy::too_many_arguments,
    reason = "deleted-line inputs plus explicit producer origin context"
)]
pub(super) fn deleted_line_findings_with_value_origins<'a>(
    changed: &ChangedFile,
    counterparts: &BTreeMap<usize, &ChangedLine>,
    old_side: &OldSideRanges<'_>,
    new_source: NewSource<'_>,
    owners: &[PythonOwner],
    compound_loop_owners: &super::range_activation::CompoundLoopOwners,
    tests: &'a [PythonTest],
    findings: &[Finding],
    value_origins: &mut crate::value_origins::ValueOrigins,
    related: &mut RelatedCandidateMemo<'a>,
) -> Vec<Finding> {
    let paired: BTreeSet<usize> = counterparts.values().map(|removed| removed.line).collect();
    let whole_match_arms = super::match_alternatives::whole_arm_edits(
        &changed.path,
        old_side.source,
        &changed.removed_lines,
        changed.added_lines.len(),
        |line| paired.contains(&line),
    );
    let re_headed = re_headed_lines(changed, counterparts);
    let mut ids: BTreeMap<String, usize> = BTreeMap::new();
    for finding in findings {
        *ids.entry(base_probe_id(&finding.probe.id.0).to_string())
            .or_default() += 1;
    }
    // A paired line is the candidate side's record, not this deletion's, so
    // it does not use up the one record a run inside a kept statement gets.
    let statement_lines = continuation_lines(changed, old_side.source, |removed| {
        !paired.contains(&removed.line)
            && is_removed_record_line(removed, old_side)
            && !opens_only_brackets(&removed.text)
    });
    let identity_context = old_side.source.and_then(super::PythonIdentityContext::new);
    let mut pending: Vec<PendingDeleted> = Vec::new();
    for removed in &changed.removed_lines {
        if paired.contains(&removed.line)
            || statement_lines.fragments.contains(&removed.line)
            || !is_removed_record_line(removed, old_side)
            || opens_only_brackets(&removed.text)
        {
            continue;
        }
        let removed_decorator = is_removed_decorator_line(removed, old_side);
        let owner = if removed_decorator {
            decorated_owner(
                changed,
                removed,
                &re_headed,
                &statement_lines.fragments,
                owners,
            )
        } else {
            deleted_line_owner(
                changed,
                removed,
                &re_headed,
                &statement_lines.statement_indent,
                new_source,
                owners,
            )
        };
        let Some(owner) = owner else {
            continue;
        };
        // The classification below gets no source, so an owner that runs
        // again inside a call is marked here from the new file, before the
        // old-side view copies it (#19548).
        let run_again = super::owner_reentry::marked_if_run_again(owner, owners, new_source);
        let owner = run_again.as_ref().unwrap_or(owner);
        // Evidence names the projected new-side coordinate, as the Rust
        // adapter records it; only the owner comes from a live neighbour.
        // A deleted decorator sits above the body, so no guard or membership
        // reading of the body applies to it (#18097).
        let old_guard = (!removed_decorator)
            .then(|| {
                old_guard_view(
                    changed,
                    removed,
                    owner,
                    new_source,
                    old_side.source,
                    &paired,
                )
            })
            .flatten();
        let site = ChangeSite {
            file: &changed.path,
            line: removed.new_side_line,
            owner,
            old_guard,
            deleted_membership: old_side
                .source
                .zip(new_source)
                .filter(|_| !removed_decorator)
                .map(
                    |(old_source, new_source)| super::classify::DeletedMembershipView {
                        old_source,
                        old_line: removed.line,
                        old_owners: old_side.owners,
                        new_source,
                    },
                ),
        };
        let mut finding_origins = crate::value_origins::ValueOrigins::default();
        let Some(mut finding) = classify_change_for_owner_with_value_origins(
            site,
            &removed.text,
            None,
            owners,
            tests,
            PythonNoBehaviorContext {
                whole_match_arm: whole_match_arms.get(&removed.line).copied(),
                sole_unpaired_line: changed.added_lines.is_empty()
                    && changed.removed_lines.len() == 1,
                loop_edit: compound_loop_owners
                    .get(&owner.symbol_id())
                    .copied()
                    .unwrap_or_default(),
                removed_decorator,
                ..Default::default()
            },
            // A deleted line is base-side evidence: the new-side guarded-arm
            // gate (#7392) stays off here; its old-side reading rides in
            // `site.old_guard` (#11889).
            None,
            Some(&mut finding_origins),
            Some(&mut *related),
        ) else {
            continue;
        };
        let original_probe = finding.probe.clone();
        let normalized = identity_context
            .as_ref()
            .and_then(|context| context.normalize_line(removed.line, &removed.text))
            .unwrap_or_else(|| normalize_python_expression(&removed.text));
        super::reidentify_python_finding(&mut finding, &normalized);
        let expression = removed.text.trim();
        // Same-text evidence is the only movement evidence; without it the
        // record stays `base_deleted` (RIPR-SPEC-0156).
        finding.source_currentness = if changed
            .added_lines
            .iter()
            .any(|added| added.text.trim() == expression)
        {
            SourceCurrentness::MovedOrRenamed
        } else {
            SourceCurrentness::BaseDeleted
        };
        // #15335: the old-file line; the location keeps the current-file position.
        finding.base_line = Some(removed.line);
        finding.probe.before = Some(removed.text.clone());
        finding.probe.after = None;
        let key = collision_rank_key(&finding.probe.id.0, &owner.symbol_id().0, &normalized);
        pending.push(PendingDeleted {
            finding,
            original_probe,
            origins: finding_origins,
            key,
        });
    }
    // Probes sharing an eight-hex base id are told apart by ordinal. Rank
    // them by payload digest rather than diff order, so the same two lines
    // keep their ids whichever order the diff lists them in (#8838).
    let entries: Vec<(&str, [u8; 32])> = pending
        .iter()
        .map(|record| (record.finding.probe.id.0.as_str(), record.key))
        .collect();
    let ordinals = collision_ordinals(&entries);
    let mut out = Vec::new();
    for (record, ordinal) in pending.into_iter().zip(ordinals) {
        let PendingDeleted {
            mut finding,
            original_probe,
            origins: mut finding_origins,
            ..
        } = record;
        // Candidate-side findings keep the unsuffixed id, so a deleted one
        // numbers after them.
        let ordinal = ordinal + ids.get(&finding.probe.id.0).copied().unwrap_or(0) as u32;
        if ordinal > 1 {
            finding.probe.id.0 = format!("{}.{ordinal}", finding.probe.id.0);
            finding.id = finding.probe.id.0.clone();
        }
        finding_origins.rebind_probe(&original_probe, &finding.probe);
        value_origins.extend(finding_origins);
        out.push(finding);
    }
    out
}

/// The old-side view of a removed line inside a function owner (#11889).
///
/// A deleted line in a guarded arm ran only when the guard accepted a call's
/// input. The guarded-arm reader walks the guards around a line in a source
/// text, so it is handed the old file with the owner re-spanned there. A
/// closed allow-list: the owner must be a single-line `def` whose header reads
/// the same in the new and the old file, and the nearest enclosing scope above
/// the line in the old file must be that header. Anything else answers `None`
/// and the existing verdict stands.
///
/// A removed `if`/`elif`/`while`/`else` header is read at its first removed
/// body line, so its own condition is among the guards walked.
pub(super) fn old_guard_view<'a>(
    changed: &ChangedFile,
    removed: &ChangedLine,
    owner: &PythonOwner,
    new_source: NewSource<'_>,
    old_source: Option<&'a str>,
    paired: &BTreeSet<usize>,
) -> Option<OldGuardView<'a>> {
    let new_source = new_source?;
    let old_source = old_source?;
    // A call row resolves imported constants on the new side, so an edited
    // module-level assignment could bind an old-side guard to a value the old
    // test never saw. Refuse the view when the diff touches one.
    if changed
        .removed_lines
        .iter()
        .chain(changed.added_lines.iter())
        .any(|line| is_module_assignment(&line.text))
    {
        return None;
    }
    let new_header = new_source
        .lines()
        .nth(owner.start_line.checked_sub(1)?)?
        .trim_end();
    let new_trimmed = new_header.trim_start();
    if !(new_trimmed.starts_with("def ") || new_trimmed.starts_with("async def "))
        || !new_trimmed.ends_with(':')
    {
        return None;
    }
    let old_lines: Vec<&str> = old_source.lines().collect();
    let removed_index = removed.line.checked_sub(1)?;
    let removed_text = old_lines.get(removed_index)?;
    if removed_text.trim() != removed.text.trim() {
        return None;
    }
    let mut threshold = indent_width(removed_text);
    let mut header_index = None;
    for index in (0..removed_index).rev() {
        let raw = old_lines[index];
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = indent_width(raw);
        if indent >= threshold {
            continue;
        }
        if trimmed.starts_with("def ")
            || trimmed.starts_with("async def ")
            || trimmed.starts_with("class ")
        {
            header_index = Some(index);
            break;
        }
        if indent == 0 {
            return None;
        }
        threshold = indent;
    }
    let header_index = header_index?;
    if old_lines[header_index].trim_end() != new_header {
        return None;
    }
    let header_indent = indent_width(old_lines[header_index]);
    let end_index = old_lines
        .iter()
        .enumerate()
        .skip(header_index + 1)
        .find(|(_, raw)| !raw.trim().is_empty() && indent_width(raw) <= header_indent)
        .map_or(old_lines.len(), |(index, _)| index);
    // A header opens a block whose first removed line carries the walk.
    let opens_block = ["if ", "elif ", "else", "while "]
        .iter()
        .any(|keyword| removed_text.trim().starts_with(keyword))
        && removed_text.trim_end().ends_with(':');
    let mut line = removed.line;
    if opens_block {
        // Every line of the block must itself be a deleted line no added line
        // pairs with: a guard dropped while any of its body is kept (dedented)
        // leaves that body running unguarded, which is not a deletion of the
        // block.
        let block_indent = indent_width(removed_text);
        let mut saw_body = false;
        for (index, raw) in old_lines.iter().enumerate().skip(removed_index + 1) {
            if raw.trim().is_empty() {
                continue;
            }
            if indent_width(raw) <= block_indent {
                break;
            }
            let deleted = changed
                .removed_lines
                .iter()
                .any(|candidate| candidate.line == index + 1);
            if !deleted || paired.contains(&(index + 1)) {
                return None;
            }
            saw_body = true;
        }
        if !saw_body {
            return None;
        }
        line += 1;
    }
    let mut old_owner = owner.clone();
    old_owner.start_line = header_index + 1;
    old_owner.end_line = end_index;
    Some(OldGuardView {
        owner: old_owner,
        source: old_source,
        line,
        parameters: header_parameter_names(new_trimmed),
    })
}

/// Whether a diff line is an unindented `NAME = value` / `NAME: T = value`.
fn is_module_assignment(text: &str) -> bool {
    if text.starts_with(char::is_whitespace) {
        return false;
    }
    let Some(eq) = text.find('=') else {
        return false;
    };
    let after = text.as_bytes().get(eq + 1).copied();
    if after == Some(b'=') || eq == 0 {
        return false;
    }
    let before = &text[..eq];
    if before.ends_with(['!', '<', '>', '+', '-', '*', '/', '%', '|', '&', '^', '@']) {
        return false;
    }
    let name = before.split(':').next().unwrap_or("").trim();
    !name.is_empty()
        && name
            .chars()
            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
        && !name.chars().next().is_some_and(|ch| ch.is_ascii_digit())
}

/// The parameter names of a single-line `def` header (`def f(self, a=1, *b,
/// c: int = 2, **d):`).
fn header_parameter_names(header: &str) -> Vec<String> {
    let Some(open) = header.find('(') else {
        return Vec::new();
    };
    let Some(close) = header.rfind(')') else {
        return Vec::new();
    };
    let inner = header.get(open + 1..close).unwrap_or_default();
    super::no_behavior::split_top_level_args(inner)
        .into_iter()
        .filter_map(|segment| {
            let name = segment
                .trim()
                .trim_start_matches('*')
                .split([':', '=', ' '])
                .next()?
                .trim();
            (!name.is_empty() && name != "/").then(|| name.to_string())
        })
        .collect()
}

/// Whether every identifier in a guard condition is an owner parameter (or a
/// keyword literal such as `None`). Module constants resolve on the new side,
/// which an old-side guard cannot trust, so a condition that names anything
/// else is refused (#11889).
pub(super) fn guard_names_only_parameters(condition: &str, parameters: &[String]) -> bool {
    let bytes = condition.as_bytes();
    let mut index = 0;
    let mut quote: Option<u8> = None;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(open) = quote {
            if byte == open {
                quote = None;
            }
            index += 1;
            continue;
        }
        if byte == b'\'' || byte == b'"' {
            quote = Some(byte);
            index += 1;
            continue;
        }
        if (byte.is_ascii_alphanumeric() || !byte.is_ascii()) || byte == b'_' {
            let start = index;
            while index < bytes.len()
                && ((bytes[index].is_ascii_alphanumeric() || !bytes[index].is_ascii())
                    || bytes[index] == b'_')
            {
                index += 1;
            }
            let word = &condition[start..index];
            let after_dot = start > 0 && bytes[start - 1] == b'.';
            let numeric = word.as_bytes()[0].is_ascii_digit();
            let keyword = ["and", "or", "not", "in", "is", "None", "True", "False"].contains(&word);
            if !(after_dot || numeric || keyword || parameters.iter().any(|name| name == word)) {
                return false;
            }
            continue;
        }
        index += 1;
    }
    true
}

/// A removed line that ran behavior: not a comment, blank line, docstring,
/// import, lone bracket or declaration. A removed `def`, `class` or decorator
/// deletes or re-shapes an owner, which this record does not describe.
fn is_removed_behavior_line(removed: &ChangedLine, old_side: &OldSideRanges<'_>) -> bool {
    if line_is_in_ranges(removed.line, old_side.docstrings)
        || line_is_in_ranges(removed.line, old_side.imports)
        || line_is_in_ranges(removed.line, old_side.type_checking_only)
        || old_side.cast_only.contains(&removed.line)
    {
        return false;
    }
    if old_side.literal_edits.contains_key(&removed.line) {
        return true;
    }
    !is_python_import_line(&removed.text)
        && !is_python_no_behavior_line_at(
            &removed.text,
            old_side
                .brackets
                .is_none_or(|ranges| line_is_in_ranges(removed.line, ranges)),
        )
        && !is_python_structural_line(&removed.text)
        && !is_python_declaration_line(&removed.text)
}

/// A removed record line: a behavior line, or a decorator of a definition
/// that lives on (#18097).
fn is_removed_record_line(removed: &ChangedLine, old_side: &OldSideRanges<'_>) -> bool {
    is_removed_behavior_line(removed, old_side) || is_removed_decorator_line(removed, old_side)
}

/// A removed `@name` decorator line outside the old file's docstrings,
/// `if TYPE_CHECKING:` bodies and open brackets (where a leading `@` would
/// continue a matrix product). Removing a decorator changes how every call
/// reaches the definition below it, so the deletion is a record of its own
/// rather than an owner reshape (#18097); `decorated_owner` keeps only one
/// whose function lives on.
fn is_removed_decorator_line(removed: &ChangedLine, old_side: &OldSideRanges<'_>) -> bool {
    !old_side.literal_edits.contains_key(&removed.line)
        && is_decorator_text(&removed.text)
        && !line_is_in_ranges(removed.line, old_side.docstrings)
        && !line_is_in_ranges(removed.line, old_side.type_checking_only)
        && old_side
            .brackets
            .is_some_and(|ranges| !line_is_in_ranges(removed.line, ranges))
}

/// `@name...` with an identifier after the `@`.
fn is_decorator_text(text: &str) -> bool {
    text.trim_start()
        .strip_prefix('@')
        .and_then(|rest| rest.chars().next())
        .is_some_and(|ch| ch == '_' || ch.is_alphabetic())
}

/// The live function or method owner a deleted decorator line decorated
/// (#18097). The removed lines below it in old-file order are passed over
/// while they are other decorators, fragments of a multi-line decorator, or
/// blank and comment lines; the first line after them is the decorated
/// header. When that header was itself deleted (and no added header replaced
/// it), the function went with its decorator and the deletion has no live
/// owner; any other removed line there is a shape this reading does not
/// claim, and resolves to none. The diff parser records the removed line at
/// the new-side line that follows it: that is the owner's `def` line, or a
/// line of its remaining decorator list. Class decorators are left out.
fn decorated_owner<'a>(
    changed: &ChangedFile,
    removed: &ChangedLine,
    re_headed: &BTreeMap<usize, usize>,
    fragments: &BTreeSet<usize>,
    owners: &'a [PythonOwner],
) -> Option<&'a PythonOwner> {
    let by_old_line: BTreeMap<usize, &ChangedLine> = changed
        .removed_lines
        .iter()
        .map(|line| (line.line, line))
        .collect();
    let mut old_line = removed.line;
    loop {
        old_line += 1;
        let Some(next) = by_old_line.get(&old_line) else {
            break;
        };
        let trimmed = next.text.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || is_decorator_text(&next.text)
            || fragments.contains(&next.line)
        {
            continue;
        }
        if is_python_declaration_line(&next.text) && re_headed.contains_key(&next.line) {
            break;
        }
        return None;
    }
    let at = removed.new_side_line;
    let file = normalized_path(&changed.path);
    owners
        .iter()
        .filter(|owner| owner.owner_kind.is_some())
        .filter(|owner| normalized_path(&owner.file) == file)
        .filter(|owner| {
            owner.start_line == at
                || owner
                    .decorator_lines
                    .is_some_and(|(first, _)| first <= at && at < owner.start_line)
        })
        .min_by_key(|owner| (owner.span_width(), owner.specificity_rank()))
}

/// The live owner that held the deleted line. The diff parser
/// records a removed line at the new-side line that follows it, so a line
/// deleted from the middle of a body sits inside its owner. A line deleted
/// from the end of a body sits after it, so the line before is the owner's
/// last line. Either owner must have its header indented less than the
/// deleted line, and when both qualify the narrower one held it: a method's
/// last line deleted where its class goes on is the method's, not the
/// class's. A line outside every `def` and `class` belongs to the module. A
/// line whose own
/// `def` or `class` was deleted with it belonged to an owner that no longer
/// exists, and resolves to none.
fn deleted_line_owner<'a>(
    changed: &ChangedFile,
    removed: &ChangedLine,
    re_headed: &BTreeMap<usize, usize>,
    statement_indent: &BTreeMap<usize, usize>,
    new_source: NewSource<'_>,
    owners: &'a [PythonOwner],
) -> Option<&'a PythonOwner> {
    let indent = statement_indent
        .get(&removed.line)
        .copied()
        .unwrap_or_else(|| indent_width(&removed.text));
    match removed_scope(changed, removed, indent, re_headed, statement_indent) {
        RemovedScope::Kept => {}
        // The new header stands where the block was, so the deletion can sit
        // at or before the first line of the owner that held it.
        RemovedScope::ReHeaded(header) => {
            if let Some(owner) = scope_owner(changed, header, owners) {
                return Some(owner);
            }
        }
        RemovedScope::Deleted => return None,
    }
    let at = removed.new_side_line;
    let before = at.checked_sub(1).filter(|&line| line > 0);
    let header_indent = |owner: &PythonOwner| {
        new_source
            .and_then(|source| source.lines().nth(owner.start_line.checked_sub(1)?))
            .map(indent_width)
    };
    let holds_it = |owner: &PythonOwner| header_indent(owner).is_some_and(|header| header < indent);
    let around_body =
        scope_owner(changed, at, owners).filter(|owner| owner.start_line < at && holds_it(owner));
    // The owner's last line is the last code line above the deletion: blank
    // and comment lines kept between the body and the deleted tail are not
    // part of any owner's span.
    let tail_line = last_code_line_before(new_source, at);
    let after_tail = tail_line.and_then(|tail| {
        scope_owner(changed, tail, owners)
            .filter(|owner| owner.end_line >= tail && owner.end_line < at && holds_it(owner))
    });
    if let Some(owner) = around_body
        .into_iter()
        .chain(after_tail)
        .min_by_key(|owner| (owner.span_width(), owner.specificity_rank()))
    {
        return Some(owner);
    }
    let inside_a_scope = |line: usize| scope_owner(changed, line, owners).is_some();
    if indent > 0
        && (inside_a_scope(at)
            || before.is_some_and(inside_a_scope)
            || tail_line.is_some_and(inside_a_scope))
    {
        return None;
    }
    // Held by no `def` or `class`: the module's, even where the deletion
    // projects past the module's last surviving line.
    let file = normalized_path(&changed.path);
    owners
        .iter()
        .find(|owner| owner.name == MODULE_OWNER && normalized_path(&owner.file) == file)
}

/// What became of the `def` or `class` header that enclosed a removed line.
enum RemovedScope {
    /// No removed header encloses the line.
    Kept,
    /// An added header, at this new-side line, replaced it.
    ReHeaded(usize),
    /// It was deleted with the line.
    Deleted,
}

/// Removed `def` and `class` lines an added header line replaced, with the
/// new-side line of that header: the owner they open lives on. The diff's
/// pairing says so, or the header is the only removed and the only added one
/// with its name and indent and both stand in one block of the diff, as when a
/// formatter joins a wrapped header and the pairing puts another line beside
/// it.
fn re_headed_lines(
    changed: &ChangedFile,
    counterparts: &BTreeMap<usize, &ChangedLine>,
) -> BTreeMap<usize, usize> {
    let mut found: BTreeMap<usize, usize> = BTreeMap::new();
    let added = headers_by_name(&changed.added_lines);
    let is_added = |line: usize| changed.added_lines.iter().any(|added| added.line == line);
    for (name, removed) in headers_by_name(&changed.removed_lines) {
        if let ([removed], Some([added])) =
            (removed.as_slice(), added.get(&name).map(Vec::as_slice))
            && removed.new_side_line <= added.line
            && (removed.new_side_line..added.line).all(is_added)
        {
            found.insert(removed.line, added.line);
        }
    }
    for (added_line, removed) in counterparts {
        if changed
            .added_lines
            .iter()
            .any(|added| added.line == *added_line && is_python_declaration_line(&added.text))
        {
            found.insert(removed.line, *added_line);
        }
    }
    found
}

fn headers_by_name(lines: &[ChangedLine]) -> BTreeMap<String, Vec<&ChangedLine>> {
    let mut by_name: BTreeMap<String, Vec<&ChangedLine>> = BTreeMap::new();
    for line in lines {
        if let Some(name) = header_name(&line.text) {
            by_name.entry(name).or_default().push(line);
        }
    }
    by_name
}

/// The indent, keyword and name a `def` or `class` line starts with.
fn header_name(text: &str) -> Option<String> {
    let trimmed = text.trim_start();
    let name_at = ["async def ", "def ", "class "]
        .iter()
        .find_map(|keyword| trimmed.strip_prefix(keyword))?
        .trim_start();
    let name = name_at
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .next()
        .filter(|name| !name.is_empty())?;
    let kind = trimmed.split_whitespace().next()?;
    Some(format!("{} {kind} {name}", indent_width(text)))
}

/// What became of the `def` or `class` that enclosed `removed`.
/// The walk goes back through the removed lines in old-file order while they
/// stay contiguous there (an added line interrupting the block takes no old
/// line, and the diff parser gives the lines after it a new coordinate), and
/// follows each shallower code line outward: an enclosing `if` leads on to the
/// `def` around it. A kept line breaks contiguity, and its owner is live; so
/// is a removed header an added header pairs with, as when only its
/// annotations changed. Continuation lines of a statement say nothing about
/// nesting and are passed over.
fn removed_scope(
    changed: &ChangedFile,
    removed: &ChangedLine,
    indent: usize,
    re_headed: &BTreeMap<usize, usize>,
    statement_indent: &BTreeMap<usize, usize>,
) -> RemovedScope {
    let by_old_line: BTreeMap<usize, &ChangedLine> = changed
        .removed_lines
        .iter()
        .map(|line| (line.line, line))
        .collect();
    let mut threshold = indent;
    let mut old_line = removed.line;
    while threshold > 0 {
        let Some(previous) = old_line
            .checked_sub(1)
            .and_then(|line| by_old_line.get(&line))
        else {
            return RemovedScope::Kept;
        };
        old_line = previous.line;
        if statement_indent.contains_key(&previous.line) {
            continue;
        }
        let trimmed = previous.text.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || continues_a_statement(&previous.text) {
            continue;
        }
        let previous_indent = indent_width(&previous.text);
        if previous_indent < threshold {
            if is_python_declaration_line(&previous.text) {
                return re_headed
                    .get(&previous.line)
                    .map_or(RemovedScope::Deleted, |added| {
                        RemovedScope::ReHeaded(*added)
                    });
            }
            threshold = previous_indent;
        }
    }
    RemovedScope::Kept
}

/// A line that closes a bracket opened above it, so its indent says nothing
/// about nesting: the `):` closing a multi-line `def` signature. A bare
/// `try:`, `else:` or `finally:` is a block header and still counts.
fn continues_a_statement(text: &str) -> bool {
    text.trim_start().starts_with([')', ']', '}'])
}

const MODULE_OWNER: &str = "<module>";

/// The narrowest `def` or `class` owner holding `line`; the module owner
/// spans the whole file, so it holds every line and is left out.
fn scope_owner<'a>(
    changed: &ChangedFile,
    line: usize,
    owners: &'a [PythonOwner],
) -> Option<&'a PythonOwner> {
    let file = normalized_path(&changed.path);
    owners
        .iter()
        .filter(|owner| owner.name != MODULE_OWNER)
        .filter(|owner| normalized_path(&owner.file) == file)
        .filter(|owner| line >= owner.start_line && line <= owner.end_line)
        .min_by_key(|owner| (owner.span_width(), owner.specificity_rank()))
}

/// The nearest line above `at` that holds code, skipping blank and
/// comment-only lines. Without the candidate source it is the line above.
fn last_code_line_before(new_source: NewSource<'_>, at: usize) -> Option<usize> {
    let Some(source) = new_source else {
        return at.checked_sub(1).filter(|&line| line > 0);
    };
    let lines: Vec<&str> = source.lines().collect();
    (1..at).rev().find(|&line| {
        lines.get(line - 1).is_some_and(|text| {
            let trimmed = text.trim();
            !trimmed.is_empty() && !trimmed.starts_with('#')
        })
    })
}

fn indent_width(text: &str) -> usize {
    text.len() - text.trim_start().len()
}

/// Removed lines that are fragments of a statement rather than records of
/// their own: inside an open bracket, inside a triple-quoted string, or after
/// a trailing backslash. A deleted statement's record is the line that starts
/// it; the others would each attach a fragment (`p,`, `) -> int:`, a string
/// body at column 0) to whatever owner their own indent suggests (#7690).
/// The state runs across each contiguous old-side run and restarts at a gap
/// from the state the old file's kept lines above it leave there. When that
/// state continues, the run deletes from inside a statement a kept line
/// starts (an argument of a kept call, a line of a kept string), and a
/// deleted statement whose first line is a lone opening bracket has no
/// behavior on that line: either way its first unpaired behavior line is
/// the deletion's record and the rest of that statement are fragments.
fn continuation_lines(
    changed: &ChangedFile,
    old_source: Option<&str>,
    is_behavior: impl Fn(&ChangedLine) -> bool,
) -> StatementLines {
    let mut lines = StatementLines::default();
    if changed.removed_lines.is_empty() {
        return lines;
    }
    let mut by_old_line: Vec<&ChangedLine> = changed.removed_lines.iter().collect();
    by_old_line.sort_by_key(|line| line.line);
    let old_states = states_before_each_line(old_source);
    let old_lines: Vec<&str> = old_source
        .map(|source| source.lines().collect())
        .unwrap_or_default();
    let mut start_indent = 0;
    let mut state = StatementState::default();
    let mut previous_line: Option<usize> = None;
    // The current statement has no record yet: it began on a kept line, or
    // on a removed line holding only an opening bracket.
    let mut record_pending = false;
    for line in by_old_line {
        if previous_line.is_none_or(|previous| previous + 1 != line.line) {
            // The kept old lines above the run decide its start: a string
            // they open is one the run closes.
            state = old_states
                .get(line.line.saturating_sub(1))
                .copied()
                .unwrap_or_default();
            record_pending = state.continues();
            if state.continues() {
                // The statement starts on a kept line above the run.
                let mut start = line.line.saturating_sub(1);
                while start > 1
                    && old_states
                        .get(start - 1)
                        .is_some_and(|before| before.continues())
                {
                    start -= 1;
                }
                start_indent = old_lines
                    .get(start.saturating_sub(1))
                    .map_or(0, |text| indent_width(text));
            }
        }
        if !state.continues() {
            record_pending = false;
        }
        let starts_a_statement = !state.continues();
        if starts_a_statement {
            start_indent = indent_width(&line.text);
        } else {
            lines.statement_indent.insert(line.line, start_indent);
        }
        if record_pending && is_behavior(line) {
            record_pending = false;
        } else if state.continues() {
            lines.fragments.insert(line.line);
        }
        state = state.after(&line.text);
        // A statement that opens with a lone bracket (`(` on its own line)
        // has no behavior on its first line, so its first behavior line
        // carries the record instead.
        if starts_a_statement && state.continues() && opens_only_brackets(&line.text) {
            record_pending = true;
        }
        previous_line = Some(line.line);
    }
    lines
}

/// Removed lines placed by the statement each sits in.
#[derive(Default)]
struct StatementLines {
    /// Lines that are not records of their own.
    fragments: BTreeSet<usize>,
    /// Lines that start inside an open statement, record lines included,
    /// with the indent of the line that starts it: their own indent says
    /// nothing about which block holds them.
    statement_indent: BTreeMap<usize, usize>,
}

/// The statement state at the start of each old-file line, by 0-based
/// index: entry `i` is the state after old lines `1..=i`. Without the old
/// file every run starts outside any statement, as a run of its own.
fn states_before_each_line(old_source: Option<&str>) -> Vec<StatementState> {
    let Some(source) = old_source else {
        return Vec::new();
    };
    let mut states = vec![StatementState::default()];
    let mut state = StatementState::default();
    for text in source.lines() {
        state = state.after(text);
        states.push(state);
    }
    states
}

/// A line holding nothing but opening brackets.
fn opens_only_brackets(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty() && trimmed.chars().all(|ch| matches!(ch, '(' | '[' | '{'))
}

/// Where a statement stands at the end of a line.
#[derive(Clone, Copy, Default)]
struct StatementState {
    /// Open `(`, `[` and `{` outside strings and comments.
    depth: usize,
    /// The quote character of an open triple-quoted string.
    triple: Option<char>,
    /// The line ended with a backslash outside any string or comment.
    backslash: bool,
}

impl StatementState {
    fn continues(self) -> bool {
        self.depth > 0 || self.triple.is_some() || self.backslash
    }

    fn after(mut self, text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let tripled = |at: usize, quote: char| {
            chars.get(at + 1) == Some(&quote) && chars.get(at + 2) == Some(&quote)
        };
        let mut quote: Option<char> = None;
        let mut commented = false;
        let mut at = 0;
        while let Some(&ch) = chars.get(at) {
            if let Some(open) = self.triple {
                if ch == '\\' {
                    at += 2;
                    continue;
                }
                if ch == open && tripled(at, open) {
                    self.triple = None;
                    at += 3;
                    continue;
                }
            } else if let Some(open) = quote {
                if ch == '\\' {
                    at += 2;
                    continue;
                }
                if ch == open {
                    quote = None;
                }
            } else {
                match ch {
                    '#' => {
                        commented = true;
                        break;
                    }
                    '"' | '\'' if tripled(at, ch) => {
                        self.triple = Some(ch);
                        at += 3;
                        continue;
                    }
                    '"' | '\'' => quote = Some(ch),
                    '(' | '[' | '{' => self.depth += 1,
                    ')' | ']' | '}' => self.depth = self.depth.saturating_sub(1),
                    _ => {}
                }
            }
            at += 1;
        }
        // A backslash ending a comment is part of the comment, not a join.
        self.backslash = self.triple.is_none()
            && quote.is_none()
            && !commented
            && text.trim_end().ends_with('\\');
        self
    }
}
