//! Which same-file helpers a call can be replaced by, and how (#21506).
//!
//! A helper qualifies when it is a plain `def` of the module, or a plain
//! method of the test's class called on `self`, with that name defined once in
//! the file, and its body only
//!
//! binds a name once (`out = total(size)`), asserts, or calls something as a
//! statement.
//!
//! A name bound to one call, which the next assert takes as it is, is folded
//! into it, so it reads `assert total(0) == False`; a name read more than once is kept as its
//! own statement, when the test does not spell it.
//!
//! An argument takes the place of its parameter only when that runs the same
//! code. A literal can stand anywhere. Anything else can raise, so its
//! parameter must be read: a plain name any number of times, a list, tuple,
//! dict, set or new object of a capitalized class once, and any other call or
//! attribute once and before anything the helper runs.
//!
//! A helper that runs no code of its own, such as
//! `assert obj.writes == want`, only looks at what the test built. It takes
//! literals alone here: `helper_assertions` reads its other calls, and also
//! asks whether the object it looks at still holds what the test ran.

use super::{any_expr, is_string, on_one_line, span, word_char};
use crate::analysis::language::python::module_constants::{
    collect_global_declarations, visit_statements, walk_expr,
};
use rustpython_parser::ast::{self, Expr, Stmt};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

/// The class a helper belongs to (`None` for a function) and its name.
type HelperScope = (Option<String>, String);

/// The helpers of one file.
pub(super) struct Helpers {
    by_scope: BTreeMap<HelperScope, Helper>,
    /// The helpers the file calls. A framework may run one it does not.
    pub(super) called: BTreeSet<String>,
    /// Names the module imports or defines as a class.
    fixed_roots: BTreeSet<String>,
    /// Names some function declares `global` or `nonlocal`: a call may bind
    /// them again.
    global: BTreeSet<String>,
    /// Names bound in the module's own scope.
    assigned: BTreeSet<String>,
    /// Names the module imports and then binds again, such as `fee = Mock()`.
    replaced: BTreeSet<String>,
}

pub(super) struct Helper {
    parameters: Vec<Parameter>,
    statements: Vec<Vec<Piece>>,
    /// Names the helper reads from its module.
    reads: BTreeSet<String>,
    /// Names the helper's kept bindings write into the test.
    pub(super) introduces: BTreeSet<String>,
    /// Whether the helper calls anything but builtins and assertions.
    runs: bool,
    /// Whether it calls something named like a helper of the file.
    pub(super) calls_helpers: bool,
    /// Whether only its simplest call is read: it reads a name of
    /// [`Helpers::replaced`], or some call of it stays in the file.
    simple_only: bool,
}

/// Where in a test a helper call stands.
pub(super) struct Place<'a> {
    pub(super) source: &'a str,
    /// Names the test binds.
    pub(super) bound: &'a BTreeSet<String>,
    /// Those it may bind only after the call.
    pub(super) late: &'a BTreeSet<String>,
    /// Whether a `with`, `try` or decorator around the call may handle what it
    /// raises.
    pub(super) guarded: bool,
    /// Whether the call is a line of a function of the module that takes and
    /// binds nothing.
    pub(super) simple: bool,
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
    /// `message` when only a failed assert reads it, and `direct` when an
    /// assert or an assertion call takes it as it is.
    Parameter {
        index: usize,
        first: bool,
        message: bool,
        direct: bool,
    },
    Local(String),
}

/// The helpers of a file; those of `partial` have a call that stays.
pub(super) fn collect_helpers(source: &str, body: &[Stmt], partial: &BTreeSet<String>) -> Helpers {
    let mut fixed_roots = BTreeSet::new();
    let mut candidates: Vec<(HelperScope, &ast::StmtFunctionDef)> = Vec::new();
    let mut classes: BTreeMap<&str, usize> = BTreeMap::new();
    // Classes that decide how their attributes are found, and the names each
    // class is built on.
    let mut finders: BTreeSet<String> = BTreeSet::new();
    let mut bases: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut unread = false;
    for stmt in body {
        if let Stmt::ClassDef(class) = stmt {
            *classes.entry(class.name.as_str()).or_default() += 1;
            let (start, end) = span(class);
            let text = source.get(start..end).unwrap_or_default();
            let named = bases.entry(class.name.as_str()).or_default();
            for base in &class.bases {
                any_expr(base, |part| {
                    if let Expr::Name(name) = part {
                        named.push(name.id.to_string());
                    }
                    false
                });
            }
            // A keyword such as `metaclass=` may build another class.
            if !class.keywords.is_empty() {
                finders.insert(class.name.to_string());
            }
            if ["__dict__", "__getattribute__", "vars("]
                .iter()
                .any(|finder| text.contains(finder))
            {
                finders.insert(class.name.to_string());
            }
        } else if let Stmt::FunctionDef(function) = stmt {
            // `class TestTotal(pick()):`
            finders.insert(function.name.to_string());
        } else if !matches!(stmt, Stmt::Import(_) | Stmt::ImportFrom(_)) {
            // A name the module computes (`Base = Fake`) may be any class.
            match super::names_bound_by(std::slice::from_ref(stmt)) {
                Some(names) => finders.extend(names),
                None => unread = true,
            }
        }
    }
    let mut declared = Vec::new();
    collect_global_declarations(body, &mut declared);
    finders.extend(declared);
    if unread {
        finders.extend(bases.values().flatten().cloned());
    }
    let mut imported = Vec::new();
    for stmt in body {
        match stmt {
            Stmt::Import(ast::StmtImport { names, .. })
            | Stmt::ImportFrom(ast::StmtImportFrom { names, .. }) => {
                imported.extend(names.iter().map(super::bound_by_import));
            }
            Stmt::FunctionDef(function) => {
                candidates.push(((None, function.name.to_string()), function));
            }
            Stmt::ClassDef(class) => {
                fixed_roots.insert(class.name.to_string());
                // Such a class, here or as a base, may give `self` another
                // method.
                if reaches(class.name.as_str(), &bases, &finders)
                    || !class.decorator_list.iter().all(is_pytest_mark)
                {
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
    fixed_roots.extend(imported.iter().cloned());
    // What such a name reaches is read where it is written (#21626).
    let rebound = |name: &String| finders.contains(name) || classes.contains_key(name.as_str());
    let replaced: BTreeSet<String> = imported.into_iter().filter(rebound).collect();
    let mut known = fixed_roots.clone();
    known.extend(defined.iter().map(ToString::to_string));
    let mut by_scope = BTreeMap::new();
    for (scope, function) in &candidates {
        // Two classes of one name are two objects a `self` may be.
        let twice = scope
            .0
            .as_deref()
            .is_some_and(|class| classes.get(class) != Some(&1));
        if twice || scope.1.starts_with("test") || !function.decorator_list.is_empty() {
            continue;
        }
        let method = scope.0.is_some();
        if let Some(mut helper) = read_helper(source, function, method, &defined, &known)
            && !replaced.contains(&scope.1)
        {
            helper.simple_only = partial.contains(&scope.1) || !helper.reads.is_disjoint(&replaced);
            let asserts = |stmt: &Stmt| {
                let (start, end) = span(stmt);
                is_docstring(stmt)
                    || matches!(stmt, Stmt::Assert(_)) && !source[start..end].contains(['{', '['])
            };
            if helper.simple_only && (method || !function.body.iter().all(asserts)) {
                continue;
            }
            by_scope.insert(scope.clone(), helper);
        }
    }
    // Nor is a call that another helper makes a line of the test.
    let simple: BTreeSet<String> = by_scope
        .iter()
        .filter(|(_, helper)| helper.simple_only)
        .map(|((_, name), _)| name.clone())
        .collect();
    by_scope.retain(|_, helper| helper.reads.is_disjoint(&simple));
    let mut called = BTreeSet::new();
    if !by_scope.is_empty() {
        let mentions = Mentions::read(source, body, &by_scope);
        by_scope.retain(|scope, _| mentions.defined_once_and_only_called(source, scope));
        called.extend(
            by_scope
                .keys()
                .map(|(_, name)| name)
                .filter(|name| mentions.0.get(*name).is_some_and(|places| places.len() > 1))
                .cloned(),
        );
    }
    // A binding that a helper writes into a test must not be a name that
    // another helper's code reads from the module there.
    let read: BTreeSet<String> = by_scope
        .values()
        .flat_map(|helper| helper.reads.iter().cloned())
        .collect();
    by_scope.retain(|_, helper| helper.introduces.is_disjoint(&read));
    let mut global = Vec::new();
    let mut assigned = BTreeSet::new();
    if !by_scope.is_empty() {
        collect_global_declarations(body, &mut global);
        visit_statements(body, &mut |stmt| {
            if let Stmt::Nonlocal(outer) = stmt {
                global.extend(outer.names.iter().map(ToString::to_string));
            }
        });
        assigned.extend(known);
        for stmt in body {
            if !matches!(
                stmt,
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
            ) {
                let names = super::names_bound_by(std::slice::from_ref(stmt));
                assigned.extend(names.unwrap_or_default());
            }
        }
    }
    Helpers {
        by_scope,
        called,
        fixed_roots,
        global: global.into_iter().collect(),
        assigned,
        replaced,
    }
}

/// Which of `helpers`, the called helpers of the file as written, the file with
/// its calls replaced spells in the `def` alone. A call in the body of such a
/// helper does not count: nothing in the file runs it.
pub(super) fn no_longer_called(
    helpers: &Helpers,
    inlined: &str,
    body: &[Stmt],
) -> BTreeSet<String> {
    // Every function of the file or of a class of it, in source order.
    let mut bodies: Vec<((usize, usize), &str)> = Vec::new();
    for stmt in body {
        let functions = match stmt {
            Stmt::ClassDef(class) => class.body.as_slice(),
            _ => std::slice::from_ref(stmt),
        };
        for function in functions {
            if let Stmt::FunctionDef(function) = function
                && let Some(first) = function.body.first()
            {
                bodies.push(((span(first).0, span(function).1), function.name.as_str()));
            }
        }
    }
    let within = |at: usize| {
        let after = bodies.partition_point(|((start, _), _)| *start <= at);
        let ((_, end), name) = bodies.get(after.checked_sub(1)?)?;
        (at < *end).then_some(*name)
    };
    // The functions that spell each helper, once per mention; `None` is code
    // outside them, which the helper's own `def` line is.
    let mentions = Mentions::read(inlined, body, &helpers.by_scope);
    let mut callers: BTreeMap<&str, Vec<Option<&str>>> = mentions
        .0
        .iter()
        .filter(|(name, _)| helpers.called.contains(*name))
        .map(|(name, places)| {
            let callers = places.iter().map(|at| within(*at)).collect();
            (name.as_str(), callers)
        })
        .collect();
    let mut unused: BTreeSet<String> = BTreeSet::new();
    // A helper called by a helper is unused once its caller is.
    loop {
        let before = unused.len();
        callers.retain(|name, callers| {
            callers.retain(|caller| caller.is_none_or(|caller| !unused.contains(caller)));
            let called = callers.len() > 1;
            if !called {
                unused.insert((*name).to_string());
            }
            called
        });
        if unused.len() == before {
            return unused;
        }
    }
}

/// Whether `class` or a class of the file it is built on is among `wanted`.
fn reaches(class: &str, bases: &BTreeMap<&str, Vec<String>>, wanted: &BTreeSet<String>) -> bool {
    let mut pending = vec![class];
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    while let Some(class) = pending.pop() {
        if wanted.contains(class) {
            return true;
        }
        if seen.insert(class) {
            pending.extend(bases.get(class).into_iter().flatten().map(String::as_str));
        }
    }
    false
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

/// A `pytest.mark` that does not expect the test to fail.
pub(super) fn is_plain_mark(decorator: &Expr) -> bool {
    is_pytest_mark(decorator)
        && !any_expr(
            decorator,
            |inner| matches!(inner, Expr::Attribute(mark) if mark.attr.as_str() == "xfail"),
        )
}

fn is_docstring(stmt: &Stmt) -> bool {
    matches!(stmt, Stmt::Expr(expr) if is_string(&expr.value))
}

/// Where the file spells each helper's name outside comments and docstrings.
struct Mentions(BTreeMap<String, Vec<usize>>);

impl Mentions {
    fn read(source: &str, body: &[Stmt], helpers: &BTreeMap<HelperScope, Helper>) -> Self {
        let mut found: BTreeMap<String, Vec<usize>> = helpers
            .keys()
            .map(|(_, name)| (name.clone(), Vec::new()))
            .collect();
        let mut docstrings = Vec::new();
        visit_statements(body, &mut |stmt| {
            if is_docstring(stmt) {
                docstrings.push(span(stmt));
            }
        });
        docstrings.sort_unstable();
        let mut at = 0;
        for word in source.split(|ch: char| !word_char(ch)) {
            if let Some(places) = found.get_mut(word) {
                let before = docstrings.partition_point(|(start, _)| *start <= at);
                let prose = before
                    .checked_sub(1)
                    .and_then(|index| docstrings.get(index))
                    .is_some_and(|(_, end)| at < *end);
                if !prose && !in_comment(source, at) {
                    places.push(at);
                }
            }
            at += word.len();
            at += source
                .get(at..)
                .and_then(|rest| rest.chars().next())
                .map_or(0, char::len_utf8);
        }
        Self(found)
    }

    /// Whether the file spells the helper's name only in its one `def` and in
    /// direct calls. Any other mention may bind it again.
    fn defined_once_and_only_called(&self, source: &str, (class, name): &HelperScope) -> bool {
        let mut definitions = 0;
        for &at in self.0.get(name).into_iter().flatten() {
            let head = source[..at].trim_end();
            let follows = |keyword: &str| {
                head.strip_suffix(keyword)
                    .is_some_and(|rest| !rest.ends_with(word_char))
            };
            if follows("def") {
                definitions += 1;
                continue;
            }
            let called = source[at + name.len()..]
                .trim_start_matches([' ', '\t'])
                .starts_with('(');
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
        method,
        defined,
        known,
    };
    let body = reader.body(body)?;
    Some(Helper {
        statements: body.statements,
        reads: body.reads,
        runs: body.runs,
        introduces: body.introduces,
        calls_helpers: body.calls_helpers,
        simple_only: false,
        parameters,
    })
}

fn unsupported_in_helper(expr: &Expr) -> bool {
    matches!(
        expr,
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
}

/// `name = value`, with or without an annotation.
fn binding(stmt: &Stmt) -> Option<(&str, &Expr)> {
    let (target, value) = match stmt {
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [target] => (target, &*assign.value),
            _ => return None,
        },
        // Even an unevaluated annotation can affect the enclosing function.
        // For example, `result: (yield n) = f(n)` makes it a generator.
        Stmt::AnnAssign(assign) if !any_expr(&assign.annotation, unsupported_in_helper) => {
            (&*assign.target, assign.value.as_deref()?)
        }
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
    /// Whether `self` is the helper's own object rather than a module name.
    method: bool,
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
    /// Whether it asserts, or calls what may.
    asserts: bool,
    calls_helper: bool,
}

struct Body {
    statements: Vec<Vec<Piece>>,
    reads: BTreeSet<String>,
    introduces: BTreeSet<String>,
    runs: bool,
    calls_helpers: bool,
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
            if self.is_one_call(read.expr) && self.folds(name, &reads, index + 1) {
                waiting = Some((name, pieces));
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
            calls_helpers: reads.iter().any(|read| read.calls_helper),
            runs: reads.iter().any(|read| self.runs(read.expr)),
        })
    }

    /// Whether `expr` calls a function of the file, an import or a parameter, or
    /// a method.
    fn runs(&self, expr: &Expr) -> bool {
        any_expr(expr, |inner| {
            let Expr::Call(call) = inner else {
                return false;
            };
            match &*call.func {
                Expr::Name(name) => {
                    self.known.contains(name.id.as_str())
                        || self.parameter(name.id.as_str()).is_some()
                }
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
                && !(self.method && name.id.as_str() == "self")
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
                calls_helper: false,
            });
        }
        match stmt {
            Stmt::Assert(assertion) => {
                let mut pieces = vec![Piece::Text("assert ".to_string())];
                pieces.extend(self.pieces(&assertion.test)?);
                // Even a message built only on failure can make the helper a
                // generator (yield) or bind a local (:=). Never drop it.
                if let Some(message) = assertion.msg.as_deref() {
                    if !matches!(message, Expr::Name(_) | Expr::Constant(_)) {
                        return None;
                    }
                    let mut message = self.pieces(message)?;
                    for piece in &mut message {
                        if let Piece::Parameter { message, .. } = piece {
                            *message = true;
                        }
                    }
                    pieces.push(Piece::Text(", ".to_string()));
                    pieces.extend(message);
                }
                Some(Read {
                    pieces,
                    binds: None,
                    expr: &assertion.test,
                    asserts: true,
                    calls_helper: false,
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
                let calls_helper = self.defined.contains(callee);
                Some(Read {
                    pieces: self.pieces(&statement.value)?,
                    binds: None,
                    expr: &statement.value,
                    asserts: callee.starts_with("assert") || calls_helper,
                    calls_helper,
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
                    uses.push((
                        at,
                        Piece::Parameter {
                            index,
                            first,
                            message: false,
                            direct: takes_directly(expr, at),
                        },
                    ));
                } else if self.locals.contains(id) {
                    uses.push((at, Piece::Local(id.to_string())));
                }
            }
            unsupported_in_helper(inner)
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

    /// Whether `expr` is one call, of nothing computed before it. A value made
    /// from a result, such as `total(size) // 10`, may hide a change in it, and
    /// is read as such only in a binding of its own.
    fn is_one_call(&self, expr: &Expr) -> bool {
        matches!(expr, Expr::Call(_))
            && !any_expr(expr, |inner| match inner {
                Expr::Call(_) => span(inner) != span(expr),
                Expr::Name(name) => self.locals.contains(name.id.as_str()),
                _ => false,
            })
    }

    /// Whether `name` is read once in the helper, by the statement at `next`
    /// and before anything else that statement runs: then its value can stand
    /// in its place. The statement must assert on the value as it is:
    /// `assert str(out)[0] == want` can hide a change of `out`, and is read as
    /// such only with the binding kept.
    fn folds(&self, name: &str, reads: &[Read], next: usize) -> bool {
        let mentions = |read: &Read| {
            read.pieces
                .iter()
                .filter(|piece| matches!(piece, Piece::Local(local) if local == name))
                .count()
        };
        reads.iter().map(mentions).sum::<usize>() == 1
            && reads.get(next).is_some_and(|next| {
                next.asserts
                    && any_expr(next.expr, |inner| {
                        matches!(inner, Expr::Name(local) if local.id.as_str() == name)
                            && runs_first(next.expr, span(inner).0)
                            && takes_directly(next.expr, span(inner))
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
            Piece::Parameter {
                index,
                message,
                direct,
                ..
            } => placed.push(Piece::Parameter {
                index,
                first: false,
                message,
                direct,
            }),
            other => placed.push(other),
        }
    }
    placed
}

/// Whether an assert on `expr`, or `expr` as an assertion call, takes the name
/// at `at` as it is: whole, negated, compared once or as an argument.
fn takes_directly(expr: &Expr, at: (usize, usize)) -> bool {
    let is = |part: &Expr| matches!(part, Expr::Name(_)) && span(part) == at;
    match expr {
        Expr::UnaryOp(unary) => matches!(unary.op, ast::UnaryOp::Not) && is(&unary.operand),
        Expr::Compare(compare) => match compare.comparators.as_slice() {
            [other] => is(&compare.left) || is(other),
            _ => false,
        },
        Expr::Call(call) => {
            let callee = match &*call.func {
                Expr::Name(name) => name.id.as_str(),
                Expr::Attribute(attribute) => attribute.attr.as_str(),
                _ => return false,
            };
            callee.starts_with("assert") && call.args.iter().any(is)
        }
        _ => is(expr),
    }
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
                first &= !ended && !operation.values.iter().skip(1).any(holds);
            }
            Expr::IfExp(choice) => {
                first &= !ended && !holds(&choice.body) && !holds(&choice.orelse);
            }
            Expr::Compare(compare) => {
                first &= !ended && !compare.comparators.iter().skip(1).any(holds);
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

/// How an argument may be placed. One that is not a literal can raise, so its
/// parameter must be read.
enum Argument {
    /// Anywhere, any number of times, or left out.
    Literal(String),
    /// Anywhere, any number of times.
    Steady(String),
    /// Exactly once: each evaluation gives a new object.
    Once(String),
    /// Exactly once, before anything the helper runs.
    First(String),
    /// Like `First`, and only where an assert takes it as it is: what a call
    /// gives may be the changed value, and a helper that computes from it can
    /// hide the change.
    Result(String),
}

/// One read of a parameter, as `Piece::Parameter` tells it.
struct Use {
    first: bool,
    message: bool,
    direct: bool,
}

impl Argument {
    fn text(&self) -> &str {
        match self {
            Self::Literal(text)
            | Self::Steady(text)
            | Self::Once(text)
            | Self::First(text)
            | Self::Result(text) => text,
        }
    }

    /// Whether it can stand at `uses`, the reads of its parameter.
    fn fits(&self, uses: &[Use]) -> bool {
        match self {
            Self::Literal(_) => true,
            Self::Steady(_) => uses.iter().any(|read| !read.message),
            Self::Once(_) => matches!(uses, [read] if !read.message),
            Self::First(_) => matches!(uses, [read] if read.first && !read.message),
            Self::Result(_) => {
                matches!(uses, [read] if read.first && read.direct && !read.message)
            }
        }
    }
}

impl Helper {
    pub(super) fn writes_several(&self) -> bool {
        self.statements.len() > 1
    }
}

impl Helpers {
    pub(super) fn is_empty(&self) -> bool {
        self.by_scope.is_empty()
    }

    /// The helper a call names: a function, or a method of `class` on `self`.
    pub(super) fn named_by(&self, call: &ast::ExprCall, class: Option<&str>) -> Option<&Helper> {
        let scope = match &*call.func {
            Expr::Name(name) => (None, name.id.to_string()),
            Expr::Attribute(attribute) if matches!(&*attribute.value, Expr::Name(name) if name.id.as_str() == "self") => {
                (Some(class?.to_string()), attribute.attr.to_string())
            }
            _ => return None,
        };
        self.by_scope.get(&scope)
    }

    /// The helper's statements for this call, `;`-joined.
    pub(super) fn statements(
        &self,
        helper: &Helper,
        call: &ast::ExprCall,
        place: &Place,
    ) -> Option<String> {
        // A name the helper reads from the module must mean the same in the
        // test.
        if !helper.reads.is_disjoint(place.bound) {
            return None;
        }
        let simple = || {
            place.simple
                && call.args.len() == helper.parameters.len()
                && call.args.iter().all(is_fixed_literal)
        };
        if helper.simple_only && !simple() {
            return None;
        }
        let arguments = self.arguments(helper, call, place)?;
        let mut uses: Vec<Vec<Use>> = arguments.iter().map(|_| Vec::new()).collect();
        for piece in helper.statements.iter().flatten() {
            if let Piece::Parameter {
                index,
                first,
                message,
                direct,
            } = piece
            {
                uses.get_mut(*index)?.push(Use {
                    first: *first,
                    message: *message,
                    direct: *direct,
                });
            }
        }
        if !arguments
            .iter()
            .zip(&uses)
            .all(|(argument, uses)| argument.fits(uses))
        {
            return None;
        }
        let mut written = Vec::new();
        for pieces in &helper.statements {
            let mut text = String::new();
            // A number that awaits what follows it: `5.bit_length()` is not a
            // method call.
            let mut number: Option<&str> = None;
            for piece in pieces {
                let part = match piece {
                    Piece::Text(part) | Piece::Local(part) => part.as_str(),
                    Piece::Parameter { index, .. } => arguments.get(*index)?.text(),
                };
                if part.is_empty() {
                    continue;
                }
                if let Some(number) = number.take() {
                    if part.trim_start().starts_with('.') {
                        text.push_str(&format!("({number})"));
                    } else {
                        text.push_str(number);
                    }
                }
                if matches!(piece, Piece::Parameter { .. })
                    && part.starts_with(|ch: char| ch.is_ascii_digit() || ch == '.')
                {
                    number = Some(part);
                } else {
                    text.push_str(part);
                }
            }
            text.push_str(number.unwrap_or_default());
            written.push(text);
        }
        Some(written.join("; "))
    }

    /// One argument per parameter, in parameter order.
    fn arguments(
        &self,
        helper: &Helper,
        call: &ast::ExprCall,
        place: &Place,
    ) -> Option<Vec<Argument>> {
        let parameters = &helper.parameters;
        let mut given: Vec<Option<Argument>> = parameters.iter().map(|_| None).collect();
        let positional = parameters
            .iter()
            .filter(|parameter| !parameter.keyword_only)
            .count();
        if call.args.len() > positional {
            return None;
        }
        for (slot, value) in given.iter_mut().zip(&call.args) {
            *slot = Some(self.argument(helper, value, place)?);
        }
        for keyword in &call.keywords {
            let name = keyword.arg.as_ref()?;
            let index = parameters
                .iter()
                .position(|parameter| parameter.name == name.as_str())?;
            let slot = given.get_mut(index)?;
            if slot.is_some() {
                return None;
            }
            *slot = Some(self.argument(helper, &keyword.value, place)?);
        }
        // Two arguments that run something keep an order that the helper's
        // reads may not have.
        let running = given
            .iter()
            .filter(|argument| matches!(argument, Some(Argument::First(_) | Argument::Result(_))))
            .count();
        if running > 1 {
            return None;
        }
        given
            .into_iter()
            .zip(parameters)
            .map(|(argument, parameter)| {
                argument.or_else(|| parameter.default.clone().map(Argument::Literal))
            })
            .collect()
    }

    fn argument(&self, helper: &Helper, expr: &Expr, place: &Place) -> Option<Argument> {
        if is_fixed_literal(expr) {
            return Some(Argument::Literal(literal_text(place.source, expr)?));
        }
        if !helper.runs {
            return None;
        }
        let (start, end) = span(expr);
        let text = on_one_line(place.source.get(start..end)?).map(Cow::into_owned)?;
        // What may read otherwise once the helper has run: a name some call may
        // bind again, any call, an attribute, or the entries of another dict. A
        // capitalized attribute or class is taken to stay. Where an error is
        // handled, only a name that is bound somewhere is taken not to raise.
        let changes = |inner: &Expr| match inner {
            Expr::Name(name) => {
                let name = name.id.as_str();
                self.global.contains(name)
                    // A name the test binds later is unbound here, whatever
                    // the module calls by it.
                    || (place.guarded
                        && (place.late.contains(name)
                            || !(place.bound.contains(name)
                                || self.assigned.contains(name)
                                || self.fixed_roots.contains(name))))
            }
            Expr::Dict(dict) => {
                dict.keys.iter().any(Option::is_none)
                    || (place.guarded && !dict.keys.iter().flatten().all(is_fixed_literal))
            }
            Expr::Set(set) => place.guarded && !set.elts.iter().all(is_fixed_literal),
            Expr::Attribute(_) => place.guarded || !self.is_capitalized(inner, place),
            Expr::Call(call) => place.guarded || !self.is_capitalized(&call.func, place),
            _ => false,
        };
        let mut runs = false;
        let mut calls = false;
        let unread = any_expr(expr, |inner| {
            runs |= changes(inner);
            let replaced =
                matches!(inner, Expr::Name(name) if self.replaced.contains(name.id.as_str()));
            calls |= matches!(inner, Expr::Call(call) if !self.is_capitalized(&call.func, place));
            replaced
                || !matches!(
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
        Some(if calls {
            Argument::Result(text)
        } else if runs {
            Argument::First(text)
        } else if matches!(expr, Expr::Name(_) | Expr::Attribute(_)) {
            Argument::Steady(text)
        } else {
            Argument::Once(text)
        })
    }

    /// `Token`, `Color.RED` or `web.Request`: a name with a capital letter that
    /// the module imports or defines as a class, or that is reached from one,
    /// and that the test does not bind.
    fn is_capitalized(&self, expr: &Expr, place: &Place) -> bool {
        let name = match expr {
            Expr::Name(name) => name.id.as_str(),
            Expr::Attribute(attribute) => attribute.attr.as_str(),
            _ => return false,
        };
        let mut root = expr;
        while let Expr::Attribute(attribute) = root {
            root = &attribute.value;
        }
        name.starts_with(char::is_uppercase)
            && matches!(root, Expr::Name(root)
                if self.fixed_roots.contains(root.id.as_str())
                    && !place.bound.contains(root.id.as_str()))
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
