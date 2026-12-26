//! A guard inside an arrow method of the object the owner returns (#21649).
//!
//! `return { match: (value) => { if (value.size === 0) { .. } } }` runs the
//! guarded line only when a `.match(..)` call passes an empty set. The
//! guard's inputs are the arrow's own parameters, so the owner-argument
//! reader of `guard_entry_guard` cannot bind them. This module finds the
//! guard and every call of that method on a value the test builds from the
//! owner, and lets the shared condition evaluator judge each call.
//!
//! It only withdraws credit, and only when every piece is accounted for. The
//! owner body is a single `return` of an object literal without `this`, the
//! guard is the arrow's first statement, the owner module names the owner
//! once, and each test file naming the owner imports only the owner and the
//! test runner, exports nothing, and uses the returned object only to call the
//! literal's own function properties. No other scanned module may name the
//! owner or write a specifier of its module (a helper, a barrel, another
//! importer), or, for a default-exported owner, take a default from a
//! non-relative specifier (a package name, `#imports`, a bundler alias). A
//! pattern load (`import.meta.glob`, `require.context`) anywhere scanned, or
//! a workspace that may hold component files, refuses too. Anything
//! else (the object or a method passed on, an inherited method such as
//! `valueOf`, `setOf.call(..)`, a method call on a method's result, an alias,
//! a computed argument, a mock, a helper import, an owner module that loads
//! itself, a test file or owner module that binds or changes a built-in the
//! argument reader trusts) keeps the existing verdict. So does a workspace
//! over the configured read limits.
//!
//! Known limits, where a caller may exist and credit is still withdrawn: the
//! scan does not follow a computed specifier that no directory listing
//! accompanies; it does not read generated files, pruned directories
//! (`node_modules`, `dist`) other than declared `handwritten_files`, or
//! non-TS/JS files that hold script (HTML, MDX); and a named-export owner
//! reached only through a bare specifier that never spells its name (a
//! namespace import of the package read reflectively) is not seen.

use std::path::{Path, PathBuf};

use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, BinaryExpression, BindingIdentifier, CallExpression,
    Declaration, ExportAllDeclaration, ExportDefaultDeclarationKind, ExportNamedDeclaration,
    Expression, FunctionBody, IdentifierReference, ImportDeclaration, ImportDeclarationSpecifier,
    ImportExpression, NewExpression, ObjectPropertyKind, Program, PropertyKey, PropertyKind,
    Statement, StaticMemberExpression, TSExternalModuleReference, TSTypeName,
    VariableDeclarationKind, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::GetSpan;

use super::guard_entry_guard::{CallInputs, GuardCondition, INHERITED_KEYS, call_excludes_arm};
use super::parse::parse_on_worker;
use super::{source_type_for, ts_mask_literals_and_comments};

/// The method guard the changed line sits under.
#[derive(Clone, Debug)]
pub(crate) struct MethodGuard {
    /// The property the arrow is stored under.
    pub(crate) method: String,
    /// The arrow's plain parameter names.
    params: Vec<String>,
    condition: String,
    /// `false` when the changed line is in the `else` arm.
    want: bool,
    /// The literal's own function properties: the calls the object answers.
    members: Vec<String>,
    /// The arrow body as a plain function, for the shared evaluator.
    evaluator_source: String,
    /// The empty entry prefix of that function: the guard is its first
    /// statement, so the parameters still hold the call's arguments.
    entry_at: usize,
}

impl MethodGuard {
    pub(crate) fn display(&self) -> String {
        if self.want {
            self.condition.clone()
        } else {
            format!("!({})", self.condition)
        }
    }

    /// Whether a call with these written arguments provably misses the arm.
    pub(crate) fn excluded_by(&self, arguments: &[String], test_file: &Path) -> bool {
        let defaults = vec![false; self.params.len()];
        // The caller read the calls with `method_calls_on_owner_values`,
        // which refuses a test file that binds or changes `Set`, so
        // `new Set(..)` is the global and its size may be counted.
        let condition = GuardCondition::entry(self.condition.clone(), self.want, self.entry_at)
            .counting_new_sets();
        let inputs = CallInputs {
            owner_source: &self.evaluator_source,
            params: &self.params,
            defaults: &defaults,
            options: &[],
            arguments,
            test_file,
        };
        call_excludes_arm(&inputs, &[condition])
    }
}

/// The guard around `changed_line` (an offset in lines into `owner_source`)
/// when it is the first statement of an arrow method of the returned object.
pub(crate) fn returned_method_guard(
    file: &Path,
    owner_source: &str,
    line_index: usize,
    line_text: &str,
) -> Option<MethodGuard> {
    let wanted = line_text.trim();
    let line = owner_source.split_inclusive('\n').nth(line_index)?;
    if wanted.is_empty() || line.trim() != wanted {
        return None;
    }
    let line_at: usize = owner_source
        .split_inclusive('\n')
        .take(line_index)
        .map(str::len)
        .sum();
    let start = line_at + line.len() - line.trim_start().len();
    let span = (start, start + wanted.len());
    let masked = ts_mask_literals_and_comments(owner_source);
    // With `this`, a dynamic reader or a module load a sibling property could
    // call the method on the object.
    if ["this", "super", "arguments", "eval", "import", "require"]
        .iter()
        .any(|word| !super::mock_payload_guard::identifier_offsets(&masked, word).is_empty())
    {
        return None;
    }
    parse_on_worker(file, owner_source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let [statement] = parsed.program.body.as_slice() else {
            return None;
        };
        let body = owner_body(statement)?;
        let object = returned_object(body)?;
        let mut names: Vec<&str> = Vec::new();
        let mut members = Vec::new();
        let mut found = None;
        for property in object {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                return None;
            };
            if property.kind != PropertyKind::Init || property.computed {
                return None;
            }
            let name = match &property.key {
                PropertyKey::StaticIdentifier(id) => id.name.as_str(),
                PropertyKey::StringLiteral(text) => text.value.as_str(),
                _ => return None,
            };
            if name == "__proto__" || names.contains(&name) {
                return None;
            }
            names.push(name);
            if matches!(
                property.value,
                Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
            ) {
                members.push(name.to_string());
            }
            if let Expression::ArrowFunctionExpression(arrow) = &property.value
                && (arrow.span.start as usize) < span.0
                && span.1 < arrow.span.end as usize
            {
                found = Some((name, arrow));
            }
        }
        let (method, arrow) = found?;
        // A runtime protocol name is called without being written.
        if method == "then" || method == "toJSON" || INHERITED_KEYS.contains(&method) {
            return None;
        }
        method_guard(source, method, arrow, span, members)
    })
    .ok()
    .flatten()
}

/// The body of the one function the owner source declares.
fn owner_body<'a, 'b>(statement: &'b Statement<'a>) -> Option<OwnerBody<'a, 'b>> {
    let declaration = match statement {
        Statement::FunctionDeclaration(function) => {
            return OwnerBody::function(function.r#async, function.generator, &function.body);
        }
        Statement::ExportDefaultDeclaration(export) => {
            let ExportDefaultDeclarationKind::FunctionDeclaration(function) = &export.declaration
            else {
                return None;
            };
            return OwnerBody::function(function.r#async, function.generator, &function.body);
        }
        Statement::ExportNamedDeclaration(export) => export.declaration.as_ref()?,
        Statement::VariableDeclaration(variable) => {
            let [declarator] = variable.declarations.as_slice() else {
                return None;
            };
            return OwnerBody::initializer(declarator.init.as_ref()?);
        }
        Statement::ExpressionStatement(statement) => {
            return OwnerBody::initializer(&statement.expression);
        }
        _ => return None,
    };
    match declaration {
        Declaration::FunctionDeclaration(function) => {
            OwnerBody::function(function.r#async, function.generator, &function.body)
        }
        Declaration::VariableDeclaration(variable) => {
            let [declarator] = variable.declarations.as_slice() else {
                return None;
            };
            OwnerBody::initializer(declarator.init.as_ref()?)
        }
        _ => None,
    }
}

struct OwnerBody<'a, 'b> {
    body: &'b FunctionBody<'a>,
    /// An arrow written `=> ({ .. })`.
    expression: bool,
}

impl<'a, 'b> OwnerBody<'a, 'b> {
    fn function(
        is_async: bool,
        generator: bool,
        body: &'b Option<oxc_allocator::Box<'a, FunctionBody<'a>>>,
    ) -> Option<Self> {
        (!is_async && !generator).then_some(Self {
            body: body.as_ref()?,
            expression: false,
        })
    }

    fn initializer(init: &'b Expression<'a>) -> Option<Self> {
        let Expression::ArrowFunctionExpression(arrow) = init else {
            return None;
        };
        (!arrow.r#async).then_some(Self {
            body: &arrow.body,
            expression: arrow.expression,
        })
    }
}

/// The object literal that is all the owner does.
fn returned_object<'a, 'b>(
    owner: OwnerBody<'a, 'b>,
) -> Option<&'b oxc_allocator::Vec<'a, ObjectPropertyKind<'a>>> {
    let [statement] = owner.body.statements.as_slice() else {
        return None;
    };
    let value = match statement {
        Statement::ReturnStatement(statement) => statement.argument.as_ref()?,
        Statement::ExpressionStatement(statement) if owner.expression => &statement.expression,
        _ => return None,
    };
    match value.without_parentheses() {
        Expression::ObjectExpression(object) => Some(&object.properties),
        _ => None,
    }
}

fn method_guard(
    source: &str,
    method: &str,
    arrow: &ArrowFunctionExpression<'_>,
    line: (usize, usize),
    members: Vec<String>,
) -> Option<MethodGuard> {
    if arrow.expression || arrow.params.rest.is_some() {
        return None;
    }
    let mut params = Vec::new();
    for parameter in &arrow.params.items {
        if parameter.initializer.is_some() {
            return None;
        }
        params.push(parameter.pattern.get_binding_identifier()?.name.to_string());
    }
    let Some(Statement::IfStatement(guard)) = arrow.body.statements.first() else {
        return None;
    };
    let holds = |arm: &Statement<'_>| {
        let arm = arm.span();
        (arm.start as usize) <= line.0 && line.1 <= (arm.end as usize)
    };
    let want = if holds(&guard.consequent) {
        true
    } else if guard.alternate.as_ref().is_some_and(holds) {
        false
    } else {
        return None;
    };
    // A call, write or construction in the condition could change the
    // argument before it is read.
    let mut effects = Effects::default();
    effects.visit_expression(&guard.test);
    if effects.found {
        return None;
    }
    let test = guard.test.span();
    let condition = source
        .get(test.start as usize..test.end as usize)?
        .to_string();
    let body = source.get(arrow.body.span.start as usize + 1..arrow.body.span.end as usize)?;
    let header = format!("function __method({}) {{", params.join(", "));
    Some(MethodGuard {
        method: method.to_string(),
        params,
        condition,
        want,
        members,
        entry_at: header.len(),
        evaluator_source: format!("{header}{body}"),
    })
}

#[derive(Default)]
struct Effects {
    found: bool,
}

impl<'a> Visit<'a> for Effects {
    fn visit_expression(&mut self, expression: &Expression<'a>) {
        match expression {
            Expression::CallExpression(call) => {
                let array_check = matches!(&call.callee, Expression::StaticMemberExpression(member)
                    if member.property.name == "isArray"
                        && matches!(&member.object, Expression::Identifier(id) if id.name == "Array"));
                self.found |= !array_check;
            }
            Expression::AssignmentExpression(_)
            | Expression::UpdateExpression(_)
            | Expression::AwaitExpression(_)
            | Expression::YieldExpression(_)
            | Expression::NewExpression(_)
            | Expression::TaggedTemplateExpression(_) => self.found = true,
            Expression::UnaryExpression(unary) => {
                self.found |= unary.operator.as_str() == "delete";
            }
            _ => {}
        }
        walk::walk_expression(self, expression);
    }
}

/// Every call of the guarded method in one test file, on a value built from the owner
/// (imported as `owner_names`), as its written arguments. `None` when the
/// file holds any use of the owner or of a value it returned that is not a
/// call of one of the literal's own function properties, or anything that
/// could reach the method another way.
pub(crate) fn method_calls_on_owner_values(
    file: &Path,
    source: &str,
    owner_names: &[String],
    guard: &MethodGuard,
) -> Option<Vec<Vec<String>>> {
    let owner_names = owner_names.to_vec();
    let method = guard.method.clone();
    let members = guard.members.clone();
    let file: PathBuf = file.to_path_buf();
    parse_on_worker(&file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        // An export hands a value built from the owner to another file.
        if parsed.program.body.iter().any(|statement| {
            matches!(
                statement,
                Statement::ExportNamedDeclaration(_)
                    | Statement::ExportDefaultDeclaration(_)
                    | Statement::ExportAllDeclaration(_)
                    | Statement::TSExportAssignment(_)
            )
        }) || !BuiltIns::kept_by(&parsed.program)
        {
            return None;
        }
        let mut uses = Uses {
            source,
            owner_names: &owner_names,
            ..Uses::default()
        };
        uses.visit_program(&parsed.program);
        uses.calls_of(&method, &members)
    })
    .ok()
    .flatten()
}

/// Whether a module may bind the default export of a module named by a
/// non-relative specifier: a default or namespace import, a `default`
/// re-export, `require(..)` or `import(..)`. `node:` built-ins are not such
/// a specifier. A file that does not parse counts.
pub(crate) fn may_take_a_bare_default(file: &Path, source: &str) -> bool {
    parse_on_worker(file, source, |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return true;
        }
        let mut defaults = BareDefaults::default();
        defaults.visit_program(&parsed.program);
        defaults.found
    })
    .unwrap_or(true)
}

fn is_bare_specifier(specifier: &str) -> bool {
    !specifier.starts_with('.') && !specifier.starts_with('/') && !specifier.starts_with("node:")
}

#[derive(Default)]
struct BareDefaults {
    found: bool,
}

impl<'a> Visit<'a> for BareDefaults {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        self.found |= !import.import_kind.is_type()
            && is_bare_specifier(&import.source.value)
            && import.specifiers.iter().flatten().any(|specifier| {
                !matches!(specifier, ImportDeclarationSpecifier::ImportSpecifier(named)
                    if named.imported.name() != "default")
            });
    }

    fn visit_export_named_declaration(&mut self, export: &ExportNamedDeclaration<'a>) {
        self.found |= export
            .source
            .as_ref()
            .is_some_and(|source| is_bare_specifier(&source.value))
            && export
                .specifiers
                .iter()
                .any(|specifier| specifier.local.name() == "default");
        walk::walk_export_named_declaration(self, export);
    }

    fn visit_export_all_declaration(&mut self, export: &ExportAllDeclaration<'a>) {
        self.found |= export.exported.is_some() && is_bare_specifier(&export.source.value);
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        self.found |= matches!(&import.source, Expression::StringLiteral(text)
            if is_bare_specifier(&text.value));
        walk::walk_import_expression(self, import);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.found |= matches!(&call.callee, Expression::Identifier(id) if id.name == "require")
            && matches!(call.arguments.first(), Some(Argument::StringLiteral(text))
                if is_bare_specifier(&text.value));
        walk::walk_call_expression(self, call);
    }

    fn visit_ts_external_module_reference(&mut self, module: &TSExternalModuleReference<'a>) {
        self.found |= is_bare_specifier(&module.expression.value);
    }
}

/// Names whose presence lets a test reach or replace code unseen.
const OPAQUE_NAMES: [&str; 7] = [
    "require",
    "jest",
    "vi",
    "eval",
    "Function",
    "globalThis",
    "Reflect",
];

/// Globals the argument reader takes at their word.
const UNSHADOWED_NAMES: [&str; 5] = ["Set", "Array", "undefined", "NaN", "Infinity"];

/// Whether the module leaves the globals the argument reader trusts as they
/// are: it declares none of their names, and uses `Set` and `Array` only in
/// types, in `new Set(..)`, in `x instanceof Set` and to call a static method
/// (`Array.isArray(x)`). A file that does not parse does not.
pub(crate) fn keeps_built_ins(file: &Path, source: &str) -> bool {
    parse_on_worker(file, source, |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        !parsed.panicked && parsed.errors.is_empty() && BuiltIns::kept_by(&parsed.program)
    })
    .unwrap_or(false)
}

#[derive(Default)]
struct BuiltIns {
    changed: bool,
    /// Where each harmless use of `Set` or `Array` starts.
    harmless: Vec<u32>,
    /// Where every use of `Set` or `Array` starts.
    uses: Vec<u32>,
}

impl BuiltIns {
    fn kept_by(program: &Program<'_>) -> bool {
        let mut found = Self::default();
        found.visit_program(program);
        // `Set.prototype.add = ..`, `delete Array.isArray`,
        // `Object.assign(Set.prototype, ..)` and `const S = Set` all leave a
        // use that is not harmless.
        !found.changed && found.uses.iter().all(|at| found.harmless.contains(at))
    }

    fn harmless_name(&mut self, expression: &Expression<'_>) {
        if let Expression::Identifier(id) = expression {
            self.harmless.push(id.span.start);
        }
    }
}

impl<'a> Visit<'a> for BuiltIns {
    fn visit_binding_identifier(&mut self, identifier: &BindingIdentifier<'a>) {
        self.changed |= UNSHADOWED_NAMES.contains(&identifier.name.as_str());
    }

    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        match identifier.name.as_str() {
            "Set" | "Array" => self.uses.push(identifier.span.start),
            // The global object holds the built-ins as properties.
            "globalThis" | "global" | "window" | "self" => self.changed = true,
            _ => {}
        }
    }

    fn visit_ts_type_name(&mut self, name: &TSTypeName<'a>) {
        if let TSTypeName::IdentifierReference(id) = name {
            self.harmless.push(id.span.start);
        }
        walk::walk_ts_type_name(self, name);
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        self.harmless_name(&new.callee);
        walk::walk_new_expression(self, new);
    }

    fn visit_binary_expression(&mut self, binary: &BinaryExpression<'a>) {
        if binary.operator.as_str() == "instanceof" {
            self.harmless_name(&binary.right);
        }
        walk::walk_binary_expression(self, binary);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(member) = &call.callee {
            self.harmless_name(&member.object);
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        // Ways to a built-in or its prototype that do not spell its name.
        self.changed |= matches!(
            member.property.name.as_str(),
            "constructor" | "__proto__" | "getPrototypeOf" | "setPrototypeOf"
        );
        walk::walk_static_member_expression(self, member);
    }
}

#[derive(Default)]
struct Uses<'s> {
    source: &'s str,
    owner_names: &'s [String],
    /// Every declared name in the file.
    bindings: Vec<String>,
    /// Every read of a name: the name and where it starts.
    references: Vec<(String, u32)>,
    /// Reads explained by a factory call or a method call.
    accounted: Vec<u32>,
    /// `const name = owner(..)`.
    instances: Vec<String>,
    /// `(instance name, or None for owner(..).m(..), method, arguments)`.
    calls: Vec<(Option<String>, String, Vec<String>)>,
    /// The base (as above) of each member call made on something a call or
    /// member of that base produced.
    chained: Vec<Option<String>>,
    opaque: bool,
}

impl Uses<'_> {
    /// Where `call`'s callee starts when it is `owner(..)`.
    fn factory(&self, call: &CallExpression<'_>) -> Option<u32> {
        match &call.callee {
            Expression::Identifier(callee)
                if !call.optional
                    && self
                        .owner_names
                        .iter()
                        .any(|name| name == callee.name.as_str()) =>
            {
                Some(callee.span.start)
            }
            _ => None,
        }
    }

    /// The receiver a member call's result chain starts from: `Some(None)`
    /// for `owner(..)`, `Some(Some(name))` for a plain name.
    fn chain_base(&self, object: &Expression<'_>) -> Option<Option<String>> {
        match object.without_parentheses() {
            Expression::Identifier(id) => Some(Some(id.name.to_string())),
            Expression::StaticMemberExpression(member) => self.chain_base(&member.object),
            Expression::ComputedMemberExpression(member) => self.chain_base(&member.object),
            Expression::CallExpression(call) if self.factory(call).is_some() => Some(None),
            Expression::CallExpression(call) => match &call.callee {
                Expression::StaticMemberExpression(member) => self.chain_base(&member.object),
                _ => None,
            },
            _ => None,
        }
    }

    fn calls_of(self, method: &str, members: &[String]) -> Option<Vec<Vec<String>>> {
        if self.opaque {
            return None;
        }
        let declared = |name: &str| self.bindings.iter().filter(|bound| *bound == name).count();
        // The import is the owner's only binding, and every declaration of an
        // instance name is one built from the owner.
        if self.owner_names.iter().any(|name| declared(name) != 1)
            || self.instances.iter().any(|instance| {
                declared(instance)
                    != self
                        .instances
                        .iter()
                        .filter(|name| *name == instance)
                        .count()
            })
        {
            return None;
        }
        if self.references.iter().any(|(name, at)| {
            (self.owner_names.contains(name) || self.instances.contains(name))
                && !self.accounted.contains(at)
        }) {
            return None;
        }
        let on_object = |receiver: &Option<String>| {
            receiver
                .as_ref()
                .is_none_or(|receiver| self.instances.contains(receiver))
        };
        // An inherited member (`valueOf`) can hand the object back, and so
        // might a call on what a member returned: neither is followed.
        if self.chained.iter().any(on_object)
            || self
                .calls
                .iter()
                .any(|(receiver, name, _)| on_object(receiver) && !members.contains(name))
        {
            return None;
        }
        Some(
            self.calls
                .iter()
                .filter(|(receiver, name, _)| name == method && on_object(receiver))
                .map(|(_, _, arguments)| arguments.clone())
                .collect(),
        )
    }
}

impl<'a> Visit<'a> for Uses<'_> {
    fn visit_binding_identifier(&mut self, identifier: &BindingIdentifier<'a>) {
        self.bindings.push(identifier.name.to_string());
    }

    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        self.opaque |= OPAQUE_NAMES.contains(&identifier.name.as_str());
        self.references
            .push((identifier.name.to_string(), identifier.span.start));
    }

    fn visit_import_expression(&mut self, expression: &ImportExpression<'a>) {
        self.opaque = true;
        walk::walk_import_expression(self, expression);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if declarator.kind == VariableDeclarationKind::Const
            && let Some(name) = declarator.id.get_binding_identifier()
            && let Some(Expression::CallExpression(call)) = &declarator.init
            && let Some(at) = self.factory(call)
        {
            self.instances.push(name.name.to_string());
            self.accounted.push(at);
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(member) = &call.callee
            && !member.optional
            && !call.optional
        {
            // `owner.call(..)` runs the owner where no call is recorded.
            if let Expression::Identifier(object) = &member.object
                && self
                    .owner_names
                    .iter()
                    .any(|name| name == object.name.as_str())
            {
                self.opaque = true;
            }
            // A direct call on the object has `owner(..)` or a name as its
            // receiver; anything deeper is a call on a result.
            let direct = match &member.object {
                Expression::Identifier(_) => true,
                Expression::CallExpression(inner) => self.factory(inner).is_some(),
                _ => false,
            };
            if !direct && let Some(base) = self.chain_base(&member.object) {
                self.chained.push(base);
            }
            let receiver = match &member.object {
                Expression::CallExpression(factory) => self.factory(factory).map(|at| (None, at)),
                Expression::Identifier(object) => {
                    Some((Some(object.name.to_string()), object.span.start))
                }
                _ => None,
            };
            if let Some((receiver, at)) = receiver {
                // `o.m.call(..)` has `o.m`, not `o`, as its receiver, so the
                // read of `o` stays unaccounted.
                self.accounted.push(at);
                let arguments = call
                    .arguments
                    .iter()
                    .map(|argument| {
                        let span = argument.span();
                        self.source
                            .get(span.start as usize..span.end as usize)
                            .unwrap_or("...")
                            .to_string()
                    })
                    .collect();
                self.calls
                    .push((receiver, member.property.name.to_string(), arguments));
            }
        }
        walk::walk_call_expression(self, call);
    }
}
