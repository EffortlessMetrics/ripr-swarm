//! Bounded same-class transitive-reach check for Python `no_static_path`.
//!
//! When the direct-call classifier finds no related test, this module names a
//! limitation if a test constructs or calls into the owner's class and a
//! bounded `self.` / `cls.` path of depth 1..=5 may reach the changed method.
//! A construction in the test's setup hook (`self.parser = Parser()` in a
//! unittest `setUp`, read by [`super::setup_receivers`]) counts as one in the
//! test body, and a call on that attribute path is an entry call.
//!
//! Fail-closed (RIPR-SPEC-0201 / #4765):
//! - classification stays `no_static_path`;
//! - the witness is never added to `related_tests`;
//! - `getattr`, `super()`, nested functions/lambdas, and other-module classes
//!   do not create edges;
//! - function-to-helper paths are the weak `helper_owner_call` relation
//!   (#4568, `related_tests.rs`); cross-module façade paths are out of scope.
//!
//! A nested function its enclosing function defines but never calls itself
//! (a closure the factory hands back or passes on as a callback, #17437) gets
//! the same named limitation when a test reaches the enclosing function: the
//! test may run it through that function value, which this adapter does not
//! trace.

use super::related_tests::{
    PythonRelationKind, body_calls_method_on_owner_bound_receiver, contains_attribute_call,
    contains_call_name, helper_owner_call_candidates, import_source_module_matches_owner,
    module_name_identifies_owner_for, owner_class_locals, owner_module_paths,
    related_test_relation,
};
use super::setup_receivers::rebinds_path;
use super::{PythonOwner, PythonTest};
use crate::domain::{
    ExposureClass, Finding, LIMITATION_ANALYZER_ROUTE_PREFIX,
    LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX, LIMITATION_LAST_ESTABLISHED_EDGE_PREFIX,
    LIMITATION_NON_CLAIM_PREFIX, OwnerKind, StaticLimitKind, StopReason,
    TRANSITIVE_REACH_WITNESS_PREFIX,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;

#[path = "transitive_reach/cross_module_dispatch_table.rs"]
mod cross_module_dispatch_table;

mod base_class_hook;

const MAX_TRANSITIVE_DEPTH: usize = 5;
const ANALYZER_ROUTE: &str = "analysis/python-same-class-transitive-reach";
const ENCLOSING_FACTORY_ROUTE: &str = "analysis/python-enclosing-factory-reach";

pub(super) const PYTHON_TRANSITIVE_REACH_MESSAGE: &str = "ripr saw a Python test that constructs or calls into this owner's class; \
a bounded same-class method path may lead here, but the preview adapter does \
not fully trace it. This is not a coverage assessment — ripr cannot confirm \
or deny that the change is observed.";

pub(super) const PYTHON_ENCLOSING_FACTORY_MESSAGE: &str = "ripr saw a Python test that reaches the function that defines this nested \
function; the enclosing function does not call it itself, so it may return it \
to the test or pass it on as a callback, but the preview adapter does not trace \
calls through a function value. This is not a coverage assessment — ripr cannot \
confirm or deny that the change is observed.";

const NO_STATICALLY_REACHABLE_PYTHON_PATH: &str = "No statically reachable Python test path was found; a test may construct or call into the owner's class through a method path ripr does not fully trace.";

#[derive(Clone, Debug, PartialEq, Eq)]
struct PythonTransitiveWitness {
    test_name: String,
    test_file: PathBuf,
    test_line: usize,
    entry_symbol: String,
    other_test_count: usize,
}

/// Attach a named Python transitive-reach limitation after classification.
/// Never changes `class` or `related_tests`.
pub(super) fn apply_python_no_static_path_limit(
    finding: &mut Finding,
    owner: &PythonOwner,
    owners: &[PythonOwner],
    tests: &[PythonTest],
) {
    if !(finding.class == ExposureClass::NoStaticPath
        && finding.related_tests.is_empty()
        && finding.static_limit_kind.is_none())
    {
        return;
    }
    let (witness, route) = match find_python_transitive_witness(owner, owners, tests) {
        Some(witness) => (witness, WitnessRoute::SameClass),
        None => match find_enclosing_factory_witness(owner, owners, tests) {
            Some(witness) => (witness, WitnessRoute::EnclosingFactory),
            None => match base_class_hook::find_base_class_hook_witness(owner, owners, tests) {
                Some((base, witness)) => (witness, WitnessRoute::BaseClassHook(base)),
                None => {
                    apply_value_reference_limit(finding, owner, owners, tests);
                    return;
                }
            },
        },
    };
    finding.static_limit_kind = Some(StaticLimitKind::PythonTransitiveReachUnresolved);
    finding
        .stop_reasons
        .push(StopReason::TransitiveReachUnresolved);
    for line in &mut finding.missing {
        if line.starts_with(super::classify::NO_PYTHON_TEST_REFERENCE_PREFIX) {
            *line = match route {
                WitnessRoute::SameClass => NO_STATICALLY_REACHABLE_PYTHON_PATH.to_string(),
                WitnessRoute::EnclosingFactory => {
                    let (cause, next) = crate::domain::PYTHON_ENCLOSING_FACTORY_LIMIT;
                    format!("{cause} {next}")
                }
                WitnessRoute::BaseClassHook(base) => {
                    base_class_hook::missing_line(base, owner, &witness)
                }
            };
        }
    }
    finding.evidence.push(
        match route {
            WitnessRoute::SameClass => PYTHON_TRANSITIVE_REACH_MESSAGE,
            WitnessRoute::EnclosingFactory => PYTHON_ENCLOSING_FACTORY_MESSAGE,
            WitnessRoute::BaseClassHook(_) => base_class_hook::PYTHON_BASE_CLASS_HOOK_MESSAGE,
        }
        .to_string(),
    );
    finding.evidence.push(witness_pointer(&witness));
    finding
        .evidence
        .extend(limitation_detail_lines(&witness, &owner.name, route));
}

/// Whether [`apply_python_no_static_path_limit`] names a path through the
/// owner's class or the function around it. Its value-reference route says
/// less than `caller_reach.rs`, which names the test's file too (#21456).
pub(super) fn has_named_reach_witness(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    tests: &[PythonTest],
) -> bool {
    find_python_transitive_witness(owner, owners, tests).is_some()
        || find_enclosing_factory_witness(owner, owners, tests).is_some()
}

/// How a witness test may lead to the owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WitnessRoute<'a> {
    /// Through a bounded same-class method path.
    SameClass,
    /// Through the enclosing function that defines the nested owner (#17437).
    EnclosingFactory,
    /// Through this base class, which calls the owner itself (#23553).
    BaseClassHook(&'a str),
}

/// How many enclosing functions the enclosing-factory route climbs: a
/// decorator factory nests its wrapper two deep (`cached` -> `decorator` ->
/// `wrapper`), and deeper nesting is rare.
const MAX_ENCLOSING_FUNCTIONS: usize = 4;

/// A test that reaches a function enclosing a nested function owner the
/// enclosing body never calls itself (#17437). Such a nested def can only
/// run once it escapes: as the factory's return value
/// (`make_safe(f)("0.1")`) or as a callback the enclosing body passes on
/// (`re.sub(pattern, repl, text)`), which no static edge here follows. A
/// nested owner the enclosing body does call already relates through that
/// call (`nested_called_by_parent`, #12141), and a method's enclosing class
/// is not a function, so neither is read here.
///
/// The enclosing function is reached when a test relates to it directly, or
/// through the weak caller relation (`helper_owner_call`), or, for a method,
/// through the same-class route. When it is itself an uncalled nested
/// function with no such test (a decorator's `wrapper` inside `decorator`
/// inside the factory), the next enclosing function is tried, up to
/// [`MAX_ENCLOSING_FUNCTIONS`]. The witness names the function the test
/// reaches.
fn find_enclosing_factory_witness(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    tests: &[PythonTest],
) -> Option<PythonTransitiveWitness> {
    let mut inner = owner;
    let mut best: Option<PythonTransitiveWitness> = None;
    for _ in 0..MAX_ENCLOSING_FUNCTIONS {
        if inner.owner_kind != Some(OwnerKind::Function) || inner.nested_called_by_parent {
            break;
        }
        let Some((parent_path, _)) = inner.qualified_name.rsplit_once('.') else {
            break;
        };
        let Some(parent) = owners.iter().find(|candidate| {
            candidate.file == inner.file
                && candidate.qualified_name == parent_path
                && matches!(
                    candidate.owner_kind,
                    Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
                )
                && candidate.start_line < inner.start_line
                && inner.end_line <= candidate.end_line
        }) else {
            break;
        };
        if let Some(witness) = enclosing_function_witness(parent, owners, tests) {
            // Climbing outward: keep the outermost witness (#17437 cachetools depth).
            best = Some(witness);
        }
        inner = parent;
    }
    best
}

/// Whether a relation says the test runs the owner, for the enclosing-factory
/// witness. The name-proximity labels rank a test that only mentions the
/// owner (`callable(make_safe)`), and an activation-limited row is a test
/// that may not run, so neither is a witness.
fn relation_calls_the_owner(relation: PythonRelationKind) -> bool {
    !matches!(
        relation,
        PythonRelationKind::SameStem
            | PythonRelationKind::TestNameSimilarity
            | PythonRelationKind::FixtureName
            | PythonRelationKind::ActivationLimited
    )
}

/// Like [`relation_calls_the_owner`], but inline factory-return relations
/// (#21866) still link the nested owner they return; they must not pick the
/// enclosing-factory limitation entry (`cached(store)(f)` names `cached`, not
/// the middle `decorator` factory).
fn enclosing_factory_relation_calls_the_owner(relation: PythonRelationKind) -> bool {
    relation_calls_the_owner(relation) && relation != PythonRelationKind::InlineFactoryReturn
}

/// The first test (by file, line and name) that reaches `parent`, an
/// enclosing function of a nested owner: a directly related test, else a
/// caller-relation test, else a same-class witness. A test that never runs
/// (an unconditional skip), one related only by name proximity, and, for a
/// method, one that does not import the method's class are not witnesses.
fn enclosing_function_witness(
    parent: &PythonOwner,
    owners: &[PythonOwner],
    tests: &[PythonTest],
) -> Option<PythonTransitiveWitness> {
    let class = owner_class_name(parent);
    let witnesses: Vec<&PythonTest> = tests
        .iter()
        .filter(|test| {
            super::test_activation::never_runs(test).is_none()
                && related_test_relation(test, parent)
                    .is_some_and(enclosing_factory_relation_calls_the_owner)
                // A method name alone does not identify the class
                // (`other.escape(...)`): the test must also import it.
                && class.is_none_or(|class| !owner_class_locals(test, parent, class).is_empty())
        })
        .collect();
    if let Some(first) = witnesses
        .iter()
        .min_by_key(|test| (&test.file, test.line, &test.name))
    {
        return Some(PythonTransitiveWitness {
            test_name: first.name.clone(),
            test_file: first.file.clone(),
            test_line: first.line,
            other_test_count: witnesses.len() - 1,
            entry_symbol: parent.name.clone(),
        });
    }
    let mut through_callers: Vec<PythonTransitiveWitness> =
        helper_owner_call_candidates(parent, owners, tests)
            .into_iter()
            .filter(|found| {
                enclosing_factory_relation_calls_the_owner(found.candidate.relation)
                    && super::test_activation::never_runs(found.candidate.test).is_none()
            })
            .map(|found| PythonTransitiveWitness {
                test_name: found.candidate.test.name.clone(),
                test_file: found.candidate.test.file.clone(),
                test_line: found.candidate.test.line,
                entry_symbol: found.caller,
                other_test_count: 0,
            })
            .collect();
    through_callers.sort_by(|left, right| {
        (&left.test_file, left.test_line, &left.test_name).cmp(&(
            &right.test_file,
            right.test_line,
            &right.test_name,
        ))
    });
    through_callers.dedup_by(|later, earlier| {
        later.test_file == earlier.test_file
            && later.test_line == earlier.test_line
            && later.test_name == earlier.test_name
    });
    let others = through_callers.len().saturating_sub(1);
    if let Some(mut first) = through_callers.into_iter().next() {
        first.other_test_count = others;
        return Some(first);
    }
    find_python_transitive_witness(parent, owners, tests)
}

const VALUE_REFERENCE_ROUTE: &str = "analysis/python-value-reference-reach";

pub(super) const PYTHON_VALUE_REFERENCE_MESSAGE: &str = "ripr saw a Python test that reaches a same-module function which references this owner as a value \
(a dispatch table entry, a `functools.partial` argument or a callback) without calling it; \
the callable may run it, but the preview adapter does not trace that. This is not a \
coverage assessment — ripr cannot confirm or deny that the change is observed.";

/// Attach the value-reference limitation (#18171): a same-module function a
/// test reaches loads the owner's name as a value, so the test may run the
/// owner through a callable ripr does not trace. Same fail-closed shape as the
/// class witness: class and `related_tests` stay as they are.
fn apply_value_reference_limit(
    finding: &mut Finding,
    owner: &PythonOwner,
    owners: &[PythonOwner],
    tests: &[PythonTest],
) {
    let Some((referrer, witness)) =
        find_value_reference_witness(owner, owners, tests).or_else(|| {
            cross_module_dispatch_table::find_cross_module_dispatch_table_witness(
                owner, owners, tests,
            )
        })
    else {
        return;
    };
    finding.static_limit_kind = Some(StaticLimitKind::PythonTransitiveReachUnresolved);
    finding
        .stop_reasons
        .push(StopReason::TransitiveReachUnresolved);
    for line in &mut finding.missing {
        if line.starts_with(super::classify::NO_PYTHON_TEST_REFERENCE_PREFIX) {
            *line = NO_STATICALLY_REACHABLE_PYTHON_PATH_VALUE.to_string();
        }
    }
    finding
        .evidence
        .push(PYTHON_VALUE_REFERENCE_MESSAGE.to_string());
    finding.evidence.push(witness_pointer(&witness));
    let location = format!(
        "{}:{}",
        witness.test_file.display().to_string().replace('\\', "/"),
        witness.test_line
    );
    finding.evidence.extend([
        format!(
            "{}test `{}` ({}) -> entry `{}`",
            LIMITATION_LAST_ESTABLISHED_EDGE_PREFIX,
            witness.test_name,
            location,
            witness.entry_symbol
        ),
        format!(
            "{}`{}` -> owner `{}` through a value reference (dispatch table, partial or callback) that is not a call",
            LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX, referrer, owner.name
        ),
        format!("{}{VALUE_REFERENCE_ROUTE}", LIMITATION_ANALYZER_ROUTE_PREFIX),
        format!(
            "{}named limitation only; ripr cannot confirm or deny that this path observes the change",
            LIMITATION_NON_CLAIM_PREFIX
        ),
    ]);
}

const NO_STATICALLY_REACHABLE_PYTHON_PATH_VALUE: &str = "No statically reachable Python test path was found; a test may reach a function that holds this owner as a value (dispatch table, partial or callback) and run it through a call ripr does not trace.";

/// The same-module function that loads the owner's name as a value and that a
/// test reaches, with the witness for that reach. The owner must be the
/// file's only top-level binding of its name, so the loaded name is the owner.
fn find_value_reference_witness(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    tests: &[PythonTest],
) -> Option<(String, PythonTransitiveWitness)> {
    if !owner.class_facts.literal_setattr_callback && !value_name_is_the_owner(owner, owners) {
        return None;
    }
    let mut referrers: Vec<&PythonOwner> = owners
        .iter()
        .filter(|other| {
            other.file == owner.file
                && other.qualified_name != owner.qualified_name
                && matches!(
                    other.owner_kind,
                    Some(OwnerKind::Function | OwnerKind::Method | OwnerKind::ClassMethod)
                )
                && other.value_refs.iter().any(|name| name == &owner.name)
        })
        .collect();
    referrers.sort_by(|left, right| left.qualified_name.cmp(&right.qualified_name));
    for referrer in referrers {
        let witness = direct_reach_witness(referrer, tests)
            .or_else(|| caller_reach_witness(referrer, owners, tests))
            .or_else(|| find_python_transitive_witness(referrer, owners, tests))
            .or_else(|| entry_method_reach_witness(referrer, owners, tests));
        if let Some(witness) = witness {
            return Some((referrer.qualified_name.clone(), witness));
        }
    }
    None
}

/// Whether a loaded value of the owner's name can only be the owner. Here a
/// module whose bindings cannot be enumerated (a star import, a dynamic
/// writer) is refused: no call of the name shows which object is held, unlike
/// the caller relation, which follows such a module for reach (#21238).
fn value_name_is_the_owner(owner: &PythonOwner, owners: &[PythonOwner]) -> bool {
    super::related_tests::module_bindings_enumerated(owner)
        && super::related_tests::helper_owner_is_unique_top_level_function(owner, owners)
}

fn direct_reach_witness(
    referrer: &PythonOwner,
    tests: &[PythonTest],
) -> Option<PythonTransitiveWitness> {
    tests
        .iter()
        .find(|test| related_test_relation(test, referrer).is_some())
        .map(|test| PythonTransitiveWitness {
            test_name: test.name.clone(),
            test_file: test.file.clone(),
            test_line: test.line,
            entry_symbol: referrer.qualified_name.clone(),
            other_test_count: 0,
        })
}

fn caller_reach_witness(
    referrer: &PythonOwner,
    owners: &[PythonOwner],
    tests: &[PythonTest],
) -> Option<PythonTransitiveWitness> {
    helper_owner_call_candidates(referrer, owners, tests)
        .into_iter()
        .next()
        .map(|found| PythonTransitiveWitness {
            test_name: found.candidate.test.name.clone(),
            test_file: found.candidate.test.file.clone(),
            test_line: found.candidate.test.line,
            entry_symbol: found.caller,
            other_test_count: 0,
        })
}

/// A test that reaches the referring method through a function that calls
/// another method of its class (#21667): `parse` runs `Parser().run(..)`, and
/// `run` reaches the referrer through `self.` calls.
fn entry_method_reach_witness(
    referrer: &PythonOwner,
    owners: &[PythonOwner],
    tests: &[PythonTest],
) -> Option<PythonTransitiveWitness> {
    owner_class_name(referrer)?;
    if !method_reaches_owner_from_another_method(referrer, owners) {
        return None;
    }
    let mut methods = same_class_methods(referrer, owners);
    methods.sort_by(|left, right| left.name.cmp(&right.name));
    let graph = method_graph(&methods);
    methods
        .iter()
        .filter(|method| {
            method.name != referrer.name && reaches_owner(&method.name, &referrer.name, &graph)
        })
        .find_map(|method| caller_reach_witness(method, owners, tests))
}

fn find_python_transitive_witness(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    tests: &[PythonTest],
) -> Option<PythonTransitiveWitness> {
    let class = owner_class_name(owner)?;
    if !method_reaches_owner_from_another_method(owner, owners) {
        return None;
    }
    let methods = same_class_methods(owner, owners);
    let graph = method_graph(&methods);
    let mut witnesses: Vec<(PathBuf, usize, String, String)> = Vec::new();
    for test in tests {
        let mut locals = import_provenanced_class_locals(test, owner, class);
        // The class names the direct-reach rule accepts too, such as a
        // submodule receiver (`from jmespath import parser`, then
        // `parser.Parser()`, #18160).
        for local in owner_class_locals(test, owner, class) {
            if !locals.contains(&local) {
                locals.push(local);
            }
        }
        if locals.is_empty() {
            continue;
        }
        let mut entry: Option<String> = None;
        for local in &locals {
            if contains_call_name(&test.body_text, local) {
                match &entry {
                    Some(current) if current.as_str() <= class => {}
                    _ => entry = Some(class.to_string()),
                }
            }
            for method in &methods {
                if method.name == owner.name {
                    continue;
                }
                if body_calls_method_on_owner_bound_receiver(&test.body_text, local, &method.name)
                    && reaches_owner(&method.name, &owner.name, &graph)
                {
                    match &entry {
                        Some(current) if current.as_str() <= method.name.as_str() => {}
                        _ => entry = Some(method.name.clone()),
                    }
                }
            }
        }
        // #18160: a setup hook that builds the class (`self.parser = Parser()`
        // in `setUp`) constructs it for the test as `parser = Parser()` in the
        // body would, and `self.parser.parse(...)` is then an entry call.
        for receiver in setup_constructed_receivers(test, &locals) {
            match &entry {
                Some(current) if current.as_str() <= class => {}
                _ => entry = Some(class.to_string()),
            }
            for method in &methods {
                if method.name != owner.name
                    && contains_attribute_call(&test.body_text, &receiver, &method.name)
                    && reaches_owner(&method.name, &owner.name, &graph)
                {
                    match &entry {
                        Some(current) if current.as_str() <= method.name.as_str() => {}
                        _ => entry = Some(method.name.clone()),
                    }
                }
            }
        }
        if let Some(symbol) = entry {
            witnesses.push((test.file.clone(), test.line, test.name.clone(), symbol));
        }
    }
    if witnesses.is_empty() {
        return None;
    }
    witnesses.sort();
    let other_test_count = witnesses.len() - 1;
    let (test_file, test_line, test_name, entry_symbol) = witnesses.into_iter().next()?;
    Some(PythonTransitiveWitness {
        test_name,
        test_file,
        test_line,
        entry_symbol,
        other_test_count,
    })
}

/// Attribute paths the test's class binds once, in a setup hook the framework
/// runs, to a construction of an import-provenanced name of the owner's class
/// ([`super::setup_receivers`]), and that the test body does not rebind.
fn setup_constructed_receivers(test: &PythonTest, locals: &[String]) -> Vec<String> {
    test.setup_receivers
        .iter()
        .filter(|receiver| locals.contains(&receiver.callee))
        .filter(|receiver| !rebinds_path(&test.body_text, &receiver.path))
        .map(|receiver| receiver.path.clone())
        .collect()
}

fn owner_class_name(owner: &PythonOwner) -> Option<&str> {
    if !matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    ) {
        return None;
    }
    owner
        .qualified_name
        .rsplit_once('.')
        .map(|(class, _)| class)
        .filter(|class| !class.is_empty())
}

fn same_class_methods<'a>(
    owner: &'a PythonOwner,
    owners: &'a [PythonOwner],
) -> Vec<&'a PythonOwner> {
    let Some(class) = owner_class_name(owner) else {
        return Vec::new();
    };
    owners
        .iter()
        .filter(|other| {
            other.file == owner.file
                && owner_class_name(other) == Some(class)
                && matches!(
                    other.owner_kind,
                    Some(OwnerKind::Method | OwnerKind::ClassMethod)
                )
        })
        .collect()
}

/// The methods each method calls on its receiver, and those it hands on as a
/// value (`loads(text, hook=self._revive)`, `super().__init__(self._check)`),
/// which something else may call (#21718). Read only to name a limitation.
fn method_graph<'a>(methods: &[&'a PythonOwner]) -> HashMap<&'a str, Vec<&'a str>> {
    methods
        .iter()
        .map(|method| {
            let called = method.same_class_callees.iter().map(String::as_str);
            let handed_on = method
                .value_refs
                .iter()
                .filter_map(|name| name.strip_prefix(super::module_callees::RECEIVER_VALUE_PREFIX));
            (method.name.as_str(), called.chain(handed_on).collect())
        })
        .collect()
}

fn method_reaches_owner_from_another_method(owner: &PythonOwner, owners: &[PythonOwner]) -> bool {
    let methods = same_class_methods(owner, owners);
    let graph = method_graph(&methods);
    methods
        .iter()
        .any(|method| method.name != owner.name && reaches_owner(&method.name, &owner.name, &graph))
}

fn reaches_owner(start: &str, owner: &str, graph: &HashMap<&str, Vec<&str>>) -> bool {
    if start == owner || start.is_empty() || owner.is_empty() {
        return false;
    }
    let mut seen = HashSet::new();
    let mut queue = VecDeque::new();
    queue.push_back((start, 0usize));
    seen.insert(start);
    while let Some((current, depth)) = queue.pop_front() {
        if depth >= MAX_TRANSITIVE_DEPTH {
            continue;
        }
        let Some(callees) = graph.get(current) else {
            continue;
        };
        for &callee in callees {
            if callee == owner {
                return true;
            }
            if !seen.insert(callee) {
                continue;
            }
            if graph.contains_key(callee) {
                queue.push_back((callee, depth + 1));
            }
        }
    }
    false
}

/// Class names the test may construct or call, only when the import identifies
/// the owner's module (full dotted path, not a coincidental file stem).
fn import_provenanced_class_locals(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
) -> Vec<String> {
    let owner_modules = owner_module_paths(&owner.file);
    let mut locals = Vec::new();
    for import in &test.imports {
        if import.imported == class
            && !import.alias.is_empty()
            && import_source_module_matches_owner(import, owner, &test.file)
            && !locals.contains(&import.alias)
        {
            locals.push(import.alias.clone());
        }
        // The module name must identify the owner's module for this test:
        // a project-relative package name (#13737) only under its project
        // root, and no name a test-local module (#13706) or a rival project
        // (#4566) answers instead (#14035).
        if import.source_module.is_empty()
            && !import.alias.is_empty()
            && (owner_modules.contains(&import.imported)
                || owner.reexport_modules.contains(&import.imported))
            && module_name_identifies_owner_for(owner, &import.imported, &test.file)
        {
            let qualified = format!("{}.{class}", import.alias);
            if !locals.contains(&qualified) {
                locals.push(qualified);
            }
        }
    }
    locals
}

fn witness_pointer(witness: &PythonTransitiveWitness) -> String {
    let location = format!(
        "{}:{}",
        witness.test_file.display().to_string().replace('\\', "/"),
        witness.test_line
    );
    let others = match witness.other_test_count {
        0 => String::new(),
        1 => " (and 1 other test)".to_string(),
        n => format!(" (and {n} other tests)"),
    };
    format!(
        "{}`{}` ({}) calls `{}`, an entry point that may lead here{}. \
         Inspect it to judge whether this change is observed.",
        TRANSITIVE_REACH_WITNESS_PREFIX, witness.test_name, location, witness.entry_symbol, others
    )
}

fn limitation_detail_lines(
    witness: &PythonTransitiveWitness,
    owner_name: &str,
    route: WitnessRoute<'_>,
) -> [String; 4] {
    let location = format!(
        "{}:{}",
        witness.test_file.display().to_string().replace('\\', "/"),
        witness.test_line
    );
    [
        format!(
            "{}test `{}` ({}) -> entry `{}`",
            LIMITATION_LAST_ESTABLISHED_EDGE_PREFIX,
            witness.test_name,
            location,
            witness.entry_symbol
        ),
        format!(
            "{}entry `{}` -> owner `{}` through {}",
            LIMITATION_FIRST_UNRESOLVED_EDGE_PREFIX,
            witness.entry_symbol,
            owner_name,
            match route {
                WitnessRoute::SameClass => "a bounded same-class Python method path",
                WitnessRoute::EnclosingFactory =>
                    "a function value the enclosing function may return or pass on",
                WitnessRoute::BaseClassHook(_) => "a base class that calls the method itself",
            }
        ),
        format!(
            "{}{}",
            LIMITATION_ANALYZER_ROUTE_PREFIX,
            match route {
                WitnessRoute::SameClass => ANALYZER_ROUTE,
                WitnessRoute::EnclosingFactory => ENCLOSING_FACTORY_ROUTE,
                WitnessRoute::BaseClassHook(_) => base_class_hook::ANALYZER_ROUTE,
            }
        ),
        format!(
            "{}named limitation only; ripr cannot confirm or deny that this path observes the change",
            LIMITATION_NON_CLAIM_PREFIX
        ),
    ]
}

pub(super) mod related_entry;

#[cfg(test)]
mod tests;
