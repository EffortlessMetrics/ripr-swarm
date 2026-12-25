//! A constant written to a function-local inside a branch of a loop (#20851).
//!
//! ```js
//! while (index < last) {
//!   index++;
//!   if (input[index] === '{') {
//!     finished = true; // changed
//!   }
//! }
//! ```
//!
//! Whether the write changes the owner's result depends on an iteration that
//! takes the branch, on every later write of the same local and on what the
//! local controls. None of that is read here, so an exact assertion on the
//! result does not show that it observes the write: in micromatch/picomatch
//! `lib/scan.js`, 29 such edits survive a suite full of exact assertions.
//!
//! The reading only withdraws credit. It holds for one assignment statement
//! at the owner's own level whose every target is rooted at a local the owner
//! declares and whose value is a constant. One shape is still a witness: when
//! the owner returns nothing but that local, this is its only write and an
//! exact assertion expects another value than its initial one, the result can
//! only come from the write.

use super::super::classifier::ts_observed_local_owner_call_arguments;
use super::super::literal_arm_return_guard::{WRAPPERS, scalar_constant};
use super::super::*;
use oxc_ast::ast::{
    ArrayExpressionElement, AssignmentTarget, ObjectPropertyKind, PropertyKey,
    SimpleAssignmentTarget, UnaryOperator,
};
use oxc_ast::ast_kind::AstKind;
use oxc_ast_visit::Visit;
use std::collections::{BTreeSet, HashMap};

/// The changed write.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LoopLocalWrite {
    /// The written target as spelled (`finished`, `token.isBrace`).
    pub(crate) target: String,
    /// The constant as spelled.
    pub(crate) value: String,
    /// The local's initial constant, when the owner returns only that local
    /// and writes it nowhere else.
    pub(crate) initial: Option<ArmConstant>,
}

/// The write on `line`, when it is a constant written to a local of the owner
/// inside a branch of a loop (see the module notes).
pub(crate) fn loop_local_write(owner: &TypeScriptOwner, line: usize) -> Option<LoopLocalWrite> {
    let source = owner.source_text.as_deref()?;
    let changed = line.checked_sub(owner.source_start_line())?;
    for (prefix, suffix) in WRAPPERS {
        let wrapped = format!("{prefix}{source}{suffix}");
        let changed = changed + prefix.matches('\n').count();
        let read = parse_on_worker(&owner.file, &wrapped, move |file, text, allocator| {
            let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut walk = Walk::new(text, changed);
            walk.visit_program(&parsed.program);
            // The owner parsed: `Some(None)` settles that it holds no such
            // write, so the other wrapper is not tried.
            Some(walk.finish())
        })
        .ok()
        .flatten();
        if let Some(read) = read {
            return read;
        }
    }
    None
}

/// Whether some exact assertion of a related test expects a value the owner
/// can only return after the write ran.
pub(crate) fn loop_local_write_witnessed(
    write: &LoopLocalWrite,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
) -> bool {
    let Some(initial) = write.initial.as_ref() else {
        return false;
    };
    candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
        .flat_map(|candidate| {
            let test = candidate.test;
            test.assertions
                .iter()
                .map(move |assertion| (test, assertion))
        })
        .filter(|(_, assertion)| {
            assertion.oracle_kind == OracleKind::ExactValue && !assertion.has_dynamic_matcher_arg
        })
        .any(|(test, assertion)| {
            let on_owner_call = || {
                assertion
                    .observed_expression
                    .as_deref()
                    .is_some_and(|text| {
                        let masked = ts_mask_literals_and_comments(text);
                        let masked = masked.trim_start();
                        let masked = masked.strip_prefix("await ").unwrap_or(masked).trim();
                        // The whole result, not a member of it.
                        masked.ends_with(')')
                            && super::observes_only_owner_call(masked, &owner.name)
                    })
            };
            // `const r = scan(..)` holds the same value (#20988).
            let on_stored_result = || {
                ts_observed_local_owner_call_arguments(test, assertion, &owner.name, &[]).is_some()
            };
            (on_owner_call() || on_stored_result())
                && assertion
                    .expected_value_or_variant
                    .as_deref()
                    .and_then(scalar_constant)
                    .is_some_and(|expected| expected != *initial)
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Function,
    Loop,
    Branch,
}

struct Walk<'t> {
    text: &'t str,
    /// Start and end offset of the changed line.
    changed: std::ops::Range<usize>,
    scopes: Vec<Scope>,
    /// Locals the owner declares at its own level, with a scalar initial
    /// constant when there is one; `None` for a name declared twice.
    locals: HashMap<String, Option<ArmConstant>>,
    /// Every name bound by a parameter of the owner, or anywhere in a nested
    /// function: such a name may be another binding.
    other_bindings: BTreeSet<String>,
    /// Writes of a bare name, nested functions included.
    writes: HashMap<String, usize>,
    /// The candidate: each target's root and whether it is the bare name,
    /// the first target's text and the value's text.
    found: Option<Found>,
    /// More than one assignment statement starts on the changed line.
    crowded: bool,
    /// The bare name every return of the owner yields.
    returned: Returned,
}

struct Found {
    targets: Vec<(String, bool)>,
    target_text: String,
    value_text: String,
}

#[derive(PartialEq, Eq)]
enum Returned {
    Nothing,
    Only(String),
    Other,
}

impl<'t> Walk<'t> {
    fn new(text: &'t str, changed: usize) -> Self {
        let start = if changed == 0 {
            0
        } else {
            text.match_indices('\n')
                .nth(changed - 1)
                .map_or(text.len(), |(at, _)| at + 1)
        };
        let end = text[start..]
            .find('\n')
            .map_or(text.len(), |offset| start + offset);
        Self {
            text,
            changed: start..end,
            scopes: Vec::new(),
            locals: HashMap::new(),
            other_bindings: BTreeSet::new(),
            writes: HashMap::new(),
            found: None,
            crowded: false,
            returned: Returned::Nothing,
        }
    }

    fn function_depth(&self) -> usize {
        self.scopes
            .iter()
            .filter(|scope| **scope == Scope::Function)
            .count()
    }

    /// The walk stands in a branch inside a loop of the owner itself.
    fn in_loop_branch(&self) -> bool {
        self.function_depth() == 1
            && self
                .scopes
                .iter()
                .rposition(|scope| *scope == Scope::Loop)
                .is_some_and(|at| self.scopes[at..].contains(&Scope::Branch))
    }

    fn slice(&self, span: oxc_span::Span) -> &'t str {
        self.text
            .get(span.start as usize..span.end as usize)
            .unwrap_or_default()
    }

    fn note_write(&mut self, name: &str) {
        *self.writes.entry(name.to_string()).or_default() += 1;
    }

    fn read_statement(&mut self, statement: &oxc_ast::ast::ExpressionStatement<'_>) {
        if !self.changed.contains(&(statement.span.start as usize)) {
            return;
        }
        if self.found.is_some() {
            self.crowded = true;
            return;
        }
        let Expression::AssignmentExpression(first) = &statement.expression else {
            return;
        };
        if !self.in_loop_branch() {
            return;
        }
        let mut targets = Vec::new();
        let mut assign = first;
        let value = loop {
            if assign.operator != oxc_ast::ast::AssignmentOperator::Assign {
                return;
            }
            let Some(target) = target_root(&assign.left) else {
                return;
            };
            targets.push(target);
            match &assign.right {
                Expression::AssignmentExpression(inner) => assign = inner,
                value => break value,
            }
        };
        if !is_constant(value) {
            return;
        }
        self.found = Some(Found {
            targets,
            target_text: self.slice(first.left.span()).to_string(),
            value_text: self.slice(value.span()).to_string(),
        });
    }

    fn finish(self) -> Option<LoopLocalWrite> {
        let found = self.found.filter(|_| !self.crowded)?;
        let local =
            |name: &String| self.locals.contains_key(name) && !self.other_bindings.contains(name);
        if !found.targets.iter().all(|(root, _)| local(root)) {
            return None;
        }
        let initial = match (found.targets.as_slice(), &self.returned) {
            ([(name, true)], Returned::Only(returned))
                if name == returned && self.writes.get(name) == Some(&1) =>
            {
                self.locals.get(name).cloned().flatten()
            }
            _ => None,
        };
        Some(LoopLocalWrite {
            target: found.target_text,
            value: found.value_text,
            initial,
        })
    }
}

impl<'a> Visit<'a> for Walk<'_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::Function(_) | AstKind::ArrowFunctionExpression(_) => {
                self.scopes.push(Scope::Function);
            }
            AstKind::ForStatement(_)
            | AstKind::ForInStatement(_)
            | AstKind::ForOfStatement(_)
            | AstKind::WhileStatement(_)
            | AstKind::DoWhileStatement(_) => self.scopes.push(Scope::Loop),
            AstKind::IfStatement(_) | AstKind::SwitchStatement(_) | AstKind::TryStatement(_) => {
                self.scopes.push(Scope::Branch);
            }
            AstKind::VariableDeclarator(declarator) if self.function_depth() == 1 => {
                let initial = declarator
                    .init
                    .as_ref()
                    .and_then(|init| scalar_constant(self.slice(init.span())));
                for identifier in declarator.id.get_binding_identifiers() {
                    let name = identifier.name.to_string();
                    let twice = self.locals.contains_key(&name);
                    self.locals.insert(name, initial.clone().filter(|_| !twice));
                }
            }
            AstKind::VariableDeclarator(declarator) => {
                for identifier in declarator.id.get_binding_identifiers() {
                    self.other_bindings.insert(identifier.name.to_string());
                }
            }
            AstKind::FormalParameter(parameter) => {
                for identifier in parameter.pattern.get_binding_identifiers() {
                    self.other_bindings.insert(identifier.name.to_string());
                }
            }
            AstKind::AssignmentTargetPropertyIdentifier(property) => {
                self.note_write(property.binding.name.as_str());
            }
            AstKind::ExpressionStatement(statement) => self.read_statement(statement),
            AstKind::ReturnStatement(statement) if self.function_depth() == 1 => {
                let name = match &statement.argument {
                    Some(Expression::Identifier(identifier)) => Some(identifier.name.as_str()),
                    _ => None,
                };
                self.returned = match (name, &self.returned) {
                    (Some(name), Returned::Nothing) => Returned::Only(name.to_string()),
                    (Some(name), Returned::Only(seen)) if seen == name => {
                        Returned::Only(name.to_string())
                    }
                    _ => Returned::Other,
                };
            }
            _ => {}
        }
    }

    fn leave_node(&mut self, kind: AstKind<'a>) {
        if matches!(
            kind,
            AstKind::Function(_)
                | AstKind::ArrowFunctionExpression(_)
                | AstKind::ForStatement(_)
                | AstKind::ForInStatement(_)
                | AstKind::ForOfStatement(_)
                | AstKind::WhileStatement(_)
                | AstKind::DoWhileStatement(_)
                | AstKind::IfStatement(_)
                | AstKind::SwitchStatement(_)
                | AstKind::TryStatement(_)
        ) {
            self.scopes.pop();
        }
    }

    fn visit_simple_assignment_target(&mut self, it: &SimpleAssignmentTarget<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(identifier) = it {
            self.note_write(identifier.name.as_str());
        }
        oxc_ast_visit::walk::walk_simple_assignment_target(self, it);
    }
}

/// The identifier a target is rooted at, and whether the target is that bare
/// name. `None` for `this`, a call result, a private member or a pattern.
fn target_root(target: &AssignmentTarget<'_>) -> Option<(String, bool)> {
    let mut object = match target {
        AssignmentTarget::AssignmentTargetIdentifier(identifier) => {
            return Some((identifier.name.to_string(), true));
        }
        AssignmentTarget::StaticMemberExpression(member) => &member.object,
        AssignmentTarget::ComputedMemberExpression(member) => &member.object,
        _ => return None,
    };
    loop {
        object = match object {
            Expression::Identifier(identifier) => {
                return Some((identifier.name.to_string(), false));
            }
            Expression::StaticMemberExpression(member) => &member.object,
            Expression::ComputedMemberExpression(member) => &member.object,
            _ => return None,
        };
    }
}

/// A literal, a signed literal, `undefined`, or an array or object literal
/// built only of those.
fn is_constant(value: &Expression<'_>) -> bool {
    match value {
        Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::StringLiteral(_) => true,
        Expression::Identifier(identifier) => identifier.name == "undefined",
        Expression::TemplateLiteral(template) => template.expressions.is_empty(),
        Expression::UnaryExpression(unary) => {
            matches!(
                unary.operator,
                UnaryOperator::UnaryNegation | UnaryOperator::UnaryPlus | UnaryOperator::LogicalNot
            ) && is_constant(&unary.argument)
        }
        Expression::ArrayExpression(array) => array.elements.iter().all(|element| {
            !matches!(element, ArrayExpressionElement::SpreadElement(_))
                && element.as_expression().is_none_or(is_constant)
        }),
        Expression::ObjectExpression(object) => object.properties.iter().all(|property| {
            matches!(property, ObjectPropertyKind::ObjectProperty(property)
                if !property.computed
                    && matches!(property.key, PropertyKey::StaticIdentifier(_) | PropertyKey::StringLiteral(_))
                    && is_constant(&property.value))
        }),
        _ => false,
    }
}
