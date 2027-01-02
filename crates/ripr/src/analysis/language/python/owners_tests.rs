use super::PythonFramework;
use super::admission::{PythonAdmissionContext, PythonTestFunction, assertion_admission};
use super::conditional_defs::{
    ConditionalDefinition, conditional_definitions, drop_call_edges,
    drop_calls_out_of_the_definition, live_conditional_functions,
};
use super::conditional_methods::{another_source_may_supply, conditional_methods};
use super::module_constants::{
    PythonModuleConstant, PythonModuleNames, constants_visible_in_function, python_test_rebinding,
};
use super::parametrize::{ParametrizeScope, parametrize_cases};
#[cfg(test)]
use super::source_facts::extract_source_facts;
use super::source_utils::{
    SourceText, line_for_range_end, line_for_range_start, normalized_path, text_for_range,
};
use super::static_limits::{collect_static_cli_receiver_names, is_static_route_decorator};
use super::{
    PythonImport, PythonOwner, PythonParameter, PythonTest, collect_assertions_from_statements,
    expr_full_name, first_parenthesized_string_argument,
};
use crate::domain::{OracleKind, OwnerKind};
use rustpython_parser::{
    ast::{self, Constant, Expr, Ranged, Stmt},
    text_size::TextRange,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

mod route_body;
use route_body::{bare_dict_annotation, body_returning_annotation, route_returns_body};

#[cfg(test)]
pub(super) fn extract_owners(file: &Path, source: &str) -> Vec<PythonOwner> {
    extract_source_facts(file, source).owners
}

/// Whether the enclosing def of a nested function is itself reached from its
/// own parent chain (#19075): a def nested in a def nested in a method runs
/// only if each enclosing def calls the next. An enclosing def that is not
/// nested (a module function or a method) is the chain's root and holds. The
/// second value is whether an enclosing nested def's result is discarded,
/// which discards everything beneath it.
fn enclosing_chain_reading(out: &[PythonOwner], file: &Path, parent: &str) -> (bool, bool) {
    match out.iter().rev().find(|candidate| {
        candidate.file == file
            && candidate.qualified_name == parent
            && candidate.owner_kind == Some(OwnerKind::Function)
    }) {
        Some(enclosing) if enclosing.qualified_name != enclosing.name => (
            enclosing.nested_called_by_parent,
            enclosing.nested_result_discarded,
        ),
        _ => (true, false),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "owner collection mirrors the per-file extraction inputs; the function-context input names the enclosing def for nested owners"
)]
pub(super) fn collect_owners_from_statements(
    file: &Path,
    source: &SourceText<'_>,
    statements: &[Stmt],
    class_context: Option<&str>,
    function_context: Option<&str>,
    file_imports: &super::shared_list::SharedList<PythonImport>,
    module_constants: &[PythonModuleConstant],
    out: &mut Vec<PythonOwner>,
) {
    let owner_context = PythonOwnerContext {
        file,
        source,
        class_context,
        nested_in_function: function_context.is_some(),
        imports: file_imports,
        module_constants,
    };
    // A definition under a statically decided module-level `if` runs on every
    // interpreter, so it is an owner like a top-level one (#9423).
    let mut decided: Vec<&Stmt> = Vec::new();
    let mut conditional = Vec::new();
    if class_context.is_none() && function_context.is_none() {
        for stmt in live_conditional_functions(source, statements) {
            let first = out.len();
            push_function_owner(stmt, owner_context, out);
            for owner in &mut out[first..] {
                owner.version_conditional = true;
            }
            decided.push(stmt);
        }
        // The other definitions under a module-level `if` or `try` (#20409).
        conditional = conditional_definitions(source, statements);
    }
    for stmt in statements {
        let first = out.len();
        match stmt {
            Stmt::If(_) | Stmt::Try(_) | Stmt::TryStar(_)
                if class_context.is_none() && function_context.is_none() =>
            {
                let range = stmt.range();
                for (inner, binding) in &conditional {
                    let inner_range = inner.range();
                    if inner_range.start() < range.start()
                        || inner_range.end() > range.end()
                        || decided.iter().any(|live| std::ptr::eq(*live, *inner))
                    {
                        continue;
                    }
                    let first = out.len();
                    collect_owners_from_statements(
                        file,
                        source,
                        std::slice::from_ref(*inner),
                        None,
                        None,
                        owner_context.imports,
                        module_constants,
                        out,
                    );
                    mark_conditional(&mut out[first..], binding);
                }
            }
            Stmt::FunctionDef(function) => {
                push_function_owner(stmt, owner_context, out);
                if let Some(parent) = function_context {
                    let reading = body_calls_nested_def(source, statements, &function.name);
                    let (parent_chain_called, parent_result_discarded) =
                        enclosing_chain_reading(out, file, parent);
                    if let Some(owner) = out.last_mut() {
                        owner.qualified_name = format!("{parent}.{}", function.name);
                        owner.owner_kind = Some(OwnerKind::Function);
                        owner.nested_called_by_parent = reading.called && parent_chain_called;
                        owner.nested_result_discarded =
                            reading.result_discarded || parent_result_discarded;
                        owner.nested_returned_by_parent = !reading.called
                            && !reading.rebinds
                            && enclosing_returns_nested_name(
                                statements,
                                &function.name,
                                &sibling_nested_names(statements, &function.name),
                            );
                    }
                }
                let parent_qualified = out
                    .last()
                    .map(|owner| owner.qualified_name.clone())
                    .unwrap_or_default();
                collect_owners_from_statements(
                    file,
                    source,
                    &function.body,
                    class_context,
                    Some(parent_qualified.as_str()),
                    file_imports,
                    module_constants,
                    out,
                );
            }
            Stmt::AsyncFunctionDef(function) => {
                push_function_owner(stmt, owner_context, out);
                if let Some(parent) = function_context {
                    let reading = body_calls_nested_def(source, statements, &function.name);
                    let (parent_chain_called, parent_result_discarded) =
                        enclosing_chain_reading(out, file, parent);
                    if let Some(owner) = out.last_mut() {
                        owner.qualified_name = format!("{parent}.{}", function.name);
                        owner.owner_kind = Some(OwnerKind::Function);
                        owner.nested_called_by_parent = reading.called && parent_chain_called;
                        owner.nested_result_discarded =
                            reading.result_discarded || parent_result_discarded;
                        owner.nested_returned_by_parent = !reading.called
                            && !reading.rebinds
                            && enclosing_returns_nested_name(
                                statements,
                                &function.name,
                                &sibling_nested_names(statements, &function.name),
                            );
                    }
                }
                let parent_qualified = out
                    .last()
                    .map(|owner| owner.qualified_name.clone())
                    .unwrap_or_default();
                collect_owners_from_statements(
                    file,
                    source,
                    &function.body,
                    class_context,
                    Some(parent_qualified.as_str()),
                    file_imports,
                    module_constants,
                    out,
                );
            }
            Stmt::ClassDef(class) => {
                let class_path = class_context.map_or_else(
                    || class.name.to_string(),
                    |outer| format!("{outer}.{}", class.name),
                );
                let first = out.len();
                collect_owners_from_statements(
                    file,
                    source,
                    &class.body,
                    Some(class_path.as_str()),
                    None,
                    file_imports,
                    module_constants,
                    out,
                );
                // A method under a block of the class body is an owner
                // too, or a test of any other method would credit it (#21803).
                let conditional = conditional_methods(&class.body, source);
                for definition in &conditional.nested {
                    collect_owners_from_statements(
                        file,
                        source,
                        std::slice::from_ref(*definition),
                        Some(class_path.as_str()),
                        None,
                        file_imports,
                        module_constants,
                        out,
                    );
                }
                for definition in class
                    .body
                    .iter()
                    .chain(conditional.nested.iter().copied())
                    .filter(|definition| conditional.marks(definition))
                {
                    let lines = line_for_range_start(source, definition.range())
                        ..=line_for_range_end(source, definition.range());
                    for owner in &mut out[first..] {
                        if lines.contains(&owner.start_line) {
                            let facts = &mut owner.class_facts;
                            facts.other_branch_defines |= conditional.may_be_replaced(definition);
                            facts.replaced_in_class |= conditional.is_replaced(definition);
                            if conditional.may_be_skipped(definition) {
                                facts.definition_may_be_skipped = true;
                                facts.another_source_may_supply |= another_source_may_supply(
                                    class,
                                    &owner.name,
                                    conditional.may_be_absent(definition),
                                    source,
                                );
                            }
                        }
                    }
                }
                // Class-level facts a dunder binding relies on (#9421): a class
                // with decorators, a metaclass, odd body statements or a second
                // definition of the same path may run another method than the
                // one the owner names.
                let duplicate = out[..first]
                    .iter()
                    .any(|owner| owner.class_path == class_path && owner.file == file);
                let plain = !duplicate
                    && class.decorator_list.is_empty()
                    && class.keywords.is_empty()
                    && class_body_is_plain(&class.body);
                let no_bases = class.bases.is_empty();
                for owner in out
                    .iter_mut()
                    .filter(|owner| owner.class_path == class_path && owner.file == file)
                {
                    owner.class_facts.plain = plain;
                    owner.class_facts.no_bases = no_bases;
                    if owner.class_facts.constructs_own_class
                        && !super::module_callees::scope_binds_once(&class.body, &owner.name)
                    {
                        owner.class_facts.constructs_own_class = false;
                    }
                    // A class-scope assignment, `del` or import of the name
                    // beside its `def` (`make = Rival`) replaces it: no
                    // factory for the repair-placement reader (#18811).
                    if owner.class_facts.constructs_own_class_on_every_path
                        && !super::module_constants::scope_binds_once(&class.body, &owner.name)
                    {
                        owner.class_facts.constructs_own_class_on_every_path = false;
                    }
                }
                out.push(owner_from_class(
                    PythonOwnerContext {
                        file,
                        source,
                        class_context,
                        nested_in_function: function_context.is_some(),
                        imports: file_imports,
                        module_constants,
                    },
                    class.name.as_str(),
                    class.range,
                    &class.decorator_list,
                ));
            }
            _ => {}
        }
        // A top-level definition a later block may replace. It keeps its call
        // edges: it still runs where that block does not, and reach through
        // it is a weak relation that credits nothing.
        if let Some((_, binding)) = conditional
            .iter()
            .find(|(other, _)| std::ptr::eq(*other, stmt))
        {
            for owner in &mut out[first..] {
                owner.conditional = binding.clone();
            }
        }
    }
}

fn mark_conditional(owners: &mut [PythonOwner], binding: &ConditionalDefinition) {
    for owner in owners {
        owner.conditional = binding.clone();
        match binding {
            ConditionalDefinition::Unestablished { .. } => drop_call_edges(owner),
            ConditionalDefinition::Sole => drop_calls_out_of_the_definition(owner),
            _ => {}
        }
    }
}

fn push_function_owner(stmt: &Stmt, context: PythonOwnerContext<'_>, out: &mut Vec<PythonOwner>) {
    match stmt {
        Stmt::FunctionDef(function) => {
            let mut owner = owner_from_function(
                context,
                function.name.as_str(),
                function.range,
                &function.decorator_list,
                &function.args,
                &function.body,
                false,
            );
            owner.route_dict_annotation =
                owner.route_returns_body && bare_dict_annotation(function.returns.as_deref());
            owner.route_returns_body &= body_returning_annotation(function.returns.as_deref());
            out.push(owner);
        }
        Stmt::AsyncFunctionDef(function) => {
            let mut owner = owner_from_function(
                context,
                function.name.as_str(),
                function.range,
                &function.decorator_list,
                &function.args,
                &function.body,
                true,
            );
            owner.route_dict_annotation =
                owner.route_returns_body && bare_dict_annotation(function.returns.as_deref());
            owner.route_returns_body &= body_returning_annotation(function.returns.as_deref());
            out.push(owner);
        }
        _ => {}
    }
}

/// The innermost class of a dotted class path (`Inner` for `Outer.Inner`).
fn innermost_class(class_path: &str) -> &str {
    class_path.rsplit('.').next().unwrap_or(class_path)
}

#[derive(Clone, Copy)]
struct PythonOwnerContext<'a> {
    file: &'a Path,
    source: &'a SourceText<'a>,
    class_context: Option<&'a str>,
    nested_in_function: bool,
    imports: &'a super::shared_list::SharedList<PythonImport>,
    module_constants: &'a [PythonModuleConstant],
}

/// Whether the enclosing body returns only the nested def by bare name
/// (`return conv`, #21866): some path returns the target, no path returns a
/// sibling nested def, and no path returns another bare name (`return float`).
fn enclosing_returns_nested_name(
    body: &[Stmt],
    nested_name: &str,
    sibling_nested: &[String],
) -> bool {
    let mut returns_target = false;
    let mut returns_sibling = false;
    let mut returns_other_named_value = false;
    enclosing_own_scope_returns(body, &mut |value| {
        let Some(Expr::Name(name)) = value else {
            return;
        };
        if name.id.as_str() == nested_name {
            returns_target = true;
        } else if sibling_nested
            .iter()
            .any(|sibling| sibling == name.id.as_str())
        {
            returns_sibling = true;
        } else {
            returns_other_named_value = true;
        }
    });
    returns_target && !returns_sibling && !returns_other_named_value
}

fn sibling_nested_names(body: &[Stmt], nested_name: &str) -> Vec<String> {
    body.iter()
        .filter_map(|stmt| match stmt {
            Stmt::FunctionDef(function) if function.name.as_str() != nested_name => {
                Some(function.name.to_string())
            }
            Stmt::AsyncFunctionDef(function) if function.name.as_str() != nested_name => {
                Some(function.name.to_string())
            }
            _ => None,
        })
        .collect()
}

/// Each `return` in `stmts` and nested blocks, not entering nested defs.
fn enclosing_own_scope_returns(stmts: &[Stmt], visit: &mut impl FnMut(Option<&Expr>)) {
    for stmt in stmts {
        if let Stmt::Return(ret) = stmt {
            visit(ret.value.as_deref());
        }
        let blocks: Vec<&[Stmt]> = match stmt {
            Stmt::If(stmt) => vec![&stmt.body, &stmt.orelse],
            Stmt::While(stmt) => vec![&stmt.body, &stmt.orelse],
            Stmt::For(stmt) => vec![&stmt.body, &stmt.orelse],
            Stmt::AsyncFor(stmt) => vec![&stmt.body, &stmt.orelse],
            Stmt::With(stmt) => vec![&stmt.body],
            Stmt::AsyncWith(stmt) => vec![&stmt.body],
            Stmt::Try(stmt) => {
                let mut blocks: Vec<&[Stmt]> = vec![&stmt.body, &stmt.orelse, &stmt.finalbody];
                for ast::ExceptHandler::ExceptHandler(handler) in &stmt.handlers {
                    blocks.push(&handler.body);
                }
                blocks
            }
            Stmt::Match(stmt) => stmt.cases.iter().map(|case| case.body.as_slice()).collect(),
            _ => Vec::new(),
        };
        for block in blocks {
            enclosing_own_scope_returns(block, visit);
        }
    }
}

/// Whether the statements that run when the enclosing function runs call the
/// nested def `name` by name (#12141). `statements` is the enclosing body. The
/// bodies of nested defs and classes, at any depth through `if`/`with`/`for`/
/// `try`/`match` blocks, and every `lambda` expression are excluded, so a call
/// from an unused sibling def, from the nested body itself, from a class body
/// or from a lambda is not an edge from the enclosing function (#12197).
/// What a nested declaration evaluates when it is defined (decorators, default
/// values, annotations, class bases) still runs and still counts. A spaced
/// call (`inner (n)`) counts. A body that rebinds the name (assignment,
/// walrus, `for`, `as`, `import`) or defines it more than once is fail-closed:
/// the call may reach a different binding. Returning or passing the def
/// without calling it is not a call.
fn body_calls_nested_def(source: &str, statements: &[Stmt], name: &str) -> NestedCallReading {
    let mut scan = DeferredRanges::default();
    collect_deferred_ranges(statements, name, &mut scan);
    if scan.definitions > 1 {
        return NestedCallReading::default();
    }
    super::module_constants::visit_exprs_in_statements(statements, &mut |expr| {
        if let Expr::Lambda(lambda) = expr {
            scan.lambdas.push(span(lambda.range));
        }
    });
    let executed = statements
        .iter()
        .map(|stmt| match stmt {
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {
                // Only what the declaration evaluates runs with the body.
                let mut eager = DeferredRanges::default();
                declaration_eager_ranges(stmt, &mut eager.eager);
                eager.lambdas.clone_from(&scan.lambdas);
                eager
                    .eager
                    .iter()
                    .map(|&(from, to)| {
                        text_without_ranges(source, from, to, &[], &[], &scan.lambdas)
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            _ => {
                let range = stmt.range();
                text_without_ranges(
                    source,
                    usize::from(range.start()),
                    usize::from(range.end()),
                    &scan.deferred,
                    &scan.eager,
                    &scan.lambdas,
                )
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let ident = |ch: char| ch == '_' || ch.is_alphanumeric();
    let mut calls = 0usize;
    let mut references = 0usize;
    let mut rebinds = false;
    for (idx, _) in executed.match_indices(name) {
        let end = idx + name.len();
        let bounded = super::static_limits::python_callee_start_has_boundary(&executed, idx)
            && executed[end..].chars().next().is_none_or(|ch| !ident(ch));
        if !bounded {
            continue;
        }
        let after = executed[end..].trim_start_matches([' ', '\t']);
        let before = executed[..idx].trim_end_matches([' ', '\t']);
        if after.starts_with('(') && super::related_tests::is_bare_call_site(&executed, idx) {
            calls += 1;
        } else if (after.starts_with('=') && !after.starts_with("=="))
            || after.starts_with(":=")
            || matches!(
                before.rsplit(char::is_whitespace).next(),
                Some("as" | "for" | "import")
            )
        {
            rebinds = true;
        } else {
            // `return inner`, `register(inner)`, `x = inner`, `@inner`: the
            // def escapes and a caller may run it later.
            references += 1;
        }
    }
    let called = calls > 0 && !rebinds;
    // The result is discarded only when every call is a statement of its own
    // (`inner()` on a line by itself, #12182) and the name is never referenced
    // any other way. A call whose value may be
    // returned, bound, passed or asserted leaves the result path open, so the
    // fact stays false and today's reading is kept.
    // A mention in a deferred region (a lambda, a sibling def, the nested body
    // itself) is blanked above, so count every bounded occurrence in the raw
    // text too: a deferred call may hand the result on.
    let result_discarded = called
        && references == 0
        && calls == discarded_statement_calls(statements, name)
        && calls == raw_name_uses(source, statements, name);
    NestedCallReading {
        called,
        rebinds,
        result_discarded,
    }
}

/// Bounded occurrences of `name` anywhere in the enclosing statements' source,
/// deferred regions included, other than the `def name` header itself.
fn raw_name_uses(source: &str, statements: &[Stmt], name: &str) -> usize {
    let ident = |ch: char| ch == '_' || ch.is_alphanumeric();
    let mut uses = 0usize;
    for stmt in statements {
        let range = stmt.range();
        let Some(text) = source.get(usize::from(range.start())..usize::from(range.end())) else {
            // Unreadable region: report enough uses to keep the fact false.
            return usize::MAX;
        };
        for (idx, _) in text.match_indices(name) {
            let end = idx + name.len();
            let before_ok = text[..idx].chars().next_back().is_none_or(|ch| !ident(ch));
            let after_ok = text[end..].chars().next().is_none_or(|ch| !ident(ch));
            if !(before_ok && after_ok) {
                continue;
            }
            let head = text[..idx].trim_end_matches([' ', '\t']);
            if head.ends_with("def") && !head[..head.len() - 3].ends_with(ident) {
                continue;
            }
            uses += 1;
        }
    }
    uses
}

/// What the enclosing body does with a nested def (#12141, #12182).
#[derive(Default)]
struct NestedCallReading {
    /// The statements that run with the enclosing body call the nested def.
    called: bool,
    /// The enclosing body rebinds the nested name before any call.
    rebinds: bool,
    /// Every such call is an expression statement, so the nested function's
    /// result reaches nothing the enclosing function returns or exposes.
    result_discarded: bool,
}

/// Statements of the form `name(...)` or `await name(...)` in the statements
/// that run with the body: through compound blocks, never into a nested def
/// or class.
fn discarded_statement_calls(statements: &[Stmt], name: &str) -> usize {
    let is_call_of_name = |expr: &Expr| -> bool {
        let call = match expr {
            Expr::Await(awaited) => awaited.value.as_ref(),
            other => other,
        };
        matches!(
            call,
            Expr::Call(call) if matches!(
                call.func.as_ref(),
                Expr::Name(func) if func.id.as_str() == name
            )
        )
    };
    let mut count = 0;
    for stmt in statements {
        match stmt {
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {}
            Stmt::Expr(expr) if is_call_of_name(&expr.value) => count += 1,
            _ => {
                for block in super::admission::nested_blocks(stmt) {
                    count += discarded_statement_calls(block, name);
                }
            }
        }
    }
    count
}

/// Byte ranges found while reading an enclosing body for a nested-def call.
#[derive(Default)]
struct DeferredRanges {
    /// Nested defs and classes: their text does not run with the body.
    deferred: Vec<(usize, usize)>,
    /// Inside a deferred declaration, what it evaluates when defined.
    eager: Vec<(usize, usize)>,
    /// `lambda` expressions: their bodies run only if something calls them.
    lambdas: Vec<(usize, usize)>,
    /// Defs named like the target, anywhere in the enclosing body's blocks.
    definitions: usize,
}

fn span(range: TextRange) -> (usize, usize) {
    (usize::from(range.start()), usize::from(range.end()))
}

fn collect_deferred_ranges(statements: &[Stmt], name: &str, scan: &mut DeferredRanges) {
    for stmt in statements {
        match stmt {
            Stmt::FunctionDef(function) => {
                scan.deferred.push(span(stmt.range()));
                declaration_eager_ranges(stmt, &mut scan.eager);
                if function.name.as_str() == name {
                    scan.definitions += 1;
                }
            }
            Stmt::AsyncFunctionDef(function) => {
                scan.deferred.push(span(stmt.range()));
                declaration_eager_ranges(stmt, &mut scan.eager);
                if function.name.as_str() == name {
                    scan.definitions += 1;
                }
            }
            Stmt::ClassDef(_) => {
                scan.deferred.push(span(stmt.range()));
                declaration_eager_ranges(stmt, &mut scan.eager);
            }
            _ => {
                for block in super::admission::nested_blocks(stmt) {
                    collect_deferred_ranges(block, name, scan);
                }
            }
        }
    }
}

/// The expressions a def or class evaluates when it is defined: decorators,
/// default values, return and argument annotations, class bases and keywords.
fn declaration_eager_ranges(stmt: &Stmt, out: &mut Vec<(usize, usize)>) {
    let mut push = |expr: &Expr| out.push(span(expr.range()));
    let arguments = |args: &ast::Arguments, push: &mut dyn FnMut(&Expr)| {
        for arg in args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
        {
            if let Some(default) = arg.default.as_deref() {
                push(default);
            }
            if let Some(annotation) = arg.def.annotation.as_deref() {
                push(annotation);
            }
        }
    };
    match stmt {
        Stmt::FunctionDef(function) => {
            function.decorator_list.iter().for_each(&mut push);
            arguments(&function.args, &mut push);
            function.returns.as_deref().into_iter().for_each(&mut push);
        }
        Stmt::AsyncFunctionDef(function) => {
            function.decorator_list.iter().for_each(&mut push);
            arguments(&function.args, &mut push);
            function.returns.as_deref().into_iter().for_each(&mut push);
        }
        Stmt::ClassDef(class) => {
            class.decorator_list.iter().for_each(&mut push);
            class.bases.iter().for_each(&mut push);
            class
                .keywords
                .iter()
                .for_each(|keyword| push(&keyword.value));
        }
        _ => {}
    }
}

/// The text of `[from, to)` with every byte inside a deferred or lambda range
/// blanked to a space (newlines kept so offsets and lines are stable), except
/// bytes inside an eager range, which a deferred declaration still evaluates.
/// Lambda ranges are blanked last, so a lambda in a default stays deferred.
fn text_without_ranges(
    source: &str,
    from: usize,
    to: usize,
    deferred: &[(usize, usize)],
    eager: &[(usize, usize)],
    lambdas: &[(usize, usize)],
) -> String {
    let from = from.min(source.len());
    let to = to.min(source.len());
    let original = source.get(from..to).unwrap_or_default().as_bytes();
    let mut bytes = original.to_vec();
    let blank = |bytes: &mut Vec<u8>, ranges: &[(usize, usize)]| {
        for &(start, end) in ranges {
            let start = start.saturating_sub(from).min(bytes.len());
            let end = end.saturating_sub(from).min(bytes.len());
            for byte in bytes.iter_mut().take(end).skip(start) {
                if *byte != b'\n' {
                    *byte = b' ';
                }
            }
        }
    };
    blank(&mut bytes, deferred);
    for &(start, end) in eager {
        let start = start.saturating_sub(from).min(bytes.len());
        let end = end.saturating_sub(from).min(bytes.len());
        if let (Some(dst), Some(src)) = (bytes.get_mut(start..end), original.get(start..end)) {
            dst.copy_from_slice(src);
        }
    }
    blank(&mut bytes, lambdas);
    String::from_utf8(bytes).unwrap_or_default()
}

/// Whether a memoization decorator keeps the decorated function's own
/// behavior. The decision keys on the canonical functools member the name
/// imports (so `from functools import cache as lru_cache` is still `cache`,
/// and `cached_property` is never transparent), not on the spelling:
/// `cache` bare only, `lru_cache` bare or with literal size/flag arguments
/// (`approx_band::lru_cache_arguments_are_size_literals`). A call-of-a-call
/// callee fails closed.
fn memoization_form_followable(decorator: &Expr, name: &str, imports: &[PythonImport]) -> bool {
    let member = super::static_limits::functools_memoization_member(name, imports);
    match decorator {
        Expr::Call(call) => {
            !matches!(call.func.as_ref(), Expr::Call(_))
                && member == Some("lru_cache")
                && super::approx_band::lru_cache_arguments_are_size_literals(call)
        }
        _ => super::approx_band::memoization_member_followable(member, false),
    }
}

fn owner_from_function(
    context: PythonOwnerContext<'_>,
    name: &str,
    range: TextRange,
    decorators: &[Expr],
    args: &ast::Arguments,
    body: &[Stmt],
    is_async: bool,
) -> PythonOwner {
    let decorator_names = decorator_names(decorators);
    // Only bare `classmethod` / `staticmethod` / `property` names, imported
    // `functools` memoization decorators and a bare same-file wrapper that
    // forwards the call unchanged (`forwarding_decorator.rs`) are known to run
    // the decorated function; any other decorator (unreadable, attribute,
    // unrecognized call form) may not call it, so it yields no helper edges
    // (#19076).
    let decorator_transparent = |decorator: &Expr| -> bool {
        let Some(name) = expr_full_name(decorator) else {
            return false;
        };
        if matches!(decorator, Expr::Name(_))
            && matches!(name.as_str(), "classmethod" | "staticmethod" | "property")
        {
            return true;
        }
        // The import read ignores later rebinding (`cache = fake`,
        // `functools = Fake()`, `functools.cache = fake`), so the spelling's
        // leading name must be bound exactly once and no later segment
        // assigned as an attribute in the module.
        // Only module-level, non-nested owners: the module-scope binding
        // check cannot see a class-scope `def cache` or a parameter named
        // `cache`, so a method or nested def stays opaque.
        if context.class_context.is_none()
            && !context.nested_in_function
            && super::static_limits::has_explicit_functools_memoization_provenance(
                &name,
                context.imports,
            )
            && memoization_form_followable(decorator, &name, context.imports)
            && super::forwarding_decorator::module_name_bound_once(&name, context.source)
        {
            return true;
        }
        matches!(decorator, Expr::Name(_))
            && super::forwarding_decorator::is_forwarding_decorator_in(
                &name,
                context.class_context.is_some(),
                context.source,
            )
    };
    let transparent_decorators = decorators.iter().all(decorator_transparent);
    // The first decorator the adapter cannot follow, for the
    // `decorator_indirection` limit naming it (#19076).
    let opaque_decorator = decorators
        .iter()
        .find(|decorator| !decorator_transparent(decorator))
        .map(|decorator| expr_full_name(decorator).unwrap_or_else(|| "<unreadable>".to_string()));
    // A click command's decorators build a command that runs this body when
    // invoked, so a helper it calls is reached through the command (#9226).
    let click_command = !is_async
        && decorator_names.len() == decorators.len()
        && super::cli_runner::stdlib_click_alias(context.imports).is_some_and(|alias| {
            decorator_names.iter().any(|decorator| {
                super::cli_runner::is_click_decorator_name(decorator, &alias)
                    && super::cli_runner::alias_decorator_is(
                        decorator,
                        &alias,
                        &["command", "group"],
                    )
            }) && decorator_names
                .iter()
                .all(|decorator| super::cli_runner::is_click_decorator_name(decorator, &alias))
        });
    // A decorator whose name cannot be read still wraps the call.
    let binding_only = decorator_names.len() == decorators.len()
        && decorator_names
            .iter()
            .all(|decorator| matches!(decorator.as_str(), "classmethod" | "staticmethod"));
    let owner_kind = if context.class_context.is_some()
        && decorator_names.iter().any(|decorator| {
            decorator.ends_with("classmethod") || decorator.ends_with("staticmethod")
        }) {
        OwnerKind::ClassMethod
    } else if context.class_context.is_some() {
        OwnerKind::Method
    } else {
        OwnerKind::Function
    };
    let qualified_name = context
        .class_context
        .map(|class| format!("{}.{name}", innermost_class(class)))
        .unwrap_or_else(|| name.to_string());
    let route_paths = collect_static_route_paths(context.source, decorators);
    // Counted on the decorator expressions here, before `async_def` joins
    // the recorded decorator names below.
    let routed_handler = !route_paths.is_empty() && decorators.len() == route_paths.len();
    let route_returns_body = !route_paths.is_empty()
        && route_returns_body(decorators, body)
        && !super::module_constants::mentions_identifier(
            &text_for_range(context.source, range),
            "yield",
        );
    let route_methods = collect_static_route_methods(context.source, decorators);
    let route_receivers = collect_static_route_receivers(context.source, decorators);
    let dynamic_route_decorators = collect_dynamic_route_decorators(context.source, decorators);
    let unplain_decorators = called_decorator_names(decorators);
    let decorator_lines = decorators
        .first()
        .zip(decorators.last())
        .map(|(first, last)| {
            (
                line_for_range_start(context.source, first.range()),
                line_for_range_end(context.source, last.range()),
            )
        });
    // Read before `decorators` becomes the recorded names below.
    let classmethod_only =
        matches!(decorators, [Expr::Name(name)] if name.id.as_str() == "classmethod");
    let mut decorators = decorator_names;
    if is_async {
        decorators.push("async_def".to_string());
    }
    let parameters = function_parameters(context.source, args);
    let term_facts = super::term_activation::term_facts(
        context.source,
        body,
        &parameters,
        &text_for_range(context.source, range),
        !decorators.is_empty() || is_async,
        binding_only,
    )
    .with_forwards_to(
        decorators
            .is_empty()
            .then(|| super::term_activation::forwarded_call(args, body))
            .flatten(),
    )
    .with_calls_own_name(super::module_callees::calls_own_name(
        &text_for_range(context.source, range),
        name,
    ))
    .with_calls_opaque_attribute(super::module_callees::calls_opaque_attribute(
        body,
        args,
        &parameters,
    ));
    let (same_class_callees, mut same_class_dispatch) =
        super::same_class_callees::same_class_callees_from_body(
            body,
            super::same_class_callees::method_receiver_name(&parameters, &decorators),
            super::same_class_callees::receiver_is_instance(&decorators),
            &parameters
                .iter()
                .map(|parameter| parameter.name.as_str())
                .collect::<Vec<_>>(),
        );
    // #18358: a parameter or local named `getattr` is not the builtin. A module
    // binding of the name is refused for the whole file after extraction.
    // A walrus that rebinds `getattr` or the receiver is refused from the
    // syntax tree as well (#21643).
    let dispatch_receiver =
        super::same_class_callees::method_receiver_name(&parameters, &decorators);
    if !same_class_dispatch.is_empty()
        && (super::module_constants::closure_owner_may_bind(
            args,
            body,
            &text_for_range(context.source, range),
            "getattr",
        ) || super::same_class_callees::walrus_binds(body, "getattr")
            || dispatch_receiver
                .is_some_and(|receiver| super::same_class_callees::walrus_binds(body, receiver)))
    {
        same_class_dispatch.clear();
    }
    // A handler whose every decorator is a static route decorator is called
    // by the framework when its route is requested, so a helper it calls is
    // reached through the handler (#14150), like a click command through its
    // invocation. Any other decorator may wrap or replace the call.
    // A routed handler runs its body per request. A call in a parameter
    // default runs when the module is defined, not per request, so the
    // route-helper relation reads the body only (#14150).
    let callee_text = if routed_handler {
        body.first().zip(body.last()).map_or_else(
            || text_for_range(context.source, range),
            |(first, last)| {
                text_for_range(
                    context.source,
                    TextRange::new(first.range().start(), last.range().end()),
                )
            },
        )
    } else {
        text_for_range(context.source, range)
    };
    let (module_callees, opaque_callees) =
        if transparent_decorators || click_command || routed_handler {
            (
                super::module_callees::bare_callees(&callee_text, &parameters),
                Vec::new(),
            )
        } else {
            (
                Vec::new(),
                super::module_callees::bare_callees(&callee_text, &parameters),
            )
        };
    let module_attribute_callees = if transparent_decorators || click_command || routed_handler {
        super::module_callees::attribute_callees(&callee_text, &parameters)
    } else {
        Vec::new()
    };
    // `module_callees` keeps its over-approximation for the relations that
    // already read it. The route-helper relation claims the handler calls the
    // helper itself, so it reads the handler's own scope only (#14150 review),
    // and so does the dunder limit on a module helper (#19921). The calls it
    // awaits are kept beside the calls: a coroutine function's body runs only
    // through an awaited call (#15882 review). A handler that some other
    // decorator may wrap records neither, because the request may never run
    // its body.
    let (route_scope_callees, route_scope_awaited_callees) =
        if routed_handler || route_paths.is_empty() {
            let calls = super::module_callees::own_scope_callees(context.source, body, &parameters);
            (calls.callees, calls.awaited)
        } else {
            (Vec::new(), Vec::new())
        };
    let value_refs = super::module_callees::own_scope_value_refs(
        body,
        args,
        context.class_context.and_then(|_| {
            super::same_class_callees::method_receiver_name(&parameters, &decorators)
        }),
    );
    let alias_callees = if transparent_decorators || click_command || routed_handler {
        super::module_callees::own_scope_alias_calls(body, &parameters)
    } else {
        Vec::new()
    };
    // A routed handler is followed only through its module's own binding of
    // the helper (#14150), so it records none.
    let local_import_callees = if (transparent_decorators || click_command) && !routed_handler {
        super::module_callees::own_scope_import_callees(context.file, args, body)
    } else {
        Vec::new()
    };
    let may_yield = term_facts.may_yield();
    let constructs_own_class = context.class_context.is_some()
        && classmethod_only
        && super::owner_method_result::constructs_own_class(args, body, is_async, may_yield);
    // The repair-placement reader needs more than `constructs_own_class`: a
    // body that can run off its end hands back `None` on that path, so it is
    // no factory for a receiver the repair card names (#18811).
    let constructs_own_class_on_every_path =
        constructs_own_class && matches!(body.last(), Some(Stmt::Return(_)));
    PythonOwner {
        name: name.to_string(),
        qualified_name,
        file: context.file.to_path_buf(),
        start_line: line_for_range_start(context.source, range),
        end_line: line_for_range_end(context.source, range),
        owner_kind: Some(owner_kind),
        decorators,
        imports: context.imports.clone(),
        cli_receiver_names: collect_static_cli_receiver_names(context.source, context.imports),
        route_paths,
        route_methods,
        route_receivers,
        dynamic_route_decorators,
        unplain_decorators,
        decorator_lines,
        parameters,
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: constants_visible_in_function(
            context.module_constants,
            args,
            body,
            &text_for_range(context.source, range),
        ),
        same_class_callees,
        same_class_dispatch,
        module_callees,
        opaque_callees,
        opaque_decorator,
        route_scope_callees,
        route_scope_awaited_callees,
        value_refs,
        alias_callees,
        local_import_callees,
        module_attribute_callees,
        class_path: context.class_context.unwrap_or_default().to_string(),
        term_facts,
        class_facts: super::related_tests::PythonClassFacts {
            direct_statements: direct_expression_statements(context.source, body),
            direct_class_return: direct_class_return(body),
            constructs_own_class,
            constructs_own_class_on_every_path,
            super_callees: super::same_class_callees::super_callees_from_body(body),
            returns_only_class: if context.class_context.is_none() {
                super::owner_method_result::returns_only_class(
                    args,
                    body,
                    is_async,
                    may_yield,
                    &text_for_range(context.source, range),
                )
            } else {
                None
            },
            bound_names: super::module_constants::closure_owner_scope_names(
                args,
                body,
                &text_for_range(context.source, range),
            ),
            ..Default::default()
        },
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    }
}

/// The bare class constructed by a function with no statements beyond an
/// optional docstring and `return Class(...)`. Any other body or return shape
/// is unknown rather than evidence that the function returns that class.
fn direct_class_return(body: &[Stmt]) -> Option<String> {
    let body = match body {
        [Stmt::Expr(docstring), rest @ ..]
            if matches!(docstring.value.as_ref(), Expr::Constant(_)) && !rest.is_empty() =>
        {
            rest
        }
        all => all,
    };
    let [Stmt::Return(returned)] = body else {
        return None;
    };
    let Some(Expr::Call(call)) = returned.value.as_deref() else {
        return None;
    };
    match call.func.as_ref() {
        Expr::Name(name) => Some(name.id.to_string()),
        _ => None,
    }
}

/// The trimmed text of each single-line expression statement written directly
/// in a function body (not under an `if`, `try`, loop or `with`), so a changed
/// line can be told apart from a guarded one (#9421).
fn direct_expression_statements(source: &SourceText<'_>, body: &[Stmt]) -> Vec<String> {
    body.iter()
        .filter_map(|stmt| match stmt {
            Stmt::Expr(expr) => Some(text_for_range(source, expr.range)),
            Stmt::Assign(assign) => Some(text_for_range(source, assign.range)),
            Stmt::AugAssign(assign) => Some(text_for_range(source, assign.range)),
            _ => None,
        })
        .map(|text| text.trim().to_string())
        .filter(|text| !text.contains('\n'))
        .collect()
}

/// Whether the class body holds only method definitions, a docstring, `pass`
/// and plain non-dunder attributes, so no dunder is assigned, regenerated or
/// defined conditionally in it.
fn class_body_is_plain(body: &[Stmt]) -> bool {
    body.iter().all(|stmt| match stmt {
        Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::Pass(_) | Stmt::ClassDef(_) => {
            true
        }
        Stmt::Expr(expr) => matches!(expr.value.as_ref(), Expr::Constant(_)),
        Stmt::Assign(assign) => assign
            .targets
            .iter()
            .all(|target| matches!(target, Expr::Name(name) if !name.id.as_str().starts_with("__"))),
        Stmt::AnnAssign(assign) => {
            matches!(assign.target.as_ref(), Expr::Name(name) if !name.id.as_str().starts_with("__"))
        }
        _ => false,
    })
}

/// Declared parameters in binding order: positional-only, then regular, then
/// keyword-only. `*args` / `**kwargs` are not bindable names and are omitted.
fn function_parameters(source: &str, args: &ast::Arguments) -> Vec<PythonParameter> {
    let parameter =
        |arg: &ast::ArgWithDefault, keyword_only: bool, positional_only: bool| PythonParameter {
            name: arg.def.arg.to_string(),
            default: arg
                .default
                .as_ref()
                .map(|default| text_for_range(source, default.range()).trim().to_string()),
            keyword_only,
            positional_only,
        };
    args.posonlyargs
        .iter()
        .map(|arg| parameter(arg, false, true))
        .chain(args.args.iter().map(|arg| parameter(arg, false, false)))
        .chain(
            args.kwonlyargs
                .iter()
                .map(|arg| parameter(arg, true, false)),
        )
        .collect()
}

fn owner_from_class(
    context: PythonOwnerContext<'_>,
    name: &str,
    range: TextRange,
    decorators: &[Expr],
) -> PythonOwner {
    let qualified_name = context
        .class_context
        .map(|class| format!("{}.{name}", innermost_class(class)))
        .unwrap_or_else(|| name.to_string());
    PythonOwner {
        name: name.to_string(),
        qualified_name,
        file: context.file.to_path_buf(),
        start_line: line_for_range_start(context.source, range),
        end_line: line_for_range_end(context.source, range),
        owner_kind: None,
        decorators: decorator_names(decorators),
        imports: context.imports.clone(),
        cli_receiver_names: collect_static_cli_receiver_names(context.source, context.imports),
        route_paths: collect_static_route_paths(context.source, decorators),
        route_methods: collect_static_route_methods(context.source, decorators),
        route_receivers: collect_static_route_receivers(context.source, decorators),
        dynamic_route_decorators: collect_dynamic_route_decorators(context.source, decorators),
        unplain_decorators: called_decorator_names(decorators),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    }
}

pub(super) fn module_owner(
    file: &Path,
    source: &SourceText<'_>,
    range: TextRange,
    file_imports: &super::shared_list::SharedList<PythonImport>,
) -> PythonOwner {
    PythonOwner {
        name: "<module>".to_string(),
        qualified_name: "<module>".to_string(),
        file: file.to_path_buf(),
        start_line: line_for_range_start(source, range),
        end_line: line_for_range_end(source, range),
        owner_kind: Some(OwnerKind::ModuleFunction),
        decorators: Vec::new(),
        imports: file_imports.clone(),
        cli_receiver_names: collect_static_cli_receiver_names(source, file_imports),
        route_paths: Vec::new(),
        route_methods: Vec::new(),
        route_receivers: Vec::new(),
        dynamic_route_decorators: Vec::new(),
        unplain_decorators: Vec::new(),
        decorator_lines: None,
        parameters: Vec::new(),
        reexport_modules: Vec::new(),
        class_reexport_modules: Vec::new(),
        importing_modules: Vec::new(),
        star_exported: false,
        ambiguous_src_modules: Vec::new(),
        test_local_shadows: Vec::new(),
        rival_definition_modules: Default::default(),
        used_otherwise: false,
        method_named_elsewhere: None,
        used_beyond_raises: false,
        test_file_reach: None,
        module_constants: Vec::new(),
        same_class_callees: Vec::new(),
        same_class_dispatch: Vec::new(),
        module_callees: Vec::new(),
        opaque_callees: Vec::new(),
        opaque_decorator: None,
        route_scope_callees: Vec::new(),
        route_scope_awaited_callees: Vec::new(),
        value_refs: Vec::new(),
        alias_callees: Vec::new(),
        local_import_callees: Vec::new(),
        module_attribute_callees: Vec::new(),
        class_path: String::new(),
        term_facts: Default::default(),
        class_facts: Default::default(),
        foreign_writes: Default::default(),
        version_conditional: false,
        conditional: Default::default(),
        cli_subcommand: None,
        nested_called_by_parent: false,
        nested_result_discarded: false,
        nested_returned_by_parent: false,
        trusted_stdlib_click_alias: false,
        route_returns_body: false,
        route_dispatch_ambiguous: false,
        route_dict_annotation: false,
        route_app_aliases: Vec::new(),
        pydantic_validator: false,
        generated_machine_reach: Vec::new(),
        returned_by_decorators: Vec::new(),
    }
}

#[cfg(test)]
pub(super) fn extract_tests(file: &Path, source: &str) -> Vec<PythonTest> {
    extract_source_facts(file, source).tests
}

/// Whether a sibling class lists `class_name` among its bases.
pub(super) fn class_is_listed_as_base(statements: &[Stmt], class_name: &str) -> bool {
    statements.iter().any(|stmt| {
        let Stmt::ClassDef(other) = stmt else {
            return false;
        };
        other.name.as_str() != class_name
            && other.bases.iter().any(|base| match base {
                Expr::Name(name) => name.id.as_str() == class_name,
                Expr::Attribute(attribute) => attribute.attr.as_str() == class_name,
                _ => false,
            })
    })
}

/// Class definitions execute their bodies during import, including ordinary
/// helpers pytest never collects. Function bodies are deferred until called.
pub(super) fn module_case_ids_unresolved(
    file: &Path,
    statements: &[Stmt],
    scope: ParametrizeScope<'_>,
) -> bool {
    let mut imports = scope.imports.to_vec();
    // A chosen suite shares its enclosing namespace. Visit it in source
    // order, including imports used by later decorators in that namespace.
    let mut pending: Vec<_> = statements.iter().rev().collect();
    while let Some(stmt) = pending.pop() {
        if let Stmt::If(branch) = stmt {
            if let Expr::Constant(constant) = branch.test.as_ref()
                && let Constant::Bool(taken) = constant.value
            {
                let suite = if taken { &branch.body } else { &branch.orelse };
                pending.extend(suite.iter().rev());
            }
            continue;
        }
        let current = ParametrizeScope {
            imports: &imports,
            ..scope
        };
        let decorators = match stmt {
            Stmt::FunctionDef(function) => &function.decorator_list,
            Stmt::AsyncFunctionDef(function) => &function.decorator_list,
            Stmt::ClassDef(class) => &class.decorator_list,
            _ => {
                apply_definition_import(file, stmt, &mut imports);
                continue;
            }
        };
        if super::parametrize::unresolved_case_id(decorators, current) {
            return true;
        }
        if let Stmt::ClassDef(class) = stmt {
            let names = super::module_constants::class_scope_names(&class.body);
            let class_scope = ParametrizeScope {
                class_names: names.as_deref().unwrap_or_default(),
                class_opaque: names.is_none(),
                ..current
            };
            if module_case_ids_unresolved(file, &class.body, class_scope) {
                return true;
            }
        }
        apply_definition_import(file, stmt, &mut imports);
    }
    false
}

/// Python decorators and method bodies use different binding scopes.
#[derive(Clone, Copy)]
pub(super) struct TestImportContext<'a> {
    pub(super) body: &'a [PythonImport],
    pub(super) definition: &'a [PythonImport],
    /// The module's never-rebound `NAME = <value>` bindings a parametrize
    /// decorator may name (#10685).
    pub(super) module_values: &'a PythonModuleNames<'a>,
    /// Top-level module statements for module `CASES` parametrize reads (#21909).
    pub(super) module_statements: &'a [Stmt],
    pub(super) admission: &'a PythonAdmissionContext,
    pub(super) standard_unittest_root: Option<&'static str>,
    /// The stock TestCase root when no class statement can replace the bound
    /// `assertAlmostEqual` (RIPR-SPEC-0238 rule 12). Wider than
    /// `standard_unittest_root`, which also excludes hooks and helpers.
    pub(super) almost_unittest_root: Option<&'static str>,
    /// Another local class lists this one as a base, so a subclass may replace
    /// its setup hooks.
    pub(super) subclassed: bool,
    /// The class names `IsolatedAsyncioTestCase` as a direct base, so
    /// unittest also runs its `asyncSetUp` hook before each test.
    pub(super) async_case: bool,
    /// Set for the second read of a module's top level that collects only the
    /// classes an imported base may make a unittest case
    /// (`project_case_bases.rs`).
    pub(super) assumed: Option<&'a super::project_case_bases::AssumedCases>,
}

/// `@unittest.skip(...)`, `skipIf(...)` and `skipUnless(...)` decide whether
/// the test runs (test activation reads that), not how its receiver binds,
/// so they leave rule 12 intact. `expectedFailure` inverts the outcome and
/// any other decorator may wrap the method, so both still withhold (#7567).
fn receiver_neutral_skip(context: TestImportContext<'_>, decorator: &Expr) -> bool {
    let Expr::Call(call) = decorator else {
        return false;
    };
    let Expr::Attribute(attribute) = call.func.as_ref() else {
        return false;
    };
    matches!(attribute.attr.as_str(), "skip" | "skipIf" | "skipUnless")
        && matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "unittest")
        && context.module_values.holds("unittest")
        && context.definition.iter().any(|import| {
            import.source_module.is_empty()
                && import.imported == "unittest"
                && import.alias == "unittest"
        })
}

/// The spelling `cls` is a valid instance parameter. A classmethod or
/// staticmethod cannot obtain TestCase's bound assertion through it or super().
fn almost_receiver<'a>(
    context: TestImportContext<'_>,
    function: &'a ast::StmtFunctionDef,
    source: &SourceText<'_>,
) -> Option<&'a str> {
    let root = context.almost_unittest_root?;
    let text = source.get(std::ops::Range::<usize>::from(function.range))?;
    if !context.module_values.holds(root)
        || context.subclassed
        || !function
            .decorator_list
            .iter()
            .all(|decorator| receiver_neutral_skip(context, decorator))
        || !text.contains("assertAlmostEqual")
        || context.module_values.binds("super")
    {
        return None;
    }
    let mut positional = function.args.posonlyargs.iter().chain(&function.args.args);
    let receiver = positional.next()?.def.arg.as_str();
    if !matches!(receiver, "self" | "cls")
        || positional.next().is_some()
        || !function.args.kwonlyargs.is_empty()
        || function.args.vararg.is_some()
        || function.args.kwarg.is_some()
    {
        return None;
    }
    let bindings = super::module_constants::body_bound_names(&function.body)?;
    if bindings
        .iter()
        .any(|name| name == receiver || name == "super")
        || (text.contains(":=")
            && [receiver, "super"]
                .iter()
                .any(|name| super::module_callees::own_scope_binds(&function.body, name)))
        || super::module_constants::assigned_attribute_names(&function.body)
            .iter()
            .any(|name| {
                matches!(
                    name.as_str(),
                    "assertAlmostEqual" | "fail" | "failureException" | "__class__"
                )
            })
    {
        return None;
    }
    Some(receiver)
}

/// Preserve each assertion's native byte position inside the exact test slice.
/// Assertions after an early exit the body is known to take are not read
/// (#18853); that exit is returned when it hides an assertion (#19498).
fn test_assertions(
    statements: &[Stmt],
    exit_scope: &super::oracles::taken_exit::ExitScope<'_>,
    source: &SourceText<'_>,
    test_range: TextRange,
    standard_unittest_list: bool,
    almost_receiver: Option<&str>,
) -> (
    Vec<super::PythonAssertion>,
    Option<super::oracles::taken_exit::TakenExit>,
) {
    let live = super::oracles::taken_exit::live_statements(statements, exit_scope);
    let mut assertions =
        collect_assertions_from_statements(&live, source, standard_unittest_list, almost_receiver);
    let taken_exit = match &live {
        std::borrow::Cow::Owned(_)
            if collect_assertions_from_statements(
                statements,
                source,
                standard_unittest_list,
                almost_receiver,
            )
            .len()
                > assertions.len() =>
        {
            super::oracles::taken_exit::taken_exit(statements, exit_scope)
        }
        _ => None,
    };
    for assertion in &mut assertions {
        assertion.source_range = assertion.source_range.and_then(|range| {
            (range.start() >= test_range.start() && range.end() <= test_range.end()).then(|| {
                TextRange::new(
                    range.start() - test_range.start(),
                    range.end() - test_range.start(),
                )
            })
        });
        assertion.observed_operands.retain_mut(|(_, range)| {
            if range.start() < test_range.start() || range.end() > test_range.end() {
                return false;
            }
            *range = TextRange::new(
                range.start() - test_range.start(),
                range.end() - test_range.start(),
            );
            true
        });
    }
    (assertions, taken_exit)
}

/// Follow the default pytest `python_functions` and unittest
/// `TestLoader.testMethodPrefix`: both use `test`, not `test_`.
/// Custom collection prefixes and hooks are not resolved here.
pub(super) fn collect_tests_from_statements(
    file: &Path,
    source: &SourceText<'_>,
    statements: &[Stmt],
    class_context: Option<&str>,
    in_unittest_class: bool,
    import_context: TestImportContext<'_>,
    out: &mut Vec<PythonTest>,
) {
    let imports = import_context.body;
    let admission = import_context.admission;
    let mut definition_imports = import_context.definition.to_vec();
    // A decorator in a class body looks a name up there before the module.
    let class_names = if class_context.is_some() {
        super::module_constants::class_scope_names(statements)
    } else {
        Some(Vec::new())
    };
    let base_parametrize_scope = ParametrizeScope {
        imports: &[],
        module_values: import_context.module_values,
        class_names: class_names.as_deref().unwrap_or_default(),
        class_opaque: class_names.is_none(),
        module_source: Some(source),
        module_statements: Some(import_context.module_statements),
    };
    let local_classes = LocalTestClasses::of(
        file,
        source,
        statements,
        import_context.definition,
        base_parametrize_scope,
        import_context.assumed,
    );
    let setup_receivers = if class_context.is_some() {
        super::setup_receivers::setup_receivers(
            source,
            statements,
            import_context.subclassed,
            in_unittest_class,
            import_context.async_case,
        )
    } else {
        Vec::new()
    };
    let later_bindings = super::test_activation::LaterBindings::of(statements);
    // A class another class of the file subclasses, or a mixin read for its
    // consumer, may have its attributes rebound by the subclass.
    let exit_class_body =
        (class_context.is_some() && !import_context.subclassed).then_some(statements);
    for (index, stmt) in statements.iter().enumerate() {
        if let Some(previous) = index.checked_sub(1) {
            apply_definition_import(file, &statements[previous], &mut definition_imports);
        }
        if import_context.assumed.is_some_and(|assumed| {
            !matches!(stmt, Stmt::ClassDef(class) if assumed.classes.contains(class.name.as_str()))
        }) {
            continue;
        }
        let first_pushed = out.len();
        match stmt {
            Stmt::FunctionDef(function) if function.name.as_str().starts_with("test") => {
                let framework = if in_unittest_class {
                    PythonFramework::Unittest
                } else {
                    PythonFramework::Pytest
                };
                let name = function.name.to_string();
                let generated_inputs = super::hypothesis::given_parameter_names(
                    &function.args,
                    &function.decorator_list,
                    &definition_imports,
                );
                let parametrize_scope = ParametrizeScope {
                    imports: &definition_imports,
                    ..base_parametrize_scope
                };
                let direct_parametrized = if framework == PythonFramework::Pytest {
                    super::parametrize::direct_argnames(&function.decorator_list, parametrize_scope)
                } else {
                    Vec::new()
                };
                let unsettled_indirect = if framework == PythonFramework::Pytest {
                    super::parametrize::unsettled_indirect_argnames(
                        &function.decorator_list,
                        parametrize_scope,
                    )
                } else {
                    Vec::new()
                };
                let parametrize_argnames = if framework == PythonFramework::Pytest {
                    super::parametrize::parametrize_argnames(
                        &function.decorator_list,
                        parametrize_scope,
                    )
                } else {
                    Vec::new()
                };
                let parametrized_constructions = if framework == PythonFramework::Pytest {
                    super::parametrize::parametrized_constructions(
                        &function.decorator_list,
                        &function.body,
                        parametrize_scope,
                    )
                } else {
                    Vec::new()
                };
                let parametrized_unread = super::parametrize::parametrized_unread(
                    &function.decorator_list,
                    &direct_parametrized,
                    parametrize_scope,
                );
                let fixtures: Vec<String> = fixture_parameter_names(&function.args, framework)
                    .into_iter()
                    .filter(|name| !generated_inputs.contains(name))
                    .collect();
                let exit_scope = super::oracles::taken_exit::ExitScope {
                    arguments: &function.args,
                    class_body: exit_class_body,
                    file,
                    source,
                };
                let (mut assertions, taken_exit) = test_assertions(
                    &function.body,
                    &exit_scope,
                    source,
                    function.range,
                    import_context.standard_unittest_root.is_some()
                        && super::oracles::unittest_list::eligible_method(
                            &function.args,
                            &function.decorator_list,
                        ),
                    almost_receiver(import_context, function, source),
                );
                // pytest does not parametrize unittest methods; Hypothesis
                // `@example` rows run only when settings still include
                // `Phase.explicit`.
                let pytest_cases = (framework == PythonFramework::Pytest)
                    .then(|| parametrize_cases(source, &function.decorator_list, parametrize_scope))
                    .flatten();
                let takes_parametrize_value = |name: &str| {
                    direct_parametrized.iter().any(|direct| direct == name)
                        && !unsettled_indirect.iter().any(|unsettled| unsettled == name)
                        && !generated_inputs.iter().any(|generated| generated == name)
                };
                let function_text = text_for_range(source, function.range);
                super::bool_oracle::settle_parametrized_names(
                    &mut assertions,
                    &function.body,
                    &function_text,
                    pytest_cases.as_ref(),
                    takes_parametrize_value,
                );
                // The function text is only read to settle a method receiver.
                if assertions.iter().any(|assertion| {
                    assertion
                        .bare_bool_call
                        .as_ref()
                        .is_some_and(|call| call.receiver.is_some())
                }) {
                    super::bool_oracle::settle_method_receivers(
                        &mut assertions,
                        &function.body,
                        &function.args,
                        function.range,
                        &function_text,
                    );
                }
                let parametrize = pytest_cases.or_else(|| {
                    super::hypothesis::example_cases(
                        source,
                        &function.args,
                        &function.decorator_list,
                        &definition_imports,
                    )
                });
                let imports = test_imports(file, imports, &function.body);
                let assertion_admission = assertion_admission(
                    &PythonTestFunction {
                        body: &function.body,
                        decorators: &function.decorator_list,
                        parameters: &fixtures,
                        imports: &imports,
                        class_path: class_context,
                    },
                    &assertions,
                    parametrize.as_ref().map(|cases| cases.argnames()).as_ref(),
                    admission,
                );
                let (parametrize, body_text) = unpack_parametrize_argname(
                    source,
                    function.range,
                    &function.decorator_list,
                    &function.body,
                    parametrize,
                    &fixtures,
                );
                out.push(PythonTest {
                    qualified_name: qualified_test_name(class_context, &name),
                    name,
                    file: file.to_path_buf(),
                    line: line_for_range_start(source, function.range),
                    body_text,
                    dead_ranges: super::dead_code::dead_ranges(
                        &function.body,
                        function.range.start(),
                    ),
                    imports,
                    decorators: decorator_names(&function.decorator_list),
                    simple_literal_parametrize: simple_literal_parametrize(
                        &function.decorator_list,
                    ),
                    activation_controls: super::test_activation::with_wrapping_decorator_marker(
                        &function.decorator_list,
                        &definition_imports,
                        super::test_activation::activation_controls(
                            &function.decorator_list,
                            &definition_imports,
                            super::test_activation::DeclarationSite::Function,
                        )
                        .into_iter()
                        .chain(super::test_activation::empty_parametrize_control(
                            &function.decorator_list,
                        ))
                        .chain(
                            (framework == PythonFramework::Pytest
                                && super::parametrize::every_row_skipped(
                                    source,
                                    &function.decorator_list,
                                    parametrize_scope,
                                ))
                            .then(super::test_activation::every_row_skipped_control),
                        )
                        .chain(
                            (framework == PythonFramework::Pytest
                                && super::parametrize::collection_error(
                                    &function.decorator_list,
                                    parametrize_scope,
                                ))
                            .then(|| {
                                super::test_activation::parametrize_collection_error_control(
                                    super::test_activation::DeclarationSite::Function,
                                )
                            }),
                        )
                        .collect(),
                    ),
                    fixtures,
                    setup_receivers: setup_receivers.clone(),
                    fixture_defs: Vec::new(),
                    value_helpers: Vec::new(),
                    replacing_helpers: Vec::new(),
                    direct_parametrized,
                    unsettled_indirect,
                    parametrize_argnames,
                    parametrized_constructions,
                    parametrized_unread,
                    parametrized: is_parametrized(&function.decorator_list)
                        || super::parametrize::applies_parametrize(
                            &function.decorator_list,
                            parametrize_scope,
                        ),
                    parametrize,
                    generated_inputs,
                    framework,
                    file_watches_messages: false,
                    doctest_example: false,
                    may_be_skipped: false,
                    assertions,
                    assertion_admission,
                    bare_sibling_modules: Vec::new(),
                    module_classes: Default::default(),
                    collected_from: None,
                    constant_rebinding: python_test_rebinding(
                        &function.args,
                        &function.body,
                        &text_for_range(source, function.range),
                    ),
                    taken_exit,
                    warning_may_fail: false,
                    django_requests: Default::default(),
                });
            }
            Stmt::AsyncFunctionDef(function) if function.name.as_str().starts_with("test") => {
                let framework = if in_unittest_class {
                    PythonFramework::Unittest
                } else {
                    PythonFramework::Pytest
                };
                let name = function.name.to_string();
                let generated_inputs = super::hypothesis::given_parameter_names(
                    &function.args,
                    &function.decorator_list,
                    &definition_imports,
                );
                let parametrize_scope = ParametrizeScope {
                    imports: &definition_imports,
                    ..base_parametrize_scope
                };
                let direct_parametrized = if framework == PythonFramework::Pytest {
                    super::parametrize::direct_argnames(&function.decorator_list, parametrize_scope)
                } else {
                    Vec::new()
                };
                let unsettled_indirect = if framework == PythonFramework::Pytest {
                    super::parametrize::unsettled_indirect_argnames(
                        &function.decorator_list,
                        parametrize_scope,
                    )
                } else {
                    Vec::new()
                };
                let parametrize_argnames = if framework == PythonFramework::Pytest {
                    super::parametrize::parametrize_argnames(
                        &function.decorator_list,
                        parametrize_scope,
                    )
                } else {
                    Vec::new()
                };
                let parametrized_constructions = if framework == PythonFramework::Pytest {
                    super::parametrize::parametrized_constructions(
                        &function.decorator_list,
                        &function.body,
                        parametrize_scope,
                    )
                } else {
                    Vec::new()
                };
                let parametrized_unread = super::parametrize::parametrized_unread(
                    &function.decorator_list,
                    &direct_parametrized,
                    parametrize_scope,
                );
                let fixtures: Vec<String> = fixture_parameter_names(&function.args, framework)
                    .into_iter()
                    .filter(|name| !generated_inputs.contains(name))
                    .collect();
                let exit_scope = super::oracles::taken_exit::ExitScope {
                    arguments: &function.args,
                    class_body: exit_class_body,
                    file,
                    source,
                };
                let (mut assertions, taken_exit) = test_assertions(
                    &function.body,
                    &exit_scope,
                    source,
                    function.range,
                    false,
                    None,
                );
                // pytest does not parametrize unittest methods; Hypothesis
                // `@example` rows run only when settings still include
                // `Phase.explicit`.
                let pytest_cases = (framework == PythonFramework::Pytest)
                    .then(|| parametrize_cases(source, &function.decorator_list, parametrize_scope))
                    .flatten();
                let takes_parametrize_value = |name: &str| {
                    direct_parametrized.iter().any(|direct| direct == name)
                        && !unsettled_indirect.iter().any(|unsettled| unsettled == name)
                        && !generated_inputs.iter().any(|generated| generated == name)
                };
                let function_text = text_for_range(source, function.range);
                super::bool_oracle::settle_parametrized_names(
                    &mut assertions,
                    &function.body,
                    &function_text,
                    pytest_cases.as_ref(),
                    takes_parametrize_value,
                );
                // The function text is only read to settle a method receiver.
                if assertions.iter().any(|assertion| {
                    assertion
                        .bare_bool_call
                        .as_ref()
                        .is_some_and(|call| call.receiver.is_some())
                }) {
                    super::bool_oracle::settle_method_receivers(
                        &mut assertions,
                        &function.body,
                        &function.args,
                        function.range,
                        &function_text,
                    );
                }
                let parametrize = pytest_cases.or_else(|| {
                    super::hypothesis::example_cases(
                        source,
                        &function.args,
                        &function.decorator_list,
                        &definition_imports,
                    )
                });
                let imports = test_imports(file, imports, &function.body);
                let assertion_admission = assertion_admission(
                    &PythonTestFunction {
                        body: &function.body,
                        decorators: &function.decorator_list,
                        parameters: &fixtures,
                        imports: &imports,
                        class_path: class_context,
                    },
                    &assertions,
                    parametrize.as_ref().map(|cases| cases.argnames()).as_ref(),
                    admission,
                );
                let (parametrize, body_text) = unpack_parametrize_argname(
                    source,
                    function.range,
                    &function.decorator_list,
                    &function.body,
                    parametrize,
                    &fixtures,
                );
                out.push(PythonTest {
                    qualified_name: qualified_test_name(class_context, &name),
                    name,
                    file: file.to_path_buf(),
                    line: line_for_range_start(source, function.range),
                    body_text,
                    dead_ranges: super::dead_code::dead_ranges(
                        &function.body,
                        function.range.start(),
                    ),
                    imports,
                    decorators: decorator_names(&function.decorator_list),
                    simple_literal_parametrize: simple_literal_parametrize(
                        &function.decorator_list,
                    ),
                    activation_controls: super::test_activation::with_wrapping_decorator_marker(
                        &function.decorator_list,
                        &definition_imports,
                        super::test_activation::activation_controls(
                            &function.decorator_list,
                            &definition_imports,
                            super::test_activation::DeclarationSite::Function,
                        )
                        .into_iter()
                        .chain(super::test_activation::empty_parametrize_control(
                            &function.decorator_list,
                        ))
                        .chain(
                            (framework == PythonFramework::Pytest
                                && super::parametrize::every_row_skipped(
                                    source,
                                    &function.decorator_list,
                                    parametrize_scope,
                                ))
                            .then(super::test_activation::every_row_skipped_control),
                        )
                        .chain(
                            (framework == PythonFramework::Pytest
                                && super::parametrize::collection_error(
                                    &function.decorator_list,
                                    parametrize_scope,
                                ))
                            .then(|| {
                                super::test_activation::parametrize_collection_error_control(
                                    super::test_activation::DeclarationSite::Function,
                                )
                            }),
                        )
                        .collect(),
                    ),
                    fixtures,
                    setup_receivers: setup_receivers.clone(),
                    fixture_defs: Vec::new(),
                    value_helpers: Vec::new(),
                    replacing_helpers: Vec::new(),
                    direct_parametrized,
                    unsettled_indirect,
                    parametrize_argnames,
                    parametrized_constructions,
                    parametrized_unread,
                    parametrized: is_parametrized(&function.decorator_list)
                        || super::parametrize::applies_parametrize(
                            &function.decorator_list,
                            parametrize_scope,
                        ),
                    parametrize,
                    generated_inputs,
                    framework,
                    file_watches_messages: false,
                    doctest_example: false,
                    may_be_skipped: false,
                    assertions,
                    assertion_admission,
                    bare_sibling_modules: Vec::new(),
                    module_classes: Default::default(),
                    collected_from: None,
                    constant_rebinding: python_test_rebinding(
                        &function.args,
                        &function.body,
                        &text_for_range(source, function.range),
                    ),
                    taken_exit,
                    warning_may_fail: false,
                    django_requests: Default::default(),
                });
            }
            Stmt::ClassDef(class) if local_classes.is_last_definition(class) => {
                let class_name = class.name.as_str();
                let class_is_unittest =
                    in_unittest_class || local_classes.unittest.contains(class_name);
                if class_is_unittest || local_classes.pytest.contains(class_name) {
                    let first_class_test = out.len();
                    let nested_class_context = qualified_test_name(class_context, class_name);
                    // Decorators see class-local bindings; method bodies do
                    // not. Keep global/body-call identity on the old context.
                    collect_tests_from_statements(
                        file,
                        source,
                        &class.body,
                        Some(&nested_class_context),
                        class_is_unittest,
                        TestImportContext {
                            body: imports,
                            definition: &definition_imports,
                            module_values: import_context.module_values,
                            module_statements: import_context.module_statements,
                            admission,
                            standard_unittest_root: if class_context.is_none() {
                                super::oracles::unittest_list::eligible_class_root(
                                    class,
                                    &definition_imports,
                                )
                            } else {
                                None
                            },
                            almost_unittest_root: if class_context.is_none() {
                                source
                                    .get(std::ops::Range::<usize>::from(class.range))
                                    .and_then(|class_text| {
                                        super::oracles::unittest_list::almost_class_root(
                                            class,
                                            &definition_imports,
                                            class_text,
                                        )
                                    })
                            } else {
                                None
                            },
                            subclassed: class_is_listed_as_base(statements, class_name),
                            async_case: names_isolated_async_case(class),
                            assumed: None,
                        },
                        out,
                    );
                    // Mixin members this class resolves to run as this
                    // class's tests, under its selector
                    // (`test_x.py::TestConsumer::test_shared`).
                    for (mixin, members) in local_classes
                        .inherited
                        .get(class_name)
                        .into_iter()
                        .flatten()
                    {
                        let mut from_mixin = Vec::new();
                        collect_tests_from_statements(
                            file,
                            source,
                            &mixin.body,
                            Some(&nested_class_context),
                            class_is_unittest,
                            TestImportContext {
                                body: imports,
                                definition: local_classes
                                    .definition_imports
                                    .get(mixin.name.as_str())
                                    .map(Vec::as_slice)
                                    .unwrap_or(&definition_imports),
                                module_values: import_context.module_values,
                                module_statements: import_context.module_statements,
                                admission,
                                standard_unittest_root: None,
                                almost_unittest_root: None,
                                // A consumer class runs the mixin's tests under its own hooks.
                                subclassed: true,
                                async_case: false,
                                assumed: None,
                            },
                            &mut from_mixin,
                        );
                        for test in &mut from_mixin {
                            test.decorators
                                .extend(decorator_names(&mixin.decorator_list));
                        }
                        out.extend(from_mixin.into_iter().filter(|test| {
                            members.contains(test.name.as_str())
                                && test.qualified_name
                                    == qualified_test_name(Some(&nested_class_context), &test.name)
                        }));
                    }
                    let unresolved_base =
                        !class_is_unittest && has_unresolved_base(statements, class);
                    for test in &mut out[first_class_test..] {
                        test.constant_rebinding.class_may_replace_methods |=
                            local_classes.may_replace_methods.contains(class_name);
                        test.activation_controls.extend(
                            local_classes
                                .class_activation_controls
                                .get(class_name)
                                .into_iter()
                                .flatten()
                                .cloned(),
                        );
                        test.direct_parametrized.extend(
                            local_classes
                                .class_direct_parametrized
                                .get(class_name)
                                .into_iter()
                                .flatten()
                                .cloned(),
                        );
                        test.unsettled_indirect.extend(
                            local_classes
                                .class_unsettled_indirect
                                .get(class_name)
                                .into_iter()
                                .flatten()
                                .cloned(),
                        );
                        if let Some(names) =
                            local_classes.class_parametrize_argnames.get(class_name)
                        {
                            test.parametrize_argnames.extend(names.iter().cloned());
                        }
                        // A class and its method (or two classes) that
                        // parametrize one name fail collection, as does any
                        // refused mark on either (#10867): the test runs no
                        // case, so every argname is unsettled and the test
                        // carries the collection-error control.
                        if super::parametrize::has_duplicate(
                            test.parametrize_argnames.iter().map(String::as_str),
                        ) || super::test_activation::has_collection_error(
                            &test.activation_controls,
                        ) {
                            if !super::test_activation::has_collection_error(
                                &test.activation_controls,
                            ) {
                                test.activation_controls.push(
                                    super::test_activation::parametrize_collection_error_control(
                                        super::test_activation::DeclarationSite::Class,
                                    ),
                                );
                            }
                            for name in &test.parametrize_argnames {
                                if !test.direct_parametrized.contains(name) {
                                    test.direct_parametrized.push(name.clone());
                                }
                                if !test.unsettled_indirect.contains(name) {
                                    test.unsettled_indirect.push(name.clone());
                                }
                            }
                        }
                        // After every class control, the collection error
                        // included, so the marker sees the final controls.
                        if unresolved_base {
                            super::test_activation::mark_unresolved_class_base(test);
                        }
                        test.decorators.extend(
                            local_classes
                                .class_decorators
                                .get(class_name)
                                .into_iter()
                                .flatten()
                                .cloned(),
                        );
                    }
                }
            }
            _ => {}
        }
        // Pytest and unittest collect the last binding of a name in a scope:
        // an earlier definition (or one later replaced by `name = None`) never
        // runs.
        let defined = match stmt {
            Stmt::FunctionDef(function) => Some(function.name.as_str()),
            Stmt::AsyncFunctionDef(function) => Some(function.name.as_str()),
            Stmt::ClassDef(class) => Some(class.name.as_str()),
            _ => None,
        };
        if let Some(defined) = defined
            && later_bindings.rebound_later(statements, index, defined, source)
        {
            // A loop may bind nothing, and any other mention of the name (an
            // alias taken before the rebinding) may keep the definition
            // collected under another name: both leave the control
            // unestablished.
            // A decorator other than a pytest or unittest mark may store the
            // earlier definition (a registry) and run it later.
            let decorators = match stmt {
                Stmt::FunctionDef(function) => function.decorator_list.as_slice(),
                Stmt::AsyncFunctionDef(function) => function.decorator_list.as_slice(),
                Stmt::ClassDef(class) => class.decorator_list.as_slice(),
                _ => &[],
            };
            let custom_decorator = decorators.iter().any(|decorator| {
                !expr_full_name(decorator).is_some_and(|name| {
                    name.starts_with("pytest.mark.")
                        || name.starts_with("mark.")
                        || name.starts_with("unittest.")
                })
            });
            let in_loop_only = custom_decorator
                || !later_bindings.rebound_later_outside_loops(statements, index, defined, source)
                || !super::test_activation::only_bindings_mention(source, statements, defined);
            for test in &mut out[first_pushed..] {
                test.activation_controls.push(
                    super::test_activation::shadowed_by_later_binding_control(
                        super::test_activation::DeclarationSite::Function,
                        in_loop_only,
                    ),
                );
            }
        }
    }
}

/// The narrow literal shape required for positive whole-row observation.
fn simple_literal_parametrize(decorators: &[Expr]) -> bool {
    fn literal(expr: &Expr) -> bool {
        match expr {
            Expr::Constant(_) => true,
            Expr::Tuple(value) => value.elts.iter().all(literal),
            Expr::List(value) => value.elts.iter().all(literal),
            Expr::UnaryOp(value) if matches!(value.op, ast::UnaryOp::UAdd | ast::UnaryOp::USub) => {
                matches!(value.operand.as_ref(), Expr::Constant(constant) if matches!(constant.value, ast::Constant::Int(_) | ast::Constant::Float(_)))
            }
            _ => false,
        }
    }
    let [Expr::Call(call)] = decorators else {
        return false;
    };
    call.args.len() == 2 && call.keywords.is_empty() && call.args.iter().all(literal)
}

/// The test's cases without the argnames its body rebinds, read through a
/// leading `a, b = argname` unpack when there is one (#10832), and its body
/// text with that unpack blanked (offsets kept).
fn unpack_parametrize_argname(
    source: &str,
    range: TextRange,
    decorators: &[Expr],
    body: &[Stmt],
    parametrize: Option<super::parametrize::PythonParametrizeCases>,
    parameters: &[String],
) -> (Option<super::parametrize::PythonParametrizeCases>, String) {
    let mut body_text = text_for_range(source, range);
    let parametrize = parametrize.and_then(|cases| cases.excluding_body_bindings(body));
    // A decorator other than a pytest mark may call the test with another
    // row, as the literal-params fixture path also refuses.
    if !decorator_names(decorators)
        .iter()
        .all(|decorator| decorator.starts_with("pytest.mark."))
    {
        return (parametrize, body_text);
    }
    let Some((cases, span)) = parametrize.as_ref().and_then(|cases| {
        super::param_fixtures::unpacked_parametrize_cases(cases, body, source, parameters)
    }) else {
        return (parametrize, body_text);
    };
    let start = usize::from(range.start());
    let (Some(from), Some(to)) = (span.start.checked_sub(start), span.end.checked_sub(start))
    else {
        return (parametrize, body_text);
    };
    if !super::param_fixtures::blank_range(&mut body_text, from..to) {
        return (parametrize, body_text);
    }
    (Some(cases), body_text)
}

/// Module imports plus the imports at the top level of the test body
/// (`def test_x(): from pkg.utils import sign`), which bind the same way for
/// the rest of the test (#4567). A later import of the same name replaces the
/// earlier one, as Python binds it: `from owner import sign` followed by
/// `from other import sign` leaves only `other.sign`.
pub(super) fn test_imports(
    file: &Path,
    module_imports: &[PythonImport],
    body: &[Stmt],
) -> Vec<PythonImport> {
    let mut imports = module_imports.to_vec();
    for import in collect_imports_from_statements(file, body) {
        imports.retain(|earlier| earlier.alias != import.alias);
        imports.push(import);
    }
    imports
}

/// Decorators execute when a declaration is reached. Later imports in its
/// module/class must not retroactively change the decorator's identity.
fn apply_definition_import(file: &Path, stmt: &Stmt, imports: &mut Vec<PythonImport>) {
    // An import in a literal branch runs before the following decorator.
    // A try body also necessarily completed if every handler re-raises and
    // execution reached the next declaration. Only read import-only suites.
    let suite = match stmt {
        Stmt::Import(_) | Stmt::ImportFrom(_) => std::slice::from_ref(stmt),
        Stmt::If(branch) => {
            match branch.test.as_ref() {
                Expr::Constant(test) if matches!(test.value, Constant::Bool(true)) => &branch.body,
                Expr::Constant(test) if matches!(test.value, Constant::Bool(false)) => &branch.orelse,
                _ => return,
            }
        }
        Stmt::Try(block) if block.orelse.is_empty() && block.finalbody.is_empty()
            && block.handlers.iter().all(|ast::ExceptHandler::ExceptHandler(handler)| {
                matches!(handler.body.as_slice(), [Stmt::Raise(raise)] if raise.exc.is_none() && raise.cause.is_none())
            }) => &block.body,
        Stmt::Try(block) => {
            let Some(suite) = runner_import_before_optional_dependency(block) else {
                return;
            };
            suite
        }
        _ => return rebind_definition_names(stmt, imports),
    };
    if !suite
        .iter()
        .all(|s| matches!(s, Stmt::Import(_) | Stmt::ImportFrom(_)))
    {
        for stmt in suite {
            rebind_definition_names(stmt, imports);
        }
        return;
    }
    for mut import in collect_imports_from_statements(file, suite) {
        // `import unittest.mock` binds `unittest`, unlike
        // `import unittest.mock as helper`. Keep this declaration-only
        // binding model separate from owner/module path identities.
        if import.source_module.is_empty()
            && import.alias == import.imported
            && let Some((root, _)) = import.imported.split_once('.')
        {
            let root = root.to_string();
            import.alias.clone_from(&root);
            import.imported = root;
        }
        imports.retain(|earlier| earlier.alias != import.alias);
        imports.push(import);
    }
}

/// A later missing dependency does not undo an earlier pytest import.
/// The handler can only continue unchanged, and the optional import cannot
/// replace the runner alias. More general recovering suites remain unknown.
fn runner_import_before_optional_dependency(block: &ast::StmtTry) -> Option<&[Stmt]> {
    let [runner, Stmt::Import(optional)] = block.body.as_slice() else {
        return None;
    };
    if !block.orelse.is_empty()
        || !block.finalbody.is_empty()
        || block.handlers.is_empty()
        || !block
            .handlers
            .iter()
            .all(|ast::ExceptHandler::ExceptHandler(handler)| {
                handler.name.is_none() && matches!(handler.body.as_slice(), [Stmt::Pass(_)])
            })
    {
        return None;
    }
    let runner_alias = match runner {
        Stmt::Import(import) => {
            let [module] = import.names.as_slice() else {
                return None;
            };
            if module.name.as_str() != "pytest" {
                return None;
            }
            module.asname.as_ref().unwrap_or(&module.name).as_str()
        }
        Stmt::ImportFrom(import)
            if import
                .module
                .as_ref()
                .is_some_and(|name| name.as_str() == "pytest")
                && import.level.is_none_or(|level| level.to_usize() == 0) =>
        {
            let [mark] = import.names.as_slice() else {
                return None;
            };
            if mark.name.as_str() != "mark" {
                return None;
            }
            mark.asname.as_ref().unwrap_or(&mark.name).as_str()
        }
        _ => return None,
    };
    let replaces_runner = optional.names.iter().any(|name| {
        name.asname.as_ref().map_or_else(
            || name.name.as_str().split('.').next() == Some(runner_alias),
            |alias| alias.as_str() == runner_alias,
        )
    });
    (!replaces_runner).then_some(std::slice::from_ref(runner))
}

/// An assignment can replace an imported runner before the next decorator.
/// Keep an explicit shadow for an unrecognized value: canonical decorator
/// spellings otherwise fall back to their runner identity without an import.
fn rebind_definition_names(stmt: &Stmt, imports: &mut [PythonImport]) {
    if imports.is_empty() {
        return;
    }
    let assignment = match stmt {
        Stmt::Assign(a) => match a.targets.as_slice() {
            [Expr::Name(target)] => Some((target.id.as_str(), a.value.as_ref())),
            _ => None,
        },
        Stmt::AnnAssign(a) => match (a.target.as_ref(), a.value.as_deref()) {
            (Expr::Name(target), Some(value)) => Some((target.id.as_str(), value)),
            (_, None) => return,
            _ => None,
        },
        // Mixed suites cannot establish a runner alias, but an import in
        // the chosen suite still overwrites the name it binds.
        Stmt::Import(_)
        | Stmt::ImportFrom(_)
        | Stmt::Delete(_)
        | Stmt::AugAssign(_)
        | Stmt::FunctionDef(_)
        | Stmt::AsyncFunctionDef(_)
        | Stmt::ClassDef(_) => None,
        // An unknown condition, possibly empty loop, or recovering handler
        // need not execute its writes. Preserve the prior possible guard.
        _ => return,
    };
    let Some(names) = super::module_constants::class_scope_names(std::slice::from_ref(stmt)) else {
        return;
    };
    let replacement = assignment.and_then(|(target, value)| {
        let (root, attr) = match value {
            Expr::Name(name) => (name.id.as_str(), None),
            Expr::Attribute(a) => {
                let Expr::Name(name) = a.value.as_ref() else {
                    return None;
                };
                (name.id.as_str(), Some(a.attr.as_str()))
            }
            _ => return None,
        };
        let original = imports
            .iter()
            .rev()
            .find(|i| i.alias == root && !i.imported.is_empty())?;
        let mut binding = original.clone();
        binding.alias = target.to_string();
        if let Some(attr) = attr {
            binding.imported.push('.');
            binding.imported.push_str(attr);
        }
        Some(binding)
    });
    for binding in imports {
        if names.contains(&binding.alias) {
            if let Some(new) = &replacement
                && new.alias == binding.alias
            {
                binding.clone_from(new);
            } else {
                binding.source_module.clear();
                binding.imported.clear();
            }
        }
    }
}

fn qualified_test_name(class_context: Option<&str>, name: &str) -> String {
    class_context
        .map(|class| format!("{class}.{name}"))
        .unwrap_or_else(|| name.to_string())
}

fn fixture_parameter_names(args: &ast::Arguments, framework: PythonFramework) -> Vec<String> {
    let mut names: Vec<String> = args
        .posonlyargs
        .iter()
        .chain(args.args.iter())
        .chain(args.kwonlyargs.iter())
        .map(|arg| arg.def.arg.to_string())
        .collect();
    if let Some(arg) = &args.vararg {
        names.push(arg.arg.to_string());
    }
    if let Some(arg) = &args.kwarg {
        names.push(arg.arg.to_string());
    }
    names.retain(|name| {
        name != "self"
            && name != "cls"
            && (framework == PythonFramework::Pytest || !matches!(name.as_str(), "subTest"))
    });
    names.sort();
    names.dedup();
    names
}

pub(super) fn collect_imports_from_statements(
    file: &Path,
    statements: &[Stmt],
) -> Vec<PythonImport> {
    let mut imports = Vec::new();
    for stmt in statements {
        match stmt {
            Stmt::Import(import) => {
                for alias in &import.names {
                    let imported = alias.name.to_string();
                    imports.push(PythonImport {
                        alias: alias
                            .asname
                            .as_ref()
                            .map(|name| name.to_string())
                            .unwrap_or_else(|| imported.clone()),
                        imported,
                        // A plain `import X` has no `from` module source.
                        source_module: String::new(),
                    });
                }
            }
            Stmt::ImportFrom(import) => {
                // `from src.handler import validate [as v]` — the source module
                // (`src.handler`) is the free-function identity evidence. For
                // package-local tests, resolve explicit relative imports against
                // the importing file so common Python layouts (`from .pricing
                // import discount`) can still carry owner-module identity.
                let source_module = import_source_module(file, import);
                for alias in &import.names {
                    let imported = alias.name.to_string();
                    imports.push(PythonImport {
                        alias: alias
                            .asname
                            .as_ref()
                            .map(|name| name.to_string())
                            .unwrap_or_else(|| imported.clone()),
                        imported,
                        source_module: source_module.clone(),
                    });
                }
            }
            _ => {}
        }
    }
    imports
}

pub(super) fn import_source_module(file: &Path, import: &ast::StmtImportFrom) -> String {
    let module = import
        .module
        .as_ref()
        .map(|module| module.to_string())
        .unwrap_or_default();
    let level = import
        .level
        .as_ref()
        .map(|level| level.to_usize())
        .unwrap_or(0);
    if level == 0 {
        return module;
    }
    let normalized = normalized_path(file);
    let mut parts = normalized.split('/').collect::<Vec<_>>();
    parts.pop();
    let package_depth = level.saturating_sub(1);
    for _ in 0..package_depth {
        if parts.pop().is_none() {
            return String::new();
        }
    }
    if !module.is_empty() {
        parts.extend(module.split('.').filter(|part| !part.is_empty()));
    }
    parts.join(".")
}

fn is_parametrized(decorators: &[Expr]) -> bool {
    decorator_names(decorators).iter().any(|decorator| {
        decorator == "parametrize"
            || decorator.ends_with(".parametrize")
            || decorator.ends_with("mark.parametrize")
    })
}

/// Whether `class` reaches a base that is neither `object` nor a class
/// defined earlier in `statements` (followed through those definitions).
fn has_unresolved_base(statements: &[Stmt], class: &ast::StmtClassDef) -> bool {
    fn walk(statements: &[Stmt], class: &ast::StmtClassDef, depth: usize) -> bool {
        if depth > 32 {
            return true;
        }
        class.bases.iter().any(|base| {
            let Expr::Name(name) = base else {
                return true;
            };
            if name.id.as_str() == "object" {
                return false;
            }
            // A name bound more than once (`Base = unittest.TestCase`, an
            // import) is not resolved to one local class.
            if super::test_activation::binding_count(statements, name.id.as_str()) != 1 {
                return true;
            }
            let local = statements.iter().rev().find_map(|stmt| match stmt {
                Stmt::ClassDef(def)
                    if def.name.as_str() == name.id.as_str()
                        && def.range.start() < class.range.start() =>
                {
                    Some(def)
                }
                _ => None,
            });
            local.is_none_or(|def| walk(statements, def, depth + 1))
        })
    }
    walk(statements, class, 0)
}

/// A class that names a unittest case base directly: `TestCase`, the
/// standard library's `IsolatedAsyncioTestCase` (async `test*` methods run on
/// an event loop) or one of Django's test case classes, bare or through a
/// module (`unittest.`, `django.test.`).
fn is_unittest_class(class: &ast::StmtClassDef) -> bool {
    class.bases.iter().any(|base| {
        expr_full_name(base).is_some_and(|name| {
            UNITTEST_CASE_BASES.iter().any(|case| {
                name == *case
                    || name
                        .strip_suffix(case)
                        .is_some_and(|module| module.ends_with('.'))
            })
        })
    })
}

/// The class names the standard library's `IsolatedAsyncioTestCase` as a
/// direct base (bare or through a module), so unittest awaits its
/// `asyncSetUp` before each test.
fn names_isolated_async_case(class: &ast::StmtClassDef) -> bool {
    class.bases.iter().any(|base| {
        expr_full_name(base).is_some_and(|name| {
            name == "IsolatedAsyncioTestCase" || name.ends_with(".IsolatedAsyncioTestCase")
        })
    })
}

/// The unittest case bases a collected class names directly; none defines a
/// `test*` member of its own. Besides the standard library's two, Django's
/// test case classes are `unittest.TestCase` subclasses that both Django's
/// runner and plain unittest collect (#17441); `SimpleTestCase` is the
/// standard base for Django tests that need no database.
const UNITTEST_CASE_BASES: [&str; 6] = [
    "TestCase",
    "IsolatedAsyncioTestCase",
    "SimpleTestCase",
    "TransactionTestCase",
    "LiveServerTestCase",
    "StaticLiveServerTestCase",
];

/// Which same-scope classes pytest or unittest collects (#4562).
///
/// A class is collected on its own when it reaches `unittest.TestCase`
/// through same-scope bases, or when pytest collects it: a `Test*` name, and
/// neither it nor a same-scope ancestor defines `__init__`/`__new__` or is a
/// dataclass. A same-scope ancestor of a collected class that is not itself
/// collected is a mixin; each of its `test*` members runs as a test of every
/// collected subclass that resolves that member to the mixin along its C3
/// method resolution order, and is recorded under that subclass
/// (`TestConsumer.test_shared`), the selector the runner accepts. An imported base, a base defined after the subclass, or
/// a redefined name is external: reaching it first makes the resolution
/// unknown, so the member is not collected. Only the last definition of a
/// class name is collected, as the loaders see the module attribute.
#[derive(Default)]
struct LocalTestClasses<'a> {
    /// Classes unittest collects.
    unittest: BTreeSet<&'a str>,
    /// `Test*` classes pytest collects.
    pytest: BTreeSet<&'a str>,
    /// Per collected class, in its method resolution order, each mixin and
    /// the `test*` members the class resolves to that mixin.
    inherited: BTreeMap<&'a str, Vec<(&'a ast::StmtClassDef, BTreeSet<&'a str>)>>,
    last_definitions: BTreeSet<*const ast::StmtClassDef>,
    /// Marks on known local ancestors can control an overridden test too.
    class_decorators: BTreeMap<&'a str, Vec<String>>,
    /// The class or a known local base may supply a different test body.
    may_replace_methods: BTreeSet<&'a str>,
    /// Argnames a class-level (or ancestor) pytest parametrize supplies.
    class_direct_parametrized: BTreeMap<&'a str, Vec<String>>,
    class_unsettled_indirect: BTreeMap<&'a str, Vec<String>>,
    class_parametrize_argnames: BTreeMap<&'a str, Vec<String>>,
    class_activation_controls:
        BTreeMap<&'a str, Vec<super::test_activation::PythonActivationControl>>,
    definition_imports: BTreeMap<&'a str, Vec<PythonImport>>,
}

impl<'a> LocalTestClasses<'a> {
    fn of(
        file: &Path,
        source: &str,
        statements: &'a [Stmt],
        initial_imports: &[PythonImport],
        parametrize_scope: ParametrizeScope<'_>,
        assumed: Option<&super::project_case_bases::AssumedCases>,
    ) -> Self {
        let scope = ScopeClasses::of(statements);
        let mut found = Self {
            last_definitions: scope
                .defs
                .values()
                .map(|(_, class)| *class as *const _)
                .collect(),
            ..Self::default()
        };
        let mut prefix = initial_imports.to_vec();
        for stmt in statements {
            if let Stmt::ClassDef(class) = stmt
                && found.is_last_definition(class)
            {
                found
                    .definition_imports
                    .insert(class.name.as_str(), prefix.clone());
            }
            apply_definition_import(file, stmt, &mut prefix);
        }
        let mut own_unittest: BTreeSet<&'a str> = BTreeSet::new();
        let mut changed = true;
        while changed {
            changed = false;
            for (name, (_, class)) in &scope.defs {
                if !own_unittest.contains(name)
                    && (is_unittest_class(class)
                        || assumed.is_some_and(|assumed| {
                            class
                                .bases
                                .iter()
                                .filter_map(expr_full_name)
                                .any(|base| assumed.bases.contains(&base))
                        })
                        || scope
                            .local_bases(name)
                            .iter()
                            .any(|base| own_unittest.contains(base)))
                {
                    own_unittest.insert(name);
                    changed = true;
                }
            }
        }
        for name in scope.defs.keys() {
            if name.starts_with("Test")
                && !own_unittest.contains(name)
                && !scope.ancestors_or_self(name).iter().any(|ancestor| {
                    scope
                        .defs
                        .get(ancestor)
                        .is_some_and(|(_, class)| blocks_pytest_collection(class))
                })
            {
                found.pytest.insert(name);
            }
        }
        let collected: BTreeSet<&'a str> = own_unittest.union(&found.pytest).copied().collect();
        for name in &collected {
            let decorators = scope
                .ancestors_or_self(name)
                .iter()
                .filter_map(|ancestor| scope.defs.get(ancestor))
                .flat_map(|(_, class)| decorator_names(&class.decorator_list))
                .collect();
            found.class_decorators.insert(name, decorators);
            // Each class decorator reads the imports in effect where its
            // class is defined.
            let class_scope = |ancestor: &&'a str| ParametrizeScope {
                imports: found
                    .definition_imports
                    .get(ancestor)
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
                ..parametrize_scope
            };
            let direct_parametrized = scope
                .ancestors_or_self(name)
                .iter()
                .filter_map(|ancestor| Some((scope.defs.get(ancestor)?, class_scope(ancestor))))
                .flat_map(|((_, class), within)| {
                    super::parametrize::direct_argnames(&class.decorator_list, within)
                })
                .collect();
            let unsettled_indirect = scope
                .ancestors_or_self(name)
                .iter()
                .filter_map(|ancestor| Some((scope.defs.get(ancestor)?, class_scope(ancestor))))
                .flat_map(|((_, class), within)| {
                    super::parametrize::unsettled_indirect_argnames(&class.decorator_list, within)
                })
                .collect();
            let parametrize_argnames: Vec<String> = scope
                .ancestors_or_self(name)
                .iter()
                .filter_map(|ancestor| Some((scope.defs.get(ancestor)?, class_scope(ancestor))))
                .flat_map(|((_, class), within)| {
                    super::parametrize::parametrize_argnames(&class.decorator_list, within)
                })
                .collect();
            let class_collection_error =
                super::parametrize::has_duplicate(parametrize_argnames.iter().map(String::as_str))
                    || scope
                        .ancestors_or_self(name)
                        .iter()
                        .filter_map(|ancestor| {
                            Some((scope.defs.get(ancestor)?, class_scope(ancestor)))
                        })
                        .any(|((_, class), within)| {
                            super::parametrize::collection_error(&class.decorator_list, within)
                        });
            found
                .class_parametrize_argnames
                .insert(name, parametrize_argnames);
            found
                .class_direct_parametrized
                .insert(name, direct_parametrized);
            found
                .class_unsettled_indirect
                .insert(name, unsettled_indirect);
            let ancestors = scope.ancestors_or_self(name);
            let declarations = ancestors.iter().filter_map(|ancestor| {
                scope
                    .defs
                    .get(ancestor)
                    .zip(found.definition_imports.get(ancestor))
            });
            if declarations.clone().any(|((_, class), imports)| {
                !class.keywords.is_empty()
                    || super::test_activation::decorators_may_wrap(&class.decorator_list, imports)
            }) {
                found.may_replace_methods.insert(name);
            }
            let controls = declarations
                .flat_map(|((_, class), imports)| {
                    super::test_activation::activation_controls(
                        &class.decorator_list,
                        imports,
                        super::test_activation::DeclarationSite::Class,
                    )
                })
                .chain(class_collection_error.then(|| {
                    super::test_activation::parametrize_collection_error_control(
                        super::test_activation::DeclarationSite::Class,
                    )
                }))
                .chain(class_switched_off(&scope, name, source).and_then(|switch| {
                    super::test_activation::test_switch_control(
                        switch,
                        super::test_activation::DeclarationSite::Class,
                    )
                }))
                .collect();
            found.class_activation_controls.insert(name, controls);
            let Some(mro) = scope.mro(name, &mut Vec::new()) else {
                continue;
            };
            let mut inherited = Vec::new();
            for entry in &mro {
                let MroEntry::Local(mixin) = entry else {
                    continue;
                };
                if collected.contains(mixin) {
                    continue;
                }
                let Some((_, class)) = scope.defs.get(mixin) else {
                    continue;
                };
                let members: BTreeSet<&'a str> = test_member_names(class)
                    .into_iter()
                    .filter(|member| scope.resolve_member(&mro, member) == Some(*mixin))
                    .collect();
                if !members.is_empty() {
                    inherited.push((*class, members));
                }
            }
            if !inherited.is_empty() {
                found.inherited.insert(name, inherited);
            }
        }
        found.unittest = own_unittest;
        found
    }

    /// Whether `class` is the last definition of its name in this scope, the
    /// one pytest and unittest see as the module attribute.
    fn is_last_definition(&self, class: &ast::StmtClassDef) -> bool {
        self.last_definitions.contains(&(class as *const _))
    }
}

/// The top-level classes with `test*` members that only an imported base can
/// make a unittest case, with the dotted paths of those bases
/// (`project_case_bases.rs`, #21496). A `Test*` class is left out: pytest
/// collects it whatever its base is.
pub(super) fn classes_with_imported_bases(
    statements: &[Stmt],
    imports: &[PythonImport],
) -> (
    super::project_case_bases::AssumedCases,
    Vec<super::project_case_bases::ImportedBaseClass>,
) {
    let scope = ScopeClasses::of(statements);
    let mut assumed = super::project_case_bases::AssumedCases::default();
    let mut classes = Vec::new();
    for &name in scope.defs.keys() {
        let family: Vec<&ast::StmtClassDef> = scope
            .ancestors_or_self(name)
            .iter()
            .filter_map(|ancestor| scope.defs.get(ancestor).map(|(_, class)| *class))
            .collect();
        if name.starts_with("Test")
            || family.iter().any(|class| is_unittest_class(class))
            || family
                .iter()
                .all(|class| test_member_names(class).is_empty())
        {
            continue;
        }
        let mut paths = Vec::new();
        for base in family.iter().flat_map(|class| &class.bases) {
            if let Some(base) = expr_full_name(base)
                && let Some(path) =
                    super::project_case_bases::imported_path(&base, statements, imports)
            {
                assumed.bases.insert(base);
                paths.push(path);
            }
        }
        if !paths.is_empty() {
            assumed.classes.insert(name.to_string());
            classes.push(super::project_case_bases::ImportedBaseClass {
                class: name.to_string(),
                bases: paths,
            });
        }
    }
    (assumed, classes)
}

/// The `test*` members of each top-level class no runner collects in this
/// module, read as unittest tests of that class (`Mixin.test_x`), for a
/// `TestCase` subclass in a sibling test module that inherits it
/// (`imported_mixins.rs`, #17852). The class must be the module's only
/// binding of its name. Bodies, imports and module facts are this module's,
/// as Python runs an inherited method in the module that defines it.
pub(super) fn collect_exported_mixin_tests(
    file: &Path,
    source: &SourceText<'_>,
    statements: &[Stmt],
    import_context: TestImportContext<'_>,
    out: &mut Vec<PythonTest>,
    overriding: &mut Vec<String>,
) {
    let scope = ParametrizeScope {
        imports: &[],
        module_values: import_context.module_values,
        class_names: &[],
        class_opaque: false,
        module_source: Some(source),
        module_statements: Some(statements),
    };
    let local_classes = LocalTestClasses::of(file, source, statements, &[], scope, None);
    let classes = ScopeClasses::of(statements);
    for stmt in statements {
        let Stmt::ClassDef(class) = stmt else {
            continue;
        };
        let name = class.name.as_str();
        let members = test_member_names(class);
        if members.is_empty()
            || !local_classes.is_last_definition(class)
            || local_classes.unittest.contains(name)
            || local_classes.pytest.contains(name)
            || super::fixtures::module_binding_count(statements, source, name) != Some(1)
        {
            continue;
        }
        let mut from_mixin = Vec::new();
        collect_tests_from_statements(
            file,
            source,
            &class.body,
            Some(name),
            true,
            TestImportContext {
                body: import_context.body,
                definition: local_classes
                    .definition_imports
                    .get(name)
                    .map(Vec::as_slice)
                    .unwrap_or_default(),
                module_values: import_context.module_values,
                module_statements: import_context.module_statements,
                admission: import_context.admission,
                standard_unittest_root: None,
                almost_unittest_root: None,
                // A consumer class runs the mixin's tests under its own hooks.
                subclassed: true,
                async_case: false,
                assumed: None,
            },
            &mut from_mixin,
        );
        // The runner reaches the test through this class and its bases too.
        let run_unread = classes.mro(name, &mut Vec::new()).is_none_or(|mro| {
            if classes.overrides_the_runner(&mro)
                || names_a_local_class(
                    &mro,
                    &super::fixture_substitution::patching_classes(
                        source,
                        statements,
                        import_context.body,
                    ),
                )
            {
                overriding.push(name.to_string());
            }
            mro.iter().any(|entry| {
                matches!(entry, MroEntry::External(base)
                    if !super::mixin_run_hooks::is_inert_base(base))
            }) || classes.may_change_the_run(&mro, statements, source, import_context.body)
        });
        let computed = classes.computed_members(name, statements);
        // A skip or xfail mark on the mixin or its bases is an attribute the
        // consumer class inherits.
        let marks: Vec<_> = classes
            .ancestors_or_self(name)
            .iter()
            .filter_map(|ancestor| {
                classes
                    .defs
                    .get(ancestor)
                    .zip(local_classes.definition_imports.get(ancestor))
            })
            .flat_map(|((_, class), imports)| {
                super::test_activation::activation_controls(
                    &class.decorator_list,
                    imports,
                    super::test_activation::DeclarationSite::Class,
                )
            })
            .collect();
        for test in &mut from_mixin {
            test.activation_controls.extend(marks.iter().cloned());
            test.decorators
                .extend(decorator_names(&class.decorator_list));
            if run_unread || super::mixin_run_hooks::reads_a_member(&test.body_text, &computed) {
                test.activation_controls
                    .push(super::test_activation::inherited_run_control());
            }
        }
        out.extend(from_mixin.into_iter().filter(|test| {
            members.contains(test.name.as_str())
                && test.qualified_name == qualified_test_name(Some(name), &test.name)
        }));
    }
}

/// Each top-level class unittest collects in this module whose method
/// resolution order, after its own and its local bases' `test*` members,
/// reaches a bare base name bound once by a `from` import
/// (`class LRUCacheTest(unittest.TestCase, CacheTestMixin)` with
/// `from . import CacheTestMixin`). The workspace pass resolves that base to
/// a sibling module's exported mixin (`imported_mixins.rs`, #17852). The
/// class's own controls and the module's controls ride along, since the
/// runner applies them to every test it collects from the class.
pub(super) fn imported_mixin_uses(
    file: &Path,
    source: &SourceText<'_>,
    statements: &[Stmt],
    module_values: &PythonModuleNames<'_>,
    module_controls: &[super::test_activation::PythonActivationControl],
) -> Vec<super::imported_mixins::PythonImportedMixinUse> {
    let parametrize_scope = ParametrizeScope {
        imports: &[],
        module_values,
        class_names: &[],
        class_opaque: false,
        module_source: Some(source),
        module_statements: Some(statements),
    };
    let local_classes =
        LocalTestClasses::of(file, source, statements, &[], parametrize_scope, None);
    let scope = ScopeClasses::of(statements);
    let module_imports = collect_imports_from_statements(file, statements);
    let mark_aliases = super::test_activation::mark_aliases(statements, &module_imports);
    let mut uses = Vec::new();
    for stmt in statements {
        let Stmt::ClassDef(class) = stmt else {
            continue;
        };
        let name = class.name.as_str();
        if !local_classes.unittest.contains(name)
            || !local_classes.is_last_definition(class)
            || super::fixtures::module_binding_count(statements, source, name) != Some(1)
        {
            continue;
        }
        let Some(mro) = scope.mro(name, &mut Vec::new()) else {
            continue;
        };
        let mut claimed: BTreeSet<&str> = BTreeSet::new();
        for entry in &mro {
            match entry {
                MroEntry::Local(key) => {
                    let Some((_, local)) = scope.defs.get(key) else {
                        break;
                    };
                    if !class_body_bindings_are_read(local) {
                        break;
                    }
                    claimed.extend(test_member_names(local));
                }
                MroEntry::External(base) => {
                    // Only the first base this module cannot see into is
                    // read: a later one may be shadowed by its unknown bases.
                    let import = local_classes
                        .definition_imports
                        .get(name)
                        .and_then(|imports| imports.iter().rev().find(|i| i.alias == *base));
                    if let Some(import) = import
                        && !base.contains('.')
                        && !import.source_module.is_empty()
                        && super::fixtures::module_binding_count(statements, source, base)
                            == Some(1)
                    {
                        let case_first = lists_case_before(class, base);
                        // After `TestCase`, another unread base cannot
                        // replace a runner member either.
                        let unread_base = !case_first
                            && mro.iter().any(
                                |entry| matches!(entry, MroEntry::External(other) if other != base),
                            );
                        let run_unread = unread_base
                            || scope.overrides_the_runner(&mro)
                            || names_a_local_class(
                                &mro,
                                &super::fixture_substitution::patching_classes(
                                    source,
                                    statements,
                                    &module_imports,
                                ),
                            )
                            || scope.may_change_the_run(&mro, statements, source, &module_imports);
                        uses.push(super::imported_mixins::PythonImportedMixinUse {
                            case_first,
                            consumer: name.to_string(),
                            base: import.clone(),
                            claimed: claimed.iter().map(|member| (*member).to_string()).collect(),
                            activation_controls: local_classes
                                .class_activation_controls
                                .get(name)
                                .into_iter()
                                .flatten()
                                .cloned()
                                .chain(mro.iter().flat_map(|entry| {
                                    match entry {
                                        MroEntry::Local(key) => scope
                                            .defs
                                            .get(key)
                                            .map(|(_, local)| {
                                                super::test_activation::class_mark_controls(
                                                    local,
                                                    &module_imports,
                                                    &mark_aliases,
                                                )
                                            })
                                            .unwrap_or_default(),
                                        MroEntry::External(_) => Vec::new(),
                                    }
                                }))
                                .chain(module_controls.iter().cloned())
                                .chain(
                                    run_unread.then(super::test_activation::inherited_run_control),
                                )
                                .collect(),
                            computed: scope.computed_members(name, statements),
                            decorators: local_classes
                                .class_decorators
                                .get(name)
                                .cloned()
                                .unwrap_or_default(),
                        });
                    }
                    break;
                }
            }
        }
    }
    uses
}

/// Control each test of a top-level class whose own members, or a local
/// base's before `TestCase`, may keep its assertion from failing the run
/// (`replaced_checks.rs`, #20122).
pub(super) fn apply_replaced_checks(source: &str, statements: &[Stmt], tests: &mut [PythonTest]) {
    let scope = ScopeClasses::of(statements);
    let mut before_case = BTreeMap::new();
    for test in tests {
        // Nothing to withhold: a class that replaces the one `assertTrue` its
        // test calls already grades it as a smoke check (#17331).
        if !test.assertions.is_empty()
            && test
                .assertions
                .iter()
                .all(|assertion| assertion.oracle_kind == OracleKind::SmokeOnly)
        {
            continue;
        }
        let Some((class, _)) = test.qualified_name.split_once('.') else {
            continue;
        };
        let Some((&class, _)) = scope.defs.get_key_value(class) else {
            continue;
        };
        let class = before_case.entry(class).or_insert_with(|| {
            super::replaced_checks::TestClass::new(scope.classes_before_case(class))
        });
        if super::replaced_checks::may_replace_the_check(
            class,
            statements,
            source,
            &test.body_text,
            test.framework == PythonFramework::Unittest,
            !test.assertions.is_empty(),
        ) {
            test.activation_controls
                .push(super::test_activation::replaced_check_control());
        }
    }
}

/// The top-level classes no runner reads as a unittest case: every base,
/// through every class it leads to, is `object` or a class of the same scope,
/// and no class of the scope that may be a case inherits the class. A
/// decorator or class keyword can return or build another class.
pub(super) fn plain_class_names(statements: &[Stmt]) -> BTreeSet<String> {
    let scope = ScopeClasses::of(statements);
    let (plain, other): (Vec<&str>, Vec<&str>) = scope.defs.keys().copied().partition(|name| {
        !scope.redefined.contains(*name)
            && scope.ancestors_or_self(name).iter().all(|ancestor| {
                scope.defs.get(ancestor).is_some_and(|(_, class)| {
                    class.keywords.is_empty()
                        && class.decorator_list.is_empty()
                        && class
                            .bases
                            .iter()
                            .all(|base| expr_full_name(base).is_some())
                        && scope
                            .bases_and_case(ancestor)
                            .iter()
                            .all(|base| matches!(base, MroEntry::Local(_)))
                })
            })
    });
    // `class SizeTest(TestSize, unittest.TestCase)` runs `TestSize`'s tests.
    let inherited: BTreeSet<&str> = other
        .into_iter()
        .flat_map(|name| scope.ancestors_or_self(name))
        .collect();
    plain
        .into_iter()
        .filter(|name| !inherited.contains(name))
        .map(str::to_string)
        .collect()
}

/// Whether a local class of `mro` is one of `names`.
fn names_a_local_class(mro: &[MroEntry<'_>], names: &[String]) -> bool {
    mro.iter()
        .any(|entry| matches!(entry, MroEntry::Local(key) if names.iter().any(|name| name == key)))
}

/// Whether `class` lists a unittest case class before `mixin`, so `TestCase`
/// precedes it in the method resolution order.
fn lists_case_before(class: &ast::StmtClassDef, mixin: &str) -> bool {
    class
        .bases
        .iter()
        .map_while(|base| expr_full_name(base).filter(|name| name != mixin))
        .any(|name| names_unittest_case_base(&name))
}

/// Whether `name` spells one of [`UNITTEST_CASE_BASES`], bare or through
/// `unittest`.
fn is_case_base(name: &str) -> bool {
    UNITTEST_CASE_BASES
        .iter()
        .any(|case| name == *case || name.strip_prefix("unittest.") == Some(*case))
}

/// The classes of one scope, by the last definition of each name.
struct ScopeClasses<'a> {
    /// Name -> (statement index, last definition).
    defs: BTreeMap<&'a str, (usize, &'a ast::StmtClassDef)>,
    /// Names defined more than once.
    redefined: BTreeSet<&'a str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MroEntry<'a> {
    Local(&'a str),
    /// A base this scope does not define before the class (an import, a
    /// forward reference, a redefined name): its members are unknown.
    External(String),
}

impl<'a> ScopeClasses<'a> {
    fn of(statements: &'a [Stmt]) -> Self {
        let mut defs = BTreeMap::new();
        let mut redefined = BTreeSet::new();
        for (index, stmt) in statements.iter().enumerate() {
            if let Stmt::ClassDef(class) = stmt
                && defs.insert(class.name.as_str(), (index, class)).is_some()
            {
                redefined.insert(class.name.as_str());
            }
        }
        Self { defs, redefined }
    }

    /// The bases of `name` in order, local when the scope defines the base
    /// exactly once and before `name`. `object` and the
    /// [`UNITTEST_CASE_BASES`] define no `test*` member and are left out.
    fn bases(&self, name: &str) -> Vec<MroEntry<'a>> {
        let mut bases = self.bases_and_case(name);
        bases.retain(|base| !matches!(base, MroEntry::External(name) if is_case_base(name)));
        bases
    }

    /// [`Self::bases`] with every unittest case base kept, as one external
    /// `TestCase`.
    fn bases_and_case(&self, name: &str) -> Vec<MroEntry<'a>> {
        let Some((index, class)) = self.defs.get(name) else {
            return Vec::new();
        };
        class
            .bases
            .iter()
            .filter_map(expr_full_name)
            .filter(|base| base != "object")
            .map(|base| match self.defs.get_key_value(base.as_str()) {
                _ if is_case_base(&base) => MroEntry::External("TestCase".to_string()),
                Some((&key, (base_index, _)))
                    if base_index < index && !self.redefined.contains(key) =>
                {
                    MroEntry::Local(key)
                }
                _ => MroEntry::External(base),
            })
            .collect()
    }

    fn local_bases(&self, name: &str) -> Vec<&'a str> {
        self.bases(name)
            .into_iter()
            .filter_map(|base| match base {
                MroEntry::Local(key) => Some(key),
                MroEntry::External(_) => None,
            })
            .collect()
    }

    /// `name` and its local ancestors, each once.
    fn ancestors_or_self(&self, name: &'a str) -> Vec<&'a str> {
        let mut seen: Vec<&'a str> = Vec::new();
        let mut stack = vec![name];
        while let Some(current) = stack.pop() {
            if !seen.contains(&current) {
                seen.push(current);
                stack.extend(self.local_bases(current));
            }
        }
        seen
    }

    /// Python's C3 linearization of `name`, or None when it does not exist.
    fn mro(&self, name: &'a str, visiting: &mut Vec<&'a str>) -> Option<Vec<MroEntry<'a>>> {
        self.linearize(name, visiting, &|name| self.bases(name))
    }

    /// The classes `self.member` is looked up in before `TestCase` or a base
    /// this scope does not define, in order, `name` first.
    fn classes_before_case(&self, name: &'a str) -> Vec<&'a ast::StmtClassDef> {
        self.linearize(name, &mut Vec::new(), &|name| self.bases_and_case(name))
            .unwrap_or_default()
            .into_iter()
            .map_while(|entry| match entry {
                MroEntry::Local(key) => self.defs.get(key).map(|(_, class)| *class),
                MroEntry::External(_) => None,
            })
            .collect()
    }

    fn linearize(
        &self,
        name: &'a str,
        visiting: &mut Vec<&'a str>,
        bases_of: &dyn Fn(&str) -> Vec<MroEntry<'a>>,
    ) -> Option<Vec<MroEntry<'a>>> {
        if visiting.contains(&name) {
            return None;
        }
        visiting.push(name);
        let bases = bases_of(name);
        let mut sequences: Vec<Vec<MroEntry<'a>>> = Vec::new();
        for base in &bases {
            sequences.push(match base {
                MroEntry::Local(key) => self.linearize(key, visiting, bases_of)?,
                MroEntry::External(_) => vec![base.clone()],
            });
        }
        sequences.push(bases);
        visiting.pop();
        let mut linear = vec![MroEntry::Local(name)];
        loop {
            sequences.retain(|sequence| !sequence.is_empty());
            if sequences.is_empty() {
                return Some(linear);
            }
            let head = sequences
                .iter()
                .map(|sequence| &sequence[0])
                .find(|candidate| {
                    !sequences
                        .iter()
                        .any(|sequence| sequence[1..].contains(candidate))
                })?
                .clone();
            for sequence in &mut sequences {
                if sequence[0] == head {
                    sequence.remove(0);
                }
            }
            linear.push(head);
        }
    }

    /// [`super::mixin_run_hooks::computed_members`] of `name` and its local
    /// ancestors.
    fn computed_members(&self, name: &'a str, statements: &[Stmt]) -> Vec<String> {
        self.ancestors_or_self(name)
            .into_iter()
            .filter_map(|key| self.defs.get(key))
            .flat_map(|(_, class)| super::mixin_run_hooks::computed_members(class, statements))
            .collect()
    }

    /// Whether a local class of `mro` defines what the runner calls in place
    /// of `TestCase`'s own ([`super::mixin_run_hooks::overrides_the_runner`]).
    fn overrides_the_runner(&self, mro: &[MroEntry<'a>]) -> bool {
        mro.iter().any(|entry| match entry {
            MroEntry::Local(key) => self
                .defs
                .get(key)
                .is_none_or(|(_, class)| super::mixin_run_hooks::overrides_the_runner(class)),
            MroEntry::External(_) => false,
        })
    }

    /// Whether a local class of `mro`, or a statement of the module naming
    /// one (or a base it does not define), may change how a test they run
    /// ends (`mixin_run_hooks.rs`).
    fn may_change_the_run(
        &self,
        mro: &[MroEntry<'a>],
        statements: &[Stmt],
        source: &str,
        imports: &[PythonImport],
    ) -> bool {
        let names: Vec<&str> = mro
            .iter()
            .map(|entry| match entry {
                MroEntry::Local(key) => *key,
                MroEntry::External(base) => base.as_str(),
            })
            .collect();
        super::mixin_run_hooks::module_may_change_the_run(statements, &names)
            || mro.iter().any(|entry| match entry {
                MroEntry::Local(key) => self.defs.get(key).is_none_or(|(_, class)| {
                    super::mixin_run_hooks::may_change_the_run(
                        class,
                        source.get(std::ops::Range::<usize>::from(class.range)),
                        imports,
                    )
                }),
                MroEntry::External(_) => false,
            })
    }

    /// The class `member` resolves to along `mro`, or None when it is
    /// missing or an external base comes first.
    fn resolve_member(&self, mro: &[MroEntry<'a>], member: &str) -> Option<&'a str> {
        for entry in mro {
            match entry {
                MroEntry::Local(key) => {
                    if self
                        .defs
                        .get(key)
                        .is_some_and(|(_, class)| test_member_names(class).contains(member))
                    {
                        return Some(key);
                    }
                }
                MroEntry::External(_) => return None,
            }
        }
        None
    }
}

/// The `__test__` binding that decides whether pytest collects `name`, when
/// it may not: pytest reads the attribute through the class hierarchy, so the
/// first class along the MRO that binds it decides, and an intermediate
/// literal `True` re-enables collection for its subclasses. When the MRO is
/// unavailable or an external base precedes any binding, any ancestor that is
/// not provably `True` counts, as an unresolved binding (fail-closed): only a
/// fully local MRO whose deciding binding is a literal `False` is `Off`.
///
/// A deciding literal `False` is `Off` only when nothing on the hierarchy can
/// rebind `__test__` at class creation (no class decorator, metaclass keyword,
/// `__init_subclass__` or external base anywhere on the MRO) and every
/// `__test__` mention in the module is a direct binding (`settle_switch`).
fn class_switched_off<'a>(
    scope: &ScopeClasses<'a>,
    name: &'a str,
    source: &str,
) -> Option<super::test_activation::TestSwitch> {
    use super::test_activation::{TestSwitch, settle_switch, test_switch};
    let switch_of = |key: &str| {
        scope
            .defs
            .get(key)
            .map(|(_, class)| test_switch(&class.body))
    };
    if let Some(mro) = scope.mro(name, &mut Vec::new()) {
        let hierarchy_is_static = mro.iter().all(|entry| match entry {
            MroEntry::Local(key) => scope.defs.get(key).is_some_and(|(_, class)| {
                class.decorator_list.is_empty()
                    && class.keywords.is_empty()
                    && !class.body.iter().any(|stmt| {
                        matches!(stmt, Stmt::FunctionDef(def) if def.name.as_str() == "__init_subclass__")
                    })
            }),
            MroEntry::External(base) => base == "object",
        });
        for entry in &mro {
            let MroEntry::Local(key) = entry else {
                break;
            };
            match switch_of(key) {
                Some(TestSwitch::Enabled) => return None,
                Some(TestSwitch::Off) if hierarchy_is_static => {
                    return Some(settle_switch(TestSwitch::Off, source));
                }
                Some(TestSwitch::Off | TestSwitch::Disabled) => return Some(TestSwitch::Disabled),
                _ => {}
            }
        }
    }
    let switches: Vec<TestSwitch> = scope
        .ancestors_or_self(name)
        .iter()
        .filter_map(|ancestor| switch_of(ancestor))
        .collect();
    match switches.first() {
        Some(TestSwitch::Enabled) => None,
        _ => switches
            .iter()
            .any(|switch| matches!(switch, TestSwitch::Off | TestSwitch::Disabled))
            .then_some(TestSwitch::Disabled),
    }
}

/// A class pytest will not collect as a test class: it defines `__init__` or
/// `__new__`, or a dataclass decorator generates `__init__`.
fn blocks_pytest_collection(class: &ast::StmtClassDef) -> bool {
    class.body.iter().any(|stmt| {
        matches!(
            stmt,
            Stmt::FunctionDef(function) if matches!(function.name.as_str(), "__init__" | "__new__")
        ) || matches!(
            stmt,
            Stmt::AsyncFunctionDef(function) if matches!(function.name.as_str(), "__init__" | "__new__")
        )
    }) || class.decorator_list.iter().any(|decorator| {
        let callee = match decorator {
            Expr::Call(call) => call.func.as_ref(),
            other => other,
        };
        expr_full_name(callee).is_some_and(|name| {
            name == "dataclass"
                || name.ends_with(".dataclass")
                || matches!(name.as_str(), "attr.s" | "attr.attrs" | "attrs.define" | "attrs.frozen" | "define" | "frozen")
        })
    })
}

/// Whether a base spelled `name` names a unittest case base the way class
/// collection reads it: bare, or through any module.
pub(super) fn names_unittest_case_base(name: &str) -> bool {
    UNITTEST_CASE_BASES.iter().any(|case| {
        name == *case
            || name
                .strip_suffix(case)
                .is_some_and(|module| module.ends_with('.'))
    })
}

/// The `test*` names a class body binds: methods, and class-level
/// assignments that override an inherited test (`test_x = None`).
fn test_member_names(class: &ast::StmtClassDef) -> BTreeSet<&str> {
    let mut names = BTreeSet::new();
    for stmt in &class.body {
        match stmt {
            Stmt::FunctionDef(function) => {
                names.insert(function.name.as_str());
            }
            Stmt::AsyncFunctionDef(function) => {
                names.insert(function.name.as_str());
            }
            Stmt::ClassDef(nested) => {
                names.insert(nested.name.as_str());
            }
            // `test_case, flag = None, False` binds `test_case` as surely as
            // `test_case = None` does: the loader then finds no method.
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    bound_target_names(target, &mut names);
                }
            }
            Stmt::AnnAssign(assign) => bound_target_names(&assign.target, &mut names),
            Stmt::AugAssign(assign) => bound_target_names(&assign.target, &mut names),
            _ => {}
        }
    }
    names.retain(|name| name.starts_with("test"));
    names
}

/// The names an assignment target binds, through tuple, list and starred
/// unpacking. Attribute and subscript targets bind no class-body name.
fn bound_target_names<'a>(target: &'a Expr, names: &mut BTreeSet<&'a str>) {
    match target {
        Expr::Name(name) => {
            names.insert(name.id.as_str());
        }
        Expr::Tuple(tuple) => {
            for element in &tuple.elts {
                bound_target_names(element, names);
            }
        }
        Expr::List(list) => {
            for element in &list.elts {
                bound_target_names(element, names);
            }
        }
        Expr::Starred(starred) => bound_target_names(&starred.value, names),
        _ => {}
    }
}

/// Whether a class body binds a name only through statements
/// [`test_member_names`] reads, so a member it does not list is one the class
/// does not define. A loop, `with`, `if`, `try`, import, `del` or `match`
/// in the body can bind or unbind a `test*` name another way; an inherited
/// member behind such a class is not collected from another module. So can an
/// assignment expression the body evaluates (`x = (test_case := None)`).
fn class_body_bindings_are_read(class: &ast::StmtClassDef) -> bool {
    class.body.iter().all(|stmt| {
        if class_scope_expressions(stmt).any(binds_by_assignment_expression) {
            return false;
        }
        matches!(
            stmt,
            Stmt::FunctionDef(_)
                | Stmt::AsyncFunctionDef(_)
                | Stmt::ClassDef(_)
                | Stmt::Assign(_)
                | Stmt::AnnAssign(_)
                | Stmt::AugAssign(_)
                | Stmt::Pass(_)
        ) || matches!(stmt, Stmt::Expr(expr) if matches!(expr.value.as_ref(), Expr::Constant(_)))
    })
}

/// The expressions a class-body statement evaluates in the class scope: an
/// assigned value, and a definition's decorators and parameter defaults.
fn class_scope_expressions(stmt: &Stmt) -> Box<dyn Iterator<Item = &Expr> + '_> {
    fn defaults(args: &ast::Arguments) -> impl Iterator<Item = &Expr> {
        args.posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
            .filter_map(|arg| arg.default.as_deref())
    }
    match stmt {
        Stmt::Assign(assign) => Box::new(assign.targets.iter().chain([assign.value.as_ref()])),
        Stmt::AnnAssign(assign) => Box::new(
            [assign.annotation.as_ref()]
                .into_iter()
                .chain(assign.value.as_deref()),
        ),
        Stmt::AugAssign(assign) => Box::new([assign.value.as_ref()].into_iter()),
        Stmt::FunctionDef(function) => Box::new(
            function
                .decorator_list
                .iter()
                .chain(defaults(&function.args)),
        ),
        Stmt::AsyncFunctionDef(function) => Box::new(
            function
                .decorator_list
                .iter()
                .chain(defaults(&function.args)),
        ),
        Stmt::ClassDef(nested) => Box::new(nested.decorator_list.iter().chain(&nested.bases)),
        _ => Box::new(std::iter::empty()),
    }
}

fn binds_by_assignment_expression(expr: &Expr) -> bool {
    let mut found = false;
    super::module_constants::walk_expr(expr, &mut |inner| {
        found |= matches!(inner, Expr::NamedExpr(_));
    });
    found
}

/// Names of decorators written as a call, whose result (not the named
/// function) wraps the owner.
fn called_decorator_names(decorators: &[Expr]) -> Vec<String> {
    decorators
        .iter()
        .filter(|decorator| matches!(decorator, Expr::Call(_)))
        .filter_map(expr_full_name)
        .collect()
}

pub(super) fn decorator_names(decorators: &[Expr]) -> Vec<String> {
    decorators.iter().filter_map(expr_full_name).collect()
}
fn collect_static_route_paths(source: &str, decorators: &[Expr]) -> Vec<String> {
    decorators
        .iter()
        .filter_map(|decorator| {
            let name = expr_full_name(decorator)?;
            if !is_static_route_decorator(&name) {
                return None;
            }
            route_decorator_literal_argument(source, decorator, &name)
        })
        .collect()
}

/// The receiver each static route decorator hangs off (`app` in `@app.get`),
/// index-aligned with `collect_static_route_paths`.
fn collect_static_route_receivers(source: &str, decorators: &[Expr]) -> Vec<String> {
    decorators
        .iter()
        .filter_map(|decorator| {
            let name = expr_full_name(decorator)?;
            if !is_static_route_decorator(&name) {
                return None;
            }
            route_decorator_literal_argument(source, decorator, &name)?;
            Some(
                name.rsplit_once('.')
                    .map(|(receiver, _)| receiver.to_string())
                    .unwrap_or_default(),
            )
        })
        .collect()
}

/// The HTTP verbs each static route decorator accepts, index-aligned with
/// `collect_static_route_paths`. A verb decorator (`@app.post`) names its own
/// verb; a GET route also serves HEAD. `route` and `api_route` name verbs only
/// through a literal `methods=[...]`; without one, or with a non-literal one,
/// the entry is empty and the verb is unknown rather than guessed.
fn collect_static_route_methods(source: &str, decorators: &[Expr]) -> Vec<Vec<String>> {
    decorators
        .iter()
        .filter_map(|decorator| {
            let name = expr_full_name(decorator)?;
            if !is_static_route_decorator(&name) {
                return None;
            }
            route_decorator_literal_argument(source, decorator, &name)?;
            let verb = name.rsplit('.').next().unwrap_or_default();
            Some(match verb {
                "get" => vec!["get".to_string(), "head".to_string()],
                "post" | "put" | "patch" | "delete" | "options" | "head" => {
                    vec![verb.to_string()]
                }
                "route" | "api_route" => route_decorator_literal_methods(decorator),
                _ => Vec::new(),
            })
        })
        .collect()
}

/// Lowercase verbs from the decorator call's own `methods=[...]` /
/// `methods=(...)` keyword, read from the parsed arguments so a `methods`
/// inside another call's keywords, a string, or a comment is never mistaken
/// for it. Empty (unknown) when the keyword is absent, when the call forwards
/// `**kwargs`, or when the value is anything but a plain list or tuple of
/// string constants.
fn route_decorator_literal_methods(decorator: &Expr) -> Vec<String> {
    let Expr::Call(call) = decorator else {
        return Vec::new();
    };
    if call.keywords.iter().any(|keyword| keyword.arg.is_none()) {
        return Vec::new();
    }
    let Some(keyword) = call.keywords.iter().find(|keyword| {
        keyword
            .arg
            .as_ref()
            .is_some_and(|arg| arg.as_str() == "methods")
    }) else {
        return Vec::new();
    };
    let elements = match &keyword.value {
        Expr::List(list) => &list.elts,
        Expr::Tuple(tuple) => &tuple.elts,
        _ => return Vec::new(),
    };
    let mut verbs = Vec::new();
    for element in elements {
        match element {
            Expr::Constant(constant) => match &constant.value {
                Constant::Str(verb)
                    if !verb.is_empty() && verb.bytes().all(|byte| byte.is_ascii_alphabetic()) =>
                {
                    verbs.push(verb.to_ascii_lowercase());
                }
                _ => return Vec::new(),
            },
            _ => return Vec::new(),
        }
    }
    // A GET route also serves HEAD (Flask and Starlette add it).
    if verbs.iter().any(|verb| verb == "get") && !verbs.iter().any(|verb| verb == "head") {
        verbs.push("head".to_string());
    }
    verbs
}

fn collect_dynamic_route_decorators(source: &str, decorators: &[Expr]) -> Vec<String> {
    decorators
        .iter()
        .filter_map(|decorator| {
            let name = expr_full_name(decorator)?;
            if !is_static_route_decorator(&name) {
                return None;
            }
            route_decorator_literal_argument(source, decorator, &name)
                .is_none()
                .then_some(name)
        })
        .collect()
}

fn route_decorator_literal_argument(source: &str, decorator: &Expr, name: &str) -> Option<String> {
    let text = text_for_range(source, decorator.range());
    let after_name = text
        .strip_prefix(name)
        .or_else(|| text.find(name).and_then(|idx| text.get(idx + name.len()..)))?;
    first_parenthesized_string_argument(after_name.trim_start())
}

#[cfg(test)]
mod tests;
