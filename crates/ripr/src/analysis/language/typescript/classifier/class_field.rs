//! The argument equal to a fresh instance's literal field (#21925).
//!
//! Read the declaration only for a closed class and direct construction at
//! the assertion. An unknown value cannot establish a missing input.

use super::*;
use crate::domain::ConfidenceCap;
use TypeScriptPredicateActivation as Activation;
use oxc_ast::ast::{MethodDefinitionKind, NumericLiteral};
use std::collections::HashMap;

mod calls;

pub(super) struct Reading<'a> {
    pub(super) gap: Option<Gap>,
    pub(super) observer_order: Option<Vec<TypeScriptRelatedCandidate<'a>>>,
    activations: Vec<Activation>,
}

impl<'a> Reading<'a> {
    fn limited(gap: Gap) -> Self {
        Self {
            gap: Some(gap),
            observer_order: None,
            activations: Vec::new(),
        }
    }

    // Oracle metadata selects the last equally strong assertion. Move
    // the row with its activation. The classifier puts that row first on
    // the card after the indexed decisions, including on a failed check.
    fn focus(mut self, rows: &[TypeScriptRelatedCandidate<'a>], index: usize) -> Self {
        let mut order = rows.to_vec();
        order[index..].rotate_left(1);
        if !self.activations.is_empty() {
            self.activations[index..].rotate_left(1);
        }
        self.observer_order = Some(order);
        self
    }

    pub(super) fn apply(&self, rows: &mut [row_evidence::RowEvidence<'_>]) {
        // An unknown receiver cannot borrow a witness from argument text.
        for (index, row) in rows.iter_mut().enumerate() {
            row.activation = self
                .activations
                .get(index)
                .copied()
                .unwrap_or(Activation::Unresolved);
        }
    }
}

pub(super) struct Gap {
    pub(super) reason: String,
    pub(super) step: String,
    pub(super) cap: ConfidenceCap,
}

struct Threshold {
    value: i64,
    taken: i64,
    other: i64,
}

impl Threshold {
    fn result(&self, op: &str, input: i64) -> Option<i64> {
        let taken = match op {
            ">" => input > self.value,
            ">=" => input >= self.value,
            "<" => input < self.value,
            "<=" => input <= self.value,
            _ => return None,
        };
        Some(if taken { self.taken } else { self.other })
    }
}

struct Check {
    offset: u32,
    input: i64,
    expected: i64,
}

/// This local spelling can identify a field for the limitation. It never
/// supplies a value or a witness, even when the declaration is unambiguous.
fn names_this(owner: &TypeScriptOwner, receiver: &str) -> bool {
    is_bare_identifier(receiver)
        && owner.source_text.as_deref().is_some_and(|body| {
            body.lines().any(|line| {
                let line = line.split_once("//").map_or(line, |(code, _)| code);
                let Some((binding, value)) = line.trim().split_once('=') else {
                    return false;
                };
                ["const ", "let ", "var "]
                    .into_iter()
                    .find_map(|keyword| binding.strip_prefix(keyword))
                    .and_then(|decl| decl.split(':').next())
                    .is_some_and(|name| name.trim() == receiver)
                    && value.trim().trim_end_matches(';') == "this"
            })
        })
}

/// Recognize the spelling for advice only. Credit separately requires the
/// parsed class, method, guard, two returns and complete test registration.
pub(super) fn assess<'a>(
    (line, text, old): (usize, &str, &str),
    owner: &TypeScriptOwner,
    sources: Option<&HashMap<PathBuf, String>>,
    workspace: direct_comparison::Workspace<'_>,
    rows: &[TypeScriptRelatedCandidate<'a>],
) -> Option<Reading<'a>> {
    let class = owner.class_name.as_deref()?;
    let masked =
        (text.contains("//") || text.contains("/*")).then(|| ts_mask_literals_and_comments(text));
    let test = masked
        .as_deref()
        .unwrap_or(text)
        .trim()
        .strip_prefix("if")?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix('{')?
        .trim_end()
        .strip_suffix(')')?;
    let (param, rest) = test.split_at(test.find(['<', '>'])?);
    let (op, reverse) = [(">=", ">"), ("<=", "<"), (">", ">="), ("<", "<=")]
        .into_iter()
        .find(|(op, _)| rest.starts_with(*op))?;
    let member = rest.strip_prefix(op)?.trim();
    let (receiver, key) = member.split_once('.')?;
    let receiver = receiver.trim();
    let key = key.trim();
    if !owner.params.iter().any(|name| name == param.trim())
        || !(receiver == "this" || receiver == class || names_this(owner, receiver))
        || !key.split('.').all(|part| {
            let part = part.trim();
            is_bare_identifier(part.strip_prefix('#').unwrap_or(part))
        })
    {
        return None;
    }

    let unknown = || {
        Reading::limited(Gap {
            reason: format!(
                "ripr cannot establish the value of `{member}` when `{}` runs. The test may already use the boundary input.",
                owner.name
            ),
            step: format!(
                "Check the value of `{member}` when `{}` runs, then compare what the existing assertion sees on both versions.",
                owner.name
            ),
            cap: ConfidenceCap::BoundaryInputNotEstablished,
        })
    };
    let Some(sources) = sources else {
        return Some(unknown());
    };
    let Some(bound) = sources
        .get(&owner.file)
        .filter(|source| {
            member.strip_prefix("this.") == Some(key)
                && masked.is_none()
                && text.trim().replacen(op, reverse, 1) == old.trim()
                && source.len() as u64 <= bounded_read::MAX_WITNESS_SOURCE_BYTES
                && source.lines().nth(line.saturating_sub(1)).map(str::trim) == Some(text.trim())
        })
        .and_then(|source| threshold(owner, source, line, op, key))
    else {
        return Some(unknown());
    };
    let before = bound.result(reverse, bound.value)?;
    let after = bound.result(op, bound.value)?;
    if before == after {
        return Some(Reading::limited(Gap {
            reason: format!(
                "Both branches of `{}` return {after}, including when `{member}` equals {}.",
                owner.name, bound.value
            ),
            step: "Check whether the changed comparison has any observable effect before adding a test.".to_string(),
            cap: ConfidenceCap::InfectionNotEstablished,
        }));
    }

    let Some(checks) = calls::checked_calls(owner, sources, workspace, rows) else {
        return Some(unknown());
    };
    let call = format!("new {class}().{}({})", owner.name, bound.value);
    // The file is the unit of this proof. Require a consistent expected
    // result at equality and check every other literal on its common path.
    let mut at_boundary = None;
    let mut activations = Vec::with_capacity(checks.len());
    for (index, check) in checks.into_iter().enumerate() {
        if check.input != bound.value {
            let result = bound.result(op, check.input)?;
            if check.expected != result {
                return Some(Reading::limited(Gap {
                    reason: format!(
                        "Both versions return {result} for `new {class}().{}({})`, but the test expects {}.",
                        owner.name, check.input, check.expected
                    ),
                    step: "Check the existing assertion before using these tests to compare the versions.".to_owned(),
                    cap: ConfidenceCap::ObservationNotConfirmed,
                }).focus(rows, index));
            }
            activations.push(Activation::MissedBoundary);
        } else if check.expected != before && check.expected != after {
            return Some(Reading::limited(Gap {
                reason: format!(
                    "The test calls `{call}`, but the expected value matches neither the old return value {before} nor the new value {after}."
                ),
                step: format!(
                    "Check which return value `{call}` should have and correct the existing assertion."
                ),
                cap: ConfidenceCap::ObservationNotConfirmed,
            }).focus(rows, index));
        } else if at_boundary
            .replace(check.expected)
            .is_some_and(|prior| prior != check.expected)
        {
            return Some(Reading::limited(Gap {
                reason: format!(
                    "The tests expect different results for `{call}`. Neither version satisfies both assertions."
                ),
                step: format!(
                    "Decide which result `{call}` should return and reconcile the conflicting assertions."
                ),
                cap: ConfidenceCap::ObservationNotConfirmed,
            }).focus(rows, index));
        } else {
            activations.push(Activation::Witnessed);
        }
    }
    if let Some(index) = activations.iter().position(|a| *a == Activation::Witnessed) {
        return Some(
            Reading {
                gap: None,
                observer_order: None,
                activations,
            }
            .focus(rows, index),
        );
    }
    Some(Reading {
        gap: Some(Gap {
            reason: format!(
                "On a fresh `{class}`, `{member}` is {}. The observed calls to `{}` all use other inputs.",
                bound.value, owner.name
            ),
            step: format!(
                "Check that `{call}` returns {after} after the edit. It returned {before} before."
            ),
            cap: ConfidenceCap::BoundaryInputNotMatched,
        }),
        observer_order: None,
        activations,
    })
}

fn integer(number: &NumericLiteral<'_>) -> Option<i64> {
    boundary_input::integer_literal(number.raw.as_deref()?)
        .filter(|value| boundary_input::is_safe_number_integer(*value))
}

fn returned(statement: &Statement<'_>) -> Option<i64> {
    let Statement::ReturnStatement(ret) = statement else {
        return None;
    };
    let Expression::NumericLiteral(number) = ret.argument.as_ref()? else {
        return None;
    };
    integer(number)
}

/// One class, one data field, one ordinary instance method. No constructor,
/// heritage, initializer side effects, code before the guard or later writes.
fn threshold(
    owner: &TypeScriptOwner,
    source: &str,
    line: usize,
    operator: &str,
    key: &str,
) -> Option<Threshold> {
    let class_name = owner.class_name.clone()?;
    let method_name = owner.name.clone();
    let key = key.to_owned();
    let operator = operator.to_owned();
    parse_on_worker(&owner.file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let [Statement::ExportNamedDeclaration(export)] = parsed.program.body.as_slice() else {
            return None;
        };
        let Declaration::ClassDeclaration(class) = export.declaration.as_ref()? else {
            return None;
        };
        let (field, method) = match class.body.body.as_slice() {
            [
                ClassElement::PropertyDefinition(field),
                ClassElement::MethodDefinition(method),
            ]
            | [
                ClassElement::MethodDefinition(method),
                ClassElement::PropertyDefinition(field),
            ] => (field, method),
            _ => return None,
        };
        let PropertyKey::StaticIdentifier(property) = &field.key else {
            return None;
        };
        let PropertyKey::StaticIdentifier(name) = &method.key else {
            return None;
        };
        let Expression::NumericLiteral(initializer) = field.value.as_ref()? else {
            return None;
        };
        let function = &method.value;
        let [param] = function.params.items.as_slice() else {
            return None;
        };
        if class.id.as_ref()?.name != class_name.as_str()
            || class.declare
            || class.r#abstract
            || class.super_class.is_some()
            || !class.decorators.is_empty()
            || field.r#static
            || field.computed
            || field.declare
            || !field.decorators.is_empty()
            || property.name != key.as_str()
            || key == "__proto__"
            || key == method_name
            || name.name != method_name.as_str()
            || method.kind != MethodDefinitionKind::Method
            || method.r#static
            || method.computed
            || !method.decorators.is_empty()
            || function.r#async
            || function.generator
            || function.params.rest.is_some()
            || param.initializer.is_some()
            || !param.decorators.is_empty()
        {
            return None;
        }
        let [Statement::IfStatement(guard), fallback] =
            function.body.as_ref()?.statements.as_slice()
        else {
            return None;
        };
        let Expression::BinaryExpression(test) = &guard.test else {
            return None;
        };
        let Expression::Identifier(left) = &test.left else {
            return None;
        };
        let Expression::StaticMemberExpression(right) = &test.right else {
            return None;
        };
        let Statement::BlockStatement(block) = &guard.consequent else {
            return None;
        };
        let [taken] = block.body.as_slice() else {
            return None;
        };
        if guard.alternate.is_some()
            || SourceText::new(source).line_for_offset(guard.span.start as usize) != line
            || test.operator.as_str() != operator
            || owners::binding_identifier_name(&param.pattern)? != left.name.as_str()
            || !matches!(right.object, Expression::ThisExpression(_))
            || right.optional
            || right.property.name != property.name
        {
            return None;
        }
        Some(Threshold {
            value: integer(initializer)?,
            taken: returned(taken)?,
            other: returned(fallback)?,
        })
    })
    .ok()?
}
