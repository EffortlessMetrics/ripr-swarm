//! Closed allow-list of non-comparison guard forms for the guarded-arm gate
//! (RIPR-SPEC-0260, "Understood guard forms").
//!
//! `guard_activation.rs` evaluates `left <op> right` comparisons. A changed
//! line is just as unreached when the guard is `if x is None:`, `if flag:`,
//! `if not items:`, `if kind in ("a", "b"):`, `if isinstance(x, str):` or a
//! `for item in items:` loop over an empty literal, and a strong exact-value
//! oracle passes either way. This reader evaluates exactly those forms
//! against the literal arguments a strong related call binds:
//!
//! - `NAME is None` / `NAME is not None`;
//! - truthiness of a bare `NAME`, and `not` over any form below;
//! - `NAME in <literal display>` / `NAME not in <literal display>`;
//! - `isinstance(NAME, int | float | str | bool)` or a tuple of those, while
//!   the builtins are not rebound. `bytes`, `bytearray`, `complex`, `list`,
//!   `tuple`, `dict`, `set` and `frozenset` are read too: a scalar literal is
//!   an instance of none of them;
//! - `len(NAME) > 0`, which is how a `for ... in NAME:` header reads, and
//!   `len(NAME) <op> N` for a non-negative integer literal `N` (#17965);
//! - a top-level `or` of conjunctions of the forms above (#17965): false
//!   when every operand is provably false, true at the first provably true
//!   operand when every operand before it was readable.
//!
//! `loop_element_guard.rs` reads the same forms on the element of a loop over
//! a literal argument (#11739).
//!
//! Like the comparison reader it only ever EXCLUDES a row, so everything it
//! cannot read (a computed operand, a non-literal binding, a rebound
//! name, a container the owner may have changed, any other shape) answers
//! `None` and keeps the existing verdict. An `except` arm is not a guard this
//! reader can evaluate: whether a test raises is not a literal input.

use super::PythonOwner;
use super::arm_activation::{ScalarKind, builtin_names_intact, scalar_kind};
use super::boundary::{
    CallRow, PARAMETRIZE_ROW_MARKER, canonical_decimal, literal_elements, resolve_operand,
};
use super::guard_activation::{
    compare_literal_values, condition_holds, conjunct_can_rebind, keyword_outside_quotes,
    parameter_rebound_before,
};
use super::module_constants::{PythonModuleConstant, mentions_identifier};

/// Whether one guarding condition holds for one call row, reading the
/// comparison forms of [`condition_holds`] plus the closed atom list above.
/// `Some(false)` provably excludes the row; `None` never does.
pub(super) fn guard_condition_holds(
    owner: &PythonOwner,
    condition: &str,
    condition_line: usize,
    row: &CallRow,
    constants: &[PythonModuleConstant],
    owner_source: &str,
) -> Option<bool> {
    // A conditional expression changes when the whole condition is true, so
    // it is refused before any conjunct is read.
    if ["if", "else"]
        .iter()
        .any(|keyword| keyword_outside_quotes(condition, keyword))
    {
        return None;
    }
    if !keyword_outside_quotes(condition, "or") {
        return conjunction_holds(
            owner,
            condition,
            condition_line,
            row,
            constants,
            owner_source,
        );
    }
    // `or` binds looser than `and`, so the condition is a disjunction of
    // conjunctions. An `or` left inside an operand sits in brackets, where
    // this split does not reach; such a condition is refused whole. So is one
    // holding a call or walrus, which can change what a later operand reads.
    let disjuncts = split_top_level(condition, " or ");
    if disjuncts.len() < 2 {
        // Every `or` sits inside a bracketed operand, so the condition is a
        // conjunction whose grouped operands are read on their own (#17965).
        return conjunction_holds(
            owner,
            condition,
            condition_line,
            row,
            constants,
            owner_source,
        );
    }
    if disjuncts.iter().any(|disjunct| {
        keyword_outside_quotes(disjunct, "or")
            || split_top_level(disjunct, " and ")
                .iter()
                .any(|conjunct| conjunct_can_rebind(conjunct))
    }) {
        return None;
    }
    for disjunct in disjuncts {
        // An unreadable operand ends the read: it may hold, and it may raise
        // before a later operand is evaluated.
        if conjunction_holds(
            owner,
            disjunct.trim(),
            condition_line,
            row,
            constants,
            owner_source,
        )? {
            return Some(true);
        }
    }
    Some(false)
}

/// The truth value of `condition` when every operand Python evaluates on the
/// way to it has one. An operand `reads` cannot read may raise, so it settles
/// nothing unless an operand before it already did.
pub(super) fn holds_in_order(
    condition: &str,
    reads: &dyn Fn(&str) -> Option<bool>,
) -> Option<bool> {
    let operand_holds = |operand: &str| {
        let (negated, inner) = match operand.strip_prefix("not ") {
            Some(rest) => (true, rest.trim()),
            None => (false, operand),
        };
        match whole_group(inner) {
            Some(group) => holds_in_order(group, reads).map(|holds| holds != negated),
            None => reads(operand),
        }
    };
    for disjunct in split_top_level(condition, " or ") {
        let mut every = true;
        for conjunct in split_top_level(disjunct, " and ") {
            if !operand_holds(conjunct.trim())? {
                every = false;
                break;
            }
        }
        if every {
            return Some(true);
        }
    }
    Some(false)
}

/// [`guard_condition_holds`] for a condition without a top-level `or`.
fn conjunction_holds(
    owner: &PythonOwner,
    condition: &str,
    condition_line: usize,
    row: &CallRow,
    constants: &[PythonModuleConstant],
    owner_source: &str,
) -> Option<bool> {
    let conjuncts = split_top_level(condition, " and ");
    // A call or walrus can mutate a parameter used by another conjunct, so a
    // partial truth value cannot exclude the row (#14273). The two call-shaped
    // atoms above are evaluated explicitly and do not discard that fact.
    let reader = Reader {
        owner,
        condition_line,
        row,
        constants,
        owner_source,
    };
    if let Some(first_call) = conjuncts
        .iter()
        .position(|conjunct| conjunct_can_rebind(conjunct))
    {
        // Python evaluates the operands in order and stops at the first false
        // one. An operand ahead of the first call or walrus is read with its
        // call-time values, so a false one there still excludes the row; a
        // true or unread one leaves the condition to the call (#17965).
        return conjuncts[..first_call]
            .iter()
            .any(|conjunct| reader.conjunct(conjunct.trim()) == Some(false))
            .then_some(false);
    }
    if conjuncts.iter().all(|conjunct| {
        let conjunct = conjunct.trim();
        // Plain comparisons keep the existing reader unchanged.
        reader.atom(conjunct).is_none()
            && whole_group(conjunct).is_none()
            && !conjunct.starts_with("not ")
            && !keyword_outside_quotes(conjunct, "not")
    }) {
        return condition_holds(
            condition,
            condition_line,
            row,
            constants,
            owner_source,
            owner.start_line,
        );
    }
    // One false conjunct makes the conjunction false whatever an unreadable
    // one says (#11889), so keep reading past it.
    let mut unreadable = false;
    for conjunct in conjuncts {
        match reader.conjunct(conjunct.trim()) {
            Some(true) => {}
            Some(false) => return Some(false),
            None => unreadable = true,
        }
    }
    (!unreadable).then_some(true)
}

/// The literal a call row binds to a parameter, as the reader above sees it
/// at `line`: a scalar, or the scalar elements of a container display.
pub(super) enum RowSubject {
    Scalar(String),
    Sequence(Vec<String>),
}

/// `None` when the row does not bind `name` readably at `line`.
pub(super) fn row_subject(
    owner: &PythonOwner,
    name: &str,
    line: usize,
    row: &CallRow,
    constants: &[PythonModuleConstant],
    owner_source: &str,
) -> Option<RowSubject> {
    let reader = Reader {
        owner,
        condition_line: line,
        row,
        constants,
        owner_source,
    };
    if reader.stable(name)
        && let Some(elements) = reader.elements(name)
    {
        return Some(RowSubject::Sequence(elements.clone()));
    }
    reader.scalar(name).map(RowSubject::Scalar)
}

struct Reader<'a> {
    owner: &'a PythonOwner,
    condition_line: usize,
    row: &'a CallRow,
    constants: &'a [PythonModuleConstant],
    owner_source: &'a str,
}

impl Reader<'_> {
    /// One `and` conjunct: an atom, `not` over an atom, or a plain comparison.
    fn conjunct(&self, text: &str) -> Option<bool> {
        if let Some(inner) = text.strip_prefix("not ") {
            let inner = inner.trim();
            if let Some(value) = self.atom(inner) {
                return value.map(|value| !value);
            }
            // `not` binds looser than a comparison and tighter than `and` /
            // `or`, so what follows it in one conjunct is a single operand: a
            // comparison, a group or another `not` (#17965).
            return self.conjunct(inner).map(|value| !value);
        }
        if let Some(inner) = whole_group(text) {
            return guard_condition_holds(
                self.owner,
                inner,
                self.condition_line,
                self.row,
                self.constants,
                self.owner_source,
            );
        }
        if let Some(value) = self.atom(text) {
            return value;
        }
        if keyword_outside_quotes(text, "not") {
            return None;
        }
        condition_holds(
            text,
            self.condition_line,
            self.row,
            self.constants,
            self.owner_source,
            self.owner.start_line,
        )
    }

    /// `None` when `text` is not one of the allow-listed atoms; `Some(None)`
    /// when it is one but this row does not bind it readably.
    fn atom(&self, text: &str) -> Option<Option<bool>> {
        if let Some(rest) = text.strip_prefix("isinstance(") {
            let inner = rest.strip_suffix(')')?;
            return Some(self.isinstance(inner));
        }
        if let Some(rest) = text.strip_prefix("len(") {
            if let Some(name) = rest.strip_suffix(") > 0") {
                // A loop header's non-emptiness test arrives in this spelling
                // too and calls nothing, but a real `len(x) > 0` calls
                // whatever `len` names; the two are not told apart here, so
                // a shadowed `len` leaves both unread.
                if !builtin_names_intact(self.owner, self.owner_source, &["len"]) {
                    return Some(None);
                }
                return Some(self.non_empty(name.trim()));
            }
            let (name, comparison) = rest.split_once(')')?;
            return Some(self.length_comparison(name.trim(), comparison.trim()));
        }
        if let Some(affix) = super::str_affix_guard::affix_atom(text) {
            // `scalar` reads a binding the owner leaves alone; a value that
            // is not a plain string leaves the atom unread.
            return Some(
                self.scalar(affix.name)
                    .and_then(|value| affix.holds(&value)),
            );
        }
        for (needle, negated, is_identity) in [
            (" is not ", true, true),
            (" is ", false, true),
            (" not in ", true, false),
            (" in ", false, false),
        ] {
            if let Some(position) = find_top_level(text, needle) {
                let (left, right) = (
                    text[..position].trim(),
                    text[position + needle.len()..].trim(),
                );
                return Some(if is_identity {
                    self.is_none(left, right).map(|value| value != negated)
                } else {
                    self.membership(left, right).map(|value| value != negated)
                });
            }
        }
        is_plain_name(text).then(|| self.truthiness(text))
    }

    /// The name must be an owner-parameter binding the owner leaves alone.
    fn stable(&self, name: &str) -> bool {
        is_plain_name(name)
            && !parameter_rebound_before(
                self.owner_source,
                self.owner.start_line,
                self.condition_line,
                name,
            )
    }

    /// The literal elements bound to `name` when it is a container display.
    fn elements(&self, name: &str) -> Option<&Vec<String>> {
        if self.row.bindings.contains_key(name) {
            return None;
        }
        // A parametrized container is one object the test body may grow or
        // shrink before the call, so only a display the call spells is read.
        if self.row.text.contains(PARAMETRIZE_ROW_MARKER) {
            return None;
        }
        let elements = self.row.elements.get(name)?;
        (!self.container_may_change(name)).then_some(elements)
    }

    /// Whether the owner could change a container before the guard: any
    /// earlier mention other than a pure condition test may mutate it.
    fn container_may_change(&self, name: &str) -> bool {
        let lines: Vec<&str> = self.owner_source.lines().collect();
        // `start_line` is 1-based, so as a 0-based index it is already the
        // line after the `def` line; the signature is the line before it.
        let start = self.owner.start_line.saturating_sub(1);
        let Some(header_end) = (start..lines.len()).find(|index| {
            lines[*index]
                .split('#')
                .next()
                .is_some_and(|code| code.trim_end().ends_with(':'))
        }) else {
            return true;
        };
        let loop_enclosed = lines
            .get(start..self.condition_line)
            .unwrap_or(&[])
            .iter()
            .any(|raw| {
                let trimmed = raw.trim_start();
                (trimmed.starts_with("for ") || trimmed.starts_with("while "))
                    && raw.len() - trimmed.len()
                        < lines
                            .get(self.condition_line)
                            .map_or(0, |guard| guard.len() - guard.trim_start().len())
            });
        let end = if loop_enclosed {
            lines.len()
        } else {
            self.condition_line
        };
        (header_end + 1..end).any(|index| {
            let trimmed = lines[index].trim();
            index != self.condition_line
                && mentions_identifier(trimmed, name)
                && !pure_condition_mention(trimmed, name)
        })
    }

    fn scalar(&self, name: &str) -> Option<String> {
        if !self.stable(name) || self.row.elements.contains_key(name) {
            return None;
        }
        // An owner parameter shadows a same-named module constant, so its
        // value is the call row's binding or nothing.
        let value = if self
            .owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == name)
        {
            self.row.bindings.get(name)?.value.clone()
        } else {
            resolve_operand(name, self.row, self.constants)?
        };
        scalar_kind(&value)?;
        Some(value)
    }

    fn is_none(&self, left: &str, right: &str) -> Option<bool> {
        if right != "None" || !self.stable(left) {
            return None;
        }
        if self.elements(left).is_some() {
            return Some(false);
        }
        Some(self.scalar(left)? == "None")
    }

    fn truthiness(&self, name: &str) -> Option<bool> {
        if !self.stable(name) {
            return None;
        }
        if let Some(elements) = self.elements(name) {
            return Some(!elements.is_empty());
        }
        let value = self.scalar(name)?;
        match value.as_str() {
            "None" | "False" => return Some(false),
            "True" => return Some(true),
            _ => {}
        }
        match scalar_kind(&value)? {
            ScalarKind::Str => {
                // A backslash can spell an empty continuation, so only an
                // escape-free string is read.
                let body = &value[1..value.len() - 1];
                (!body.contains('\\')).then_some(!body.is_empty())
            }
            ScalarKind::Int | ScalarKind::Float => {
                canonical_decimal(&value).map(|number| number != "0")
            }
            ScalarKind::None | ScalarKind::Bool => None,
        }
    }

    /// Whether a `for ... in NAME:` header enters its body: the literal
    /// display holds an element, or the string is non-empty.
    fn non_empty(&self, name: &str) -> Option<bool> {
        if !self.stable(name) {
            return None;
        }
        if let Some(elements) = self.elements(name) {
            return Some(!elements.is_empty());
        }
        let value = self.scalar(name)?;
        if scalar_kind(&value)? != ScalarKind::Str || value.contains('\\') {
            return None;
        }
        Some(value.len() > 2)
    }

    /// `len(NAME) <op> N` for a literal display or an escape-free string
    /// bound to `NAME` and a non-negative integer literal `N`.
    fn length_comparison(&self, name: &str, comparison: &str) -> Option<bool> {
        let (operator, bound) = ["==", "!=", "<=", ">=", "<", ">"]
            .iter()
            .find_map(|operator| Some((*operator, comparison.strip_prefix(operator)?)))?;
        // A decimal literal, with Python's single `_` between digits
        // (`1_024`).
        let bound = bound.trim();
        if bound.starts_with('_') || bound.ends_with('_') || bound.contains("__") {
            return None;
        }
        let bound = bound.replace('_', "");
        if bound.is_empty() || bound.len() > 9 || !bound.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let bound: usize = bound.parse().ok()?;
        if !self.stable(name) || !builtin_names_intact(self.owner, self.owner_source, &["len"]) {
            return None;
        }
        let length = match self.elements(name) {
            // A set display drops equal elements, so the count stands only
            // when the elements are provably distinct.
            Some(elements) => {
                let mut seen: Vec<String> = Vec::with_capacity(elements.len());
                for element in elements {
                    let key = match scalar_kind(element)? {
                        ScalarKind::Str => format!("s{}", &element[1..element.len() - 1]),
                        ScalarKind::Int => format!("i{}", canonical_decimal(element)?),
                        _ if elements.len() == 1 => String::new(),
                        _ => return None,
                    };
                    if seen.contains(&key) {
                        return None;
                    }
                    seen.push(key);
                }
                elements.len()
            }
            None => {
                let value = self.scalar(name)?;
                if scalar_kind(&value)? != ScalarKind::Str {
                    return None;
                }
                value.get(1..value.len().checked_sub(1)?)?.chars().count()
            }
        };
        Some(match operator {
            "==" => length == bound,
            "!=" => length != bound,
            "<=" => length <= bound,
            ">=" => length >= bound,
            "<" => length < bound,
            _ => length > bound,
        })
    }

    fn membership(&self, left: &str, right: &str) -> Option<bool> {
        let value = self.scalar(left)?;
        let members = literal_display(right)?;
        let mut any_unknown = false;
        for member in &members {
            scalar_kind(member)?;
            match compare_literal_values(&value, "==", member) {
                Some(true) => return Some(true),
                Some(false) => {}
                None => any_unknown = true,
            }
        }
        (!any_unknown).then_some(false)
    }

    fn isinstance(&self, arguments: &str) -> Option<bool> {
        let parts = split_top_level(arguments, ",");
        let [subject, classes] = parts.as_slice() else {
            return None;
        };
        let subject = subject.trim();
        // A list, tuple, set or dict display is an instance of none of the
        // scalar classes, whatever its elements are and whether or not the
        // owner later mutates it; only a rebinding (`stable`) could change
        // its type before the guard (#17393).
        let kind = if self.container_display(subject) {
            None
        } else {
            Some(scalar_kind(&self.scalar(subject)?)?)
        };
        let classes = classes.trim();
        let names: Vec<&str> = match classes.strip_prefix('(') {
            Some(tuple) => tuple.strip_suffix(')')?.split(',').map(str::trim).collect(),
            None => vec![classes],
        };
        let names: Vec<&str> = names.into_iter().filter(|name| !name.is_empty()).collect();
        // Only the names this guard reads must still be the builtins: a
        // `-> list` annotation elsewhere says nothing about `str`.
        let mut read = vec!["isinstance"];
        read.extend(names.iter().copied());
        if !builtin_names_intact(self.owner, self.owner_source, &read) {
            return None;
        }
        let mut matched = false;
        for name in names {
            let Some(kind) = kind else {
                // Which container class a display belongs to is not read
                // here, so only the classes no display belongs to are
                // answered.
                match name {
                    "int" | "float" | "str" | "bool" | "bytes" | "bytearray" | "complex" => {
                        continue;
                    }
                    _ => return None,
                }
            };
            matched |= match name {
                "int" => matches!(kind, ScalarKind::Int | ScalarKind::Bool),
                "float" => kind == ScalarKind::Float,
                "str" => kind == ScalarKind::Str,
                "bool" => kind == ScalarKind::Bool,
                // No scalar literal this reader binds is one of these.
                "bytes" | "bytearray" | "complex" | "list" | "tuple" | "dict" | "set"
                | "frozenset" => false,
                _ => return None,
            };
        }
        Some(matched)
    }

    /// Whether this row binds the owner parameter `name` to a literal list,
    /// tuple, set or dict display.
    fn container_display(&self, name: &str) -> bool {
        self.stable(name)
            && self
                .owner
                .parameters
                .iter()
                .any(|parameter| parameter.name == name)
            && !self.row.bindings.contains_key(name)
            && (self.row.elements.contains_key(name) || self.row.dict_keys.contains_key(name))
    }
}

/// A line that only tests the container (`if not items:`, `if items is
/// None:`, `if len(items) > 3:`, `if items:`) cannot change it.
fn pure_condition_mention(trimmed: &str, name: &str) -> bool {
    let Some(condition) = ["if ", "elif "]
        .iter()
        .find_map(|keyword| trimmed.strip_prefix(keyword))
        .and_then(|rest| rest.trim_end().strip_suffix(':'))
    else {
        return false;
    };
    let mut rest = condition.trim().to_string();
    for form in [
        format!("len({name})"),
        format!("{name} is not None"),
        format!("{name} is None"),
        format!("not {name}"),
    ] {
        rest = strip_standalone_form(&rest, &form);
    }
    rest.trim() == name || !mentions_identifier(&rest, name)
}

/// Removes occurrences of `form` from `text` only when they stand alone: not
/// part of a longer identifier and not followed by an attribute access,
/// subscript or call (`.`, `[`, `(`) that could mutate the value
/// (`not items.pop()` is not a pure test of `items`).
fn strip_standalone_form(text: &str, form: &str) -> String {
    let is_ident_char = |c: char| crate::analysis::is_name_letter(c) || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    while let Some(offset) = text[cursor..].find(form) {
        let start = cursor + offset;
        let end = start + form.len();
        let before_ok = text[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !is_ident_char(c));
        let after_ok = text[end..]
            .chars()
            .next()
            .is_none_or(|c| !(is_ident_char(c) || matches!(c, '.' | '[' | '(')));
        out.push_str(&text[cursor..start]);
        if before_ok && after_ok {
            out.push(' ');
        } else {
            out.push_str(form);
        }
        cursor = end;
    }
    out.push_str(&text[cursor..]);
    out
}

fn is_plain_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && chars.all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
        && !matches!(
            text,
            "None" | "True" | "False" | "not" | "and" | "or" | "in" | "is" | "lambda" | "await"
        )
}

/// The scalar literals of a list, set or multi-element tuple display. A
/// dict display, a parenthesized scalar and any computed element are refused.
fn literal_display(text: &str) -> Option<Vec<String>> {
    let text = text.trim();
    if text.contains(':') || text.contains('*') {
        return None;
    }
    let inner = text.get(1..text.len().checked_sub(1)?)?;
    if text.starts_with('(') && !inner.trim().is_empty() && !inner.contains(',') {
        return None;
    }
    literal_elements(text)
}

/// The inside of `text` when one pair of parentheses encloses all of it and
/// the pair groups a single expression: `(a or b)`, not `(a) or (b)`, a tuple,
/// an empty pair, a generator expression or a lambda.
fn whole_group(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('(')?.strip_suffix(')')?;
    let bytes = inner.as_bytes();
    let mut quote: Option<u8> = None;
    let mut depth = 0usize;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(active) = quote {
            if byte == b'\\' {
                index += 2;
                continue;
            }
            if byte == active {
                quote = None;
            }
            index += 1;
            continue;
        }
        match byte {
            b'\'' | b'"' => quote = Some(byte),
            b'(' | b'[' | b'{' => depth += 1,
            // The opening parenthesis closed before the end of the text.
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            b',' if depth == 0 => return None,
            _ => {}
        }
        index += 1;
    }
    let inner = inner.trim();
    if quote.is_some()
        || depth != 0
        || inner.is_empty()
        || ["for", "lambda", "await", "yield"]
            .iter()
            .any(|keyword| keyword_outside_quotes(inner, keyword))
    {
        return None;
    }
    Some(inner)
}

/// Splits `text` at every top-level occurrence of `separator`, outside quotes
/// and brackets.
pub(super) fn split_top_level<'a>(text: &'a str, separator: &str) -> Vec<&'a str> {
    let mut parts = Vec::new();
    let mut last = 0;
    let mut position = 0;
    while let Some(found) = find_top_level(&text[position..], separator) {
        let at = position + found;
        parts.push(&text[last..at]);
        last = at + separator.len();
        position = last;
    }
    parts.push(&text[last..]);
    parts
}

/// The byte offset of the first top-level occurrence of `needle`.
fn find_top_level(text: &str, needle: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote: Option<u8> = None;
    let mut depth = 0usize;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(active) = quote {
            if byte == b'\\' {
                index += 2;
                continue;
            }
            if byte == active {
                quote = None;
            }
            index += 1;
            continue;
        }
        match byte {
            b'\'' | b'"' => quote = Some(byte),
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && quote.is_none() && bytes[index..].starts_with(needle.as_bytes()) {
            return Some(index);
        }
        index += 1;
    }
    None
}
