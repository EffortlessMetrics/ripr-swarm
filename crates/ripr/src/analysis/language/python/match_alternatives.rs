//! Activation of an edit to a Python literal `case a | b` pattern (#15691).
mod whole_arm;
pub(super) use whole_arm::{WholeArmEdit, whole_arm_edits};

use super::approx_band::parse_expression;
use super::assertion_selection::PythonAssertionFocus;
use super::boundary::{
    BoundaryActivation, PythonBoundaryEvidence, strong_owner_call_rows_as_written,
    unrebound_constants,
};
use super::module_constants::visit_statements;
use super::module_parse::parse_module_shared;
use super::module_value::with_line_replaced;
use super::related_tests::{
    PythonRelatedCandidate, owner_class_locals, owner_method_bound_locals, owner_module_callees,
};
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_end, line_for_range_start, text_for_range};
use super::{PythonFramework, PythonOwner, expr_full_name};
use crate::domain::OracleStrength;
use rustpython_parser::ast::{self, Constant, Expr, Mod, Pattern, Ranged, Stmt};

// Integral floats have an exact integer value, even beyond the point where
// converting a neighboring Python integer to f64 would round it.
fn literal(expr: &Expr) -> Option<Constant> {
    let value = match expr {
        Expr::Constant(value) => value.value.clone(),
        Expr::UnaryOp(unary) if unary.op == ast::UnaryOp::USub => match literal(&unary.operand)? {
            Constant::Int(n) => Constant::Int(-n),
            Constant::Float(n) => Constant::Float(-n),
            Constant::Complex { real, imag } => Constant::Complex {
                real: -real,
                imag: -imag,
            },
            _ => return None,
        },
        // Python permits a signed real literal plus/minus an imaginary literal
        // in a value pattern. Its real part is converted to binary64.
        Expr::BinOp(binary) => {
            let real = match literal(&binary.left)? {
                Constant::Int(n) => n
                    .to_string()
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())?,
                Constant::Float(n) => n,
                _ => return None,
            };
            let Expr::Constant(right) = binary.right.as_ref() else {
                return None;
            };
            let Constant::Complex { real: 0.0, imag } = right.value else {
                return None;
            };
            match binary.op {
                ast::Operator::Add => Constant::Complex { real, imag },
                ast::Operator::Sub => Constant::Complex { real, imag: -imag },
                _ => return None,
            }
        }
        _ => return None,
    };
    // A complex number with no imaginary component compares as its real part.
    let value = match value {
        Constant::Complex { real, imag: 0.0 } => Constant::Float(real),
        other => other,
    };
    match value {
        Constant::Float(n) if n.fract() == 0.0 => {
            Some(Constant::Int(format!("{n:.0}").parse().ok()?))
        }
        Constant::Str(_)
        | Constant::Bytes(_)
        | Constant::Int(_)
        | Constant::Float(_)
        | Constant::Complex { .. }
        | Constant::Bool(_)
        | Constant::None => Some(value),
        _ => None,
    }
}

struct Alternative {
    value: Constant,
    spelling: String,
}

impl Alternative {
    fn accepts(&self, input: &Constant) -> bool {
        // Singleton patterns are identity tests. In the other direction a
        // numeric pattern compares equal to a boolean input (case 1 takes True).
        match (&self.value, input) {
            (Constant::Int(n), Constant::Bool(b)) => *n == u8::from(*b).into(),
            (pattern, value) => pattern == value,
        }
    }
}

fn pattern_literal(pattern: &Pattern) -> Option<Constant> {
    match pattern {
        Pattern::MatchValue(p) => literal(&p.value),
        Pattern::MatchSingleton(p) => Some(p.value.clone()),
        _ => None,
    }
}

#[derive(Default)]
struct Alternatives {
    literals: Vec<Alternative>,
    has_nonliteral: bool,
    unresolved: bool,
}

impl Alternatives {
    fn read(pattern: &Pattern, text: &str) -> Self {
        let mut members = Self::default();
        members.collect(pattern, text);
        members
    }

    fn collect(&mut self, pattern: &Pattern, text: &str) {
        if let Pattern::MatchOr(or) = pattern {
            for member in &or.patterns {
                self.collect(member, text);
            }
            return;
        }
        if let Some(value) = pattern_literal(pattern) {
            self.literals.push(Alternative {
                value,
                spelling: text_for_range(text, pattern.range()),
            });
        } else {
            // No built-in scalar read by literal(), including str or bytes,
            // matches a sequence pattern. Limit the known miss to literal
            // elements so an invalid binding in an OR never earns credit.
            let scalar_misses = matches!(pattern, Pattern::MatchSequence(seq)
                if seq.patterns.iter().all(|p| pattern_literal(p).is_some()));
            self.unresolved |= !scalar_misses;
            self.has_nonliteral = true;
        }
    }

    fn accepts_literal(&self, input: &Constant) -> bool {
        self.literals.iter().any(|member| member.accepts(input))
    }
}

struct Case {
    subject: String,
    arm: (usize, usize),
    entered_directly: bool,
    alternatives: Alternatives,
    or_pattern: bool,
    case_count: usize,
    // An earlier nonliteral pattern could already take the row. Even a
    // guarded literal can only be ruled out when its pattern misses.
    earlier: Vec<Alternatives>,
    guarded: bool,
    whole_returns: Option<whole_arm::Returns>,
}

enum CaseLocation {
    PatternLine(usize),
    WholeArm(usize),
    Arm(usize, usize),
}

fn case_at(owner: &PythonOwner, source: &str, at: CaseLocation) -> Option<Case> {
    let module = parse_module_shared(&owner.file, source).ok()?;
    let Mod::Module(module) = module.as_ref() else {
        return None;
    };
    let text = SourceText::new(source);
    let mut entry = None;
    let mut found = None;
    visit_statements(&module.body, &mut |stmt| {
        if let Stmt::FunctionDef(function) = stmt
            && line_for_range_start(&text, function.range()) == owner.start_line
        {
            entry = function
                .body
                .iter()
                .find(|stmt| match stmt {
                    Stmt::Pass(_) => false,
                    Stmt::Expr(expr) if matches!(expr.value.as_ref(), Expr::Constant(_)) => false,
                    _ => true,
                })
                .map(Ranged::range);
        }
        let Stmt::Match(stmt) = stmt else { return };
        let Expr::Name(name) = stmt.subject.as_ref() else {
            return;
        };
        if !owner.parameters.iter().any(|p| p.name == name.id.as_str()) {
            return;
        }
        for (index, case) in stmt.cases.iter().enumerate() {
            let range = case.pattern.range();
            let header = line_for_range_start(&text, stmt.range());
            let selected = match at {
                CaseLocation::PatternLine(line) | CaseLocation::WholeArm(line) => {
                    (line_for_range_start(&text, range)..=line_for_range_end(&text, range))
                        .contains(&line)
                }
                CaseLocation::Arm(h, i) => (header, index) == (h, i),
            };
            if selected {
                found = Some(Case {
                    arm: (header, index),
                    subject: name.id.to_string(),
                    entered_directly: entry == Some(stmt.range()),
                    alternatives: Alternatives::read(&case.pattern, source),
                    or_pattern: matches!(case.pattern, Pattern::MatchOr(_)),
                    case_count: stmt.cases.len(),
                    earlier: stmt.cases[..index]
                        .iter()
                        .map(|prior| Alternatives::read(&prior.pattern, source))
                        .collect(),
                    guarded: case.guard.is_some(),
                    whole_returns: matches!(at, CaseLocation::WholeArm(_))
                        .then(|| whole_arm::Returns::read(&stmt.cases[index..], source)),
                });
            }
        }
    });
    found
}

impl Case {
    fn selects(&self, input: &Constant) -> bool {
        self.alternatives.accepts_literal(input)
    }

    fn reaches(&self, input: &Constant) -> bool {
        !self.guarded
            && !self.alternatives.unresolved
            && self
                .earlier
                .iter()
                .all(|prior| !prior.has_nonliteral && !prior.accepts_literal(input))
    }
}

/// The literal an expression spells, read from its source text.
fn literal_text(text: &str) -> Option<Constant> {
    parse_expression(text).and_then(|expr| literal(&expr))
}

// The value of a test-local name bound once to a literal the shared reader
// does not read, such as the complex number `y = 1+2j`.
fn bound_local(
    candidate: &PythonRelatedCandidate<'_>,
    line: usize,
    name: &str,
) -> Option<Constant> {
    let test = candidate.test;
    let source = test.body_text.lines().nth(line.checked_sub(test.line)?)?;
    let call_start = source.as_ptr().addr() - test.body_text.as_ptr().addr();
    let text = super::test_local_literal::test_local_value(test, name, call_start, |text| {
        literal_text(text).is_some().then(|| text.to_string())
    })?;
    literal_text(&text)
}

enum PinnedInput {
    Literal(Constant),
    /// The call leaves the subject to its declared default.
    Default,
    /// The subject arrives through a value the shared row reader binds, or,
    /// when the argument is a bare name, through that name.
    RowBinding {
        name: Option<String>,
    },
    /// The asserted call cannot run as written: the owner refuses its
    /// arguments, or the expected value is one the test does not establish.
    Refused,
}

// Read an actual direct assertion on the owner. An unrelated strong assert
// must not donate its strength to a discarded call, including one in an
// assertion message. Simple expected operands rule out a second owner call.
fn pinned_input(
    owner: &PythonOwner,
    candidate: &PythonRelatedCandidate<'_>,
    line: usize,
    subject: &str,
    focus: &PythonAssertionFocus,
) -> Option<(PinnedInput, Option<Constant>)> {
    let test = candidate.test;
    let source = test.body_text.lines().nth(line.checked_sub(test.line)?)?;
    let assertion = test.assertions.iter().find(|a| {
        a.line == line
            && a.text.trim() == source.trim()
            && focus.admits(a)
            && a.oracle_strength.rank() >= OracleStrength::Strong.rank()
    })?;
    let Ok(Mod::Module(module)) = parse_module_result(&test.file, assertion.text.trim()) else {
        return None;
    };
    let (left, right) = match module.body.as_slice() {
        [Stmt::Assert(stmt)] if stmt.msg.is_none() => {
            let Expr::Compare(compare) = stmt.test.as_ref() else {
                return None;
            };
            let ([ast::CmpOp::Eq | ast::CmpOp::Is], [right]) =
                (compare.ops.as_slice(), compare.comparators.as_slice())
            else {
                return None;
            };
            (compare.left.as_ref(), right)
        }
        [Stmt::Expr(stmt)] if test.framework == PythonFramework::Unittest => {
            let Expr::Call(assertion) = stmt.value.as_ref() else {
                return None;
            };
            let Expr::Attribute(method) = assertion.func.as_ref() else {
                return None;
            };
            if method.attr.as_str() != "assertEqual" || !assertion.keywords.is_empty() {
                return None;
            }
            let [left, right] = assertion.args.as_slice() else {
                return None;
            };
            (left, right)
        }
        _ => return None,
    };
    let (call, expected) = match (left, right) {
        (Expr::Call(call), expected) | (expected, Expr::Call(call)) => (call, expected),
        _ => return None,
    };
    if let Expr::Name(name) = expected {
        let name = name.id.as_str();
        let assertion_start = source.as_ptr().addr() - test.body_text.as_ptr().addr();
        let parametrized = test
            .parametrize
            .as_ref()
            .is_some_and(|cases| cases.binds(name));
        if !parametrized
            && super::test_local_literal::test_local_literal(test, name, assertion_start).is_none()
            && super::test_local_literal::test_module_constant(test, name).is_none()
        {
            return Some((PinnedInput::Refused, None));
        }
        // A parametrized expected value the shared reader cannot read in
        // every case (a cell that names another name) collects nowhere.
        if parametrized
            && test.parametrize.as_ref().is_some_and(|cases| {
                cases.cases.iter().any(|case| {
                    case.get(name)
                        .is_none_or(|value| super::boundary::literal_value(value).is_none())
                })
            })
        {
            return Some((PinnedInput::Refused, None));
        }
    } else if literal(expected).is_none() {
        return None;
    }
    // A literal expression such as 1+2j binds as directly as a plain operand
    // and can neither call the owner again nor raise.
    let literal_or_plain =
        |value: &Expr| super::range_activation::plain_argument(value) || literal(value).is_some();
    if !super::range_activation::valid_owner_call_with(owner, call, literal_or_plain) {
        return Some((PinnedInput::Refused, None));
    }
    let callee = expr_full_name(&call.func)?;
    let is_owner = owner_module_callees(test, owner).contains(&callee)
        || owner
            .qualified_name
            .rsplit_once('.')
            .is_some_and(|(class, method)| {
                owner_class_locals(test, owner, class)
                    .into_iter()
                    .chain(owner_method_bound_locals(test, owner, class, method))
                    .any(|receiver| callee == format!("{receiver}.{method}"))
            });
    if !is_owner {
        return None;
    }
    let positional = owner
        .parameters
        .iter()
        .skip(super::range_activation::receiver_skip(owner)?)
        .filter(|p| !p.keyword_only)
        .position(|p| p.name == subject);
    let argument = positional.and_then(|i| call.args.get(i)).or_else(|| {
        call.keywords
            .iter()
            .find(|kw| kw.arg.as_ref().is_some_and(|name| name.as_str() == subject))
            .map(|kw| &kw.value)
    });
    // The shared row reader binds names, parametrization and defaults. A
    // literal written directly in the observed call is also native evidence,
    // including byte strings and non-decimal numerals outside that reader,
    // and so is the default the call leaves the subject to.
    let input = if let Some(argument) = argument {
        if let Some(value) = literal(argument) {
            PinnedInput::Literal(value)
        } else {
            PinnedInput::RowBinding {
                name: match argument {
                    Expr::Name(name) => Some(name.id.to_string()),
                    _ => None,
                },
            }
        }
    } else if owner
        .parameters
        .iter()
        .any(|p| p.name == subject && p.default.as_deref().and_then(literal_text).is_some())
    {
        PinnedInput::Default
    } else {
        PinnedInput::RowBinding { name: None }
    };
    Some((input, literal(expected)))
}

fn witnessed_inputs(
    owner: &PythonOwner,
    subject: &str,
    eligible: bool,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    witnesses: impl Fn(&Constant, Option<&Constant>) -> bool,
) -> Option<Vec<Constant>> {
    let mut inputs = Vec::new();
    // Before this first statement a bare parameter still has its call value
    // and no enclosing guard or early exit can have diverted the call.
    if eligible {
        let skip = super::range_activation::receiver_skip(owner)?;
        let constants = unrebound_constants(owner, candidates);
        for candidate in candidates {
            let (rows, gaps) = strong_owner_call_rows_as_written(
                owner,
                &constants,
                std::slice::from_ref(candidate),
                focus,
            );
            // A test witnesses only when each of its calls to the owner can
            // run: the shared reader bound every other parameter and lost no
            // call (an unpack or a comment in an argument list), the asserted
            // call is one the owner takes, and the subject is a literal, a
            // default, a bound local, or a value that reader bound. An
            // argument the test does not bind raises before or after the
            // asserted call, and the test then fails on both versions.
            let mut runs = !gaps;
            let mut witnessed = Vec::new();
            let mut observed_lines = std::collections::BTreeMap::new();
            for row in rows {
                runs &= owner
                    .parameters
                    .iter()
                    .skip(skip)
                    .filter(|parameter| parameter.name != subject)
                    .all(|parameter| row.bindings.contains_key(&parameter.name));
                let pin = observed_lines
                    .entry(row.line)
                    .or_insert_with(|| pinned_input(owner, candidate, row.line, subject, focus));
                let expected = pin.as_ref().and_then(|(_, expected)| expected.as_ref());
                let pin = pin.as_ref().map(|(input, _)| input);
                let bound_local = |name: &str| bound_local(candidate, row.line, name);
                let value = match pin {
                    Some(PinnedInput::Literal(value)) => Some(value.clone()),
                    Some(PinnedInput::Default) => owner
                        .parameters
                        .iter()
                        .find(|p| p.name == subject)
                        .and_then(|p| p.default.as_deref())
                        .and_then(literal_text),
                    Some(PinnedInput::RowBinding { name }) => row
                        .bindings
                        .get(subject)
                        .and_then(|binding| literal_text(&binding.value))
                        .or_else(|| name.as_deref().and_then(bound_local)),
                    Some(PinnedInput::Refused) | None => None,
                };
                runs &= match pin {
                    Some(PinnedInput::Literal(_) | PinnedInput::Default) => true,
                    Some(PinnedInput::RowBinding { .. }) => {
                        value.is_some() || row.bindings.contains_key(subject)
                    }
                    Some(PinnedInput::Refused) => false,
                    None => row.bindings.contains_key(subject),
                };
                if let Some(value) = value
                    && witnesses(&value, expected)
                {
                    witnessed.push(value);
                }
            }
            if runs {
                inputs.extend(witnessed);
            }
        }
    }
    Some(inputs)
}

pub(super) fn missing(
    owner: &PythonOwner,
    source: &str,
    line: usize,
    counterpart: &str,
    isolated: bool,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<PythonBoundaryEvidence> {
    let new = case_at(owner, source, CaseLocation::PatternLine(line))?;
    // A blank counterpart removes one physical alternative line and keeps all
    // other byte-line coordinates intact. Locate the same arm even when its
    // shortened pattern now ends before the changed line.
    let old_source = with_line_replaced(source, line, counterpart)?;
    let old = case_at(owner, &old_source, CaseLocation::Arm(new.arm.0, new.arm.1))?;
    // For mixed patterns, both sides must contain a structural member and
    // identify the same arm. A whole case insertion/deletion can leave the
    // neighboring arm at the old index, even with identical pattern text.
    if old.subject != new.subject
        || (!old.or_pattern && !new.or_pattern)
        || old.alternatives.has_nonliteral != new.alternatives.has_nonliteral
        || (new.alternatives.has_nonliteral && old.case_count != new.case_count)
    {
        return None;
    }
    // An alternative changes while no retained one takes its input: beside
    // `case 1` a dropped `True` selects nothing new or lost.
    let changed = |a: &Alternative, other: &Case| !other.selects(&a.value);
    let mut altered = old
        .alternatives
        .literals
        .iter()
        .filter(|a| changed(a, &new))
        .chain(
            new.alternatives
                .literals
                .iter()
                .filter(|a| changed(a, &old)),
        )
        .peekable();
    let any_change = altered.peek().is_some();
    if !any_change {
        // The arm's suite or guard can change on the same line, or a repeated
        // alternative can be dropped, while the literal values stay the same.
        // No input selects the arm differently, so the arm's existing gate
        // owns that edit.
        return None;
    }
    let inputs = witnessed_inputs(
        owner,
        &new.subject,
        isolated && new.entered_directly && old.entered_directly,
        candidates,
        focus,
        |value, _| {
            new.reaches(value) && old.reaches(value) && new.selects(value) != old.selects(value)
        },
    )?;
    let missing = altered.find(|a| !inputs.iter().any(|input| a.accepts(input)));
    if any_change && missing.is_none() {
        return None;
    }
    // No test call witnesses the edit, but the owner can run again inside
    // one with a value no test spells (#19548): nothing to ask a test for.
    if owner.term_facts.runs_beyond_test_calls() {
        return None;
    }
    let discriminator = missing.filter(|a| {
        old.reaches(&a.value)
            && new.reaches(&a.value)
            && old.selects(&a.value) != new.selects(&a.value)
    });
    Some(missing_evidence(
        &new.subject,
        discriminator,
        format!(
            "No strong related test row establishes that this edit changes the arm selected by `match {}`. Check earlier arms and pin the result for a distinguishing input",
            new.subject
        ),
    ))
}

fn missing_evidence(
    subject: &str,
    missing: Option<&Alternative>,
    reason: String,
) -> PythonBoundaryEvidence {
    let discriminator = missing.map(|a| {
        let op = if matches!(a.value, Constant::Bool(_) | Constant::None) {
            "is"
        } else {
            "=="
        };
        format!("{subject} {op} {}", a.spelling)
    });
    PythonBoundaryEvidence {
        activation: BoundaryActivation::Missing,
        observed_calls: Default::default(),
        reason,
        discriminator,
        observed_values: Vec::new(),
    }
}
