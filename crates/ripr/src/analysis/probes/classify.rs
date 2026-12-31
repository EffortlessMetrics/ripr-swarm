use super::super::rust_index::{ProbeShapeFact, ProbeShapeKind, RustIndex};
use super::family::family_for_probe_shape;
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::FileData;
use crate::analysis::syntax::{
    RaRustSyntaxAdapter, RustSyntaxAdapter, parse_clean_source_file, rust_nesting_refusal,
};
use crate::domain::ProbeFamily;
use ra_ap_syntax::{AstNode, ast};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::path::Path;

mod declarations;

/// Changed lines examined between cancellation checkpoints. Preparation is
/// shared only within this source invocation; each verdict still depends on
/// its own exact source line (#11439).
const TYPE_BOUND_CHUNK_LINES: usize = 256;

fn cancellable_type_bound_lines(
    source: &str,
    lines: &[crate::analysis::diff::ChangedLine],
) -> Vec<bool> {
    // Initialize after the first checkpoint, including a failed parse. Empty
    // or already-cancelled requests must not pay any preparation cost.
    let mut prepared = None;
    verdicts_in_cancellable_chunks(lines, TYPE_BOUND_CHUNK_LINES, |chunk| {
        prepared
            .get_or_insert_with(|| declarations::TypeBoundLines::new(source))
            .verdicts(chunk)
    })
}

/// Runs `verdicts` over `lines` in chunks, checking the run's cancellation
/// token before each chunk. After a cancel the remaining lines get `false`
/// without being examined, so the result always has one entry per line. The
/// token is sticky and every caller reaches an unconditional checkpoint
/// before publishing, so these filler verdicts are discarded with the
/// cancelled run and never become a finding.
fn verdicts_in_cancellable_chunks(
    lines: &[crate::analysis::diff::ChangedLine],
    chunk_lines: usize,
    mut verdicts: impl FnMut(&[crate::analysis::diff::ChangedLine]) -> Vec<bool>,
) -> Vec<bool> {
    let mut out = Vec::with_capacity(lines.len());
    for chunk in lines.chunks(chunk_lines.max(1)) {
        if crate::analysis::cancellation::checkpoint().is_err() {
            break;
        }
        out.extend(verdicts(chunk));
    }
    out.resize(lines.len(), false);
    out
}

pub(super) fn added_type_bound_lines(
    index: &RustIndex,
    changed: &crate::analysis::diff::ChangedFile,
) -> Vec<bool> {
    file_facts(index, &changed.path)
        .filter(|facts| !facts.used_lexical_fallback)
        .map(|facts| cancellable_type_bound_lines(&facts.source, &changed.added_lines))
        .unwrap_or_else(|| vec![false; changed.added_lines.len()])
}

/// Added lines that touch a type bound anywhere on the line (see
/// [`declarations::header_bound_lines`]); fails closed to `true` per line when
/// no clean syntax is available.
pub(super) fn added_header_bound_lines(
    index: &RustIndex,
    changed: &crate::analysis::diff::ChangedFile,
) -> Vec<bool> {
    file_facts(index, &changed.path)
        .filter(|facts| !facts.used_lexical_fallback)
        .map(|facts| declarations::header_bound_lines(&facts.source, &changed.added_lines))
        .unwrap_or_else(|| vec![true; changed.added_lines.len()])
}

/// Removed declarations must be admitted using reconstructed old-side syntax,
/// never a line coincidence in the candidate index. A refused reconstruction
/// or parse leaves the existing lexical/unknown evidence intact.
pub(super) struct RemovedTypeBounds<'a> {
    pub lines: Vec<bool>,
    /// Removed struct or enum-variant field declarations (#9183), admitted on
    /// the reconstructed old syntax. Only set when `old_index` is available.
    pub field_declarations: Vec<bool>,
    pub old_index: Option<&'a RustIndex>,
}

/// The changed file's old source, rebuilt from the indexed new source and
/// the diff. Rebuilding copies the whole file, so a caller builds it once
/// per file and shares it (#7637). `None` when nothing was removed or the
/// file is not indexed.
pub(super) fn old_source(
    index: &RustIndex,
    changed: &crate::analysis::diff::ChangedFile,
) -> Option<String> {
    if changed.removed_lines.is_empty() {
        return None;
    }
    file_facts(index, &changed.path)
        .and_then(|facts| crate::analysis::diff::reconstruct_old_source(&facts.source, changed))
}

// Old files `reconstructed_old_index` summarized on this thread.
#[cfg(test)]
thread_local! {
    static OLD_FILE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn take_old_file_reads() -> usize {
    OLD_FILE_READS.with(|reads| reads.replace(0))
}

/// Rust index of the reconstructed old file (#17432 and removed-side bound
/// reading). Built whenever removed lines and old source are both available.
pub(super) fn reconstructed_old_index(
    root: &Path,
    registrations: &[crate::config::TestHarnessRegistration],
    old_source: Option<&str>,
    changed: &crate::analysis::diff::ChangedFile,
) -> Option<RustIndex> {
    if changed.removed_lines.is_empty() {
        return None;
    }
    let source = old_source?;
    #[cfg(test)]
    OLD_FILE_READS.with(|reads| reads.set(reads.get() + 1));
    let facts = RaRustSyntaxAdapter
        .summarize_file(&changed.path, source)
        .ok()?;
    let mut old_index = RustIndex::default();
    old_index.insert_file(changed.path.clone(), facts, true);
    crate::analysis::facts::normalize_reconstructed_source_roles(
        &mut old_index,
        root,
        registrations,
    )
    .ok()?;
    Some(old_index)
}

pub(super) fn removed_type_bounds<'a>(
    old_index: Option<&'a RustIndex>,
    old_source: Option<&str>,
    changed: &crate::analysis::diff::ChangedFile,
) -> RemovedTypeBounds<'a> {
    let unavailable = || RemovedTypeBounds {
        lines: vec![false; changed.removed_lines.len()],
        field_declarations: vec![false; changed.removed_lines.len()],
        old_index: None,
    };
    if changed.removed_lines.is_empty() {
        return unavailable();
    }
    let Some(source) = old_source else {
        return unavailable();
    };
    let lines = cancellable_type_bound_lines(source, &changed.removed_lines);
    let field_declarations = declarations::field_declaration_lines(source, &changed.removed_lines);
    if !lines
        .iter()
        .chain(&field_declarations)
        .any(|admitted| *admitted)
    {
        return unavailable();
    }
    let Some(old_index) = old_index else {
        return unavailable();
    };
    RemovedTypeBounds {
        lines,
        field_declarations,
        old_index: Some(old_index),
    }
}

/// What an unsafe boundary is for a changed line. It decides the precedence
/// between the boundary's `static_unknown` finding and a classified probe on
/// the same line and owner (#15348), a rule stated here and applied once, in
/// `probes/diff.rs`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum UnsafeBoundary {
    /// The edit lies in the body, past an opening brace the removed line
    /// carries unchanged. The boundary is context for the edit: a classified
    /// probe that carries the edit replaces its finding, and the finding
    /// stays when no probe does.
    Enclosing,
    /// The line carries the opening brace, and the tokens up to it differ from
    /// the removed line's or there is no removed line: the qualifier, the
    /// signature or the brace changed. The boundary is that edit, so its
    /// finding stays beside any classified probe.
    EditedOpener,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ParserProbeShape<'a> {
    pub(crate) family: ProbeFamily,
    pub(crate) start_line: usize,
    pub(crate) start_byte: usize,
    pub(crate) text: &'a str,
    pub(crate) standalone_call: bool,
    pub(super) unsafe_boundary: Option<UnsafeBoundary>,
    /// #14333: an unsafe boundary opened on a line before the changed line.
    /// Its label (`unsafe fn inline_len`) names the enclosing obligation, not
    /// the edit, so the probe built from it carries the changed line as its
    /// `after` text while the label stays the expression and identity.
    pub(crate) unsafe_interior: bool,
    /// #15274: the old text of a tail `if` arm whose value alone changed
    /// (`Some(x)` before `None`), when the arm shares its line with the
    /// unchanged condition. A text cut cannot place it when the new arm's
    /// text repeats on the line (`{ None } else { None }`).
    pub(crate) removed_arm: Option<RemovedArm>,
}

/// #15274: the old text of a changed one-line tail `if` arm, and (#17463) the
/// new arm's 1-based character column on its line, so a classifier can tell
/// which arm changed when the new arm's text repeats on the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemovedArm {
    pub(crate) text: String,
    pub(crate) column: usize,
    /// #15529: set when the whole owner function shares the arm's line.
    pub(crate) whole_function: Option<super::WholeFunctionArm>,
}

pub(crate) fn parser_probe_shapes_for_changed_line<'a>(
    index: &'a RustIndex,
    file: &Path,
    line: usize,
    changed_text: &str,
) -> Vec<ParserProbeShape<'a>> {
    parser_probe_shapes_for_changed_line_against(index, file, line, changed_text, None)
}

/// Like [`parser_probe_shapes_for_changed_line`], with the removed text the
/// diff pairs with this line. When several same-family shapes match the line
/// equally well (`Id { counter: 0x00ab_cdef, version: 0x1 }`), a shape whose
/// text the removed line already holds as a whole token run is unchanged and
/// loses to one it does not hold, so the probe names the edited field rather
/// than its neighbour (#6731). The match category (exact, containing,
/// contained) still decides first, so an exact shape is never traded for an
/// enclosing one.
pub(crate) fn parser_probe_shapes_for_changed_line_against<'a>(
    index: &'a RustIndex,
    file: &Path,
    line: usize,
    changed_text: &str,
    removed_text: Option<&str>,
) -> Vec<ParserProbeShape<'a>> {
    let Some(facts) = file_facts(index, file) else {
        return Vec::new();
    };
    // One window scan of the changed line, keyed by needle length, answers
    // `changed.contains(shape)` for every overlapping shape. Per-shape
    // `str::contains` is quadratic on one long generated line (#8647).
    let ranker = ChangedLineRank::build(
        changed_text,
        facts.probe_shapes.iter().filter_map(|shape| {
            (shape.start_line() <= line && line <= shape.end_line()).then_some(shape.text.as_str())
        }),
    );
    // The unchanged test counts token runs of every overlapping shape in the
    // removed and the changed line. Counting per shape re-masks and re-scans
    // the whole line each time, which is quadratic on one long generated line
    // (#9895), so both lines are scanned once per distinct needle length.
    let unchanged_counts = removed_text.map(|removed| {
        let needles = facts
            .probe_shapes
            .iter()
            .filter(|shape| shape.start_line() <= line && line <= shape.end_line())
            .map(|shape| {
                (
                    shape.text.trim(),
                    family_for_probe_shape(shape.kind) == ProbeFamily::FieldConstruction,
                )
            })
            .collect::<Vec<_>>();
        (
            TokenRunCounts::build(removed, &needles),
            TokenRunCounts::build(changed_text, &needles),
        )
    });
    let selection_key = |family: &ProbeFamily, shape_text: &str| {
        ranker
            .as_ref()
            .and_then(|ranker| ranker.rank(shape_text))
            .map(|(category, distance)| {
                // Unchanged only when the old line holds every occurrence the new
                // line has: with two literals on one line, an edited field whose
                // new text matches the *other* literal's old field is new.
                let needle = shape_text.trim();
                let unchanged = unchanged_counts.as_ref().is_some_and(|(removed, changed)| {
                    // Only a record field is bounded by `,`/`}`; other families
                    // (calls, predicates) sit inside larger expressions by design.
                    let whole_unit = *family == ProbeFamily::FieldConstruction;
                    let before = removed.get(needle, whole_unit);
                    before > 0 && before >= changed.get(needle, whole_unit)
                });
                (category, unchanged, distance)
            })
    };
    let mut selected = Vec::<(ParserProbeShape<'a>, Option<(u8, bool, usize)>)>::new();
    // #14192: parsed at most once per changed line, and only when a
    // multi-line returned-value shape spans it.
    let mut parsed: Option<Option<ra_ap_syntax::Parse<ast::SourceFile>>> = None;
    for shape in &facts.probe_shapes {
        if shape.start_line() > line || line > shape.end_line() {
            continue;
        }
        let family = family_for_probe_shape(shape.kind);
        if matches!(family, ProbeFamily::ReturnValue | ProbeFamily::ErrorPath)
            && shape.start_line() < line
            && line < shape.end_line()
            && parsed
                .get_or_insert_with(|| last_file_parse(&facts.source))
                .as_ref()
                .is_some_and(|parse| line_is_nested_statement(&facts.source, parse, shape, line))
        {
            continue;
        }
        let unsafe_boundary = if shape.kind == ProbeShapeKind::UnsafeBoundary {
            let Some(boundary) = unsafe_boundary_for_line(facts, shape, line, removed_text) else {
                continue;
            };
            Some(boundary)
        } else {
            None
        };
        let candidate_key = selection_key(&family, shape.text.as_str());
        if unsafe_boundary.is_none() && candidate_key.is_none() {
            continue;
        }
        let candidate = ParserProbeShape {
            family,
            // Unsafe boundaries match by parser-owned containment rather than
            // source text. Project them at the changed line so diff synthesis
            // emits one explicit canonical probe while `start_byte` keeps the
            // stable boundary identity used for deduplication.
            start_line: if unsafe_boundary.is_some() {
                line
            } else {
                shape.start_line()
            },
            start_byte: shape.start_byte(),
            text: shape.text.as_str(),
            // Resolved for the winners only: it scans the line prefix, which
            // is linear in the line per shape (#9895).
            standalone_call: true,
            unsafe_boundary,
            unsafe_interior: unsafe_boundary.is_some() && shape.start_line() < line,
            removed_arm: None,
        };
        if let Some(position) = selected
            .iter()
            .position(|(current, _)| current.family == candidate.family)
        {
            if candidate.unsafe_boundary.is_some() && selected[position].0.unsafe_boundary.is_some()
            {
                if candidate.start_byte > selected[position].0.start_byte {
                    selected[position] = (candidate, candidate_key);
                }
                continue;
            }
            let current_key = selected[position].1;
            if candidate_key < current_key
                || (candidate_key == current_key && candidate.text < selected[position].0.text)
            {
                selected[position] = (candidate, candidate_key);
            }
        } else {
            selected.push((candidate, candidate_key));
        }
    }
    for (shape, _) in &mut selected {
        shape.standalone_call = parser_call_shape_is_standalone(facts, shape);
    }
    if selected
        .iter()
        .all(|(shape, _)| shape.unsafe_boundary.is_some())
        && let Some(declaration) = declarations::declaration_shape(facts, line, changed_text)
    {
        // Keep the enclosing unsafe obligation as well as the exact declaration.
        // They share a family, but their source identities are not interchangeable.
        selected.push((declaration, None));
    }
    // Probe the changed arm just as when rustfmt places it on its own line.
    // A condition changed by the same edit keeps its separate predicate.
    if let Some(removed) = removed_text
        && inline_tail_if_line_candidate(changed_text)
        && inline_tail_if_line_candidate(removed)
        && let Some(edit) = inline_tail_if_arm_edit(&facts.source, line, removed)
    {
        selected.retain(|(shape, _)| {
            let inside = edit.if_range.contains(&shape.start_byte);
            !(inside
                && (shape.family == ProbeFamily::ReturnValue
                    || !edit.condition_changed && shape.family == ProbeFamily::Predicate))
        });
        for arm in edit.changed_arms {
            let Some(text) = facts.source.get(arm.range.clone()) else {
                continue;
            };
            let Some(column) = source_line_byte_range(&facts.source, line)
                .and_then(|range| facts.source.get(range.start..arm.range.start))
                .map(|prefix| prefix.chars().count() + 1)
            else {
                continue;
            };
            selected.push((
                ParserProbeShape {
                    family: ProbeFamily::ReturnValue,
                    start_line: line,
                    start_byte: arm.range.start,
                    text,
                    standalone_call: true,
                    unsafe_boundary: None,
                    unsafe_interior: false,
                    removed_arm: Some(RemovedArm {
                        text: arm.removed,
                        column,
                        whole_function: arm.whole_function,
                    }),
                },
                None,
            ));
        }
    }
    selected.sort_by(|(left, _), (right, _)| {
        left.family
            .as_str()
            .cmp(right.family.as_str())
            .then(left.start_byte.cmp(&right.start_byte))
            .then(left.text.cmp(right.text))
    });
    selected.into_iter().map(|(shape, _)| shape).collect()
}

/// #15274: the cheap line-local gate checked on the diff's own line text
/// before any file lookup. The expression may occupy the whole function's
/// body on its declaration line.
fn inline_tail_if_line_candidate(line_text: &str) -> bool {
    let line = line_text.trim_start();
    line.contains("else")
        && (line.starts_with("if ") || (line.contains("fn ") && line.contains("if ")))
}

/// #15274: one arm of a one-line tail `if` whose value the edit changed.
struct ChangedInlineArm {
    /// The new arm value's byte range in the file.
    range: Range<usize>,
    /// The old arm value's text.
    removed: String,
    whole_function: Option<super::WholeFunctionArm>,
}

struct InlineTailIfArmEdit {
    /// The whole `if` expression's byte range in the file.
    if_range: Range<usize>,
    /// Whether the same replaced line also changes the `if` condition.
    condition_changed: bool,
    changed_arms: Vec<ChangedInlineArm>,
}

/// #15274: when `line` holds the whole `if`/`else` that is the tail of a
/// function returning a value, the line around the `if` is unchanged, and
/// exactly one arm value differs from the paired `removed` line, that arm.
/// A condition edit on the same line is recorded separately so its predicate
/// probe survives alongside the arm probe (#17440 item 12).
///
/// Fails closed: both versions must parse as one `if` with a plain `else`
/// block (no `else if`), every arm block must hold only its value, and every
/// changed arm value must be a plain value the tail-if return reader probes on
/// its own line (not control flow, not a comparison or boolean connective,
/// which is a predicate of its own).
fn inline_tail_if_arm_edit(
    source: &str,
    line: usize,
    removed: &str,
) -> Option<InlineTailIfArmEdit> {
    let line_range = source_line_byte_range(source, line)?;
    let changed_line = source.get(line_range.clone())?;
    if !inline_tail_if_line_candidate(changed_line) {
        return None;
    }
    let parse = last_file_parse(source)?;
    let root = parse.tree();
    // Start at the first non-whitespace token. A whole-line owner can have
    // trailing trivia outside its function node.
    let offset = line_range
        .start
        .checked_add(changed_line.len() - changed_line.trim_start().len())?;
    let first = root
        .syntax()
        .token_at_offset(ra_ap_syntax::TextSize::try_from(offset).ok()?)
        .right_biased()?;
    let function = first.parent()?.ancestors().find_map(ast::Fn::cast)?;
    let returns_value = function
        .ret_type()
        .and_then(|ret| ret.ty())
        .is_some_and(|ty| ty.syntax().text().to_string().trim() != "()");
    if !returns_value {
        return None;
    }
    let ast::Expr::IfExpr(tail_if) = function.body()?.tail_expr()? else {
        return None;
    };
    {
        let range = tail_if.syntax().text_range();
        let start = usize::from(range.start());
        let end = usize::from(range.end());
        if !(line_range.start <= start && end <= line_range.end) {
            return None;
        }
    }
    let if_range = {
        let range = tail_if.syntax().text_range();
        usize::from(range.start())..usize::from(range.end())
    };
    let prefix = source.get(line_range.start..if_range.start)?;
    let suffix = source.get(if_range.end..line_range.end)?;
    // On a declaration line, the entire owner must fit on that line and
    // its body must consist solely of the tail. The paired line must
    // preserve the exact prefix and suffix below, including the signature.
    let suffix_rest = suffix.trim();
    let standalone =
        prefix.trim().is_empty() && (suffix_rest.is_empty() || suffix_rest.starts_with("//"));
    let owner_range = function.syntax().text_range();
    // Attributes and doc comments on earlier lines are part of the
    // function's syntax range (#15529). Start at a complete signature token
    // on this line; a partial visibility or attribute cannot stand alone.
    let starts_at_item = function.syntax().children_with_tokens().any(|child| {
        !child.kind().is_trivia() && usize::from(child.text_range().start()) == offset
    });
    let whole_owner = starts_at_item
        && usize::from(function.fn_token()?.text_range().start()) >= offset
        && usize::from(owner_range.end()) <= line_range.end
        && function.body()?.stmt_list()?.statements().next().is_none()
        && suffix_rest
            .strip_prefix('}')
            .is_some_and(|rest| rest.trim().is_empty() || rest.trim_start().starts_with("//"));
    if !standalone && !whole_owner {
        return None;
    }
    // The paired removed line may arrive with or without its indentation.
    let removed_trimmed = removed.trim();
    let old_if_text = removed_trimmed
        .strip_prefix(prefix.trim_start())?
        .strip_suffix(suffix.trim_end())?
        .trim();
    if old_if_text.is_empty() || changed_line.trim() == removed_trimmed {
        return None;
    }
    // The closing brace sits on its own line so a trailing `//` comment
    // cannot swallow it.
    let old_parse =
        parse_clean_source_file(&format!("fn __ripr_removed_arm() {{ {old_if_text}\n}}"))?;
    let old_body = old_parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .next()?
        .body()?;
    // The removed line must be the `if` alone. A statement before it (an
    // early `return` the edit removed) is old behavior that the arm text on
    // the probe cannot carry, so the old function could not be rebuilt.
    let old_list = old_body.stmt_list()?;
    if old_list.statements().next().is_some() {
        return None;
    }
    let old_if = old_list.tail_expr()?;
    let ast::Expr::IfExpr(old_if) = old_if else {
        return None;
    };
    // A macro anywhere in the `if` can read the edit's position (`column!()`
    // in the unchanged arm moves when the changed arm's width does), so the
    // unchanged arm may change value too.
    if [&tail_if, &old_if].into_iter().any(|expr| {
        expr.syntax()
            .descendants()
            .any(|node| ast::MacroCall::can_cast(node.kind()))
    }) {
        return None;
    }
    let condition_text = |if_expr: &ast::IfExpr| {
        if_expr
            .condition()
            .map(|condition| condition.syntax().text().to_string())
    };
    let condition_changed = condition_text(&tail_if)? != condition_text(&old_if)?;
    let new_arms = inline_arm_values(&tail_if)?;
    let old_arms = inline_arm_values(&old_if)?;
    let mut changed_arms = Vec::new();
    for (new, old) in new_arms.iter().zip(&old_arms) {
        let new_text = new.syntax().text().to_string();
        let old_text = old.syntax().text().to_string();
        if new_text == old_text {
            continue;
        }
        // Both sides: a comparison or control flow replaced by a value (or
        // the reverse) is not a plain value edit.
        if !plain_arm_value(new) || !plain_arm_value(old) {
            return None;
        }
        let range = new.syntax().text_range();
        changed_arms.push(ChangedInlineArm {
            range: usize::from(range.start())..usize::from(range.end()),
            removed: old_text,
            whole_function: (!prefix.trim().is_empty()).then(|| {
                // Only the other returned arm can repeat the value. The
                // condition (`n > 7` beside a new `7`) and a digit inside
                // another literal are never returned.
                let repeated = new_arms.iter().any(|arm| {
                    arm.syntax().text_range() != range && arm.syntax().text() == new_text.as_str()
                });
                if repeated {
                    super::WholeFunctionArm::RepeatedValue
                } else {
                    super::WholeFunctionArm::UniqueValue
                }
            }),
        });
    }
    // Two changed arms (`{ a } else { b }` to `{ b } else { a }`) can be one
    // inverted decision, which the condition's predicate judges.
    (changed_arms.len() == 1).then_some(InlineTailIfArmEdit {
        if_range,
        condition_changed,
        changed_arms,
    })
}

/// The then-arm and else-arm values of an `if` with a plain `else` block,
/// each block holding only its value.
fn inline_arm_values(if_expr: &ast::IfExpr) -> Option<[ast::Expr; 2]> {
    let Some(ast::ElseBranch::Block(else_block)) = if_expr.else_branch() else {
        return None;
    };
    let value = |block: ast::BlockExpr| {
        let list = block.stmt_list()?;
        if list.statements().next().is_some() {
            return None;
        }
        list.tail_expr()
    };
    Some([value(if_expr.then_branch()?)?, value(else_block)?])
}

/// A value the own-line tail-if reader would probe as `return_value`: not
/// control flow, and holding no comparison or boolean connective anywhere
/// inside it (`x > 10`, `Some(x >= 10)`), which is a predicate whose boundary
/// the predicate probe on that arm keeps judging.
fn plain_arm_value(value: &ast::Expr) -> bool {
    let predicate = value
        .syntax()
        .descendants()
        .filter_map(ast::BinExpr::cast)
        .any(|binary| {
            binary
                .op_kind()
                .is_some_and(|op| matches!(op, ast::BinaryOp::CmpOp(_) | ast::BinaryOp::LogicOp(_)))
        });
    // Control flow nested in the value (`Some(x?)`, `Some(return 1)`) can
    // leave the function instead of producing the arm's value, and a nested
    // loop (`Some(loop {})`) may never produce it.
    let nested_control_flow = value.syntax().descendants().any(|node| {
        ast::TryExpr::can_cast(node.kind())
            || ast::LoopExpr::can_cast(node.kind())
            || ast::WhileExpr::can_cast(node.kind())
            || ast::ForExpr::can_cast(node.kind())
            || ast::ReturnExpr::can_cast(node.kind())
            || ast::BreakExpr::can_cast(node.kind())
            || ast::ContinueExpr::can_cast(node.kind())
            || ast::AwaitExpr::can_cast(node.kind())
            || ast::YieldExpr::can_cast(node.kind())
            || ast::MacroCall::can_cast(node.kind())
    });
    !predicate
        && !nested_control_flow
        && !matches!(
            value,
            ast::Expr::IfExpr(_)
                | ast::Expr::MatchExpr(_)
                | ast::Expr::WhileExpr(_)
                | ast::Expr::ForExpr(_)
                | ast::Expr::LoopExpr(_)
                | ast::Expr::BlockExpr(_)
                | ast::Expr::ReturnExpr(_)
                | ast::Expr::MacroExpr(_)
        )
}

thread_local! {
    /// #14192: the last whole-file parse [`line_is_nested_statement`] read.
    /// A diff visits one file's changed lines in a row, and a large file is
    /// past the shared memo's size cap, so one entry keyed by the full text
    /// saves a parse per changed line.
    static LAST_FILE_PARSE: std::cell::RefCell<Option<(String, Option<ra_ap_syntax::Parse<ast::SourceFile>>)>> =
        const { std::cell::RefCell::new(None) };
}

fn last_file_parse(source: &str) -> Option<ra_ap_syntax::Parse<ast::SourceFile>> {
    LAST_FILE_PARSE.with(|last| {
        let mut last = last.borrow_mut();
        if let Some((text, parse)) = last.as_ref()
            && text == source
        {
            return parse.clone();
        }
        let parse = parse_clean_source_file(source);
        *last = Some((source.to_string(), parse.clone()));
        parse
    })
}

/// #14192: whether the changed `line` lies wholly inside a statement (`let`,
/// expression statement or item) of a block nested in the returned
/// expression `shape` spans: `let doubled = item * 2;` inside
/// `with(|| { .. })`, `Box::pin(async move { .. })` or an `async { .. }` tail.
/// Such a line is a statement of its own block, not part of the returned
/// value, so the outer `return_value` / `error_path` shape does not apply to
/// it; a `return` on it keeps its own narrower shape. A nested block's tail
/// expression, a method-chain link and an argument line are not statements
/// and keep the outer shape. Any shape or line the parse cannot place keeps
/// today's selection.
fn line_is_nested_statement(
    source: &str,
    parse: &ra_ap_syntax::Parse<ast::SourceFile>,
    shape: &ProbeShapeFact,
    line: usize,
) -> bool {
    let Some(line_range) = source_line_byte_range(source, line) else {
        return false;
    };
    let Some(text) = source.get(line_range.clone()) else {
        return false;
    };
    let leading = text.len() - text.trim_start().len();
    let trailing = text.len() - text.trim_end().len();
    if text.trim().is_empty() {
        return false;
    }
    let (Ok(content_start), Ok(content_end)) = (
        u32::try_from(line_range.start + leading),
        u32::try_from(line_range.end - trailing),
    ) else {
        return false;
    };
    let shape_range = ra_ap_syntax::TextRange::new(shape.start_byte.into(), shape.end_byte.into());
    let content = ra_ap_syntax::TextRange::new(content_start.into(), content_end.into());
    if shape_range.is_empty() || !shape_range.contains_range(content) {
        return false;
    }
    let root = parse.tree();
    if shape_range.end() > root.syntax().text_range().end() {
        return false;
    }
    let ra_ap_syntax::NodeOrToken::Node(outer) = root.syntax().covering_element(shape_range) else {
        return false;
    };
    if outer.text_range() != shape_range {
        return false;
    }
    // A trailing `// comment` sits outside the statement's range, so the line
    // content ends at its last non-trivia token (#14917 review).
    let mut content_end = content.end();
    while content_end > content.start() {
        let Some(token) = root
            .syntax()
            .token_at_offset(content_end)
            .left_biased()
            .filter(|token| token.kind().is_trivia())
        else {
            break;
        };
        content_end = token.text_range().start().max(content.start());
    }
    let content = ra_ap_syntax::TextRange::new(content.start(), content_end);
    if content.is_empty() {
        return false;
    }
    let start = match root.syntax().covering_element(content) {
        ra_ap_syntax::NodeOrToken::Node(node) => node,
        ra_ap_syntax::NodeOrToken::Token(token) => match token.parent() {
            Some(parent) => parent,
            None => return false,
        },
    };
    // The innermost statement of a block that holds the whole line, walking up
    // from the line rather than down the whole shape (#14917 review).
    let Some(statement) = start.ancestors().find(|node| {
        ast::Stmt::can_cast(node.kind())
            && node
                .parent()
                .is_some_and(|parent| ast::StmtList::can_cast(parent.kind()))
            && node.text_range().contains_range(content)
    }) else {
        return false;
    };
    if !shape_range.contains_range(statement.text_range()) || statement == outer {
        return false;
    }
    // Only a closure or `async` body between the statement and the shape runs
    // as its own unit; a statement of a plain, `if`, `match` or `loop` block
    // still runs in the owner's own body and feeds its value (#14917 review).
    statement
        .ancestors()
        .skip(1)
        .take_while(|node| outer.text_range().contains_range(node.text_range()))
        .any(|node| {
            ast::ClosureExpr::can_cast(node.kind())
                || ast::BlockExpr::cast(node).is_some_and(|block| block.async_token().is_some())
        })
}

/// A line-only diff cannot identify which bytes changed when code outside an
/// unsafe boundary shares its opening or closing line. Re-resolve the exact
/// AST range and fail closed on those ambiguous edge lines; interior lines and
/// edge lines wholly owned by the boundary remain eligible.
///
/// For an eligible line, also say which of the two jobs the boundary does:
/// `Enclosing` when the edit lies past the body's opening brace, which the
/// removed line must carry unchanged when the brace shares the line, and
/// `EditedOpener` otherwise. The precedence that follows is on
/// [`UnsafeBoundary`].
fn unsafe_boundary_for_line(
    facts: &FileData,
    shape: &ProbeShapeFact,
    line: usize,
    removed: Option<&str>,
) -> Option<UnsafeBoundary> {
    let (boundary, body) = unsafe_boundary_syntax(facts, shape)?;
    let line_range = source_line_byte_range(&facts.source, line)?;
    let boundary_start = u32::from(boundary.start()) as usize;
    let boundary_end = u32::from(boundary.end()) as usize;
    if boundary_start >= line_range.end || boundary_end <= line_range.start {
        return None;
    }

    if line == shape.start_line() {
        let prefix_end = boundary_start.max(line_range.start).min(line_range.end);
        let prefix = facts.source.get(line_range.start..prefix_end)?;
        if !boundary_edge_is_empty(prefix) {
            return None;
        }
    }
    if line == shape.end_line() {
        let suffix_start = boundary_end.max(line_range.start).min(line_range.end);
        let suffix = facts.source.get(suffix_start..line_range.end)?;
        if !boundary_edge_is_empty(suffix) {
            return None;
        }
    }
    // A body edit can share its line with the opening brace. Only call the
    // opener unchanged if the removed line preserves the prefix through it.
    let opening_brace = body
        .and_then(|block| block.stmt_list())
        .and_then(|statements| statements.syntax().first_token())
        .filter(|token| token.text() == "{");
    let in_body = opening_brace.is_some_and(|brace| {
        let start = usize::from(brace.text_range().end());
        line_range.start >= start
            || (start <= line_range.end
                && facts
                    .source
                    .get(line_range.start..start)
                    .zip(removed)
                    .is_some_and(|(prefix, old)| unchanged_unsafe_opener(prefix, old)))
    });
    Some(if in_body {
        UnsafeBoundary::Enclosing
    } else {
        UnsafeBoundary::EditedOpener
    })
}

/// Compare through the body's opening brace, preserving token boundaries and
/// literal contents while allowing whitespace and comments to change.
fn unchanged_unsafe_opener(prefix: &str, old: &str) -> bool {
    if old.trim_start().starts_with(prefix.trim_start()) {
        return true;
    }
    if rust_nesting_refusal(old).is_some() || rust_nesting_refusal(prefix).is_some() {
        return false;
    }
    fn tokens(text: &str) -> impl Iterator<Item = ra_ap_syntax::SyntaxToken> {
        ast::SourceFile::parse(text, ra_ap_syntax::Edition::CURRENT)
            .syntax_node()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
    }
    let mut previous = tokens(old);
    tokens(prefix).all(|expected| {
        previous.next().is_some_and(|actual| {
            expected.kind() == actual.kind() && expected.text() == actual.text()
        })
    })
}

fn unsafe_boundary_syntax(
    facts: &FileData,
    shape: &ProbeShapeFact,
) -> Option<(ra_ap_syntax::TextRange, Option<ast::BlockExpr>)> {
    let parse = parse_clean_source_file(&facts.source)?;
    let root = parse.tree();
    for function in root.syntax().descendants().filter_map(ast::Fn::cast) {
        let Some(token) = function.unsafe_token() else {
            continue;
        };
        if u32::from(token.text_range().start()) == shape.start_byte {
            return Some((function.syntax().text_range(), function.body()));
        }
    }
    for block in root.syntax().descendants().filter_map(ast::BlockExpr::cast) {
        let Some(token) = block.unsafe_token() else {
            continue;
        };
        if u32::from(token.text_range().start()) == shape.start_byte {
            return Some((block.syntax().text_range(), Some(block)));
        }
    }
    None
}

fn source_line_byte_range(source: &str, line: usize) -> Option<Range<usize>> {
    if line == 0 {
        return None;
    }
    let mut start = 0usize;
    for _ in 1..line {
        let next = source.get(start..)?.find('\n')?;
        start = start.saturating_add(next).saturating_add(1);
    }
    let end = source
        .get(start..)?
        .find('\n')
        .map(|offset| start.saturating_add(offset))
        .unwrap_or(source.len());
    Some(start..end)
}

fn boundary_edge_is_empty(text: &str) -> bool {
    text.chars()
        .all(|character| character.is_whitespace() || character == ';')
}

fn parser_call_shape_is_standalone(facts: &FileData, shape: &ParserProbeShape<'_>) -> bool {
    if shape.family != ProbeFamily::CallDeletion {
        return true;
    }
    let end = shape.start_byte.saturating_add(shape.text.len());
    let Some(before) = facts.source.get(..shape.start_byte) else {
        return false;
    };
    let prefix = before.rsplit('\n').next().unwrap_or(before).trim();
    if !prefix.is_empty() {
        return false;
    }
    let Some(after) = facts.source.get(end..) else {
        return false;
    };
    let suffix = after.split('\n').next().unwrap_or(after).trim_start();
    suffix.starts_with(';') || suffix.starts_with("?;")
}

pub(crate) fn parser_expression_for_probe<'a>(
    index: &'a RustIndex,
    file: &Path,
    line: usize,
    family: &ProbeFamily,
    changed_text: &str,
) -> Option<&'a str> {
    parser_probe_shapes_for_changed_line(index, file, line, changed_text)
        .into_iter()
        .find(|shape| &shape.family == family)
        .map(|shape| shape.text)
}

fn file_facts<'a>(index: &'a RustIndex, file: &Path) -> Option<&'a FileData> {
    index
        .files()
        .get(file)
        .or_else(|| {
            index
                .files()
                .iter()
                .filter(|(indexed_path, _)| file.ends_with(indexed_path))
                .max_by_key(|(indexed_path, _)| indexed_path.as_os_str().len())
                .map(|(_, facts)| facts)
        })
        .map(|facts| facts.data())
}

/// Whether the raw `needle` match at `start` counts as a token run: it starts
/// on an unmasked code byte with no identifier or digit character on either
/// side, so `b: 2` is not found inside `b: 20` and a removed line's trailing
/// `// version: 0x2` comment does not make the edited `version: 0x2` field
/// read as unchanged. `masked` keeps the byte length of `haystack`, so a match
/// position indexes both.
fn is_token_run(haystack: &str, masked: &[u8], start: usize, needle: &str) -> bool {
    let starts_in_code = masked
        .get(start)
        .is_some_and(|byte| !byte.is_ascii_whitespace());
    if !starts_in_code {
        return false;
    }
    let is_word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    let before = haystack[..start].chars().next_back();
    let after = haystack[start + needle.len()..].chars().next();
    let open_start =
        needle.chars().next().is_none_or(|ch| !is_word(ch)) || before.is_none_or(|ch| !is_word(ch));
    let open_end = needle.chars().next_back().is_none_or(|ch| !is_word(ch))
        || after.is_none_or(|ch| !is_word(ch));
    open_start && open_end
}

/// How often `needle` occurs in `haystack` as a code token run that no
/// neighbouring operand syntax extends (#14722): `total > limit` is not
/// found in `subtotal > limit`, `total > limit.max`, `total > limit[0]`,
/// `total > limit + 1` or `x.total > limit`, but is found in
/// `let over = total > limit;`. A shape the diff producer cannot cut is
/// unchanged only when the old line holds it at least this often.
pub(super) fn operand_bounded_token_run_count(haystack: &str, needle: &str) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let masked = mask_comments_and_strings(haystack);
    haystack
        .match_indices(needle)
        .filter(|(start, _)| {
            // Neighbours are read on the masked line, so a comment beside
            // the comparison (`a > b // note`) is not read as an operator.
            let next = masked
                .get(start + needle.len()..)
                .unwrap_or_default()
                .trim_start();
            let previous = masked.get(..*start).unwrap_or_default().trim_end();
            is_token_run(haystack, masked.as_bytes(), *start, needle)
                && !extends_rightward(next)
                && !extends_leftward(previous)
        })
        .count()
}

/// Whether `next` (the text after a match, leading space trimmed) continues
/// the right operand: a member, call, index, `?`, an arithmetic or bit
/// operator (`|` and `&` but not `||`/`&&`, which end the operand), a shift,
/// a macro `!`, a path, or an `as` cast.
fn extends_rightward(next: &str) -> bool {
    let doubled = |op: &str| next.starts_with(op);
    if next.starts_with([
        '.', '(', '[', '?', '+', '-', '*', '/', '%', ':', '^', '<', '>', '!',
    ]) {
        return true;
    }
    if (next.starts_with('|') && !doubled("||")) || (next.starts_with('&') && !doubled("&&")) {
        return true;
    }
    next.strip_prefix("as").is_some_and(|rest| {
        !rest.starts_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
    })
}

/// Whether `previous` (the text before a match, trailing space trimmed)
/// continues the left operand: a member or path, an arithmetic or bit
/// operator (`|` and `&` but not `||`/`&&`), a unary `!`, or a shift.
/// A struct field `:`, a match arrow `=>`, a return arrow `->`, a range
/// `..` and closure parameters `|x|` end the operand instead.
fn extends_leftward(previous: &str) -> bool {
    if previous.ends_with("..") {
        return false;
    }
    if previous.ends_with(['.', '+', '-', '*', '/', '%', '!', '^']) {
        return true;
    }
    let single = |op: char, doubled: &str| previous.ends_with(op) && !previous.ends_with(doubled);
    (single('|', "||") && !closes_closure_parameters(previous))
        || single('&', "&&")
        || previous.ends_with("::")
        || previous.ends_with(">>")
        || previous.ends_with("<<")
}

/// Whether `previous` ends with a closure parameter list (`|x|`,
/// `move |a, b: u8|`, `|x: &Vec<u8>|`) rather than a bit-or operand: the
/// opening `|` follows an expression start (`(`, `,`, `=`, `=>`, `{`, `;`,
/// `[`, the line start, `move`, `return` or another closure's parameters),
/// not a left operand as in `m | n | a > b`. A binary `|` always has a left
/// operand, so the parameter text itself needs no check.
fn closes_closure_parameters(previous: &str) -> bool {
    let Some(head) = previous.strip_suffix('|') else {
        return false;
    };
    let Some(open) = head.rfind('|') else {
        return false;
    };
    let before = head.get(..open).unwrap_or_default().trim_end();
    let ends_with_word = |word: &str| {
        before.strip_suffix(word).is_some_and(|rest| {
            !rest.ends_with(|ch: char| crate::analysis::is_name_letter(ch) || ch == '_')
        })
    };
    before.is_empty()
        || before.ends_with(['(', ',', '=', '{', ';', '['])
        || before.ends_with("=>")
        || ends_with_word("move")
        || ends_with_word("return")
        || closes_closure_parameters(before)
}

/// A record field must be a whole syntactic unit, not the head or tail of a
/// longer expression: `flag: foo` inside the old `flag: foo && bar` is not the
/// unchanged field. Rejecting a match only makes a shape read as changed,
/// which falls back to the distance tie-break.
fn is_whole_unit(haystack: &str, start: usize, needle: &str) -> bool {
    let next = haystack[start + needle.len()..].trim_start().chars().next();
    let previous = haystack[..start].trim_end().chars().next_back();
    let closes = next.is_none_or(|ch| matches!(ch, ',' | '}' | ')' | ']' | ';' | '{'));
    let opens = previous.is_none_or(|ch| !"&|+-*/%<>=!^.".contains(ch));
    closes && opens
}

/// How often `needle` occurs in `haystack` as code (see [`is_token_run`]).
/// One needle at a time; [`TokenRunCounts`] answers many needles at once and
/// is checked against this in the tests.
#[cfg(test)]
fn token_run_count(haystack: &str, needle: &str, whole_unit: bool) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let masked = mask_comments_and_strings(haystack);
    let masked = masked.as_bytes();
    haystack
        .match_indices(needle)
        .filter(|(start, _)| {
            is_token_run(haystack, masked, *start, needle)
                && (!whole_unit || is_whole_unit(haystack, *start, needle))
        })
        .count()
}

/// Needles longer than this are searched per distinct value instead of hashed
/// window by window, which would cost `haystack * needle_len`.
const LONG_NEEDLE_BYTES: usize = 64;

#[derive(Default)]
struct TokenRunTally {
    /// End of the last raw match, which `match_indices` never overlaps.
    consumed: usize,
    plain: usize,
    whole: usize,
}

impl TokenRunTally {
    fn record(&mut self, haystack: &str, masked: &[u8], start: usize, needle: &str, whole: bool) {
        if is_token_run(haystack, masked, start, needle) {
            self.plain += 1;
            if whole && is_whole_unit(haystack, start, needle) {
                self.whole += 1;
            }
        }
    }
}

/// Token-run counts of many needles in one haystack, equal to calling the
/// per-needle count for each, in work bounded by
/// `haystack.len() * 64` per short length, plus one search per distinct long
/// needle, after masking once. The
/// per-needle count re-masks and re-scans the whole haystack per needle, which
/// is quadratic on one long generated line (#9895).
struct TokenRunCounts<'a> {
    tallies: HashMap<&'a str, TokenRunTally>,
}

impl<'a> TokenRunCounts<'a> {
    /// `needles` pairs each needle with whether any caller reads its
    /// whole-unit count.
    fn build(haystack: &str, needles: &[(&'a str, bool)]) -> Self {
        let mut by_len = BTreeMap::<usize, HashMap<&'a str, (bool, TokenRunTally)>>::new();
        for &(needle, whole_unit) in needles {
            if needle.is_empty() || needle.len() > haystack.len() {
                continue;
            }
            let entry = by_len
                .entry(needle.len())
                .or_default()
                .entry(needle)
                .or_default();
            entry.0 |= whole_unit;
        }
        let mut tallies = HashMap::new();
        if by_len.is_empty() {
            return Self { tallies };
        }
        let masked = mask_comments_and_strings(haystack);
        let masked = masked.as_bytes();
        for (needle_len, mut group) in by_len {
            if needle_len > LONG_NEEDLE_BYTES {
                // A long needle: hashing a `needle_len` window at every position
                // is quadratic, so search each distinct long value with the
                // former `match_indices` (work per distinct long value).
                for (&needle, (whole_unit, tally)) in &mut group {
                    #[cfg(test)]
                    TOKEN_RUN_WINDOW_BYTES
                        .with(|bytes| bytes.set(bytes.get().saturating_add(haystack.len())));
                    for (start, _) in haystack.match_indices(needle) {
                        tally.record(haystack, masked, start, needle, *whole_unit);
                    }
                }
            } else {
                #[cfg(test)]
                TOKEN_RUN_WINDOW_BYTES.with(|bytes| {
                    bytes.set(
                        bytes
                            .get()
                            .saturating_add(haystack.len().saturating_mul(needle_len)),
                    );
                });
                for (start, _) in haystack.char_indices() {
                    let end = start.saturating_add(needle_len);
                    let Some(window) = haystack.get(start..end) else {
                        if end > haystack.len() {
                            break;
                        }
                        continue;
                    };
                    let Some((whole_unit, tally)) = group.get_mut(window) else {
                        continue;
                    };
                    if start < tally.consumed {
                        continue;
                    }
                    tally.consumed = end;
                    tally.record(haystack, masked, start, window, *whole_unit);
                }
            }
            tallies.extend(
                group
                    .into_iter()
                    .map(|(needle, (_, tally))| (needle, tally)),
            );
        }
        Self { tallies }
    }

    fn get(&self, needle: &str, whole_unit: bool) -> usize {
        self.tallies.get(needle).map_or(
            0,
            |tally| {
                if whole_unit { tally.whole } else { tally.plain }
            },
        )
    }
}

/// Trim and rank rules of the former per-shape `str::contains` helper.
/// Category 0 is exact, 1 is shape-contains-changed, 2 is changed-contains-shape.
struct ChangedLineRank<'a> {
    trimmed: &'a str,
    contained: HashSet<&'a str>,
}

impl<'a> ChangedLineRank<'a> {
    fn build(changed_text: &'a str, shape_texts: impl Iterator<Item = &'a str>) -> Option<Self> {
        let trimmed = changed_text
            .trim()
            .trim_end_matches(';')
            .trim_end_matches(',');
        if trimmed.is_empty() {
            return None;
        }
        let mut by_len = BTreeMap::<usize, HashSet<&'a str>>::new();
        for shape_text in shape_texts {
            let shape = shape_text.trim();
            if shape.len() >= trimmed.len() {
                continue;
            }
            by_len.entry(shape.len()).or_default().insert(shape);
        }
        Some(Self {
            contained: needles_in_haystack(trimmed, &by_len),
            trimmed,
        })
    }

    fn rank(&self, shape_text: &str) -> Option<(u8, usize)> {
        let shape = shape_text.trim();
        if shape == self.trimmed {
            Some((0, 0))
        } else if shape.len() > self.trimmed.len() {
            shape
                .contains(self.trimmed)
                .then_some((1, shape.len() - self.trimmed.len()))
        } else if shape.len() < self.trimmed.len()
            && (shape.is_empty() || self.contained.contains(shape))
        {
            Some((2, self.trimmed.len() - shape.len()))
        } else {
            None
        }
    }
}

/// Answer `haystack.contains(needle)` for every needle, in work bounded by
/// `haystack.len() * 64` per short length, plus one search per distinct long
/// needle, rather than `needles * haystack`.
fn needles_in_haystack<'a>(
    haystack: &'a str,
    by_len: &BTreeMap<usize, HashSet<&'a str>>,
) -> HashSet<&'a str> {
    let mut found = HashSet::new();
    let hay_len = haystack.len();
    for (&needle_len, needles) in by_len {
        if needle_len == 0 || needle_len > hay_len || needles.is_empty() {
            continue;
        }
        if needle_len > LONG_NEEDLE_BYTES {
            // Long needles are searched per distinct value; hashing a long
            // window at every position is quadratic.
            for &needle in needles {
                #[cfg(test)]
                RANK_WINDOW_BYTES.with(|bytes| bytes.set(bytes.get().saturating_add(hay_len)));
                if haystack.contains(needle) {
                    found.insert(needle);
                }
            }
            continue;
        }
        #[cfg(test)]
        RANK_WINDOW_BYTES.with(|bytes| {
            bytes.set(
                bytes
                    .get()
                    .saturating_add(hay_len.saturating_mul(needle_len)),
            );
        });
        let last = hay_len - needle_len;
        let mut start = 0usize;
        let mut remaining = needles.clone();
        while start <= last && !remaining.is_empty() {
            if haystack.is_char_boundary(start)
                && haystack.is_char_boundary(start + needle_len)
                && let Some(hit) = remaining.take(&haystack[start..start + needle_len])
            {
                found.insert(hit);
            }
            start = match haystack.get(start..).and_then(|rest| rest.chars().next()) {
                Some(ch) => start.saturating_add(ch.len_utf8()),
                None => break,
            };
        }
    }
    found
}

#[cfg(test)]
thread_local! {
    static TOKEN_RUN_WINDOW_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    static RANK_WINDOW_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How `shape_match_rank` decided before #8647. Kept as the equivalence
/// oracle so a faster scan cannot quietly change category or distance.
#[cfg(test)]
fn legacy_shape_match_rank(shape_text: &str, changed_text: &str) -> Option<(u8, usize)> {
    let changed = changed_text
        .trim()
        .trim_end_matches(';')
        .trim_end_matches(',');
    if changed.is_empty() {
        return None;
    }
    let shape = shape_text.trim();
    if shape == changed {
        Some((0, 0))
    } else if shape.contains(changed) {
        Some((1, shape.len().saturating_sub(changed.len())))
    } else if changed.contains(shape) {
        Some((2, changed.len().saturating_sub(shape.len())))
    } else {
        None
    }
}

pub fn should_ignore_changed_line(text: &str) -> bool {
    text.is_empty()
        || text.starts_with("//")
        || text.starts_with("use ")
        || text.starts_with("pub use ")
        || text.starts_with("mod ")
        || text.starts_with("#")
        || is_visible_module_declaration(text)
        || is_plain_extern_crate(text)
}

/// A private, plain `extern crate name;` only links a crate, the same way a
/// private `use` imports one, so it holds no behavior for a test to notice
/// (#14403). A visibility-qualified form (`pub extern crate foo;`) re-exports
/// the crate under the declaring module's path, like a visible `use`, and the
/// renaming form (`extern crate core as std;`, `extern crate self as name;`)
/// changes what a name means for the rest of the crate; both stay probed, as
/// does any line with trailing code.
fn is_plain_extern_crate(text: &str) -> bool {
    let Some(body) = text.strip_suffix(';') else {
        return false;
    };
    body.strip_prefix("extern")
        .filter(|tail| tail.starts_with(char::is_whitespace))
        .map(str::trim_start)
        .and_then(|tail| tail.strip_prefix("crate"))
        .filter(|tail| tail.starts_with(char::is_whitespace))
        .map(str::trim)
        .is_some_and(|name| {
            let name = name.strip_prefix("r#").unwrap_or(name);
            name != "self"
                && name
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphabetic() || c == '_')
                && name
                    .chars()
                    .all(|c| crate::analysis::name_letter::is_settled_name_letter(c) || c == '_')
        })
}

/// A visibility-qualified out-of-line `mod name;` declaration
/// (`pub mod new;`, `pub(crate) mod x;`) names a module and holds no behavior
/// to check. Visibility-qualified `use` lines are deliberately not covered: a
/// retargeted re-export (`pub(crate) use fast::selected;` to
/// `pub(crate) use slow::selected;`) changes which implementation existing call
/// sites use. Only the `;`-terminated form qualifies, so an inline module body
/// or any trailing code stays probed.
fn is_visible_module_declaration(text: &str) -> bool {
    let rest = super::diff::strip_visibility(text);
    if rest.len() == text.len() {
        return false;
    }
    let Some(body) = rest.strip_suffix(';') else {
        return false;
    };
    if body.contains(['{', '}', ';', '=']) {
        return false;
    }
    body.strip_prefix("mod")
        .filter(|tail| tail.starts_with(char::is_whitespace))
        .map(str::trim)
        .is_some_and(|name| {
            let name = name.strip_prefix("r#").unwrap_or(name);
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| crate::analysis::name_letter::is_settled_name_letter(c) || c == '_')
        })
}

/// An `impl`, `struct`, `enum`, `union` or `trait` header (`impl Tr for K where
/// Self: Sized {`, `enum Op<Q: Ord> {`) holds no expression:
/// its `Self: Sized` text only looks like a field `name: Type`, so a
/// constructed-field probe on it reports a gap that does not exist (#8389).
/// The header itself stays probed as `static_unknown`, so a changed bound is
/// never silently dropped. A one-line `impl` whose body holds a `fn` is not a
/// header.
pub(crate) fn is_item_header(text: &str) -> bool {
    // A trailing comment (`// fn go`) must not read as a body.
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let text = masked.trim();
    let text = text
        .strip_prefix("unsafe")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map_or(text, str::trim_start);
    let word_after = |word: &str| {
        text.strip_prefix(word).is_some_and(|rest| {
            rest.is_empty() || rest.starts_with('<') || rest.starts_with(char::is_whitespace)
        })
    };
    // A `;` inside brackets (`where [u8; 4]: Copy`) is an array type, not a body.
    let mut depth = 0usize;
    let body_semicolon = text.chars().any(|c| match c {
        '[' | '(' => {
            depth += 1;
            false
        }
        ']' | ')' => {
            depth = depth.saturating_sub(1);
            false
        }
        ';' => depth == 0,
        _ => false,
    });
    if body_semicolon {
        return false;
    }
    // Text after the opening `{` is a one-line body, not a header.
    if text.contains('{') && !text.ends_with('{') {
        return false;
    }
    // A one-line `impl` body holding a `fn` is not a header. A type header's
    // `fn` is a fn-pointer bound (`T: Fn(fn(u8))`) and stays a header. A line
    // opening with `impl` that holds no body brace or `;` is the first line
    // of a rustfmt-wrapped header (`impl<T, const N: usize> Drop`) and also
    // declares only: its generic bounds are not fields or calls.
    // A const-generic block, a macro or an array-length call in the header
    // (`impl Foo<[u8; width()]>`) is an expression that can call code, so it
    // keeps its call probe exactly as for the other item headers below.
    if word_after("impl")
        && !text.contains("fn ")
        && !generics_hold_expression(text.strip_prefix("impl").unwrap_or(text))
    {
        return true;
    }
    // #9170: a `struct`/`enum`/`union`/`trait` header declares generic bounds
    // (`enum Op<Q: Ord + Copy> {`) and runs nothing; the bound only looks
    // like a field `name: Type`. Only a header that opens its body on this
    // line counts, so a one-line `struct A { x: u8 }` stays probed.
    let declared = super::diff::strip_visibility(text);
    let declared = declared
        .strip_prefix("unsafe")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map_or(declared, str::trim_start);
    ["struct", "enum", "union", "trait"].iter().any(|word| {
        declared.strip_prefix(word).is_some_and(|rest| {
            // `union` is a contextual keyword: `union = Bits {` is an
            // expression, so a declaration needs an identifier next.
            rest.starts_with(char::is_whitespace)
                && rest
                    .trim_start()
                    .starts_with(|c: char| c.is_alphabetic() || c == '_')
                && text.ends_with('{')
                && !generics_hold_expression(rest)
        })
    })
}

/// A one-line `type` item, whether a trait's associated type (`type Eq: CmpEq;`,
/// `type Item;`), an impl's binding (`type Eq = __m128i;`) or a type alias
/// (`pub type Map<K> = BTreeMap<K, u8>;`), declares a type and runs nothing
/// (#14429). Its `name: Bound` only looks like a constructed field `name:
/// value`, so it reads as one `static_unknown`, like an item header, and a
/// changed type stays visible. The line must hold the whole item, ending in
/// `;`. A type that holds an expression (a block, a macro, or any array
/// length) keeps its ordinary families.
pub(crate) fn is_type_item_declaration(text: &str) -> bool {
    let masked = mask_comments_and_strings(text);
    let text = masked.trim();
    let declared = super::diff::strip_visibility(text);
    let declared = declared
        .strip_prefix("default")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map_or(declared, str::trim_start);
    let Some(rest) = declared
        .strip_prefix("type")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map(str::trim_start)
    else {
        return false;
    };
    let name_len = rest
        .find(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
        .unwrap_or(rest.len());
    let name = rest.get(..name_len).unwrap_or_default();
    let starts_like_identifier = name
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_');
    let Some(body) = rest.strip_suffix(';') else {
        return false;
    };
    // A `;` outside brackets joins a second statement (`type A = u8; f();`);
    // one inside an array type (`[u8; 4]`) is part of the type.
    let mut depth = 0usize;
    let second_statement = body.chars().any(|c| match c {
        '[' | '(' | '<' => {
            depth += 1;
            false
        }
        ']' | ')' | '>' => {
            depth = depth.saturating_sub(1);
            false
        }
        ';' => depth == 0,
        _ => false,
    });
    // An array length is a const expression evaluated in the type
    // (`[T; 4]`), so the item keeps its ordinary families, as the inline
    // bound owner rule requires.
    let has_array_length = array_length_texts(body).next().is_some();
    starts_like_identifier
        && !second_statement
        && !has_array_length
        && !generics_hold_expression(body)
}

/// A const-generic default (`<const N: usize = { capacity() }>`) or an array
/// length in a generic default is an expression that runs at compile time and
/// can call code, so a header carrying one keeps its call probe instead of
/// reading as declaration-only. `rest` ends with the header's own `{`.
fn generics_hold_expression(rest: &str) -> bool {
    let generics = rest.strip_suffix('{').unwrap_or(rest);
    let masked = mask_comments_and_strings(generics);
    // A block expression, or a macro invocation, in the header.
    let bang_macro = masked
        .match_indices('!')
        .any(|(i, _)| masked[i + 1..].trim_start().starts_with(['(', '[', '{']));
    // An array length call: `(` after a `;` (`[u8; cap()]`), not `[u8; 4]`.
    let array_len_call = array_length_texts(&masked).any(|len| len.contains('('));
    masked.contains('{') || bang_macro || array_len_call
}

/// The array-length text of each `[elem; len]` in `text`: the text after the
/// `;` that belongs to that bracket's own frame, so a `;` inside a nested
/// element (`[([u8; 4], fn()); 3]`) is not the outer length's separator.
fn array_length_texts(text: &str) -> impl Iterator<Item = &str> {
    // Each open bracket: (kind, byte index, its own `;` if it is a `[`).
    let mut frames: Vec<(char, usize, Option<usize>)> = Vec::new();
    let mut lengths = Vec::new();
    for (i, c) in text.char_indices() {
        match c {
            '[' | '(' | '{' => frames.push((c, i, None)),
            ';' => {
                if let Some(frame) = frames.last_mut()
                    && frame.0 == '['
                    && frame.2.is_none()
                {
                    frame.2 = Some(i);
                }
            }
            ']' | ')' | '}' => {
                if let Some((kind, _, semi)) = frames.pop()
                    && kind == '['
                    && let Some(semi) = semi
                {
                    lengths.push(&text[semi + 1..i]);
                }
            }
            _ => {}
        }
    }
    lengths.into_iter()
}

/// A line that only opens or closes a block (`}`, `});`, `} else {`,
/// `else {`) carries no expression of its own (#4216 row 5). Opening `(`
/// and `[` are not delimiters here, so a unit `()` or empty `[]` value is
/// never structural; nor is `else if`, a tail value, or a call.
///
/// Structural is not the same as ignorable: inserting `} else {` alone
/// splits a block and changes behavior. The diff producer skips a
/// structural line only when its contiguous changed run also holds a
/// behavioral line that seeds the probe for that change.
pub(crate) fn is_structural_delimiter_line(text: &str) -> bool {
    let rest = text.trim_matches(|ch: char| {
        matches!(ch, '{' | '}' | ')' | ']' | ';' | ',') || ch.is_whitespace()
    });
    rest.is_empty() || rest == "else"
}

#[cfg(test)]
mod tests;
