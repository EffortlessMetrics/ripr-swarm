//! RIPR-SPEC-0243, changed-line shapes: a mocked method receives a text that
//! stands only on the changed line (#21389).
//!
//! ```js
//! useEffect(() => {
//!   devtools.setPosition(position || "bottom"); // added or replaced
//! });
//! ```
//!
//! A test that replaces `setPosition` with a mock and asserts
//! `expect(setPositionMock).toHaveBeenCalledWith("bottom")` passes only when
//! some call hands that text over. When the text stands nowhere else (not in
//! the rest of the module, not in its old version, not in what the test
//! gives, not in the project files either imports), only the changed line can
//! be that call, so the assertion fails on the old version.
//!
//! [`handed_text`] reads the owner's module, [`expects_text`] the test file.
//! Both give up on what they do not know.

use super::bounded_read::read_small_source;
use super::result_reach::Versions;
use super::setup_file_mocks::module_file_candidates;
use super::*;
use oxc_ast::ast::{
    Argument, AssignmentTarget, BindingPattern, CallExpression, ImportDeclaration, JSXAttribute,
    JSXAttributeItem, JSXAttributeName, JSXAttributeValue, JSXElementName, JSXOpeningElement,
    LogicalOperator, ObjectProperty, ObjectPropertyKind, PropertyDefinition, StringLiteral,
    TemplateLiteral, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::Span;
use std::collections::{BTreeMap, BTreeSet};

/// Project files read behind the owner's module and the test file.
const MAX_FILES: usize = 60;

/// The changed line `receiver.method(input || "text")`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Handed {
    method: String,
    text: String,
    /// The property names the input is read by: `position` for
    /// `props.position` and for `const { position } = props`.
    inputs: BTreeSet<String>,
}

/// A related test that expects a mock to receive the changed line's text.
pub(super) struct Observer {
    /// Its place among the related tests.
    pub(super) index: usize,
    text: String,
}

impl Observer {
    fn is_expected_by(&self, assertion: &TypeScriptAssertion) -> bool {
        // `toHaveBeenCalledWith` states its arguments in the payload, the
        // other matchers only in the expected value.
        assertion
            .mock_payload
            .as_ref()
            .map(|payload| payload.expected.as_str())
            .or(assertion.expected_value_or_variant.as_deref())
            .is_some_and(|expected| expected.trim_matches(['"', '\'', '`']) == self.text)
    }

    /// The related tests, with the call assertion that tells the versions
    /// apart as strong as an exact value.
    pub(super) fn tests(
        &self,
        candidates: &[TypeScriptRelatedCandidate<'_>],
    ) -> Vec<TypeScriptTest> {
        candidates
            .iter()
            .enumerate()
            .map(|(index, candidate)| {
                let mut test = candidate.test.clone();
                if index == self.index {
                    for assertion in &mut test.assertions {
                        if is_called_with(&assertion.matcher) && self.is_expected_by(assertion) {
                            assertion.oracle_strength = OracleStrength::Strong;
                        }
                    }
                }
                test
            })
            .collect()
    }
}

/// The first of `candidates` that expects a mock to receive a text only the
/// changed `line` holds.
pub(super) fn observer(
    owner: &TypeScriptOwner,
    versions: &Versions,
    line: usize,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<Observer> {
    let root = workspace_root?;
    if owner.class_name.is_some() {
        return None;
    }
    let handed = handed_text(&owner.file, versions.new_source(), line, &owner.name)?;
    if !old_version_cannot_give(&owner.file, versions.old_source(), &handed) {
        return None;
    }
    if !files_behind(root, &owner.file, None)?
        .iter()
        .all(|(file, source)| {
            facts(file, source).is_some_and(|facts| {
                !facts.holds(&handed.text) && facts.calls_of(&handed.method).next().is_none()
            })
        })
    {
        return None;
    }
    let mut read: BTreeMap<&Path, bool> = BTreeMap::new();
    let index = candidates.iter().position(|candidate| {
        let test = candidate.test;
        let imports_owner = |import: &TypeScriptImport| {
            import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
        };
        let locals: BTreeSet<String> = test
            .imports_in_file
            .iter()
            .filter(|import| imports_owner(import))
            .map(|import| import.local.clone())
            .collect();
        !locals.is_empty()
            && test
                .assertions
                .iter()
                .any(|assertion| is_called_with(&assertion.matcher))
            && *read.entry(test.file.as_path()).or_insert_with(|| {
                files_behind(root, &test.file, Some(&owner.file)).is_some_and(|files| {
                    files.iter().all(|(file, source)| {
                        facts(file, source).is_some_and(|facts| {
                            !facts.holds(&handed.text) && !facts.uses.contains(&owner.name)
                        })
                    })
                })
            })
            && read_small_source(root, &test.file)
                .is_some_and(|source| expects_text(test, &source, &handed, &locals))
    })?;
    Some(Observer {
        index,
        text: handed.text,
    })
}

fn is_called_with(matcher: &str) -> bool {
    matches!(
        matcher,
        "toHaveBeenCalledWith" | "toHaveBeenLastCalledWith" | "toBeCalledWith" | "lastCalledWith"
    )
}

/// The project files `file` imports, directly or not, apart from `except`.
/// `None` when an import may be a project file but its file is not found.
fn files_behind(root: &Path, file: &Path, except: Option<&Path>) -> Option<Vec<(PathBuf, String)>> {
    let mut found: Vec<(PathBuf, String)> = Vec::new();
    let mut open = vec![(file.to_path_buf(), read_small_source(root, file)?)];
    let mut seen = BTreeSet::from([normalized_path(file)]);
    if let Some(except) = except {
        seen.insert(normalized_path(except));
    }
    while let Some((importer, source)) = open.pop() {
        for specifier in facts(&importer, &source)?.imports {
            if is_package_name(&specifier) {
                continue;
            }
            let parts = super::discovery::resolve_relative_specifier(&importer, &specifier)?;
            let next = module_file_candidates(&parts.join("/"))
                .into_iter()
                .map(PathBuf::from)
                .find(|candidate| root.join(candidate).is_file())?;
            if seen.insert(normalized_path(&next)) {
                if found.len() >= MAX_FILES {
                    return None;
                }
                let source = read_small_source(root, &next)?;
                found.push((next.clone(), source.clone()));
                open.push((next, source));
            }
        }
    }
    Some(found)
}

/// `react` or `@scope/name`, not `./x`, `@/x`, `~/x`, `#x` or `/x`.
fn is_package_name(specifier: &str) -> bool {
    let name = specifier.strip_prefix('@').unwrap_or(specifier);
    name.starts_with(|first: char| first.is_ascii_alphanumeric())
        && (!specifier.starts_with('@') || name.contains('/'))
        && !matches!(
            name.split('/').next(),
            Some("src" | "app" | "lib" | "test" | "tests")
        )
}

/// What the changed line hands over, when it is one call whose only argument
/// is a text or falls back to one, no other call in the module has the
/// method's name, and nothing else in the module holds the text.
fn handed_text(file: &Path, source: &str, line: usize, owner: &str) -> Option<Handed> {
    let start = source
        .split_inclusive('\n')
        .take(line.checked_sub(1)?)
        .map(str::len)
        .sum::<usize>();
    let row = source.get(start..)?.lines().next()?;
    let begin = start + (row.len() - row.trim_start().len());
    let end = start + row.trim_end().trim_end_matches(';').len();
    let facts = facts(file, source)?;
    let mut calls = facts.calls.iter().filter(|call| call.span == (begin, end));
    let call = calls.next()?;
    let (input, text) = match call.arguments.as_slice() {
        [Given::Text(text)] => (None, text),
        [Given::Fallback(input, text)] => (Some(input), text),
        _ => return None,
    };
    if text.trim().is_empty()
        || facts.calls_of(&call.method).count() != 1
        || facts.texts.iter().filter(|held| *held == text).count() != 1
        || facts.uses.contains(owner)
    {
        return None;
    }
    let mut inputs = BTreeSet::new();
    if let Some(input) = input {
        facts.input_names(input, &mut inputs)?;
    }
    Some(Handed {
        method: call.method.clone(),
        text: text.clone(),
        inputs,
    })
}

/// Whether the old module holds the text nowhere and hands the method only
/// other texts and plain inputs of the function.
fn old_version_cannot_give(file: &Path, source: &str, handed: &Handed) -> bool {
    let Some(facts) = facts(file, source) else {
        return false;
    };
    !facts.holds(&handed.text)
        && facts.calls_of(&handed.method).all(|call| {
            call.arguments.iter().all(|given| match given {
                Given::Text(_) | Given::Constant => true,
                Given::Input(input) | Given::Fallback(input, _) => facts
                    .input_names(input, &mut BTreeSet::new())
                    .is_some_and(|()| true),
                Given::Unknown => false,
            })
        })
}

/// `props.position` as its names, base first.
type Chain = Vec<String>;

/// One argument of a call.
#[derive(Clone, Debug)]
enum Given {
    Text(String),
    /// A number, `true`, `null` or `undefined`.
    Constant,
    Input(Chain),
    /// `input || "text"` or `input ?? "text"`.
    Fallback(Chain, String),
    Unknown,
}

#[derive(Clone, Debug)]
struct Call {
    method: String,
    span: (usize, usize),
    arguments: Vec<Given>,
}

/// Where a name gets its value.
#[derive(Clone, Debug)]
enum Origin {
    Parameter,
    /// A property of a parameter, by its name.
    Property(String),
    /// `const name = chain` or `const { property: name } = chain`.
    Read(Chain, Option<String>),
    Unknown,
}

#[derive(Default)]
struct Facts {
    calls: Vec<Call>,
    /// Every string literal, and every piece of a template or JSX text.
    texts: Vec<String>,
    names: BTreeMap<String, Vec<Origin>>,
    /// Names and properties written after their declaration; `*` for one the
    /// source does not name.
    written: BTreeSet<String>,
    /// Functions called and components rendered.
    uses: BTreeSet<String>,
    imports: Vec<String>,
}

impl Facts {
    fn holds(&self, text: &str) -> bool {
        self.texts.iter().any(|held| held == text)
    }

    fn calls_of<'f>(&'f self, method: &'f str) -> impl Iterator<Item = &'f Call> {
        self.calls.iter().filter(move |call| call.method == method)
    }

    /// Adds the property names a chain reads from a parameter, or `None` when
    /// it may hold something else.
    fn input_names(&self, chain: &Chain, names: &mut BTreeSet<String>) -> Option<()> {
        self.read_names(chain, names)?;
        (!self.written.contains("*") && names.is_disjoint(&self.written)).then_some(())
    }

    fn read_names(&self, chain: &Chain, names: &mut BTreeSet<String>) -> Option<()> {
        let mut chain = chain.clone();
        for _ in 0..4 {
            let base = chain.first()?.clone();
            if self.written.contains(&base) {
                return None;
            }
            let [origin] = self.names.get(&base)?.as_slice() else {
                return None;
            };
            names.extend(chain.iter().skip(1).cloned());
            match origin {
                Origin::Parameter if chain.len() == 1 => {
                    // Which argument it is is not followed.
                    return None;
                }
                Origin::Parameter => return Some(()),
                Origin::Property(name) => {
                    names.insert(name.clone());
                    return Some(());
                }
                Origin::Read(from, property) => {
                    names.extend(property.clone());
                    let mut next = from.clone();
                    next.extend(property.clone());
                    chain = next;
                }
                Origin::Unknown => return None,
            }
        }
        None
    }
}

fn facts(file: &Path, source: &str) -> Option<Facts> {
    parse_on_worker(file, source, |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut facts = Facts::default();
        facts.visit_program(&parsed.program);
        Some(facts)
    })
    .ok()
    .flatten()
}

fn chain(expression: &Expression<'_>) -> Option<Chain> {
    match expression.get_inner_expression() {
        Expression::Identifier(name) => Some(vec![name.name.to_string()]),
        Expression::StaticMemberExpression(member) => {
            let mut names = chain(&member.object)?;
            names.push(member.property.name.to_string());
            Some(names)
        }
        _ => None,
    }
}

fn given(argument: &Argument<'_>) -> Given {
    let Some(expression) = argument.as_expression() else {
        return Given::Unknown;
    };
    match expression.get_inner_expression() {
        Expression::StringLiteral(text) => Given::Text(text.value.to_string()),
        Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => Given::Constant,
        Expression::Identifier(name) if name.name == "undefined" => Given::Constant,
        Expression::LogicalExpression(choice)
            if matches!(
                choice.operator,
                LogicalOperator::Or | LogicalOperator::Coalesce
            ) =>
        {
            match (chain(&choice.left), choice.right.get_inner_expression()) {
                (Some(input), Expression::StringLiteral(text)) => {
                    Given::Fallback(input, text.value.to_string())
                }
                _ => Given::Unknown,
            }
        }
        inner => chain(inner).map_or(Given::Unknown, Given::Input),
    }
}

impl Facts {
    fn bind(&mut self, pattern: &BindingPattern<'_>, origin: &Origin) {
        match pattern {
            BindingPattern::BindingIdentifier(name) => {
                self.names
                    .entry(name.name.to_string())
                    .or_default()
                    .push(origin.clone());
            }
            BindingPattern::ObjectPattern(object) => {
                for property in &object.properties {
                    let origin = match (origin, property.key.static_name()) {
                        (Origin::Parameter, Some(name)) => Origin::Property(name.to_string()),
                        (Origin::Read(from, None), Some(name)) => {
                            Origin::Read(from.clone(), Some(name.to_string()))
                        }
                        _ => Origin::Unknown,
                    };
                    self.bind(&property.value, &origin);
                }
                if let Some(rest) = &object.rest {
                    self.bind(&rest.argument, &Origin::Unknown);
                }
            }
            BindingPattern::ArrayPattern(array) => {
                for element in array.elements.iter().flatten() {
                    self.bind(element, &Origin::Unknown);
                }
                if let Some(rest) = &array.rest {
                    self.bind(&rest.argument, &Origin::Unknown);
                }
            }
            // A default is one more value.
            BindingPattern::AssignmentPattern(with_default) => {
                self.bind(&with_default.left, &Origin::Unknown);
            }
        }
    }
}

impl<'a> Visit<'a> for Facts {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        if import.import_kind.is_type() {
            return;
        }
        self.imports.push(import.source.value.to_string());
        for specifier in import.specifiers.iter().flatten() {
            self.names
                .entry(specifier.local().name.to_string())
                .or_default()
                .push(Origin::Unknown);
        }
    }

    fn visit_export_named_declaration(
        &mut self,
        export: &oxc_ast::ast::ExportNamedDeclaration<'a>,
    ) {
        match &export.source {
            Some(source) => self.imports.push(source.value.to_string()),
            None => walk::walk_export_named_declaration(self, export),
        }
    }

    fn visit_export_all_declaration(&mut self, export: &oxc_ast::ast::ExportAllDeclaration<'a>) {
        self.imports.push(export.source.value.to_string());
    }

    fn visit_import_expression(&mut self, import: &oxc_ast::ast::ImportExpression<'a>) {
        self.imports.push(match &import.source {
            Expression::StringLiteral(source) => source.value.to_string(),
            // Not found, so the reading ends.
            _ => "./*".to_string(),
        });
    }

    fn visit_formal_parameter(&mut self, parameter: &oxc_ast::ast::FormalParameter<'a>) {
        let origin = if parameter.initializer.is_some() {
            Origin::Unknown
        } else {
            Origin::Parameter
        };
        self.bind(&parameter.pattern, &origin);
        walk::walk_formal_parameter(self, parameter);
    }

    fn visit_formal_parameter_rest(&mut self, rest: &oxc_ast::ast::FormalParameterRest<'a>) {
        self.bind(&rest.rest.argument, &Origin::Unknown);
    }

    fn visit_catch_parameter(&mut self, parameter: &oxc_ast::ast::CatchParameter<'a>) {
        self.bind(&parameter.pattern, &Origin::Unknown);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        let origin = declarator
            .init
            .as_ref()
            .and_then(chain)
            .map_or(Origin::Unknown, |from| Origin::Read(from, None));
        self.bind(&declarator.id, &origin);
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_simple_assignment_target(
        &mut self,
        target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
    ) {
        if let Some(name) = target.get_identifier_name() {
            self.written.insert(name.to_string());
        } else if let Some(member) = target.as_member_expression() {
            // `props.position = ..`; a computed key may be any name.
            self.written
                .insert(member.static_property_name().unwrap_or("*").to_string());
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::Identifier(name) = call.callee.get_inner_expression() {
            self.uses.insert(name.name.to_string());
            if name.name == "require"
                && let Some(Argument::StringLiteral(source)) = call.arguments.first()
            {
                self.imports.push(source.value.to_string());
            }
        }
        if let Some(method) = called_name(&call.callee) {
            self.calls.push(Call {
                method,
                span: (call.span.start as usize, call.span.end as usize),
                arguments: call.arguments.iter().map(given).collect(),
            });
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_jsx_opening_element(&mut self, element: &JSXOpeningElement<'a>) {
        if let Some(name) = element_name(&element.name) {
            self.uses.insert(name.to_string());
        }
        walk::walk_jsx_opening_element(self, element);
    }

    fn visit_string_literal(&mut self, text: &StringLiteral<'a>) {
        self.texts.push(text.value.to_string());
    }

    fn visit_template_literal(&mut self, template: &TemplateLiteral<'a>) {
        for quasi in &template.quasis {
            let text = quasi.value.cooked.as_ref().unwrap_or(&quasi.value.raw);
            self.texts.push(text.to_string());
        }
        walk::walk_template_literal(self, template);
    }

    fn visit_jsx_text(&mut self, text: &oxc_ast::ast::JSXText<'a>) {
        self.texts.push(text.value.trim().to_string());
    }

    // `type Position = "top" | "bottom"` holds no value.
    fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}
}

fn called_name(callee: &Expression<'_>) -> Option<String> {
    match callee.get_inner_expression() {
        Expression::Identifier(name) => Some(name.name.to_string()),
        callee => callee
            .as_member_expression()
            .and_then(|member| member.static_property_name())
            .map(str::to_string),
    }
}

fn element_name<'n>(name: &'n JSXElementName<'_>) -> Option<&'n str> {
    match name {
        JSXElementName::Identifier(name) => Some(&name.name),
        JSXElementName::IdentifierReference(name) => Some(&name.name),
        _ => None,
    }
}

/// Whether the test always asserts that a mock standing for the method got
/// the text, and gives the owner nothing that could hold it.
fn expects_text(
    test: &TypeScriptTest,
    source: &str,
    handed: &Handed,
    owners: &BTreeSet<String>,
) -> bool {
    let mocks = asserted_mocks(test, &handed.text, owners);
    if mocks.is_empty() {
        return false;
    }
    let handed = handed.clone();
    let owners = owners.clone();
    let body = test.body_text.clone();
    parse_on_worker(&test.file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return false;
        }
        let mut suites = Suites::default();
        suites.visit_program(&parsed.program);
        let mut reading = TestFile {
            other_tests: suites.others(source, &body, &mocks),
            handed: &handed,
            owners: &owners,
            in_factory: false,
            mocks: BTreeMap::new(),
            refused: false,
        };
        reading.visit_program(&parsed.program);
        !reading.refused
            && mocks
                .iter()
                .any(|mock| reading.mocks.get(mock).is_some_and(Mock::stands_for_method))
    })
    .unwrap_or(false)
}

/// The names in `expect(name).toHaveBeenCalledWith("text")` statements the
/// test callback always runs. Empty when it renders a component that is not
/// the owner: that one may hand the owner more than the test shows.
fn asserted_mocks(test: &TypeScriptTest, text: &str, owners: &BTreeSet<String>) -> Vec<String> {
    struct Rendered<'o> {
        owners: &'o BTreeSet<String>,
        other: bool,
    }
    impl<'a> Visit<'a> for Rendered<'_> {
        fn visit_jsx_opening_element(&mut self, element: &JSXOpeningElement<'a>) {
            self.other |= match &element.name {
                JSXElementName::Identifier(_) => false,
                name => element_name(name).is_none_or(|name| !self.owners.contains(name)),
            };
            walk::walk_jsx_opening_element(self, element);
        }
    }
    let text = text.to_string();
    let owners = owners.clone();
    parse_on_worker(
        &test.file,
        &test.body_text,
        move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            let [Statement::ExpressionStatement(registration)] = parsed.program.body.as_slice()
            else {
                return Vec::new();
            };
            let mut rendered = Rendered {
                owners: &owners,
                other: !parsed.errors.is_empty(),
            };
            rendered.visit_program(&parsed.program);
            let Expression::CallExpression(registration) =
                registration.expression.get_inner_expression()
            else {
                return Vec::new();
            };
            // `test.fails` passes when the assertion does not.
            let callee = registration.callee.span();
            if rendered.other
                || source[callee.start as usize..callee.end as usize].contains(".fail")
            {
                return Vec::new();
            }
            let body = registration.arguments.iter().find_map(callback_body);
            let mut mocks = Vec::new();
            for statement in body.iter().flat_map(|body| &body.statements) {
                match statement {
                    Statement::ExpressionStatement(statement) => {
                        mocks.extend(expected_mock(&statement.expression, &text));
                    }
                    Statement::VariableDeclaration(_)
                    | Statement::FunctionDeclaration(_)
                    | Statement::EmptyStatement(_) => {}
                    // It may leave the test early.
                    _ => return Vec::new(),
                }
            }
            mocks
        },
    )
    .unwrap_or_default()
}

fn expected_mock(expression: &Expression<'_>, text: &str) -> Option<String> {
    let Expression::CallExpression(assertion) = expression.get_inner_expression() else {
        return None;
    };
    let Expression::StaticMemberExpression(matcher) = assertion.callee.get_inner_expression()
    else {
        return None;
    };
    let Expression::CallExpression(expect) = matcher.object.get_inner_expression() else {
        return None;
    };
    let ([Argument::StringLiteral(expected)], [Argument::Identifier(mock)]) =
        (assertion.arguments.as_slice(), expect.arguments.as_slice())
    else {
        return None;
    };
    (is_called_with(&matcher.property.name)
        && matches!(&expect.callee, Expression::Identifier(name) if name.name == "expect")
        && expected.value == text)
        .then(|| mock.name.to_string())
}

/// How the test file uses one `const mock = vi.fn()`.
#[derive(Default)]
struct Mock {
    declared: bool,
    /// Put under the method's name in a module factory, and how often.
    installed: usize,
    /// Used in a way that may call it or hand it on.
    other: bool,
}

impl Mock {
    fn stands_for_method(&self) -> bool {
        self.declared && self.installed == 1 && !self.other
    }
}

/// The tests of a file and the hooks that clear its mocks before each.
#[derive(Default)]
struct Suites {
    tests: Vec<Span>,
    /// The function body a clearing `beforeEach` stands in, `None` for the
    /// file, and the one mock it clears, `None` for all.
    clears: Vec<(Option<Span>, Option<String>)>,
    around: Vec<Span>,
}

impl Suites {
    /// Where the tests other than `body` start. What they give the owner is
    /// gone when a hook clears every one of `mocks` before `body` runs;
    /// otherwise a call of another test could satisfy its assertion.
    fn others(&self, source: &str, body: &str, mocks: &[String]) -> BTreeSet<u32> {
        let body = body.trim().trim_end_matches(';');
        let text = |test: &Span| source.get(test.start as usize..test.end as usize);
        let Some(own) = self.tests.iter().find(|test| text(test) == Some(body)) else {
            return BTreeSet::new();
        };
        let cleared = |mock: &String| {
            self.clears.iter().any(|(suite, only)| {
                suite.is_none_or(|suite| suite.start <= own.start && own.end <= suite.end)
                    && only.as_ref().is_none_or(|only| only == mock)
            })
        };
        if source.contains("concurrent") || !mocks.iter().all(cleared) {
            return BTreeSet::new();
        }
        self.tests
            .iter()
            .filter(|test| text(test) != Some(body))
            .map(|test| test.start)
            .collect()
    }
}

impl<'a> Visit<'a> for Suites {
    fn visit_function_body(&mut self, body: &oxc_ast::ast::FunctionBody<'a>) {
        self.around.push(body.span);
        walk::walk_function_body(self, body);
        self.around.pop();
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        match registered(&call.callee) {
            Some("it" | "test") if holds_a_callback(call) => self.tests.push(call.span),
            Some("beforeEach") => {
                let body = call.arguments.iter().find_map(callback_body);
                for statement in body.iter().flat_map(|body| &body.statements) {
                    let Statement::ExpressionStatement(statement) = statement else {
                        continue;
                    };
                    if let Some(cleared) = clears(&statement.expression) {
                        self.clears.push((self.around.last().copied(), cleared));
                    }
                }
            }
            _ => walk::walk_call_expression(self, call),
        }
    }
}

/// `it`, `describe` or `beforeEach` in `it(..)`, `it.each(rows)(..)` and
/// `describe.only(..)`.
fn registered<'e>(callee: &'e Expression<'_>) -> Option<&'e str> {
    match callee.get_inner_expression() {
        Expression::Identifier(name) => Some(name.name.as_str())
            .filter(|name| matches!(*name, "it" | "test" | "describe" | "suite" | "beforeEach")),
        Expression::StaticMemberExpression(member) => registered(&member.object),
        Expression::CallExpression(call) => registered(&call.callee),
        _ => None,
    }
}

fn callback_body<'e, 'a>(argument: &'e Argument<'a>) -> Option<&'e oxc_ast::ast::FunctionBody<'a>> {
    match argument.as_expression()? {
        Expression::ArrowFunctionExpression(arrow) => Some(&arrow.body),
        Expression::FunctionExpression(function) => function.body.as_deref(),
        _ => None,
    }
}

fn holds_a_callback(call: &CallExpression<'_>) -> bool {
    call.arguments.iter().any(|it| callback_body(it).is_some())
}

/// `Some(None)` for `vi.clearAllMocks()`, `Some(Some(mock))` for
/// `mock.mockClear()`.
fn clears(expression: &Expression<'_>) -> Option<Option<String>> {
    let Expression::CallExpression(call) = expression.get_inner_expression() else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression() else {
        return None;
    };
    let Expression::Identifier(object) = member.object.get_inner_expression() else {
        return None;
    };
    match (object.name.as_str(), member.property.name.as_str()) {
        ("vi" | "jest", "clearAllMocks" | "resetAllMocks") => Some(None),
        (mock, "mockClear" | "mockReset") => Some(Some(mock.to_string())),
        _ => None,
    }
}

struct TestFile<'h> {
    /// Where the tests start whose calls are cleared before this one.
    other_tests: BTreeSet<u32>,
    handed: &'h Handed,
    owners: &'h BTreeSet<String>,
    /// Inside `vi.mock(..)`.
    in_factory: bool,
    mocks: BTreeMap<String, Mock>,
    /// The test file may give the owner the text itself.
    refused: bool,
}

impl TestFile<'_> {
    fn mock(&mut self, name: &str) -> &mut Mock {
        self.mocks.entry(name.to_string()).or_default()
    }

    /// `method: mock`, `method = mock` and `this.method = mock` in a factory.
    fn install(&mut self, method: Option<&str>, value: &Expression<'_>) -> bool {
        let Expression::Identifier(mock) = value.get_inner_expression() else {
            return false;
        };
        if !self.in_factory || method != Some(self.handed.method.as_str()) {
            return false;
        }
        self.mock(&mock.name).installed += 1;
        true
    }

    /// A part of the text, or the text in another case, may become it.
    fn text(&mut self, text: &str) {
        let (one, other) = (text.trim().to_lowercase(), self.handed.text.to_lowercase());
        self.refused |= !one.is_empty() && (one.contains(&other) || other.contains(&one));
    }

    /// A value under a name the changed line reads must be a literal.
    fn input(&mut self, name: Option<&str>, value: &Expression<'_>) {
        let read = name.is_none_or(|name| self.handed.inputs.contains(name));
        self.refused |= read && !is_literal(value);
    }

    /// The owner gets objects written on the spot and literals.
    fn owner_argument(&mut self, argument: &Argument<'_>) {
        self.refused |= !match argument
            .as_expression()
            .map(Expression::get_inner_expression)
        {
            Some(Expression::ObjectExpression(object)) => object
                .properties
                .iter()
                .all(|property| matches!(property, ObjectPropertyKind::ObjectProperty(_))),
            Some(value) => is_literal(value),
            None => false,
        };
    }
}

impl<'a> Visit<'a> for TestFile<'_> {
    fn visit_import_declaration(&mut self, _: &ImportDeclaration<'a>) {}

    fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}

    fn visit_string_literal(&mut self, text: &StringLiteral<'a>) {
        self.text(&text.value);
    }

    fn visit_template_literal(&mut self, template: &TemplateLiteral<'a>) {
        for quasi in &template.quasis {
            self.text(quasi.value.cooked.as_ref().unwrap_or(&quasi.value.raw));
        }
        walk::walk_template_literal(self, template);
    }

    fn visit_jsx_text(&mut self, text: &oxc_ast::ast::JSXText<'a>) {
        self.text(&text.value);
    }

    fn visit_identifier_reference(&mut self, name: &oxc_ast::ast::IdentifierReference<'a>) {
        self.mock(&name.name).other = true;
        // The owner handed on may be called with anything, and these make a
        // text out of something else.
        self.refused |= self.owners.contains(name.name.as_str())
            || matches!(
                name.name.as_str(),
                "atob" | "Buffer" | "decodeURI" | "decodeURIComponent" | "eval" | "Function"
            );
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let BindingPattern::BindingIdentifier(name) = &declarator.id {
            let creates = declarator.init.as_ref().is_some_and(creates_mock);
            let mock = self.mock(&name.name);
            // A second binding of the name may be another value.
            mock.other |= mock.declared || !creates;
            mock.declared = true;
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_assignment_expression(&mut self, assign: &oxc_ast::ast::AssignmentExpression<'a>) {
        if let AssignmentTarget::StaticMemberExpression(member) = &assign.left
            && self.install(Some(&member.property.name), &assign.right)
        {
            return;
        }
        walk::walk_assignment_expression(self, assign);
    }

    fn visit_property_definition(&mut self, field: &PropertyDefinition<'a>) {
        if let Some(value) = &field.value
            && self.install(field.key.static_name().as_deref(), value)
        {
            return;
        }
        walk::walk_property_definition(self, field);
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        let name = property.key.static_name();
        if self.install(name.as_deref(), &property.value) {
            return;
        }
        self.input(name.as_deref(), &property.value);
        walk::walk_object_property(self, property);
    }

    fn visit_jsx_opening_element(&mut self, element: &JSXOpeningElement<'a>) {
        if !element_name(&element.name).is_some_and(|name| self.owners.contains(name)) {
            walk::walk_jsx_opening_element(self, element);
            return;
        }
        for item in &element.attributes {
            self.refused |= matches!(item, JSXAttributeItem::SpreadAttribute(_));
            self.visit_jsx_attribute_item(item);
        }
    }

    fn visit_jsx_closing_element(&mut self, _: &oxc_ast::ast::JSXClosingElement<'a>) {}

    /// `({ Panel } = await import("../src/Panel"))` is no use of `Panel`.
    fn visit_assignment_target_property_identifier(
        &mut self,
        target: &oxc_ast::ast::AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.mock(&target.binding.name).declared = true;
        self.refused |= target.init.is_some();
    }

    fn visit_simple_assignment_target(
        &mut self,
        target: &oxc_ast::ast::SimpleAssignmentTarget<'a>,
    ) {
        match target.get_identifier_name() {
            // A mock written again may be another value.
            Some(name) => self.mock(name).other = true,
            None => walk::walk_simple_assignment_target(self, target),
        }
    }

    fn visit_jsx_attribute(&mut self, attribute: &JSXAttribute<'a>) {
        if let JSXAttributeName::Identifier(name) = &attribute.name
            && let Some(JSXAttributeValue::ExpressionContainer(value)) = &attribute.value
            && let Some(value) = value.expression.as_expression()
        {
            self.input(Some(&name.name), value);
        }
        walk::walk_jsx_attribute(self, attribute);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if self.other_tests.contains(&call.span.start) {
            return;
        }
        // A title is no text the owner gets.
        if registered(&call.callee).is_some()
            && let Some((Argument::StringLiteral(_), rest)) = call.arguments.split_first()
        {
            self.visit_expression(&call.callee);
            for argument in rest {
                self.visit_argument(argument);
            }
            return;
        }
        let method = call.callee.get_inner_expression().as_member_expression();
        if let Some(member) = method
            && let Expression::Identifier(object) = member.object().get_inner_expression()
        {
            match (object.name.as_str(), member.static_property_name()) {
                ("vi" | "jest", Some("mock" | "doMock" | "unstable_mockModule")) => {
                    let outer = std::mem::replace(&mut self.in_factory, true);
                    // The module's name is no text the owner gets.
                    for argument in call.arguments.iter().skip(1) {
                        self.visit_argument(argument);
                    }
                    self.in_factory = outer;
                    return;
                }
                (_, Some("fromCharCode" | "fromCodePoint")) => self.refused = true,
                // `mock.mockClear()` changes no call.
                (_, Some("mockClear" | "mockReset" | "mockRestore"))
                    if call.arguments.is_empty() =>
                {
                    return;
                }
                _ => {}
            }
        }
        // `expect(mock).toHaveBeenCalledWith(..)`: what it expects is no input.
        if let Some(member) = method
            && let object = member.object().get_inner_expression()
            && let Expression::CallExpression(expect) = match object {
                Expression::StaticMemberExpression(not) if not.property.name == "not" => {
                    not.object.get_inner_expression()
                }
                object => object,
            }
            && matches!(&expect.callee, Expression::Identifier(name) if name.name == "expect")
            && matches!(expect.arguments.as_slice(), [Argument::Identifier(_)])
            && member
                .static_property_name()
                .is_some_and(|name| is_called_with(name) || name.starts_with("toHaveBeenCalled"))
        {
            return;
        }
        if let Expression::Identifier(name) = call.callee.get_inner_expression()
            && self.owners.contains(name.name.as_str())
        {
            for argument in &call.arguments {
                self.owner_argument(argument);
                self.visit_argument(argument);
            }
            return;
        }
        walk::walk_call_expression(self, call);
    }
}

/// A text, a number, `true`, `null` or `undefined`.
fn is_literal(value: &Expression<'_>) -> bool {
    match value.get_inner_expression() {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::Identifier(name) => name.name == "undefined",
        _ => false,
    }
}

/// `vi.fn()` or `jest.fn(..)`.
fn creates_mock(value: &Expression<'_>) -> bool {
    matches!(value.get_inner_expression(), Expression::CallExpression(call)
        if matches!(call.callee.get_inner_expression(), Expression::StaticMemberExpression(member)
            if member.property.name == "fn"
                && matches!(&member.object, Expression::Identifier(name)
                    if matches!(name.name.as_str(), "vi" | "jest"))))
}
