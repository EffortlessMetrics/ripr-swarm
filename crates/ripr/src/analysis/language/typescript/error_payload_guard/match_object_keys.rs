//! #20319: which properties of the thrown error an edit can move, so that
//! `rejects.toMatchObject({ code: "E_BAD" })` earns no credit for a changed
//! message.
//!
//! `toMatchObject` reads only the properties its object lists. For an edit
//! inside the arguments of a thrown or rejected `new X(..)` this reader
//! names the properties those arguments reach: `message` for a built-in
//! error, and for a class of the same file whatever its constructor stores
//! each changed parameter in. Anything it does not follow (an imported
//! class, a constructor that does more than store its parameters, an
//! accessor, an argument that calls something and may throw its own error)
//! gives `None`, and the payload keeps the credit it had.

use super::*;
use oxc_ast::ast::{
    AssignmentTarget, CallExpression, Class, ClassElement, MethodDefinitionKind, NewExpression,
};
use oxc_ast_visit::{Visit, walk};
use std::collections::BTreeSet;

/// The error properties the edit of one thrown expression can change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct MovedErrorKeys(BTreeSet<String>);

impl MovedErrorKeys {
    /// Whether an object payload lists a property the edit can change.
    /// `true` for text ripr cannot read.
    pub(super) fn listed_in(&self, payload: &str) -> bool {
        tokenize(payload).is_none()
            || self
                .0
                .iter()
                .any(|key| object_has_top_level_key(payload, key))
    }
}

/// Reads the edit of `old_line` to `new_line`, a one-line `throw` or
/// `Promise.reject(..)` of the file `source`.
pub(super) fn moved_error_keys(
    file: &Path,
    source: &str,
    old_line: &str,
    new_line: &str,
) -> Option<MovedErrorKeys> {
    let (old, new) = (thrown_expression(old_line)?, thrown_expression(new_line)?);
    let text = format!("({old});\n({new});\n");
    let edit = parse_on_worker(file, &text, |file, text, allocator| {
        let parsed = Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let [
            Statement::ExpressionStatement(old),
            Statement::ExpressionStatement(new),
        ] = parsed.program.body.as_slice()
        else {
            return None;
        };
        argument_edit(&old.expression, &new.expression, text)
    })
    .ok()
    .flatten()?;
    let keys = if BUILTIN_ERROR_CLASSES.contains(&edit.class.as_str())
        && !ts_mask_literals_and_comments(source).contains(&format!("class {} ", edit.class))
    {
        let mut keys = BTreeSet::new();
        for position in &edit.positions {
            keys.extend(builtin_keys(*position)?);
        }
        keys
    } else {
        parse_on_worker(file, source, move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut finder = ClassFinder {
                name: &edit.class,
                positions: &edit.positions,
                found: Vec::new(),
            };
            finder.visit_program(&parsed.program);
            match finder.found.as_mut_slice() {
                [keys] => keys.take(),
                _ => None,
            }
        })
        .ok()
        .flatten()?
    };
    Some(MovedErrorKeys(keys))
}

/// The properties a built-in error sets from the argument at `position`:
/// the message, then `{ cause }`.
fn builtin_keys(position: usize) -> Option<Vec<String>> {
    let keys: &[&str] = match position {
        0 => &["message", "stack"],
        1 => &["cause"],
        _ => return None,
    };
    Some(keys.iter().map(|key| (*key).to_string()).collect())
}

/// The operand of the one `throw` on the line, or its `Promise.reject(..)`.
fn thrown_expression(line: &str) -> Option<&str> {
    let masked = super::super::tests_extract::byte_preserving_code_mask(line)?;
    let starts: Vec<usize> = ["throw ", "Promise.reject("]
        .iter()
        .flat_map(|site| masked.match_indices(site).map(|(at, _)| at))
        .collect();
    let [start] = starts.as_slice() else {
        return None;
    };
    let end = masked.trim_end().len();
    let end = masked[..end]
        .strip_suffix(';')
        .map_or(end, |text| text.trim_end().len());
    let text = line.get(*start..end)?;
    Some(text.strip_prefix("throw ").unwrap_or(text).trim())
}

struct ArgumentEdit {
    class: String,
    /// The positions of the arguments the edit changed.
    positions: Vec<usize>,
}

/// `None` unless both sides construct the same class with the same number
/// of arguments, and no changed argument can throw an error of its own.
fn argument_edit(old: &Expression<'_>, new: &Expression<'_>, text: &str) -> Option<ArgumentEdit> {
    let (old, new) = (constructed(old)?, constructed(new)?);
    let (Expression::Identifier(old_class), Expression::Identifier(new_class)) =
        (&old.callee, &new.callee)
    else {
        return None;
    };
    if old_class.name != new_class.name || old.arguments.len() != new.arguments.len() {
        return None;
    }
    let written = |span: oxc_span::Span| text.get(span.start as usize..span.end as usize);
    let mut positions = Vec::new();
    for (position, (old, new)) in old.arguments.iter().zip(&new.arguments).enumerate() {
        let (old, new) = (old.as_expression()?, new.as_expression()?);
        let (old_text, new_text) = (written(old.span())?, written(new.span())?);
        if old_text == new_text {
            continue;
        }
        let mut reads = MayThrow {
            old: old_text,
            text,
            found: false,
        };
        reads.visit_expression(new);
        if reads.found {
            return None;
        }
        positions.push(position);
    }
    (!positions.is_empty()).then(|| ArgumentEdit {
        class: new_class.name.to_string(),
        positions,
    })
}

fn constructed<'e, 'a>(expression: &'e Expression<'a>) -> Option<&'e NewExpression<'a>> {
    match expression {
        Expression::ParenthesizedExpression(inner) => constructed(&inner.expression),
        Expression::NewExpression(new) => Some(new),
        Expression::CallExpression(call) => match (&call.callee, call.arguments.as_slice()) {
            (Expression::StaticMemberExpression(member), [argument])
                if member.property.name == "reject"
                    && matches!(&member.object, Expression::Identifier(object) if object.name == "Promise") =>
            {
                constructed(argument.as_expression()?)
            }
            _ => None,
        },
        _ => None,
    }
}

/// Whether an argument calls something, or reads a member the old argument
/// did not read (`user.name` of a missing `user` throws).
struct MayThrow<'t> {
    old: &'t str,
    text: &'t str,
    found: bool,
}

impl<'a> Visit<'a> for MayThrow<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let safe =
            matches!(&call.callee, Expression::Identifier(callee) if callee.name == "String");
        self.found |= !safe;
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, _: &NewExpression<'a>) {
        self.found = true;
    }

    fn visit_await_expression(&mut self, _: &oxc_ast::ast::AwaitExpression<'a>) {
        self.found = true;
    }

    fn visit_member_expression(&mut self, member: &oxc_ast::ast::MemberExpression<'a>) {
        let span = member.span();
        self.found |= self
            .text
            .get(span.start as usize..span.end as usize)
            .is_none_or(|read| !self.old.contains(read));
        walk::walk_member_expression(self, member);
    }
}

struct ClassFinder<'e> {
    name: &'e str,
    positions: &'e [usize],
    /// One entry per declaration of the name.
    found: Vec<Option<BTreeSet<String>>>,
}

impl<'a> Visit<'a> for ClassFinder<'_> {
    fn visit_binding_identifier(&mut self, identifier: &oxc_ast::ast::BindingIdentifier<'a>) {
        // An import, a parameter or a variable of the same name.
        if identifier.name == self.name {
            self.found.push(None);
        }
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        if class.is_declaration() && class.id.as_ref().is_some_and(|id| id.name == self.name) {
            self.found.push(class_keys(class, self.positions));
            walk::walk_class_body(self, &class.body);
            return;
        }
        walk::walk_class(self, class);
    }
}

/// The properties a direct subclass of a built-in error stores the changed
/// parameters in.
fn class_keys(class: &Class<'_>, positions: &[usize]) -> Option<BTreeSet<String>> {
    let Some(Expression::Identifier(parent)) = &class.super_class else {
        return None;
    };
    if !BUILTIN_ERROR_CLASSES.contains(&parent.name.as_str()) || !class.decorators.is_empty() {
        return None;
    }
    let mut constructor = None;
    for element in &class.body.body {
        match element {
            ClassElement::MethodDefinition(method) => match method.kind {
                MethodDefinitionKind::Constructor if method.value.body.is_some() => {
                    constructor = Some(&method.value);
                }
                MethodDefinitionKind::Constructor | MethodDefinitionKind::Method => {}
                // An accessor can derive a listed property from a moved one.
                MethodDefinitionKind::Get | MethodDefinitionKind::Set => return None,
            },
            // `label = this.status + 1` derives one, too.
            ClassElement::PropertyDefinition(property) => {
                if property.r#static {
                    continue;
                }
                let plain = property.value.as_ref().is_none_or(|value| {
                    matches!(
                        value,
                        Expression::NumericLiteral(_)
                            | Expression::StringLiteral(_)
                            | Expression::BooleanLiteral(_)
                            | Expression::NullLiteral(_)
                    ) || matches!(value, Expression::TSAsExpression(cast)
                        if matches!(cast.expression, Expression::StringLiteral(_) | Expression::NumericLiteral(_)))
                });
                if !plain {
                    return None;
                }
            }
            _ => return None,
        }
    }
    let mut keys = BTreeSet::new();
    let Some(constructor) = constructor else {
        // The parent's own constructor runs with the same arguments.
        for position in positions {
            keys.extend(builtin_keys(*position)?);
        }
        return Some(keys);
    };
    if constructor.params.rest.is_some() {
        return None;
    }
    let mut moved: Vec<&str> = Vec::new();
    for position in positions {
        let param = constructor.params.items.get(*position)?;
        let BindingPattern::BindingIdentifier(identifier) = &param.pattern else {
            return None;
        };
        let name = identifier.name.as_str();
        if param.accessibility.is_some() || param.readonly {
            keys.insert(name.to_string());
        }
        moved.push(name);
    }
    // A default that reads an earlier parameter hands the edit on.
    if constructor
        .params
        .items
        .iter()
        .filter_map(|param| param.initializer.as_deref())
        .any(|initializer| names_any(initializer, &moved))
    {
        return None;
    }
    for statement in &constructor.body.as_ref()?.statements {
        let Statement::ExpressionStatement(statement) = statement else {
            return None;
        };
        match &statement.expression {
            Expression::CallExpression(call) => {
                if matches!(call.callee, Expression::Super(_)) {
                    for (position, argument) in call.arguments.iter().enumerate() {
                        if names_any(argument.as_expression()?, &moved) {
                            keys.extend(builtin_keys(position)?);
                        }
                    }
                } else if !is_error_setup(call) {
                    return None;
                }
            }
            // `this.code = code`, straight from a parameter or a literal.
            Expression::AssignmentExpression(assignment) => {
                let AssignmentTarget::StaticMemberExpression(target) = &assignment.left else {
                    return None;
                };
                if !matches!(target.object, Expression::ThisExpression(_)) {
                    return None;
                }
                let mut this = ReadsThis(false);
                this.visit_expression(&assignment.right);
                if this.0 {
                    return None;
                }
                if names_any(&assignment.right, &moved) {
                    keys.insert(target.property.name.to_string());
                }
            }
            _ => return None,
        }
    }
    Some(keys)
}

/// `Object.setPrototypeOf(this, ..)` and `Error.captureStackTrace(..)`.
fn is_error_setup(call: &CallExpression<'_>) -> bool {
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return false;
    };
    let Expression::Identifier(object) = &member.object else {
        return false;
    };
    matches!(
        (object.name.as_str(), member.property.name.as_str()),
        ("Object", "setPrototypeOf") | ("Error", "captureStackTrace")
    )
}

/// `this` read as a value; `this.constructor.name` holds no argument.
struct ReadsThis(bool);

impl<'a> Visit<'a> for ReadsThis {
    fn visit_member_expression(&mut self, member: &oxc_ast::ast::MemberExpression<'a>) {
        if matches!(member.object(), Expression::ThisExpression(_))
            && member
                .static_property_name()
                .is_some_and(|name| name == "constructor")
        {
            return;
        }
        walk::walk_member_expression(self, member);
    }

    fn visit_this_expression(&mut self, _: &oxc_ast::ast::ThisExpression) {
        self.0 = true;
    }
}

fn names_any(expression: &Expression<'_>, names: &[&str]) -> bool {
    struct Names<'n> {
        names: &'n [&'n str],
        found: bool,
    }
    impl<'a> Visit<'a> for Names<'_> {
        fn visit_identifier_reference(
            &mut self,
            identifier: &oxc_ast::ast::IdentifierReference<'a>,
        ) {
            self.found |= self.names.contains(&identifier.name.as_str());
        }
    }
    let mut reader = Names {
        names,
        found: false,
    };
    reader.visit_expression(expression);
    reader.found
}
