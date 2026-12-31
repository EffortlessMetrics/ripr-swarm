//! What a whole file does to the names the version reader follows.

use super::*;
use interpreter::Binding;
use oxc_ast_visit::{Visit, walk};
use values::builtin;

/// Methods that change their receiver.
pub(super) const WRITING_METHODS: [&str; 14] = [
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
    /// The part of `written` that is more than `name = value`.
    pub(super) mutated: BTreeSet<String>,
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
    /// `const b = a`: the second names by the first.
    second_names: BTreeMap<String, Vec<String>>,
    /// Functions known not to change or keep an argument.
    readers: Vec<String>,
    /// Names a statement calls a method of and drops the result.
    commanded: BTreeSet<String>,
    in_target: usize,
    /// See [`FileFacts::keeps_builtins`].
    hands_on_a_builtin: bool,
    /// The same for a prototype, but for one that is used up where it stands
    /// (`Object.prototype.toString.call(x)`, `p === Array.prototype`) and one
    /// that a `const` holds, whose names are kept here.
    hands_on_a_prototype: bool,
    prototypes: Vec<String>,
    used_up: BTreeSet<(u32, u32)>,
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
        self.only_reads_through(name, 0)
    }

    fn only_reads_through(&self, name: &str, depth: usize) -> bool {
        depth < 4
            && !self.mutated.contains(name)
            && self.references.get(name).copied().unwrap_or(0)
                == self.reads.get(name).copied().unwrap_or(0)
            && self
                .second_names
                .get(name)
                .into_iter()
                .flatten()
                .all(|second| self.only_reads_through(second, depth + 1))
    }

    /// Whether no statement only calls a method of `name` (`order.close();`).
    pub(super) fn only_asks(&self, name: &str) -> bool {
        !self.commanded.contains(name)
            && self
                .second_names
                .get(name)
                .into_iter()
                .flatten()
                .all(|second| !self.commanded.contains(second))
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
    pub(super) fn keeps_builtins(&self) -> bool {
        !self.hands_on_a_builtin
            && !BUILTINS.iter().any(|name| self.written.contains(*name))
            && !self
                .prototypes
                .iter()
                .any(|name| self.written.contains(name) || self.mutated.contains(name))
            && !self.hands_on_a_prototype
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

    fn uses_up(&mut self, expression: &Expression<'_>) {
        let span = unwrapped_any(expression).span();
        self.used_up.insert((span.start, span.end));
    }

    /// `expression` reaches a prototype; `false` where it is used up.
    fn hands_on(&self, span: oxc_span::Span) -> bool {
        !self.used_up.contains(&(span.start, span.end))
    }

    fn reads(&mut self, expression: &Expression<'_>) {
        if let Expression::Identifier(name) = unwrapped_any(expression) {
            *self.reads.entry(name.name.to_string()).or_default() += 1;
        }
    }

    /// Reads the names a literal is built of (`[first, { second }]`), which
    /// `holder` then holds as well.
    fn reads_parts(&mut self, expression: &Expression<'_>, holder: Option<&str>) {
        match unwrapped_any(expression) {
            Expression::Identifier(name) => {
                self.reads(expression);
                if let Some(holder) = holder {
                    let seconds = self.second_names.entry(name.name.to_string());
                    seconds.or_default().push(holder.to_string());
                }
            }
            Expression::ArrayExpression(list) => {
                for element in &list.elements {
                    if let Some(element) = element.as_expression() {
                        self.reads_parts(element, holder);
                    }
                }
            }
            Expression::ObjectExpression(object) => {
                for property in &object.properties {
                    if let ObjectPropertyKind::ObjectProperty(property) = property {
                        self.reads_parts(&property.value, holder);
                    }
                }
            }
            _ => {}
        }
    }

    fn writes_root(&mut self, mut expression: &Expression<'_>) {
        loop {
            expression = unwrapped_any(expression);
            match expression {
                Expression::Identifier(name) => {
                    self.written.insert(name.name.to_string());
                    self.mutated.insert(name.name.to_string());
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

/// How often `statements` give the variable `name` another value.
pub(super) fn assignments(statements: &[Statement<'_>], name: &str) -> usize {
    struct Assignments<'n> {
        name: &'n str,
        found: usize,
        in_target: usize,
    }
    impl<'a> Visit<'a> for Assignments<'_> {
        fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
            self.found += usize::from(self.in_target > 0 && name.name == self.name);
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
    }
    let mut assignments = Assignments {
        name,
        found: 0,
        in_target: 0,
    };
    for statement in statements {
        assignments.visit_statement(statement);
    }
    assignments.found
}

/// Whether a statement of `program` takes up exactly `span`.
pub(super) fn is_statement(program: &Program<'_>, span: oxc_span::Span) -> bool {
    struct Statements {
        span: oxc_span::Span,
        found: bool,
    }
    impl<'a> Visit<'a> for Statements {
        fn visit_statement(&mut self, statement: &Statement<'a>) {
            self.found |= statement.span() == self.span;
            walk::walk_statement(self, statement);
        }
    }
    let mut statements = Statements { span, found: false };
    statements.visit_program(program);
    statements.found
}

fn called_member<'c>(call: &'c CallExpression<'_>) -> Option<&'c str> {
    call.callee.as_member_expression()?.static_property_name()
}

/// Whether `expression` ends a chain that starts with `expect(..)`.
pub(super) fn is_matcher(mut expression: &Expression<'_>) -> bool {
    loop {
        match expression {
            Expression::CallExpression(call) => {
                return matches!(&call.callee, Expression::Identifier(name) if name.name == "expect");
            }
            other => match other.as_member_expression() {
                Some(member) => expression = member.object(),
                None => return false,
            },
        }
    }
}

/// The names a line reads, and those it declares itself. A type is no value.
#[derive(Default)]
pub(super) struct LineNames {
    pub(super) read: Vec<String>,
    pub(super) own: Vec<String>,
}

impl<'a> Visit<'a> for LineNames {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.read.push(name.name.to_string());
    }
    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        self.own.push(name.name.to_string());
    }
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
}

impl<'a> Visit<'a> for FileFacts {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        *self.references.entry(name.name.to_string()).or_default() += 1;
        if self.in_target > 0 {
            self.written.insert(name.name.to_string());
            self.mutated.insert(name.name.to_string());
        }
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        *self.declared.entry(name.name.to_string()).or_default() += 1;
    }

    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        self.hands_on_a_builtin |=
            import.specifiers.is_none() && import.source.value.starts_with('.');
        walk::walk_import_declaration(self, import);
    }

    fn visit_variable_declarator(&mut self, declared: &VariableDeclarator<'a>) {
        if let Some(value) = &declared.init
            && let Expression::Identifier(name) = unwrapped_any(value)
        {
            self.hands_on_a_builtin |= BUILTINS.contains(&name.name.as_str());
        }
        if let Some(value) = &declared.init
            && declared.kind.is_const()
            && let BindingPattern::BindingIdentifier(name) = &declared.id
            && let Expression::CallExpression(call) = unwrapped_any(value)
            && called_member(call) == Some("getPrototypeOf")
        {
            self.uses_up(value);
            self.prototypes.push(name.name.to_string());
        }
        walk::walk_variable_declarator(self, declared);
    }

    fn visit_assignment_target(&mut self, target: &AssignmentTarget<'a>) {
        if let AssignmentTarget::AssignmentTargetIdentifier(name) = target {
            self.written.insert(name.name.to_string());
            return;
        }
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
        self.uses_up(member.object());
        let span = member.span();
        self.hands_on_a_prototype |= match member.static_property_name() {
            Some("__proto__") => true,
            Some("prototype") => self.hands_on(span),
            _ => false,
        };
        walk::walk_member_expression(self, member);
    }

    fn visit_spread_element(&mut self, spread: &SpreadElement<'a>) {
        self.reads(&spread.argument);
        walk::walk_spread_element(self, spread);
    }

    fn visit_for_in_statement(&mut self, each: &ForInStatement<'a>) {
        self.reads(&each.right);
        walk::walk_for_in_statement(self, each);
    }

    fn visit_for_of_statement(&mut self, each: &ForOfStatement<'a>) {
        self.reads(&each.right);
        walk::walk_for_of_statement(self, each);
    }

    fn visit_binary_expression(&mut self, binary: &BinaryExpression<'a>) {
        if binary.operator == BinaryOperator::In {
            self.reads(&binary.right);
        }
        if binary.operator.is_equality() {
            self.uses_up(&binary.left);
            self.uses_up(&binary.right);
        }
        walk::walk_binary_expression(self, binary);
    }

    fn visit_expression_statement(&mut self, statement: &ExpressionStatement<'a>) {
        let mut expression = unwrapped_any(&statement.expression);
        if !is_matcher(expression) {
            loop {
                expression = unwrapped_any(match expression {
                    Expression::AwaitExpression(awaited) => &awaited.argument,
                    Expression::CallExpression(call) => &call.callee,
                    Expression::Identifier(name) => {
                        self.commanded.insert(name.name.to_string());
                        break;
                    }
                    other => match other.as_member_expression() {
                        Some(member) => member.object(),
                        None => break,
                    },
                });
            }
        }
        walk::walk_expression_statement(self, statement);
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        if dotted(&new.callee).is_some_and(|class| self.readers.contains(&class)) {
            for argument in &new.arguments {
                if let Some(argument) = argument.as_expression() {
                    self.reads_parts(argument, None);
                }
            }
        }
        walk::walk_new_expression(self, new);
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        self.hands_on_a_prototype |= property.key.static_name().as_deref() == Some("__proto__");
        walk::walk_object_property(self, property);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.hands_on_a_prototype |= match called_member(call) {
            Some("getPrototypeOf") => self.hands_on(call.span),
            Some("setPrototypeOf") => true,
            _ => false,
        };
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
                    | "JSON.stringify"
            ) || self.readers.contains(&callee)
                // Printing a value leaves it as it is.
                || callee.strip_prefix("console.").is_some_and(|name| !name.contains('.'))
                // A test runner reads its table.
                || ["it", "test", "describe"]
                    .iter()
                    .any(|runner| callee.strip_prefix(runner) == Some(".each"))
        }) || call.callee.is_member_expression() && is_matcher(&call.callee);
        if reader {
            for argument in &call.arguments {
                if let Some(argument) = argument.as_expression() {
                    self.reads_parts(argument, None);
                }
            }
        } else if let Some(Argument::Identifier(changed)) = call.arguments.first()
            && dotted(&call.callee).as_deref() == Some("Object.assign")
        {
            self.written.insert(changed.name.to_string());
            self.mutated.insert(changed.name.to_string());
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
        for declarator in &declaration.declarations {
            if let (true, BindingPattern::BindingIdentifier(second), Some(first)) = (
                declaration.kind.is_const(),
                &declarator.id,
                &declarator.init,
            ) {
                self.reads_parts(first, Some(second.name.as_str()));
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

/// The literals written on one line, and after them the ones on the owner's
/// other lines: a changed default may decide only above a limit written there.
#[derive(Default)]
pub(super) struct LineLiterals {
    pub(super) words: Vec<String>,
    pub(super) numbers: Vec<f64>,
    /// Names of the members the code writes in an object literal or reads.
    pub(super) names: Vec<String>,
    /// The line or the owner reads a missing value: `??`, `undefined` or `null`.
    pub(super) fallback: bool,
    /// Texts that tell a built-in the code calls from a near twin.
    pub(super) telling: BTreeSet<&'static str>,
    /// The code calls `Object.is`, which tells `-0` from `0`.
    pub(super) asks_identity: bool,
    line: Range<u32>,
    /// How many words and numbers may be held so far.
    limits: (usize, usize),
}

impl LineLiterals {
    /// The literals of the changed line, then of the owner, then of the
    /// file: a loop bound or a named limit often stands on another line.
    pub(super) fn read(program: &Program<'_>, line: &Range<u32>, owner: oxc_span::Span) -> Self {
        let mut literals = Self::default();
        for (range, words, numbers) in [
            (line.clone(), 6, 4),
            (owner.start..owner.end, 8, 7),
            (0..u32::MAX, 8, 10),
        ] {
            literals.line = range;
            literals.limits = (words, numbers);
            let fallback = literals.fallback;
            literals.visit_program(program);
            if literals.line.end == u32::MAX {
                // A missing value read elsewhere in the file says nothing here.
                literals.fallback = fallback;
            }
        }
        literals
    }

    /// The literals of both versions.
    pub(super) fn joined(&self, other: &Self) -> Self {
        fn merged<T: Clone + PartialEq>(first: &[T], second: &[T]) -> Vec<T> {
            let mut all = first.to_vec();
            for item in second {
                if !all.contains(item) {
                    all.push(item.clone());
                }
            }
            all
        }
        Self {
            words: merged(&self.words, &other.words),
            numbers: merged(&self.numbers, &other.numbers),
            names: merged(&self.names, &other.names),
            telling: &self.telling | &other.telling,
            asks_identity: self.asks_identity || other.asks_identity,
            ..Self::default()
        }
    }

    fn holds(&self, span: oxc_span::Span) -> bool {
        span.start >= self.line.start && span.end <= self.line.end
    }

    fn name(&mut self, name: &IdentifierName<'_>) {
        if self.holds(name.span)
            && self.names.len() < self.limits.0
            && !self.names.iter().any(|known| known == name.name.as_str())
        {
            self.names.push(name.name.to_string());
        }
    }

    fn number(&mut self, number: f64) {
        if self.numbers.len() < self.limits.1
            && !self
                .numbers
                .iter()
                .any(|known| known.total_cmp(&number).is_eq())
        {
            self.numbers.push(number);
        }
    }

    fn calls(&mut self, name: &str) {
        match name {
            "parseInt" => self.telling.insert("0x10"),
            "parseFloat" => self.telling.insert("1.5"),
            "replace" | "replaceAll" => self.telling.insert("$&"),
            _ => false,
        };
        // Digits after the point and digits in all agree below ten.
        if matches!(name, "toFixed" | "toPrecision") {
            self.number(1234.5);
        }
    }

    fn word(&mut self, word: &str) {
        if !word.is_empty()
            && self.words.len() < self.limits.0
            && !self.words.iter().any(|known| known == word)
        {
            self.words.push(word.to_string());
        }
    }
}

impl<'a> Visit<'a> for LineLiterals {
    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        if let PropertyKey::StaticIdentifier(name) = &property.key {
            self.name(name);
        }
        walk::walk_object_property(self, property);
    }

    fn visit_binding_property(&mut self, property: &BindingProperty<'a>) {
        if let PropertyKey::StaticIdentifier(name) = &property.key {
            self.name(name);
        }
        walk::walk_binding_property(self, property);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if matches!(member.object, Expression::Identifier(_)) {
            self.name(&member.property);
        }
        self.calls(member.property.name.as_str());
        self.asks_identity |=
            member.property.name == "is" && member.object.is_specific_id("Object");
        walk::walk_static_member_expression(self, member);
    }

    fn visit_big_int_literal(&mut self, literal: &BigIntLiteral<'a>) {
        if let Ok(value) = literal.value.parse::<u32>()
            && self.holds(literal.span)
        {
            self.number(f64::from(value));
        }
    }

    fn visit_logical_expression(&mut self, logical: &LogicalExpression<'a>) {
        self.fallback |= logical.operator == LogicalOperator::Coalesce && self.holds(logical.span);
        walk::walk_logical_expression(self, logical);
    }

    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        self.fallback |= identifier.name == "undefined" && self.holds(identifier.span);
        self.calls(identifier.name.as_str());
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
        if self.holds(literal.span) {
            self.number(literal.value);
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
