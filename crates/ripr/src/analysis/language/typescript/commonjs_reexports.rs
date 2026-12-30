//! CommonJS re-export edges for the bounded re-export index (#15284).
//!
//! A CommonJS barrel forwards another module's export without an ES
//! `export ... from`:
//!
//! ```js
//! module.exports = { parse: require('./parse') };
//! exports.parse = require('./parse').parse;
//! module.exports = require('./parse');
//! var parse = require('./parse'); module.exports = { parse: parse };
//! ```
//!
//! Each shape becomes an edge the ESM resolver already follows: a named edge
//! `(barrel, exported) -> (original, source)` (`original` is `default` when
//! the whole `require()` value is forwarded) or a whole-module forward
//! `barrel -> source`. The extraction is syntax-only and fail-closed: only
//! top-level statements with a literal relative `require()` are read, and the
//! whole file is refused when any other use of `module`, `exports` or a local
//! `require` binding could rewrite the exports.

use super::owners::{
    object_binding_key_name, require_member_source, require_string_literal_source,
};
use super::related_tests::{export_target_module, normalized_module_path};
use super::tsconfig::TsAliasMap;
use oxc_ast::ast::{
    AssignmentOperator, AssignmentTarget, BindingPattern, Expression, ObjectPropertyKind,
    PropertyKey, PropertyKind, Statement, VariableDeclarationKind,
};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// CommonJS re-export edges of one module.
#[derive(Debug, Default)]
pub(crate) struct CommonJsReExports {
    /// `((module, exported), (original, source))`, the same shape as the ES
    /// named re-export entries.
    pub(crate) entries: Vec<((String, String), (String, String))>,
    /// `(module, source)` for `module.exports = require('./source')`.
    pub(crate) forwards: Vec<(String, String)>,
    /// `(module, source)` for a function export that takes over every member of
    /// `source`'s whole value (#20989): `Object.assign(fn, source);
    /// module.exports = fn;`.
    pub(crate) member_copies: Vec<(String, String)>,
    /// Names this module assigns exactly once onto its CommonJS exports
    /// (`exports.NAME = ...`, `module.exports = { NAME: ... }`), whatever the
    /// value. A whole-module forward INTO this module resolves only these
    /// names (and the whole value), never an unexported declaration.
    pub(crate) own_names: Vec<String>,
    /// The reported own names cover every export of a plain class module.
    pub(crate) names_complete: bool,
    /// Export names that collide with a class declaration but bind another class.
    pub(crate) class_aliases: Vec<(String, String)>,
}

/// One forwarded value: the `require()` source and the member picked off it
/// (`None` is the whole `require()` value).
type Forward = (String, Option<String>);

#[derive(Default)]
pub(super) struct ModuleUses {
    /// Identifier references to `module` / `exports`.
    export_roots: usize,
    /// A binding named `require` (the file is not calling Node's loader).
    binds_require: bool,
    /// A with environment or eval can introduce a name absent from the AST.
    opaque_bindings: bool,
    /// Every binding of each name anywhere in the file, nested scopes
    /// included: a forwarded local must be bound exactly once.
    bindings: HashMap<String, usize>,
}

impl ModuleUses {
    pub(super) fn of_body(body: &[Statement<'_>]) -> Self {
        use oxc_ast_visit::Visit;
        let mut uses = Self::default();
        for statement in body {
            uses.visit_statement(statement);
        }
        uses
    }

    pub(super) fn binds_once(&self, name: &str) -> bool {
        !self.opaque_bindings && self.bindings.get(name) == Some(&1)
    }
}

impl<'a> oxc_ast_visit::Visit<'a> for ModuleUses {
    fn visit_identifier_reference(&mut self, identifier: &oxc_ast::ast::IdentifierReference<'a>) {
        self.opaque_bindings |= identifier.name == "eval";
        if matches!(identifier.name.as_str(), "module" | "exports") {
            self.export_roots += 1;
        }
    }
    fn visit_with_statement(&mut self, statement: &oxc_ast::ast::WithStatement<'a>) {
        self.opaque_bindings = true;
        oxc_ast_visit::walk::walk_with_statement(self, statement);
    }
    fn visit_binding_identifier(&mut self, identifier: &oxc_ast::ast::BindingIdentifier<'a>) {
        if matches!(identifier.name.as_str(), "module" | "exports" | "require") {
            self.binds_require = true;
        }
        *self
            .bindings
            .entry(identifier.name.to_string())
            .or_default() += 1;
    }
}

pub(super) fn commonjs_reexports(
    relative: &Path,
    body: &[Statement<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: &Path,
    uses: &ModuleUses,
) -> CommonJsReExports {
    let mut out = CommonJsReExports::default();
    let module = normalized_module_path(relative);
    // A written `require` (Node's loader is a parameter, so `require = f`
    // declares nothing) is not the loader either.
    let writes = super::owners::identifier_writes(body);
    if uses.binds_require || writes.contains("require") || top_level_this(body) {
        return out;
    }
    let locals = require_locals(body, &writes, &uses.bindings);
    let forward_of = |expression: &Expression<'_>, at: usize| -> Option<Forward> {
        let expression = expression.get_inner_expression();
        if let Some(source) = require_string_literal_source(expression) {
            return Some((source, None));
        }
        if let Some((source, member)) = require_member_source(expression, &HashMap::new()) {
            return Some((source, Some(member)));
        }
        let Expression::Identifier(identifier) = expression else {
            return None;
        };
        // A local read before its declaration runs is still `undefined`.
        locals
            .get(identifier.name.as_str())
            .filter(|(_, declared_at)| *declared_at < at)
            .map(|(forward, _)| forward.clone())
    };
    let resolve = |source: &str| export_target_module(relative, source, alias_map, workspace_root);
    // (exported name, forwarded value, bare `exports.NAME` form)
    let mut named: Vec<(String, Option<Forward>, bool, usize)> = Vec::new();
    let mut whole: Vec<(Option<Forward>, usize)> = Vec::new();
    // The name `module.exports = name` exports.
    let mut whole_name: Option<&str> = None;
    // References to `module`/`exports` the recognized statements account for.
    let mut accounted = 0usize;
    // The whole write `exports = module.exports = value;` (#18084) also
    // points the bare `exports` at the new value, so a later bare
    // `exports.NAME` write lands on the module's exports.
    let mut exports_rebound_at: Option<usize> = None;
    // `Object.assign` is the builtin only when the file never binds or
    // writes `Object`.
    let object_is_builtin = !uses.bindings.contains_key("Object") && !writes.contains("Object");
    for (position, statement) in body.iter().enumerate() {
        // TypeScript `export = value;` compiles to `module.exports = value;`
        // (#16365): the same whole write, naming neither root, so it adds
        // nothing to `accounted`. Beside a `module.exports =` write it makes
        // two whole writes, which refuses the file below.
        let (target, right) = match statement {
            Statement::TSExportAssignment(assignment) => {
                (Some(ExportTarget::Whole), &assignment.expression)
            }
            Statement::ExpressionStatement(statement) => {
                let Expression::AssignmentExpression(assign) =
                    statement.expression.get_inner_expression()
                else {
                    continue;
                };
                if assign.operator != AssignmentOperator::Assign {
                    continue;
                }
                if let Some(value) = rebinding_whole_write(assign) {
                    // `exports` here; `module` is counted by the whole write.
                    accounted += 1;
                    exports_rebound_at = Some(position);
                    (Some(ExportTarget::Whole), value)
                } else {
                    (export_target(&assign.left), &assign.right)
                }
            }
            _ => continue,
        };
        match target {
            Some(ExportTarget::Whole) => {
                // A Proxy controls reads and writes even for statically named keys.
                if proxy_export_target(right) {
                    return out;
                }
                if !matches!(statement, Statement::TSExportAssignment(_)) {
                    accounted += 1;
                }
                if let Expression::Identifier(identifier) = right.get_inner_expression() {
                    whole_name = Some(identifier.name.as_str());
                }
                match right.get_inner_expression() {
                    Expression::ObjectExpression(object) => {
                        whole.push((None, position));
                        push_object_keys(object, position, &forward_of, &mut named);
                    }
                    // `Object.assign(target, { NAME: value, ... })` (#18084)
                    // returns `target` with each literal key written onto it
                    // in order, so the keys are named writes of the whole
                    // value. Whatever `target` holds is no forward. A
                    // non-literal later argument may hold any key.
                    Expression::CallExpression(call)
                        if object_is_builtin && is_object_assign(call) =>
                    {
                        whole.push((None, position));
                        for argument in call.arguments.iter().skip(1) {
                            match argument {
                                oxc_ast::ast::Argument::ObjectExpression(object) => {
                                    push_object_keys(object, position, &forward_of, &mut named);
                                }
                                _ => named.push((String::new(), None, false, position)),
                            }
                        }
                        if call.arguments.is_empty()
                            || matches!(call.arguments[0], oxc_ast::ast::Argument::SpreadElement(_))
                        {
                            named.push((String::new(), None, false, position));
                        }
                    }
                    other => whole.push((forward_of(other, position), position)),
                }
            }
            Some(ExportTarget::Named { name, bare }) => {
                accounted += 1;
                // `exports.default` is an ordinary property, not the module's
                // whole value: unreadable, so no edge from this file is safe.
                if name == "default" {
                    named.push((String::new(), None, bare, position));
                } else {
                    named.push((name, forward_of(right, position), bare, position));
                }
            }
            None => {}
        }
    }
    if uses.export_roots != accounted {
        return out;
    }
    // One whole assignment at most; after it, bare `exports.NAME` writes
    // reach an orphaned object and never the module's exports.
    if whole.len() > 1 {
        return out;
    }
    if let (Some(name), true, true) = (whole_name, named.is_empty(), object_is_builtin)
        && uses.binds_once(name)
        && !writes.contains(name)
        && let Some(source) = member_copy_source(body, name)
        && uses.binds_once(source)
        && let Some(((source, None), _)) = locals.get(source)
        && let Some(target) = resolve(source)
    {
        out.member_copies.push((module.clone(), target));
    }
    let whole_at = whole.last().map(|(_, at)| *at);
    let whole = whole.pop().map(|(forward, _)| forward);
    // A write before the whole assignment is overwritten by it; one after it
    // overlays it. Bare `exports.NAME` never reaches the module's exports
    // once `module.exports` is reassigned.
    named.retain(|(name, _, bare, position)| {
        name.is_empty()
            || whole_at
                .is_none_or(|at| (!*bare || exports_rebound_at == Some(at)) && *position >= at)
    });
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for (name, _, _, _) in &named {
        {
            *counts.entry(name.as_str()).or_default() += 1;
        }
    }
    if let Some(Some((source, member))) = &whole
        && member.is_none()
        && let Some(target) = resolve(source)
    {
        // `module.exports = require('./x')` forwards every export, so a
        // later `module.exports.NAME = ...` overlay could shadow one name;
        // it is recorded as a named edge below and wins over the forward.
        out.forwards.push((module.clone(), target));
    } else if let Some(Some((source, Some(member)))) = &whole
        && let Some(target) = resolve(source)
    {
        out.entries.push((
            (module.clone(), "default".to_string()),
            (member.clone(), target),
        ));
    }
    // The same name written twice: the last value wins at runtime, so neither
    // the named edge nor a whole-module forward under it is safe.
    if counts.values().any(|count| *count > 1) {
        out.forwards.clear();
    }
    out.own_names = counts
        .iter()
        .filter(|(name, count)| !name.is_empty() && **count == 1)
        .map(|(name, _)| (*name).to_string())
        .collect();
    out.own_names.sort();
    if counts
        .iter()
        .all(|(name, count)| !name.is_empty() && *name != "__proto__" && *count == 1)
        && let Some(aliases) = plain_class_aliases(body)
    {
        out.names_complete = true;
        out.class_aliases = aliases;
    }
    let mut seen: HashSet<&str> = HashSet::new();
    for (name, value, _, _) in &named {
        if name.is_empty() || counts.get(name.as_str()) != Some(&1) {
            continue;
        }
        if !seen.insert(name.as_str()) {
            continue;
        }
        let Some((source, member)) = value else {
            continue;
        };
        let Some(target) = resolve(source) else {
            continue;
        };
        out.entries.push((
            (module.clone(), name.clone()),
            (
                member.clone().unwrap_or_else(|| "default".to_string()),
                target,
            ),
        ));
    }
    // An unreadable key (computed, spread) may be any name: no edge is safe.
    // An overlay that is not a literal `require()` forward replaces a name
    // the whole-module forward would otherwise supply.
    if named
        .iter()
        .any(|(name, value, _, _)| name.is_empty() || value.is_none())
    {
        out.forwards.clear();
        if named.iter().any(|(name, _, _, _)| name.is_empty()) {
            out.entries.clear();
            out.own_names.clear();
        }
    }
    out
}

/// A Proxy can ignore a later property write or replace a value on read.
/// Object.assign writes through its target's traps too.
fn proxy_export_target(value: &Expression<'_>) -> bool {
    let target = match value.get_inner_expression() {
        Expression::CallExpression(call)
            if matches!(call.callee.get_inner_expression(), Expression::StaticMemberExpression(member)
                if member.property.name == "assign"
                    && matches!(member.object.get_inner_expression(), Expression::Identifier(id) if id.name == "Object")) =>
        {
            call.arguments.first().and_then(|arg| arg.as_expression())
        }
        value => Some(value),
    };
    target.is_some_and(|target| matches!(target.get_inner_expression(), Expression::NewExpression(new)
        if matches!(new.callee.get_inner_expression(), Expression::Identifier(id) if id.name == "Proxy")))
}

/// Only inert class declarations followed by one plain export write establish
/// every class binding. Function declarations around them are inert too: a
/// declaration only binds its name, and nothing at module scope calls it. A
/// computed key, decorator or initializer can run code.
fn plain_class_aliases(body: &[Statement<'_>]) -> Option<Vec<(String, String)>> {
    let mut functions = Vec::new();
    let mut rest = Vec::new();
    for statement in body {
        match statement {
            Statement::FunctionDeclaration(function) if function.declare => return None,
            Statement::FunctionDeclaration(function) => {
                functions.push(function.id.as_ref()?.name.as_str());
            }
            statement => rest.push(statement),
        }
    }
    let (Statement::ExpressionStatement(write), declarations) = rest.split_last()? else {
        return None;
    };
    let mut classes = HashMap::new();
    for declaration in declarations {
        let Statement::ClassDeclaration(class) = declaration else {
            return None;
        };
        if class.declare
            || class.super_class.is_some()
            || !class.decorators.is_empty()
            || !class.body.body.iter().all(|element| {
                matches!(element, oxc_ast::ast::ClassElement::MethodDefinition(method)
                    if !method.computed && method.decorators.is_empty()
                        && method.value.params.items.iter().all(|param| param.decorators.is_empty())
                        && method.value.params.rest.as_ref().is_none_or(|rest| rest.decorators.is_empty()))
            })
        {
            return None;
        }
        classes.insert(class.id.as_ref()?.name.as_str(), class);
    }
    // A declared function named like the CommonJS wrapper bindings or a
    // class rebinds what the export write reads, so the body is not closed.
    if functions
        .iter()
        .any(|name| matches!(*name, "exports" | "module" | "require") || classes.contains_key(name))
    {
        return None;
    }
    let Expression::AssignmentExpression(assign) = write.expression.get_inner_expression() else {
        return None;
    };
    if classes.is_empty()
        || assign.operator != AssignmentOperator::Assign
        || !matches!(assign.left, AssignmentTarget::StaticMemberExpression(_))
    {
        return None;
    }
    let mut aliases = Vec::new();
    let mut record = |key: &str, value: &Expression<'_>| {
        let Expression::Identifier(local) = value.get_inner_expression() else {
            return None;
        };
        let target = classes.get(local.name.as_str())?;
        if key != local.name.as_str() && classes.contains_key(key) && plain_class_receiver(target) {
            aliases.push((key.to_owned(), local.name.to_string()));
        }
        Some(())
    };
    match (
        export_target(&assign.left)?,
        assign.right.get_inner_expression(),
    ) {
        (ExportTarget::Named { name, .. }, value) => record(&name, value)?,
        (ExportTarget::Whole, Expression::ObjectExpression(object)) => {
            for property in &object.properties {
                let ObjectPropertyKind::ObjectProperty(prop) = property else {
                    return None;
                };
                if prop.computed || prop.method || prop.kind != PropertyKind::Init {
                    return None;
                }
                record(&prop.key.static_name()?, &prop.value)?;
            }
        }
        _ => return None,
    }
    Some(aliases)
}

/// A constructor can return another class, rewrite the instance's prototype,
/// or pass the receiver to code that does either. Follow the class value for
/// default construction and constructors that only initialize plain fields.
fn plain_class_receiver(class: &oxc_ast::ast::Class<'_>) -> bool {
    use oxc_ast::ast::{ClassElement, MethodDefinitionKind};

    let Some(constructor) = class.body.body.iter().find_map(|element| match element {
        ClassElement::MethodDefinition(method)
            if method.kind == MethodDefinitionKind::Constructor =>
        {
            Some(&method.value)
        }
        _ => None,
    }) else {
        return true;
    };
    let params = &constructor.params;
    if params.rest.is_some()
        || params.items.iter().any(|param| {
            param.initializer.is_some()
                || !matches!(param.pattern, BindingPattern::BindingIdentifier(_))
        })
    {
        return false;
    }
    let Some(body) = &constructor.body else {
        return false;
    };
    for statement in &body.statements {
        let Statement::ExpressionStatement(write) = statement else {
            return false;
        };
        let Expression::AssignmentExpression(assign) = write.expression.get_inner_expression()
        else {
            return false;
        };
        let AssignmentTarget::StaticMemberExpression(member) = &assign.left else {
            return false;
        };
        let key = member.property.name.as_str();
        if assign.operator != AssignmentOperator::Assign
            || !matches!(
                member.object.get_inner_expression(),
                Expression::ThisExpression(_)
            )
            || key == "__proto__"
            || class.body.body.iter().any(|element| {
                matches!(element, ClassElement::MethodDefinition(method)
                    if !method.r#static && method.key.static_name().as_deref() == Some(key))
            })
        {
            return false;
        }
        match assign.right.get_inner_expression() {
            Expression::Identifier(rhs) if params.items.iter().any(|param| {
                matches!(&param.pattern, BindingPattern::BindingIdentifier(id) if id.name == rhs.name)
            }) => {}
            Expression::StringLiteral(_) | Expression::NumericLiteral(_) |
            Expression::BooleanLiteral(_) | Expression::NullLiteral(_) => {}
            _ => return false,
        }
    }
    true
}

/// Whether a top-level statement reads `this` outside any function or class
/// body. At module scope CommonJS binds `this` to `module.exports`, so
/// `this.parse = ...` rewrites an export without naming `module`/`exports`.
fn top_level_this(body: &[Statement<'_>]) -> bool {
    #[derive(Default)]
    struct TopLevelThis(bool);
    impl<'a> oxc_ast_visit::Visit<'a> for TopLevelThis {
        fn visit_this_expression(&mut self, _: &oxc_ast::ast::ThisExpression) {
            self.0 = true;
        }
        // A function or class body binds its own `this`; an arrow inherits it.
        fn visit_function_body(&mut self, _: &oxc_ast::ast::FunctionBody<'a>) {}
        fn visit_class_body(&mut self, _: &oxc_ast::ast::ClassBody<'a>) {}
        fn visit_arrow_function_expression(
            &mut self,
            arrow: &oxc_ast::ast::ArrowFunctionExpression<'a>,
        ) {
            for statement in &arrow.body.statements {
                self.visit_statement(statement);
            }
        }
    }
    use oxc_ast_visit::Visit;
    let mut visitor = TopLevelThis::default();
    for statement in body {
        visitor.visit_statement(statement);
    }
    visitor.0
}

enum ExportTarget {
    /// `module.exports`
    Whole,
    /// `exports.NAME` (`bare`) or `module.exports.NAME`
    Named { name: String, bare: bool },
}

fn export_target(target: &AssignmentTarget<'_>) -> Option<ExportTarget> {
    let is_module_exports = |expression: &Expression<'_>| {
        matches!(
            expression.get_inner_expression(),
            Expression::StaticMemberExpression(member)
                if member.property.name == "exports"
                    && matches!(&member.object, Expression::Identifier(object) if object.name == "module")
        )
    };
    let (object, name) = match target {
        AssignmentTarget::StaticMemberExpression(member) => {
            if is_module_exports_member(member) {
                return Some(ExportTarget::Whole);
            }
            (&member.object, member.property.name.to_string())
        }
        AssignmentTarget::ComputedMemberExpression(member) => {
            let Expression::StringLiteral(key) = &member.expression else {
                return None;
            };
            (&member.object, key.value.to_string())
        }
        _ => return None,
    };
    let bare = matches!(object.get_inner_expression(), Expression::Identifier(identifier) if identifier.name == "exports");
    (bare || is_module_exports(object)).then_some(ExportTarget::Named { name, bare })
}

/// The value of `exports = module.exports = value;` (#18084): one statement
/// that replaces the module's exports and points the bare `exports` at the
/// same new value. Only that exact order is read; any other write to
/// `exports` stays unaccounted and refuses the file.
fn rebinding_whole_write<'b, 'a>(
    assign: &'b oxc_ast::ast::AssignmentExpression<'a>,
) -> Option<&'b Expression<'a>> {
    let AssignmentTarget::AssignmentTargetIdentifier(target) = &assign.left else {
        return None;
    };
    if target.name != "exports" {
        return None;
    }
    let Expression::AssignmentExpression(inner) = assign.right.get_inner_expression() else {
        return None;
    };
    (inner.operator == AssignmentOperator::Assign
        && matches!(export_target(&inner.left), Some(ExportTarget::Whole)))
    .then_some(&inner.right)
}

/// `Object.assign(...)` with a static member callee.
fn is_object_assign(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    matches!(
        call.callee.get_inner_expression(),
        Expression::StaticMemberExpression(member)
            if member.property.name == "assign"
                && matches!(&member.object, Expression::Identifier(object) if object.name == "Object")
    ) && !call.optional
}

/// The local whose members the top level copies onto the function `name` with
/// its one `Object.assign(name, local)`. Both names may otherwise only be
/// called or read from, and `name` exported, so nothing replaces a copied
/// member.
fn member_copy_source<'s>(body: &'s [Statement<'_>], name: &str) -> Option<&'s str> {
    use oxc_ast::ast::Argument;
    let mut copies = body.iter().filter_map(|statement| {
        let Statement::ExpressionStatement(statement) = statement else {
            return None;
        };
        let Expression::CallExpression(call) = statement.expression.get_inner_expression() else {
            return None;
        };
        match (is_object_assign(call), call.arguments.as_slice()) {
            (true, [Argument::Identifier(target), Argument::Identifier(source)])
                if target.name == name =>
            {
                Some(source.name.as_str())
            }
            _ => None,
        }
    });
    let source = copies.next()?;
    let declared = body.iter().any(|statement| {
        matches!(
            statement,
            Statement::FunctionDeclaration(function)
                if function.id.as_ref().is_some_and(|id| id.name == name)
        ) || matches!(
            statement,
            Statement::VariableDeclaration(vars)
                if vars.declarations.iter().any(|var| {
                    var.id.get_identifier_name().is_some_and(|id| id == name)
                        && matches!(
                            var.init.as_ref().map(Expression::get_inner_expression),
                            Some(
                                Expression::ArrowFunctionExpression(_)
                                    | Expression::FunctionExpression(_)
                            )
                        )
                })
        )
    });
    // The copy names each once, the export names the function once.
    (copies.next().is_none()
        && declared
        && source != name
        && super::attached_functions::other_uses(body, [name, source]) == Some([2, 1]))
    .then_some(source)
}

/// Each key of an object literal written onto the module's exports, with the
/// value it forwards. A spread, computed or `default` key may be any name,
/// so it is recorded as an unreadable (empty) name.
fn push_object_keys(
    object: &oxc_ast::ast::ObjectExpression<'_>,
    position: usize,
    forward_of: &dyn Fn(&Expression<'_>, usize) -> Option<Forward>,
    named: &mut Vec<(String, Option<Forward>, bool, usize)>,
) {
    if object
        .properties
        .iter()
        .any(|property| matches!(property, ObjectPropertyKind::SpreadProperty(_)))
    {
        // A spread can overwrite or add any key.
        named.push((String::new(), None, false, position));
        return;
    }
    for property in &object.properties {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            continue;
        };
        let key = match &property.key {
            PropertyKey::StaticIdentifier(identifier) if !property.computed => {
                identifier.name.to_string()
            }
            PropertyKey::StringLiteral(literal) => literal.value.to_string(),
            _ => {
                named.push((String::new(), None, false, position));
                continue;
            }
        };
        // A `default` key is an ordinary property, not the module's whole
        // value.
        if key == "default" {
            named.push((String::new(), None, false, position));
            continue;
        }
        let value = (property.kind == PropertyKind::Init && !property.method)
            .then(|| forward_of(&property.value, position))
            .flatten();
        named.push((key, value, false, position));
    }
}

fn is_module_exports_member(member: &oxc_ast::ast::StaticMemberExpression<'_>) -> bool {
    member.property.name == "exports"
        && matches!(&member.object, Expression::Identifier(object) if object.name == "module")
}

/// Top-level `const|var|let x = require('./y')`, `= require('./y').m` and
/// `{ m: x } = require('./y')` bindings: local -> (forwarded value, the
/// statement index that binds it). A `var` or `let` the file writes again,
/// or a name bound more than once anywhere in the file (a nested `var` or
/// parameter included), is not a stable forward and is dropped.
fn require_locals(
    body: &[Statement<'_>],
    writes: &HashSet<String>,
    bindings: &HashMap<String, usize>,
) -> HashMap<String, (Forward, usize)> {
    let mut locals: HashMap<String, (Forward, usize)> = HashMap::new();
    for (position, statement) in body.iter().enumerate() {
        // `import x = require('./y')` is `const x = require('./y')` (#16365).
        if let Some((name, source)) = super::export_equals::import_equals_require(statement) {
            locals.insert(name.to_string(), ((source, None), position));
            continue;
        }
        let Statement::VariableDeclaration(declaration) = statement else {
            continue;
        };
        for declarator in &declaration.declarations {
            let Some(init) = &declarator.init else {
                continue;
            };
            let init = init.get_inner_expression();
            let constant = declaration.kind == VariableDeclarationKind::Const;
            let mut bind = |name: &str, forward: Forward| {
                if constant || !writes.contains(name) {
                    locals.insert(name.to_string(), (forward, position));
                }
            };
            match &declarator.id {
                BindingPattern::BindingIdentifier(identifier) => {
                    if let Some(source) = require_string_literal_source(init) {
                        bind(identifier.name.as_str(), (source, None));
                    } else if let Some((source, member)) =
                        require_member_source(init, &HashMap::new())
                    {
                        bind(identifier.name.as_str(), (source, Some(member)));
                    }
                }
                BindingPattern::ObjectPattern(pattern) => {
                    let Some(source) = require_string_literal_source(init) else {
                        continue;
                    };
                    for property in &pattern.properties {
                        let (Some(key), BindingPattern::BindingIdentifier(identifier)) =
                            (object_binding_key_name(property), &property.value)
                        else {
                            continue;
                        };
                        bind(
                            identifier.name.as_str(),
                            (source.clone(), Some(key.to_string())),
                        );
                    }
                }
                _ => {}
            }
        }
    }
    locals.retain(|name, _| bindings.get(name) == Some(&1));
    locals
}
