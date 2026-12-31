use super::assertion_selection::PythonAssertionFocus;
use super::coarse_projection::{EditShape, owner_call_only_in_coarse_projection};
use super::effect_alignment::{
    ChangedEffect, EffectReads, calls_owner_through_module, expected_computed_through_owner,
};
use super::message_pin::membership::MembershipPin;
use super::method_result_local::{
    assertion_runs_after_bind, oracle_reads_result_local, whole_list_literal_body,
};
use super::owners_tests::collect_imports_from_statements;
use super::probe_shape::classify_probe_shape;
use super::related_tests::TestLookup;
use super::related_tests::{
    exception_body_calls, exception_body_observes_token, oracle_operand_calls,
    oracle_operand_name_count, oracle_operand_names, oracle_operand_protocol_entry,
    owner_class_locals, owner_method_bound_locals, owner_method_result_locals,
    owner_module_callees, owner_result_locals, setup_bound_receivers,
};
use super::source_facts::parse_module_result;
use super::wrapped_call::owner_call_only_wrapped_in;
use super::{
    PythonOwner, PythonTest, assertion_calls_method_only_on_foreign_receiver,
    has_identifier_boundary, import_source_module_matches_owner, parse_attribute_assignment,
    python_dict_field_segment_parts, significant_change_tokens,
    strong_test_calls_owner_method_on_bound_receiver, strong_test_imports_owner_from_module,
    strong_tests_import_only_rival_modules, top_level_python_segments,
};
use crate::domain::{OracleKind, OracleStrength, OwnerKind, ProbeFamily, RelatedTest};
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

mod key_overridden;
mod list_subscript;
mod owner_name_reference;
mod raise_arguments;
mod returned_inputs;
mod tuple_return;
pub(super) use raise_arguments::same_class_raise_argument_edit;
mod route_json;
use route_json::{ResponseRead, json_equivalent_keys, reads_response_json};
mod stranger_method;
/// The visible read-out of the sink-alignment decision. `ripr`'s value over
/// coverage is that a strong oracle credits `exposed` only when it *observes the
/// changed sink*, not merely reaches the owner. This carries which token
/// category the strongest oracle matched so a consumer can see *why* a strong
/// oracle did or did not credit `exposed`. It is a pure read-out: the boolean
/// the classifier uses is derived from `oracle_alignment` (see
/// [`SinkAlignment::observes`]), so the surfaced value can never disagree with
/// the decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SinkAlignment {
    pub(super) changed_sink: Option<String>,
    pub(super) observed_sink: Option<String>,
    /// One of `direct | alias | changed_sink_token | orthogonal | unknown`.
    pub(super) oracle_alignment: String,
    pub(super) alignment_reason: String,
    /// When family selection replaces `alignment_reason`, the strength-only
    /// sink-alignment reason that would have surfaced before the override
    /// (#6910 item 1).
    pub(super) superseded_alignment_reason: Option<String>,
    /// The assertion that credited the alignment, when one did. The finding
    /// reports it as its related test's oracle (RIPR-SPEC-0238 rule 4).
    pub(super) credited: Option<CreditedAssertion>,
}

/// The one assertion whose gates all held for the crediting branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CreditedAssertion {
    pub(super) test_name: String,
    pub(super) test_file: std::path::PathBuf,
    pub(super) text: String,
    pub(super) kind: OracleKind,
}

/// Per-related-test sink observation state for row-level miss attribution (#5574).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::analysis::language::python) enum PythonRowSinkAlignmentState {
    /// The family-selected assertion affirmatively observes the changed sink.
    ConfirmedChangedSink,
    /// The assertion observes a distinct sibling sink, not merely lacks proof.
    AffirmativelyOtherSink,
    /// A strong assertion exists but sink alignment is not established.
    Unresolved,
    /// No family-relevant strong assertion applies to this row.
    NotApplicable,
}

/// Row-scoped sink alignment read-out (#5574). Finding-wide [`SinkAlignment`]
/// reduces from a slice of these without changing aggregate semantics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::language::python) struct PythonRowSinkAlignment {
    pub(in crate::analysis::language::python) state: PythonRowSinkAlignmentState,
    pub(in crate::analysis::language::python) observed_sink: Option<String>,
    pub(in crate::analysis::language::python) category: Option<&'static str>,
    pub(in crate::analysis::language::python) reason: &'static str,
    pub(in crate::analysis::language::python) credited: Option<CreditedAssertion>,
    /// A tied exact assertion that passes the row's gates when the
    /// family selector's later-line choice does not (#6910).
    pub(super) exact_tie_winner: Option<String>,
}

impl SinkAlignment {
    /// Preserve the aggregate's exact credit and allow independently credited
    /// identical assertions to tie. A same-diff stamp can then choose among
    /// them without promoting an unrelated test that has the same grade.
    pub(super) fn append_headline_observers(
        &self,
        rows: &[RelatedTest],
        alignments: &[PythonRowSinkAlignment],
        evidence: &mut Vec<String>,
    ) {
        let Some(credit) = self.credited.as_ref().filter(|_| self.observes()) else {
            return;
        };
        let mut counts = std::collections::BTreeMap::new();
        for row in rows {
            *counts.entry((&row.file, &row.name)).or_insert(0usize) += 1;
        }
        let mut observers = Vec::new();
        for (row, state) in rows.iter().zip(alignments) {
            let identity = (&row.file, &row.name);
            if counts.get(&identity) != Some(&1) {
                continue;
            }
            let equivalent = state.credited.as_ref().is_some_and(|other| {
                (&other.test_file, &other.test_name) == identity
                    && other.text == credit.text
                    && other.kind == credit.kind
                    && state.observed_sink == self.observed_sink
            });
            if identity == (&credit.test_file, &credit.test_name) || equivalent {
                observers.push(row.headline_observer_evidence());
            }
        }
        // A receipt is only needed to distinguish rows. Equal evidence on
        // every row leaves the ordinary same-rank changed-test rule in force.
        if observers.len() != rows.len() {
            evidence.extend(observers);
        }
    }

    /// The decision the classifier uses, derived from the alignment so the two
    /// can never drift. A strong oracle observes the owner when the alignment is
    /// `direct`/`alias`/`changed_sink_token`. An empty token set cannot establish
    /// observation; an assertion must satisfy one of the existing credit branches.
    pub(super) fn observes(&self) -> bool {
        matches!(
            self.oracle_alignment.as_str(),
            "direct" | "alias" | "changed_sink_token"
        )
    }

    /// The same read-out with a non-delegatable reason: a related row has
    /// no family-relevant assertion (`no_family_relevant_assertion`) or now
    /// shows a different assertion than the strength-only pick
    /// (`other_behavior_assertion_passed_over`), #5572. Only the surfaced
    /// finding fields use it; the classifier decided from `observes()` first,
    /// and the gap ledger never delegates either reason.
    pub(super) fn with_family_selection_reason(
        mut self,
        reason: &str,
        superseded_alignment_reason: Option<String>,
    ) -> Self {
        self.superseded_alignment_reason = superseded_alignment_reason;
        self.alignment_reason = reason.to_string();
        self
    }

    /// The alignment surfaced when the classifier did not reach a strong-oracle
    /// branch (no-static-path, static-limit, heuristic-only, or weak-oracle
    /// findings never compute owner alignment). `changed_sink` is retained
    /// because it describes the changed line regardless of the test side.
    pub(super) fn unknown(changed_sink: Option<String>) -> Self {
        SinkAlignment {
            changed_sink,
            observed_sink: None,
            oracle_alignment: "unknown".to_string(),
            alignment_reason: "no_strong_oracle".to_string(),
            superseded_alignment_reason: None,
            credited: None,
        }
    }
}

/// Whether `token` appears in `text` as a whole Python identifier rather than a
/// substring of a larger one. Without this, a common changed-sink token like
/// `buffer` would spuriously "observe" an unrelated oracle that merely contains
/// it (e.g. `buffered_stream` from a different class), over-crediting `exposed` —
/// a confirmed false-exposed vector. Mirrors the identifier-boundary rule of
/// [`has_identifier_boundary`]; whole words such as `key` in `Invalid key` still
/// match, so genuine sink observation is preserved.
pub(super) fn oracle_text_observes_token(text: &str, token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    text.match_indices(token)
        .any(|(idx, _)| has_identifier_boundary(text, idx, token.len()))
}

/// Classify whether a strong related-test oracle actually observes the changed
/// behavior's sink — and *which* token category matched. Reach-plus-strong-oracle
/// is not enough: a strong oracle that asserts a *different* value (e.g. a
/// wrapper's return) does not discriminate the change. The three token groups
/// (owner name, import alias, changed-sink tokens) are probed in order against
/// the admitted strong assertions. Empty token groups supply no observation
/// credit; the call and effect branches can still observe the actual output.
#[cfg(test)]
pub(super) fn classify_sink_alignment(
    owner: &PythonOwner,
    line_text: &str,
    related: &[RelatedTest],
    all_tests: &[PythonTest],
) -> SinkAlignment {
    classify_sink_alignment_with_old(
        owner,
        line_text,
        None,
        related,
        all_tests,
        Default::default(),
        AlignmentSite::default(),
    )
}

/// Whether a strong related-test oracle actually observes the changed behavior's
/// sink — not merely reaches the owner. Derived from [`classify_sink_alignment`]
/// so the boolean and the surfaced `oracle_alignment` can never disagree. Now a
/// `#[cfg(test)]` regression helper: production code reads the alignment directly
/// via [`SinkAlignment::observes`], and the boolean tests pin that observation
/// requires a crediting branch.
#[cfg(test)]
pub(super) fn strong_oracle_observes_owner(
    owner: &PythonOwner,
    line_text: &str,
    related: &[RelatedTest],
    all_tests: &[PythonTest],
) -> bool {
    classify_sink_alignment(owner, line_text, related, all_tests).observes()
}

/// Whether the changed line is genuinely a control-flow construct (a predicate or
/// error-path), for the empty-token-delta fallback gate. This mirrors the
/// `Predicate` and `ErrorPath` conditions of [`classify_probe_shape`] WITHOUT its
/// default arm (which returns `Control` for any unrecognized line, e.g. a plain
/// `total = base - bonus` assignment). Keying the empty-delta operand fallback on
/// this precise shape — not the default-polluted delta kind — is the #1288 fix:
/// only a real branch / raise change can be discriminated by an outcome oracle that
/// merely matches a line token; a value-producing assignment cannot.
fn is_control_flow_change_line(line_text: &str) -> bool {
    let trimmed = line_text.trim_start();
    (trimmed.contains(" if ") && trimmed.contains(" else "))
        || trimmed.starts_with("if ")
        || trimmed.starts_with("elif ")
        || trimmed.starts_with("while ")
        || trimmed.starts_with("for ")
        || trimmed.starts_with("match ")
        || trimmed.starts_with("case ")
        || trimmed.starts_with("raise ")
        || trimmed == "raise"
        || trimmed.starts_with("try:")
        || trimmed.starts_with("except ")
        || trimmed.starts_with("except* ")
        || trimmed.starts_with("finally:")
        || (trimmed.starts_with("with ") && trimmed.contains("raises("))
}

mod like_words;

/// Names the Python `builtins` module binds that a changed line spells as an
/// annotation or a call (#19068). They identify no changed sink, so the
/// changed-sink-token credit never matches on them.
const PYTHON_BUILTIN_NAMES: &[&str] = &[
    "abs",
    "all",
    "any",
    "ascii",
    "bin",
    "bool",
    "bytearray",
    "bytes",
    "callable",
    "chr",
    "classmethod",
    "complex",
    "dict",
    "dir",
    "divmod",
    "enumerate",
    "filter",
    "float",
    "format",
    "frozenset",
    "getattr",
    "hasattr",
    "hash",
    "hex",
    "int",
    "isinstance",
    "issubclass",
    "iter",
    "len",
    "list",
    "map",
    "max",
    "min",
    "next",
    "object",
    "oct",
    "ord",
    "pow",
    "print",
    "property",
    "range",
    "repr",
    "reversed",
    "round",
    "set",
    "setattr",
    "slice",
    "sorted",
    "staticmethod",
    "str",
    "sum",
    "super",
    "tuple",
    "type",
    "vars",
    "zip",
];

fn is_python_builtin_name(token: &str) -> bool {
    PYTHON_BUILTIN_NAMES.contains(&token)
}

pub(super) mod field_apart;
use field_apart::FieldsApart;

/// The plain name a function or method owner's changed line assigns
/// (`code = ...`, `code: int = ...`), which is a local of that owner. `None`
/// for an attribute, subscript, tuple or augmented target, a comparison, and
/// for class and module owners, whose assignments bind readable attributes.
fn function_local_assignment_target<'a>(
    line_text: &'a str,
    owner: &PythonOwner,
) -> Option<&'a str> {
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
    ) {
        return None;
    }
    let trimmed = line_text.trim_start();
    let name_end = trimmed
        .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .unwrap_or(trimmed.len());
    let name = &trimmed[..name_end];
    if name.is_empty() || name.starts_with(|ch: char| ch.is_ascii_digit()) {
        return None;
    }
    let rest = trimmed[name_end..].trim_start();
    let after_annotation = match rest.strip_prefix(':') {
        Some(annotation) => &annotation[annotation.find('=')?..],
        None => rest,
    };
    let value = after_annotation.strip_prefix('=')?;
    (!value.starts_with('=')).then_some(name)
}

/// The names a function owner declares `global` in its own body
/// (`global code`, `global a, b`): an assignment to one writes module state
/// that a test can read as `<module>.<name>`, not a local (#17644).
///
/// Only the owner's own scope counts. A nested `def` or `class` body declares
/// for that inner scope, and a line inside a triple-quoted string is not a
/// statement. `nonlocal` names are left out: enclosing-function state has no
/// name a test can spell, so the owner-call branches are its only observers.
pub(super) fn owner_global_names(owner_source: &str, owner: &PythonOwner) -> Vec<String> {
    let mut names = Vec::new();
    let mut nested_indent: Option<usize> = None;
    let mut open_quote: Option<&str> = None;
    for line in owner_source
        .lines()
        .skip(owner.start_line)
        .take(owner.end_line.saturating_sub(owner.start_line))
    {
        let code = line.trim_start();
        let indent = line.len() - code.len();
        if let Some(quote) = open_quote {
            if line.matches(quote).count() % 2 == 1 {
                open_quote = None;
            }
            continue;
        }
        if let Some(quote) = ["\"\"\"", "'''"]
            .into_iter()
            .find(|quote| line.matches(quote).count() % 2 == 1)
        {
            open_quote = Some(quote);
            continue;
        }
        if code.is_empty() || code.starts_with('#') {
            continue;
        }
        if nested_indent.is_some_and(|nested| indent > nested) {
            continue;
        }
        nested_indent = None;
        let mut words = code.splitn(2, char::is_whitespace);
        let keyword = words.next().unwrap_or_default();
        if matches!(keyword, "def" | "class" | "async") {
            nested_indent = Some(indent);
            continue;
        }
        if keyword != "global" {
            continue;
        }
        let declared = words.next().unwrap_or_default();
        let declared = declared.split(['#', ';']).next().unwrap_or_default();
        names.extend(
            declared
                .split(',')
                .map(str::trim)
                .take_while(|name| {
                    !name.is_empty()
                        && name
                            .chars()
                            .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
                })
                .map(str::to_string),
        );
    }
    names
}

/// Parse a dict-literal line (a `return {...}` or `lhs = {...}`) into its top-level
/// `(key, value)` pairs. Keys are unquoted; values keep their source text. Returns
/// `None` if the line has no `{...}` body or no parseable fields.
pub(super) fn parse_dict_literal_fields(line: &str) -> Option<Vec<(String, String)>> {
    let trimmed = line.trim();
    // The dict EXPRESSION must literally START with `{` (after an optional `return `),
    // not merely contain one — otherwise an f-string like `f"{value:.3f}"`, a
    // `.format(...)` call, or any line with `{` inside a string literal is mis-read as
    // a dict literal and wrongly gated (this follow-up fixes a regressed f-string
    // discriminator). A set literal `{1, 2}` is naturally excluded below since it has
    // no top-level `key: value` segments.
    let expr = trimmed
        .strip_prefix("return ")
        .map(str::trim)
        .unwrap_or(trimmed);
    let body = expr.strip_prefix('{')?.strip_suffix('}')?;
    let mut fields = Vec::new();
    for segment in top_level_python_segments(body) {
        if let Some((key, value)) = python_dict_field_segment_parts(segment) {
            fields.push((key.to_string(), value.trim().to_string()));
        }
    }
    if fields.is_empty() {
        None
    } else {
        Some(fields)
    }
}

/// For a dict-literal field-construction change, the keys whose value differs
/// between the old and new line (added / removed / re-valued), plus the NEW values
/// of those keys. Returns `None` when the change is not a dict-literal change on
/// both sides, or when nothing localizable changed — in which case the #1290
/// dict-element gate is a pass-through.
pub(super) fn dict_changed_keys_and_values(
    old_line: Option<&str>,
    new_line: &str,
) -> Option<(Vec<String>, Vec<String>)> {
    let old = parse_dict_literal_fields(old_line?)?;
    let new = parse_dict_literal_fields(new_line)?;
    let mut changed_keys = Vec::new();
    let mut changed_values = Vec::new();
    for (key, value) in &new {
        let old_value = old.iter().find(|(k, _)| k == key).map(|(_, v)| v);
        if old_value != Some(value) {
            changed_keys.push(key.clone());
            changed_values.push(value.clone());
        }
    }
    // A key present in the old line but removed in the new line is also a change.
    for (key, _) in &old {
        if !new.iter().any(|(k, _)| k == key) {
            changed_keys.push(key.clone());
        }
    }
    if changed_keys.is_empty() {
        None
    } else {
        Some((changed_keys, changed_values))
    }
}

/// Whether a strong oracle observes the CHANGED dict element (#1290 / #6585): a
/// subscript or `.get(...)` of a changed key, the changed value literal when the
/// oracle does not solely subscript an unchanged sibling, or a whole-collection
/// comparison. Conservative — when in doubt it returns `true` (credit stands) so a
/// genuine discriminator is never dropped; it only returns `false` for an oracle
/// that observes purely a sibling key or an aggregate.
pub(super) fn oracle_observes_changed_dict_element(
    oracle: &str,
    changed_keys: &[String],
    changed_values: &[String],
) -> bool {
    // A whole-collection comparison (`== {...}` / `== [...]`) observes every
    // element, unless what it compares is one unchanged sibling key's value
    // (`build()["errors"] == []` after only `"items"` changed, #18851).
    if oracle_compares_whole_collection(oracle)
        && !compared_operand_solely_subscripts_unchanged_dict_key(oracle, changed_keys)
    {
        return true;
    }
    // Observes a changed value literal (e.g. the new `9090` / `"failure"`), but
    // not when that literal only appears beside a sibling-key subscript
    // (`assert build()['timeout'] == 80` after `'port'` changed to `80`).
    for value in changed_values {
        if oracle_contains_value_literal(oracle, value)
            && !oracle_solely_subscripts_unchanged_dict_key(oracle, changed_keys)
        {
            return true;
        }
    }
    // Subscripts a changed key by literal (`["port"]`, `['port']`, `.get("port")`).
    changed_keys
        .iter()
        .any(|key| oracle_subscripts_dict_key(oracle, key))
}

fn oracle_subscripts_dict_key(oracle: &str, key: &str) -> bool {
    oracle.contains(&format!("[\"{key}\"]"))
        || oracle.contains(&format!("['{key}']"))
        || oracle.contains(&format!(".get(\"{key}\")"))
        || oracle.contains(&format!(".get('{key}')"))
}

fn oracle_has_literal_dict_subscript(oracle: &str) -> bool {
    oracle.contains("[\"")
        || oracle.contains("['")
        || oracle.contains(".get(\"")
        || oracle.contains(".get('")
}

fn oracle_solely_subscripts_unchanged_dict_key(oracle: &str, changed_keys: &[String]) -> bool {
    oracle_has_literal_dict_subscript(oracle)
        && !changed_keys
            .iter()
            .any(|key| oracle_subscripts_dict_key(oracle, key))
}

/// [`oracle_solely_subscripts_unchanged_dict_key`] for the operand left of the
/// first `==` only, so string elements of the compared display (`== ["a"]`)
/// are not read as subscripts.
fn compared_operand_solely_subscripts_unchanged_dict_key(
    oracle: &str,
    changed_keys: &[String],
) -> bool {
    let blanked = blank_quoted_strings(oracle);
    blanked
        .find("==")
        .and_then(|at| oracle.get(..at))
        .is_some_and(|left| oracle_solely_subscripts_unchanged_dict_key(left, changed_keys))
}

/// `text` with the contents of its quoted strings blanked out; keeps byte offsets so the
/// caller can still index the original. Escapes inside strings are honoured.
pub(super) fn blank_quoted_strings(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in text.chars() {
        match quote {
            Some(active) => {
                let closes = !escaped && ch == active;
                escaped = !escaped && ch == '\\';
                if closes {
                    quote = None;
                    out.push(ch);
                } else {
                    out.extend(std::iter::repeat_n('_', ch.len_utf8()));
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                }
                out.push(ch);
            }
        }
    }
    out
}

/// A whole-collection comparison (RIPR-SPEC-0238 rule 10): `<owner result> == {…}`
/// or `== […]` where the display holds only literals (a display that subscripts,
/// calls or `.get`s other data supplies no whole-output evidence) and the other
/// operand is not itself a literal wrapper such as `list((10,))`. Equality is
/// symmetric, so the display may also be written first, `assert {…} == result`
/// (#18369): the display must then be the whole left operand.
pub(super) fn oracle_compares_whole_collection(oracle: &str) -> bool {
    let blanked = blank_quoted_strings(oracle);
    blanked.match_indices("==").any(|(at, _)| {
        let before = blanked[..at].chars().next_back();
        if before.is_some_and(|c| matches!(c, '=' | '!' | '<' | '>')) {
            return false;
        }
        if blanked[at + 2..].starts_with('=') {
            return false;
        }
        let left = blanked[..at].trim_start();
        let left = left.strip_prefix("assert").unwrap_or(left);
        let right = blanked[at + 2..].trim_start();
        // Expected last: `result == {…}`.
        if let Some(display) = leading_literal_display(right)
            && !display_reads_other_data(display)
            && operand_names_data(left)
        {
            return true;
        }
        // Expected first: `{…} == result`; the display is the whole left operand
        // and the right operand ends before a message, comment, boolean
        // connective or conditional; a chained `==` observes only its middle.
        let left = left.trim();
        leading_literal_display(left).is_some_and(|display| {
            display.len() == left.len()
                && !display_reads_other_data(display)
                && leading_operand(right).is_some_and(|operand| {
                    leading_literal_display(operand).is_none()
                        && !erases_order(operand)
                        && operand_names_data(&strip_string_prefixes(operand))
                })
        })
    })
}

/// The comparison operand `text` opens with: up to a depth-0 `,`, `;`,
/// newline, `#` or `and`. `None` when a depth-0 comparison follows
/// (`a == b == c` compares only its middle operand) or an `or` / conditional
/// tail lets the assertion pass without the equality, including one after an
/// `and` (`== r and c or d` parses as `(== r and c) or d`). A keyword counts at
/// any identifier boundary (`build()\tor ok`, `build()or ok`), and a backslash
/// line continuation does not end the operand.
fn leading_operand(text: &str) -> Option<&str> {
    let is_ident = |c: char| crate::analysis::is_name_letter(c) || c == '_';
    let mut depth = 0usize;
    // Where the operand ends once an `and` conjunct follows; later conjuncts
    // may compare, but an `or` or conditional still bypasses the equality.
    let mut and_at: Option<usize> = None;
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            '\n' if text[..i].trim_end().ends_with('\\') => {}
            ',' | ';' | '\n' | '#' => return Some(text[..and_at.unwrap_or(i)].trim()),
            '=' | '!' | '<' | '>' if and_at.is_none() => return None,
            _ if is_ident(c) && !text[..i].chars().next_back().is_some_and(is_ident) => {
                let word_end = text[i..]
                    .char_indices()
                    .find(|&(_, w)| !is_ident(w))
                    .map_or(text.len(), |(j, _)| i + j);
                match &text[i..word_end] {
                    // `== r or x` and `== r if c else d` need not hold.
                    "or" | "if" => return None,
                    "in" | "is" | "not" if and_at.is_none() => return None,
                    "and" => {
                        and_at.get_or_insert(i);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Some(text[..and_at.unwrap_or(text.len())].trim())
}

/// Whether `operand` is wrapped in a call that erases order or multiplicity
/// (`set(build())`), so the comparison cannot observe a reorder or duplicate.
fn erases_order(operand: &str) -> bool {
    fn call_of<'a>(text: &'a str, wrapper: &str) -> Option<&'a str> {
        text.strip_prefix(wrapper)
            .and_then(|rest| rest.trim_start().strip_prefix('('))
            .map(str::trim_start)
    }
    let mut operand = operand.trim_start();
    operand = operand
        .strip_prefix("await ")
        .unwrap_or(operand)
        .trim_start();
    // An order-keeping `list(...)` / `tuple(...)` layer keeps the inner
    // erasure: `tuple(sorted(build()))`.
    while let Some(inner) = ["list", "tuple"]
        .iter()
        .find_map(|wrapper| call_of(operand, wrapper))
    {
        operand = inner;
    }
    [
        "set",
        "frozenset",
        "sorted",
        "Counter",
        "collections.Counter",
    ]
    .iter()
    .any(|wrapper| call_of(operand, wrapper).is_some())
}

/// `operand` without the `f`/`b`/`r`/`u` prefix letters of its (blanked)
/// string literals, so a bare f-string does not read as named data.
fn strip_string_prefixes(operand: &str) -> String {
    let mut out = String::with_capacity(operand.len());
    let mut word = String::new();
    for c in operand.chars() {
        if crate::analysis::is_name_letter(c) || c == '_' {
            word.push(c);
            continue;
        }
        let is_prefix = (1..=2).contains(&word.len())
            && word
                .chars()
                .all(|w| matches!(w.to_ascii_lowercase(), 'f' | 'b' | 'r' | 'u'));
        if !(is_prefix && matches!(c, '"' | '\'')) {
            out.push_str(&word);
        }
        word.clear();
        out.push(c);
    }
    out.push_str(&word);
    out
}

/// The balanced `{…}` / `[…]` display that `text` opens with, if any.
fn leading_literal_display(text: &str) -> Option<&str> {
    let open = text.chars().next().filter(|c| matches!(c, '{' | '['))?;
    let close = if open == '{' { '}' } else { ']' };
    let mut depth = 0usize;
    let end = text.char_indices().find_map(|(i, c)| {
        if c == open || c == '{' || c == '[' {
            depth += 1;
        } else if c == close || c == '}' || c == ']' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(i);
            }
        }
        None
    })?;
    Some(&text[..=end])
}

/// Whether a literal display subscripts, calls or `.get`s other data.
fn display_reads_other_data(display: &str) -> bool {
    // A `(` is a call only after a name, `)` or `]`; a tuple display opens one
    // after `:`, `,` or another bracket.
    let calls = display.char_indices().any(|(i, c)| {
        c == '('
            && display[..i]
                .trim_end()
                .chars()
                .next_back()
                .is_some_and(|p| crate::analysis::is_name_letter(p) || matches!(p, '_' | ')' | ']'))
    });
    calls
        || display.contains(".get")
        || display.char_indices().any(|(i, c)| {
            c == '['
                && display[..i].chars().next_back().is_some_and(|p| {
                    crate::analysis::is_name_letter(p) || matches!(p, '_' | ']' | ')' | '"' | '\'')
                })
        })
}

/// Whether the other operand names data beyond literal wrappers such as
/// `list((10,))`.
fn operand_names_data(operand: &str) -> bool {
    let mut residue = operand.to_string();
    for wrapper in ["frozenset", "sorted", "tuple", "list", "dict", "set"] {
        residue = residue.replace(wrapper, "");
    }
    residue.chars().any(char::is_alphabetic)
}

/// Whether byte offset `start` of `text` lies inside a quoted string literal.
fn inside_quoted_string(text: &str, start: usize) -> bool {
    blank_quoted_strings(text)
        .get(start..start + 1)
        .is_some_and(|c| c == "_")
}

/// Whether the oracle contains the changed element's value as a WHOLE literal
/// token (RIPR-SPEC-0238 rule 10): a number not adjacent to a digit, letter, `_`
/// or `.` (so `80` is not found inside `8080`), a string as a complete quoted
/// literal (so `y` is not found inside `"yes"`). Any other value expression keeps
/// the substring match.
pub(super) fn oracle_contains_value_literal(oracle: &str, value: &str) -> bool {
    let value = value.trim();
    let literal = value.trim_matches('"').trim_matches('\'');
    if literal.is_empty() || (literal.len() < 2 && literal.len() == value.len()) {
        return false;
    }
    let quoted = value.len() >= 2
        && literal.len() + 2 == value.len()
        && (value.starts_with('"') && value.ends_with('"')
            || value.starts_with('\'') && value.ends_with('\''));
    if quoted {
        return !literal.contains(['"', '\''])
            && (oracle.contains(&format!("\"{literal}\""))
                || oracle.contains(&format!("'{literal}'")));
    }
    let digits = literal.strip_prefix('-').unwrap_or(literal);
    let numeric = digits.starts_with(|c: char| c.is_ascii_digit())
        && digits
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == '_');
    if !numeric {
        return oracle.contains(literal);
    }
    let adjacent = |c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '.';
    oracle.match_indices(literal).any(|(start, found)| {
        let before = oracle[..start].chars().next_back();
        let after = oracle[start + found.len()..].chars().next();
        !before.is_some_and(adjacent)
            && !after.is_some_and(adjacent)
            && !inside_quoted_string(oracle, start)
    })
}

/// A multi-line dict or list literal element (`"retries": 3,` between `return {`
/// and `}`) cannot be localized from its own line. Join the enclosing literal on
/// the new side and, with the paired old line substituted, on the old side, so the
/// dict-element and list-element gates judge the same changed element they judge
/// for a one-line literal. `None` when the line is not one element line of a
/// bracketed literal bound by `return` or an assignment.
pub(super) fn enclosing_literal_pair(
    source: &str,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
) -> Option<(String, String)> {
    let old_line_text = old_line_text?;
    let lines: Vec<&str> = source.lines().collect();
    let index = line.checked_sub(1)?;
    let changed = *lines.get(index)?;
    if changed.trim() != line_text.trim() || old_line_text.contains('#') {
        return None;
    }
    let indent = |text: &str| text.len() - text.trim_start().len();
    let element_indent = indent(changed);
    let shallower = |i: &usize| !lines[*i].trim().is_empty() && indent(lines[*i]) < element_indent;
    let opener_index = (0..index).rev().find(shallower)?;
    let closer_index = (index + 1..lines.len()).find(shallower)?;
    let opener = lines[opener_index].trim();
    let closer = lines[closer_index].trim();
    let (open, close) = match opener.chars().last()? {
        '{' => ('{', '}'),
        '[' => ('[', ']'),
        _ => return None,
    };
    let prefix = opener[..opener.len() - 1].trim();
    if !closer.starts_with(close)
        || !(prefix == "return" || (prefix.ends_with('=') && !prefix.contains('(')))
    {
        return None;
    }
    let (first, last) = (opener_index + 1, closer_index);
    // A comment would swallow the rest of the joined line and its commas would
    // read as element separators, so any comment inside the literal declines.
    if lines[first..last].iter().any(|text| text.contains('#')) {
        return None;
    }
    // Only a list the owner hands back whole keeps its `return`: a bound list,
    // or one with anything after its `]`, may hold other elements by the time
    // the caller reads it (#20312).
    let lead = if open == '[' && prefix == "return" && closer == "]" {
        "return "
    } else {
        ""
    };
    let join = |replace: &str| {
        let body: Vec<&str> = (first..last)
            .map(|i| if i == index { replace } else { lines[i] }.trim())
            .collect();
        format!("{lead}{open}{}{close}", body.join(" "))
    };
    Some((join(line_text.trim()), join(old_line_text.trim())))
}

/// Parse a list-literal line (a `return [...]`) into its top-level element source
/// texts, in order. Like [`parse_dict_literal_fields`], the expression must literally
/// START with `[` (after an optional `return `) so a subscript expression such as
/// `arr[-1]` or an f-string is never mis-read as a list literal.
fn parse_list_literal_elements(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    let expr = trimmed
        .strip_prefix("return ")
        .map(str::trim)
        .unwrap_or(trimmed);
    let body = expr.strip_prefix('[')?.strip_suffix(']')?;
    let elements: Vec<String> = top_level_python_segments(body)
        .into_iter()
        .map(|segment| segment.trim().to_string())
        .filter(|segment| !segment.is_empty())
        .collect();
    if elements.is_empty() {
        None
    } else {
        Some(elements)
    }
}

/// For a list-literal field-construction change, the positions (indices) whose
/// element differs between the old and new line, plus the NEW element source at
/// those positions. Returns `None` when the change is not a list-literal change on
/// both sides, when the lengths differ (a structural change is observed by `len`),
/// or when nothing changed — in which case the list-element gate is a pass-through.
fn list_changed_indices_and_values(
    old_line: Option<&str>,
    new_line: &str,
) -> Option<(Vec<usize>, Vec<String>, Option<usize>)> {
    let old = parse_list_literal_elements(old_line?)?;
    let new = parse_list_literal_elements(new_line)?;
    // A length change is discriminated by `len(...)`, so it is NOT gated here.
    if old.len() != new.len() {
        return None;
    }
    let mut changed_indices = Vec::new();
    let mut changed_values = Vec::new();
    for (index, (old_value, new_value)) in old.iter().zip(new.iter()).enumerate() {
        if old_value != new_value {
            changed_indices.push(index);
            changed_values.push(new_value.clone());
        }
    }
    if changed_indices.is_empty() {
        None
    } else {
        // The returned list has as many elements as the literal spells only
        // when the literal is the whole returned value on both sides
        // (`return [a, b] + [9]` and `return [a, b][1:]` hand back another
        // list) and no element is unpacked or generated.
        let whole_return = |line: &str| {
            line.trim()
                .strip_prefix("return ")
                .is_some_and(|value| whole_list_literal_body(value).is_some())
        };
        let fixed_len = (old_line.is_some_and(whole_return)
            && whole_return(new_line)
            && new
                .iter()
                .all(|element| !element.starts_with('*') && !element.contains(" for ")))
        .then_some(new.len());
        Some((changed_indices, changed_values, fixed_len))
    }
}

/// Whether a strong oracle observes the CHANGED list element (#1290 / #6585): a
/// subscript of a changed index, the changed element value literal when the
/// oracle does not solely subscript an unchanged sibling, or a whole-collection
/// comparison. Conservative, mirroring [`oracle_observes_changed_dict_element`]: it
/// returns `false` only for an oracle that observes purely a sibling index or an
/// aggregate (`len(...)`).
pub(super) fn oracle_observes_changed_list_element(
    oracle: &str,
    changed_indices: &[usize],
    changed_values: &[String],
) -> bool {
    if oracle_compares_whole_collection(oracle) {
        return true;
    }
    for value in changed_values {
        if oracle_contains_value_literal(oracle, value)
            && !oracle_solely_subscripts_unchanged_list_index(oracle, changed_indices)
        {
            return true;
        }
    }
    changed_indices
        .iter()
        .any(|index| oracle_subscripts_list_index(oracle, *index))
}

fn oracle_subscripts_list_index(oracle: &str, index: usize) -> bool {
    oracle.contains(&format!("[{index}]"))
}

fn oracle_has_list_index_subscript(oracle: &str) -> bool {
    let bytes = oracle.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'[' {
            let mut j = i + 1;
            if j < bytes.len() && bytes[j].is_ascii_digit() {
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b']' {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn oracle_solely_subscripts_unchanged_list_index(oracle: &str, changed_indices: &[usize]) -> bool {
    oracle_has_list_index_subscript(oracle)
        && !changed_indices
            .iter()
            .any(|index| oracle_subscripts_list_index(oracle, *index))
}

/// Split an f-string source (`f"..."`/`f'...'`, optional `r` prefix) into its
/// concatenated literal text and its ordered `{...}` interpolation substrings.
/// Returns `None` if the line (after an optional `return `) is not a single f-string.
pub(super) fn fstring_template(line: &str) -> Option<(String, Vec<String>)> {
    let trimmed = line.trim();
    let expr = trimmed
        .strip_prefix("return ")
        .map(str::trim)
        .unwrap_or(trimmed);
    // Accept f / rf / fr prefixes (case-insensitive), then a quote.
    let lower = expr.to_ascii_lowercase();
    let prefix_len = if lower.starts_with("f\"") || lower.starts_with("f'") {
        1
    } else if lower.starts_with("rf\"")
        || lower.starts_with("rf'")
        || lower.starts_with("fr\"")
        || lower.starts_with("fr'")
    {
        2
    } else {
        return None;
    };
    let rest = &expr[prefix_len..];
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let body = rest.strip_prefix(quote)?.strip_suffix(quote)?;
    // Fail open on f-string shapes this simple parser does not model precisely, so the
    // gate never downgrades on a mis-parse: escaped braces (`{{` / `}}`), a leftover
    // quote from a triple-quoted string, or nested interpolation/format-spec
    // (`{value:{width}}`). When unsupported, return `None` and the gate is a no-op.
    if body.contains("{{") || body.contains("}}") || body.starts_with(quote) {
        return None;
    }
    let mut literals = String::new();
    let mut interpolations = Vec::new();
    let mut depth = 0usize;
    let mut current = String::new();
    for ch in body.chars() {
        match ch {
            '{' => {
                depth += 1;
                if depth > 1 {
                    // Nested interpolation / format-spec — unsupported, fail open.
                    return None;
                }
                continue;
            }
            '}' if depth >= 1 => {
                depth -= 1;
                interpolations.push(current.clone());
                current.clear();
                continue;
            }
            _ => {}
        }
        if depth == 0 {
            literals.push(ch);
        } else {
            current.push(ch);
        }
    }
    if depth != 0 {
        return None;
    }
    Some((literals, interpolations))
}

/// Whether an f-string change is output-length-invariant: the interpolations are
/// identical (so the runtime-substituted text is unchanged) and the literal text has
/// the same length. When true, a `len(...)` oracle provably cannot discriminate the
/// change, so observing the owner's output only through `len` is not a discriminator.
/// A format-spec change (`:.2f` -> `:.3f`) alters an interpolation, so it is NOT
/// length-invariant and is never gated here.
pub(super) fn fstring_change_is_length_invariant(old_line: &str, new_line: &str) -> bool {
    match (fstring_template(old_line), fstring_template(new_line)) {
        (Some((old_literals, old_interps)), Some((new_literals, new_interps))) => {
            old_interps == new_interps
                && old_literals.chars().count() == new_literals.chars().count()
        }
        _ => false,
    }
}

/// Whether an oracle observes the owner's output ONLY through a `len(...)` aggregate
/// — i.e. it calls `len(` and does NOT also observe the output exactly. An oracle
/// that compares against a string literal, or that contains the changed f-string
/// literal text, observes the changed output and is therefore NOT a pure aggregate
/// (so the #1290 1b gate must not downgrade it). Conservative by design: anything
/// other than a clear length-only observation keeps the credit.
pub(super) fn oracle_is_pure_len_aggregate(oracle: &str, changed_literals: &str) -> bool {
    if !oracle.contains("len(") {
        return false;
    }
    // An exact string-equality comparison observes the produced string, not just its
    // length.
    if oracle.contains("== \"")
        || oracle.contains("== '")
        || oracle.contains("==\"")
        || oracle.contains("=='")
    {
        return false;
    }
    // The changed literal text appearing in the oracle means it observes the change.
    let trimmed = changed_literals.trim();
    !(trimmed.len() >= 2 && oracle.contains(trimmed))
}

/// What the classifier read about the changed line from the owner's source,
/// for every sink-alignment read of that line (finding, rows, row misses).
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::analysis::language::python) struct ChangedLineFacts {
    /// The changed line returns an object whose changed fields its `==`
    /// leaves out (#20314, [`equality_blind`]).
    pub(in crate::analysis::language::python) equality_blind: bool,
    /// Every strong related call provably enters the guards around the line
    /// (#9833), so a guarded write is read as run.
    pub(in crate::analysis::language::python) guard_entered: bool,
    /// The changed line returns the same elements in another order (#23231).
    pub(in crate::analysis::language::python) order_only:
        Option<super::coarse_projection::OrderOnly>,
    /// The owner's result cannot carry the changed effect (#17962,
    /// [`super::effect_alignment::result_cannot_read_effect`]).
    pub(in crate::analysis::language::python) result_unread_effect: bool,
    /// The changed line stores a plain local that the owner rebinds before
    /// any read (#18742, [`super::dead_local_store`]), so no read of the
    /// result can carry the change.
    pub(in crate::analysis::language::python) changed_local_unread: bool,
    /// The changed line is a condition that only chooses between same-length
    /// returned list literals (#20316, [`super::chosen_return_lists`]).
    pub(in crate::analysis::language::python) chosen_lists:
        Option<super::chosen_return_lists::ChosenLists>,
}

/// What the owner source says about the changed line beyond its text: the
/// enclosing literal pair, the keys and attributes it writes into the
/// owner's result (#17865), and whether it can decide the owner's returned
/// value (`owner_method_result::changed_line_feeds_return`, #18849).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct AlignmentSite<'a> {
    pub(super) literal_pair: Option<&'a (String, String)>,
    pub(super) result_selectors: Option<&'a [String]>,
    /// The one member of the returned object the changed line stores, when it
    /// decides nothing else the result carries (#17865 part B).
    pub(super) other_member: Option<&'a super::result_other_member::MemberStore>,
    /// Direct `is None` pins of the owner's return the changed line decides
    /// (`direct_none.rs`, #18100 J2).
    pub(super) none_pins: Option<&'a super::direct_none::Witnesses>,
    /// Names the owner declares `global`: an assignment to one writes module
    /// state a test reads as `<module>.<name>`, not a local (#17644).
    pub(super) module_globals: &'a [String],
    pub(super) feeds_return: bool,
    /// The changed line is a `self.<field>` store that no `return`/`yield`
    /// able to follow it reads, so the returned value cannot carry it (#19409).
    pub(super) unreturned_field_store: bool,
    /// The fields the changed line stores when only a returned `self`
    /// carries them (#19495 item 2); empty otherwise. A bound-receiver
    /// assertion observes the store only when it reads one of them.
    pub(super) self_returned_fields: &'a [String],
    /// The owner's file, where the caller has it.
    pub(super) owner_source: Option<&'a str>,
    /// The result fields a changed constructor argument leaves alone (#21283).
    pub(super) fields_apart: Option<&'a FieldsApart>,
    /// The owner of a changed call on one of its parameters (#23273).
    pub(super) owner_call: Option<&'a super::mock_call_checks::OwnerCall>,
    /// The changed line stores a value that the owner's result cannot carry
    /// and no test reads another way (#17962, [`super::result_unread_store`]).
    pub(super) unread_store: bool,
    /// Members of the object the owner builds and returns that cannot read
    /// the changed constructor argument (#20390); empty when not known. An
    /// assertion that reads the result only through them observes nothing.
    pub(super) unread_members: &'a [String],
}

/// Changed-line text and the membership checks that pin its message.
#[derive(Clone, Copy, Debug)]
pub(super) struct SinkAlignmentChange<'a> {
    pub(super) line_text: &'a str,
    pub(super) old_line_text: Option<&'a str>,
    pub(super) membership_pins: &'a [MembershipPin],
}

/// Per-finding state that does not depend on the related rows: the test index
/// and the owner's import-alias locals across every test. Built once so a
/// caller that aligns many rows separately does not rebuild it per row. The
/// index covers every test, not one owner, so a run shares one across all of
/// its owners and only the alias tokens are per owner.
pub(super) struct AlignmentPrep<'a> {
    lookup: Rc<TestLookup<'a>>,
    alias_tokens: Vec<String>,
}

// Alignment preps and test indexes built on this thread, so a test can pin one
// prep per owner and one index per run rather than one per changed line (#10914).
#[cfg(test)]
thread_local! {
    pub(super) static ALIGNMENT_PREPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static ALIGNMENT_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl<'a> AlignmentPrep<'a> {
    pub(super) fn new(owner: &PythonOwner, all_tests: &'a [PythonTest]) -> Self {
        Self::with_lookup(owner, all_tests, Self::lookup(all_tests))
    }

    /// The test index an [`AlignmentPrep`] reads, for a caller that shares one
    /// across owners through [`AlignmentPrep::with_lookup`].
    pub(super) fn lookup(all_tests: &'a [PythonTest]) -> Rc<TestLookup<'a>> {
        #[cfg(test)]
        ALIGNMENT_LOOKUPS.with(|lookups| lookups.set(lookups.get() + 1));
        Rc::new(TestLookup::new(all_tests))
    }

    /// `lookup` must index exactly `all_tests`.
    pub(super) fn with_lookup(
        owner: &PythonOwner,
        all_tests: &'a [PythonTest],
        lookup: Rc<TestLookup<'a>>,
    ) -> Self {
        #[cfg(test)]
        ALIGNMENT_PREPS.with(|preps| preps.set(preps.get() + 1));
        // The same module import appears on each test. Each spelling only
        // needs one check per assertion. Keep the first occurrence in order.
        let mut seen = std::collections::HashSet::new();
        let alias_tokens = all_tests
            .iter()
            .flat_map(|test| owner_import_aliases(owner, test))
            .filter(|token| seen.insert(token.clone()))
            .collect();
        Self {
            lookup,
            alias_tokens,
        }
    }
}

/// Import aliases of the owner: `from m import owner as alias` makes the test
/// assert on `alias(...)`, which still observes the owner's output. A method
/// owner's only importable alias is its class's, which rule 9 does not count
/// as identity alone; an aliased class reaches the bound-receiver branch
/// instead (`from m import Cart as C`, `C().total()`).
fn owner_import_aliases(owner: &PythonOwner, test: &PythonTest) -> Vec<String> {
    let is_method_owner = matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    );
    if is_method_owner || super::test_activation::activation_control(test).is_some() {
        return Vec::new();
    }
    let owner_simple = owner
        .qualified_name
        .rsplit('.')
        .next()
        .unwrap_or(owner.name.as_str());
    test.imports
        .iter()
        .filter(|import| {
            // Free-function alias: require module identity, else a same-named
            // function aliased from an unrelated module credits a false-`exposed`.
            (import.imported == owner_simple || import.imported == owner.name)
                && import_source_module_matches_owner(import, owner, &test.file)
        })
        .filter(|import| import.alias.len() >= 2)
        .map(|import| import.alias.clone())
        .collect()
}

pub(super) fn classify_sink_alignment_with_old(
    owner: &PythonOwner,
    line_text: &str,
    old_line_text: Option<&str>,
    related: &[RelatedTest],
    all_tests: &[PythonTest],
    line_facts: ChangedLineFacts,
    site: AlignmentSite<'_>,
) -> SinkAlignment {
    let prep = AlignmentPrep::new(owner, all_tests);
    classify_sink_alignment_prepared(
        owner,
        related,
        &prep,
        line_facts,
        site,
        SinkAlignmentChange {
            line_text,
            old_line_text,
            membership_pins: &[],
        },
    )
}

/// Row-level sink-alignment states aligned with `related` order (#5574).
pub(in crate::analysis::language::python) fn row_sink_alignments_prepared(
    owner: &PythonOwner,
    line_text: &str,
    old_line_text: Option<&str>,
    related: &[RelatedTest],
    prep: &AlignmentPrep<'_>,
    line_facts: ChangedLineFacts,
    site: AlignmentSite<'_>,
) -> Vec<PythonRowSinkAlignment> {
    sink_alignment_and_rows(
        owner,
        related,
        prep,
        line_facts,
        site,
        SinkAlignmentChange {
            line_text,
            old_line_text,
            membership_pins: &[],
        },
    )
    .1
}

fn not_applicable_row_sink_alignment() -> PythonRowSinkAlignment {
    PythonRowSinkAlignment {
        state: PythonRowSinkAlignmentState::NotApplicable,
        observed_sink: None,
        category: None,
        reason: "no_strong_oracle",
        credited: None,
        exact_tie_winner: None,
    }
}

fn not_applicable_row_sink_alignments(related: &[RelatedTest]) -> Vec<PythonRowSinkAlignment> {
    related
        .iter()
        .map(|_| not_applicable_row_sink_alignment())
        .collect()
}

fn finding_sink_alignment_from_units<'a>(
    units: &[AlignmentUnit<'a>],
    branches: &[CreditBranch<'_, 'a>],
    changed_sink: Option<String>,
    fallback_observed: Option<String>,
) -> SinkAlignment {
    let credit = branches.iter().find_map(|(alignment, reason, credits)| {
        units
            .iter()
            .find(|unit| credits(unit))
            .map(|unit| (*alignment, *reason, unit))
    });
    match credit {
        Some((alignment, reason, unit)) => SinkAlignment {
            changed_sink,
            observed_sink: Some(unit.reported.clone()),
            oracle_alignment: alignment.to_string(),
            alignment_reason: reason.to_string(),
            superseded_alignment_reason: None,
            credited: Some(CreditedAssertion {
                test_name: unit.related.name.clone(),
                test_file: unit.related.file.clone(),
                text: unit.reported.clone(),
                kind: unit.kind.clone(),
            }),
        },
        None if !units.is_empty() || fallback_observed.is_some() => SinkAlignment {
            changed_sink,
            observed_sink: fallback_observed,
            oracle_alignment: "orthogonal".to_string(),
            alignment_reason: "strong_oracle_observes_different_sink".to_string(),
            superseded_alignment_reason: None,
            credited: None,
        },
        None => SinkAlignment::unknown(changed_sink),
    }
}

fn row_sink_alignment_unresolved<'a>(row_units: &[&AlignmentUnit<'a>]) -> bool {
    use super::PythonHelperOrigin;
    row_units
        .iter()
        .any(|unit| unit.helper_origin == PythonHelperOrigin::FieldHelperRefused)
}

fn row_sink_alignment_affirms_other<'a>(
    owner: &PythonOwner,
    related: &RelatedTest,
    row_units: &[&AlignmentUnit<'a>],
    test_lookup: &TestLookup<'_>,
    field_construction_credit_ok: &impl Fn(&AlignmentUnit<'_>) -> bool,
    fstring_credit_ok: &impl Fn(&AlignmentUnit<'_>) -> bool,
) -> bool {
    if related.oracle_strength.rank() < OracleStrength::Strong.rank() {
        return false;
    }
    if related.oracle.as_ref().is_some_and(|oracle| {
        let names_owner = (!owner.name.is_empty()
            && owner.name != "<module>"
            && oracle_text_observes_token(oracle, &owner.name))
            || owner
                .qualified_name
                .split('.')
                .filter(|part| !part.is_empty() && *part != "<module>")
                .any(|part| oracle_text_observes_token(oracle, part));
        !names_owner
    }) {
        return true;
    }
    if strong_tests_import_only_rival_modules(owner, &[related], test_lookup) {
        return true;
    }
    row_units
        .iter()
        .any(|unit| !field_construction_credit_ok(unit) || !fstring_credit_ok(unit))
}

/// Refine only the source-line tie among inline exact assertions (#6910
/// item 5). The finding reports the first observer. Its row keeps the
/// family selector's later-line preference among observers. Reuse the
/// complete gates, including failure-message exclusion and alias identity.
fn exact_tie_winner<'a>(
    row: &RelatedTest,
    credit: &AlignmentUnit<'a>,
    units: &[&AlignmentUnit<'a>],
    branches: &[CreditBranch<'_, 'a>],
) -> Option<String> {
    let text = row.oracle.as_deref()?;
    if text == credit.reported
        || row.oracle_strength != OracleStrength::Strong
        || row.oracle_kind != OracleKind::ExactValue
        || !credit.inline_exact
    {
        return None;
    }
    let mut matching = units.iter().filter(|unit| unit.reported == text);
    let selected = matching.next()?;
    let observes = |unit: &AlignmentUnit<'a>| branches.iter().any(|(_, _, credits)| credits(unit));
    if !selected.inline_exact || matching.next().is_some() || observes(selected) {
        return None;
    }
    let aggregate = oracle_is_pure_len_aggregate(text, "");
    units
        .iter()
        .filter(|unit| {
            unit.inline_exact
                && unit.reported != text
                && oracle_is_pure_len_aggregate(&unit.reported, "") == aggregate
                && (std::ptr::eq(**unit, credit) || observes(unit))
        })
        .max_by(|left, right| {
            left.line
                .cmp(&right.line)
                .then_with(|| right.reported.cmp(&left.reported))
        })
        .map(|unit| unit.reported.clone())
}

fn evaluate_row_sink_alignment<'a>(
    owner: &PythonOwner,
    related: &'a RelatedTest,
    units_for_row: &[&AlignmentUnit<'a>],
    branches: &[CreditBranch<'_, 'a>],
    test_lookup: &TestLookup<'a>,
    field_construction_credit_ok: &impl Fn(&AlignmentUnit<'_>) -> bool,
    fstring_credit_ok: &impl Fn(&AlignmentUnit<'_>) -> bool,
) -> PythonRowSinkAlignment {
    if related.oracle_strength.rank() < OracleStrength::Strong.rank()
        && !matches!(related.oracle_kind, OracleKind::MockExpectation)
    {
        return not_applicable_row_sink_alignment();
    }
    if let Some((category, reason, unit)) =
        branches.iter().find_map(|(alignment, reason, credits)| {
            units_for_row
                .iter()
                .find(|candidate| credits(candidate))
                .map(|candidate| (*alignment, *reason, *candidate))
        })
    {
        return PythonRowSinkAlignment {
            state: PythonRowSinkAlignmentState::ConfirmedChangedSink,
            exact_tie_winner: exact_tie_winner(related, unit, units_for_row, branches),
            observed_sink: Some(unit.reported.clone()),
            category: Some(category),
            reason,
            credited: Some(CreditedAssertion {
                test_name: unit.related.name.clone(),
                test_file: unit.related.file.clone(),
                text: unit.reported.clone(),
                kind: unit.kind.clone(),
            }),
        };
    }
    let observed_sink = related.oracle.clone();
    if row_sink_alignment_unresolved(units_for_row) {
        return PythonRowSinkAlignment {
            state: PythonRowSinkAlignmentState::Unresolved,
            exact_tie_winner: None,
            observed_sink,
            category: None,
            reason: "sink_alignment_unresolved",
            credited: None,
        };
    }
    if units_for_row.is_empty() && related.oracle_strength.rank() >= OracleStrength::Strong.rank() {
        return PythonRowSinkAlignment {
            state: PythonRowSinkAlignmentState::AffirmativelyOtherSink,
            exact_tie_winner: None,
            observed_sink,
            category: Some("orthogonal"),
            reason: "strong_oracle_observes_different_sink",
            credited: None,
        };
    }
    if row_sink_alignment_affirms_other(
        owner,
        related,
        units_for_row,
        test_lookup,
        field_construction_credit_ok,
        fstring_credit_ok,
    ) {
        return PythonRowSinkAlignment {
            state: PythonRowSinkAlignmentState::AffirmativelyOtherSink,
            exact_tie_winner: None,
            observed_sink,
            category: Some("orthogonal"),
            reason: "strong_oracle_observes_different_sink",
            credited: None,
        };
    }
    if related.oracle_strength.rank() >= OracleStrength::Strong.rank()
        || matches!(related.oracle_kind, OracleKind::MockExpectation)
    {
        return PythonRowSinkAlignment {
            state: PythonRowSinkAlignmentState::Unresolved,
            exact_tie_winner: None,
            observed_sink,
            category: None,
            reason: "sink_alignment_unresolved",
            credited: None,
        };
    }
    not_applicable_row_sink_alignment()
}

fn row_sink_alignments_for_evaluated_related<'a>(
    owner: &PythonOwner,
    related: &'a [RelatedTest],
    units: &'a [AlignmentUnit<'a>],
    branches: &[CreditBranch<'_, 'a>],
    test_lookup: &TestLookup<'a>,
    field_construction_credit_ok: &impl Fn(&AlignmentUnit<'_>) -> bool,
    fstring_credit_ok: &impl Fn(&AlignmentUnit<'_>) -> bool,
) -> Vec<PythonRowSinkAlignment> {
    // Keep each assertion with the exact source row it came from, even
    // when two rows have equal names or locations. Units stay in order.
    let mut by_row = HashMap::new();
    for unit in units {
        by_row
            .entry(std::ptr::from_ref(unit.related))
            .or_insert_with(Vec::new)
            .push(unit);
    }
    related
        .iter()
        .map(|candidate| {
            evaluate_row_sink_alignment(
                owner,
                candidate,
                by_row
                    .get(&std::ptr::from_ref(candidate))
                    .map_or(&[], Vec::as_slice),
                branches,
                test_lookup,
                field_construction_credit_ok,
                fstring_credit_ok,
            )
        })
        .collect()
}

pub(super) fn classify_sink_alignment_prepared(
    owner: &PythonOwner,
    related: &[RelatedTest],
    prep: &AlignmentPrep<'_>,
    line_facts: ChangedLineFacts,
    site: AlignmentSite<'_>,
    change: SinkAlignmentChange<'_>,
) -> SinkAlignment {
    sink_alignment_and_rows(owner, related, prep, line_facts, site, change).0
}

/// The last value says whether an assertion was refused because it reads only
/// members of the result the changed line does not store (#17865).
#[allow(
    clippy::too_many_arguments,
    reason = "the per-change proof inputs are independent and some analysis routes lack a source pair"
)]
pub(super) fn sink_alignment_and_rows(
    owner: &PythonOwner,
    related: &[RelatedTest],
    prep: &AlignmentPrep<'_>,
    line_facts: ChangedLineFacts,
    site: AlignmentSite<'_>,
    change: SinkAlignmentChange<'_>,
) -> (SinkAlignment, Vec<PythonRowSinkAlignment>, bool) {
    let SinkAlignmentChange {
        line_text,
        old_line_text,
        membership_pins,
    } = change;
    let ChangedLineFacts {
        equality_blind,
        guard_entered,
        order_only,
        result_unread_effect,
        changed_local_unread,
        chosen_lists,
    } = line_facts;
    // Whether the changed line is genuinely a control-flow construct gates the
    // empty-token-delta fallback below: only a control-flow change may credit
    // `changed_sink_token` from bare line operands when the token delta is empty
    // (see the fallback comment). This is a PRECISE shape check (#1288) — not
    // `classify_probe_shape(..).1 == Control`, whose default arm also returns
    // `Control` for unrecognized lines such as plain local assignments
    // (`total = base - bonus`), which would wrongly keep the operand fallback and
    // re-introduce the false-`exposed`. Value/effect changes are observed via the
    // owner call, not an input operand.
    let AlignmentSite {
        literal_pair,
        result_selectors,
        other_member,
        none_pins,
        module_globals,
        feeds_return,
        unreturned_field_store,
        self_returned_fields,
        owner_source,
        fields_apart,
        owner_call,
        unread_store,
        unread_members,
    } = site;
    let changed_line_is_control_flow = is_control_flow_change_line(line_text);
    // `changed_sink` describes the changed line; deduped, joined for display.
    let change_tokens = significant_change_tokens(line_text);
    let mut change_display: Vec<String> = Vec::new();
    for token in &change_tokens {
        if !change_display.contains(token) {
            change_display.push(token.clone());
        }
    }
    let changed_sink = if change_display.is_empty() {
        None
    } else {
        Some(change_display.join(", "))
    };

    // The strongest strong-rank related oracle is the one the decision inspects.
    let strong_tests: Vec<&RelatedTest> = related
        .iter()
        .filter(|test| test.oracle_strength.rank() >= OracleStrength::Strong.rank())
        .collect();
    // A changed side effect (`print`, a file write, a call on a passed-in
    // collaborator, a `self` field) may be observed through its channel.
    let effect = ChangedEffect::of(line_text, old_line_text, owner, guard_entered);
    let mock_tests: Vec<&RelatedTest> = if effect
        .as_ref()
        .is_some_and(ChangedEffect::admits_mock_assertion)
    {
        related
            .iter()
            .filter(|test| matches!(test.oracle_kind, OracleKind::MockExpectation))
            .filter(|test| test.oracle_strength.rank() < OracleStrength::Strong.rank())
            .collect()
    } else {
        Vec::new()
    };
    if strong_tests.is_empty() && mock_tests.is_empty() {
        return (
            SinkAlignment::unknown(changed_sink),
            not_applicable_row_sink_alignments(related),
            false,
        );
    }
    let observed_sink = strong_tests
        .iter()
        .max_by_key(|test| test.oracle_strength.rank())
        .and_then(|test| test.oracle.clone());
    // RIPR-SPEC-0238 rule 6: an error-path change is observed only by an
    // `exact_error_variant` assertion that itself credits a branch; a strong
    // value assertion never runs the changed raise.
    let family = classify_probe_shape(line_text).0;
    let changed_predicate = matches!(family, ProbeFamily::Predicate);
    let error_path = matches!(family, ProbeFamily::ErrorPath);
    // RIPR-SPEC-0238 rule 4: every strong assertion of every strong related
    // test is read, and each credit branch must hold on one assertion. The
    // RIPR-SPEC-0224 family filter still applies: an assertion of another
    // behavior family (a `pytest.raises` for a changed `return`) never
    // credits, whichever branch its text would pass.
    let focus = PythonAssertionFocus::for_change(family, line_text, old_line_text);
    let test_lookup = &*prep.lookup;
    let mut units = alignment_units(
        &strong_tests,
        test_lookup,
        error_path,
        &focus,
        effect.as_ref(),
        membership_pins,
    );
    units.extend(alignment_units(
        &mock_tests,
        test_lookup,
        error_path,
        &focus,
        effect.as_ref(),
        membership_pins,
    ));
    // Each credited list assertion must call this owner in its own test row.
    // Apply the guard to the gate text, after per-assertion expansion.
    units
        .retain(|unit| super::oracles::unittest_list::observes_owner(&unit.text, unit.test, owner));
    // An exact None result only credits the edit when this particular call
    // completes with None on exactly one side. A print-only edit still
    // returns None, and an unrelated assertion cannot supply the witness.
    units.retain(|unit| {
        super::direct_none::admits(none_pins, &unit.related.file, unit.line, &unit.text)
    });
    if units.is_empty() {
        let row_alignments = row_sink_alignments_for_evaluated_related(
            owner,
            related,
            &units,
            &[],
            test_lookup,
            &|_| true,
            &|_| true,
        );
        if strong_tests.is_empty() {
            return (SinkAlignment::unknown(changed_sink), row_alignments, false);
        }
        return (
            finding_sink_alignment_from_units(&units, &[], changed_sink, observed_sink),
            row_alignments,
            false,
        );
    }

    // Owner-name tokens, split for identity-aware crediting. For a method /
    // classmethod owner the bare method name is collision-prone: a same-named
    // method on an unrelated class (`PaymentProcessor.validate` vs owner
    // `TokenValidator.validate`) shares the token `validate` yet is a different
    // entity, so it credits only on a bound receiver. The class token is not
    // identity alone either (RIPR-SPEC-0238 rule 9): `other.total() ==
    // Cart.LIMIT` names the class but runs `total` on another receiver.
    // Free-function names are their own identity.
    let is_method_owner = matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    );
    // A function nested in a method (#19075) runs only through the enclosing
    // method, so the test's identity is that method's: the same bound-receiver
    // rule decides it, and the class and method names are not identity tokens
    // of the nested function itself (a bare `render(` of a module function or
    // a mentioned `Box` is not the enclosing method).
    let nested_in_method: Option<(String, String)> = super::related_tests::nested_reach_root(owner)
        .and_then(|root| {
            root.class
                .map(|class| (class.to_string(), root.name.to_string()))
        });
    let owner_class_token: Option<String> = if is_method_owner {
        owner
            .qualified_name
            .rsplit_once('.')
            .map(|(class, _)| class)
            .filter(|class| !class.is_empty() && *class != "<module>")
            .map(str::to_string)
    } else {
        nested_in_method.as_ref().map(|(class, _)| class.clone())
    };
    let mut identity_tokens: Vec<String> = if is_method_owner || nested_in_method.is_some() {
        Vec::new()
    } else {
        owner
            .qualified_name
            .split('.')
            .filter(|token| !token.is_empty() && *token != "<module>")
            .map(str::to_string)
            .collect()
    };
    if !is_method_owner && !owner.name.is_empty() && owner.name != "<module>" {
        identity_tokens.push(owner.name.clone());
    }
    // The collision-prone bare method name of a method owner, gated on identity.
    let method_name_token: Option<String> =
        if is_method_owner && !owner.name.is_empty() && owner.name != "<module>" {
            Some(owner.name.clone())
        } else {
            nested_in_method.as_ref().map(|(_, method)| method.clone())
        };
    let owner_aliases_in = |test: &PythonTest| owner_import_aliases(owner, test);
    let alias_tokens = &prep.alias_tokens;
    let mut change_only = change_tokens.clone();
    identity_tokens.retain(|token| token.len() >= 2);
    let method_name_token = method_name_token.filter(|token| token.len() >= 2);
    change_only.retain(|token| token.len() >= 2);
    // A Python builtin name (`str`, `int`, `len`, `isinstance`, ...) on the
    // changed line is an annotation or a call of the language, not the
    // changed sink: an assertion that also spells `str` observes nothing the
    // edit changed (#19068, schema `self._flags_names: str = ...`).
    change_only.retain(|token| !is_python_builtin_name(token));
    // Delta tokens: the changed-sink-token credit must reflect what actually
    // CHANGED on the line, not every operand on it. A token that is unchanged
    // between the old and new line (e.g. `valid_tokens` in `token in valid_tokens`
    // -> `token.strip() in valid_tokens`, or `_balance` in a `max(0, ...)` wrap) is
    // not the behavior delta; an oracle observing only such an operand does not
    // discriminate the change. When the old line is unavailable (a pure addition),
    // every token is part of the delta.
    let mut fallback_input_tokens: Vec<String> = Vec::new();
    let mut global_target: Option<String> = None;
    // The tokens below are words the edit kept, not words it added.
    let mut kept_words_only = false;
    let delta_tokens: Vec<String> = match old_line_text {
        Some(old) => {
            let old_tokens: std::collections::BTreeSet<String> =
                significant_change_tokens(old).into_iter().collect();
            let delta: Vec<String> = change_only
                .iter()
                .filter(|token| !old_tokens.contains(*token))
                .cloned()
                .collect();
            // An empty token delta means the change is in non-tokenized syntax (an
            // operator like `<=` -> `<`, punctuation, ordering) that token extraction
            // does not capture. Falling back to the full changed-line tokens is only
            // sound for a CONTROL-FLOW change (#1278): for a predicate / error-path
            // operator change the discriminated outcome (a taken branch, a raised
            // exception) can be observed by an outcome oracle that matches a line
            // token — as in `python_cross_file_construct_call`'s `pytest.raises`. For
            // a VALUE/EFFECT change (a `return` or assignment operator edit), every
            // line token is an unchanged INPUT operand; the changed sink is the
            // produced value, which a discriminating test observes via the owner call
            // (the `direct`/`alias` paths), not via an input token. Crediting
            // `changed_sink_token` on an input operand there is the false-`exposed`
            // (e.g. `return count + 1` -> `count - 1` with `assert count == 5`), so
            // for non-control empty deltas we credit nothing rather than the operands.
            //
            // An owner parameter is an input operand even on a control-flow line:
            // the test's own local of that name (`doc = "v=1"`) or a field the
            // owner stores straight from it (`self.doc = doc`, read as `e.doc`)
            // matches the token without observing which branch ran (#17434), so
            // parameter names are left out of the fallback. They are kept apart
            // in `fallback_input_tokens` for the one reader that does observe
            // the branch outcome: an exception assertion whose body passes the
            // parameter sees whether the guarded raise fired (#18850's argument
            // gate then checks the message it expects).
            if delta.is_empty() {
                kept_words_only = true;
                // An edit inside the arguments of a `raise` that keeps its
                // class changes neither whether the raise fires nor which
                // class it raises, so no line token in an error assertion
                // observes it (#20640).
                if same_class_raise_argument_edit(old, line_text) {
                    Vec::new()
                } else if changed_line_is_control_flow {
                    // A conditional expression assigned to a function local
                    // (`code = 200 if ok else 503`) writes a name no test can
                    // read; the same word in an assertion (`response.code`) is
                    // another object's field, not this sink (#17644).
                    // A name the owner declares `global` is module state. It
                    // leaves the token group too, and is credited only where a
                    // test reads it through a module it imports
                    // (`global_target_read`).
                    let local_target = function_local_assignment_target(line_text, owner);
                    global_target = local_target
                        .filter(|name| module_globals.iter().any(|declared| declared == name))
                        .map(str::to_string);
                    // A variable the owner's body binds (a loop index, an
                    // earlier assignment) is as private as a parameter: the
                    // same word in the test's data reads nothing (#22963).
                    let is_local = |token: &str| {
                        owner
                            .term_facts
                            .body_binding_count(token)
                            .is_some_and(|count| count > 0)
                            && !module_globals.iter().any(|declared| declared == token)
                    };
                    let (inputs, others): (Vec<String>, Vec<String>) = change_only
                        .iter()
                        .filter(|token| local_target != Some(token.as_str()))
                        .cloned()
                        .partition(|token| {
                            is_local(token)
                                || owner
                                    .parameters
                                    .iter()
                                    .any(|parameter| parameter.name == *token)
                        });
                    fallback_input_tokens = inputs;
                    others
                } else {
                    Vec::new()
                }
            } else {
                delta
            }
        }
        None => change_only.clone(),
    };

    let observes = |unit: &AlignmentUnit<'_>, group: &[String]| -> bool {
        group
            .iter()
            .any(|token| oracle_text_observes_token(&unit.text, token))
    };
    // A function-scope stand-in (`fee = Mock(...)`, `fee = lambda ...`,
    // `def fee`) is not the imported owner. Token presence of that name in
    // the assertion is not observation of the production return (#8247).
    let observes_imported_owner = |unit: &AlignmentUnit<'_>, group: &[String]| -> bool {
        group.iter().any(|token| {
            owner_name_reference::names_in_code(&unit.text, token)
                && !unit
                    .test
                    .is_some_and(|test| function_scope_stand_in(test, token, owner))
        })
    };
    // For a free-function owner, an exception assertion's bare-name and
    // changed-token credit reads only the code its `with` body (or rule 13
    // callable) runs: the error it pins is raised there, so a name spelled
    // only in the item's `match=`, before the `with`, in the rule 14
    // comparison after it, or inside a body string does not observe the
    // changed raise (#14267). Method owners, non-exception assertions, and
    // units whose gate text carries no separable body keep the whole-text
    // probe; the module-call branch already reads the body on its own.
    let exception_body_scoped = |unit: &AlignmentUnit<'_>| -> bool {
        !is_method_owner
            && matches!(unit.kind, OracleKind::ExactErrorVariant)
            && unit
                .text
                .strip_prefix(&unit.reported)
                .is_some_and(|rest| rest.starts_with('\n'))
    };
    let observes_body_scoped = |unit: &AlignmentUnit<'_>, group: &[String]| -> bool {
        if exception_body_scoped(unit) {
            group.iter().any(|token| {
                exception_body_observes_token(
                    &unit.text,
                    &unit.reported,
                    unit.exception_body_end,
                    token,
                )
            })
        } else {
            observes(unit, group)
        }
    };
    // A module global the owner rebinds is read only as an attribute of a
    // module the test imports (`app.status.code` after `import app.status`).
    // A bare `code` from `from app.status import code` is a copy taken at
    // import, and `response.code` or a test local named `status` is another
    // object, so neither observes it (#17644). The spellings come from the
    // test's own import provenance, which refuses a rebound alias.
    let global_target_read = |unit: &AlignmentUnit<'_>| -> bool {
        let (Some(name), Some(test)) = (global_target.as_deref(), unit.test) else {
            return false;
        };
        super::related_tests::module_callees_named(test, owner, name, false)
            .iter()
            .filter(|spelling| spelling.contains('.'))
            .any(|spelling| observes_body_scoped(unit, std::slice::from_ref(spelling)))
    };
    // A word the assertion happens to share with a message or a docstring of
    // the changed line reads nothing the edit changed. An error assertion on a
    // changed condition reads which branch ran, in the words of the raise.
    let guards_a_raise =
        changed_line_is_control_flow && !line_text.trim_start().starts_with("raise");
    // A field the changed `return` only reads is an input of the method: the
    // test that reads it on the same object learns nothing of the result.
    let returned_inputs = returned_inputs::returned_inputs(line_text);
    let delta_read_alike = |unit: &AlignmentUnit<'_>| -> bool {
        observes_body_scoped(unit, &delta_tokens)
            && (guards_a_raise && unit.kind == OracleKind::ExactErrorVariant || {
                let mut words = like_words::read_alike(line_text, &delta_tokens, &unit.text);
                words.retain(|word| {
                    !returned_inputs.contains(word)
                        || !unit.test.is_some_and(|test| {
                            returned_inputs::reads_only_the_input(&unit.text, word, test, owner)
                        })
                });
                observes_body_scoped(unit, &words)
            })
    };
    let observes_imported_owner_body_scoped =
        |unit: &AlignmentUnit<'_>, group: &[String]| -> bool {
            if exception_body_scoped(unit) {
                group.iter().any(|token| {
                    exception_body_observes_token(
                        &unit.text,
                        &unit.reported,
                        unit.exception_body_end,
                        token,
                    ) && !unit
                        .test
                        .is_some_and(|test| function_scope_stand_in(test, token, owner))
                })
            } else {
                observes_imported_owner(unit, group)
            }
        };
    // Receiver identity for a method owner: the test holding the assertion must
    // call the owner's method on a receiver statically bound to the owner class
    // (inline construct, local binding, or a classmethod/direct call on the
    // class). A bare method-name match — even with the owner class imported and
    // mentioned — is not identity-bearing, because the asserted `.method(` may
    // run on an unrelated receiver while the class is referenced (or merely
    // named) elsewhere. This is the false-`exposed` guard at the relation layer.
    let binds_method_receiver = per_related_test(|unit: &AlignmentUnit<'_>| {
        strong_test_calls_owner_method_on_bound_receiver(
            owner,
            owner_class_token.as_ref(),
            method_name_token.as_ref(),
            &[unit.related],
            test_lookup,
        )
    });
    // The assertion compares a local the test bound once to the method's
    // result on a bound receiver (`response = View().m(r)`, then
    // `response["K"] == expected`), as the inline call would (#17650). It
    // reads the whole local or a key or attribute the change writes, the
    // local is not changed in place, and the assertion runs whenever the
    // bind does (#17865).
    let method_result_local_observed = |unit: &AlignmentUnit<'_>| match (
        unit.test,
        owner_class_token.as_ref(),
        method_name_token.as_ref(),
    ) {
        (Some(test), Some(class), Some(method)) => {
            let locals = owner_method_result_locals(test, owner, class, method);
            // Both sides holding the owner's output (`first == second`, or
            // `out == v.m(..)`) change together, so the comparison cannot
            // notice a changed result (#18849).
            // Count every operand read, so `out["a"] == out["b"]` is two.
            let owner_operands: usize = locals
                .iter()
                .map(|local| oracle_operand_name_count(&unit.text, local))
                .sum();
            matches!(unit.kind, OracleKind::ExactValue)
                && owner_operands == 1
                && !blank_quoted_strings(&unit.text).contains(&format!(".{method}("))
                && locals.iter().any(|local| {
                    oracle_operand_names(&unit.text, local)
                        && oracle_reads_result_local(&unit.text, local, result_selectors)
                        && assertion_runs_after_bind(test, local, unit.line)
                })
        }
        _ => false,
    };
    // The relation above reads the whole test body; the assertion itself must
    // not call the method only on some other receiver (#8247).
    let asserts_foreign_receiver = |unit: &AlignmentUnit<'_>| match (
        unit.test,
        owner_class_token.as_ref(),
        method_name_token.as_ref(),
    ) {
        (Some(test), Some(class), Some(method)) => {
            assertion_calls_method_only_on_foreign_receiver(test, owner, class, method, &unit.text)
        }
        _ => false,
    };
    // Free-function module identity: a non-method owner's bare function-name token
    // credits `direct` only when the test holding the assertion imports it from
    // the owner's module. A same-named free function imported from a different
    // module (`from src.checker import validate` for owner `src.handler.validate`)
    // is not identity-bearing — the false-`exposed` guard for free functions.
    let free_fn_module_identity = per_related_test(|unit: &AlignmentUnit<'_>| {
        !is_method_owner
            && strong_test_imports_owner_from_module(&[unit.related], test_lookup, owner)
    });
    // Method-owner identity is class and method name; a test whose imports
    // name a same-named module of another project uses that project's class.
    let method_owner_identity = per_related_test(|unit: &AlignmentUnit<'_>| {
        is_method_owner
            && !strong_tests_import_only_rival_modules(owner, &[unit.related], test_lookup)
    });
    // A word that a condition kept (`mode` in `self.mode == 0`) says nothing
    // about a method when the test has no tie to its class: `mode` is then a
    // word of the test's own data (#22966). A function needs its import for the
    // same reason. An error assertion sees whether the guarded raise ran.
    let kept_word_may_be_owners = per_related_test(|unit: &AlignmentUnit<'_>| {
        !is_method_owner
            || binds_method_receiver(unit)
            || unit
                .test
                .zip(owner_class_token.as_ref())
                .is_none_or(|(test, class)| {
                    !owner_class_locals(test, owner, class).is_empty()
                        || test.imports.iter().any(|import| {
                            import_source_module_matches_owner(import, owner, &test.file)
                        })
                })
    });
    // A coroutine owner's result is what `await` hands back.
    let owner_is_coroutine = owner.decorators.iter().any(|name| name == "async_def");
    // Owner output observed through a module-identified call (#4567): the
    // assertion calls the owner through its module (`utils.sign(0) == 0`,
    // `pkg.utils.sign(0)`, an imported name), or asserts a local the same test
    // bound once to such a call (`result = utils.sign(0)`, `assert result == 0`).
    // The call or local must be an asserted operand: nested in another call
    // (`always_true(utils.sign(0))`) it is not the value the oracle compares.
    // The owner-result locals of one test are the same for each of its
    // assertions; a test whose assertions all miss would read them once per
    // assertion (#21626: 100 indirect assertions took 46 s).
    let result_locals_memo: std::cell::RefCell<
        std::collections::HashMap<usize, std::rc::Rc<Vec<String>>>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
    let result_locals = |test: &PythonTest, callees: &[String]| {
        let key = std::ptr::from_ref(test) as usize;
        if let Some(found) = result_locals_memo.borrow().get(&key) {
            return std::rc::Rc::clone(found);
        }
        let found = std::rc::Rc::new(owner_result_locals(test, callees, owner_is_coroutine));
        result_locals_memo
            .borrow_mut()
            .insert(key, std::rc::Rc::clone(&found));
        found
    };
    let module_call_observed = |unit: &AlignmentUnit<'_>| {
        !is_method_owner
            && unit.test.is_some_and(|test| {
                if let Some(observes) =
                    super::oracles::unittest_list::calls_owner(&unit.text, Some(test), owner)
                {
                    return observes;
                }
                let callees = owner_module_callees(test, owner);
                // An exception assertion compares no operand: the owner call
                // it observes is the one its `with` body (or rule 13
                // callable) makes (RIPR-SPEC-0238 rule 4).
                let raised_in_body = |callee: &String| {
                    matches!(unit.kind, OracleKind::ExactErrorVariant)
                        && exception_body_calls(
                            &unit.text,
                            &unit.reported,
                            unit.exception_body_end,
                            callee,
                        )
                };
                callees.iter().any(|callee| {
                    oracle_operand_calls(&unit.text, callee) || raised_in_body(callee)
                }) || result_locals(test, &callees)
                    .iter()
                    .any(|local| oracle_operand_names(&unit.text, local))
            })
    };
    // Dunder owner invoked through a builtin protocol entry (`reversed(Range(0))`
    // for `Range.__reversed__`): the entry call must take a receiver bound to the
    // owner class and be an asserted operand, directly or under materializers.
    let protocol_entry_observed = |unit: &AlignmentUnit<'_>| {
        is_method_owner
            && unit
                .test
                .is_some_and(|test| oracle_operand_protocol_entry(&unit.text, test, owner))
    };
    // Receiver/value identity for an attribute-assignment changed sink. The bare
    // attribute token (`status`) is collision-prone: a same-named field on an
    // unrelated receiver (`session.status` changed, oracle `conn.status == ...`)
    // would otherwise credit `changed_sink_token` on token coincidence. For an
    // attribute write `recv.attr = value`, credit only when the assertion
    // observes the receiver-qualified `recv.attr`, OR observes the assigned VALUE
    // together with the attribute name (co-observation defeats a common-literal
    // value coinciding in an unrelated oracle, while keeping legitimate
    // `obj.attr == value` field assertions). Non-attribute changed lines (returns,
    // method calls, comparisons) are not gated and keep prior behavior.
    let attribute_assignment = parse_attribute_assignment(line_text);
    // For a method owner, the value+attr co-observation path additionally
    // requires the asserted attribute receiver to be bound to the owner:
    // the same instance the owner method ran on (a local bound to an owner
    // construction and called with the method, or a setup/fixture receiver
    // bound likewise). A same value on a foreign receiver (`conn.status`
    // for changed `self.status` on `Session`) is token coincidence, not
    // observation of the changed sink. Non-method owners keep prior
    // behavior, as their receiver binding is not modeled here.
    let attribute_receiver_bound = |unit: &AlignmentUnit<'_>, attr: &str| -> bool {
        if !is_method_owner {
            return true;
        }
        let (Some(test), Some(class), Some(method)) = (
            unit.test,
            owner_class_token.as_ref(),
            method_name_token.as_ref(),
        ) else {
            return false;
        };
        let receivers = asserted_attribute_receivers(&unit.text, attr);
        if receivers.is_empty() {
            return false;
        }
        let bound = owner_method_bound_locals(test, owner, class, method);
        let setup = setup_bound_receivers(test, owner, class, method);
        receivers
            .iter()
            .any(|receiver| bound.contains(receiver) || setup.contains(receiver))
    };
    let change_only_credit_ok = |unit: &AlignmentUnit<'_>| match attribute_assignment {
        None => true,
        Some((receiver, attr, rhs)) => {
            let qualified = [format!("{receiver}.{attr}")];
            let mut value_tokens = significant_change_tokens(rhs);
            value_tokens.retain(|token| token.len() >= 2);
            let attr_token = [attr.to_string()];
            observes(unit, &qualified)
                || (!value_tokens.is_empty()
                    && observes(unit, &value_tokens)
                    && observes(unit, &attr_token)
                    && attribute_receiver_bound(unit, attr))
        }
    };
    // Changed-element identity for a dict-literal field-construction change (#1290).
    // A dict-literal change is localized to specific key(s) (`{"port": 8080}` ->
    // `9090` changes only `port`), but an assertion that merely calls the owner
    // and observes a SIBLING key (`build_config()["host"]`) or an aggregate
    // (`len(...)`) does not discriminate the change. Credit only when the
    // assertion observes the CHANGED element: its changed value unless the
    // oracle solely subscripts an unchanged sibling, a subscript of
    // the changed key, or a whole-collection comparison. Non-dict changes (and)
    // changes whose changed keys cannot be localized from the paired old line) are
    // not gated and keep prior behavior (pass-through `true`).
    let (gate_old, gate_new) = match literal_pair {
        Some((new, old)) => (Some(old.as_str()), new.as_str()),
        None => (old_line_text, line_text),
    };
    let dict_change = dict_changed_keys_and_values(gate_old, gate_new);
    let list_change = if dict_change.is_none() {
        list_changed_indices_and_values(gate_old, gate_new)
    } else {
        None
    };
    let tuple_change = tuple_return::TupleChange::of(gate_old, gate_new, owner);
    let list_equality_discriminates = units
        .iter()
        .any(|unit| super::oracles::unittest_list::literal_text(&unit.text))
        && super::oracles::unittest_list::literal_change_discriminated(old_line_text, line_text);
    let field_construction_credit_ok = |unit: &AlignmentUnit<'_>| {
        if super::oracles::unittest_list::literal_text(&unit.text) {
            list_equality_discriminates
        } else if let Some((changed_keys, changed_values)) = &dict_change {
            oracle_observes_changed_dict_element(&unit.text, changed_keys, changed_values)
                // The compared dict holds the test's own value there, or only the
                // keys (#21905, #21906).
                && !key_overridden::changed_key_overridden(
                    &unit.text,
                    unit.line,
                    unit.test,
                    (gate_old, gate_new),
                    &owner.name,
                )
        } else if let Some((changed_indices, changed_values, len)) = &list_change {
            // A literal slice or negative index on the owner's own result names
            // the elements it reads, so the assertion observes the change
            // exactly when a changed element is among them (#20312).
            let selected = len
                .and_then(|len| list_subscript::selected_list_elements(&unit.text, len))
                .filter(|(base, _)| {
                    unit.test
                        .is_some_and(|test| list_subscript::is_owner_result(base, test, owner))
                });
            match selected {
                Some((_, selected)) => changed_indices.iter().any(|index| selected.contains(index)),
                None => oracle_observes_changed_list_element(
                    &unit.text,
                    changed_indices,
                    changed_values,
                ),
            }
        } else if let Some(change) = &tuple_change {
            // A returned tuple is read by position or by length too, and only
            // an assertion the reader places loses credit (#20312).
            !unit
                .test
                .is_some_and(|test| change.unseen_by(&unit.text, test, owner))
        } else {
            true
        }
    };
    // F-string aggregate gate (#1290 1b): a length-invariant f-string change (only
    // literal text changed, interpolations unchanged) observed through a pure
    // `len(...)` aggregate is not discriminated — the output length is identical,
    // so `len` cannot notice the change. Under rule 11 the gate reads the one
    // assertion that credits: a string-equality assertion (`== "..."`) or a
    // format-spec change (which alters an interpolation, so it is not
    // length-invariant) keeps the credit. Pass-through for any non-f-string change.
    let length_invariant_literals = match old_line_text {
        Some(old) if fstring_change_is_length_invariant(old, line_text) => Some(
            fstring_template(line_text)
                .map(|(literals, _)| literals)
                .unwrap_or_default(),
        ),
        _ => None,
    };
    let fstring_credit_ok = |unit: &AlignmentUnit<'_>| {
        length_invariant_literals
            .as_deref()
            .is_none_or(|literals| !oracle_is_pure_len_aggregate(&unit.text, literals))
    };
    // The literal-element and f-string gates (#1290) apply to EVERY credit branch —
    // like the #1249 every-branch lesson — so a sibling-key / aggregate-only oracle
    // cannot sneak `exposed` through the direct/alias/changed_sink_token path of a
    // localized literal change. Both are pass-through `true` for unrelated changes.
    let owner_reference_tokens: Vec<String> = identity_tokens
        .iter()
        .chain(method_name_token.iter())
        .chain(alias_tokens.iter())
        .cloned()
        .collect();
    // Helper substitution supplies a comparison, not proof that a coroutine
    // or generator body ran. Cover every credit branch, including method-name
    // credit for writes outside ChangedEffect's modeled channels.
    let helper_owner_supported = |unit: &AlignmentUnit<'_>| {
        unit.helper_origin != super::PythonHelperOrigin::FieldHelperRefused
            && (!unit.helper_origin.is_helper()
                || (!owner.decorators.iter().any(|name| name == "async_def")
                    && !owner.term_facts.may_yield()))
    };
    let edit_shape = EditShape {
        order_only,
        chosen_lists,
        ..EditShape::of(old_line_text, line_text)
    };
    // The module-call branch names the owner by the spellings its test imports
    // (`f`, `m.f`), which the identity tokens do not carry.
    let coarse_owner_names = |unit: &AlignmentUnit<'_>| {
        let mut names = owner_reference_tokens.clone();
        if let Some(test) = unit.test {
            names.extend(owner_module_callees(test, owner));
        }
        names
    };
    // An assertion whose every read of the owner's result goes to a member
    // the changed line does not store passes on both versions, whichever
    // branch below its text would satisfy (#17865 part B).
    let reads_only_other_members = |unit: &AlignmentUnit<'_>| {
        let (Some(store), Some(test)) = (other_member, unit.test) else {
            return false;
        };
        let callees = coarse_owner_names(unit);
        let locals = match (owner_class_token.as_ref(), method_name_token.as_ref()) {
            (Some(class), Some(method)) => owner_method_result_locals(test, owner, class, method),
            _ => owner_result_locals(test, &callees, owner_is_coroutine),
        };
        store.unread_by(&unit.text, test, &callees, &locals)
    };
    // Every gate but the changed-element one (#1290), which a whole response
    // body read replaces with its own stricter pin of each changed key
    // (#14149).
    let gates_except_changed_element_ok = |unit: &AlignmentUnit<'_>| {
        !unit.effect_only
            && !reads_only_other_members(unit)
            && helper_owner_supported(unit)
            && fstring_credit_ok(unit)
            && !fields_apart.is_some_and(|apart| {
                unit.test.is_some_and(|test| {
                    apart.is_all_read_by(&unit.text, &test.body_text)
                        && apart.holds_for(test, owner)
                })
            })
            && !expected_computed_through_owner(&unit.text, &owner_reference_tokens)
            && !owner_call_only_wrapped_in(&unit.text, &owner_reference_tokens, unit.test)
            && !owner_call_only_in_coarse_projection(
                &unit.text,
                &coarse_owner_names(unit),
                edit_shape,
            )
            && !assertion_calls_stand_in(unit, owner)
            && !(!unread_members.is_empty()
                && unit.test.is_some_and(|test| {
                    super::built_object_member::reads_only_members(
                        &unit.text,
                        test,
                        &coarse_owner_names(unit),
                        unread_members,
                    )
                }))
            && !(equality_blind
                && equality_blind::compares_whole_objects(
                    &unit.text,
                    &coarse_owner_names(unit),
                    line_text,
                ))
    };
    let gates_ok = |unit: &AlignmentUnit<'_>| {
        field_construction_credit_ok(unit) && gates_except_changed_element_ok(unit)
    };
    // A mock assertion credits only through the effect branch, where it pins
    // the arguments of the very call the changed line makes.
    // A field write by an owner that returns only the implicit `None` is not
    // observable through the call's result: an assertion that merely names the
    // owner call (`check(rec.last, rec.note("error"))`) compares `None` and the
    // field it read, in whatever order. Only the effect branch, which reads the
    // field after the completed call, may credit (#10178). Dunder owners keep
    // their protocol reading (`__enter__` hands back its own result).
    let result_cannot_observe_write = matches!(
        effect,
        Some(ChangedEffect::SelfField { .. } | ChangedEffect::ModuleField { .. })
    ) && owner.term_facts.returns_no_value()
        && !(owner.name.starts_with("__") && owner.name.ends_with("__"));
    // A changed print, stream write, file write or collaborator call whose
    // channel the owner never reads back cannot change the call's result at
    // all, whatever the owner returns (#17962, `result_cannot_read_effect`).
    // The gate holds only for a test with no other way to read the channel:
    // one that may read it keeps the result credit it had, rather than a
    // repair card asking for a check it may already make.
    // A strong related test that reaches the owner only through a caller
    // may see the effect through that caller (a caller that captures the
    // owner's output and returns it), so the gate needs direct calls only.
    let every_strong_test_calls_owner = result_unread_effect
        && units.iter().all(|unit| {
            unit.test.is_some_and(|test| {
                !super::effect_alignment::owner_calls_by_class(test, owner).is_empty()
            })
        });
    let unread_by_test = |unit: &AlignmentUnit<'_>| {
        unread_store
            || every_strong_test_calls_owner
                && effect
                    .as_ref()
                    .zip(unit.test)
                    .is_some_and(|(effect, test)| {
                        !super::effect_alignment::test_may_read_effect(effect, test, owner)
                    })
    };
    // Code outside the test may put a stand-in where the owner was: what the
    // test then reads says nothing about the owner (#22176, #22236).
    let replaced_in_setup = per_related_test(|unit: &AlignmentUnit<'_>| {
        unit.test
            .is_some_and(|test| super::bound_receiver_guard::setup_replaces_owner(test, owner))
    });
    // The branches that read the call's result (name, method, alias, protocol
    // entry, module call). The changed-token branch reads the written field
    // itself and keeps `gates_ok` alone.
    let result_gates_ok = |unit: &AlignmentUnit<'_>| {
        !result_cannot_observe_write
            && !changed_local_unread
            && !unread_by_test(unit)
            && !replaced_in_setup(unit)
            && gates_ok(unit)
    };
    // What each related test can read of the changed effect, with its owner
    // identity, is a per-test fact: built once, then checked per assertion.
    let effect_reads = per_related_test(|unit: &AlignmentUnit<'_>| {
        Rc::new(effect.as_ref().zip(unit.test).and_then(|(effect, test)| {
            (method_owner_identity(unit)
                || free_fn_module_identity(unit)
                || calls_owner_through_module(test, owner))
            .then(|| {
                let reads = EffectReads::of(effect, test, owner, guard_entered);
                match owner_call {
                    Some(call) => reads.with_mock_checks(
                        effect,
                        test,
                        owner,
                        call,
                        (line_text, old_line_text),
                    ),
                    None => reads,
                }
            })
        }))
    });
    let effect_observed = |unit: &AlignmentUnit<'_>| {
        helper_owner_supported(unit)
            && effect_reads(unit).as_ref().as_ref().is_some_and(|reads| {
                reads.observed_by(
                    &unit.text,
                    unit.line,
                    unit.source_range,
                    &unit.observed_operands,
                    unit.helper_origin.is_helper(),
                )
            })
            && field_construction_credit_ok(unit)
            && fstring_credit_ok(unit)
            && !assertion_calls_stand_in(unit, owner)
            // A stand-in can store the field too (#22236).
            && !unit.test.is_some_and(|test| {
                super::bound_receiver_guard::setup_replaces_storing_owner(test, owner)
            })
    };
    // A route handler returning a changed dict literal is observed by an
    // identified client's response (#13869, #10237 gap 5): the JSON body of
    // `response = client.get("/path")` is the returned dict. The response
    // names come from the test body alone and only for the owner's own
    // application; the changed-key gate in `gates_ok` still decides which
    // response field observes the edit.
    // `detail` is the error-envelope key of FastAPI's `HTTPException` and
    // request-validation (422) bodies, so a keyed `detail` read may observe
    // an error response that never reached the changed return.
    // The response operand itself must read a changed key: the shared
    // changed-key gate also accepts a whole-collection comparison or a
    // changed-key subscript on the expected side, which an unchanged sibling
    // field (`response.json()["meta"] == {...}`) would pass. A key whose old
    // and new values serialize to the same JSON is not changed in the body.
    let json_equivalent = json_equivalent_keys(gate_old, gate_new);
    let changed_response_keys: Vec<String> = dict_change
        .as_ref()
        .map(|(keys, _)| {
            keys.iter()
                .map(|key| key.trim_matches(|c| c == '"' || c == '\'').to_string())
                .filter(|key| !json_equivalent.contains(key))
                .collect()
        })
        .unwrap_or_default();
    // An old line is required (repo mode has none, so it never earns this).
    let returns_changed_dict = owner.route_returns_body
        && gate_old.is_some()
        && line_text.trim_start().starts_with("return ")
        && !changed_response_keys.is_empty()
        && dict_change.as_ref().is_some_and(|(keys, _)| {
            !keys
                .iter()
                .any(|key| key.trim_matches(|c| c == '"' || c == '\'') == "detail")
        });
    let route_response_observed = |unit: &AlignmentUnit<'_>| {
        returns_changed_dict
            && unit.kind == OracleKind::ExactValue
            && unit.test.is_some_and(|test| {
                // A response name bound once to the route call, or the route
                // call itself read inline (#14149).
                let names = super::related_tests::identified_route_response_names(test, owner);
                let is_response = |prefix: &str| {
                    let prefix = prefix.trim();
                    names.iter().any(|name| name == prefix)
                        || super::related_tests::identified_inline_route_call(test, owner, prefix)
                };
                match reads_response_json(
                    &unit.text,
                    &is_response,
                    &changed_response_keys,
                    gate_old,
                ) {
                    Some(ResponseRead::ChangedKey) => gates_ok(unit),
                    // The whole-body read pins every changed key at its old
                    // value itself, so the textual changed-element gate,
                    // which reads `client.get("/path")` as a sibling-key
                    // `.get`, is not consulted.
                    Some(ResponseRead::WholeBody) => gates_except_changed_element_ok(unit),
                    None => false,
                }
            })
    };
    // A method owner's result read through a bound receiver or a result
    // local (#17883): the assertion need not spell the method or a changed
    // token. Receiver identity is the test's own binding of the owner class.
    let method_result_reads = per_related_test(|unit: &AlignmentUnit<'_>| {
        Rc::new(
            match (
                unit.test,
                owner_class_token.as_ref(),
                method_name_token.as_ref(),
            ) {
                (Some(test), Some(class), Some(method)) => {
                    super::owner_method_result::MethodResultReads::of(test, owner, class, method)
                }
                _ => None,
            },
        )
    });
    // The branch credits only a changed predicate whose arms decide the
    // returned value (#18849): a changed write (`self.total += ..`, output, a
    // call on a parameter) or a dead local need not reach the result, and a
    // changed value expression has no input check here, so `self.v + 1` to
    // `self.v * 2` at `v == 1` would read alike. The boundary and arm
    // activation layers keep the input check for a predicate.
    let method_result_observed = |unit: &AlignmentUnit<'_>| {
        is_method_owner
            && effect.is_none()
            && feeds_return
            && changed_predicate
            && unit.kind == OracleKind::ExactValue
            && !unit.helper_origin.is_helper()
            && method_owner_identity(unit)
            && result_gates_ok(unit)
            && method_result_reads(unit)
                .as_ref()
                .as_ref()
                .is_some_and(|reads| reads.observed_by(&unit.text))
    };
    let branches: [CreditBranch<'_, '_>; 9] = [
        ("direct", "strong_oracle_observes_owner_name", &|unit| {
            observes_imported_owner_body_scoped(unit, &identity_tokens)
                && (method_owner_identity(unit) || free_fn_module_identity(unit))
                && result_gates_ok(unit)
        }),
        (
            "direct",
            "strong_oracle_observes_owner_method_on_bound_receiver",
            &|unit| {
                (method_name_token.as_ref().is_some_and(|token| {
                    owner_name_reference::references_method_in_code(&unit.text, token)
                }) || method_result_local_observed(unit))
                    && binds_method_receiver(unit)
                    // The call must run the owner: a test that replaces the
                    // method on the receiver never does, and a changed field
                    // store the result does not carry is not observed by it
                    // (#19409, RIPR-SPEC-0238).
                    && !unreturned_field_store
                    // A returned receiver tells the store apart only through
                    // a read of the stored field (#19495 item 2).
                    && (self_returned_fields.is_empty()
                        || super::bound_receiver_guard::assertion_reads_field(
                            &unit.text,
                            self_returned_fields,
                        ))
                    && !unit.test.is_some_and(|test| {
                        method_name_token.as_ref().is_some_and(|method| {
                            super::bound_receiver_guard::test_replaces_method(test, method)
                        })
                    })
                    && !asserts_foreign_receiver(unit)
                    && result_gates_ok(unit)
            },
        ),
        ("alias", "strong_oracle_observes_import_alias", &|unit| {
            // An alias binds only in the test that imports it: another test's
            // `from m import owner as quote` does not make this test's `quote`
            // the owner (#8247). Without source facts the pooled set stands.
            let own_aliases = unit.test.map(owner_aliases_in);
            observes_imported_owner_body_scoped(
                unit,
                own_aliases.as_deref().unwrap_or(alias_tokens),
            ) && result_gates_ok(unit)
        }),
        (
            "direct",
            "strong_oracle_observes_owner_protocol_entry",
            &|unit| {
                protocol_entry_observed(unit)
                    && method_owner_identity(unit)
                    && result_gates_ok(unit)
            },
        ),
        (
            "direct",
            "strong_oracle_observes_owner_call_through_module",
            &|unit| module_call_observed(unit) && result_gates_ok(unit),
        ),
        (
            "direct",
            "strong_oracle_observes_route_response",
            &route_response_observed,
        ),
        (
            "direct",
            "strong_oracle_observes_owner_method_result",
            &method_result_observed,
        ),
        // Gate the changed-sink-token path with the same free-function module
        // identity as the direct/alias paths: a same-named free function from a
        // different module must not credit `exposed` via this sibling branch
        // either (the #1249 every-branch lesson). Method owners are unaffected.
        (
            "changed_sink_token",
            "strong_oracle_observes_changed_sink_token",
            &|unit| {
                (delta_read_alike(unit)
                    || (matches!(unit.kind, OracleKind::ExactErrorVariant)
                        && observes_body_scoped(unit, &fallback_input_tokens))
                    || global_target_read(unit))
                    && (!kept_words_only
                        || matches!(unit.kind, OracleKind::ExactErrorVariant)
                        || kept_word_may_be_owners(unit))
                    && change_only_credit_ok(unit)
                    // A stand-in can return the changed text too (#22176).
                    && !replaced_in_setup(unit)
                    // The same-named method of another class made the value (#23094).
                    && !(is_method_owner
                        && !unit.helper_origin.is_helper()
                        && unit.test.zip(owner_source).is_some_and(|(test, source)| {
                            stranger_method::reads_only_a_stranger(test, owner, source, &unit.text)
                        }))
                    // A changed token in an assertion reads the channel only
                    // through the effect branch below (#17962).
                    && !unread_by_test(unit)
                    && gates_ok(unit)
                    && (method_owner_identity(unit) || free_fn_module_identity(unit))
            },
        ),
        (
            "direct",
            "strong_oracle_observes_changed_effect_channel",
            &effect_observed,
        ),
    ];
    // Branches keep their order; within a branch the first crediting assertion
    // in related-test order, then source order, is reported.
    let row_alignments = row_sink_alignments_for_evaluated_related(
        owner,
        related,
        &units,
        &branches,
        test_lookup,
        &field_construction_credit_ok,
        &fstring_credit_ok,
    );
    (
        finding_sink_alignment_from_units(&units, &branches, changed_sink, observed_sink),
        row_alignments,
        units.iter().any(reads_only_other_members),
    )
}
/// Receivers of `.attr` reads in an assertion text: the trailing
/// identifier chain before each `.{attr}` (`conn.status` -> `conn`,
/// `self.session.status` -> `self.session`), plus the first argument of a
/// `getattr(recv, "attr")` read. An inline construction (`Session().status`)
/// yields the callee with a `()` marker, which matches no bound local: a
/// fresh instance is not the instance the owner method ran on.
fn asserted_attribute_receivers(text: &str, attr: &str) -> Vec<String> {
    let mut receivers = Vec::new();
    let needle = format!(".{attr}");
    for (dot, _) in text.match_indices(&needle) {
        let after = &text[dot + needle.len()..];
        if after.starts_with(|ch: char| ch == '_' || crate::analysis::is_name_letter(ch)) {
            continue;
        }
        let before = text[..dot].trim_end();
        let receiver = if before.ends_with(')') {
            // Keep only the callee head before the argument list.
            let head = before[..before.rfind('(').unwrap_or(before.len())].trim_end();
            let start = head
                .char_indices()
                .rev()
                .find(|(_, ch)| !(*ch == '_' || crate::analysis::is_name_letter(ch) || *ch == '.'))
                .map_or(0, |(idx, ch)| idx + ch.len_utf8());
            format!("{}()", &head[start..])
        } else {
            let start = before
                .char_indices()
                .rev()
                .find(|(_, ch)| !(*ch == '_' || crate::analysis::is_name_letter(ch) || *ch == '.'))
                .map_or(0, |(idx, ch)| idx + ch.len_utf8());
            before[start..].to_string()
        };
        if !receiver.is_empty() && !receivers.contains(&receiver) {
            receivers.push(receiver);
        }
    }
    let getattr_needle = "getattr(";
    for (idx, _) in text.match_indices(&getattr_needle) {
        let rest = &text[idx + getattr_needle.len()..];
        if !rest.contains(&format!("\"{attr}\"")) && !rest.contains(&format!("'{attr}'")) {
            continue;
        }
        let first_arg: String = rest
            .trim_start()
            .chars()
            .take_while(|ch| *ch == '_' || crate::analysis::is_name_letter(ch) || *ch == '.')
            .collect();
        if !first_arg.is_empty() && !receivers.contains(&first_arg) {
            receivers.push(first_arg);
        }
    }
    receivers
}

/// Memoize a fact that depends only on the related test holding an
/// assertion, so a test with many assertions computes it once per finding
/// rather than once per assertion and branch.
fn per_related_test<T: Clone>(
    fact: impl Fn(&AlignmentUnit<'_>) -> T,
) -> impl Fn(&AlignmentUnit<'_>) -> T {
    let cache: RefCell<HashMap<*const RelatedTest, T>> = RefCell::new(HashMap::new());
    move |unit| {
        let key = std::ptr::from_ref(unit.related);
        if let Some(found) = cache.borrow().get(&key) {
            return found.clone();
        }
        let found = fact(unit);
        cache.borrow_mut().insert(key, found.clone());
        found
    }
}

/// A credit branch: its `oracle_alignment`, its `alignment_reason`, and the
/// test it applies to one assertion.
type CreditBranch<'f, 'a> = (
    &'static str,
    &'static str,
    &'f dyn Fn(&AlignmentUnit<'a>) -> bool,
);

/// One strong assertion the alignment gates read (RIPR-SPEC-0238 rule 4).
struct AlignmentUnit<'a> {
    related: &'a RelatedTest,
    test: Option<&'a PythonTest>,
    /// The text every gate reads ([`super::PythonAssertion::gate_text`]).
    text: String,
    /// Where the exception body ends in `text`, before the rule 14 comparison.
    exception_body_end: Option<usize>,
    /// The assertion text a crediting finding reports.
    reported: String,
    /// The file line the assertion starts on, when it is a source assertion.
    line: Option<usize>,
    source_range: Option<rustpython_parser::text_size::TextRange>,
    observed_operands: Vec<(String, rustpython_parser::text_size::TextRange)>,
    kind: OracleKind,
    /// Source-backed, inline exact value checks can break a family tie.
    inline_exact: bool,
    /// A mock assertion admitted only to observe a changed call's arguments.
    effect_only: bool,
    /// Origin of the actual assertion, independent of its graded strength.
    helper_origin: super::PythonHelperOrigin,
}

/// Every strong assertion of every strong related test, in related-test order
/// then source order. For an error-path change only `exact_error_variant`
/// assertions are kept (rule 6). A related test whose source facts are not in
/// `all_tests` contributes its one reported oracle.
fn alignment_units<'a>(
    strong_tests: &[&'a RelatedTest],
    all_tests: &TestLookup<'a>,
    error_path: bool,
    focus: &PythonAssertionFocus,
    effect: Option<&ChangedEffect>,
    membership_pins: &[MembershipPin],
) -> Vec<AlignmentUnit<'a>> {
    let admits = |kind: &OracleKind| !error_path || matches!(kind, OracleKind::ExactErrorVariant);
    let admits_mock = effect.is_some_and(ChangedEffect::admits_mock_assertion);
    let mut units = Vec::new();
    for related in strong_tests {
        let test = all_tests
            .matching_at(related)
            .find(|test| super::test_activation::activation_control(test).is_none());
        let before = units.len();
        if let Some(test) = test {
            units.extend(test.assertions.iter().filter_map(|assertion| {
                let membership_promotes =
                    membership_pins.iter().any(|pin| pin.names(test, assertion));
                let kind = if membership_promotes {
                    OracleKind::ExactErrorVariant
                } else {
                    assertion.oracle_kind.clone()
                };
                let strength = if membership_promotes {
                    OracleStrength::Strong
                } else {
                    assertion.oracle_strength.clone()
                };
                let strong = strength.rank() >= OracleStrength::Strong.rank()
                    && admits(&kind)
                    && focus.admits(assertion);
                let mock =
                    admits_mock && matches!(assertion.oracle_kind, OracleKind::MockExpectation);
                (strong || mock).then(|| AlignmentUnit {
                    related,
                    test: Some(test),
                    text: assertion.gate_text.clone(),
                    exception_body_end: assertion.exception_body_end,
                    reported: assertion.text.clone(),
                    line: Some(assertion.line),
                    source_range: assertion.source_range,
                    observed_operands: assertion.observed_operands.clone(),
                    kind,
                    inline_exact: assertion.oracle_kind == OracleKind::ExactValue
                        && assertion.oracle_shape == super::PythonOracleShape::ExactAssertion
                        && !assertion.helper_origin.is_helper(),
                    effect_only: !strong || assertion.helper_origin.effect_only(),
                    helper_origin: assertion.helper_origin,
                })
            }));
        }
        // A related test whose source facts carry no admitted assertion (one
        // built without them) contributes its reported oracle.
        if units.len() == before
            && let Some(text) = related.oracle.as_ref()
            && admits(&related.oracle_kind)
            && related.oracle_strength.rank() >= OracleStrength::Strong.rank()
        {
            let helper_origin = reported_helper_origin(test, text);
            units.push(AlignmentUnit {
                related,
                test,
                text: text.clone(),
                exception_body_end: None,
                reported: text.clone(),
                line: None,
                source_range: None,
                observed_operands: Vec::new(),
                kind: related.oracle_kind.clone(),
                inline_exact: false,
                effect_only: helper_origin.effect_only(),
                helper_origin,
            });
        }
    }
    units
}

// Prefer the actual reported assertion over another helper's synthesized
// comparison. If only gates match, a refusal must survive ambiguity.
fn reported_helper_origin(test: Option<&PythonTest>, text: &str) -> super::PythonHelperOrigin {
    use super::PythonHelperOrigin;
    let Some(test) = test else {
        return PythonHelperOrigin::Inline;
    };
    let reported = test
        .assertions
        .iter()
        .any(|assertion| assertion.text == text);
    test.assertions
        .iter()
        .filter(|assertion| {
            if reported {
                assertion.text == text
            } else {
                assertion.gate_text == text
            }
        })
        .map(|assertion| assertion.helper_origin)
        .fold(PythonHelperOrigin::Inline, |origin, next| {
            match (origin, next) {
                (PythonHelperOrigin::FieldHelperRefused, _)
                | (_, PythonHelperOrigin::FieldHelperRefused) => {
                    PythonHelperOrigin::FieldHelperRefused
                }
                (PythonHelperOrigin::FieldHelperSupported, _)
                | (_, PythonHelperOrigin::FieldHelperSupported) => {
                    PythonHelperOrigin::FieldHelperSupported
                }
                (PythonHelperOrigin::ValueHelper, _) | (_, PythonHelperOrigin::ValueHelper) => {
                    PythonHelperOrigin::ValueHelper
                }
                _ => PythonHelperOrigin::Inline,
            }
        })
}

/// Whether this assertion calls a function-scope stand-in of the owner
/// (or of an import alias) rather than the imported production function.
fn assertion_calls_stand_in(unit: &AlignmentUnit<'_>, owner: &PythonOwner) -> bool {
    let Some(test) = unit.test else {
        return false;
    };
    std::iter::once(owner.name.as_str())
        .chain(test.imports.iter().filter_map(|import| {
            (import.imported == owner.name
                && import_source_module_matches_owner(import, owner, &test.file))
            .then_some(import.alias.as_str())
        }))
        .any(|name| {
            oracle_operand_calls(&unit.text, name) && function_scope_stand_in(test, name, owner)
        })
        || module_stand_in_takes_the_calls(test, owner)
        || another_object_has_the_module_name(test, owner)
}

/// Whether the file's imports of the owner's module hold another object by the
/// time the test runs (#23225). An import in the test itself, or of the
/// owner's name from elsewhere, may still reach it.
fn another_object_has_the_module_name(test: &PythonTest, owner: &PythonOwner) -> bool {
    test.constant_rebinding.lost_modules.contains(&owner.file)
        && !imports_the_module(&test.body_text, owner)
        && !test.imports.iter().any(|import| {
            import.imported == owner.name
                && !import_source_module_matches_owner(import, owner, &test.file)
        })
}

/// Whether the test itself holds an import that names the owner, its module or
/// one of its packages, or loads a module by its text.
fn imports_the_module(body: &str, owner: &PythonOwner) -> bool {
    let is_part = |word: &str| {
        word == owner.name
            || owner.file.iter().any(|part| {
                part.to_str()
                    .is_some_and(|part| part.trim_end_matches(".py") == word)
            })
    };
    let words = |text: &str| {
        text.split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_'))
            .any(is_part)
    };
    let loads = ["import_module(", "__import__(", "importorskip(", "reload("];
    loads.iter().any(|call| body.contains(call))
        || body.match_indices("import").any(|(at, _)| {
            let line = body[..at].rfind('\n').map_or(0, |end| end + 1);
            let head = body[line..].trim_start();
            if !(head.starts_with("import ") || head.starts_with("from ")) {
                // `x = 1; from pkg import core`
                return body[line..at].contains(';');
            }
            let end = head.find(['\n', ')']).map_or(head.len(), |end| {
                if head[..end].contains('(') {
                    head.find(')').unwrap_or(head.len())
                } else {
                    end
                }
            });
            words(&head[..end])
        })
}

/// Whether every call of the owner this test makes runs a stand-in its module
/// put under the imported name, also one whose result the assertion reads
/// through a local, a `pytest.raises` block or captured output rather than in
/// its own text (#21626). The module fact holds only for a test that can read
/// nothing else (`module_constants/module_stand_in.rs`). A test collected
/// from another module, or one whose module another file writes, may run
/// against a name that was put back.
fn module_stand_in_takes_the_calls(test: &PythonTest, owner: &PythonOwner) -> bool {
    let rebinding = &test.constant_rebinding;
    !rebinding.module_stand_ins.is_empty()
        && test.collected_from.is_none()
        && test.imports.iter().any(|import| {
            import.imported == owner.name
                && rebinding.module_stand_ins.contains(&import.alias)
                && !rebinding
                    .foreign_attributes
                    .iter()
                    .any(|name| name == "*" || *name == import.alias)
                && import_source_module_matches_owner(import, owner, &test.file)
        })
}

/// Whether `name` is bound in the test function's own scope by a substitute
/// (assignment, local `def`/`class`, loop/`as` target, or a non-owner import).
/// Nested `def`/`class` bodies are a different scope, so a helper-local
/// shadow does not hide an outer assertion on the imported owner.
pub(super) fn function_scope_stand_in(test: &PythonTest, name: &str, owner: &PythonOwner) -> bool {
    if name.is_empty() {
        return false;
    }
    let Some((parameter_names, body)) = parse_test_function_scope(&test.body_text) else {
        return false;
    };
    parameter_names.iter().any(|parameter| parameter == name)
        || suite_binds_stand_in(&body, name, test, owner)
        || binds_by_walrus(&test.body_text, name)
        || test.constant_rebinding.module_rebinds(name)
}

/// Whether `body_text` binds `name` with an assignment expression
/// (`name := ...`), which binds in the enclosing function scope wherever the
/// expression sits. Textual on purpose: a comment or string match only
/// withholds credit.
pub(super) fn binds_by_walrus(body_text: &str, name: &str) -> bool {
    body_text.match_indices(name).any(|(idx, _)| {
        let before_ok = body_text[..idx]
            .chars()
            .next_back()
            .is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '.'));
        let rest = &body_text[idx + name.len()..];
        let after_ok = rest
            .chars()
            .next()
            .is_none_or(|ch| !(crate::analysis::is_name_letter(ch) || ch == '_'));
        before_ok && after_ok && rest.trim_start().starts_with(":=")
    })
}

/// Whether a `match` case pattern captures `name` (`case fee:`,
/// `case [*fee]`, `case {**fee}`, `case Cls() as fee`).
pub(super) fn pattern_binds_name(pattern: &ast::Pattern, name: &str) -> bool {
    let named =
        |bound: &Option<ast::Identifier>| bound.as_ref().is_some_and(|id| id.as_str() == name);
    let any =
        |patterns: &[ast::Pattern]| patterns.iter().any(|inner| pattern_binds_name(inner, name));
    match pattern {
        ast::Pattern::MatchValue(_) | ast::Pattern::MatchSingleton(_) => false,
        ast::Pattern::MatchSequence(sequence) => any(&sequence.patterns),
        ast::Pattern::MatchMapping(mapping) => named(&mapping.rest) || any(&mapping.patterns),
        ast::Pattern::MatchClass(class) => any(&class.patterns) || any(&class.kwd_patterns),
        ast::Pattern::MatchStar(star) => named(&star.name),
        ast::Pattern::MatchAs(alias) => {
            named(&alias.name)
                || alias
                    .pattern
                    .as_ref()
                    .is_some_and(|inner| pattern_binds_name(inner, name))
        }
        ast::Pattern::MatchOr(or) => any(&or.patterns),
    }
}

pub(super) fn parse_test_function_scope(body_text: &str) -> Option<(Vec<String>, Vec<Stmt>)> {
    #[cfg(test)]
    UNCACHE_TEST_BODY_PARSES.with(|count| count.set(count.get() + 1));
    let source = dedent_python(body_text);
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<python-test-body>"), &source)
    else {
        return None;
    };
    match module.body.len() {
        1 => match module.body.into_iter().next()? {
            Stmt::FunctionDef(function) => Some((argument_names(&function.args), function.body)),
            Stmt::AsyncFunctionDef(function) => {
                Some((argument_names(&function.args), function.body))
            }
            other => Some((Vec::new(), vec![other])),
        },
        _ => Some((Vec::new(), module.body)),
    }
}

pub(super) fn argument_names(args: &ast::Arguments) -> Vec<String> {
    args.posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .map(|arg| arg.def.arg.to_string())
        .chain(args.vararg.iter().map(|arg| arg.arg.to_string()))
        .chain(args.kwarg.iter().map(|arg| arg.arg.to_string()))
        .filter(|name| !matches!(name.as_str(), "self" | "cls"))
        .collect()
}

fn suite_binds_stand_in(
    statements: &[Stmt],
    name: &str,
    test: &PythonTest,
    owner: &PythonOwner,
) -> bool {
    statements.iter().any(|stmt| match stmt {
        Stmt::FunctionDef(function) => function.name.as_str() == name,
        Stmt::AsyncFunctionDef(function) => function.name.as_str() == name,
        Stmt::ClassDef(class) => class.name.as_str() == name,
        Stmt::Assign(assign) => assign
            .targets
            .iter()
            .any(|target| target_binds_name(target, name)),
        Stmt::AnnAssign(assign) => target_binds_name(&assign.target, name),
        Stmt::AugAssign(assign) => target_binds_name(&assign.target, name),
        Stmt::Delete(delete) => delete
            .targets
            .iter()
            .any(|target| target_binds_name(target, name)),
        Stmt::For(stmt) => {
            target_binds_name(&stmt.target, name)
                || suite_binds_stand_in(&stmt.body, name, test, owner)
                || suite_binds_stand_in(&stmt.orelse, name, test, owner)
        }
        Stmt::AsyncFor(stmt) => {
            target_binds_name(&stmt.target, name)
                || suite_binds_stand_in(&stmt.body, name, test, owner)
                || suite_binds_stand_in(&stmt.orelse, name, test, owner)
        }
        Stmt::While(stmt) => {
            suite_binds_stand_in(&stmt.body, name, test, owner)
                || suite_binds_stand_in(&stmt.orelse, name, test, owner)
        }
        Stmt::If(stmt) => {
            suite_binds_stand_in(&stmt.body, name, test, owner)
                || suite_binds_stand_in(&stmt.orelse, name, test, owner)
        }
        Stmt::With(stmt) => {
            stmt.items.iter().any(|item| {
                item.optional_vars
                    .as_ref()
                    .is_some_and(|target| target_binds_name(target, name))
            }) || suite_binds_stand_in(&stmt.body, name, test, owner)
        }
        Stmt::AsyncWith(stmt) => {
            stmt.items.iter().any(|item| {
                item.optional_vars
                    .as_ref()
                    .is_some_and(|target| target_binds_name(target, name))
            }) || suite_binds_stand_in(&stmt.body, name, test, owner)
        }
        Stmt::Try(stmt) => try_binds_stand_in(
            &stmt.body,
            &stmt.handlers,
            &stmt.orelse,
            &stmt.finalbody,
            name,
            test,
            owner,
        ),
        Stmt::TryStar(stmt) => try_binds_stand_in(
            &stmt.body,
            &stmt.handlers,
            &stmt.orelse,
            &stmt.finalbody,
            name,
            test,
            owner,
        ),
        Stmt::Match(stmt) => stmt.cases.iter().any(|case| {
            pattern_binds_name(&case.pattern, name)
                || suite_binds_stand_in(&case.body, name, test, owner)
        }),
        Stmt::Import(_) | Stmt::ImportFrom(_) => {
            let imports = collect_imports_from_statements(&test.file, std::slice::from_ref(stmt));
            imports.iter().any(|import| {
                import.alias == name
                    && !(import.imported == owner.name
                        && import_source_module_matches_owner(import, owner, &test.file))
            })
        }
        _ => false,
    })
}

fn try_binds_stand_in(
    body: &[Stmt],
    handlers: &[ast::ExceptHandler],
    orelse: &[Stmt],
    finalbody: &[Stmt],
    name: &str,
    test: &PythonTest,
    owner: &PythonOwner,
) -> bool {
    suite_binds_stand_in(body, name, test, owner)
        || handlers
            .iter()
            .any(|ast::ExceptHandler::ExceptHandler(handler)| {
                handler
                    .name
                    .as_ref()
                    .is_some_and(|bound| bound.as_str() == name)
                    || suite_binds_stand_in(&handler.body, name, test, owner)
            })
        || suite_binds_stand_in(orelse, name, test, owner)
        || suite_binds_stand_in(finalbody, name, test, owner)
}

pub(super) fn target_binds_name(target: &Expr, name: &str) -> bool {
    match target {
        Expr::Name(bound) => bound.id.as_str() == name,
        Expr::Tuple(tuple) => tuple
            .elts
            .iter()
            .any(|element| target_binds_name(element, name)),
        Expr::List(list) => list
            .elts
            .iter()
            .any(|element| target_binds_name(element, name)),
        Expr::Starred(starred) => target_binds_name(&starred.value, name),
        _ => false,
    }
}

pub(super) fn dedent_python(source: &str) -> String {
    let min_indent = source
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    if min_indent == 0 {
        return source.to_string();
    }
    source
        .lines()
        .map(|line| line.get(min_indent..).unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) mod equality_blind;

#[cfg(test)]
mod builtin_token_tests;
#[cfg(test)]
mod owner_local_tests;

#[cfg(test)]
thread_local! {
    static UNCACHE_TEST_BODY_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Real [`parse_test_function_scope`] calls on this thread (memo misses).
#[cfg(test)]
pub(in crate::analysis::language::python) fn uncached_test_body_parses() -> usize {
    UNCACHE_TEST_BODY_PARSES.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(in crate::analysis::language::python) fn reset_uncached_test_body_parses() {
    UNCACHE_TEST_BODY_PARSES.with(|count| count.set(0));
}

#[cfg(test)]
mod helper_origin_tests;

#[cfg(test)]
mod kept_word_tests;

#[cfg(test)]
mod list_subscript_tests;

#[cfg(test)]
mod row_sink_alignment_tests;

#[cfg(test)]
mod stranger_method_tests;

#[cfg(test)]
mod tuple_return_tests;
