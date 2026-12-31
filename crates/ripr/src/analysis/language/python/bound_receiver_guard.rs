//! Guards on the bound-receiver credit branch (#19409).
//!
//! `strong_oracle_observes_owner_method_on_bound_receiver` reads an exact
//! assertion on a method's call (or on a local bound to its result) as an
//! observation of the changed line. Two shapes make that reading false, and
//! both withhold the credit here (fail closed, never invent credit):
//!
//! 1. The changed line is (part of) a `self.<field>` store (`self.f = v`,
//!    `self.f += v`, `self.f: T = v`, `self.f[k] = v`, `self.f.g = v`, a
//!    tuple/list target holding one), read from the parsed statement holding
//!    the line, that the returned value need not carry
//!    (`self.total += amount * 2` before `return amount`): the result is the
//!    same before and after the edit. [`unreturned_field_store`] parses the
//!    owner and answers true unless a read of `self.<field>` can reach the
//!    returned value: it sits in a `return`/`yield` expression, or in the
//!    right side of the single assignment to a local name that a
//!    `return`/`yield` expression reads (one level of local flow), or the
//!    owner returns `self` (alone or in a tuple/list). A read on any other
//!    line (a call argument, a branch condition), an augmented store, a
//!    string or comment mention, or a flow through a second local does not
//!    count, so the credit is withheld.
//!    A read counts only when its `return`/`yield` (and, on the local path,
//!    its assignment) starts after the store in source order and not in
//!    another branch of an `if`, `match` or `try` (handlers and `else`)
//!    holding the store: a guard clause, an earlier return or an `else`
//!    return cannot see the store, nor can a read past a statement after the
//!    store that always returns or raises (`self.misses += 1; return False`
//!    before a later `return self.total`), nor one in a handler of a `try`
//!    whose body runs nothing after the store. A read above the store in a
//!    loop body is not credited even when a later iteration could see the
//!    store (fail closed: deciding whether the loop iterates again after the
//!    store was unsound in review). A store placed after a statement that
//!    returns or raises on every path never runs and is withheld. A local
//!    rebound by a second or non-plain assignment, a `for`/`with` header, an
//!    `except ... as` name, a `case` capture or a walrus does not carry. A
//!    store a test reads back through the field itself (the side-effect
//!    branch) is not decided here.
//! 2. The test replaces the method on the receiver before calling it, so the
//!    call never runs the owner. [`test_replaces_method`] parses the test body
//!    and reports an assignment whose target (a tuple/list/starred element
//!    included) is `<recv>.<method>`, or a call whose callee names `setattr`,
//!    `patch` or `monkeypatch` and that carries a string constant whose last
//!    dotted segment is the method (`setattr(c, "add", f)`,
//!    `patch.object(c,\n "add")`, `mocker.patch("pkg.Ledger.add")`), also
//!    through a `@patch(...)` decorator. An unparsable body withholds.

mod replacing_setup;

pub(super) use replacing_setup::{
    SetupReplacements, attach_setup_replacements, setup_replaces_owner,
    setup_replaces_storing_owner,
};

use super::effect_alignment::self_attribute_write;
use super::module_constants::walk_expr;
use super::related_tests::is_python_identifier_char;
use super::{PythonOwner, PythonTest};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};
use std::collections::BTreeSet;

/// How a changed `self.<field>` store can reach the owner's returned value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum FieldStoreCarry {
    /// The line is not a field store, the owner is not a method, or a read
    /// of a stored field reaches the returned value: credit unchanged.
    #[default]
    Carried,
    /// No `return`/`yield` able to follow the store carries the field: the
    /// bound-receiver credit is withheld (#19409).
    Unreturned,
    /// Only a returned `self` carries the stored fields (named here): the
    /// result is the receiver, so an assertion observes the store only when
    /// it reads one of these fields (#19495 item 2: `assert r == c` compares
    /// the receiver with itself on both versions).
    SelfOnly(Vec<String>),
}

/// Whether the changed `line_text` of method owner `owner` stores to a
/// `self.<field>` that no part of the owner can carry into its returned
/// value. `owner_source` is the owner's file; answers `false` (credit
/// unchanged) when the line is not part of a field store or the owner is not a
/// method, and `true` (credit withheld) when the owner cannot be parsed and
/// the changed text itself is a field store.
#[cfg(test)]
pub(super) fn unreturned_field_store(
    owner_source: &str,
    owner: &PythonOwner,
    line: usize,
    line_text: &str,
) -> bool {
    field_store_carry(owner_source, owner, line, line_text) == FieldStoreCarry::Unreturned
}

/// How the changed `line_text` of method owner `owner` reaches its returned
/// value when it stores a `self.<field>` (see [`FieldStoreCarry`]).
/// `owner_source` is the owner's file. An owner that cannot be parsed reads
/// `Unreturned` when the changed text itself is a field store.
pub(super) fn field_store_carry(
    owner_source: &str,
    owner: &PythonOwner,
    line: usize,
    line_text: &str,
) -> FieldStoreCarry {
    if !matches!(owner.owner_kind, Some(OwnerKind::Method))
        || !(owner.start_line..=owner.end_line).contains(&line)
    {
        return FieldStoreCarry::Carried;
    }
    let text_field = stored_field(line_text.trim());
    let span = owner_source
        .lines()
        .skip(owner.start_line.saturating_sub(1))
        .take(owner.end_line.saturating_sub(owner.start_line) + 1)
        .collect::<Vec<_>>()
        .join("\n");
    // `if 1:` keeps the method's own indentation valid for the parser; the
    // wrapper line shifts source lines by one.
    let wrapped = format!("if 1:\n{span}");
    let parsed =
        super::source_facts::parse_module_result(std::path::Path::new("<owner>"), &wrapped);
    let body = match &parsed {
        Ok(Mod::Module(module)) => match module.body.first() {
            Some(Stmt::If(wrapper)) => match wrapper.body.first() {
                Some(Stmt::FunctionDef(function)) => Some(&function.body),
                Some(Stmt::AsyncFunctionDef(function)) => Some(&function.body),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    };
    // Unparsable: withhold only when the changed text itself is a store.
    let Some(body) = body else {
        return if text_field.is_some() {
            FieldStoreCarry::Unreturned
        } else {
            FieldStoreCarry::Carried
        };
    };
    let line_of = |offset: usize| {
        owner.start_line + wrapped[..offset.min(wrapped.len())].matches('\n').count() - 1
    };
    // The statement(s) holding the changed line decide whether it is a store,
    // so a wrapped continuation line (`self.total += (\n amount * 3\n)`), a
    // tuple or annotated target, or a one-line `if x: self.f = v` is read
    // from the parse, not from the line text.
    let mut fields: BTreeSet<&str> = BTreeSet::new();
    // A store statement that also binds a local (`result, self.total = ...`)
    // can hand the change back through that local, which the field reads
    // below do not follow, so it never narrows to a returned `self`
    // (#19905 review).
    let mut binds_local = false;
    for statement in leaf_statements(body) {
        let range = statement.range();
        let (first, last) = (
            line_of(usize::from(range.start())),
            line_of(usize::from(range.end())),
        );
        if (first..=last).contains(&line) {
            binds_local |= store_binds_local(statement);
            stored_self_fields(statement, &mut fields);
        }
    }
    // The line text decides only when no parsed statement of the owner's own
    // flow holds the line (a nested function body): a string or a return
    // that merely mentions `self.f = v` is not a store.
    let held = leaf_statements(body).iter().any(|statement| {
        let range = statement.range();
        (line_of(usize::from(range.start()))..=line_of(usize::from(range.end()))).contains(&line)
    });
    if !held && let Some(field) = text_field {
        fields.insert(field);
    }
    if fields.is_empty() {
        return FieldStoreCarry::Carried;
    }
    if store_is_dead(body, line, &line_of) {
        return FieldStoreCarry::Unreturned;
    }
    let reaches: Vec<Reach> = fields
        .iter()
        .map(|field| {
            let member_reads = |member: &str, called: bool| {
                class_member_reads_field(owner_source, owner, member, called, field)
            };
            field_reaches_result(body, field, line, &line_of, &member_reads)
        })
        .collect();
    if reaches.contains(&Reach::Read) || (binds_local && reaches.contains(&Reach::SelfOnly)) {
        FieldStoreCarry::Carried
    } else if reaches.contains(&Reach::SelfOnly) {
        FieldStoreCarry::SelfOnly(fields.iter().map(|field| (*field).to_string()).collect())
    } else {
        FieldStoreCarry::Unreturned
    }
}

/// How one stored field reaches the owner's result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    /// No result that can follow the store carries it.
    None,
    /// Only a returned `self` carries it.
    SelfOnly,
    /// A read of the field (or of a member that reads it) reaches a result.
    Read,
}

/// Whether an assertion's text reads one of `fields` as an attribute
/// (`.total`), the only way an assertion on a returned receiver can tell a
/// changed field store apart (#19495 item 2). Text inside strings counts,
/// which only keeps the credit a plain-text reader already gave.
pub(super) fn assertion_reads_field(text: &str, fields: &[String]) -> bool {
    fields.iter().any(|field| {
        let needle = format!(".{field}");
        text.match_indices(&needle).any(|(at, _)| {
            !text[at + needle.len()..]
                .chars()
                .next()
                .is_some_and(is_python_identifier_char)
        })
    })
}

/// The `self.<field>` names a store statement writes: each target (a
/// tuple/list/starred element included) that is `self.f`, or a subscript or
/// attribute chain rooted at `self.f` (`self.f[k] = v`, `self.f.g = v`).
fn stored_self_fields<'a>(statement: &'a Stmt, fields: &mut BTreeSet<&'a str>) {
    let targets: Vec<&Expr> = match statement {
        Stmt::Assign(stmt) => stmt.targets.iter().collect(),
        Stmt::AugAssign(stmt) => vec![&*stmt.target],
        Stmt::AnnAssign(stmt) if stmt.value.is_some() => vec![&*stmt.target],
        _ => return,
    };
    for target in targets {
        target_self_fields(target, fields);
    }
}

/// Whether an assignment statement binds a plain local name in any target
/// (a tuple/list/starred element included).
fn store_binds_local(statement: &Stmt) -> bool {
    fn binds(target: &Expr) -> bool {
        match target {
            Expr::Name(_) => true,
            Expr::Tuple(tuple) => tuple.elts.iter().any(binds),
            Expr::List(list) => list.elts.iter().any(binds),
            Expr::Starred(starred) => binds(&starred.value),
            _ => false,
        }
    }
    match statement {
        Stmt::Assign(stmt) => stmt.targets.iter().any(binds),
        Stmt::AugAssign(stmt) => binds(&stmt.target),
        Stmt::AnnAssign(stmt) => binds(&stmt.target),
        _ => false,
    }
}

fn target_self_fields<'a>(target: &'a Expr, fields: &mut BTreeSet<&'a str>) {
    match target {
        Expr::Tuple(tuple) => {
            for element in &tuple.elts {
                target_self_fields(element, fields);
            }
        }
        Expr::List(list) => {
            for element in &list.elts {
                target_self_fields(element, fields);
            }
        }
        Expr::Starred(starred) => target_self_fields(&starred.value, fields),
        _ => {
            let mut node = target;
            loop {
                match node {
                    Expr::Attribute(attribute) if matches!(&*attribute.value, Expr::Name(name) if name.id.as_str() == "self") =>
                    {
                        fields.insert(attribute.attr.as_str());
                        return;
                    }
                    Expr::Attribute(attribute) => node = &attribute.value,
                    Expr::Subscript(subscript) => node = &subscript.value,
                    _ => return,
                }
            }
        }
    }
}

/// The field a `self.<field>` store writes: `self.f = v`, `self.f += v` or a
/// subscript store `self.f[k] (op)= v`.
fn stored_field(code: &str) -> Option<&str> {
    if let Some(field) = self_attribute_write(code) {
        return Some(field);
    }
    let rest = code.strip_prefix("self.")?;
    let name_len = rest
        .find(|ch: char| !is_python_identifier_char(ch))
        .unwrap_or(rest.len());
    let (field, mut tail) = rest.split_at(name_len);
    if field.is_empty() || !tail.starts_with('[') {
        return None;
    }
    // Skip every `[...]` group, then require an assignment operator.
    while tail.starts_with('[') {
        let mut depth = 0usize;
        let mut end = None;
        for (idx, ch) in tail.char_indices() {
            match ch {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(idx + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        tail = tail[end?..].trim_start();
    }
    self_attribute_write(&format!("self.{field}{tail}")).map(|_| field)
}

#[derive(Default)]
struct OwnerFlow<'a> {
    /// Expressions a `return` or `yield` hands back, with the line the
    /// statement starts on.
    results: Vec<(Expr, usize)>,
    /// `(bound names, right side, start line)` of each plain assignment.
    assigns: Vec<(Vec<&'a str>, &'a Expr, usize)>,
}

/// Whether a statement returns or raises on every path. It only decides
/// that a later store is dead (withheld); a statement it misses keeps the
/// source-order rule's answer.
fn always_exits(statement: &Stmt) -> bool {
    let suite_exits = |suite: &[Stmt]| suite.iter().any(always_exits);
    let handlers_exit = |handlers: &[ast::ExceptHandler]| {
        handlers
            .iter()
            .all(|ast::ExceptHandler::ExceptHandler(handler)| suite_exits(&handler.body))
    };
    match statement {
        Stmt::Return(_) | Stmt::Raise(_) => true,
        Stmt::Assert(stmt) => matches!(
            &*stmt.test,
            Expr::Constant(constant)
                if matches!(constant.value, Constant::Bool(false) | Constant::None)
        ),
        Stmt::If(stmt) => suite_exits(&stmt.body) && suite_exits(&stmt.orelse),
        Stmt::With(stmt) => suite_exits(&stmt.body),
        Stmt::AsyncWith(stmt) => suite_exits(&stmt.body),
        // `while True:` with no `break` of its own never falls through.
        Stmt::While(stmt) => {
            matches!(&*stmt.test, Expr::Constant(constant) if matches!(constant.value, Constant::Bool(true)))
                && !breaks_loop(&stmt.body)
        }
        Stmt::Match(stmt) => {
            stmt.cases
                .iter()
                .any(|case| case.guard.is_none() && irrefutable(&case.pattern))
                && stmt.cases.iter().all(|case| suite_exits(&case.body))
        }
        Stmt::Try(stmt) => {
            suite_exits(&stmt.finalbody)
                || ((suite_exits(&stmt.body) || suite_exits(&stmt.orelse))
                    && handlers_exit(&stmt.handlers))
        }
        Stmt::TryStar(stmt) => {
            suite_exits(&stmt.finalbody)
                || ((suite_exits(&stmt.body) || suite_exits(&stmt.orelse))
                    && handlers_exit(&stmt.handlers))
        }
        _ => false,
    }
}

/// A `case` pattern that matches any subject: `_`, a capture, `p as y` over
/// one, or an `|` holding one.
fn irrefutable(pattern: &ast::Pattern) -> bool {
    match pattern {
        ast::Pattern::MatchAs(stmt) => stmt.pattern.as_deref().is_none_or(irrefutable),
        ast::Pattern::MatchOr(stmt) => stmt.patterns.iter().any(irrefutable),
        _ => false,
    }
}

/// Whether a suite holds a `break` of the loop that owns it (not one of a
/// nested loop's body; a nested loop's `else` breaks the outer loop).
fn breaks_loop(suite: &[Stmt]) -> bool {
    suite.iter().any(|statement| match statement {
        Stmt::Break(_) => true,
        Stmt::For(stmt) => breaks_loop(&stmt.orelse),
        Stmt::AsyncFor(stmt) => breaks_loop(&stmt.orelse),
        Stmt::While(stmt) => breaks_loop(&stmt.orelse),
        _ => compound_suites(statement)
            .unwrap_or_default()
            .into_iter()
            .any(breaks_loop),
    })
}

/// What follows the store on its path through the owner's suites.
#[derive(Default)]
struct StorePath {
    /// For each suite holding the store, the last line of the first later
    /// statement that returns or raises on every path, with the line ranges
    /// still reachable past it: control that ran the store leaves the owner
    /// there, except into the `finally` of an enclosing `try` and, for an
    /// exit that raises, that `try`'s handlers.
    exits: Vec<(usize, Vec<(usize, usize)>)>,
    /// Handler line ranges of a `try` whose body runs nothing after the
    /// store: a handler runs only when the store itself raised.
    dead_handlers: Vec<(usize, usize)>,
}

/// The `try` suites a store's exit can still reach: `(handlers, finally)`.
#[derive(Clone, Default)]
struct Reachable {
    handlers: Vec<(usize, usize)>,
    finally: Vec<(usize, usize)>,
}

/// Walk the suites holding the changed line; true when some statement runs
/// after the store within `suite` (or the suites it holds).
fn store_path(
    suite: &[Stmt],
    changed_line: usize,
    line_of: &dyn Fn(usize) -> usize,
    reachable: &Reachable,
    path: &mut StorePath,
) -> bool {
    let span = |statement: &Stmt| {
        let range = statement.range();
        (
            line_of(usize::from(range.start())),
            line_of(usize::from(range.end())),
        )
    };
    let Some(index) = suite.iter().position(|statement| {
        let (first, last) = span(statement);
        (first..=last).contains(&changed_line)
    }) else {
        return false;
    };
    let followers = &suite[index + 1..];
    if let Some(exit) = followers.iter().find(|statement| always_exits(statement)) {
        let raises = leaf_statements(std::slice::from_ref(exit))
            .iter()
            .any(|leaf| matches!(leaf, Stmt::Raise(_)));
        let mut still = reachable.finally.clone();
        if raises {
            still.extend(reachable.handlers.iter().copied());
        }
        path.exits.push((span(exit).1, still));
    }
    let statement = &suite[index];
    let try_parts = match statement {
        Stmt::Try(stmt) => Some((&stmt.body, &stmt.handlers, &stmt.finalbody)),
        Stmt::TryStar(stmt) => Some((&stmt.body, &stmt.handlers, &stmt.finalbody)),
        _ => None,
    };
    let inner_runs = match try_parts {
        Some((body, handlers, finalbody)) => {
            let handler_lines: Vec<(usize, usize)> = handlers
                .iter()
                .filter_map(|ast::ExceptHandler::ExceptHandler(h)| suite_lines(&h.body, line_of))
                .collect();
            let mut inner = reachable.clone();
            let holds = |suite: &[Stmt]| {
                suite_lines(suite, line_of)
                    .is_some_and(|(start, end)| (start..=end).contains(&changed_line))
            };
            // A store inside the `finally` does not reach that `finally` again.
            if !holds(finalbody) {
                inner.finally.extend(suite_lines(finalbody, line_of));
            }
            if holds(body) {
                // A raise reaches the innermost `try` with handlers; an outer
                // `try`'s handlers only when this one has none.
                if !handler_lines.is_empty() {
                    inner.handlers.clone_from(&handler_lines);
                }
                let runs = store_path(body, changed_line, line_of, &inner, path);
                if !runs {
                    path.dead_handlers.extend(handler_lines);
                }
                runs
            } else {
                compound_suites(statement)
                    .unwrap_or_default()
                    .into_iter()
                    .any(|suite| store_path(suite, changed_line, line_of, &inner, path))
            }
        }
        None => compound_suites(statement)
            .unwrap_or_default()
            .into_iter()
            .any(|inner| store_path(inner, changed_line, line_of, reachable, path)),
    };
    inner_runs || !followers.is_empty()
}

/// Whether the changed line sits after a statement that returns or raises on
/// every path in one of the suites leading to it: the store never runs, so
/// nothing can observe it.
fn store_is_dead(suite: &[Stmt], changed_line: usize, line_of: &dyn Fn(usize) -> usize) -> bool {
    for statement in suite {
        let range = statement.range();
        let (first, last) = (
            line_of(usize::from(range.start())),
            line_of(usize::from(range.end())),
        );
        if (first..=last).contains(&changed_line) {
            // Only the suite holding the store decides: an exit in a sibling
            // branch (`if x: return` before `else: <store>`) does not.
            return compound_suites(statement)
                .unwrap_or_default()
                .into_iter()
                .filter(|inner| {
                    suite_lines(inner, line_of)
                        .is_some_and(|(start, end)| (start..=end).contains(&changed_line))
                })
                .any(|inner| store_is_dead(inner, changed_line, line_of));
        }
        if first > changed_line {
            return false;
        }
        if always_exits(statement) {
            return true;
        }
    }
    false
}

/// The names `except ... as name` clauses bind.
fn handler_names(handlers: &[ast::ExceptHandler], names: &mut BTreeSet<String>) {
    for ast::ExceptHandler::ExceptHandler(handler) in handlers {
        names.extend(handler.name.iter().map(|name| name.to_string()));
    }
}

/// The names a `case` pattern captures.
fn pattern_names(pattern: &ast::Pattern, names: &mut BTreeSet<String>) {
    match pattern {
        ast::Pattern::MatchAs(stmt) => {
            names.extend(stmt.name.iter().map(|name| name.to_string()));
            if let Some(inner) = &stmt.pattern {
                pattern_names(inner, names);
            }
        }
        ast::Pattern::MatchStar(stmt) => {
            names.extend(stmt.name.iter().map(|name| name.to_string()));
        }
        ast::Pattern::MatchSequence(stmt) => {
            for inner in &stmt.patterns {
                pattern_names(inner, names);
            }
        }
        ast::Pattern::MatchOr(stmt) => {
            for inner in &stmt.patterns {
                pattern_names(inner, names);
            }
        }
        ast::Pattern::MatchMapping(stmt) => {
            names.extend(stmt.rest.iter().map(|name| name.to_string()));
            for inner in &stmt.patterns {
                pattern_names(inner, names);
            }
        }
        ast::Pattern::MatchClass(stmt) => {
            for inner in stmt.patterns.iter().chain(&stmt.kwd_patterns) {
                pattern_names(inner, names);
            }
        }
        ast::Pattern::MatchValue(_) | ast::Pattern::MatchSingleton(_) => {}
    }
}

/// The line range a suite spans, `None` when it is empty.
fn suite_lines(suite: &[Stmt], line_of: &dyn Fn(usize) -> usize) -> Option<(usize, usize)> {
    Some((
        line_of(usize::from(suite.first()?.range().start())),
        line_of(usize::from(suite.last()?.range().end())),
    ))
}

/// Control facts of an owner body: groups of suites one call runs at most
/// one of: an `if` body and its `else`, the
/// cases of a `match`, and a `try`'s handlers and its `else`.
#[derive(Default)]
struct ControlContext {
    branches: Vec<Vec<(usize, usize)>>,
    /// Local names a `for`/`with` header, an `except ... as`, a `case`
    /// capture, a walrus, a non-plain or augmented target, or a second
    /// assignment binds: flow through them is not read.
    rebound: BTreeSet<String>,
}

fn control_context(body: &[Stmt], line_of: &dyn Fn(usize) -> usize, context: &mut ControlContext) {
    for statement in body {
        let exclusive_suites: Vec<&[Stmt]> = match statement {
            Stmt::If(stmt) => vec![&stmt.body, &stmt.orelse],
            Stmt::Match(stmt) => stmt.cases.iter().map(|case| &case.body[..]).collect(),
            Stmt::Try(stmt) => try_exclusive_suites(&stmt.handlers, &stmt.orelse),
            Stmt::TryStar(stmt) => try_exclusive_suites(&stmt.handlers, &stmt.orelse),
            _ => Vec::new(),
        };
        let group: Vec<(usize, usize)> = exclusive_suites
            .into_iter()
            .filter_map(|suite| suite_lines(suite, line_of))
            .collect();
        if group.len() > 1 {
            context.branches.push(group);
        }
        // Names a loop or `with` header, an `except ... as`, or a `case`
        // pattern or guard binds rebind a local.
        match statement {
            Stmt::Match(stmt) => {
                for case in &stmt.cases {
                    pattern_names(&case.pattern, &mut context.rebound);
                    if let Some(guard) = &case.guard {
                        walk_expr(guard, &mut |inner| {
                            if let Expr::NamedExpr(named) = inner
                                && let Expr::Name(name) = &*named.target
                            {
                                context.rebound.insert(name.id.to_string());
                            }
                        });
                    }
                }
            }
            Stmt::Try(stmt) => handler_names(&stmt.handlers, &mut context.rebound),
            Stmt::TryStar(stmt) => handler_names(&stmt.handlers, &mut context.rebound),
            Stmt::For(stmt) => {
                let mut names = Vec::new();
                target_names(&stmt.target, &mut names);
                context
                    .rebound
                    .extend(names.into_iter().map(str::to_string));
            }
            Stmt::AsyncFor(stmt) => {
                let mut names = Vec::new();
                target_names(&stmt.target, &mut names);
                context
                    .rebound
                    .extend(names.into_iter().map(str::to_string));
            }
            Stmt::With(stmt) => {
                for item in &stmt.items {
                    if let Some(vars) = &item.optional_vars {
                        let mut names = Vec::new();
                        target_names(vars, &mut names);
                        context
                            .rebound
                            .extend(names.into_iter().map(str::to_string));
                    }
                }
            }
            Stmt::AsyncWith(stmt) => {
                for item in &stmt.items {
                    if let Some(vars) = &item.optional_vars {
                        let mut names = Vec::new();
                        target_names(vars, &mut names);
                        context
                            .rebound
                            .extend(names.into_iter().map(str::to_string));
                    }
                }
            }
            _ => {}
        }
        for suite in compound_suites(statement).unwrap_or_default() {
            control_context(suite, line_of, context);
        }
    }
}

fn field_reaches_result(
    body: &[Stmt],
    field: &str,
    changed_line: usize,
    line_of: &dyn Fn(usize) -> usize,
    member_reads: &dyn Fn(&str, bool) -> bool,
) -> Reach {
    let mut flow = OwnerFlow::default();
    let mut returns_self = false;
    let mut bound_once = BTreeSet::new();
    let mut store_end = changed_line;
    let mut context = ControlContext::default();
    control_context(body, line_of, &mut context);
    // A walrus anywhere in the owner rebinds its name (a nested scope's
    // walrus included, which only over-withholds).
    super::module_constants::visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::NamedExpr(named) = expr
            && let Expr::Name(name) = &*named.target
        {
            context.rebound.insert(name.id.to_string());
        }
    });
    for statement in leaf_statements(body) {
        let range = statement.range();
        let (first, last) = (
            line_of(usize::from(range.start())),
            line_of(usize::from(range.end())),
        );
        if (first..=last).contains(&changed_line) {
            store_end = last;
            continue;
        }
        let exprs: Vec<&Expr> = match statement {
            Stmt::Return(stmt) => {
                if let Some(value) = &stmt.value {
                    flow.results.push(((**value).clone(), first));
                }
                continue;
            }
            Stmt::Assign(stmt) => {
                let mut names = Vec::new();
                let mut plain = true;
                for target in &stmt.targets {
                    plain &= target_names(target, &mut names);
                }
                if plain {
                    for name in &names {
                        if !bound_once.insert(*name) {
                            context.rebound.insert((*name).to_string());
                        }
                    }
                    flow.assigns.push((names, &stmt.value, first));
                } else {
                    context
                        .rebound
                        .extend(names.into_iter().map(str::to_string));
                }
                vec![&*stmt.value]
            }
            Stmt::AnnAssign(stmt) => {
                let mut names = Vec::new();
                if target_names(&stmt.target, &mut names)
                    && let Some(value) = &stmt.value
                {
                    for name in &names {
                        if !bound_once.insert(*name) {
                            context.rebound.insert((*name).to_string());
                        }
                    }
                    flow.assigns.push((names, value, first));
                }
                stmt.value.iter().map(|value| &**value).collect()
            }
            Stmt::AugAssign(stmt) => {
                let mut names = Vec::new();
                target_names(&stmt.target, &mut names);
                context
                    .rebound
                    .extend(names.into_iter().map(str::to_string));
                vec![&*stmt.value]
            }
            Stmt::Expr(stmt) => vec![&*stmt.value],
            _ => Vec::new(),
        };
        // A `yield` anywhere in a statement's expressions is a result.
        for expr in exprs {
            walk_expr(expr, &mut |inner| match inner {
                Expr::Yield(yielded) => flow
                    .results
                    .extend(yielded.value.as_deref().cloned().map(|v| (v, first))),
                Expr::YieldFrom(yielded) => {
                    flow.results.push(((*yielded.value).clone(), first));
                }
                _ => {}
            });
        }
    }
    // A statement carries the store only when it starts after the store in
    // source order and not in another branch of an `if`, `match` or `try`
    // holding the store (one call runs only one of them), and not past a
    // statement after the store that always returns or raises, nor in a
    // handler of a `try` whose body runs nothing after the store. Anything
    // else (a guard clause, an earlier return, an `else` return, a read above
    // the store in a loop body) is not credited.
    let exclusive = |first: usize| {
        let within = |(start, end): (usize, usize), at: usize| (start..=end).contains(&at);
        context.branches.iter().any(|group| {
            let store_suite = group.iter().position(|&lines| within(lines, changed_line));
            let read_suite = group.iter().position(|&lines| within(lines, first));
            matches!((store_suite, read_suite), (Some(a), Some(b)) if a != b)
        })
    };
    let mut path = StorePath::default();
    store_path(
        body,
        changed_line,
        line_of,
        &Reachable::default(),
        &mut path,
    );
    let carries = |first: usize| {
        first > store_end
            && !exclusive(first)
            && path.exits.iter().all(|(bound, still)| {
                first <= *bound
                    || still
                        .iter()
                        .any(|&(start, end)| (start..=end).contains(&first))
            })
            && !path
                .dead_handlers
                .iter()
                .any(|&(start, end)| (start..=end).contains(&first))
    };
    let mut result_names: BTreeSet<Option<String>> = BTreeSet::new();
    for (expr, first) in &flow.results {
        if !carries(*first) {
            continue;
        }
        returns_self |= hands_back_self(expr);
        let called = called_attributes(expr);
        walk_expr(expr, &mut |inner| match inner {
            Expr::Attribute(attribute)
                if reads_self_field(attribute, field)
                    || reads_field_reading_member(attribute, &called, member_reads) =>
            {
                result_names.insert(None);
            }
            Expr::Name(name) => {
                result_names.insert(Some(name.id.to_string()));
            }
            _ => {}
        });
    }
    if result_names.contains(&None) {
        return Reach::Read;
    }
    let read_through_local = flow.assigns.iter().any(|(names, value, first)| {
        carries(*first)
            && names.iter().any(|name| {
                result_names.contains(&Some((*name).to_string()))
                    && !context.rebound.contains(*name)
            })
            && {
                let mut read = false;
                let called = called_attributes(value);
                walk_expr(value, &mut |inner| {
                    if let Expr::Attribute(attribute) = inner {
                        read |= reads_self_field(attribute, field)
                            || reads_field_reading_member(attribute, &called, member_reads);
                    }
                });
                read
            }
    });
    if read_through_local {
        Reach::Read
    } else if returns_self {
        Reach::SelfOnly
    } else {
        Reach::None
    }
}

fn reads_self_field(attribute: &ast::ExprAttribute, field: &str) -> bool {
    attribute.attr.as_str() == field
        && matches!(attribute.ctx, ast::ExprContext::Load)
        && matches!(&*attribute.value, Expr::Name(name) if name.id.as_str() == "self")
}

/// `self.<member>` (a property read, or a method the expression calls) where
/// `<member>` is a member of the owner's class whose own result reads the
/// stored field (#18908 pins `return self.average` over a `@property` that
/// returns `self.total` as carrying the store).
fn reads_field_reading_member(
    attribute: &ast::ExprAttribute,
    called: &BTreeSet<(usize, usize)>,
    member_reads: &dyn Fn(&str, bool) -> bool,
) -> bool {
    matches!(attribute.ctx, ast::ExprContext::Load)
        && matches!(&*attribute.value, Expr::Name(name) if name.id.as_str() == "self")
        && !attribute.attr.as_str().starts_with("__")
        && member_reads(
            attribute.attr.as_str(),
            called.contains(&(
                usize::from(attribute.range().start()),
                usize::from(attribute.range().end()),
            )),
        )
}

/// The ranges of the attributes `expr` calls directly (`self.m` in
/// `self.m(...)`, but not the `self.m` inside `self.m.x(...)`, which starts
/// at the same offset and so is told apart by its end).
fn called_attributes(expr: &Expr) -> BTreeSet<(usize, usize)> {
    let mut called = BTreeSet::new();
    walk_expr(expr, &mut |inner| {
        if let Expr::Call(call) = inner
            && let Expr::Attribute(attribute) = &*call.func
        {
            called.insert((
                usize::from(attribute.range().start()),
                usize::from(attribute.range().end()),
            ));
        }
    });
    called
}

/// Whether the member `member` of the owner's class returns (or yields) a
/// value that reads `self.<field>` in its own flow (not in a nested def or
/// class). The class is the innermost one in the owner's file that directly
/// defines the owner; the member must be defined exactly once there, as a
/// plain method when `called` (no decorator, so not a static or class method
/// or a cache) and as an exact `@property` otherwise. Anything else, an
/// unparsable file, or a class not found answers `false`.
fn class_member_reads_field(
    owner_source: &str,
    owner: &PythonOwner,
    member: &str,
    called: bool,
    field: &str,
) -> bool {
    let Ok(Mod::Module(module)) =
        super::source_facts::parse_module_result(std::path::Path::new("<owner>"), owner_source)
    else {
        return false;
    };
    let line_starts: Vec<usize> = std::iter::once(0)
        .chain(owner_source.match_indices('\n').map(|(at, _)| at + 1))
        .collect();
    let line_of = |offset: usize| line_starts.partition_point(|&start| start <= offset);
    let mut classes: Vec<&ast::StmtClassDef> = Vec::new();
    collect_classes(&module.body, &mut classes);
    let Some(class) = classes
        .into_iter()
        .filter(|class| {
            let range = class.range();
            (line_of(usize::from(range.start()))..=line_of(usize::from(range.end())))
                .contains(&owner.start_line)
        })
        .filter(|class| {
            class.body.iter().any(|statement| {
                let (name, range) = match statement {
                    Stmt::FunctionDef(function) => (function.name.as_str(), function.range()),
                    Stmt::AsyncFunctionDef(function) => (function.name.as_str(), function.range()),
                    _ => return false,
                };
                name == owner.name.as_str()
                    && (line_of(usize::from(range.start()))..=line_of(usize::from(range.end())))
                        .contains(&owner.start_line)
            })
        })
        .min_by_key(|class| usize::from(class.range().end()) - usize::from(class.range().start()))
    else {
        return false;
    };
    let members: Vec<(&[Stmt], &[Expr])> = class
        .body
        .iter()
        .filter_map(|statement| match statement {
            Stmt::FunctionDef(function) if function.name.as_str() == member => {
                Some((&function.body[..], &function.decorator_list[..]))
            }
            Stmt::AsyncFunctionDef(function) if function.name.as_str() == member => {
                Some((&function.body[..], &function.decorator_list[..]))
            }
            _ => None,
        })
        .collect();
    let [(body, decorators)] = members[..] else {
        return false;
    };
    let shape_ok = if called {
        decorators.is_empty()
    } else {
        matches!(decorators, [Expr::Name(name)] if name.id.as_str() == "property")
    };
    if !shape_ok {
        return false;
    }
    // Only the member's own results count: a read in a guard, a log call or
    // a nested def does not reach what the member hands back.
    let mut read = false;
    for statement in leaf_statements(body) {
        let mut results: Vec<&Expr> = Vec::new();
        match statement {
            Stmt::Return(stmt) => results.extend(stmt.value.as_deref()),
            Stmt::Expr(stmt) => {
                walk_expr(&stmt.value, &mut |inner| {
                    if let Expr::Yield(yielded) = inner {
                        read |= yielded
                            .value
                            .as_deref()
                            .is_some_and(|value| expr_reads_self_field(value, field));
                    }
                });
            }
            _ => {}
        }
        read |= results
            .into_iter()
            .any(|value| expr_reads_self_field(value, field));
    }
    read
}

/// Whether `expr` reads `self.<field>` anywhere outside a nested lambda.
fn expr_reads_self_field(expr: &Expr, field: &str) -> bool {
    let mut read = false;
    let mut lambdas: Vec<(usize, usize)> = Vec::new();
    walk_expr(expr, &mut |inner| match inner {
        Expr::Lambda(lambda) => {
            lambdas.push((
                usize::from(lambda.range().start()),
                usize::from(lambda.range().end()),
            ));
        }
        Expr::Attribute(attribute) if reads_self_field(attribute, field) => {
            let at = usize::from(attribute.range().start());
            read |= !lambdas
                .iter()
                .any(|&(start, end)| (start..end).contains(&at));
        }
        _ => {}
    });
    read
}

/// Every class definition in `statements`, nested ones included.
fn collect_classes<'a>(statements: &'a [Stmt], classes: &mut Vec<&'a ast::StmtClassDef>) {
    for statement in statements {
        if let Stmt::ClassDef(class) = statement {
            classes.push(class);
            collect_classes(&class.body, classes);
        }
        for suite in compound_suites(statement).unwrap_or_default() {
            collect_classes(suite, classes);
        }
    }
}

/// `self`, or a tuple/list/starred element list holding it directly.
fn hands_back_self(expr: &Expr) -> bool {
    match expr {
        Expr::Name(name) => name.id.as_str() == "self",
        Expr::Tuple(tuple) => tuple.elts.iter().any(hands_back_self),
        Expr::List(list) => list.elts.iter().any(hands_back_self),
        Expr::Starred(starred) => hands_back_self(&starred.value),
        _ => false,
    }
}

/// Collect the local names a target binds; false when it binds through an
/// attribute or subscript instead.
fn target_names<'a>(target: &'a Expr, names: &mut Vec<&'a str>) -> bool {
    let elements = match target {
        Expr::Name(name) => {
            names.push(name.id.as_str());
            return true;
        }
        Expr::Tuple(tuple) => &tuple.elts,
        Expr::List(list) => &list.elts,
        Expr::Starred(starred) => return target_names(&starred.value, names),
        _ => return false,
    };
    let mut plain = true;
    for element in elements {
        plain &= target_names(element, names);
    }
    plain
}

/// A `try`'s handlers and its `else`: one call runs at most one of them (the
/// `try` body and `finally` may run with any).
fn try_exclusive_suites<'a>(
    handlers: &'a [ast::ExceptHandler],
    orelse: &'a [Stmt],
) -> Vec<&'a [Stmt]> {
    let mut suites: Vec<&[Stmt]> = handlers
        .iter()
        .map(|ast::ExceptHandler::ExceptHandler(handler)| &handler.body[..])
        .collect();
    suites.push(orelse);
    suites
}

/// The nested suites of a compound statement (empty for a nested function or
/// class, whose bodies are not this owner's flow); `None` for a leaf.
fn compound_suites(statement: &Stmt) -> Option<Vec<&[Stmt]>> {
    Some(match statement {
        Stmt::For(stmt) => vec![&stmt.body, &stmt.orelse],
        Stmt::AsyncFor(stmt) => vec![&stmt.body, &stmt.orelse],
        Stmt::While(stmt) => vec![&stmt.body, &stmt.orelse],
        Stmt::If(stmt) => vec![&stmt.body, &stmt.orelse],
        Stmt::With(stmt) => vec![&stmt.body],
        Stmt::AsyncWith(stmt) => vec![&stmt.body],
        Stmt::Try(stmt) => {
            let mut suites = vec![&stmt.body[..]];
            for ast::ExceptHandler::ExceptHandler(handler) in &stmt.handlers {
                suites.push(&handler.body);
            }
            suites.push(&stmt.orelse);
            suites.push(&stmt.finalbody);
            suites
        }
        Stmt::TryStar(stmt) => {
            let mut suites = vec![&stmt.body[..]];
            for ast::ExceptHandler::ExceptHandler(handler) in &stmt.handlers {
                suites.push(&handler.body);
            }
            suites.push(&stmt.orelse);
            suites.push(&stmt.finalbody);
            suites
        }
        Stmt::Match(stmt) => stmt.cases.iter().map(|case| &case.body[..]).collect(),
        Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => Vec::new(),
        _ => return None,
    })
}

/// The non-compound statements of a suite, in source order, without entering
/// nested function or class bodies.
pub(super) fn leaf_statements(body: &[Stmt]) -> Vec<&Stmt> {
    let mut out = Vec::new();
    let mut stack: Vec<&Stmt> = body.iter().rev().collect();
    while let Some(statement) = stack.pop() {
        let Some(suites) = compound_suites(statement) else {
            out.push(statement);
            continue;
        };
        for suite in suites.into_iter().rev() {
            stack.extend(suite.iter().rev());
        }
    }
    out
}

/// Whether the test body replaces `method` on an object: an assignment with
/// `<recv>.<method>` anywhere in its target, or a `setattr`/`patch`/
/// `monkeypatch` call (or `@patch` decorator) carrying a string constant whose
/// last dotted segment is the method. An unparsable body replaces (withholds).
pub(super) fn test_replaces_method(test: &PythonTest, method: &str) -> bool {
    let decorated = test
        .decorators
        .iter()
        .any(|decorator| names_patch_api(decorator) && names_method(decorator, method));
    if decorated {
        return true;
    }
    // #19495: a same-module helper or same-class method the test calls can
    // replace the method on a receiver it is handed (`stub(counter)` with
    // `def stub(obj): obj.add = ...`). Each one is read by the same rules as
    // the test body.
    if test.replacing_helpers.iter().any(|helper| {
        let mut stand_in = test.clone();
        stand_in.body_text.clone_from(helper);
        stand_in.decorators.clear();
        stand_in.replacing_helpers.clear();
        test_replaces_method(&stand_in, method)
    }) {
        return true;
    }
    let Some((_, body)) = super::sink_alignment::parse_test_function_scope(&test.body_text) else {
        return true;
    };
    let mut replaced = Replaced::default();
    replaced.read(&body, None);
    replaced.may_name(method)
}

/// Writes under these names decide which code runs behind every method of the
/// object (`s.__class__ = Fake`, `Stats.record.__code__ = ..`).
const REDIRECTING_NAMES: [&str; 3] = ["__class__", "__code__", "__getattribute__"];

/// Whether `expr` is `receiver`, the test object a method runs on.
fn is_receiver(expr: &Expr, receiver: Option<&str>) -> bool {
    matches!(expr, Expr::Name(name) if receiver == Some(name.id.as_str()))
}

/// The attribute names a piece of code writes on some object.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Replaced {
    names: BTreeSet<String>,
    /// A write under a name ripr cannot read.
    unreadable: bool,
    /// The same writes with the object they are made on.
    on: BTreeSet<Write>,
}

/// A write of one attribute.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
struct Write {
    /// The object as a dotted name (`stats`, `self.order`), or none.
    object: Option<String>,
    /// Whether `object` is an import path that a string spells
    /// (`patch("src.stats.record")`).
    is_path: bool,
    /// The attribute, or none under a name ripr cannot read.
    name: Option<String>,
    /// Made on an imported name by code `fixture_substitution.rs` reads.
    in_fixture_rules: bool,
    /// Made by code `fixture_substitution.rs` reads: it knows the strings the
    /// names of the module spell.
    in_fixture_code: bool,
    /// The imported name it is made on, when the file imports that module
    /// under another name too: those rules follow the name the test calls by.
    second_name: Option<String>,
}

impl Replaced {
    fn may_name(&self, method: &str) -> bool {
        self.unreadable || self.names_method(method)
    }

    fn names_method(&self, method: &str) -> bool {
        self.names.contains(method)
            || REDIRECTING_NAMES
                .iter()
                .any(|name| self.names.contains(*name))
    }

    fn merge(&mut self, other: &Self) {
        self.names.extend(other.names.iter().cloned());
        self.unreadable |= other.unreadable;
        self.on.extend(other.on.iter().cloned());
    }

    /// Note a write of `name`, or of a name ripr cannot read, on `object`.
    fn write(&mut self, object: Option<&Expr>, name: Option<&str>) {
        match name {
            Some(name) => {
                self.names.insert(name.to_string());
            }
            None => self.unreadable = true,
        }
        self.write_on(object, name);
    }

    /// Note the write for the object alone.
    fn write_on(&mut self, object: Option<&Expr>, name: Option<&str>) {
        let mut on = |object: Option<String>, is_path: bool, name: Option<&str>| {
            self.on.insert(Write {
                object,
                is_path,
                name: name.map(str::to_string),
                in_fixture_rules: false,
                in_fixture_code: false,
                second_name: None,
            });
        };
        let path = object.and_then(|object| match object {
            Expr::Constant(constant) => match &constant.value {
                Constant::Str(path) => Some(path.strip_suffix(".__dict__").unwrap_or(path)),
                _ => None,
            },
            _ => None,
        });
        if let Some(path) = path {
            on(Some(path.to_string()), true, name);
            if let Some((object, name)) = path.rsplit_once('.') {
                on(Some(object.to_string()), true, Some(name));
            }
        } else {
            // `stats.__class__` is the class, whatever `stats` is.
            let object = object
                .and_then(dotted_name)
                .filter(|object| !object.ends_with(".__class__"));
            on(object, false, name);
        }
    }

    /// Read `body`. A write on `receiver` itself changes the test object and
    /// not the owner's class.
    fn read(&mut self, body: &[Stmt], receiver: Option<&str>) {
        super::module_constants::visit_statements(body, &mut |statement| match statement {
            Stmt::Assign(stmt) => {
                for target in &stmt.targets {
                    self.read_target(target, receiver);
                }
            }
            Stmt::AugAssign(stmt) => self.read_target(&stmt.target, receiver),
            Stmt::AnnAssign(stmt) => self.read_target(&stmt.target, receiver),
            _ => {}
        });
        super::module_constants::visit_exprs_in_statements(body, &mut |expr| {
            self.read_expr(expr, receiver);
        });
    }

    fn read_expr(&mut self, expr: &Expr, receiver: Option<&str>) {
        // `for c.add in fakes:` and `with fake() as c.add:` write too.
        if matches!(expr, Expr::Attribute(attribute) if matches!(attribute.ctx, ast::ExprContext::Store))
        {
            self.read_target(expr, receiver);
        }
        let Expr::Call(call) = expr else {
            return;
        };
        self.read_instance_dict_call(call, receiver);
        let Some(callee) = callee_text(&call.func).filter(|callee| names_patch_api(callee)) else {
            return;
        };
        if call
            .args
            .first()
            .is_some_and(|first| is_receiver(first, receiver))
            || (receiver.is_some() && is_own_setattr(&call.func, receiver))
        {
            return;
        }
        // `setattr(c, "add", f)` and `patch.object(c, "add")` name the object
        // first; `c.__setattr__("add", f)` is called on it.
        let object = match call.func.as_ref() {
            Expr::Attribute(attribute)
                if attribute.attr.as_str() == "__setattr__"
                    && !matches!(attribute.value.as_ref(), Expr::Name(name)
                        if matches!(name.id.as_str(), "object" | "type")) =>
            {
                Some(attribute.value.as_ref())
            }
            _ => call.args.first().or_else(|| {
                call.keywords
                    .iter()
                    .find(|keyword| matches!(keyword.arg.as_deref(), Some("target" | "in_dict")))
                    .map(|keyword| &keyword.value)
            }),
        };
        let instance_dict = object.is_some_and(is_instance_dict);
        // `patch.dict(c.__dict__, {"add": f})`.
        let object = object.map(|object| {
            object_of_dict(object)
                .filter(|_| is_instance_dict(object))
                .unwrap_or(object)
        });
        // #19495 item 3: `patch.multiple(c, add=...)` names the method as a
        // keyword (other patch keywords such as `patch.dict(d, clear=True)`
        // are options), and `setattr(c, name, f)` hides it behind a name ripr
        // cannot read, as `patch(TARGET)` does.
        let api = callee.rsplit('.').next().unwrap_or(&callee);
        if api == "multiple" {
            for keyword in &call.keywords {
                self.write(object, keyword.arg.as_deref());
            }
        }
        // `patch.dict(c.__dict__, add=f)`.
        if api == "dict" && instance_dict {
            for keyword in &call.keywords {
                if !matches!(keyword.arg.as_deref(), Some("in_dict" | "values" | "clear")) {
                    self.write(object, keyword.arg.as_deref());
                }
            }
        }
        if unreadable_setattr_name(&callee, &call.args, &call.keywords)
            || unreadable_patch_target(&callee, call)
        {
            self.write(object, None);
        }
        // `setattr(c, "label", "add")` writes `label` alone.
        let names_at = |at: usize| match api {
            "setattr" | "__setattr__" | "delattr" | "object" => at < 2,
            "multiple" => at < 1,
            _ => true,
        };
        let names_under = |keyword: Option<&str>| match api {
            "setattr" | "delattr" | "object" | "multiple" => {
                matches!(keyword, None | Some("target" | "name" | "attribute"))
            }
            _ => true,
        };
        for (argument, is_name) in call
            .args
            .iter()
            .enumerate()
            .map(|(at, argument)| (argument, names_at(at)))
            .chain(
                call.keywords
                    .iter()
                    .map(|keyword| (&keyword.value, names_under(keyword.arg.as_deref()))),
            )
        {
            walk_expr(argument, &mut |inner| {
                if let Expr::Constant(constant) = inner
                    && let Constant::Str(text) = &constant.value
                {
                    let name = text.rsplit('.').next();
                    self.names.extend(name.map(str::to_string));
                    if is_name {
                        self.write_on(object, name);
                    }
                }
            });
        }
    }

    /// Read a target tree: `<anything>.<name>` as an assigned name, or a write
    /// of an instance dict (`c.__dict__[..]`, `vars(c)[..]`) under a key
    /// (#19495 item 3).
    fn read_target(&mut self, target: &Expr, receiver: Option<&str>) {
        match target {
            Expr::Attribute(attribute) if is_receiver(&attribute.value, receiver) => {}
            Expr::Attribute(attribute) => {
                self.write(Some(&attribute.value), Some(&attribute.attr));
            }
            Expr::Subscript(subscript)
                if is_instance_dict(&subscript.value)
                    && !is_dict_of_receiver(&subscript.value, receiver) =>
            {
                self.read_key(object_of_dict(&subscript.value), &subscript.slice);
            }
            Expr::Tuple(tuple) => tuple
                .elts
                .iter()
                .for_each(|elt| self.read_target(elt, receiver)),
            Expr::List(list) => list
                .elts
                .iter()
                .for_each(|elt| self.read_target(elt, receiver)),
            Expr::Starred(starred) => self.read_target(&starred.value, receiver),
            _ => {}
        }
    }

    /// #19495: a write into an instance dict through a call:
    /// `c.__dict__.update(add=f)`, `vars(c).update({"add": f})`,
    /// `c.__dict__.setdefault("add", f)`. A `**` keyword, a positional
    /// argument that is not a dict literal, or a key ripr cannot read may name
    /// any method.
    fn read_instance_dict_call(&mut self, call: &ast::ExprCall, receiver: Option<&str>) {
        let Expr::Attribute(attribute) = call.func.as_ref() else {
            return;
        };
        if !is_instance_dict(&attribute.value) || is_dict_of_receiver(&attribute.value, receiver) {
            return;
        }
        let object = object_of_dict(&attribute.value);
        match attribute.attr.as_str() {
            "update" => {
                for keyword in &call.keywords {
                    self.write(object, keyword.arg.as_deref());
                }
                for argument in &call.args {
                    let Expr::Dict(dict) = argument else {
                        self.write(object, None);
                        continue;
                    };
                    for key in &dict.keys {
                        match key {
                            Some(key) => self.read_key(object, key),
                            None => self.write(object, None),
                        }
                    }
                }
            }
            "setdefault" => {
                if let Some(key) = call.args.first() {
                    self.read_key(object, key);
                }
            }
            _ => {}
        }
    }

    fn read_key(&mut self, object: Option<&Expr>, key: &Expr) {
        match key {
            Expr::Constant(constant) => {
                if let Constant::Str(text) = &constant.value {
                    self.write(object, Some(text));
                }
            }
            _ => self.write(object, None),
        }
    }
}

// Test-with-function comparisons made while attaching helpers, so a test can
// pin that they do not grow with the square of the test count (#17318).
#[cfg(test)]
thread_local! {
    static HELPER_COMPARISONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The most helpers followed from one test (#19495). Past it the test is
/// still read, with the helpers found so far.
const MAX_REPLACING_HELPERS: usize = 16;

/// Attach to each test the source text of the module-level functions it
/// calls by bare name and the methods of its own class it calls through
/// `self.`, followed through those helpers' own such calls up to
/// [`MAX_REPLACING_HELPERS`] (#19495). [`test_replaces_method`] reads each
/// one like the test body, so a helper that replaces the owner method on a
/// receiver it is handed withholds the bound-receiver credit. Every
/// definition of a name is kept, so a name defined twice is read both ways.
/// A helper imported from another module is not followed (named limit in
/// RIPR-SPEC-0238).
pub(super) fn attach_replacing_helpers(source: &str, module: &[Stmt], tests: &mut [PythonTest]) {
    let text_of = |range: rustpython_parser::text_size::TextRange| {
        source
            .get(range.start().to_usize()..range.end().to_usize())
            .map(str::to_string)
    };
    let definition = |stmt: &Stmt| match stmt {
        Stmt::FunctionDef(function) => Some((function.name.to_string(), function.range())),
        Stmt::AsyncFunctionDef(function) => Some((function.name.to_string(), function.range())),
        _ => None,
    };
    // (class or "", name, text)
    let mut functions: Vec<(String, String, String)> = Vec::new();
    for stmt in module {
        if let Some((name, range)) = definition(stmt) {
            functions.extend(text_of(range).map(|text| (String::new(), name, text)));
        } else if let Stmt::ClassDef(class) = stmt {
            for member in &class.body {
                if let Some((name, range)) = definition(member) {
                    functions
                        .extend(text_of(range).map(|text| (class.name.to_string(), name, text)));
                }
            }
        }
    }
    if functions.is_empty() {
        return;
    }
    let index = HelperIndex::new(&functions);
    for test in tests.iter_mut() {
        let own_class = test
            .qualified_name
            .rsplit_once('.')
            .map_or("", |(class, _)| class);
        let mut taken: Vec<usize> = Vec::new();
        let mut pending: Vec<String> = vec![test.body_text.clone()];
        while let Some(text) = pending.pop() {
            if taken.len() >= MAX_REPLACING_HELPERS {
                break;
            }
            for at in index.candidates(own_class, &text) {
                if taken.len() >= MAX_REPLACING_HELPERS {
                    break;
                }
                if taken.contains(&at) {
                    continue;
                }
                let Some((class, name, body)) = functions.get(at) else {
                    continue;
                };
                let qualified = if class.is_empty() {
                    name.clone()
                } else {
                    format!("{class}.{name}")
                };
                if qualified == test.qualified_name {
                    continue;
                }
                #[cfg(test)]
                HELPER_COMPARISONS.with(|count| count.set(count.get() + 1));
                let called = if class.is_empty() {
                    super::related_tests::contains_call_name(&text, name)
                } else {
                    class == own_class && calls_through_self(&text, name)
                };
                if called {
                    taken.push(at);
                    pending.push(body.clone());
                }
            }
        }
        test.replacing_helpers = taken
            .into_iter()
            .filter_map(|at| functions.get(at).map(|(_, _, body)| body.clone()))
            .collect();
    }
}

/// The module's functions and methods by name, so a test body is read once for
/// the names it calls instead of once per function in the module. Asking every
/// function of every test made a test module's cost grow with the square of its
/// test count (#17318).
struct HelperIndex<'a> {
    by_name: std::collections::HashMap<(&'a str, &'a str), Vec<usize>>,
}

impl<'a> HelperIndex<'a> {
    fn new(functions: &'a [(String, String, String)]) -> Self {
        let mut by_name: std::collections::HashMap<(&str, &str), Vec<usize>> =
            std::collections::HashMap::new();
        for (at, (class, name, _)) in functions.iter().enumerate() {
            by_name.entry((class, name)).or_default().push(at);
        }
        Self { by_name }
    }

    /// Positions, in module order, of the functions `text` may call: those
    /// whose whole name stands directly before a `(`. Both call readings below
    /// require exactly that, so no function they accept is left out; they
    /// still decide which candidate is called.
    fn candidates(&self, own_class: &str, text: &str) -> Vec<usize> {
        let mut found = Vec::new();
        for (open, _) in text.match_indices('(') {
            let head = &text[..open];
            let start = head
                .char_indices()
                .rev()
                .take_while(|&(_, ch)| is_python_identifier_char(ch))
                .last()
                .map_or(open, |(at, _)| at);
            // A module function or a method of this class can pass the
            // call check above. Keep their combined source order below.
            let name = &head[start..];
            if let Some(module) = self.by_name.get(&("", name)) {
                found.extend(module);
            }
            if !own_class.is_empty()
                && let Some(methods) = self.by_name.get(&(own_class, name))
            {
                found.extend(methods);
            }
        }
        found.sort_unstable();
        found.dedup();
        found
    }
}

/// Whether `text` calls `self.<name>(`, with no identifier character before
/// `self`.
fn calls_through_self(text: &str, name: &str) -> bool {
    let needle = format!("self.{name}(");
    text.match_indices(&needle).any(|(at, _)| {
        !text[..at]
            .chars()
            .next_back()
            .is_some_and(|ch| is_python_identifier_char(ch) || ch == '.')
    })
}

/// Whether `callee(args)` is a `setattr`-style call (`setattr`,
/// `object.__setattr__`, `monkeypatch.setattr`) whose attribute-name argument
/// is not a string constant, so the attribute it replaces cannot be read.
/// `monkeypatch.setattr("pkg.Ledger.add", f)` names a dotted target in its
/// first argument and is read by the string-constant scan.
fn unreadable_setattr_name(callee: &str, args: &[Expr], keywords: &[ast::Keyword]) -> bool {
    let last = callee.rsplit('.').next().unwrap_or(callee);
    if !matches!(last, "setattr" | "__setattr__") {
        return false;
    }
    let is_str = |expr: &Expr| matches!(expr, Expr::Constant(constant) if matches!(constant.value, Constant::Str(_)));
    // `monkeypatch.setattr(c, name="offset", value=2)` passes the name as a
    // keyword; the string-constant scan reads it.
    let keyword_name = keywords
        .iter()
        .find(|keyword| keyword.arg.as_deref() == Some("name"))
        .map(|keyword| &keyword.value);
    match (args, keyword_name) {
        (_, Some(name)) => !is_str(name),
        ([first, ..], None) if is_str(first) && args.len() <= 2 => false,
        ([_, name, ..], None) => !is_str(name),
        _ => true,
    }
}

/// Whether `patch(target)` or `patch.object(c, name)` is given a target or a
/// name whose last segment is not spelled out.
fn unreadable_patch_target(callee: &str, call: &ast::ExprCall) -> bool {
    let mut names = callee.rsplit('.');
    let (position, keyword) = match (names.next(), names.next()) {
        // `client.patch(url)` sends a web request.
        (Some("patch"), None | Some("mock" | "mocker")) => (0, "target"),
        (Some("object"), Some("patch")) => (1, "attribute"),
        _ => return false,
    };
    let given = call.args.get(position).or_else(|| {
        call.keywords
            .iter()
            .find(|given| given.arg.as_deref() == Some(keyword))
            .map(|given| &given.value)
    });
    let is_str = |expr: &Expr| matches!(expr, Expr::Constant(constant) if matches!(constant.value, Constant::Str(_)));
    !given.is_some_and(|given| match given {
        // `f"{MODULE}.sleep"` spells the name it writes.
        Expr::JoinedStr(joined) => joined.values.last().is_some_and(|last| {
            matches!(last, Expr::Constant(constant)
                if matches!(&constant.value, Constant::Str(text) if text.contains('.')))
        }),
        given => is_str(given),
    })
}

/// Whether text names a patching API as a whole identifier (`setattr`,
/// `__setattr__`, `patch`, `monkeypatch`, as in `mocker.patch.object`), so
/// `dispatch` does not.
fn names_patch_api(text: &str) -> bool {
    text.split(|ch: char| !is_python_identifier_char(ch))
        .any(|word| matches!(word, "setattr" | "__setattr__" | "patch" | "monkeypatch"))
}

/// Whether `expr` reads an object's attribute dict: `<x>.__dict__` or
/// `vars(<x>)`.
fn is_instance_dict(expr: &Expr) -> bool {
    match expr {
        Expr::Attribute(attribute) => attribute.attr.as_str() == "__dict__",
        Expr::Call(call) => {
            matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "vars")
                && call.args.len() == 1
        }
        _ => false,
    }
}

/// The object whose attribute dict `dict` is.
fn object_of_dict(dict: &Expr) -> Option<&Expr> {
    match dict {
        Expr::Attribute(attribute) => Some(&attribute.value),
        Expr::Call(call) => call.args.first(),
        _ => None,
    }
}

/// `a` or `a.b.c`, and nothing that holds a call or a subscript.
fn dotted_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => {
            dotted_name(&attribute.value).map(|object| format!("{object}.{}", attribute.attr))
        }
        _ => None,
    }
}

/// Whether `callee` is `super().__setattr__`, which in a method writes on its
/// own object.
fn is_own_setattr(callee: &Expr, receiver: Option<&str>) -> bool {
    let Expr::Attribute(attribute) = callee else {
        return false;
    };
    attribute.attr.as_str() == "__setattr__"
        && (is_receiver(&attribute.value, receiver)
            || matches!(attribute.value.as_ref(), Expr::Call(call)
                if call.args.is_empty()
                    && matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "super")))
}

/// Whether `dict`, an instance dict, is that of `receiver`.
fn is_dict_of_receiver(dict: &Expr, receiver: Option<&str>) -> bool {
    match dict {
        Expr::Attribute(attribute) => is_receiver(&attribute.value, receiver),
        Expr::Call(call) => call
            .args
            .first()
            .is_some_and(|object| is_receiver(object, receiver)),
        _ => false,
    }
}

/// The dotted callee text of `name(...)`, `a.b.c(...)` or `a.b(...)(...)`.
fn callee_text(func: &Expr) -> Option<String> {
    match func {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => Some(format!(
            "{}.{}",
            callee_text(&attribute.value).unwrap_or_default(),
            attribute.attr
        )),
        Expr::Call(call) => callee_text(&call.func),
        _ => None,
    }
}

/// A quoted string in decorator text whose last dotted segment is `method`.
fn names_method(text: &str, method: &str) -> bool {
    text.split(['"', '\''])
        .skip(1)
        .step_by(2)
        .any(|quoted| quoted.rsplit('.').next() == Some(method))
}

#[cfg(test)]
mod tests;
