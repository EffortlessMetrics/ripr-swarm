//! What a whole file does to the names the version reader follows.

use super::*;
use oxc_ast_visit::{Visit, walk};

/// Methods that change their receiver.
const WRITING_METHODS: [&str; 14] = [
    "push",
    "pop",
    "shift",
    "unshift",
    "splice",
    "sort",
    "reverse",
    "fill",
    "copyWithin",
    "set",
    "add",
    "delete",
    "clear",
    "compile",
];

#[derive(Default)]
pub(super) struct FileFacts {
    /// Names assigned, updated, deleted from, or changed through a method;
    /// the root object of a written member counts.
    pub(super) written: BTreeSet<String>,
    /// `var` names, visible beyond their block.
    pub(super) hoisted: BTreeSet<String>,
    pub(super) exported: BTreeSet<String>,
    /// Modules the file mocks.
    pub(super) mocked: BTreeSet<String>,
    /// How often each name is declared, in any scope.
    declared: BTreeMap<String, usize>,
    /// References, and the ones that can only read.
    references: BTreeMap<String, usize>,
    reads: BTreeMap<String, usize>,
    /// Functions known not to change or keep an argument.
    readers: Vec<String>,
    in_target: usize,
}

impl FileFacts {
    pub(super) fn read(program: &Program<'_>, readers: &[String]) -> Self {
        let mut facts = Self {
            readers: readers.to_vec(),
            ..Self::default()
        };
        facts.visit_program(program);
        facts
    }

    /// Whether the file only reads members or items of `name`.
    pub(super) fn only_reads(&self, name: &str) -> bool {
        !self.written.contains(name)
            && self.references.get(name).copied().unwrap_or(0)
                == self.reads.get(name).copied().unwrap_or(0)
    }

    /// Whether `name` has one declaration in the whole file.
    pub(super) fn declared_once(&self, name: &str) -> bool {
        self.declared.get(name) == Some(&1)
    }

    /// The names the file refers to.
    pub(super) fn referenced(&self) -> impl Iterator<Item = &str> {
        self.references.keys().map(String::as_str)
    }

    fn reads(&mut self, expression: &Expression<'_>) {
        if let Expression::Identifier(name) = unwrapped_any(expression) {
            *self.reads.entry(name.name.to_string()).or_default() += 1;
        }
    }

    fn writes_root(&mut self, mut expression: &Expression<'_>) {
        loop {
            expression = unwrapped_any(expression);
            match expression {
                Expression::Identifier(name) => {
                    self.written.insert(name.name.to_string());
                    return;
                }
                other => match other.as_member_expression() {
                    Some(member) => expression = member.object(),
                    None => return,
                },
            }
        }
    }
}

/// [`unwrapped`] for a borrow of any length.
fn unwrapped_any<'e, 'a>(expression: &'e Expression<'a>) -> &'e Expression<'a> {
    match expression {
        Expression::ParenthesizedExpression(inner) => unwrapped_any(&inner.expression),
        Expression::TSNonNullExpression(inner) => unwrapped_any(&inner.expression),
        Expression::TSAsExpression(inner) => unwrapped_any(&inner.expression),
        other => other,
    }
}

/// `a.b` as written, for a callee of plain names.
fn dotted(expression: &Expression<'_>) -> Option<String> {
    match expression {
        Expression::Identifier(name) => Some(name.name.to_string()),
        Expression::StaticMemberExpression(member) => Some(format!(
            "{}.{}",
            dotted(&member.object)?,
            member.property.name
        )),
        _ => None,
    }
}

impl<'a> Visit<'a> for FileFacts {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        *self.references.entry(name.name.to_string()).or_default() += 1;
        if self.in_target > 0 {
            self.written.insert(name.name.to_string());
        }
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        *self.declared.entry(name.name.to_string()).or_default() += 1;
    }

    fn visit_assignment_target(&mut self, target: &AssignmentTarget<'a>) {
        self.in_target += 1;
        walk::walk_assignment_target(self, target);
        self.in_target -= 1;
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        self.in_target += 1;
        walk::walk_simple_assignment_target(self, target);
        self.in_target -= 1;
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator == UnaryOperator::Delete {
            self.writes_root(&unary.argument);
        }
        walk::walk_unary_expression(self, unary);
    }

    fn visit_member_expression(&mut self, member: &MemberExpression<'a>) {
        self.reads(member.object());
        walk::walk_member_expression(self, member);
    }

    fn visit_spread_element(&mut self, spread: &SpreadElement<'a>) {
        self.reads(&spread.argument);
        walk::walk_spread_element(self, spread);
    }

    fn visit_for_of_statement(&mut self, each: &ForOfStatement<'a>) {
        self.reads(&each.right);
        walk::walk_for_of_statement(self, each);
    }

    fn visit_binary_expression(&mut self, binary: &BinaryExpression<'a>) {
        if binary.operator == BinaryOperator::In {
            self.reads(&binary.right);
        }
        walk::walk_binary_expression(self, binary);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Some(member) = call.callee.as_member_expression()
            && let Some(method) = member.static_property_name()
        {
            if WRITING_METHODS.contains(&method) {
                self.writes_root(member.object());
            }
            if matches!(method, "mock" | "doMock" | "unstable_mockModule")
                && let Some(Argument::StringLiteral(module)) = call.arguments.first()
            {
                self.mocked.insert(module.value.to_string());
            }
        }
        let reader = dotted(&call.callee).is_some_and(|callee| {
            matches!(
                callee.as_str(),
                "expect"
                    | "Object.keys"
                    | "Object.values"
                    | "Object.entries"
                    | "Object.freeze"
                    | "Array.isArray"
            ) || self.readers.contains(&callee)
        });
        if reader {
            for argument in &call.arguments {
                if let Some(argument) = argument.as_expression() {
                    self.reads(argument);
                }
            }
        } else if let Some(Argument::Identifier(changed)) = call.arguments.first()
            && dotted(&call.callee).as_deref() == Some("Object.assign")
        {
            self.written.insert(changed.name.to_string());
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        if declaration.kind.is_var() {
            for declarator in &declaration.declarations {
                for name in declarator.id.get_binding_identifiers() {
                    self.hoisted.insert(name.name.to_string());
                }
            }
        }
        walk::walk_variable_declaration(self, declaration);
    }

    fn visit_export_named_declaration(&mut self, export: &ExportNamedDeclaration<'a>) {
        if let Some(Declaration::VariableDeclaration(declaration)) = &export.declaration {
            for declarator in &declaration.declarations {
                for name in declarator.id.get_binding_identifiers() {
                    self.exported.insert(name.name.to_string());
                }
            }
        }
        for specifier in &export.specifiers {
            self.exported.insert(specifier.local.name().to_string());
        }
        walk::walk_export_named_declaration(self, export);
    }

    fn visit_export_default_declaration(&mut self, export: &ExportDefaultDeclaration<'a>) {
        if let ExportDefaultDeclarationKind::Identifier(name) = &export.declaration {
            self.exported.insert(name.name.to_string());
        }
        walk::walk_export_default_declaration(self, export);
    }
}

/// Whether the file may replace a built-in method the interpreter stands in
/// for: `String.prototype.trim = ...`, however the prototype is reached, or a
/// project file loaded only for what it does (`import "./patch"`), which is
/// not read here.
pub(super) fn may_replace_builtins(source: &str, statements: &[Statement<'_>]) -> bool {
    if names_a_prototype(source) && PrototypeReach::of(statements) {
        return true;
    }
    let mut loads = LoadsForEffect(false);
    for statement in statements {
        loads.visit_statement(statement);
    }
    loads.0
}

fn names_a_prototype(text: &str) -> bool {
    ["prototype", "Prototype", "__proto__"]
        .iter()
        .any(|way_in| text.contains(way_in))
}

/// Whether the code can get hold of a prototype, and so write to it. Two uses
/// only ask about names: `key === "__proto__"`, and a file-level
/// `const inherited = Object.getPrototypeOf({})` that is not exported and
/// stands nowhere but in `name in inherited`. A comment is no code.
#[derive(Default)]
struct PrototypeReach {
    found: bool,
    asked: Vec<String>,
    read: Vec<String>,
}

impl PrototypeReach {
    fn of(statements: &[Statement<'_>]) -> bool {
        let mut reach = Self::default();
        for statement in statements {
            match statement {
                Statement::VariableDeclaration(variables) if variables.kind.is_const() => {
                    for declarator in &variables.declarations {
                        match declarator.id.get_binding_identifier() {
                            Some(id)
                                if declarator
                                    .init
                                    .as_ref()
                                    .is_some_and(is_prototype_of_literal) =>
                            {
                                reach.asked.push(id.name.to_string());
                            }
                            _ => reach.visit_variable_declarator(declarator),
                        }
                    }
                }
                statement => reach.visit_statement(statement),
            }
        }
        reach.found || reach.asked.iter().any(|name| reach.read.contains(name))
    }

    fn text(&mut self, text: &str) {
        self.found |= names_a_prototype(text);
    }

    /// A string is a key when it is one name, and may be code when it reads a
    /// member. A title or a value such as `"__proto__=1; Path=/"` is neither.
    fn written_text(&mut self, text: &str) {
        let one_name = text
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'));
        if one_name || text.contains(['.', '[']) {
            self.text(text);
        }
    }
}

/// `Object.getPrototypeOf({})`.
fn is_prototype_of_literal(expression: &Expression<'_>) -> bool {
    let Expression::CallExpression(call) = unwrapped_any(expression) else {
        return false;
    };
    dotted(&call.callee).as_deref() == Some("Object.getPrototypeOf")
        && matches!(
            call.arguments.as_slice(),
            [Argument::ObjectExpression(object)] if object.properties.is_empty()
        )
}

impl<'a> Visit<'a> for PrototypeReach {
    fn visit_binary_expression(&mut self, binary: &BinaryExpression<'a>) {
        let compares = binary.operator.is_equality();
        for (side, asked) in [
            (&binary.left, false),
            (&binary.right, binary.operator == BinaryOperator::In),
        ] {
            match side {
                Expression::StringLiteral(_) if compares => {}
                Expression::Identifier(_) if asked => {}
                side => self.visit_expression(side),
            }
        }
    }

    fn visit_identifier_name(&mut self, name: &IdentifierName<'a>) {
        self.text(&name.name);
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.text(&name.name);
        self.read.push(name.name.to_string());
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        self.text(&name.name);
    }

    fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
        self.written_text(&literal.value);
    }

    fn visit_template_element(&mut self, element: &TemplateElement<'a>) {
        self.written_text(&element.value.raw);
    }
}

struct LoadsForEffect(bool);

impl LoadsForEffect {
    /// The value of `expression` is dropped, so a load in it is for effect.
    fn dropped(&mut self, expression: &Expression<'_>) {
        let module = match unwrapped_any(expression) {
            Expression::AwaitExpression(awaited) => return self.dropped(&awaited.argument),
            Expression::UnaryExpression(unary) => return self.dropped(&unary.argument),
            Expression::ImportExpression(import) => Some(&import.source),
            Expression::CallExpression(call)
                if dotted(&call.callee).as_deref() == Some("require") =>
            {
                call.arguments.first().and_then(Argument::as_expression)
            }
            _ => return,
        };
        self.0 |= match module {
            Some(Expression::StringLiteral(module)) => is_project_code(&module.value),
            _ => true,
        };
    }
}

impl<'a> Visit<'a> for LoadsForEffect {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        self.0 |= import
            .specifiers
            .as_ref()
            .is_none_or(|names| names.is_empty())
            && is_project_code(&import.source.value);
    }

    fn visit_expression_statement(&mut self, statement: &ExpressionStatement<'a>) {
        self.dropped(&statement.expression);
        walk::walk_expression_statement(self, statement);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        // `beforeAll(() => import("./patch"))`: whoever calls it drops it.
        if arrow.expression
            && let Some(Statement::ExpressionStatement(only)) = arrow.body.statements.first()
        {
            self.dropped(&only.expression);
        }
        walk::walk_arrow_function_expression(self, arrow);
    }
}

/// Whether `module` names code of the project: a relative path or a usual
/// path alias, and no style sheet, image or data file.
fn is_project_code(module: &str) -> bool {
    const ASSETS: [&str; 14] = [
        "css", "scss", "sass", "less", "styl", "stylus", "pcss", "postcss", "svg", "png", "jpg",
        "gif", "json", "html",
    ];
    let path = module.split('?').next().unwrap_or(module);
    let extension = path
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map_or("", |(_, extension)| extension);
    [".", "/", "@/", "~", "#"]
        .iter()
        .any(|start| path.starts_with(start))
        && !ASSETS.contains(&extension)
}

/// The literals written on one line.
#[derive(Default)]
pub(super) struct LineLiterals {
    pub(super) words: Vec<String>,
    pub(super) numbers: Vec<f64>,
    /// The line reads a missing value: `??`, `undefined` or `null`.
    pub(super) fallback: bool,
    line: Range<u32>,
}

impl LineLiterals {
    pub(super) fn read(program: &Program<'_>, line: &Range<u32>) -> Self {
        let mut literals = Self {
            line: line.clone(),
            ..Self::default()
        };
        literals.visit_program(program);
        literals
    }

    fn holds(&self, span: oxc_span::Span) -> bool {
        span.start >= self.line.start && span.end <= self.line.end
    }

    fn word(&mut self, word: &str) {
        if !word.is_empty() && self.words.len() < 6 && !self.words.iter().any(|known| known == word)
        {
            self.words.push(word.to_string());
        }
    }
}

impl<'a> Visit<'a> for LineLiterals {
    fn visit_logical_expression(&mut self, logical: &LogicalExpression<'a>) {
        self.fallback |= logical.operator == LogicalOperator::Coalesce && self.holds(logical.span);
        walk::walk_logical_expression(self, logical);
    }

    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        self.fallback |= identifier.name == "undefined" && self.holds(identifier.span);
    }

    fn visit_null_literal(&mut self, literal: &NullLiteral) {
        self.fallback |= self.holds(literal.span);
    }

    fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
        if self.holds(literal.span) {
            self.word(literal.value.as_str());
        }
    }

    fn visit_numeric_literal(&mut self, literal: &NumericLiteral<'a>) {
        if self.holds(literal.span) && self.numbers.len() < 4 {
            self.numbers.push(literal.value);
        }
    }

    fn visit_reg_exp_literal(&mut self, literal: &RegExpLiteral<'a>) {
        if !self.holds(literal.span) {
            return;
        }
        // The plain text runs of the pattern, and a space for `\s`.
        let pattern = literal.regex.pattern.text.as_str();
        if pattern.contains("\\s") {
            self.word(" ");
        }
        let mut run = String::new();
        let mut letters = pattern.chars();
        while let Some(letter) = letters.next() {
            match letter {
                '\\' => match letters.next() {
                    Some(escaped) if !escaped.is_ascii_alphanumeric() => run.push(escaped),
                    _ => self.word(&std::mem::take(&mut run)),
                },
                '^' | '$' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|' => {
                    self.word(&std::mem::take(&mut run));
                }
                plain => run.push(plain),
            }
        }
        self.word(&run);
    }
}

/// Whether an import of `name` binds the file's own `name`.
pub(super) fn exports_under_its_name(program: &Program<'_>, name: &str) -> bool {
    let mut own = false;
    for statement in &program.body {
        let Statement::ExportNamedDeclaration(export) = statement else {
            continue;
        };
        own |= match &export.declaration {
            Some(Declaration::FunctionDeclaration(function)) => {
                function.id.as_ref().is_some_and(|id| id.name == name)
            }
            Some(Declaration::ClassDeclaration(class)) => {
                class.id.as_ref().is_some_and(|id| id.name == name)
            }
            Some(Declaration::VariableDeclaration(variables)) => variables
                .declarations
                .iter()
                .filter_map(|declarator| declarator.id.get_binding_identifier())
                .any(|id| id.name == name),
            _ => false,
        };
        for specifier in &export.specifiers {
            if specifier.exported.name() == name {
                if export.source.is_some() || specifier.local.name() != name {
                    return false;
                }
                own = true;
            }
        }
    }
    own
}

/// The number, text and boolean literals of `program`, with their places.
pub(super) fn literals_of<'a>(program: &Program<'a>) -> Vec<(oxc_span::Span, Value<'a>)> {
    #[derive(Default)]
    struct Literals<'a>(Vec<(oxc_span::Span, Value<'a>)>);
    impl<'a> Visit<'a> for Literals<'a> {
        fn visit_numeric_literal(&mut self, number: &NumericLiteral<'a>) {
            self.0.push((number.span, Value::Num(number.value)));
        }
        fn visit_boolean_literal(&mut self, flag: &BooleanLiteral) {
            self.0.push((flag.span, Value::Bool(flag.value)));
        }
        fn visit_string_literal(&mut self, string: &StringLiteral<'a>) {
            self.0
                .extend(text(string.value.to_string()).map(|value| (string.span, value)));
        }
    }
    let mut literals = Literals::default();
    literals.visit_program(program);
    literals.0
}
