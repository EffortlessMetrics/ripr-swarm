//! Membership member activation evidence for the Python preview adapter
//! (#15632; extends RIPR-SPEC-0238).
//!
//! A changed predicate that edits the members of a literal collection
//! (`if val in (True, "yes", "y", "on"):` -> `if val in (True, "yes", "on"):`)
//! changes the branch only for an input equal to an altered member. A strong
//! exact-value oracle whose every related call passes other members, or values
//! outside both collections, still passes after the edit, so reach plus a
//! strong oracle does not discriminate it.
//!
//! The rule reads the parsed owner module on the new side and on the old
//! side (the new source with the changed line restored). It engages on the
//! one `<subject> in <display>` or `<subject> not in <display>` comparison
//! whose lines include the changed line and whose members differ, anywhere in
//! the changed statement: an `if`/`elif`/`while` condition, an `and`/`or`
//! compound, `not (...)`, a parenthesized test, a `return`, an assignment, or
//! a display that spans several lines. The display is a tuple, list or set of
//! scalar literals, at least one member is kept, and the subject and
//! operator are the same on both sides. A second edit on the line outside the
//! display, or a member static evidence cannot read, withholds credit without
//! reading rows. A removed-only line inside a multi-line display pairs the
//! old comparison with the new one that lacks the line's elements. The
//! subject is a bare owner parameter, or `p.lower()`, `p.casefold()`,
//! `p.upper()`, `p.strip()` or `str(p)` of one.
//!
//! Each altered member (removed or added) needs a strong related call row whose
//! literal input equals that member and whose membership result differs between
//! the old and the new collection. One member written over another at the same
//! place needs such a row for either of the two (#21441). Python
//! equates `True` with `1` and `False` with `0`: removing `1` while `True`
//! stays changes nothing, so such a member is not altered. A member hit
//! flips only the comparison; a compound condition may still not flip, which
//! this rule accepts, since it never credits on its own. A string input under
//! a case normalization (`val = val.lower()`) or a transforming subject counts
//! only when the transform leaves it unchanged; a non-string counts under a
//! normalization only when it sits directly under
//! `if isinstance(<subject>, str):`, and never under a transforming subject.
//! Any other rebinding of the parameter before the comparison, or any
//! rebinding inside a loop around it, places no input. When some altered
//! member has no hit, including when the strong rows are empty or some strong
//! call goes unread, the rule names that member as the missing discriminator
//! and the caller does not credit `exposed`. A changed line of literal
//! elements inside a display an `in` comparison owns whose old side cannot be
//! paired withholds credit the same way.
//!
//! A plain `@property` getter that tests `self.<attr>` (`return self.status_code
//! in (301, 302)`; #15490) reads the attribute from the instance a test
//! constructs. The class stores one `__init__` parameter in the attribute and
//! nowhere else; a test that reads the property of `Cls(<literal>)` places
//! that literal on the attribute. An altered member no such construction
//! passes is the missing discriminator, which also lifts the getter's
//! `decorator_indirection` limit so the finding reads `weakly_exposed`; when
//! every altered member is passed, or any gate fails, nothing changes. The
//! limit stays when any construction argument is not a literal, when a test of
//! a related file reads the property on a receiver the rule did not read (a
//! fixture or helper), or when the class or its module builds the class
//! elsewhere (`cls(...)`, `type(self)(...)`).
//!
//! A computed subject (`value % 100 in (11, 12, 13)`; #18094) engages when
//! the expression is arithmetic (`+ - * // %`, unary minus, a call) and names
//! an owner parameter; one that reads several parameters withholds credit too.
//! Integer arithmetic of that parameter with
//! integer literals (`p % N`, `p // N`, `p + N`, `p - N`, `p * N`, `abs(p)`,
//! nested) is evaluated with Python semantics (floor division and modulo, so
//! a negative input floors); a row hits an altered member only when its
//! literal input evaluates through the expression to that member. An integer
//! spelling is exact; a float spelling places only an integral value of at
//! most 2^53 whose evaluation stays within it. Any other
//! expression of the parameter (`len(p)`, `p ** 2`, a divisor of zero, a
//! constant name) places no input, so every altered member is missing and
//! credit is withheld, with a reason that ripr could not evaluate the operand.
//! The parameter must be unrebound before the
//! comparison, or rebound only by integer arithmetic of itself in the owner's
//! own statements (`number = abs(int(number))`; #20617), which the input is
//! evaluated through first: a normalization or any other rebinding places no
//! input.
//!
//! A subject that is a local bound once, before the comparison, to a read of
//! the process environment (`os.environ.get(...)`, `os.getenv(...)`,
//! `os.environ[...]`, optionally followed by a method chain, and nothing
//! else on the right-hand side) takes its value from the environment. No call
//! row is placed on it: the rule withholds credit and names an altered member
//! no related test spells as a literal (`unplaced_gap`, #17643). A right-hand
//! side that can select another value (a conditional, `or`, an operator) does
//! not engage the rule.
//!
//! A subject that is a plain attribute of an owner parameter other than
//! `self`/`cls` (`response.status_code in (200, 500)`) takes its value from
//! the object a test builds, and is read the same way (#17686).
//!
//! Not engaged, so the existing verdict stands: a whole-collection
//! replacement with nothing else changed, a non-literal or computed display,
//! a subject that is not a parameter, a parameter attribute, an
//! environment-read local, one of the transforms above or an arithmetic
//! expression of no owner parameter (an alias, `self.attr`, `p.a.b`,
//! `cfg["key"]`), a source that does not parse, and a `match` arm.

mod unplaced_subject;

use super::PythonOwner;
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{
    BoundaryActivation, CallRow, PythonBoundaryEvidence, literal_elements,
    strong_owner_call_rows_with_gaps, unrebound_constants,
};
use super::discriminators::python_string_literal_value;
use super::guard_activation::{leading_whitespace, owner_binding_lines};
use super::module_constants::{
    mentions_identifier, visit_exprs_in_statements, visit_statements, walk_expr,
};
use super::related_tests::PythonRelatedCandidate;
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_end, line_for_range_start, text_for_range};
use super::truthiness_swap::strip_trailing_comment;
use crate::{domain::ValueContext, value_origins::LocatedValueFact as ValueFact};
use rustpython_parser::ast::{self, Expr, Mod, Ranged};
use std::cell::OnceCell;
use std::path::Path;

/// A scalar literal as Python compares it inside a membership test.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Scalar {
    /// A number in canonical decimal text; `True`/`False` read as `1`/`0`.
    Number(String),
    /// A plain string's content without escapes.
    Text(String),
    None,
}

/// One collection member: its source text and its compared value, or None
/// when static evidence cannot read it (an escape, `1e0`, `0x1`, a name,
/// `b"y"`).
#[derive(Clone, Debug)]
struct Member {
    text: String,
    value: Option<Scalar>,
}

impl Member {
    /// Python equality for readable members; source text otherwise.
    fn same(&self, other: &Member) -> bool {
        match (&self.value, &other.value) {
            (Some(left), Some(right)) => left == right,
            (None, None) => self.text == other.text,
            _ => false,
        }
    }
}

/// A transform the membership test applies to the parameter before
/// comparing it (`val.lower() in (...)`, `str(val) in (...)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Transform {
    Identity,
    /// Arithmetic or a call over one parameter (`p % 100`, #18094); see
    /// `Site::arith`.
    Computed,
    Lower,
    Upper,
    Strip,
    Str,
    /// `p.attr`: an attribute of the parameter. No call input is placed on
    /// it; the value comes from whatever object the test builds (#17686).
    Attribute,
    /// `self.<attr>` in a plain `@property` getter (#15490): read through
    /// `property_read`, never placed by a call row.
    SelfAttribute,
}

/// One `<subject> in|not in <literal display>` comparison in a parsed source.
#[derive(Clone, Debug)]
struct Site {
    /// For a computed subject, the names it reads joined by `,` until
    /// `resolve_computed` picks the owner parameter among them.
    parameter: String,
    /// A computed subject's integer arithmetic; None when the expression is
    /// not that shape (it then places no input).
    arith: Option<Arith>,
    /// The subject as written, whitespace removed (`val.lower()`).
    subject: String,
    transform: Transform,
    negated: bool,
    members: Vec<Member>,
    /// 1-based first and last line of the whole comparison.
    lines: (usize, usize),
    /// Byte span of the display in its source.
    display: (usize, usize),
    /// 1-based first and last line of the display.
    display_lines: (usize, usize),
}

/// Integer arithmetic over names and integer literals, as Python evaluates it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Arith {
    Name(String),
    Literal(i128),
    Negate(Box<Arith>),
    Abs(Box<Arith>),
    /// `int(<inner>)`: an integral value keeps its value.
    Int(Box<Arith>),
    Binary(ArithOp, Box<Arith>, Box<Arith>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArithOp {
    Add,
    Sub,
    Mul,
    FloorDiv,
    Mod,
}

impl Arith {
    /// The value for `parameter = input`, or None when any other name is
    /// read, the divisor is zero, the result overflows or a step exceeds
    /// `bound` in magnitude.
    fn eval(&self, parameter: &str, input: i128, bound: i128) -> Option<i128> {
        let value = match self {
            Arith::Name(name) => (name == parameter).then_some(input),
            Arith::Literal(value) => Some(*value),
            Arith::Negate(inner) => inner.eval(parameter, input, bound)?.checked_neg(),
            Arith::Abs(inner) => inner.eval(parameter, input, bound)?.checked_abs(),
            Arith::Int(inner) => inner.eval(parameter, input, bound),
            Arith::Binary(op, left, right) => {
                let (left, right) = (
                    left.eval(parameter, input, bound)?,
                    right.eval(parameter, input, bound)?,
                );
                match op {
                    ArithOp::Add => left.checked_add(right),
                    ArithOp::Sub => left.checked_sub(right),
                    ArithOp::Mul => left.checked_mul(right),
                    // Python floors toward negative infinity: the remainder
                    // takes the divisor's sign.
                    ArithOp::FloorDiv => {
                        let quotient = left.checked_div(right)?;
                        let remainder = left.checked_rem(right)?;
                        if remainder != 0 && (remainder < 0) != (right < 0) {
                            quotient.checked_sub(1)
                        } else {
                            Some(quotient)
                        }
                    }
                    ArithOp::Mod => {
                        let remainder = left.checked_rem(right)?;
                        if remainder != 0 && (remainder < 0) != (right < 0) {
                            remainder.checked_add(right)
                        } else {
                            Some(remainder)
                        }
                    }
                }
            }
        };
        // A step past `bound` is not exact in the input's own type (a float
        // input rounds above 2^53), so it places nothing.
        value.filter(|value| value.unsigned_abs() <= bound.unsigned_abs())
    }

    /// Whether every name this arithmetic reads is `parameter`.
    fn reads_only(&self, parameter: &str) -> bool {
        match self {
            Arith::Name(name) => name == parameter,
            Arith::Literal(_) => true,
            Arith::Negate(inner) | Arith::Abs(inner) | Arith::Int(inner) => {
                inner.reads_only(parameter)
            }
            Arith::Binary(_, left, right) => {
                left.reads_only(parameter) && right.reads_only(parameter)
            }
        }
    }
}

fn parse_arith(expr: &Expr) -> Option<Arith> {
    match expr {
        Expr::Name(name) => Some(Arith::Name(name.id.to_string())),
        Expr::Constant(constant) => match &constant.value {
            ast::Constant::Int(number) => number.to_string().parse().ok().map(Arith::Literal),
            _ => None,
        },
        Expr::UnaryOp(unary) => {
            let inner = parse_arith(&unary.operand)?;
            match unary.op {
                ast::UnaryOp::USub => Some(Arith::Negate(Box::new(inner))),
                ast::UnaryOp::UAdd => Some(inner),
                _ => None,
            }
        }
        Expr::Call(call) => match (call.func.as_ref(), call.args.as_slice(), &call.keywords[..]) {
            (Expr::Name(function), [argument], []) if function.id.as_str() == "abs" => {
                Some(Arith::Abs(Box::new(parse_arith(argument)?)))
            }
            (Expr::Name(function), [argument], []) if function.id.as_str() == "int" => {
                Some(Arith::Int(Box::new(parse_arith(argument)?)))
            }
            _ => None,
        },
        Expr::BinOp(binary) => {
            let op = match binary.op {
                ast::Operator::Add => ArithOp::Add,
                ast::Operator::Sub => ArithOp::Sub,
                ast::Operator::Mult => ArithOp::Mul,
                ast::Operator::FloorDiv => ArithOp::FloorDiv,
                ast::Operator::Mod => ArithOp::Mod,
                _ => return None,
            };
            Some(Arith::Binary(
                op,
                Box::new(parse_arith(&binary.left)?),
                Box::new(parse_arith(&binary.right)?),
            ))
        }
        _ => None,
    }
}

/// The variable names a computed subject reads (callee names excluded),
/// sorted and deduplicated.
fn read_names(expr: &Expr) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut callees: Vec<String> = Vec::new();
    walk_expr(expr, &mut |inner| match inner {
        Expr::Name(name) => names.push(name.id.to_string()),
        Expr::Call(call) => {
            if let Expr::Name(function) = call.func.as_ref() {
                callees.push(function.id.to_string());
            }
        }
        _ => {}
    });
    names.retain(|name| !callees.contains(name));
    names.sort();
    names.dedup();
    names
}

/// A case normalization the owner applies to the subject before the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Lower,
    Upper,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Normalization {
    case: Case,
    /// Every normalization line sits directly under
    /// `if isinstance(<subject>, str):`, so a non-string keeps its value.
    str_guarded: bool,
}

/// How the owner binds the parameter before the comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Rebinding {
    Never,
    Normalized(Normalization),
    /// Integer arithmetic of the parameter itself, in source order
    /// (`number = abs(int(number))`; #20617).
    Arithmetic(Vec<Arith>),
    /// Any other rebinding: no call input is placed on a member.
    Unmodelled,
}

/// Membership comparisons in one file in one run (#19109). Failures and
/// modules without comparisons are as reusable as positive results.
#[derive(Default)]
pub(super) struct MembershipSites {
    current: Revision,
    previous: Revision,
}

#[derive(Default)]
struct Revision(OnceCell<Option<Vec<Site>>>);

impl Revision {
    fn on_line(&self, source: &str, line: usize) -> Option<Vec<&Site>> {
        let sites = self.0.get_or_init(|| parse_sites(source)).as_ref()?;
        Some(
            sites
                .iter()
                .filter(|site| site.lines.0 <= line && line <= site.lines.1)
                .collect(),
        )
    }
}

/// Evidence that a changed literal-collection membership comparison is not
/// discriminated by any strong related call input. The rule only withholds
/// `exposed`; it never credits. None when the change is not that shape or
/// when every altered member is hit. `property_tests` are the workspace tests
/// that bound a `self.<attr>` property getter's construction evidence (#15490);
/// without them that shape is not engaged.
#[allow(
    clippy::too_many_arguments,
    reason = "file sites, paired lines, owner and oracle inputs, plus the workspace tests that bound a property getter's construction evidence"
)]
pub(super) fn python_membership_member_gap(
    sites: &MembershipSites,
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    line_text: &str,
    old_line_text: &str,
    property_tests: Option<&[super::PythonTest]>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonBoundaryEvidence> {
    if line_text.trim() == old_line_text.trim()
        || !(may_hold_membership(line_text) || may_hold_membership(old_line_text))
    {
        return None;
    }
    let new_sites = sites.current.on_line(owner_source, changed_line)?;
    // Both pairing and the fallback need a new comparison. Most literal
    // rows belong to ordinary data tables, so never restore those lines.
    if new_sites.is_empty() {
        return None;
    }
    if let [new] = new_sites.as_slice()
        && element_line(line_text).is_some()
        && let Some(old) = restored_display(new, owner_source, changed_line, old_line_text)
    {
        if changed_pair(&[&old], &new_sites).is_none() {
            return element_line_fallback(owner, &new_sites, line_text, old_line_text);
        }
        return member_gap(
            owner,
            owner_source,
            (&old, new),
            false,
            property_tests,
            related_candidates,
            focus,
        );
    }
    // A restored line is its own synthetic revision, not the previous
    // file: other edits to this comparison must stay on their new side.
    let old_source = replace_line(owner_source, changed_line, old_line_text)?;
    let restored = Revision::default();
    let old_sites = restored.on_line(&old_source, changed_line);
    let paired = old_sites
        .as_ref()
        .and_then(|old_sites| changed_pair(old_sites, &new_sites));
    let Some((old, new)) = paired else {
        // The old side cannot be paired with the new one. A changed line
        // that holds only literal elements of a display an `in` comparison
        // owns still edits members: withhold credit without naming one.
        return element_line_fallback(owner, &new_sites, line_text, old_line_text);
    };
    let extra_edit = outside_display(&old_source, changed_line, old.display)?
        != outside_display(owner_source, changed_line, new.display)?;
    member_gap(
        owner,
        owner_source,
        (old, new),
        extra_edit,
        property_tests,
        related_candidates,
        focus,
    )
}

/// Evidence for a removed-only line (no new-side counterpart) that sat
/// inside a multi-line literal membership display: the old file holds the
/// display with the line, the new file the same comparison without it.
#[allow(
    clippy::too_many_arguments,
    reason = "old and new sources, both coordinates and the oracle inputs"
)]
pub(super) fn python_membership_deleted_gap(
    sites: &MembershipSites,
    owner: &PythonOwner,
    old_source: &str,
    old_line: usize,
    new_source: &str,
    new_line: usize,
    removed_text: &str,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonBoundaryEvidence> {
    let removed = element_line(removed_text)?;
    let old_sites = sites.previous.on_line(old_source, old_line)?;
    let old = old_sites.iter().find(|site| {
        site.display_lines.0 < old_line
            && old_line < site.display_lines.1
            && owner
                .parameters
                .iter()
                .any(|parameter| parameter.name == site.parameter)
    })?;
    let removed: Vec<Member> = removed
        .into_iter()
        .map(|text| Member {
            value: scalar(&text),
            text,
        })
        .collect();
    // The removed line's elements must be old members; a deletion run may
    // remove further adjacent member lines with it.
    if removed
        .iter()
        .any(|member| !old.members.iter().any(|kept| kept.same(member)))
    {
        return None;
    }
    let mut candidates: Vec<&Site> = sites
        .current
        .on_line(new_source, new_line)
        .into_iter()
        .chain(
            new_line
                .checked_sub(1)
                .and_then(|line| sites.current.on_line(new_source, line)),
        )
        .flatten()
        .filter(|site| {
            site.subject == old.subject
                && site.negated == old.negated
                && drops_one_run_with(&old.members, &site.members, &removed)
        })
        .collect();
    candidates.sort_by_key(|site| site.display);
    candidates.dedup_by_key(|site| site.display);
    match candidates.as_slice() {
        [new] => member_gap(
            owner,
            new_source,
            (old, new),
            false,
            None,
            related_candidates,
            focus,
        ),
        // The new comparison cannot be located: withhold credit.
        _ => Some(forced_gap(
            old,
            removed.first(),
            "static evidence cannot locate the comparison after the deleted member line",
        )),
    }
}

/// Whether `new` is `old` with one contiguous run of members deleted, and
/// that run holds the removed line's members in order (a deletion of
/// adjacent member lines arrives as one removed line plus fragments).
fn drops_one_run_with(old: &[Member], new: &[Member], removed: &[Member]) -> bool {
    let Some(dropped) = old.len().checked_sub(new.len()) else {
        return false;
    };
    if dropped < removed.len() || removed.is_empty() {
        return false;
    }
    (0..=new.len()).any(|split| {
        let (head, tail) = new.split_at(split);
        let Some(run) = old.get(split..split + dropped) else {
            return false;
        };
        let same = |left: &[Member], right: &[Member]| {
            left.len() == right.len() && left.iter().zip(right).all(|(a, b)| a.same(b))
        };
        same(head, old.get(..split).unwrap_or_default())
            && same(tail, old.get(split + dropped..).unwrap_or_default())
            && run
                .windows(removed.len())
                .any(|window| same(window, removed))
    })
}

/// The verdict for one paired old/new comparison whose members differ.
fn member_gap(
    owner: &PythonOwner,
    owner_source: &str,
    (old, new): (&Site, &Site),
    extra_edit: bool,
    property_tests: Option<&[super::PythonTest]>,
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonBoundaryEvidence> {
    if new.transform == Transform::SelfAttribute {
        return property_member_gap(
            owner,
            owner_source,
            (old, new),
            extra_edit,
            property_tests?,
            related_candidates,
        );
    }
    let (old_resolved, new_resolved);
    let (old, new) = if new.transform == Transform::Computed {
        let parameter = match computed_parameter(owner, new) {
            ComputedParameter::None => return None,
            ComputedParameter::One(parameter) => parameter,
            // Several parameters feed the operand: the rule cannot place an
            // input on it, so credit is withheld.
            ComputedParameter::Several => {
                let readable = readable_altered(&old.members, &new.members);
                return Some(unevaluable_gap(new, readable.first()));
            }
        };
        old_resolved = Site {
            parameter: parameter.clone(),
            ..old.clone()
        };
        new_resolved = Site {
            parameter,
            ..new.clone()
        };
        (&old_resolved, &new_resolved)
    } else {
        (old, new)
    };
    let subject = new.parameter.as_str();
    if !owner
        .parameters
        .iter()
        .any(|parameter| parameter.name == subject)
    {
        // #17643: a local read once from the process environment takes the
        // value a test sets with `monkeypatch.setenv` or
        // `mock.patch.dict(os.environ, ...)`, which no call row carries.
        let read =
            unplaced_subject::environment_read(owner, owner_source, new.lines.0 - 1, subject)?;
        let altered = altered_members(&old.members, &new.members)?;
        if owner.term_facts.runs_beyond_test_calls() {
            return None;
        }
        return unplaced_subject::environment_gap(owner, new, &altered, &read, related_candidates);
    }
    let unreadable = old
        .members
        .iter()
        .chain(&new.members)
        .any(|member| member.value.is_none());
    if unreadable || extra_edit {
        let readable = readable_altered(&old.members, &new.members);
        return Some(forced_gap(
            new,
            readable.first(),
            if extra_edit {
                "the changed line also edits code outside the collection, so no input reading can establish the edit is observed"
            } else {
                "a member of the collection is not a scalar literal static evidence reads, so no test input is placed on the altered members"
            },
        ));
    }
    if new.transform == Transform::Computed
        && !new
            .arith
            .as_ref()
            .is_some_and(|arith| arith.reads_only(subject))
    {
        // An operand the rule cannot evaluate (`len(p)`, `p ** 2`, a module
        // constant): no input is placed, so credit is withheld (#18094).
        let readable = readable_altered(&old.members, &new.members);
        return Some(unevaluable_gap(new, readable.first()));
    }
    let altered = altered_members(&old.members, &new.members)?;
    if new.transform == Transform::Attribute {
        // #17686: the attribute's value comes from the object a test builds
        // (`Response(500)`), which no call row carries.
        if owner.term_facts.runs_beyond_test_calls() {
            return None;
        }
        return unplaced_subject::attribute_gap(
            owner,
            owner_source,
            new,
            &altered,
            related_candidates,
        );
    }
    let rebinding = subject_rebinding(owner, owner_source, new.lines.0 - 1, subject)?;
    // An owner that runs again inside a test call can test an altered member
    // no test spells (#19548): unlike an unread test call, which the reason
    // below names, that leaves nothing to ask a test for.
    if owner.term_facts.runs_beyond_test_calls() {
        return None;
    }
    let constants = unrebound_constants(owner, related_candidates);
    let (rows, gaps) =
        strong_owner_call_rows_with_gaps(owner, &constants, related_candidates, focus);
    let unhit: Vec<&Member> = altered
        .iter()
        .filter(|member| {
            !rows
                .iter()
                .any(|row| row_hits(row, member, old, new, &rebinding))
        })
        .collect();
    // One member put in the place of another (`("admin", "root")` ->
    // `("admin", "owner")`) is one edit: a call that passes either of the two
    // changes its result with the edit (#21441).
    if unhit.len() < altered.len() && is_one_replaced_member(&old.members, &new.members) {
        return None;
    }
    let first = unhit.first()?;
    let observed_values = observed_subject_values(subject, &rows);
    let shown: Vec<&str> = unhit.iter().map(|member| member.text.as_str()).collect();
    let observed: Vec<&str> = observed_values
        .iter()
        .filter_map(|fact| fact.value.split_once(" = ").map(|(_, value)| value))
        .collect();
    let mut reason = format!(
        "The edit changes `{} {}` for {} only, and no strong related test call passes `{subject}` {}",
        subject_text(new),
        if new.negated { "not in" } else { "in" },
        shown.join(", "),
        if new.transform == Transform::Computed {
            "a value that evaluates to it"
        } else {
            "such a value"
        },
    );
    if rebinding == Rebinding::Unmodelled {
        reason.push_str(&format!(
            "; `{subject}` is rebound in `{}` before the comparison in a way static evidence does not model",
            owner.name
        ));
    } else if observed.is_empty() {
        reason.push_str("; no strong related call binds a literal for it");
    } else {
        reason.push_str(&format!(
            "; observed {subject} values: {}",
            observed.join(", ")
        ));
    }
    if gaps {
        reason.push_str("; some strong related call is not read");
    }
    if new.transform == Transform::Computed {
        reason.push_str(&format!(
            ". Add a test case that passes a `{subject}` for which `{}` equals {}",
            subject_text(new),
            first.text
        ));
        if rebinding == Rebinding::Unmodelled {
            reason.push_str(UNCONFIRMED_BY_RIPR);
        }
    } else if rebinding == Rebinding::Unmodelled {
        reason.push_str(&format!(
            ". Add a test case for which `{subject}` equals {} at the comparison{UNCONFIRMED_BY_RIPR}",
            first.text
        ));
    } else {
        reason.push_str(&format!(". Add a test case that passes {}", first.text));
    }
    Some(PythonBoundaryEvidence {
        activation: BoundaryActivation::Missing,
        observed_calls: Default::default(),
        discriminator: Some(format!("{} == {}", subject_text(new), first.text)),
        observed_values,
        reason,
    })
}

/// `self.<attr>`, the attribute name of a direct instance attribute read.
fn self_attribute(expr: &Expr) -> Option<&str> {
    let Expr::Attribute(attribute) = expr else {
        return None;
    };
    matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "self")
        .then_some(attribute.attr.as_str())
}

/// Evidence for a changed membership over `self.<attr>` inside a plain
/// `@property` getter (#15490), when the test reads the property of an
/// instance it constructs with literal arguments. The attribute is the
/// constructor parameter the class stores once; a construction hits an
/// altered member when its literal argument equals that member and the old
/// and new membership results differ. Only a gap is returned: with every
/// altered member hit the existing verdict stands. None whenever the owner is
/// not a plain builtin property, no test relates by reading it, or the
/// attribute is not the one constructor argument.
fn property_member_gap(
    owner: &PythonOwner,
    owner_source: &str,
    (old, new): (&Site, &Site),
    extra_edit: bool,
    all_tests: &[super::PythonTest],
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> Option<PythonBoundaryEvidence> {
    let attr = new.parameter.strip_prefix("self.")?;
    let changed = owner_source.lines().nth(new.lines.0.checked_sub(1)?)?;
    if !super::property_read::is_property_owner(owner)
        || !super::property_read::owner_declares_plain_property(owner, owner_source, changed)
    {
        return None;
    }
    // The reads the rule saw must be every read of the property in the
    // related test files, and the class must be built nowhere else.
    if !super::property_read::property_constructions_complete(
        owner,
        owner_source,
        all_tests,
        related_candidates,
    ) {
        return None;
    }
    let constructions =
        super::property_read::property_read_constructions(owner, related_candidates)?;
    let parameter = super::property_read::constructor_parameter(owner, owner_source, attr)?;
    // A construction argument static evidence does not read (a constant, a
    // `**` expansion) may carry any altered member: the getter keeps its
    // limit rather than naming a gap.
    let passed: Vec<Option<Scalar>> = constructions
        .iter()
        .map(|construction| construction.literal_for(&parameter).and_then(scalar))
        .collect();
    if passed.iter().any(Option::is_none) {
        return None;
    }
    let unreadable = old
        .members
        .iter()
        .chain(&new.members)
        .any(|member| member.value.is_none());
    if unreadable || extra_edit {
        let readable = readable_altered(&old.members, &new.members);
        return Some(forced_gap(
            new,
            readable.first(),
            if extra_edit {
                "the changed line also edits code outside the collection, so no input reading can establish the edit is observed"
            } else {
                "a member of the collection is not a scalar literal static evidence reads, so no test input is placed on the altered members"
            },
        ));
    }
    let altered = altered_members(&old.members, &new.members)?;
    let holds = |side: &Site, value: &Scalar| {
        side.members
            .iter()
            .any(|member| member.value.as_ref() == Some(value))
    };
    let unhit: Vec<&Member> = altered
        .iter()
        .filter(|member| {
            !passed.iter().flatten().any(|value| {
                member.value.as_ref() == Some(value) && holds(old, value) != holds(new, value)
            })
        })
        .collect();
    let first = unhit.first()?;
    let shown: Vec<&str> = unhit.iter().map(|member| member.text.as_str()).collect();
    Some(PythonBoundaryEvidence {
        activation: BoundaryActivation::Missing,
        observed_calls: Default::default(),
        discriminator: Some(format!("{} == {}", subject_text(new), first.text)),
        observed_values: Vec::new(),
        reason: format!(
            "The edit changes `{} {}` for {} only, and no related test constructs `{}` with `{}` such a value before reading `{}`. Add a test case that constructs `{}` with {} and reads `{}`",
            subject_text(new),
            if new.negated { "not in" } else { "in" },
            shown.join(", "),
            owner.class_path,
            parameter.name(),
            owner.name,
            owner.class_path,
            first.text,
            owner.name,
        ),
    })
}

/// A gap for a plain `@property` getter that membership-tests `self.<attr>`
/// (#15490). Its discriminator names `self.<attr>`; every other shape is
/// `python_membership_member_gap`'s.
#[allow(
    clippy::too_many_arguments,
    reason = "the membership inputs plus the workspace tests that bound the construction evidence"
)]
pub(super) fn python_property_member_gap(
    sites: &MembershipSites,
    owner: &PythonOwner,
    owner_source: &str,
    changed_line: usize,
    line_text: &str,
    old_line_text: &str,
    all_tests: &[super::PythonTest],
    related_candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonBoundaryEvidence> {
    python_membership_member_gap(
        sites,
        owner,
        owner_source,
        changed_line,
        line_text,
        old_line_text,
        Some(all_tests),
        related_candidates,
        focus,
    )
    .filter(|evidence| {
        evidence
            .discriminator
            .as_deref()
            .is_some_and(|text| text.starts_with("self."))
    })
}

/// The owner parameters a computed subject reads.
enum ComputedParameter {
    None,
    One(String),
    Several,
}

fn computed_parameter(owner: &PythonOwner, site: &Site) -> ComputedParameter {
    let mut readable = site.parameter.split(',').filter(|name| {
        owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == *name)
    });
    let Some(first) = readable.next() else {
        return ComputedParameter::None;
    };
    if readable.next().is_some() {
        ComputedParameter::Several
    } else {
        ComputedParameter::One(first.to_string())
    }
}

/// Follows advice for a test no reading of this rule can place on the
/// boundary: without it the same finding repeats after a correct test is
/// written, and nothing says why (#20617).
const UNCONFIRMED_BY_RIPR: &str = "; ripr will keep reporting this change after that test is added, so confirm it by running the test against the old and the new code";

/// The gap for a computed operand the rule cannot evaluate: it names the
/// altered member without claiming an input evaluates to it.
fn unevaluable_gap(site: &Site, first: Option<&Member>) -> PythonBoundaryEvidence {
    let subject = subject_text(site);
    let operator = if site.negated { "not in" } else { "in" };
    let reach = first.map_or_else(
        || "any of the altered members".to_string(),
        |member| member.text.clone(),
    );
    PythonBoundaryEvidence {
        activation: BoundaryActivation::Missing,
        observed_calls: Default::default(),
        discriminator: first.map(|member| format!("{subject} == {}", member.text)),
        observed_values: Vec::new(),
        reason: format!(
            "The edit changes the members of a literal `{subject} {operator}` collection, and ripr cannot evaluate `{subject}` for the tested inputs, so it cannot tell whether any reaches {reach}{}",
            first
                .map(|member| format!(
                    ". Add a test case for which `{subject}` equals {}{UNCONFIRMED_BY_RIPR}",
                    member.text
                ))
                .unwrap_or_default()
        ),
    }
}

/// A gap that withholds `exposed` without reading rows, naming `first` as
/// the discriminator when one is readable.
fn forced_gap(site: &Site, first: Option<&Member>, why: &str) -> PythonBoundaryEvidence {
    let subject = subject_text(site);
    let operator = if site.negated { "not in" } else { "in" };
    PythonBoundaryEvidence {
        activation: BoundaryActivation::Missing,
        observed_calls: Default::default(),
        discriminator: first.map(|member| format!("{subject} == {}", member.text)),
        observed_values: Vec::new(),
        reason: format!(
            "The edit changes the members of a literal `{subject} {operator}` collection, and {why}{}",
            first
                .map(|member| format!(". Add a test case that passes {}", member.text))
                .unwrap_or_default()
        ),
    }
}

/// Whether the edit writes one member over another at the same position and
/// leaves the rest as they were.
fn is_one_replaced_member(old: &[Member], new: &[Member]) -> bool {
    old.len() == new.len() && old.iter().zip(new).filter(|(a, b)| !a.same(b)).count() == 1
}

/// Readable members present on one side only, without the kept-member
/// requirement.
fn readable_altered(old: &[Member], new: &[Member]) -> Vec<Member> {
    let mut altered: Vec<Member> = Vec::new();
    let one_side = |from: &[Member], other: &[Member]| -> Vec<Member> {
        from.iter()
            .filter(|member| member.value.is_some() && !other.iter().any(|o| o.same(member)))
            .cloned()
            .collect()
    };
    for member in one_side(old, new).into_iter().chain(one_side(new, old)) {
        if !altered.iter().any(|seen| seen.same(&member)) {
            altered.push(member);
        }
    }
    altered
}

fn subject_text(site: &Site) -> String {
    site.subject.clone()
}

/// A cheap pre-check before parsing: the line names `in`, or reads as
/// literal display elements (a line inside a multi-line display).
fn may_hold_membership(line: &str) -> bool {
    let line = strip_trailing_comment(line);
    mentions_identifier(line, "in") || element_line(line).is_some()
}

/// The literal elements of a line that holds only display elements, with
/// surrounding brackets, commas and a trailing `:` removed.
fn element_line(line: &str) -> Option<Vec<String>> {
    let text = strip_trailing_comment(line)
        .trim()
        .trim_start_matches(['(', '[', '{'])
        .trim_end_matches([')', ']', '}', ':', ','])
        .trim();
    if text.is_empty() {
        return None;
    }
    literal_elements(&format!("[{text}]")).filter(|elements| !elements.is_empty())
}

/// A change strictly inside one literal display cannot change the subject
/// or surrounding statement. Parse just that display, with only this line
/// restored. A delimiter change or ambiguous shape takes the full path.
fn restored_display(new: &Site, source: &str, line: usize, old: &str) -> Option<Site> {
    use crate::analysis::language::python::rustpython_substrate::Parse;

    let (first, last) = new.display_lines;
    if !(first < line && line < last) || element_line(old).is_none() {
        return None;
    }
    let display = source.get(new.display.0..new.display.1)?;
    let restored = replace_line(display, line - first + 1, old)?;
    let op = if new.negated { "not in" } else { "in" };
    let expression = format!("{} {op} {restored}", new.subject);
    if super::parse_budget::nesting_budget_reason(&expression).is_some() {
        return None;
    }
    let Expr::Compare(compare) = Expr::parse(&expression, "owner.py").ok()? else {
        return None;
    };
    let old = site(&SourceText::new(&expression), &compare)?;
    (old.display.1 == expression.len()).then_some(old)
}

fn replace_line(source: &str, line: usize, text: &str) -> Option<String> {
    let mut lines: Vec<&str> = source.split('\n').collect();
    let slot = lines.get_mut(line.checked_sub(1)?)?;
    let carriage = slot.ends_with('\r') && !text.ends_with('\r');
    let replacement = if carriage {
        format!("{text}\r")
    } else {
        text.to_string()
    };
    *slot = "";
    let mut joined = String::with_capacity(source.len() + text.len());
    for (index, part) in lines.iter().enumerate() {
        if index > 0 {
            joined.push('\n');
        }
        if index == line - 1 {
            joined.push_str(&replacement);
        } else {
            joined.push_str(part);
        }
    }
    Some(joined)
}

#[cfg(test)]
thread_local! {
    pub(super) static SITE_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The membership comparisons in one revision, in source order.
fn parse_sites(source: &str) -> Option<Vec<Site>> {
    #[cfg(test)]
    SITE_PARSES.with(|count| count.set(count.get() + 1));
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("owner.py"), source) else {
        return None;
    };
    let text = SourceText::new(source);
    let mut sites = Vec::new();
    visit_exprs_in_statements(&module.body, &mut |expr| {
        if let Expr::Compare(compare) = expr
            && let Some(site) = site(&text, compare)
        {
            sites.push(site);
        }
    });
    sites.sort_by_key(|site| site.display);
    sites.dedup_by_key(|site| site.display);
    Some(sites)
}

fn site(text: &SourceText<'_>, compare: &ast::ExprCompare) -> Option<Site> {
    let ([op], [display]) = (compare.ops.as_slice(), compare.comparators.as_slice()) else {
        return None;
    };
    let negated = match op {
        ast::CmpOp::In => false,
        ast::CmpOp::NotIn => true,
        _ => return None,
    };
    let elements = match display {
        Expr::Tuple(tuple) => &tuple.elts,
        Expr::List(list) => &list.elts,
        Expr::Set(set) => &set.elts,
        _ => return None,
    };
    let members = elements
        .iter()
        .map(|element| {
            let source = text_for_range(text, element.range());
            Member {
                value: scalar(source.trim()),
                text: source.trim().to_string(),
            }
        })
        .collect::<Vec<_>>();
    let (parameter, transform, arith) = match subject(&compare.left) {
        Some((parameter, transform)) => (parameter, transform, None),
        // Not a parameter name: only `property_member_gap` reads it.
        None if self_attribute(&compare.left).is_some() => (
            format!("self.{}", self_attribute(&compare.left)?),
            Transform::SelfAttribute,
            None,
        ),
        None => {
            // #18094: arithmetic or a call over parameters, not a transform
            // above. The owner parameter is resolved in `member_gap`.
            if !matches!(
                compare.left.as_ref(),
                Expr::BinOp(_) | Expr::UnaryOp(_) | Expr::Call(_)
            ) {
                return None;
            }
            let names = read_names(&compare.left);
            if names.is_empty() {
                return None;
            }
            (
                names.join(","),
                Transform::Computed,
                parse_arith(&compare.left),
            )
        }
    };
    let range = compare.range();
    let subject_source: String = text_for_range(text, compare.left.range())
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    Some(Site {
        parameter,
        arith,
        subject: subject_source,
        transform,
        negated,
        members,
        lines: (
            text.line_for_offset(usize::from(range.start())),
            text.line_for_offset(usize::from(range.end())),
        ),
        display: (
            usize::from(display.range().start()),
            usize::from(display.range().end()),
        ),
        display_lines: (
            text.line_for_offset(usize::from(display.range().start())),
            text.line_for_offset(usize::from(display.range().end())),
        ),
    })
}

/// A bare name, `name.lower()` / `.casefold()` / `.upper()` / `.strip()`, or
/// `str(name)`.
fn subject(expr: &Expr) -> Option<(String, Transform)> {
    match expr {
        Expr::Name(name) => Some((name.id.to_string(), Transform::Identity)),
        Expr::Attribute(attribute) => match attribute.value.as_ref() {
            Expr::Name(name) if !matches!(name.id.as_str(), "self" | "cls") => {
                Some((name.id.to_string(), Transform::Attribute))
            }
            _ => None,
        },
        Expr::Call(call) if call.keywords.is_empty() => {
            match (call.func.as_ref(), call.args.as_slice()) {
                (Expr::Attribute(attribute), []) => {
                    let Expr::Name(name) = attribute.value.as_ref() else {
                        return None;
                    };
                    let transform = match attribute.attr.as_str() {
                        "lower" | "casefold" => Transform::Lower,
                        "upper" => Transform::Upper,
                        "strip" => Transform::Strip,
                        _ => return None,
                    };
                    Some((name.id.to_string(), transform))
                }
                (Expr::Name(function), [Expr::Name(name)]) if function.id.as_str() == "str" => {
                    Some((name.id.to_string(), Transform::Str))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// The one old/new comparison pair whose members differ, with every other
/// comparison on the line unchanged and the same subject and operator.
fn changed_pair<'a>(old: &[&'a Site], new: &[&'a Site]) -> Option<(&'a Site, &'a Site)> {
    if old.len() != new.len() || new.is_empty() {
        return None;
    }
    let mut changed = old
        .iter()
        .copied()
        .zip(new.iter().copied())
        .filter(|(old, new)| {
            old.members.len() != new.members.len()
                || old
                    .members
                    .iter()
                    .zip(&new.members)
                    .any(|(left, right)| !left.same(right))
        });
    let (old_site, new_site) = changed.next()?;
    if changed.next().is_some()
        || old_site.parameter != new_site.parameter
        || old_site.subject != new_site.subject
        || old_site.negated != new_site.negated
    {
        return None;
    }
    Some((old_site, new_site))
}

/// The text of `line` outside the display span, whitespace-normalized.
fn outside_display(source: &str, line: usize, display: (usize, usize)) -> Option<String> {
    let mut start = 0usize;
    for _ in 1..line {
        start += source.get(start..)?.find('\n')? + 1;
    }
    let end = source
        .get(start..)?
        .find('\n')
        .map_or(source.len(), |offset| start + offset);
    let before = source.get(start..display.0.clamp(start, end))?;
    let after = source.get(display.1.clamp(start, end)..end)?;
    let joined = format!(
        "{}\u{0}{}",
        strip_trailing_comment(before),
        strip_trailing_comment(after)
    );
    Some(joined.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// A line of literal elements inside a display an `in` comparison owns,
/// whose old side could not be paired: withhold `exposed`.
fn element_line_fallback(
    owner: &PythonOwner,
    new_sites: &[&Site],
    line_text: &str,
    old_line_text: &str,
) -> Option<PythonBoundaryEvidence> {
    let new_elements = element_line(line_text)?;
    let old_elements = element_line(old_line_text)?;
    let site = new_sites.iter().find(|site| {
        owner
            .parameters
            .iter()
            .any(|parameter| parameter.name == site.parameter)
    })?;
    let altered: Vec<&String> = old_elements
        .iter()
        .filter(|element| !new_elements.contains(element))
        .chain(
            new_elements
                .iter()
                .filter(|element| !old_elements.contains(element)),
        )
        .collect();
    let first = altered.first()?;
    Some(PythonBoundaryEvidence {
        activation: BoundaryActivation::Missing,
        observed_calls: Default::default(),
        discriminator: Some(format!("{} == {first}", subject_text(site))),
        observed_values: Vec::new(),
        reason: format!(
            "The edit changes the members of a literal `{} {}` collection, and static evidence cannot pair the old comparison to place a test input on them. Add a test case that passes {first}",
            subject_text(site),
            if site.negated { "not in" } else { "in" },
        ),
    })
}

/// The compared value of one scalar literal, or None when static evidence
/// cannot read it (an escape inside a string).
fn scalar(text: &str) -> Option<Scalar> {
    match text {
        "True" => return Some(Scalar::Number("1".to_string())),
        "False" => return Some(Scalar::Number("0".to_string())),
        "None" => return Some(Scalar::None),
        _ => {}
    }
    if let Some(number) = super::boundary::canonical_decimal(text) {
        return Some(Scalar::Number(number));
    }
    let content = python_string_literal_value(text)?;
    (!content.contains('\\')).then_some(Scalar::Text(content))
}

/// Members present on one side only, after Python equality. None for a
/// whole-collection replacement (no member kept) or when nothing changed.
fn altered_members(old: &[Member], new: &[Member]) -> Option<Vec<Member>> {
    let contains = |side: &[Member], member: &Member| side.iter().any(|other| other.same(member));
    let removed: Vec<&Member> = old.iter().filter(|m| !contains(new, m)).collect();
    let added: Vec<&Member> = new.iter().filter(|m| !contains(old, m)).collect();
    let kept = old.iter().any(|m| contains(new, m));
    if !kept {
        return None;
    }
    let mut altered: Vec<Member> = Vec::new();
    for member in removed.into_iter().chain(added) {
        if !contains(&altered, member) {
            altered.push(member.clone());
        }
    }
    (!altered.is_empty()).then_some(altered)
}

/// How the owner binds the parameter before the comparison that starts at
/// 0-based line `compare_index`: never, by one case normalization
/// (`val = val.lower()`) outside any loop, by integer arithmetic of itself
/// ([`arithmetic_rebinding`]), or in a way this rule does not model (any other
/// binding, or any binding inside a loop around the comparison).
fn subject_rebinding(
    owner: &PythonOwner,
    owner_source: &str,
    compare_index: usize,
    subject: &str,
) -> Option<Rebinding> {
    let lines: Vec<&str> = owner_source.lines().collect();
    let compare_indent = leading_whitespace(lines.get(compare_index)?);
    let loop_enclosed = lines
        .get(owner.start_line.min(compare_index)..compare_index)?
        .iter()
        .any(|raw| {
            let trimmed = raw.trim_start();
            (trimmed.starts_with("for ") || trimmed.starts_with("while "))
                && leading_whitespace(raw) < compare_indent
        });
    // A `while` comparison re-reads the subject after its own body runs.
    let compare_is_loop = lines.get(compare_index)?.trim_start().starts_with("while ");
    let mut normalization: Option<Normalization> = None;
    let mut arithmetic: Vec<Arith> = Vec::new();
    for (index, line) in owner_binding_lines(owner_source, owner, subject) {
        if loop_enclosed || (index == compare_index && (line.contains(":=") || line.contains(';')))
        {
            // Inside a loop, or a walrus or `;`-separated earlier statement on
            // the comparison line itself, which can bind before `in` reads the
            // subject. A plain `val = val in (...)` assigns only after the
            // comparison has read the call input.
            return Some(Rebinding::Unmodelled);
        }
        if index > compare_index && compare_is_loop {
            return Some(Rebinding::Unmodelled);
        }
        if index >= compare_index {
            // Runs after the comparison, outside any loop around it.
            continue;
        }
        let Some(case) = normalization_case(strip_trailing_comment(line), subject) else {
            let Some(value) = arithmetic_rebinding(owner, owner_source, index, subject) else {
                return Some(Rebinding::Unmodelled);
            };
            arithmetic.push(value);
            continue;
        };
        let str_guarded = str_guarded(&lines, index, subject);
        match &mut normalization {
            Some(seen) if seen.case != case => return Some(Rebinding::Unmodelled),
            Some(seen) => seen.str_guarded &= str_guarded,
            None => normalization = Some(Normalization { case, str_guarded }),
        }
    }
    Some(match normalization {
        // A string method and integer arithmetic of one name do not mix.
        Some(_) if !arithmetic.is_empty() => Rebinding::Unmodelled,
        Some(normalization) => Rebinding::Normalized(normalization),
        None if arithmetic.is_empty() => Rebinding::Never,
        None => Rebinding::Arithmetic(arithmetic),
    })
}

/// The value `subject = <integer arithmetic of subject>` binds, when the one
/// statement that starts on 0-based line `index` is that assignment and
/// stands directly in the owner's body, so it runs on every call that gets
/// past it. An assignment under an `if`, `try` or `with`, one that reads
/// another name, and a docstring line that looks like one read as `None`.
fn arithmetic_rebinding(
    owner: &PythonOwner,
    owner_source: &str,
    index: usize,
    subject: &str,
) -> Option<Arith> {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("owner.py"), owner_source) else {
        return None;
    };
    let text = SourceText::new(owner_source);
    let mut value = None;
    visit_statements(&module.body, &mut |stmt| {
        let (name, body) = match stmt {
            ast::Stmt::FunctionDef(def) => (&def.name, &def.body),
            ast::Stmt::AsyncFunctionDef(def) => (&def.name, &def.body),
            _ => return,
        };
        // A same-named line in a nested function binds that function's local.
        if name.as_str() != owner.name || line_for_range_end(&text, stmt.range()) != owner.end_line
        {
            return;
        }
        let mut on_line = body
            .iter()
            .filter(|inner| line_for_range_start(&text, inner.range()) == index + 1);
        if let (Some(ast::Stmt::Assign(assign)), None) = (on_line.next(), on_line.next())
            && let [Expr::Name(target)] = assign.targets.as_slice()
            && target.id.as_str() == subject
        {
            value = parse_arith(&assign.value);
        }
    });
    value.filter(|value| value.reads_only(subject))
}

/// Whether the nearest non-blank line above `index` is a less indented
/// `if isinstance(<subject>, str):` header.
fn str_guarded(lines: &[&str], index: usize, subject: &str) -> bool {
    let Some(raw) = lines.get(index) else {
        return false;
    };
    let indent = leading_whitespace(raw);
    let Some(header) = lines
        .get(..index)
        .and_then(|before| before.iter().rev().find(|line| !line.trim().is_empty()))
    else {
        return false;
    };
    let compact: String = strip_trailing_comment(header)
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    leading_whitespace(header) < indent && compact == format!("ifisinstance({subject},str):")
}

fn normalization_case(line: &str, subject: &str) -> Option<Case> {
    let compact: String = line.chars().filter(|ch| !ch.is_whitespace()).collect();
    let call = compact.strip_prefix(&format!("{subject}={subject}."))?;
    match call {
        "lower()" | "casefold()" => Some(Case::Lower),
        "upper()" => Some(Case::Upper),
        _ => None,
    }
}

/// Whether the row passes `member` and the old and new membership results
/// for that input are both readable and differ.
fn row_hits(row: &CallRow, member: &Member, old: &Site, new: &Site, rebinding: &Rebinding) -> bool {
    let Some(binding) = row.bindings.get(&new.parameter) else {
        return false;
    };
    let Some(value) = scalar(&binding.value) else {
        return false;
    };
    let steps: &[Arith] = match rebinding {
        Rebinding::Arithmetic(steps) => steps,
        _ => &[],
    };
    let value = if new.transform == Transform::Computed || !steps.is_empty() {
        // The row input must reach the comparison unchanged or through
        // integer arithmetic of itself, and evaluate through the expression
        // to the value that is compared.
        let (Rebinding::Never | Rebinding::Arithmetic(_), Scalar::Number(text)) =
            (rebinding, &value)
        else {
            return false;
        };
        let compared = match new.transform {
            Transform::Identity => None,
            Transform::Computed if new.arith.is_some() => new.arith.as_ref(),
            _ => return false,
        };
        let Some((input, bound)) = exact_input(&binding.value, text) else {
            return false;
        };
        let computed = steps
            .iter()
            .chain(compared)
            .try_fold(input, |value, step| step.eval(&new.parameter, value, bound));
        let Some(computed) = computed else {
            return false;
        };
        Scalar::Number(computed.to_string())
    } else {
        value
    };
    match rebinding {
        Rebinding::Never | Rebinding::Arithmetic(_) => {}
        Rebinding::Unmodelled => return false,
        Rebinding::Normalized(normalization) => match &value {
            // A normalized string keeps its value only when the
            // normalization leaves it unchanged; otherwise static evidence
            // does not place it.
            Scalar::Text(content) => {
                let transform = match normalization.case {
                    Case::Lower => Transform::Lower,
                    Case::Upper => Transform::Upper,
                };
                if !leaves_unchanged(transform, content) {
                    return false;
                }
            }
            // A non-string under an unguarded `val.lower()` raises before
            // the membership test runs.
            _ if !normalization.str_guarded => return false,
            _ => {}
        },
    }
    if !matches!(new.transform, Transform::Identity | Transform::Computed) {
        // The comparison transforms the parameter itself: only a string the
        // transform leaves unchanged is placed.
        let Scalar::Text(content) = &value else {
            return false;
        };
        if !leaves_unchanged(new.transform, content) {
            return false;
        }
    }
    let holds = |side: &Site| {
        side.members
            .iter()
            .any(|m| m.value.as_ref() == Some(&value))
    };
    member.value.as_ref() == Some(&value) && holds(old) != holds(new)
}

/// The integer a call input places and the magnitude every evaluation step
/// must stay within. An integer spelling is exact; a float spelling counts
/// only when integral and at most 2^53 (every integer up to there is a
/// double), and then its arithmetic must stay within 2^53 too.
fn exact_input(raw: &str, canonical: &str) -> Option<(i128, i128)> {
    const FLOAT_EXACT: i128 = 1 << 53;
    let input = canonical.parse::<i128>().ok()?;
    let raw = raw.trim();
    if !raw.contains('.') {
        return Some((input, i128::MAX));
    }
    let float = raw.parse::<f64>().ok()?;
    (float.is_finite() && float.fract() == 0.0 && input.abs() <= FLOAT_EXACT)
        .then_some((input, FLOAT_EXACT))
}

/// Whether `transform` maps the ASCII string `content` to itself.
fn leaves_unchanged(transform: Transform, content: &str) -> bool {
    if !content.is_ascii() {
        return false;
    }
    match transform {
        Transform::Identity | Transform::Str => true,
        Transform::Attribute => false,
        Transform::Lower => content.to_ascii_lowercase() == content,
        Transform::Upper => content.to_ascii_uppercase() == content,
        Transform::Strip => {
            // Python strips every `str.isspace` character, which in ASCII
            // is `\t\n\x0b\x0c\r`, `\x1c`-`\x1f` and the space.
            let space = |ch: char| {
                ch.is_ascii_whitespace() || ch == '\x0b' || ('\x1c'..='\x1f').contains(&ch)
            };
            !content.starts_with(space) && !content.ends_with(space)
        }
        Transform::SelfAttribute => false,
        Transform::Computed => false,
    }
}

fn observed_subject_values(subject: &str, rows: &[CallRow]) -> Vec<ValueFact> {
    let mut facts: Vec<ValueFact> = rows
        .iter()
        .filter_map(|row| {
            let binding = row.bindings.get(subject)?;
            (!binding.from_default).then(|| ValueFact {
                file: Some(row.file.clone()),
                line: row.line,
                text: row.text.clone(),
                value: format!("{subject} = {}", binding.value),
                context: ValueContext::FunctionArgument,
            })
        })
        .collect();
    crate::analysis::classify::sort_value_facts(&mut facts);
    facts.dedup();
    facts
}
