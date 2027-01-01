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
    argument_stands_alone_as_literal, is_boundary_literal, is_strictness_pair,
    object_literal_field_value,
};
use super::clause_witness::{HeldValue, condition_value, held_value};
use super::guard_entry_guard::{
    CallInputs, GuardCondition, call_excludes_arm, call_meets_all, exit_call_count,
    implicit_throw_call, object_property_text, parameter_annotations, parameter_default_texts,
};
use super::*;
use oxc_ast::ast::{
    Expression, MemberExpression, ObjectPropertyKind, SimpleAssignmentTarget, Statement,
    VariableDeclarationKind,
};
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
    /// See [`ValueEdit::field`].
    field: Vec<String>,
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
        value: Option<&ValueEdit>,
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
        let place = value.and_then(|edit| edit.place);
        // The clauses around the equality: those of a returned value, also when
        // it stands below its `=>`, or none.
        let clauses = value
            .and_then(|edit| edit.deciding.as_deref())
            .map(|value| format!("return {value};"));
        let writes = parameter_writes(owner);
        let base = base_name(&subject);
        let above = line_start_in(
            source.unwrap_or_default(),
            line.saturating_sub(owner.source_start_line()),
        );
        // A write to a field of `d` does not change what `d == null` reads.
        let subject_written = writes.iter().flatten().any(|write| {
            write.name == base
                && (!write.member || subject.contains('.'))
                && (write.wrapped || (!write.member && write.at < above))
        });
        let read =
            |name: &str, conditions: &[GuardCondition], exit_paths: &[Vec<GuardCondition>]| {
                conditions
                    .iter()
                    .map(|condition| condition.text.as_str())
                    .chain([line_text, clauses.as_deref().unwrap_or_default()])
                    .chain(
                        exit_paths
                            .iter()
                            .flat_map(|path| path.iter().map(|condition| condition.text.as_str())),
                    )
                    .any(|text| !identifier_offsets(text, name).is_empty())
            };
        let comparison_path = source
            .filter(|_| !subject_written)
            .and_then(|_| {
                path_to_comparison(owner, line, line_text, boundary_text, place, &subject)
            })
            // `(e as any) = 5` anywhere may change what a condition on the
            // way or another clause of the line reads.
            .filter(|(conditions, exit_paths)| {
                writes.as_ref().is_some_and(|writes| {
                    !writes.iter().any(|write| {
                        write.wrapped
                            && write.name != base
                            && read(&write.name, conditions, exit_paths)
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
            line_text: clauses.clone().unwrap_or_else(|| line_text.to_string()),
            field: value.map(|edit| edit.field.clone()).unwrap_or_default(),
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

    /// `f(x)` of an asserted `f(x).kind` or `f(x)["kind"]`, when `kind` is the
    /// property that the changed value is returned in or an object around it.
    pub(crate) fn read_through<'t>(&self, observed: &'t str) -> Option<&'t str> {
        let without = |read: &'t str, name: &str| {
            let object = if let Some(object) = read.strip_suffix(name) {
                object.strip_suffix('.')?
            } else {
                let (object, key) = read.strip_suffix(']')?.rsplit_once('[')?;
                let quoted = |quote: char| {
                    key.strip_prefix(quote)
                        .and_then(|key| key.strip_suffix(quote))
                        .is_some_and(|key| key == name)
                };
                let is_index = name.bytes().all(|digit| digit.is_ascii_digit());
                if !(quoted('"') || quoted('\'') || (is_index && key == name)) {
                    return None;
                }
                object.strip_suffix("?.").unwrap_or(object)
            };
            Some(object.strip_suffix(['?', '!']).unwrap_or(object).trim_end())
        };
        (1..=self.field.len()).rev().find_map(|depth| {
            self.field[..depth]
                .iter()
                .rev()
                .try_fold(observed.trim(), |rest, name| without(rest, name))
        })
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

/// An edit that only makes equalities of an assigned or returned value strict
/// or loose (`r = d == null ? 1 : 2` to `r = d === null ? 1 : 2`, #22229).
pub(crate) struct ValueEdit {
    /// The changed equality before and after the edit; empty when more than
    /// one changed or the owner cannot be read.
    old: String,
    new: String,
    /// Where the changed operator stands in the owner's text.
    place: Option<usize>,
    /// What decides with the equality, when that can be read: the equality alone
    /// when no `&&` or `||` joins it, else the whole returned value it stands in
    /// when that is on one line.
    deciding: Option<String>,
    /// The properties that lead from the returned value to the changed one:
    /// `a`, `k` for `return { a: { k: d == null } }`.
    field: Vec<String>,
}

impl ValueEdit {
    /// `None` when the lines differ in anything else.
    pub(crate) fn read(
        owner: &TypeScriptOwner,
        line: usize,
        old_line: &str,
        new_line: &str,
    ) -> Option<Self> {
        let changed = changed_strictness_operators(old_line.trim(), new_line.trim())?;
        let places: Vec<usize> = changed.iter().map(|change| change.at).collect();
        let withheld = Self {
            old: String::new(),
            new: String::new(),
            place: None,
            deciding: None,
            field: Vec::new(),
        };
        let Some((equalities, deciding, field)) =
            equalities_in_owner(owner, line, new_line.trim(), &places)
        else {
            return Some(withheld);
        };
        // The text of a string or a comment changed, not an operator.
        if equalities.is_empty() {
            return None;
        }
        let ([change], [(new, at, place)]) = (changed.as_slice(), equalities.as_slice()) else {
            return Some(withheld);
        };
        let Some((before, after)) = new.get(..*at).zip(
            new.get(*at..)
                .and_then(|rest| rest.strip_prefix(change.new)),
        ) else {
            return Some(withheld);
        };
        Some(Self {
            old: format!("{before}{}{after}", change.old),
            new: new.clone(),
            place: Some(*place),
            deciding,
            field,
        })
    }

    /// Whether the equality compares two values and no constant (`a == b`), so
    /// that no single input tells the versions apart.
    pub(crate) fn has_no_constant(&self) -> bool {
        matches!(
            typescript_boundary_comparison_parts(&self.new),
            Some(TsBoundaryComparison::Operands { left, right, .. })
                if !is_boundary_literal(&left) && !is_boundary_literal(&right)
        )
    }

    /// Whether the equality asks for a kind (`typeof d == 'string'`): both
    /// operands are strings, so the edit changes nothing.
    pub(crate) fn is_kind_check(&self) -> bool {
        matches!(
            typescript_boundary_comparison_parts(&self.new),
            Some(TsBoundaryComparison::Kind { .. })
        )
    }

    pub(crate) fn old_equality(&self) -> &str {
        &self.old
    }

    pub(crate) fn equality(&self) -> &str {
        &self.new
    }
}

/// Every place in `text` spelled like an equality operator, also inside a
/// string or a template.
fn equality_spellings(text: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(rest) = text.get(at..) {
        let Some(start) = rest.find(['=', '!', '<', '>']) else {
            break;
        };
        let run = &rest[start..];
        let length = run
            .find(|letter| !matches!(letter, '=' | '!' | '<' | '>'))
            .unwrap_or(run.len());
        if matches!(&run[..length], "==" | "===" | "!=" | "!==") {
            found.push((at + start, &run[..length]));
        }
        at += start + length;
    }
    found
}

/// One operator that the edit made strict or loose, at its place in the new
/// line.
struct OperatorChange<'t> {
    at: usize,
    old: &'t str,
    new: &'t str,
}

/// `None` when the edit changed no equality's strictness, or anything else.
fn changed_strictness_operators<'t>(
    old_line: &'t str,
    new_line: &'t str,
) -> Option<Vec<OperatorChange<'t>>> {
    let (old, new) = (equality_spellings(old_line), equality_spellings(new_line));
    if old.len() != new.len() {
        return None;
    }
    let (mut old_at, mut new_at) = (0, 0);
    let mut changed = Vec::new();
    for ((old_start, old), (new_start, new)) in old.into_iter().zip(new) {
        if old_line.get(old_at..old_start) != new_line.get(new_at..new_start) {
            return None;
        }
        (old_at, new_at) = (old_start + old.len(), new_start + new.len());
        if is_strictness_pair(old, new) {
            changed.push(OperatorChange {
                at: new_start,
                old,
                new,
            });
        } else if old != new {
            return None;
        }
    }
    (!changed.is_empty() && old_line.get(old_at..) == new_line.get(new_at..)).then_some(changed)
}

/// The text of an equality, and where its operator stands in it and in the
/// owner's text.
type OwnedEquality = (String, usize, usize);

/// Whether the owner ends partway through the line that starts at `line_start`
/// of its text: the `;` after an arrow function's body belongs to the statement
/// around it.
fn ends_inside_line(source: &str, line_start: usize, line_text: &str) -> bool {
    source.get(line_start..).is_some_and(|rest| {
        let rest = rest.trim();
        !rest.is_empty() && !rest.contains('\n') && line_text.trim().starts_with(rest)
    })
}

/// The equalities whose operators stand at `places` of the trimmed `line_text`,
/// read from the parsed owner, and what decides with them
/// ([`ValueEdit::deciding`]) and where the result carries them
/// ([`ValueEdit::field`]). `None` when the owner or the line in it cannot be read.
fn equalities_in_owner(
    owner: &TypeScriptOwner,
    line: usize,
    line_text: &str,
    places: &[usize],
) -> Option<(Vec<OwnedEquality>, Option<String>, Vec<String>)> {
    struct Equalities<'s> {
        source: &'s str,
        owner_start: usize,
        targets: Vec<usize>,
        found: Vec<OwnedEquality>,
        returned: Option<String>,
        joined: bool,
        /// A local that holds the changed value, and the properties that lead
        /// to it.
        local: Option<(String, Vec<String>)>,
        /// The properties that lead to the changed value, per `return` of the
        /// owner; `None` for a later one that returns something else.
        fields: Vec<Option<Vec<String>>>,
        /// How many functions are around the node being read.
        depth: usize,
    }
    impl Equalities<'_> {
        fn holds_one(&self, span: Span) -> bool {
            self.targets.iter().any(|at| holds(span, *at as u32))
        }

        /// The properties that lead from `value` to the changed one; `None`
        /// when it does not hold it.
        fn field(&self, value: &Expression<'_>) -> Option<Vec<String>> {
            let value = value.get_inner_expression();
            if let Some(name) = place_name(value) {
                let (local, field) = self.local.as_ref()?;
                return (name == local.as_str()).then(|| field.clone());
            }
            if let Expression::ArrayExpression(array) = value {
                return array
                    .elements
                    .iter()
                    .take_while(|element| !element.is_spread())
                    .enumerate()
                    .find_map(|(index, element)| {
                        let mut field = self.field(element.as_expression()?)?;
                        field.insert(0, index.to_string());
                        Some(field)
                    });
            }
            if let Expression::ObjectExpression(object) = value {
                return object.properties.iter().find_map(|property| {
                    let ObjectPropertyKind::ObjectProperty(property) = property else {
                        return None;
                    };
                    let mut field = self.field(&property.value)?;
                    field.insert(0, property.key.static_name()?.to_string());
                    Some(field)
                });
            }
            self.holds_one(value.span()).then(Vec::new)
        }

        fn returned(&mut self, value: &Expression<'_>) {
            let mut value = value;
            while let Expression::ParenthesizedExpression(inner) = value {
                value = &inner.expression;
            }
            // What an inner function returns is not the owner's result.
            if self.depth == 1 {
                let field = self.field(value);
                let later = self
                    .targets
                    .iter()
                    .all(|at| value.span().start as usize > *at);
                // `return null` has no property that an assertion can read.
                let nothing = value.is_undefined()
                    || (value.is_literal()
                        && !matches!(
                            value,
                            Expression::StringLiteral(_) | Expression::RegExpLiteral(_)
                        ));
                if field.is_some() || (later && !nothing) {
                    self.fields.push(field);
                }
            }
            if self.holds_one(value.span()) {
                let text = value.span().source_text(self.source);
                self.returned = (!text.contains('\n')).then(|| text.to_string());
            }
        }
    }
    impl<'a> Visit<'a> for Equalities<'_> {
        fn visit_logical_expression(&mut self, expression: &oxc_ast::ast::LogicalExpression<'a>) {
            // The left side of `??` always runs, and `SkippedArms` refuses the right.
            self.joined |= expression.operator != oxc_syntax::operator::LogicalOperator::Coalesce
                && self.holds_one(expression.span);
            oxc_ast_visit::walk::walk_logical_expression(self, expression);
        }

        fn visit_variable_declarator(&mut self, declared: &oxc_ast::ast::VariableDeclarator<'a>) {
            if let Some(init) = &declared.init
                && self.holds_one(init.span())
                && let Some(name) = declared.id.get_identifier_name()
                && let Some(field) = self.field(init)
            {
                self.local = Some((name.to_string(), field));
            }
            oxc_ast_visit::walk::walk_variable_declarator(self, declared);
        }

        fn visit_assignment_expression(
            &mut self,
            assignment: &oxc_ast::ast::AssignmentExpression<'a>,
        ) {
            if assignment.operator.is_assign()
                && self.holds_one(assignment.right.span())
                && let Some(field) = self.field(&assignment.right)
            {
                self.local = assignment
                    .left
                    .as_simple_assignment_target()
                    .and_then(|target| assigned_place(target, field));
            }
            oxc_ast_visit::walk::walk_assignment_expression(self, assignment);
        }

        fn visit_return_statement(&mut self, statement: &oxc_ast::ast::ReturnStatement<'a>) {
            if let Some(value) = &statement.argument {
                self.returned(value);
            }
            oxc_ast_visit::walk::walk_return_statement(self, statement);
        }

        fn visit_arrow_function_expression(
            &mut self,
            arrow: &oxc_ast::ast::ArrowFunctionExpression<'a>,
        ) {
            self.depth += 1;
            if arrow.expression
                && let Some(Statement::ExpressionStatement(body)) = arrow.body.statements.first()
            {
                self.returned(&body.expression);
            }
            oxc_ast_visit::walk::walk_arrow_function_expression(self, arrow);
            self.depth -= 1;
        }

        fn visit_function(
            &mut self,
            function: &oxc_ast::ast::Function<'a>,
            flags: oxc_syntax::scope::ScopeFlags,
        ) {
            self.depth += 1;
            oxc_ast_visit::walk::walk_function(self, function, flags);
            self.depth -= 1;
        }

        fn visit_binary_expression(&mut self, binary: &oxc_ast::ast::BinaryExpression<'a>) {
            let between = binary.left.span().end as usize..binary.right.span().start as usize;
            if binary.operator.is_equality()
                && let Some(target) = self.targets.iter().find(|at| between.contains(*at))
            {
                self.found.push((
                    binary.span.source_text(self.source).to_string(),
                    target - binary.span.start as usize,
                    target - self.owner_start,
                ));
            }
            oxc_ast_visit::walk::walk_binary_expression(self, binary);
        }
    }
    let source = owner.source_text.as_deref()?;
    let index = line.checked_sub(owner.source_start_line())?;
    let line_start = line_start_in(source, index);
    let on_line = source.get(line_start..)?.lines().next()?;
    let owned = on_line.trim();
    // The owner's first line can start or end inside the file's line.
    let skipped = if owned == line_text {
        0
    } else if index == 0 && !owned.is_empty() {
        line_text.find(owned)?
    } else if ends_inside_line(source, line_start, line_text) {
        0
    } else {
        return None;
    };
    let indent = on_line.len() - on_line.trim_start().len();
    let targets: Vec<usize> = places
        .iter()
        .filter_map(|place| Some(line_start + indent + place.checked_sub(skipped)?))
        .collect();
    super::boundary_selection::OWNER_WRAPPERS
        .into_iter()
        .find_map(|(prefix, suffix)| {
            let wrapped = format!("{prefix}{source}{suffix}");
            let targets = targets.iter().map(|at| prefix.len() + at).collect();
            parse_on_worker(&owner.file, &wrapped, move |file, text, allocator| {
                let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
                if parsed.panicked || !parsed.errors.is_empty() {
                    return None;
                }
                let mut equalities = Equalities {
                    source: text,
                    owner_start: prefix.len(),
                    targets,
                    found: Vec::new(),
                    returned: None,
                    joined: false,
                    local: None,
                    fields: Vec::new(),
                    depth: 0,
                };
                equalities.visit_program(&parsed.program);
                let deciding = if equalities.joined {
                    equalities.returned
                } else {
                    equalities.found.first().map(|(text, _, _)| text.clone())
                };
                // Two returns that differ in where they carry it name neither.
                let mut fields = equalities.fields;
                fields.dedup();
                let field = match fields.as_slice() {
                    [Some(field)] => field.clone(),
                    _ => Vec::new(),
                };
                Some((equalities.found, deciding, field))
            })
            .ok()
            .flatten()
        })
}

/// The name of a local, or `this`.
fn place_name<'e>(value: &'e Expression<'_>) -> Option<&'e str> {
    match value {
        Expression::Identifier(name) => Some(name.name.as_str()),
        Expression::ThisExpression(_) => Some("this"),
        _ => None,
    }
}

/// The local that `target` writes to, and the properties that lead to the value
/// written there, which holds the changed one at `field`.
fn assigned_place(
    target: &SimpleAssignmentTarget<'_>,
    mut field: Vec<String>,
) -> Option<(String, Vec<String>)> {
    if let SimpleAssignmentTarget::AssignmentTargetIdentifier(name) = target {
        return Some((name.name.to_string(), field));
    }
    let mut member = target.as_member_expression()?;
    loop {
        let name = match (member.static_property_name(), member) {
            (Some(name), _) => name.to_string(),
            // `r[1] = ..`
            (None, MemberExpression::ComputedMemberExpression(member)) => {
                let Expression::NumericLiteral(index) = &member.expression else {
                    return None;
                };
                index.value.to_string()
            }
            _ => return None,
        };
        field.insert(0, name);
        let object = member.object().get_inner_expression();
        if let Some(name) = place_name(object) {
            return Some((name.to_string(), field));
        }
        member = object.as_member_expression()?;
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
        source.get(..line_start_in(source, line.checked_sub(owner.source_start_line())?))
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
/// may be written first. `place` is where the comparison's operator stands in
/// the owner's text, when that is known.
fn path_to_comparison(
    owner: &TypeScriptOwner,
    line: usize,
    line_text: &str,
    boundary_text: &str,
    place: Option<usize>,
    subject: &str,
) -> Option<ComparisonReach> {
    let source = owner.source_text.as_deref()?.to_string();
    let index = line.checked_sub(owner.source_start_line())?;
    let line_start = line_start_in(&source, index);
    let on_line = source.get(line_start..)?.lines().next()?;
    // The owner's first line can start or end inside the file's line
    // (`export const f = (d) => d === null ? 1 : 2;`).
    let same = on_line.trim() == line_text.trim()
        || (index == 0 && !on_line.trim().is_empty() && line_text.contains(on_line.trim()))
        || (place.is_some() && ends_inside_line(&source, line_start, line_text));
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
    let target = match place {
        Some(place) => place,
        None => {
            let (owned, whole) = (places(on_line), places(line_text));
            let ([column], [_]) = (owned.as_slice(), whole.as_slice()) else {
                return None;
            };
            line_start + column
        }
    };
    let before = source.get(..target)?;
    if held(before, subject) != HeldValue::Kept
        // Inside `${..}` the text so far leaves the template open, and maybe
        // a few object literals in it.
        && !(1..=8).any(|braces| {
            held(&format!("{before}{}`", "}".repeat(braces)), subject) == HeldValue::Kept
        })
    {
        return None;
    }
    // A function declared below the line can be called above it.
    // Read from the line and from the whole text: a comparison in a template has
    // the template's end below it, which hides what follows from the first.
    let below = ts_mask_literals_and_comments(source.get(target..)?);
    let whole = ts_mask_literals_and_comments(&source);
    let declares = |text: &str| !identifier_offsets(text, "function").is_empty();
    if (declares(&below) || whole.get(target..).is_none_or(declares))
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
                value: place.is_some(),
                read: None,
            };
            path.visit_program(&parsed.program);
            let mut arms = SkippedArms {
                source: text,
                at: at as u32,
                found: false,
                inside: false,
                conditions: Vec::new(),
                chains: Vec::new(),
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

/// Finds a comparison that something else on its way decides or never runs: an
/// arm of `?:`, `??`, `?.` or a logical assignment (`r ||= d == null`), the default
/// of an inner function's parameter or of a destructured name, the body of an inner function, or `&&` / `||`
/// in a place where its clauses are not read. The clauses of a condition or a
/// returned value on one line are read from the line's text (#19510).
struct SkippedArms<'s> {
    source: &'s str,
    at: u32,
    found: bool,
    /// Whether a function that holds the comparison was entered.
    inside: bool,
    /// The `if` and `while` tests and returned values around the comparison.
    conditions: Vec<Span>,
    /// The optional chains around the node being read.
    chains: Vec<Span>,
}

impl SkippedArms<'_> {
    fn condition(&mut self, expression: &Expression<'_>) {
        let mut expression = expression;
        while let Expression::ParenthesizedExpression(inner) = expression {
            expression = &inner.expression;
        }
        if holds(expression.span(), self.at) {
            self.conditions.push(expression.span());
        }
    }

    /// `y?.f(d == null)` runs nothing after `?.` when `y`, which ends at `end`,
    /// is nullish.
    fn link(&mut self, optional: bool, end: u32) {
        self.found |= optional
            && self.at >= end
            && self
                .chains
                .last()
                .is_some_and(|chain| holds(*chain, self.at));
    }

    fn function(&mut self, span: Span) {
        if holds(span, self.at) {
            self.found |= self.inside;
            self.inside = true;
        }
    }
}

impl<'a> Visit<'a> for SkippedArms<'_> {
    fn visit_function(
        &mut self,
        function: &oxc_ast::ast::Function<'a>,
        flags: oxc_syntax::scope::ScopeFlags,
    ) {
        self.function(function.span);
        oxc_ast_visit::walk::walk_function(self, function, flags);
    }

    fn visit_arrow_function_expression(
        &mut self,
        arrow: &oxc_ast::ast::ArrowFunctionExpression<'a>,
    ) {
        self.function(arrow.span);
        if arrow.expression
            && let Some(Statement::ExpressionStatement(body)) = arrow.body.statements.first()
        {
            self.condition(&body.expression);
        }
        oxc_ast_visit::walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_if_statement(&mut self, statement: &oxc_ast::ast::IfStatement<'a>) {
        self.condition(&statement.test);
        oxc_ast_visit::walk::walk_if_statement(self, statement);
    }

    fn visit_while_statement(&mut self, statement: &oxc_ast::ast::WhileStatement<'a>) {
        self.condition(&statement.test);
        oxc_ast_visit::walk::walk_while_statement(self, statement);
    }

    fn visit_return_statement(&mut self, statement: &oxc_ast::ast::ReturnStatement<'a>) {
        if let Some(value) = &statement.argument {
            self.condition(value);
        }
        oxc_ast_visit::walk::walk_return_statement(self, statement);
    }

    fn visit_conditional_expression(
        &mut self,
        expression: &oxc_ast::ast::ConditionalExpression<'a>,
    ) {
        self.found |= holds(expression.consequent.span(), self.at)
            || holds(expression.alternate.span(), self.at);
        oxc_ast_visit::walk::walk_conditional_expression(self, expression);
    }

    fn visit_logical_expression(&mut self, expression: &oxc_ast::ast::LogicalExpression<'a>) {
        if holds(expression.span, self.at) {
            if expression.operator == oxc_syntax::operator::LogicalOperator::Coalesce {
                self.found |= holds(expression.right.span(), self.at);
            } else {
                let read = self.conditions.last() == Some(&expression.span)
                    && !expression.span.source_text(self.source).contains('\n');
                self.found |= !read;
                // `a && b && c` nests its clauses in one condition.
                self.condition(&expression.left);
                self.condition(&expression.right);
            }
        }
        oxc_ast_visit::walk::walk_logical_expression(self, expression);
    }

    fn visit_assignment_expression(&mut self, assignment: &oxc_ast::ast::AssignmentExpression<'a>) {
        self.found |= assignment.operator.is_logical() && holds(assignment.right.span(), self.at);
        oxc_ast_visit::walk::walk_assignment_expression(self, assignment);
    }

    fn visit_chain_expression(&mut self, chain: &oxc_ast::ast::ChainExpression<'a>) {
        self.chains.push(chain.span);
        oxc_ast_visit::walk::walk_chain_expression(self, chain);
        self.chains.pop();
    }

    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        self.link(call.optional, call.callee.span().end);
        oxc_ast_visit::walk::walk_call_expression(self, call);
    }

    fn visit_member_expression(&mut self, member: &oxc_ast::ast::MemberExpression<'a>) {
        self.link(member.optional(), member.object().span().end);
        oxc_ast_visit::walk::walk_member_expression(self, member);
    }

    // `class { p = d == null }` runs its fields when it is constructed.
    fn visit_property_definition(&mut self, field: &oxc_ast::ast::PropertyDefinition<'a>) {
        self.found |= self.inside && holds(field.span, self.at);
        oxc_ast_visit::walk::walk_property_definition(self, field);
    }

    fn visit_assignment_pattern(&mut self, pattern: &oxc_ast::ast::AssignmentPattern<'a>) {
        self.found |= holds(pattern.right.span(), self.at);
        oxc_ast_visit::walk::walk_assignment_pattern(self, pattern);
    }

    fn visit_assignment_target_with_default(
        &mut self,
        target: &oxc_ast::ast::AssignmentTargetWithDefault<'a>,
    ) {
        self.found |= holds(target.init.span(), self.at);
        oxc_ast_visit::walk::walk_assignment_target_with_default(self, target);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        target: &oxc_ast::ast::AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.found |= target
            .init
            .as_ref()
            .is_some_and(|init| holds(init.span(), self.at));
        oxc_ast_visit::walk::walk_assignment_target_property_identifier(self, target);
    }

    fn visit_formal_parameters(&mut self, parameters: &oxc_ast::ast::FormalParameters<'a>) {
        self.found |= holds(parameters.span, self.at);
        oxc_ast_visit::walk::walk_formal_parameters(self, parameters);
    }
}

type ComparisonReach = (Vec<GuardCondition>, Vec<Vec<GuardCondition>>);

struct PathReader<'s> {
    source: &'s str,
    at: u32,
    /// Whether the edit is one of a value ([`ValueEdit`]), not of a condition.
    value: bool,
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

    /// The statement that holds the comparison. [`SkippedArms`] reads where in it.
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
                    return Some(());
                }
                let taken = holds(branch.consequent.span(), self.at);
                needed.push(GuardCondition::needed(self.text(branch.test.span()), taken));
                if taken {
                    self.enter(&branch.consequent, needed, exit_paths)
                } else {
                    self.enter(branch.alternate.as_ref()?, needed, exit_paths)
                }
            }
            Statement::ReturnStatement(_)
            | Statement::ThrowStatement(_)
            | Statement::ExpressionStatement(_) => Some(()),
            // A `let` that a condition's reader meets is often written again below.
            Statement::VariableDeclaration(statement)
                if self.value || statement.kind == VariableDeclarationKind::Const =>
            {
                Some(())
            }
            // The test runs once before the body can write anything.
            Statement::WhileStatement(statement) if holds(statement.test.span(), self.at) => {
                Some(())
            }
            _ => None,
        }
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
