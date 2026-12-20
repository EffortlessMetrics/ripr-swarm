//! Which names a test file may use before a spy on one method is read as
//! blind to a sibling method (#18782, RIPR-SPEC-0243 "Spied method").
//!
//! The textual scan in [`super::effect_target`] accounts for every spelling
//! of the spied receiver. This gate closes the routes that never spell it:
//! a value reached through the global object, a builtin module, `this`, or a
//! key computed at run time. It is an allow-list: every identifier the file
//! reads must be bound in an enclosing scope of the file or be one of a few
//! test-runner and value globals, and every module it loads must be a
//! relative path or a known test framework.

use std::collections::BTreeSet;
use std::path::Path;

use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, AssignmentTargetPropertyProperty, BindingIdentifier,
    BindingPattern, BindingProperty, CallExpression, Class, ComputedMemberExpression,
    ExportAllDeclaration, ExportNamedDeclaration, Expression, FormalParameters, Function,
    FunctionBody, IdentifierReference, ImportDeclaration, ImportDeclarationSpecifier,
    ImportExpression, MetaProperty, NewExpression, ObjectProperty, RegExpLiteral,
    StaticMemberExpression, StringLiteral, Super, TSClassImplements, TSEnumDeclaration,
    TSImportEqualsDeclaration, TSInterfaceDeclaration, TSModuleDeclaration, TSType,
    TSTypeAliasDeclaration, TSTypeAnnotation, TSTypeParameterDeclaration,
    TSTypeParameterInstantiation, TemplateLiteral, ThisExpression, VariableDeclaration,
    VariableDeclarator, WithStatement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::{ScopeFlags, ScopeId};

/// Globals a test file may read without binding them.
const KNOWN_GLOBALS: &[&str] = &[
    "describe",
    "it",
    "test",
    "suite",
    "expect",
    "assert",
    "vi",
    "jest",
    "sinon",
    "mock",
    "beforeEach",
    "afterEach",
    "beforeAll",
    "afterAll",
    "before",
    "after",
    "console",
    "undefined",
    "NaN",
    "Infinity",
    "Math",
    "JSON",
    "Number",
    "String",
    "Boolean",
    "Array",
    "Error",
];

/// Test-framework objects. A file may use one only as `name.member` with a
/// member from [`FRAMEWORK_MEMBERS`]: other members hand back handles the
/// scan cannot follow (a registry of every spy, a fake clock that counts the
/// ticks a console write schedules).
const FRAMEWORK_ROOTS: &[&str] = &["vi", "jest", "sinon", "mock", "chai"];

/// The members of a framework object a file may use.
const FRAMEWORK_MEMBERS: &[&str] = &[
    "spyOn",
    "fn",
    "spy",
    "stub",
    "method",
    "restore",
    "restoreAll",
    "reset",
    "restoreAllMocks",
    "clearAllMocks",
    "resetAllMocks",
    "expect",
    "assert",
];

/// Names a file may import from a known package, under the same local name.
const KNOWN_IMPORTS: &[&str] = &[
    "describe",
    "it",
    "test",
    "suite",
    "expect",
    "assert",
    "vi",
    "jest",
    "sinon",
    "mock",
    "chai",
    "beforeEach",
    "afterEach",
    "beforeAll",
    "afterAll",
    "before",
    "after",
];

/// Runner functions that call back into the file. A callback that takes a
/// parameter receives a runner context (a task with its captured console
/// output, a per-test mock tracker), which is a handle the scan cannot
/// follow.
const RUNNER_CALLS: &[&str] = &[
    "describe",
    "it",
    "test",
    "suite",
    "beforeEach",
    "afterEach",
    "beforeAll",
    "afterAll",
    "before",
    "after",
];

/// The identifier a callee chain starts from: `test`, `test.only`,
/// `test.each(rows)` and ``test.each`rows` `` all start from `test`.
fn callee_root<'e>(callee: &'e Expression<'_>) -> Option<&'e str> {
    match callee {
        Expression::Identifier(id) => Some(id.name.as_str()),
        Expression::StaticMemberExpression(member) => callee_root(&member.object),
        Expression::CallExpression(call) => callee_root(&call.callee),
        Expression::TaggedTemplateExpression(tagged) => callee_root(&tagged.tag),
        Expression::ParenthesizedExpression(inner) => callee_root(&inner.expression),
        _ => None,
    }
}

/// Packages a test file may load besides relative paths.
const KNOWN_PACKAGES: &[&str] = &[
    "vitest",
    "@jest/globals",
    "sinon",
    "node:test",
    "node:assert",
    "node:assert/strict",
    "assert",
    "chai",
];

/// `true` when every name `source` reads is bound in the file or is a known
/// global, every module it loads is relative or a known framework, and it
/// holds no `this`, `super`, `with`, dynamic import, `import.meta`, ambient
/// declaration, overload signature, namespace, parameter default that reads
/// a name or holds a function, or member access with a run-time key. A
/// framework object is used only as `name.member` with a known member, and a
/// value imported from a relative module is only called, and a callback
/// handed to a runner function takes no parameter. A file that
/// does not parse is not known.
pub(super) fn file_names_are_known(source: &str, file: &Path) -> bool {
    names_are_known(source, file, false)
}

/// As [`file_names_are_known`], for the file that holds the changed line.
/// The text of the function around that line must not be readable either,
/// so every function there has a call-only name: a declaration, or an
/// expression that is the whole initializer of a variable. A function held
/// by an array, an object, a class or an argument list can be turned into
/// text through its holder (`String(fns[0])`).
pub(super) fn owner_file_names_are_known(source: &str, file: &Path) -> bool {
    names_are_known(source, file, true)
}

fn names_are_known(source: &str, file: &Path, owner: bool) -> bool {
    let allocator = oxc_allocator::Allocator::default();
    let ret = oxc_parser::Parser::new(&allocator, source, super::source_type_for(file)).parse();
    if ret.panicked || !ret.errors.is_empty() {
        return false;
    }
    let mut names = Names {
        owner,
        ..Names::default()
    };
    names.visit_program(&ret.program);
    for comment in &ret.program.comments {
        names
            .text_spans
            .push((comment.span.start, comment.span.end, true));
    }
    !names.refused
        && text_mask_agrees(source, &names.text_spans)
        && names.scopes.is_empty()
        && names.value_reads.is_disjoint(&names.call_only)
        && names
            .free
            .iter()
            .all(|name| KNOWN_GLOBALS.contains(&name.as_str()))
}

/// `true` when the text mask the sibling textual checks read
/// ([`super::classifier::ts_mask_literals_and_comments`]) agrees with the
/// parser about what is code. `spans` are the parser's comments and string
/// literals (`true`: must be blanked) and its regex and template literals
/// (`false`: either reading is safe). Every byte outside them must reach the
/// textual checks unchanged: the text mask guesses where strings, comments
/// and regexes start, and a wrong guess (`{} / (code) / 1` read as a regex,
/// a quote after `)` not read as a string) would hide real code from them.
fn text_mask_agrees(source: &str, spans: &[(u32, u32, bool)]) -> bool {
    let masked = super::classifier::ts_mask_literals_and_comments(source);
    if masked.len() != source.len() {
        return false;
    }
    // 0: code, 1: blanked text, 2: either.
    let mut kind = vec![0u8; source.len()];
    for (start, end, blanked) in spans {
        let Some(range) = kind.get_mut(*start as usize..*end as usize) else {
            return false;
        };
        range.fill(if *blanked { 1 } else { 2 });
    }
    source
        .bytes()
        .zip(masked.bytes())
        .zip(kind)
        .all(|((raw, shown), kind)| match kind {
            0 => raw == shown,
            1 => shown == raw && raw.is_ascii_whitespace() || shown == b' ',
            _ => true,
        })
}

#[derive(Default)]
struct Scope {
    bound: BTreeSet<String>,
    read: Vec<String>,
}

#[derive(Default)]
struct Names {
    scopes: Vec<Scope>,
    free: BTreeSet<String>,
    in_parameters: usize,
    /// Parser spans of text that is not code: see [`text_mask_agrees`].
    text_spans: Vec<(u32, u32, bool)>,
    /// The file holds the changed line: see [`owner_file_names_are_known`].
    owner: bool,
    /// The next function expression is a variable's whole initializer.
    named_initializer: bool,
    /// Names that may only be called: values imported from relative
    /// modules and functions or classes the file declares. Read as a value,
    /// one gives its source text (`String(run)`).
    call_only: BTreeSet<String>,
    /// Every name read anywhere but as a direct callee.
    value_reads: BTreeSet<String>,
    refused: bool,
}

impl Names {
    fn bind(&mut self, name: &str) {
        match self.scopes.last_mut() {
            Some(scope) => {
                scope.bound.insert(name.to_string());
            }
            None => self.refused = true,
        }
    }

    fn close_scope(&mut self) {
        let Some(scope) = self.scopes.pop() else {
            self.refused = true;
            return;
        };
        let unresolved = scope
            .read
            .into_iter()
            .filter(|name| !scope.bound.contains(name));
        match self.scopes.last_mut() {
            Some(parent) => parent.read.extend(unresolved),
            None => self.free.extend(unresolved),
        }
    }

    fn read(&mut self, name: &str) {
        match self.scopes.last_mut() {
            Some(scope) => scope.read.push(name.to_string()),
            None => self.refused = true,
        }
    }

    /// Binds one import. A relative module's value is recorded so its uses
    /// can be held to direct calls; a package's value must be a known name
    /// kept under that name.
    fn bind_import(&mut self, relative: bool, imported: Option<&str>, local: &str) {
        if relative {
            if imported.is_none() {
                // A namespace object is not a callee.
                self.refused = true;
            }
            self.call_only.insert(local.to_string());
        } else if imported.is_none_or(|name| name != local && name != "default")
            || !KNOWN_IMPORTS.contains(&local)
        {
            self.refused = true;
        }
        self.bind(local);
    }
}

impl<'a> Visit<'a> for Names {
    fn enter_scope(&mut self, _flags: ScopeFlags, _scope_id: &std::cell::Cell<Option<ScopeId>>) {
        self.scopes.push(Scope::default());
    }

    fn leave_scope(&mut self) {
        self.close_scope();
    }

    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        self.bind(it.name.as_str());
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        // A framework object or a relatively imported value reaches here
        // only when it is not `framework.member` or a direct callee: it is
        // being stored, passed along or turned into text.
        if self.in_parameters > 0 || FRAMEWORK_ROOTS.contains(&it.name.as_str()) {
            self.refused = true;
        }
        self.value_reads.insert(it.name.to_string());
        self.read(it.name.as_str());
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        // An overload signature binds no value: its name would still read a
        // global at run time.
        if it.declare || it.body.is_none() {
            self.refused = true;
        }
        if it.is_expression() {
            if self.owner && !std::mem::take(&mut self.named_initializer) {
                self.refused = true;
            }
            // The inner name of a function expression reads its text too.
            if let Some(id) = &it.id {
                self.call_only.insert(id.name.to_string());
            }
        }
        // The walk binds the name inside the function's own scope; a
        // declaration also binds it in the scope that holds it.
        if it.is_declaration()
            && let Some(id) = &it.id
        {
            self.bind(id.name.as_str());
            self.call_only.insert(id.name.to_string());
        }
        walk::walk_function(self, it, flags);
    }

    fn visit_formal_parameters(&mut self, it: &FormalParameters<'a>) {
        // Parameter defaults run before the body's declarations exist, but
        // the walk keeps both in one scope: a default that reads any name
        // is not resolved here.
        self.in_parameters += 1;
        walk::walk_formal_parameters(self, it);
        self.in_parameters -= 1;
    }

    fn visit_function_body(&mut self, it: &FunctionBody<'a>) {
        // An arrow or function written inside a default starts afresh.
        let outer = std::mem::take(&mut self.in_parameters);
        walk::walk_function_body(self, it);
        self.in_parameters = outer;
        if outer > 0 {
            self.refused = true;
        }
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        if self.owner && !std::mem::take(&mut self.named_initializer) {
            self.refused = true;
        }
        walk::walk_arrow_function_expression(self, it);
    }

    fn visit_class(&mut self, it: &Class<'a>) {
        // A method's text is readable through any instance.
        if it.declare || self.owner {
            self.refused = true;
        }
        if let Some(id) = &it.id {
            self.call_only.insert(id.name.to_string());
        }
        // The walk binds the name before it opens the class scope; a class
        // expression's name is visible only inside the class.
        if it.is_expression() {
            self.scopes.push(Scope::default());
            walk::walk_class(self, it);
            self.close_scope();
        } else {
            if let Some(id) = &it.id {
                self.call_only.insert(id.name.to_string());
            }
            walk::walk_class(self, it);
        }
    }

    fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
        if it.declare {
            self.refused = true;
        }
        walk::walk_variable_declaration(self, it);
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        // `const run = () => ..` holds a function like a declaration does.
        if let BindingPattern::BindingIdentifier(id) = &it.id
            && matches!(
                it.init.as_ref().map(Expression::without_parentheses),
                Some(
                    Expression::ArrowFunctionExpression(_)
                        | Expression::FunctionExpression(_)
                        | Expression::ClassExpression(_)
                )
            )
        {
            self.call_only.insert(id.name.to_string());
            if let Some(init) = &it.init {
                self.named_initializer = !matches!(init, Expression::ParenthesizedExpression(_));
                self.visit_expression(init);
                self.named_initializer = false;
            }
            self.bind(id.name.as_str());
            return;
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_ts_enum_declaration(&mut self, it: &TSEnumDeclaration<'a>) {
        if it.declare {
            self.refused = true;
        }
        walk::walk_ts_enum_declaration(self, it);
    }

    fn visit_string_literal(&mut self, it: &StringLiteral<'a>) {
        // The quotes stay; the contents are blanked.
        self.text_spans
            .push((it.span.start + 1, it.span.end.saturating_sub(1), true));
    }

    fn visit_reg_exp_literal(&mut self, it: &RegExpLiteral<'a>) {
        self.text_spans.push((it.span.start, it.span.end, false));
    }

    fn visit_template_literal(&mut self, it: &TemplateLiteral<'a>) {
        self.text_spans.push((it.span.start, it.span.end, false));
        walk::walk_template_literal(self, it);
    }

    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        self.visit_string_literal(&it.source);
        let source = it.source.value.as_str();
        let relative = source.starts_with("./") || source.starts_with("../");
        if !(relative || KNOWN_PACKAGES.contains(&source)) || it.phase.is_some() {
            self.refused = true;
        }
        // A type-only import binds no value: the name would still read a
        // global at run time.
        if it.import_kind.is_type() {
            return;
        }
        for specifier in it.specifiers.iter().flatten() {
            match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(named)
                    if named.import_kind.is_type() => {}
                ImportDeclarationSpecifier::ImportSpecifier(named) => {
                    let imported = named.imported.name();
                    self.bind_import(relative, Some(imported.as_str()), named.local.name.as_str());
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(default) => {
                    self.bind_import(relative, Some("default"), default.local.name.as_str());
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(namespace) => {
                    self.bind_import(relative, None, namespace.local.name.as_str());
                }
            }
        }
    }

    fn visit_export_named_declaration(&mut self, it: &ExportNamedDeclaration<'a>) {
        if it.source.is_some() {
            self.refused = true;
            return;
        }
        walk::walk_export_named_declaration(self, it);
    }

    fn visit_export_all_declaration(&mut self, _it: &ExportAllDeclaration<'a>) {
        self.refused = true;
    }

    fn visit_ts_import_equals_declaration(&mut self, _it: &TSImportEqualsDeclaration<'a>) {
        self.refused = true;
    }

    fn visit_ts_module_declaration(&mut self, _it: &TSModuleDeclaration<'a>) {
        self.refused = true;
    }

    fn visit_this_expression(&mut self, _it: &ThisExpression) {
        self.refused = true;
    }

    fn visit_super(&mut self, _it: &Super) {
        self.refused = true;
    }

    fn visit_meta_property(&mut self, _it: &MetaProperty<'a>) {
        self.refused = true;
    }

    fn visit_import_expression(&mut self, _it: &ImportExpression<'a>) {
        self.refused = true;
    }

    fn visit_with_statement(&mut self, _it: &WithStatement<'a>) {
        self.refused = true;
    }

    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        if let Expression::Identifier(object) = &it.object
            && FRAMEWORK_ROOTS.contains(&object.name.as_str())
        {
            if !FRAMEWORK_MEMBERS.contains(&it.property.name.as_str()) {
                self.refused = true;
            }
            self.read(object.name.as_str());
            return;
        }
        walk::walk_static_member_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if callee_root(&it.callee).is_some_and(|root| RUNNER_CALLS.contains(&root))
            && it.arguments.iter().any(|argument| {
                let params = match argument {
                    Argument::ArrowFunctionExpression(arrow) => &arrow.params,
                    Argument::FunctionExpression(function) => &function.params,
                    _ => return false,
                };
                !params.items.is_empty() || params.rest.is_some()
            })
        {
            self.refused = true;
        }
        // A value imported from a relative module (the owner under test)
        // may only be called: `String(run)` reads its source text.
        if let Expression::Identifier(callee) = &it.callee {
            // A direct callee is not a value read.
            self.read(callee.name.as_str());
            self.visit_arguments(&it.arguments);
            return;
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        if let Expression::Identifier(callee) = &it.callee {
            // A direct callee is not a value read.
            self.read(callee.name.as_str());
            self.visit_arguments(&it.arguments);
            return;
        }
        walk::walk_new_expression(self, it);
    }

    fn visit_computed_member_expression(&mut self, it: &ComputedMemberExpression<'a>) {
        if !matches!(it.expression, Expression::NumericLiteral(_)) {
            self.refused = true;
        }
        walk::walk_computed_member_expression(self, it);
    }

    fn visit_binding_property(&mut self, it: &BindingProperty<'a>) {
        if it.computed {
            self.refused = true;
        }
        walk::walk_binding_property(self, it);
    }

    fn visit_assignment_target_property_property(
        &mut self,
        it: &AssignmentTargetPropertyProperty<'a>,
    ) {
        if it.computed {
            self.refused = true;
        }
        walk::walk_assignment_target_property_property(self, it);
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        if it.computed {
            self.refused = true;
        }
        walk::walk_object_property(self, it);
    }

    // Types name nothing at run time.
    fn visit_ts_type(&mut self, _it: &TSType<'a>) {}
    fn visit_ts_type_annotation(&mut self, _it: &TSTypeAnnotation<'a>) {}
    fn visit_ts_type_parameter_instantiation(&mut self, _it: &TSTypeParameterInstantiation<'a>) {}
    fn visit_ts_type_parameter_declaration(&mut self, _it: &TSTypeParameterDeclaration<'a>) {}
    fn visit_ts_type_alias_declaration(&mut self, _it: &TSTypeAliasDeclaration<'a>) {}
    fn visit_ts_interface_declaration(&mut self, _it: &TSInterfaceDeclaration<'a>) {}
    fn visit_ts_class_implements(&mut self, _it: &TSClassImplements<'a>) {}
}
