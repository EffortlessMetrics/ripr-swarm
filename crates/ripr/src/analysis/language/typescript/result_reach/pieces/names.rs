//! Which values each name of a function or module may hold.

use super::super::super::*;
use oxc_ast::ast::{
    Argument, AssignmentOperator, AssignmentTarget, BindingPattern, Declaration, ForInStatement,
    ForOfStatement, ForStatementLeft, FormalParameters, FunctionBody, IfStatement, Program,
    SimpleAssignmentTarget, UpdateExpression, VariableDeclaration, VariableDeclarationKind,
    WhileStatement,
};
use oxc_ast::ast_kind::AstKind;
use oxc_ast_visit::Visit;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

/// Methods that put their arguments into an object or array.
const FILLING_METHODS: [&str; 12] = [
    "add",
    "append",
    "assign",
    "defineProperties",
    "defineProperty",
    "fill",
    "push",
    "set",
    "setPrototypeOf",
    "splice",
    "unshift",
    "with",
];

/// Global functions that keep nothing of their arguments and change nothing.
pub(super) const PLAIN_GLOBALS: [&str; 17] = [
    "Array",
    "BigInt",
    "Boolean",
    "Date",
    "Error",
    "Number",
    "RangeError",
    "RegExp",
    "String",
    "TypeError",
    "decodeURIComponent",
    "encodeURI",
    "encodeURIComponent",
    "isFinite",
    "isNaN",
    "parseFloat",
    "parseInt",
];

#[derive(Clone, Copy)]
pub(super) enum Function<'a> {
    Function(&'a oxc_ast::ast::Function<'a>),
    Arrow(&'a oxc_ast::ast::ArrowFunctionExpression<'a>),
}

impl<'a> Function<'a> {
    fn params(self) -> &'a FormalParameters<'a> {
        match self {
            Self::Function(function) => &function.params,
            Self::Arrow(arrow) => &arrow.params,
        }
    }

    fn body(self) -> Option<&'a FunctionBody<'a>> {
        match self {
            Self::Function(function) => function.body.as_deref(),
            Self::Arrow(arrow) => Some(&arrow.body),
        }
    }

    pub(super) fn start(self) -> usize {
        self.id() as usize - 1
    }

    /// Never 0, which is the module.
    pub(super) fn id(self) -> u32 {
        1 + match self {
            Self::Function(function) => function.span.start,
            Self::Arrow(arrow) => arrow.span.start,
        }
    }
}

/// Where a name gets a value.
#[derive(Clone, Copy)]
pub(super) enum Source<'a> {
    /// The value, or a property of it. `cut` when it may be one character.
    Value {
        value: &'a Expression<'a>,
        cut: bool,
    },
    /// A property name of the value.
    Keys(&'a Expression<'a>),
    /// The argument at this position, or a property of it.
    Parameter(usize),
    Number,
    /// What reading a member can give that is no part of the object.
    Member,
    Unknown,
}

/// A value written to a property or put into an array.
pub(super) struct Member<'a> {
    /// The property, when the source spells it.
    pub(super) key: Option<&'a str>,
    pub(super) value: &'a Expression<'a>,
    /// The outermost function that writes it.
    pub(super) function: Option<u32>,
}

#[derive(Default)]
pub(super) struct Scope<'a> {
    pub(super) id: u32,
    pub(super) names: BTreeMap<&'a str, Vec<Source<'a>>>,
    /// Names declared at any level of the function.
    pub(super) declared: BTreeSet<&'a str>,
    /// The declared names that stand for nothing further out anywhere in the
    /// function: parameters, `var`, and what the body itself declares. A name
    /// that only a block declares may be the module's name next to the block.
    pub(super) settled: BTreeSet<&'a str>,
    pub(super) functions: BTreeMap<&'a str, Function<'a>>,
    pub(super) returns: Vec<&'a Expression<'a>>,
    pub(super) outer: Option<Rc<Scope<'a>>>,
    pub(super) members: Vec<Member<'a>>,
    /// A generator, `arguments`, a destructuring assignment, or another form
    /// this reader does not follow.
    pub(super) unreadable: bool,
    /// The function has a block, so it may end without a value.
    pub(super) has_block: bool,
    pub(super) asynchronous: bool,
    /// An imported or unknown function gets a value it may change.
    pub(super) hands_out_values: bool,
    /// Names whose value code outside the module may hold: exported, or used
    /// other than to read a member.
    pub(super) shared: BTreeSet<&'a str>,
}

/// Members through which any value reaches functions and other objects.
pub(super) fn leaves_the_value(name: &str) -> bool {
    matches!(name, "constructor" | "prototype" | "__proto__")
}

/// The one function of this name at the top of the module.
pub(super) fn function_named<'a>(module: &Scope<'a>, name: &str) -> Option<Function<'a>> {
    if let Some(function) = module.functions.get(name) {
        return (!module.names.contains_key(name)).then_some(*function);
    }
    match module.names.get(name)?.as_slice() {
        [Source::Value { value, cut: false }] => function_of(value),
        _ => None,
    }
}

pub(super) fn function_of<'a>(value: &'a Expression<'a>) -> Option<Function<'a>> {
    match value.get_inner_expression() {
        Expression::FunctionExpression(function) => Some(Function::Function(function)),
        Expression::ArrowFunctionExpression(arrow) => Some(Function::Arrow(arrow)),
        _ => None,
    }
}

pub(super) fn literal_truth(value: &Expression<'_>) -> Option<bool> {
    match value.get_inner_expression() {
        Expression::BooleanLiteral(literal) => Some(literal.value),
        _ => None,
    }
}

pub(super) fn module_scope<'a>(program: &Program<'a>) -> Scope<'a> {
    let mut reader = Names {
        module: true,
        ..Names::default()
    };
    reader.visit_program(program);
    let known = |name: &str| {
        !reader.imported.contains(name)
            && (PLAIN_GLOBALS.contains(&name) || reader.any_level.contains(name))
    };
    reader.scope.hands_out_values |= reader.called.iter().any(|name| !known(name))
        || reader
            .receivers
            .iter()
            .any(|name| reader.imported.contains(name));
    let shared = reader
        .uses
        .iter()
        .filter(|(_, (uses, members))| uses > members)
        .map(|(name, _)| *name);
    reader.scope.shared.extend(shared);
    // A function that assigns a module variable may put anything there.
    for name in std::mem::take(&mut reader.assigned_inside) {
        if let Some(sources) = reader.scope.names.get_mut(name) {
            sources.push(Source::Unknown);
        }
    }
    reader.scope
}

pub(super) fn scope_of<'a>(function: Function<'a>, outer: Option<Rc<Scope<'a>>>) -> Scope<'a> {
    let mut reader = Names::default();
    reader.scope.id = function.id();
    reader.scope.outer = outer;
    match function {
        Function::Function(function) => {
            reader.scope.unreadable |= function.generator;
            reader.scope.asynchronous = function.r#async;
            reader.scope.has_block = true;
        }
        Function::Arrow(arrow) => {
            reader.scope.asynchronous = arrow.r#async;
            reader.scope.has_block = !arrow.expression;
        }
    }
    let params = function.params();
    reader.scope.unreadable |= params.rest.is_some();
    for (index, parameter) in params.items.iter().enumerate() {
        reader.bind(&parameter.pattern, Some(Source::Parameter(index)));
        if let Some(default) = &parameter.initializer {
            reader.bind(
                &parameter.pattern,
                Some(Source::Value {
                    value: default,
                    cut: false,
                }),
            );
        }
    }
    reader.scope.settled = reader.scope.declared.clone();
    let Some(body) = function.body() else {
        reader.scope.unreadable = true;
        return reader.scope;
    };
    // A default value is read outside the body.
    let mut defaults = Names::default();
    defaults.visit_formal_parameters(params);
    let of_body = body
        .statements
        .iter()
        .flat_map(names_declared_by)
        .filter(|name| !defaults.uses.contains_key(name));
    reader.scope.settled.extend(of_body);
    if let Function::Arrow(arrow) = function
        && arrow.expression
    {
        match body.statements.first() {
            Some(Statement::ExpressionStatement(value)) => {
                reader.scope.returns.push(&value.expression);
            }
            _ => reader.scope.unreadable = true,
        }
    }
    reader.visit_function_body(body);
    reader.scope
}

/// The names a statement declares in the block it stands in.
fn names_declared_by<'a>(statement: &'a Statement<'a>) -> Vec<&'a str> {
    match statement {
        Statement::VariableDeclaration(declaration) => names_of(declaration),
        Statement::FunctionDeclaration(function) => {
            function.id.iter().map(|id| id.name.as_str()).collect()
        }
        Statement::ClassDeclaration(class) => class.id.iter().map(|id| id.name.as_str()).collect(),
        _ => Vec::new(),
    }
}

fn names_of<'a>(declaration: &'a VariableDeclaration<'a>) -> Vec<&'a str> {
    declaration
        .declarations
        .iter()
        .flat_map(|declarator| declarator.id.get_binding_identifiers())
        .map(|name| name.name.as_str())
        .collect()
}

#[derive(Default)]
struct Names<'a> {
    scope: Scope<'a>,
    module: bool,
    /// The functions around the current node, below the one being read.
    inside: Vec<u32>,
    imported: BTreeSet<&'a str>,
    /// Names declared at any level of the module.
    any_level: BTreeSet<&'a str>,
    assigned_inside: BTreeSet<&'a str>,
    /// Functions called with a value they may change, by name or by the
    /// name in front of the method.
    called: BTreeSet<&'a str>,
    receivers: BTreeSet<&'a str>,
    /// How often each name is used, and how often to read a member.
    uses: BTreeMap<&'a str, (usize, usize)>,
}

impl<'a> Names<'a> {
    fn add(&mut self, name: &'a str, source: Option<Source<'a>>) {
        self.any_level.insert(name);
        if self.module && !self.inside.is_empty() {
            return;
        }
        self.scope.declared.insert(name);
        self.scope.names.entry(name).or_default().extend(source);
    }

    /// Declares every name of the pattern as `source` or a property of it.
    fn bind(&mut self, pattern: &'a BindingPattern<'a>, source: Option<Source<'a>>) {
        match pattern {
            BindingPattern::BindingIdentifier(name) => self.add(name.name.as_str(), source),
            BindingPattern::ObjectPattern(object) => {
                for property in &object.properties {
                    if property
                        .key
                        .static_name()
                        .is_some_and(|name| leaves_the_value(&name))
                    {
                        self.bind(&property.value, Some(Source::Unknown));
                        continue;
                    }
                    self.bind(&property.value, source);
                    if source.is_some() {
                        self.bind(&property.value, Some(Source::Member));
                    }
                }
                if let Some(rest) = &object.rest {
                    self.bind(&rest.argument, source);
                }
            }
            BindingPattern::ArrayPattern(array) => {
                // An item of a string is one character.
                let item = source.map(|source| match source {
                    Source::Value { value, .. } => Source::Value { value, cut: true },
                    _ => Source::Unknown,
                });
                for element in array.elements.iter().flatten() {
                    self.bind(element, item);
                }
                if let Some(rest) = &array.rest {
                    self.bind(&rest.argument, item);
                }
            }
            BindingPattern::AssignmentPattern(with_default) => {
                self.bind(&with_default.left, source);
                self.bind(
                    &with_default.left,
                    Some(Source::Value {
                        value: &with_default.right,
                        cut: false,
                    }),
                );
            }
        }
    }

    fn assign(&mut self, name: &'a str, source: Source<'a>) {
        if self.module && !self.inside.is_empty() {
            self.assigned_inside.insert(name);
            return;
        }
        self.scope.names.entry(name).or_default().push(source);
    }

    fn each(&mut self, left: &'a ForStatementLeft<'a>, source: Source<'a>) {
        match left {
            ForStatementLeft::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    self.bind(&declarator.id, Some(source));
                }
            }
            _ => self.scope.unreadable = true,
        }
    }

    fn put(&mut self, key: Option<&'a str>, value: &'a Expression<'a>) {
        let function = self.inside.first().copied();
        self.scope.members.push(Member {
            key,
            value,
            function,
        });
    }

    fn call(&mut self, callee: &'a Expression<'a>, arguments: &'a [Argument<'a>]) {
        if let Expression::StaticMemberExpression(member) = callee.get_inner_expression()
            && FILLING_METHODS.contains(&member.property.name.as_str())
        {
            for argument in arguments {
                match argument.as_expression() {
                    Some(value) => self.put(None, value),
                    None => self.scope.unreadable = true,
                }
            }
        }
        let changeable = arguments.iter().any(|argument| {
            !argument
                .as_expression()
                .is_some_and(|value| is_primitive(value.get_inner_expression()))
        });
        if !changeable {
            return;
        }
        match callee.get_inner_expression() {
            Expression::Identifier(name) => {
                self.called.insert(name.name.as_str());
            }
            callee => {
                let mut object = callee;
                while let Some(member) = object.as_member_expression() {
                    object = member.object().get_inner_expression();
                }
                if let Expression::Identifier(name) = object {
                    self.receivers.insert(name.name.as_str());
                }
            }
        }
    }
}

fn is_primitive(value: &Expression<'_>) -> bool {
    matches!(
        value,
        Expression::StringLiteral(_)
            | Expression::TemplateLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::BinaryExpression(_)
            | Expression::UnaryExpression(_)
    )
}

impl<'a> Visit<'a> for Names<'a> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::Function(function) => {
                if let Some(name) = &function.id
                    && function.is_declaration()
                    && function.body.is_some()
                {
                    let name = name.name.as_str();
                    self.any_level.insert(name);
                    if !(self.module && !self.inside.is_empty())
                        && self
                            .scope
                            .functions
                            .insert(name, Function::Function(function))
                            .is_some()
                    {
                        self.scope.unreadable = true;
                    }
                }
                self.inside.push(1 + function.span.start);
            }
            AstKind::ArrowFunctionExpression(arrow) => self.inside.push(1 + arrow.span.start),
            AstKind::FormalParameters(params) => {
                for parameter in &params.items {
                    self.bind(&parameter.pattern, Some(Source::Unknown));
                }
                if let Some(rest) = &params.rest {
                    self.bind(&rest.rest.argument, Some(Source::Unknown));
                }
            }
            AstKind::CatchClause(clause) => {
                if let Some(param) = &clause.param {
                    self.bind(&param.pattern, Some(Source::Unknown));
                }
            }
            AstKind::Class(class) => {
                if let Some(name) = &class.id {
                    self.add(name.name.as_str(), Some(Source::Unknown));
                }
            }
            AstKind::TSEnumDeclaration(declaration) => {
                self.add(declaration.id.name.as_str(), Some(Source::Unknown));
            }
            AstKind::ImportDeclaration(import) => {
                for specifier in import.specifiers.iter().flatten() {
                    let name = specifier.local().name.as_str();
                    self.imported.insert(name);
                    self.add(name, Some(Source::Unknown));
                }
            }
            AstKind::VariableDeclaration(declaration)
                if declaration.kind == VariableDeclarationKind::Var && self.inside.is_empty() =>
            {
                self.scope.settled.extend(names_of(declaration));
            }
            AstKind::VariableDeclarator(declarator) => {
                let source = declarator
                    .init
                    .as_ref()
                    .map(|value| Source::Value { value, cut: false });
                if let Some(value) = &declarator.init
                    && names_module(value)
                {
                    let before = self.any_level.clone();
                    self.bind(&declarator.id, Some(Source::Unknown));
                    let new: Vec<&str> = self.any_level.difference(&before).copied().collect();
                    self.imported.extend(new);
                } else {
                    self.bind(&declarator.id, source);
                }
            }
            AstKind::AssignmentExpression(assign) => match &assign.left {
                AssignmentTarget::AssignmentTargetIdentifier(name) => {
                    let source = match assign.operator {
                        AssignmentOperator::Assign
                        | AssignmentOperator::Addition
                        | AssignmentOperator::LogicalAnd
                        | AssignmentOperator::LogicalOr
                        | AssignmentOperator::LogicalNullish => Source::Value {
                            value: &assign.right,
                            cut: false,
                        },
                        _ => Source::Number,
                    };
                    self.assign(name.name.as_str(), source);
                    if assign.operator == AssignmentOperator::Addition {
                        self.assign(name.name.as_str(), Source::Number);
                    }
                }
                AssignmentTarget::StaticMemberExpression(member) => {
                    self.put(Some(member.property.name.as_str()), &assign.right);
                }
                AssignmentTarget::ComputedMemberExpression(_) => {
                    self.put(None, &assign.right);
                }
                _ => self.scope.unreadable = true,
            },
            AstKind::ExportNamedDeclaration(export) => {
                if let Some(Declaration::VariableDeclaration(declaration)) = &export.declaration {
                    for declarator in &declaration.declarations {
                        for name in declarator.id.get_binding_identifiers() {
                            self.scope.shared.insert(name.name.as_str());
                        }
                    }
                }
            }
            AstKind::StaticMemberExpression(member) => self.member_of(&member.object),
            AstKind::ComputedMemberExpression(member) => self.member_of(&member.object),
            AstKind::UpdateExpression(update) => self.update(update),
            AstKind::ForOfStatement(each) => self.for_of(each),
            AstKind::ForInStatement(each) => self.for_in(each),
            AstKind::ReturnStatement(statement) if self.inside.is_empty() => {
                self.scope.returns.extend(&statement.argument);
            }
            AstKind::CallExpression(call) => self.call(&call.callee, &call.arguments),
            AstKind::NewExpression(new) => self.call(&new.callee, &new.arguments),
            AstKind::TaggedTemplateExpression(_) | AstKind::WithStatement(_) => {
                self.scope.unreadable = true;
            }
            AstKind::IdentifierReference(name) => {
                self.scope.unreadable |= name.name == "arguments";
                self.uses.entry(name.name.as_str()).or_default().0 += 1;
            }
            _ => {}
        }
    }

    fn leave_node(&mut self, kind: AstKind<'a>) {
        if matches!(
            kind,
            AstKind::Function(_) | AstKind::ArrowFunctionExpression(_)
        ) {
            self.inside.pop();
        }
    }

    /// An arm that a literal condition turns off writes nothing.
    fn visit_if_statement(&mut self, branch: &IfStatement<'a>) {
        let known = literal_truth(&branch.test);
        self.visit_expression(&branch.test);
        if known != Some(false) {
            self.visit_statement(&branch.consequent);
        }
        if let Some(alternate) = &branch.alternate
            && known != Some(true)
        {
            self.visit_statement(alternate);
        }
    }

    fn visit_while_statement(&mut self, repeat: &WhileStatement<'a>) {
        self.visit_expression(&repeat.test);
        if literal_truth(&repeat.test) != Some(false) {
            self.visit_statement(&repeat.body);
        }
    }
}

impl<'a> Names<'a> {
    fn member_of(&mut self, object: &'a Expression<'a>) {
        if let Expression::Identifier(name) = object.get_inner_expression() {
            self.uses.entry(name.name.as_str()).or_default().1 += 1;
        }
    }

    fn update(&mut self, update: &'a UpdateExpression<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(name) = &update.argument {
            self.assign(name.name.as_str(), Source::Number);
        }
    }

    fn for_of(&mut self, each: &'a ForOfStatement<'a>) {
        let value = &each.right;
        self.each(&each.left, Source::Value { value, cut: true });
    }

    fn for_in(&mut self, each: &'a ForInStatement<'a>) {
        self.each(&each.left, Source::Keys(&each.right));
    }
}

/// `require("./x")`, with any member read behind it.
fn names_module(value: &Expression<'_>) -> bool {
    let mut value = value.get_inner_expression();
    while let Some(member) = value.as_member_expression() {
        value = member.object().get_inner_expression();
    }
    matches!(value, Expression::ImportExpression(_))
        || matches!(value, Expression::CallExpression(call)
            if matches!(&call.callee, Expression::Identifier(name) if name.name == "require"))
}
