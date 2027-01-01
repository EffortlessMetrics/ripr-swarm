//! Guards on a keyword that `**kwargs` would hold, for the guarded-arm reader
//! (RIPR-SPEC-0260, "Understood guard forms").
//!
//! ```python
//! def parse_cookie(header, **kwargs):
//!     if "cls" in kwargs:
//!         warnings.warn("The 'cls' parameter is deprecated")   # changed
//!     return parse(header)
//!
//! assert parse_cookie("a=1") == {"a": "1"}
//! ```
//!
//! `callers.rs` finds the keywords that no code of the workspace passes. Such a
//! keyword answers the guard for every call:
//!
//! - `"k" in kwargs` and `"k" not in kwargs`;
//! - `kwargs.get("k")` and `kwargs.get("k", default)`, which give the default;
//! - a local that one statement of the body's top level binds to such a `get`
//!   or `pop`.
//!
//! The last two are read in `X is None`, `X is SENTINEL` for the default's own
//! name, `X == literal` and as a truth value. The owner may only read `kwargs`
//! or store other literal keys in it. Any other use (`fill(kwargs)`,
//! `kwargs.update(more)`, `kwargs = ..`) leaves every guard unread.

mod callers;

use super::PythonOwner;
use super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::module_parse::parse_module_shared;
use super::oracles::plain_dotted_name;
pub(super) use callers::mark_unpassed_keywords;
use rustpython_parser::ast::{self, Constant, Expr, ExprContext, Mod, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Whether `condition` of `owner` holds by the keywords that no code passes
/// alone. `None` when they do not settle it.
pub(super) fn holds(owner: &PythonOwner, condition: &str, owner_source: &str) -> Option<bool> {
    let unpassed = owner.term_facts.unpassed_keywords();
    // Most owners take no `**kwargs`; do not parse for them.
    if unpassed.is_empty() || super::raising_calls::is_wrapped(owner) {
        return None;
    }
    let module = parse_module_shared(&owner.file, owner_source).ok()?;
    let Mod::Module(module) = module.as_ref() else {
        return None;
    };
    let (arguments, body) = function_at(&module.body, owner, owner_source)?;
    let name = arguments.kwarg.as_ref()?.arg.as_str();
    let keywords = Keywords::read(name, arguments, body, unpassed)?;
    // The brackets let a condition that spans lines parse.
    let parsed = parse_module_shared(
        Path::new("<python-guard>"),
        &format!("({})", condition.trim()),
    )
    .ok()?;
    let Mod::Module(parsed) = parsed.as_ref() else {
        return None;
    };
    match parsed.body.as_slice() {
        [Stmt::Expr(only)] => keywords.truth(&only.value),
        _ => None,
    }
}

/// The parameters and body of the innermost function of the owner's name that
/// spans the owner's first line.
fn function_at<'a>(
    statements: &'a [Stmt],
    owner: &PythonOwner,
    source: &str,
) -> Option<(&'a ast::Arguments, &'a [Stmt])> {
    let line_of = |offset: usize| {
        source
            .get(..offset)
            .map_or(0, |before| before.matches('\n').count() + 1)
    };
    statements.iter().find_map(|statement| {
        let range = statement.range();
        if owner.start_line < line_of(range.start().into())
            || owner.start_line > line_of(range.end().into())
        {
            return None;
        }
        let (own, body) = match statement {
            Stmt::FunctionDef(function) => (
                (function.name.as_str() == owner.name).then_some(function.args.as_ref()),
                &function.body,
            ),
            Stmt::AsyncFunctionDef(function) => (
                (function.name.as_str() == owner.name).then_some(function.args.as_ref()),
                &function.body,
            ),
            Stmt::ClassDef(class) => (None, &class.body),
            _ => return None,
        };
        function_at(body, owner, source).or_else(|| Some((own?, body.as_slice())))
    })
}

/// What an expression gives when the keyword it asks for was left out.
enum Value<'a> {
    Literal(&'a Constant),
    /// The default is this name (`_SENTINEL`), whatever it holds.
    Named(String),
}

struct Keywords<'a> {
    /// The parameter itself: `kwargs`.
    name: &'a str,
    /// The keywords of it that no code passes.
    unpassed: &'a [String],
    /// Keys the owner stores in it.
    stored: BTreeSet<String>,
    /// Every name the owner binds, with how often.
    bound: BTreeMap<String, usize>,
    /// Locals one top-level statement binds, to its value.
    locals: BTreeMap<String, &'a Expr>,
}

impl<'a> Keywords<'a> {
    /// `None` when some use of `kwargs` may give it a key unseen.
    fn read(
        name: &'a str,
        arguments: &'a ast::Arguments,
        body: &'a [Stmt],
        unpassed: &'a [String],
    ) -> Option<Self> {
        let mut keywords = Self {
            name,
            unpassed,
            stored: BTreeSet::new(),
            bound: BTreeMap::new(),
            locals: BTreeMap::new(),
        };
        for parameter in super::sink_alignment::argument_names(arguments) {
            keywords.binds(&parameter);
        }
        visit_statements(body, &mut |statement| keywords.bind_statement(statement));
        let (mut mentioned, mut understood) = (0_usize, 0_usize);
        visit_exprs_in_statements(body, &mut |expr| {
            if let Expr::Name(found) = expr {
                mentioned += usize::from(found.id.as_str() == name);
                if !matches!(found.ctx, ExprContext::Load) {
                    keywords.binds(found.id.as_str());
                }
            }
            understood += keywords.uses(expr);
        });
        visit_statements(body, &mut |statement| {
            let read = match statement {
                Stmt::If(found) => &found.test,
                Stmt::While(found) => &found.test,
                Stmt::For(found) => &found.iter,
                _ => return,
            };
            understood += usize::from(keywords.is_it(read));
        });
        if mentioned != understood || keywords.bound.get(name) != Some(&1) {
            return None;
        }
        for statement in body {
            if let Stmt::Assign(assign) = statement
                && let [Expr::Name(target)] = assign.targets.as_slice()
                && keywords.bound.get(target.id.as_str()) == Some(&1)
            {
                keywords
                    .locals
                    .insert(target.id.to_string(), assign.value.as_ref());
            }
        }
        Some(keywords)
    }

    fn binds(&mut self, name: &str) {
        *self.bound.entry(name.to_string()).or_default() += 1;
    }

    /// Names a statement binds without a `Store` expression.
    fn bind_statement(&mut self, statement: &Stmt) {
        match statement {
            Stmt::FunctionDef(found) => self.binds(found.name.as_str()),
            Stmt::AsyncFunctionDef(found) => self.binds(found.name.as_str()),
            Stmt::ClassDef(found) => self.binds(found.name.as_str()),
            Stmt::Import(found) => self.bind_imports(&found.names),
            Stmt::ImportFrom(found) => self.bind_imports(&found.names),
            Stmt::Global(found) => found.names.iter().for_each(|name| self.binds(name)),
            Stmt::Nonlocal(found) => found.names.iter().for_each(|name| self.binds(name)),
            Stmt::Try(found) => self.bind_handlers(&found.handlers),
            Stmt::TryStar(found) => self.bind_handlers(&found.handlers),
            // A capture pattern binds names this reader does not list.
            Stmt::Match(_) => self.binds(self.name),
            _ => {}
        }
    }

    fn bind_imports(&mut self, names: &[ast::Alias]) {
        for alias in names {
            let bound = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
            self.binds(bound.split('.').next().unwrap_or(bound));
        }
    }

    fn bind_handlers(&mut self, handlers: &[ast::ExceptHandler]) {
        for ast::ExceptHandler::ExceptHandler(handler) in handlers {
            if let Some(name) = &handler.name {
                self.binds(name.as_str());
            }
        }
    }

    fn is_it(&self, expr: &Expr) -> bool {
        matches!(expr, Expr::Name(found) if found.id.as_str() == self.name)
    }

    /// How many uses of `kwargs` directly under `expr` add no unseen key.
    fn uses(&mut self, expr: &Expr) -> usize {
        match expr {
            Expr::Call(call) => {
                let copies = call
                    .keywords
                    .iter()
                    .filter(|keyword| keyword.arg.is_none() && self.is_it(&keyword.value))
                    .count();
                copies + usize::from(self.method_adds_nothing_unseen(call))
            }
            Expr::Subscript(subscript) if self.is_it(&subscript.value) => {
                match (&subscript.ctx, text(&subscript.slice)) {
                    (ExprContext::Load | ExprContext::Del, _) => 1,
                    (ExprContext::Store, Some(key)) => {
                        self.stored.insert(key.to_string());
                        1
                    }
                    (ExprContext::Store, None) => 0,
                }
            }
            Expr::Compare(compare) => compare
                .ops
                .iter()
                .zip(&compare.comparators)
                .filter(|(op, right)| {
                    matches!(op, ast::CmpOp::In | ast::CmpOp::NotIn) && self.is_it(right)
                })
                .count(),
            // `{**kwargs}` copies it.
            Expr::Dict(dict) => dict
                .keys
                .iter()
                .zip(&dict.values)
                .filter(|(key, value)| key.is_none() && self.is_it(value))
                .count(),
            Expr::UnaryOp(operation) if matches!(operation.op, ast::UnaryOp::Not) => {
                usize::from(self.is_it(&operation.operand))
            }
            _ => 0,
        }
    }

    /// `kwargs.get(..)` and the like.
    fn method_adds_nothing_unseen(&mut self, call: &ast::ExprCall) -> bool {
        let Expr::Attribute(method) = call.func.as_ref() else {
            return false;
        };
        if !self.is_it(&method.value) {
            return false;
        }
        match method.attr.as_str() {
            "get" | "keys" | "values" | "items" | "copy" | "pop" | "popitem" | "clear" => true,
            "setdefault" => match call.args.first().and_then(text) {
                Some(key) => {
                    self.stored.insert(key.to_string());
                    true
                }
                None => false,
            },
            _ => false,
        }
    }

    /// Whether every call leaves the keyword out and the owner never stores it.
    fn left_out(&self, key: &str) -> bool {
        self.unpassed.iter().any(|unpassed| unpassed == key) && !self.stored.contains(key)
    }

    /// What `expr` gives because its keyword was left out.
    fn value<'e>(&'e self, expr: &'e Expr) -> Option<Value<'e>> {
        let call = match expr {
            Expr::Name(name) => match self.locals.get(name.id.as_str())? {
                Expr::Call(call) => call,
                _ => return None,
            },
            Expr::Call(call) => call,
            _ => return None,
        };
        let Expr::Attribute(method) = call.func.as_ref() else {
            return None;
        };
        if !self.is_it(&method.value) || !call.keywords.is_empty() {
            return None;
        }
        let (key, default) = match (method.attr.as_str(), call.args.as_slice()) {
            ("get", [key]) => (key, None),
            ("get" | "pop", [key, default]) => (key, Some(default)),
            _ => return None,
        };
        if !self.left_out(text(key)?) {
            return None;
        }
        match default {
            None => Some(Value::Literal(&Constant::None)),
            Some(Expr::Constant(constant)) => Some(Value::Literal(&constant.value)),
            Some(other) => self.unbound_name(other).map(Value::Named),
        }
    }

    /// A name the owner does not bind, such as a sentinel of the module.
    fn unbound_name(&self, expr: &Expr) -> Option<String> {
        let name = plain_dotted_name(expr)?;
        let root = name.split('.').next()?;
        (!self.bound.contains_key(root)).then_some(name)
    }

    /// The truth of a condition, read operand by operand as Python does. An
    /// unread operand of `and` does not stop a later false one from keeping
    /// the arm closed.
    fn truth(&self, expr: &Expr) -> Option<bool> {
        match expr {
            Expr::BoolOp(operation) if matches!(operation.op, ast::BoolOp::And) => {
                let operands: Vec<Option<bool>> = operation
                    .values
                    .iter()
                    .map(|value| self.truth(value))
                    .collect();
                if operands.contains(&Some(false)) {
                    return Some(false);
                }
                operands
                    .iter()
                    .all(|value| *value == Some(true))
                    .then_some(true)
            }
            Expr::BoolOp(operation) => {
                for value in &operation.values {
                    if self.truth(value)? {
                        return Some(true);
                    }
                }
                Some(false)
            }
            Expr::UnaryOp(operation) if matches!(operation.op, ast::UnaryOp::Not) => {
                self.truth(&operation.operand).map(|value| !value)
            }
            Expr::Compare(compare) => {
                let ([op], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice())
                else {
                    return None;
                };
                self.compare(&compare.left, op, right)
            }
            _ => match self.value(expr)? {
                Value::Literal(constant) => constant_truth(constant),
                Value::Named(_) => None,
            },
        }
    }

    fn compare(&self, left: &Expr, op: &ast::CmpOp, right: &Expr) -> Option<bool> {
        let negated = matches!(
            op,
            ast::CmpOp::NotIn | ast::CmpOp::IsNot | ast::CmpOp::NotEq
        );
        let answer = match op {
            ast::CmpOp::In | ast::CmpOp::NotIn => {
                if !self.is_it(right) || !self.left_out(text(left)?) {
                    return None;
                }
                false
            }
            ast::CmpOp::Is | ast::CmpOp::IsNot => match (self.value(left)?, right) {
                (Value::Literal(left), Expr::Constant(right))
                    if right.value.is_none() || right.value.is_bool() =>
                {
                    *left == right.value
                }
                (Value::Named(left), right) if self.unbound_name(right)? == left => true,
                _ => return None,
            },
            ast::CmpOp::Eq | ast::CmpOp::NotEq => match (self.value(left)?, right) {
                (Value::Literal(left), Expr::Constant(right)) => {
                    constants_equal(left, &right.value)?
                }
                _ => return None,
            },
            _ => return None,
        };
        Some(answer != negated)
    }
}

/// The text of a string literal.
fn text(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Constant(ast::ExprConstant {
            value: Constant::Str(text),
            ..
        }) => Some(text),
        _ => None,
    }
}

fn constant_truth(constant: &Constant) -> Option<bool> {
    match constant {
        Constant::None => Some(false),
        Constant::Bool(value) => Some(*value),
        Constant::Str(text) => Some(!text.is_empty()),
        Constant::Bytes(bytes) => Some(!bytes.is_empty()),
        Constant::Int(number) => Some(number.to_string() != "0"),
        _ => None,
    }
}

/// `==` of two literals of one kind, or of `None` and any other.
fn constants_equal(left: &Constant, right: &Constant) -> Option<bool> {
    match (left, right) {
        (Constant::None, _) | (_, Constant::None) => Some(left == right),
        (Constant::Str(left), Constant::Str(right)) => Some(left == right),
        (Constant::Bool(left), Constant::Bool(right)) => Some(left == right),
        (Constant::Int(left), Constant::Int(right)) => Some(left == right),
        _ => None,
    }
}
