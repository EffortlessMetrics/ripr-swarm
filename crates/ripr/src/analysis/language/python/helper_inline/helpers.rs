//! Which same-file helpers a call can be replaced by, and how (#21506).
//!
//! A helper qualifies when it is a plain `def` of the module, or a plain
//! method of the test's class called on `self`, with that name defined once in
//! the file, and its body only
//!
//! binds a name once (`out = total(size)`), asserts, or calls something as a
//! statement.
//!
//! A name bound for the next statement alone is folded into it, so the assert
//! reads `assert total(0) == False`; a name read more than once is kept as its
//! own statement, when the test does not spell it.
//!
//! An argument takes the place of its parameter only when that runs the same
//! code: a literal or a plain name anywhere; a list, dict, set or new object of
//! a named class only for a parameter that is read at most once; and any other
//! call or attribute only for a parameter that is read once, before anything
//! the helper runs.
//!
//! A helper that runs no code of its own, such as
//! `assert obj.writes == want`, only looks at what the test built. It takes
//! literals alone here: `helper_assertions` reads its other calls, and also
//! asks whether the object it looks at still holds what the test ran.

use super::{any_expr, is_string, on_one_line, span, word_char, words};
use crate::analysis::language::python::module_constants::{visit_statements, walk_expr};
use rustpython_parser::ast::{self, Expr, Stmt};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

/// The class a helper belongs to (`None` for a function) and its name.
pub(super) type HelperScope = (Option<String>, String);

pub(super) struct Helper {
    parameters: Vec<Parameter>,
    statements: Vec<Vec<Piece>>,
    /// Names the helper reads from its module.
    reads: BTreeSet<String>,
    /// Names the helper's kept bindings write into the test.
    pub(super) introduces: BTreeSet<String>,
    /// Whether the helper calls anything but builtins and assertions.
    runs: bool,
    /// Names the module imports or defines as a class: an attribute of one
    /// reads the same whenever it is read.
    fixed_roots: BTreeSet<String>,
}

struct Parameter {
    name: String,
    default: Option<String>,
    keyword_only: bool,
}

#[derive(Clone, Debug)]
enum Piece {
    Text(String),
    /// A parameter read; `first` when the helper runs nothing before it.
    Parameter {
        index: usize,
        first: bool,
    },
    Local(String),
}

/// The helper a call names: a bare name, or a method of `class` on `self`.
pub(super) fn helper_named_by(call: &ast::ExprCall, class: Option<&str>) -> Option<HelperScope> {
    match &*call.func {
        Expr::Name(name) => Some((None, name.id.to_string())),
        Expr::Attribute(attribute) => {
            let class = class?;
            matches!(&*attribute.value, Expr::Name(name) if name.id.as_str() == "self")
                .then(|| (Some(class.to_string()), attribute.attr.to_string()))
        }
        _ => None,
    }
}

pub(super) fn collect_helpers(source: &str, body: &[Stmt]) -> BTreeMap<HelperScope, Helper> {
    let mut fixed_roots = BTreeSet::new();
    let mut candidates: Vec<(HelperScope, &ast::StmtFunctionDef)> = Vec::new();
    for stmt in body {
        match stmt {
            Stmt::Import(import) => {
                fixed_roots.extend(import.names.iter().map(super::bound_by_import));
            }
            Stmt::ImportFrom(import) => {
                fixed_roots.extend(import.names.iter().map(super::bound_by_import));
            }
            Stmt::FunctionDef(function) => {
                candidates.push(((None, function.name.to_string()), function));
            }
            Stmt::ClassDef(class) => {
                fixed_roots.insert(class.name.to_string());
                if !class.decorator_list.iter().all(is_pytest_mark) {
                    continue;
                }
                for member in &class.body {
                    if let Stmt::FunctionDef(method) = member {
                        let scope = (Some(class.name.to_string()), method.name.to_string());
                        candidates.push((scope, method));
                    }
                }
            }
            _ => {}
        }
    }
    let defined: BTreeSet<&str> = candidates
        .iter()
        .map(|(_, function)| function.name.as_str())
        .collect();
    let mut known = fixed_roots.clone();
    known.extend(defined.iter().map(ToString::to_string));
    let mut prose: Option<Vec<(usize, usize)>> = None;
    let mut helpers = BTreeMap::new();
    for (scope, function) in &candidates {
        if scope.1.starts_with("test") || !function.decorator_list.is_empty() {
            continue;
        }
        let method = scope.0.is_some();
        let Some(helper) = read_helper(source, function, method, &defined, &fixed_roots, &known)
        else {
            continue;
        };
        let prose = prose.get_or_insert_with(|| docstrings(body));
        if defined_once_and_only_called(source, prose, scope) {
            helpers.insert(scope.clone(), helper);
        }
    }
    helpers
}

/// `@pytest.mark.NAME`, called or not: it leaves the class as it is.
fn is_pytest_mark(decorator: &Expr) -> bool {
    let target = match decorator {
        Expr::Call(call) => &*call.func,
        other => other,
    };
    matches!(target, Expr::Attribute(mark)
        if matches!(&*mark.value, Expr::Attribute(marks)
            if marks.attr.as_str() == "mark"
                && matches!(&*marks.value, Expr::Name(root) if root.id.as_str() == "pytest")))
}

/// The byte spans of strings that are whole statements.
fn docstrings(body: &[Stmt]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    visit_statements(body, &mut |stmt| {
        if is_docstring(stmt) {
            spans.push(span(stmt));
        }
    });
    spans
}

fn is_docstring(stmt: &Stmt) -> bool {
    matches!(stmt, Stmt::Expr(expr) if is_string(&expr.value))
}

/// Whether the file spells the helper's name only in its one `def`, in direct
/// calls, and in comments and docstrings. Any other mention may rebind it.
fn defined_once_and_only_called(
    source: &str,
    docstrings: &[(usize, usize)],
    (class, name): &HelperScope,
) -> bool {
    let mut definitions = 0;
    for at in words(source, name) {
        if docstrings
            .iter()
            .any(|(start, end)| *start <= at && at < *end)
            || in_comment(source, at)
        {
            continue;
        }
        let head = source[..at].trim_end();
        let follows = |keyword: &str| {
            head.strip_suffix(keyword)
                .is_some_and(|rest| !rest.ends_with(word_char))
        };
        if follows("def") {
            definitions += 1;
            continue;
        }
        let called = source[at + name.len()..].trim_start().starts_with('(');
        // A method is reached through an object only.
        if !called
            || follows("class")
            || head.ends_with('@')
            || (class.is_some() && !head.ends_with('.'))
        {
            return false;
        }
    }
    definitions == 1
}

/// Whether byte `at` lies in a `#` comment. A quote before the `#` leaves it
/// undecided, and the mention counts as code.
fn in_comment(source: &str, at: usize) -> bool {
    let line = source[..at].rfind('\n').map_or(0, |newline| newline + 1);
    source[line..at]
        .split_once('#')
        .is_some_and(|(code, _)| !code.contains(['\'', '"']))
}

fn read_helper(
    source: &str,
    function: &ast::StmtFunctionDef,
    method: bool,
    defined: &BTreeSet<&str>,
    fixed_roots: &BTreeSet<String>,
    known: &BTreeSet<String>,
) -> Option<Helper> {
    let args = &function.args;
    if args.vararg.is_some() || args.kwarg.is_some() || !args.posonlyargs.is_empty() {
        return None;
    }
    let positional = if method {
        let (receiver, rest) = args.args.split_first()?;
        if receiver.def.arg.as_str() != "self" || receiver.default.is_some() {
            return None;
        }
        rest
    } else {
        args.args.as_slice()
    };
    let mut parameters = Vec::new();
    for (arg, keyword_only) in positional
        .iter()
        .map(|arg| (arg, false))
        .chain(args.kwonlyargs.iter().map(|arg| (arg, true)))
    {
        let default = match arg.default.as_deref() {
            Some(default) if is_fixed_literal(default) => Some(literal_text(source, default)?),
            Some(_) => return None,
            None => None,
        };
        parameters.push(Parameter {
            name: arg.def.arg.to_string(),
            default,
            keyword_only,
        });
    }
    let body = match function.body.split_first() {
        Some((first, rest)) if is_docstring(first) => rest,
        _ => function.body.as_slice(),
    };
    let mut locals = BTreeSet::new();
    for (local, _) in body.iter().filter_map(binding) {
        if local == "self"
            || parameters.iter().any(|parameter| parameter.name == local)
            || !locals.insert(local.to_string())
        {
            return None;
        }
    }
    let reader = Reader {
        source,
        parameters: &parameters,
        locals: &locals,
        defined,
        known,
    };
    let body = reader.body(body)?;
    Some(Helper {
        statements: body.statements,
        reads: body.reads,
        runs: body.runs,
        introduces: body.introduces,
        fixed_roots: fixed_roots.clone(),
        parameters,
    })
}

/// `name = value`, with or without an annotation.
fn binding(stmt: &Stmt) -> Option<(&str, &Expr)> {
    let (target, value) = match stmt {
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [target] => (target, &*assign.value),
            _ => return None,
        },
        Stmt::AnnAssign(assign) => (&*assign.target, assign.value.as_deref()?),
        _ => return None,
    };
    match target {
        Expr::Name(name) => Some((name.id.as_str(), value)),
        _ => None,
    }
}

struct Reader<'a> {
    source: &'a str,
    parameters: &'a [Parameter],
    locals: &'a BTreeSet<String>,
    defined: &'a BTreeSet<&'a str>,
    /// Every name the module imports or defines.
    known: &'a BTreeSet<String>,
}

/// One statement of a helper.
struct Read<'a> {
    pieces: Vec<Piece>,
    binds: Option<&'a str>,
    /// What the statement evaluates first: the value bound, asserted or run.
    expr: &'a Expr,
    asserts: bool,
}

struct Body {
    statements: Vec<Vec<Piece>>,
    reads: BTreeSet<String>,
    introduces: BTreeSet<String>,
    runs: bool,
}

impl Reader<'_> {
    fn body(&self, body: &[Stmt]) -> Option<Body> {
        let mut reads = Vec::new();
        for stmt in body {
            reads.push(self.statement(stmt)?);
        }
        if !reads.iter().any(|read| read.asserts) {
            return None;
        }
        let mut statements: Vec<Vec<Piece>> = Vec::new();
        let mut introduces = BTreeSet::new();
        // The value of a name, to stand where the next statement reads it.
        let mut waiting: Option<(&str, Vec<Piece>)> = None;
        for (index, read) in reads.iter().enumerate() {
            let mut pieces = read.pieces.clone();
            if let Some((name, value)) = waiting.take() {
                pieces = folded(pieces, name, &value);
            }
            if !statements.is_empty() {
                for piece in &mut pieces {
                    if let Piece::Parameter { first, .. } = piece {
                        *first = false;
                    }
                }
            }
            let Some(name) = read.binds else {
                statements.push(pieces);
                continue;
            };
            if self.folds(name, &reads, index + 1) {
                waiting = Some((name, in_parentheses(pieces, read.expr)));
            } else {
                pieces.insert(0, Piece::Text(format!("{name} = ")));
                introduces.insert(name.to_string());
                statements.push(pieces);
            }
        }
        Some(Body {
            statements,
            reads: self.module_names(body),
            introduces,
            runs: reads.iter().any(|read| self.runs(read.expr)),
        })
    }

    /// Whether `expr` calls a function of the file or an import, or a method.
    fn runs(&self, expr: &Expr) -> bool {
        any_expr(expr, |inner| {
            let Expr::Call(call) = inner else {
                return false;
            };
            match &*call.func {
                Expr::Name(name) => self.known.contains(name.id.as_str()),
                Expr::Attribute(method) => !method.attr.starts_with("assert"),
                _ => true,
            }
        })
    }

    /// The names `body` reads that are neither its parameters nor its own.
    fn module_names(&self, body: &[Stmt]) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        let mut read = |expr: &Expr| {
            if let Expr::Name(name) = expr
                && name.id.as_str() != "self"
                && !self.locals.contains(name.id.as_str())
                && self.parameter(name.id.as_str()).is_none()
            {
                names.insert(name.id.to_string());
            }
        };
        for stmt in body {
            super::visit_statement_exprs(stmt, &mut read);
        }
        names
    }

    fn parameter(&self, name: &str) -> Option<usize> {
        self.parameters
            .iter()
            .position(|parameter| parameter.name == name)
    }

    fn statement<'s>(&self, stmt: &'s Stmt) -> Option<Read<'s>> {
        if let Some((name, value)) = binding(stmt) {
            return Some(Read {
                pieces: self.pieces(value)?,
                binds: Some(name),
                expr: value,
                asserts: false,
            });
        }
        match stmt {
            Stmt::Assert(assertion) => {
                let mut pieces = vec![Piece::Text("assert ".to_string())];
                pieces.extend(self.pieces(&assertion.test)?);
                // The message is built for a failed assert only, and has no
                // say in whether it fails.
                if let Some(message) = assertion.msg.as_deref()
                    && matches!(message, Expr::Name(_) | Expr::Constant(_))
                    && let Some(message) = self.pieces(message)
                {
                    pieces.push(Piece::Text(", ".to_string()));
                    pieces.extend(message);
                }
                Some(Read {
                    pieces,
                    binds: None,
                    expr: &assertion.test,
                    asserts: true,
                })
            }
            Stmt::Expr(statement) => {
                let Expr::Call(call) = &*statement.value else {
                    return None;
                };
                let callee = match &*call.func {
                    Expr::Name(name) => name.id.as_str(),
                    Expr::Attribute(attribute) => attribute.attr.as_str(),
                    _ => return None,
                };
                Some(Read {
                    pieces: self.pieces(&statement.value)?,
                    binds: None,
                    expr: &statement.value,
                    asserts: callee.starts_with("assert") || self.defined.contains(callee),
                })
            }
            _ => None,
        }
    }

    /// The text of `expr`, cut at each parameter and local it reads.
    fn pieces(&self, expr: &Expr) -> Option<Vec<Piece>> {
        let mut uses: Vec<((usize, usize), Piece)> = Vec::new();
        let unread = any_expr(expr, |inner| {
            if let Expr::Name(name) = inner {
                let at = span(name);
                let id = name.id.as_str();
                if let Some(index) = self.parameter(id) {
                    let first = runs_first(expr, at.0);
                    uses.push((at, Piece::Parameter { index, first }));
                } else if self.locals.contains(id) {
                    uses.push((at, Piece::Local(id.to_string())));
                }
            }
            matches!(
                inner,
                Expr::Lambda(_)
                    | Expr::ListComp(_)
                    | Expr::SetComp(_)
                    | Expr::DictComp(_)
                    | Expr::GeneratorExp(_)
                    | Expr::JoinedStr(_)
                    | Expr::NamedExpr(_)
                    | Expr::Await(_)
                    | Expr::Yield(_)
                    | Expr::YieldFrom(_)
            )
        });
        if unread {
            return None;
        }
        uses.sort_by_key(|(at, _)| *at);
        let (start, end) = span(expr);
        // Lines are joined over the whole text: a `#` between two reads ends
        // its line for both.
        on_one_line(self.source.get(start..end)?)?;
        let mut from = start;
        let mut pieces = Vec::new();
        for ((start, end), piece) in uses {
            pieces.push(Piece::Text(self.text(from, start)?));
            pieces.push(piece);
            from = end;
        }
        pieces.push(Piece::Text(self.text(from, end)?));
        Some(pieces)
    }

    fn text(&self, start: usize, end: usize) -> Option<String> {
        let mut lines = self.source.get(start..end)?.split('\n');
        let mut text = lines.next()?.to_string();
        for line in lines {
            text.push(' ');
            text.push_str(line.trim_start());
        }
        Some(text)
    }

    /// Whether `name` is read once in the helper, by the statement at `next`
    /// and before anything else that statement runs: then its value can stand
    /// in its place.
    fn folds(&self, name: &str, reads: &[Read], next: usize) -> bool {
        let mentions = |read: &Read| {
            read.pieces
                .iter()
                .filter(|piece| matches!(piece, Piece::Local(local) if local == name))
                .count()
        };
        reads.iter().map(mentions).sum::<usize>() == 1
            && reads.get(next).is_some_and(|next| {
                any_expr(next.expr, |inner| {
                    matches!(inner, Expr::Name(local) if local.id.as_str() == name)
                        && runs_first(next.expr, span(inner).0)
                })
            })
    }
}

/// `pieces` with `value` where they read `name`. What they read themselves
/// comes after the value now.
fn folded(pieces: Vec<Piece>, name: &str, value: &[Piece]) -> Vec<Piece> {
    let mut placed = Vec::new();
    for piece in pieces {
        match piece {
            Piece::Local(local) if local == name => placed.extend(value.iter().cloned()),
            Piece::Parameter { index, .. } => placed.push(Piece::Parameter {
                index,
                first: false,
            }),
            other => placed.push(other),
        }
    }
    placed
}

/// `pieces` as they can stand where a name stood.
fn in_parentheses(mut pieces: Vec<Piece>, expr: &Expr) -> Vec<Piece> {
    if !matches!(
        expr,
        Expr::Name(_)
            | Expr::Call(_)
            | Expr::Attribute(_)
            | Expr::Subscript(_)
            | Expr::List(_)
            | Expr::Dict(_)
            | Expr::Set(_)
    ) {
        pieces.insert(0, Piece::Text("(".to_string()));
        pieces.push(Piece::Text(")".to_string()));
    }
    pieces
}

/// Whether evaluating `expr` always reaches the name at byte `at`, with
/// nothing before it but reads of plain names and literals.
fn runs_first(expr: &Expr, at: usize) -> bool {
    let holds = |inner: &Expr| {
        let (start, end) = span(inner);
        start <= at && at < end
    };
    let mut callees: Vec<(usize, usize)> = Vec::new();
    let mut first = true;
    walk_expr(expr, &mut |inner| {
        let ended = span(inner).1 <= at;
        match inner {
            // The left operand always runs; a later one may not.
            Expr::BoolOp(operation) => {
                first &= !operation.values.iter().skip(1).any(holds);
            }
            Expr::IfExp(choice) => {
                first &= !holds(&choice.body) && !holds(&choice.orelse);
            }
            Expr::Compare(compare) => {
                first &= !compare.comparators.iter().skip(1).any(holds);
            }
            Expr::Call(call) => {
                first &= !ended;
                // A callee is looked up before its arguments, and not run.
                if !ended
                    && let Expr::Attribute(callee) = &*call.func
                    && matches!(&*callee.value, Expr::Name(_))
                {
                    callees.push(span(&*call.func));
                }
            }
            Expr::Attribute(_) | Expr::Subscript(_) => {
                first &= !ended || callees.contains(&span(inner));
            }
            Expr::BinOp(_) | Expr::UnaryOp(_) => first &= !ended,
            _ => {}
        }
    });
    first
}

/// How an argument may be placed.
enum Argument {
    /// Anywhere, any number of times.
    Anywhere(String),
    /// Once at most: each evaluation gives a new object.
    Once(String),
    /// Exactly once, before anything the helper runs.
    First(String),
}

impl Helper {
    /// The helper's statements for this call, `;`-joined.
    pub(super) fn statements(
        &self,
        source: &str,
        call: &ast::ExprCall,
        bound: &BTreeSet<String>,
    ) -> Option<String> {
        // A name the helper reads from the module must mean the same in the
        // test.
        if self.reads.iter().any(|name| bound.contains(name)) {
            return None;
        }
        let arguments = self.arguments(source, call, bound)?;
        for (index, argument) in arguments.iter().enumerate() {
            let uses: Vec<bool> = self
                .statements
                .iter()
                .flatten()
                .filter_map(|piece| match piece {
                    Piece::Parameter { index: read, first } if *read == index => Some(*first),
                    _ => None,
                })
                .collect();
            let fits = match argument {
                Argument::Anywhere(_) => true,
                Argument::Once(_) => uses.len() <= 1,
                Argument::First(_) => uses == [true],
            };
            if !fits {
                return None;
            }
        }
        let mut written = Vec::new();
        for pieces in &self.statements {
            let mut text = String::new();
            for (position, piece) in pieces.iter().enumerate() {
                let index = match piece {
                    Piece::Text(part) | Piece::Local(part) => {
                        text.push_str(part);
                        continue;
                    }
                    Piece::Parameter { index, .. } => *index,
                };
                let (Argument::Anywhere(argument)
                | Argument::Once(argument)
                | Argument::First(argument)) = arguments.get(index)?;
                // `5.bit_length()` is not a method call on a number.
                let member = argument.starts_with(|ch: char| ch.is_ascii_digit())
                    && matches!(pieces.get(position + 1), Some(Piece::Text(next))
                        if next.trim_start().starts_with('.'));
                if member {
                    text.push_str(&format!("({argument})"));
                } else {
                    text.push_str(argument);
                }
            }
            written.push(text);
        }
        Some(written.join("; "))
    }

    /// One argument per parameter, in parameter order.
    fn arguments(
        &self,
        source: &str,
        call: &ast::ExprCall,
        bound: &BTreeSet<String>,
    ) -> Option<Vec<Argument>> {
        let mut given: Vec<Option<Argument>> = self.parameters.iter().map(|_| None).collect();
        let positional = self
            .parameters
            .iter()
            .filter(|parameter| !parameter.keyword_only)
            .count();
        if call.args.len() > positional {
            return None;
        }
        for (slot, value) in given.iter_mut().zip(&call.args) {
            *slot = Some(self.argument(source, value, bound)?);
        }
        for keyword in &call.keywords {
            let name = keyword.arg.as_ref()?;
            let index = self
                .parameters
                .iter()
                .position(|parameter| parameter.name == name.as_str())?;
            let slot = given.get_mut(index)?;
            if slot.is_some() {
                return None;
            }
            *slot = Some(self.argument(source, &keyword.value, bound)?);
        }
        // Two arguments that run something keep an order that the helper's
        // reads may not have.
        let running = given
            .iter()
            .filter(|argument| matches!(argument, Some(Argument::First(_))))
            .count();
        if running > 1 {
            return None;
        }
        given
            .into_iter()
            .zip(&self.parameters)
            .map(|(argument, parameter)| {
                argument.or_else(|| parameter.default.clone().map(Argument::Anywhere))
            })
            .collect()
    }

    fn argument(&self, source: &str, expr: &Expr, bound: &BTreeSet<String>) -> Option<Argument> {
        if is_fixed_literal(expr) {
            return Some(Argument::Anywhere(literal_text(source, expr)?));
        }
        if !self.runs {
            return None;
        }
        let (start, end) = span(expr);
        let text = on_one_line(source.get(start..end)?).map(Cow::into_owned)?;
        if matches!(expr, Expr::Name(_)) || self.is_fixed_attribute(expr, bound) {
            return Some(Argument::Anywhere(text));
        }
        let mut runs = false;
        let unread = any_expr(expr, |inner| {
            runs |= matches!(inner, Expr::Call(call) if !self.builds_a_value(call, bound))
                || (matches!(inner, Expr::Attribute(_)) && !self.is_fixed_attribute(inner, bound));
            !matches!(
                inner,
                Expr::Name(_)
                    | Expr::Constant(_)
                    | Expr::Attribute(_)
                    | Expr::Call(_)
                    | Expr::List(_)
                    | Expr::Tuple(_)
                    | Expr::Dict(_)
                    | Expr::Set(_)
                    | Expr::UnaryOp(_)
            )
        });
        // `-size` needs parentheses that a name did not.
        if unread || matches!(expr, Expr::UnaryOp(_)) {
            return None;
        }
        Some(if runs {
            Argument::First(text)
        } else {
            Argument::Once(text)
        })
    }

    /// `Token("NAME", 1)`: a call of a class, by its capitalized name, that the
    /// module imports or defines. It is taken to build the same value before
    /// and after what the helper runs.
    fn builds_a_value(&self, call: &ast::ExprCall, bound: &BTreeSet<String>) -> bool {
        let name = match &*call.func {
            Expr::Name(name) => {
                let known = self.fixed_roots.contains(name.id.as_str())
                    && !bound.contains(name.id.as_str());
                if !known {
                    return false;
                }
                name.id.as_str()
            }
            Expr::Attribute(class) if self.is_fixed_attribute(&call.func, bound) => {
                class.attr.as_str()
            }
            _ => return false,
        };
        name.starts_with(char::is_uppercase)
    }

    /// `Color.RED`: an attribute of a name that the module imports or defines
    /// as a class, and the test does not bind.
    fn is_fixed_attribute(&self, expr: &Expr, bound: &BTreeSet<String>) -> bool {
        let Expr::Attribute(attribute) = expr else {
            return false;
        };
        match &*attribute.value {
            Expr::Name(root) => {
                self.fixed_roots.contains(root.id.as_str()) && !bound.contains(root.id.as_str())
            }
            inner => self.is_fixed_attribute(inner, bound),
        }
    }
}

/// A literal that means the same wherever and however often it is written.
fn is_fixed_literal(expr: &Expr) -> bool {
    match expr {
        Expr::Constant(_) => true,
        Expr::UnaryOp(unary) => {
            matches!(unary.op, ast::UnaryOp::USub | ast::UnaryOp::UAdd)
                && matches!(&*unary.operand, Expr::Constant(constant)
                    if matches!(constant.value, ast::Constant::Int(_) | ast::Constant::Float(_)))
        }
        Expr::Tuple(tuple) => tuple.elts.iter().all(is_fixed_literal),
        _ => false,
    }
}

fn literal_text(source: &str, expr: &Expr) -> Option<String> {
    let (start, end) = span(expr);
    let text = on_one_line(source.get(start..end)?)?;
    Some(if matches!(expr, Expr::UnaryOp(_)) {
        format!("({text})")
    } else {
        text.into_owned()
    })
}
