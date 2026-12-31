//! Generated Hypothesis state-machine registrations (#10761).
//!
//! `TestCounter = CounterMachine.TestCase` at module level makes pytest and
//! unittest collect a generated `unittest.TestCase` that runs the machine's
//! rules. The extractor admits no test row for it, so a changed owner only
//! that machine's rules call read `no_static_path`: a confident claim that no
//! test reaches it, which the generated test contradicts.
//!
//! This module recognizes the one bounded, framework-bound shape and records
//! it per test file. It grants no relation, oracle or credit: the registration
//! only withdraws the confident "no test reaches the owner" reading, through
//! [`super::static_limits::generated_state_machine_limit`].
//!
//! Bounded on purpose, each guard fails closed to today's reading:
//!
//! - the registration is a top-level `Name = Machine.TestCase` statement;
//! - `Machine` is a top-level class whose only base is Hypothesis's
//!   `RuleBasedStateMachine`, resolved through a top-level import of
//!   `hypothesis.stateful` (`from hypothesis.stateful import ...`, an `as`
//!   alias, `import hypothesis.stateful as m` or `from hypothesis import
//!   stateful`), with no decorators, keywords or class-body `TestCase`;
//! - the registration name, the machine name and the import name are each
//!   bound exactly once in the module and never rebound.

use super::module_constants::{ModuleBindingFacts, class_scope_names};
use super::related_tests::{PythonRelationKind, related_test_relation, test_imports_owner_module};
use super::source_utils::{SourceText, line_for_range_start, text_for_range};
use super::{PythonFramework, PythonImport, PythonOwner, PythonTest};
use rustpython_parser::ast::{self, Expr, Stmt};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

const STATEFUL_MODULE: &str = "hypothesis.stateful";
const MACHINE_BASE: &str = "RuleBasedStateMachine";

/// One recognized registration in a test file, kept in the cached per-file
/// facts. The machine's source stands in for the test body the extractor
/// never produced, and the file's imports tie its names to a module.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonGeneratedMachine {
    /// The module-level name the machine's `TestCase` is bound to.
    pub(super) registration: String,
    /// The local machine class.
    pub(super) machine: String,
    /// Line of the registration statement.
    pub(super) line: usize,
    /// Source text of the machine class.
    pub(super) body_text: String,
    /// The file's top-level imports.
    pub(super) imports: Vec<PythonImport>,
}

/// A registration whose machine class names the owner, attached to the owner
/// by the workspace pass. Empty until then, which keeps every consumer on
/// today's reading.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct PythonGeneratedMachineReach {
    pub(super) file: PathBuf,
    pub(super) line: usize,
    pub(super) registration: String,
    pub(super) machine: String,
}

/// The registrations of one test file. `imports` are the file's top-level
/// imports; `source` and `statements` are its single parse.
pub(super) fn collect_generated_machines(
    source: &SourceText<'_>,
    statements: &[Stmt],
    imports: &[PythonImport],
) -> Vec<PythonGeneratedMachine> {
    let registrations = statements
        .iter()
        .filter_map(registration_of)
        .collect::<Vec<_>>();
    if registrations.is_empty() {
        return Vec::new();
    }
    let bindings = ModuleBindingFacts::of(source, statements);
    let aliases = StatefulAliases::of(statements);
    let classes: HashMap<&str, &ast::StmtClassDef> = statements
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::ClassDef(class) => Some((class.name.as_str(), class)),
            _ => None,
        })
        .collect();
    registrations
        .into_iter()
        .filter_map(|(registration, machine, range)| {
            let class = classes.get(machine)?;
            // pytest collects a class only under a `Test` name (its default
            // `python_classes`) and skips one whose `__test__` is written.
            (registration.starts_with("Test")
                && !writes_collection_flag(statements, &[registration, machine])
                && bindings.bound_once(registration)
                && bindings.bound_once(machine)
                && is_state_machine(class, &aliases, &bindings))
            .then(|| PythonGeneratedMachine {
                registration: registration.to_string(),
                machine: machine.to_string(),
                line: line_for_range_start(source, range),
                body_text: text_for_range(source, class.range),
                imports: imports.to_vec(),
            })
        })
        .collect()
}

/// Whether a top-level statement assigns `<name>.__test__` for one of `names`
/// (`TestCounter.__test__ = False`), which takes the class out of collection.
/// Any assignment form and any value counts; the value is not read.
fn writes_collection_flag(statements: &[Stmt], names: &[&str]) -> bool {
    let is_flag = |target: &Expr| {
        matches!(target, Expr::Attribute(attribute)
            if attribute.attr.as_str() == "__test__"
                && matches!(attribute.value.as_ref(), Expr::Name(name)
                    if names.contains(&name.id.as_str())))
    };
    statements.iter().any(|stmt| match stmt {
        Stmt::Assign(assign) => assign.targets.iter().any(is_flag),
        Stmt::AnnAssign(assign) => is_flag(&assign.target),
        Stmt::AugAssign(assign) => is_flag(&assign.target),
        _ => false,
    })
}

/// `Name = Machine.TestCase` as a top-level single-target assignment.
fn registration_of(stmt: &Stmt) -> Option<(&str, &str, rustpython_parser::text_size::TextRange)> {
    let Stmt::Assign(assign) = stmt else {
        return None;
    };
    let [Expr::Name(target)] = assign.targets.as_slice() else {
        return None;
    };
    let Expr::Attribute(attribute) = assign.value.as_ref() else {
        return None;
    };
    let Expr::Name(machine) = attribute.value.as_ref() else {
        return None;
    };
    (attribute.attr.as_str() == "TestCase")
        .then(|| (target.id.as_str(), machine.id.as_str(), assign.range))
}

/// The names the file's top-level imports give `RuleBasedStateMachine` and
/// the `hypothesis.stateful` module.
struct StatefulAliases<'a> {
    machine_names: Vec<&'a str>,
    module_names: Vec<&'a str>,
}

impl<'a> StatefulAliases<'a> {
    fn of(statements: &'a [Stmt]) -> Self {
        let mut aliases = Self {
            machine_names: Vec::new(),
            module_names: Vec::new(),
        };
        for stmt in statements {
            match stmt {
                // An absolute import only: a relative one names a local module.
                Stmt::ImportFrom(import)
                    if import
                        .level
                        .as_ref()
                        .is_none_or(|level| level.to_usize() == 0) =>
                {
                    let module = import.module.as_ref().map(|module| module.as_str());
                    for name in &import.names {
                        let bound = name.asname.as_ref().unwrap_or(&name.name).as_str();
                        match (module, name.name.as_str()) {
                            (Some(STATEFUL_MODULE), MACHINE_BASE) => {
                                aliases.machine_names.push(bound);
                            }
                            (Some("hypothesis"), "stateful") => aliases.module_names.push(bound),
                            _ => {}
                        }
                    }
                }
                Stmt::Import(import) => {
                    for name in &import.names {
                        // `import hypothesis.stateful` binds `hypothesis`, not
                        // the submodule; only the `as` form names it.
                        if let (STATEFUL_MODULE, Some(asname)) =
                            (name.name.as_str(), name.asname.as_ref())
                        {
                            aliases.module_names.push(asname.as_str());
                        }
                    }
                }
                _ => {}
            }
        }
        aliases
    }
}

/// Whether `class` is a bare `RuleBasedStateMachine` subclass whose `TestCase`
/// is Hypothesis's: the one base resolved through a once-bound import, and
/// nothing in the class or its header that could replace it.
fn is_state_machine(
    class: &ast::StmtClassDef,
    aliases: &StatefulAliases<'_>,
    bindings: &ModuleBindingFacts,
) -> bool {
    let [base] = class.bases.as_slice() else {
        return false;
    };
    let base_is_machine = match base {
        Expr::Name(name) => {
            aliases.machine_names.contains(&name.id.as_str()) && bindings.bound_once(&name.id)
        }
        Expr::Attribute(attribute) if attribute.attr.as_str() == MACHINE_BASE => {
            matches!(attribute.value.as_ref(), Expr::Name(module)
                if aliases.module_names.contains(&module.id.as_str())
                    && bindings.bound_once(&module.id))
        }
        _ => false,
    };
    base_is_machine
        && class.keywords.is_empty()
        && class.decorator_list.is_empty()
        && class_scope_names(&class.body)
            .is_some_and(|names| !names.iter().any(|n| n == "TestCase" || n == "__test__"))
}

/// Attaches each registration to the changed owners its machine class names.
/// `changed` bounds the work to the files under analysis. The relation is
/// the one the extractor's tests get (`related_test_relation`), read on a
/// view whose body is the machine class and whose imports are the file's, and
/// only a direct call that reaches the owner's module counts: a name in a
/// comment or string, a same-named owner of another module or a mere mention
/// attaches nothing.
pub(super) fn attach_generated_machine_reach(
    owners: &mut [PythonOwner],
    machines: &BTreeMap<PathBuf, Vec<PythonGeneratedMachine>>,
    changed: &BTreeSet<PathBuf>,
) {
    if machines.is_empty() {
        return;
    }
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, owner) in owners.iter().enumerate() {
        if changed.contains(&owner.file) && !owner.is_module_owner() {
            by_name.entry(owner.name.as_str()).or_default().push(index);
        }
    }
    let mut found: Vec<(usize, PythonGeneratedMachineReach)> = Vec::new();
    for (file, registered) in machines {
        for machine in registered {
            let view = machine_view(file, machine);
            let tokens: HashSet<&str> = identifier_tokens(&machine.body_text).collect();
            for token in tokens {
                for &index in by_name.get(token).into_iter().flatten() {
                    let owner = &owners[index];
                    if related_test_relation(&view, owner).is_some_and(is_direct_call)
                        && test_imports_owner_module(&view, owner)
                    {
                        found.push((
                            index,
                            PythonGeneratedMachineReach {
                                file: file.clone(),
                                line: machine.line,
                                registration: machine.registration.clone(),
                                machine: machine.machine.clone(),
                            },
                        ));
                    }
                }
            }
        }
    }
    for (index, reach) in found {
        let reaches = &mut owners[index].generated_machine_reach;
        if !reaches.contains(&reach) {
            reaches.push(reach);
        }
    }
    for owner in owners.iter_mut() {
        owner.generated_machine_reach.sort_by(|a, b| {
            (&a.file, a.line, &a.registration).cmp(&(&b.file, b.line, &b.registration))
        });
    }
}

fn is_direct_call(relation: PythonRelationKind) -> bool {
    matches!(
        relation,
        PythonRelationKind::SyntacticCall | PythonRelationKind::ImportAliasCall
    )
}

/// Identifier-shaped words of `text`, in one pass.
fn identifier_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_'))
        .filter(|word| !word.is_empty())
}

/// The machine class as a transient test row, so the same name and import
/// matching that relates a test to an owner reads it. It is never added to a
/// test pool.
fn machine_view(file: &Path, machine: &PythonGeneratedMachine) -> PythonTest {
    PythonTest {
        name: machine.machine.clone(),
        qualified_name: machine.machine.clone(),
        file: file.to_path_buf(),
        line: machine.line,
        body_text: machine.body_text.clone(),
        dead_ranges: Vec::new(),
        imports: machine.imports.clone(),
        decorators: Vec::new(),
        activation_controls: Vec::new(),
        fixtures: Vec::new(),
        setup_receivers: Vec::new(),
        module_classes: Default::default(),
        fixture_defs: Vec::new(),
        value_helpers: Vec::new(),
        replacing_helpers: Vec::new(),
        parametrized: false,
        simple_literal_parametrize: false,
        direct_parametrized: Vec::new(),
        unsettled_indirect: Vec::new(),
        parametrize_argnames: Vec::new(),
        parametrized_constructions: Vec::new(),
        parametrized_unread: Vec::new(),
        parametrize: None,
        generated_inputs: Vec::new(),
        framework: PythonFramework::Unittest,
        file_watches_messages: false,
        assertions: Vec::new(),
        assertion_admission: super::admission::PythonAssertionAdmission::NoAssertionLike,
        bare_sibling_modules: Vec::new(),
        constant_rebinding: Default::default(),
        taken_exit: None,
        warning_may_fail: false,
        django_requests: Default::default(),
        collected_from: None,
        doctest_example: false,
        may_be_skipped: false,
    }
}
