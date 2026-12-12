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
use std::collections::{BTreeMap, BTreeSet};

use super::PythonParameter;
use super::module_constants::{walk_arguments, walk_expr};
use super::related_tests::{is_bare_call_site, is_python_identifier_char, text_binds_name};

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
            || !is_bare_call_site(call_text, start)
            || bound(name)
        {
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

/// The escaping-position reading shared by a function scope and a module
/// table's value (see [`own_scope_value_refs`]).
#[derive(Default)]
struct ValueRefs {
    escaped: Vec<(String, TextRange)>,
    called: Vec<(String, TextRange)>,
    aliases: BTreeMap<String, Vec<(String, TextRange)>>,
    shadows: Vec<(Vec<TextRange>, Vec<String>)>,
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
        let visible = |(name, range): &(String, TextRange)| {
            !self.shadows.iter().any(|(parts, bound)| {
                bound.contains(name) && parts.iter().any(|scope| scope.contains_range(*range))
            })
        };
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
    let mut bindings: Vec<String> = Vec::new();
    own_scope_bindings(body, &mut |name| bindings.push(name.to_string()));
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
        if bindings.iter().filter(|bound| **bound == name).count() != 1 {
            continue;
        }
        let mut state = ValueRefs::default();
        state.escape(value);
        walk_expr(value, &mut |expr| state.visit(expr));
        let mut refs = state.finish();
        refs.sort();
        refs.dedup();
        refs.truncate(MAX_CALLEES);
        if !refs.is_empty() {
            tables.push((name, refs));
        }
    }
    tables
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
fn own_scope_binds(statements: &[Stmt], name: &str) -> bool {
    let mut found = false;
    own_scope_bindings(statements, &mut |bound| found |= bound == name);
    found
}

/// Every name the scope that holds `statements` binds, through the same
/// statement walk as [`own_scope_expressions`]. A nested `def`, `async def`
/// and `class` lends its own name only. Every statement kind is named.
fn own_scope_bindings(statements: &[Stmt], out: &mut impl FnMut(&str)) {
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
fn own_scope_expressions(statements: &[Stmt], visit: &mut impl FnMut(&Expr)) {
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
mod own_scope_tests;
