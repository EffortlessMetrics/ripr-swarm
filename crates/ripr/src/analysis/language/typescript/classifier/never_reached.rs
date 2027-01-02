//! A credited line that no exact assertion's test runs (#21282).
//!
//! `menu.add(false)` returns at `if (typeof item !== "object")`, before the
//! added `this.label(item);`. An exact assertion of that test, on whatever
//! value, passes with and without the line. The older unentered-guard rule
//! needs every related test to be of a few plain shapes. This one judges only
//! the tests that carry an exact assertion, and reads any call of the owner's
//! name in them, on any receiver.
//!
//! It only withdraws credit. Each such test must show every call it makes to
//! the owner, with literal arguments that keep the line from running, and no
//! other code of the workspace may name the owner.

use super::super::guard_entry_guard::{
    CallInputs, GuardCondition, call_excludes_arm, enclosing_conditions, parameter_defaults,
    parameter_shapes,
};
use super::{
    OracleStrength, Path, PathBuf, TsAliasMap, TypeScriptMethodKind, TypeScriptOwner,
    TypeScriptRelatedCandidate, own_constructor_names_for_method_owner,
    ts_mask_literals_and_comments, ts_owner_call_names,
};
use crate::analysis::language::typescript::{
    discovery::is_test_file, parse::parse_on_worker, source_type_for,
};
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::GetSpan;
use std::collections::{HashMap, HashSet};

/// Calls that load a module by its path.
const LOADERS: [&str; 3] = ["require", "requireActual", "importActual"];

/// The changed line and what the diff changed around it.
pub(super) struct ChangedAt<'a> {
    pub(super) line: usize,
    pub(super) text: &'a str,
    /// Every line of the file the diff added, or removed something before.
    pub(super) changed: &'a [usize],
}

/// The sentence for a credited line that no test with an exact assertion runs.
pub(super) fn ts_line_never_reached(
    at: &ChangedAt<'_>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: &HashMap<PathBuf, String>,
    alias_map: Option<&TsAliasMap>,
    root: &Path,
) -> Option<String> {
    let source = owner.source_text.as_deref()?;
    // `new Cart(9)` runs a constructor.
    let constructor = owner.method_kind == TypeScriptMethodKind::Constructor;
    let called = if constructor {
        owner.class_name.as_deref()?
    } else {
        owner.name.as_str()
    };
    let conditions = conditions_before(at, owner, source)?;
    let judged: Vec<&TypeScriptRelatedCandidate<'_>> = candidates
        .iter()
        .filter(|candidate| {
            candidate.relation.uses_oracle()
                && candidate.test.assertions.iter().any(|assertion| {
                    assertion.oracle_strength.rank() >= OracleStrength::Strong.rank()
                })
        })
        .collect();
    if named_elsewhere(owner, called, &judged, sources) {
        return None;
    }
    let (params, defaults, options) = if owner.params.is_empty() {
        let shapes = parameter_shapes(source)?;
        (shapes.names, shapes.defaults, shapes.options)
    } else {
        let defaults = parameter_defaults(source, &owner.params)?;
        (owner.params.clone(), defaults, Vec::new())
    };
    let mut example = None;
    // One file may hold hundreds of the tests; it is parsed once.
    let mut files = HashMap::new();
    for candidate in judged {
        let test = candidate.test;
        let mut names: Vec<String> = if constructor {
            // `m.Cart` is found by its last name.
            own_constructor_names_for_method_owner(test, owner, alias_map, Some(root))
                .into_iter()
                .filter(|name| !name.contains('.'))
                .collect()
        } else {
            ts_owner_call_names(candidate, owner, alias_map, Some(root))
                .into_iter()
                .map(str::to_string)
                .collect()
        };
        names.push(called.to_string());
        let source_of_test = sources.get(&test.file)?;
        let mut first = false;
        let read = files
            .entry((test.file.as_path(), names))
            .or_insert_with_key(|(file, names)| {
                first = true;
                calls_by_test(file, source_of_test, names.clone(), constructor)
            })
            .as_ref()?;
        let calls = read.by_test.get(&test.line)?;
        let shared = read.shared.iter().filter(|_| first);
        for arguments in calls.iter().chain(shared) {
            let arguments = arguments.as_ref()?;
            let inputs = CallInputs {
                owner_source: source,
                params: &params,
                defaults: &defaults,
                options: &options,
                arguments,
                test_file: &test.file,
            };
            if !call_excludes_arm(&inputs, &conditions) {
                return None;
            }
        }
        if example.is_none() {
            example = calls.first()?.as_ref().map(|call| call.join(", "));
        }
    }
    let call = example?;
    let needed: Vec<String> = conditions.iter().map(GuardCondition::display).collect();
    Some(format!(
        "The changed line runs only when `{}` holds, and every related test with an exact assertion calls `{name}` so that it does not, as `{new}{name}({call})` does. Those tests pass whatever the line does. Add a call that reaches the line, and assert what the line changes.",
        needed.join(" && "),
        name = called,
        new = if constructor { "new " } else { "" },
    ))
}

/// What must hold for the line to run, read from code the diff left alone.
fn conditions_before(
    at: &ChangedAt<'_>,
    owner: &TypeScriptOwner,
    source: &str,
) -> Option<Vec<GuardCondition>> {
    let first = at
        .changed
        .iter()
        .copied()
        .filter(|line| (owner.start_line..=owner.end_line).contains(line))
        .min()?;
    if first >= at.line {
        return enclosing_conditions(source, owner.start_line, at.line, at.text);
    }
    // Below another changed line only the exits above that one still stand.
    let text = source.lines().nth(first.checked_sub(owner.start_line)?)?;
    let exits: Vec<GuardCondition> = enclosing_conditions(source, owner.start_line, first, text)?
        .into_iter()
        .filter(|condition| condition.early_exit)
        .collect();
    (!exits.is_empty()).then_some(exits)
}

/// Whether code that no judged test shows names the owner a second time: that
/// code may call it with other arguments.
fn named_elsewhere(
    owner: &TypeScriptOwner,
    called: &str,
    judged: &[&TypeScriptRelatedCandidate<'_>],
    sources: &HashMap<PathBuf, String>,
) -> bool {
    let mut declared = false;
    for (path, text) in sources {
        if !text.contains(called) || judged.iter().any(|candidate| candidate.test.file == *path) {
            continue;
        }
        if is_test_file(path) {
            // `test/helpers/put.ts` runs the owner for the test that imports
            // it. A name in a string (`m["add"](i)`) counts there too.
            if may_run_for_another_test(text) && mentions(text, called) > 0 {
                return true;
            }
            continue;
        }
        // `menu["add"](i)`, or `const key = "add"` for `menu[key](i)`.
        if quoted(text, called) {
            return true;
        }
        let mentions = mentions(&ts_mask_literals_and_comments(text), called);
        let own = *path == owner.file;
        declared |= own && mentions == 1;
        if mentions > usize::from(own) {
            return true;
        }
    }
    !declared
}

/// Whether a string of `text` is `name` and nothing else.
fn quoted(text: &str, name: &str) -> bool {
    ['"', '\'', '`']
        .iter()
        .any(|quote| text.contains(&format!("{quote}{name}{quote}")))
}

/// Whether the tests of another file may run code of a file in a test
/// directory: it exports something, or it holds no test of its own (a setup
/// file).
fn may_run_for_another_test(text: &str) -> bool {
    let code = ts_mask_literals_and_comments(text);
    ["export", "exports"]
        .iter()
        .any(|word| mentions(&code, word) > 0)
        || !["it", "test"].iter().any(|word| mentions(&code, word) > 0)
}

/// The written arguments of one call, `None` when they are not all plain.
type Arguments = Option<Vec<String>>;

/// The calls that the tests of one file make to the owner.
#[derive(Default)]
struct Calls {
    /// By the line of the test.
    by_test: HashMap<usize, Vec<Arguments>>,
    /// Those on an object that the tests share (`const menu = new Menu();`
    /// outside them): a later test may read what one did.
    shared: Vec<Arguments>,
}

/// Every call the tests of a file make to one of `names`. `None` when the file names the owner in another way, or outside
/// every test.
fn calls_by_test(
    file: &Path,
    source: &str,
    names: Vec<String>,
    constructor: bool,
) -> Option<Calls> {
    let read = parse_on_worker(file, source, move |file, source, allocator| {
        let kind = source_type_for(file);
        let parsed = Parser::new(allocator, source, kind).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut mentions = Mentions {
            source,
            names: &names,
            constructor,
            tests: Vec::new(),
            calls: Vec::new(),
            shared: HashSet::new(),
            before_each: 0,
            called: 0,
            named: 0,
            unread: false,
        };
        mentions.visit_program(&parsed.program);
        // A mention that is no call hands the owner on.
        if mentions.unread || mentions.called != mentions.named {
            return None;
        }
        let mut calls = Calls::default();
        for call in mentions.calls {
            // A call outside every test may run before any of them.
            let test = call.test?;
            let shared = call
                .receiver
                .is_some_and(|receiver| mentions.shared.contains(&receiver));
            if shared {
                calls.shared.push(call.arguments.clone());
            }
            calls.by_test.entry(test).or_default().push(call.arguments);
        }
        Some(calls)
    });
    read.ok().flatten()
}

struct OwnerCall {
    /// The line of the test around the call.
    test: Option<usize>,
    /// `menu` of `menu.add(..)`.
    receiver: Option<String>,
    /// The arguments, when all are plain.
    arguments: Arguments,
}

struct Mentions<'s> {
    source: &'s str,
    names: &'s [String],
    /// The names are those of a class, and `new` calls the owner.
    constructor: bool,
    /// The lines of the test registrations around the code at hand.
    tests: Vec<usize>,
    calls: Vec<OwnerCall>,
    /// The names that hold one value for several tests.
    shared: HashSet<String>,
    /// How many `beforeEach` calls are around the code at hand.
    before_each: usize,
    called: usize,
    named: usize,
    unread: bool,
}

impl Mentions<'_> {
    fn is_owner(&self, name: &str) -> bool {
        self.names.iter().any(|known| known == name)
    }

    fn line_of(&self, at: u32) -> Option<usize> {
        let before = self.source.get(..usize::try_from(at).ok()?)?;
        Some(before.matches('\n').count() + 1)
    }

    fn arguments(&self, written: &[Argument<'_>]) -> Arguments {
        written
            .iter()
            .map(|argument| {
                let span = argument.as_expression()?.span();
                let range = usize::try_from(span.start).ok()?..usize::try_from(span.end).ok()?;
                self.source.get(range).map(str::to_string)
            })
            .collect()
    }
}

/// Whether the call registers a test: `it(..)`, `test.only(..)`,
/// `it.each(..)(..)`.
fn registers_test(call: &CallExpression<'_>) -> bool {
    let mut root = &call.callee;
    loop {
        root = match root {
            Expression::Identifier(name) => {
                return matches!(name.name.as_str(), "it" | "test") && call.arguments.len() > 1;
            }
            Expression::StaticMemberExpression(member) => &member.object,
            Expression::CallExpression(inner) => &inner.callee,
            _ => return false,
        };
    }
}

/// The arguments after the title of a test or a suite: `it("price", ..)`,
/// `describe.only("price", ..)`.
fn after_title<'c, 'a>(call: &'c CallExpression<'a>) -> Option<&'c [Argument<'a>]> {
    let root = match &call.callee {
        Expression::StaticMemberExpression(member) => &member.object,
        callee => callee,
    };
    let Expression::Identifier(root) = root else {
        return None;
    };
    let [Argument::StringLiteral(_), rest @ ..] = call.arguments.as_slice() else {
        return None;
    };
    (matches!(root.name.as_str(), "describe" | "suite" | "it" | "test")
        && rest.iter().any(|argument| {
            matches!(
                argument,
                Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_)
            )
        }))
    .then_some(rest)
}

impl<'a> Visit<'a> for Mentions<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let name = match &call.callee {
            Expression::Identifier(name) => Some(name.name.as_str()),
            Expression::StaticMemberExpression(member) => Some(member.property.name.as_str()),
            // `menu[name](..)` may be the owner.
            Expression::ComputedMemberExpression(_) => {
                self.unread = true;
                None
            }
            _ => None,
        };
        // `jest.requireActual("./checkout").half()` may run the owner from a
        // file ripr does not hold.
        self.unread |= name.is_some_and(|name| LOADERS.contains(&name));
        if name.is_some_and(|name| self.is_owner(name)) {
            self.called += 1;
            let receiver = match &call.callee {
                Expression::StaticMemberExpression(member) => match &member.object {
                    Expression::Identifier(object) => Some(object.name.to_string()),
                    _ => None,
                },
                _ => None,
            };
            let arguments = self.arguments(&call.arguments);
            self.calls.push(OwnerCall {
                test: self.tests.last().copied(),
                receiver,
                arguments,
            });
        }
        let test = registers_test(call)
            .then(|| self.line_of(call.span.start))
            .flatten();
        self.tests.extend(test);
        let before_each = usize::from(name == Some("beforeEach"));
        self.before_each += before_each;
        // `describe("price", ..)` only names what it checks.
        if let Some(rest) = after_title(call) {
            self.visit_expression(&call.callee);
            for argument in rest {
                self.visit_argument(argument);
            }
        } else {
            walk::walk_call_expression(self, call);
        }
        self.before_each -= before_each;
        if test.is_some() {
            self.tests.pop();
        }
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        let name = match &new.callee {
            Expression::Identifier(name) => Some(name.name.as_str()),
            Expression::StaticMemberExpression(member) => Some(member.property.name.as_str()),
            _ => None,
        };
        // `new classes[name](..)` may be the owner.
        self.unread |= self.constructor && name.is_none();
        if self.constructor && name.is_some_and(|name| self.is_owner(name)) {
            self.called += 1;
            let arguments = self.arguments(&new.arguments);
            self.calls.push(OwnerCall {
                test: self.tests.last().copied(),
                receiver: None,
                arguments,
            });
        }
        walk::walk_new_expression(self, new);
    }

    // `let cart: Cart;` runs nothing.
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}

    fn visit_import_expression(&mut self, _: &ImportExpression<'a>) {
        self.unread = true;
    }

    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        self.named += usize::from(self.is_owner(name.name.as_str()));
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        // `const undefined = "HALF"`: the argument is not the value it names.
        self.unread |= matches!(name.name.as_str(), "undefined" | "NaN" | "Infinity");
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        self.named += usize::from(self.is_owner(member.property.name.as_str()));
        walk::walk_static_member_expression(self, member);
    }

    fn visit_variable_declarator(&mut self, declared: &VariableDeclarator<'a>) {
        if self.tests.is_empty()
            && declared.init.is_some()
            && let BindingPattern::BindingIdentifier(name) = &declared.id
        {
            self.shared.insert(name.name.to_string());
        }
        walk::walk_variable_declarator(self, declared);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        // `beforeAll(() => { menu = new Menu(); })`
        if self.tests.is_empty()
            && self.before_each == 0
            && let AssignmentTarget::AssignmentTargetIdentifier(name) = &assignment.left
        {
            self.shared.insert(name.name.to_string());
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_binding_property(&mut self, property: &BindingProperty<'a>) {
        // `const { add: put } = menu;`
        self.unread |= property
            .key
            .static_name()
            .is_some_and(|name| self.is_owner(&name));
        walk::walk_binding_property(self, property);
    }

    fn visit_string_literal(&mut self, text: &StringLiteral<'a>) {
        // `vi.spyOn(menu, "add")`, `menu["add"]`.
        self.unread |= self.is_owner(text.value.as_str());
    }
}

/// How often `code` holds `name` as a whole word, after a dot included.
fn mentions(code: &str, name: &str) -> usize {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
    code.match_indices(name)
        .filter(|(at, _)| {
            !code[..*at].ends_with(part) && !code[at + name.len()..].starts_with(part)
        })
        .count()
}
