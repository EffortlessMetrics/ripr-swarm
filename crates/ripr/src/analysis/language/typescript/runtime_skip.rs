//! #21749: a test the runner registers but ends as skipped, and a parameter
//! table that holds no row.
//!
//! A skipped test passes on every version of the code, so its assertions
//! notice nothing. The skip is a call: through the running test's context
//! (`({ skip }) => { skip(); }`, `const { skip } = ctx`), through mocha's
//! `this.skip()`, through Playwright's `test.skip()` in a running test, or
//! in a setup hook of the suite. Whether a conditional skip is taken is not
//! read, so any such call withholds the credit.

use super::*;
use oxc_ast::ast::{Argument, BindingPattern, CallExpression, FormalParameters};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;

/// The condition text a test whose body calls a skip is indexed under. The
/// test stays indexed: its assertion exists, so no repair may offer it again.
pub(super) const SKIPPED_IN_BODY: &str = "no `skip()` call in the test body";
/// The condition text a test below a skipping setup hook is indexed under.
const SKIPPED_IN_HOOK: &str = "no `skip()` call in a setup hook";

/// How a callback ends its running test as skipped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct SkipCalls {
    /// Through the context the runner passes in.
    pub(super) context: bool,
    /// Through `this.skip()` or a runner function (`test.skip()`).
    pub(super) runner: bool,
}

impl SkipCalls {
    pub(super) fn any(self) -> bool {
        self.context || self.runner
    }
}

/// The skip calls of a test or hook callback written at the registration.
pub(super) fn skip_calls(callback: &Argument<'_>) -> SkipCalls {
    match callback {
        Argument::ArrowFunctionExpression(arrow) => arrow_skip_calls(arrow),
        Argument::FunctionExpression(function) => function_skip_calls(function),
        _ => SkipCalls::default(),
    }
}

fn arrow_skip_calls(arrow: &oxc_ast::ast::ArrowFunctionExpression<'_>) -> SkipCalls {
    // An arrow has the surrounding `this`, never the test's.
    read_body(&arrow.params, false, |reader| {
        reader.visit_function_body(&arrow.body)
    })
}

/// The skip calls of a function a registration names (`it('x', body)`).
pub(super) fn function_skip_calls(function: &oxc_ast::ast::Function<'_>) -> SkipCalls {
    let Some(body) = &function.body else {
        return SkipCalls::default();
    };
    read_body(&function.params, true, |reader| {
        reader.visit_function_body(body)
    })
}

fn read_body<'a>(
    params: &FormalParameters<'a>,
    own_this: bool,
    visit: impl Fn(&mut SkipReader),
) -> SkipCalls {
    let mut reader = SkipReader {
        own_this,
        ..SkipReader::default()
    };
    if let Some(first) = params.items.first() {
        match &first.pattern {
            BindingPattern::BindingIdentifier(context) => {
                reader.contexts.push(context.name.to_string());
            }
            pattern => collect_skip_members(pattern, &mut reader.names),
        }
    }
    // The first pass finds the names a body gives the context's `skip`
    // (`const { skip } = ctx`), the second one their calls.
    visit(&mut reader);
    reader.found = SkipCalls::default();
    visit(&mut reader);
    reader.found
}

/// Records the local names `pattern` gives the context's `skip` and `todo`.
fn collect_skip_members(pattern: &BindingPattern<'_>, names: &mut Vec<String>) {
    let pattern = match pattern {
        BindingPattern::AssignmentPattern(assigned) => &assigned.left,
        pattern => pattern,
    };
    let BindingPattern::ObjectPattern(object) = pattern else {
        return;
    };
    for property in &object.properties {
        let value = match &property.value {
            BindingPattern::AssignmentPattern(assigned) => &assigned.left,
            value => value,
        };
        if matches!(property.key.static_name().as_deref(), Some("skip" | "todo"))
            && let BindingPattern::BindingIdentifier(local) = value
        {
            names.push(local.name.to_string());
        }
    }
}

#[derive(Default)]
struct SkipReader {
    /// Names of the context parameter.
    contexts: Vec<String>,
    /// Names of the context's `skip` function.
    names: Vec<String>,
    /// Whether `this` is the running test's mocha context here.
    own_this: bool,
    found: SkipCalls,
}

impl SkipReader {
    fn is_context(&self, expression: &Expression<'_>) -> bool {
        matches!(
            expression.get_inner_expression(),
            Expression::Identifier(name)
                if self.contexts.iter().any(|context| context == name.name.as_str())
        )
    }

    /// The receiver of `receiver.skip` or `receiver['skip']`.
    fn skip_member<'e, 'a>(expression: &'e Expression<'a>) -> Option<&'e Expression<'a>> {
        let (object, name) = match expression.get_inner_expression() {
            Expression::StaticMemberExpression(member) => {
                (&member.object, member.property.name.as_str())
            }
            Expression::ComputedMemberExpression(member) => {
                let Expression::StringLiteral(name) = member.expression.get_inner_expression()
                else {
                    return None;
                };
                (&member.object, name.value.as_str())
            }
            _ => return None,
        };
        matches!(name, "skip" | "todo" | "fixme").then_some(object)
    }

    /// Walks a nested function without the names its parameters rebind: a
    /// subtest's own `t` ends the subtest only.
    fn nested(
        &mut self,
        params: &FormalParameters<'_>,
        own_this: bool,
        walk: impl FnOnce(&mut Self),
    ) {
        let mut rebound = Vec::new();
        for item in &params.items {
            collect_pattern_names(&item.pattern, &mut rebound);
        }
        let contexts = self.contexts.clone();
        let names = self.names.clone();
        let outer_this = std::mem::replace(&mut self.own_this, own_this);
        self.contexts.retain(|name| !rebound.contains(name));
        self.names.retain(|name| !rebound.contains(name));
        walk(self);
        self.own_this = outer_this;
        self.contexts = contexts;
        self.names = names;
    }
}

fn collect_pattern_names(pattern: &BindingPattern<'_>, names: &mut Vec<String>) {
    match pattern {
        BindingPattern::BindingIdentifier(name) => names.push(name.name.to_string()),
        BindingPattern::AssignmentPattern(assigned) => {
            collect_pattern_names(&assigned.left, names);
        }
        BindingPattern::ObjectPattern(object) => {
            for property in &object.properties {
                collect_pattern_names(&property.value, names);
            }
            if let Some(rest) = &object.rest {
                collect_pattern_names(&rest.argument, names);
            }
        }
        BindingPattern::ArrayPattern(array) => {
            for element in array.elements.iter().flatten() {
                collect_pattern_names(element, names);
            }
            if let Some(rest) = &array.rest {
                collect_pattern_names(&rest.argument, names);
            }
        }
    }
}

impl<'a> Visit<'a> for SkipReader {
    fn visit_variable_declarator(&mut self, declarator: &oxc_ast::ast::VariableDeclarator<'a>) {
        if let Some(init) = &declarator.init {
            if self.is_context(init) {
                collect_skip_members(&declarator.id, &mut self.names);
            } else if Self::skip_member(init).is_some_and(|object| self.is_context(object))
                && let BindingPattern::BindingIdentifier(local) = &declarator.id
            {
                self.names.push(local.name.to_string());
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        match call.callee.get_inner_expression() {
            Expression::Identifier(name) => {
                self.found.context |= self.names.iter().any(|skip| skip == name.name.as_str());
            }
            callee => {
                if let Some(object) = Self::skip_member(callee) {
                    self.found.context |= self.is_context(object);
                    self.found.runner |= match object.get_inner_expression() {
                        Expression::ThisExpression(_) => self.own_this,
                        // Playwright: `test.skip()` and `test.skip(condition)`
                        // end the running test; `test.skip('title', fn)` is a
                        // registration.
                        Expression::Identifier(root) => {
                            root.name == "test"
                                && !matches!(
                                    call.arguments.first(),
                                    Some(Argument::StringLiteral(_) | Argument::TemplateLiteral(_))
                                )
                        }
                        _ => false,
                    };
                }
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_function(&mut self, function: &oxc_ast::ast::Function<'a>, flags: ScopeFlags) {
        self.nested(&function.params, false, |reader| {
            walk::walk_function(reader, function, flags);
        });
    }

    fn visit_arrow_function_expression(
        &mut self,
        arrow: &oxc_ast::ast::ArrowFunctionExpression<'a>,
    ) {
        let own_this = self.own_this;
        self.nested(&arrow.params, own_this, |reader| {
            walk::walk_arrow_function_expression(reader, arrow);
        });
    }
}

/// The functions a statement list declares, by name, with whether each calls
/// a skip when a runner calls it.
pub(super) fn declared_skipping_functions(statements: &[Statement<'_>]) -> Vec<(String, bool)> {
    let mut level = Vec::new();
    for statement in statements {
        match statement {
            Statement::FunctionDeclaration(function) => {
                if let Some(name) = &function.id {
                    level.push((name.name.to_string(), function_skip_calls(function).any()));
                }
            }
            Statement::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    let BindingPattern::BindingIdentifier(name) = &declarator.id else {
                        continue;
                    };
                    let skips = match declarator
                        .init
                        .as_ref()
                        .map(Expression::get_inner_expression)
                    {
                        Some(Expression::ArrowFunctionExpression(arrow)) => arrow_skip_calls(arrow),
                        Some(Expression::FunctionExpression(function)) => {
                            function_skip_calls(function)
                        }
                        _ => SkipCalls::default(),
                    };
                    level.push((name.name.to_string(), skips.any()));
                }
            }
            _ => {}
        }
    }
    level
}

/// Objects whose hook members register runner hooks (`test.beforeEach`).
const HOOK_ROOTS: [&str; 5] = ["test", "it", "describe", "suite", "mocha"];

/// The condition text for the tests of a statement list one of whose hooks
/// calls a skip, or `None`. The hook runs around each test of the list and of
/// its nested suites, wherever it is written. `not_a_hook` names the bindings
/// the file gives another meaning (`import { before } from './router'`);
/// `functions` holds [`declared_skipping_functions`] of the visible lists.
pub(super) fn skipping_hook(
    statements: &[Statement<'_>],
    functions: &[Vec<(String, bool)>],
    not_a_hook: &dyn Fn(&str) -> bool,
) -> Option<&'static str> {
    statements
        .iter()
        .any(|statement| {
            let Statement::ExpressionStatement(statement) = statement else {
                return false;
            };
            let Expression::CallExpression(call) = &statement.expression else {
                return false;
            };
            let hook = match &call.callee {
                Expression::Identifier(name) if !not_a_hook(name.name.as_str()) => {
                    name.name.as_str()
                }
                Expression::StaticMemberExpression(member)
                    if matches!(
                        &member.object,
                        Expression::Identifier(root) if HOOK_ROOTS.contains(&root.name.as_str())
                    ) =>
                {
                    member.property.name.as_str()
                }
                _ => return false,
            };
            // Vitest reports a test as skipped when an `afterEach` hook skips
            // its context, whatever the test's assertions did.
            if !matches!(
                hook,
                "before" | "beforeAll" | "beforeEach" | "setup" | "suiteSetup" | "afterEach"
            ) {
                return false;
            }
            call.arguments.iter().any(|argument| match argument {
                Argument::Identifier(name) => lookup(&[], functions, name.name.as_str()),
                argument => {
                    let calls = skip_calls(argument);
                    calls.context || (calls.runner && hook != "afterEach")
                }
            })
        })
        .then_some(SKIPPED_IN_HOOK)
}

/// The tables a statement list declares that may hold no row, by name, with
/// `false` for every other name it declares.
pub(super) fn declared_empty_tables(
    statements: &[Statement<'_>],
    outer: &[Vec<(String, bool)>],
    source: &str,
) -> Vec<(String, bool)> {
    let mut level: Vec<(String, bool)> = Vec::new();
    for statement in statements {
        let declaration = match statement {
            Statement::VariableDeclaration(declaration) => declaration,
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(oxc_ast::ast::Declaration::VariableDeclaration(declaration)) => declaration,
                _ => continue,
            },
            _ => continue,
        };
        for declarator in &declaration.declarations {
            let BindingPattern::BindingIdentifier(name) = &declarator.id else {
                continue;
            };
            let empty = declarator.init.as_ref().is_some_and(|init| {
                let known = |wanted: &str| lookup(&level, outer, wanted);
                match table_rows(init, &known) {
                    Rows::Present => false,
                    // Rows added later are rows, whatever the first value held.
                    Rows::Unproven => !filled(source, name.name.as_str()),
                    // A literal the file fills or hands on is not empty for
                    // certain: `rows.push(..)`, `fill(rows)`, `rows = load()`.
                    Rows::Empty => never_filled(source, name.name.as_str()),
                }
            });
            level.push((name.name.to_string(), empty));
        }
    }
    level
}

fn lookup(level: &[(String, bool)], outer: &[Vec<(String, bool)>], wanted: &str) -> bool {
    level
        .iter()
        .rev()
        .chain(outer.iter().rev().flatten())
        .find(|(name, _)| name == wanted)
        .is_some_and(|(_, empty)| *empty)
}

/// The condition text of an `.each(table)` / `.for(table)` registration whose
/// table may hold no row, or `None`.
pub(super) fn rowless_table(
    call: &CallExpression<'_>,
    levels: &[Vec<(String, bool)>],
    source: &str,
) -> Option<String> {
    let Expression::CallExpression(factory) = &call.callee else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &factory.callee else {
        return None;
    };
    if !matches!(member.property.name.as_str(), "each" | "for") {
        return None;
    }
    let [table] = factory.arguments.as_slice() else {
        return None;
    };
    let table = table.as_expression()?;
    let known = |wanted: &str| lookup(&[], levels, wanted);
    if table_rows(table, &known) == Rows::Present {
        return None;
    }
    let text = source.get(table.span().start as usize..table.span().end as usize)?;
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(format!("a row in the table `{text}`"))
}

/// What a table expression says about its rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rows {
    /// A literal without a row.
    Empty,
    /// Rows a call may have removed.
    Unproven,
    /// Rows, or an expression this reader has no reason to doubt.
    Present,
}

fn table_rows(table: &Expression<'_>, known_rowless: &dyn Fn(&str) -> bool) -> Rows {
    match table.get_inner_expression() {
        Expression::ArrayExpression(array) => {
            let mut rows = Rows::Empty;
            for element in &array.elements {
                let oxc_ast::ast::ArrayExpressionElement::SpreadElement(spread) = element else {
                    return Rows::Present;
                };
                match table_rows(&spread.argument, known_rowless) {
                    Rows::Present => return Rows::Present,
                    Rows::Unproven => rows = Rows::Unproven,
                    Rows::Empty => {}
                }
            }
            rows
        }
        Expression::ObjectExpression(object) if object.properties.is_empty() => Rows::Empty,
        Expression::Identifier(name) if known_rowless(name.name.as_str()) => Rows::Unproven,
        Expression::CallExpression(call) => {
            let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression()
            else {
                return Rows::Present;
            };
            match member.property.name.as_str() {
                "filter" => Rows::Unproven,
                "map" | "slice" | "sort" | "toSorted" | "reverse" | "toReversed" | "flat"
                | "flatMap" => table_rows(&member.object, known_rowless),
                "entries" | "keys" | "values" => match call.arguments.first() {
                    Some(argument) => argument.as_expression().map_or(Rows::Present, |argument| {
                        table_rows(argument, known_rowless)
                    }),
                    None => table_rows(&member.object, known_rowless),
                },
                _ => Rows::Present,
            }
        }
        _ => Rows::Present,
    }
}

/// What stands before and after each use of `name` as a whole word.
fn uses<'t>(masked: &'t str, name: &'t str) -> impl Iterator<Item = (&'t str, &'t str)> {
    let part = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '$');
    masked.match_indices(name).filter_map(move |(at, _)| {
        let before = masked.get(..at)?;
        let after = masked.get(at + name.len()..)?;
        (!before.ends_with(part) && !after.starts_with(part)).then_some((before.trim_end(), after))
    })
}

/// Whether the file names `name` only where it declares it and where it reads
/// it: as the table of `.each(name)` / `.for(name)`, or to copy or sort it.
fn never_filled(source: &str, name: &str) -> bool {
    let masked = tests_extract::mask_comments_and_strings_text(source);
    let others = uses(&masked, name)
        .filter(|(head, after)| {
            let argument = [
                ".each(",
                ".for(",
                "Object.entries(",
                "Object.keys(",
                "Object.values(",
            ]
            .iter()
            .any(|call| head.ends_with(call));
            // `rows`, `rows,`, `rows!` and `rows as T` hand the table over.
            let whole = !after.trim_start().starts_with(['.', '[', '?']);
            let copied = head.ends_with("...")
                || [
                    ".map(",
                    ".filter(",
                    ".slice(",
                    ".sort(",
                    ".toSorted(",
                    ".reverse(",
                    ".toReversed(",
                    ".flat(",
                    ".flatMap(",
                    ".entries(",
                    ".length",
                ]
                .iter()
                .any(|read| after.starts_with(read));
            !(copied || argument && whole)
        })
        .count();
    others == 1
}

/// Whether the file adds a row to the table `name` or gives it another value.
fn filled(source: &str, name: &str) -> bool {
    let masked = tests_extract::mask_comments_and_strings_text(source);
    uses(&masked, name).any(|(head, after)| {
        let declared = ["const", "let", "var"]
            .iter()
            .any(|word| head.ends_with(word));
        let assigned = after
            .trim_start()
            .strip_prefix('=')
            .is_some_and(|rest| !rest.starts_with(['=', '>']));
        [".push(", ".unshift(", ".splice(", "["]
            .iter()
            .any(|write| after.starts_with(write))
            || (assigned && !declared)
    })
}
