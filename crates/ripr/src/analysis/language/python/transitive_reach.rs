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
//! (a closure the factory hands back, #17437) gets the same named limitation
//! when a test relates to the enclosing function: the test may call what the
//! factory returns, which this adapter does not trace.

use super::related_tests::{
    body_calls_method_on_owner_bound_receiver, contains_attribute_call, contains_call_name,
    import_source_module_matches_owner, module_name_identifies_owner_for, owner_class_locals,
    owner_module_paths, related_test_relation,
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

const MAX_TRANSITIVE_DEPTH: usize = 5;
const ANALYZER_ROUTE: &str = "analysis/python-same-class-transitive-reach";
const ENCLOSING_FACTORY_ROUTE: &str = "analysis/python-enclosing-factory-reach";

pub(super) const PYTHON_TRANSITIVE_REACH_MESSAGE: &str = "ripr saw a Python test that constructs or calls into this owner's class; \
a bounded same-class method path may lead here, but the preview adapter does \
not fully trace it. This is not a coverage assessment — ripr cannot confirm \
or deny that the change is observed.";

pub(super) const PYTHON_ENCLOSING_FACTORY_MESSAGE: &str = "ripr saw a Python test related to the function that defines this nested \
function; the enclosing function does not call it itself, so it may return it \
to the test, but the preview adapter does not trace calls through a returned \
function. This is not a coverage assessment — ripr cannot confirm or deny that \
the change is observed.";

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
            None => return,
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
            };
        }
    }
    finding.evidence.push(
        match route {
            WitnessRoute::SameClass => PYTHON_TRANSITIVE_REACH_MESSAGE,
            WitnessRoute::EnclosingFactory => PYTHON_ENCLOSING_FACTORY_MESSAGE,
        }
        .to_string(),
    );
    finding.evidence.push(witness_pointer(&witness));
    finding
        .evidence
        .extend(limitation_detail_lines(&witness, &owner.name, route));
}

/// How a witness test may lead to the owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WitnessRoute {
    /// Through a bounded same-class method path.
    SameClass,
    /// Through the enclosing function that defines the nested owner (#17437).
    EnclosingFactory,
}

/// A test related to the function that encloses a nested function owner the
/// enclosing body never calls itself (#17437). Such a nested def can only
/// run once it escapes, most often as the factory's return value
/// (`make_safe(f)("0.1")`), which no static edge here follows. A nested owner
/// the enclosing body does call already relates through that call
/// (`nested_called_by_parent`, #12141), and a method's enclosing class is not
/// a function, so neither is read here.
fn find_enclosing_factory_witness(
    owner: &PythonOwner,
    owners: &[PythonOwner],
    tests: &[PythonTest],
) -> Option<PythonTransitiveWitness> {
    if owner.owner_kind != Some(OwnerKind::Function) || owner.nested_called_by_parent {
        return None;
    }
    let (parent_path, _) = owner.qualified_name.rsplit_once('.')?;
    let parent = owners.iter().find(|candidate| {
        candidate.file == owner.file
            && candidate.qualified_name == parent_path
            && candidate.owner_kind == Some(OwnerKind::Function)
            && candidate.start_line < owner.start_line
            && owner.end_line <= candidate.end_line
    })?;
    let witnesses: Vec<&PythonTest> = tests
        .iter()
        .filter(|test| related_test_relation(test, parent).is_some())
        .collect();
    let first = witnesses
        .iter()
        .min_by_key(|test| (&test.file, test.line, &test.name))?;
    Some(PythonTransitiveWitness {
        test_name: first.name.clone(),
        test_file: first.file.clone(),
        test_line: first.line,
        other_test_count: witnesses.len() - 1,
        entry_symbol: parent.name.clone(),
    })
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

fn method_graph<'a>(methods: &'a [&'a PythonOwner]) -> HashMap<&'a str, &'a [String]> {
    methods
        .iter()
        .map(|method| (method.name.as_str(), method.same_class_callees.as_slice()))
        .collect()
}

fn method_reaches_owner_from_another_method(owner: &PythonOwner, owners: &[PythonOwner]) -> bool {
    let methods = same_class_methods(owner, owners);
    let graph = method_graph(&methods);
    methods
        .iter()
        .any(|method| method.name != owner.name && reaches_owner(&method.name, &owner.name, &graph))
}

fn reaches_owner(start: &str, owner: &str, graph: &HashMap<&str, &[String]>) -> bool {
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
        for callee in *callees {
            if callee == owner {
                return true;
            }
            if !seen.insert(callee.as_str()) {
                continue;
            }
            if graph.contains_key(callee.as_str()) {
                queue.push_back((callee.as_str(), depth + 1));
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
    route: WitnessRoute,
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
                    "the function value the enclosing function returns",
            }
        ),
        format!(
            "{}{}",
            LIMITATION_ANALYZER_ROUTE_PREFIX,
            match route {
                WitnessRoute::SameClass => ANALYZER_ROUTE,
                WitnessRoute::EnclosingFactory => ENCLOSING_FACTORY_ROUTE,
            }
        ),
        format!(
            "{}named limitation only; ripr cannot confirm or deny that this path observes the change",
            LIMITATION_NON_CLAIM_PREFIX
        ),
    ]
}

#[cfg(test)]
mod tests;
