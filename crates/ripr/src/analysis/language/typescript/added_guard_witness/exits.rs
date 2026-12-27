//! What one version of a function can return for one call (#12459).
//!
//! The reader does not run the function. It binds the parameters the call
//! writes as literals, follows the top-level branches those values decide,
//! and collects every `return` that is left. Whether a collected value can be
//! the asserted literal is then a question about each expression on its own,
//! so loops, regular expressions and calls elsewhere in the body need no
//! reading: `return protocol + input.slice(match[0].length)` starts with
//! `https://` whatever `match` holds.
//!
//! Every answer is one-sided. [`Reader::never_gives`] says `true` only when
//! the expression cannot have the value; anything unread says `false`.

use super::super::literal_eval::{Val, evaluate};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;
use std::collections::BTreeMap;

const MAX_DEPTH: usize = 24;

/// The longest text kept for a name: `const b = a + a;` repeated doubles it.
const MAX_TEXT: usize = 4096;

/// A value a literal can spell.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Known {
    Val(Val),
    Null,
    Undefined,
}

impl Known {
    fn truthy(&self) -> Option<bool> {
        match self {
            Known::Val(Val::Bool(flag)) => Some(*flag),
            Known::Val(Val::Num(number)) => Some(*number != 0.0 && !number.is_nan()),
            Known::Val(Val::Str(text)) => Some(!text.is_empty()),
            Known::Val(Val::Arr(_)) => None,
            Known::Null | Known::Undefined => Some(false),
        }
    }

    /// `Object.is`: what `toBe` compares, so `-0` is not `0`.
    pub(super) fn is_same(&self, other: &Known) -> bool {
        match (self, other) {
            (Known::Val(Val::Num(a)), Known::Val(Val::Num(b))) => a.to_bits() == b.to_bits(),
            (a, b) => a == b,
        }
    }

    fn is_nullish(&self) -> bool {
        matches!(self, Known::Null | Known::Undefined)
    }

    /// Whether a strict matcher could take one for the other. The two zeros
    /// count as one value, because `===` does not tell them apart.
    pub(super) fn may_equal(&self, other: &Known) -> bool {
        match (self, other) {
            (Known::Val(Val::Num(a)), Known::Val(Val::Num(b))) => {
                (a - b).abs() == 0.0 || (a.is_nan() && b.is_nan())
            }
            (Known::Val(Val::Arr(_)), _) | (_, Known::Val(Val::Arr(_))) => true,
            (a, b) => a == b,
        }
    }
}

/// The value of a scalar literal, `null` or `undefined`; `None` for any other
/// expression. A `\u` escape is refused: it can spell half a character.
pub(super) fn literal(expression: &Expression<'_>, source: &str) -> Option<Known> {
    let expression = expression.without_parentheses();
    if expression.span().source_text(source).contains("\\u") {
        return None;
    }
    let scalar = match expression {
        Expression::NullLiteral(_) => return Some(Known::Null),
        Expression::Identifier(name) => {
            return (name.name == "undefined").then_some(Known::Undefined);
        }
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_) => true,
        Expression::TemplateLiteral(template) => template.expressions.is_empty(),
        Expression::UnaryExpression(unary) => {
            unary.operator == UnaryOperator::UnaryNegation
                && matches!(unary.argument, Expression::NumericLiteral(_))
        }
        _ => false,
    };
    scalar
        .then(|| evaluate(expression, &Vec::new(), 0))
        .flatten()
        .map(Known::Val)
}

/// A plain function of the module's top level.
#[derive(Clone, Copy)]
enum Plain<'b, 'a> {
    Function(&'b Function<'a>),
    Arrow(&'b ArrowFunctionExpression<'a>),
}

/// The one function named `name` at the top level of `program`.
fn plain_function<'b, 'a>(program: &'b Program<'a>, name: &str) -> Option<Plain<'b, 'a>> {
    fn of_initializer<'b, 'a>(initializer: &'b Expression<'a>) -> Option<Plain<'b, 'a>> {
        match initializer.get_inner_expression() {
            Expression::ArrowFunctionExpression(arrow) => Some(Plain::Arrow(arrow)),
            Expression::FunctionExpression(function) => Some(Plain::Function(function)),
            _ => None,
        }
    }
    let mut found = None;
    let mut declared = 0usize;
    let mut take = |function: Option<Plain<'b, 'a>>| {
        declared += 1;
        found = function;
    };
    let mut function = |function: &'b Function<'a>| {
        // An overload signature has no body and declares nothing of its own.
        if function.body.is_some() && function.id.as_ref().is_some_and(|id| id.name == name) {
            take(Some(Plain::Function(function)));
        }
    };
    let mut variables: Vec<&'b VariableDeclaration<'a>> = Vec::new();
    for statement in &program.body {
        match statement {
            Statement::FunctionDeclaration(declaration) => function(declaration),
            Statement::VariableDeclaration(declaration) => variables.push(declaration),
            // `export { other as name }`: the callers get another function.
            Statement::ExportNamedDeclaration(export)
                if export.specifiers.iter().any(|specifier| {
                    specifier.exported.name() == name
                        && (export.source.is_some() || specifier.local.name() != name)
                }) =>
            {
                return None;
            }
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(Declaration::FunctionDeclaration(declaration)) => function(declaration),
                Some(Declaration::VariableDeclaration(declaration)) => variables.push(declaration),
                _ => {}
            },
            Statement::ExportDefaultDeclaration(export) => {
                if let ExportDefaultDeclarationKind::FunctionDeclaration(declaration) =
                    &export.declaration
                {
                    function(declaration);
                }
            }
            _ => {}
        }
    }
    for declaration in variables {
        for declarator in &declaration.declarations {
            if matches!(&declarator.id, BindingPattern::BindingIdentifier(id) if id.name == name) {
                take(
                    declarator
                        .init
                        .as_ref()
                        .filter(|_| declaration.kind == VariableDeclarationKind::Const)
                        .and_then(of_initializer),
                );
            }
        }
    }
    (declared == 1).then_some(found).flatten()
}

/// Whether the module gives `name` another value after its declaration.
pub(super) fn is_reassigned(program: &Program<'_>, name: &str) -> bool {
    let mut names = Names::default();
    names.visit_program(program);
    names.written.iter().any(|write| write.name == name)
}

/// Whether the source binds `undefined`, so that the name may hold a value.
pub(super) fn binds_undefined(program: &Program<'_>) -> bool {
    let mut names = Names::default();
    names.visit_program(program);
    names.bound.contains_key("undefined")
}

/// The value of the constant `name`, when `statements` declare it with a
/// literal and nothing else in `program` binds the name.
pub(super) fn constant(
    program: &Program<'_>,
    statements: &[Statement<'_>],
    name: &str,
) -> Option<Known> {
    let mut names = Names::default();
    names.visit_program(program);
    if names.opaque || names.bound.get(name) != Some(&1) {
        return None;
    }
    statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::VariableDeclaration(declaration)
                if declaration.kind == VariableDeclarationKind::Const =>
            {
                Some(&declaration.declarations)
            }
            _ => None,
        })
        .flatten()
        .find(|declarator| {
            matches!(&declarator.id, BindingPattern::BindingIdentifier(id) if id.name == name)
        })
        .and_then(|declarator| {
            let initializer = declarator.init.as_ref()?.get_inner_expression();
            literal(initializer, program.source_text)
        })
}

/// How often each name is bound in a function, the names it writes, and
/// whether it uses something that can change a parameter unseen.
#[derive(Default)]
struct Names {
    bound: BTreeMap<String, usize>,
    written: Vec<Write>,
    opaque: bool,
    /// How many functions inside the function hold the place being read.
    nested: usize,
}

struct Write {
    name: String,
    at: u32,
    /// Written by a function inside, which can run at any time.
    nested: bool,
}

impl Names {
    fn write(&mut self, name: &str, at: u32) {
        self.written.push(Write {
            name: name.to_string(),
            at,
            nested: self.nested > 0,
        });
    }
}

impl<'a> Visit<'a> for Names {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        *self.bound.entry(id.name.to_string()).or_default() += 1;
    }
    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        let mut root = target.get_identifier_name();
        if let Some(inner) = target.get_expression() {
            root = match inner.get_inner_expression() {
                Expression::Identifier(id) => Some(id.name.as_str()),
                _ => root,
            };
        }
        if let Some(name) = root {
            self.write(name, target.span().start);
        }
        walk::walk_simple_assignment_target(self, target);
    }
    fn visit_assignment_target_property_identifier(
        &mut self,
        target: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.write(target.binding.name.as_str(), target.span.start);
        walk::walk_assignment_target_property_identifier(self, target);
    }
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.opaque |= matches!(id.name.as_str(), "arguments" | "eval");
    }
    fn visit_with_statement(&mut self, _: &WithStatement<'a>) {
        self.opaque = true;
    }
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.nested += 1;
        walk::walk_function(self, function, flags);
        self.nested -= 1;
    }
    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.nested += 1;
        walk::walk_arrow_function_expression(self, arrow);
        self.nested -= 1;
    }
    fn visit_class(&mut self, class: &Class<'a>) {
        self.nested += 1;
        walk::walk_class(self, class);
        self.nested -= 1;
    }
}

/// One way out of the function that the call can reach.
enum Exit<'b, 'a> {
    /// `return <expression>`.
    Gives(&'b Expression<'a>),
    /// `return;`, or the end of the body.
    GivesUndefined,
    /// A `throw`, which gives no value.
    Throws,
}

#[derive(Clone, Copy, PartialEq)]
enum Flow {
    Ended,
    Continues,
}

/// The statement lists inside a loop, `switch`, `try` or labeled statement.
/// Any other statement holds no `return` of this function.
pub(super) fn parts<'b, 'a>(statement: &'b Statement<'a>) -> Vec<&'b [Statement<'a>]> {
    use std::slice::from_ref;
    match statement {
        Statement::ForStatement(each) => vec![from_ref(&each.body)],
        Statement::ForInStatement(each) => vec![from_ref(&each.body)],
        Statement::ForOfStatement(each) => vec![from_ref(&each.body)],
        Statement::WhileStatement(each) => vec![from_ref(&each.body)],
        Statement::DoWhileStatement(each) => vec![from_ref(&each.body)],
        Statement::LabeledStatement(labeled) => vec![from_ref(&labeled.body)],
        Statement::SwitchStatement(switch) => switch
            .cases
            .iter()
            .map(|case| case.consequent.as_slice())
            .collect(),
        Statement::TryStatement(attempt) => [
            Some(&attempt.block),
            attempt.handler.as_ref().map(|handler| &handler.body),
            attempt.finalizer.as_ref(),
        ]
        .into_iter()
        .flatten()
        .map(|block| block.body.as_slice())
        .collect(),
        _ => Vec::new(),
    }
}

/// One version of the function, with the values of one call.
pub(super) struct Reader<'b, 'a> {
    source: &'b str,
    params: Vec<&'b FormalParameter<'a>>,
    body: &'b FunctionBody<'a>,
    /// `true` for an arrow whose body is one expression.
    expression_body: bool,
    names: Names,
    /// Where the reading stops: a later write changes nothing before it.
    until: Option<u32>,
    /// Parameters and constants with a known value.
    known: BTreeMap<String, Known>,
    /// The same, as `literal_eval` reads them.
    env: Vec<(String, Val)>,
    /// Constants of the body's own scope whose value is not known.
    locals: BTreeMap<String, &'b Expression<'a>>,
}

impl<'b, 'a> Reader<'b, 'a> {
    /// The function `name` of `program`, called with `arguments`; an argument
    /// that is `None` is written in a way the reader does not know. With
    /// `until`, the values hold only before that offset of the source.
    pub(super) fn new(
        program: &'b Program<'a>,
        name: &str,
        arguments: &[Option<Known>],
        until: Option<u32>,
    ) -> Option<Self> {
        let source = program.source_text;
        let mut names = Names::default();
        let (params, body, expression_body, span) = match plain_function(program, name)? {
            Plain::Function(function) => {
                if function.r#async || function.generator {
                    return None;
                }
                walk::walk_function(&mut names, function, ScopeFlags::Function);
                let body = function.body.as_deref()?;
                (&function.params, body, false, function.span)
            }
            Plain::Arrow(arrow) => {
                if arrow.r#async {
                    return None;
                }
                walk::walk_arrow_function_expression(&mut names, arrow);
                (&arrow.params, &*arrow.body, arrow.expression, arrow.span)
            }
        };
        if names.opaque || span.source_text(source).contains("\\u") {
            return None;
        }
        let mut reader = Self {
            source,
            params: params.items.iter().collect(),
            body,
            expression_body,
            names,
            until,
            known: BTreeMap::new(),
            env: Vec::new(),
            locals: BTreeMap::new(),
        };
        reader.bind_module_constants(program);
        reader.bind_parameters(arguments);
        reader.bind_locals();
        Some(reader)
    }

    /// A name with one binding in the function and no write that counts.
    fn is_steady(&self, name: &str) -> bool {
        self.names.bound.get(name) == Some(&1)
            && !self.names.written.iter().any(|write| {
                write.name == name
                    && (write.nested || self.until.is_none_or(|until| write.at < until))
            })
    }

    fn learn(&mut self, name: &str, value: Known) {
        if matches!(&value, Known::Val(Val::Str(text)) if text.len() > MAX_TEXT) {
            return;
        }
        if let Known::Val(value) = &value {
            self.env.push((name.to_string(), value.clone()));
        }
        self.known.insert(name.to_string(), value);
    }

    /// Module constants that hold a literal and that the function does not
    /// bind again.
    fn bind_module_constants(&mut self, program: &'b Program<'a>) {
        for statement in &program.body {
            let declaration = match statement {
                Statement::VariableDeclaration(declaration) => declaration,
                Statement::ExportNamedDeclaration(export) => match &export.declaration {
                    Some(Declaration::VariableDeclaration(declaration)) => declaration,
                    _ => continue,
                },
                _ => continue,
            };
            if declaration.kind != VariableDeclarationKind::Const {
                continue;
            }
            for declarator in &declaration.declarations {
                if let BindingPattern::BindingIdentifier(id) = &declarator.id
                    && !self.names.bound.contains_key(id.name.as_str())
                    && let Some(initializer) = &declarator.init
                    && let Some(value) = literal(initializer.get_inner_expression(), self.source)
                {
                    self.learn(id.name.as_str(), value);
                }
            }
        }
    }

    fn bind_parameters(&mut self, arguments: &[Option<Known>]) {
        for (index, parameter) in self.params.clone().into_iter().enumerate() {
            let BindingPattern::BindingIdentifier(id) = &parameter.pattern else {
                continue;
            };
            let given = match arguments.get(index) {
                Some(Some(value)) => value.clone(),
                Some(None) => continue,
                None => Known::Undefined,
            };
            let value = match (&given, &parameter.initializer) {
                (Known::Undefined, Some(default)) => literal(default, self.source),
                _ => Some(given),
            };
            if let Some(value) = value
                && self.is_steady(id.name.as_str())
            {
                self.learn(id.name.as_str(), value);
            }
        }
    }

    /// `const` declarations that are statements of the body itself, so each
    /// use of the name in the function is a use of that constant.
    fn bind_locals(&mut self) {
        for statement in &self.body.statements {
            let Statement::VariableDeclaration(declaration) = statement else {
                continue;
            };
            // A constant declared further down has no value yet.
            if declaration.kind != VariableDeclarationKind::Const
                || self
                    .until
                    .is_some_and(|until| declaration.span.start >= until)
            {
                continue;
            }
            for declarator in &declaration.declarations {
                if let BindingPattern::BindingIdentifier(id) = &declarator.id
                    && self.is_steady(id.name.as_str())
                    && let Some(initializer) = &declarator.init
                {
                    match self.value(initializer) {
                        Some(value) => self.learn(id.name.as_str(), value),
                        None => {
                            self.locals.insert(id.name.to_string(), initializer);
                        }
                    }
                }
            }
        }
    }

    /// The one-based line `offset` is on.
    fn line_of(&self, offset: u32) -> usize {
        let before = self.source.get(..offset as usize).unwrap_or_default();
        before.matches('\n').count() + 1
    }

    fn statements(&self) -> &'b [Statement<'a>] {
        &self.body.statements
    }

    /// The `if` without `else` that is a statement of the body on `line`.
    pub(super) fn guard_on(&self, line: usize) -> Option<&'b IfStatement<'a>> {
        self.statements()
            .iter()
            .find_map(|statement| match statement {
                Statement::IfStatement(guard) if self.line_of(guard.span.start) == line => {
                    Some(&**guard)
                }
                _ => None,
            })
            .filter(|guard| guard.alternate.is_none())
    }

    /// Whether the call enters the guard: `guard` is a statement of the body,
    /// nothing before it can return or throw a written error, and its
    /// condition holds.
    pub(super) fn enters(&self, guard: &IfStatement<'a>) -> bool {
        let mut before = Vec::new();
        for statement in self.statements() {
            if statement.span() == guard.span {
                return before.is_empty() && self.truth(&guard.test, 0) == Some(true);
            }
            if self.follow(statement, None, &mut before) == Flow::Ended {
                return false;
            }
        }
        false
    }

    /// The only value `branch` returns, when it surely returns.
    pub(super) fn sole_value(&self, branch: &'b Statement<'a>) -> Option<Known> {
        let mut exits = Vec::new();
        if self.follow(branch, None, &mut exits) != Flow::Ended {
            return None;
        }
        match exits.as_slice() {
            [Exit::Gives(value)] => self.value(value),
            [Exit::GivesUndefined] => Some(Known::Undefined),
            _ => None,
        }
    }

    /// Whether no exit the call can reach gives `value`, with the statement
    /// at `skip` left out.
    pub(super) fn never_returns(&self, value: &Known, skip: Option<u32>) -> bool {
        let mut exits: Vec<Exit<'b, 'a>> = Vec::new();
        if self.expression_body {
            let [Statement::ExpressionStatement(only)] = self.statements() else {
                return false;
            };
            exits.push(Exit::Gives(&only.expression));
        } else if self.follow_all(self.statements(), skip, &mut exits) == Flow::Continues {
            exits.push(Exit::GivesUndefined);
        }
        exits.into_iter().all(|exit| match exit {
            Exit::Gives(expression) => self.never_gives(expression, value, 0),
            Exit::Throws => true,
            Exit::GivesUndefined => !Known::Undefined.may_equal(value),
        })
    }

    fn follow_all(
        &self,
        statements: &'b [Statement<'a>],
        skip: Option<u32>,
        exits: &mut Vec<Exit<'b, 'a>>,
    ) -> Flow {
        for statement in statements {
            if self.follow(statement, skip, exits) == Flow::Ended {
                return Flow::Ended;
            }
        }
        Flow::Continues
    }

    /// Collects what `statement` can return, and says whether it surely ends
    /// the call. A thrown error ends it without a value.
    fn follow(
        &self,
        statement: &'b Statement<'a>,
        skip: Option<u32>,
        exits: &mut Vec<Exit<'b, 'a>>,
    ) -> Flow {
        if skip == Some(statement.span().start) {
            return Flow::Continues;
        }
        match statement {
            Statement::ReturnStatement(ret) => {
                exits.push(
                    ret.argument
                        .as_ref()
                        .map_or(Exit::GivesUndefined, Exit::Gives),
                );
                Flow::Ended
            }
            Statement::ThrowStatement(_) => {
                exits.push(Exit::Throws);
                Flow::Ended
            }
            Statement::BlockStatement(block) => self.follow_all(&block.body, skip, exits),
            Statement::IfStatement(branch) => {
                let otherwise = |exits: &mut Vec<Exit<'b, 'a>>| {
                    branch
                        .alternate
                        .as_ref()
                        .map_or(Flow::Continues, |arm| self.follow(arm, skip, exits))
                };
                match self.truth(&branch.test, 0) {
                    Some(true) => self.follow(&branch.consequent, skip, exits),
                    Some(false) => otherwise(exits),
                    None => {
                        let taken = self.follow(&branch.consequent, skip, exits);
                        if otherwise(exits) == Flow::Ended && taken == Flow::Ended {
                            Flow::Ended
                        } else {
                            Flow::Continues
                        }
                    }
                }
            }
            // The rest may run any number of times, or be left by `break`, so
            // every `return` in it counts and none ends the call.
            other => {
                for part in parts(other) {
                    self.follow_all(part, skip, exits);
                }
                Flow::Continues
            }
        }
    }

    /// The exact value of `expression`, or `None`.
    fn value(&self, expression: &Expression<'a>) -> Option<Known> {
        let expression = expression.get_inner_expression();
        match expression {
            Expression::NullLiteral(_) => return Some(Known::Null),
            Expression::Identifier(id) => {
                let name = id.name.as_str();
                return self.known.get(name).cloned().or_else(|| {
                    (name == "undefined" && !self.names.bound.contains_key(name))
                        .then_some(Known::Undefined)
                });
            }
            _ => {}
        }
        // `literal_eval` folds these as the built-in globals and cannot see a
        // module binding that replaces one.
        let text = expression.span().source_text(self.source);
        if text
            .split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
            .any(|word| matches!(word, "String" | "JSON" | "Math"))
        {
            return None;
        }
        evaluate(expression, &self.env, 0).map(Known::Val)
    }

    /// Whether `condition` holds, when the call decides it.
    fn truth(&self, condition: &Expression<'a>, depth: usize) -> Option<bool> {
        if depth > MAX_DEPTH {
            return None;
        }
        let next = depth + 1;
        let condition = condition.get_inner_expression();
        match condition {
            Expression::UnaryExpression(unary) if unary.operator == UnaryOperator::LogicalNot => {
                self.truth(&unary.argument, next).map(|holds| !holds)
            }
            Expression::LogicalExpression(logical) => {
                let left = self.truth(&logical.left, next);
                let decides = match logical.operator {
                    LogicalOperator::And => false,
                    LogicalOperator::Or => true,
                    LogicalOperator::Coalesce => return None,
                };
                if left == Some(decides) {
                    return left;
                }
                let right = self.truth(&logical.right, next);
                if right == Some(decides) || left.is_some() {
                    right
                } else {
                    None
                }
            }
            // `s === undefined`, `s != null`: `literal_eval` has no `null`.
            Expression::BinaryExpression(binary)
                if binary.operator.is_equality()
                    && let (Some(left), Some(right)) =
                        (self.value(&binary.left), self.value(&binary.right))
                    && [&left, &right].into_iter().any(Known::is_nullish) =>
            {
                Some(match binary.operator {
                    BinaryOperator::Equality => left.is_nullish() && right.is_nullish(),
                    BinaryOperator::Inequality => !(left.is_nullish() && right.is_nullish()),
                    BinaryOperator::StrictEquality => left == right,
                    _ => left != right,
                })
            }
            Expression::CallExpression(call) => self
                .string_test(call)
                .or_else(|| self.value(condition)?.truthy()),
            Expression::ChainExpression(chain) => match &chain.expression {
                ChainElement::CallExpression(call) => self.string_test(call),
                _ => None,
            },
            Expression::BinaryExpression(binary)
                if let (Some(left), Some(right)) =
                    (self.number(&binary.left), self.number(&binary.right)) =>
            {
                match binary.operator {
                    BinaryOperator::Equality | BinaryOperator::StrictEquality => {
                        Some((left - right).abs() == 0.0)
                    }
                    BinaryOperator::Inequality | BinaryOperator::StrictInequality => {
                        Some((left - right).abs() > 0.0)
                    }
                    BinaryOperator::LessThan => Some(left < right),
                    BinaryOperator::LessEqualThan => Some(left <= right),
                    BinaryOperator::GreaterThan => Some(left > right),
                    BinaryOperator::GreaterEqualThan => Some(left >= right),
                    _ => None,
                }
            }
            _ => match self.number(condition) {
                Some(number) => Some(number.abs() > 0.0),
                None => self.value(condition)?.truthy(),
            },
        }
    }

    /// A known finite number, or the length of a known string.
    fn number(&self, expression: &Expression<'a>) -> Option<f64> {
        let expression = expression.get_inner_expression();
        if let Expression::StaticMemberExpression(member) = expression
            && member.property.name == "length"
            && let Some(Known::Val(Val::Str(text))) = self.value(&member.object)
        {
            return Some(f64::from(u32::try_from(text.encode_utf16().count()).ok()?));
        }
        match self.value(expression)? {
            Known::Val(Val::Num(number)) if number.is_finite() => Some(number),
            _ => None,
        }
    }

    /// `text.startsWith(part)`, `text.endsWith(part)` and `text.includes(part)`
    /// on two known strings, without a position argument.
    fn string_test(&self, call: &CallExpression<'a>) -> Option<bool> {
        let Expression::StaticMemberExpression(member) = &call.callee else {
            return None;
        };
        let Known::Val(Val::Str(text)) = self.value(&member.object)? else {
            return None;
        };
        let [part] = call.arguments.as_slice() else {
            return None;
        };
        let Known::Val(Val::Str(part)) = self.value(part.as_expression()?)? else {
            return None;
        };
        match member.property.name.as_str() {
            "startsWith" => Some(text.starts_with(&part)),
            "endsWith" => Some(text.ends_with(&part)),
            "includes" => Some(text.contains(&part)),
            _ => None,
        }
    }

    /// Whether `expression` cannot have the value `value`.
    fn never_gives(&self, expression: &Expression<'a>, value: &Known, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        let next = depth + 1;
        let expression = expression.get_inner_expression();
        if let Some(exact) = self.value(expression) {
            return !exact.may_equal(value);
        }
        match expression {
            Expression::ConditionalExpression(choice) => match self.truth(&choice.test, 0) {
                Some(true) => self.never_gives(&choice.consequent, value, next),
                Some(false) => self.never_gives(&choice.alternate, value, next),
                None => {
                    self.never_gives(&choice.consequent, value, next)
                        && self.never_gives(&choice.alternate, value, next)
                }
            },
            // The result is one of the two operands.
            Expression::LogicalExpression(logical) => {
                self.never_gives(&logical.left, value, next)
                    && self.never_gives(&logical.right, value, next)
            }
            Expression::ArrayExpression(_)
            | Expression::ObjectExpression(_)
            | Expression::ArrowFunctionExpression(_)
            | Expression::FunctionExpression(_)
            | Expression::RegExpLiteral(_) => true,
            Expression::UnaryExpression(unary) => match unary.operator {
                UnaryOperator::LogicalNot | UnaryOperator::Delete => {
                    !matches!(value, Known::Val(Val::Bool(_)))
                }
                UnaryOperator::UnaryNegation
                | UnaryOperator::UnaryPlus
                | UnaryOperator::BitwiseNot => !matches!(value, Known::Val(Val::Num(_))),
                UnaryOperator::Typeof => !matches!(value, Known::Val(Val::Str(_))),
                UnaryOperator::Void => *value != Known::Undefined,
            },
            Expression::BinaryExpression(binary) if binary.operator != BinaryOperator::Addition => {
                let compares = binary.operator.is_equality()
                    || binary.operator.is_compare()
                    || binary.operator.is_in()
                    || binary.operator.is_instance_of();
                if compares {
                    !matches!(value, Known::Val(Val::Bool(_)))
                } else {
                    !matches!(value, Known::Val(Val::Num(_)))
                }
            }
            Expression::Identifier(id) => self
                .locals
                .get(id.name.as_str())
                .is_some_and(|initializer| self.never_gives(initializer, value, next)),
            // The length of a string is a whole number from zero up.
            Expression::StaticMemberExpression(member)
                if member.property.name == "length"
                    && self.edge(&member.object, Edge::Start, next).is_some() =>
            {
                !matches!(value, Known::Val(Val::Num(length))
                    if *length >= 0.0 && length.fract() == 0.0)
            }
            _ => match value {
                Known::Val(Val::Str(text)) => {
                    self.edge(expression, Edge::Start, next)
                        .is_some_and(|start| !text.starts_with(&start))
                        || self
                            .edge(expression, Edge::End, next)
                            .is_some_and(|end| !text.ends_with(&end))
                }
                _ => self.edge(expression, Edge::Start, next).is_some(),
            },
        }
    }

    /// The text `expression` surely starts or ends with, when it surely is a
    /// string; `""` when nothing more is known.
    fn edge(&self, expression: &Expression<'a>, edge: Edge, depth: usize) -> Option<String> {
        if depth > MAX_DEPTH {
            return None;
        }
        let next = depth + 1;
        let expression = expression.get_inner_expression();
        if let Some(exact) = self.value(expression) {
            return match exact {
                Known::Val(Val::Str(text)) => Some(text),
                _ => None,
            };
        }
        match expression {
            Expression::Identifier(id) => self.edge(self.locals.get(id.name.as_str())?, edge, next),
            Expression::TemplateLiteral(template) => {
                let quasi = match edge {
                    Edge::Start => template.quasis.first()?,
                    Edge::End => template.quasis.last()?,
                };
                let text = quasi.value.cooked.as_ref()?.to_string();
                // `${prefix}rest`: the literal text is empty, so the text of
                // the substitution beside it decides.
                let beside = match edge {
                    Edge::Start => template.expressions.first(),
                    Edge::End => template.expressions.last(),
                };
                Some(match beside {
                    Some(beside) if text.is_empty() => {
                        self.edge(beside, edge, next).unwrap_or_default()
                    }
                    _ => text,
                })
            }
            // A sum with a string on either side is a string.
            Expression::BinaryExpression(sum) if sum.operator == BinaryOperator::Addition => {
                let (outer, inner) = match edge {
                    Edge::Start => (&sum.left, &sum.right),
                    Edge::End => (&sum.right, &sum.left),
                };
                self.edge(outer, edge, next)
                    .or_else(|| self.edge(inner, edge, next).is_some().then(String::new))
            }
            Expression::CallExpression(call) => {
                let Expression::StaticMemberExpression(member) = &call.callee else {
                    return None;
                };
                (matches!(
                    member.property.name.as_str(),
                    "slice"
                        | "substring"
                        | "substr"
                        | "trim"
                        | "trimStart"
                        | "trimEnd"
                        | "toLowerCase"
                        | "toUpperCase"
                        | "replace"
                        | "replaceAll"
                        | "padStart"
                        | "padEnd"
                        | "repeat"
                        | "concat"
                        | "charAt"
                        | "normalize"
                ) && self.edge(&member.object, edge, next).is_some())
                .then(String::new)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Edge {
    Start,
    End,
}
