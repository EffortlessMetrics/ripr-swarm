//! #22525: a changed argument of a mocked call, checked only through what the
//! mock returns.
//!
//! ```ts
//! save(n: number) { return this.repo.put(n * 3); }   // was n * 2
//!
//! vi.spyOn(repo, "put").mockReturnValue(9);
//! expect(new Users(repo).save(1)).toBe(9);           // passes on both versions
//! ```
//!
//! The mock answers `9` whatever it is given, so the changed argument ends at
//! the mock and no check on the owner's result sees it.
//!
//! Credit is withdrawn only when all of this is read from the source:
//!
//! - the edit lies inside the arguments of one call `receiver.member(..)`, on
//!   both versions, and holds nothing that can do more than give a value (a
//!   call, an assignment, `await`, a function, an optional chain, a read
//!   through a value that may be missing);
//! - the receiver comes from outside the owner: a field nothing in the class
//!   builds, a parameter, or an import. No other receiver in the file has a
//!   call of the same member;
//! - every test with a strong assertion gives the member a value that does not
//!   depend on its arguments, and nothing in its reach gives it another one;
//! - no related test reads what the mock was called with.
//!
//! Anything else keeps the finding as it was.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, AssignmentExpression, AssignmentOperator, AssignmentTarget,
    AwaitExpression, BindingIdentifier, BindingPattern, CallExpression, ChainExpression, Class,
    ComputedMemberExpression, ConditionalExpression, Expression, ExpressionStatement,
    FormalParameters, Function, IdentifierReference, IfStatement, ImportDeclaration,
    LogicalExpression, LogicalOperator, MethodDefinition, NewExpression, ObjectProperty,
    PropertyDefinition, SpreadElement, StaticMemberExpression, SwitchStatement,
    TaggedTemplateExpression, UpdateExpression, VariableDeclarator, YieldExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;

use super::super::parse::parse_on_worker;
use super::super::source_type_for;
use super::{OracleStrength, Path, PathBuf, TypeScriptOwner, TypeScriptRelatedCandidate};

/// The mocked member that swallows the edit, `None` when a test may see it.
pub(super) fn ts_mocked_call_hides_argument(
    file: &Path,
    line: usize,
    old_line_text: Option<&str>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: Option<&HashMap<PathBuf, String>>,
) -> Option<String> {
    let sources = sources?;
    let call = changed_argument_call(file, sources.get(file)?, line, old_line_text?)?;
    let mut read: BTreeMap<&Path, TestFile> = BTreeMap::new();
    let mut hidden = false;
    for candidate in candidates
        .iter()
        .filter(|candidate| candidate.relation.uses_oracle())
    {
        let test = candidate.test;
        if !read.contains_key(test.file.as_path()) {
            let facts = read_test_file(&test.file, sources.get(&test.file)?, &call, owner)?;
            read.insert(&test.file, facts);
        }
        let facts = read.get(test.file.as_path())?;
        if facts.reads_the_arguments(test.line) {
            return None;
        }
        let strong = test
            .assertions
            .iter()
            .any(|assertion| assertion.oracle_strength.rank() >= OracleStrength::Strong.rank());
        if strong {
            if !facts.ignores_the_arguments(test.line, &call) {
                return None;
            }
            hidden = true;
        }
    }
    hidden.then_some(call.member)
}

/// The call whose arguments hold the edit.
#[derive(Clone, PartialEq, Eq)]
struct ChangedCall {
    member: String,
    /// The receiver as written, without whitespace: `this.repo`.
    receiver: String,
    /// `repo` when the receiver is an import of the owner's file.
    import: Option<String>,
}

fn changed_argument_call(
    file: &Path,
    source: &str,
    line: usize,
    old_line_text: &str,
) -> Option<ChangedCall> {
    let start = line_start(source, line)?;
    let end = source[start..]
        .find('\n')
        .map_or(source.len(), |at| start + at);
    let new_line = source[start..end].trim_end();
    let indent = new_line.len() - new_line.trim_start().len();
    let old_line = format!("{}{}", &new_line[..indent], old_line_text.trim());
    if old_line == new_line {
        return None;
    }
    let prefix = common(new_line.chars(), old_line.chars());
    let suffix = common(
        new_line[prefix..].chars().rev(),
        old_line[prefix..].chars().rev(),
    );
    let old_source = format!("{}{}{}", &source[..start], old_line, &source[end..]);
    let edit = |text: &str| (start + prefix, start + text.len() - suffix);
    let new = call_around(file, source, edit(new_line))?;
    let old = call_around(file, &old_source, edit(&old_line))?;
    (new == old).then_some(new)
}

/// Bytes both iterators share from their start.
fn common(left: impl Iterator<Item = char>, right: impl Iterator<Item = char>) -> usize {
    left.zip(right)
        .take_while(|(left, right)| left == right)
        .map(|(ch, _)| ch.len_utf8())
        .sum()
}

fn call_around(file: &Path, source: &str, edit: (usize, usize)) -> Option<ChangedCall> {
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut reader = OwnerFile {
            source,
            edit,
            call: None,
            effects: Vec::new(),
            receivers: BTreeMap::new(),
            built: BTreeSet::new(),
            imports: BTreeSet::new(),
        };
        reader.visit_program(&parsed.program);
        reader.answer()
    })
    .ok()
    .flatten()
}

/// Where a receiver starts: `Field("repo")` for `this.repo` and
/// `this.repo.users`, `Name("repo")` for `repo` and `repo.users`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Root {
    Field(String),
    Name(String),
}

fn root_of(expression: &Expression<'_>) -> Option<Root> {
    match expression.get_inner_expression() {
        Expression::Identifier(name) => Some(Root::Name(name.name.to_string())),
        Expression::StaticMemberExpression(member) => {
            if matches!(
                member.object.get_inner_expression(),
                Expression::ThisExpression(_)
            ) {
                return Some(Root::Field(member.property.name.to_string()));
            }
            root_of(&member.object)
        }
        _ => None,
    }
}

struct InnerCall {
    member: String,
    receiver: String,
    root: Root,
    arguments: Span,
}

struct OwnerFile<'s> {
    source: &'s str,
    edit: (usize, usize),
    /// The innermost call whose arguments hold the edit; `Some(None)` when it
    /// is not a call of a member.
    call: Option<Option<InnerCall>>,
    /// What can do more than give a value.
    effects: Vec<Span>,
    /// The receivers each member is called on.
    receivers: BTreeMap<String, BTreeSet<String>>,
    /// Fields and names the file itself gives a value.
    built: BTreeSet<Root>,
    imports: BTreeSet<String>,
}

impl OwnerFile<'_> {
    fn text(&self, span: Span) -> String {
        self.source
            .get(span.start as usize..span.end as usize)
            .unwrap_or_default()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect()
    }

    fn holds_edit(&self, span: Span) -> bool {
        span.start as usize <= self.edit.0 && self.edit.1 <= span.end as usize
    }

    fn answer(mut self) -> Option<ChangedCall> {
        let call = self.call.take()??;
        let touches = |span: &Span| {
            call.arguments.start <= span.start
                && span.end <= call.arguments.end
                && span.start as usize <= self.edit.1
                && self.edit.0 <= span.end as usize
        };
        if self.effects.iter().any(touches)
            || self.built.contains(&call.root)
            || self.receivers.get(&call.member)?.len() != 1
        {
            return None;
        }
        let import = match call.root {
            Root::Name(name) if self.imports.contains(&name) => Some(name),
            _ => None,
        };
        Some(ChangedCall {
            member: call.member,
            receiver: call.receiver,
            import,
        })
    }

    /// Reads the arguments of a call; `callee_end` is where the callee and its
    /// type arguments end.
    fn arguments(&mut self, callee_end: u32, end: u32, called: Option<(String, String, Root)>) {
        let Some(open) = self
            .source
            .get(callee_end as usize..end as usize)
            .and_then(|text| text.find('('))
        else {
            return;
        };
        let arguments = Span::new(callee_end + open as u32 + 1, end.saturating_sub(1));
        // Calls are met from the outside in, so the last one is the innermost.
        if self.holds_edit(arguments) {
            self.call = Some(called.map(|(member, receiver, root)| InnerCall {
                member,
                receiver,
                root,
                arguments,
            }));
        }
    }
}

/// Whether a field is filled from outside: `this.repo = repo`,
/// `this.repo = deps.repo ?? fallback`, `inject(Repo)`.
fn given_from_outside(value: &Expression<'_>) -> bool {
    match value.get_inner_expression() {
        Expression::Identifier(_) | Expression::StaticMemberExpression(_) => true,
        Expression::LogicalExpression(either) => {
            either.operator != LogicalOperator::And && given_from_outside(&either.left)
        }
        Expression::CallExpression(call) => {
            matches!(&call.callee, Expression::Identifier(name) if name.name == "inject")
        }
        _ => false,
    }
}

impl<'a> Visit<'a> for OwnerFile<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.effects.push(call.span);
        let called = match call.callee.get_inner_expression() {
            Expression::StaticMemberExpression(member) => {
                let receiver = self.text(member.object.span());
                let name = member.property.name.to_string();
                self.receivers
                    .entry(name.clone())
                    .or_default()
                    .insert(receiver.clone());
                root_of(&member.object)
                    .filter(|_| !member.optional && !call.optional)
                    .map(|root| (name, receiver, root))
            }
            _ => None,
        };
        let callee_end = call
            .type_arguments
            .as_ref()
            .map_or_else(|| call.callee.span().end, |types| types.span.end);
        self.arguments(callee_end, call.span.end, called);
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        self.effects.push(new.span);
        self.arguments(new.callee.span().end, new.span.end, None);
        walk::walk_new_expression(self, new);
    }

    fn visit_property_definition(&mut self, field: &PropertyDefinition<'a>) {
        if let (Some(name), Some(value)) = (field.key.static_name(), &field.value)
            && !given_from_outside(value)
        {
            self.built.insert(Root::Field(name.to_string()));
        }
        walk::walk_property_definition(self, field);
    }

    fn visit_method_definition(&mut self, method: &MethodDefinition<'a>) {
        if method.kind.is_accessor()
            && let Some(name) = method.key.static_name()
        {
            self.built.insert(Root::Field(name.to_string()));
        }
        walk::walk_method_definition(self, method);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        self.effects.push(assignment.span);
        match &assignment.left {
            AssignmentTarget::StaticMemberExpression(member)
                if matches!(member.object, Expression::ThisExpression(_))
                    && !(assignment.operator == AssignmentOperator::Assign
                        && given_from_outside(&assignment.right)) =>
            {
                self.built
                    .insert(Root::Field(member.property.name.to_string()));
            }
            AssignmentTarget::AssignmentTargetIdentifier(name) => {
                self.built.insert(Root::Name(name.name.to_string()));
            }
            _ => {}
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        for name in declarator.id.get_binding_identifiers() {
            self.built.insert(Root::Name(name.name.to_string()));
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        for specifier in import.specifiers.iter().flatten() {
            self.imports.insert(specifier.local().name.to_string());
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.effects.push(function.span);
        if let Some(name) = &function.id {
            self.built.insert(Root::Name(name.name.to_string()));
        }
        walk::walk_function(self, function, flags);
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        self.effects.push(class.span);
        if let Some(name) = &class.id {
            self.built.insert(Root::Name(name.name.to_string()));
        }
        walk::walk_class(self, class);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.effects.push(arrow.span);
        walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        self.effects.push(update.span);
    }

    fn visit_await_expression(&mut self, value: &AwaitExpression<'a>) {
        self.effects.push(value.span);
        walk::walk_await_expression(self, value);
    }

    fn visit_yield_expression(&mut self, value: &YieldExpression<'a>) {
        self.effects.push(value.span);
        walk::walk_yield_expression(self, value);
    }

    fn visit_tagged_template_expression(&mut self, tagged: &TaggedTemplateExpression<'a>) {
        self.effects.push(tagged.span);
        walk::walk_tagged_template_expression(self, tagged);
    }

    fn visit_chain_expression(&mut self, chain: &ChainExpression<'a>) {
        self.effects.push(chain.span);
        walk::walk_chain_expression(self, chain);
    }

    fn visit_spread_element(&mut self, spread: &SpreadElement<'a>) {
        self.effects.push(spread.span);
        walk::walk_spread_element(self, spread);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        // `dto.user.id` throws when `dto.user` is missing.
        if let Expression::StaticMemberExpression(object) = member.object.get_inner_expression()
            && !matches!(object.object, Expression::ThisExpression(_))
        {
            self.effects.push(member.span);
        }
        walk::walk_static_member_expression(self, member);
    }

    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        if !matches!(member.object, Expression::Identifier(_)) {
            self.effects.push(member.span);
        }
        walk::walk_computed_member_expression(self, member);
    }
}

/// Where something in a test file applies: the lines of the innermost `it` or
/// `describe` around it, and the named function that has to be called for it.
#[derive(Clone, Default)]
struct Place {
    lines: Option<(usize, usize)>,
    function: Option<String>,
}

/// One way the file gives the member a value.
struct Given {
    place: Place,
    /// `repo` for `vi.spyOn(repo, 'put')`, `const repo = { put: .. }`.
    object: Option<String>,
    /// The object is reached through another: `users.repo`, `Repo.prototype`.
    through: bool,
    /// The value does not depend on the arguments.
    fixed: bool,
    /// Written in an object, so a spy on that object replaces it.
    in_object: bool,
    /// It answers one call only: `mockReturnValueOnce`.
    once: bool,
    span: Span,
}

/// `new Users(repo)` or `save(repo, 1)`.
struct OwnerUse {
    place: Place,
    names: BTreeSet<String>,
    span: Span,
    has_arguments: bool,
}

#[derive(Default)]
struct TestFile {
    given: Vec<Given>,
    uses: Vec<OwnerUse>,
    /// Every read of a name.
    names: Vec<(String, Place)>,
    /// Reads of what a mock was called with.
    argument_reads: Vec<Place>,
    /// Calls of the owner by its own name.
    owner_calls: Vec<Place>,
    /// Calls inside a test that bring real methods back:
    /// `vi.restoreAllMocks()`.
    restores: Vec<Place>,
}

impl TestFile {
    fn covers(&self, place: &Place, line: usize) -> bool {
        place
            .lines
            .is_none_or(|(first, last)| first <= line && line <= last)
            && place
                .function
                .as_ref()
                .is_none_or(|function| self.names_it(function, line))
    }

    /// Whether `name` is read where the test at `line` runs it.
    fn names_it(&self, name: &str, line: usize) -> bool {
        self.names.iter().any(|(read, place)| {
            read == name
                && place.function.is_none()
                && place
                    .lines
                    .is_none_or(|(first, last)| first <= line && line <= last)
        })
    }

    fn reads_the_arguments(&self, line: usize) -> bool {
        self.argument_reads.iter().any(|place| {
            place
                .lines
                .is_none_or(|(first, last)| first <= line && line <= last)
        })
    }

    fn ignores_the_arguments(&self, line: usize, call: &ChangedCall) -> bool {
        let here: Vec<&Given> = self
            .given
            .iter()
            .filter(|given| self.covers(&given.place, line))
            .filter(|given| {
                !given.in_object
                    || given.object.as_ref().is_none_or(|object| {
                        // `const users = new Users({ put: .. })` is one use.
                        self.names_it(object, line)
                    })
            })
            .collect();
        let replaced = |object: &Option<String>| {
            here.iter()
                .any(|given| !given.in_object && object.is_some() && given.object == *object)
        };
        if here
            .iter()
            .any(|given| !given.fixed && !(given.in_object && replaced(&given.object)))
        {
            return false;
        }
        let runs_here = |place: &&Place| self.covers(place, line);
        if self.restores.iter().any(|place| runs_here(&place))
            || here.iter().any(|given| given.once)
                && self.owner_calls.iter().filter(runs_here).count() > 1
        {
            return false;
        }
        let fixed: Vec<&&Given> = here
            .iter()
            .filter(|given| given.fixed)
            .filter(|given| match &call.import {
                Some(import) => given.object.as_ref() == Some(import),
                None => true,
            })
            .collect();
        !fixed.is_empty()
            && self
                .uses
                .iter()
                .filter(|_| call.import.is_none())
                .filter(|used| self.covers(&used.place, line))
                .all(|used| {
                    fixed.iter().any(|given| {
                        if !used.has_arguments {
                            return given.through;
                        }
                        given
                            .object
                            .as_ref()
                            .is_some_and(|object| used.names.contains(object))
                            || given.through
                            || used.span.start <= given.span.start
                                && given.span.end <= used.span.end
                    })
                })
    }
}

fn read_test_file(
    file: &Path,
    source: &str,
    call: &ChangedCall,
    owner: &TypeScriptOwner,
) -> Option<TestFile> {
    let member = call.member.clone();
    let owner_name = owner.name.clone();
    let owner = owner
        .class_name
        .clone()
        .unwrap_or_else(|| owner.name.clone());
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut reader = TestReader {
            line_starts: std::iter::once(0)
                .chain(source.match_indices('\n').map(|(at, _)| at + 1))
                .collect(),
            member,
            owner,
            owner_name,
            place: Place::default(),
            in_test: false,
            optional: false,
            handed_over: Vec::new(),
            object: None,
            read_calls: BTreeSet::new(),
            by_name: Vec::new(),
            stands_for_member: BTreeSet::new(),
            file: TestFile::default(),
        };
        reader.visit_program(&parsed.program);
        Some(reader.finish())
    })
    .ok()
    .flatten()
}

/// A mock's value as the code gives it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Value {
    /// Nothing is said: a bare `vi.spyOn(repo, 'put')` calls through.
    Unsaid,
    Fixed,
    /// Fixed for one call.
    Once,
    Other,
}

/// What a mock call is about.
enum Subject {
    /// `vi.spyOn(repo, 'put')`, `vi.mocked(repo.put)`, `repo.put`.
    Member {
        object: Option<String>,
        through: bool,
    },
    /// `vi.fn()`
    Function,
    /// `putMock`
    Name(String),
}

/// Calls on a mock that give a value whatever the arguments are.
const FIXED_VALUES: [&str; 11] = [
    "mockReturnValue",
    "mockReturnValueOnce",
    "mockResolvedValue",
    "mockResolvedValueOnce",
    "mockRejectedValue",
    "mockRejectedValueOnce",
    "mockReturnThis",
    "returns",
    "resolves",
    "rejects",
    "returnsThis",
];

/// Calls on a mock whose function decides.
const GIVEN_FUNCTIONS: [&str; 4] = [
    "mockImplementation",
    "mockImplementationOnce",
    "callsFake",
    "withImplementation",
];

const SAYS_NOTHING: [&str; 4] = ["mockClear", "mockName", "mockReset", "resetHistory"];

const TESTS: [&str; 5] = ["it", "test", "specify", "fit", "xit"];

const SUITES: [&str; 5] = ["describe", "suite", "context", "fdescribe", "xdescribe"];

/// Calls that may bring every real method back.
const RESTORES: [&str; 5] = [
    "restoreAllMocks",
    "resetAllMocks",
    "restoreAll",
    "restore",
    "verifyAndRestore",
];

/// Checks that print a mock with its calls.
const SNAPSHOTS: [&str; 3] = [
    "toMatchSnapshot",
    "toMatchInlineSnapshot",
    "toMatchFileSnapshot",
];

struct TestReader {
    line_starts: Vec<usize>,
    member: String,
    owner: String,
    owner_name: String,
    place: Place,
    in_test: bool,
    /// Under a condition, or behind a `Proxy`.
    optional: bool,
    /// Names given to a function whose own answer nobody uses (`sent(put, 3)`)
    /// or to a snapshot: it may check what the mock was called with.
    handed_over: Vec<(BTreeSet<String>, Place)>,
    /// The variable whose value is being read.
    object: Option<String>,
    /// Inner calls of a chain that was read from its end.
    read_calls: BTreeSet<Span>,
    /// Values given to a mock through its own name: `putMock.mockReturnValue`.
    by_name: Vec<(String, Given)>,
    /// Names that hold the mock of the member.
    stands_for_member: BTreeSet<String>,
    file: TestFile,
}

/// The name a value starts from, and whether it is reached through it.
fn object_name(expression: &Expression<'_>) -> (Option<String>, bool) {
    match expression.get_inner_expression() {
        Expression::Identifier(name) => (Some(name.name.to_string()), false),
        Expression::StaticMemberExpression(member) => (object_name(&member.object).0, true),
        Expression::ComputedMemberExpression(member) => (object_name(&member.object).0, true),
        _ => (None, true),
    }
}

/// Whether the function gives the same whatever it is called with.
fn ignores_parameters(parameters: &FormalParameters<'_>, read: &BTreeSet<String>) -> bool {
    parameters.rest.is_none()
        && !read.contains("arguments")
        && parameters
            .items
            .iter()
            .all(|parameter| match &parameter.pattern {
                BindingPattern::BindingIdentifier(name) => !read.contains(name.name.as_str()),
                _ => false,
            })
}

#[derive(Default)]
struct NamesRead(BTreeSet<String>);

impl<'a> Visit<'a> for NamesRead {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.0.insert(name.name.to_string());
    }
}

fn function_value(function: &Expression<'_>) -> Value {
    let mut names = NamesRead::default();
    let fixed = match function.get_inner_expression() {
        Expression::ArrowFunctionExpression(arrow) => {
            names.visit_function_body(&arrow.body);
            ignores_parameters(&arrow.params, &names.0)
        }
        Expression::FunctionExpression(function) => {
            if let Some(body) = &function.body {
                names.visit_function_body(body);
            }
            !function.generator && ignores_parameters(&function.params, &names.0)
        }
        _ => false,
    };
    if fixed { Value::Fixed } else { Value::Other }
}

fn argument_value(argument: Option<&Argument<'_>>) -> Value {
    match argument {
        Some(argument) => argument
            .as_expression()
            .map_or(Value::Other, function_value),
        None => Value::Fixed,
    }
}

/// The last name of a callee: `fn` for `vi.fn`.
fn callee_name<'b>(callee: &'b Expression<'_>) -> Option<&'b str> {
    match callee.get_inner_expression() {
        Expression::Identifier(name) => Some(name.name.as_str()),
        Expression::StaticMemberExpression(member) => Some(member.property.name.as_str()),
        _ => None,
    }
}

/// `it` for `it.each(rows)` and `it.skipIf(x)`.
fn first_name<'b>(callee: &'b Expression<'_>) -> Option<&'b str> {
    match callee.get_inner_expression() {
        Expression::Identifier(name) => Some(name.name.as_str()),
        Expression::StaticMemberExpression(member) => first_name(&member.object),
        Expression::CallExpression(call) => first_name(&call.callee),
        Expression::TaggedTemplateExpression(tagged) => first_name(&tagged.tag),
        _ => None,
    }
}

fn is_function(expression: &Expression<'_>) -> bool {
    matches!(
        expression.get_inner_expression(),
        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
    )
}

impl TestReader {
    fn line(&self, at: u32) -> usize {
        self.line_starts
            .partition_point(|start| *start <= at as usize)
    }

    /// What a mock expression is about and the value it is given.
    fn mock(&mut self, expression: &Expression<'_>) -> Option<(Subject, Value)> {
        let expression = expression.get_inner_expression();
        match expression {
            Expression::CallExpression(call) => self.mock_call(call),
            Expression::StaticMemberExpression(member)
                if member.property.name == self.member.as_str() =>
            {
                let (object, through) = object_name(&member.object);
                Some((Subject::Member { object, through }, Value::Unsaid))
            }
            Expression::Identifier(name) => {
                Some((Subject::Name(name.name.to_string()), Value::Unsaid))
            }
            _ => None,
        }
    }

    fn mock_call(&mut self, call: &CallExpression<'_>) -> Option<(Subject, Value)> {
        let name = callee_name(&call.callee)?;
        let first = call.arguments.first().and_then(Argument::as_expression);
        let on_a_mock = FIXED_VALUES.contains(&name)
            || GIVEN_FUNCTIONS.contains(&name)
            || SAYS_NOTHING.contains(&name)
            || name.starts_with("mock") && name != "mock" && name != "mocked"
            || [
                "callThrough",
                "callsArg",
                "withArgs",
                "restore",
                "returnsArg",
            ]
            .contains(&name);
        if on_a_mock && let Expression::StaticMemberExpression(member) = &call.callee {
            let (subject, before) = self.mock(&member.object)?;
            self.read_calls.insert(call.span);
            let here = if FIXED_VALUES.contains(&name) {
                if name.ends_with("Once") {
                    Value::Once
                } else {
                    Value::Fixed
                }
            } else if GIVEN_FUNCTIONS.contains(&name) {
                argument_value(call.arguments.first())
            } else if SAYS_NOTHING.contains(&name) {
                before
            } else {
                Value::Other
            };
            let value = match (before, here) {
                (Value::Other, _) | (Value::Once, Value::Fixed) => before,
                _ => here,
            };
            return Some((subject, value));
        }
        match name {
            "mocked" => {
                let answer = self.mock(first?)?;
                self.read_calls.insert(call.span);
                Some(answer)
            }
            "spyOn" | "stub" | "method" | "replace" if call.arguments.len() >= 2 => {
                let Some(Expression::StringLiteral(member)) =
                    call.arguments.get(1).and_then(Argument::as_expression)
                else {
                    return None;
                };
                if member.value != self.member.as_str() {
                    return None;
                }
                self.read_calls.insert(call.span);
                let (object, through) = object_name(first?);
                let value = match call.arguments.get(2) {
                    Some(given) => argument_value(Some(given)),
                    None if name == "stub" => Value::Fixed,
                    None => Value::Unsaid,
                };
                Some((Subject::Member { object, through }, value))
            }
            "fn" | "stub" | "createSpy" => {
                self.read_calls.insert(call.span);
                let value = if name == "fn" {
                    argument_value(call.arguments.first())
                } else {
                    Value::Fixed
                };
                Some((Subject::Function, value))
            }
            _ => None,
        }
    }

    fn give(
        &mut self,
        object: Option<String>,
        through: bool,
        value: Value,
        in_object: bool,
        span: Span,
    ) {
        if value != Value::Unsaid {
            let given = self.given(object, through, value, in_object, span);
            self.file.given.push(given);
        }
    }

    fn given(
        &self,
        object: Option<String>,
        through: bool,
        value: Value,
        in_object: bool,
        span: Span,
    ) -> Given {
        Given {
            place: self.place.clone(),
            object,
            through,
            fixed: matches!(value, Value::Fixed | Value::Once) && !self.optional,
            in_object,
            once: value == Value::Once,
            span,
        }
    }

    fn give_name(&mut self, name: String, value: Value, span: Span) {
        let given = self.given(None, true, value, false, span);
        self.by_name.push((name, given));
    }

    /// Reads what runs only under a condition.
    fn optionally(&mut self, read: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.optional, true);
        read(self);
        self.optional = outer;
    }

    /// The member of an object is given `value`.
    fn give_member(
        &mut self,
        object: Option<String>,
        through: bool,
        value: &Expression<'_>,
        in_object: bool,
    ) {
        let span = value.span();
        let given = match value.get_inner_expression() {
            function if is_function(function) => function_value(function),
            Expression::CallExpression(_) => match self.mock(value) {
                Some((Subject::Function, value)) => value,
                _ => Value::Other,
            },
            Expression::Identifier(name) => {
                self.stands_for_member.insert(name.name.to_string());
                // Its own value is read where the name gets it.
                Value::Unsaid
            }
            other if other.is_literal() => Value::Unsaid,
            _ => Value::Other,
        };
        self.give(object, through, given, in_object, span);
    }

    fn finish(mut self) -> TestFile {
        for (name, given) in std::mem::take(&mut self.by_name) {
            if self.stands_for_member.contains(&name) {
                self.file.given.push(given);
            }
        }
        let mut mocks = std::mem::take(&mut self.stands_for_member);
        mocks.extend(
            self.file
                .given
                .iter()
                .filter_map(|given| given.object.clone()),
        );
        for (names, place) in std::mem::take(&mut self.handed_over) {
            if !names.is_disjoint(&mocks) {
                self.file.argument_reads.push(place);
            }
        }
        self.file
    }

    fn within<R>(&mut self, function: Option<String>, read: impl FnOnce(&mut Self) -> R) -> R {
        let Some(function) = function else {
            return read(self);
        };
        let outer = self.place.function.replace(function);
        let answer = read(self);
        self.place.function = outer;
        answer
    }

    fn owner_use(&mut self, callee: &Expression<'_>, arguments: &[Argument<'_>], span: Span) {
        if callee_name(callee) != Some(self.owner.as_str()) {
            return;
        }
        let mut names = NamesRead::default();
        for argument in arguments {
            names.visit_argument(argument);
        }
        self.file.uses.push(OwnerUse {
            place: self.place.clone(),
            names: names.0,
            span,
            has_arguments: !arguments.is_empty(),
        });
    }
}

impl<'a> Visit<'a> for TestReader {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.owner_use(&call.callee, &call.arguments, call.span);
        let called = callee_name(&call.callee);
        if called == Some(self.owner_name.as_str()) {
            self.file.owner_calls.push(self.place.clone());
        }
        if self.in_test && called.is_some_and(|name| RESTORES.contains(&name)) {
            self.file.restores.push(self.place.clone());
        }
        if !self.read_calls.contains(&call.span) {
            // Read from the end of the chain, which is met first.
            let read = match &call.callee {
                Expression::StaticMemberExpression(_) | Expression::Identifier(_) => {
                    self.mock_call(call)
                }
                _ => None,
            };
            match read {
                Some((Subject::Member { object, through }, value)) => {
                    self.give(object, through, value, false, call.span);
                }
                Some((Subject::Name(name), value)) if value != Value::Unsaid => {
                    self.give_name(name, value, call.span);
                }
                _ => {}
            }
        }
        let outer = self.place.clone();
        let takes_function = call
            .arguments
            .iter()
            .filter_map(Argument::as_expression)
            .any(is_function);
        let was_in_test = self.in_test;
        if takes_function
            && let Some(name) = first_name(&call.callee)
            && (SUITES.contains(&name) || TESTS.contains(&name))
        {
            self.in_test |= TESTS.contains(&name);
            self.place.lines = Some((self.line(call.span.start), self.line(call.span.end)));
        } else if matches!(callee_name(&call.callee), Some("mock" | "doMock")) {
            // The factory of a module mock: what it gives is not placed.
            self.place.function = Some("vi.mock".to_string());
        }
        walk::walk_call_expression(self, call);
        self.place = outer;
        self.in_test = was_in_test;
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        self.owner_use(&new.callee, &new.arguments, new.span);
        if callee_name(&new.callee) == Some("Proxy") {
            self.optionally(|reader| walk::walk_new_expression(reader, new));
        } else {
            walk::walk_new_expression(self, new);
        }
    }

    fn visit_if_statement(&mut self, choice: &IfStatement<'a>) {
        self.optionally(|reader| walk::walk_if_statement(reader, choice));
    }

    fn visit_conditional_expression(&mut self, choice: &ConditionalExpression<'a>) {
        self.optionally(|reader| walk::walk_conditional_expression(reader, choice));
    }

    fn visit_logical_expression(&mut self, choice: &LogicalExpression<'a>) {
        self.optionally(|reader| walk::walk_logical_expression(reader, choice));
    }

    fn visit_switch_statement(&mut self, choice: &SwitchStatement<'a>) {
        self.optionally(|reader| walk::walk_switch_statement(reader, choice));
    }

    fn visit_expression_statement(&mut self, statement: &ExpressionStatement<'a>) {
        let mut value = statement.expression.get_inner_expression();
        if let Expression::AwaitExpression(awaited) = value {
            value = awaited.argument.get_inner_expression();
        }
        if let Expression::CallExpression(call) = value
            && let Expression::Identifier(name) = &call.callee
            && ![self.owner_name.as_str(), "spyOn", "stub"].contains(&name.name.as_str())
        {
            let mut names = NamesRead::default();
            for argument in &call.arguments {
                if !argument.as_expression().is_some_and(is_function) {
                    names.visit_argument(argument);
                }
            }
            self.handed_over.push((names.0, self.place.clone()));
        }
        walk::walk_expression_statement(self, statement);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        let BindingPattern::BindingIdentifier(name) = &declarator.id else {
            walk::walk_variable_declarator(self, declarator);
            return;
        };
        let name = name.name.to_string();
        let Some(value) = &declarator.init else {
            return;
        };
        if is_function(value) {
            self.within(Some(name), |reader| reader.visit_expression(value));
            return;
        }
        match self.mock(value) {
            Some((Subject::Function, given)) => {
                self.give_name(name.clone(), given, value.span());
            }
            // The spy itself is read when the call is met.
            Some((Subject::Member { object, through }, given)) => {
                self.stands_for_member.insert(name.clone());
                self.give(object, through, given, false, value.span());
            }
            _ => {}
        }
        let outer = self.object.replace(name);
        self.visit_expression(value);
        self.object = outer;
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        let outer = self.object.clone();
        match &assignment.left {
            AssignmentTarget::StaticMemberExpression(member)
                if member.property.name == self.member.as_str() =>
            {
                let (object, through) = object_name(&member.object);
                self.give_member(object, through, &assignment.right, false);
            }
            AssignmentTarget::AssignmentTargetIdentifier(name) => {
                self.object = Some(name.name.to_string());
                if let Some((Subject::Member { object, through }, given)) =
                    self.mock(&assignment.right)
                {
                    self.stands_for_member.insert(name.name.to_string());
                    self.give(object, through, given, false, assignment.right.span());
                } else if let Some((Subject::Function, given)) = self.mock(&assignment.right) {
                    self.give_name(name.name.to_string(), given, assignment.right.span());
                }
            }
            _ => {}
        }
        walk::walk_assignment_expression(self, assignment);
        self.object = outer;
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        if property.key.static_name().as_deref() == Some(self.member.as_str()) {
            let object = self.object.clone();
            self.give_member(object, false, &property.value, true);
        }
        walk::walk_object_property(self, property);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        let name = function.id.as_ref().map(|name| name.name.to_string());
        self.within(name, |reader| walk::walk_function(reader, function, flags));
    }

    fn visit_method_definition(&mut self, method: &MethodDefinition<'a>) {
        let name = method.key.static_name().map(|name| name.to_string());
        self.within(name, |reader| {
            walk::walk_method_definition(reader, method);
        });
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        let name = member.property.name.as_str();
        let module_mock = matches!(&member.object, Expression::Identifier(name) if matches!(name.name.as_str(), "vi" | "jest"));
        if SNAPSHOTS.contains(&name)
            && let Expression::CallExpression(expect) = member.object.get_inner_expression()
        {
            let mut names = NamesRead::default();
            for argument in &expect.arguments {
                // `expect(put)`, not `expect(new Users(repo).save(1))`.
                if let Some(Expression::Identifier(_) | Expression::StaticMemberExpression(_)) =
                    argument.as_expression()
                {
                    names.visit_argument(argument);
                }
            }
            self.handed_over.push((names.0, self.place.clone()));
        }
        let lower = name.to_ascii_lowercase();
        if lower.contains("called") && lower.contains("with")
            || name == "mock" && !module_mock
            || matches!(
                name,
                "calls" | "lastCall" | "firstCall" | "getCall" | "getCalls" | "args" | "lastArg"
            )
        {
            self.file.argument_reads.push(self.place.clone());
        }
        walk::walk_static_member_expression(self, member);
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.file
            .names
            .push((name.name.to_string(), self.place.clone()));
    }

    fn visit_binding_identifier(&mut self, _: &BindingIdentifier<'a>) {}
}

fn line_start(source: &str, line: usize) -> Option<usize> {
    match line {
        0 => None,
        1 => Some(0),
        _ => source
            .match_indices('\n')
            .nth(line - 2)
            .map(|(at, _)| at + 1),
    }
}
