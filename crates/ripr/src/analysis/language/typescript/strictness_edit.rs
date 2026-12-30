//! An edit that only makes an equality strict or loose (`d == null` to
//! `d === null`, #20481).
//!
//! Both versions answer alike for every input but the few that are loosely and
//! not strictly equal to the constant. A call that passes one of them tells the
//! versions apart only when it reaches the comparison with that value and no
//! other clause decides. This module reads that positively: an earlier exit, an
//! enclosing arm, a rewrite of the value or a clause it cannot decide leaves
//! the call without credit.

use super::classifier::{
    argument_stands_alone_as_literal, is_boundary_literal, object_literal_field_value,
};
use super::clause_witness::{condition_value, held_value, HeldValue};
use super::guard_entry_guard::{
    call_excludes_arm, call_meets_all, exit_call_count, implicit_throw_call, object_property_text,
    parameter_annotations, parameter_default_texts, CallInputs, GuardCondition,
};
use super::*;
use oxc_ast::ast::{Expression, SimpleAssignmentTarget, Statement, VariableDeclarationKind};
use oxc_ast_visit::Visit;
use oxc_span::{GetSpan, Span};

/// Stands for an input whose value is not known; no reader takes it as a
/// literal.
const UNKNOWN: &str = "/* unknown */";

pub(crate) struct StrictnessEdit {
    /// The compared value: a parameter or a member of one.
    subject: String,
    /// The changed comparison's operands as written.
    left: String,
    right: String,
    line_text: String,
    inputs: Vec<String>,
    /// What a call must meet to reach the comparison; `None` when it is not
    /// known, and then no call is credited.
    path: Option<Vec<GuardCondition>>,
    /// Each inner vector is one guarded `return` / `throw` above the line; the
    /// call must rule out every path, not merely falsify the outer `if`.
    exit_paths: Vec<Vec<GuardCondition>>,
    /// Per parameter, the text of its default, when the signature is read.
    defaults: Option<Vec<Option<String>>>,
}

impl StrictnessEdit {
    /// The edit in its owner, with the `inputs` that the declared type, the
    /// other clauses or the code above the line rule out removed. `None` when
    /// the comparison's operands cannot be read.
    pub(crate) fn read(
        owner: &TypeScriptOwner,
        line: usize,
        line_text: &str,
        boundary_text: &str,
        inputs: &[String],
    ) -> Option<Self> {
        let TsBoundaryComparison::Operands { left, right, .. } =
            typescript_boundary_comparison_parts(boundary_text)?
        else {
            return None;
        };
        let subject = if is_boundary_literal(&right) {
            left.clone()
        } else {
            right.clone()
        };
        let source = owner.source_text.as_deref();
        let writes = parameter_writes(owner);
        let base = base_name(&subject);
        let above = line_start_in(
            source.unwrap_or_default(),
            line.saturating_sub(owner.start_line),
        );
        // A write to a field of `d` does not change what `d == null` reads.
        let subject_written = writes.iter().flatten().any(|write| {
            write.name == base
                && (!write.member || subject.contains('.'))
                && (write.wrapped || (!write.member && write.at < above))
        });
        let read = |name: &str, conditions: &[GuardCondition]| {
            conditions
                .iter()
                .map(|condition| condition.text.as_str())
                .chain([line_text])
                .any(|text| !identifier_offsets(text, name).is_empty())
        };
        let comparison_path = source
            .filter(|_| !subject_written)
            .and_then(|_| path_to_comparison(owner, line, line_text, boundary_text, &subject))
            .filter(|(conditions, exit_paths)| {
                writes.as_ref().is_some_and(|writes| {
                    !writes.iter().any(|write| {
                        write.wrapped
                            && write.name != base
                            && (read(&write.name, conditions)
                                || exit_paths.iter().any(|path| read(&write.name, path)))
                    })
                })
            });
        let mut edit = Self {
            path: comparison_path
                .as_ref()
                .map(|(conditions, _)| conditions.clone()),
            exit_paths: comparison_path
                .map(|(_, exit_paths)| exit_paths)
                .unwrap_or_default(),
            defaults: source.and_then(|source| parameter_default_texts(source, &owner.params)),
            subject,
            left,
            right,
            line_text: line_text.to_string(),
            inputs: Vec::new(),
        };
        // `d = d ?? 5` above the line: no input of the call is known to decide.
        let written = subject_written || written_above(owner, line, &edit.subject);
        if source.is_some() && edit.path.is_none() && written {
            return Some(edit);
        }
        edit.inputs = inputs
            .iter()
            .filter(|input| edit.may_arrive(owner, input))
            .cloned()
            .collect();
        Some(edit)
    }

    pub(crate) fn inputs(&self) -> &[String] {
        &self.inputs
    }

    /// Whether the call passes one of the inputs, reaches the comparison with
    /// it and lets it decide the condition.
    pub(crate) fn input_decides(
        &self,
        owner: &TypeScriptOwner,
        arguments: &[String],
        test_file: &Path,
    ) -> bool {
        let (Some(source), Some(path)) = (owner.source_text.as_deref(), &self.path) else {
            return false;
        };
        let Some(values) = self.values(owner, arguments) else {
            return false;
        };
        let Some(index) = owner
            .params
            .iter()
            .position(|param| param == base_name(&self.subject))
        else {
            return false;
        };
        let value = values[index].trim();
        let passed = match self.subject.split_once('.') {
            None => Some(value.to_string()),
            Some((_, field)) => field_value(value, field),
        };
        let inputs = self.call_inputs(source, owner, &values, test_file);
        passed.is_some_and(|passed| {
            let passed = passed.trim();
            self.inputs
                .iter()
                .any(|input| argument_stands_alone_as_literal(passed, input, true))
        }) && self
            .exit_paths
            .iter()
            .all(|exit| call_excludes_arm(&inputs, exit))
            && path.iter().all(|condition| {
                call_meets_all(&inputs, std::slice::from_ref(condition))
                    || condition_value(&condition.text, &values, &owner.params, source)
                        == Some(condition.want)
            })
            && super::clause_witness::other_clauses_permit_inputs(
                &self.line_text,
                &self.left,
                &self.right,
                &values,
                &owner.params,
                Some(source),
            )
    }

    /// The value each parameter has when the body starts: the argument,
    /// `undefined` for one left out, or the default in place of `undefined`.
    fn values(&self, owner: &TypeScriptOwner, arguments: &[String]) -> Option<Vec<String>> {
        let defaults = self.defaults.as_ref()?;
        if arguments
            .iter()
            .any(|argument| argument.trim_start().starts_with("..."))
        {
            return None;
        }
        let value = |index: usize| {
            let argument = arguments
                .get(index)
                .map(|argument| argument.trim())
                .map(super::unused_default_guard::strip_type_casts)
                .filter(|argument| !argument.is_empty())
                .unwrap_or("undefined");
            let argument = if argument == "void 0" {
                "undefined"
            } else {
                argument
            };
            match defaults.get(index).and_then(Option::as_deref) {
                Some("undefined" | "void 0") | None => argument,
                Some(_) if argument != "undefined" => argument,
                Some(text) if is_boundary_literal(text) => text,
                // An empty object names nothing that needs the owner's scope.
                Some(text) if is_empty_object(text) => "{}",
                Some(_) => UNKNOWN,
            }
            .to_string()
        };
        Some((0..owner.params.len()).map(value).collect())
    }

    /// Whether some call can bring `input` to the comparison and have it
    /// decide, as far as the signature, the other clauses and the code above
    /// the line show.
    fn may_arrive(&self, owner: &TypeScriptOwner, input: &str) -> bool {
        let Some(source) = owner.source_text.as_deref() else {
            return true;
        };
        let Some(index) = owner
            .params
            .iter()
            .position(|param| param == base_name(&self.subject))
        else {
            return true;
        };
        let mut values = vec![UNKNOWN.to_string(); owner.params.len()];
        if let Some((_, field)) = self.subject.split_once('.') {
            // The object's other fields are not known.
            values[index] = format!("{{ ...rest, {field}: {input} }}");
        } else {
            if !declared_type_admits(source, owner, index, input) {
                return false;
            }
            let default = self
                .defaults
                .as_ref()
                .and_then(|defaults| defaults.get(index)?.as_deref());
            if input == "undefined"
                && default.is_some_and(|text| !matches!(text, "undefined" | "void 0"))
            {
                return false;
            }
            values[index] = input.to_string();
        }
        let call_inputs = self.call_inputs(source, owner, &values, &owner.file);
        let excluded = self.path.as_ref().is_some_and(|path| {
            call_excludes_arm(&call_inputs, path)
                || path.iter().any(|condition| {
                    condition_value(&condition.text, &values, &owner.params, source)
                        == Some(!condition.want)
                })
        }) || (values.iter().all(|value| value.as_str() != UNKNOWN)
            && self
                .exit_paths
                .iter()
                .any(|exit| !call_excludes_arm(&call_inputs, exit)));
        !excluded
            && !super::clause_witness::another_clause_decides(
                &self.line_text,
                &self.left,
                &self.right,
                &values,
                &owner.params,
                Some(source),
            )
    }

    fn call_inputs<'a>(
        &self,
        source: &'a str,
        owner: &'a TypeScriptOwner,
        values: &'a [String],
        test_file: &'a Path,
    ) -> CallInputs<'a> {
        const NO_DEFAULTS: [bool; 64] = [false; 64];
        CallInputs {
            owner_source: source,
            params: &owner.params,
            // `values` already hold the defaults.
            defaults: &NO_DEFAULTS,
            options: &[],
            arguments: values,
            test_file,
        }
    }
}

fn is_empty_object(text: &str) -> bool {
    text.trim()
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .is_some_and(|inside| inside.trim().is_empty())
}

fn base_name(subject: &str) -> &str {
    subject.split_once('.').map_or(subject, |(base, _)| base)
}

/// A field name a plain object literal does not inherit.
fn plain_field(field: &str) -> bool {
    oxc_syntax::identifier::is_identifier_name(field)
        && !field.starts_with("__")
        && !super::guard_entry_guard::INHERITED_KEYS.contains(&field)
}

/// What reading `field` from a call's object literal gives: the text written
/// for it, or `undefined` when the literal is read whole and has no such field.
pub(super) fn field_value(object: &str, field: &str) -> Option<String> {
    if !plain_field(field) {
        return None;
    }
    object_literal_field_value(object, field)
        .map(|value| super::unused_default_guard::strip_type_casts(&value).to_string())
        .or_else(|| match object_property_text(object, field)? {
            None => Some("undefined".to_string()),
            Some(_) => None,
        })
}

/// Whether the owner text above the changed line writes the compared value.
fn written_above(owner: &TypeScriptOwner, line: usize, subject: &str) -> bool {
    let above = owner.source_text.as_deref().and_then(|source| {
        source.get(..line_start_in(source, line.checked_sub(owner.start_line)?))
    });
    above.is_some_and(|above| held(above, subject) == HeldValue::Written)
}

/// One written place that starts from a parameter.
struct ParameterWrite {
    name: String,
    /// Where it stands in the owner's text.
    at: usize,
    /// A member of the parameter, not the parameter itself.
    member: bool,
    /// Written through parentheses, a type cast or `!` (`(d as any) = 5`,
    /// `(d.kind)++`, `[d!] = [3]`), which `held_value` can miss.
    wrapped: bool,
}

/// Every place in `owner` that writes a parameter, or writes or deletes a
/// member of one. `None` when the owner cannot be parsed.
fn parameter_writes(owner: &TypeScriptOwner) -> Option<Vec<ParameterWrite>> {
    let source = owner.source_text.as_deref()?;
    super::boundary_selection::OWNER_WRAPPERS
        .into_iter()
        .find_map(|(prefix, suffix)| {
            let wrapped = format!("{prefix}{source}{suffix}");
            let params = owner.params.clone();
            parse_on_worker(&owner.file, &wrapped, move |file, text, allocator| {
                let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
                if parsed.panicked || !parsed.errors.is_empty() {
                    return None;
                }
                let mut writes = WriteReader {
                    source: text,
                    owner_start: prefix.len(),
                    params: &params,
                    comments: parsed
                        .program
                        .comments
                        .iter()
                        .map(|comment| comment.span)
                        .collect(),
                    found: Vec::new(),
                };
                writes.visit_program(&parsed.program);
                Some(writes.found)
            })
            .ok()
            .flatten()
        })
}

struct WriteReader<'s> {
    source: &'s str,
    owner_start: usize,
    params: &'s [String],
    comments: Vec<Span>,
    found: Vec<ParameterWrite>,
}

impl WriteReader<'_> {
    fn record(&mut self, target: WriteTarget<'_, '_>) {
        let (Some(name), bare, member, cast) = target.root() else {
            return;
        };
        if self.params.iter().any(|param| param == name) {
            self.found.push(ParameterWrite {
                name: name.to_string(),
                at: (bare.start as usize).saturating_sub(self.owner_start),
                member,
                wrapped: cast || self.parenthesized(bare),
            });
        }
    }

    /// Whether `target` stands alone in parentheses. The parser drops the
    /// parentheses of a written target, so the text around it is read, past
    /// any comment.
    fn parenthesized(&self, target: Span) -> bool {
        let (mut start, mut end) = (target.start as usize, target.end as usize);
        loop {
            start = self.source[..start].trim_end().len();
            match self.comments.iter().find(|span| span.end as usize == start) {
                Some(comment) => start = comment.start as usize,
                None => break,
            }
        }
        loop {
            end = self.source.len() - self.source[end..].trim_start().len();
            match self.comments.iter().find(|span| span.start as usize == end) {
                Some(comment) => end = comment.end as usize,
                None => break,
            }
        }
        self.source[..start].ends_with('(') && self.source[end..].starts_with(')')
    }
}

/// A written place, down to the name it starts from.
enum WriteTarget<'t, 'a> {
    Target(&'t SimpleAssignmentTarget<'a>),
    Expression(&'t Expression<'a>),
}

impl<'t> WriteTarget<'t, '_> {
    /// The name the place starts from (`d` in `d.kind`), the span of the place
    /// without its wrappers, whether it is a member, and whether a wrapper
    /// sits anywhere in it.
    fn root(self) -> (Option<&'t str>, Span, bool, bool) {
        let (mut expression, mut bare, mut cast) = match self {
            Self::Expression(expression) => (expression, None, false),
            Self::Target(target) => match target {
                SimpleAssignmentTarget::AssignmentTargetIdentifier(name) => {
                    return (Some(name.name.as_str()), name.span, false, false);
                }
                SimpleAssignmentTarget::TSAsExpression(inner) => (&inner.expression, None, true),
                SimpleAssignmentTarget::TSSatisfiesExpression(inner) => {
                    (&inner.expression, None, true)
                }
                SimpleAssignmentTarget::TSNonNullExpression(inner) => {
                    (&inner.expression, None, true)
                }
                SimpleAssignmentTarget::TSTypeAssertion(inner) => (&inner.expression, None, true),
                SimpleAssignmentTarget::ComputedMemberExpression(member) => {
                    (&member.object, Some(member.span), false)
                }
                SimpleAssignmentTarget::StaticMemberExpression(member) => {
                    (&member.object, Some(member.span), false)
                }
                SimpleAssignmentTarget::PrivateFieldExpression(member) => {
                    (&member.object, Some(member.span), false)
                }
            },
        };
        loop {
            let (inner, member) = match expression {
                Expression::ParenthesizedExpression(inner) => (&inner.expression, false),
                Expression::TSAsExpression(inner) => (&inner.expression, false),
                Expression::TSSatisfiesExpression(inner) => (&inner.expression, false),
                Expression::TSNonNullExpression(inner) => (&inner.expression, false),
                Expression::TSTypeAssertion(inner) => (&inner.expression, false),
                Expression::ComputedMemberExpression(member) => (&member.object, true),
                Expression::StaticMemberExpression(member) => (&member.object, true),
                Expression::PrivateFieldExpression(member) => (&member.object, true),
                Expression::Identifier(name) => {
                    return (
                        Some(name.name.as_str()),
                        bare.unwrap_or(name.span),
                        bare.is_some(),
                        cast,
                    );
                }
                other => return (None, bare.unwrap_or(other.span()), bare.is_some(), cast),
            };
            if member {
                bare = bare.or(Some(expression.span()));
            } else {
                cast = true;
            }
            expression = inner;
        }
    }
}

impl<'a> Visit<'a> for WriteReader<'_> {
    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        self.record(WriteTarget::Target(target));
        oxc_ast_visit::walk::walk_simple_assignment_target(self, target);
    }

    fn visit_unary_expression(&mut self, expression: &oxc_ast::ast::UnaryExpression<'a>) {
        if expression.operator == oxc_syntax::operator::UnaryOperator::Delete {
            self.record(WriteTarget::Expression(&expression.argument));
        }
        oxc_ast_visit::walk::walk_unary_expression(self, expression);
    }
}

fn held(source: &str, subject: &str) -> HeldValue {
    let field = subject.split_once('.').map(|(_, field)| field);
    held_value(source, base_name(subject), field)
}

fn line_start_in(source: &str, index: usize) -> usize {
    source
        .split_inclusive('\n')
        .take(index)
        .map(str::len)
        .sum::<usize>()
}

/// Whether the parameter's declared type lets a plain `input` in. `"0"` never
/// reaches `n: number`. `null` and `undefined` do, because only
/// `strictNullChecks` keeps them out and that setting is not read here. A type
/// this reader does not know admits everything.
fn declared_type_admits(source: &str, owner: &TypeScriptOwner, index: usize, input: &str) -> bool {
    let kind = match input {
        "null" | "undefined" => return true,
        "true" | "false" => "boolean",
        text if text.starts_with('"') => "string",
        _ => "number",
    };
    let Some(annotation) = parameter_annotations(source, &owner.params)
        .and_then(|annotations| annotations.into_iter().nth(index).flatten())
    else {
        return true;
    };
    let words: Vec<&str> = annotation.split('|').map(str::trim).collect();
    let known = |word: &&str| {
        matches!(
            *word,
            "number" | "string" | "boolean" | "null" | "undefined"
        )
    };
    let only_nullish = words
        .iter()
        .all(|word| matches!(*word, "null" | "undefined"));
    only_nullish || !words.iter().all(known) || words.contains(&kind)
}

/// The conditions a call must meet for the owner to reach the changed
/// comparison with `subject` still holding what it passed, or `None` when that is
/// not known: the line sits in a loop, a `switch`, a `try` or a nested
/// function, an exit above it has another shape than an `if`, or `subject`
/// may be written first.
fn path_to_comparison(
    owner: &TypeScriptOwner,
    line: usize,
    line_text: &str,
    boundary_text: &str,
    subject: &str,
) -> Option<ComparisonReach> {
    let source = owner.source_text.as_deref()?.to_string();
    let index = line.checked_sub(owner.start_line)?;
    let line_start = line_start_in(&source, index);
    let on_line = source.get(line_start..)?.lines().next()?;
    // The owner's first line can start or end inside the file's line
    // (`export const f = (d) => d === null ? 1 : 2;`).
    let same = on_line.trim() == line_text.trim()
        || (index == 0 && !on_line.trim().is_empty() && line_text.contains(on_line.trim()));
    if !same {
        return None;
    }
    // The one place of the comparison on its line, by its operator: the
    // boundary text can be the whole line.
    let Some(TsBoundaryComparison::Operands { left, right, .. }) =
        typescript_boundary_comparison_parts(boundary_text)
    else {
        return None;
    };
    let places = |text: &str| {
        super::probe_shape::comparison_operators_in_code(text)
            .into_iter()
            .filter(|(at, operator)| {
                // The operands are read with `d?.kind` as `d.kind`.
                let before = text[..*at].replace("?.", ".");
                let after = text[at + operator.len()..].replace("?.", ".");
                before.trim_end().ends_with(left.as_str())
                    && after.trim_start().starts_with(right.as_str())
            })
            .map(|(at, _)| at)
            .collect::<Vec<_>>()
    };
    let (owned, whole) = (places(on_line), places(line_text));
    let ([column], [_]) = (owned.as_slice(), whole.as_slice()) else {
        return None;
    };
    let target = line_start + column;
    if held(source.get(..target)?, subject) != HeldValue::Kept {
        return None;
    }
    // A function declared below the line can be called above it.
    let below = ts_mask_literals_and_comments(source.get(target..)?);
    if !identifier_offsets(&below, "function").is_empty()
        && held(&source, subject) != HeldValue::Kept
    {
        return None;
    }
    for (prefix, suffix) in super::boundary_selection::OWNER_WRAPPERS {
        let wrapped = format!("{prefix}{source}{suffix}");
        let at = prefix.len() + target;
        let read = parse_on_worker(&owner.file, &wrapped, move |file, text, allocator| {
            let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut path = PathReader {
                source: text,
                at: at as u32,
                read: None,
            };
            path.visit_program(&parsed.program);
            let mut arms = SkippedArms {
                at: at as u32,
                found: false,
            };
            arms.visit_program(&parsed.program);
            if arms.found {
                return Some(None);
            }
            // The outermost function body that holds the comparison.
            Some(path.read.flatten())
        });
        if let Ok(Some(path)) = read {
            return path;
        }
    }
    None
}

/// Finds a comparison in an arm that another value of its statement chooses:
/// `on ? d == null : false`, `cached ?? (d == null)`. The clauses of `&&` and
/// `||` are read elsewhere (#19510).
struct SkippedArms {
    at: u32,
    found: bool,
}

impl<'a> Visit<'a> for SkippedArms {
    fn visit_conditional_expression(
        &mut self,
        expression: &oxc_ast::ast::ConditionalExpression<'a>,
    ) {
        self.found |= holds(expression.consequent.span(), self.at)
            || holds(expression.alternate.span(), self.at);
        oxc_ast_visit::walk::walk_conditional_expression(self, expression);
    }

    fn visit_logical_expression(&mut self, expression: &oxc_ast::ast::LogicalExpression<'a>) {
        self.found |= expression.operator == oxc_syntax::operator::LogicalOperator::Coalesce
            && holds(expression.right.span(), self.at);
        oxc_ast_visit::walk::walk_logical_expression(self, expression);
    }
}

type ComparisonReach = (Vec<GuardCondition>, Vec<Vec<GuardCondition>>);

struct PathReader<'s> {
    source: &'s str,
    at: u32,
    /// Set by the first function body that holds the comparison.
    read: Option<Option<ComparisonReach>>,
}

impl<'a> Visit<'a> for PathReader<'_> {
    fn visit_function_body(&mut self, body: &oxc_ast::ast::FunctionBody<'a>) {
        if self.read.is_none() && holds(body.span, self.at) {
            let mut needed = Vec::new();
            let mut exit_paths = Vec::new();
            self.read = Some(
                self.reach(&body.statements, &mut needed, &mut exit_paths)
                    .map(|()| (needed, exit_paths)),
            );
        }
    }
}

fn holds(span: Span, at: u32) -> bool {
    span.start <= at && at < span.end
}

impl PathReader<'_> {
    fn text(&self, span: Span) -> String {
        span.source_text(self.source).to_string()
    }

    /// Collect what must hold to get from the start of `statements` to the
    /// comparison.
    fn reach(
        &self,
        statements: &[Statement<'_>],
        needed: &mut Vec<GuardCondition>,
        exit_paths: &mut Vec<Vec<GuardCondition>>,
    ) -> Option<()> {
        for statement in statements {
            if holds(statement.span(), self.at) {
                return self.enter(statement, needed, exit_paths);
            }
            self.pass(statement, needed, exit_paths)?;
        }
        None
    }

    /// The statement that holds the comparison.
    fn enter(
        &self,
        statement: &Statement<'_>,
        needed: &mut Vec<GuardCondition>,
        exit_paths: &mut Vec<Vec<GuardCondition>>,
    ) -> Option<()> {
        match statement {
            Statement::BlockStatement(block) => self.reach(&block.body, needed, exit_paths),
            Statement::IfStatement(branch) => {
                if holds(branch.test.span(), self.at) {
                    return self.in_expression(branch.test.span());
                }
                let taken = holds(branch.consequent.span(), self.at);
                needed.push(GuardCondition::needed(self.text(branch.test.span()), taken));
                if taken {
                    self.enter(&branch.consequent, needed, exit_paths)
                } else {
                    self.enter(branch.alternate.as_ref()?, needed, exit_paths)
                }
            }
            Statement::ReturnStatement(statement) => self.in_expression(statement.span),
            Statement::ThrowStatement(statement) => self.in_expression(statement.span),
            Statement::ExpressionStatement(statement) => self.in_expression(statement.span),
            Statement::VariableDeclaration(statement)
                if statement.kind == VariableDeclarationKind::Const =>
            {
                self.in_expression(statement.span)
            }
            // The test runs once before the body can write anything.
            Statement::WhileStatement(statement) if holds(statement.test.span(), self.at) => {
                self.in_expression(statement.test.span())
            }
            _ => None,
        }
    }

    /// A comparison inside a nested function (`rows.filter((r) => ..)`) runs
    /// when that function is called, which nothing here shows.
    fn in_expression(&self, span: Span) -> Option<()> {
        let text = span.source_text(self.source);
        let before = text.get(..(self.at - span.start) as usize)?;
        let code = ts_mask_literals_and_comments(before);
        (!code.contains("=>") && identifier_offsets(&code, "function").is_empty()).then_some(())
    }

    /// The true arm of an outer guard nests another guard that may exit before
    /// the comparison (for example `if (enabled) { if (skip) return 9; }`).
    fn consequent_nests_guarded_exit(&self, arm: &Statement<'_>) -> bool {
        match arm {
            Statement::IfStatement(_) => true,
            Statement::BlockStatement(block) => block.body.iter().any(|statement| {
                matches!(statement, Statement::IfStatement(_)) && self.may_exit(statement)
            }),
            _ => false,
        }
    }

    /// A statement above the comparison: it must not leave the owner, unless
    /// it is an `if` whose test says when it does.
    fn pass(
        &self,
        statement: &Statement<'_>,
        needed: &mut Vec<GuardCondition>,
        exit_paths: &mut Vec<Vec<GuardCondition>>,
    ) -> Option<()> {
        if !self.may_exit(statement) {
            return Some(());
        }
        let branch = match statement {
            Statement::IfStatement(branch) => branch,
            Statement::BlockStatement(block) => {
                return block
                    .body
                    .iter()
                    .try_for_each(|statement| self.pass(statement, needed, exit_paths));
            }
            _ => return None,
        };
        let test = self.text(branch.test.span());
        let otherwise = branch.alternate.as_ref();
        if !self.guard_test_is_readable(&test) {
            return None;
        }
        if !self.may_exit(&branch.consequent) {
            needed.push(GuardCondition::needed(test, true));
            return Some(());
        }
        if !self.consequent_nests_guarded_exit(&branch.consequent) {
            needed.push(GuardCondition::needed(test, false));
            return otherwise.map_or(Some(()), |otherwise| {
                self.pass(otherwise, needed, exit_paths)
            });
        }
        let when_true = [GuardCondition::needed(test.clone(), true)];
        match self.exit_paths_in_arm(&branch.consequent, &when_true) {
            Some(mut paths) => {
                if let Some(alternate) = otherwise {
                    let when_false = [GuardCondition::needed(test.clone(), false)];
                    paths.extend(self.exit_paths_in_arm(alternate, &when_false)?);
                }
                exit_paths.extend(paths);
                Some(())
            }
            None => {
                needed.push(GuardCondition::needed(test, false));
                otherwise.map_or(Some(()), |otherwise| {
                    self.pass(otherwise, needed, exit_paths)
                })
            }
        }
    }

    /// Whether the test of a guard can be ruled out or confirmed for a call.
    fn guard_test_is_readable(&self, test: &str) -> bool {
        if !test.is_ascii() {
            return false;
        }
        let masked = ts_mask_literals_and_comments(test);
        if exit_call_count(&masked) > 0 || implicit_throw_call(&masked) {
            return false;
        }
        !masked.contains("=>") && identifier_offsets(&masked, "function").is_empty()
    }

    /// Each path is the conditions that must hold for one early `return` /
    /// `throw` inside `arm`, prefixed by `when_entered`.
    fn exit_paths_in_arm(
        &self,
        arm: &Statement<'_>,
        when_entered: &[GuardCondition],
    ) -> Option<Vec<Vec<GuardCondition>>> {
        match arm {
            Statement::BlockStatement(block) => self.exit_paths_in_block(&block.body, when_entered),
            _ => self.exit_paths_from_statement(arm, when_entered),
        }
    }

    fn exit_paths_in_block(
        &self,
        statements: &[Statement<'_>],
        when_entered: &[GuardCondition],
    ) -> Option<Vec<Vec<GuardCondition>>> {
        let mut paths = Vec::new();
        for (index, statement) in statements.iter().enumerate() {
            if self.rewrites_guard_before(statements, index)? {
                return None;
            }
            paths.extend(self.exit_paths_from_statement(statement, when_entered)?);
            if !self.statement_can_fall_through(statement) {
                break;
            }
        }
        Some(paths)
    }

    fn exit_paths_from_statement(
        &self,
        statement: &Statement<'_>,
        when_entered: &[GuardCondition],
    ) -> Option<Vec<Vec<GuardCondition>>> {
        match statement {
            Statement::ReturnStatement(_) | Statement::ThrowStatement(_) => {
                Some(vec![when_entered.to_vec()])
            }
            Statement::IfStatement(branch) => {
                let test = self.text(branch.test.span());
                if !self.guard_test_is_readable(&test) {
                    return None;
                }
                let mut paths = Vec::new();
                let mut when_true = when_entered.to_vec();
                when_true.push(GuardCondition::needed(test.clone(), true));
                paths.extend(self.exit_paths_in_arm(&branch.consequent, &when_true)?);
                if let Some(alternate) = &branch.alternate {
                    let mut when_false = when_entered.to_vec();
                    when_false.push(GuardCondition::needed(test, false));
                    paths.extend(self.exit_paths_in_arm(alternate, &when_false)?);
                }
                Some(paths)
            }
            Statement::BlockStatement(block) => self.exit_paths_in_block(&block.body, when_entered),
            Statement::ExpressionStatement(expression) => {
                if self.expression_exits(&expression.expression)? {
                    Some(vec![when_entered.to_vec()])
                } else {
                    Some(Vec::new())
                }
            }
            Statement::WhileStatement(_)
            | Statement::DoWhileStatement(_)
            | Statement::ForStatement(_)
            | Statement::ForInStatement(_)
            | Statement::ForOfStatement(_)
            | Statement::SwitchStatement(_)
            | Statement::TryStatement(_)
            | Statement::WithStatement(_) => None,
            other if self.may_exit(other) => None,
            _ => Some(Vec::new()),
        }
    }

    /// Whether `statement` may end in a `return` / `throw` at its own level.
    fn expression_exits(&self, expression: &Expression<'_>) -> Option<bool> {
        match expression {
            Expression::SequenceExpression(sequence) => sequence
                .expressions
                .last()
                .map(|last| self.expression_exits(last).unwrap_or(false))
                .or(Some(false)),
            Expression::ParenthesizedExpression(inner) => self.expression_exits(&inner.expression),
            other => {
                let code = ts_mask_literals_and_comments(other.span().source_text(self.source));
                Some(exit_call_count(&code) > 0 || implicit_throw_call(&code))
            }
        }
    }

    /// A statement may be followed by another in the same block.
    fn statement_can_fall_through(&self, statement: &Statement<'_>) -> bool {
        match statement {
            Statement::ReturnStatement(_) | Statement::ThrowStatement(_) => false,
            Statement::IfStatement(branch) => {
                let consequent_falls = self.arm_can_fall_through(&branch.consequent);
                match &branch.alternate {
                    None => true,
                    Some(alternate) => consequent_falls || self.arm_can_fall_through(alternate),
                }
            }
            Statement::BlockStatement(block) => self.block_can_fall_through(&block.body),
            Statement::ExpressionStatement(expression) => !self
                .expression_exits(&expression.expression)
                .unwrap_or(false),
            other => !self.may_exit(other),
        }
    }

    fn block_can_fall_through(&self, statements: &[Statement<'_>]) -> bool {
        for statement in statements {
            if self.statement_can_fall_through(statement) {
                return true;
            }
            if self.may_exit(statement) {
                return false;
            }
        }
        true
    }

    fn arm_can_fall_through(&self, arm: &Statement<'_>) -> bool {
        match arm {
            Statement::BlockStatement(block) => self.block_can_fall_through(&block.body),
            other => self.statement_can_fall_through(other),
        }
    }

    /// Whether a statement before `index` writes a parameter a later guard reads.
    fn rewrites_guard_before(&self, statements: &[Statement<'_>], index: usize) -> Option<bool> {
        let later = statements.get(index)?;
        let guard_names = self.guard_parameter_names(later)?;
        if guard_names.is_empty() {
            return Some(false);
        }
        for statement in &statements[..index] {
            if self.statement_writes_parameter(statement, &guard_names)? {
                return Some(true);
            }
        }
        Some(false)
    }

    fn guard_parameter_names(&self, statement: &Statement<'_>) -> Option<Vec<String>> {
        let Statement::IfStatement(branch) = statement else {
            return Some(Vec::new());
        };
        let test = self.text(branch.test.span());
        if !self.guard_test_is_readable(&test) {
            return None;
        }
        Some(
            test.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
                .filter(|word| {
                    !word.is_empty()
                        && word
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '_' | '$'))
                })
                .map(str::to_string)
                .collect(),
        )
    }

    fn statement_writes_parameter(
        &self,
        statement: &Statement<'_>,
        names: &[String],
    ) -> Option<bool> {
        let mut writes = WriteReader {
            source: self.source,
            owner_start: 0,
            params: names,
            comments: Vec::new(),
            found: Vec::new(),
        };
        writes.visit_statement(statement);
        Some(!writes.found.is_empty())
    }

    /// Whether running `statement` may leave the owner or the block around the
    /// comparison. A call that throws inside is a static limit, as it is for
    /// every other boundary reader; `assert(..)` and `process.exit()` count.
    fn may_exit(&self, statement: &Statement<'_>) -> bool {
        struct Exits(bool);
        impl<'a> Visit<'a> for Exits {
            fn visit_return_statement(&mut self, _: &oxc_ast::ast::ReturnStatement<'a>) {
                self.0 = true;
            }
            fn visit_throw_statement(&mut self, _: &oxc_ast::ast::ThrowStatement<'a>) {
                self.0 = true;
            }
            fn visit_break_statement(&mut self, _: &oxc_ast::ast::BreakStatement<'a>) {
                self.0 = true;
            }
            fn visit_continue_statement(&mut self, _: &oxc_ast::ast::ContinueStatement<'a>) {
                self.0 = true;
            }
            fn visit_yield_expression(&mut self, _: &oxc_ast::ast::YieldExpression<'a>) {
                self.0 = true;
            }
            // A nested function's own `return` leaves only that function.
            fn visit_function(
                &mut self,
                _: &oxc_ast::ast::Function<'a>,
                _: oxc_syntax::scope::ScopeFlags,
            ) {
            }
            fn visit_arrow_function_expression(
                &mut self,
                _: &oxc_ast::ast::ArrowFunctionExpression<'a>,
            ) {
            }
        }
        let mut exits = Exits(false);
        exits.visit_statement(statement);
        exits.0 || {
            let code = ts_mask_literals_and_comments(statement.span().source_text(self.source));
            exit_call_count(&code) > 0 || implicit_throw_call(&code)
        }
    }
}

#[cfg(test)]
#[path = "strictness_edit_tests.rs"]
mod tests;
