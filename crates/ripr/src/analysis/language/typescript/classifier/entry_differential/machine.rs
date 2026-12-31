//! A small, fail-closed evaluator for one module (RIPR-SPEC-0243,
//! "Differential evaluation through a same-module caller", #20723).
//!
//! Only what it models exactly is evaluated: number, string, boolean, `null`,
//! `undefined` and plain literal object values; `const` / `let` declarations,
//! `if`, blocks and `return`; arithmetic, comparisons, `===`, logical and
//! `??` operators, conditionals, template literals, property reads of literal
//! objects, the audited `Math` / `Number` functions below and calls of the
//! module's own functions. Anything else, a thrown error or a spent budget is
//! `None`, and a `None` earns nothing.

use super::*;
use oxc_ast::ast::{
    BinaryOperator, ChainElement, LogicalOperator, ObjectPropertyKind, PropertyKey, PropertyKind,
    UnaryOperator, VariableDeclarationKind,
};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Statements and expressions one evaluation may run.
const MAX_STEPS: usize = 20_000;
/// Steps all evaluations of one loaded module may run together.
const MAX_MODULE_STEPS: usize = 2_000_000;
/// Values one object may hold, counted as a tree: a property that reuses
/// another object counts all of that object again.
const MAX_OBJECT_NODES: usize = 256;
/// Bytes of text one evaluation may construct or copy, plus one per value.
const MAX_SPENT: usize = 1_000_000;
/// Names one block may declare.
const MAX_BLOCK_NAMES: usize = 256;
const MAX_CALL_DEPTH: usize = 16;
const MAX_TEXT: usize = 2_000;
/// The largest magnitude below which every integer is an exact `f64`.
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_992.0;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Number(f64),
    Text(String),
    Flag(bool),
    Null,
    Undefined,
    /// An object literal. No evaluated construct writes a property, so
    /// copies share it.
    Object(Arc<Object>),
}

#[derive(Debug, PartialEq)]
pub(super) struct Object {
    properties: Vec<(String, Value)>,
    /// Size as a tree, at most `MAX_OBJECT_NODES`.
    nodes: usize,
}

/// The longest rendering of one value in a finding, in characters.
const MAX_SHOWN: usize = 120;

/// `text` fit for one line of a Markdown code span, cut with `...`.
pub(super) fn shown(text: &str) -> String {
    let mut out = String::new();
    for (index, c) in text.chars().enumerate() {
        if index == MAX_SHOWN {
            out.push_str("...");
            break;
        }
        match c {
            '`' => out.push_str("\\u0060"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
                out.push_str(&format!("\\u{:04x}", u32::from(c)));
            }
            c => out.push(c),
        }
    }
    out
}

/// A number as JavaScript prints it, with `-0` kept apart from `0`.
fn shown_number(number: f64) -> String {
    if number.is_nan() {
        "NaN".to_string()
    } else if number.is_infinite() {
        if number > 0.0 {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        }
    } else if number != 0.0 && !(1e-6..1e21).contains(&number.abs()) {
        let text = format!("{number:e}");
        if text.contains("e-") {
            text
        } else {
            text.replace('e', "e+")
        }
    } else {
        number.to_string()
    }
}

impl Value {
    /// `None` for an object larger than the budget.
    fn object(properties: Vec<(String, Value)>) -> Option<Value> {
        let mut nodes = 1usize;
        for (key, value) in &properties {
            if key.len() > MAX_TEXT {
                return None;
            }
            nodes = nodes.saturating_add(match value {
                Value::Object(object) => object.nodes,
                _ => 1,
            });
            if nodes > MAX_OBJECT_NODES {
                return None;
            }
        }
        Some(Value::Object(Arc::new(Object { properties, nodes })))
    }

    /// `None` for a text larger than the budget.
    fn text(text: &str) -> Option<Value> {
        (text.len() <= MAX_TEXT).then(|| Value::Text(text.to_string()))
    }

    /// What copying this value costs.
    fn cost(&self) -> usize {
        match self {
            Value::Text(text) => 1 + text.len(),
            _ => 1,
        }
    }

    fn truthy(&self) -> bool {
        match self {
            Value::Number(number) => *number != 0.0 && !number.is_nan(),
            Value::Text(text) => !text.is_empty(),
            Value::Flag(flag) => *flag,
            Value::Null | Value::Undefined => false,
            Value::Object(_) => true,
        }
    }

    /// `Object.is` on primitives, which `toBe`, `toEqual`, `toStrictEqual`,
    /// `strictEqual` and `deepStrictEqual` all use for them. An object is
    /// never equal here.
    pub(super) fn same_primitive(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Number(a), Value::Number(b)) => {
                (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
            }
            (Value::Object(_), _) | (_, Value::Object(_)) => false,
            _ => self == other,
        }
    }

    /// The value as a failure message would show it.
    pub(super) fn describe(&self) -> String {
        match self {
            Value::Text(text) => {
                let head: String = text.chars().take(MAX_SHOWN + 1).collect();
                shown(&format!("{head:?}"))
            }
            Value::Undefined => "undefined".to_string(),
            Value::Null => "null".to_string(),
            Value::Flag(flag) => flag.to_string(),
            Value::Number(number) => shown_number(*number),
            Value::Object(_) => "an object".to_string(),
        }
    }
}

#[derive(Clone, Copy)]
enum Callable<'p, 'a> {
    Declared(&'p Function<'a>),
    Arrow(&'p ArrowFunctionExpression<'a>),
}

impl<'p, 'a> Callable<'p, 'a> {
    fn params(self) -> &'p FormalParameters<'a> {
        match self {
            Callable::Declared(function) => &function.params,
            Callable::Arrow(arrow) => &arrow.params,
        }
    }
}

/// The module's own bindings. Imports are deliberately absent.
pub(super) struct Module<'p, 'a> {
    functions: HashMap<&'p str, Callable<'p, 'a>>,
    consts: HashMap<&'p str, Value>,
    /// Every top-level `const` name, bound or not: none is a global.
    declared: HashSet<&'p str>,
    /// Exported name to local name.
    exports: HashMap<String, String>,
    /// Steps spent by every evaluation of this module.
    steps: Cell<usize>,
}

/// A top-level `const`, which is readable only from its declaration on.
enum Binding<'p, 'a> {
    Arrow(&'p ArrowFunctionExpression<'a>),
    Computed(&'p Expression<'a>),
}

/// Initializers that run no code and hold nothing the evaluator reads.
fn inert_literal(expression: &Expression<'_>) -> bool {
    match expression {
        Expression::RegExpLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::ArrayExpression(array) => array
            .elements
            .iter()
            .all(|element| element.as_expression().is_some_and(inert_literal)),
        _ => false,
    }
}

impl<'p, 'a> Module<'p, 'a> {
    /// Read the module's top level. `None` when any statement is one whose
    /// load-time effect this evaluator does not model.
    pub(super) fn load(program: &'p oxc_ast::ast::Program<'a>) -> Option<Self> {
        let mut module = Module {
            functions: HashMap::new(),
            consts: HashMap::new(),
            declared: HashSet::new(),
            exports: HashMap::new(),
            steps: Cell::new(0),
        };
        let mut consts: Vec<(&'p str, Binding<'p, 'a>)> = Vec::new();
        // `export default name` reads `name` where it is written.
        let mut early_default = None;
        for statement in &program.body {
            match statement {
                Statement::TSTypeAliasDeclaration(_) | Statement::TSInterfaceDeclaration(_) => {}
                Statement::ImportDeclaration(import) if import.import_kind.is_type() => {}
                Statement::FunctionDeclaration(function) => {
                    module.declare_function(function)?;
                }
                Statement::VariableDeclaration(declaration) => {
                    module.declare_const(declaration, &mut consts)?;
                }
                Statement::ExportNamedDeclaration(export) => {
                    if export.source.is_some() {
                        return None;
                    }
                    for specifier in &export.specifiers {
                        module.exports.insert(
                            specifier.exported.name().to_string(),
                            specifier.local.name().to_string(),
                        );
                    }
                    match &export.declaration {
                        None
                        | Some(Declaration::TSTypeAliasDeclaration(_))
                        | Some(Declaration::TSInterfaceDeclaration(_)) => {}
                        Some(Declaration::FunctionDeclaration(function)) => {
                            if let Some(name) = module.declare_function(function)? {
                                module.exports.insert(name.to_string(), name.to_string());
                            }
                        }
                        Some(Declaration::VariableDeclaration(declaration)) => {
                            for name in module.declare_const(declaration, &mut consts)? {
                                module.exports.insert(name.to_string(), name.to_string());
                            }
                        }
                        Some(_) => return None,
                    }
                }
                Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                        let name = module.declare_function(function)??;
                        module
                            .exports
                            .insert("default".to_string(), name.to_string());
                    }
                    ExportDefaultDeclarationKind::Identifier(identifier) => {
                        let name = identifier.name.as_str();
                        if !consts.iter().any(|(declared, _)| *declared == name) {
                            early_default = Some(name);
                        }
                        module
                            .exports
                            .insert("default".to_string(), identifier.name.to_string());
                    }
                    _ => return None,
                },
                _ => return None,
            }
        }
        // Read before its `const` (or never declared), the module does not
        // load; only a function declaration is hoisted.
        if early_default.is_some_and(|name| !module.functions.contains_key(name)) {
            return None;
        }
        module.declared = consts.iter().map(|(name, _)| *name).collect();
        // In source order: an initializer that reads or calls a later `const`
        // throws when Node loads the module.
        for (name, binding) in consts {
            let init = match binding {
                Binding::Arrow(arrow) => {
                    module.functions.insert(name, Callable::Arrow(arrow));
                    continue;
                }
                Binding::Computed(init) => init,
            };
            let mut machine = Machine::new(&module);
            match machine.expression(init, &mut Vec::new()) {
                Some(value) if !matches!(value, Value::Object(_)) => {
                    module.consts.insert(name, value);
                }
                // Left unbound: a function that reads it cannot be evaluated.
                _ if inert_literal(init) => {}
                _ => return None,
            }
        }
        Some(module)
    }

    /// `Some(None)` for an overload signature, which has no body.
    fn declare_function(&mut self, function: &'p Function<'a>) -> Option<Option<&'p str>> {
        if function.body.is_none() {
            return Some(None);
        }
        let name = function.id.as_ref()?.name.as_str();
        self.functions.insert(name, Callable::Declared(function));
        Some(Some(name))
    }

    fn declare_const(
        &mut self,
        declaration: &'p VariableDeclaration<'a>,
        consts: &mut Vec<(&'p str, Binding<'p, 'a>)>,
    ) -> Option<Vec<&'p str>> {
        if declaration.declare {
            return Some(Vec::new());
        }
        if declaration.kind != VariableDeclarationKind::Const {
            return None;
        }
        let mut names = Vec::new();
        for declarator in &declaration.declarations {
            let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                return None;
            };
            let name = id.name.as_str();
            match declarator.init.as_ref()? {
                Expression::ArrowFunctionExpression(arrow) => {
                    consts.push((name, Binding::Arrow(arrow)));
                }
                init => consts.push((name, Binding::Computed(init))),
            }
            names.push(name);
        }
        Some(names)
    }

    /// Call the export `name` with `arguments`.
    pub(super) fn call_export(&self, name: &str, arguments: Vec<Value>) -> Option<Value> {
        let local = self.exports.get(name)?;
        let mut machine = Machine::new(self);
        machine.call(*self.functions.get(local.as_str())?, arguments)
    }
}

/// One lexical scope: `None` is a declared name not yet initialized.
type Scope = Vec<(String, Option<Value>)>;

struct Machine<'m, 'p, 'a> {
    module: &'m Module<'p, 'a>,
    steps: usize,
    spent: usize,
    depth: usize,
}

enum Flow {
    Next,
    Return(Value),
}

/// A literal argument or expected value written in a test.
pub(super) fn literal_value(expression: &Expression<'_>, depth: usize) -> Option<Value> {
    if depth > 16 {
        return None;
    }
    let next = depth + 1;
    match expression {
        Expression::ParenthesizedExpression(inner) => literal_value(&inner.expression, next),
        Expression::TSAsExpression(inner) => literal_value(&inner.expression, next),
        Expression::NumericLiteral(literal) => Some(Value::Number(literal.value)),
        Expression::StringLiteral(literal) if !literal.lone_surrogates => {
            Value::text(literal.value.as_str())
        }
        Expression::TemplateLiteral(template) if template.expressions.is_empty() => {
            let quasi = template.quasis.first()?;
            if quasi.lone_surrogates {
                return None;
            }
            Value::text(quasi.value.cooked.as_ref()?.as_str())
        }
        Expression::BooleanLiteral(literal) => Some(Value::Flag(literal.value)),
        Expression::NullLiteral(_) => Some(Value::Null),
        Expression::Identifier(identifier) => match identifier.name.as_str() {
            "undefined" => Some(Value::Undefined),
            "NaN" => Some(Value::Number(f64::NAN)),
            "Infinity" => Some(Value::Number(f64::INFINITY)),
            _ => None,
        },
        Expression::UnaryExpression(unary) => {
            let Value::Number(number) = literal_value(&unary.argument, next)? else {
                return None;
            };
            match unary.operator {
                UnaryOperator::UnaryNegation => Some(Value::Number(-number)),
                UnaryOperator::UnaryPlus => Some(Value::Number(number)),
                _ => None,
            }
        }
        Expression::BinaryExpression(binary) => {
            let left = literal_value(&binary.left, next)?;
            let right = literal_value(&binary.right, next)?;
            match (&left, &right) {
                (Value::Number(_), Value::Number(_)) => binary_value(binary.operator, left, right),
                _ => None,
            }
        }
        Expression::ObjectExpression(object) => {
            let mut properties = Vec::new();
            for property in object.properties.iter().take(MAX_OBJECT_NODES + 1) {
                let (key, value) = plain_property(property)?;
                properties.push((key, literal_value(value, next)?));
            }
            Value::object(properties)
        }
        _ => None,
    }
}

/// `key: value` with a written-out name; no spread, method, accessor,
/// computed key or `__proto__`.
fn plain_property<'p, 'a>(
    property: &'p ObjectPropertyKind<'a>,
) -> Option<(String, &'p Expression<'a>)> {
    let ObjectPropertyKind::ObjectProperty(property) = property else {
        return None;
    };
    if property.computed || property.method || property.kind != PropertyKind::Init {
        return None;
    }
    let key = match &property.key {
        PropertyKey::StaticIdentifier(key) => key.name.to_string(),
        PropertyKey::StringLiteral(key) => key.value.to_string(),
        _ => return None,
    };
    (key != "__proto__").then_some((key, &property.value))
}

/// Names every object inherits, so a missing property is not `undefined`.
const INHERITED: [&str; 12] = [
    "constructor",
    "__proto__",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];

fn member(object: &Value, name: &str) -> Option<Value> {
    let Value::Object(object) = object else {
        return None;
    };
    match object.properties.iter().rev().find(|(key, _)| key == name) {
        Some((_, value)) => Some(value.clone()),
        None => (!INHERITED.contains(&name)).then_some(Value::Undefined),
    }
}

/// JavaScript's number-to-string, for the values where it is certain: whole
/// numbers within the safe range, the non-finite values and decimals of
/// moderate size with few digits.
fn number_text(number: f64) -> Option<String> {
    if number.is_nan() {
        return Some("NaN".to_string());
    }
    if number.is_infinite() {
        return Some(if number > 0.0 {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        });
    }
    if number == 0.0 {
        return Some("0".to_string());
    }
    if number.fract() == 0.0 {
        return (number.abs() <= MAX_SAFE_INTEGER).then(|| format!("{}", number as i64));
    }
    if !(1e-6..1e15).contains(&number.abs()) {
        return None;
    }
    let text = format!("{number}");
    let digits = text
        .trim_start_matches(['-', '0', '.'])
        .chars()
        .filter(char::is_ascii_digit)
        .count();
    (digits <= 15).then_some(text)
}

fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(text.clone()),
        Value::Number(number) => number_text(*number),
        Value::Flag(flag) => Some(flag.to_string()),
        Value::Null => Some("null".to_string()),
        Value::Undefined => Some("undefined".to_string()),
        Value::Object(_) => None,
    }
}

fn joined(left: &str, right: &str) -> Option<Value> {
    (left.len() + right.len() <= MAX_TEXT).then(|| Value::Text(format!("{left}{right}")))
}

fn binary_value(operator: BinaryOperator, left: Value, right: Value) -> Option<Value> {
    use BinaryOperator as Op;
    if matches!(operator, Op::StrictEquality | Op::StrictInequality) {
        let equal = match (&left, &right) {
            (Value::Object(_), _) | (_, Value::Object(_)) => return None,
            // IEEE equality, as `===`: `NaN` differs from itself, `-0` from
            // nothing.
            (Value::Number(a), Value::Number(b)) => {
                a.partial_cmp(b) == Some(std::cmp::Ordering::Equal)
            }
            _ => left == right,
        };
        return Some(Value::Flag(equal == (operator == Op::StrictEquality)));
    }
    match (operator, left, right) {
        (Op::Addition, Value::Number(a), Value::Number(b)) => Some(Value::Number(a + b)),
        (Op::Addition, Value::Text(a), b) => joined(&a, &text_of(&b)?),
        (Op::Addition, a, Value::Text(b)) => joined(&text_of(&a)?, &b),
        (Op::Subtraction, Value::Number(a), Value::Number(b)) => Some(Value::Number(a - b)),
        (Op::Multiplication, Value::Number(a), Value::Number(b)) => Some(Value::Number(a * b)),
        (Op::Division, Value::Number(a), Value::Number(b)) => Some(Value::Number(a / b)),
        (Op::Remainder, Value::Number(a), Value::Number(b)) => Some(Value::Number(a % b)),
        (Op::LessThan, Value::Number(a), Value::Number(b)) => Some(Value::Flag(a < b)),
        (Op::LessEqualThan, Value::Number(a), Value::Number(b)) => Some(Value::Flag(a <= b)),
        (Op::GreaterThan, Value::Number(a), Value::Number(b)) => Some(Value::Flag(a > b)),
        (Op::GreaterEqualThan, Value::Number(a), Value::Number(b)) => Some(Value::Flag(a >= b)),
        _ => None,
    }
}

/// `Math.round`: halves go toward positive infinity, and a negative input
/// that rounds to zero gives `-0`.
fn round(number: f64) -> f64 {
    if !number.is_finite() || number.fract() == 0.0 {
        return number;
    }
    let floor = number.floor();
    let rounded = if number - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    };
    if rounded == 0.0 && number < 0.0 {
        -0.0
    } else {
        rounded
    }
}

fn builtin(object: &str, method: &str, arguments: &[Value]) -> Option<Value> {
    match (object, method) {
        ("Number", "isFinite" | "isNaN" | "isInteger") => {
            let [argument] = arguments else {
                return None;
            };
            Some(Value::Flag(match argument {
                Value::Number(number) => match method {
                    "isFinite" => number.is_finite(),
                    "isNaN" => number.is_nan(),
                    _ => number.is_finite() && number.fract() == 0.0,
                },
                _ => false,
            }))
        }
        ("Math", "abs" | "round" | "floor" | "ceil" | "trunc") => {
            let [Value::Number(number)] = arguments else {
                return None;
            };
            Some(Value::Number(match method {
                "abs" => number.abs(),
                "round" => round(*number),
                "floor" => number.floor(),
                "ceil" => number.ceil(),
                _ => number.trunc(),
            }))
        }
        ("Math", "min" | "max") => {
            let mut numbers = Vec::new();
            for argument in arguments {
                let Value::Number(number) = argument else {
                    return None;
                };
                numbers.push(*number);
            }
            if numbers.iter().any(|number| number.is_nan()) {
                return Some(Value::Number(f64::NAN));
            }
            // `total_cmp` orders -0 below +0, as JavaScript does here.
            let chosen = if method == "min" {
                numbers.into_iter().min_by(f64::total_cmp)
            } else {
                numbers.into_iter().max_by(f64::total_cmp)
            };
            chosen.map(Value::Number)
        }
        _ => None,
    }
}

fn lookup<'s>(scopes: &'s [Scope], name: &str) -> Option<&'s Option<Value>> {
    scopes
        .iter()
        .rev()
        .flat_map(|scope| scope.iter().rev())
        .find(|(bound, _)| bound == name)
        .map(|(_, value)| value)
}

impl<'m, 'p, 'a> Machine<'m, 'p, 'a> {
    fn new(module: &'m Module<'p, 'a>) -> Self {
        Machine {
            module,
            steps: 0,
            spent: 0,
            depth: 0,
        }
    }

    fn step(&mut self) -> Option<()> {
        self.steps += 1;
        let total = self.module.steps.get().saturating_add(1);
        self.module.steps.set(total);
        (self.steps <= MAX_STEPS && total <= MAX_MODULE_STEPS).then_some(())
    }

    fn call(&mut self, function: Callable<'p, 'a>, arguments: Vec<Value>) -> Option<Value> {
        if self.depth >= MAX_CALL_DEPTH {
            return None;
        }
        let params = function.params();
        if params.rest.is_some() {
            return None;
        }
        let mut arguments = arguments.into_iter();
        let mut scope = Scope::new();
        for param in &params.items {
            if param.initializer.is_some() || !param.decorators.is_empty() {
                return None;
            }
            let BindingPattern::BindingIdentifier(id) = &param.pattern else {
                return None;
            };
            scope.push((
                id.name.to_string(),
                Some(arguments.next().unwrap_or(Value::Undefined)),
            ));
        }
        let body = match function {
            Callable::Declared(function) => {
                if function.r#async || function.generator {
                    return None;
                }
                function.body.as_ref()?
            }
            Callable::Arrow(arrow) => {
                if arrow.r#async {
                    return None;
                }
                &arrow.body
            }
        };
        let mut scopes = vec![scope];
        self.depth += 1;
        let value = match function {
            Callable::Arrow(arrow) if arrow.expression => match body.statements.first()? {
                Statement::ExpressionStatement(statement) => {
                    self.expression(&statement.expression, &mut scopes)
                }
                _ => None,
            },
            _ => self
                .block(&body.statements, &mut scopes)
                .map(|flow| match flow {
                    Flow::Return(value) => value,
                    Flow::Next => Value::Undefined,
                }),
        };
        self.depth -= 1;
        value
    }

    fn block(&mut self, statements: &[Statement<'a>], scopes: &mut Vec<Scope>) -> Option<Flow> {
        // Every name the block declares shadows outer ones from its start.
        let mut scope = Scope::new();
        for statement in statements {
            // Each call reads the whole list of declarations.
            self.step()?;
            // A hoisted declaration would shadow a module name before the
            // statement is reached.
            if matches!(
                statement,
                Statement::FunctionDeclaration(_)
                    | Statement::ClassDeclaration(_)
                    | Statement::TSEnumDeclaration(_)
                    | Statement::TSModuleDeclaration(_)
            ) {
                return None;
            }
            if let Statement::VariableDeclaration(declaration) = statement {
                for declarator in &declaration.declarations {
                    let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                        return None;
                    };
                    if scope.len() == MAX_BLOCK_NAMES {
                        return None;
                    }
                    scope.push((id.name.to_string(), None));
                }
            }
        }
        scopes.push(scope);
        let mut flow = Some(Flow::Next);
        for statement in statements {
            flow = self.statement(statement, scopes);
            if !matches!(flow, Some(Flow::Next)) {
                break;
            }
        }
        scopes.pop();
        flow
    }

    fn statement(&mut self, statement: &Statement<'a>, scopes: &mut Vec<Scope>) -> Option<Flow> {
        self.step()?;
        match statement {
            Statement::EmptyStatement(_) => Some(Flow::Next),
            Statement::BlockStatement(block) => self.block(&block.body, scopes),
            Statement::ReturnStatement(statement) => {
                Some(Flow::Return(match &statement.argument {
                    Some(argument) => self.expression(argument, scopes)?,
                    None => Value::Undefined,
                }))
            }
            Statement::IfStatement(statement) => {
                if self.expression(&statement.test, scopes)?.truthy() {
                    self.statement(&statement.consequent, scopes)
                } else if let Some(alternate) = &statement.alternate {
                    self.statement(alternate, scopes)
                } else {
                    Some(Flow::Next)
                }
            }
            Statement::VariableDeclaration(declaration) => {
                if !matches!(
                    declaration.kind,
                    VariableDeclarationKind::Const | VariableDeclarationKind::Let
                ) {
                    return None;
                }
                for declarator in &declaration.declarations {
                    let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                        return None;
                    };
                    let value = match &declarator.init {
                        Some(init) => self.expression(init, scopes)?,
                        None => Value::Undefined,
                    };
                    let slot = scopes
                        .last_mut()?
                        .iter_mut()
                        .find(|(name, _)| name == id.name.as_str())?;
                    slot.1 = Some(value);
                }
                Some(Flow::Next)
            }
            // A discarded value: the expression must still complete.
            Statement::ExpressionStatement(statement) => {
                self.expression(&statement.expression, scopes)?;
                Some(Flow::Next)
            }
            _ => None,
        }
    }

    /// Every value an expression gives is charged, so both constructing and
    /// copying spend the budget.
    fn expression(
        &mut self,
        expression: &Expression<'a>,
        scopes: &mut Vec<Scope>,
    ) -> Option<Value> {
        self.step()?;
        let value = self.evaluate(expression, scopes)?;
        self.spent = self.spent.saturating_add(value.cost());
        (self.spent <= MAX_SPENT).then_some(value)
    }

    fn evaluate(&mut self, expression: &Expression<'a>, scopes: &mut Vec<Scope>) -> Option<Value> {
        match expression {
            Expression::ParenthesizedExpression(inner) => {
                self.expression(&inner.expression, scopes)
            }
            Expression::TSAsExpression(inner) => self.expression(&inner.expression, scopes),
            Expression::TSSatisfiesExpression(inner) => self.expression(&inner.expression, scopes),
            Expression::TSNonNullExpression(inner) => self.expression(&inner.expression, scopes),
            Expression::NumericLiteral(literal) => Some(Value::Number(literal.value)),
            Expression::StringLiteral(literal) if !literal.lone_surrogates => {
                Value::text(literal.value.as_str())
            }
            Expression::BooleanLiteral(literal) => Some(Value::Flag(literal.value)),
            Expression::NullLiteral(_) => Some(Value::Null),
            Expression::Identifier(identifier) => {
                let name = identifier.name.as_str();
                if let Some(slot) = lookup(scopes, name) {
                    return slot.clone();
                }
                if let Some(value) = self.module.consts.get(name) {
                    return Some(value.clone());
                }
                if self.module.functions.contains_key(name) || self.module.declared.contains(name) {
                    return None;
                }
                literal_value(expression, 0)
            }
            Expression::TemplateLiteral(template) => {
                let mut out = String::new();
                for (index, quasi) in template.quasis.iter().enumerate() {
                    if quasi.lone_surrogates {
                        return None;
                    }
                    out.push_str(quasi.value.cooked.as_ref()?.as_str());
                    if let Some(substitution) = template.expressions.get(index) {
                        out.push_str(&text_of(&self.expression(substitution, scopes)?)?);
                    }
                    if out.len() > MAX_TEXT {
                        return None;
                    }
                }
                Some(Value::Text(out))
            }
            Expression::ObjectExpression(object) => {
                let mut properties = Vec::new();
                for property in &object.properties {
                    let (key, value) = plain_property(property)?;
                    properties.push((key, self.expression(value, scopes)?));
                    if properties.len() > MAX_OBJECT_NODES {
                        return None;
                    }
                }
                Value::object(properties)
            }
            Expression::UnaryExpression(unary) => {
                let operand = self.expression(&unary.argument, scopes)?;
                match (unary.operator, operand) {
                    (UnaryOperator::LogicalNot, value) => Some(Value::Flag(!value.truthy())),
                    (UnaryOperator::UnaryNegation, Value::Number(n)) => Some(Value::Number(-n)),
                    (UnaryOperator::UnaryPlus, Value::Number(n)) => Some(Value::Number(n)),
                    (UnaryOperator::Typeof, value) => Some(Value::Text(
                        match value {
                            Value::Number(_) => "number",
                            Value::Text(_) => "string",
                            Value::Flag(_) => "boolean",
                            Value::Undefined => "undefined",
                            Value::Null | Value::Object(_) => "object",
                        }
                        .to_string(),
                    )),
                    _ => None,
                }
            }
            Expression::BinaryExpression(binary) => {
                let left = self.expression(&binary.left, scopes)?;
                let right = self.expression(&binary.right, scopes)?;
                binary_value(binary.operator, left, right)
            }
            Expression::LogicalExpression(logical) => {
                let left = self.expression(&logical.left, scopes)?;
                let take_left = match logical.operator {
                    LogicalOperator::And => !left.truthy(),
                    LogicalOperator::Or => left.truthy(),
                    LogicalOperator::Coalesce => !matches!(left, Value::Null | Value::Undefined),
                };
                if take_left {
                    Some(left)
                } else {
                    self.expression(&logical.right, scopes)
                }
            }
            Expression::ConditionalExpression(conditional) => {
                if self.expression(&conditional.test, scopes)?.truthy() {
                    self.expression(&conditional.consequent, scopes)
                } else {
                    self.expression(&conditional.alternate, scopes)
                }
            }
            Expression::StaticMemberExpression(access) if !access.optional => {
                let object = self.expression(&access.object, scopes)?;
                member(&object, access.property.name.as_str())
            }
            // A single `a?.b`; a longer optional chain is not modeled.
            Expression::ChainExpression(chain) => {
                let ChainElement::StaticMemberExpression(access) = &chain.expression else {
                    return None;
                };
                match self.expression(&access.object, scopes)? {
                    Value::Null | Value::Undefined if access.optional => Some(Value::Undefined),
                    object => member(&object, access.property.name.as_str()),
                }
            }
            Expression::CallExpression(call) => {
                if call.optional {
                    return None;
                }
                let mut arguments = Vec::new();
                for argument in &call.arguments {
                    arguments.push(self.expression(argument.as_expression()?, scopes)?);
                }
                match &call.callee {
                    Expression::Identifier(callee) => {
                        let name = callee.name.as_str();
                        if lookup(scopes, name).is_some() {
                            return None;
                        }
                        let function = *self.module.functions.get(name)?;
                        self.call(function, arguments)
                    }
                    Expression::StaticMemberExpression(access) if !access.optional => {
                        let Expression::Identifier(object) = &access.object else {
                            return None;
                        };
                        let name = object.name.as_str();
                        if lookup(scopes, name).is_some()
                            || self.module.consts.contains_key(name)
                            || self.module.functions.contains_key(name)
                        {
                            return None;
                        }
                        builtin(name, access.property.name.as_str(), &arguments)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}
