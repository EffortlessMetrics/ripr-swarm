//! RIPR-SPEC-0243, changed-line shapes (#21101): the condition of a guard that ends
//! the function is negated or replaced by a constant.
//!
//! ```js
//! function clamp(n) {
//!   if (n < 0) {   // changed to `true`, or negated
//!     return 0;
//!   }
//!   ...
//! ```
//!
//! With `true` every call that gets here returns `0`, so
//! `expect(clamp(7)).toBe(7)` fails: the expected value shows that the tested
//! call went past the guard. The arm may also throw, or return a parameter
//! whose literal argument is not the expected value.
//!
//! Read from the other side, `expect(clamp(-1)).toBe(0)` shows that the call
//! took the arm when no other `return` of the function can give `0`. With
//! `false` nothing takes it.
//!
//! A negated condition works both ways, unless an earlier run can change what
//! it reads (`guarded_arm`).

use super::literal_arm_return_guard::scalar_constant;
use super::returned_value_witness::strict_primitive_equality;
use super::written_text_witness::guarded_arm::{Line, Switch, reads_kept_state, switched_arms};
use super::*;
use oxc_ast::ast::{
    AssignmentExpression, BindingPattern, FormalParameters, FunctionBody, IfStatement,
    ReturnStatement, UpdateExpression,
};
use oxc_ast::ast_kind::AstKind;
use oxc_ast_visit::Visit;

/// What an exact assertion must expect to fail on one version of the edit.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Separation {
    /// One version always ends in this exit, and can end earlier only in one
    /// of the listed constants. Expecting any other value separates.
    Past {
        exit: Exit,
        earlier: Vec<ArmConstant>,
    },
    /// Only one version can return these constants.
    Only(Vec<ArmConstant>),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Exit {
    Throws,
    Constant(ArmConstant),
    /// The parameter at this position, never written to.
    Parameter(usize),
}

/// The index in `candidates` of the first test with an exact assertion that
/// passes on one version of the switched condition and fails on the other.
pub(super) fn observer(
    owner: &TypeScriptOwner,
    edit: (usize, &str, &str),
    candidates: &[TypeScriptRelatedCandidate<'_>],
    source: &str,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<usize> {
    let (line, old, new) = edit;
    let separations = separations(owner, source, line, old, new)?;
    candidates.iter().position(|candidate| {
        let test = candidate.test;
        if !candidate.relation.uses_oracle()
            || local_identifier_declared_in_test_body(&test.body_text, &owner.name)
        {
            return false;
        }
        let receivers =
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        let names = ts_owner_call_names(candidate, owner, alias_map, workspace_root);
        test.assertions.iter().any(|assertion| {
            assertion.oracle_kind == OracleKind::ExactValue
                && assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                && strict_primitive_equality(assertion)
                && assertion.mock_payload.is_none()
                && assertion.error_payload.is_none()
                && assertion
                    .rendered_call
                    .as_deref()
                    .is_none_or(|call| !call.contains(".rejects"))
                && assertion
                    .expected_value_or_variant
                    .as_deref()
                    .zip(ts_observed_owner_call_arguments(
                        test, assertion, &names, owner, &receivers,
                    ))
                    .is_some_and(|(expected, arguments)| {
                        separations
                            .iter()
                            .any(|separation| separation.shown_by(expected, &arguments))
                    })
        })
    })
}

impl Separation {
    pub(super) fn shown_by(&self, expected: &str, arguments: &[String]) -> bool {
        let value = scalar_constant(expected);
        // An array or object is never one of the scalars below.
        let structure = expected.trim_start().starts_with(['[', '{']);
        let differs = |constant: &ArmConstant| {
            structure || value.as_ref().is_some_and(|value| value != constant)
        };
        match self {
            Self::Past { exit, earlier } => {
                earlier.iter().all(differs)
                    && match exit {
                        Exit::Throws => structure || value.is_some(),
                        Exit::Constant(constant) => differs(constant),
                        Exit::Parameter(index) => arguments
                            .get(*index)
                            .and_then(|argument| scalar_constant(argument))
                            .is_some_and(|argument| differs(&argument)),
                    }
            }
            Self::Only(constants) => value.is_some_and(|value| constants.contains(&value)),
        }
    }
}

/// What separates the two versions of the changed line, when the edit
/// switches the condition of an `if` or a `case` label of `owner`.
pub(super) fn separations(
    owner: &TypeScriptOwner,
    source: &str,
    line: usize,
    old: &str,
    new: &str,
) -> Option<Vec<Separation>> {
    let start = match line.checked_sub(1)? {
        0 => 0,
        before => source.match_indices('\n').nth(before - 1)?.0 + 1,
    };
    let current = source.get(start..)?.lines().next()?;
    let start = start + (current.len() - current.trim_start().len());
    let current = current.trim();
    let old = old.trim();
    if current != new.trim() || current == old {
        return None;
    }
    let end = start + current.len();
    let (old, name) = (old.to_string(), owner.name.clone());
    parse_on_worker(&owner.file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let line = Line {
            source,
            start,
            end,
            old: &old,
        };
        let arms = switched_arms(&parsed.program, &line, &name);
        let mut functions = Functions {
            line: &line,
            open: Vec::new(),
            closed: false,
            found: None,
        };
        functions.visit_program(&parsed.program);
        let function = functions.found?;
        let mut separations = function.only_in(&arms).into_iter().collect::<Vec<_>>();
        if let Some((condition, switch, separation)) = function.past
            && (switch == Switch::Constant(true)
                || (switch == Switch::Opposite
                    && !reads_kept_state(&parsed.program, &line, &name, condition)))
        {
            separations.push(separation);
        }
        (!separations.is_empty()).then_some(separations)
    })
    .ok()
    .flatten()
}

/// The function that holds the changed line.
#[derive(Default)]
struct Function {
    /// Every `return` at its own level, with its value when a constant.
    returns: Vec<(oxc_span::Span, Option<ArmConstant>)>,
    generator: bool,
    past: Option<(oxc_span::Span, Switch, Separation)>,
}

impl Function {
    /// The constants returned in a switched arm and nowhere else.
    fn only_in(&self, arms: &[oxc_span::Span]) -> Option<Separation> {
        if self.generator {
            return None;
        }
        let inside = |span: &oxc_span::Span| {
            arms.iter()
                .any(|arm| arm.start <= span.start && span.end <= arm.end)
        };
        let elsewhere: Vec<&ArmConstant> = self
            .returns
            .iter()
            .filter(|(span, _)| !inside(span))
            .map(|(_, value)| value.as_ref())
            .collect::<Option<_>>()?;
        let only: Vec<ArmConstant> = self
            .returns
            .iter()
            .filter(|(span, _)| inside(span))
            .filter_map(|(_, value)| value.clone())
            // A function that runs off its end returns `undefined`.
            .filter(|value| *value != ArmConstant::Undefined && !elsewhere.contains(&value))
            .collect();
        (!only.is_empty()).then_some(Separation::Only(only))
    }
}

struct Functions<'t> {
    line: &'t Line<'t>,
    /// The functions around the current node, and whether each one's body
    /// holds the changed line at its own level.
    open: Vec<Function>,
    closed: bool,
    found: Option<Function>,
}

fn holds(span: oxc_span::Span, line: &Line<'_>) -> bool {
    span.start as usize <= line.start && line.end <= span.end as usize
}

impl<'a> Visit<'a> for Functions<'_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::Function(function) => self.open.push(Function {
                generator: function.generator,
                past: function
                    .body
                    .as_ref()
                    .filter(|_| !function.generator)
                    .and_then(|body| past_guard(self.line, &function.params, body)),
                ..Function::default()
            }),
            AstKind::ArrowFunctionExpression(arrow) => self.open.push(Function {
                past: past_guard(self.line, &arrow.params, &arrow.body),
                ..Function::default()
            }),
            _ => {}
        }
    }

    fn leave_node(&mut self, kind: AstKind<'a>) {
        let span = match kind {
            AstKind::Function(function) => function.span,
            AstKind::ArrowFunctionExpression(arrow) => arrow.span,
            _ => return,
        };
        // The innermost function that holds the line closes first. A
        // callback inside the owner is not the function the tests call.
        if let Some(function) = self.open.pop()
            && !self.closed
            && holds(span, self.line)
        {
            self.closed = true;
            self.found = self.open.is_empty().then_some(function);
        }
    }

    fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
        if let Some(function) = self.open.last_mut() {
            function.returns.push((
                statement.span,
                returned_constant(statement, self.line.source),
            ));
        }
        oxc_ast_visit::walk::walk_return_statement(self, statement);
    }
}

fn returned_constant(statement: &ReturnStatement<'_>, source: &str) -> Option<ArmConstant> {
    let Some(value) = &statement.argument else {
        return Some(ArmConstant::Undefined);
    };
    source
        .get(value.span().start as usize..value.span().end as usize)
        .and_then(scalar_constant)
}

/// The guard the edit switches, when it stands at the top of the function
/// body and its arm always ends the function.
fn past_guard(
    line: &Line<'_>,
    params: &FormalParameters<'_>,
    body: &FunctionBody<'_>,
) -> Option<(oxc_span::Span, Switch, Separation)> {
    let mut earlier = Vec::new();
    for statement in &body.statements {
        let Statement::IfStatement(guard) = statement else {
            own_returns(statement, line.source, &mut earlier);
            continue;
        };
        let Some(switch) = line.switches(guard) else {
            own_returns(statement, line.source, &mut earlier);
            continue;
        };
        let exit = arm_exit(guard, line.source, params, body)?;
        // An earlier `return` of an unread value could be the expected one.
        let earlier = earlier.into_iter().collect::<Option<Vec<_>>>()?;
        return Some((
            guard.test.span(),
            switch,
            Separation::Past { exit, earlier },
        ));
    }
    None
}

/// How the guard's arm ends the function, when it always ends the same way.
fn arm_exit(
    guard: &IfStatement<'_>,
    source: &str,
    params: &FormalParameters<'_>,
    body: &FunctionBody<'_>,
) -> Option<Exit> {
    let (last, before) = match &guard.consequent {
        Statement::BlockStatement(block) => block.body.split_last()?,
        single => (single, &[][..]),
    };
    let mut returns = Vec::new();
    for statement in before {
        own_returns(statement, source, &mut returns);
    }
    if !returns.is_empty() {
        return None;
    }
    let statement = match last {
        Statement::ThrowStatement(_) => return Some(Exit::Throws),
        Statement::ReturnStatement(statement) => statement,
        _ => return None,
    };
    if let Some(constant) = returned_constant(statement, source) {
        return Some(Exit::Constant(constant));
    }
    let Some(Expression::Identifier(returned)) = &statement.argument else {
        return None;
    };
    let index = params.items.iter().position(|parameter| {
        parameter.initializer.is_none()
            && matches!(
                &parameter.pattern,
                BindingPattern::BindingIdentifier(name) if name.name == returned.name
            )
    })?;
    let mut writes = Writes {
        name: returned.name.as_str(),
        source,
        found: false,
    };
    writes.visit_function_body(body);
    (!writes.found).then_some(Exit::Parameter(index))
}

/// Whether the body writes the parameter, or declares the name again.
struct Writes<'t> {
    name: &'t str,
    source: &'t str,
    found: bool,
}

impl Writes<'_> {
    fn names(&self, span: oxc_span::Span) -> bool {
        self.source
            .get(span.start as usize..span.end as usize)
            .is_none_or(|text| {
                text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
                    .any(|word| word == self.name)
            })
    }
}

impl<'a> Visit<'a> for Writes<'_> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        self.found |= match kind {
            AstKind::BindingIdentifier(binding) => binding.name == self.name,
            // `arguments[0] = x` writes a parameter in sloppy code.
            AstKind::IdentifierReference(name) => name.name == "arguments",
            AstKind::ForInStatement(each) => self.names(each.left.span()),
            AstKind::ForOfStatement(each) => self.names(each.left.span()),
            _ => false,
        };
    }

    fn visit_assignment_expression(&mut self, assign: &AssignmentExpression<'a>) {
        self.found |= self.names(assign.left.span());
        oxc_ast_visit::walk::walk_assignment_expression(self, assign);
    }

    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        self.found |= self.names(update.argument.span());
        oxc_ast_visit::walk::walk_update_expression(self, update);
    }
}

/// Adds the value of every `return` below `statement` that is the enclosing
/// function's own.
fn own_returns(statement: &Statement<'_>, source: &str, found: &mut Vec<Option<ArmConstant>>) {
    struct Returns<'t> {
        source: &'t str,
        functions: usize,
        found: &'t mut Vec<Option<ArmConstant>>,
    }
    impl<'a> Visit<'a> for Returns<'_> {
        fn enter_node(&mut self, kind: AstKind<'a>) {
            self.functions += usize::from(matches!(
                kind,
                AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
            ));
        }

        fn leave_node(&mut self, kind: AstKind<'a>) {
            self.functions -= usize::from(matches!(
                kind,
                AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
            ));
        }

        fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
            if self.functions == 0 {
                self.found.push(returned_constant(statement, self.source));
            }
            oxc_ast_visit::walk::walk_return_statement(self, statement);
        }
    }
    Returns {
        source,
        functions: 0,
        found,
    }
    .visit_statement(statement);
}
