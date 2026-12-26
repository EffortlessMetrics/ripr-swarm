//! Whether a changed line sits in the fulfilment handler of `p.then(handler)`
//! that no related test runs (#21650).
//!
//! `p.then(handler)` calls `handler` only when `p` fulfils. When `p` is an
//! owner parameter and every related test call passes a promise written as
//! `Promise.reject(..)`, the calls read do not run the handler.
//!
//! The reading is narrow. The handler is an inline function in the first
//! argument of `.then`, the receiver is the bare parameter and the owner
//! mentions that parameter nowhere else, so nothing before the `.then` can
//! turn a rejection into a fulfilment. Any call argument other than
//! `Promise.reject(..)` (written in place, or a `const` of the test body bound
//! to exactly that), any unreadable call, and a test file that rebinds,
//! patches or spells `'Promise'` keep the earlier verdict.
//!
//! "Every call" is checked beyond the related tests: every test body of a
//! related test file may name the owner only as a plain call, and no other
//! module of the workspace may import it (an incompletely read workspace
//! counts as one that does). The owner's own module may name it only to
//! export it.
//!
//! Limit: a module that reaches the owner through a namespace re-export
//! (`export * as ns from`) under a name that is not a namespace import, or
//! from a file the adapter does not analyze, is not seen. Nor is a
//! `Promise` patch made outside the related test files.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, AssignmentTarget, BindingIdentifier, BindingPattern,
    CallExpression, ComputedMemberExpression, ExportDefaultDeclaration, ExportNamedDeclaration,
    Expression, FormalParameters, Function, IdentifierReference, ImportExpression, NewExpression,
    StaticMemberExpression, StringLiteral, TemplateElement, VariableDeclarationKind,
    VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;

use super::computed_module_loads::{import_target, module_imports};
use super::parse::parse_on_worker;
use super::rounding_mode_guard::enumerated_call_arguments;
use super::*;

/// Owner text is a declaration, a class member or an object-literal member.
const WRAPPERS: [(&str, &str); 3] = [("", ""), ("class __ripr_owner__ { ", " }"), ("({ ", " })")];

/// What answers who else can call the owner. `sources` is `None` unless
/// every workspace source was read.
#[derive(Clone, Copy)]
pub(super) struct WorkspaceReach<'a> {
    pub(super) sources: Option<&'a HashMap<PathBuf, String>>,
    pub(super) reexport_index: &'a ReExportIndex,
    pub(super) alias_map: Option<&'a TsAliasMap>,
    pub(super) workspace_root: Option<&'a Path>,
}

/// The owner parameter whose `.then` handler holds the changed line, when
/// every related test call is shown to pass it a rejected promise.
pub(super) fn parameter_rejected_on_every_call(
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    reach: WorkspaceReach<'_>,
) -> Option<String> {
    let WorkspaceReach {
        alias_map,
        workspace_root,
        ..
    } = reach;
    let lines = super::classifier::owner_source_lines(owner, workspace_root)?;
    let changed = line.checked_sub(owner.start_line)?;
    let current = lines.get(changed)?;
    if current.trim() != line_text.trim() {
        return None;
    }
    let old = old_line_text.map(|old| {
        let mut lines = lines.clone();
        lines[changed] = old.to_string();
        lines.join("\n")
    });
    let line_start: usize = lines.iter().take(changed).map(|text| text.len() + 1).sum();
    let first = line_start + current.len() - current.trim_start().len();
    let significant = current.trim().trim_end_matches([',', ';']).trim_end().len();
    let (position, name) = handler_parameter(
        &owner.file,
        &lines.join("\n"),
        (first, first + significant),
        old.as_deref(),
    )?;

    let root = workspace_root?;
    if owner.commonjs_whole_function {
        return None;
    }
    let mut related_files = BTreeSet::new();
    for candidate in candidates {
        if !candidate.relation.uses_oracle() {
            continue;
        }
        // Its refusals (hooks, helpers, shadows, re-entry) apply here; the
        // arguments are read below, over every test of the file.
        enumerated_call_arguments(
            owner,
            std::slice::from_ref(candidate),
            all_tests,
            alias_map,
            workspace_root,
        )?;
        related_files.insert(candidate.test.file.clone());
    }
    let mut called = false;
    for path in &related_files {
        let file = super::read_source_text(&root.join(path))?;
        if !promise_is_the_global(path, &file) {
            return None;
        }
        called |= file_calls_are_all_rejected(owner, position, path, all_tests, reach)?;
    }
    if !called
        || !owner_module_only_exports_owner(owner, root)
        || another_module_may_call(owner, &related_files, reach)
    {
        return None;
    }
    Some(name)
}

/// Whether every test of `path` names the owner only as a plain call that
/// passes a rejected promise at `position`; `Some(true)` when one calls it.
/// `None` when any test names it another way.
fn file_calls_are_all_rejected(
    owner: &TypeScriptOwner,
    position: usize,
    path: &Path,
    all_tests: &[TypeScriptTest],
    reach: WorkspaceReach<'_>,
) -> Option<bool> {
    let target = import_target(owner);
    let method = owner.class_name.is_some();
    let mut called = false;
    for test in all_tests.iter().filter(|test| test.file == path) {
        let mut names = OwnerNames {
            member: owner.name.clone(),
            functions: BTreeSet::new(),
            namespaces: BTreeSet::new(),
        };
        if !method {
            names.functions.insert(owner.name.clone());
        }
        for import in test.imports_in_file.iter() {
            if import.namespace
                && import_source_matches_owner(
                    import,
                    &test.file,
                    owner,
                    reach.alias_map,
                    reach.workspace_root,
                )
            {
                names.namespaces.insert(import.local.clone());
            } else if !method
                && reach.reexport_index.import_binds_owner(
                    &test.file,
                    import,
                    &target,
                    reach.alias_map,
                    reach.workspace_root,
                )
            {
                names.functions.insert(import.local.clone());
            }
        }
        for argument in owner_call_arguments_at(&test.file, &test.body_text, &names, position)? {
            if !argument_is_rejected(&test.file, &test.body_text, &argument) {
                return None;
            }
            called = true;
        }
    }
    Some(called)
}

/// The names a test can reach the owner by.
#[derive(Clone)]
struct OwnerNames {
    /// The owner's own name, as a member of any receiver.
    member: String,
    functions: BTreeSet<String>,
    namespaces: BTreeSet<String>,
}

/// The source text of the argument at `position` of every owner call in
/// `body`. `None` when the body names the owner any other way, loads a module
/// itself, or a call has no such argument.
fn owner_call_arguments_at(
    file: &Path,
    body: &str,
    names: &OwnerNames,
    position: usize,
) -> Option<Vec<String>> {
    let names = names.clone();
    parse_on_worker(file, body, move |file, text, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut uses = OwnerUses {
            names: &names,
            position,
            source: text,
            arguments: Vec::new(),
            unread: false,
        };
        uses.visit_program(&parsed.program);
        (!uses.unread).then_some(uses.arguments)
    })
    .ok()
    .flatten()
}

struct OwnerUses<'n, 's> {
    names: &'n OwnerNames,
    position: usize,
    source: &'s str,
    arguments: Vec<String>,
    unread: bool,
}

impl<'a> Visit<'a> for OwnerUses<'_, '_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let owner_callee = match &call.callee {
            Expression::Identifier(id) => {
                self.unread |= id.name == "require";
                self.names.functions.contains(id.name.as_str())
            }
            Expression::StaticMemberExpression(member) => {
                let named = member.property.name == self.names.member.as_str();
                if named && !matches!(member.object, Expression::Identifier(_)) {
                    self.visit_expression(&member.object);
                }
                named
            }
            _ => false,
        };
        if !owner_callee {
            walk::walk_call_expression(self, call);
            return;
        }
        match call
            .arguments
            .get(self.position)
            .and_then(Argument::as_expression)
            .and_then(|argument| {
                let span = argument.span();
                self.source.get(span.start as usize..span.end as usize)
            }) {
            Some(argument) => self.arguments.push(argument.to_string()),
            None => self.unread = true,
        }
        for argument in &call.arguments {
            self.visit_argument(argument);
        }
    }

    // Reached only outside a callee position: `.call`, `.map(run)`, an alias.
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.unread |= self.names.functions.contains(id.name.as_str())
            || self.names.namespaces.contains(id.name.as_str());
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        self.unread |= member.property.name == self.names.member.as_str();
        // `ns.other` leaves the owner alone.
        if !matches!(&member.object, Expression::Identifier(id) if self.names.namespaces.contains(id.name.as_str()))
        {
            walk::walk_static_member_expression(self, member);
        }
    }

    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        self.unread |= matches!(
            &member.expression,
            Expression::StringLiteral(key) if key.value == self.names.member.as_str()
        );
        walk::walk_computed_member_expression(self, member);
    }

    fn visit_import_expression(&mut self, expression: &ImportExpression<'a>) {
        self.unread = true;
        walk::walk_import_expression(self, expression);
    }
}

/// The owner's module names it nowhere but in its declaration and exports, so
/// nothing there hands it on (`xs.map(run)`, `const g = run`).
fn owner_module_only_exports_owner(owner: &TypeScriptOwner, root: &Path) -> bool {
    let Some(source) = super::read_source_text(&root.join(&owner.file)) else {
        return false;
    };
    let name = owner.name.clone();
    parse_on_worker(&owner.file, &source, move |file, text, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return false;
        }
        let mut uses = ModuleUses {
            name: &name,
            handed_on: false,
        };
        uses.visit_program(&parsed.program);
        !uses.handed_on
    })
    .unwrap_or(false)
}

struct ModuleUses<'n> {
    name: &'n str,
    handed_on: bool,
}

impl<'a> Visit<'a> for ModuleUses<'_> {
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.handed_on |= id.name == self.name;
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        self.handed_on |= member.property.name == self.name;
        walk::walk_static_member_expression(self, member);
    }

    // `export { run as go }` and `export default run` reach other modules
    // only through an import, which `another_module_may_call` reads.
    fn visit_export_named_declaration(&mut self, export: &ExportNamedDeclaration<'a>) {
        if let Some(declaration) = &export.declaration {
            self.visit_declaration(declaration);
        }
    }

    fn visit_export_default_declaration(&mut self, export: &ExportDefaultDeclaration<'a>) {
        if !matches!(
            export.declaration.as_expression(),
            Some(Expression::Identifier(_))
        ) {
            walk::walk_export_default_declaration(self, export);
        }
    }
}

/// Whether a module other than the owner's and `read` imports the owner, or
/// loads modules in a way the import reader does not follow while naming it.
fn another_module_may_call(
    owner: &TypeScriptOwner,
    read: &BTreeSet<PathBuf>,
    reach: WorkspaceReach<'_>,
) -> bool {
    let Some(sources) = reach.sources else {
        return true;
    };
    let target = import_target(owner);
    sources.iter().any(|(file, source)| {
        if *file == owner.file
            || read.contains(file)
            || !matches!(
                file.extension().and_then(|extension| extension.to_str()),
                Some("ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs")
            )
            || !(source.contains("import") || source.contains("require"))
        {
            return false;
        }
        let mentions = !identifier_offsets(source, &target.name).is_empty();
        let Some(imports) = module_imports(file, source) else {
            return mentions;
        };
        (mentions && (source.contains("import(") || source.contains("require(")))
            || imports.iter().any(|import| {
                (mentions && import.namespace)
                    || reach.reexport_index.import_binds_owner(
                        file,
                        import,
                        &target,
                        reach.alias_map,
                        reach.workspace_root,
                    )
            })
    })
}

/// The position and name of the parameter `p` for which the changed line is
/// inside `handler` of `p.then(handler, ..)`: the whole line is, or the edit
/// from `old_source` changed nothing outside that handler.
fn handler_parameter(
    file: &Path,
    owner_source: &str,
    line: (usize, usize),
    old_source: Option<&str>,
) -> Option<(usize, String)> {
    let reader = read_owner(file, owner_source)?;
    let old = old_source.and_then(|source| Some((source, read_owner(file, source)?)));
    reader.handlers.iter().find_map(|(name, (start, end))| {
        let outside = |source: &str, start: usize, end: usize| {
            Some((
                source.get(..start)?.to_string(),
                source.get(end..)?.to_string(),
            ))
        };
        let line_inside = *start <= line.0 && line.1 <= *end;
        let edit_inside = || {
            let (old_source, old) = old.as_ref()?;
            let new = outside(owner_source, *start, *end)?;
            old.handlers
                .iter()
                .any(|(other, (from, to))| {
                    other == name && outside(old_source, *from, *to).as_ref() == Some(&new)
                })
                .then_some(())
        };
        if !line_inside && edit_inside().is_none() {
            return None;
        }
        Some((reader.sole_parameter(name)?, name.clone()))
    })
}

/// Parse the owner's text; handler spans are byte offsets into `source`.
fn read_owner(file: &Path, source: &str) -> Option<OwnerReader> {
    for (prefix, suffix) in WRAPPERS {
        let wrapped = format!("{prefix}{source}{suffix}");
        let found = parse_on_worker(file, &wrapped, |file, text, allocator| {
            let parsed = oxc_parser::Parser::new(allocator, text, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut reader = OwnerReader::default();
            reader.visit_program(&parsed.program);
            Some(reader)
        });
        if let Ok(Some(mut reader)) = found {
            for (_, (start, end)) in &mut reader.handlers {
                *start = start.checked_sub(prefix.len())?;
                *end = end.checked_sub(prefix.len())?;
            }
            return Some(reader);
        }
    }
    None
}

#[derive(Default)]
struct OwnerReader {
    /// The owner's parameters by position; `None` for any pattern but a plain
    /// name without a default.
    parameters: Option<Vec<Option<String>>>,
    bindings: Vec<String>,
    references: Vec<String>,
    /// `(receiver name, handler span)` of each `name.then(<function>, ..)`.
    handlers: Vec<(String, (usize, usize))>,
}

impl OwnerReader {
    /// The position of the parameter `name`, when the owner binds the name
    /// only as that parameter and reads it only once.
    fn sole_parameter(&self, name: &str) -> Option<usize> {
        let count = |names: &[String], name: &str| names.iter().filter(|n| *n == name).count();
        if count(&self.references, "arguments") + count(&self.references, "eval") > 0
            || count(&self.bindings, name) != 1
            || count(&self.references, name) != 1
        {
            return None;
        }
        self.parameters
            .as_ref()?
            .iter()
            .position(|parameter| parameter.as_deref() == Some(name))
    }

    /// The first function met in source order is the owner.
    fn owner_parameters(&mut self, params: &FormalParameters<'_>) {
        if self.parameters.is_none() {
            self.parameters = Some(
                params
                    .items
                    .iter()
                    .map(|param| match &param.pattern {
                        BindingPattern::BindingIdentifier(id) if param.initializer.is_none() => {
                            Some(id.name.to_string())
                        }
                        _ => None,
                    })
                    .collect(),
            );
        }
    }
}

impl<'a> Visit<'a> for OwnerReader {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.bindings.push(id.name.to_string());
    }

    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.references.push(id.name.to_string());
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.owner_parameters(&arrow.params);
        walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_function(&mut self, func: &Function<'a>, flags: ScopeFlags) {
        self.owner_parameters(&func.params);
        walk::walk_function(self, func, flags);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(member) = call.callee.without_parentheses()
            && member.property.name == "then"
            && let Expression::Identifier(receiver) = member.object.without_parentheses()
            && let Some(handler) = call.arguments.first().and_then(Argument::as_expression)
            && matches!(
                handler.without_parentheses(),
                Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
            )
        {
            let span = handler.span();
            self.handlers.push((
                receiver.name.to_string(),
                (span.start as usize, span.end as usize),
            ));
        }
        walk::walk_call_expression(self, call);
    }
}

/// `Promise.reject(..)` itself.
fn is_promise_reject(expression: &Expression<'_>) -> bool {
    let Expression::CallExpression(call) = expression.without_parentheses() else {
        return false;
    };
    matches!(
        &call.callee,
        Expression::StaticMemberExpression(member)
            if member.property.name == "reject"
                && matches!(&member.object, Expression::Identifier(id) if id.name == "Promise")
    )
}

/// The argument is `Promise.reject(..)`, or a name the test body binds once,
/// as a `const` of exactly that.
fn argument_is_rejected(file: &Path, body: &str, argument: &str) -> bool {
    let wrapped = format!("({argument});");
    let name = parse_on_worker(file, &wrapped, |file, text, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let oxc_ast::ast::Statement::ExpressionStatement(statement) =
            parsed.program.body.first()?
        else {
            return None;
        };
        if is_promise_reject(&statement.expression) {
            return Some(None);
        }
        match statement.expression.without_parentheses() {
            Expression::Identifier(id) => Some(Some(id.name.to_string())),
            _ => None,
        }
    });
    let Ok(Some(name)) = name else {
        return false;
    };
    let Some(name) = name else {
        return true;
    };
    parse_on_worker(file, body, move |file, text, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return false;
        }
        let mut constant = RejectedConstant {
            name: &name,
            bindings: 0,
            rejected: false,
        };
        constant.visit_program(&parsed.program);
        constant.bindings == 1 && constant.rejected
    })
    .unwrap_or(false)
}

struct RejectedConstant<'n> {
    name: &'n str,
    bindings: usize,
    rejected: bool,
}

impl<'a> Visit<'a> for RejectedConstant<'_> {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.bindings += usize::from(id.name == self.name);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if declarator.kind == VariableDeclarationKind::Const
            && matches!(&declarator.id, BindingPattern::BindingIdentifier(id) if id.name == self.name)
            && declarator.init.as_ref().is_some_and(is_promise_reject)
        {
            self.rejected = true;
        }
        walk::walk_variable_declarator(self, declarator);
    }
}

/// The test file leaves `Promise` alone: it binds no such name, and uses it
/// only to read a static member or to construct one.
fn promise_is_the_global(file: &Path, source: &str) -> bool {
    parse_on_worker(file, source, |file, text, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return false;
        }
        let mut uses = PromiseUses::default();
        uses.visit_program(&parsed.program);
        !uses.bound_or_patched && !uses.spelled && uses.references == uses.plain_reads
    })
    .unwrap_or(false)
}

#[derive(Default)]
struct PromiseUses {
    references: usize,
    /// References that are the object of a member read or a `new` callee.
    plain_reads: usize,
    bound_or_patched: bool,
    /// `'Promise'` as a string: `vi.stubGlobal('Promise', ..)`,
    /// `globalThis['Promise'] = ..`.
    spelled: bool,
}

fn is_promise(expression: &Expression<'_>) -> bool {
    matches!(expression.without_parentheses(), Expression::Identifier(id) if id.name == "Promise")
}

impl<'a> Visit<'a> for PromiseUses {
    fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
        self.spelled |= literal.value == "Promise";
    }

    fn visit_template_element(&mut self, element: &TemplateElement<'a>) {
        self.spelled |= element.value.raw == "Promise";
    }

    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.bound_or_patched |= id.name == "Promise";
    }

    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.references += usize::from(id.name == "Promise");
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        self.plain_reads += usize::from(is_promise(&member.object));
        // `globalThis.Promise = ..` and the like.
        self.bound_or_patched |= member.property.name == "Promise";
        walk::walk_static_member_expression(self, member);
    }

    fn visit_new_expression(&mut self, expression: &NewExpression<'a>) {
        self.plain_reads += usize::from(is_promise(&expression.callee));
        walk::walk_new_expression(self, expression);
    }

    fn visit_assignment_target(&mut self, target: &AssignmentTarget<'a>) {
        if let AssignmentTarget::StaticMemberExpression(member) = target {
            self.bound_or_patched |= is_promise(&member.object);
        }
        walk::walk_assignment_target(self, target);
    }
}
