//! Runs one version of the owner, and the expression an assertion observes,
//! over literal values.
//!
//! The reader has no notion of a failure it can describe: whatever it does
//! not model (an import, a built-in, a loop, `this`, `new`, `throw`, a write
//! to module state) is `None`, and the caller keeps its verdict.

use super::budget;
use super::values::{Func, TEXT_LIMIT, Value, text};
use oxc_ast::ast::*;
use std::collections::BTreeSet;
use std::rc::Rc;

/// Expressions inside one another, a recursive call included.
const NESTING: usize = 200;

#[derive(Clone)]
pub(super) enum Binding<'a> {
    Value(Value<'a>),
    /// A `const` whose initializer has not been needed yet.
    Pending(&'a Expression<'a>),
    /// A function declaration.
    Function(&'a Function<'a>),
    /// A name the reader does not follow: an import, a parameter of the test
    /// callback, a `let` something assigns.
    Unread,
}

struct Frame<'a> {
    names: Vec<(&'a str, Binding<'a>)>,
    parent: Option<usize>,
    /// Module or test-scope state.
    lasting: bool,
}

/// How a statement ended.
enum Flow<'a> {
    Next,
    Return(Value<'a>),
}

/// A function that was called, and its arguments.
pub(super) type Call<'a> = (Value<'a>, Vec<Value<'a>>);

pub(super) struct Run<'a> {
    frames: Vec<Frame<'a>>,
    nesting: usize,
    /// The owner's body; the arguments of each call made from outside it are
    /// recorded.
    owner: Option<&'a FunctionBody<'a>>,
    in_owner: bool,
    pub(super) owner_calls: Vec<Call<'a>>,
    /// The body of the function inside the owner that holds the changed text,
    /// and the calls of it (#22824).
    pub(super) held: Option<*const ()>,
    pub(super) held_calls: Vec<Call<'a>>,
    /// Module or test `const`s that hold an array or an object.
    pub(super) shared: BTreeSet<&'a str>,
    /// One of them holds another array or object, which other code of the file
    /// can hand out and a test can then write.
    pub(super) shared_holds_more: bool,
}

impl<'a> Run<'a> {
    pub(super) fn new() -> Self {
        Self {
            frames: Vec::new(),
            nesting: 0,
            owner: None,
            in_owner: false,
            owner_calls: Vec::new(),
            held: None,
            held_calls: Vec::new(),
            shared: BTreeSet::new(),
            shared_holds_more: false,
        }
    }

    pub(super) fn frame(
        &mut self,
        parent: Option<usize>,
        lasting: bool,
        names: Vec<(&'a str, Binding<'a>)>,
    ) -> usize {
        self.frames.push(Frame {
            names,
            parent,
            lasting,
        });
        self.frames.len() - 1
    }

    /// Reads the owner `name` of the module in `frame` and starts recording
    /// its calls.
    pub(super) fn follow_owner(&mut self, name: &'a str, frame: usize) -> Option<Value<'a>> {
        let owner = self.read(name, frame)?;
        match &owner {
            Value::Func(function) => self.owner = Some(function.body),
            Value::Obj(_) if self.held.is_some() => {}
            _ => return None,
        }
        Some(owner)
    }

    /// The function [`Run::held`] in what the owner returned, or in the owner.
    pub(super) fn held_in(&self, value: &Value<'a>) -> Option<Value<'a>> {
        match value {
            Value::Func(function) => {
                std::ptr::addr_eq(self.held?, function.body).then(|| value.clone())
            }
            Value::Obj(members) => {
                budget::spend_names(members.len())?;
                members.iter().find_map(|(_, member)| self.held_in(member))
            }
            _ => None,
        }
    }

    fn find(&self, name: &str, frame: usize) -> Option<(usize, usize)> {
        let mut at = Some(frame);
        while let Some(frame) = at {
            let scope = self.frames.get(frame)?;
            // The last entry wins: a declaration replaces the placeholder.
            if let Some(slot) = scope.names.iter().rposition(|(known, _)| *known == name) {
                return Some((frame, slot));
            }
            at = scope.parent;
        }
        None
    }

    fn read(&mut self, name: &'a str, frame: usize) -> Option<Value<'a>> {
        let Some((at, slot)) = self.find(name, frame) else {
            return match name {
                "undefined" => Some(Value::Undefined),
                "NaN" => Some(Value::Num(f64::NAN)),
                "Infinity" => Some(Value::Num(f64::INFINITY)),
                _ => None,
            };
        };
        let scope = self.frames.get(at)?;
        let lasting = scope.lasting;
        let value = match scope.names.get(slot)?.1.clone() {
            Binding::Value(value) => value,
            Binding::Unread => return None,
            Binding::Function(function) => self.function(function, at)?,
            Binding::Pending(initializer) => {
                // An initializer that reads itself finds no value.
                self.frames.get_mut(at)?.names.get_mut(slot)?.1 = Binding::Unread;
                let value = self.value(initializer, at)?;
                self.frames.get_mut(at)?.names.get_mut(slot)?.1 = Binding::Value(value.clone());
                value
            }
        };
        if lasting && matches!(value, Value::Arr(_) | Value::Obj(_)) {
            self.shared.insert(name);
            self.shared_holds_more |= value.holds_a_reference();
        }
        Some(value)
    }

    pub(super) fn function(&self, function: &'a Function<'a>, frame: usize) -> Option<Value<'a>> {
        if function.generator || function.r#async {
            return Some(Value::Closed);
        }
        Some(Value::Func(Rc::new(Func {
            params: &function.params,
            body: function.body.as_ref()?,
            expression: false,
            frame,
        })))
    }

    pub(super) fn call(&mut self, callee: &Value<'a>, args: Vec<Value<'a>>) -> Option<Value<'a>> {
        budget::spend(1)?;
        let function = match callee {
            Value::Func(function) => function.clone(),
            _ => return None,
        };
        let is_owner = self
            .owner
            .is_some_and(|owner| std::ptr::eq(owner, function.body));
        if is_owner && !self.in_owner {
            self.owner_calls.push((callee.clone(), args.clone()));
        }
        // One called while it runs is part of the call around it, but the
        // owner runs only to hand it out.
        if self
            .held
            .is_some_and(|held| std::ptr::addr_eq(held, function.body))
        {
            self.held_calls.push((callee.clone(), args.clone()));
        }
        let outer = self.in_owner;
        self.in_owner |= is_owner;
        let result = self.body(&function, args);
        self.in_owner = outer;
        result
    }

    fn body(&mut self, function: &Func<'a>, args: Vec<Value<'a>>) -> Option<Value<'a>> {
        let frame = self.frame(Some(function.frame), false, Vec::new());
        let mut args = args.into_iter();
        for parameter in &function.params.items {
            let given = args.next().unwrap_or(Value::Undefined);
            let given = match (&given, &parameter.initializer) {
                (Value::Undefined, Some(initializer)) => self.value(initializer, frame)?,
                _ => given,
            };
            self.bind(&parameter.pattern, given, frame)?;
        }
        if function.params.rest.is_some() {
            return None;
        }
        if function.expression {
            let [Statement::ExpressionStatement(only)] = function.body.statements.as_slice() else {
                return None;
            };
            return self.value(&only.expression, frame);
        }
        match self.block(&function.body.statements, frame)? {
            Flow::Next => Some(Value::Undefined),
            Flow::Return(value) => Some(value),
        }
    }

    /// Gives every name in `pattern` its part of `value`.
    fn bind(
        &mut self,
        pattern: &'a BindingPattern<'a>,
        value: Value<'a>,
        frame: usize,
    ) -> Option<()> {
        budget::spend(1)?;
        match pattern {
            BindingPattern::BindingIdentifier(name) => {
                let name = name.name.as_str();
                self.frames
                    .get_mut(frame)?
                    .names
                    .push((name, Binding::Value(value)));
            }
            BindingPattern::AssignmentPattern(with_default) => {
                let value = match value {
                    Value::Undefined => self.value(&with_default.right, frame)?,
                    given => given,
                };
                self.bind(&with_default.left, value, frame)?;
            }
            BindingPattern::ObjectPattern(_) | BindingPattern::ArrayPattern(_) => return None,
        }
        Some(())
    }

    fn block(&mut self, statements: &'a [Statement<'a>], frame: usize) -> Option<Flow<'a>> {
        // Names the block declares hide the outer ones from its first line.
        let declared = declared_names(statements);
        for (name, binding) in declared {
            let binding = match binding {
                Binding::Function(function) => Binding::Function(function),
                _ => Binding::Unread,
            };
            self.frames.get_mut(frame)?.names.push((name, binding));
        }
        for statement in statements {
            match self.statement(statement, frame)? {
                Flow::Next => {}
                ended => return Some(ended),
            }
        }
        Some(Flow::Next)
    }

    fn statement(&mut self, statement: &'a Statement<'a>, frame: usize) -> Option<Flow<'a>> {
        budget::spend(1)?;
        match statement {
            Statement::ExpressionStatement(expression) => {
                self.value(&expression.expression, frame)?;
            }
            Statement::ReturnStatement(returned) => {
                return Some(Flow::Return(match &returned.argument {
                    Some(argument) => self.value(argument, frame)?,
                    None => Value::Undefined,
                }));
            }
            Statement::VariableDeclaration(declaration) => self.declare(declaration, frame)?,
            Statement::IfStatement(branch) => {
                let taken = if self.value(&branch.test, frame)?.truthy() {
                    Some(&branch.consequent)
                } else {
                    branch.alternate.as_ref()
                };
                if let Some(taken) = taken {
                    let inner = self.frame(Some(frame), false, Vec::new());
                    return self.statement(taken, inner);
                }
            }
            Statement::BlockStatement(block) => {
                let inner = self.frame(Some(frame), false, Vec::new());
                return self.block(&block.body, inner);
            }
            Statement::FunctionDeclaration(_)
            | Statement::EmptyStatement(_)
            | Statement::TSTypeAliasDeclaration(_)
            | Statement::TSInterfaceDeclaration(_) => {}
            _ => return None,
        }
        Some(Flow::Next)
    }

    fn declare(&mut self, declaration: &'a VariableDeclaration<'a>, frame: usize) -> Option<()> {
        if declaration.kind.is_var() {
            return None;
        }
        for declarator in &declaration.declarations {
            let value = match &declarator.init {
                Some(init) => self.value(init, frame)?,
                None => Value::Undefined,
            };
            self.bind(&declarator.id, value, frame)?;
        }
        Some(())
    }

    pub(super) fn value(
        &mut self,
        expression: &'a Expression<'a>,
        frame: usize,
    ) -> Option<Value<'a>> {
        budget::spend(1)?;
        if self.nesting >= NESTING {
            return None;
        }
        self.nesting += 1;
        let value = self.read_expression(expression, frame);
        self.nesting -= 1;
        value
    }

    fn read_expression(
        &mut self,
        expression: &'a Expression<'a>,
        frame: usize,
    ) -> Option<Value<'a>> {
        match expression {
            Expression::ParenthesizedExpression(inner) => self.value(&inner.expression, frame),
            Expression::TSAsExpression(inner) => self.value(&inner.expression, frame),
            Expression::TSSatisfiesExpression(inner) => self.value(&inner.expression, frame),
            Expression::TSNonNullExpression(inner) => self.value(&inner.expression, frame),
            Expression::TSTypeAssertion(inner) => self.value(&inner.expression, frame),
            Expression::NumericLiteral(literal) => Some(Value::Num(literal.value)),
            Expression::StringLiteral(literal) => text(literal.value.as_str()),
            Expression::TemplateLiteral(template) => {
                let mut whole = String::new();
                for (at, quasi) in template.quasis.iter().enumerate() {
                    whole.push_str(quasi.value.cooked.as_ref()?.as_str());
                    if let Some(part) = template.expressions.get(at) {
                        whole.push_str(&self.value(part, frame)?.to_text()?);
                    }
                    if whole.len() > TEXT_LIMIT {
                        return None;
                    }
                }
                text(whole)
            }
            Expression::BooleanLiteral(literal) => Some(Value::Bool(literal.value)),
            Expression::NullLiteral(_) => Some(Value::Null),
            Expression::Identifier(name) => self.read(name.name.as_str(), frame),
            Expression::ArrayExpression(array) => {
                let mut items = Vec::new();
                for element in &array.elements {
                    // A spread and an elision are no expression.
                    items.push(self.value(element.as_expression()?, frame)?);
                }
                Value::array(items)
            }
            Expression::ObjectExpression(object) => self.object(object, frame),
            Expression::ArrowFunctionExpression(arrow) if arrow.r#async => Some(Value::Closed),
            Expression::ArrowFunctionExpression(arrow) => Some(Value::Func(Rc::new(Func {
                params: &arrow.params,
                body: &arrow.body,
                expression: arrow.expression,
                frame,
            }))),
            // A named function expression can also call itself by that name.
            Expression::FunctionExpression(function) if function.id.is_none() => {
                self.function(function, frame)
            }
            Expression::UnaryExpression(unary) => self.unary(unary, frame),
            Expression::BinaryExpression(binary) => {
                let left = self.value(&binary.left, frame)?;
                let right = self.value(&binary.right, frame)?;
                binary_value(binary.operator, &left, &right)
            }
            Expression::LogicalExpression(logical) => {
                let left = self.value(&logical.left, frame)?;
                if keeps_left(logical.operator, &left) {
                    Some(left)
                } else {
                    self.value(&logical.right, frame)
                }
            }
            Expression::ConditionalExpression(choice) => {
                if self.value(&choice.test, frame)?.truthy() {
                    self.value(&choice.consequent, frame)
                } else {
                    self.value(&choice.alternate, frame)
                }
            }
            // The outer `Option` is the reader's; the inner one is a chain
            // cut short by `?.`.
            Expression::ChainExpression(chain) => Some(
                match &chain.expression {
                    ChainElement::CallExpression(call) => self.call_expression(call, frame)?,
                    ChainElement::TSNonNullExpression(inner) => {
                        self.link(&inner.expression, frame)?
                    }
                    member => self.member_expression(member.as_member_expression()?, frame)?,
                }
                .unwrap_or(Value::Undefined),
            ),
            Expression::CallExpression(call) => self.call_expression(call, frame)?,
            Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_) => {
                self.member_expression(expression.as_member_expression()?, frame)?
            }
            _ => None,
        }
    }

    /// One link of a possibly optional chain.
    fn link(&mut self, expression: &'a Expression<'a>, frame: usize) -> Option<Option<Value<'a>>> {
        match expression {
            Expression::CallExpression(call) => self.call_expression(call, frame),
            Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_) => {
                self.member_expression(expression.as_member_expression()?, frame)
            }
            Expression::TSNonNullExpression(inner) => self.link(&inner.expression, frame),
            other => self.value(other, frame).map(Some),
        }
    }

    fn member_expression(
        &mut self,
        member: &'a MemberExpression<'a>,
        frame: usize,
    ) -> Option<Option<Value<'a>>> {
        let Some(object) = self.link(member.object(), frame)? else {
            return Some(None);
        };
        if member.optional() && object.nullish() {
            return Some(None);
        }
        let name = self.member_name(member, frame)?;
        self.member(&object, &name).map(Some)
    }

    fn member_name(&mut self, member: &'a MemberExpression<'a>, frame: usize) -> Option<String> {
        match member {
            MemberExpression::StaticMemberExpression(member) => {
                Some(member.property.name.to_string())
            }
            MemberExpression::ComputedMemberExpression(member) => {
                let name = self.value(&member.expression, frame)?;
                match name {
                    Value::Str(_) | Value::Num(_) => name.to_text(),
                    _ => None,
                }
            }
            MemberExpression::PrivateFieldExpression(_) => None,
        }
    }

    /// An own property, or `None` for one a prototype may answer.
    fn member(&self, object: &Value<'a>, name: &str) -> Option<Value<'a>> {
        let position = || {
            name.parse::<usize>()
                .ok()
                .filter(|at| at.to_string() == name)
        };
        match object {
            Value::Obj(members) => {
                budget::spend_names(members.len())?;
                if let Some((_, value)) = members.iter().find(|(known, _)| known == name) {
                    return Some(value.clone());
                }
                let inherited = matches!(
                    name,
                    "constructor"
                        | "toString"
                        | "toLocaleString"
                        | "valueOf"
                        | "hasOwnProperty"
                        | "isPrototypeOf"
                        | "propertyIsEnumerable"
                ) || name.starts_with("__");
                (!inherited).then_some(Value::Undefined)
            }
            Value::Arr(items) => match position() {
                Some(at) => Some(items.get(at).cloned().unwrap_or(Value::Undefined)),
                None => (name == "length").then_some(Value::Num(items.len() as f64)),
            },
            Value::Str(letters) => match position() {
                Some(at) => letters.get(at..at + 1).map_or(Some(Value::Undefined), text),
                None => (name == "length").then_some(Value::Num(letters.len() as f64)),
            },
            _ => None,
        }
    }

    fn call_expression(
        &mut self,
        call: &'a CallExpression<'a>,
        frame: usize,
    ) -> Option<Option<Value<'a>>> {
        let callee = unwrapped(&call.callee);
        let Some(member) = callee.as_member_expression() else {
            if self.find("Boolean", frame).is_none()
                && matches!(callee, Expression::Identifier(name) if name.name == "Boolean")
            {
                let given = self.arguments(&call.arguments, frame)?;
                return Some(Some(Value::Bool(given.first().is_some_and(Value::truthy))));
            }
            let Some(callee) = self.link(callee, frame)? else {
                return Some(None);
            };
            if call.optional && callee.nullish() {
                return Some(None);
            }
            let args = self.arguments(&call.arguments, frame)?;
            return self.call(&callee, args).map(Some);
        };
        let name = match member {
            MemberExpression::StaticMemberExpression(member) => member.property.name.as_str(),
            _ => return None,
        };
        let Some(object) = self.link(member.object(), frame)? else {
            return Some(None);
        };
        if member.optional() && object.nullish() {
            return Some(None);
        }
        // A method of a text or a list is a built-in.
        let Value::Obj(_) = &object else {
            return None;
        };
        let args = self.arguments(&call.arguments, frame)?;
        let method = self.member(&object, name)?;
        if call.optional && method.nullish() {
            return Some(None);
        }
        self.call(&method, args).map(Some)
    }

    fn arguments(&mut self, given: &'a [Argument<'a>], frame: usize) -> Option<Vec<Value<'a>>> {
        given
            .iter()
            .map(|argument| self.value(argument.as_expression()?, frame))
            .collect()
    }

    fn object(&mut self, object: &'a ObjectExpression<'a>, frame: usize) -> Option<Value<'a>> {
        let mut members: Vec<(String, Value<'a>)> = Vec::new();
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                return None;
            };
            let name = self.key(&property.key, property.computed, frame)?;
            if property.kind != PropertyKind::Init || name == "__proto__" {
                return None;
            }
            let value = self.value(&property.value, frame)?;
            budget::spend_names(members.len())?;
            match members.iter_mut().find(|(known, _)| *known == name) {
                Some(slot) => slot.1 = value,
                None => members.push((name, value)),
            }
        }
        Value::object(members)
    }

    fn key(&mut self, key: &'a PropertyKey<'a>, computed: bool, frame: usize) -> Option<String> {
        match key {
            PropertyKey::StaticIdentifier(name) => Some(name.name.to_string()),
            PropertyKey::PrivateIdentifier(_) => None,
            key => {
                let expression = key.as_expression()?;
                if !computed
                    && !matches!(
                        expression,
                        Expression::StringLiteral(_) | Expression::NumericLiteral(_)
                    )
                {
                    return None;
                }
                match self.value(expression, frame)? {
                    name @ (Value::Str(_) | Value::Num(_)) => name.to_text(),
                    _ => None,
                }
            }
        }
    }

    fn unary(&mut self, unary: &'a UnaryExpression<'a>, frame: usize) -> Option<Value<'a>> {
        let operand = self.value(&unary.argument, frame)?;
        Some(match unary.operator {
            UnaryOperator::LogicalNot => Value::Bool(!operand.truthy()),
            UnaryOperator::UnaryNegation => Value::Num(-operand.to_number()?),
            UnaryOperator::UnaryPlus => Value::Num(operand.to_number()?),
            UnaryOperator::Typeof => text(operand.kind())?,
            UnaryOperator::Void => Value::Undefined,
            UnaryOperator::BitwiseNot | UnaryOperator::Delete => return None,
        })
    }
}

fn keeps_left(operator: LogicalOperator, left: &Value<'_>) -> bool {
    match operator {
        LogicalOperator::And => !left.truthy(),
        LogicalOperator::Or => left.truthy(),
        LogicalOperator::Coalesce => !left.nullish(),
    }
}

/// `expression` without the wrappers that only affect types.
pub(super) fn unwrapped<'a>(expression: &'a Expression<'a>) -> &'a Expression<'a> {
    match expression {
        Expression::ParenthesizedExpression(inner) => unwrapped(&inner.expression),
        Expression::TSNonNullExpression(inner) => unwrapped(&inner.expression),
        Expression::TSAsExpression(inner) => unwrapped(&inner.expression),
        other => other,
    }
}

fn binary_value<'a>(
    operator: BinaryOperator,
    left: &Value<'a>,
    right: &Value<'a>,
) -> Option<Value<'a>> {
    use BinaryOperator as Op;
    let numbers = || Some((left.to_number()?, right.to_number()?));
    let order = |by_text: fn(&str, &str) -> bool, by_number: fn(&f64, &f64) -> bool| {
        Some(Value::Bool(match (left, right) {
            (Value::Str(a), Value::Str(b)) => {
                budget::spend_letters(a.len().min(b.len()))?;
                by_text(a, b)
            }
            _ => {
                let (a, b) = numbers()?;
                by_number(&a, &b)
            }
        }))
    };
    Some(match operator {
        Op::Addition => match (left, right) {
            (Value::Str(_), _) | (_, Value::Str(_)) => {
                return text(left.to_text()? + &right.to_text()?);
            }
            _ => {
                let (a, b) = numbers()?;
                Value::Num(a + b)
            }
        },
        Op::Subtraction => numbers().map(|(a, b)| Value::Num(a - b))?,
        Op::Multiplication => numbers().map(|(a, b)| Value::Num(a * b))?,
        Op::Division => numbers().map(|(a, b)| Value::Num(a / b))?,
        Op::Remainder => numbers().map(|(a, b)| Value::Num(a % b))?,
        Op::StrictEquality => Value::Bool(left.strictly_equals(right)?),
        Op::StrictInequality => Value::Bool(!left.strictly_equals(right)?),
        Op::Equality | Op::Inequality => {
            let equal = if left.nullish() || right.nullish() {
                left.nullish() && right.nullish()
            } else if left.kind() == right.kind() {
                left.strictly_equals(right)?
            } else {
                return None;
            };
            Value::Bool(equal == (operator == Op::Equality))
        }
        Op::LessThan => order(|a, b| a < b, |a, b| a < b)?,
        Op::LessEqualThan => order(|a, b| a <= b, |a, b| a <= b)?,
        Op::GreaterThan => order(|a, b| a > b, |a, b| a > b)?,
        Op::GreaterEqualThan => order(|a, b| a >= b, |a, b| a >= b)?,
        _ => return None,
    })
}

/// The names a statement list declares, each unread until it runs, except
/// functions, which are ready from the start.
pub(super) fn declared_names<'a>(statements: &'a [Statement<'a>]) -> Vec<(&'a str, Binding<'a>)> {
    let mut names = Vec::new();
    for statement in statements {
        match statement {
            Statement::ExportNamedDeclaration(export) => {
                if let Some(declaration) = &export.declaration {
                    declaration_names(declaration, &mut names);
                }
            }
            Statement::ExportDefaultDeclaration(export) => {
                if let ExportDefaultDeclarationKind::FunctionDeclaration(function) =
                    &export.declaration
                {
                    function_name(function, &mut names);
                }
            }
            Statement::ImportDeclaration(import) => {
                for specifier in import.specifiers.iter().flatten() {
                    names.push((specifier.local().name.as_str(), Binding::Unread));
                }
            }
            statement => {
                if let Some(declaration) = statement.as_declaration() {
                    declaration_names(declaration, &mut names);
                }
            }
        }
    }
    names
}

fn function_name<'a>(function: &'a Function<'a>, names: &mut Vec<(&'a str, Binding<'a>)>) {
    // An overload signature has no body.
    if let (Some(name), Some(_)) = (&function.id, &function.body) {
        names.push((name.name.as_str(), Binding::Function(function)));
    }
}

fn declaration_names<'a>(
    declaration: &'a Declaration<'a>,
    names: &mut Vec<(&'a str, Binding<'a>)>,
) {
    match declaration {
        Declaration::FunctionDeclaration(function) => function_name(function, names),
        Declaration::VariableDeclaration(variables) => {
            for declarator in &variables.declarations {
                let whole = matches!(declarator.id, BindingPattern::BindingIdentifier(_));
                for name in declarator.id.get_binding_identifiers() {
                    let binding = match &declarator.init {
                        Some(init) if whole && !variables.kind.is_var() => Binding::Pending(init),
                        _ => Binding::Unread,
                    };
                    names.push((name.name.as_str(), binding));
                }
            }
        }
        Declaration::ClassDeclaration(class) => {
            if let Some(name) = &class.id {
                names.push((name.name.as_str(), Binding::Unread));
            }
        }
        Declaration::TSEnumDeclaration(declared) => {
            names.push((declared.id.name.as_str(), Binding::Unread));
        }
        _ => {}
    }
}
