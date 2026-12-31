//! Whether the code after a changed throw guard can throw (#21886), and what
//! it can throw (#23390).
//!
//! The boundary test calls the owner with literal numbers, strings, booleans,
//! `null` and arrays of them. Code is plain when no such call can make it
//! throw. Everything this reader does not name is not plain, so an unread
//! shape keeps a check of any error uncredited.

use super::super::*;
use oxc_ast::ast::{
    ArrayExpressionElement, AssignmentOperator, AssignmentTarget, BinaryOperator, BindingPattern,
    Declaration, ExportDefaultDeclarationKind, ForStatementInit, FormalParameter, FormalParameters,
    ObjectPropertyKind, PropertyKey, PropertyKind, SimpleAssignmentTarget, TSType,
    TSTypeOperatorOperator, UnaryOperator, VariableDeclaration, VariableDeclarationKind,
};

/// What a value is known to be, as far as a read of a member needs it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Number,
    Text,
    List,
    /// Never a BigInt or a symbol, and nothing else is known.
    Any,
}

struct Name<'x> {
    name: &'x str,
    kind: Kind,
    constant: bool,
    /// Still the small whole number that the test passes at the boundary.
    small: bool,
}

#[derive(Clone, Copy)]
enum TopLevel<'x, 'a> {
    /// A `const` that holds a literal.
    Literal(Kind),
    Function(&'x FormalParameters<'a>, &'x [Statement<'a>]),
    /// An enum, or a `const` object or array of literals: reading it throws
    /// nothing of the file's own.
    Data,
    /// A name from another file; `true` for a relative specifier, so a file of
    /// the project.
    Import(bool),
    Other,
}

/// What a reading accepts besides code that cannot throw (#23390).
#[derive(Clone, Copy, Default)]
struct Accept {
    /// Reads that can only throw a `TypeError` or a `ReferenceError`.
    type_errors: bool,
    /// Code whose errors come from another file of the project, or are
    /// built-in errors with a literal message written in this file, which the
    /// repeated-text rule reads.
    named_errors: bool,
    /// Whether a function of the file may throw at all: a function that the
    /// code only makes, returns or stores counts as called.
    any_function: bool,
}

/// The names the owner's file declares at its top level.
pub(super) struct Module<'x, 'a> {
    names: Vec<(&'x str, TopLevel<'x, 'a>)>,
}

impl<'x, 'a> Module<'x, 'a> {
    /// `None` unless `owner` is declared at the top level around `owner_line`:
    /// another scope around it could rename what its body reads.
    pub(super) fn read(
        program: &'x [Statement<'a>],
        source: &str,
        owner: &str,
        owner_line: usize,
    ) -> Option<Self> {
        let mut module = Self { names: Vec::new() };
        let mut owner_found = false;
        let line = |offset: u32| {
            source
                .get(..offset as usize)
                .map(|text| text.matches('\n').count() + 1)
        };
        for statement in program {
            let before = module.names.len();
            module.declare(statement)?;
            let span = statement.span();
            owner_found |= module.names[before..]
                .iter()
                .any(|(name, _)| *name == owner)
                && (line(span.start)?..=line(span.end)?).contains(&owner_line);
        }
        // A statement of the file may put a function into a value it names.
        for statement in program {
            let Statement::ExpressionStatement(item) = statement else {
                continue;
            };
            let code = source.get(item.span.start as usize..item.span.end as usize)?;
            for (name, found) in &mut module.names {
                if matches!(found, TopLevel::Data | TopLevel::Function(..)) && mentions(code, name)
                {
                    *found = TopLevel::Other;
                }
            }
        }
        owner_found.then_some(module)
    }

    fn declare(&mut self, statement: &'x Statement<'a>) -> Option<()> {
        match statement {
            Statement::VariableDeclaration(item) => self.declare_variables(item)?,
            Statement::FunctionDeclaration(function) => self.declare_function(function),
            Statement::ClassDeclaration(class) => self.other(class.id.as_ref()?.name.as_str()),
            Statement::TSEnumDeclaration(item) => self.data(item.id.name.as_str()),
            Statement::ImportDeclaration(import) => {
                let relative = import.source.value.starts_with('.');
                for specifier in import.specifiers.iter().flatten() {
                    let name = specifier.local().name.as_str();
                    self.names.push((name, TopLevel::Import(relative)));
                }
            }
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(Declaration::VariableDeclaration(item)) => self.declare_variables(item)?,
                Some(Declaration::FunctionDeclaration(function)) => self.declare_function(function),
                Some(Declaration::ClassDeclaration(class)) => {
                    self.other(class.id.as_ref()?.name.as_str());
                }
                Some(Declaration::TSEnumDeclaration(item)) => self.data(item.id.name.as_str()),
                None
                | Some(
                    Declaration::TSTypeAliasDeclaration(_) | Declaration::TSInterfaceDeclaration(_),
                ) => {}
                Some(_) => return None,
            },
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                    self.declare_function(function);
                }
                ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                    if let Some(id) = &class.id {
                        self.other(id.name.as_str());
                    }
                }
                _ => {}
            },
            Statement::ExportAllDeclaration(_)
            | Statement::ExpressionStatement(_)
            | Statement::EmptyStatement(_)
            | Statement::TSTypeAliasDeclaration(_)
            | Statement::TSInterfaceDeclaration(_) => {}
            // A nested `var`, a namespace or `import x = require(..)` may
            // declare a name that this reader would miss.
            _ => return None,
        }
        Some(())
    }

    fn other(&mut self, name: &'x str) {
        self.names.push((name, TopLevel::Other));
    }

    fn data(&mut self, name: &'x str) {
        self.names.push((name, TopLevel::Data));
    }

    fn declare_function(&mut self, function: &'x oxc_ast::ast::Function<'a>) {
        let Some(id) = &function.id else {
            return;
        };
        let name = id.name.as_str();
        match &function.body {
            Some(body) if !function.r#async && !function.generator => self
                .names
                .push((name, TopLevel::Function(&function.params, &body.statements))),
            Some(_) => self.other(name),
            None if function.declare => self.other(name),
            // An overload signature; the body follows.
            None => {}
        }
    }

    fn declare_variables(&mut self, declaration: &'x VariableDeclaration<'a>) -> Option<()> {
        for item in &declaration.declarations {
            let name = bound_name(&item.id)?;
            let found = match &item.init {
                Some(value) if declaration.kind == VariableDeclarationKind::Const => {
                    match unwrapped(value) {
                        Expression::ArrowFunctionExpression(arrow) if !arrow.r#async => {
                            TopLevel::Function(&arrow.params, &arrow.body.statements)
                        }
                        value if is_data(value) => TopLevel::Data,
                        value => literal_kind(value).map_or(TopLevel::Other, TopLevel::Literal),
                    }
                }
                _ => TopLevel::Other,
            };
            self.names.push((name, found));
        }
        Some(())
    }

    /// Whether `code` mentions a function, class or other value of the file
    /// that may throw: it can be called, passed on, constructed or converted
    /// without a `(` after its name (#23390). A mention in a string or a
    /// comment counts as well.
    pub(super) fn may_throw_from(&self, code: &str) -> bool {
        self.names.iter().any(|(name, _)| {
            mentions(code, name)
                && match self.get(name) {
                    Some(TopLevel::Function(params, statements)) => {
                        let accept = Accept {
                            any_function: true,
                            ..Accept::default()
                        };
                        let mut reader = Reader::new(Some(self), accept);
                        reader.body(params, &[], statements).is_none()
                    }
                    Some(TopLevel::Other) => true,
                    _ => false,
                }
        })
    }

    /// `None` for a name the file does not declare. A name declared twice is
    /// not read.
    fn get(&self, name: &str) -> Option<TopLevel<'x, 'a>> {
        let mut found = self.names.iter().filter(|(declared, _)| *declared == name);
        let first = found.next()?.1;
        Some(if found.next().is_some() {
            TopLevel::Other
        } else {
            first
        })
    }
}

/// Whether `name` stands in `code` as a whole word.
fn mentions(code: &str, name: &str) -> bool {
    code.match_indices(name).any(|(at, _)| {
        !code[..at].ends_with(super::is_identifier_char)
            && !code[at + name.len()..].starts_with(super::is_identifier_char)
    })
}

/// A value without its parentheses and type assertions.
fn unwrapped<'x, 'a>(mut value: &'x Expression<'a>) -> &'x Expression<'a> {
    loop {
        value = match value {
            Expression::ParenthesizedExpression(inner) => &inner.expression,
            Expression::TSAsExpression(inner) => &inner.expression,
            Expression::TSSatisfiesExpression(inner) => &inner.expression,
            Expression::TSNonNullExpression(inner) => &inner.expression,
            other => return other,
        }
    }
}

fn is_data(value: &Expression<'_>) -> bool {
    match value {
        Expression::ObjectExpression(object) => object.properties.iter().all(|property| {
            matches!(property, ObjectPropertyKind::ObjectProperty(property)
                if !property.computed
                    && property.kind == PropertyKind::Init
                    && literal_kind(&property.value).is_some())
        }),
        Expression::ArrayExpression(array) => array.elements.iter().all(|element| {
            element
                .as_expression()
                .is_some_and(|element| literal_kind(element).is_some())
        }),
        _ => false,
    }
}

fn literal_kind(value: &Expression<'_>) -> Option<Kind> {
    match value {
        Expression::NumericLiteral(_) => Some(Kind::Number),
        Expression::StringLiteral(_) => Some(Kind::Text),
        Expression::BooleanLiteral(_) | Expression::NullLiteral(_) => Some(Kind::Any),
        Expression::UnaryExpression(unary)
            if matches!(
                unary.operator,
                UnaryOperator::UnaryNegation | UnaryOperator::UnaryPlus
            ) && matches!(unary.argument, Expression::NumericLiteral(_)) =>
        {
            Some(Kind::Number)
        }
        _ => None,
    }
}

fn bound_name<'x>(pattern: &'x BindingPattern<'_>) -> Option<&'x str> {
    match pattern {
        BindingPattern::BindingIdentifier(name) => Some(name.name.as_str()),
        _ => None,
    }
}

/// The kind a parameter's annotation names. The argument of the test is
/// compared with it before the annotation is believed.
fn annotated_kind(param: &FormalParameter<'_>) -> Kind {
    let Some(annotation) = param.type_annotation.as_ref().filter(|_| !param.optional) else {
        return Kind::Any;
    };
    match &annotation.type_annotation {
        TSType::TSNumberKeyword(_) => Kind::Number,
        TSType::TSStringKeyword(_) => Kind::Text,
        TSType::TSArrayType(_) => Kind::List,
        TSType::TSTypeOperatorType(operator)
            if operator.operator == TSTypeOperatorOperator::Readonly
                && matches!(operator.type_annotation, TSType::TSArrayType(_)) =>
        {
            Kind::List
        }
        _ => Kind::Any,
    }
}

/// Whether a literal argument has the kind the code after the guard relies on.
pub(super) fn argument_is(argument: Option<&Argument<'_>>, kind: Kind) -> bool {
    let value = argument.and_then(Argument::as_expression);
    match kind {
        Kind::Any => true,
        Kind::List => matches!(value, Some(Expression::ArrayExpression(_))),
        Kind::Number | Kind::Text => value.and_then(literal_kind) == Some(kind),
    }
}

/// How the code after the guard reads for a literal call. Each reading holds
/// the kinds that the arguments need, none for a call with any literals, and
/// is `None` when the code does not read that way.
pub(super) struct Rest {
    /// It cannot throw.
    pub(super) plain: Option<Vec<Kind>>,
    /// It can throw a `TypeError` or a `ReferenceError` and nothing else.
    pub(super) type_errors: Option<Vec<Kind>>,
    /// Whatever it throws comes from another file of the project, or is a
    /// literal message of this file.
    pub(super) named_errors: Option<Vec<Kind>>,
}

impl Rest {
    pub(super) fn unread() -> Self {
        Self {
            plain: Some(Vec::new()),
            type_errors: Some(Vec::new()),
            named_errors: Some(Vec::new()),
        }
    }
}

/// `compared` is the parameter the guard reads: the test passes a number there.
/// `small` is that parameter when the number is a whole one from 0 to 1,000,
/// which `repeat` and `new Array` take.
pub(super) fn read_rest<'x, 'a>(
    params: &'x FormalParameters<'a>,
    compared: Option<&str>,
    small: Option<&'x str>,
    statements: &'x [Statement<'a>],
    module: Option<&Module<'x, 'a>>,
) -> Rest {
    let kinds = |annotated: bool| {
        params
            .items
            .iter()
            .map(|param| match bound_name(&param.pattern) {
                Some(name) if Some(name) == compared => Kind::Number,
                _ if annotated => annotated_kind(param),
                _ => Kind::Any,
            })
            .collect::<Vec<_>>()
    };
    let (any, annotated) = (kinds(false), kinds(true));
    let read = |accept: Accept| {
        let reads = |kinds: &[Kind]| {
            let mut reader = Reader::new(module, accept);
            reader.small = small;
            reader.body(params, kinds, statements).is_some()
        };
        if reads(&any) {
            return Some(Vec::new());
        }
        (annotated != any && reads(&annotated)).then(|| annotated.clone())
    };
    Rest {
        plain: read(Accept::default()),
        type_errors: read(Accept {
            type_errors: true,
            ..Accept::default()
        }),
        named_errors: read(Accept {
            named_errors: true,
            ..Accept::default()
        }),
    }
}

/// Every method returns `None` for code that may throw or is not read.
struct Reader<'m, 'x, 'a> {
    module: Option<&'m Module<'x, 'a>>,
    names: Vec<Name<'x>>,
    /// Calls of functions of the same file that surround this code.
    depth: usize,
    /// Bounds the work on nested loops and calls.
    steps: usize,
    accept: Accept,
    small: Option<&'x str>,
}

impl<'m, 'x, 'a> Reader<'m, 'x, 'a> {
    fn new(module: Option<&'m Module<'x, 'a>>, accept: Accept) -> Self {
        Self {
            module,
            names: Vec::new(),
            depth: 0,
            steps: 5_000,
            accept,
            small: None,
        }
    }

    /// `name` is imported from another file of the project, and its errors are
    /// accepted.
    fn is_project_import(&self, name: &str) -> bool {
        self.accept.named_errors
            && self.bound(name).is_none()
            && matches!(
                self.module.and_then(|module| module.get(name)),
                Some(TopLevel::Import(true))
            )
    }

    fn step(&mut self) -> Option<()> {
        self.steps = self.steps.checked_sub(1)?;
        Some(())
    }

    fn body(
        &mut self,
        params: &'x FormalParameters<'a>,
        kinds: &[Kind],
        statements: &'x [Statement<'a>],
    ) -> Option<()> {
        if params.rest.is_some() {
            return None;
        }
        for (index, param) in params.items.iter().enumerate() {
            if param.initializer.is_some() {
                return None;
            }
            self.names.push(Name {
                name: bound_name(&param.pattern)?,
                kind: kinds.get(index).copied().unwrap_or(Kind::Any),
                constant: false,
                small: self.depth == 0 && self.small == Some(bound_name(&param.pattern)?),
            });
        }
        self.block(statements)
    }

    /// The body of a function that the code makes, read as if it were called.
    fn function_body(
        &mut self,
        params: &'x FormalParameters<'a>,
        statements: &'x [Statement<'a>],
    ) -> Option<()> {
        let outer = self.names.len();
        // Its parameters are not the boundary input, whatever their names.
        let small = self.small.take();
        self.body(params, &[], statements)?;
        self.small = small;
        self.names.truncate(outer);
        Some(())
    }

    fn block(&mut self, statements: &'x [Statement<'a>]) -> Option<()> {
        let outer = self.names.len();
        for statement in statements {
            // A function declaration is bound before the first statement runs.
            if let Statement::FunctionDeclaration(function) = statement {
                self.names.push(Name {
                    name: function.id.as_ref()?.name.as_str(),
                    kind: Kind::Any,
                    constant: true,
                    small: false,
                });
            }
        }
        for statement in statements {
            self.statement(statement)?;
        }
        self.names.truncate(outer);
        Some(())
    }

    fn statement(&mut self, statement: &'x Statement<'a>) -> Option<()> {
        self.step()?;
        match statement {
            Statement::ReturnStatement(result) => {
                if let Some(value) = &result.argument {
                    self.value(value)?;
                }
            }
            Statement::ExpressionStatement(item) => {
                self.value(&item.expression)?;
            }
            Statement::VariableDeclaration(item) => self.declaration(item)?,
            Statement::BlockStatement(block) => self.block(&block.body)?,
            Statement::IfStatement(branch) => {
                self.value(&branch.test)?;
                self.statement(&branch.consequent)?;
                if let Some(other) = &branch.alternate {
                    self.statement(other)?;
                }
            }
            Statement::WhileStatement(item) => self.repeated(|reader| {
                reader.value(&item.test)?;
                reader.statement(&item.body)
            })?,
            Statement::ForStatement(item) => {
                let outer = self.names.len();
                match &item.init {
                    Some(ForStatementInit::VariableDeclaration(init)) => self.declaration(init)?,
                    Some(init) => {
                        self.value(init.as_expression()?)?;
                    }
                    None => {}
                }
                self.repeated(|reader| {
                    if let Some(test) = &item.test {
                        reader.value(test)?;
                    }
                    reader.statement(&item.body)?;
                    if let Some(update) = &item.update {
                        reader.value(update)?;
                    }
                    Some(())
                })?;
                self.names.truncate(outer);
            }
            Statement::SwitchStatement(item) => {
                self.value(&item.discriminant)?;
                for case in &item.cases {
                    if let Some(test) = &case.test {
                        self.value(test)?;
                    }
                    for statement in &case.consequent {
                        // The cases share one scope, so a later case could
                        // read the name before it is set.
                        if matches!(
                            statement,
                            Statement::VariableDeclaration(_) | Statement::FunctionDeclaration(_)
                        ) {
                            return None;
                        }
                        self.statement(statement)?;
                    }
                }
            }
            // A handler that could run is read as well.
            Statement::TryStatement(item) => {
                self.block(&item.block.body)?;
                if let Some(handler) = &item.handler {
                    let outer = self.names.len();
                    if let Some(param) = &handler.param {
                        self.names.push(Name {
                            name: bound_name(&param.pattern)?,
                            kind: Kind::Any,
                            constant: false,
                            small: false,
                        });
                    }
                    self.block(&handler.body.body)?;
                    self.names.truncate(outer);
                }
                if let Some(finalizer) = &item.finalizer {
                    self.block(&finalizer.body)?;
                }
            }
            // A helper of the file that throws a literal message.
            Statement::ThrowStatement(throw) if self.accept.named_errors && self.depth > 0 => {
                self.literal_error(&throw.argument)?;
            }
            // An imported function may be handed it, and so may a caller of
            // a function of the file.
            Statement::FunctionDeclaration(function)
                if self.accept.any_function || self.accept.named_errors =>
            {
                if function.r#async || function.generator {
                    return None;
                }
                self.function_body(&function.params, &function.body.as_ref()?.statements)?;
            }
            Statement::FunctionDeclaration(_)
            | Statement::EmptyStatement(_)
            | Statement::BreakStatement(_)
            | Statement::ContinueStatement(_) => {}
            _ => return None,
        }
        Some(())
    }

    /// A later round starts from what the round before assigned.
    fn repeated(&mut self, mut round: impl FnMut(&mut Self) -> Option<()>) -> Option<()> {
        loop {
            let known = |name: &Name<'x>| (name.kind, name.small);
            let before = self.names.iter().map(known).collect::<Vec<_>>();
            round(self)?;
            if self.names.iter().map(known).eq(before) {
                return Some(());
            }
        }
    }

    fn declaration(&mut self, declaration: &'x VariableDeclaration<'a>) -> Option<()> {
        let constant = match declaration.kind {
            VariableDeclarationKind::Const => true,
            VariableDeclarationKind::Let => false,
            _ => return None,
        };
        for item in &declaration.declarations {
            let kind = match &item.init {
                Some(value) => self.value(value)?,
                None => Kind::Any,
            };
            if let Some(name) = bound_name(&item.id) {
                self.names.push(Name {
                    name,
                    kind,
                    constant,
                    small: false,
                });
                continue;
            }
            // Taking a value apart can only throw a `TypeError`.
            if !self.accept.type_errors {
                return None;
            }
            let names = match &item.id {
                BindingPattern::ObjectPattern(object) if object.rest.is_none() => object
                    .properties
                    .iter()
                    .map(|property| bound_name(&property.value).filter(|_| !property.computed))
                    .collect::<Option<Vec<_>>>()?,
                BindingPattern::ArrayPattern(array) if array.rest.is_none() => array
                    .elements
                    .iter()
                    .flatten()
                    .map(bound_name)
                    .collect::<Option<Vec<_>>>()?,
                _ => return None,
            };
            for name in names {
                self.names.push(Name {
                    name,
                    kind: Kind::Any,
                    constant,
                    small: false,
                });
            }
        }
        Some(())
    }

    /// `new RangeError("..")` with a built-in class and a literal message.
    fn literal_error(&self, thrown: &Expression<'_>) -> Option<()> {
        let Expression::NewExpression(new) = thrown else {
            return None;
        };
        let Expression::Identifier(class) = &new.callee else {
            return None;
        };
        let literal = match new.arguments.as_slice() {
            [Argument::StringLiteral(_)] => true,
            [Argument::TemplateLiteral(text)] => text.expressions.is_empty(),
            _ => false,
        };
        let class = class.name.as_str();
        (literal && super::is_builtin_error_name(class) && self.is_global(class)).then_some(())
    }

    /// A branch may not run, so a name keeps its kind only when every value
    /// it is given has that kind.
    fn assign(&mut self, name: &str, kind: Kind) -> Option<()> {
        let bound = self
            .names
            .iter_mut()
            .rev()
            .find(|bound| bound.name == name)
            .filter(|bound| !bound.constant)?;
        bound.kind = either(bound.kind, kind);
        bound.small = false;
        Some(())
    }

    fn bound(&self, name: &str) -> Option<Kind> {
        self.names
            .iter()
            .rev()
            .find(|bound| bound.name == name)
            .map(|bound| bound.kind)
    }

    /// `name` is the JavaScript global: neither the owner nor its file binds it.
    fn is_global(&self, name: &str) -> bool {
        self.bound(name).is_none() && self.module.is_some_and(|module| module.get(name).is_none())
    }

    fn arguments(&mut self, arguments: &'x [Argument<'a>]) -> Option<Vec<Kind>> {
        arguments
            .iter()
            .map(|argument| self.value(argument.as_expression()?))
            .collect()
    }

    fn value(&mut self, value: &'x Expression<'a>) -> Option<Kind> {
        self.step()?;
        let value = unwrapped(value);
        if let Some(kind) = literal_kind(value) {
            return Some(kind);
        }
        Some(match value {
            Expression::Identifier(name) => {
                let name = name.name.as_str();
                if let Some(kind) = self.bound(name) {
                    return Some(kind);
                }
                match self.module.and_then(|module| module.get(name)) {
                    Some(TopLevel::Literal(kind)) => kind,
                    Some(TopLevel::Import(_)) if self.is_project_import(name) => Kind::Any,
                    None if name == "undefined" => Kind::Any,
                    None if matches!(name, "Infinity" | "NaN") => Kind::Number,
                    // A missing global is a `ReferenceError`.
                    None if self.accept.type_errors && self.module.is_some() => Kind::Any,
                    _ => return None,
                }
            }
            Expression::TemplateLiteral(text) => {
                for part in &text.expressions {
                    self.value(part)?;
                }
                Kind::Text
            }
            Expression::UnaryExpression(unary) => {
                self.value(&unary.argument)?;
                match unary.operator {
                    UnaryOperator::Delete => return None,
                    UnaryOperator::UnaryNegation
                    | UnaryOperator::UnaryPlus
                    | UnaryOperator::BitwiseNot => Kind::Number,
                    UnaryOperator::Typeof => Kind::Text,
                    _ => Kind::Any,
                }
            }
            Expression::BinaryExpression(binary) => {
                let sides = (self.value(&binary.left)?, self.value(&binary.right)?);
                match binary.operator {
                    // Either one throws a `TypeError` or nothing.
                    BinaryOperator::In | BinaryOperator::Instanceof => {
                        if !self.accept.type_errors {
                            return None;
                        }
                        Kind::Any
                    }
                    BinaryOperator::Addition => sum(sides),
                    operator if operator.is_arithmetic() || operator.is_bitwise() => Kind::Number,
                    _ => Kind::Any,
                }
            }
            Expression::LogicalExpression(join) => {
                either(self.value(&join.left)?, self.value(&join.right)?)
            }
            Expression::ConditionalExpression(choice) => {
                self.value(&choice.test)?;
                either(
                    self.value(&choice.consequent)?,
                    self.value(&choice.alternate)?,
                )
            }
            Expression::ArrayExpression(array) => {
                for element in &array.elements {
                    match element {
                        ArrayExpressionElement::Elision(_) => {}
                        // An array or a string can be spread; anything else
                        // is a `TypeError` at worst.
                        ArrayExpressionElement::SpreadElement(spread) => {
                            let kind = self.value(&spread.argument)?;
                            if !matches!(kind, Kind::List | Kind::Text) && !self.accept.type_errors
                            {
                                return None;
                            }
                        }
                        element => {
                            self.value(element.as_expression()?)?;
                        }
                    }
                }
                Kind::List
            }
            Expression::ObjectExpression(object) => {
                for property in &object.properties {
                    self.property(property)?;
                }
                Kind::Any
            }
            // Nothing that is read here runs it. An imported function may.
            Expression::ArrowFunctionExpression(arrow) if !self.accept.named_errors => {
                if self.accept.any_function {
                    if arrow.r#async {
                        return None;
                    }
                    self.function_body(&arrow.params, &arrow.body.statements)?;
                }
                Kind::Any
            }
            Expression::FunctionExpression(function) if !self.accept.named_errors => {
                if self.accept.any_function {
                    if function.r#async || function.generator {
                        return None;
                    }
                    self.function_body(&function.params, &function.body.as_ref()?.statements)?;
                }
                Kind::Any
            }
            Expression::AssignmentExpression(item) => {
                let AssignmentTarget::AssignmentTargetIdentifier(name) = &item.left else {
                    return None;
                };
                let name = name.name.as_str();
                let old = self.bound(name)?;
                let new = self.value(&item.right)?;
                let kind = match item.operator {
                    AssignmentOperator::Assign => new,
                    AssignmentOperator::Addition => sum((old, new)),
                    operator if operator.is_logical() => either(old, new),
                    _ => Kind::Number,
                };
                self.assign(name, kind)?;
                kind
            }
            Expression::UpdateExpression(item) => {
                let SimpleAssignmentTarget::AssignmentTargetIdentifier(name) = &item.argument
                else {
                    return None;
                };
                self.assign(name.name.as_str(), Kind::Number)?;
                Kind::Number
            }
            Expression::StaticMemberExpression(member) if !member.optional => {
                let property = member.property.name.as_str();
                if let Expression::Identifier(name) = &member.object
                    && self.is_global(name.name.as_str())
                    && is_global_number(name.name.as_str(), property)
                {
                    return Some(Kind::Number);
                }
                match self.value(&member.object)? {
                    Kind::Text | Kind::List if property == "length" => Kind::Number,
                    // Reading a plain value's member: a `TypeError` at most.
                    _ if self.accept.type_errors => Kind::Any,
                    _ => return None,
                }
            }
            // An index of a string or an array reads an element or nothing.
            Expression::ComputedMemberExpression(member) if !member.optional => {
                let object = self.value(&member.object)?;
                self.value(&member.expression)?;
                if !matches!(object, Kind::Text | Kind::List) && !self.accept.type_errors {
                    return None;
                }
                Kind::Any
            }
            Expression::CallExpression(call) if !call.optional => {
                self.call(&call.callee, &call.arguments)?
            }
            Expression::NewExpression(new) => {
                let Expression::Identifier(class) = &new.callee else {
                    return None;
                };
                let class = class.name.as_str();
                if class == "Array" && self.is_global(class) {
                    return self.sized_array(&new.arguments);
                }
                if !self.is_project_import(class)
                    && (!self.is_global(class) || !is_plain_construction(class, &new.arguments))
                {
                    return None;
                }
                self.arguments(&new.arguments)?;
                Kind::Any
            }
            _ => return None,
        })
    }

    /// A whole number from 0 to 1,000: written, or the boundary input itself.
    fn is_small(&self, value: &Expression<'_>) -> bool {
        match unwrapped(value) {
            Expression::NumericLiteral(number) => is_small_number(number.value),
            Expression::Identifier(name) => self
                .names
                .iter()
                .rev()
                .find(|bound| bound.name == name.name.as_str())
                .is_some_and(|bound| bound.small),
            _ => false,
        }
    }

    /// `Array()` or `Array(n)` for a small `n`.
    fn sized_array(&mut self, given: &'x [Argument<'a>]) -> Option<Kind> {
        match given {
            [] => Some(Kind::List),
            [size] if self.is_small(size.as_expression()?) => Some(Kind::List),
            _ => None,
        }
    }

    /// `JSON.stringify` of one value that holds no `toJSON`, no BigInt and no
    /// cycle, with no replacer.
    fn stringified(&mut self, given: &'x [Argument<'a>]) -> Option<Kind> {
        let value = match given {
            [value] => value,
            [value, Argument::NullLiteral(_), Argument::NumericLiteral(_)] => value,
            _ => return None,
        };
        self.json_value(value.as_expression()?)?;
        Some(Kind::Text)
    }

    /// A number, a string, `true`, `false`, `null`, or an object or array
    /// written out from these. A name that holds an object could hold itself.
    fn json_value(&mut self, value: &'x Expression<'a>) -> Option<()> {
        self.step()?;
        match unwrapped(value) {
            Expression::BooleanLiteral(_) | Expression::NullLiteral(_) => Some(()),
            Expression::ObjectExpression(object) => {
                for property in &object.properties {
                    let ObjectPropertyKind::ObjectProperty(property) = property else {
                        return None;
                    };
                    let key = match &property.key {
                        PropertyKey::StaticIdentifier(name) => name.name.as_str(),
                        PropertyKey::StringLiteral(name) => name.value.as_str(),
                        _ => return None,
                    };
                    if property.computed
                        || property.kind != PropertyKind::Init
                        || matches!(key, "toJSON" | "__proto__")
                    {
                        return None;
                    }
                    self.json_value(&property.value)?;
                }
                Some(())
            }
            Expression::ArrayExpression(array) => {
                for element in &array.elements {
                    if !matches!(element, ArrayExpressionElement::Elision(_)) {
                        self.json_value(element.as_expression()?)?;
                    }
                }
                Some(())
            }
            value => matches!(self.value(value)?, Kind::Number | Kind::Text).then_some(()),
        }
    }

    /// `list.map((x) => ..)` and the like, over a callback written there. It
    /// runs once for each element, so it is read like a loop body.
    fn array_callback(&mut self, method: &str, given: &'x [Argument<'a>]) -> Option<Kind> {
        let (callback, rest) = given.split_first()?;
        // Without a first value `reduce` of an empty array is a `TypeError`.
        let kinds: &[Kind] = if method == "reduce" {
            match rest {
                [initial] => {
                    self.value(initial.as_expression()?)?;
                }
                [] if self.accept.type_errors => {}
                _ => return None,
            }
            &[Kind::Any, Kind::Any, Kind::Number, Kind::List]
        } else {
            self.arguments(rest)?;
            &[Kind::Any, Kind::Number, Kind::List]
        };
        let (params, body) = match unwrapped(callback.as_expression()?) {
            Expression::ArrowFunctionExpression(arrow) if !arrow.r#async => {
                (&arrow.params, &arrow.body)
            }
            Expression::FunctionExpression(function)
                if function.id.is_none() && !function.r#async && !function.generator =>
            {
                (&function.params, function.body.as_ref()?)
            }
            _ => return None,
        };
        if params.rest.is_some() {
            return None;
        }
        let outer = self.names.len();
        for (index, param) in params.items.iter().enumerate() {
            if param.initializer.is_some() {
                return None;
            }
            self.names.push(Name {
                name: bound_name(&param.pattern)?,
                kind: kinds.get(index).copied().unwrap_or(Kind::Any),
                constant: false,
                small: false,
            });
        }
        self.repeated(|reader| reader.block(&body.statements))?;
        self.names.truncate(outer);
        Some(match method {
            "map" | "filter" => Kind::List,
            _ => Kind::Any,
        })
    }

    fn property(&mut self, property: &'x ObjectPropertyKind<'a>) -> Option<()> {
        let ObjectPropertyKind::ObjectProperty(property) = property else {
            return None;
        };
        let key = match &property.key {
            PropertyKey::StaticIdentifier(name) => name.name.as_str(),
            PropertyKey::StringLiteral(name) => name.value.as_str(),
            _ => return None,
        };
        // These decide what happens when the object is made into a string.
        if property.computed
            || property.kind != PropertyKind::Init
            || matches!(key, "toString" | "valueOf" | "__proto__")
        {
            return None;
        }
        self.value(&property.value).map(|_| ())
    }

    fn call(&mut self, callee: &'x Expression<'a>, given: &'x [Argument<'a>]) -> Option<Kind> {
        match callee {
            Expression::Identifier(name) => {
                let name = name.name.as_str();
                if self.bound(name).is_some() {
                    return None;
                }
                if name == "Array" && self.is_global(name) {
                    return self.sized_array(given);
                }
                let arguments = self.arguments(given)?;
                if self.is_project_import(name) {
                    return Some(Kind::Any);
                }
                match self.module?.get(name) {
                    None => global_function(name),
                    Some(TopLevel::Function(params, statements)) if self.depth < 2 => {
                        let names = std::mem::take(&mut self.names);
                        self.depth += 1;
                        self.body(params, &arguments, statements)?;
                        self.depth -= 1;
                        self.names = names;
                        Some(Kind::Any)
                    }
                    Some(_) => None,
                }
            }
            Expression::StaticMemberExpression(member) if !member.optional => {
                let method = member.property.name.as_str();
                if let Expression::Identifier(name) = &member.object
                    && self.is_global(name.name.as_str())
                {
                    match (name.name.as_str(), method) {
                        ("JSON", "stringify") => return self.stringified(given),
                        ("Object", "keys" | "values" | "entries") => {
                            let [Argument::ObjectExpression(object)] = given else {
                                return None;
                            };
                            for property in &object.properties {
                                self.property(property)?;
                            }
                            return Some(Kind::List);
                        }
                        (object, method) => {
                            self.arguments(given)?;
                            return global_method(object, method);
                        }
                    }
                }
                if let Expression::Identifier(name) = &member.object
                    && self.is_project_import(name.name.as_str())
                {
                    self.arguments(given)?;
                    return Some(Kind::Any);
                }
                let object = self.value(&member.object)?;
                if object == Kind::List && is_array_callback_method(method) {
                    return self.array_callback(method, given);
                }
                // A small count of a written string is within every limit.
                if method == "repeat"
                    && matches!(unwrapped(&member.object), Expression::StringLiteral(_))
                    && let [count] = given
                    && self.is_small(count.as_expression()?)
                {
                    return Some(Kind::Text);
                }
                self.arguments(given)?;
                method_result(object, method, given)
            }
            _ => None,
        }
    }
}

fn is_array_callback_method(method: &str) -> bool {
    matches!(
        method,
        "map" | "filter" | "forEach" | "some" | "every" | "find" | "reduce"
    )
}

fn sum(sides: (Kind, Kind)) -> Kind {
    match sides {
        (Kind::Number, Kind::Number) => Kind::Number,
        (Kind::Text, _) | (_, Kind::Text) => Kind::Text,
        _ => Kind::Any,
    }
}

fn either(one: Kind, other: Kind) -> Kind {
    if one == other { one } else { Kind::Any }
}

fn is_plain_construction(class: &str, given: &[Argument<'_>]) -> bool {
    match (class, given) {
        ("Date", _) | ("Set" | "Map", []) | ("Set", [Argument::ArrayExpression(_)]) => true,
        ("Map", [Argument::ArrayExpression(list)]) => list
            .elements
            .iter()
            .all(|entry| matches!(entry, ArrayExpressionElement::ArrayExpression(_))),
        _ => false,
    }
}

/// Methods that return for every plain argument. `repeat`, `padStart` and a
/// `toFixed` of more than 100 digits can be a `RangeError`.
fn method_result(object: Kind, method: &str, given: &[Argument<'_>]) -> Option<Kind> {
    match (object, method, given) {
        (Kind::Number, "toString" | "toFixed" | "toLocaleString", []) => Some(Kind::Text),
        (Kind::Number, "toFixed", [Argument::NumericLiteral(digits)]) if digits.value <= 100.0 => {
            Some(Kind::Text)
        }
        (
            Kind::Text,
            "slice" | "substring" | "trim" | "trimStart" | "trimEnd" | "toUpperCase"
            | "toLowerCase" | "charAt" | "concat",
            _,
        )
        | (Kind::List, "join", _) => Some(Kind::Text),
        (Kind::Text, "charCodeAt", _)
        | (Kind::Text | Kind::List, "indexOf" | "lastIndexOf", _)
        | (Kind::List, "push" | "unshift", _) => Some(Kind::Number),
        (Kind::Text, "split", _) | (Kind::List, "slice" | "concat", _) => Some(Kind::List),
        (Kind::Text, "startsWith" | "endsWith", _)
        | (Kind::Text | Kind::List, "includes" | "at", _)
        | (Kind::List, "pop" | "shift", _) => Some(Kind::Any),
        _ => None,
    }
}

fn is_global_number(object: &str, property: &str) -> bool {
    match object {
        "Math" => matches!(property, "PI" | "E" | "LN2" | "LN10" | "SQRT2"),
        "Number" => matches!(
            property,
            "MAX_SAFE_INTEGER"
                | "MIN_SAFE_INTEGER"
                | "MAX_VALUE"
                | "MIN_VALUE"
                | "EPSILON"
                | "POSITIVE_INFINITY"
                | "NEGATIVE_INFINITY"
        ),
        _ => false,
    }
}

pub(super) fn is_small_number(value: f64) -> bool {
    value.fract() == 0.0 && (0.0..=1000.0).contains(&value)
}

fn global_function(name: &str) -> Option<Kind> {
    match name {
        "Number" | "parseInt" | "parseFloat" => Some(Kind::Number),
        "String" => Some(Kind::Text),
        "Boolean" | "isNaN" | "isFinite" => Some(Kind::Any),
        _ => None,
    }
}

fn global_method(object: &str, method: &str) -> Option<Kind> {
    match (object, method) {
        (
            "Math",
            "abs" | "ceil" | "floor" | "round" | "trunc" | "sign" | "sqrt" | "cbrt" | "max" | "min"
            | "pow" | "hypot" | "exp" | "log" | "log2" | "log10" | "sin" | "cos" | "tan" | "asin"
            | "acos" | "atan" | "atan2" | "random",
        )
        | ("Number", "parseInt" | "parseFloat") => Some(Kind::Number),
        ("Number", "isInteger" | "isSafeInteger" | "isFinite" | "isNaN")
        | ("Array", "isArray")
        | ("console", "log" | "info" | "warn" | "error" | "debug") => Some(Kind::Any),
        _ => None,
    }
}
