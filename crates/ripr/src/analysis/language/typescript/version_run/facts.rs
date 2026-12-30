//! What a whole file does to the names the version reader follows.

use super::*;
use interpreter::Binding;
use oxc_ast_visit::{Visit, walk};
use values::builtin;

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

/// Built-in objects whose functions the reader runs as the language has them.
const BUILTINS: [&str; 10] = [
    "Array",
    "Boolean",
    "JSON",
    "Math",
    "Number",
    "Object",
    "Reflect",
    "RegExp",
    "String",
    "globalThis",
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
    /// The references that cannot hand out an array or object held inside.
    inner_reads: BTreeMap<String, usize>,
    /// Functions known not to change or keep an argument.
    readers: Vec<String>,
    in_target: usize,
    /// See [`FileFacts::keeps_builtins`].
    hands_on_a_builtin: bool,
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

    /// Whether no line of the file can hold a part of `name` to change it
    /// there (`const user = input.user; user.name = "a"`): each reference is
    /// looked at in an `expect(..)`, goes to a function known only to read, or
    /// is an operand.
    pub(super) fn keeps_parts(&self, name: &str) -> bool {
        self.references.get(name).copied().unwrap_or(0)
            == self.inner_reads.get(name).copied().unwrap_or(0)
    }

    /// Whether `name` has one declaration in the whole file.
    pub(super) fn declared_once(&self, name: &str) -> bool {
        self.declared.get(name) == Some(&1)
    }

    /// Whether `Boolean` can be anything but the built-in function here.
    pub(super) fn replaces_boolean(&self) -> bool {
        self.declared.contains_key("Boolean") || self.written.contains("Boolean")
    }

    /// Whether the built-in functions are the language's own as far as the file
    /// shows: it writes to none, keeps none under another name, reaches no
    /// prototype, and imports no local module for its effect alone
    /// (`import "./setup"`). See also [`FileFacts::own_builtins`].
    pub(super) fn keeps_builtins(&self, source: &str) -> bool {
        !self.hands_on_a_builtin
            && !BUILTINS.iter().any(|name| self.written.contains(*name))
            && !["prototype", "getPrototypeOf", "__proto__"]
                .iter()
                .any(|name| source.contains(name))
    }

    /// The names of built-ins that the file declares again somewhere. Where a
    /// run finds no nearer meaning for one, it reads neither.
    pub(super) fn own_builtins<'a>(&self) -> impl Iterator<Item = (&'a str, Binding<'a>)> {
        ["undefined", "NaN", "Infinity"]
            .into_iter()
            .chain(self.declared.keys().filter_map(|name| builtin(name)))
            .filter(|name| self.declared.contains_key(*name))
            .map(|name| (name, Binding::Unread))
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

    /// `expression`, a name or a member of one, is used up where it stands.
    fn reads_inside(&mut self, mut expression: &Expression<'_>) {
        loop {
            expression = unwrapped_any(expression);
            match expression {
                Expression::Identifier(name) => {
                    *self.inner_reads.entry(name.name.to_string()).or_default() += 1;
                    return;
                }
                other => match other.as_member_expression() {
                    Some(member) => expression = member.object(),
                    None => return,
                },
            }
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

    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        self.hands_on_a_builtin |=
            import.specifiers.is_none() && is_project_code(&import.source.value);
        walk::walk_import_declaration(self, import);
    }

    fn visit_variable_declarator(&mut self, declared: &VariableDeclarator<'a>) {
        if let Some(value) = &declared.init
            && let Expression::Identifier(name) = unwrapped_any(value)
        {
            self.hands_on_a_builtin |= BUILTINS.contains(&name.name.as_str());
        }
        walk::walk_variable_declarator(self, declared);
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
        self.reads_inside(&binary.left);
        self.reads_inside(&binary.right);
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
        // `Object.values(input)` hands the parts on; the others do not.
        let keeps_parts = !matches!(
            dotted(&call.callee).as_deref(),
            Some("Object.values" | "Object.entries" | "Object.freeze")
        );
        if reader {
            for argument in &call.arguments {
                if let Some(argument) = argument.as_expression() {
                    self.reads(argument);
                    if keeps_parts {
                        self.reads_inside(argument);
                    }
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
    if ["prototype", "Prototype", "__proto__"]
        .iter()
        .any(|way_in| source.contains(way_in))
    {
        return true;
    }
    let mut loads = LoadsForEffect(false);
    for statement in statements {
        loads.visit_statement(statement);
    }
    loads.0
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

/// The literals written on one line, and after them the ones on the owner's
/// other lines: a changed default may decide only above a limit written there.
#[derive(Default)]
pub(super) struct LineLiterals {
    pub(super) words: Vec<String>,
    pub(super) numbers: Vec<f64>,
    /// The line reads a missing value: `??`, `undefined` or `null`.
    pub(super) fallback: bool,
    line: Range<u32>,
}

impl LineLiterals {
    pub(super) fn read(program: &Program<'_>, line: &Range<u32>, owner: Range<u32>) -> Self {
        let on = |line: Range<u32>| {
            let mut literals = Self {
                line,
                ..Self::default()
            };
            literals.visit_program(program);
            literals
        };
        let mut literals = on(line.clone());
        let others = on(owner);
        literals.words.extend(others.words);
        literals.numbers.extend(others.numbers);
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
        let known = self
            .numbers
            .iter()
            .any(|known| known.total_cmp(&literal.value).is_eq());
        if self.holds(literal.span) && !known && self.numbers.len() < 6 {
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

/// A literal of a program, by its place and its node.
pub(super) struct Literal<'a> {
    pub(super) span: oxc_span::Span,
    pub(super) node: *const (),
    pub(super) value: Value<'a>,
}

/// The number, text and boolean literals of `program`.
pub(super) fn literals_of<'a>(program: &Program<'a>) -> Vec<Literal<'a>> {
    #[derive(Default)]
    struct Literals<'a>(Vec<Literal<'a>>);
    impl<'a> Literals<'a> {
        fn add<T>(&mut self, node: &T, span: oxc_span::Span, value: Option<Value<'a>>) {
            self.0.extend(value.map(|value| Literal {
                span,
                node: std::ptr::from_ref(node).cast(),
                value,
            }));
        }
    }
    impl<'a> Visit<'a> for Literals<'a> {
        fn visit_numeric_literal(&mut self, number: &NumericLiteral<'a>) {
            self.add(number, number.span, Some(Value::Num(number.value)));
        }
        fn visit_boolean_literal(&mut self, flag: &BooleanLiteral) {
            self.add(flag, flag.span, Some(Value::Bool(flag.value)));
        }
        fn visit_string_literal(&mut self, string: &StringLiteral<'a>) {
            self.add(string, string.span, text(string.value.to_string()));
        }
    }
    let mut literals = Literals::default();
    literals.visit_program(program);
    literals.0
}
