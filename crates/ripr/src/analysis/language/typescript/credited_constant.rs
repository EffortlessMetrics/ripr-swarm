//! #23101: a changed value of a module constant, put into the assertion.
//!
//! `export const KEYS = { A: 'x' }` edited to `'y'` earns exact credit from an
//! assertion that names `KEYS.A`, also where the test passes on both versions:
//! `expect(KEYS.A.length).toBe(1)`, `expect(KEYS.A).toBe(want)` with `const
//! want = KEYS.A`, or a comparison with the same constant under the name a
//! barrel exports it by. Both values stand in the diff, so the two sides of
//! the assertion are worked out with the old and with the new one.
//!
//! The assertion earns no credit
//!
//! - when both sides can be worked out, and it passes on both versions or on
//!   neither;
//! - when its asserted side has one value on both versions, and its expected
//!   side does not read the changed value;
//! - when both sides read the changed value, and one of them cannot be worked
//!   out: then the expected side moves with the asserted one.
//!
//! One that both sides show to pass on one version only sees the change, also
//! where the test reads the constant under another import name or on a namespace
//! (#23161). Every other assertion keeps the reading it had: one
//! whose expected side is independent, a constant that is not a plain literal
//! or an object of them, an object with a spread or a computed key, and a test
//! that declares the name itself.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use oxc_ast::ast::{
    Declaration, Expression, IdentifierReference, ObjectPropertyKind, PropertyKey, Statement,
    VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;

use super::classifier::{single_local_initializer, ts_same_literal};
use super::literal_eval::{Env, Val, evaluate, same_value};
use super::parse::parse_on_worker;
use super::probe_shape::{module_scalar_constant_literal, module_scalar_constant_name};
use super::{OwnerKind, Parser, SourceType, TypeScriptAssertion, TypeScriptOwner, TypeScriptTest};

/// Locals read through, one inside the other.
const MAX_LOCALS: usize = 3;
/// Names in the rewritten assertion that stand for a value of the constant.
const VALUE: &str = "__ripr_value_";

/// The values of a changed constant before and after the edit.
#[derive(Clone, Debug)]
pub(crate) struct ConstantValues {
    leaves: Vec<Leaf>,
    /// What each test file imports the constant as.
    locals: HashMap<PathBuf, Vec<String>>,
}

#[derive(Clone, Debug)]
struct Leaf {
    /// The keys that lead to it; none for `const LIMIT = 5`.
    path: Vec<String>,
    /// `None` for a value that is no plain literal, which did not change.
    values: Option<(Val, Val)>,
}

impl Leaf {
    fn moved(&self) -> bool {
        matches!(&self.values, Some((old, new)) if !same_value(old, new))
    }
}

/// One side of an assertion.
struct Side {
    /// It reads the changed value, alone or in the whole object.
    moved: bool,
    /// What it is on the two versions.
    values: Option<(Val, Val)>,
}

/// The constant's values, when the edit replaces line `changed` of its
/// declaration in `file_source` and only plain literals change.
pub(crate) fn constant_values(
    owner: &TypeScriptOwner,
    file_source: &str,
    changed: usize,
    old_line: Option<&str>,
) -> Option<ConstantValues> {
    if owner.owner_kind != OwnerKind::ModuleFunction || owner.class_name.is_some() {
        return None;
    }
    let mut lines: Vec<&str> = file_source
        .lines()
        .skip(owner.start_line.checked_sub(1)?)
        .take((owner.end_line + 1).checked_sub(owner.start_line)?)
        .collect();
    let new = literals(&lines.join("\n"))?;
    *lines.get_mut(changed.checked_sub(owner.start_line)?)? = old_line?;
    let old = literals(&lines.join("\n"))?;
    if old.len() != new.len() {
        return None;
    }
    let mut leaves = Vec::new();
    for ((path, old), (new_path, new)) in old.into_iter().zip(new) {
        if path != new_path {
            return None;
        }
        let values = match (old, new) {
            (Ok(old), Ok(new)) => Some((old, new)),
            (Err(old), Err(new)) if old == new => None,
            _ => return None,
        };
        leaves.push(Leaf { path, values });
    }
    leaves.iter().any(Leaf::moved).then(|| ConstantValues {
        leaves,
        locals: HashMap::new(),
    })
}

/// Whether `line` declares the module constant `name` with a literal that a
/// removed line gave it too: it moved, or was exported or typed.
pub(crate) fn keeps_value<'l>(
    name: &str,
    line: &str,
    mut removed: impl Iterator<Item = &'l str>,
) -> bool {
    module_scalar_constant_literal(line).is_some_and(|literal| {
        removed.any(|old| {
            module_scalar_constant_name(old) == Some(name)
                && module_scalar_constant_literal(old)
                    .is_some_and(|old| ts_same_literal(old, literal) || one_value(old, literal))
        })
    })
}

/// Two spellings of one value: `'it\'s'` and `"it's"`, `0x10` and `16`.
fn one_value(old: &str, new: &str) -> bool {
    let read = |text: &str| literals(&format!("const value = {text};"));
    matches!(
        (read(old).as_deref(), read(new).as_deref()),
        (Some([(_, Ok(old))]), Some([(_, Ok(new))])) if same_value(old, new)
    )
}

type Literals = Vec<(Vec<String>, Result<Val, String>)>;

/// The values in `const A = { .. };`, by path; the text of one that is no
/// plain literal.
fn literals(source: &str) -> Option<Literals> {
    parse_on_worker(Path::new("constant.ts"), source, |_, source, allocator| {
        let parsed = Parser::new(allocator, source, SourceType::ts()).parse();
        if !parsed.errors.is_empty() || parsed.panicked {
            return None;
        }
        let [statement] = parsed.program.body.as_slice() else {
            return None;
        };
        let declaration = match statement {
            Statement::ExportNamedDeclaration(export) => export.declaration.as_ref()?,
            statement => statement.as_declaration()?,
        };
        let Declaration::VariableDeclaration(variable) = declaration else {
            return None;
        };
        let [declarator] = variable.declarations.as_slice() else {
            return None;
        };
        (variable.kind == VariableDeclarationKind::Const)
            .then(|| values_of(declarator.init.as_ref()?, source))
            .flatten()
    })
    .ok()
    .flatten()
}

fn values_of(value: &Expression<'_>, source: &str) -> Option<Literals> {
    let mut found = Literals::new();
    let mut path = Vec::new();
    collect(value, source, &mut path, &mut found)?;
    Some(found)
}

fn collect(
    value: &Expression<'_>,
    source: &str,
    path: &mut Vec<String>,
    found: &mut Literals,
) -> Option<()> {
    let value = frozen(value.get_inner_expression());
    let Expression::ObjectExpression(object) = value else {
        let span = value.span();
        let text = source.get(span.start as usize..span.end as usize)?;
        let literal = evaluate(value, &Env::new(), 0);
        found.push((path.clone(), literal.ok_or_else(|| text.to_string())));
        return Some(());
    };
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        let key = match &property.key {
            PropertyKey::StaticIdentifier(key) => key.name.to_string(),
            PropertyKey::StringLiteral(key) => key.value.to_string(),
            _ => return None,
        };
        path.push(key);
        // A key given twice, or an accessor.
        if property.method
            || property.kind != oxc_ast::ast::PropertyKind::Init
            || found.iter().any(|(known, _)| known.starts_with(path))
        {
            return None;
        }
        collect(&property.value, source, path, found)?;
        path.pop();
    }
    Some(())
}

/// `{ .. }` of `Object.freeze({ .. })`.
fn frozen<'b, 'a>(value: &'b Expression<'a>) -> &'b Expression<'a> {
    if let Expression::CallExpression(call) = value
        && let Expression::StaticMemberExpression(callee) = &call.callee
        && callee.property.name == "freeze"
        && matches!(&callee.object, Expression::Identifier(it) if it.name == "Object")
        && let [argument] = call.arguments.as_slice()
        && let Some(argument) = argument.as_expression()
    {
        return argument.get_inner_expression();
    }
    value
}

impl ConstantValues {
    pub(crate) fn with_locals(
        mut self,
        locals: impl Iterator<Item = (PathBuf, Vec<String>)>,
    ) -> Self {
        self.locals = locals.collect();
        self
    }

    /// Whether `assertion` passes on both versions, or on neither, as far as
    /// the edit goes. `names` are what the test calls the constant, and
    /// `receivers` the namespaces it is a member of.
    pub(crate) fn rules_out(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
        names: &[&str],
        receivers: &[String],
    ) -> bool {
        let Some((asserted, expected)) = self.sides(test, assertion, names, receivers) else {
            return false;
        };
        match (&asserted.values, &expected.values) {
            (Some((old, new)), Some((old_expected, new_expected))) if compares(assertion) => {
                same_value(old, old_expected) == same_value(new, new_expected)
            }
            (Some((old, new)), _) if !expected.moved => same_value(old, new),
            _ => asserted.moved && expected.moved,
        }
    }

    /// Whether both sides of `assertion` can be worked out, and it passes on
    /// one version only.
    pub(crate) fn tells_apart(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
        names: &[&str],
        receivers: &[String],
    ) -> bool {
        compares(assertion)
            && self
                .sides(test, assertion, names, receivers)
                .and_then(|(asserted, expected)| Some((asserted.values?, expected.values?)))
                .is_some_and(|((old, new), (old_expected, new_expected))| {
                    same_value(&old, &old_expected) != same_value(&new, &new_expected)
                })
    }

    /// The asserted and the expected side, when one of them reads the changed
    /// value.
    fn sides(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
        names: &[&str],
        receivers: &[String],
    ) -> Option<(Side, Side)> {
        let mut names = names.to_vec();
        let locals = self.locals.get(&test.file).into_iter().flatten();
        names.extend(locals.map(String::as_str));
        // The test's own value under the name of the constant.
        if names
            .iter()
            .any(|name| single_local_initializer(test, name).is_some())
        {
            return None;
        }
        let side = |text: &str| self.side(text, test, &names, receivers);
        let expected = assertion
            .expected_value_or_variant
            .as_deref()
            .or(assertion.dynamic_expected_text.as_deref());
        let asserted = side(assertion.observed_expression.as_deref()?)?;
        let expected = side(expected?)?;
        (asserted.moved || expected.moved).then_some((asserted, expected))
    }

    fn side(
        &self,
        text: &str,
        test: &TypeScriptTest,
        names: &[&str],
        receivers: &[String],
    ) -> Option<Side> {
        let mut text = text.to_string();
        for _ in 0..MAX_LOCALS {
            text = locals_inlined(text, test, names, receivers)?;
        }
        let leaves = self.leaves.clone();
        let names = names.iter().map(ToString::to_string).collect();
        let receivers = receivers.to_vec();
        with_expression(&text, move |expression, source| {
            let mut reads = Reads {
                leaves,
                names,
                receivers,
                found: Vec::new(),
                moved: false,
            };
            reads.visit_expression(expression);
            let (moved, found) = (reads.moved, reads.found);
            let (mut old, mut new) = (Env::new(), Env::new());
            let mut rewritten = source.to_string();
            for (index, read) in found.iter().enumerate().rev() {
                let name = format!("{VALUE}{index}");
                rewritten.replace_range(read.start..read.end, &name);
                old.push((name.clone(), read.old.clone()));
                new.push((name, read.new.clone()));
            }
            Some((moved, rewritten, old, new))
        })
        .map(|(moved, rewritten, old, new)| Side {
            moved,
            values: with_expression(&rewritten, move |expression, _| {
                Some((
                    evaluate(expression, &old, 0)?,
                    evaluate(expression, &new, 0)?,
                ))
            }),
        })
    }
}

/// Whether the matcher compares its two sides for equality.
fn compares(assertion: &TypeScriptAssertion) -> bool {
    let matcher = assertion.matcher.rsplit('.').next().unwrap_or_default();
    matches!(
        matcher,
        "toBe" | "toEqual" | "toStrictEqual" | "strictEqual" | "deepStrictEqual" | "is"
    )
}

/// `text` with each local the test gives one value replaced by that value.
fn locals_inlined(
    text: String,
    test: &TypeScriptTest,
    names: &[&str],
    receivers: &[String],
) -> Option<String> {
    let mut locals = with_expression(&text, |expression, _| {
        let mut identifiers = Identifiers::default();
        identifiers.visit_expression(expression);
        Some(identifiers.0)
    })?;
    locals.retain(|(name, ..)| !names.contains(&name.as_str()) && !receivers.contains(name));
    // From the last to the first, so the places before it hold.
    locals.sort_by_key(|(_, start, _)| std::cmp::Reverse(*start));
    let mut inlined = format!("({text}\n)");
    let mut found = false;
    for (name, start, end) in locals {
        if let Some(local) = single_local_initializer(test, &name) {
            inlined.replace_range(start..end, &format!("({}\n)", local.initializer.trim()));
            found = true;
        }
    }
    Some(if found { inlined } else { text })
}

/// Reads `text` as one expression; offsets are those of `(text\n)`.
fn with_expression<T: Send + 'static>(
    text: &str,
    read: impl FnOnce(&Expression<'_>, &str) -> Option<T> + Send + 'static,
) -> Option<T> {
    let source = format!("({text}\n)");
    parse_on_worker(
        Path::new("asserted.ts"),
        &source,
        move |_, source, allocator| {
            let parsed = Parser::new(allocator, source, SourceType::ts()).parse();
            let [Statement::ExpressionStatement(statement)] = parsed.program.body.as_slice() else {
                return None;
            };
            (parsed.errors.is_empty() && !parsed.panicked)
                .then(|| read(&statement.expression, source))
                .flatten()
        },
    )
    .ok()
    .flatten()
}

/// The names an expression reads, with their place.
#[derive(Default)]
struct Identifiers(Vec<(String, usize, usize)>);

impl<'a> Visit<'a> for Identifiers {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.0.push((
            it.name.to_string(),
            it.span.start as usize,
            it.span.end as usize,
        ));
    }
}

/// A read of one value of the constant.
struct Read {
    start: usize,
    end: usize,
    old: Val,
    new: Val,
}

struct Reads {
    leaves: Vec<Leaf>,
    names: Vec<String>,
    receivers: Vec<String>,
    /// In the order of the text, none inside another.
    found: Vec<Read>,
    moved: bool,
}

/// `(a, [b, c])` of `a.b["c"]`.
fn member_path(expression: &Expression<'_>) -> Option<(String, Vec<String>)> {
    match expression.get_inner_expression() {
        Expression::Identifier(it) => Some((it.name.to_string(), Vec::new())),
        Expression::StaticMemberExpression(it) => {
            let (root, mut path) = member_path(&it.object)?;
            path.push(it.property.name.to_string());
            Some((root, path))
        }
        Expression::ComputedMemberExpression(it) => {
            let Expression::StringLiteral(key) = &it.expression else {
                return None;
            };
            let (root, mut path) = member_path(&it.object)?;
            path.push(key.value.to_string());
            Some((root, path))
        }
        _ => None,
    }
}

impl Reads {
    /// The keys read on the constant.
    fn path(&self, expression: &Expression<'_>) -> Option<Vec<String>> {
        let (root, mut path) = member_path(expression)?;
        if self.names.contains(&root) {
            return Some(path);
        }
        let named = path.first().is_some_and(|it| self.names.contains(it));
        (named && self.receivers.contains(&root)).then(|| path.split_off(1))
    }
}

/// The length of a string as JavaScript counts it.
fn length(value: &Val) -> Option<Val> {
    match value {
        Val::Str(text) => u32::try_from(text.encode_utf16().count())
            .ok()
            .map(|length| Val::Num(f64::from(length))),
        _ => None,
    }
}

impl<'a> Visit<'a> for Reads {
    fn visit_expression(&mut self, expression: &Expression<'a>) {
        let Some(path) = self.path(expression) else {
            walk::walk_expression(self, expression);
            return;
        };
        let leaves = &self.leaves;
        let whole = |leaf: &&Leaf| leaf.path == path;
        let measured = |leaf: &&Leaf| matches!(path.split_last(), Some((last, of)) if last == "length" && leaf.path == of);
        let values = match leaves.iter().find(whole) {
            Some(leaf) => leaf.values.clone(),
            None => leaves.iter().find(measured).and_then(|leaf| {
                let (old, new) = leaf.values.as_ref()?;
                Some((length(old)?, length(new)?))
            }),
        };
        // `KEYS`, `KEYS.a` of `a: { b: 1 }`, and `KEYS.a.b.slice`.
        self.moved |= leaves.iter().any(|leaf| {
            leaf.moved() && (leaf.path.starts_with(&path) || path.starts_with(&leaf.path))
        });
        match values {
            Some((old, new)) => {
                let span = expression.span();
                self.found.push(Read {
                    start: span.start as usize,
                    end: span.end as usize,
                    old,
                    new,
                });
            }
            None => walk::walk_expression(self, expression),
        }
    }
}
