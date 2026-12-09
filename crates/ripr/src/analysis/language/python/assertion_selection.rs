//! Family-relevant assertion selection for Python related tests (#5572,
//! RIPR-SPEC-0224).
//!
//! A Python test usually carries several assertions. The row a finding
//! displays, the oracle the classifier judges, the sink alignment reads, and
//! the strong-row gates in `boundary.rs` / `no_behavior.rs` must all name the
//! *same* assertion: the one relevant to the changed behavior. Ranking by
//! oracle strength alone let a stronger wrong-family assertion (a
//! `pytest.raises(..., match=...)` for a changed `return`, an exact value
//! assertion for a changed `raise`) become the row's oracle while the
//! behavior-specific evidence judged something else.
//!
//! Selection law:
//!
//! 1. keep only assertions applicable to the changed [`ProbeFamily`];
//! 2. among those, prefer an assertion relevant to the changed sink — for a
//!    field change whose changed field is known, a field observer that reads
//!    only a sibling field ranks below every other applicable assertion — and
//!    then the strongest one. A sibling-field observer is the same family on
//!    a different sink, so it stays selectable when nothing relevant exists
//!    (sink alignment then reports it `orthogonal`, which keeps its repair
//!    card out of agent packets);
//! 3. break equal strength by a semantic family preference, whole-value over
//!    aggregate observation and the oracle shape, then the source line and
//!    text — never by extractor traversal order;
//! 4. the selected assertion carries its own strength, kind, shape, text and
//!    line, so strength and sink evidence always come from one assertion;
//! 5. when assertions exist but none is applicable, the result is the explicit
//!    [`PythonAssertionSelection::NoFamilyRelevant`] — never a stronger
//!    wrong-family fallback.
//!
//! Why a Python shape table rather than the Rust `ORACLE_FAMILY_MATCHES` table
//! (`analysis/classify/reveal.rs`) or the TypeScript
//! `ts_oracle_kind_matches_seam` (RIPR-SPEC-0104): both key on `OracleKind`
//! alone, but Python's extractor already records the observed surface in
//! `PythonOracleShape`. The kind cannot tell `response.status_code == 404`
//! (an error path's visible effect) from `total == 3` (a normal value) — both
//! are `ExactValue` — while the shape can. The cross-domain rule is the same
//! as SPEC-0104: value families never credit an exception observer, and an
//! error path never credits a normal-value observer or a call expectation.
//! Python differs in two places. A mock expectation stays applicable to value
//! families, because a Python `return` / assignment line that changes is very
//! often a call whose arguments the expectation observes (and a `Medium`
//! mock never credits `exposed` alone). `Predicate` is also
//! `classify_probe_shape`'s fallback for unrecognized lines, guards raises
//! and calls as often as values, and so admits every observer.
//!
//! An `UnknownCustomHelper` is applicable to every family but carries
//! `Unknown` strength, so it is selected only when nothing graded applies; it
//! is never credited as evidence, and the test's #5571 admission state stays
//! the authority on whether the test asserts at all.

use super::caplog_text::is_message_only_log_call_edit;
use super::sink_alignment::{
    dict_changed_keys_and_values, oracle_is_pure_len_aggregate,
    oracle_observes_changed_dict_element, oracle_text_observes_token,
};
use super::{PythonAssertion, PythonOracleShape, parse_attribute_assignment};
use crate::domain::ProbeFamily;
use std::cmp::Ordering;

/// The changed behavior an assertion must be relevant to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PythonAssertionFocus {
    family: ProbeFamily,
    changed_field: Option<PythonChangedField>,
    /// The changed line opens a `try:` / `except` / `finally:` block. An
    /// `ErrorPath` change there alters what the handler does — often the value
    /// it returns — so normal-value, mock and output observers apply too.
    error_handler_line: bool,
    /// The edit only rewrites a logging call's message or level
    /// (`caplog_text::is_message_only_log_call_edit`, #15250). A value
    /// assertion on the owner's result cannot notice it, however exact.
    message_only_log_call: bool,
    /// The change is a `Predicate`-family line (the family of guard headers and
    /// of the fallback for every unrecognised line) with no `raise` or
    /// `assert` at or after it in the owner (#17974). An exception observer
    /// pins a raise that ends the call before the changed line runs, so it
    /// cannot notice the edit.
    no_raise_at_or_after: bool,
}

/// The field a `FieldConstruction` change writes, when the changed line names
/// it statically.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PythonChangedField {
    /// `recv.attr = value`.
    Attribute(String),
    /// A dict literal whose changed keys and new values are localized from the
    /// paired old line (`sink_alignment::dict_changed_keys_and_values`).
    DictElements {
        keys: Vec<String>,
        values: Vec<String>,
    },
}

impl PythonAssertionFocus {
    /// The focus for one changed line. `family` is the line's
    /// `classify_probe_shape` family; the changed field is read only for a
    /// `FieldConstruction` change.
    pub(super) fn for_change(
        family: ProbeFamily,
        line_text: &str,
        old_line_text: Option<&str>,
    ) -> Self {
        let changed_field = matches!(family, ProbeFamily::FieldConstruction)
            .then(|| changed_field(line_text, old_line_text))
            .flatten();
        let error_handler_line =
            matches!(family, ProbeFamily::ErrorPath) && is_error_handler_line(line_text);
        let message_only_log_call = is_message_only_log_call_edit(old_line_text, line_text);
        Self {
            family,
            changed_field,
            error_handler_line,
            message_only_log_call,
            no_raise_at_or_after: false,
        }
    }

    /// Withhold exception observers from a `Predicate`-family change when
    /// every line from the changed line to the owner's end is a shape that
    /// cannot raise into the test (see `owner_text_cannot_raise`). A `raise` /
    /// `assert`, a call, a subscript, a division or any other unrecognised
    /// line keeps them applicable. Without owner source the check abstains
    /// (#17974).
    pub(super) fn with_raise_reachability(mut self, owner_lines_from_change: Option<&str>) -> Self {
        self.no_raise_at_or_after = matches!(self.family, ProbeFamily::Predicate)
            && owner_lines_from_change.is_some_and(owner_text_cannot_raise);
        self
    }

    #[cfg(test)]
    pub(super) fn for_family(family: ProbeFamily) -> Self {
        Self {
            family,
            changed_field: None,
            error_handler_line: false,
            message_only_log_call: false,
            no_raise_at_or_after: false,
        }
    }

    pub(super) fn family(&self) -> &ProbeFamily {
        &self.family
    }

    /// Whether `assertion` can observe this change at all (the family
    /// filter). Static-limit suppression reads the selection built on this
    /// filter, so a wrong-family strong assertion never hides a limit.
    pub(super) fn admits(&self, assertion: &PythonAssertion) -> bool {
        // A result pin passes on both versions of a logging-only edit, direct
        // (`f(5) is False`) or bound (`r = f(5)`, `assert r is False`), and so
        // does an exact compare of a captured-log alias (`msgs == [...]`), which
        // the caplog evaluation does not read. An assertion whose text also
        // reads `caplog` stays applicable so the caplog evaluation and its
        // limits see it; a result-pin gate beside that read abstains
        // (`static_limits`, #15250).
        if self.message_only_log_call
            && !assertion.text.contains("caplog")
            && is_result_pin_shape(assertion.oracle_shape)
        {
            return false;
        }
        if self.no_raise_at_or_after
            && assertion.oracle_shape == PythonOracleShape::ExceptionAssertion
        {
            return false;
        }
        self.error_handler_line || shape_matches_family(assertion.oracle_shape, &self.family)
    }

    /// Whether this change only adds or rewrites a logging call, so a pin on
    /// the owner's result cannot observe it (#15250).
    pub(super) fn withholds_result_pins(&self) -> bool {
        self.message_only_log_call
    }

    /// Sink relevance: 0 for a sibling-field observer, 1 otherwise.
    fn sink_relevance(&self, assertion: &PythonAssertion) -> u8 {
        u8::from(!self.reads_only_a_sibling_field(assertion))
    }

    /// A field observer that reads none of the changed field's evidence
    /// observes a sibling field, not the changed one. Whole-object and
    /// non-field assertions are never siblings.
    fn reads_only_a_sibling_field(&self, assertion: &PythonAssertion) -> bool {
        if assertion.oracle_shape != PythonOracleShape::FieldAssertion {
            return false;
        }
        match &self.changed_field {
            None => false,
            Some(PythonChangedField::Attribute(attr)) => {
                !oracle_text_observes_token(&assertion.text, attr)
            }
            Some(PythonChangedField::DictElements { keys, values }) => {
                !oracle_observes_changed_dict_element(&assertion.text, keys, values)
            }
        }
    }

    fn preference(&self, shape: PythonOracleShape) -> u8 {
        let preferred = match self.family {
            ProbeFamily::ErrorPath => shape == PythonOracleShape::ExceptionAssertion,
            ProbeFamily::Predicate => shape == PythonOracleShape::BoundaryAssertion,
            ProbeFamily::FieldConstruction => shape == PythonOracleShape::FieldAssertion,
            ProbeFamily::ReturnValue => shape == PythonOracleShape::ExactAssertion,
            ProbeFamily::SideEffect | ProbeFamily::CallDeletion => matches!(
                shape,
                PythonOracleShape::MockExpectation | PythonOracleShape::OutputAssertion
            ),
            ProbeFamily::MatchArm | ProbeFamily::StaticUnknown => false,
        };
        u8::from(preferred)
    }
}

/// The `try:` / `except` / `except*` / `finally:` lines `classify_probe_shape`
/// files under `ErrorPath`. A `raise` or `with ... raises(` line is not one.
fn is_error_handler_line(line_text: &str) -> bool {
    let trimmed = line_text.trim_start();
    trimmed.starts_with("try:")
        || trimmed.starts_with("except ")
        || trimmed.starts_with("except:")
        || trimmed.starts_with("except* ")
        || trimmed.starts_with("finally:")
}

/// Whether every line of `text` (the owner's source from the changed line to
/// its end) is a shape that cannot end the call with an exception the test
/// could pin. A whitelist: only blank/comment lines, `pass`, a bare `return`,
/// `return`/assignment/`if`/`elif`/`else` over names, numbers, strings and
/// call-free, subscript-free, division-free operators, and nested `def` /
/// `class` bodies (never run by this call) and triple-quoted string bodies
/// qualify. Any other line is treated as possibly raising, so a raise reached
/// through a helper call or a builtin keeps its exception credit (#17974).
fn owner_text_cannot_raise(text: &str) -> bool {
    let mut in_string: Option<&str> = None;
    let mut skip_deeper_than: Option<usize> = None;
    for line in text.lines() {
        if let Some(quote) = in_string {
            if line.matches(quote).count() % 2 == 1 {
                in_string = None;
            }
            continue;
        }
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if let Some(limit) = skip_deeper_than {
            if trimmed.is_empty() || indent > limit {
                continue;
            }
            skip_deeper_than = None;
        }
        if trimmed.starts_with("def ")
            || trimmed.starts_with("async def ")
            || trimmed.starts_with("class ")
        {
            skip_deeper_than = Some(indent);
            continue;
        }
        let triple = [r#"""""#, "'''"]
            .into_iter()
            .find(|quote| trimmed.contains(quote));
        if let Some(quote) = triple {
            // A bare docstring-like statement is safe and its body lines are
            // text; a triple quote inside any other statement is unknown.
            if !trimmed.starts_with(quote) {
                return false;
            }
            if trimmed.matches(quote).count() % 2 == 1 {
                in_string = Some(quote);
            }
            continue;
        }
        if !is_non_raising_line(trimmed) {
            return false;
        }
    }
    true
}

fn is_non_raising_line(trimmed: &str) -> bool {
    let code = strip_simple_strings(trimmed);
    let code = code.split('#').next().unwrap_or("").trim();
    if code.is_empty() || code == "pass" || code == "return" || code == "else:" {
        return true;
    }
    if let Some(rest) = code.strip_prefix("return ") {
        return is_safe_expression(rest);
    }
    for header in ["if ", "elif "] {
        if let Some(rest) = code.strip_prefix(header) {
            return rest.strip_suffix(':').is_some_and(is_safe_expression);
        }
    }
    if let Some((target, value)) = split_assignment(code) {
        return is_plain_name(target) && is_safe_expression(value);
    }
    is_safe_expression(code)
}

/// Replace each escape-free single-line string literal with `0`.
fn strip_simple_strings(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut open: Option<char> = None;
    for ch in line.chars() {
        match open {
            Some(quote) if ch == quote => open = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => {
                // An f-string body can call, index or divide: keep it
                // unreadable so the line is not judged non-raising.
                let prefix: String = out
                    .chars()
                    .rev()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if prefix.len() <= 2 && prefix.contains(['f', 'F']) {
                    return line.to_string();
                }
                open = Some(ch);
                out.push('0');
            }
            None => out.push(ch),
        }
    }
    if open.is_some() {
        line.to_string()
    } else {
        out
    }
}

/// Split `target = value` / `target += value` at the assignment operator. A
/// division-flavoured augmented target (`/=`) is not a plain name, so it
/// fails the caller's name check.
fn split_assignment(code: &str) -> Option<(&str, &str)> {
    let bytes = code.as_bytes();
    let at = (0..bytes.len()).find(|&i| {
        bytes[i] == b'='
            && bytes.get(i + 1) != Some(&b'=')
            && !matches!(
                i.checked_sub(1).map(|j| bytes[j]),
                Some(b'=' | b'!' | b'<' | b'>')
            )
    })?;
    let raw_target = code[..at].trim_end();
    if raw_target.ends_with("**") {
        // `**=` can overflow or divide by zero (`0 ** -1`).
        return Some((raw_target, code[at + 1..].trim()));
    }
    let target = raw_target.trim_end_matches(['+', '-', '*']).trim();
    Some((target, code[at + 1..].trim()))
}

fn is_plain_name(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !text.starts_with(|c: char| c.is_ascii_digit())
}

/// Names, numbers, grouping parentheses and the operators `+ - * < > = ! ,`
/// (not `**`)
/// (with `and` / `or` / `not` / `in` / `is`): no call, subscript, attribute
/// read, division/modulo, or raising/awaiting keyword.
fn is_safe_expression(text: &str) -> bool {
    const KEYWORD_BEFORE_PAREN: [&str; 6] = ["not", "and", "or", "in", "is", "return"];
    const BLOCKED_WORDS: [&str; 13] = [
        "raise", "assert", "del", "import", "from", "with", "for", "while", "try", "yield",
        "await", "lambda", "except",
    ];
    let chars: Vec<char> = text.chars().collect();
    let mut previous_word = String::new();
    let mut word = String::new();
    for (i, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            word.push(ch);
            continue;
        }
        if !word.is_empty() {
            if BLOCKED_WORDS.contains(&word.as_str()) {
                return false;
            }
            previous_word = std::mem::take(&mut word);
        }
        match ch {
            // `**` can raise ZeroDivisionError (`0 ** -1`) or OverflowError.
            '*' if chars.get(i + 1) == Some(&'*') => return false,
            ' ' | '\t' | '+' | '-' | '*' | '<' | '>' | '=' | '!' | ',' | ')' => {}
            '(' => {
                let before = chars[..i].iter().rev().find(|c| **c != ' ');
                let call =
                    before.is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ')');
                if call && !KEYWORD_BEFORE_PAREN.contains(&previous_word.as_str()) {
                    return false;
                }
            }
            '.' => {
                let digit_before = i > 0 && chars[i - 1].is_ascii_digit();
                let digit_after = chars.get(i + 1).is_some_and(|c| c.is_ascii_digit());
                if !(digit_before && digit_after) {
                    return false;
                }
            }
            _ => return false,
        }
        if ch != ' ' && ch != '(' {
            previous_word.clear();
        }
    }
    !BLOCKED_WORDS.contains(&word.as_str())
}

fn changed_field(line_text: &str, old_line_text: Option<&str>) -> Option<PythonChangedField> {
    if let Some((_, attr, _)) = parse_attribute_assignment(line_text) {
        return Some(PythonChangedField::Attribute(attr.to_string()));
    }
    let (keys, values) = dict_changed_keys_and_values(old_line_text, line_text)?;
    Some(PythonChangedField::DictElements { keys, values })
}

/// The shapes that pin a value or a raise rather than read emitted output.
pub(super) fn is_result_pin_shape(shape: PythonOracleShape) -> bool {
    matches!(
        shape,
        PythonOracleShape::ExactAssertion
            | PythonOracleShape::FieldAssertion
            | PythonOracleShape::StatusCodeAssertion
            | PythonOracleShape::ExceptionAssertion
    )
}

/// Whether an assertion of `shape` can observe a change of `family`.
fn shape_matches_family(shape: PythonOracleShape, family: &ProbeFamily) -> bool {
    use PythonOracleShape as Shape;
    match family {
        // ErrorPath admits exception observers including a field read on a
        // captured exception (`with pytest.raises(E) as excinfo:` then
        // `assert excinfo.value.code == 3`, #6910 item 4).
        ProbeFamily::ErrorPath => matches!(
            shape,
            Shape::ExceptionAssertion
                | Shape::StatusCodeAssertion
                | Shape::OutputAssertion
                | Shape::BroadSmokeAssertion
                | Shape::UnknownCustomHelper
        ),
        // A produced value is never observed by an exception observer. A
        // call expectation stays applicable: a Python `return client.post(..)`
        // or `self.x = svc.call(..)` line is also a call whose arguments a
        // mock expectation observes, and a `Medium` mock never credits
        // `exposed` on its own.
        ProbeFamily::ReturnValue | ProbeFamily::FieldConstruction => {
            shape != Shape::ExceptionAssertion
        }
        // A predicate's outcome may be a value, a raise, or whether a call
        // happens, so every observer stays applicable; the boundary observer
        // is preferred only among equal-strength candidates.
        ProbeFamily::Predicate => true,
        // Effects, unmodelled families, and unknown shapes cannot be ruled out.
        ProbeFamily::SideEffect
        | ProbeFamily::CallDeletion
        | ProbeFamily::MatchArm
        | ProbeFamily::StaticUnknown => true,
    }
}

/// The selected assertion of one test, or why there is none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PythonAssertionSelection<'a> {
    Selected(&'a PythonAssertion),
    /// The test has assertions, but none is relevant to the changed family.
    NoFamilyRelevant,
    /// The test has no extracted assertion; its admission state says whether
    /// that is established or unresolved (#5571).
    NoAssertion,
}

impl<'a> PythonAssertionSelection<'a> {
    pub(super) fn assertion(self) -> Option<&'a PythonAssertion> {
        match self {
            Self::Selected(assertion) => Some(assertion),
            Self::NoFamilyRelevant | Self::NoAssertion => None,
        }
    }
}

/// The pre-#5572 strength-only projection: the strongest assertion, the last
/// one in extractor order on ties. It is not a selector; the classifier
/// compares it with the family selection only to keep repair delegation
/// fail-closed (a row whose projection moved never becomes newly
/// delegatable, RIPR-SPEC-0224).
pub(super) fn strength_only_assertion(assertions: &[PythonAssertion]) -> Option<&PythonAssertion> {
    assertions
        .iter()
        .max_by_key(|assertion| assertion.oracle_strength.rank())
}

/// Select the assertion of one test relevant to `focus`.
///
/// `focus` is `None` only where no changed line exists (owner-level related
/// test ordering and the repo owner inventory); then every assertion applies
/// and the strongest one is chosen with the same deterministic tie-break.
pub(super) fn select_relevant_assertion<'a>(
    assertions: &'a [PythonAssertion],
    focus: Option<&PythonAssertionFocus>,
) -> PythonAssertionSelection<'a> {
    if assertions.is_empty() {
        return PythonAssertionSelection::NoAssertion;
    }
    assertions
        .iter()
        .filter(|assertion| focus.is_none_or(|focus| focus.admits(assertion)))
        .min_by(|left, right| selection_order(left, right, focus))
        .map_or(
            PythonAssertionSelection::NoFamilyRelevant,
            PythonAssertionSelection::Selected,
        )
}

/// Total order where the selected assertion sorts first: sink relevance, then
/// strength, then the
/// family preference, then whole-value over a pure `len(...)` aggregate (the
/// sink owner's aggregate rule), then the oracle shape (declaration order of
/// `PythonOracleShape`: exact before boundary before exception ...), then the
/// later source line, then the text.
///
/// The source line is a source identity, not traversal order: the extractor
/// visits `with` items before their body and handlers after it, while the
/// line is fixed by the source. Equal candidates that remain at that point
/// share strength, family preference, aggregate class and shape, so their
/// semantic result (kind, strength, shape) does not depend on which one is shown;
/// preferring the later line keeps the pre-#5572 projection for them.
fn selection_order(
    left: &PythonAssertion,
    right: &PythonAssertion,
    focus: Option<&PythonAssertionFocus>,
) -> Ordering {
    let preference = |assertion: &PythonAssertion| {
        focus.map_or(0, |focus| focus.preference(assertion.oracle_shape))
    };
    let sink_relevance =
        |assertion: &PythonAssertion| focus.map_or(1, |focus| focus.sink_relevance(assertion));
    let observes_whole_value =
        |assertion: &PythonAssertion| !oracle_is_pure_len_aggregate(&assertion.text, "");
    sink_relevance(right)
        .cmp(&sink_relevance(left))
        .then_with(|| {
            right
                .oracle_strength
                .rank()
                .cmp(&left.oracle_strength.rank())
        })
        .then_with(|| preference(right).cmp(&preference(left)))
        .then_with(|| observes_whole_value(right).cmp(&observes_whole_value(left)))
        .then_with(|| left.oracle_shape.cmp(&right.oracle_shape))
        .then_with(|| right.line.cmp(&left.line))
        .then_with(|| left.text.cmp(&right.text))
}
