//! Same-class method callers of a changed method (RIPR-SPEC-0201 slice 2).
//!
//! A private method that tests reach only through another method of its class
//! (`Parser.parse` calls `self._parse`, which calls `self._expression`) has
//! no direct relation. The tests that call such a caller relate to the owner
//! through the weak, reach-only `helper_owner_call` relation, exactly as a
//! module helper relates through the functions that call it (#4568). The
//! relation never carries an oracle, so it never reads `exposed`.
//!
//! Fail-closed:
//! - an edge is a `self.` / `cls.` call or bound-method alias the extractor
//!   records in `same_class_callees`, or a called name dispatch
//!   `getattr(self, "_led_%s" % kind)` whose literal prefix and suffix the
//!   method's name fits (`same_class_dispatch`, #18358; none where a
//!   `__getattribute__` in the owner's file may answer the lookup); no
//!   `super()`, nested function or lambda edges;
//! - the owner's name is defined once in its class body, and no class in the
//!   owner's file that may descend from the owner's class defines a method of
//!   that name: a subclass override would take the `self.` call when the
//!   test's receiver is a subclass instance;
//! - a name defined more than once in the class body is no hop: the last
//!   definition binds it, and the extractor does not tell which one that is;
//! - the test must relate to the caller through an oracle-eligible relation
//!   of its own, and a non-dunder caller must be called on a receiver bound
//!   to the class (`Parser().parse(`, `p = Parser()` then `p.parse(`), so a
//!   test that only mentions the class, or calls a namesake method on another
//!   receiver, relates nothing (construction relates `__init__`);
//! - the test body must name the owner's class through an import of its
//!   module, must not name another workspace class that defines a method of
//!   the owner's name, and must not replace that name (a patch helper,
//!   `setattr`/`delattr`, `obj.name` as the target of any assignment form,
//!   tuple, `for`, `with` or `del`, or its own `def name(` in the body; a
//!   body that does not parse counts as replacing it), and must carry no
//!   patch decorator.
//!
//! The reference is read from the test body only, so a test that builds the
//! instance in a pytest fixture or a unittest `setUp` relates nothing through
//! this route (a false gap, not a false credit); a subclass defined at module
//! level of the test file is not seen either. The same filter applies to a
//! protocol-dunder caller of a method owner, so a test that patches the owner
//! no longer relates through the dunder.
//!
//! An edge is read from the extractor's call list, which over-approximates: a
//! `self.` call under a dead branch or after a `return` still counts. That
//! only widens the weak reach reading; it never grants an oracle.

use super::super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::super::source_facts::parse_module_result;
use super::super::{PythonImport, PythonOwner, PythonTest};
use super::{instance_bound_receivers, owner_class_locals, test_references_owner_class};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::path::Path;
use std::sync::Arc;

pub(super) mod nested_class;

/// Most `self.` hops followed backwards from the owner, the bound RIPR-SPEC-0201
/// and the dunder-entry search use.
const MAX_SAME_CLASS_CALL_DEPTH: usize = 8;

/// Dunders that never run as part of an instance call a test makes.
const NON_CALLER_DUNDERS: [&str; 2] = ["__init_subclass__", "__del__"];

/// Same-class methods whose `self.` / `cls.` call path reaches `owner` within
/// [`MAX_SAME_CLASS_CALL_DEPTH`] hops, nearest first, then by name. Empty for
/// a non-method owner, a dunder owner, or an owner whose name another method
/// of its file may also bind.
pub(super) fn same_class_method_callers<'o>(
    owner: &PythonOwner,
    owners: &'o [PythonOwner],
) -> Vec<&'o PythonOwner> {
    if !is_method(owner) || owner.class_path.is_empty() || is_dunder(&owner.name) {
        return Vec::new();
    }
    let mut defined_once = 0usize;
    for other in owners {
        if other.file != owner.file || !is_method(other) || other.name != owner.name {
            continue;
        }
        if other.class_path != owner.class_path {
            // A subclass of the owner's class may override the method the
            // `self.` call dispatches to. An unrelated class of the file, such
            // as the async twin of a sync client, may not (#21250).
            if may_descend_from_class(other, owner_class_name(owner)) {
                return Vec::new();
            }
            continue;
        }
        defined_once += 1;
    }
    if defined_once != 1 {
        return Vec::new();
    }
    let class_methods: Vec<&'o PythonOwner> = owners
        .iter()
        .filter(|other| {
            other.file == owner.file && other.class_path == owner.class_path && is_method(other)
        })
        .collect();
    // A name defined more than once in the class body binds only its last
    // definition, which the extractor does not tell apart, so no hop runs
    // through any of them (#18375 review): an earlier `_middle` that calls
    // the owner must not stand for a later one that does not.
    let defined_once_in_class = |name: &str| {
        class_methods
            .iter()
            .filter(|method| method.name == name)
            .count()
            == 1
    };
    let methods: Vec<&'o PythonOwner> = class_methods
        .iter()
        .copied()
        .filter(|other| {
            other.name != owner.name
                && !NON_CALLER_DUNDERS.contains(&other.name.as_str())
                && defined_once_in_class(&other.name)
        })
        .collect();
    // A `__getattribute__` of the class or a base may hand back anything for a
    // built name.
    let dispatch_read = !owners
        .iter()
        .any(|other| other.file == owner.file && other.name == "__getattribute__");
    let mut callers: Vec<&'o PythonOwner> = Vec::new();
    let mut frontier: Vec<&str> = vec![owner.name.as_str()];
    for _ in 0..MAX_SAME_CLASS_CALL_DEPTH {
        let mut hop: Vec<&'o PythonOwner> = methods
            .iter()
            .copied()
            .filter(|method| {
                !callers.iter().any(|seen| std::ptr::eq(*seen, *method))
                    && (method
                        .same_class_callees
                        .iter()
                        .any(|callee| frontier.contains(&callee.as_str()))
                        || dispatch_read
                            && method
                                .same_class_dispatch
                                .iter()
                                .any(|pattern| frontier.iter().any(|name| pattern.matches(name))))
            })
            .collect();
        if hop.is_empty() {
            break;
        }
        hop.sort_by(|left, right| left.name.cmp(&right.name));
        frontier = hop.iter().map(|method| method.name.as_str()).collect();
        callers.extend(hop);
    }
    callers
}

/// The methods an instance of the owner's class runs that reach `owner` through
/// its base classes in the file (#21252): an inherited method that calls
/// `self.<owner>()`, or one that gets there through `super().name()`. Each is a
/// copy of the caller placed in the owner's class, because that is the class a
/// test builds (`Option(...)` runs `Parameter.__init__`). The callers
/// [`same_class_method_callers`] already finds are left out.
///
/// A name the owner's class does not define resolves to the base class of the
/// file that does, and to none when two of them do: the order between bases is
/// not read. Empty when a base cannot be read.
pub(super) fn inherited_method_callers(
    owner: &PythonOwner,
    owners: &[PythonOwner],
) -> Vec<PythonOwner> {
    let known = same_class_method_callers(owner, owners);
    if !is_method(owner) || owner.class_path.is_empty() || is_dunder(&owner.name) {
        return Vec::new();
    }
    let Some(ancestors) = &owner.class_facts.ancestors else {
        return Vec::new();
    };
    if ancestors.is_empty() {
        return Vec::new();
    }
    instance_method_callers(owner, &owner.class_path, ancestors, owners, &known).unwrap_or_default()
}

/// Most subclasses of the owner's class one owner is followed into.
const MAX_DESCENDANTS: usize = 64;

/// For each class of the file that inherits the method `owner`: the owner as
/// that class has it, and the methods an instance of the class runs that
/// reach it. A test that builds `String(...)` runs `Field.__init__`, and the
/// helper `Field._normalize` with it, without naming `Field`. Nothing for a
/// class that defines the method itself.
pub(super) fn inherited_by_descendants(
    owner: &PythonOwner,
    owners: &[PythonOwner],
) -> Vec<(PythonOwner, Vec<PythonOwner>)> {
    if !is_method(owner)
        || owner.class_path.is_empty()
        || owner.class_path.contains('.')
        || is_dunder(&owner.name)
    {
        return Vec::new();
    }
    owner
        .class_facts
        .descendants
        .iter()
        .take(MAX_DESCENDANTS)
        .filter_map(|(class, ancestors)| {
            let callers = instance_method_callers(owner, class, ancestors, owners, &[])?;
            Some((in_class(owner, class, ancestors), callers))
        })
        .collect()
}

/// `method` as an instance of `class` has it.
fn in_class(method: &PythonOwner, class: &str, ancestors: &Arc<Vec<String>>) -> PythonOwner {
    PythonOwner {
        class_path: class.to_string(),
        qualified_name: format!("{class}.{}", method.name),
        class_facts: super::PythonClassFacts {
            ancestors: Some(ancestors.clone()),
            ..method.class_facts.clone()
        },
        ..method.clone()
    }
}

/// The methods an instance of the class at `class_path` runs that reach
/// `owner`, less the `known` ones, each placed in that class. `None` when the
/// instance runs another method of that name.
fn instance_method_callers(
    owner: &PythonOwner,
    class_path: &str,
    ancestors: &Arc<Vec<String>>,
    owners: &[PythonOwner],
    known: &[&PythonOwner],
) -> Option<Vec<PythonOwner>> {
    let own_class = class_path.rsplit('.').next().unwrap_or_default();
    if ancestors.iter().any(|ancestor| ancestor == own_class) {
        return None;
    }
    // The file's methods an instance of the class may run.
    let family: Vec<&PythonOwner> = owners
        .iter()
        .filter(|other| {
            other.file == owner.file
                && is_method(other)
                && (other.class_path == class_path
                    || ancestors
                        .iter()
                        .any(|ancestor| ancestor == owner_class_name(other)))
        })
        .collect();
    // A subclass of the owner's class may override it, as for a caller in the
    // class itself.
    if owners.iter().any(|other| {
        other.file == owner.file
            && is_method(other)
            && other.name == owner.name
            && other.class_path != class_path
            && !family.iter().any(|member| std::ptr::eq(*member, other))
            && may_descend_from_class(other, own_class)
    }) {
        return None;
    }
    let defined = |name: &str, classes: &dyn Fn(&PythonOwner) -> bool| {
        let mut found = family
            .iter()
            .copied()
            .filter(|method| method.name == name && classes(method));
        match (found.next(), found.next()) {
            (Some(method), None) => Some(method),
            _ => None,
        }
    };
    let in_own_class = |method: &PythonOwner| method.class_path == class_path;
    let resolved = |name: &str| {
        if family
            .iter()
            .any(|method| method.name == name && in_own_class(method))
        {
            defined(name, &in_own_class)
        } else {
            defined(name, &|_| true)
        }
    };
    // What `super().name()` in a method of `class` runs.
    let above = |method: &PythonOwner, name: &str| {
        let bases = method.class_facts.ancestors.as_deref()?;
        defined(name, &|other| {
            bases
                .iter()
                .any(|ancestor| ancestor == owner_class_name(other))
        })
    };
    if !resolved(&owner.name).is_some_and(|method| std::ptr::eq(method, owner)) {
        return None;
    }
    let mut reached: Vec<&PythonOwner> = vec![owner];
    let mut frontier = reached.clone();
    for _ in 0..MAX_SAME_CLASS_CALL_DEPTH {
        let hop: Vec<&PythonOwner> = family
            .iter()
            .copied()
            .filter(|method| {
                let leads = |target: Option<&PythonOwner>| {
                    target.is_some_and(|target| {
                        frontier.iter().any(|seen| std::ptr::eq(*seen, target))
                    })
                };
                !reached.iter().any(|seen| std::ptr::eq(*seen, *method))
                    && !NON_CALLER_DUNDERS.contains(&method.name.as_str())
                    && (method
                        .same_class_callees
                        .iter()
                        .any(|callee| leads(resolved(callee)))
                        || method
                            .class_facts
                            .super_callees
                            .iter()
                            .any(|callee| leads(above(method, callee))))
            })
            .collect();
        if hop.is_empty() {
            break;
        }
        reached.extend(&hop);
        frontier = hop;
    }
    let callers = reached
        .into_iter()
        .skip(1)
        // An overridden method runs only through `super()`: it is a step, not
        // a method the test can call on the instance.
        .filter(|method| resolved(&method.name).is_some_and(|run| std::ptr::eq(run, *method)))
        .filter(|method| !known.iter().any(|seen| std::ptr::eq(*seen, *method)))
        .map(|method| in_class(method, class_path, ancestors))
        .collect();
    Some(callers)
}

/// Whether a test that relates to a same-class caller of `owner` keeps that
/// reach (#18332 review): it references the owner's class through an import
/// of the owner's module, names no other class that defines a method of the
/// owner's name (a subclass or namesake whose method the call may run
/// instead), and does not patch the owner's name.
///
/// A same-class caller other than a dunder must also be called on a receiver
/// bound to the owner's class (`Parser(...).parse(`, `p = Parser(...)` then
/// `p.parse(`, `Parser.parse(`, or a setup/fixture instance; RIPR-SPEC-0201
/// item 3, #18375 review): an independent reference to the class beside
/// `Other().parse()` does not reach the owner. A dunder caller keeps the
/// receiver binding its own protocol or construction relation established.
/// An unknown caller name relates nothing.
pub(super) fn test_keeps_same_class_reach(
    test: &PythonTest,
    caller: &str,
    owner: &PythonOwner,
    owners: &[PythonOwner],
    inherited: &[PythonOwner],
) -> bool {
    test_references_owner_class(test, owner, &owner.class_path)
        && route_is_kept(test, caller, owner, owners, inherited)
}

/// Whether `test` calls the method `entry` on an instance of its class, or on
/// the class, and replaces nothing on the way (#23362). Unlike
/// [`test_keeps_same_class_reach`], a fixture or setup instance of the class
/// counts although the body does not name the class.
pub(super) fn test_calls_method_entry(
    test: &PythonTest,
    entry: &PythonOwner,
    owners: &[PythonOwner],
) -> bool {
    (test_references_owner_class(test, entry, &entry.class_path)
        || !instance_bound_receivers(test, entry, &entry.class_path, &entry.name).is_empty())
        && route_is_kept(test, &entry.qualified_name, entry, owners, &[])
}

/// The checks of [`test_keeps_same_class_reach`] past the reference to the
/// class.
fn route_is_kept(
    test: &PythonTest,
    caller: &str,
    owner: &PythonOwner,
    owners: &[PythonOwner],
    inherited: &[PythonOwner],
) -> bool {
    let Some(caller) = owners
        .iter()
        .find(|candidate| {
            candidate.file == owner.file
                && candidate.class_path == owner.class_path
                && candidate.qualified_name == caller
        })
        .or_else(|| {
            inherited
                .iter()
                .find(|candidate| candidate.qualified_name == caller)
        })
    else {
        return false;
    };
    if !is_dunder(&caller.name) && !calls_caller_on_class_bound_receiver(test, owner, caller) {
        return false;
    }
    let body = test.body_text.as_str();
    // `__post_init__` is a constructor hook only of a generated dataclass
    // initializer; a plain class never dispatches it, so only an explicit
    // mention of it in the test keeps the reach (#18946 review).
    if caller.name == "__post_init__" && !contains_word(body, "__post_init__") {
        return false;
    }
    if chain_may_be_replaced(test, owner, caller, owners, inherited) {
        return false;
    }
    // A `@mock.patch.object(Class, "name")` decorator is kept apart from the
    // body text, and only by name, so any patch decorator withholds the reach.
    if test
        .decorators
        .iter()
        .any(|decorator| decorator.contains("patch"))
    {
        return false;
    }
    !owners.iter().any(|other| {
        is_method(other)
            && other.name == owner.name
            // The owner itself, also as a subclass has it.
            && !(other.file == owner.file
                && (other.class_path == owner.class_path || other.start_line == owner.start_line))
            && other
                .class_path
                .rsplit('.')
                .next()
                .is_some_and(|class| !class.is_empty() && contains_word(body, class))
    })
}

/// Whether the test may replace the owner or a same-class method on the call
/// route to it (#18946 review). The owner and every intermediate caller use
/// the full replacement guard; the entry caller, which the test names to call
/// it, is withheld only by a parsed replacement, or a patch helper that names
/// it as a quoted target (`"show"`, `"pkg.Gauge.show"`). A `patch` helper
/// imported under another name (`from unittest.mock import patch as swap`)
/// leaves no writer spelling in the body, so such an import withholds when the
/// body names a route method at all.
pub(super) fn chain_may_be_replaced(
    test: &PythonTest,
    owner: &PythonOwner,
    entry: &PythonOwner,
    owners: &[PythonOwner],
    inherited: &[PythonOwner],
) -> bool {
    let body = test.body_text.as_str();
    let aliased_patch_import = test
        .imports
        .iter()
        .any(|import| is_mocking_import(import) && !spells_its_patches(import));
    let route_replaced = |name: &str| {
        replaces_owner_name(body, name) || (aliased_patch_import && contains_word(body, name))
    };
    if route_replaced(&owner.name) {
        return true;
    }
    // A patch writer aimed at the owner's class may replace any route method,
    // and its name may be one ripr cannot read (`patch.object(Gauge, name)`,
    // `setattr(Gauge, "_" + "x", ...)`, `vars(Gauge)[...]`), so any such
    // writer withholds the reach, readable name or not (#18946 review).
    if (aliased_patch_import || has_patch_writer(body))
        && writes_into_class(body, owner_class_name(owner))
    {
        return true;
    }
    if same_class_method_callers(owner, owners)
        .into_iter()
        .chain(inherited)
        .any(|method| method.name != entry.name && route_replaced(&method.name))
    {
        return true;
    }
    if (aliased_patch_import
        || ["patch", "setattr", "monkeypatch"]
            .iter()
            .any(|w| body.contains(w)))
        && names_quoted_target(body, &entry.name)
    {
        return true;
    }
    parsed_replaces_name(body, &entry.name)
}

/// Whether the class that defines `method` may descend from `class`.
fn may_descend_from_class(method: &PythonOwner, class: &str) -> bool {
    owner_class_name(method) == class
        || method
            .class_facts
            .ancestors
            .as_ref()
            .is_none_or(|ancestors| ancestors.iter().any(|ancestor| ancestor == class))
}

fn owner_class_name(owner: &PythonOwner) -> &str {
    owner.class_path.rsplit('.').next().unwrap_or_default()
}

fn is_mocking_import(import: &PythonImport) -> bool {
    [&import.imported, &import.alias, &import.source_module]
        .iter()
        .any(|name| {
            let lower = name.to_ascii_lowercase();
            lower.contains("patch") || lower.contains("mock")
        })
}

/// Whether a use of this mocking import that replaces something must spell
/// `patch` in the test body, where the readers of the body see it: the module
/// `unittest.mock` (`mock.patch(...)`, `m.patch(...)`), `patch` under its own
/// name, and the stand-in classes, which replace nothing by themselves
/// (#21329).
fn spells_its_patches(import: &PythonImport) -> bool {
    match (import.source_module.as_str(), import.imported.as_str()) {
        ("", "unittest.mock" | "mock") | ("unittest", "mock") => true,
        ("unittest.mock" | "mock", "patch") => import.alias == "patch",
        ("unittest.mock" | "mock", name) => matches!(
            name,
            "ANY"
                | "AsyncMock"
                | "DEFAULT"
                | "MagicMock"
                | "Mock"
                | "NonCallableMock"
                | "PropertyMock"
                | "call"
                | "sentinel"
        ),
        _ => false,
    }
}

fn has_patch_writer(body: &str) -> bool {
    [
        "patch",
        "setattr",
        "monkeypatch",
        "mocker",
        "vars(",
        "__dict__",
    ]
    .iter()
    .any(|writer| body.contains(writer))
}

/// Whether `body` (whitespace ignored) passes the class itself to a writer or
/// names it inside a dotted patch-target string.
fn writes_into_class(body: &str, class: &str) -> bool {
    if class.is_empty() {
        return false;
    }
    let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    [
        format!("object({class},"),
        format!("setattr({class},"),
        format!("vars({class})"),
        format!("{class}.__dict__"),
        format!("\"{class}."),
        format!("'{class}."),
        format!(".{class}."),
        // Module-qualified class arguments: `patch.object(pkg.Gauge, n)`,
        // `setattr(mod.Gauge, n, v)`, `vars(mod.Gauge)`.
        format!(".{class},"),
        format!(".{class})"),
    ]
    .iter()
    .any(|pattern| compact.contains(pattern.as_str()))
}

/// Whether `body` holds `name` as a quoted patch target: `"name"`, `'name'`,
/// or the last segment of a dotted string (`"pkg.Gauge.name"`).
fn names_quoted_target(body: &str, name: &str) -> bool {
    ["\"", "'"].iter().any(|quote| {
        body.contains(&format!("{quote}{name}{quote}")) || body.contains(&format!(".{name}{quote}"))
    })
}

/// Whether the test calls `caller` on a receiver bound to the owner's class:
/// the class as the test imports it (`Parser.parse(`), an inline construction
/// (`Parser(...).parse(`), a local whose every binding is a construction of
/// the class, or a setup-hook or literal fixture instance the body does not
/// rebind. The calls are read from the parsed body, so one split across lines
/// counts, and so does any other binding of the receiver, which then may hold
/// another object at the call (#18340 review): a parameter, a walrus, `for`,
/// comprehension, `with` or `except` target, an import, a nested `def`,
/// `class` or parameter, or a `case` capture.
fn calls_caller_on_class_bound_receiver(
    test: &PythonTest,
    owner: &PythonOwner,
    caller: &PythonOwner,
) -> bool {
    calls_caller_on_class_bound_receiver_scoped(test, owner, caller, None)
}

/// Like [`calls_caller_on_class_bound_receiver`], but reuses a parsed test body
/// when the caller already read it for other nested-class entries (#21965).
pub(in super::super) fn calls_caller_on_class_bound_receiver_scoped(
    test: &PythonTest,
    owner: &PythonOwner,
    caller: &PythonOwner,
    scope: Option<&(Vec<String>, Vec<Stmt>)>,
) -> bool {
    let class = owner.class_path.as_str();
    let parsed_scope;
    let scope_ref: &(Vec<String>, Vec<Stmt>) = match scope {
        Some(pair) => pair,
        None => {
            let Some(parsed) =
                super::super::sink_alignment::parse_test_function_scope(&test.body_text)
            else {
                return false;
            };
            parsed_scope = parsed;
            &parsed_scope
        }
    };
    let (parameters, statements) = scope_ref;
    let is_parameter = |name: &str| parameters.iter().any(|parameter| parameter == name);
    let mut spellings = owner_class_locals(test, caller, class);
    spellings.retain(|spelling| {
        let root = spelling.split('.').next().unwrap_or_default();
        let bindings = NameBindings::read(statements, root, &[]);
        !is_parameter(root) && !bindings.other
    });
    let held = instance_bound_receivers(test, caller, class, &caller.name);
    if held.iter().any(|receiver| {
        let bindings = NameBindings::read(statements, receiver, &spellings);
        !bindings.other && !bindings.imported
    }) {
        return true;
    }
    if spellings.is_empty() {
        return false;
    }
    let mut reached = false;
    visit_exprs_in_statements(statements, &mut |expr| {
        if reached {
            return;
        }
        if let Expr::Call(call) = expr
            && let Expr::Attribute(attribute) = &*call.func
            && attribute.attr.as_str() == caller.name
        {
            let receiver = &*attribute.value;
            reached = constructs_class(receiver, &spellings)
                || dotted_name(receiver).is_some_and(|name| spellings.contains(&name))
                || matches!(receiver, Expr::Name(name) if {
                    let bindings = NameBindings::read(statements, name.id.as_str(), &spellings);
                    !is_parameter(name.id.as_str())
                        && bindings.constructed
                        && !bindings.other
                        && !bindings.imported
                });
        }
    });
    reached
}

/// How the test body binds one name, nested scopes included.
#[derive(Default)]
struct NameBindings {
    /// Bound to a construction of the class.
    constructed: bool,
    /// Bound by an import in the body.
    imported: bool,
    /// Bound to anything else.
    other: bool,
}

impl NameBindings {
    fn read(statements: &[Stmt], name: &str, spellings: &[String]) -> Self {
        let mut found = Self::default();
        visit_statements(statements, &mut |statement| {
            found.read_statement(statement, name, spellings);
        });
        visit_exprs_in_statements(statements, &mut |expr| match expr {
            Expr::NamedExpr(named) => found.target(
                &named.target,
                name,
                constructs_class(&named.value, spellings),
            ),
            Expr::Lambda(lambda) => found.parameters(&lambda.args, name),
            Expr::ListComp(comp) => found.generators(&comp.generators, name),
            Expr::SetComp(comp) => found.generators(&comp.generators, name),
            Expr::DictComp(comp) => found.generators(&comp.generators, name),
            Expr::GeneratorExp(comp) => found.generators(&comp.generators, name),
            _ => {}
        });
        found
    }

    fn read_statement(&mut self, statement: &Stmt, name: &str, spellings: &[String]) {
        match statement {
            Stmt::Assign(assign) => {
                let constructs = constructs_class(&assign.value, spellings);
                for target in &assign.targets {
                    self.target(target, name, constructs);
                }
            }
            // `parser: Parser` alone declares and binds nothing.
            Stmt::AnnAssign(assign) => {
                if let Some(value) = assign.value.as_deref() {
                    self.target(&assign.target, name, constructs_class(value, spellings));
                }
            }
            Stmt::AugAssign(assign) => self.target(&assign.target, name, false),
            Stmt::For(stmt) => self.target(&stmt.target, name, false),
            Stmt::AsyncFor(stmt) => self.target(&stmt.target, name, false),
            Stmt::With(stmt) => self.with_items(&stmt.items, name),
            Stmt::AsyncWith(stmt) => self.with_items(&stmt.items, name),
            Stmt::Try(stmt) => self.handlers(&stmt.handlers, name),
            Stmt::TryStar(stmt) => self.handlers(&stmt.handlers, name),
            Stmt::Match(stmt) => {
                self.other |= stmt.cases.iter().any(|case| {
                    super::super::sink_alignment::pattern_binds_name(&case.pattern, name)
                });
            }
            Stmt::Import(import) => {
                self.imported |= import.names.iter().any(|alias| match &alias.asname {
                    Some(asname) => asname.as_str() == name,
                    None => alias.name.split('.').next() == Some(name),
                });
            }
            Stmt::ImportFrom(import) => {
                self.imported |= import
                    .names
                    .iter()
                    .any(|alias| alias.asname.as_ref().unwrap_or(&alias.name).as_str() == name);
            }
            Stmt::Global(global) => {
                self.other |= global.names.iter().any(|global| global.as_str() == name);
            }
            Stmt::FunctionDef(function) => {
                self.other |= function.name.as_str() == name;
                self.parameters(&function.args, name);
            }
            Stmt::AsyncFunctionDef(function) => {
                self.other |= function.name.as_str() == name;
                self.parameters(&function.args, name);
            }
            Stmt::ClassDef(class) => self.other |= class.name.as_str() == name,
            _ => {}
        }
    }

    /// An assignment-form target. A name inside a tuple, list or starred
    /// target receives an element ripr does not pair with its value.
    fn target(&mut self, target: &Expr, name: &str, constructs: bool) {
        match target {
            Expr::Name(bound) if bound.id.as_str() == name => {
                self.constructed |= constructs;
                self.other |= !constructs;
            }
            Expr::Tuple(tuple) => {
                for element in &tuple.elts {
                    self.target(element, name, false);
                }
            }
            Expr::List(list) => {
                for element in &list.elts {
                    self.target(element, name, false);
                }
            }
            Expr::Starred(starred) => self.target(&starred.value, name, false),
            _ => {}
        }
    }

    /// `with Parser() as p` binds what `Parser.__enter__` returns, which need
    /// not be the constructed instance.
    fn with_items(&mut self, items: &[ast::WithItem], name: &str) {
        for item in items {
            if let Some(target) = item.optional_vars.as_deref() {
                self.target(target, name, false);
            }
        }
    }

    fn handlers(&mut self, handlers: &[ast::ExceptHandler], name: &str) {
        self.other |= handlers.iter().any(|handler| {
            let ast::ExceptHandler::ExceptHandler(handler) = handler;
            handler
                .name
                .as_ref()
                .is_some_and(|bound| bound.as_str() == name)
        });
    }

    fn generators(&mut self, generators: &[ast::Comprehension], name: &str) {
        for generator in generators {
            self.target(&generator.target, name, false);
        }
    }

    fn parameters(&mut self, args: &ast::Arguments, name: &str) {
        self.other |= super::arguments_name_parameter(args, name);
    }
}

/// Whether `expr` is `Class(...)` for one of the class's `spellings`, directly
/// or through a walrus (`(p := Parser("a"))`).
fn constructs_class(expr: &Expr, spellings: &[String]) -> bool {
    match expr {
        Expr::Call(call) => dotted_name(&call.func).is_some_and(|name| spellings.contains(&name)),
        Expr::NamedExpr(named) => constructs_class(&named.value, spellings),
        _ => false,
    }
}

/// `a.b.c` for a name or an attribute chain on a name.
fn dotted_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => {
            dotted_name(&attribute.value).map(|base| format!("{base}.{}", attribute.attr))
        }
        _ => None,
    }
}

/// Whether the test body may replace the owner's method: a patch helper or
/// `setattr`/`delattr` with the name in the body, an assignment, annotated
/// assignment, augmented assignment, `for`/`with` target or `del` of
/// `<anything>.<name>` (through tuple and list targets), or its own `def
/// <name>` (a subclass defined in the test that overrides the method). A body
/// that does not parse reads as replacing it (#18375 review).
fn replaces_owner_name(body: &str, name: &str) -> bool {
    if !contains_word(body, name) {
        return false;
    }
    if ["patch", "setattr", "delattr", "monkeypatch"]
        .iter()
        .any(|writer| body.contains(writer))
    {
        return true;
    }
    parsed_replaces_name(body, name)
}

/// The parsed half of [`replaces_owner_name`]: a `def <name>` or an
/// assignment-form target of `<anything>.<name>`; an unparsable body counts as
/// replacing it when it names the method.
fn parsed_replaces_name(body: &str, name: &str) -> bool {
    if !contains_word(body, name) {
        return false;
    }
    if body.contains(&format!("def {name}(")) {
        return true;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<same-class-reach>"), body) else {
        return true;
    };
    let mut replaced = false;
    visit_statements(&module.body, &mut |statement| {
        replaced = replaced
            || match statement {
                Stmt::Assign(assign) => assign
                    .targets
                    .iter()
                    .any(|target| targets_attribute(target, name)),
                Stmt::AnnAssign(assign) => targets_attribute(&assign.target, name),
                Stmt::AugAssign(assign) => targets_attribute(&assign.target, name),
                Stmt::Delete(delete) => delete
                    .targets
                    .iter()
                    .any(|target| targets_attribute(target, name)),
                Stmt::For(stmt) => targets_attribute(&stmt.target, name),
                Stmt::AsyncFor(stmt) => targets_attribute(&stmt.target, name),
                Stmt::With(stmt) => stmt.items.iter().any(|item| {
                    item.optional_vars
                        .as_deref()
                        .is_some_and(|target| targets_attribute(target, name))
                }),
                Stmt::AsyncWith(stmt) => stmt.items.iter().any(|item| {
                    item.optional_vars
                        .as_deref()
                        .is_some_and(|target| targets_attribute(target, name))
                }),
                Stmt::FunctionDef(function) => function.name.as_str() == name,
                Stmt::AsyncFunctionDef(function) => function.name.as_str() == name,
                _ => false,
            };
    });
    replaced
}

/// Whether an assignment target writes `<anything>.<name>`, through tuple,
/// list and starred targets.
fn targets_attribute(target: &Expr, name: &str) -> bool {
    match target {
        Expr::Attribute(attribute) => attribute.attr.as_str() == name,
        Expr::Tuple(tuple) => tuple.elts.iter().any(|elt| targets_attribute(elt, name)),
        Expr::List(list) => list.elts.iter().any(|elt| targets_attribute(elt, name)),
        Expr::Starred(starred) => targets_attribute(&starred.value, name),
        _ => false,
    }
}

fn contains_word(text: &str, word: &str) -> bool {
    let ident = |c: char| crate::analysis::is_name_letter(c) || c == '_';
    text.match_indices(word).any(|(idx, _)| {
        !text[..idx].chars().next_back().is_some_and(ident)
            && !text[idx + word.len()..].chars().next().is_some_and(ident)
    })
}

pub(super) fn is_method(owner: &PythonOwner) -> bool {
    matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    )
}

pub(super) fn is_dunder(name: &str) -> bool {
    name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

#[cfg(test)]
mod tests;
