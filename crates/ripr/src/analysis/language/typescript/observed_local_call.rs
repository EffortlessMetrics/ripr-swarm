//! What a repair needs to know about the test statement it borrows (#22152,
//! #22166), read from the test's own source.
//!
//! `const r = area(2, 3); expect(r).toBe(1);` observes only `r`, so the finding
//! did not say which input the test uses, and the repair could repeat the
//! assertion the test already makes. [`observed_local_call`] states the call
//! behind the local. [`second_checks`] states when a line added after the
//! assertion cannot help: it is returned, or the test counts its assertions.

use super::classifier::observed_local_initializer;
use super::parse::parse_on_worker;
use super::{TypeScriptAssertion, TypeScriptOwner, TypeScriptTest, source_type_for};
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrowFunctionExpression, AssignmentExpression, AssignmentTarget,
    AssignmentTargetPropertyIdentifier, BindingIdentifier, BindingPattern, CallExpression,
    ChainElement, Expression, Function, IdentifierReference, Program, ReturnStatement,
    SimpleAssignmentTarget, UnaryExpression, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};
use oxc_syntax::operator::UnaryOperator;
use oxc_syntax::scope::ScopeFlags;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// `area(2, 3)`, or `await area(2, 3)`, when the asserted local holds exactly
/// that call of the owner, called by its own name, by an `alias` or as a
/// member of an object. Type arguments, casts and parentheses around the call
/// are left out. Anything else, such as `area(2, 3) + 1`, is `None`. So is any
/// local of a test that waits through a matcher (`expect(p).resolves`): the
/// local is then a promise, which `toBe` never equals. So is a call that reads
/// a name the test binds twice, or binds or writes to before the assertion.
pub(super) fn observed_local_call(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
    owner: &TypeScriptOwner,
    aliases: &[String],
) -> Option<String> {
    let code = super::classifier::mask_comments_and_strings(&test.body_text);
    if [".resolves", ".rejects"]
        .iter()
        .any(|wait| code.contains(wait))
    {
        return None;
    }
    let local = observed_local_initializer(test, assertion)?;
    let initializer = local.text;
    // `parse_expression` rejects a top-level `await`.
    let wrapped = format!("async () => ({initializer}\n)");
    let mut names = aliases.to_vec();
    names.push(owner.name.clone());
    let member = owner.name.clone();
    let (call, names) = parse_on_worker(&test.file, &wrapped, move |file, source, allocator| {
        let expression = parse_wrapped(file, source, allocator)?;
        let Expression::ArrowFunctionExpression(arrow) = &expression else {
            return None;
        };
        let (awaited, call) = whole_call(arrow.get_expression()?)?;
        let mut read = ReadNames::default();
        let callee = match call.callee.get_inner_expression() {
            Expression::Identifier(id) if names.iter().any(|name| id.name.as_str() == name) => {
                read.visit_identifier_reference(id);
                id.span.source_text(source)
            }
            Expression::StaticMemberExpression(access)
                if !access.optional
                    && access.property.name.as_str() == member
                    && matches!(access.object, Expression::Identifier(_)) =>
            {
                read.visit_expression(&access.object);
                access.span.source_text(source)
            }
            _ => return None,
        };
        let arguments = call
            .arguments
            .iter()
            .map(|argument| one_line(argument.span().source_text(source)))
            .collect::<Option<Vec<_>>>()?
            .join(", ");
        let wait = if awaited { "await " } else { "" };
        read.visit_arguments(&call.arguments);
        Some((format!("{wait}{callee}({arguments})"), read.0))
    })
    .ok()??;
    (!any_may_change(test, names, local.name_start..local.last_use)).then_some(call)
}

#[derive(Default)]
struct ReadNames(HashSet<String>);

impl<'a> Visit<'a> for ReadNames {
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.0.insert(id.name.to_string());
    }
}

/// Whether the test binds one of `names` more than once, or binds it or writes
/// to it or to a member of it between the call and the assertion, so that a call
/// copied to the assertion may read another value there. One binding in between
/// may hide a name of the module (`{ const h = 4; expect(r).toBe(1); }`). A write
/// in a function may run at any time. A change through a method (`o.push(2)`) or
/// another name is not seen.
fn any_may_change(
    test: &TypeScriptTest,
    names: HashSet<String>,
    call_to_check: std::ops::Range<usize>,
) -> bool {
    struct Writes {
        names: HashSet<String>,
        call_to_check: std::ops::Range<usize>,
        /// How many functions around the node do not hold the call.
        elsewhere: usize,
        /// The call itself, whose own callbacks may bind a name: `area(2, (h) => h)`.
        call: Option<Span>,
        seen: HashSet<String>,
        may_change: bool,
    }
    impl Writes {
        fn holds_the_call(&self, span: Span) -> bool {
            (span.start as usize..span.end as usize).contains(&self.call_to_check.start)
        }

        fn write(&mut self, name: &str, at: u32) {
            self.may_change |= self.names.contains(name)
                && (self.elsewhere > 0 || self.call_to_check.contains(&(at as usize)));
        }

        /// A write to `target`, which may be a member of a name.
        fn write_to(&mut self, target: &Expression<'_>, at: u32) {
            let mut object = Some(target);
            while let Some(expression) = object.map(Expression::get_inner_expression) {
                if let Expression::Identifier(id) = expression {
                    self.write(id.name.as_str(), at);
                }
                object = match expression {
                    Expression::ChainExpression(chain) => match &chain.expression {
                        ChainElement::TSNonNullExpression(typed) => Some(&typed.expression),
                        element => element.as_member_expression().map(|member| member.object()),
                    },
                    _ => expression
                        .as_member_expression()
                        .map(|member| member.object()),
                };
            }
        }
    }
    impl<'a> Visit<'a> for Writes {
        fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
            if self.names.contains(id.name.as_str()) {
                let between = self.call_to_check.contains(&(id.span.start as usize))
                    && !self
                        .call
                        .is_some_and(|call| call.contains_inclusive(id.span));
                self.may_change |= between | !self.seen.insert(id.name.to_string());
            }
        }

        fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
            if declarator.id.span().start as usize == self.call_to_check.start {
                self.call = declarator.init.as_ref().map(GetSpan::span);
            }
            walk::walk_variable_declarator(self, declarator);
        }

        fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
            let elsewhere = usize::from(!self.holds_the_call(function.span));
            self.elsewhere += elsewhere;
            walk::walk_function(self, function, flags);
            self.elsewhere -= elsewhere;
        }

        fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
            let elsewhere = usize::from(!self.holds_the_call(arrow.span));
            self.elsewhere += elsewhere;
            walk::walk_arrow_function_expression(self, arrow);
            self.elsewhere -= elsewhere;
        }

        // `h = 4`, `h! = 4`, `row.h++`, `[h] = [4]` and `for (h of rows)`.
        fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
            let at = target.span().start;
            if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = target {
                self.write(id.name.as_str(), at);
            } else if let Some(member) = target.as_member_expression() {
                self.write_to(member.object(), at);
            } else if let Some(typed) = target.get_expression() {
                self.write_to(typed, at);
            }
            walk::walk_simple_assignment_target(self, target);
        }

        // `delete row.h` and `delete row?.h`.
        fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
            if unary.operator == UnaryOperator::Delete {
                self.write_to(&unary.argument, unary.span.start);
            }
            walk::walk_unary_expression(self, unary);
        }

        // `({ h } = row)`.
        fn visit_assignment_target_property_identifier(
            &mut self,
            target: &AssignmentTargetPropertyIdentifier<'a>,
        ) {
            self.write(target.binding.name.as_str(), target.span.start);
            walk::walk_assignment_target_property_identifier(self, target);
        }
    }
    if names.is_empty() {
        return false;
    }
    parse_on_worker(&test.file, &test.body_text, move |file, body, allocator| {
        let parsed = Parser::new(allocator, body, source_type_for(file)).parse();
        let mut writes = Writes {
            names,
            call_to_check,
            elsewhere: 0,
            call: None,
            seen: HashSet::new(),
            may_change: false,
        };
        writes.visit_program(&parsed.program);
        parsed.panicked || writes.may_change
    })
    .unwrap_or(true)
}

fn parse_wrapped<'a>(
    file: &Path,
    source: &'a str,
    allocator: &'a Allocator,
) -> Option<Expression<'a>> {
    let expression = Parser::new(allocator, source, source_type_for(file))
        .parse_expression()
        .ok()?;
    (expression.span().end as usize == source.len()).then_some(expression)
}

/// The call that is the whole value of `expression`, and whether the value is
/// awaited.
fn whole_call<'a, 'b>(expression: &'b Expression<'a>) -> Option<(bool, &'b CallExpression<'a>)> {
    match expression.get_inner_expression() {
        Expression::CallExpression(call) if !call.optional => Some((false, call)),
        Expression::AwaitExpression(wait) => match wait.argument.get_inner_expression() {
            Expression::CallExpression(call) if !call.optional => Some((true, call)),
            _ => None,
        },
        _ => None,
    }
}

/// `text` on one line. In a template, before a comment ends and between two
/// statements a line break means something, so such text is refused.
fn one_line(text: &str) -> Option<String> {
    if !text.contains(['\n', '\r']) {
        return Some(text.to_string());
    }
    let holds_code = ["`", "/", "\\", "=>", "function", "class", ") {", "){"]
        .iter()
        .any(|part| text.contains(part));
    (!holds_code).then(|| text.lines().map(str::trim).collect::<Vec<_>>().join(" "))
}

/// For each of `checks`, why one more assertion after it cannot help its test:
/// `returned` when nothing runs after it (`return expect(area(2, 3)).toBe(1);`),
/// `counted` when the test states how many assertions it makes
/// (`expect.assertions(1)`, or `t.plan(1)` where the check is one of `t`'s own),
/// `hook_counted` when a `beforeEach` around it does, or any
/// one of the file for a check without a place of its own. A test or a hook also
/// counts through a function of the file that it calls by name. `expect.hasAssertions()`
/// only asks for one. Each entry names its index in `checks`.
pub(super) fn second_checks(
    checks: &[(&TypeScriptTest, &TypeScriptAssertion)],
    sources: Option<&HashMap<PathBuf, String>>,
) -> Vec<(usize, &'static str)> {
    let mut by_file: BTreeMap<&Path, Vec<usize>> = BTreeMap::new();
    for (index, (test, _)) in checks.iter().enumerate() {
        by_file.entry(test.file.as_path()).or_default().push(index);
    }
    let mut found = Vec::new();
    for (path, indexes) in by_file {
        let source = sources.and_then(|files| files.get(path));
        // The count may stand in a hook or in a helper outside of the test.
        let counted_in_file = source.is_some_and(|source| {
            // `plan` in the test itself is asked for below.
            source.contains("assertions") || source.contains(".plan(")
        });
        let mut placed = Vec::new();
        let mut unplaced = Vec::new();
        for index in indexes {
            let (test, assertion) = checks[index];
            let counts = ["return", "assertions", "plan"]
                .iter()
                .any(|word| test.body_text.contains(word));
            match assertion.observed_start {
                Some(at) if counted_in_file || counts => placed.push((index, at)),
                Some(_) => {}
                // A table row, and a check in or behind text that the test
                // reader rewrote, know their line in the test only.
                None => {
                    let reason = counts.then(|| reason_in_body(test, assertion)).flatten();
                    match reason {
                        Some(reason) => found.push((index, reason)),
                        None if counted_in_file => unplaced.push(index),
                        None => {}
                    }
                }
            }
        }
        // One parse of the file answers for all of its tests.
        if let Some(source) = source
            && !(placed.is_empty() && unplaced.is_empty())
        {
            let bodies: HashMap<usize, String> = unplaced
                .iter()
                .map(|index| {
                    let body = &checks[*index].0.body_text;
                    (*index, super::classifier::mask_comments_and_strings(body))
                })
                .collect();
            let read = parse_on_worker(path, source, move |file, source, allocator| {
                let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
                let mut counts = Counts::default();
                counts.visit_program(&parsed.program);
                counts.follow_helpers();
                let mut read: Vec<_> = placed
                    .into_iter()
                    .filter_map(|(index, at)| {
                        Some((index, counts.reason(&Place::read(&parsed.program, at))?))
                    })
                    .collect();
                // Without a place, any counting hook of the file may be meant.
                if counts
                    .hooks
                    .iter()
                    .any(|(_, hook)| counts.hook_counts(hook) || counts.hook_plans(hook))
                {
                    read.extend(unplaced.into_iter().map(|index| (index, "hook_counted")));
                } else {
                    // `it.each(rows)('a', (w) => { setup(); ... })`: the text of
                    // the test is all there is to find the helper by.
                    let names: Vec<_> = counts.counting_names().collect();
                    read.extend(unplaced.into_iter().filter_map(|index| {
                        names
                            .iter()
                            .any(|name| calls_name(&bodies[&index], name))
                            .then_some((index, "counted"))
                    }));
                }
                read
            });
            found.extend(read.unwrap_or_default());
        }
    }
    found
}

/// [`second_checks`] for a check that is known by its line, read from the text
/// of its test. Every call that opens its arguments on that line is asked.
fn reason_in_body(test: &TypeScriptTest, assertion: &TypeScriptAssertion) -> Option<&'static str> {
    let line = assertion.line.checked_sub(test.line)?;
    parse_on_worker(&test.file, &test.body_text, move |file, body, allocator| {
        let start = match line.checked_sub(1) {
            Some(breaks) => body.match_indices('\n').nth(breaks)?.0 + 1,
            None => 0,
        };
        let end = body[start..]
            .find('\n')
            .map_or(body.len(), |length| start + length);
        let parsed = Parser::new(allocator, body, source_type_for(file)).parse();
        let mut counts = Counts {
            functions: vec![(Span::new(0, u32::try_from(body.len()).ok()?), true)],
            ..Counts::default()
        };
        counts.visit_program(&parsed.program);
        counts
            .calls
            .iter()
            .filter(|(call, argument)| (*call as usize) < end && (*argument as usize) >= start)
            .find_map(|(_, at)| counts.reason(&Place::read(&parsed.program, *at)))
    })
    .ok()?
}

/// Whether `code`, with its comments and strings blanked, has `name(`.
fn calls_name(code: &str, name: &str) -> bool {
    code.match_indices(name).any(|(at, _)| {
        !code[..at].ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.'))
            && code[at + name.len()..].trim_start().starts_with('(')
    })
}

/// The calls of one file that state a number of assertions.
#[derive(Default)]
struct Counts<'a> {
    /// The functions around the current node, outermost first, and whether a
    /// count made inside of one says nothing about the function around it.
    functions: Vec<(Span, bool)>,
    /// The functions that have a name, or that a test runner is handed.
    own: HashSet<Span>,
    /// The ones of `own` that a test runner is handed.
    registered: HashSet<Span>,
    /// The functions that call `expect.assertions(...)`, also through a
    /// callback (`rows.forEach(() => { expect.assertions(1); })`).
    expected: HashSet<Span>,
    /// The function that calls `t.plan(...)`, with `t`.
    planned: Vec<(Span, &'a str)>,
    /// What a `beforeEach` runs, with the suite around the hook. Without one it
    /// may run for any test of the file.
    hooks: Vec<(Option<Span>, Hook<'a>)>,
    named: Vec<(&'a str, Span)>,
    /// The function that calls a function by its plain name, with that name.
    helpers: Vec<(Span, &'a str)>,
    /// Where each call and its first argument start.
    calls: Vec<(u32, u32)>,
}

enum Hook<'a> {
    Inline(Span),
    Named(&'a str),
}

impl<'a> Counts<'a> {
    /// A function that calls a counting function counts too:
    /// `const setup = () => expect.assertions(1);` and `setup();` in a test.
    fn follow_helpers(&mut self) {
        let mut names: HashMap<Span, Vec<&'a str>> = HashMap::new();
        for (name, span) in &self.named {
            names.entry(*span).or_default().push(name);
        }
        let mut callers: HashMap<&'a str, Vec<Span>> = HashMap::new();
        for (caller, name) in &self.helpers {
            callers.entry(name).or_default().push(*caller);
        }
        let mut open: Vec<Span> = self.expected.iter().copied().collect();
        while let Some(span) = open.pop() {
            // Each name is followed once.
            for name in names.remove(&span).unwrap_or_default() {
                for caller in callers.remove(name).unwrap_or_default() {
                    if self.expected.insert(caller) {
                        open.push(caller);
                    }
                }
            }
        }
    }

    fn enter(&mut self, span: Span) {
        let own = self.own.contains(&span);
        self.functions.push((span, own));
    }

    /// The function around the current node, and the ones around it up to the
    /// first that stands on its own.
    fn running(&self) -> Vec<Span> {
        let mut running = Vec::new();
        for (span, own) in self.functions.iter().rev() {
            running.push(*span);
            if *own {
                break;
            }
        }
        running
    }

    /// The function that stands on its own around the current node, when a test
    /// runner is handed it. A hook in a helper runs where the helper is called.
    fn registered(&self) -> Option<Span> {
        self.running()
            .pop()
            .filter(|span| self.registered.contains(span))
    }

    fn counting_names(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.named
            .iter()
            .filter(|(_, span)| self.expected.contains(span))
            .map(|(name, _)| *name)
    }

    fn name(&mut self, name: &'a str, value: &Expression<'a>) {
        let span = value.get_inner_expression().span();
        self.named.push((name, span));
        self.own.insert(span);
    }

    fn reason(&self, place: &Place<'a>) -> Option<&'static str> {
        if place.returned {
            return Some("returned");
        }
        let around = |span: &Span| place.is_in(*span);
        if self.expected.iter().any(around)
            || self
                .planned
                .iter()
                .any(|(span, name)| around(span) && place.root == Some(*name))
        {
            return Some("counted");
        }
        self.hooks
            .iter()
            .any(|(scope, hook)| {
                scope.as_ref().is_none_or(around)
                    && (self.hook_counts(hook)
                        // A plan counts the checks of the test context only.
                        || place.root != Some("expect") && self.hook_plans(hook))
            })
            .then_some("hook_counted")
    }

    fn hook_plans(&self, hook: &Hook<'_>) -> bool {
        // A named hook that plans is one of `expected`.
        matches!(hook, Hook::Inline(hook) if self.planned.iter().any(|(span, _)| span == hook))
    }

    fn hook_counts(&self, hook: &Hook<'_>) -> bool {
        match hook {
            Hook::Inline(span) => self.expected.contains(span),
            Hook::Named(name) => self
                .named
                .iter()
                .any(|(other, span)| other == name && self.expected.contains(span)),
        }
    }
}

impl<'a> Visit<'a> for Counts<'a> {
    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if let Some(id) = &function.id {
            self.named.push((id.name.as_str(), function.span));
            self.own.insert(function.span);
        }
        self.enter(function.span);
        walk::walk_function(self, function, flags);
        self.functions.pop();
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.enter(arrow.span);
        walk::walk_arrow_function_expression(self, arrow);
        self.functions.pop();
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let BindingPattern::BindingIdentifier(id) = &declarator.id
            && let Some(init) = &declarator.init
        {
            self.name(id.name.as_str(), init);
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        if let AssignmentTarget::AssignmentTargetIdentifier(id) = &assignment.left {
            self.name(id.name.as_str(), &assignment.right);
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let first = call.arguments.first();
        self.calls
            .extend(first.map(|argument| (call.span.start, argument.span().start)));
        let callee = call.callee.get_inner_expression();
        if !registers_a_test(callee) {
            // `rows.forEach(count)` may call `count`.
            let running = self.running();
            for argument in &call.arguments {
                if let Some(Expression::Identifier(id)) = argument
                    .as_expression()
                    .map(|argument| argument.get_inner_expression())
                {
                    let name = id.name.as_str();
                    self.helpers
                        .extend(running.iter().map(|span| (*span, name)));
                }
            }
        } else {
            for argument in call
                .arguments
                .iter()
                .filter_map(|argument| argument.as_expression())
            {
                let span = argument.get_inner_expression().span();
                self.own.insert(span);
                self.registered.insert(span);
            }
        }
        if last_name(callee) == Some("beforeEach") {
            let hook =
                first.and_then(
                    |argument| match argument.as_expression()?.get_inner_expression() {
                        Expression::Identifier(id) => Some(Hook::Named(id.name.as_str())),
                        inline => Some(Hook::Inline(inline.span())),
                    },
                );
            self.hooks
                .extend(hook.map(|hook| (self.registered(), hook)));
        } else if let Expression::Identifier(id) = callee {
            let running = self.running();
            self.helpers
                .extend(running.into_iter().map(|span| (span, id.name.as_str())));
        } else if let Expression::StaticMemberExpression(access) = callee {
            match access.property.name.as_str() {
                // `expect` may have another name: `import { expect as check }`.
                "assertions" => {
                    let running = self.running();
                    self.expected.extend(running);
                }
                "plan" => {
                    if let Expression::Identifier(id) = access.object.get_inner_expression() {
                        let running = self.running();
                        let named = running.last().is_some_and(|span| {
                            self.own.contains(span) && !self.registered.contains(span)
                        });
                        if named {
                            // `const plan = (t) => t.plan(1);` has its own `t`.
                            self.expected.extend(running);
                        } else {
                            self.planned
                                .extend(running.into_iter().map(|span| (span, id.name.as_str())));
                        }
                    }
                }
                _ => {}
            }
        }
        walk::walk_call_expression(self, call);
    }
}

/// Whether `callee` hands its functions to the test runner: `it`, `t.test`,
/// `describe.only`, `it.each(rows)`.
fn registers_a_test(callee: &Expression<'_>) -> bool {
    const RUNNERS: [&str; 20] = [
        "xit",
        "fit",
        "xtest",
        "ftest",
        "xdescribe",
        "fdescribe",
        "xcontext",
        "it",
        "test",
        "describe",
        "suite",
        "context",
        "specify",
        "bench",
        "beforeEach",
        "afterEach",
        "beforeAll",
        "afterAll",
        "before",
        "after",
    ];
    let mut callee = callee.get_inner_expression();
    loop {
        callee = match callee {
            Expression::Identifier(id) => return RUNNERS.contains(&id.name.as_str()),
            Expression::StaticMemberExpression(access)
                if RUNNERS.contains(&access.property.name.as_str()) =>
            {
                return true;
            }
            Expression::StaticMemberExpression(access) => access.object.get_inner_expression(),
            Expression::CallExpression(call) => call.callee.get_inner_expression(),
            Expression::TaggedTemplateExpression(tagged) => tagged.tag.get_inner_expression(),
            _ => return false,
        };
    }
}

/// `beforeEach` of `beforeEach` and of `t.beforeEach`.
fn last_name<'a>(expression: &Expression<'a>) -> Option<&'a str> {
    match expression.get_inner_expression() {
        Expression::Identifier(id) => Some(id.name.as_str()),
        Expression::StaticMemberExpression(access) => Some(access.property.name.as_str()),
        _ => None,
    }
}

/// Where one check stands.
struct Place<'a> {
    at: u32,
    /// The innermost statement list around the check ends with a `return` that
    /// holds it. A block inside the returned value has room for one more line.
    returned: bool,
    /// `t` of `t.is(...)` and `t.assert.equal(...)`, for the call that takes the
    /// checked value.
    root: Option<&'a str>,
}

impl<'a> Place<'a> {
    fn read(program: &Program<'a>, at: u32) -> Self {
        let mut place = Self {
            at,
            returned: false,
            root: None,
        };
        place.visit_program(program);
        place
    }

    fn is_in(&self, span: Span) -> bool {
        span.start <= self.at && self.at < span.end
    }
}

impl<'a> Visit<'a> for Place<'a> {
    fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
        if self.is_in(statement.span) {
            self.returned = true;
            walk::walk_return_statement(self, statement);
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if self.is_in(function.span) {
            self.returned = false;
            walk::walk_function(self, function, flags);
        }
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        if self.is_in(arrow.span) {
            self.returned &= arrow.expression;
            walk::walk_arrow_function_expression(self, arrow);
        }
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if !self.is_in(call.span) {
            return;
        }
        if call
            .arguments
            .iter()
            .any(|argument| self.is_in(argument.span()))
        {
            let mut object = call.callee.get_inner_expression();
            while let Expression::StaticMemberExpression(access) = object {
                object = access.object.get_inner_expression();
            }
            self.root = match object {
                Expression::Identifier(id) => Some(id.name.as_str()),
                _ => None,
            };
        }
        walk::walk_call_expression(self, call);
    }
}
