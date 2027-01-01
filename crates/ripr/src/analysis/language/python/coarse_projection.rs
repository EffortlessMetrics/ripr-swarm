//! Coarse-projection detection for owner calls inside an assertion
//! (RIPR-SPEC-0238 rule 30).
//!
//! `assertEqual(f(2) is None, False)`, `assertEqual(f(2) > 0, True)`,
//! `assert price(3) % 3 == 0`, `assertEqual(f(2).__class__.__name__, 'int')`
//! and `assertEqual(len(str(f(2))), 1)` compare with `==` and so look like
//! exact-value oracles, but what they compare is a coarse property of the
//! owner's result (its nullness, sign, residue, class name or length), which
//! the changed value usually shares with the old one. A projection that the
//! edit leaves unchanged cannot notice the edit, so the assertion earns no
//! `exposed` credit; the owner stays `weakly_exposed`.
//!
//! The rule refuses credit only when the assertion calls the owner and every
//! such call sits under a coarse projection. A direct operand, or an owner
//! call that also appears bare elsewhere in the assertion, keeps its verdict.
//! `len(...)` over an owner result is coarse only through a closed allow-list:
//! `len(str|repr(<owner mention>))` measures text, and `len(<owner call>)`
//! (optionally wrapped in `list`/`tuple`/`sorted`/`reversed`) counts elements
//! that a changed `yield` or comprehension element (`element_only_change`)
//! leaves as they were. Any other shape (`len(",".join(..))`, `len(f(3)[0])`,
//! `len(f(3).attr)`, `len(set(..))`) can change length and keeps its verdict.
//! `list`/`tuple`/`sorted`/`set`/`frozenset` over an owner call discard the
//! result's container type, so they are coarse for an edit that changes only
//! that type (`container_type_only_change`: `seq[-n:]` to `tuple(seq[-n:])`,
//! `[a, b]` to `(a, b)`); `list(tail(2, xs)) == [2, 1]` passes either way
//! (#17642).
//! Only the operands of a top-level `assert` (or the sole argument of
//! `assertTrue`/`assertFalse`) are the asserted values; a comparison there
//! is a genuine pin. A comparison passed as a value (`assertEqual(f(2) > 0,
//! True)`) is a coarse projection. `%` with a string left operand is string
//! formatting, not a remainder.

mod element_edit;
mod template_case;

use self::element_edit::{ElementEdit, PassedValues};
use super::source_facts::parse_module_result;
use super::{expr_full_name, source_utils::text_for_range};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// Wrappers that re-materialize their one argument keeping every element, so
/// the count equals the count of the wrapped owner result. `set` and
/// `frozenset` are deliberately absent: they dedupe, so an element-only edit
/// can change the count.
const MATERIALIZERS: &[&str] = &["list", "tuple", "sorted", "reversed"];

/// Whether the edit from `old` to `new` replaces only the element expression
/// of a `yield` or a comprehension, so the number of produced elements is
/// unchanged. `false` when the old line is unknown.
pub(super) fn element_only_change(old: Option<&str>, new: &str) -> bool {
    let Some(old) = old else {
        return false;
    };
    let (old, new) = (old.trim(), new.trim());
    if old == new {
        return false;
    }
    let plain_yield = |line: &str| {
        line.strip_prefix("yield ")
            .is_some_and(|rest| !rest.starts_with("from "))
    };
    if plain_yield(old) && plain_yield(new) {
        return true;
    }
    // A comprehension whose `for`/`if` clauses are untouched.
    match (old.find(" for "), new.find(" for ")) {
        (Some(old_at), Some(new_at)) => {
            old[old_at..] == new[new_at..]
                && old[..old_at].contains(['[', '(', '{'])
                && new[..new_at].contains(['[', '(', '{'])
        }
        _ => false,
    }
}

/// What the edit from the old line to the new line changed, as far as the
/// value-collapsing wrappers of rule 30 can tell. Every field is `false` when
/// the old line is unknown, so an unknown edit never earns a collapse.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct EditShape {
    /// Only a `yield`/comprehension element changed (see [`element_only_change`]).
    pub(super) element_only: bool,
    /// The top-level elements of one list/tuple/set display are the same
    /// expressions in another order and nothing else on the line changed, so
    /// `sorted(..)` reads both alike.
    pub(super) reorder_only: bool,
    /// As `reorder_only`, but elements may also be repeated or dropped while
    /// the distinct elements stay, so `set(..)` / `frozenset(..)` read both
    /// alike.
    pub(super) multiplicity_only: bool,
    /// As `reorder_only`, and no element's value is a set or dict display, so
    /// `sorted(..)` puts both versions' elements in one order. Sets order by
    /// subset, so `sorted([{2}, {1}])` keeps the input order (#19496).
    pub(super) sort_hides_reorder: bool,
    /// Only the order of the returned elements changed, by a call or a
    /// `[::-1]` around them (see [`OrderOnly`]). Read with the owner's
    /// source, so [`EditShape::of`] leaves it `None`.
    pub(super) order_only: Option<OrderOnly>,
    /// The lines differ only in the letter case of string-literal text (or in
    /// which case folder is called), so `.lower()`-style wrappers read both
    /// alike.
    pub(super) case_only: bool,
    /// Both lines are one string literal (optionally returned or yielded)
    /// that differ only in leading and trailing whitespace of the text.
    pub(super) whitespace_only: bool,
    /// As `whitespace_only`, and only the leading whitespace differs.
    pub(super) leading_whitespace_only: bool,
    /// As `whitespace_only`, and only the trailing whitespace differs.
    pub(super) trailing_whitespace_only: bool,
    /// Only the container type of the returned value changed (see
    /// [`container_type_only_change`]).
    pub(super) container_type_only: bool,
    /// Where inside the returned value the edit sits (see [`ElementEdit`]).
    pub(super) element: Option<ElementEdit>,
    /// The changed line is a condition that only chooses between same-length
    /// returned list literals (#20316). Read from the owner's source, so
    /// [`EditShape::of`] leaves it `None`.
    pub(super) chosen_lists: Option<super::chosen_return_lists::ChosenLists>,
}

impl EditShape {
    pub(super) fn of(old: Option<&str>, new: &str) -> Self {
        let element_only = element_only_change(old, new);
        let Some(old) = old else {
            return Self::default();
        };
        let (old, new) = (old.trim(), new.trim());
        if old == new {
            return Self::default();
        }
        let (reorder_only, multiplicity_only, totally_ordered) = display_edit(old, new);
        let (whitespace_only, leading_whitespace_only, trailing_whitespace_only) =
            whitespace_edit(old, new);
        Self {
            element_only,
            reorder_only,
            multiplicity_only,
            sort_hides_reorder: reorder_only && totally_ordered,
            order_only: None,
            // Only literal text may change case. Swapping one case method
            // for another (`.lower()` to `.casefold()`) is a code edit: the
            // two disagree on text such as `ß`, so no folder hides it.
            case_only: (fold_case(old) == fold_case(new)
                && case_folds_the_value(old)
                && case_folds_the_value(new))
                || template_case::template_case_only(old, new),
            whitespace_only,
            leading_whitespace_only,
            trailing_whitespace_only,
            container_type_only: container_type_only_change(old, new),
            element: ElementEdit::of(old, new),
            chosen_lists: None,
        }
    }
}

/// Wrappers whose result does not depend on whether their one argument is a
/// list, a tuple or another iterable of the same elements in the same order.
const TYPE_NORMALIZERS: &[&str] = &["list", "tuple", "sorted", "set", "frozenset"];

/// Order-preserving conversions an edit may add, remove or swap around a
/// returned value without changing its elements. `set`, `frozenset` and
/// `sorted` are absent: they dedupe or reorder.
const ORDER_PRESERVING_CONVERSIONS: &[&str] = &["list", "tuple"];

/// Whether the edit from `old` to `new` changes only the container type of
/// the whole returned value: it adds, removes or swaps one `list(...)` /
/// `tuple(...)` around the value, or turns a `[...]` display into a `(...)`
/// display or back (#17642). A conversion of a part of the value
/// (`list(x) + [1]`, `list(x)[0]`) or of a local is not read, since the code
/// around it may depend on the type, and neither is a `yield`, whose value is
/// an element of the result and keeps its type through the wrapper.
fn container_type_only_change(old: &str, new: &str) -> bool {
    let (Some(old), Some(new)) = (old.strip_prefix("return "), new.strip_prefix("return ")) else {
        return false;
    };
    let (old, new) = (old.trim(), new.trim());
    old != new
        && (display_kind_swap(old, new)
            || match (converted_value(old), converted_value(new)) {
                (Some(old), Some(new)) => old == new,
                (Some(inner), None) => inner == new,
                (None, Some(inner)) => inner == old,
                (None, None) => false,
            })
}

/// The one argument of a `list(...)` / `tuple(...)` call that is the whole of
/// `value`.
fn converted_value(value: &str) -> Option<&str> {
    let open = ORDER_PRESERVING_CONVERSIONS.iter().find_map(|name| {
        value
            .strip_prefix(name)
            .is_some_and(|rest| rest.starts_with('('))
            .then_some(name.len())
    })?;
    let inner = whole_bracket(value, open)?;
    (super::no_behavior::split_top_level_args(inner).len() == 1).then_some(inner)
}

/// Whether one value is a `[...]` display and the other the `(...)` display of
/// the same elements, with at least one top-level comma: `(x)` is a
/// parenthesised value, not a tuple.
fn display_kind_swap(old: &str, new: &str) -> bool {
    let (list, tuple) = if old.starts_with('[') {
        (old, new)
    } else {
        (new, old)
    };
    list.starts_with('[')
        && tuple.starts_with('(')
        && whole_bracket(list, 0)
            .zip(whole_bracket(tuple, 0))
            .is_some_and(|(list, tuple)| {
                list == tuple && super::no_behavior::split_top_level_args(list).len() > 1
            })
}

/// The non-empty text inside the bracket at `open` when it closes at the end
/// of `value`.
fn whole_bracket(value: &str, open: usize) -> Option<&str> {
    let close = open + matching_close(&value[open..])?;
    (close + 1 == value.len())
        .then(|| value[open + 1..close].trim())
        .filter(|inner| !inner.is_empty())
}

/// One piece of a line: code, or the text between a pair of quotes.
enum Segment {
    Code(String),
    Literal(String),
}

/// The line split into code and string-literal text. The quote marks stay in
/// the code pieces.
fn segments(line: &str) -> Vec<Segment> {
    let mut out = Vec::new();
    let (mut code, mut text) = (String::new(), String::new());
    let mut quote: Option<char> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match quote {
            None => {
                code.push(c);
                if c == '"' || c == '\'' {
                    quote = Some(c);
                    out.push(Segment::Code(std::mem::take(&mut code)));
                }
            }
            Some(q) if c == q => {
                out.push(Segment::Literal(std::mem::take(&mut text)));
                code.push(c);
                quote = None;
            }
            Some(_) => {
                text.push(c);
                if c == '\\'
                    && let Some(next) = chars.next()
                {
                    text.push(next);
                }
            }
        }
    }
    out.push(if quote.is_some() {
        Segment::Literal(text)
    } else {
        Segment::Code(code)
    });
    out
}

/// Whether every string literal on `line` is (part of) the returned or
/// yielded text itself: no literal sits in a subscript (`d['Key']`), a call
/// argument (`s.replace('A', 'x')`) or an f-string field, where changing its
/// case changes what the code does rather than the case of the result.
/// Case-folding method calls (`.title()`) are allowed. A `%` operator is
/// not: the literal may be a format string whose specs change meaning with
/// case.
fn case_folds_the_value(line: &str) -> bool {
    let Some(value) = ["return ", "yield "]
        .iter()
        .find_map(|keyword| line.strip_prefix(keyword))
    else {
        return false;
    };
    segments(value).into_iter().all(|segment| match segment {
        Segment::Literal(_) => true,
        Segment::Code(code) => {
            let code = CASE_METHODS.iter().fold(code, |code, method| {
                code.replace(&format!(".{method}()"), "")
            });
            let prefixed = code
                .strip_suffix(['"', '\''])
                .and_then(|before| before.chars().next_back())
                .is_some_and(|c| crate::analysis::is_name_letter(c) || c == '_');
            // `'%s-a' % x` to `'%S-A' % x` changes a format spec, not the
            // case of the result (`%S` raises), so no `%` operator may sit on
            // the line (#19496).
            !prefixed && !code.contains(['[', ']', '(', ')', '{', '}', '%'])
        }
    })
}

/// `line` with ASCII case folded inside string literals. Code is kept as
/// written, and non-ASCII letters keep their case, since the case methods
/// disagree on them (`'ß'.upper()` is `'SS'`, `'ẞ'.upper()` is `'ẞ'`).
fn fold_case(line: &str) -> String {
    segments(line)
        .into_iter()
        .map(|segment| match segment {
            Segment::Code(code) => code,
            Segment::Literal(text) => format!("\u{1}{}\u{1}", text.to_ascii_lowercase()),
        })
        .collect()
}

/// `text` without the whitespace (spaces or `\n`, `\t`, `\r` escapes) at the
/// requested edges.
fn trim_text(text: &str, start: bool, end: bool) -> &str {
    let mut text = text;
    loop {
        let before = text;
        if start {
            text = text.trim_start();
            for escape in ["\\n", "\\t", "\\r"] {
                text = text.strip_prefix(escape).unwrap_or(text);
            }
        }
        if end {
            text = text.trim_end();
            for escape in ["\\n", "\\t", "\\r"] {
                text = text.strip_suffix(escape).unwrap_or(text);
            }
        }
        if text == before {
            return text;
        }
    }
}

/// The one string literal that differs between two lines whose other code is
/// identical, and which edges of the returned value it sits on.
struct EdgeLiteral {
    old_text: String,
    new_text: String,
    /// Its leading edge is the leading edge of the value.
    leads: bool,
    /// Its trailing edge is the trailing edge of the value.
    trails: bool,
}

/// `Some` when `old` and `new` are the same code around one string literal
/// whose text differs, that literal being the whole value behind
/// `return`/`yield`, or the first or last operand of a top-level `+`
/// concatenation there.
fn edge_literal(old: &str, new: &str) -> Option<EdgeLiteral> {
    let (old_parts, new_parts) = (segments(old), segments(new));
    if old_parts.len() != new_parts.len() || old_parts.len() % 2 == 0 {
        return None;
    }
    let mut differing = None;
    for (at, (o, n)) in old_parts.iter().zip(&new_parts).enumerate() {
        match (o, n) {
            (Segment::Code(a), Segment::Code(b)) if a == b => {}
            (Segment::Literal(a), Segment::Literal(b)) => {
                if a != b && differing.replace((at, a, b)).is_some() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    let (at, old_text, new_text) = differing?;
    let (Some(Segment::Code(open)), Some(Segment::Code(close)), Some(Segment::Code(head))) = (
        old_parts.get(at - 1),
        old_parts.get(at + 1),
        old_parts.first(),
    ) else {
        return None;
    };
    // Everything before this literal, and everything after it.
    let before = open.strip_suffix(['"', '\''])?.trim_end();
    let after = close.strip_prefix(['"', '\''])?.trim_start();
    let value_line = {
        let head = head.trim_start();
        head.starts_with("return ") || head.starts_with("yield ")
    };
    let plus = |text: &str| text.starts_with('+') && !text.starts_with("+=");
    // A concatenation operand sits on an edge of the value only when the
    // code around the literals is a plain chain of names joined by `+`: no
    // `or`/`if` fallback, call, subscript or other operator that could pick
    // another value or reshape the text.
    let plain_sum = old_parts
        .iter()
        .enumerate()
        .all(|(index, segment)| match segment {
            Segment::Literal(_) => true,
            Segment::Code(code) => {
                let code = if index == 0 {
                    let code = code.trim_start();
                    let Some(value) = ["return ", "yield "]
                        .iter()
                        .find_map(|keyword| code.strip_prefix(keyword))
                    else {
                        return false;
                    };
                    value
                } else {
                    code.trim_start_matches(['"', '\''])
                };
                let code = code.trim_end_matches(['"', '\'']);
                !code.chars().any(|c| {
                    !(crate::analysis::is_name_letter(c) || matches!(c, '_' | '.' | '+' | ' '))
                }) && !code.split([' ', '+', '.']).any(|word| {
                    matches!(
                        word,
                        "or" | "and" | "if" | "else" | "not" | "in" | "is" | "lambda" | "await"
                    )
                })
            }
        });
    let only_literal = at == 1 && matches!(before, "return" | "yield") && after.is_empty();
    let first_of_sum =
        value_line && plain_sum && at == 1 && matches!(before, "return" | "yield") && plus(after);
    let last_of_sum = value_line
        && plain_sum
        && at == old_parts.len() - 2
        && after.is_empty()
        && before
            .strip_suffix('+')
            .is_some_and(|rest| !rest.ends_with(['+', '=']));
    (only_literal || first_of_sum || last_of_sum).then(|| EdgeLiteral {
        old_text: old_text.clone(),
        new_text: new_text.clone(),
        leads: only_literal || first_of_sum,
        trails: only_literal || last_of_sum,
    })
}

/// Whether the edit changes only edge whitespace of one string literal at an
/// edge of the returned value: `(either edge, leading edge only, trailing
/// edge only)`. A literal that is only the first operand of a concatenation
/// has just its leading edge at the edge of the result, and one that is only
/// the last operand just its trailing edge.
fn whitespace_edit(old: &str, new: &str) -> (bool, bool, bool) {
    let Some(edge) = edge_literal(old, new) else {
        return (false, false, false);
    };
    // `'\\n'` is a backslash and an `n`, not a newline escape, so the
    // escape-aware trim below would misread it.
    if edge.old_text.contains("\\\\") || edge.new_text.contains("\\\\") {
        return (false, false, false);
    }
    let same = |start: bool, end: bool| {
        trim_text(&edge.old_text, start, end) == trim_text(&edge.new_text, start, end)
    };
    (
        same(edge.leads, edge.trails),
        edge.leads && same(true, false),
        edge.trails && same(false, true),
    )
}

/// A list, tuple or set display that is not nested in another bracket.
struct Display {
    open: usize,
    close: usize,
    elements: Vec<String>,
}

#[derive(PartialEq)]
enum Bracket {
    /// A call's argument list: transparent, a display inside is not nested.
    Call,
    /// A list, tuple, set or dict display, or a group.
    Display,
    /// A subscript.
    Subscript,
}

struct OpenBracket {
    at: usize,
    kind: Bracket,
    nested: bool,
    has_colon: bool,
    commas: Vec<usize>,
}

/// The outermost list/tuple/set displays of `line` with their top-level
/// element texts. Dicts (a top-level `:`), comprehensions and anything inside
/// another display or subscript are left out, so a nested reorder is never
/// read as the reorder of the whole value.
fn outer_displays(line: &str) -> Vec<Display> {
    let mut stack: Vec<OpenBracket> = Vec::new();
    let mut out = Vec::new();
    let mut quote: Option<char> = None;
    let mut chars = line.char_indices();
    while let Some((at, c)) = chars.next() {
        if let Some(q) = quote {
            if c == '\\' {
                chars.next();
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' | '[' | '{' => {
                let before = line[..at].trim_end();
                let word = before
                    .rsplit(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
                    .next()
                    .unwrap_or("");
                let after_value = before.chars().next_back().is_some_and(|p| {
                    crate::analysis::is_name_letter(p) || matches!(p, '_' | ')' | ']' | '}')
                }) && !matches!(
                    word,
                    "return"
                        | "yield"
                        | "in"
                        | "not"
                        | "and"
                        | "or"
                        | "is"
                        | "if"
                        | "else"
                        | "assert"
                        | "await"
                        | "lambda"
                );
                let kind = match (c, after_value) {
                    ('(', true) => Bracket::Call,
                    ('[', true) => Bracket::Subscript,
                    _ => Bracket::Display,
                };
                stack.push(OpenBracket {
                    at,
                    kind,
                    nested: stack.iter().any(|open| open.kind != Bracket::Call),
                    has_colon: false,
                    commas: Vec::new(),
                });
            }
            ',' => {
                if let Some(top) = stack.last_mut() {
                    top.commas.push(at);
                }
            }
            ':' => {
                if let Some(top) = stack.last_mut() {
                    top.has_colon = true;
                }
            }
            ')' | ']' | '}' => {
                let Some(open) = stack.pop() else {
                    return Vec::new();
                };
                if open.kind != Bracket::Display || open.nested || open.has_colon {
                    continue;
                }
                let mut bounds = vec![open.at];
                bounds.extend(&open.commas);
                bounds.push(at);
                let elements: Vec<String> = bounds
                    .windows(2)
                    .map(|pair| line[pair[0] + 1..pair[1]].trim().to_string())
                    .filter(|element| !element.is_empty())
                    .collect();
                if elements.iter().any(|element| element.contains(" for ")) {
                    continue;
                }
                out.push(Display {
                    open: open.at,
                    close: at,
                    elements,
                });
            }
            _ => {}
        }
    }
    out
}

/// Whether `display` is the entire value `line` returns or yields. A display
/// inside a larger expression (`[a, b][:1]`, `list(zip([a, b], xs))`,
/// `[a, b].pop()`) is only part of the value, so permuting it can change
/// what the value is. A wrapper call (`sorted([a, b])`) counts as a larger
/// expression too: the module can rebind `sorted` or `list`, and the static
/// read cannot see that.
fn is_whole_value(line: &str, display: &Display) -> bool {
    let Some(start) = ["return ", "yield "]
        .iter()
        .find_map(|keyword| line.strip_prefix(keyword).map(|_| keyword.len()))
    else {
        return false;
    };
    let (head, tail) = (&line[start..display.open], &line[display.close + 1..]);
    head.trim().is_empty() && tail.trim().is_empty()
}

/// [`display_edit_once`], also reading a bare tuple return (`return a, b`
/// to `return b, a`) as the parenthesised display it evaluates to.
fn display_edit(old: &str, new: &str) -> (bool, bool, bool) {
    let shape = display_edit_once(old, new);
    if (shape.0, shape.1) != (false, false) {
        return shape;
    }
    match (parenthesize_return(old), parenthesize_return(new)) {
        (Some(old), Some(new)) => display_edit_once(&old, &new),
        _ => shape,
    }
}

/// `return <value>` / `yield <value>` with the value in parentheses, so a
/// top-level comma there becomes a tuple display.
fn parenthesize_return(line: &str) -> Option<String> {
    ["return ", "yield "].iter().find_map(|keyword| {
        line.strip_prefix(keyword)
            .map(|value| format!("{keyword}({})", value.trim()))
    })
}

/// `(reorder_only, multiplicity_only, no_brace_element)`: whether the edit
/// only rearranges (or, for the second, also repeats or drops) top-level
/// elements of one list/tuple/set display, leaving everything else on the
/// line as it was, and whether no element's value is a set or dict display
/// ([`holds_set_value`]).
fn display_edit_once(old: &str, new: &str) -> (bool, bool, bool) {
    let prefix: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let suffix: usize = old[prefix..]
        .chars()
        .rev()
        .zip(new[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let (old_end, new_end) = (old.len() - suffix, new.len() - suffix);
    let covering = |line: &str, end: usize| {
        outer_displays(line)
            .into_iter()
            .find(|display| display.open < prefix && display.close >= end)
            .filter(|display| is_whole_value(line, display))
    };
    let (Some(old_display), Some(new_display)) = (covering(old, old_end), covering(new, new_end))
    else {
        return (false, false, false);
    };
    if old_display.open != new_display.open || old_display.elements == new_display.elements {
        return (false, false, false);
    }
    // Reordering `[next(it), next(it) * 10]` changes which value each
    // element sees, so the result is not a permutation of the old one. Only
    // elements that run no code of their own can be moved freely.
    if !old_display
        .elements
        .iter()
        .chain(&new_display.elements)
        .all(|element| runs_no_code(element))
    {
        return (false, false, false);
    }
    let sorted = |elements: &[String]| {
        let mut elements = elements.to_vec();
        elements.sort_unstable();
        elements
    };
    let distinct = |elements: &[String]| {
        let mut elements = sorted(elements);
        elements.dedup();
        elements
    };
    (
        sorted(&old_display.elements) == sorted(&new_display.elements),
        distinct(&old_display.elements) == distinct(&new_display.elements),
        !old_display
            .elements
            .iter()
            .any(|element| holds_set_value(element)),
    )
}

/// Whether the value of the display element `element` is a set or dict
/// display, or a tuple/list display with such a value among its elements
/// (`({1}, 2)`). Those order by subset, not totally, so `sorted(..)` keeps
/// their order. A `{` that is an operand (`1 in {1}`, `{1} == s`, `not {}`)
/// yields a bool, which sorts totally, so it does not count (#19496). Any
/// other shape reads as totally ordered, which keeps the weaker verdict.
fn holds_set_value(element: &str) -> bool {
    let element = element.trim();
    let Some(open) = element.chars().next() else {
        return false;
    };
    if !matches!(open, '(' | '[' | '{') || matching_close(element) != Some(element.len() - 1) {
        return false;
    }
    open == '{' || top_level_parts(&element[1..element.len() - 1]).any(holds_set_value)
}

/// The byte offset of the bracket that closes the one opening `text`,
/// skipping string literals.
fn matching_close(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        if let Some(q) = quote {
            if c == '\\' {
                chars.next();
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// `text` split at the commas outside any bracket or string literal.
fn top_level_parts(text: &str) -> impl Iterator<Item = &str> {
    let mut cuts = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        if let Some(q) = quote {
            if c == '\\' {
                chars.next();
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => cuts.push(at),
            _ => {}
        }
    }
    let starts: Vec<usize> = std::iter::once(0)
        .chain(cuts.iter().map(|at| at + 1))
        .collect();
    cuts.push(text.len());
    starts
        .into_iter()
        .zip(cuts)
        .map(move |(start, end)| &text[start..end])
}

/// Whether evaluating the display element `element` cannot run code of its
/// own: no call, subscript, `await`, `yield` or `:=`. A subscript (`x[0]`)
/// can run `__getitem__`. A `{` inside a string literal fails closed, since
/// an f-string field can call anything. Attribute reads and operators can
/// also run dunder methods; those stay a documented limit of the reorder
/// read (RIPR-SPEC-0238 rule 30).
fn runs_no_code(element: &str) -> bool {
    let mut code = String::new();
    for segment in segments(element) {
        match segment {
            Segment::Code(text) => code.push_str(&text),
            Segment::Literal(text) if text.contains('{') => return false,
            Segment::Literal(_) => code.push('_'),
        }
    }
    let is_word = |c: char| crate::analysis::is_name_letter(c) || c == '_';
    if code.contains(":=")
        || code
            .split(|c: char| !is_word(c))
            .any(|word| matches!(word, "await" | "yield"))
    {
        return false;
    }
    !code.char_indices().any(|(at, c)| {
        if c != '(' && c != '[' {
            return false;
        }
        let before = code[..at].trim_end();
        let word = before.rsplit(|ch: char| !is_word(ch)).next().unwrap_or("");
        before
            .chars()
            .next_back()
            .is_some_and(|p| is_word(p) || matches!(p, ')' | ']' | '}'))
            && !matches!(
                word,
                "not" | "and" | "or" | "in" | "is" | "if" | "else" | "lambda"
            )
    })
}

/// `str` methods that fold letter case.
const CASE_METHODS: &[&str] = &["lower", "upper", "casefold", "title", "capitalize"];
/// Methods that return only a `bool`, so the assertion reads one bit of the
/// owner's result.
const BOOL_METHODS: &[&str] = &[
    "startswith",
    "endswith",
    "isdigit",
    "isalpha",
    "isalnum",
    "isnumeric",
    "isdecimal",
    "isidentifier",
    "isupper",
    "islower",
    "isspace",
    "istitle",
    "issubset",
    "issuperset",
    "isdisjoint",
];

fn is_number_literal(expr: &Expr) -> bool {
    match expr {
        Expr::Constant(ast::ExprConstant { value, .. }) => matches!(
            value,
            ast::Constant::Int(_) | ast::Constant::Float(_) | ast::Constant::Complex { .. }
        ),
        // `-1` parses as a unary minus over the literal.
        Expr::UnaryOp(unary) => {
            matches!(unary.op, ast::UnaryOp::USub | ast::UnaryOp::UAdd)
                && is_number_literal(unary.operand.as_ref())
        }
        _ => false,
    }
}

/// True when the assertion `text` calls one of `names` and every such call is
/// read only through a coarse projection of its result.
pub(super) fn owner_call_only_in_coarse_projection(
    text: &str,
    names: &[String],
    edit: EditShape,
) -> bool {
    let source = text.trim();
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<assertion>"), source) else {
        return false;
    };
    let [stmt] = module.body.as_slice() else {
        return false;
    };
    let mut walk = Walk {
        source,
        statement: stmt,
        names,
        edit,
        precise: 0,
        coarse: 0,
    };
    match stmt {
        Stmt::Assert(assert_stmt) => walk.operands(assert_stmt.test.as_ref()),
        Stmt::Expr(expr_stmt) => match expr_stmt.value.as_ref() {
            Expr::Call(call) => {
                let asserts_truth = expr_full_name(call.func.as_ref()).is_some_and(|name| {
                    matches!(
                        name.rsplit('.').next().unwrap_or(&name),
                        "assertTrue" | "assertFalse"
                    )
                });
                // `assertCountEqual` compares its operands as multisets, so it
                // cannot see an edit that only reorders the result; it still
                // counts repeats, so a multiplicity edit stays visible.
                let ignores_order = (walk.edit.reorder_only
                    || walk.edit.order_only.is_some_and(|edit| edit.sorts_alike))
                    && expr_full_name(call.func.as_ref())
                        .is_some_and(|name| name.rsplit('.').next() == Some("assertCountEqual"));
                for argument in &call.args {
                    if asserts_truth {
                        walk.operands(argument);
                    } else {
                        walk.visit(argument, ignores_order && walk.is_bare_owner_call(argument));
                    }
                }
                for keyword in &call.keywords {
                    walk.visit(&keyword.value, false);
                }
            }
            other => walk.visit(other, false),
        },
        _ => return false,
    }
    walk.coarse > 0 && walk.precise == 0
}

struct Walk<'a> {
    source: &'a str,
    /// The assertion itself.
    statement: &'a Stmt,
    names: &'a [String],
    edit: EditShape,
    precise: usize,
    coarse: usize,
}

impl Walk<'_> {
    /// The operands of a top-level comparison are the asserted values.
    fn operands(&mut self, test: &Expr) {
        match test {
            Expr::Compare(compare) => {
                self.visit(compare.left.as_ref(), false);
                for comparator in &compare.comparators {
                    self.visit(comparator, false);
                }
            }
            // Each conjunct of `assert a and b` is asserted on its own, and
            // `assert not a == b` asserts the comparison's operands.
            Expr::BoolOp(bool_op) if bool_op.op == ast::BoolOp::And => {
                bool_op.values.iter().for_each(|value| self.operands(value));
            }
            Expr::UnaryOp(unary) if unary.op == ast::UnaryOp::Not => {
                self.operands(unary.operand.as_ref());
            }
            other => self.visit(other, false),
        }
    }

    fn is_bare_owner_call(&self, expr: &Expr) -> bool {
        matches!(expr, Expr::Call(call) if self.is_owner_call(call))
    }

    fn is_owner_call(&self, call: &ast::ExprCall) -> bool {
        expr_full_name(call.func.as_ref()).is_some_and(|name| {
            self.names.iter().any(|owner| {
                !owner.is_empty() && (name == *owner || name.ends_with(&format!(".{owner}")))
            })
        })
    }

    fn mentions_owner(&self, expr: &Expr) -> bool {
        let text = text_for_range(self.source, expr.range());
        self.names
            .iter()
            .any(|name| !name.is_empty() && super::mentions_python_name(&text, name))
    }

    fn generators(&mut self, generators: &[ast::Comprehension], coarse: bool) {
        for generator in generators {
            self.visit(&generator.iter, coarse);
            generator
                .ifs
                .iter()
                .for_each(|cond| self.visit(cond, coarse));
        }
    }

    fn visit(&mut self, expr: &Expr, coarse: bool) {
        match expr {
            Expr::Call(call) => {
                if self.is_owner_call(call) {
                    if coarse {
                        self.coarse += 1;
                    } else {
                        self.precise += 1;
                    }
                }
                let callee = expr_full_name(call.func.as_ref());
                let name = callee
                    .as_deref()
                    .map(|name| name.rsplit('.').next().unwrap_or(name));
                let inner = match (name, call.args.as_slice()) {
                    // `sum(f(x)[0])` reads one element of the result, and
                    // the edit moved values inside it (#20425).
                    _ if self.element_wrapper_is_coarse(call) => true,
                    // `len(str(f(x)))` measures text; `len(list(gen(n)))` of an
                    // element-only edit counts elements the edit did not change.
                    (Some("len"), [argument]) => coarse || self.len_is_coarse(argument),
                    // `list(f(x))` reads the elements, not whether `f` built a
                    // list or a tuple (#17642). Only directly over the owner's
                    // result: `list(f(3) + [9])` concatenates first, and that
                    // concatenation does read the container type.
                    (Some(_), [argument])
                        if self.edit.container_type_only
                            && callee
                                .as_deref()
                                .is_some_and(|name| TYPE_NORMALIZERS.contains(&name))
                            && self.is_bare_owner_call(argument) =>
                    {
                        true
                    }
                    // Wrappers that collapse a value the edit left alone: the
                    // assertion cannot tell the old result from the new one.
                    // `sorted(.., key=..)` orders by something other than the
                    // elements, so it does not hide a reorder.
                    // These collapse only the whole owner result: through a
                    // slice (`sorted(f(x)[:1])`) a reorder changes which
                    // elements are kept.
                    (Some("sorted"), [argument]) if self.is_bare_owner_call(argument) => {
                        // A set or a dict in the call may be an element, and
                        // sets keep the order they come in.
                        let hidden = self.edit.sort_hides_reorder
                            || self.edit.order_only.is_some() && !self.source.contains('{');
                        coarse || (hidden && call.keywords.is_empty())
                    }
                    (Some("set" | "frozenset"), [argument])
                        if self.is_bare_owner_call(argument) =>
                    {
                        coarse
                            || self.edit.multiplicity_only
                            || self.edit.order_only.is_some_and(|edit| {
                                edit.sorts_alike || compares_sortable_set(self.statement)
                            })
                    }
                    // `min(f(x), 5)` clamps: whether the edit survives depends
                    // on values the static read cannot see, so it fails closed.
                    (Some("min" | "max"), args) => {
                        coarse || (args.len() > 1 && args.iter().any(is_number_literal))
                    }
                    _ => coarse,
                };
                // A method on the owner's result: a case or whitespace folder
                // collapses only the matching edit; a bool-returning method
                // reads one bit and fails closed.
                let receiver_coarse = match call.func.as_ref() {
                    Expr::Attribute(attribute) => {
                        let method = attribute.attr.as_str();
                        (CASE_METHODS.contains(&method)
                            && self.edit.case_only
                            && self.is_bare_owner_call(attribute.value.as_ref()))
                            || (call.args.is_empty()
                                && call.keywords.is_empty()
                                && self.is_bare_owner_call(attribute.value.as_ref())
                                && match method {
                                    "strip" => self.edit.whitespace_only,
                                    "lstrip" => self.edit.leading_whitespace_only,
                                    "rstrip" => self.edit.trailing_whitespace_only,
                                    _ => false,
                                })
                            || BOOL_METHODS.contains(&method)
                    }
                    _ => false,
                };
                let inner = inner || receiver_coarse;
                self.visit(call.func.as_ref(), coarse || receiver_coarse);
                // `all(f(x) == 6 for x in xs)` asserts each element's equality
                // just as a top-level `assert` does, so its operands are the
                // asserted values and a `==` there is a pin. Any other element
                // (an ordering, `is`, a bare value) is walked as a value.
                if !coarse && matches!(name, Some("all" | "any")) {
                    let equality = |element: &Expr| {
                        matches!(element, Expr::Compare(c) if c.ops.iter().all(|op|
                            matches!(op, ast::CmpOp::Eq | ast::CmpOp::NotEq)))
                    };
                    let element_and_generators = match call.args.as_slice() {
                        [Expr::GeneratorExp(comp)] => Some((&comp.elt, &comp.generators)),
                        [Expr::ListComp(comp)] => Some((&comp.elt, &comp.generators)),
                        _ => None,
                    };
                    if let Some((element, generators)) =
                        element_and_generators.filter(|(element, _)| equality(element))
                    {
                        self.operands(element.as_ref());
                        self.generators(generators, false);
                        return;
                    }
                }
                for argument in &call.args {
                    self.visit(argument, inner);
                }
                for keyword in &call.keywords {
                    self.visit(&keyword.value, inner);
                }
            }
            // A comparison reached here is consumed as a value (compared again
            // or passed to `assertEqual`), so only its boolean outcome is read.
            // Asserted comparisons go through `operands` instead.
            Expr::Compare(compare) => {
                self.visit(compare.left.as_ref(), true);
                for comparator in &compare.comparators {
                    self.visit(comparator, true);
                }
            }
            // `a or b` yields one of its operands, so it keeps their reading.
            Expr::BoolOp(bool_op) => bool_op.values.iter().for_each(|v| self.visit(v, coarse)),
            Expr::UnaryOp(unary) => self.visit(
                unary.operand.as_ref(),
                coarse || matches!(unary.op, ast::UnaryOp::Not),
            ),
            Expr::BinOp(bin_op) => {
                // `"fmt %s" % f(x)` is string formatting, not a remainder: only a
                // left operand that is not a string literal reads as a residue.
                let remainder = matches!(bin_op.op, ast::Operator::Mod)
                    && !matches!(
                        bin_op.left.as_ref(),
                        Expr::JoinedStr(_)
                            | Expr::Constant(ast::ExprConstant {
                                value: ast::Constant::Str(_) | ast::Constant::Bytes(_),
                                ..
                            })
                    );
                // A precision format (`"%.1f" % f(x)`) or a literal slice
                // (`f(x)[:3]`) hides only the edits that fall outside what it
                // keeps; withdrawing credit for every edit would mark a test
                // that does catch a value edit as weak (#18795 review), so
                // both keep their verdict.
                self.visit(bin_op.left.as_ref(), coarse || remainder);
                self.visit(bin_op.right.as_ref(), coarse);
            }
            Expr::Attribute(attribute) => {
                let coarse = coarse || matches!(attribute.attr.as_str(), "__class__" | "__name__");
                self.visit(attribute.value.as_ref(), coarse);
            }
            Expr::Subscript(subscript) => {
                // `f(5)[1]` reads an element every list the changed condition
                // chooses between holds alike (#20316).
                let shared_element = self.is_bare_owner_call(subscript.value.as_ref())
                    && literal_index(subscript.slice.as_ref()).is_some_and(|index| {
                        self.edit
                            .chosen_lists
                            .is_some_and(|lists| lists.shares_index(index))
                    });
                let coarse = coarse || shared_element;
                self.visit(subscript.value.as_ref(), coarse);
                self.visit(subscript.slice.as_ref(), coarse);
            }
            Expr::Tuple(tuple) => tuple.elts.iter().for_each(|e| self.visit(e, coarse)),
            Expr::List(list) => list.elts.iter().for_each(|e| self.visit(e, coarse)),
            Expr::Starred(starred) => self.visit(starred.value.as_ref(), coarse),
            Expr::Await(await_expr) => self.visit(await_expr.value.as_ref(), coarse),
            Expr::Set(set) => set.elts.iter().for_each(|e| self.visit(e, coarse)),
            Expr::Dict(dict) => {
                dict.keys
                    .iter()
                    .flatten()
                    .for_each(|k| self.visit(k, coarse));
                dict.values.iter().for_each(|v| self.visit(v, coarse));
            }
            Expr::GeneratorExp(comp) => {
                self.visit(comp.elt.as_ref(), coarse);
                self.generators(&comp.generators, coarse);
            }
            Expr::ListComp(comp) => {
                self.visit(comp.elt.as_ref(), coarse);
                self.generators(&comp.generators, coarse);
            }
            Expr::SetComp(comp) => {
                self.visit(comp.elt.as_ref(), coarse);
                self.generators(&comp.generators, coarse);
            }
            Expr::DictComp(comp) => {
                self.visit(comp.key.as_ref(), coarse);
                self.visit(comp.value.as_ref(), coarse);
                self.generators(&comp.generators, coarse);
            }
            // `a if c else b` yields one branch, so it keeps their reading; the
            // condition only selects the branch and is read as a value.
            Expr::IfExp(if_exp) => {
                self.visit(if_exp.test.as_ref(), coarse);
                self.visit(if_exp.body.as_ref(), coarse);
                self.visit(if_exp.orelse.as_ref(), coarse);
            }
            Expr::Lambda(lambda) => self.visit(lambda.body.as_ref(), coarse),
            Expr::Name(_) | Expr::Constant(_) => {}
            // A shape the walk still does not follow: an owner mention there is
            // a read it cannot place. Demotion needs proof that every owner
            // call is coarse, so it counts as precise and the verdict stays.
            other => {
                if self.mentions_owner(other) {
                    self.precise += 1;
                }
            }
        }
    }

    /// Whether `call` is a builtin over a constant index into the owner's
    /// result (`sum(f(x)[0])`) that reads the edited element alike on both
    /// lines. `key=` orders by something the elements do not show.
    fn element_wrapper_is_coarse(&self, call: &ast::ExprCall) -> bool {
        let (Some(edit), Expr::Name(wrapper)) = (self.edit.element, call.func.as_ref()) else {
            return false;
        };
        let wrapper = wrapper.id.as_str();
        let mut argument = match call.args.as_slice() {
            [argument] => argument,
            [argument, start] if wrapper == "sum" && is_number_literal(start) => argument,
            _ => return false,
        };
        let plain_keywords = call.keywords.iter().all(|keyword| {
            matches!(
                (wrapper, keyword.arg.as_deref()),
                ("sorted", Some("reverse")) | ("min" | "max", Some("default"))
            )
        });
        if !plain_keywords {
            return false;
        }
        if wrapper == "len" {
            while let Expr::Call(inner) = argument
                && let Expr::Name(name) = inner.func.as_ref()
                && MATERIALIZERS.contains(&name.id.as_str())
                && let [only] = inner.args.as_slice()
            {
                argument = only;
            }
        }
        let mut subscripts = 0usize;
        while let Expr::Subscript(subscript) = argument {
            let constant = match subscript.slice.as_ref() {
                Expr::Constant(_) => true,
                index => is_number_literal(index),
            };
            if !constant {
                return false;
            }
            subscripts += 1;
            argument = subscript.value.as_ref();
        }
        let text = text_for_range(self.source, argument.range());
        let passed = PassedValues {
            braces: text.contains('{'),
            float: text
                .as_bytes()
                .windows(2)
                .any(|pair| pair[0].is_ascii_digit() && matches!(pair[1], b'.' | b'e' | b'E')),
        };
        subscripts > 0
            && self.is_bare_owner_call(argument)
            && edit.hidden_by(wrapper, subscripts, passed)
    }

    /// Whether `len(argument)` reads a length the edit leaves unchanged: text
    /// length of an owner result, or the element count of a bare owner call
    /// (through count-preserving materializers) under an element-only edit.
    fn len_is_coarse(&self, argument: &Expr) -> bool {
        let mut inner = argument;
        while let Expr::Call(call) = inner {
            let name = expr_full_name(call.func.as_ref());
            let name = name.as_deref().map(|n| n.rsplit('.').next().unwrap_or(n));
            match (name, call.args.as_slice()) {
                (Some("str" | "repr"), [_]) => return self.mentions_owner(inner),
                (Some(wrapper), [only]) if MATERIALIZERS.contains(&wrapper) => inner = only,
                _ => break,
            }
        }
        // The lists a changed condition chooses between have one length
        // (#20316).
        (self.edit.element_only || self.edit.chosen_lists.is_some())
            && matches!(inner, Expr::Call(call) if self.is_owner_call(call))
    }
}

/// The value of an integer-literal subscript, `[2]` or `[-1]`.
fn literal_index(slice: &Expr) -> Option<i64> {
    let (negative, digits) = match slice {
        Expr::UnaryOp(unary) if unary.op == ast::UnaryOp::USub => (true, unary.operand.as_ref()),
        other => (false, other),
    };
    let Expr::Constant(ast::ExprConstant {
        value: ast::Constant::Int(value),
        ..
    }) = digits
    else {
        return None;
    };
    let value: i64 = value.to_string().parse().ok()?;
    Some(if negative { -value } else { value })
}

mod order_edit;
pub(super) use self::order_edit::OrderOnly;
use self::order_edit::compares_sortable_set;

#[cfg(test)]
mod order_edit_tests;
#[cfg(test)]
mod tests;
