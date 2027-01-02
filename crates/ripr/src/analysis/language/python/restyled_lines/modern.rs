//! What `pyupgrade` and the `UP` rules of `ruff` write in a newer way and
//! nothing else (#23485): `"{}".format(a)` as `f"{a}"`, `super(C, self)` as
//! `super()`, `class C(object)` as `class C`, `IOError` as `OSError`.
//!
//! Each holds only while the names mean the builtins, so a module that binds
//! one of them, or imports `*`, keeps its spelling.

use super::{Bare, fold};
use rustpython_parser::ast::{self, Constant, ConversionFlag, Expr, ExprContext, Fold, Stmt};
use rustpython_parser::text_size::TextRange;
use std::collections::BTreeMap;
use std::convert::Infallible;

pub(super) fn modern(source: &str, statements: Vec<Stmt>) -> Vec<Stmt> {
    let names_a_builtin = ["super(", "object", "IOError", "EnvironmentError"]
        .iter()
        .any(|word| source.contains(word));
    let mut bound = Bound::default();
    let statements = if names_a_builtin {
        fold(&mut bound, statements)
    } else {
        statements
    };
    fold(&mut Modern(bound), statements)
}

macro_rules! same_positions {
    () => {
        type TargetU = TextRange;
        type Error = Infallible;
        type UserContext = ();

        fn will_map_user(&mut self, _user: &TextRange) {}

        fn map_user(&mut self, user: TextRange, (): ()) -> Result<TextRange, Infallible> {
            Ok(user)
        }
    };
}

/// How often a module binds each name, in any scope.
#[derive(Default)]
struct Bound(BTreeMap<String, usize>);

impl Bound {
    fn add(&mut self, name: &str) {
        *self.0.entry(name.to_string()).or_default() += 1;
    }

    fn times(&self, name: &str) -> usize {
        self.0.get(name).copied().unwrap_or(0)
    }

    fn builtin(&self, name: &str) -> bool {
        self.times("*") == 0 && self.times(name) == 0
    }
}

impl Fold<TextRange> for Bound {
    same_positions!();

    fn fold_expr_name(&mut self, name: ast::ExprName) -> Result<ast::ExprName, Infallible> {
        if name.ctx != ExprContext::Load {
            self.add(&name.id);
        }
        Ok(name)
    }

    fn fold_alias(&mut self, alias: ast::Alias) -> Result<ast::Alias, Infallible> {
        let name = alias.asname.as_ref().unwrap_or(&alias.name);
        self.add(name.split('.').next().unwrap_or(name));
        Ok(alias)
    }

    fn fold_arg(&mut self, arg: ast::Arg) -> Result<ast::Arg, Infallible> {
        self.add(&arg.arg);
        ast::fold::fold_arg(self, arg)
    }

    fn fold_stmt(&mut self, statement: Stmt) -> Result<Stmt, Infallible> {
        match &statement {
            Stmt::FunctionDef(definition) => self.add(&definition.name),
            Stmt::AsyncFunctionDef(definition) => self.add(&definition.name),
            Stmt::ClassDef(definition) => self.add(&definition.name),
            _ => {}
        }
        ast::fold::fold_stmt(self, statement)
    }

    fn fold_excepthandler_except_handler(
        &mut self,
        handler: ast::ExceptHandlerExceptHandler,
    ) -> Result<ast::ExceptHandlerExceptHandler, Infallible> {
        if let Some(name) = &handler.name {
            self.add(name);
        }
        ast::fold::fold_excepthandler_except_handler(self, handler)
    }

    fn fold_pattern(&mut self, pattern: ast::Pattern) -> Result<ast::Pattern, Infallible> {
        let name = match &pattern {
            ast::Pattern::MatchAs(captured) => captured.name.as_ref(),
            ast::Pattern::MatchStar(captured) => captured.name.as_ref(),
            ast::Pattern::MatchMapping(captured) => captured.rest.as_ref(),
            _ => None,
        };
        if let Some(name) = name {
            self.add(name);
        }
        ast::fold::fold_pattern(self, pattern)
    }
}

struct Modern(Bound);

impl Fold<TextRange> for Modern {
    same_positions!();

    fn fold_expr(&mut self, expr: Expr) -> Result<Expr, Infallible> {
        Ok(match ast::fold::fold_expr(self, expr)? {
            Expr::Call(call) => match formatted(&call) {
                Some(parts) => joined(call.range, parts),
                None => Expr::Call(call),
            },
            Expr::JoinedStr(text) => joined(text.range, text.values),
            Expr::Name(mut name)
                if matches!(name.id.as_str(), "IOError" | "EnvironmentError")
                    && self.0.builtin(&name.id)
                    && self.0.builtin("OSError") =>
            {
                name.id = "OSError".into();
                Expr::Name(name)
            }
            expr => expr,
        })
    }

    fn fold_stmt(&mut self, statement: Stmt) -> Result<Stmt, Infallible> {
        // Only a plain string is a docstring.
        if let Stmt::Expr(alone) = &statement
            && !alone.value.is_constant_expr()
            && fold(self, alone.value.as_ref().clone()).is_constant_expr()
        {
            return Ok(statement);
        }
        let mut statement = ast::fold::fold_stmt(self, statement)?;
        if let Stmt::ClassDef(class) = &mut statement {
            if let [Expr::Name(base)] = class.bases.as_slice()
                && base.id.as_str() == "object"
                && self.0.builtin("object")
            {
                class.bases.clear();
            }
            if class.decorator_list.is_empty()
                && self.0.builtin("super")
                && self.0.times(&class.name) == 1
            {
                for member in &mut class.body {
                    match member {
                        Stmt::FunctionDef(method) => {
                            plain_super(&class.name, &method.args, &mut method.body);
                        }
                        Stmt::AsyncFunctionDef(method) => {
                            plain_super(&class.name, &method.args, &mut method.body);
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(statement)
    }

    /// `except (OSError, IOError)` names one class twice.
    fn fold_excepthandler_except_handler(
        &mut self,
        handler: ast::ExceptHandlerExceptHandler,
    ) -> Result<ast::ExceptHandlerExceptHandler, Infallible> {
        let mut handler = ast::fold::fold_excepthandler_except_handler(self, handler)?;
        if let Some(Expr::Tuple(caught)) = handler.type_.as_deref_mut() {
            let mut seen: Vec<Expr<()>> = Vec::new();
            caught.elts.retain(|class| {
                let class = fold(&mut Bare, class.clone());
                let new = !class.is_name_expr() || !seen.contains(&class);
                seen.push(class);
                new
            });
            if let [only @ Expr::Name(name)] = caught.elts.as_slice()
                && name.id.as_str() == "OSError"
            {
                handler.type_ = Some(Box::new(only.clone()));
            }
        }
        Ok(handler)
    }
}

/// Writes `super(Class, first)` in a method of `Class` as `super()`.
fn plain_super(class: &str, args: &ast::Arguments, body: &mut Vec<Stmt>) {
    let Some(first) = args.posonlyargs.iter().chain(&args.args).next() else {
        return;
    };
    let first = first.def.arg.to_string();
    let mut bound = Bound::default();
    let statements = fold(&mut bound, std::mem::take(body));
    *body = if bound.times(&first) == 0 {
        fold(&mut Super { class, first }, statements)
    } else {
        statements
    };
}

struct Super<'a> {
    class: &'a str,
    first: String,
}

impl Fold<TextRange> for Super<'_> {
    same_positions!();

    /// `super()` reads the function it stands in, so a nested one is left.
    fn fold_stmt(&mut self, statement: Stmt) -> Result<Stmt, Infallible> {
        match statement {
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => Ok(statement),
            _ => ast::fold::fold_stmt(self, statement),
        }
    }

    fn fold_expr(&mut self, expr: Expr) -> Result<Expr, Infallible> {
        if matches!(
            expr,
            Expr::Lambda(_)
                | Expr::ListComp(_)
                | Expr::SetComp(_)
                | Expr::DictComp(_)
                | Expr::GeneratorExp(_)
        ) {
            return Ok(expr);
        }
        let mut expr = ast::fold::fold_expr(self, expr)?;
        if let Expr::Call(call) = &mut expr
            && is_name(&call.func, "super")
            && call.keywords.is_empty()
            && let [class, first] = call.args.as_slice()
            && is_name(class, self.class)
            && is_name(first, &self.first)
        {
            call.args.clear();
        }
        Ok(expr)
    }
}

fn is_name(expr: &Expr, name: &str) -> bool {
    matches!(expr, Expr::Name(found) if found.id.as_str() == name)
}

/// An f-string without empty text, neighbouring texts joined. One that is all
/// text is a plain string.
fn joined(range: TextRange, parts: Vec<Expr>) -> Expr {
    let mut values: Vec<Expr> = Vec::new();
    for part in parts {
        let Some(text) = text_of(&part) else {
            values.push(part);
            continue;
        };
        if text.is_empty() {
            continue;
        }
        match values.last().and_then(text_of) {
            Some(before) => {
                let whole = format!("{before}{text}");
                values.pop();
                values.push(plain(range, whole));
            }
            None => values.push(plain(range, text.to_string())),
        }
    }
    match values.as_slice() {
        [] => plain(range, String::new()),
        [only] if text_of(only).is_some() => only.clone(),
        _ => Expr::JoinedStr(ast::ExprJoinedStr { range, values }),
    }
}

fn plain(range: TextRange, text: String) -> Expr {
    Expr::Constant(ast::ExprConstant {
        range,
        value: Constant::Str(text),
        kind: None,
    })
}

fn text_of(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Constant(constant) => constant.value.as_str().map(String::as_str),
        _ => None,
    }
}

/// The parts of the f-string that says what `"..".format(..)` says.
///
/// `format` reads every argument and then formats them, an f-string does both
/// field by field. The two agree when only the first argument can run code of
/// its own, and it is the first field and used once.
fn formatted(call: &ast::ExprCall) -> Option<Vec<Expr>> {
    let Expr::Attribute(method) = call.func.as_ref() else {
        return None;
    };
    if method.attr.as_str() != "format" {
        return None;
    }
    let pieces = pieces(text_of(&method.value)?)?;
    let mut arguments: Vec<(String, &Expr)> = Vec::new();
    for (at, argument) in call.args.iter().enumerate() {
        arguments.push((at.to_string(), argument));
    }
    for keyword in &call.keywords {
        arguments.push((keyword.arg.as_ref()?.to_string(), &keyword.value));
    }
    let mut used: Vec<usize> = Vec::new();
    let mut parts = Vec::new();
    for piece in pieces {
        let (name, attributes, conversion, spec) = match piece {
            Piece::Text(text) => {
                parts.push(plain(call.range, text));
                continue;
            }
            Piece::Field {
                name,
                attributes,
                conversion,
                spec,
            } => (name, attributes, conversion, spec),
        };
        let at = arguments.iter().position(|(key, _)| *key == name)?;
        used.push(at);
        let mut value = arguments[at].1.clone();
        for attribute in attributes {
            value = Expr::Attribute(ast::ExprAttribute {
                range: call.range,
                value: Box::new(value),
                attr: ast::Identifier::new(attribute),
                ctx: ExprContext::Load,
            });
        }
        parts.push(Expr::FormattedValue(ast::ExprFormattedValue {
            range: call.range,
            value: Box::new(value),
            conversion,
            format_spec: spec.map(|spec| Box::new(plain(call.range, spec))),
        }));
    }
    let fits = arguments.iter().enumerate().all(|(at, (_, argument))| {
        let times = used.iter().filter(|found| **found == at).count();
        times > 0 && (only_reads(argument) || (at == 0 && times == 1 && used.first() == Some(&0)))
    });
    fits.then_some(parts)
}

/// Whether reading `expr` runs no code that could change another argument.
fn only_reads(expr: &Expr) -> bool {
    match expr {
        Expr::Name(_) | Expr::Constant(_) => true,
        Expr::Attribute(attribute) => only_reads(&attribute.value),
        Expr::BinOp(node) => only_reads(&node.left) && only_reads(&node.right),
        Expr::IfExp(node) => {
            only_reads(&node.test) && only_reads(&node.body) && only_reads(&node.orelse)
        }
        Expr::JoinedStr(text) => text.values.iter().all(only_reads),
        Expr::FormattedValue(field) => {
            only_reads(&field.value) && field.format_spec.as_deref().is_none_or(only_reads)
        }
        _ => false,
    }
}

enum Piece {
    Text(String),
    Field {
        name: String,
        attributes: Vec<String>,
        conversion: ConversionFlag,
        spec: Option<String>,
    },
}

/// The text and the fields of a format string, or None for one that `format`
/// refuses or that holds a field in a format or an index (`{:{w}}`, `{a[0]}`).
fn pieces(text: &str) -> Option<Vec<Piece>> {
    let mut pieces = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    let (mut automatic, mut numbered) = (0, false);
    while let Some(at) = rest.find(['{', '}']) {
        plain.push_str(&rest[..at]);
        let brace = &rest[at..=at];
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix(brace) {
            plain.push_str(brace);
            rest = after;
            continue;
        }
        if brace == "}" {
            return None;
        }
        let (field, after) = rest.split_once('}')?;
        rest = after;
        if field.contains(['{', '[']) {
            return None;
        }
        let end = field.find(['!', ':']).unwrap_or(field.len());
        let (target, format) = field.split_at(end);
        let (conversion, format) = match format.strip_prefix('!') {
            Some(format) => {
                let conversion = match format.chars().next()? {
                    'r' => ConversionFlag::Repr,
                    's' => ConversionFlag::Str,
                    'a' => ConversionFlag::Ascii,
                    _ => return None,
                };
                (conversion, &format[1..])
            }
            None => (ConversionFlag::None, format),
        };
        let spec = match format.strip_prefix(':') {
            Some(spec) => (!spec.is_empty()).then(|| spec.to_string()),
            None if format.is_empty() => None,
            None => return None,
        };
        let mut names = target.split('.');
        let first = names.next().unwrap_or_default();
        let attributes: Vec<String> = names.map(str::to_string).collect();
        if !attributes.iter().all(|name| is_identifier(name)) {
            return None;
        }
        let name = if first.is_empty() {
            automatic += 1;
            (automatic - 1).to_string()
        } else if first.bytes().all(|byte| byte.is_ascii_digit()) {
            numbered = true;
            first.parse::<usize>().ok()?.to_string()
        } else if is_identifier(first) {
            first.to_string()
        } else {
            return None;
        };
        if !plain.is_empty() {
            pieces.push(Piece::Text(std::mem::take(&mut plain)));
        }
        pieces.push(Piece::Field {
            name,
            attributes,
            conversion,
            spec,
        });
    }
    if automatic > 0 && numbered {
        return None;
    }
    plain.push_str(rest);
    pieces.push(Piece::Text(plain));
    Some(pieces)
}

fn is_identifier(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|first: char| first.is_ascii_digit())
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}
