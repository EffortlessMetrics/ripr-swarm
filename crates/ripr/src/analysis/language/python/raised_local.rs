//! A changed local that can reach a caller only through a raise (#20284).
//!
//! `msg = "old"` -> `msg = "new"` before `raise ValueError(msg)` changes what
//! the exception says and nothing the function returns. An assertion on the
//! returned value therefore cannot notice it, however exact, just as it cannot
//! notice an edit of the message inside the `raise` itself. The changed line is
//! an assignment, so its probe family alone admits every kind of assertion.
//!
//! [`feeds_only_a_raise`] answers `true` for `NAME = VALUE` (over one line or
//! several) in two shapes:
//!
//! - every path from the assignment ends in a `raise`, and one of them carries
//!   the value, directly or through other plain locals ([`carry`]). The value
//!   may be any expression [`inert_names`] accepts;
//! - the value is a constant, the function assigns the name once, and every
//!   other place that names it is a `raise`, so a call that returns does not
//!   read it by name.
//!
//! The answer only withholds, and any unread form gives `false`, which keeps
//! the existing reading: a `try` body, `finally` or `with` around the
//! assignment or the raise (the function itself may catch it and return the
//! text), a function with a `try` that also names itself (it may catch its own
//! raise; the name on an attribute other than `__class__`, as in
//! `self.inner.pop(key)`, is taken to be another object's), a function inside another one (the outer one may catch it), a
//! function that declares a `global` or `nonlocal` name or holds a `lambda` or
//! nested `def`, a value or raised expression outside [`inert_names`], a raised
//! call that is not a class by its spelling (`self.error(msg)` may store the
//! text), or an old line that was something else.

use super::module_parse::parse_module_shared;
use super::source_utils::{SourceText, line_for_range_end, line_for_range_start};
use crate::analysis::language::python::rustpython_substrate::{
    Mode, Parse, StringKind, Tok, lexer::lex, parse,
};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::collections::BTreeSet;
use std::path::Path;

/// Whether the value changed on `line` can leave its function only inside a
/// raised exception.
pub(super) fn feeds_only_a_raise(source: &str, line: usize, old_line: Option<&str>) -> bool {
    let Ok(module) = parse_module_shared(Path::new("<raised-local>"), source) else {
        return false;
    };
    let Mod::Module(module) = module.as_ref() else {
        return false;
    };
    let text = SourceText::new(source);
    let Some(site) = changed_assignment(&module.body, &text, line, None, &[]) else {
        return false;
    };
    let Some((name, value)) = plain_assignment(site.assignment) else {
        return false;
    };
    let Some(words) = Words::of(text_of(source, site.function), name) else {
        return false;
    };
    if words.escapes {
        return false;
    }
    // An old line below the first is one part of a longer value.
    let part = line_for_range_start(&text, site.assignment.range()) != line;
    let old_value_is = |accepts: fn(&Expr) -> bool| {
        old_line.is_none_or(|old| old_value(old, name, part).is_some_and(|value| accepts(&value)))
    };
    let mut carriers = BTreeSet::from([name]);
    let mut raised = false;
    if inert(value)
        && old_value_is(inert)
        && carry(&site.after, &mut carriers, &mut raised) == Some(true)
        && raised
    {
        return true;
    }
    if !is_constant(value) || !old_value_is(is_constant) || words.dynamic {
        return false;
    }
    let body = match site.function {
        Stmt::FunctionDef(def) => &def.body,
        Stmt::AsyncFunctionDef(def) => &def.body,
        _ => return false,
    };
    let raised = reads_in_raises(body, name);
    raised > 0 && raised + 1 == words.mentions
}

/// What the function's tokens say about names, strings and comments apart.
pub(super) struct Words {
    /// Every place the name stands: as a word of code (an attribute or keyword
    /// of the same name counts too), or inside a field of an f-string.
    pub(super) mentions: usize,
    /// A module or enclosing name, or a function made here, may carry a value
    /// past the raise.
    pub(super) escapes: bool,
    /// The function may read a local by a name no token shows.
    pub(super) dynamic: bool,
}

impl Words {
    pub(super) fn of(function: &str, name: &str) -> Option<Self> {
        let mut words = Self {
            mentions: 0,
            escapes: false,
            dynamic: false,
        };
        let mut defs = 0;
        let mut own_name = None;
        let mut own_mentions = 0;
        let mut catches = false;
        // The last two tokens: what the attribute being read belongs to.
        let (mut before, mut last) = (Read::Other, Read::Other);
        for token in lex(function, Mode::Module) {
            let token = token.ok()?.0;
            let read = match &token {
                Tok::Dot => Read::Dot,
                Tok::Name { name } if last == Read::Dot && name != "__class__" => Read::Attribute,
                _ => Read::Other,
            };
            match token {
                Tok::Name { name: word } => {
                    words.read(&word, name);
                    // The first name after the first `def` is the function's.
                    if defs > 0 && own_name.is_none() {
                        own_name = Some(word.clone());
                    }
                    // `self.inner.pop(key)` in `pop` calls another object.
                    let elsewhere = last == Read::Dot && before == Read::Attribute;
                    own_mentions += usize::from(!elsewhere && own_name.as_ref() == Some(&word));
                }
                Tok::String {
                    value,
                    kind: StringKind::FString | StringKind::RawFString,
                    ..
                } => {
                    for word in replacement_fields(&value)
                        .split(|ch: char| ch.is_ascii() && !(ch.is_alphanumeric() || ch == '_'))
                    {
                        words.read(word, name);
                        own_mentions += usize::from(own_name.as_deref() == Some(word));
                    }
                }
                Tok::Try => catches = true,
                Tok::Global | Tok::Nonlocal | Tok::Lambda => words.escapes = true,
                Tok::Def => defs += 1,
                _ => {}
            }
            (before, last) = (last, read);
        }
        words.escapes |= defs > 1 || (catches && own_mentions > 1);
        Some(words)
    }

    fn read(&mut self, word: &str, name: &str) {
        self.mentions += usize::from(word == name);
        self.dynamic |= matches!(word, "locals" | "vars" | "eval" | "exec");
    }
}

/// What a token is to the attribute that follows it.
#[derive(Clone, Copy, PartialEq)]
enum Read {
    Attribute,
    Dot,
    Other,
}

/// The text of an f-string inside its `{...}` fields, without the literal
/// text around them. A brace inside a string within a field ends nothing, so
/// from the first quote in a field on, all of the text counts: a name may be
/// counted that nothing reads, but no read is missed.
fn replacement_fields(text: &str) -> String {
    let mut depth = 0_usize;
    let mut quoted = false;
    let mut fields = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '{' if depth == 0 && chars.peek() == Some(&'{') => {
                chars.next();
            }
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            '"' | '\'' if depth > 0 => quoted = true,
            _ if depth > 0 || quoted => {
                fields.push(ch);
                continue;
            }
            _ => {}
        }
        fields.push(' ');
    }
    fields
}

/// The changed assignment, the function that runs it, and the statements that
/// run after it up to the end of that function (or of the loop around it).
struct Site<'a> {
    assignment: &'a Stmt,
    function: &'a Stmt,
    after: Vec<&'a Stmt>,
}

fn changed_assignment<'a>(
    body: &'a [Stmt],
    source: &SourceText<'_>,
    line: usize,
    function: Option<&'a Stmt>,
    outer: &[&'a Stmt],
) -> Option<Site<'a>> {
    let index = body.iter().position(|stmt| holds(source, stmt, line))?;
    let stmt = &body[index];
    let after: Vec<&Stmt> = body[index + 1..]
        .iter()
        .chain(outer.iter().copied())
        .collect();
    let inner = |block: &[Stmt]| block.iter().any(|stmt| holds(source, stmt, line));
    // The block of `stmt` that holds the line, when the line is inside one.
    let block = |blocks: &[&'a [Stmt]]| blocks.iter().copied().find(|block| inner(block));
    let within = |blocks: &[&'a [Stmt]], after: &[&'a Stmt]| {
        changed_assignment(block(blocks)?, source, line, function, after)
    };
    match stmt {
        // Around a function inside a function, the outer one may catch the
        // raise and return its text.
        Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
            if function.is_some() =>
        {
            None
        }
        Stmt::FunctionDef(def) => changed_assignment(&def.body, source, line, Some(stmt), &[]),
        Stmt::AsyncFunctionDef(def) => changed_assignment(&def.body, source, line, Some(stmt), &[]),
        Stmt::ClassDef(def) => changed_assignment(&def.body, source, line, None, &[]),
        Stmt::If(branch) => within(&[&branch.body, &branch.orelse], &after),
        Stmt::Match(matched) => {
            let arms: Vec<&[Stmt]> = matched.cases.iter().map(|case| &case.body[..]).collect();
            within(&arms, &after)
        }
        // The end of a loop body runs the header again, not the next statement.
        Stmt::For(each) if inner(&each.orelse) => within(&[&each.orelse], &after),
        Stmt::For(each) => within(&[&each.body], &[]),
        Stmt::AsyncFor(each) if inner(&each.orelse) => within(&[&each.orelse], &after),
        Stmt::AsyncFor(each) => within(&[&each.body], &[]),
        Stmt::While(each) if inner(&each.orelse) => within(&[&each.orelse], &after),
        Stmt::While(each) => within(&[&each.body], &[]),
        // A raise in a handler or in `else` leaves the statement; one in the
        // body may be caught, and a `finally` may replace it.
        Stmt::Try(attempt) if attempt.finalbody.is_empty() => {
            let mut blocks: Vec<&[Stmt]> = attempt.handlers.iter().map(handler_body).collect();
            blocks.push(&attempt.orelse);
            within(&blocks, &after)
        }
        Stmt::Assign(_) | Stmt::AnnAssign(_) => Some(Site {
            assignment: stmt,
            function: function?,
            after,
        }),
        _ => None,
    }
}

fn handler_body(handler: &ast::ExceptHandler) -> &[Stmt] {
    let ast::ExceptHandler::ExceptHandler(handler) = handler;
    &handler.body
}

/// `NAME = VALUE` or `NAME: T = VALUE`.
pub(super) fn plain_assignment(stmt: &Stmt) -> Option<(&str, &Expr)> {
    let (target, value) = match stmt {
        Stmt::Assign(assign) => {
            let [target] = assign.targets.as_slice() else {
                return None;
            };
            (target, assign.value.as_ref())
        }
        Stmt::AnnAssign(assign) => (assign.target.as_ref(), assign.value.as_deref()?),
        _ => return None,
    };
    match target {
        Expr::Name(name) => Some((name.id.as_str(), value)),
        _ => None,
    }
}

/// The value the old line gave `name`: the whole assignment, or one line of a
/// value written over several lines (`"part "` or a last `"part")`).
fn old_value(old: &str, name: &str, part: bool) -> Option<Expr> {
    let old = old.trim();
    if let Ok(body) = ast::Suite::parse(old, "<old-assignment>")
        && let [stmt] = body.as_slice()
        && !matches!(stmt, Stmt::Expr(_))
    {
        return plain_assignment(stmt)
            .filter(|(assigned, _)| *assigned == name)
            .map(|(_, value)| value.clone());
    }
    if !part {
        return None;
    }
    [format!("({old}\n)"), format!("({old}")]
        .iter()
        .find_map(|text| match parse(text, Mode::Expression, "<old-part>") {
            Ok(Mod::Expression(expression)) => Some(*expression.body),
            _ => None,
        })
}

/// Follows the changed value through the statements that run next. `carriers`
/// holds the names that have it, and `raised` turns true when a `raise` reads
/// one. `Some(true)` when every path ends in a `raise`, `Some(false)` when one
/// may run on, `None` for a statement that may return, repeat, or leave an
/// effect behind.
fn carry<'a>(
    stmts: &[&'a Stmt],
    carriers: &mut BTreeSet<&'a str>,
    raised: &mut bool,
) -> Option<bool> {
    for stmt in stmts {
        match stmt {
            Stmt::Pass(_) => {}
            Stmt::Raise(raise) => {
                *raised |= raised_names(raise)?
                    .iter()
                    .any(|name| carriers.contains(name));
                return Some(true);
            }
            Stmt::If(branch) => {
                inert_names(&branch.test)?;
                let mut after = BTreeSet::new();
                let mut ends = true;
                for block in [&branch.body, &branch.orelse] {
                    let mut within = carriers.clone();
                    let block: Vec<&Stmt> = block.iter().collect();
                    if !carry(&block, &mut within, raised)? {
                        ends = false;
                        after.extend(within);
                    }
                }
                if ends {
                    return Some(true);
                }
                *carriers = after;
            }
            _ => {
                let (target, value) = plain_assignment(stmt)?;
                if inert_names(value)?
                    .iter()
                    .any(|name| carriers.contains(name))
                {
                    carriers.insert(target);
                } else {
                    carriers.remove(target);
                }
            }
        }
    }
    Some(false)
}

/// The names a `raise` reads. An exception call, `Kind(...)`, must be spelled
/// as a class: a helper such as `self.error(msg)` may store the text.
fn raised_names(raise: &ast::StmtRaise) -> Option<Vec<&str>> {
    let mut names = Vec::new();
    if let Some(cause) = raise.cause.as_deref() {
        names.extend(inert_names(cause)?);
    }
    match raise.exc.as_deref() {
        Some(Expr::Call(call)) => {
            let kind = match call.func.as_ref() {
                Expr::Name(name) => name.id.as_str(),
                Expr::Attribute(read) => read.attr.as_str(),
                _ => return None,
            };
            if !kind.trim_start_matches('_').starts_with(char::is_uppercase) {
                return None;
            }
            inert_names(&call.func)?;
            names.extend(argument_names(call)?);
        }
        Some(other) => names.extend(inert_names(other)?),
        None => {}
    }
    Some(names)
}

fn argument_names(call: &ast::ExprCall) -> Option<Vec<&str>> {
    let keywords = call.keywords.iter().map(|keyword| &keyword.value);
    all_names(call.args.iter().chain(keywords))
}

fn all_names<'a>(parts: impl IntoIterator<Item = &'a Expr>) -> Option<Vec<&'a str>> {
    let mut names = Vec::new();
    for part in parts {
        names.extend(inert_names(part)?);
    }
    Some(names)
}

/// The names `expr` reads, or `None` when evaluating it may leave something
/// behind that a test could read. Accepted are names, literals, operators,
/// formatting, and a few pure builtins.
pub(super) fn inert_names(expr: &Expr) -> Option<Vec<&str>> {
    match expr {
        Expr::Constant(_) => Some(Vec::new()),
        Expr::Name(name) => Some(vec![name.id.as_str()]),
        Expr::Attribute(read) => inert_names(&read.value),
        Expr::Subscript(read) => all_names([read.value.as_ref(), read.slice.as_ref()]),
        Expr::Slice(range) => all_names(
            [&range.lower, &range.upper, &range.step]
                .into_iter()
                .filter_map(|bound| bound.as_deref()),
        ),
        Expr::JoinedStr(text) => all_names(&text.values),
        Expr::FormattedValue(part) => {
            all_names(std::iter::once(part.value.as_ref()).chain(part.format_spec.as_deref()))
        }
        Expr::BinOp(op) => all_names([op.left.as_ref(), op.right.as_ref()]),
        Expr::UnaryOp(op) => inert_names(&op.operand),
        Expr::BoolOp(op) => all_names(&op.values),
        Expr::Compare(op) => all_names(std::iter::once(op.left.as_ref()).chain(&op.comparators)),
        Expr::IfExp(choice) => all_names([
            choice.test.as_ref(),
            choice.body.as_ref(),
            choice.orelse.as_ref(),
        ]),
        Expr::Tuple(items) => all_names(&items.elts),
        Expr::List(items) => all_names(&items.elts),
        Expr::Dict(items) => all_names(items.keys.iter().flatten().chain(&items.values)),
        Expr::Call(call) => {
            let pure = match call.func.as_ref() {
                Expr::Name(name) => matches!(
                    name.id.as_str(),
                    "str" | "repr" | "len" | "type" | "format" | "isinstance" | "sorted"
                ),
                // `"...".format(x)`, `", ".join(names)`: a method of a literal.
                Expr::Attribute(method) => is_constant(&method.value),
                _ => false,
            };
            pure.then(|| argument_names(call))?
        }
        _ => None,
    }
}

fn inert(expr: &Expr) -> bool {
    inert_names(expr).is_some()
}

fn is_constant(expr: &Expr) -> bool {
    matches!(expr, Expr::Constant(_))
}

/// How often the `raise` statements the function does not catch read `name`.
fn reads_in_raises(body: &[Stmt], name: &str) -> usize {
    let mut blocks: Vec<&[Stmt]> = vec![body];
    let mut reads = 0;
    while let Some(block) = blocks.pop() {
        for stmt in block {
            match stmt {
                Stmt::Raise(raise) => {
                    let names = raised_names(raise).unwrap_or_default();
                    reads += names.iter().filter(|read| **read == name).count();
                }
                Stmt::If(branch) => blocks.extend([&branch.body[..], &branch.orelse]),
                Stmt::Match(matched) => {
                    blocks.extend(matched.cases.iter().map(|case| &case.body[..]));
                }
                Stmt::For(each) => blocks.extend([&each.body[..], &each.orelse]),
                Stmt::AsyncFor(each) => blocks.extend([&each.body[..], &each.orelse]),
                Stmt::While(each) => blocks.extend([&each.body[..], &each.orelse]),
                Stmt::Try(attempt) if attempt.finalbody.is_empty() => {
                    blocks.extend(attempt.handlers.iter().map(handler_body));
                    blocks.push(&attempt.orelse);
                }
                _ => {}
            }
        }
    }
    reads
}

fn holds(source: &SourceText<'_>, stmt: &Stmt, line: usize) -> bool {
    (line_for_range_start(source, stmt.range())..=line_for_range_end(source, stmt.range()))
        .contains(&line)
}

pub(super) fn text_of<'a>(source: &'a str, stmt: &Stmt) -> &'a str {
    source
        .get(stmt.start().to_usize()..stmt.end().to_usize())
        .unwrap_or_default()
}
