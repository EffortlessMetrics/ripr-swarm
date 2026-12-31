//! Same-module bare-call facts for Python function and method owners.
//!
//! Records the names an owner's body calls as bare `name(` calls, so a test
//! that calls a same-module caller of a changed helper can be related to it
//! with a weak `helper_owner_call` relation (#4568). Attribute calls, names the
//! body rebinds, parameters, calls inside comments or strings, and nested
//! definitions' own names are not edges. Facts are textual and advisory: a
//! missing edge only withholds a weak relation, never grants an oracle.
//!
//! The text is the owner's whole span, so a call inside a nested `def` or
//! lambda counts as an edge of the enclosing owner (an over-approximation;
//! the relation it feeds stays weak). Call-site shape is shared with
//! `contains_call_name` through `is_bare_call_site`. The route-helper
//! relation (#14150) claims the handler itself calls the helper, so it reads
//! [`own_scope_callees`] instead: the same call-site reading over the
//! handler's own scope, with the scopes it runs only by calling or iterating
//! them removed by the extents of the parse the adapter already made, and with
//! the names that scope binds read from the same parse. The calls the scope
//! awaits are kept beside the calls, because the body of a coroutine function
//! runs only through an awaited call (#15882 review).

use rustpython_parser::ast::{Arguments, Comprehension, Expr, ExprContext, Ranged, Stmt};
use rustpython_parser::text_size::{TextRange, TextSize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use std::path::Path;

use super::module_constants::{walk_arguments, walk_expr};
use super::related_tests::{
    BareCallSiteReader, is_bare_call_site, is_python_identifier_char, text_binds_name,
};
use super::{PythonImport, PythonParameter};

/// Most distinct callee names kept per owner, so a generated body cannot make
/// the fact unbounded.
const MAX_CALLEES: usize = 64;

const NON_CALL_KEYWORDS: &[&str] = &[
    "if", "elif", "while", "for", "return", "and", "or", "not", "in", "is", "assert", "yield",
    "await", "lambda", "with", "except", "raise", "else", "del", "print", "match", "case",
];

/// Sorted, de-duplicated names `owner_text` calls as bare `name(` calls.
pub(super) fn bare_callees(owner_text: &str, parameters: &[PythonParameter]) -> Vec<String> {
    bare_callees_in(owner_text, parameters, &mut |name| {
        text_binds_name(owner_text, name)
    })
}

/// Sorted, de-duplicated `receiver.name` spellings `owner_text` calls as
/// `receiver.name(` (#17854). The receiver is one bare name: not itself an
/// attribute (`a.b.name(`), not a parameter (`self`, `cls` and any other),
/// and not a name the text binds, so it can only be a module-level binding
/// such as an imported module. The call site is read like a bare call's:
/// outside comments, strings and docstrings.
pub(super) fn attribute_callees(owner_text: &str, parameters: &[PythonParameter]) -> Vec<String> {
    let mut callees: Vec<String> = Vec::new();
    for (open, _) in owner_text.match_indices('(') {
        let prefix = &owner_text[..open];
        let Some(name_start) = identifier_start(prefix) else {
            continue;
        };
        let Some(receiver_end) = prefix[..name_start].strip_suffix('.').map(str::len) else {
            continue;
        };
        let Some(receiver_start) = identifier_start(&prefix[..receiver_end]) else {
            continue;
        };
        let receiver = &prefix[receiver_start..receiver_end];
        let name = &prefix[name_start..];
        if receiver.chars().next().is_none_or(|ch| ch.is_ascii_digit())
            || name.chars().next().is_none_or(|ch| ch.is_ascii_digit())
            || parameters
                .iter()
                .any(|parameter| parameter.name == receiver)
            || !is_bare_call_site(owner_text, receiver_start)
            || text_binds_name(owner_text, receiver)
        {
            continue;
        }
        let spelled = format!("{receiver}.{name}");
        if callees.contains(&spelled) {
            continue;
        }
        callees.push(spelled);
        if callees.len() >= MAX_CALLEES {
            break;
        }
    }
    callees.sort();
    callees
}

/// Byte offset where the identifier that ends `prefix` starts.
fn identifier_start(prefix: &str) -> Option<usize> {
    prefix
        .char_indices()
        .rev()
        .take_while(|(_, ch)| is_python_identifier_char(*ch))
        .last()
        .map(|(index, _)| index)
}

/// The bare `name(` calls of a routed handler's own scope, and among them
/// the ones it awaits.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct OwnScopeCalls {
    /// Sorted, de-duplicated names the scope calls.
    pub(super) callees: Vec<String>,
    /// Sorted, de-duplicated names the scope awaits a call of: an `await` of
    /// a call of a bare name in the scope's own code. The body of a coroutine
    /// function runs through such a call, and through others that are not
    /// read: a coroutine the handler hands to something that awaits it.
    pub(super) awaited: Vec<String>,
}

/// [`bare_callees`] with the call sites read from `call_text` and `bound`
/// deciding, for each name, that something binds it and it is not a call of
/// what the name was bound to before.
fn bare_callees_in(
    call_text: &str,
    parameters: &[PythonParameter],
    bound: &mut impl FnMut(&str) -> bool,
) -> Vec<String> {
    let mut callees: Vec<String> = Vec::new();
    let mut bound_once: HashMap<&str, bool> = HashMap::new();
    let mut call_sites = BareCallSiteReader::new();
    for (open, _) in call_text.match_indices('(') {
        let prefix = &call_text[..open];
        let Some(start) = prefix
            .char_indices()
            .rev()
            .take_while(|(_, ch)| is_python_identifier_char(*ch))
            .last()
            .map(|(index, _)| index)
        else {
            continue;
        };
        let name = &prefix[start..];
        if name.chars().next().is_none_or(|ch| ch.is_ascii_digit())
            || NON_CALL_KEYWORDS.contains(&name)
            || parameters.iter().any(|parameter| parameter.name == name)
            || !call_sites.is_bare_call_site(call_text, start)
        {
            continue;
        }
        let name_is_bound = *bound_once.entry(name).or_insert_with(|| bound(name));
        if name_is_bound {
            continue;
        }
        if callees.iter().any(|existing| existing == name) {
            continue;
        }
        callees.push(name.to_string());
        if callees.len() >= MAX_CALLEES {
            break;
        }
    }
    callees.sort();
    callees
}

/// Sorted, de-duplicated names the handler's own scope calls as bare `name(`
/// calls (#14150). The route-helper relation reads this, because it claims
/// the handler itself calls the helper; the relations that fed
/// [`bare_callees`] before keep that reading.
///
/// `body` is the handler's statement list from the parse of `source`, and
/// what is read is what runs while the handler runs. Python defers three
/// things to a later call or iteration, and each is blanked out by its
/// parsed extent: the block of a nested function, whose decorators,
/// defaults and annotations do run where the handler runs and are read; the
/// body of a `lambda`; and the element, targets, conditions and later
/// iterables of a generator expression, whose first iterable is evaluated
/// where it is written and is read. A list, set or dict display runs at
/// once, in a scope of its own: it stays, and only each call in it to a
/// name that is one of its targets is blanked, which is a call of that
/// local and not of the module helper. A class is blanked whole: its block
/// runs at once, but in a namespace of its own, which is not read. The
/// prune withholds, never grants. The extents come from the one parse the
/// adapter made, so the spelling of a line, its indentation and an `await`
/// do not matter.
///
/// A name is not a call when the handler's own scope binds it, read from the
/// same parse ([`own_scope_binds`]): a nested `def is_adult` shadows an
/// imported `is_adult`, and the handler's own `is_adult(30)` then calls that
/// one. The call site itself is read by the shared reader, [`bare_callees`],
/// so a name and its parenthesis must be adjacent. A call the scope awaits is
/// also named ([`OwnScopeCalls::awaited`]).
pub(super) fn own_scope_callees(
    source: &str,
    body: &[Stmt],
    parameters: &[PythonParameter],
) -> OwnScopeCalls {
    let Some(span) = span_of(body) else {
        return OwnScopeCalls::default();
    };
    let start = usize::from(read_start(span, body));
    let Some(text) = source.get(start..usize::from(span.end())) else {
        return OwnScopeCalls::default();
    };
    let mut bytes = text.as_bytes().to_vec();
    // Spaces for the scope's own bytes; line ends stay, so the call-site
    // reader still finds the handler's lines where they are.
    // Every extent blanked is kept: an awaited call inside one is not the
    // scope's own.
    let mut blanked: Vec<TextRange> = Vec::new();
    let blank = |bytes: &mut Vec<u8>, blanked: &mut Vec<TextRange>, range: TextRange| {
        blanked.push(range);
        let from = usize::from(range.start()).saturating_sub(start);
        let to = usize::from(range.end()).saturating_sub(start);
        if let Some(scope) = bytes.get_mut(from..to) {
            for byte in scope {
                if *byte != b'\n' && *byte != b'\r' {
                    *byte = b' ';
                }
            }
        }
    };
    let blank_local_calls = |bytes: &mut Vec<u8>,
                             blanked: &mut Vec<TextRange>,
                             parts: Vec<TextRange>,
                             generators: &[Comprehension]| {
        let mut names: Vec<String> = Vec::new();
        for generator in generators {
            bind_target(&generator.target, &mut |name| names.push(name.to_owned()));
        }
        for part in parts {
            let Some(text) = source.get(usize::from(part.start())..usize::from(part.end())) else {
                continue;
            };
            for (from, to) in calls_of_names(text, &names) {
                blank(
                    bytes,
                    blanked,
                    TextRange::new(
                        part.start() + TextSize::from(from as u32),
                        part.start() + TextSize::from(to as u32),
                    ),
                );
            }
        }
    };
    own_scope_expressions(body, &mut |expr| match expr {
        Expr::Lambda(lambda) => blank(&mut bytes, &mut blanked, lambda.body.range()),
        Expr::GeneratorExp(expression) => {
            blank(&mut bytes, &mut blanked, expression.elt.range());
            for (index, generator) in expression.generators.iter().enumerate() {
                blank(&mut bytes, &mut blanked, generator.target.range());
                for condition in &generator.ifs {
                    blank(&mut bytes, &mut blanked, condition.range());
                }
                // Python evaluates the first iterable where the expression
                // is written, and the others when the generator runs.
                if index > 0 {
                    blank(&mut bytes, &mut blanked, generator.iter.range());
                }
            }
        }
        Expr::ListComp(list) => blank_local_calls(
            &mut bytes,
            &mut blanked,
            comprehension_parts(&list.elt, None, &list.generators),
            &list.generators,
        ),
        Expr::SetComp(set) => blank_local_calls(
            &mut bytes,
            &mut blanked,
            comprehension_parts(&set.elt, None, &set.generators),
            &set.generators,
        ),
        Expr::DictComp(dict) => blank_local_calls(
            &mut bytes,
            &mut blanked,
            comprehension_parts(&dict.key, Some(&dict.value), &dict.generators),
            &dict.generators,
        ),
        _ => {}
    });
    // A nested function's block runs only when it is called; its
    // decorators, defaults and annotations run where the handler runs.
    // The block is blanked from its first statement's first decorator: a
    // decorated definition there has an extent that starts at `def`, and
    // its decorators run only when the block runs.
    let blank_block = |bytes: &mut Vec<u8>, blanked: &mut Vec<TextRange>, block: &[Stmt]| {
        if let Some(span) = span_of(block) {
            blank(
                bytes,
                blanked,
                TextRange::new(read_start(span, block), span.end()),
            );
        }
    };
    super::module_constants::visit_statements(body, &mut |stmt| match stmt {
        Stmt::FunctionDef(function) => blank_block(&mut bytes, &mut blanked, &function.body),
        Stmt::AsyncFunctionDef(function) => blank_block(&mut bytes, &mut blanked, &function.body),
        Stmt::ClassDef(class) => blank(&mut bytes, &mut blanked, class.range()),
        _ => {}
    });
    let Some(own) = String::from_utf8(bytes).ok() else {
        return OwnScopeCalls::default();
    };
    let callees = bare_callees_in(&own, parameters, &mut |name| own_scope_binds(body, name));
    // The calls the scope awaits, read from the same parse: an `await` of a
    // call of a bare name, outside the extents blanked above. Read from the
    // parse, a comment or a string that ends with the keyword deceives it no
    // more than a line above the call.
    let mut awaited: Vec<String> = Vec::new();
    own_scope_expressions(body, &mut |expr| {
        let Expr::Await(awaited_call) = expr else {
            return;
        };
        let Expr::Call(call) = &*awaited_call.value else {
            return;
        };
        let Expr::Name(name) = &*call.func else {
            return;
        };
        if !blanked
            .iter()
            .any(|range| range.contains_range(expr.range()))
        {
            awaited.push(name.id.to_string());
        }
    });
    OwnScopeCalls {
        awaited: callees
            .iter()
            .filter(|callee| awaited.contains(callee))
            .cloned()
            .collect(),
        callees,
    }
}

/// Sorted, de-duplicated names a scope lets escape as a value (#18171): a bare
/// `name` in a position where something else may later call it, so the call
/// that runs it is not spelled where the name is. The positions are a call
/// argument or keyword value (`partial(fn, 1)`, `register(fn)`), a dict, list,
/// tuple or set element, a comprehension element, a `return`, `yield` or
/// `lambda` body value (through a conditional or `or`), the subscripted or
/// `.get`/`.items`/`.values` base of a read, an iterable, a store into an
/// attribute or subscript, a parameter default, or a conditional callee.
/// Simple aliases are followed back from calls or escaping uses (#19110).
/// Anything else is not an escape: a comparison or `is` operand, an
/// attribute base (`name.__name__`), an operand, an unused assignment. A name
/// a `lambda` or comprehension binds shadows within it, and a parameter or a
/// name the scope binds is not a module name. The parse reads a comment, a
/// string and an attribute (`obj.name`) as no reference. Facts are advisory:
/// they name an untraced reach path, never grant credit.
pub(super) fn own_scope_value_refs(body: &[Stmt], args: &Arguments) -> Vec<String> {
    let mut state = ValueRefs::default();
    own_scope_statements(body, &mut |stmt| match stmt {
        Stmt::Return(stmt) => {
            if let Some(value) = &stmt.value {
                state.escape(value);
            }
        }
        Stmt::For(stmt) => state.escape(&stmt.iter),
        Stmt::AsyncFor(stmt) => state.escape(&stmt.iter),
        Stmt::Assign(assign) => {
            for target in &assign.targets {
                state.assignment(target, &assign.value);
            }
        }
        Stmt::AnnAssign(assign) => {
            if let Some(value) = &assign.value {
                state.assignment(&assign.target, value);
            }
        }
        Stmt::FunctionDef(function) => state.record_defaults(&function.args),
        Stmt::AsyncFunctionDef(function) => state.record_defaults(&function.args),
        _ => {}
    });
    own_scope_expressions(body, &mut |expr| state.visit(expr));
    let mut refs = state.finish();
    if !refs.is_empty() {
        let mut bound: BTreeSet<String> = argument_names(args).collect();
        own_scope_bindings(body, &mut |name| {
            bound.insert(name.to_string());
        });
        refs.retain(|name| !bound.contains(name));
    }
    // Defaults are evaluated in the defining scope. In `f(target=target)`
    // the parameter and assignments in f's body cannot hide this reference.
    let mut defaults = ValueRefs::default();
    defaults.record_defaults(args);
    refs.extend(defaults.finish());
    refs.sort();
    refs.dedup();
    refs.truncate(MAX_CALLEES);
    refs
}

fn argument_names(args: &Arguments) -> impl Iterator<Item = String> {
    args.posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .map(|arg| arg.def.arg.to_string())
        .chain(args.vararg.iter().map(|arg| arg.arg.to_string()))
        .chain(args.kwarg.iter().map(|arg| arg.arg.to_string()))
}

/// Sorted, de-duplicated names the scope calls through a local alias
/// (#19035): `alias = name` (or `alias: T = name`) in the scope's own
/// statements, and a bare `alias(...)` call in its own expressions. Branches
/// are not read, so `if m: f = a` / `else: f = b` then `f(x)` yields both `a`
/// and `b`, the same over-approximation the textual callee list makes. A
/// parameter, a name the scope binds itself and the alias's own name are left
/// out, so only a name that resolves outside the scope remains. Read only by
/// the caller walk to make a reach edge; never an oracle.
pub(super) fn own_scope_alias_calls(body: &[Stmt], parameters: &[PythonParameter]) -> Vec<String> {
    let mut aliases: Vec<(String, String)> = Vec::new();
    own_scope_statements(body, &mut |stmt| match stmt {
        Stmt::Assign(assign) => {
            if let ([Expr::Name(alias)], Expr::Name(name)) =
                (assign.targets.as_slice(), &*assign.value)
            {
                aliases.push((alias.id.to_string(), name.id.to_string()));
            }
        }
        Stmt::AnnAssign(assign) => {
            if let (Expr::Name(alias), Some(Expr::Name(name))) =
                (&*assign.target, assign.value.as_deref())
            {
                aliases.push((alias.id.to_string(), name.id.to_string()));
            }
        }
        _ => {}
    });
    if aliases.is_empty() {
        return Vec::new();
    }
    // A `lambda` parameter or comprehension target of the alias's name takes
    // the call: `[a(v) for a in v]` never runs what `a` held outside (#21313).
    let mut uses = ValueRefs::default();
    own_scope_expressions(body, &mut |expr| uses.visit(expr));
    let called: Vec<String> = uses
        .called
        .into_iter()
        .filter(|(name, range)| !shadowed(&uses.shadows, name, *range))
        .map(|(name, _)| name)
        .collect();
    let mut names: Vec<String> = aliases
        .into_iter()
        .filter(|(alias, name)| {
            alias != name
                && called.contains(alias)
                && !parameters.iter().any(|parameter| &parameter.name == name)
                && !own_scope_binds(body, name)
        })
        .map(|(_, name)| name)
        .collect();
    names.sort();
    names.dedup();
    names.truncate(MAX_CALLEES);
    names
}

/// The `from M import name [as local]` statements of a function's own scope
/// whose `local` the function's body calls as a bare `local(...)`, in its own
/// scope or in a nested `def`, `lambda` or class, and that nothing else binds
/// anywhere in the function (#19926): `cached` in `def cached(cache):
/// from ._impl import _pick; return _pick(cache)`. Such a call can only run
/// what the import bound, as a call under a module-level import of the name
/// can, so the cross-module caller relation (#12955) reads it the same way.
///
/// No entry for a name that is a parameter (`*args` and `**kwargs` too), that the own scope binds a second
/// time (another import, an assignment, a loop target, a `def`), that a
/// `global` declaration hands to the module, or that any nested scope binds
/// itself (a parameter, a local, a `nonlocal`, a comprehension target): a
/// call of that name may run something else. An import inside a nested scope
/// is not read, and a call in the function's own decorators or parameter
/// defaults, which runs at module scope, is not a call of the import. Read
/// only by the caller walk to make a reach edge; never an oracle.
pub(super) fn own_scope_import_callees(
    file: &Path,
    args: &rustpython_parser::ast::Arguments,
    body: &[Stmt],
) -> Vec<PythonImport> {
    let mut imports: Vec<PythonImport> = Vec::new();
    own_scope_statements(body, &mut |stmt| {
        if let Stmt::ImportFrom(import) = stmt {
            let source_module = super::owners_tests::import_source_module(file, import);
            for alias in &import.names {
                let imported = alias.name.to_string();
                if imported == "*" {
                    continue;
                }
                imports.push(PythonImport {
                    alias: alias
                        .asname
                        .as_ref()
                        .map_or_else(|| imported.clone(), |name| name.to_string()),
                    imported,
                    source_module: source_module.clone(),
                });
            }
        }
    });
    if imports.is_empty() {
        return Vec::new();
    }
    let mut called: Vec<String> = Vec::new();
    bare_calls_in_every_scope(body, &mut called);
    let mut callees: Vec<PythonImport> = imports
        .into_iter()
        .filter(|import| {
            let local = import.alias.as_str();
            called.iter().any(|name| name == local)
                && !arguments_bind(args, local)
                && own_scope_binding_count(body, local) == 1
                && !declares_global(body, local)
                && !nested_scope_binds(body, local)
                && !any_walrus_binds(body, local)
        })
        .collect();
    callees.sort_by(|left, right| left.alias.cmp(&right.alias));
    callees.dedup_by(|left, right| left.alias == right.alias);
    callees.truncate(MAX_CALLEES);
    callees
}

/// The bare `name(...)` calls of the scope that holds `statements` and of
/// every scope nested in it, lambda defaults included.
fn bare_calls_in_every_scope(statements: &[Stmt], out: &mut Vec<String>) {
    every_scope_expression(statements, &mut |expr| {
        if let Expr::Call(call) = expr
            && let Expr::Name(name) = &*call.func
        {
            out.push(name.id.to_string());
        }
    });
}

/// Every expression of the scope that holds `statements` and of every scope
/// nested in it, by [`own_scope_expressions_and_lambda_defaults`].
fn every_scope_expression(statements: &[Stmt], visit: &mut dyn FnMut(&Expr)) {
    own_scope_expressions_and_lambda_defaults(statements, visit);
    own_scope_statements(statements, &mut |stmt| match stmt {
        Stmt::FunctionDef(function) => every_scope_expression(&function.body, visit),
        Stmt::AsyncFunctionDef(function) => every_scope_expression(&function.body, visit),
        Stmt::ClassDef(class) => every_scope_expression(&class.body, visit),
        _ => {}
    });
}

/// [`own_scope_expressions`] plus the parameter defaults of every `lambda`
/// it reaches, at any depth, and the parameter annotations of nested `def`s.
/// Python evaluates both in the scope that creates the lambda or runs the
/// `def`, and `walk_expr` and `walk_arguments` do not visit them (#19926
/// review).
fn own_scope_expressions_and_lambda_defaults(statements: &[Stmt], visit: &mut dyn FnMut(&Expr)) {
    own_scope_expressions(statements, &mut |expr| {
        visit_with_lambda_defaults(expr, visit);
    });
    // A nested `def`'s parameter annotations also run in this scope when the
    // `def` runs, and `walk_arguments` reads only the star parameters' ones
    // (#19926 review).
    own_scope_statements(statements, &mut |stmt| {
        let args = match stmt {
            Stmt::FunctionDef(function) => &function.args,
            Stmt::AsyncFunctionDef(function) => &function.args,
            _ => return,
        };
        for annotation in args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
            .filter_map(|arg| arg.def.annotation.as_deref())
        {
            walk_expr(annotation, &mut |inner| {
                visit_with_lambda_defaults(inner, visit)
            });
        }
    });
}

fn visit_with_lambda_defaults(expr: &Expr, visit: &mut dyn FnMut(&Expr)) {
    visit(expr);
    if let Expr::Lambda(lambda) = expr {
        walk_arguments(&lambda.args, &mut |inner| {
            visit_with_lambda_defaults(inner, visit);
        });
    }
}

/// Whether an assignment expression anywhere in the function, in any scope
/// or lambda default, targets `name`. Read fail-closed: a walrus in a lambda
/// default binds in the scope that creates the lambda, which
/// [`own_scope_bindings`] does not see.
fn any_walrus_binds(statements: &[Stmt], name: &str) -> bool {
    let mut found = false;
    every_scope_expression(statements, &mut |expr| {
        if let Expr::NamedExpr(named) = expr {
            bind_target(&named.target, &mut |bound| found |= bound == name);
        }
    });
    found
}

/// How many bindings of `name` the scope that holds `statements` makes, by
/// [`own_scope_bindings`].
fn own_scope_binding_count(statements: &[Stmt], name: &str) -> usize {
    let mut count = 0usize;
    own_scope_bindings(statements, &mut |bound| {
        if bound == name {
            count += 1;
        }
    });
    count
}

/// Whether the scope that holds `statements` declares `name` `global`.
fn declares_global(statements: &[Stmt], name: &str) -> bool {
    let mut found = false;
    own_scope_statements(statements, &mut |stmt| {
        if let Stmt::Global(global) = stmt {
            found |= global.names.iter().any(|global| global.as_str() == name);
        }
    });
    found
}

/// Whether a scope nested in the one that holds `statements`, at any depth,
/// binds `name` or declares it `global`: a `def`'s or `lambda`'s parameter, a
/// class or function local, a `nonlocal`, a comprehension target.
fn nested_scope_binds(statements: &[Stmt], name: &str) -> bool {
    let mut found = false;
    own_scope_statements(statements, &mut |stmt| {
        if found {
            return;
        }
        match stmt {
            Stmt::FunctionDef(function) => {
                found = arguments_bind(&function.args, name)
                    || type_params_bind(&function.type_params, name)
                    || own_scope_binding_count(&function.body, name) > 0
                    || declares_global(&function.body, name)
                    || nested_scope_binds(&function.body, name);
            }
            Stmt::AsyncFunctionDef(function) => {
                found = arguments_bind(&function.args, name)
                    || type_params_bind(&function.type_params, name)
                    || own_scope_binding_count(&function.body, name) > 0
                    || declares_global(&function.body, name)
                    || nested_scope_binds(&function.body, name);
            }
            // `type X[T] = ...` reads its value in the type parameters' scope.
            Stmt::TypeAlias(alias) => found = type_params_bind(&alias.type_params, name),
            Stmt::ClassDef(class) => {
                found = type_params_bind(&class.type_params, name)
                    || own_scope_binding_count(&class.body, name) > 0
                    || declares_global(&class.body, name)
                    || nested_scope_binds(&class.body, name);
            }
            _ => {}
        }
    });
    if found {
        return true;
    }
    let generators_bind = |generators: &[Comprehension]| {
        comprehension_names(generators)
            .iter()
            .any(|bound| bound == name)
    };
    own_scope_expressions_and_lambda_defaults(statements, &mut |expr| {
        found |= match expr {
            Expr::Lambda(lambda) => arguments_bind(&lambda.args, name),
            Expr::ListComp(node) => generators_bind(&node.generators),
            Expr::SetComp(node) => generators_bind(&node.generators),
            Expr::DictComp(node) => generators_bind(&node.generators),
            Expr::GeneratorExp(node) => generators_bind(&node.generators),
            _ => false,
        };
    });
    found
}

/// Whether a PEP 695 type parameter list (`def f[T]`, `class C[T]`) names
/// `name`; it shadows an enclosing binding inside that definition.
fn type_params_bind(params: &[rustpython_parser::ast::TypeParam], name: &str) -> bool {
    use rustpython_parser::ast::TypeParam;
    params.iter().any(|param| match param {
        TypeParam::TypeVar(param) => param.name.as_str() == name,
        TypeParam::ParamSpec(param) => param.name.as_str() == name,
        TypeParam::TypeVarTuple(param) => param.name.as_str() == name,
    })
}

/// Whether a `def` or `lambda` parameter list names `name`.
fn arguments_bind(args: &rustpython_parser::ast::Arguments, name: &str) -> bool {
    args.posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .any(|arg| arg.def.arg.as_str() == name)
        || args
            .vararg
            .iter()
            .chain(args.kwarg.iter())
            .any(|arg| arg.arg.as_str() == name)
}

/// The escaping-position reading shared by a function scope and a module
/// table's value (see [`own_scope_value_refs`]).
#[derive(Default)]
struct ValueRefs {
    escaped: Vec<(String, TextRange)>,
    called: Vec<(String, TextRange)>,
    aliases: BTreeMap<String, Vec<(String, TextRange)>>,
    shadows: Vec<(Vec<TextRange>, Vec<String>)>,
    /// Module-scope literal tables only: lambdas whose body may call a helper
    /// when a reader invokes the stored callable (#19922).
    lambda_ranges: Vec<TextRange>,
}

impl ValueRefs {
    /// Visits one expression of the scope, in pre-order, so a `lambda` or
    /// comprehension registers its shadow before the names inside it.
    fn visit(&mut self, expr: &Expr) {
        match expr {
            Expr::Call(call) => {
                if let Expr::Name(name) = &*call.func {
                    self.called.push((name.id.to_string(), name.range()));
                } else {
                    // The selected arm of a conditional or walrus can be
                    // the callable. Direct calls keep their own relation.
                    self.escape(&call.func);
                }
                call.args.iter().for_each(|arg| self.escape(arg));
                call.keywords
                    .iter()
                    .for_each(|keyword| self.escape(&keyword.value));
            }
            Expr::Dict(dict) => dict.values.iter().for_each(|value| self.escape(value)),
            Expr::List(list) => list.elts.iter().for_each(|elt| self.escape(elt)),
            Expr::Tuple(tuple) => tuple.elts.iter().for_each(|elt| self.escape(elt)),
            Expr::Set(set) => set.elts.iter().for_each(|elt| self.escape(elt)),
            Expr::Yield(yield_expr) => {
                if let Some(value) = &yield_expr.value {
                    self.escape(value);
                }
            }
            Expr::NamedExpr(named) => self.assignment(&named.target, &named.value),
            Expr::Lambda(lambda) => {
                self.lambda_ranges.push(lambda.range());
                self.record_defaults(&lambda.args);
                self.shadows.push((
                    vec![lambda.body.range()],
                    argument_names(&lambda.args).collect(),
                ));
                self.escape(&lambda.body);
            }
            Expr::ListComp(comp) => {
                self.generators(&comp.elt, None, &comp.generators);
                self.escape(&comp.elt);
            }
            Expr::SetComp(comp) => {
                self.generators(&comp.elt, None, &comp.generators);
                self.escape(&comp.elt);
            }
            Expr::GeneratorExp(comp) => {
                self.generators(&comp.elt, None, &comp.generators);
                self.escape(&comp.elt);
            }
            Expr::DictComp(comp) => {
                self.generators(&comp.key, Some(&comp.value), &comp.generators);
                self.escape(&comp.key);
                self.escape(&comp.value);
            }
            Expr::Subscript(subscript) if subscript.ctx == ExprContext::Load => {
                self.escape(&subscript.value)
            }
            Expr::Attribute(attribute)
                if attribute.ctx == ExprContext::Load
                    && matches!(attribute.attr.as_str(), "get" | "items" | "values") =>
            {
                self.escape(&attribute.value);
            }
            _ => {}
        }
    }

    fn generators(&mut self, first: &Expr, second: Option<&Expr>, generators: &[Comprehension]) {
        let mut names = Vec::new();
        for generator in generators {
            self.escape(&generator.iter);
            bind_target(&generator.target, &mut |name| names.push(name.to_string()));
        }
        // The first iterable, unlike later ones, is outside the comprehension
        // scope. In `[f(x) for f in f]` the final f is the outer table.
        self.shadows
            .push((comprehension_parts(first, second, generators), names));
    }

    fn record_defaults(&mut self, args: &Arguments) {
        for arg in args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
        {
            if let Some(default) = &arg.default {
                self.escape(default);
            }
        }
    }

    /// Records the names an expression in an escaping position hands on: the
    /// name itself, or either branch of a conditional or an `or`/`and`.
    fn escape(&mut self, expr: &Expr) {
        match expr {
            Expr::Name(name) if name.ctx == ExprContext::Load => {
                self.escaped.push((name.id.to_string(), name.range()));
            }
            Expr::IfExp(if_exp) => {
                self.escape(&if_exp.body);
                self.escape(&if_exp.orelse);
            }
            Expr::BoolOp(bool_op) => bool_op.values.iter().for_each(|value| self.escape(value)),
            Expr::NamedExpr(named) => self.escape(&named.value),
            _ => {}
        }
    }

    fn assignment(&mut self, target: &Expr, value: &Expr) {
        match (target, value) {
            (Expr::Name(alias), Expr::Name(name)) => self
                .aliases
                .entry(alias.id.to_string())
                .or_default()
                .push((name.id.to_string(), name.range())),
            (Expr::Subscript(_) | Expr::Attribute(_), _) => self.escape(value),
            _ => {}
        }
    }

    fn finish(mut self) -> Vec<String> {
        let shadows = std::mem::take(&mut self.shadows);
        let visible = |(name, range): &(String, TextRange)| !shadowed(&shadows, name, *range);
        // Follow each name's assignments at most once, including cycles.
        // A shadowed call cannot activate an outer alias. A direct call
        // can activate an alias but is never itself a value reference.
        let mut pending: Vec<_> = self.escaped.into_iter().filter(visible).collect();
        for (name, _) in self.called.into_iter().filter(visible) {
            if let Some(sources) = self.aliases.remove(&name) {
                pending.extend(sources.into_iter().filter(visible));
            }
        }
        let mut refs = Vec::new();
        while let Some((name, _)) = pending.pop() {
            if let Some(sources) = self.aliases.remove(&name) {
                pending.extend(sources.into_iter().filter(visible));
            }
            refs.push(name);
        }
        refs
    }

    /// Value and deferred-callable names held by one module-scope table literal.
    fn finish_table_refs(self) -> Vec<String> {
        let deferred: Vec<String> = self
            .called
            .iter()
            .filter(|(name, range)| {
                self.lambda_ranges
                    .iter()
                    .any(|scope| scope.contains_range(*range))
                    && !shadowed(&self.shadows, name, *range)
            })
            .map(|(name, _)| name.clone())
            .collect();
        let mut refs = self.finish();
        refs.extend(deferred);
        refs.sort();
        refs.dedup();
        refs
    }
}

/// Whether a `lambda` or comprehension that holds the use at `range` binds
/// `name` itself.
fn shadowed(shadows: &[(Vec<TextRange>, Vec<String>)], name: &str, range: TextRange) -> bool {
    shadows.iter().any(|(parts, bound)| {
        bound.iter().any(|local| local == name)
            && parts.iter().any(|scope| scope.contains_range(range))
    })
}

/// Every statement of the scope that holds `statements`, nested blocks of
/// compound statements included and nested definitions' bodies not.
fn own_scope_statements(statements: &[Stmt], visit: &mut impl FnMut(&Stmt)) {
    for stmt in statements {
        visit(stmt);
        match stmt {
            Stmt::For(stmt) => {
                own_scope_statements(&stmt.body, visit);
                own_scope_statements(&stmt.orelse, visit);
            }
            Stmt::AsyncFor(stmt) => {
                own_scope_statements(&stmt.body, visit);
                own_scope_statements(&stmt.orelse, visit);
            }
            Stmt::While(stmt) => {
                own_scope_statements(&stmt.body, visit);
                own_scope_statements(&stmt.orelse, visit);
            }
            Stmt::If(stmt) => {
                own_scope_statements(&stmt.body, visit);
                own_scope_statements(&stmt.orelse, visit);
            }
            Stmt::With(stmt) => own_scope_statements(&stmt.body, visit),
            Stmt::AsyncWith(stmt) => own_scope_statements(&stmt.body, visit),
            Stmt::Match(stmt) => stmt
                .cases
                .iter()
                .for_each(|case| own_scope_statements(&case.body, visit)),
            Stmt::Try(stmt) => try_statements(
                &[&stmt.body, &stmt.orelse, &stmt.finalbody],
                &stmt.handlers,
                visit,
            ),
            Stmt::TryStar(stmt) => try_statements(
                &[&stmt.body, &stmt.orelse, &stmt.finalbody],
                &stmt.handlers,
                visit,
            ),
            _ => {}
        }
    }
}

fn try_statements(
    blocks: &[&Vec<Stmt>],
    handlers: &[rustpython_parser::ast::ExceptHandler],
    visit: &mut impl FnMut(&Stmt),
) {
    for block in blocks {
        own_scope_statements(block, visit);
    }
    for handler in handlers {
        let rustpython_parser::ast::ExceptHandler::ExceptHandler(handler) = handler;
        own_scope_statements(&handler.body, visit);
    }
}

/// Module-level names bound once, to a value that reads other names as values:
/// `CONVERTERS = {"pct": percentage}` yields `("CONVERTERS", ["percentage"])`.
/// A function that loads the table reaches what it holds only by a lookup
/// ripr does not trace (#18171).
pub(super) fn module_value_tables(body: &[Stmt]) -> Vec<(String, Vec<String>)> {
    // One count per bound name, so the once-bound check is linear in the
    // module's statements (a constants-heavy module has thousands).
    let mut bindings: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    own_scope_bindings(body, &mut |name| {
        *bindings.entry(name.to_string()).or_default() += 1
    });
    let mut tables: Vec<(String, Vec<String>)> = Vec::new();
    for stmt in body {
        let (name, value) = match stmt {
            Stmt::Assign(assign) => match assign.targets.as_slice() {
                [Expr::Name(name)] => (name.id.to_string(), &*assign.value),
                _ => continue,
            },
            Stmt::AnnAssign(assign) => match (&*assign.target, &assign.value) {
                (Expr::Name(name), Some(value)) => (name.id.to_string(), &**value),
                _ => continue,
            },
            _ => continue,
        };
        if bindings.get(&name).copied() != Some(1) {
            continue;
        }
        let mut state = ValueRefs::default();
        state.escape(value);
        walk_expr(value, &mut |expr| state.visit(expr));
        let mut refs = state.finish_table_refs();
        refs.truncate(MAX_CALLEES);
        if !refs.is_empty() {
            tables.push((name, refs));
        }
    }
    tables
}

/// What a module hands over as a value outside every function body, by the name
/// that holds it (#23358): a class whose body, decorator or method decorator
/// holds the function (`on: object = rate`, `Annotated[int, After(rate)]`), a
/// function decorated with it (`@wraps(rate)`), or a table bound once
/// ([`module_value_tables`]). A holder that holds a table holds what the table
/// does. A bare `@rate` and a call `rate(..)` run the function instead of
/// handing it over, and an import-time `register(rate)` has no name to hold it.
pub(super) fn module_held_values(body: &[Stmt]) -> Vec<(String, Vec<String>)> {
    let tables = module_value_tables(body);
    let mut held = Vec::new();
    own_scope_statements(body, &mut |stmt| match stmt {
        Stmt::ClassDef(class) => held.push((class.name.to_string(), class_value_refs(class))),
        Stmt::FunctionDef(function) => held.push((
            function.name.to_string(),
            decorator_value_refs(&function.decorator_list),
        )),
        Stmt::AsyncFunctionDef(function) => held.push((
            function.name.to_string(),
            decorator_value_refs(&function.decorator_list),
        )),
        _ => {}
    });
    held.extend(tables.iter().cloned());
    for (_, names) in &mut held {
        let through: Vec<String> = tables
            .iter()
            .filter(|(table, _)| names.contains(table))
            .flat_map(|(_, inner)| inner.iter().cloned())
            .collect();
        names.extend(through);
        names.sort();
        names.dedup();
        names.truncate(MAX_CALLEES);
    }
    held.retain(|(_, names)| !names.is_empty());
    held
}

fn decorator_value_refs(decorators: &[Expr]) -> Vec<String> {
    let mut state = ValueRefs::default();
    for decorator in decorators {
        walk_expr(decorator, &mut |expr| state.visit(expr));
    }
    state.finish()
}

/// The names a class statement hands over. A name the body defines with `def`
/// or `class` is the class's own.
fn class_value_refs(class: &rustpython_parser::ast::StmtClassDef) -> Vec<String> {
    let mut state = ValueRefs::default();
    let mut nested = Vec::new();
    let mut own = BTreeSet::new();
    own_scope_statements(&class.body, &mut |stmt| match stmt {
        Stmt::Assign(assign) => state.escape(&assign.value),
        Stmt::AnnAssign(assign) => {
            // `on: Optional[Int]`, with `Int = Annotated[int, After(rate)]`.
            walk_expr(&assign.annotation, &mut |expr| state.escape(expr));
            if let Some(value) = &assign.value {
                state.escape(value);
            }
        }
        Stmt::FunctionDef(function) => {
            own.insert(function.name.to_string());
            state.record_defaults(&function.args);
        }
        Stmt::AsyncFunctionDef(function) => {
            own.insert(function.name.to_string());
            state.record_defaults(&function.args);
        }
        Stmt::ClassDef(inner) => {
            own.insert(inner.name.to_string());
            nested.extend(class_value_refs(inner));
        }
        _ => {}
    });
    own_scope_expressions(&class.body, &mut |expr| state.visit(expr));
    for keyword in &class.keywords {
        state.escape(&keyword.value);
        walk_expr(&keyword.value, &mut |expr| state.visit(expr));
    }
    let mut refs = state.finish();
    refs.extend(decorator_value_refs(&class.decorator_list));
    refs.retain(|name| !own.contains(name));
    refs.extend(nested);
    refs
}

/// The extent of a statement list, from its first statement to its last.
fn span_of(statements: &[Stmt]) -> Option<TextRange> {
    let (first, last) = (statements.first()?, statements.last()?);
    Some(TextRange::new(first.range().start(), last.range().end()))
}

/// The parts of an eager comprehension that run in its own scope: its
/// element (a key and a value for a dict display), its targets, its
/// conditions and its later iterables. Its first iterable is evaluated
/// where the display is written and is left out.
fn comprehension_parts(
    first: &Expr,
    second: Option<&Expr>,
    generators: &[Comprehension],
) -> Vec<TextRange> {
    let mut parts = vec![first.range()];
    parts.extend(second.map(Ranged::range));
    for (index, generator) in generators.iter().enumerate() {
        parts.push(generator.target.range());
        parts.extend(generator.ifs.iter().map(Ranged::range));
        if index > 0 {
            parts.push(generator.iter.range());
        }
    }
    parts
}

/// Where `text` calls one of `names` as a bare `name(`, as `(from, to)`
/// byte offsets of the name. A name behind a dot is an attribute, not a
/// bare call.
fn calls_of_names(text: &str, names: &[String]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut run: Option<(usize, String)> = None;
    for (index, ch) in text.char_indices() {
        if is_python_identifier_char(ch) {
            run.get_or_insert((index, String::new())).1.push(ch);
            continue;
        }
        if let Some((from, spelled)) = run.take()
            && names.contains(&spelled)
            && ch == '('
            && !text[..from].ends_with('.')
        {
            found.push((from, index));
        }
    }
    found
}

/// Where a statement list is read from: its first statement's first
/// decorator, which lies before that statement's own extent.
fn read_start(span: TextRange, statements: &[Stmt]) -> TextSize {
    let decorators = match statements.first() {
        Some(Stmt::FunctionDef(function)) => &function.decorator_list,
        Some(Stmt::AsyncFunctionDef(function)) => &function.decorator_list,
        Some(Stmt::ClassDef(class)) => &class.decorator_list,
        _ => return span.start(),
    };
    decorators
        .first()
        .map_or(span.start(), |decorator| decorator.range().start())
}

/// Whether the scope that holds `statements` binds `name`. Read from the
/// parse, so every binding form counts, among them the ones a line-by-line
/// reader misses: an annotated, tuple or chained assignment, a `match`
/// capture pattern, a walrus and an `except ... as name`. A binding that
/// exists only inside a nested scope does not count, because it shadows
/// nothing where the scope's own statements run; the one exception withholds
/// only, a walrus written inside a `lambda`. A comprehension's target and a
/// `global` declaration bind nothing in this scope, so they do not count.
pub(super) fn own_scope_binds(statements: &[Stmt], name: &str) -> bool {
    let mut found = false;
    own_scope_bindings(statements, &mut |bound| found |= bound == name);
    found
}

/// Whether the scope that holds `statements` binds `name` through exactly one
/// of its own statements (`def`, `class`, assignment, import, …), so a later
/// rebinding (`make = Rival` after `@classmethod def make`) disqualifies the
/// first binding (#19953).
pub(super) fn scope_binds_once(statements: &[Stmt], name: &str) -> bool {
    let mut bindings = 0usize;
    for stmt in statements {
        if own_scope_binds(std::slice::from_ref(stmt), name) {
            bindings += 1;
        }
    }
    bindings == 1
}

/// Every name the scope that holds `statements` binds, through the same
/// statement walk as [`own_scope_expressions`]. A nested `def`, `async def`
/// and `class` lends its own name only. Every statement kind is named.
pub(super) fn own_scope_bindings(statements: &[Stmt], out: &mut impl FnMut(&str)) {
    for stmt in statements {
        match stmt {
            Stmt::FunctionDef(function) => out(function.name.as_str()),
            Stmt::AsyncFunctionDef(function) => out(function.name.as_str()),
            Stmt::ClassDef(class) => out(class.name.as_str()),
            Stmt::Delete(stmt) => stmt
                .targets
                .iter()
                .for_each(|target| bind_target(target, out)),
            Stmt::Assign(assign) => assign
                .targets
                .iter()
                .for_each(|target| bind_target(target, out)),
            Stmt::TypeAlias(alias) => bind_target(&alias.name, out),
            Stmt::AugAssign(assign) => bind_target(&assign.target, out),
            Stmt::AnnAssign(assign) => bind_target(&assign.target, out),
            Stmt::For(stmt) => {
                bind_target(&stmt.target, out);
                own_scope_bindings(&stmt.body, out);
                own_scope_bindings(&stmt.orelse, out);
            }
            Stmt::AsyncFor(stmt) => {
                bind_target(&stmt.target, out);
                own_scope_bindings(&stmt.body, out);
                own_scope_bindings(&stmt.orelse, out);
            }
            Stmt::While(stmt) => {
                own_scope_bindings(&stmt.body, out);
                own_scope_bindings(&stmt.orelse, out);
            }
            Stmt::If(stmt) => {
                own_scope_bindings(&stmt.body, out);
                own_scope_bindings(&stmt.orelse, out);
            }
            Stmt::With(stmt) => with_bindings(&stmt.items, &stmt.body, out),
            Stmt::AsyncWith(stmt) => with_bindings(&stmt.items, &stmt.body, out),
            Stmt::Match(stmt) => {
                for case in &stmt.cases {
                    bind_pattern(&case.pattern, out);
                    own_scope_bindings(&case.body, out);
                }
            }
            Stmt::Try(stmt) => try_bindings(
                &stmt.body,
                &stmt.handlers,
                &stmt.orelse,
                &stmt.finalbody,
                out,
            ),
            Stmt::TryStar(stmt) => try_bindings(
                &stmt.body,
                &stmt.handlers,
                &stmt.orelse,
                &stmt.finalbody,
                out,
            ),
            Stmt::Import(stmt) => {
                for alias in &stmt.names {
                    match &alias.asname {
                        Some(asname) => out(asname.as_str()),
                        // `import pkg.mod` binds `pkg`.
                        None => out(alias.name.as_str().split('.').next().unwrap_or("")),
                    }
                }
            }
            Stmt::ImportFrom(stmt) => {
                for alias in &stmt.names {
                    out(alias.asname.as_ref().unwrap_or(&alias.name).as_str());
                }
            }
            // `nonlocal` names a binding of an enclosing function, which is
            // not the module's. `global` names none: the name stays the
            // module's, so it binds nothing here.
            Stmt::Nonlocal(stmt) => stmt.names.iter().for_each(|name| out(name.as_str())),
            Stmt::Global(_)
            | Stmt::Return(_)
            | Stmt::Raise(_)
            | Stmt::Assert(_)
            | Stmt::Expr(_)
            | Stmt::Pass(_)
            | Stmt::Break(_)
            | Stmt::Continue(_) => {}
        }
    }
    // What the scope's own expressions bind: a walrus, also one inside a
    // comprehension, which Python binds in the scope that holds it. A
    // comprehension's own target binds in the comprehension's scope, in
    // every form, so it is not read here.
    own_scope_expressions(statements, &mut |expr| {
        if let Expr::NamedExpr(named) = expr {
            bind_target(&named.target, out);
        }
    });
}

/// [`own_scope_bindings`] for a `with` statement, whose `as` targets bind.
fn with_bindings(
    items: &[rustpython_parser::ast::WithItem],
    body: &[Stmt],
    out: &mut impl FnMut(&str),
) {
    for item in items {
        if let Some(vars) = &item.optional_vars {
            bind_target(vars, out);
        }
    }
    own_scope_bindings(body, out);
}

/// [`own_scope_bindings`] for a `try` statement, whose handlers'
/// `except ... as name` bind.
fn try_bindings(
    body: &[Stmt],
    handlers: &[rustpython_parser::ast::ExceptHandler],
    orelse: &[Stmt],
    finalbody: &[Stmt],
    out: &mut impl FnMut(&str),
) {
    own_scope_bindings(body, out);
    for handler in handlers {
        let rustpython_parser::ast::ExceptHandler::ExceptHandler(handler) = handler;
        if let Some(name) = &handler.name {
            out(name.as_str());
        }
        own_scope_bindings(&handler.body, out);
    }
    own_scope_bindings(orelse, out);
    own_scope_bindings(finalbody, out);
}

/// The names an assignment or loop target binds: a name, and each name of a
/// tuple, list or starred target. An attribute or subscript target binds none.
fn bind_target(target: &Expr, out: &mut impl FnMut(&str)) {
    match target {
        Expr::Name(name) => out(name.id.as_str()),
        Expr::Tuple(tuple) => tuple.elts.iter().for_each(|elt| bind_target(elt, out)),
        Expr::List(list) => list.elts.iter().for_each(|elt| bind_target(elt, out)),
        Expr::Starred(starred) => bind_target(&starred.value, out),
        _ => {}
    }
}

/// The names a `match` pattern captures into the scope that holds the
/// `match` statement. A value, singleton or class-name pattern captures none;
/// every `as`, star, `**rest` and nested pattern does.
fn bind_pattern(pattern: &rustpython_parser::ast::Pattern, out: &mut impl FnMut(&str)) {
    use rustpython_parser::ast::Pattern;
    match pattern {
        Pattern::MatchValue(_) | Pattern::MatchSingleton(_) => {}
        Pattern::MatchSequence(sequence) => sequence
            .patterns
            .iter()
            .for_each(|inner| bind_pattern(inner, out)),
        Pattern::MatchMapping(mapping) => {
            mapping
                .patterns
                .iter()
                .for_each(|inner| bind_pattern(inner, out));
            if let Some(rest) = &mapping.rest {
                out(rest.as_str());
            }
        }
        Pattern::MatchClass(class) => {
            class
                .patterns
                .iter()
                .chain(&class.kwd_patterns)
                .for_each(|inner| bind_pattern(inner, out));
        }
        Pattern::MatchStar(star) => {
            if let Some(name) = &star.name {
                out(name.as_str());
            }
        }
        Pattern::MatchAs(capture) => {
            if let Some(inner) = &capture.pattern {
                bind_pattern(inner, out);
            }
            if let Some(name) = &capture.name {
                out(name.as_str());
            }
        }
        Pattern::MatchOr(alternatives) => alternatives
            .patterns
            .iter()
            .for_each(|inner| bind_pattern(inner, out)),
    }
}

/// Every expression of the scope that holds `statements`: those of each
/// statement and of the statements nested in its blocks. A nested `def`,
/// `async def` and `class` lends only what runs where it is defined (its
/// decorators, defaults, annotations and bases); its block is its own scope.
/// Every statement kind is named, so a new one cannot pass unvisited.
pub(super) fn own_scope_expressions(statements: &[Stmt], visit: &mut impl FnMut(&Expr)) {
    for stmt in statements {
        match stmt {
            Stmt::FunctionDef(function) => {
                for decorator in &function.decorator_list {
                    walk_expr(decorator, visit);
                }
                walk_arguments(&function.args, visit);
                if let Some(returns) = &function.returns {
                    walk_expr(returns, visit);
                }
            }
            Stmt::AsyncFunctionDef(function) => {
                for decorator in &function.decorator_list {
                    walk_expr(decorator, visit);
                }
                walk_arguments(&function.args, visit);
                if let Some(returns) = &function.returns {
                    walk_expr(returns, visit);
                }
            }
            Stmt::ClassDef(class) => {
                for decorator in &class.decorator_list {
                    walk_expr(decorator, visit);
                }
                for base in &class.bases {
                    walk_expr(base, visit);
                }
                for keyword in &class.keywords {
                    walk_expr(&keyword.value, visit);
                }
            }
            Stmt::Return(stmt) => {
                if let Some(value) = &stmt.value {
                    walk_expr(value, visit);
                }
            }
            Stmt::Delete(stmt) => {
                for target in &stmt.targets {
                    walk_expr(target, visit);
                }
            }
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    walk_expr(target, visit);
                }
                walk_expr(&assign.value, visit);
            }
            Stmt::TypeAlias(alias) => {
                walk_expr(&alias.name, visit);
                walk_expr(&alias.value, visit);
            }
            Stmt::AugAssign(assign) => {
                walk_expr(&assign.target, visit);
                walk_expr(&assign.value, visit);
            }
            Stmt::AnnAssign(assign) => {
                walk_expr(&assign.target, visit);
                walk_expr(&assign.annotation, visit);
                if let Some(value) = &assign.value {
                    walk_expr(value, visit);
                }
            }
            Stmt::For(stmt) => {
                walk_expr(&stmt.target, visit);
                walk_expr(&stmt.iter, visit);
                own_scope_expressions(&stmt.body, visit);
                own_scope_expressions(&stmt.orelse, visit);
            }
            Stmt::AsyncFor(stmt) => {
                walk_expr(&stmt.target, visit);
                walk_expr(&stmt.iter, visit);
                own_scope_expressions(&stmt.body, visit);
                own_scope_expressions(&stmt.orelse, visit);
            }
            Stmt::While(stmt) => {
                walk_expr(&stmt.test, visit);
                own_scope_expressions(&stmt.body, visit);
                own_scope_expressions(&stmt.orelse, visit);
            }
            Stmt::If(stmt) => {
                walk_expr(&stmt.test, visit);
                own_scope_expressions(&stmt.body, visit);
                own_scope_expressions(&stmt.orelse, visit);
            }
            Stmt::With(stmt) => with_items(&stmt.items, &stmt.body, visit),
            Stmt::AsyncWith(stmt) => with_items(&stmt.items, &stmt.body, visit),
            Stmt::Match(stmt) => {
                walk_expr(&stmt.subject, visit);
                for case in &stmt.cases {
                    if let Some(guard) = &case.guard {
                        walk_expr(guard, visit);
                    }
                    own_scope_expressions(&case.body, visit);
                }
            }
            Stmt::Raise(stmt) => {
                if let Some(exc) = &stmt.exc {
                    walk_expr(exc, visit);
                }
                if let Some(cause) = &stmt.cause {
                    walk_expr(cause, visit);
                }
            }
            Stmt::Try(stmt) => try_block(
                &stmt.body,
                &stmt.handlers,
                &stmt.orelse,
                &stmt.finalbody,
                visit,
            ),
            Stmt::TryStar(stmt) => try_block(
                &stmt.body,
                &stmt.handlers,
                &stmt.orelse,
                &stmt.finalbody,
                visit,
            ),
            Stmt::Assert(stmt) => {
                walk_expr(&stmt.test, visit);
                if let Some(msg) = &stmt.msg {
                    walk_expr(msg, visit);
                }
            }
            Stmt::Expr(stmt) => walk_expr(&stmt.value, visit),
            Stmt::Import(_)
            | Stmt::ImportFrom(_)
            | Stmt::Global(_)
            | Stmt::Nonlocal(_)
            | Stmt::Pass(_)
            | Stmt::Break(_)
            | Stmt::Continue(_) => {}
        }
    }
}

/// [`own_scope_expressions`] for a `with` statement.
fn with_items(
    items: &[rustpython_parser::ast::WithItem],
    body: &[Stmt],
    visit: &mut impl FnMut(&Expr),
) {
    for item in items {
        walk_expr(&item.context_expr, visit);
        if let Some(vars) = &item.optional_vars {
            walk_expr(vars, visit);
        }
    }
    own_scope_expressions(body, visit);
}

/// [`own_scope_expressions`] for a `try` statement, with each handler's
/// exception type, which is an expression.
fn try_block(
    body: &[Stmt],
    handlers: &[rustpython_parser::ast::ExceptHandler],
    orelse: &[Stmt],
    finalbody: &[Stmt],
    visit: &mut impl FnMut(&Expr),
) {
    own_scope_expressions(body, visit);
    for handler in handlers {
        let rustpython_parser::ast::ExceptHandler::ExceptHandler(handler) = handler;
        if let Some(exception) = &handler.type_ {
            walk_expr(exception, visit);
        }
        own_scope_expressions(&handler.body, visit);
    }
    own_scope_expressions(orelse, visit);
    own_scope_expressions(finalbody, visit);
}

/// Whether the owner makes a call the boundary rule cannot see through, in
/// its own scope or its parameter defaults (#19501). Such a call may run
/// project code that calls the owner back with inputs no test names. Every
/// call counts except a method of a literal (`", ".join(..)`) and a bare
/// call of a builtin in `SAFE_BARE_CALLS` that the owner neither binds nor
/// takes as a parameter, and that is handed no callable it could run
/// as `key=` or through a `**` spread (`sorted(xs, key=score)` counts):
///
/// - any method call: `registry.retry(cls, qty)`, `type(cls).retry(..)`,
///   `self.store.retry(..)`, `super().retry(..)`, `math.floor(..)` (the
///   owner's file can bind `math` to anything), and `self.max(..)` (a
///   same-class method named like a builtin);
/// - a call of a parameter or local (`callback(qty)`, `fn = registry.retry;
///   fn(qty)`), a subscript or a call result (`handlers[k](qty)`);
/// - any nested `def` or `class` (or a `match`): its body is not
///   walked, so it counts as opaque whole.
///
/// `module_callees` and `same_class_callees` keep their own readings; this
/// fact only withholds.
pub(super) fn calls_opaque_attribute(
    body: &[Stmt],
    arguments: &rustpython_parser::ast::Arguments,
    parameters: &[PythonParameter],
) -> bool {
    if holds_nested_scope(body) {
        return true;
    }
    let parameter_names: Vec<String> = parameters
        .iter()
        .map(|parameter| parameter.name.clone())
        .chain(arguments.vararg.iter().map(|arg| arg.arg.to_string()))
        .chain(arguments.kwarg.iter().map(|arg| arg.arg.to_string()))
        .collect();
    let mut bound = parameter_names.clone();
    statement_bound_names(body, &mut bound);
    // A lambda parameter or comprehension target can shadow a builtin
    // (`[max(x) for max in fs]`; review round 2 on #19501), but only for
    // calls inside that expression (#19513). The whole expression counts,
    // so a lambda default or a first iterable, which run outside its scope,
    // stay withheld too.
    let mut scoped: Vec<(TextRange, Vec<String>)> = Vec::new();
    let mut opaque = false;
    let mut visit = |expr: &Expr| match expr {
        Expr::NamedExpr(named) => binding_targets(&named.target, &mut bound),
        Expr::Lambda(lambda) => {
            let args = &lambda.args;
            let mut names = Vec::new();
            for arg in args
                .posonlyargs
                .iter()
                .chain(&args.args)
                .chain(&args.kwonlyargs)
            {
                names.push(arg.def.arg.to_string());
            }
            for arg in args.vararg.iter().chain(args.kwarg.iter()) {
                names.push(arg.arg.to_string());
            }
            scoped.push((lambda.range(), names));
        }
        Expr::ListComp(node) => scoped.push((node.range(), comprehension_names(&node.generators))),
        Expr::SetComp(node) => scoped.push((node.range(), comprehension_names(&node.generators))),
        Expr::DictComp(node) => scoped.push((node.range(), comprehension_names(&node.generators))),
        Expr::GeneratorExp(node) => {
            scoped.push((node.range(), comprehension_names(&node.generators)));
        }
        Expr::Call(call) => {
            opaque |= match call.func.as_ref() {
                Expr::Attribute(attribute) => match attribute.value.as_ref() {
                    Expr::Constant(_) => false,
                    // A display of constants only (`{"on": False}.get("on")`,
                    // `[1, 2].index(x)`) holds no project object either
                    // (#19513), unless the method is handed a callable it
                    // could run (`[3, 1].sort(key=score)`).
                    receiver if is_constant_display(receiver) => {
                        call.keywords.iter().any(|keyword| {
                            matches!(keyword.arg.as_deref(), None | Some("key"))
                                && !matches!(keyword.value, Expr::Lambda(_))
                        })
                    }
                    _ => true,
                },
                Expr::Name(_) => false,
                _ => true,
            };
        }
        _ => {}
    };
    walk_arguments(arguments, &mut visit);
    own_scope_expressions(body, &mut visit);
    if opaque {
        return true;
    }
    // Bare calls, read once every binding is known (a walrus binds too).
    let mut opaque_bare = false;
    let mut visit = |expr: &Expr| {
        if let Expr::Call(call) = expr
            && let Expr::Name(name) = call.func.as_ref()
        {
            let name = name.id.as_str();
            // A builtin calls what it is handed as `key`: `sorted(xs,
            // key=score)` runs `score`, which may call the owner back (review
            // round 2 on #19501). No other `SAFE_BARE_CALLS` builtin runs an
            // argument, so only `key=` and a `**` spread count. A lambda key
            // is fine as such: its body is walked like any other code.
            let hands_callable = call.keywords.iter().any(|keyword| {
                matches!(keyword.arg.as_deref(), None | Some("key"))
                    && !matches!(keyword.value, Expr::Lambda(_))
            });
            let shadowed_here = scoped.iter().any(|(range, names)| {
                range.contains_range(call.range()) && names.iter().any(|bound| bound == name)
            });
            opaque_bare |= !super::row_reach::SAFE_BARE_CALLS.contains(&name)
                || bound.iter().any(|bound| bound == name)
                || shadowed_here
                || hands_callable;
        }
    };
    walk_arguments(arguments, &mut visit);
    own_scope_expressions(body, &mut visit);
    opaque_bare
}

/// Whether the statements hold a `def` or `class` at any depth.
fn holds_nested_scope(statements: &[Stmt]) -> bool {
    statements.iter().any(|statement| match statement {
        Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => true,
        Stmt::If(node) => holds_nested_scope(&node.body) || holds_nested_scope(&node.orelse),
        Stmt::For(node) => holds_nested_scope(&node.body) || holds_nested_scope(&node.orelse),
        Stmt::AsyncFor(node) => holds_nested_scope(&node.body) || holds_nested_scope(&node.orelse),
        Stmt::While(node) => holds_nested_scope(&node.body) || holds_nested_scope(&node.orelse),
        Stmt::With(node) => holds_nested_scope(&node.body),
        Stmt::AsyncWith(node) => holds_nested_scope(&node.body),
        Stmt::Try(node) => {
            holds_nested_scope(&node.body)
                || holds_nested_scope(&node.orelse)
                || holds_nested_scope(&node.finalbody)
                || node.handlers.iter().any(|handler| {
                    let rustpython_parser::ast::ExceptHandler::ExceptHandler(handler) = handler;
                    holds_nested_scope(&handler.body)
                })
        }
        Stmt::TryStar(node) => {
            holds_nested_scope(&node.body)
                || holds_nested_scope(&node.orelse)
                || holds_nested_scope(&node.finalbody)
                || node.handlers.iter().any(|handler| {
                    let rustpython_parser::ast::ExceptHandler::ExceptHandler(handler) = handler;
                    holds_nested_scope(&handler.body)
                })
        }
        // A `match` binds capture names this reader does not collect.
        Stmt::Match(_) => true,
        _ => false,
    })
}

fn binding_targets(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::Name(name) => out.push(name.id.to_string()),
        Expr::Tuple(tuple) => tuple.elts.iter().for_each(|elt| binding_targets(elt, out)),
        Expr::List(list) => list.elts.iter().for_each(|elt| binding_targets(elt, out)),
        Expr::Starred(starred) => binding_targets(&starred.value, out),
        _ => {}
    }
}

/// The names a comprehension's targets bind in its own scope.
fn comprehension_names(generators: &[Comprehension]) -> Vec<String> {
    let mut names = Vec::new();
    for generator in generators {
        binding_targets(&generator.target, &mut names);
    }
    names
}

/// A list, tuple, set or dict display whose elements are all constants, at
/// any depth, with no unpacking (`[1, (2, "a")]`, `{"on": False}`).
fn is_constant_display(expr: &Expr) -> bool {
    let constant_or_display =
        |expr: &Expr| matches!(expr, Expr::Constant(_)) || is_constant_display(expr);
    match expr {
        Expr::List(node) => node.elts.iter().all(constant_or_display),
        Expr::Tuple(node) => node.elts.iter().all(constant_or_display),
        Expr::Set(node) => node.elts.iter().all(constant_or_display),
        Expr::Dict(node) => {
            node.keys
                .iter()
                .all(|key| key.as_ref().is_some_and(constant_or_display))
                && node.values.iter().all(constant_or_display)
        }
        _ => false,
    }
}

/// Every name a statement binds at any depth: assignment, loop and `with`
/// targets, handler names, imports, `global`/`nonlocal` and deletions.
/// Over-approximate: a binding anywhere makes the name untrusted everywhere.
fn statement_bound_names(statements: &[Stmt], out: &mut Vec<String>) {
    let targets = binding_targets;
    for statement in statements {
        match statement {
            Stmt::Assign(node) => node.targets.iter().for_each(|target| targets(target, out)),
            Stmt::AugAssign(node) => targets(&node.target, out),
            Stmt::AnnAssign(node) => targets(&node.target, out),
            Stmt::Delete(node) => node.targets.iter().for_each(|target| targets(target, out)),
            Stmt::Import(node) => {
                for alias in &node.names {
                    let name = alias.asname.as_ref().unwrap_or(&alias.name);
                    out.push(name.split('.').next().unwrap_or_default().to_string());
                }
            }
            Stmt::ImportFrom(node) => {
                for alias in &node.names {
                    out.push(alias.asname.as_ref().unwrap_or(&alias.name).to_string());
                }
            }
            Stmt::Global(node) => node
                .names
                .iter()
                .for_each(|name| out.push(name.to_string())),
            Stmt::Nonlocal(node) => node
                .names
                .iter()
                .for_each(|name| out.push(name.to_string())),
            Stmt::If(node) => {
                statement_bound_names(&node.body, out);
                statement_bound_names(&node.orelse, out);
            }
            Stmt::For(node) => {
                targets(&node.target, out);
                statement_bound_names(&node.body, out);
                statement_bound_names(&node.orelse, out);
            }
            Stmt::AsyncFor(node) => {
                targets(&node.target, out);
                statement_bound_names(&node.body, out);
                statement_bound_names(&node.orelse, out);
            }
            Stmt::While(node) => {
                statement_bound_names(&node.body, out);
                statement_bound_names(&node.orelse, out);
            }
            Stmt::With(node) => {
                for item in &node.items {
                    if let Some(vars) = item.optional_vars.as_deref() {
                        targets(vars, out);
                    }
                }
                statement_bound_names(&node.body, out);
            }
            Stmt::AsyncWith(node) => {
                for item in &node.items {
                    if let Some(vars) = item.optional_vars.as_deref() {
                        targets(vars, out);
                    }
                }
                statement_bound_names(&node.body, out);
            }
            Stmt::Try(node) => {
                statement_bound_names(&node.body, out);
                statement_bound_names(&node.orelse, out);
                statement_bound_names(&node.finalbody, out);
                for handler in &node.handlers {
                    let rustpython_parser::ast::ExceptHandler::ExceptHandler(handler) = handler;
                    if let Some(name) = &handler.name {
                        out.push(name.to_string());
                    }
                    statement_bound_names(&handler.body, out);
                }
            }
            Stmt::TryStar(node) => {
                statement_bound_names(&node.body, out);
                statement_bound_names(&node.orelse, out);
                statement_bound_names(&node.finalbody, out);
                for handler in &node.handlers {
                    let rustpython_parser::ast::ExceptHandler::ExceptHandler(handler) = handler;
                    if let Some(name) = &handler.name {
                        out.push(name.to_string());
                    }
                    statement_bound_names(&handler.body, out);
                }
            }
            _ => {}
        }
    }
}

/// Whether `owner_text` calls `name` anywhere other than its own `def name(`
/// header: `name(`, `self.name(` or `mod.name(`. Textual, so a mention in a
/// string or comment also counts; the claim it guards fails closed.
pub(super) fn calls_own_name(owner_text: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    owner_text.match_indices(name).any(|(start, _)| {
        let before = owner_text[..start].chars().next_back();
        let rest = &owner_text[start + name.len()..];
        let boundary_before = !before.is_some_and(is_python_identifier_char);
        let boundary_after = !rest.chars().next().is_some_and(is_python_identifier_char);
        boundary_before
            && boundary_after
            && rest.trim_start().starts_with('(')
            && !owner_text[..start].trim_end().ends_with("def")
    })
}

#[cfg(test)]
mod bare_callees_tests;
#[cfg(test)]
mod own_scope_tests;
