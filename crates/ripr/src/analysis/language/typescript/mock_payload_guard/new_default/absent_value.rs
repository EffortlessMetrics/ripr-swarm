//! Whether a test leaves out the value in front of a new literal default
//! (RIPR-SPEC-0247 rule 7).
//!
//! `open(FALLBACK)` and `<Panel {...props} />` can hand over the very text the
//! default holds, and then the old call recorded it too. So every use of the
//! owner that can reach the assertion must show what it passes: nothing, an
//! empty value, or another string. At least one must pass nothing.

use super::super::super::owners::identifier_writes;
use super::super::super::parse::parse_on_worker;
use super::super::super::source_type_for;
use super::module_scan::{Clear, Lines, Runs, plain_functions};
use super::settled_effect::runs_again_only_for;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_syntax::scope::ScopeFlags;
use std::path::Path;

/// Where the owner reads the value from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Input {
    /// The parameter at this index.
    Argument(usize),
    /// This member of the parameter at this index: `props.position`.
    Member(usize, String),
}

/// The one call of the method, and what the owner reads for its argument.
pub(super) struct ReadCall {
    pub(super) input: Input,
    /// The string the call falls back to.
    pub(super) default: Option<String>,
    /// The names the owner's body gives the value or its object.
    pub(super) locals: Vec<String>,
    /// The call runs only while the caller of the owner waits for it: not in a
    /// callback or another render that a later test can start.
    pub(super) runs_at_once: bool,
    /// While the component stays mounted, only another value makes it call
    /// again.
    pub(super) settled: bool,
}

impl ReadCall {
    /// `None` when the owner can give the call another value: a parameter
    /// default, a second binding of the name, or a write.
    pub(super) fn find(file: &Path, module: &str, owner: &str, method: &str) -> Option<Self> {
        let (owner, method) = (owner.to_string(), method.to_string());
        parse_on_worker(file, module, move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let functions = plain_functions(&parsed.program);
            let function = functions.iter().find(|function| function.name == owner)?;
            let mut search = CallSearch {
                method: &method,
                later: !function.runs_at_once || runs_again(&owner),
                found: None,
            };
            search.visit_function_body(function.body);
            let (path, default, later) = search.found?;
            let settled = function.runs_at_once
                && runs_again(&owner)
                && runs_again_only_for(&path, function.body, &method);
            let (input, locals) = read_input(function.params, function.body, path)?;
            Some(Self {
                input,
                default,
                locals,
                runs_at_once: !later,
                settled,
            })
        })
        .ok()?
    }
}

/// Finds the argument of the one `.method(argument)`.
struct CallSearch<'s> {
    method: &'s str,
    /// Inside a function that something else calls.
    later: bool,
    found: Option<(Vec<String>, Option<String>, bool)>,
}

impl CallSearch<'_> {
    fn nested(&mut self, body: &FunctionBody<'_>) {
        let outer = std::mem::replace(&mut self.later, true);
        self.visit_function_body(body);
        self.later = outer;
    }
}

impl<'a> Visit<'a> for CallSearch<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression()
            && member.property.name == self.method
            && let [argument] = call.arguments.as_slice()
            && let Some((path, default)) = argument.as_expression().and_then(value_path)
        {
            self.found = Some((path, default, self.later));
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_function(&mut self, function: &Function<'a>, _: ScopeFlags) {
        if let Some(body) = &function.body {
            self.nested(body);
        }
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.nested(&arrow.body);
    }
}

/// A component or a hook: while it stays mounted, a later test can render it
/// again with the old props.
fn runs_again(owner: &str) -> bool {
    owner.starts_with(|first: char| first.is_ascii_uppercase())
        || owner
            .strip_prefix("use")
            .is_some_and(|rest| rest.starts_with(|next: char| next.is_ascii_uppercase()))
}

/// `position` or `props.position`, in front of a string default or alone.
fn value_path(value: &Expression<'_>) -> Option<(Vec<String>, Option<String>)> {
    let value = value.get_inner_expression();
    if let Expression::LogicalExpression(logical) = value
        && logical.operator != LogicalOperator::And
        && let Expression::StringLiteral(default) = &logical.right
    {
        let path = member_path(logical.left.get_inner_expression())?;
        return Some((path, Some(default.value.to_string())));
    }
    Some((member_path(value)?, None))
}

pub(super) fn member_path(value: &Expression<'_>) -> Option<Vec<String>> {
    let member = match value {
        Expression::Identifier(id) => return Some(vec![id.name.to_string()]),
        Expression::StaticMemberExpression(member) => member,
        Expression::ChainExpression(chain) => match &chain.expression {
            ChainElement::StaticMemberExpression(member) => member,
            _ => return None,
        },
        _ => return None,
    };
    match member.object.get_inner_expression() {
        Expression::Identifier(object) => Some(vec![
            object.name.to_string(),
            member.property.name.to_string(),
        ]),
        // `props.config.position`: other code can hold `props.config`.
        _ => None,
    }
}

fn read_input(
    params: &FormalParameters<'_>,
    body: &FunctionBody<'_>,
    mut path: Vec<String>,
) -> Option<(Input, Vec<String>)> {
    let mut names = Names::default();
    names.visit_formal_parameters(params);
    names.visit_function_body(body);
    let rebound = identifier_writes(&body.statements);
    let mut locals = Vec::new();
    // The one binding of the name in the owner, never written.
    let settled = |name: &str| {
        names.bound.iter().filter(|bound| *bound == name).count() == 1
            && !rebound.contains(name)
            && !names.written.iter().any(|written| written == name)
    };
    // An object whose members the owner may change is no longer the caller's.
    let untouched = |name: &str| settled(name) && !names.changed.iter().any(|it| it == name);
    // `const pos = props.position`.
    if let [name] = path.as_slice()
        && let Some((_, copied)) = names.copies.iter().find(|(local, _)| local == name)
    {
        if !settled(name) {
            return None;
        }
        locals.push(name.clone());
        path = copied.clone();
    }
    let (root, members) = path.split_first()?;
    // `arguments` is a second way to every parameter.
    if !settled(root) || names.reads_arguments {
        return None;
    }
    let whole_parameter = |name: &str| {
        params.items.iter().position(|item| {
            matches!(&item.pattern, BindingPattern::BindingIdentifier(id) if id.name == name)
                && item.initializer.is_none()
        })
    };
    if let Some(index) = whole_parameter(root) {
        return match members.first() {
            None => Some((Input::Argument(index), locals)),
            Some(member) => untouched(root).then(|| (Input::Member(index, member.clone()), locals)),
        };
    }
    if !members.is_empty() {
        return None;
    }
    // `({ position })`, or `const { position } = props` in the body.
    for (index, item) in params.items.iter().enumerate() {
        if let Some(member) = picked_member(&item.pattern, root) {
            return item
                .initializer
                .is_none()
                .then_some((Input::Member(index, member), locals));
        }
    }
    names
        .picked
        .iter()
        .find(|(local, _, _)| local == root)
        .and_then(|(_, member, object)| {
            let index = whole_parameter(object)?;
            untouched(object).then(|| {
                locals.push(root.clone());
                (Input::Member(index, member.clone()), locals)
            })
        })
}

/// The member an object pattern binds to `local`, without a default.
fn picked_member(pattern: &BindingPattern<'_>, local: &str) -> Option<String> {
    let BindingPattern::ObjectPattern(object) = pattern else {
        return None;
    };
    object.properties.iter().find_map(|property| {
        let (PropertyKey::StaticIdentifier(key), BindingPattern::BindingIdentifier(id)) =
            (&property.key, &property.value)
        else {
            return None;
        };
        (id.name == local && !property.computed).then(|| key.name.to_string())
    })
}

/// The names a function binds, and what it does to the objects it is given.
#[derive(Default)]
struct Names {
    bound: Vec<String>,
    /// `(local, member, object)` for each `const { member: local } = object`.
    picked: Vec<(String, String, String)>,
    /// `(local, path)` for each `const local = path`.
    copies: Vec<(String, Vec<String>)>,
    written: Vec<String>,
    /// Names used other than to read a member, to take members out with a
    /// pattern, or to copy the members with a spread. Whoever gets the object
    /// that way can write its members.
    changed: Vec<String>,
    reads_arguments: bool,
}

impl<'a> Visit<'a> for Names {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.bound.push(id.name.to_string());
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let (BindingPattern::BindingIdentifier(id), Some(value)) =
            (&declarator.id, &declarator.init)
            && !matches!(
                value.get_inner_expression(),
                Expression::LogicalExpression(_)
            )
            && let Some(path) = member_path(value)
        {
            self.copies.push((id.name.to_string(), path));
        }
        if let (BindingPattern::ObjectPattern(object), Some(Expression::Identifier(source))) = (
            &declarator.id,
            declarator
                .init
                .as_ref()
                .map(Expression::get_inner_expression),
        ) {
            for id in object.properties.iter().filter_map(|it| match &it.value {
                BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()),
                _ => None,
            }) {
                if let Some(member) = picked_member(&declarator.id, id) {
                    self.picked
                        .push((id.to_string(), member, source.name.to_string()));
                }
            }
        }
        self.visit_binding_pattern(&declarator.id);
        if let Some(value) = &declarator.init {
            match (&declarator.id, value.get_inner_expression()) {
                (BindingPattern::ObjectPattern(_), Expression::Identifier(_)) => {}
                _ => self.visit_expression(value),
            }
        }
    }

    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.reads_arguments |= id.name == "arguments";
        self.changed.push(id.name.to_string());
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        self.object(&member.object);
    }

    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        self.object(&member.object);
        self.visit_expression(&member.expression);
    }

    fn visit_spread_element(&mut self, spread: &SpreadElement<'a>) {
        self.object(&spread.argument);
    }

    fn visit_jsx_spread_attribute(&mut self, spread: &JSXSpreadAttribute<'a>) {
        self.object(&spread.argument);
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        if let Some(member) = target.as_member_expression() {
            self.changes(member.object());
        }
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = target {
            self.written.push(id.name.to_string());
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator == UnaryOperator::Delete
            && let Some(member) = unary.argument.get_inner_expression().as_member_expression()
        {
            self.changes(member.object());
        }
        self.visit_expression(&unary.argument);
    }

    // `props.fill()` gets the object as `this`.
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Some(member) = call.callee.get_inner_expression().as_member_expression() {
            self.changes(member.object());
        }
        walk::walk_call_expression(self, call);
    }

    // props.fill`..` too.
    fn visit_tagged_template_expression(&mut self, tagged: &TaggedTemplateExpression<'a>) {
        if let Some(member) = tagged.tag.get_inner_expression().as_member_expression() {
            self.changes(member.object());
        }
        walk::walk_tagged_template_expression(self, tagged);
    }

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
}

impl Names {
    fn changes(&mut self, object: &Expression<'_>) {
        if let Expression::Identifier(object) = object.get_inner_expression() {
            self.changed.push(object.name.to_string());
        }
    }

    /// An object that is only read here.
    fn object(&mut self, object: &Expression<'_>) {
        if !matches!(object.get_inner_expression(), Expression::Identifier(_)) {
            self.visit_expression(object);
        }
    }
}

/// What one use of the owner passes for the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Passed {
    /// Nothing, so the default applies.
    Absent,
    /// A string other than the default.
    Other,
    /// The default's own text, written on an element that is the whole
    /// argument of Testing Library's `render`.
    Rendered,
    /// Anything else.
    Unknown,
    /// Whatever a module does that the test loads while it runs.
    Unseen,
    /// [`Self::Unknown`] in a callback, or the owner handed on as a value:
    /// both can run in a later test.
    Later,
}

/// What a test file calls the owner.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct OwnerNames {
    /// The owner, and what the file imports it as.
    pub(super) functions: Vec<String>,
    /// Names of whole modules that may hold it.
    pub(super) namespaces: Vec<String>,
}

impl OwnerNames {
    pub(super) fn new(owner: &str) -> Self {
        Self {
            functions: vec![owner.to_string()],
            namespaces: Vec::new(),
        }
    }
}

/// How the changed call reads the value.
pub(super) struct Reading<'a> {
    pub(super) input: &'a Input,
    /// `??`, so that an empty string is a value.
    pub(super) nullish: bool,
    pub(super) default: &'a str,
    pub(super) runs_at_once: bool,
    /// See [`ReadCall::settled`].
    pub(super) settled: bool,
    /// `render` is Testing Library's in this file.
    pub(super) renders: bool,
}

/// What records the call.
#[derive(Clone, Copy, Debug)]
pub(super) enum Recorder<'a> {
    /// A mock of the whole file, which keeps the calls of earlier tests.
    FileMock(&'a str),
    /// A spy that the test installs itself.
    Spy(&'a str),
}

/// The uses of the owner in one test file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct OwnerUses {
    /// With the lines of the `test(..)` call around each use.
    uses: Vec<(Passed, Option<Lines>, usize)>,
    pub(super) clears: Vec<Clear>,
    /// Every call that a use leads to ends with it.
    run_at_once: bool,
    /// A component left mounted calls again only with another value.
    settled: bool,
    /// The test around each spy on the method.
    pub(super) spies: Vec<Option<Lines>>,
    /// Where the file spells the default.
    spelled: Vec<usize>,
}

impl OwnerUses {
    pub(super) fn read(
        file: &Path,
        source: &str,
        names: OwnerNames,
        reading: &Reading<'_>,
    ) -> Option<Self> {
        let (nullish, runs_at_once) = (reading.nullish, reading.runs_at_once);
        let (settled, renders) = (reading.settled, reading.renders);
        let (input, default) = (reading.input.clone(), reading.default.to_string());
        parse_on_worker(file, source, move |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut scan = UseScan {
                source,
                names,
                input: &input,
                nullish,
                default: &default,
                test: None,
                functions: 0,
                rendered: false,
                renders,
                whole: None,
                props: Vec::new(),
                found: Self::default(),
            };
            scan.visit_program(&parsed.program);
            if scan.rendered {
                let props = scan.props.into_iter();
                scan.found
                    .uses
                    .extend(props.map(|(test, line)| (Passed::Unknown, test, line)));
            }
            scan.found.run_at_once = runs_at_once;
            scan.found.settled = settled;
            Some(scan.found)
        })
        .ok()?
    }

    /// Adds a use nobody can read to each of these tests.
    pub(super) fn unseen(&mut self, tests: impl IntoIterator<Item = Lines>) {
        for test in tests {
            let line = *test.start();
            self.uses.push((Passed::Unseen, Some(test), line));
        }
    }

    /// Tests of this file can run at the same time: no clear and no new spy
    /// keeps their calls apart.
    pub(super) fn share_the_mock(&mut self) {
        self.clears.clear();
        self.spies.push(None);
    }

    /// Whether a recorded default in the test at `line` can only come from a
    /// use that passes nothing. Another test's calls stay on the mock until it
    /// is cleared.
    pub(super) fn leave_the_value_out(&self, line: usize, recorder: Recorder<'_>) -> bool {
        let here = |lines: &Option<Lines>| lines.as_ref().is_none_or(|lines| lines.contains(&line));
        let left_out = self
            .uses
            .iter()
            .any(|(passed, lines, _)| *passed == Passed::Absent && here(lines));
        let unknown = |among: &dyn Fn(&Option<Lines>) -> bool| {
            self.uses.iter().any(|(passed, lines, _)| {
                !matches!(passed, Passed::Absent | Passed::Other) && among(lines)
            })
        };
        let starts_later = || {
            self.uses.iter().any(|(passed, lines, _)| {
                let later = match passed {
                    Passed::Later => true,
                    Passed::Unknown => !self.run_at_once,
                    Passed::Rendered => !self.run_at_once && !self.settled,
                    Passed::Absent | Passed::Other | Passed::Unseen => false,
                };
                later && !here(lines)
            })
        };
        // Calls from before this test: a file mock holds them, and so does a
        // spy that another test put on the same method and left there.
        let kept = match recorder {
            Recorder::FileMock(_) => true,
            Recorder::Spy(_) => self
                .spies
                .iter()
                .any(|lines| lines.as_ref().is_none_or(|lines| !lines.contains(&line))),
        };
        left_out
            && !unknown(&|lines| here(lines))
            // An earlier test's listener or mounted component can still make
            // its call in this one.
            && !starts_later()
            && (!kept || self.starts_empty(line, recorder) || !unknown(&|lines| !here(lines)))
    }

    /// Whether the mock is surely emptied between the tests before the one at
    /// `line` and its first use of the owner.
    fn starts_empty(&self, line: usize, recorder: Recorder<'_>) -> bool {
        let (Recorder::FileMock(name) | Recorder::Spy(name)) = recorder;
        let first_use = self
            .uses
            .iter()
            .filter(|(_, lines, _)| lines.as_ref().is_some_and(|lines| lines.contains(&line)))
            .map(|(_, _, at)| *at)
            .min();
        self.clears.iter().any(|clear| {
            clear.mock.as_ref().is_none_or(|mock| mock == name)
                && match &clear.runs {
                    Runs::BeforeEach(suite) => {
                        suite.as_ref().is_none_or(|lines| lines.contains(&line))
                    }
                    Runs::AfterEach => true,
                    Runs::InTest(lines, at) => {
                        lines.contains(&line)
                            && first_use.is_some_and(|used| *at < used)
                            // An assertion above the clear sees the calls of
                            // earlier tests.
                            && self
                                .spelled
                                .iter()
                                .filter(|spelled| lines.contains(*spelled))
                                .all(|spelled| at < spelled)
                    }
                }
        })
    }
}

struct UseScan<'s> {
    source: &'s str,
    names: OwnerNames,
    input: &'s Input,
    nullish: bool,
    default: &'s str,
    test: Option<Lines>,
    /// How many functions of the test hold this place, its own included.
    functions: usize,
    /// Whether the file renders the owner as an element.
    rendered: bool,
    /// See [`Reading::renders`].
    renders: bool,
    /// Where the element starts that is the whole argument of `render`.
    whole: Option<u32>,
    /// Objects that hold the member the owner reads, with a value nobody can
    /// read. A wrapper can give them to the element as its props.
    props: Vec<(Option<Lines>, usize)>,
    found: OwnerUses,
}

impl UseScan<'_> {
    fn is_owner(&self, name: &str) -> bool {
        self.names.functions.iter().any(|known| known == name)
    }

    fn is_namespace(&self, name: &str) -> bool {
        self.names.namespaces.iter().any(|known| known == name)
    }

    /// `open`, `mod.open`, or `mod.default`.
    fn is_owner_member(&self, member: &StaticMemberExpression<'_>) -> bool {
        self.is_owner(member.property.name.as_str())
            || (member.property.name == "default"
                && matches!(
                    member.object.get_inner_expression(),
                    Expression::Identifier(id) if self.is_namespace(id.name.as_str())
                ))
    }

    /// The object in front of `.member`; a module's own name goes nowhere.
    fn object(&mut self, object: &Expression<'_>) {
        if !matches!(
            object.get_inner_expression(),
            Expression::Identifier(id) if self.is_namespace(id.name.as_str())
        ) {
            self.visit_expression(object);
        }
    }

    fn record(&mut self, passed: Passed, at: u32) {
        let passed = match passed {
            Passed::Unknown | Passed::Rendered if self.functions > 1 => Passed::Later,
            passed => passed,
        };
        let line = self.line(at);
        self.found.uses.push((passed, self.test.clone(), line));
    }

    fn line(&self, offset: u32) -> usize {
        self.source
            .get(..offset as usize)
            .map_or(0, |before| before.matches('\n').count() + 1)
    }

    fn text(&self, text: &str) -> Passed {
        if text == self.default {
            Passed::Unknown
        } else if text.is_empty() && !self.nullish {
            Passed::Absent
        } else {
            Passed::Other
        }
    }

    fn expression(&self, value: &Expression<'_>) -> Passed {
        match value.get_inner_expression() {
            Expression::NullLiteral(_) => Passed::Absent,
            Expression::Identifier(id) if id.name == "undefined" => Passed::Absent,
            Expression::StringLiteral(text) => self.text(text.value.as_str()),
            _ => Passed::Unknown,
        }
    }

    fn arguments(&self, arguments: &[Argument<'_>]) -> Passed {
        let (Input::Argument(index) | Input::Member(index, _)) = self.input;
        if arguments
            .iter()
            .take(index + 1)
            .any(|argument| argument.is_spread())
        {
            return Passed::Unknown;
        }
        let Some(given) = arguments.get(*index).and_then(Argument::as_expression) else {
            return Passed::Absent;
        };
        let Input::Member(_, member) = self.input else {
            return self.expression(given);
        };
        self.member_of(member, given)
    }

    fn member_of(&self, member: &str, given: &Expression<'_>) -> Passed {
        let Expression::ObjectExpression(object) = given.get_inner_expression() else {
            return Passed::Unknown;
        };
        let mut passed = Passed::Absent;
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                return Passed::Unknown;
            };
            // A getter can write the member when the owner reads another.
            if property.kind != PropertyKind::Init {
                return Passed::Unknown;
            }
            match property.key.static_name() {
                Some(name) if name == member => {
                    passed = self.expression(&property.value);
                }
                Some(name) if name != "__proto__" => {}
                _ => return Passed::Unknown,
            }
        }
        passed
    }

    fn attributes(&self, element: &JSXOpeningElement<'_>) -> Passed {
        let Input::Member(0, member) = self.input else {
            return Passed::Unknown;
        };
        if member == "children" {
            return Passed::Unknown;
        }
        let mut passed = Passed::Absent;
        for item in &element.attributes {
            let JSXAttributeItem::Attribute(attribute) = item else {
                return Passed::Unknown;
            };
            let JSXAttributeName::Identifier(name) = &attribute.name else {
                continue;
            };
            if name.name != member.as_str() {
                continue;
            }
            passed = match &attribute.value {
                // The parser keeps `&#116;` as it is written.
                Some(JSXAttributeValue::StringLiteral(text)) if text.value.contains('&') => {
                    Passed::Unknown
                }
                Some(JSXAttributeValue::StringLiteral(text)) => self.text(text.value.as_str()),
                Some(JSXAttributeValue::ExpressionContainer(value)) => value
                    .expression
                    .as_expression()
                    .map_or(Passed::Unknown, |value| self.expression(value)),
                _ => Passed::Unknown,
            };
        }
        passed
    }

    /// Whether the element gives the member the default's own text, and
    /// nothing else can.
    fn spells_the_default(&self, element: &JSXOpeningElement<'_>) -> bool {
        let Input::Member(0, member) = self.input else {
            return false;
        };
        let mut values = Vec::new();
        for item in &element.attributes {
            let JSXAttributeItem::Attribute(attribute) = item else {
                return false;
            };
            if matches!(&attribute.name, JSXAttributeName::Identifier(name) if name.name == member.as_str())
            {
                values.push(&attribute.value);
            }
        }
        matches!(
            values.as_slice(),
            [Some(JSXAttributeValue::StringLiteral(text))] if text.value == self.default
        )
    }

    /// `(await import('../src/open')).open` loads the owner; it does not use it.
    fn loaded_module<'e, 'a>(&self, value: &'e Expression<'a>) -> Option<&'e Expression<'a>> {
        let Expression::StaticMemberExpression(member) = value.get_inner_expression() else {
            return None;
        };
        (self.is_owner(member.property.name.as_str())
            && matches!(
                member.object.get_inner_expression(),
                Expression::AwaitExpression(_)
            ))
        .then_some(&member.object)
    }
}

impl<'a> Visit<'a> for UseScan<'_> {
    fn visit_string_literal(&mut self, text: &StringLiteral<'a>) {
        if text.value == self.default {
            let line = self.line(text.span.start);
            self.found.spelled.push(line);
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.functions += 1;
        walk::walk_function(self, function, flags);
        self.functions -= 1;
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.functions += 1;
        walk::walk_arrow_function_expression(self, arrow);
        self.functions -= 1;
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let used = match call.callee.get_inner_expression() {
            Expression::Identifier(id) => self.is_owner(id.name.as_str()),
            Expression::StaticMemberExpression(member) => self.is_owner_member(member),
            _ => false,
        };
        if used {
            let passed = self.arguments(&call.arguments);
            self.record(passed, call.span.start);
            if let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression() {
                self.object(&member.object);
            }
            for argument in &call.arguments {
                self.visit_argument(argument);
            }
            return;
        }
        if self.renders
            && matches!(&call.callee, Expression::Identifier(id) if id.name == "render")
            && let [Argument::JSXElement(element)] = call.arguments.as_slice()
        {
            self.whole = Some(element.opening_element.span.start);
        }
        let is_test = matches!(&call.callee, Expression::Identifier(id) if id.name == "it" || id.name == "test");
        if is_test && self.test.is_none() {
            self.test = Some(self.line(call.span.start)..=self.line(call.span.end));
            let outside = std::mem::take(&mut self.functions);
            walk::walk_call_expression(self, call);
            self.functions = outside;
            self.test = None;
        } else {
            walk::walk_call_expression(self, call);
        }
    }

    fn visit_jsx_opening_element(&mut self, element: &JSXOpeningElement<'a>) {
        let used = match &element.name {
            JSXElementName::IdentifierReference(id) => self.is_owner(id.name.as_str()),
            JSXElementName::MemberExpression(member) => {
                self.is_owner(member.property.name.as_str())
            }
            _ => false,
        };
        if used {
            self.rendered = true;
            let whole = self.whole == Some(element.span.start) && self.test.is_some();
            let passed = if whole && self.spells_the_default(element) {
                Passed::Rendered
            } else {
                self.attributes(element)
            };
            self.record(passed, element.span.start);
            for attribute in &element.attributes {
                self.visit_jsx_attribute_item(attribute);
            }
        } else {
            // A component can hand its own attributes to the child it renders.
            let component = !matches!(&element.name, JSXElementName::Identifier(_));
            if component
                && matches!(self.input, Input::Member(0, _))
                && self.attributes(element) == Passed::Unknown
            {
                self.record(Passed::Unknown, element.span.start);
            }
            walk::walk_jsx_opening_element(self, element);
        }
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        if let Input::Member(0, member) = self.input
            && property
                .key
                .static_name()
                .is_some_and(|name| name == member.as_str())
            && self.expression(&property.value) == Passed::Unknown
        {
            let line = self.line(property.span.start);
            self.props.push((self.test.clone(), line));
        }
        walk::walk_object_property(self, property);
    }

    fn visit_jsx_closing_element(&mut self, _: &JSXClosingElement<'a>) {}

    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        if self.is_owner(id.name.as_str()) || self.is_namespace(id.name.as_str()) {
            // Handed on, it can be called at any time after.
            self.record(Passed::Later, id.span.start);
        }
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if self.is_owner_member(member) {
            self.record(Passed::Later, member.span.start);
        }
        self.object(&member.object);
    }

    // `mod['open']`. A key chosen at run time refuses the whole file.
    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        self.visit_expression(&member.expression);
        self.visit_expression(&member.object);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        match declarator
            .init
            .as_ref()
            .and_then(|init| self.loaded_module(init))
        {
            Some(module) => self.visit_expression(module),
            None => walk::walk_variable_declarator(self, declarator),
        }
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        // The names a load is assigned to are written here, not used.
        match self.loaded_module(&assignment.right) {
            Some(module) => self.visit_expression(module),
            None if matches!(
                assignment.right.get_inner_expression(),
                Expression::AwaitExpression(_)
            ) =>
            {
                self.visit_expression(&assignment.right);
            }
            None => walk::walk_assignment_expression(self, assignment),
        }
    }

    // `typeof open` in a type runs nothing.
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
}
