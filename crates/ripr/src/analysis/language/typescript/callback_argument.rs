//! A changed argument handed to a callback is seen only by a test that looks
//! at that argument on an input that changes it (#21920, #21921).
//!
//! `cb(n * 2, "x")` became `cb(n * 3, "x")`. An exact check credits an effect
//! it does not name, so `expect(cb.mock.calls[0][1])`, a captured second
//! argument, `expect(Math.max(1, 2))` and any check after `f(0, cb)` read as
//! a witness although they pass on both versions.
//!
//! The value leaves the function through that callback only. This reader
//! follows it from there: into a `vi.fn()` / `jest.fn()`, or into the
//! parameter of a function the test wrote, and on into the names it is stored
//! under. A test is blind when no assertion reads such a name, or when every
//! call of the function gives the argument the same value on both versions.
//!
//! What is not known keeps the reading as it was. Above all, every name the
//! test uses must be accounted for: an imported helper could call the function
//! with a callback of its own.
//!
//! The other way round, [`CallbackChange::is_separated_by`] shows that the
//! call of a test hands over another value than before. A mock under a name of
//! the test's own choosing is credited only with that proof (#21918).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, AssignmentOperator, AssignmentTarget, BinaryOperator,
    BindingIdentifier, BindingPattern, CallExpression, Class, ComputedMemberExpression, Expression,
    FormalParameters, Function, FunctionBody, IdentifierReference, ImportExpression, MetaProperty,
    NewExpression, ObjectExpression, ObjectProperty, ObjectPropertyKind, PropertyKind, Statement,
    StaticMemberExpression, TSType, TSTypeAnnotation, TSTypeParameterInstantiation,
    TaggedTemplateExpression, ThisExpression, UnaryOperator, VariableDeclaration,
    VariableDeclarationKind, VariableDeclarator, WithStatement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;

use super::OldOwner;
use super::classifier::ts_mask_literals_and_comments;
use super::mock_payload_guard::{
    identifier_offsets, is_identifier_part, runs_changed_line_once, trailing_identifier,
};
use super::wait_for::{WaitForBindings, with_callbacks_inlined};
use super::{TypeScriptOwner, TypeScriptTest, literal_eval, parse_on_worker, source_type_for};

/// Why no assertion of a test tells the two versions apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Blind {
    /// Every call of the function gives the argument the same value.
    SameValue,
    /// The test does not look at the argument.
    NotRead,
}

/// Value globals a test may use. None of them hands back the changed value or
/// calls the function.
const VALUE_GLOBALS: [&str; 13] = [
    "Array",
    "Boolean",
    "Infinity",
    "JSON",
    "Map",
    "Math",
    "NaN",
    "Number",
    "Promise",
    "Set",
    "String",
    "console",
    "undefined",
];
const CONSTRUCTORS: [&str; 5] = ["Array", "Error", "Map", "Promise", "Set"];
const MOCK_ROOTS: [&str; 2] = ["jest", "vi"];
/// Members of `vi` / `jest` that neither hand back a recorded call nor put
/// other code in place of the function.
const MOCK_MEMBERS: [&str; 10] = [
    "advanceTimersByTime",
    "advanceTimersByTimeAsync",
    "clearAllMocks",
    "fn",
    "resetAllMocks",
    "restoreAllMocks",
    "runAllTimers",
    "runAllTimersAsync",
    "useFakeTimers",
    "useRealTimers",
];
const ASSERTION_ROOTS: [&str; 2] = ["assert", "expect"];
const RUNNER_MODULES: [&str; 2] = ["@jest/globals", "vitest"];
const ASSERT_MODULES: [&str; 5] = [
    "assert",
    "assert/strict",
    "chai",
    "node:assert",
    "node:assert/strict",
];
/// Matchers on the mock itself that count calls and read no argument.
const COUNT_MATCHERS: [&str; 6] = [
    "toBeCalled",
    "toBeCalledTimes",
    "toHaveBeenCalled",
    "toHaveBeenCalledOnce",
    "toHaveBeenCalledTimes",
    "toHaveReturned",
];

/// `p(before)` became `p(after)` on a parameter `p` the function only calls.
#[derive(Clone)]
pub(super) struct CallbackChange {
    owner: String,
    /// The position of `p` in the function's parameters.
    position: usize,
    /// `m` when the changed call is `p.m(..)`.
    method: Option<String>,
    params: Vec<String>,
    /// The changed positions of the call, with both texts.
    changed: Vec<(usize, Option<String>, String)>,
    /// Neither version can have given the parameters another value before the
    /// call, so a literal input decides the arguments.
    inputs_decide: bool,
    /// The change does nothing else to the function but add lines, so the old
    /// version makes its call wherever the new one does.
    same_path: bool,
    /// How often the function calls `p`, when it does nothing else with it.
    calls: Option<usize>,
}

impl CallbackChange {
    pub(super) fn read(
        old: Option<&str>,
        new: &str,
        before_change: &OldOwner,
        owner: &TypeScriptOwner,
    ) -> Option<Self> {
        let source = owner.source_text.as_deref()?;
        let PlainCall {
            callee,
            method,
            arguments: after,
            members,
        } = plain_call(&owner.file, new)?;
        let old_line = old.filter(|line| before_change.has_line(line))?;
        let old = plain_call(&owner.file, old_line)?;
        let before = old.arguments;
        // Reading a member of `undefined` throws. The new line did not, so
        // the old one throws only on a value the new line does not read.
        if callee != old.callee
            || method != old.method
            || before.len() > after.len()
            || !old.members.iter().all(|(name, _)| {
                members
                    .iter()
                    .any(|(known, always)| *always && known == name)
            })
            || !is_whole_statement(source, new)
        {
            return None;
        }
        let position = owner.params.iter().position(|name| *name == callee)?;
        let calls = calls_of_parameter(source, &callee, method.is_some());
        let changed: Vec<_> = after
            .into_iter()
            .enumerate()
            .filter_map(|(index, text)| {
                let previous = before.get(index).cloned();
                (previous.as_ref() != Some(&text)).then_some((index, previous, text))
            })
            .collect();
        if changed.is_empty() {
            return None;
        }
        let shadowed_global = owner
            .imports
            .iter()
            .any(|import| VALUE_GLOBALS.contains(&import.local.as_str()));
        let reads_math = changed.iter().any(|(_, before, after)| {
            before
                .iter()
                .chain([after])
                .any(|text| !identifier_offsets(text, "Math").is_empty())
        });
        // Both versions take the same arguments, reach the call once, and
        // write none of the parameters it reads.
        let inputs_decide = !shadowed_global
            && (!reads_math || before_change.math_is_built_in())
            && runs_changed_line_once(source, &owner.name, new)
            && before_change
                .known()
                .is_some_and(|(old_owner, old_source)| {
                    old_owner.params == owner.params
                        && runs_changed_line_once(old_source, &owner.name, old_line)
                        && calls_of_parameter(old_source, &callee, method.is_some()) == calls
                        && owner
                            .params
                            .iter()
                            .filter(|name| {
                                changed.iter().any(|(_, before, after)| {
                                    before
                                        .iter()
                                        .chain([after])
                                        .any(|text| !identifier_offsets(text, name).is_empty())
                                })
                            })
                            .all(|name| {
                                keeps_its_input(source, name) && keeps_its_input(old_source, name)
                            })
                });
        Some(Self {
            owner: owner.name.clone(),
            position,
            method,
            params: owner.params.clone(),
            changed,
            inputs_decide,
            same_path: before_change.differs_only_in(owner, old_line, new),
            calls,
        })
    }

    /// Why `test` passes on both versions, when that is shown.
    pub(super) fn blind(&self, test: &TypeScriptTest) -> Option<Blind> {
        // Two names of one function, or a runner's name for something else.
        if test.imports_in_file.iter().any(|import| {
            let known = if import.local == "assert" {
                ASSERT_MODULES.contains(&import.source.as_str())
            } else if import.local == "expect" {
                RUNNER_MODULES.contains(&import.source.as_str()) || import.source == "chai"
            } else if MOCK_ROOTS.contains(&import.local.as_str()) {
                RUNNER_MODULES.contains(&import.source.as_str())
            } else {
                !VALUE_GLOBALS.contains(&import.local.as_str())
            };
            !known
        }) {
            return None;
        }
        let shadowed = |name: &str| {
            test.scope_bindings
                .iter()
                .any(|binding| binding.name == name)
        };
        if shadowed(&self.owner)
            || VALUE_GLOBALS
                .iter()
                .chain(&MOCK_ROOTS)
                .chain(&ASSERTION_ROOTS)
                .any(|name| shadowed(name))
        {
            return None;
        }
        let change = self.clone();
        let wait_for = WaitForBindings::of_test(test);
        parse_on_worker(&test.file, &test.body_text, move |file, source, arena| {
            // `waitFor` is an import that calls a callback of the test, so it
            // would be a name nothing accounts for (#21732). One pass opens
            // the outermost calls.
            let mut source = source;
            let parse = |source| {
                Parser::new(arena, source, source_type_for(file))
                    .parse_expression()
                    .ok()
            };
            let mut registration = parse(source)?;
            for _ in 0..4 {
                let Some(text) = with_callbacks_inlined(&registration, source, &wait_for) else {
                    break;
                };
                source = arena.alloc_str(&text);
                registration = parse(source)?;
            }
            let (params, body) = test_callback(&registration)?;
            TestBody::read(&change, file, source, params, body)?.blind()
        })
        .ok()
        .flatten()
    }

    /// Whether the one call of the function in `test` is shown to hand the
    /// callback another value than before.
    pub(super) fn is_separated_by(&self, test: &TypeScriptTest) -> bool {
        if self.calls != Some(1) {
            return false;
        }
        let change = self.clone();
        parse_on_worker(&test.file, &test.body_text, move |file, source, arena| {
            let registration = Parser::new(arena, source, source_type_for(file))
                .parse_expression()
                .ok()?;
            let (_, body) = test_callback(&registration)?;
            let test = TestBody::of(&change, file, source, body);
            let mut calls = LiteralCalls {
                test: &test,
                found: Vec::new(),
            };
            calls.visit_function_body(body);
            let [arguments] = calls.found.as_slice() else {
                return None;
            };
            Some(change.agreement(file, arguments).contains(&Some(false)))
        })
        .ok()
        .flatten()
            == Some(true)
    }

    /// Whether these literal arguments of the function give every changed
    /// argument the same value on both versions.
    fn is_same_value(&self, file: &Path, arguments: &[Option<String>]) -> bool {
        self.same_path
            && self
                .agreement(file, arguments)
                .iter()
                .all(|same| *same == Some(true))
    }

    /// For each changed argument, whether both versions give it the same value
    /// for these arguments of the function. `None` where that is not known.
    fn agreement(&self, file: &Path, arguments: &[Option<String>]) -> Vec<Option<bool>> {
        self.changed
            .iter()
            .map(|(_, before, after)| {
                if !self.inputs_decide {
                    return None;
                }
                let Some(before) = before else {
                    // The old call had no such argument.
                    return Some(false);
                };
                let (mut params, mut values): (Vec<_>, Vec<_>) = self
                    .params
                    .iter()
                    .enumerate()
                    .filter(|(_, name)| {
                        [before, after]
                            .iter()
                            .any(|text| !identifier_offsets(text, name).is_empty())
                    })
                    .map(|(index, name)| Some((name.clone(), arguments.get(index)?.clone()?)))
                    .collect::<Option<Vec<_>>>()?
                    .into_iter()
                    .unzip();
                if params.is_empty() {
                    // The reader wants one input. Code cannot name this one.
                    params.push(String::new());
                    values.push("0".to_string());
                }
                literal_eval::return_expressions_agree(file, before, after, &params, &values)
            })
            .collect()
    }
}

/// The function a test registration runs.
fn test_callback<'b, 'a>(
    registration: &'b Expression<'a>,
) -> Option<(&'b FormalParameters<'a>, &'b FunctionBody<'a>)> {
    let Expression::CallExpression(registration) = registration else {
        return None;
    };
    let mut callbacks = registration
        .arguments
        .iter()
        .filter_map(|argument| function_parts(argument.as_expression()?));
    match (callbacks.next(), callbacks.next()) {
        (Some(callback), None) => Some(callback),
        _ => None,
    }
}

/// `p(..)`, `p?.(..)` or `p.m(..)` whose arguments run nothing.
struct PlainCall {
    callee: String,
    method: Option<String>,
    arguments: Vec<String>,
    /// The names whose members the arguments read, and whether every run of
    /// the line reads them.
    members: Vec<(String, bool)>,
}

/// Whether the function holds `line` as a statement of its own: its result
/// goes nowhere.
fn is_whole_statement(source: &str, line: &str) -> bool {
    let code = ts_mask_literals_and_comments(source);
    let mut offset = 0;
    let mut found = false;
    for text in source.split_inclusive('\n') {
        let end = offset + text.len();
        if text.trim() == line.trim() {
            let before = code.get(..offset).unwrap_or_default().trim_end();
            let after = code.get(end..).unwrap_or_default().trim_start();
            let starts = before.is_empty()
                || before.ends_with(['{', '}', ';', ')'])
                || before.ends_with("else");
            let ends = code
                .get(offset..end)
                .is_some_and(|text| text.trim_end().ends_with(';'))
                || after.is_empty()
                || after
                    .starts_with(|ch: char| ch.is_alphabetic() || matches!(ch, '_' | '$' | '}'));
            if !starts || !ends || before.ends_with("${") {
                return false;
            }
            found = true;
        }
        offset = end;
    }
    found
}

fn plain_call(file: &Path, line: &str) -> Option<PlainCall> {
    parse_on_worker(file, line.trim(), |file, source, arena| {
        let parsed = Parser::new(arena, source, source_type_for(file)).parse();
        let [Statement::ExpressionStatement(statement)] = parsed.program.body.as_slice() else {
            return None;
        };
        if !parsed.errors.is_empty() {
            return None;
        }
        let mut expression = &statement.expression;
        if let Expression::ChainExpression(chain) = expression {
            let oxc_ast::ast::ChainElement::CallExpression(call) = &chain.expression else {
                return None;
            };
            return call_parts(call, source);
        }
        while let Expression::ParenthesizedExpression(inner) = expression {
            expression = &inner.expression;
        }
        let Expression::CallExpression(call) = expression else {
            return None;
        };
        call_parts(call, source)
    })
    .ok()
    .flatten()
}

fn call_parts(call: &CallExpression<'_>, source: &str) -> Option<PlainCall> {
    let (callee, method) = match &call.callee {
        Expression::Identifier(callee) => (callee, None),
        Expression::StaticMemberExpression(member) => match &member.object {
            Expression::Identifier(root) => (root, Some(member.property.name.to_string())),
            _ => return None,
        },
        _ => return None,
    };
    let mut members = Vec::new();
    let arguments = call
        .arguments
        .iter()
        .map(|argument| {
            let value = argument.as_expression()?;
            if !runs_nothing(value, true, &mut members) {
                return None;
            }
            let span = value.span();
            source
                .get(span.start as usize..span.end as usize)
                .map(str::to_string)
        })
        .collect::<Option<_>>()?;
    Some(PlainCall {
        callee: callee.name.to_string(),
        method,
        arguments,
        members,
    })
}

/// Literals, names, one member of a name, operators and `Math` calls.
/// `always` says that every run of the line evaluates `value`.
fn runs_nothing(value: &Expression<'_>, always: bool, members: &mut Vec<(String, bool)>) -> bool {
    match value {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::Identifier(_) => true,
        Expression::StaticMemberExpression(member) => match &member.object {
            Expression::ThisExpression(_) => true,
            Expression::Identifier(root) if !member.optional => {
                members.push((root.name.to_string(), always));
                true
            }
            _ => false,
        },
        Expression::ParenthesizedExpression(inner) => {
            runs_nothing(&inner.expression, always, members)
        }
        Expression::TSAsExpression(inner) => runs_nothing(&inner.expression, always, members),
        Expression::TSNonNullExpression(inner) => runs_nothing(&inner.expression, always, members),
        Expression::UnaryExpression(unary) => {
            unary.operator != UnaryOperator::Delete
                && runs_nothing(&unary.argument, always, members)
        }
        Expression::BinaryExpression(binary) => {
            !matches!(
                binary.operator,
                BinaryOperator::In | BinaryOperator::Instanceof
            ) && runs_nothing(&binary.left, always, members)
                && runs_nothing(&binary.right, always, members)
        }
        Expression::LogicalExpression(logical) => {
            runs_nothing(&logical.left, always, members)
                && runs_nothing(&logical.right, false, members)
        }
        Expression::ConditionalExpression(choice) => {
            runs_nothing(&choice.test, always, members)
                && runs_nothing(&choice.consequent, false, members)
                && runs_nothing(&choice.alternate, false, members)
        }
        Expression::TemplateLiteral(template) => template
            .expressions
            .iter()
            .all(|part| runs_nothing(part, always, members)),
        Expression::ArrayExpression(list) => list.elements.iter().all(|element| {
            element
                .as_expression()
                .is_some_and(|value| runs_nothing(value, always, members))
        }),
        Expression::ObjectExpression(object) => object.properties.iter().all(|property| {
            matches!(property, ObjectPropertyKind::ObjectProperty(property)
                if !property.computed
                    && !property.method
                    && runs_nothing(&property.value, always, members))
        }),
        Expression::CallExpression(call) => {
            matches!(&call.callee, Expression::StaticMemberExpression(member)
                if matches!(&member.object, Expression::Identifier(root) if root.name == "Math"))
                && call.arguments.iter().all(|argument| {
                    argument
                        .as_expression()
                        .is_some_and(|value| runs_nothing(value, always, members))
                })
        }
        _ => false,
    }
}

/// How often the function calls its parameter `name` (`name.m(..)` for a
/// `method`), when it does nothing else with it but ask whether it is there.
pub(super) fn calls_of_parameter(source: &str, name: &str, method: bool) -> Option<usize> {
    let code = ts_mask_literals_and_comments(source);
    if !identifier_offsets(&code, "arguments").is_empty() || code.contains(&format!("...{name}")) {
        return None;
    }
    let mentions = identifier_offsets(&code, name);
    let (_, uses) = mentions.split_first()?;
    let mut calls = 0;
    for at in uses {
        let before = code[..*at].trim_end();
        let after = code[at + name.len()..].trim_start();
        let called = |rest: &str| rest.starts_with('(') || rest.starts_with("?.(");
        let is_call = if method {
            let member = after.strip_prefix('?').unwrap_or(after).strip_prefix('.');
            member.is_some_and(|member| called(member.trim_start_matches(is_identifier_part)))
        } else {
            called(after)
        };
        if is_call && !before.ends_with("function") {
            calls += 1;
            continue;
        }
        let asked = trailing_identifier(before) == "typeof"
            || before
                .trim_end_matches(['!', ' '])
                .strip_suffix('(')
                .is_some_and(|head| trailing_identifier(head.trim_end()) == "if")
                && [")", "&&", "!=", "=="]
                    .iter()
                    .any(|next| after.starts_with(next));
        if !asked {
            return None;
        }
    }
    (calls > 0).then_some(calls)
}

/// Whether nothing in the function writes the parameter `name` or declares
/// another binding of that name.
fn keeps_its_input(source: &str, name: &str) -> bool {
    let code = ts_mask_literals_and_comments(source);
    let mentions = identifier_offsets(&code, name);
    let Some((head, uses)) = mentions.split_first() else {
        return false;
    };
    // `arguments[0] = 1`, `eval("n = 1")` and `[...name] = list` write without
    // a mention.
    if ["arguments", "eval"]
        .iter()
        .any(|word| !identifier_offsets(&code, word).is_empty())
        || code.contains(&format!("...{name}"))
        || writes_a_group(&code)
    {
        return false;
    }
    let patterns = writes_a_pattern(&code);
    // A default stands in for an argument that was left out or `undefined`.
    let default = code[head + name.len()..]
        .trim_start()
        .trim_start_matches('?')
        .starts_with('=');
    !default
        && uses.iter().all(|at| {
            let before = code[..*at].trim_end();
            let after = code[at + name.len()..].trim_start();
            let writes = is_write(after) || before.ends_with("++") || before.ends_with("--");
            let declares = ["const", "let", "var", "function", "class"]
                .iter()
                .any(|keyword| before.ends_with(keyword))
                || before
                    .strip_suffix('(')
                    .is_some_and(|head| trailing_identifier(head.trim_end()) == "catch")
                || after.starts_with("=>")
                // `const { name } = o`, `[a, name, b] = list`
                || patterns
                    && before.ends_with(['{', '[', ',', ':'])
                    && after.starts_with([',', '}', ']']);
            !writes && !declares
        })
}

/// Whether masked `code` writes something in parentheses: `(n) = 0`,
/// `(n as any) = 0`, `(n)++`.
fn writes_a_group(code: &str) -> bool {
    let compact: String = code.split_whitespace().collect();
    compact.contains("++(")
        || compact.contains("--(")
        || compact
            .match_indices(')')
            .any(|(at, _)| is_write(&compact[at + 1..]))
}

/// Whether `after`, the code behind a target, writes it: `= 0`, `+= 1`, `++`,
/// and `! = 0` behind a non-null assertion.
fn is_write(after: &str) -> bool {
    let after = match after.strip_prefix('!') {
        Some(rest) if !rest.starts_with('=') => rest.trim_start(),
        _ => after,
    };
    let assigned = ["**", "<<", ">>>", ">>", "&&", "||", "??"]
        .iter()
        .chain(&["+", "-", "*", "/", "%", "&", "|", "^"])
        .find_map(|operator| after.strip_prefix(operator))
        .map_or_else(
            || after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>"),
            |rest| rest.starts_with('='),
        );
    assigned || after.starts_with("++") || after.starts_with("--")
}

/// Whether masked `code` binds or assigns a list or object pattern somewhere.
fn writes_a_pattern(code: &str) -> bool {
    let compact: String = code.split_whitespace().collect();
    ["const", "let", "var", "catch("]
        .iter()
        .flat_map(|keyword| [format!("{keyword}{{"), format!("{keyword}[")])
        .any(|text| compact.contains(&text))
        // Only a closing bracket looks ahead: a long run of spaces is not
        // skipped again from each of its characters.
        || code.match_indices([']', '}']).any(|(at, _)| {
            let after = code[at + 1..].trim_start();
            after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>")
                || after.starts_with("of ")
                || after.starts_with("in ")
        })
}

/// The parameters and the body of a function expression.
fn function_parts<'b, 'a>(
    value: &'b Expression<'a>,
) -> Option<(&'b FormalParameters<'a>, &'b FunctionBody<'a>)> {
    match value {
        Expression::ArrowFunctionExpression(arrow) => Some((&arrow.params, &arrow.body)),
        Expression::FunctionExpression(function) if !function.generator => {
            Some((&function.params, function.body.as_ref()?))
        }
        _ => None,
    }
}

/// The functions of a test whose effect on the changed argument is known, by
/// where they start, with the names each one uses for something else.
type Judged = BTreeMap<u32, BTreeSet<String>>;

/// What the test hands the function as the callback.
enum Handed {
    /// The names that hold a changed argument once the callback has run.
    Holds(BTreeSet<String>),
    Unknown,
}

struct TestBody<'c, 'b, 'a> {
    change: &'c CallbackChange,
    file: &'c Path,
    source: &'b str,
    statements: &'b [Statement<'a>],
    bound: BTreeMap<String, usize>,
}

impl<'c, 'b, 'a> TestBody<'c, 'b, 'a> {
    fn of(
        change: &'c CallbackChange,
        file: &'c Path,
        source: &'b str,
        body: &'b FunctionBody<'a>,
    ) -> Self {
        let mut bound = Bound::default();
        bound.visit_function_body(body);
        Self {
            change,
            file,
            source,
            statements: &body.statements,
            bound: bound.names,
        }
    }

    /// `None` when the test uses a name or a form this reader does not know.
    fn read(
        change: &'c CallbackChange,
        file: &'c Path,
        source: &'b str,
        params: &'b FormalParameters<'a>,
        body: &'b FunctionBody<'a>,
    ) -> Option<Self> {
        let test = Self::of(change, file, source, body);
        let bound = &test.bound;
        let mut handed = Bound::default();
        handed.visit_formal_parameters(params);
        if bound
            .keys()
            .chain(handed.names.keys())
            .any(|name| name == &change.owner || is_known_global(name))
            || bound.keys().any(|name| handed.names.contains_key(name))
        {
            return None;
        }
        let mut names = Names {
            owner: &change.owner,
            bound,
            handed: &handed.names,
            refused: false,
            owner_calls: 0,
        };
        names.visit_function_body(body);
        let known = !names.refused && names.owner_calls > 0;
        known.then_some(test)
    }

    fn blind(&self) -> Option<Blind> {
        let mut calls = OwnerCalls {
            test: self,
            holds: BTreeSet::new(),
            judged: Judged::new(),
            same_value: true,
            unknown: false,
        };
        for statement in self.statements {
            calls.visit_statement(statement);
        }
        if calls.same_value {
            return Some(Blind::SameValue);
        }
        if calls.unknown || self.change.calls.is_none() {
            return None;
        }
        let mut holds = calls.holds;
        let judged = calls.judged;
        // A name taken from one that holds the value holds it too, whichever
        // of the two statements comes first.
        loop {
            let known = holds.len();
            for statement in self.statements {
                let names = self.names_read(statement, &judged);
                if names.is_disjoint(&holds) || is_assertion(statement) {
                    continue;
                }
                let Statement::VariableDeclaration(declaration) = statement else {
                    return None;
                };
                if !declaration
                    .declarations
                    .iter()
                    .filter_map(|item| item.init.as_ref())
                    .all(reads_only)
                {
                    return None;
                }
                holds.extend(names);
            }
            if holds.len() == known {
                break;
            }
        }
        // `() => { b = a; }`, where another callback of the test stores the
        // value in `a`.
        if judged.values().any(|others| !others.is_disjoint(&holds)) {
            return None;
        }
        self.statements
            .iter()
            .filter(|statement| is_assertion(statement))
            .all(|statement| {
                self.names_read(statement, &judged).is_disjoint(&holds) || counts_calls(statement)
            })
            .then_some(Blind::NotRead)
    }

    /// The names `statement` reads or binds, without the functions whose
    /// effect [`OwnerCalls`] has judged and without reads of a mock that
    /// leave the changed argument out.
    fn names_read(&self, statement: &Statement<'a>, judged: &Judged) -> BTreeSet<String> {
        let mut read = NamesRead {
            change: self.change,
            judged,
            names: BTreeSet::new(),
        };
        read.visit_statement(statement);
        read.names
    }

    /// The initializer of the one local `name`, when nothing writes it again.
    fn initializer(&self, name: &str) -> Option<&'b Expression<'a>> {
        if self.bound.get(name) != Some(&1) {
            return None;
        }
        let mut found = self.statements.iter().filter_map(|statement| {
            let Statement::VariableDeclaration(declaration) = statement else {
                return None;
            };
            let declaration: &'b VariableDeclaration<'a> = declaration;
            declaration.declarations.iter().find_map(|item| {
                let BindingPattern::BindingIdentifier(id) = &item.id else {
                    return None;
                };
                (declaration.kind == VariableDeclarationKind::Const && id.name == name)
                    .then_some(item.init.as_ref()?)
            })
        });
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }

    /// The literal arguments of `call`. No position is known after a spread.
    fn literals(&self, call: &CallExpression<'_>) -> Vec<Option<String>> {
        call.arguments
            .iter()
            .take_while(|argument| !matches!(argument, Argument::SpreadElement(_)))
            .map(|argument| self.literal(argument.as_expression()?))
            .collect()
    }

    /// The text of a literal, or of the literal a `const` of the test names.
    fn literal(&self, value: &Expression<'_>) -> Option<String> {
        let span = match value {
            Expression::Identifier(id) => {
                let made = self.initializer(id.name.as_str())?;
                is_literal(made).then(|| made.span())?
            }
            _ => is_literal(value).then(|| value.span())?,
        };
        self.source
            .get(span.start as usize..span.end as usize)
            .map(str::to_string)
    }

    /// What the callback `value` keeps of the changed arguments.
    fn handed(&self, value: &Expression<'a>, judged: &mut Judged) -> Handed {
        let Some(method) = &self.change.method else {
            return self.kept(value, judged);
        };
        // `{ send: vi.fn() }`, or a `const` that holds such an object.
        let (object, name) = match value {
            Expression::ObjectExpression(object) => (object, None),
            Expression::Identifier(id) => match self.initializer(id.name.as_str()) {
                Some(Expression::ObjectExpression(object)) => (object, Some(&id.name)),
                _ => return Handed::Unknown,
            },
            _ => return Handed::Unknown,
        };
        let mut found = None;
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                return Handed::Unknown;
            };
            let Some(key) = property.key.static_name().filter(|_| !property.computed) else {
                return Handed::Unknown;
            };
            if key == method.as_str() {
                if found.replace(&property.value).is_some() {
                    return Handed::Unknown;
                }
            } else if !self.is_idle(&property.value) {
                // Another method of the object can read what this one keeps.
                return Handed::Unknown;
            }
        }
        let Some(run) = found else {
            return Handed::Unknown;
        };
        let Handed::Holds(mut holds) = self.kept(run, judged) else {
            return Handed::Unknown;
        };
        judged.insert(object.span.start, BTreeSet::new());
        if let Some(name) = name {
            holds.insert(name.to_string());
        }
        Handed::Holds(holds)
    }

    /// A literal, a mock or a function that does nothing.
    fn is_idle(&self, value: &Expression<'a>) -> bool {
        let made = match value {
            Expression::Identifier(id) => match self.initializer(id.name.as_str()) {
                Some(made) => made,
                None => return false,
            },
            _ => value,
        };
        is_literal(made)
            || matches!(mock_implementation(made), Some(None))
            || function_parts(made).is_some_and(|(_, body)| body.statements.is_empty())
    }

    /// The names a mock or a function of the test keeps the arguments under.
    fn kept(&self, value: &Expression<'a>, judged: &mut Judged) -> Handed {
        let (made, name) = match value {
            Expression::Identifier(id) => match self.initializer(id.name.as_str()) {
                Some(made) => (made, Some(&id.name)),
                None => return Handed::Unknown,
            },
            _ => (value, None),
        };
        let mut holds = match mock_implementation(made) {
            None => return self.kept_by(made, judged),
            Some(None) => BTreeSet::new(),
            Some(Some(run)) => match self.kept_by(run, judged) {
                Handed::Holds(holds) => holds,
                Handed::Unknown => return Handed::Unknown,
            },
        };
        if let Some(name) = name {
            holds.insert(name.to_string());
        }
        Handed::Holds(holds)
    }

    /// The names a function of the test stores a changed argument under.
    fn kept_by(&self, run: &Expression<'a>, judged: &mut Judged) -> Handed {
        let Some((params, body)) = function_parts(run) else {
            return Handed::Unknown;
        };
        let mut holds = BTreeSet::new();
        for (index, _, _) in &self.change.changed {
            // A pattern can throw on one version only, and a default runs when
            // the argument is `undefined`.
            let pattern = match (params.items.get(*index), &params.rest) {
                (Some(param), _) if param.initializer.is_none() => &param.pattern,
                (None, Some(rest)) => &rest.rest.argument,
                (None, None) => continue,
                _ => return Handed::Unknown,
            };
            let BindingPattern::BindingIdentifier(id) = pattern else {
                return Handed::Unknown;
            };
            holds.insert(id.name.to_string());
        }
        // `(v, label = String(v)) => ..` hands the value on in the head.
        if !params.items.iter().all(|param| {
            matches!(param.pattern, BindingPattern::BindingIdentifier(_))
                && param
                    .initializer
                    .as_ref()
                    .is_none_or(|value| is_literal(value))
        }) {
            return Handed::Unknown;
        }
        // What this function returns goes nowhere, unless another call of the
        // callback uses it.
        let returned = matches!(run, Expression::ArrowFunctionExpression(arrow) if arrow.expression)
            || !body
                .statements
                .iter()
                .all(|statement| matches!(statement, Statement::ExpressionStatement(_)));
        if returned && !body.statements.is_empty() && self.change.calls != Some(1) {
            return Handed::Unknown;
        }
        // The names of this function, and those it gives another value: each
        // can stand for an object the test or the function under test holds.
        let mut inner = Bound::default();
        inner.visit_formal_parameters(params);
        inner.visit_function_body(body);
        let mut stands_for: BTreeSet<String> = inner.names.into_keys().collect();
        stands_for.extend(body.statements.iter().filter_map(assigned_name));
        loop {
            let known = holds.len();
            for statement in &body.statements {
                if !self.follow(statement, &stands_for, &mut holds) {
                    return Handed::Unknown;
                }
            }
            if holds.len() == known {
                let mut others = BTreeSet::new();
                for statement in &body.statements {
                    others.extend(self.names_read(statement, &Judged::new()));
                }
                others.retain(|name| !holds.contains(name));
                judged.insert(run.span().start, others);
                return Handed::Holds(holds);
            }
        }
    }

    /// Adds the names `statement` stores a held value under. `false` when it
    /// does anything else with one.
    fn follow(
        &self,
        statement: &Statement<'a>,
        stands_for: &BTreeSet<String>,
        holds: &mut BTreeSet<String>,
    ) -> bool {
        let names = self.names_read(statement, &Judged::new());
        if names.is_disjoint(holds) {
            return true;
        }
        let stored = match statement {
            Statement::ExpressionStatement(statement) => {
                stores(&statement.expression)
                    && written_object(&statement.expression)
                        .is_none_or(|object| !stands_for.contains(object))
            }
            Statement::VariableDeclaration(declaration) => declaration
                .declarations
                .iter()
                .all(|item| item.init.as_ref().is_none_or(is_plain_value)),
            Statement::ReturnStatement(result) => {
                result.argument.as_ref().is_none_or(is_plain_value)
            }
            _ => false,
        };
        if stored {
            holds.extend(names);
        }
        stored
    }
}

/// `name` in the statement `name = value`.
fn assigned_name(statement: &Statement<'_>) -> Option<String> {
    let Statement::ExpressionStatement(statement) = statement else {
        return None;
    };
    let Expression::AssignmentExpression(write) = statement.expression.without_parentheses() else {
        return None;
    };
    let AssignmentTarget::AssignmentTargetIdentifier(id) = &write.left else {
        return None;
    };
    // A literal or an empty list or object is nobody else's.
    let fresh = match write.right.without_parentheses() {
        Expression::ArrayExpression(list) => list.elements.is_empty(),
        Expression::ObjectExpression(object) => object.properties.is_empty(),
        value => is_literal(value),
    };
    (!fresh).then(|| id.name.to_string())
}

/// `name` in `name.list = value` and `name.push(value)`.
fn written_object<'b>(expression: &'b Expression<'_>) -> Option<&'b str> {
    let object = match expression.without_parentheses() {
        Expression::AssignmentExpression(write) => match &write.left {
            AssignmentTarget::StaticMemberExpression(member) => &member.object,
            _ => return None,
        },
        Expression::CallExpression(call) => match &call.callee {
            Expression::StaticMemberExpression(member) => &member.object,
            _ => return None,
        },
        _ => return None,
    };
    chain_root(object)
}

fn is_known_global(name: &str) -> bool {
    VALUE_GLOBALS.contains(&name) || MOCK_ROOTS.contains(&name) || ASSERTION_ROOTS.contains(&name)
}

fn is_literal(value: &Expression<'_>) -> bool {
    match value {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_) => true,
        Expression::UnaryExpression(unary) => {
            unary.operator == UnaryOperator::UnaryNegation
                && matches!(unary.argument, Expression::NumericLiteral(_))
        }
        _ => false,
    }
}

/// `vi.fn()` or `jest.fn(run)`: `Some(None)` without an implementation.
fn mock_implementation<'b, 'a>(value: &'b Expression<'a>) -> Option<Option<&'b Expression<'a>>> {
    let Expression::CallExpression(call) = value else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    let Expression::Identifier(root) = &member.object else {
        return None;
    };
    if member.property.name != "fn" || !MOCK_ROOTS.contains(&root.name.as_str()) {
        return None;
    }
    match call.arguments.as_slice() {
        [] => Some(None),
        [run] => Some(Some(run.as_expression()?)),
        _ => None,
    }
}

/// Names, literals, and lists and objects of them: storing one runs nothing.
fn is_plain_value(value: &Expression<'_>) -> bool {
    match value {
        Expression::Identifier(_) | Expression::NullLiteral(_) => true,
        Expression::ParenthesizedExpression(inner) => is_plain_value(&inner.expression),
        Expression::TSAsExpression(inner) => is_plain_value(&inner.expression),
        Expression::TSNonNullExpression(inner) => is_plain_value(&inner.expression),
        Expression::ArrayExpression(list) => list
            .elements
            .iter()
            .all(|element| element.as_expression().is_some_and(is_plain_value)),
        Expression::ObjectExpression(object) => object.properties.iter().all(|property| {
            matches!(property, ObjectPropertyKind::ObjectProperty(property)
                if !property.computed && !property.method && is_plain_value(&property.value))
        }),
        _ => is_literal(value),
    }
}

/// `name = value`, `name.list = value` or `name.push(value)`.
fn stores(expression: &Expression<'_>) -> bool {
    match expression {
        Expression::ParenthesizedExpression(inner) => stores(&inner.expression),
        Expression::AssignmentExpression(write) => {
            let target = match &write.left {
                AssignmentTarget::AssignmentTargetIdentifier(_) => true,
                AssignmentTarget::StaticMemberExpression(member) => {
                    matches!(member.object, Expression::Identifier(_))
                }
                _ => false,
            };
            target && write.operator == AssignmentOperator::Assign && is_plain_value(&write.right)
        }
        Expression::CallExpression(call) => {
            matches!(&call.callee, Expression::StaticMemberExpression(member)
                if member.property.name == "push"
                    && matches!(member.object, Expression::Identifier(_)))
                && call
                    .arguments
                    .iter()
                    .all(|argument| argument.as_expression().is_some_and(is_plain_value))
        }
        _ => is_plain_value(expression),
    }
}

/// A chain of members and indexes on a name, or a plain value.
fn reads_only(value: &Expression<'_>) -> bool {
    match value {
        Expression::StaticMemberExpression(member) => reads_only(&member.object),
        Expression::ComputedMemberExpression(member) => {
            reads_only(&member.object) && is_plain_value(&member.expression)
        }
        Expression::TSNonNullExpression(inner) => reads_only(&inner.expression),
        _ => is_plain_value(value),
    }
}

/// `expect(..)…` or `assert…(..)` as a statement of its own.
fn is_assertion(statement: &Statement<'_>) -> bool {
    assertion_call(statement).is_some()
}

fn assertion_call<'b, 'a>(statement: &'b Statement<'a>) -> Option<&'b CallExpression<'a>> {
    let Statement::ExpressionStatement(statement) = statement else {
        return None;
    };
    let mut expression = &statement.expression;
    if let Expression::AwaitExpression(inner) = expression {
        expression = &inner.argument;
    }
    let Expression::CallExpression(call) = expression else {
        return None;
    };
    ASSERTION_ROOTS
        .contains(&chain_root(&call.callee)?)
        .then_some(call)
}

/// The name a chain of members and calls starts from.
fn chain_root<'b>(value: &'b Expression<'_>) -> Option<&'b str> {
    match value {
        Expression::Identifier(id) => Some(id.name.as_str()),
        Expression::StaticMemberExpression(member) => chain_root(&member.object),
        Expression::CallExpression(call) => chain_root(&call.callee),
        _ => None,
    }
}

/// `expect(cb).toHaveBeenCalledTimes(1)`: a count of the mock's calls.
fn counts_calls(statement: &Statement<'_>) -> bool {
    let Some(call) = assertion_call(statement) else {
        return false;
    };
    let Expression::StaticMemberExpression(matcher) = &call.callee else {
        return false;
    };
    let mut subject = &matcher.object;
    if let Expression::StaticMemberExpression(negated) = subject
        && negated.property.name == "not"
    {
        subject = &negated.object;
    }
    let Expression::CallExpression(expect) = subject else {
        return false;
    };
    COUNT_MATCHERS.contains(&matcher.property.name.as_str())
        && matches!(&expect.callee, Expression::Identifier(root) if root.name == "expect")
        && match expect.arguments.as_slice() {
            [Argument::Identifier(_)] => true,
            [Argument::StaticMemberExpression(member)] => {
                matches!(member.object, Expression::Identifier(_))
            }
            _ => false,
        }
        && call
            .arguments
            .iter()
            .all(|argument| argument.as_expression().is_some_and(is_literal))
}

/// The names a piece of code binds.
#[derive(Default)]
struct Bound {
    names: BTreeMap<String, usize>,
}

impl<'a> Visit<'a> for Bound {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        *self.names.entry(id.name.to_string()).or_default() += 1;
    }
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
}

/// Accounts for every name and form the test uses.
struct Names<'c> {
    owner: &'c str,
    bound: &'c BTreeMap<String, usize>,
    /// The parameters of the test's own callback (table values, a context).
    handed: &'c BTreeMap<String, usize>,
    refused: bool,
    owner_calls: usize,
}

impl<'a> Visit<'a> for Names<'_> {
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        let name = id.name.as_str();
        // A second binding of a name makes two values of one word.
        let known = match self.bound.get(name) {
            Some(count) => *count == 1,
            None => self.handed.contains_key(name) || VALUE_GLOBALS.contains(&name),
        };
        self.refused |= !known;
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        match &call.callee {
            Expression::Identifier(id) if id.name == self.owner => {
                self.owner_calls += 1;
                self.refused |= call
                    .arguments
                    .iter()
                    .any(|argument| matches!(argument, Argument::SpreadElement(_)));
                for argument in &call.arguments {
                    self.visit_argument(argument);
                }
            }
            Expression::Identifier(id) if ASSERTION_ROOTS.contains(&id.name.as_str()) => {
                for argument in &call.arguments {
                    self.visit_argument(argument);
                }
            }
            callee => {
                // A table value can be a function that calls the owner.
                self.refused |=
                    chain_root(callee).is_none_or(|root| self.handed.contains_key(root));
                walk::walk_call_expression(self, call);
            }
        }
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if let Expression::Identifier(root) = &member.object {
            let name = root.name.as_str();
            if ASSERTION_ROOTS.contains(&name) {
                self.refused |= member.property.name == "extend";
                return;
            }
            if MOCK_ROOTS.contains(&name) {
                self.refused |= !MOCK_MEMBERS.contains(&member.property.name.as_str());
                return;
            }
        }
        self.refused |= matches!(
            member.property.name.as_str(),
            "constructor"
                | "__proto__"
                | "prototype"
                | "__defineGetter__"
                | "create"
                | "defineProperties"
                | "defineProperty"
                | "setPrototypeOf"
        );
        walk::walk_static_member_expression(self, member);
    }

    // Reading a member can then run code that changes another argument.
    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        self.refused |= property.kind != PropertyKind::Init;
        walk::walk_object_property(self, property);
    }

    fn visit_new_expression(&mut self, made: &NewExpression<'a>) {
        self.refused |= !matches!(&made.callee, Expression::Identifier(class)
            if CONSTRUCTORS.contains(&class.name.as_str()));
        for argument in &made.arguments {
            self.visit_argument(argument);
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.refused |= function.generator;
        walk::walk_function(self, function, flags);
    }

    fn visit_this_expression(&mut self, _: &ThisExpression) {
        self.refused = true;
    }
    fn visit_class(&mut self, _: &Class<'a>) {
        self.refused = true;
    }
    fn visit_import_expression(&mut self, _: &ImportExpression<'a>) {
        self.refused = true;
    }
    fn visit_meta_property(&mut self, _: &MetaProperty<'a>) {
        self.refused = true;
    }
    fn visit_tagged_template_expression(&mut self, _: &TaggedTemplateExpression<'a>) {
        self.refused = true;
    }
    fn visit_with_statement(&mut self, _: &WithStatement<'a>) {
        self.refused = true;
    }
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
    fn visit_ts_type_annotation(&mut self, _: &TSTypeAnnotation<'a>) {}
    fn visit_ts_type_parameter_instantiation(&mut self, _: &TSTypeParameterInstantiation<'a>) {}
}

/// Judges the callback of every call of the function.
struct OwnerCalls<'t, 'c, 'b, 'a> {
    test: &'t TestBody<'c, 'b, 'a>,
    holds: BTreeSet<String>,
    /// Where the functions start whose effect is judged.
    judged: Judged,
    same_value: bool,
    unknown: bool,
}

impl<'a> OwnerCalls<'_, '_, '_, 'a> {
    fn judge(&mut self, call: &CallExpression<'a>) {
        let arguments = self.test.literals(call);
        if self.test.change.is_same_value(self.test.file, &arguments) {
            return;
        }
        self.same_value = false;
        let handed = call
            .arguments
            .get(self.test.change.position)
            .and_then(Argument::as_expression)
            .map_or(Handed::Unknown, |value| {
                self.test.handed(value, &mut self.judged)
            });
        match handed {
            Handed::Holds(names) => self.holds.extend(names),
            Handed::Unknown => self.unknown = true,
        }
    }
}

impl<'a> Visit<'a> for OwnerCalls<'_, '_, '_, 'a> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if matches!(&call.callee, Expression::Identifier(id) if id.name == self.test.change.owner.as_str())
        {
            self.judge(call);
        }
        walk::walk_call_expression(self, call);
    }
}

/// See [`TestBody::names_read`].
struct NamesRead<'c> {
    change: &'c CallbackChange,
    judged: &'c Judged,
    names: BTreeSet<String>,
}

impl NamesRead<'_> {
    /// `cb.mock.calls[0][1]` and `cb.mock.lastCall[1]` beside a changed first
    /// argument.
    fn is_another_argument(&self, member: &ComputedMemberExpression<'_>) -> bool {
        let Expression::NumericLiteral(index) = &member.expression else {
            return false;
        };
        let other = !self
            .change
            .changed
            .iter()
            .any(|(changed, _, _)| index.value.to_string() == changed.to_string());
        other
            && match without_marks(&member.object) {
                Expression::ComputedMemberExpression(call) => {
                    is_plain_value(&call.expression) && is_record(&call.object, "calls")
                }
                Expression::StaticMemberExpression(_) => is_record(&member.object, "lastCall"),
                // `calls.at(-1)`
                Expression::CallExpression(call) => {
                    matches!(&call.callee, Expression::StaticMemberExpression(at)
                        if at.property.name == "at" && is_record(&at.object, "calls"))
                        && call
                            .arguments
                            .iter()
                            .all(|index| index.as_expression().is_some_and(is_literal))
                }
                _ => false,
            }
    }
}

fn without_marks<'b, 'a>(value: &'b Expression<'a>) -> &'b Expression<'a> {
    match value {
        Expression::ParenthesizedExpression(inner) => without_marks(&inner.expression),
        Expression::TSNonNullExpression(inner) => without_marks(&inner.expression),
        _ => value,
    }
}

/// `name.mock.<list>` or `name.method.mock.<list>`.
fn is_record(value: &Expression<'_>, list: &str) -> bool {
    let Expression::StaticMemberExpression(record) = without_marks(value) else {
        return false;
    };
    let Expression::StaticMemberExpression(mock) = without_marks(&record.object) else {
        return false;
    };
    record.property.name == list
        && mock.property.name == "mock"
        && match without_marks(&mock.object) {
            Expression::StaticMemberExpression(member) => {
                matches!(member.object, Expression::Identifier(_))
            }
            subject => matches!(subject, Expression::Identifier(_)),
        }
}

impl<'a> Visit<'a> for NamesRead<'_> {
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.names.insert(id.name.to_string());
    }

    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.names.insert(id.name.to_string());
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if !matches!(&call.callee, Expression::Identifier(id) if id.name == self.change.owner.as_str())
        {
            walk::walk_call_expression(self, call);
            return;
        }
        for (index, argument) in call.arguments.iter().enumerate() {
            // The callback itself goes to the function only.
            if index != self.change.position || !matches!(argument, Argument::Identifier(_)) {
                self.visit_argument(argument);
            }
        }
    }

    fn visit_variable_declarator(&mut self, item: &VariableDeclarator<'a>) {
        let judged = item.init.as_ref().is_some_and(|made| {
            let run = match mock_implementation(made) {
                Some(None) => return true,
                Some(Some(run)) => run,
                None => made,
            };
            self.judged.contains_key(&run.span().start)
        });
        if !judged {
            walk::walk_variable_declarator(self, item);
        }
    }

    fn visit_object_expression(&mut self, object: &ObjectExpression<'a>) {
        if !self.judged.contains_key(&object.span.start) {
            walk::walk_object_expression(self, object);
        }
    }

    fn visit_arrow_function_expression(&mut self, run: &ArrowFunctionExpression<'a>) {
        if !self.judged.contains_key(&run.span.start) {
            walk::walk_arrow_function_expression(self, run);
        }
    }

    fn visit_function(&mut self, run: &Function<'a>, flags: ScopeFlags) {
        if !self.judged.contains_key(&run.span.start) {
            walk::walk_function(self, run, flags);
        }
    }

    fn visit_computed_member_expression(&mut self, member: &ComputedMemberExpression<'a>) {
        if !self.is_another_argument(member) {
            walk::walk_computed_member_expression(self, member);
        }
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if member.property.name != "length" || !is_record(&member.object, "calls") {
            walk::walk_static_member_expression(self, member);
        }
    }

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}
    fn visit_ts_type_annotation(&mut self, _: &TSTypeAnnotation<'a>) {}
    fn visit_ts_type_parameter_instantiation(&mut self, _: &TSTypeParameterInstantiation<'a>) {}
}

/// The literal arguments of every call of the function in a test.
struct LiteralCalls<'t, 'c, 'b, 'a> {
    test: &'t TestBody<'c, 'b, 'a>,
    found: Vec<Vec<Option<String>>>,
}

impl<'a> Visit<'a> for LiteralCalls<'_, '_, '_, 'a> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let called = match &call.callee {
            Expression::Identifier(id) => id.name.as_str(),
            Expression::StaticMemberExpression(member) => member.property.name.as_str(),
            _ => "",
        };
        if called == self.test.change.owner {
            self.found.push(self.test.literals(call));
        }
        walk::walk_call_expression(self, call);
    }
}

#[cfg(test)]
mod tests;
