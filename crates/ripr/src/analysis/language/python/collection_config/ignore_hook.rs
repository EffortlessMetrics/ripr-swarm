//! Which files a plain `pytest_ignore_collect` hook leaves alone (#20476).
//!
//! pytest asks the hook about every directory and file below its conftest and
//! skips the path when the answer is true. A hook that answers from the path's
//! own name, such as boltons' `_py2`/`_py3` marker, can be run on the name:
//! when the answer is `False` or `None` for the test file and for each
//! directory above it, the hook does not skip the test.
//!
//! The evaluation is closed. A statement, call or name it does not model
//! makes the answer unknown, and the caller then withholds credit. The one
//! exception is an option or version check, which is read both ways.

use rustpython_parser::ast::{self, CmpOp, Constant, Expr, ExprContext, Stmt, UnaryOp};
use std::collections::HashMap;

use super::super::expr_full_name;
use super::super::module_constants::{ModuleBindingFacts, visit_exprs_in_statements};

const HOOK: &str = "pytest_ignore_collect";
/// Statements run for one path, both ways of an `if` counted.
const MAX_STEPS: usize = 200;

/// A `def pytest_ignore_collect(...)` without decorators.
#[derive(Clone, Debug)]
pub(super) struct IgnoreHook {
    body: Vec<Stmt>,
    /// The parameters that hold the path: `collection_path` or `path`.
    paths: Vec<String>,
    /// `None` when the conftest may rebind a name the evaluation relies on.
    constants: Option<HashMap<String, Value>>,
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    /// The path itself, or its text: only its end is known.
    Path,
    Str(String),
    Int(usize),
    Seq(Vec<Value>),
    /// A compiled pattern that matches only text holding this literal.
    Pattern(String),
    Bool(bool),
    None,
    /// An option, a version or a platform: either truth value.
    Either,
}

impl Value {
    fn truth(&self) -> Option<bool> {
        match self {
            Self::Path | Self::Pattern(_) => Some(true),
            Self::Str(text) => Some(!text.is_empty()),
            Self::Seq(items) => Some(!items.is_empty()),
            Self::Bool(value) => Some(*value),
            Self::Int(value) => Some(*value != 0),
            Self::None => Some(false),
            Self::Either => None,
        }
    }
}

impl IgnoreHook {
    /// Read `stmt` as such a hook of the conftest `module`.
    pub(super) fn read(stmt: &Stmt, module: &[Stmt], source: &str) -> Option<Self> {
        let Stmt::FunctionDef(function) = stmt else {
            return None;
        };
        if function.name.as_str() != HOOK || !function.decorator_list.is_empty() {
            return None;
        }
        let mut constants = module_constants(source, module);
        let mut paths = Vec::new();
        for argument in function.args.posonlyargs.iter().chain(&function.args.args) {
            let name = argument.def.arg.to_string();
            if let Some(constants) = &mut constants {
                constants.remove(&name);
            }
            if matches!(name.as_str(), "collection_path" | "path") {
                paths.push(name);
            }
        }
        Some(Self {
            body: function.body.clone(),
            paths,
            constants,
        })
    }

    /// Whether the hook answers `False` or `None` for the path that ends in
    /// `name`.
    pub(super) fn keeps(&self, name: &str) -> bool {
        let Some(locals) = self.constants.clone() else {
            return false;
        };
        let mut run = Run {
            name,
            locals,
            steps: 0,
        };
        for path in &self.paths {
            run.locals.insert(path.clone(), Value::Path);
        }
        run.block(&self.body).is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Flow {
    Next,
    /// Returned an answer that is false.
    Kept,
}

struct Run<'a> {
    name: &'a str,
    locals: HashMap<String, Value>,
    steps: usize,
}

impl Run<'_> {
    /// Run `block`; `None` when it may answer true or is not modelled.
    fn block(&mut self, block: &[Stmt]) -> Option<Flow> {
        for (at, stmt) in block.iter().enumerate() {
            self.steps += 1;
            if self.steps > MAX_STEPS {
                return None;
            }
            match stmt {
                Stmt::Pass(_) => {}
                Stmt::Expr(expr) if matches!(expr.value.as_ref(), Expr::Constant(_)) => {}
                Stmt::Assign(assign) => {
                    let [Expr::Name(target)] = assign.targets.as_slice() else {
                        return None;
                    };
                    let value = self.eval(&assign.value)?;
                    self.locals.insert(target.id.to_string(), value);
                }
                Stmt::Return(answer) => {
                    let value = match &answer.value {
                        Some(value) => self.eval(value)?,
                        None => Value::None,
                    };
                    return (value.truth() == Some(false)).then_some(Flow::Kept);
                }
                Stmt::If(branch) => {
                    let taken = match self.eval(&branch.test)?.truth() {
                        Some(true) => self.block(&branch.body)?,
                        Some(false) => self.block(&branch.orelse)?,
                        None => {
                            // Both ways, each with the rest of the block.
                            let before = self.locals.clone();
                            if self.block(&branch.body)? == Flow::Next {
                                self.block(&block[at + 1..])?;
                            }
                            self.locals = before;
                            self.block(&branch.orelse)?
                        }
                    };
                    if taken == Flow::Kept {
                        return Some(Flow::Kept);
                    }
                }
                _ => return None,
            }
        }
        Some(Flow::Next)
    }

    fn eval(&self, expr: &Expr) -> Option<Value> {
        match expr {
            Expr::Constant(_) | Expr::Tuple(_) | Expr::List(_) | Expr::Set(_) => literal(expr),
            Expr::Name(name) => self.locals.get(name.id.as_str()).cloned(),
            Expr::Attribute(node) => {
                if environment(expr) {
                    return Some(Value::Either);
                }
                let Value::Path = self.eval(&node.value)? else {
                    return None;
                };
                let dot = self.name.rfind('.').filter(|at| *at > 0);
                match node.attr.as_str() {
                    "name" | "basename" => Some(Value::Str(self.name.to_string())),
                    "stem" | "purebasename" => Some(Value::Str(
                        self.name[..dot.unwrap_or(self.name.len())].to_string(),
                    )),
                    "suffix" | "ext" => Some(Value::Str(
                        self.name[dot.unwrap_or(self.name.len())..].to_string(),
                    )),
                    "strpath" => Some(Value::Path),
                    _ => None,
                }
            }
            Expr::UnaryOp(node) if matches!(node.op, UnaryOp::Not) => {
                Some(match self.eval(&node.operand)?.truth() {
                    Some(value) => Value::Bool(!value),
                    None => Value::Either,
                })
            }
            Expr::BoolOp(node) => {
                let decides = matches!(node.op, ast::BoolOp::Or);
                let mut open = false;
                let mut last = None;
                for value in &node.values {
                    let value = self.eval(value)?;
                    match value.truth() {
                        Some(truth) if truth == decides => {
                            return Some(if open { Value::Bool(decides) } else { value });
                        }
                        Some(_) => {}
                        None => open = true,
                    }
                    last = Some(value);
                }
                if open { Some(Value::Either) } else { last }
            }
            Expr::Compare(node) => self.compare(node),
            Expr::Subscript(node) => {
                if environment(expr) {
                    return Some(Value::Either);
                }
                match (self.eval(&node.value)?, literal(&node.slice)?) {
                    (Value::Seq(items), Value::Int(index)) => items.into_iter().nth(index),
                    _ => None,
                }
            }
            Expr::Call(call) => self.call(call),
            _ => None,
        }
    }

    fn compare(&self, node: &ast::ExprCompare) -> Option<Value> {
        let ([op], [right]) = (node.ops.as_slice(), node.comparators.as_slice()) else {
            return None;
        };
        if environment(&node.left) && literal_or_version(right) {
            return Some(Value::Either);
        }
        let (left, right) = (self.eval(&node.left)?, self.eval(right)?);
        let same = |left: &Value, right: &Value| match (left, right) {
            (Value::Str(left), Value::Str(right)) => Some(left == right),
            (Value::Bool(left), Value::Bool(right)) => Some(left == right),
            (Value::None, Value::None) => Some(true),
            (Value::Path | Value::Either, _) | (_, Value::Path | Value::Either) => None,
            (Value::Int(left), Value::Int(right)) => Some(left == right),
            // `True == 1`.
            (Value::Int(_), Value::Bool(_)) | (Value::Bool(_), Value::Int(_)) => None,
            // Two lists are not compared item by item, so they may be equal.
            (Value::Seq(_), Value::Seq(_)) | (Value::Pattern(_), Value::Pattern(_)) => None,
            _ => Some(false),
        };
        let held = |left: &Value, right: &Value| match (left, right) {
            // Not for the whole path: its directories are not known.
            (Value::Str(part), Value::Str(text)) => Some(text.contains(part.as_str())),
            (_, Value::Seq(items)) => items
                .iter()
                .map(|item| same(left, item))
                .collect::<Option<Vec<bool>>>()
                .map(|found| found.contains(&true)),
            _ => None,
        };
        Some(Value::Bool(match op {
            CmpOp::Eq => same(&left, &right)?,
            CmpOp::NotEq => !same(&left, &right)?,
            CmpOp::In => held(&left, &right)?,
            CmpOp::NotIn => !held(&left, &right)?,
            CmpOp::Is if right == Value::None && left != Value::Either => left == Value::None,
            CmpOp::IsNot if right == Value::None && left != Value::Either => left != Value::None,
            _ => return None,
        }))
    }

    fn call(&self, call: &ast::ExprCall) -> Option<Value> {
        if environment(&Expr::Call(call.clone())) {
            return Some(Value::Either);
        }
        if !call.keywords.is_empty() {
            return None;
        }
        let arguments = call
            .args
            .iter()
            .map(|argument| self.eval(argument))
            .collect::<Option<Vec<Value>>>()?;
        if let Expr::Name(function) = call.func.as_ref() {
            return match (function.id.as_str(), arguments.as_slice()) {
                ("str", [Value::Path]) => Some(Value::Path),
                ("str", [Value::Str(text)]) => Some(Value::Str(text.clone())),
                ("bool", [value]) => Some(value.truth().map_or(Value::Either, Value::Bool)),
                _ => None,
            };
        }
        let Expr::Attribute(function) = call.func.as_ref() else {
            return None;
        };
        let method = function.attr.as_str();
        if matches!(function.value.as_ref(), Expr::Name(name)
            if name.id.as_str() == "re")
        {
            let [Value::Str(pattern), text] = arguments.as_slice() else {
                return None;
            };
            return matches!(method, "search" | "match" | "fullmatch")
                .then(|| no_match(&required_literal(pattern)?, text))?;
        }
        match (self.eval(&function.value)?, method, arguments.as_slice()) {
            (Value::Pattern(required), "search" | "match" | "fullmatch", [text]) => {
                no_match(&required, text)
            }
            (Value::Either, "startswith" | "endswith", [_]) => Some(Value::Either),
            (text, "endswith", [ends]) => {
                let ends = affixes(ends)?;
                match text {
                    Value::Str(text) => {
                        Some(Value::Bool(ends.iter().any(|end| text.ends_with(end))))
                    }
                    // An end without a separator lies in the last component.
                    Value::Path if ends.iter().all(|end| !end.contains(['/', '\\'])) => {
                        Some(Value::Bool(ends.iter().any(|end| self.name.ends_with(end))))
                    }
                    _ => None,
                }
            }
            (Value::Str(text), "startswith", [starts]) => Some(Value::Bool(
                affixes(starts)?.iter().any(|start| text.starts_with(start)),
            )),
            (Value::Str(text), "lower", []) if text.is_ascii() => {
                Some(Value::Str(text.to_ascii_lowercase()))
            }
            (Value::Str(text), "split", [Value::Str(by), Value::Int(times)]) if !by.is_empty() => {
                Some(Value::Seq(
                    text.splitn(times.saturating_add(1), by.as_str())
                        .map(|part| Value::Str(part.to_string()))
                        .collect(),
                ))
            }
            (Value::Str(text), "split", [Value::Str(by)]) if !by.is_empty() => Some(Value::Seq(
                text.split(by.as_str())
                    .map(|part| Value::Str(part.to_string()))
                    .collect(),
            )),
            _ => None,
        }
    }
}

/// The match of a pattern on text that lacks a literal every match holds.
fn no_match(required: &str, text: &Value) -> Option<Value> {
    matches!(text, Value::Str(text) if !text.contains(required)).then_some(Value::None)
}

/// The strings of a `startswith`/`endswith` argument.
fn affixes(value: &Value) -> Option<Vec<&str>> {
    match value {
        Value::Str(text) => Some(vec![text]),
        Value::Seq(items) => items
            .iter()
            .map(|item| match item {
                Value::Str(text) => Some(text.as_str()),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

/// The plain text a pattern starts with, which every match holds. `None` for
/// a pattern that starts otherwise or has an alternative.
fn required_literal(pattern: &str) -> Option<String> {
    if pattern.contains('|') {
        return None;
    }
    let plain = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | ' ' | '/');
    let mut required: String = pattern.chars().take_while(|ch| plain(*ch)).collect();
    // A quantifier may make the last character optional.
    if pattern[required.len()..].starts_with(['?', '*', '{']) {
        required.pop();
    }
    (!required.is_empty()).then_some(required)
}

fn literal(expr: &Expr) -> Option<Value> {
    let items = match expr {
        Expr::Constant(constant) => {
            return match &constant.value {
                Constant::Str(text) => Some(Value::Str(text.clone())),
                Constant::Bool(value) => Some(Value::Bool(*value)),
                Constant::None => Some(Value::None),
                Constant::Int(value) => Some(Value::Int(value.to_string().parse().ok()?)),
                _ => None,
            };
        }
        Expr::Tuple(node) => &node.elts,
        Expr::List(node) => &node.elts,
        Expr::Set(node) => &node.elts,
        _ => return None,
    };
    items
        .iter()
        .map(literal)
        .collect::<Option<Vec<Value>>>()
        .map(Value::Seq)
}

/// `config.getoption("--slow")`, `sys.version_info`, `sys.platform` and the
/// environment: reading them changes nothing, and either answer is possible.
fn environment(expr: &Expr) -> bool {
    match expr {
        Expr::Call(call) => {
            call.args.iter().all(|argument| literal(argument).is_some())
                && call
                    .keywords
                    .iter()
                    .all(|keyword| literal(&keyword.value).is_some())
                && matches!(
                    expr_full_name(&call.func).as_deref(),
                    Some("config.getoption" | "config.getini" | "os.environ.get" | "os.getenv")
                )
        }
        Expr::Subscript(node) => environment(&node.value),
        _ => matches!(
            expr_full_name(expr).as_deref(),
            Some("sys.version_info" | "sys.platform" | "os.name")
        ),
    }
}

/// The right side of a version or option comparison: numbers or text.
fn literal_or_version(expr: &Expr) -> bool {
    match expr {
        Expr::Constant(_) => true,
        Expr::Tuple(node) => node.elts.iter().all(literal_or_version),
        _ => false,
    }
}

/// The conftest's names bound once, by a top-level assignment to a literal or
/// a compiled literal pattern. A list or set that is read more than once is
/// left out, because other code may extend it. `None` when the conftest may
/// rebind a name the evaluation gives a meaning.
fn module_constants(source: &str, module: &[Stmt]) -> Option<HashMap<String, Value>> {
    let bindings = ModuleBindingFacts::of(source, module);
    let imported = |name: &str| {
        bindings.bound_once(name)
            && module.iter().any(|stmt| {
                matches!(stmt, Stmt::Import(import) if import.names.iter().any(|alias| {
                    alias.name.as_str() == name && alias.asname.is_none()
                }))
            })
    };
    if !["str", "bool", "config"]
        .iter()
        .all(|name| bindings.unbound(name))
        || !["re", "sys", "os"]
            .iter()
            .all(|name| bindings.unbound(name) || imported(name))
    {
        return None;
    }
    let mut read: HashMap<String, usize> = HashMap::new();
    visit_exprs_in_statements(module, &mut |expr| {
        if let Expr::Name(name) = expr
            && name.ctx == ExprContext::Load
        {
            *read.entry(name.id.to_string()).or_default() += 1;
        }
    });
    let constant = |stmt: &Stmt| {
        let Stmt::Assign(assign) = stmt else {
            return None;
        };
        let [Expr::Name(target)] = assign.targets.as_slice() else {
            return None;
        };
        let name = target.id.to_string();
        let value = match assign.value.as_ref() {
            Expr::Call(call)
                if call.keywords.is_empty()
                    && expr_full_name(&call.func).as_deref() == Some("re.compile") =>
            {
                let [Expr::Constant(pattern)] = call.args.as_slice() else {
                    return None;
                };
                Value::Pattern(required_literal(pattern.value.as_str()?)?)
            }
            Expr::List(_) | Expr::Set(_) if read.get(&name) != Some(&1) => return None,
            value => literal(value)?,
        };
        bindings.bound_once(&name).then_some((name, value))
    };
    Some(module.iter().filter_map(constant).collect())
}
