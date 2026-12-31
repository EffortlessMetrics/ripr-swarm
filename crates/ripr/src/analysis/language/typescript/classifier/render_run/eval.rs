//! Expressions and statements of the bounded render run.

use super::Machine;
use super::names::TextPattern;
use super::react::{Element, ElementKind};
use super::value::*;
use oxc_ast::ast::*;
use oxc_span::GetSpan;
use std::cell::RefCell;
use std::rc::Rc;

/// What a statement did to the function that runs it.
pub(super) enum Flow<'a> {
    Break,
    Next,
    Return(Val<'a>),
}

/// The receiver of an optional chain that ended on `null` or `undefined`.
enum Link<'a> {
    Value(Val<'a>),
    Cut,
}

fn is_async(value: &Val<'_>) -> bool {
    matches!(value, Val::Fun(function)
        if matches!(function.as_ref(), Fun::Closure(closure) if closure.is_async))
}

impl<'a> Machine<'a> {
    pub(super) fn eval(
        &mut self,
        expression: &'a Expression<'a>,
        scope: &Scope<'a>,
    ) -> Run<Val<'a>> {
        self.step()?;
        Ok(match expression {
            Expression::BooleanLiteral(literal) => Val::Bool(literal.value),
            Expression::NullLiteral(_) => Val::Null,
            Expression::NumericLiteral(literal) => Val::Num(literal.value),
            Expression::StringLiteral(literal) => text(literal.value.as_str()),
            Expression::RegExpLiteral(literal) => Val::Regex(TextPattern::read(
                literal.regex.pattern.text.as_str(),
                &literal.regex.flags.to_string(),
            )?),
            Expression::TemplateLiteral(template) => {
                let mut out = String::new();
                for (index, quasi) in template.quasis.iter().enumerate() {
                    let Some(cooked) = quasi.value.cooked.as_ref() else {
                        return unknown("template escape");
                    };
                    out.push_str(cooked.as_str());
                    if let Some(part) = template.expressions.get(index) {
                        out.push_str(&self.eval(part, scope)?.to_text()?);
                    }
                }
                text(&out)
            }
            Expression::Identifier(name) => self.read_name(name.name.as_str(), scope)?,
            Expression::ArrayExpression(array) => {
                let mut values = Vec::new();
                for element in &array.elements {
                    match element {
                        ArrayExpressionElement::SpreadElement(spread) => {
                            values.extend(self.items(&spread.argument, scope)?);
                        }
                        ArrayExpressionElement::Elision(_) => return unknown("array hole"),
                        other => match other.as_expression() {
                            Some(value) => values.push(self.eval(value, scope)?),
                            None => return unknown("array element"),
                        },
                    }
                }
                list(values)
            }
            Expression::NewExpression(made) => self.new_collection(made, scope)?,
            Expression::ObjectExpression(literal) => {
                let built = Object {
                    fields: RefCell::new(Vec::new()),
                    open: false,
                };
                for property in &literal.properties {
                    match property {
                        ObjectPropertyKind::SpreadProperty(spread) => {
                            match self.eval(&spread.argument, scope)? {
                                Val::Obj(from) if !from.open => {
                                    for (name, value) in from.fields.borrow().iter() {
                                        built.set(name, value.clone());
                                    }
                                }
                                Val::Undefined | Val::Null => {}
                                _ => return unknown("object spread"),
                            }
                        }
                        ObjectPropertyKind::ObjectProperty(property) => {
                            if property.kind != PropertyKind::Init {
                                return unknown("accessor");
                            }
                            let name = self.key(&property.key, property.computed, scope)?;
                            let value = self.eval(&property.value, scope)?;
                            built.set(&name, value);
                        }
                    }
                }
                Val::Obj(Rc::new(built))
            }
            Expression::ArrowFunctionExpression(arrow) => {
                Val::Fun(Rc::new(Fun::Closure(Closure {
                    params: &arrow.params,
                    body: &arrow.body,
                    concise: arrow.expression,
                    is_async: arrow.r#async,
                    scope: Rc::clone(scope),
                })))
            }
            Expression::FunctionExpression(function) => self.function_value(function, scope)?,
            Expression::ConditionalExpression(choice) => {
                if self.eval(&choice.test, scope)?.truthy() {
                    self.eval(&choice.consequent, scope)?
                } else {
                    self.eval(&choice.alternate, scope)?
                }
            }
            Expression::LogicalExpression(logical) => {
                let left = self.eval(&logical.left, scope)?;
                let takes_right = match logical.operator {
                    LogicalOperator::And => left.truthy(),
                    LogicalOperator::Or => !left.truthy(),
                    LogicalOperator::Coalesce => left.is_nullish(),
                };
                if takes_right {
                    self.eval(&logical.right, scope)?
                } else {
                    left
                }
            }
            Expression::UnaryExpression(unary) => {
                let value = self.eval(&unary.argument, scope)?;
                match unary.operator {
                    UnaryOperator::LogicalNot => Val::Bool(!value.truthy()),
                    UnaryOperator::UnaryNegation => Val::Num(-value.to_number()?),
                    UnaryOperator::UnaryPlus => Val::Num(value.to_number()?),
                    UnaryOperator::Void => Val::Undefined,
                    UnaryOperator::Typeof => text(match value {
                        Val::Undefined => "undefined",
                        Val::Bool(_) => "boolean",
                        Val::Num(_) => "number",
                        Val::Str(_) => "string",
                        Val::Fun(_) => "function",
                        Val::Null | Val::Arr(_) | Val::Obj(_) | Val::Keyed(_) => "object",
                        _ => return unknown("typeof"),
                    }),
                    _ => return unknown("unary operator"),
                }
            }
            Expression::BinaryExpression(binary) => {
                let left = self.eval(&binary.left, scope)?;
                let right = self.eval(&binary.right, scope)?;
                binary_value(binary.operator, &left, &right)?
            }
            Expression::AssignmentExpression(assignment) => self.assignment(assignment, scope)?,
            Expression::UpdateExpression(update) => {
                let SimpleAssignmentTarget::AssignmentTargetIdentifier(name) = &update.argument
                else {
                    return unknown("update of a member");
                };
                let held = self.read_name(name.name.as_str(), scope)?.to_number()?;
                let next = match update.operator {
                    UpdateOperator::Increment => held + 1.0,
                    UpdateOperator::Decrement => held - 1.0,
                };
                self.write_local(name.name.as_str(), Val::Num(next), scope)?;
                Val::Num(if update.prefix { next } else { held })
            }
            Expression::AwaitExpression(awaited) => {
                self.awaited = Some(unwrapped(&awaited.argument).span());
                self.eval(&awaited.argument, scope)?
            }
            Expression::CallExpression(_)
            | Expression::StaticMemberExpression(_)
            | Expression::ComputedMemberExpression(_) => match self.link(expression, scope)? {
                Link::Value(value) => value,
                Link::Cut => Val::Undefined,
            },
            Expression::ChainExpression(chain) => {
                let linked = match &chain.expression {
                    ChainElement::CallExpression(call) => self.call_link(call, scope)?,
                    ChainElement::StaticMemberExpression(member) => {
                        self.static_link(member, scope)?
                    }
                    ChainElement::ComputedMemberExpression(member) => {
                        self.computed_link(member, scope)?
                    }
                    _ => return unknown("optional chain"),
                };
                match linked {
                    Link::Value(value) => value,
                    Link::Cut => Val::Undefined,
                }
            }
            Expression::JSXElement(element) => self.jsx_element(element, scope)?,
            Expression::JSXFragment(fragment) => self.jsx_fragment(fragment, scope)?,
            Expression::ParenthesizedExpression(_)
            | Expression::TSAsExpression(_)
            | Expression::TSSatisfiesExpression(_)
            | Expression::TSNonNullExpression(_)
            | Expression::TSTypeAssertion(_) => self.eval(unwrapped(expression), scope)?,
            _ => return unknown("expression"),
        })
    }

    pub(super) fn function_value(
        &self,
        function: &'a Function<'a>,
        scope: &Scope<'a>,
    ) -> Run<Val<'a>> {
        let Some(body) = function.body.as_ref().filter(|_| !function.generator) else {
            return unknown("generator or bodiless function");
        };
        Ok(Val::Fun(Rc::new(Fun::Closure(Closure {
            params: &function.params,
            body,
            concise: false,
            is_async: function.r#async,
            scope: Rc::clone(scope),
        }))))
    }

    fn items(&mut self, expression: &'a Expression<'a>, scope: &Scope<'a>) -> Run<Vec<Val<'a>>> {
        match self.eval(expression, scope)? {
            Val::Arr(values) => Ok(values.borrow().clone()),
            Val::Keyed(held) => Ok(held.items()),
            _ => unknown("spread of a non-array"),
        }
    }

    fn key(&mut self, key: &'a PropertyKey<'a>, computed: bool, scope: &Scope<'a>) -> Run<Rc<str>> {
        match key {
            PropertyKey::StaticIdentifier(name) => Ok(Rc::from(name.name.as_str())),
            PropertyKey::StringLiteral(name) => Ok(Rc::from(name.value.as_str())),
            other => match other.as_expression().filter(|_| computed) {
                Some(name) => self.eval(name, scope)?.to_text(),
                None => unknown("property key"),
            },
        }
    }

    fn link(&mut self, expression: &'a Expression<'a>, scope: &Scope<'a>) -> Run<Link<'a>> {
        match expression {
            Expression::CallExpression(call) => self.call_link(call, scope),
            Expression::StaticMemberExpression(member) => self.static_link(member, scope),
            Expression::ComputedMemberExpression(member) => self.computed_link(member, scope),
            other => Ok(Link::Value(self.eval(other, scope)?)),
        }
    }

    fn assignment(
        &mut self,
        assignment: &'a AssignmentExpression<'a>,
        scope: &Scope<'a>,
    ) -> Run<Val<'a>> {
        match &assignment.left {
            AssignmentTarget::AssignmentTargetIdentifier(name) => {
                let name = name.name.as_str();
                let right = self.eval(&assignment.right, scope)?;
                let value = match assignment.operator {
                    AssignmentOperator::Assign => right,
                    operator => {
                        let Some(operator) = operator.to_binary_operator() else {
                            return unknown("logical assignment");
                        };
                        let held = self.read_name(name, scope)?;
                        binary_value(operator, &held, &right)?
                    }
                };
                self.write_local(name, value.clone(), scope)?;
                Ok(value)
            }
            AssignmentTarget::StaticMemberExpression(member)
                if assignment.operator == AssignmentOperator::Assign =>
            {
                let target = self.eval(&member.object, scope)?;
                let value = self.eval(&assignment.right, scope)?;
                match target {
                    // A ref: `box.current = value`.
                    Val::Obj(held) if !held.open && !self.rendering => {
                        held.set(member.property.name.as_str(), value.clone());
                        Ok(value)
                    }
                    _ => unknown("write to a member"),
                }
            }
            _ => unknown("assignment target"),
        }
    }

    fn write_local(&mut self, name: &str, value: Val<'a>, scope: &Scope<'a>) -> Run<()> {
        if self.rendering && !self.made_by_this_render(name, scope) {
            return unknown("write that counts renders");
        }
        if scope.assign(name, value) {
            Ok(())
        } else {
            unknown("write to a module variable")
        }
    }

    /// Whether the variable belongs to the render in progress. One from outside,
    /// such as `renders++` in a test, would tell how often React renders.
    fn made_by_this_render(&self, name: &str, scope: &Scope<'a>) -> bool {
        let mut at = Some(scope);
        while let Some(held) = at {
            if held.names.borrow().iter().any(|(bound, _)| *bound == name) {
                return self
                    .scopes
                    .iter()
                    .skip(self.scopes_before_render)
                    .rev()
                    .any(|made| Rc::ptr_eq(made, held));
            }
            at = held.parent.as_ref();
        }
        false
    }

    fn static_link(
        &mut self,
        member: &'a StaticMemberExpression<'a>,
        scope: &Scope<'a>,
    ) -> Run<Link<'a>> {
        let Link::Value(object) = self.link(&member.object, scope)? else {
            return Ok(Link::Cut);
        };
        if member.optional && object.is_nullish() {
            return Ok(Link::Cut);
        }
        self.member(&object, member.property.name.as_str())
            .map(Link::Value)
    }

    fn computed_link(
        &mut self,
        member: &'a ComputedMemberExpression<'a>,
        scope: &Scope<'a>,
    ) -> Run<Link<'a>> {
        let Link::Value(object) = self.link(&member.object, scope)? else {
            return Ok(Link::Cut);
        };
        if member.optional && object.is_nullish() {
            return Ok(Link::Cut);
        }
        let key = self.eval(&member.expression, scope)?;
        if let (Val::Arr(values), Val::Num(at)) = (&object, &key) {
            let found = values
                .borrow()
                .iter()
                .enumerate()
                .find(|(index, _)| same_number(*index as f64, *at))
                .map(|(_, value)| value.clone());
            return Ok(Link::Value(found.unwrap_or(Val::Undefined)));
        }
        if let (Val::Str(held), Val::Num(at)) = (&object, &key) {
            if !held.is_ascii() {
                return unknown("index into non-ASCII text");
            }
            let found = held
                .char_indices()
                .find(|(index, _)| same_number(*index as f64, *at))
                .map(|(_, ch)| text(ch.encode_utf8(&mut [0; 4])));
            return Ok(Link::Value(found.unwrap_or(Val::Undefined)));
        }
        let name = key.to_text()?;
        self.member(&object, &name).map(Link::Value)
    }

    fn call_link(&mut self, call: &'a CallExpression<'a>, scope: &Scope<'a>) -> Run<Link<'a>> {
        let Link::Value(callee) = self.link(unwrapped(&call.callee), scope)? else {
            return Ok(Link::Cut);
        };
        if call.optional && callee.is_nullish() {
            return Ok(Link::Cut);
        }
        let mut arguments = Vec::new();
        for argument in &call.arguments {
            match argument {
                Argument::SpreadElement(spread) => {
                    arguments.extend(self.items(&spread.argument, scope)?);
                }
                other => match other.as_expression() {
                    Some(value) => arguments.push(self.eval(value, scope)?),
                    None => return unknown("argument"),
                },
            }
        }
        self.awaiting = self.awaited == Some(call.span);
        self.call(&callee, arguments).map(Link::Value)
    }

    pub(super) fn call(&mut self, callee: &Val<'a>, arguments: Vec<Val<'a>>) -> Run<Val<'a>> {
        self.step()?;
        let awaiting = std::mem::take(&mut self.awaiting);
        let Val::Fun(function) = callee else {
            return unknown("call of a value that is not a function");
        };
        match function.as_ref() {
            Fun::Closure(closure) => {
                if closure.is_async && !self.entering_test {
                    return unknown("async function");
                }
                self.entering_test = false;
                self.run_closure(closure, arguments)
            }
            Fun::Update {
                instance,
                slot,
                reducer,
            } => self.update_state(instance, *slot, reducer.as_ref(), arguments),
            Fun::Mock(mock) => {
                if self.rendering {
                    mock.in_render.set(true);
                }
                if mock.outside && mock.result.borrow().is_none() && self.changes_mock_results {
                    return unknown("mock result set by another test");
                }
                if mock.outside {
                    self.asked_file_mock = true;
                    // Another test may have left a queued result behind, which
                    // `clearAllMocks` keeps.
                    let test = self.modules.first().map_or("", |module| module.source);
                    if ["ValueOnce", "ImplementationOnce"]
                        .iter()
                        .any(|queued| test.contains(queued))
                    {
                        return unknown("mock result used once");
                    }
                }
                mock.calls.borrow_mut().push(arguments.clone());
                let answer = mock.result.borrow().clone();
                match (answer, &mock.body) {
                    (Some(Answer::Value(value)), _) => Ok(value),
                    (Some(Answer::Call(body)), _) => self.call(&body, arguments),
                    (None, Some(body)) => self.call(&body.clone(), arguments),
                    (None, None) => Ok(Val::Undefined),
                }
            }
            Fun::Native("act") if !awaiting && arguments.iter().any(is_async) => {
                unknown("asynchronous act not awaited")
            }
            Fun::Native(name) => self.native_call(name, arguments),
            // A user action that is not awaited has not happened yet.
            Fun::Method(Val::Host("userEvent"), name) if name.as_ref() != "setup" && !awaiting => {
                unknown("user action not awaited")
            }
            // A `findBy` query that is not awaited is a promise.
            Fun::Method(_, name)
                if (name.starts_with("findBy") || name.starts_with("findAllBy")) && !awaiting =>
            {
                unknown("query not awaited")
            }
            Fun::Method(receiver, name) => {
                let receiver = receiver.clone();
                self.method_call(&receiver, name, arguments)
            }
            Fun::Matcher(value, negated, name) => {
                let value = value.clone();
                self.matcher(&value, *negated, name, &arguments)
            }
        }
    }

    fn run_closure(&mut self, closure: &Closure<'a>, arguments: Vec<Val<'a>>) -> Run<Val<'a>> {
        self.depth += 1;
        if self.depth > super::MAX_CALL_DEPTH {
            return unknown("call depth");
        }
        let scope = self.child_scope(&closure.scope);
        if closure.params.rest.is_some() {
            return unknown("rest parameter");
        }
        let mut arguments = arguments.into_iter();
        for parameter in &closure.params.items {
            let mut value = arguments.next().unwrap_or(Val::Undefined);
            if let (Val::Undefined, Some(default)) = (&value, &parameter.initializer) {
                value = self.eval(default, &scope)?;
            }
            self.bind(&parameter.pattern, value, &scope)?;
        }
        let result = if closure.concise {
            match closure.body.statements.first() {
                Some(Statement::ExpressionStatement(statement)) => {
                    self.eval(&statement.expression, &scope)?
                }
                _ => return unknown("concise arrow"),
            }
        } else {
            match self.block(&closure.body.statements, &scope)? {
                Flow::Return(value) => value,
                _ => Val::Undefined,
            }
        };
        self.depth -= 1;
        Ok(result)
    }

    pub(super) fn bind(
        &mut self,
        pattern: &'a BindingPattern<'a>,
        value: Val<'a>,
        scope: &Scope<'a>,
    ) -> Run<()> {
        match pattern {
            BindingPattern::BindingIdentifier(name) => {
                scope.declare(name.name.as_str(), value);
                Ok(())
            }
            BindingPattern::AssignmentPattern(assignment) => {
                let value = if matches!(value, Val::Undefined) {
                    self.eval(&assignment.right, scope)?
                } else {
                    value
                };
                self.bind(&assignment.left, value, scope)
            }
            BindingPattern::ObjectPattern(object_pattern) => {
                let mut taken = Vec::new();
                for property in &object_pattern.properties {
                    let name = self.key(&property.key, property.computed, scope)?;
                    let field = self.member(&value, &name)?;
                    taken.push(name);
                    self.bind(&property.value, field, scope)?;
                }
                if let Some(rest) = &object_pattern.rest {
                    let Val::Obj(from) = &value else {
                        return unknown("rest of a non-object");
                    };
                    if from.open {
                        return unknown("rest of a runtime object");
                    }
                    let left: Vec<_> = from
                        .fields
                        .borrow()
                        .iter()
                        .filter(|(name, _)| !taken.contains(name))
                        .cloned()
                        .collect();
                    let left = Val::Obj(Rc::new(Object {
                        fields: RefCell::new(left),
                        open: false,
                    }));
                    self.bind(&rest.argument, left, scope)?;
                }
                Ok(())
            }
            BindingPattern::ArrayPattern(array) => {
                let Val::Arr(values) = value else {
                    return unknown("array pattern on a non-array");
                };
                let values = values.borrow().clone();
                for (index, element) in array.elements.iter().enumerate() {
                    if let Some(element) = element {
                        let value = values.get(index).cloned().unwrap_or(Val::Undefined);
                        self.bind(element, value, scope)?;
                    }
                }
                if let Some(rest) = &array.rest {
                    let left = values.into_iter().skip(array.elements.len()).collect();
                    self.bind(&rest.argument, list(left), scope)?;
                }
                Ok(())
            }
        }
    }

    pub(super) fn block(
        &mut self,
        statements: &'a [Statement<'a>],
        scope: &Scope<'a>,
    ) -> Run<Flow<'a>> {
        for statement in statements {
            if let Statement::FunctionDeclaration(function) = statement
                && let Some(name) = &function.id
            {
                let value = self.function_value(function, scope)?;
                scope.declare(name.name.as_str(), value);
            }
        }
        for statement in statements {
            match self.statement(statement, scope) {
                Ok(Flow::Next) => {}
                Err(Stop::Thrown) => {
                    if scope.module == 0 {
                        self.failed.get_or_insert(statement.span());
                    }
                    return Err(Stop::Thrown);
                }
                stopped => return stopped,
            }
        }
        Ok(Flow::Next)
    }

    fn statement(&mut self, statement: &'a Statement<'a>, scope: &Scope<'a>) -> Run<Flow<'a>> {
        self.step()?;
        match statement {
            Statement::ExpressionStatement(expression) => {
                self.eval(&expression.expression, scope)?;
            }
            Statement::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    let value = match &declarator.init {
                        Some(init) => self.eval(init, scope)?,
                        None => Val::Undefined,
                    };
                    self.bind(&declarator.id, value, scope)?;
                }
            }
            Statement::ReturnStatement(result) => {
                let value = match &result.argument {
                    Some(value) => self.eval(value, scope)?,
                    None => Val::Undefined,
                };
                return Ok(Flow::Return(value));
            }
            Statement::IfStatement(branch) => {
                if self.eval(&branch.test, scope)?.truthy() {
                    return self.statement(&branch.consequent, scope);
                }
                if let Some(other) = &branch.alternate {
                    return self.statement(other, scope);
                }
            }
            Statement::BlockStatement(block) => {
                let scope = self.child_scope(scope);
                return self.block(&block.body, &scope);
            }
            Statement::FunctionDeclaration(_)
            | Statement::EmptyStatement(_)
            | Statement::TSTypeAliasDeclaration(_)
            | Statement::TSInterfaceDeclaration(_) => {}
            Statement::SwitchStatement(switch) => {
                let subject = self.eval(&switch.discriminant, scope)?;
                let scope = self.child_scope(scope);
                let mut entered = None;
                for (index, case) in switch.cases.iter().enumerate() {
                    if let Some(test) = &case.test
                        && self.eval(test, &scope)?.strictly_equals(&subject)
                    {
                        entered = Some(index);
                        break;
                    }
                }
                let entered =
                    entered.or_else(|| switch.cases.iter().position(|case| case.test.is_none()));
                for case in switch.cases.iter().skip(entered.unwrap_or(usize::MAX)) {
                    match self.block(&case.consequent, &scope)? {
                        Flow::Next => {}
                        Flow::Break => break,
                        returned => return Ok(returned),
                    }
                }
            }
            Statement::BreakStatement(stop) if stop.label.is_none() => return Ok(Flow::Break),
            Statement::ForOfStatement(each) if !each.r#await => {
                let ForStatementLeft::VariableDeclaration(declaration) = &each.left else {
                    return unknown("loop target");
                };
                let Some(declarator) = declaration.declarations.first() else {
                    return unknown("loop target");
                };
                for value in self.items(&each.right, scope)? {
                    let scope = self.child_scope(scope);
                    self.bind(&declarator.id, value, &scope)?;
                    match self.statement(&each.body, &scope)? {
                        Flow::Next => {}
                        Flow::Break => break,
                        returned => return Ok(returned),
                    }
                }
            }
            _ => return unknown("statement"),
        }
        Ok(Flow::Next)
    }

    fn jsx_element(&mut self, element: &'a JSXElement<'a>, scope: &Scope<'a>) -> Run<Val<'a>> {
        let opening = &element.opening_element;
        let kind = match &opening.name {
            JSXElementName::Identifier(tag) => ElementKind::Tag(tag.name.as_str()),
            JSXElementName::IdentifierReference(name) => {
                let named = self.read_name(name.name.as_str(), scope)?;
                self.component_kind(named)?
            }
            JSXElementName::MemberExpression(member) => {
                let JSXMemberExpressionObject::IdentifierReference(object) = &member.object else {
                    return unknown("element name");
                };
                let object = self.read_name(object.name.as_str(), scope)?;
                let named = self.member(&object, member.property.name.as_str())?;
                self.component_kind(named)?
            }
            _ => return unknown("element name"),
        };
        let props = Object {
            fields: RefCell::new(Vec::new()),
            open: false,
        };
        let mut key = None;
        for attribute in &opening.attributes {
            match attribute {
                JSXAttributeItem::SpreadAttribute(spread) => {
                    let Val::Obj(from) = self.eval(&spread.argument, scope)? else {
                        return unknown("props spread");
                    };
                    if from.open {
                        return unknown("props spread");
                    }
                    for (name, value) in from.fields.borrow().iter() {
                        props.set(name, value.clone());
                    }
                }
                JSXAttributeItem::Attribute(attribute) => {
                    let JSXAttributeName::Identifier(name) = &attribute.name else {
                        return unknown("attribute name");
                    };
                    let value = match &attribute.value {
                        None => Val::Bool(true),
                        Some(JSXAttributeValue::StringLiteral(value)) => {
                            if value.value.contains('&') || value.value.contains('\n') {
                                return unknown("attribute text");
                            }
                            text(value.value.as_str())
                        }
                        Some(JSXAttributeValue::ExpressionContainer(container)) => {
                            match container.expression.as_expression() {
                                Some(value) => self.eval(value, scope)?,
                                None => return unknown("empty attribute"),
                            }
                        }
                        Some(JSXAttributeValue::Element(value)) => {
                            self.jsx_element(value, scope)?
                        }
                        Some(JSXAttributeValue::Fragment(_)) => {
                            return unknown("attribute fragment");
                        }
                    };
                    match name.name.as_str() {
                        "key" => key = Some(value.to_text()?),
                        "ref" | "dangerouslySetInnerHTML" => return unknown("ref or raw HTML"),
                        name => props.set(name, value),
                    }
                }
            }
        }
        let children = self.jsx_children(&element.children, scope)?;
        for (name, value) in children_prop(children) {
            props.set(&name, value);
        }
        Ok(Val::Element(Rc::new(Element {
            kind,
            key,
            props: props.fields.into_inner(),
        })))
    }

    fn jsx_fragment(&mut self, fragment: &'a JSXFragment<'a>, scope: &Scope<'a>) -> Run<Val<'a>> {
        let children = self.jsx_children(&fragment.children, scope)?;
        Ok(Val::Element(Rc::new(Element {
            kind: ElementKind::Fragment,
            key: None,
            props: children_prop(children),
        })))
    }

    fn jsx_children(
        &mut self,
        children: &'a [JSXChild<'a>],
        scope: &Scope<'a>,
    ) -> Run<Vec<Val<'a>>> {
        let mut values = Vec::new();
        for child in children {
            match child {
                JSXChild::Text(part) => {
                    let raw = part.span().source_text(self.module_source(scope));
                    if raw.contains('&') {
                        return unknown("character reference");
                    }
                    if let Some(line) = jsx_text(raw) {
                        values.push(text(&line));
                    }
                }
                JSXChild::Element(element) => values.push(self.jsx_element(element, scope)?),
                JSXChild::Fragment(fragment) => values.push(self.jsx_fragment(fragment, scope)?),
                JSXChild::ExpressionContainer(container) => {
                    if let Some(value) = container.expression.as_expression() {
                        values.push(self.eval(value, scope)?);
                    }
                }
                JSXChild::Spread(_) => return unknown("spread child"),
            }
        }
        Ok(values)
    }
}

fn children_prop(mut children: Vec<Val<'_>>) -> Vec<(Rc<str>, Val<'_>)> {
    let value = match children.len() {
        0 => return Vec::new(),
        1 => children.remove(0),
        _ => list(children),
    };
    vec![(Rc::from("children"), value)]
}

/// JSX text as React receives it: lines trimmed and joined by one space, a
/// text of only line breaks and spaces dropped.
fn jsx_text(raw: &str) -> Option<String> {
    let lines: Vec<&str> = raw.split('\n').collect();
    let last = lines.len().saturating_sub(1);
    let mut kept = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let mut line = line.trim_end_matches('\r');
        if index != 0 {
            line = line.trim_start_matches([' ', '\t']);
        }
        if index != last {
            line = line.trim_end_matches([' ', '\t']);
        }
        if !line.is_empty() {
            kept.push(line);
        }
    }
    (!kept.is_empty()).then(|| kept.join(" "))
}

pub(super) fn binary_value<'a>(
    operator: BinaryOperator,
    left: &Val<'a>,
    right: &Val<'a>,
) -> Run<Val<'a>> {
    use BinaryOperator as Op;
    let numbers = || Ok((left.to_number()?, right.to_number()?));
    Ok(match operator {
        Op::StrictEquality => Val::Bool(left.strictly_equals(right)),
        Op::StrictInequality => Val::Bool(!left.strictly_equals(right)),
        Op::Equality | Op::Inequality => {
            let equal = if left.is_nullish() || right.is_nullish() {
                left.is_nullish() && right.is_nullish()
            } else if std::mem::discriminant(left) == std::mem::discriminant(right) {
                left.strictly_equals(right)
            } else {
                return unknown("loose equality across types");
            };
            Val::Bool(equal == (operator == Op::Equality))
        }
        Op::Addition => match (left, right) {
            (Val::Num(a), Val::Num(b)) => Val::Num(a + b),
            (Val::Str(_), _) | (_, Val::Str(_)) => {
                text(&format!("{}{}", left.to_text()?, right.to_text()?))
            }
            _ => return unknown("addition"),
        },
        Op::LessThan | Op::LessEqualThan | Op::GreaterThan | Op::GreaterEqualThan => {
            let order = match (left, right) {
                (Val::Str(a), Val::Str(b)) if a.is_ascii() && b.is_ascii() => Some(a.cmp(b)),
                (Val::Str(_), Val::Str(_)) => return unknown("order of non-ASCII text"),
                _ => {
                    let (a, b) = numbers()?;
                    a.partial_cmp(&b)
                }
            };
            Val::Bool(order.is_some_and(|order| match operator {
                Op::LessThan => order.is_lt(),
                Op::LessEqualThan => order.is_le(),
                Op::GreaterThan => order.is_gt(),
                _ => order.is_ge(),
            }))
        }
        Op::Subtraction => numbers().map(|(a, b)| Val::Num(a - b))?,
        Op::Multiplication => numbers().map(|(a, b)| Val::Num(a * b))?,
        Op::Division => numbers().map(|(a, b)| Val::Num(a / b))?,
        Op::Remainder => numbers().map(|(a, b)| Val::Num(a % b))?,
        _ => return unknown("binary operator"),
    })
}
