//! Statically certain operator and `with` entries of a dunder owner (#9421).
//!
//! A dunder method runs through syntax, not a call the adapter can read by
//! name: `Money(5) + Money(7)` runs `Money.__add__`, `with Recorder() as rec`
//! runs `Recorder.__enter__` and `__exit__`. The syntax binds to the owner only
//! when both the receiver's class and the operator are certain:
//!
//! - the receiver is built in the test from the owner's own class, inline
//!   (`Money(5)`) or through a local bound once to such a construction, so no
//!   subclass can override the method;
//! - the operator maps to exactly the owner dunder: the receiver is the left
//!   operand (a right operand runs the reflected method), the other operand is
//!   a literal or another instance of the same class (a foreign or subclass
//!   operand may take priority), and a `!=` runs `__eq__` only when the class
//!   defines no `__ne__`;
//! - the operands are atoms, so the operator is not a part of a larger
//!   expression whose receiver the text does not name.
//!
//! Anything else keeps the `dunder_protocol` relation, which abstains.

use super::{
    PythonOwner, PythonTest, assignment_count, binding_target_for_construction,
    binds_in_target_list, bracket_depth_at, construction_is_whole_value, dunder_method_class,
    is_python_identifier_char, keyword_or_operator_binds_text, oracle_operand_depth,
    owner_class_locals, python_callee_start_has_boundary, python_text_hides_code, text_binds_name,
};
use crate::domain::OwnerKind;
use std::collections::HashMap;
use std::sync::Arc;

/// Class-level facts the entry binding reads, filled once per workspace.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::analysis::language::python) struct PythonClassFacts {
    /// Sole observing source after the truthiness-only physical isolation audit.
    /// Unknown/default contexts cannot provide the new integer truthiness credit.
    pub(in crate::analysis::language::python) truthiness_observer: Option<std::path::PathBuf>,
    /// Every method name defined in the owner's class body, shared by every
    /// method of the class: a copy per method made the pass quadratic in
    /// class size in memory (pandas `DataFrame`, #10914).
    pub(in crate::analysis::language::python) methods: std::sync::Arc<Vec<String>>,
    /// Whether the class's `__enter__` is a bare `return self`.
    pub(in crate::analysis::language::python) enter_returns_self: bool,
    /// For a method of a class nested in a class: the enclosing class's
    /// methods that reach it (`Spec.__init__` for `Spec.Parser.parse`,
    /// #20581). Reach only; empty when unknown.
    #[serde(default)]
    pub(in crate::analysis::language::python) nested_class_entries:
        Vec<super::super::same_class_callees::nested_class::NestedClassEntry>,
    /// The class has no decorators, metaclass or other class keywords, a body
    /// of only methods and plain attributes (no dunder assigned or defined
    /// conditionally), and is the only definition of its path in the file.
    /// Anything else may run a regenerated or replaced method. Set at
    /// extraction; `false` when unknown.
    pub(in crate::analysis::language::python) plain: bool,
    /// For a method: another branch of the class body's `if` or `try` blocks
    /// defines it too, so a test that calls it may run the other version
    /// (`conditional_methods.rs`, #21803). Set at extraction.
    #[serde(default)]
    pub(in crate::analysis::language::python) other_branch_defines: bool,
    /// For a method: a later statement of the class body always replaces it
    /// (`dump = alt`, a second `def dump`), so no call by name runs it. Set at
    /// extraction.
    #[serde(default)]
    pub(in crate::analysis::language::python) replaced_in_class: bool,
    /// For a method: the class body may skip its `def`, so a call may raise
    /// instead of running it. Set at extraction.
    #[serde(default)]
    pub(in crate::analysis::language::python) definition_may_be_skipped: bool,
    /// For a method the class body may skip: a base class, `__getattr__`, a
    /// class decorator or an assignment may supply the name instead. Set at
    /// extraction.
    #[serde(default)]
    pub(in crate::analysis::language::python) another_source_may_supply: bool,
    /// The class lists no base class. A base may define `__ne__`.
    pub(in crate::analysis::language::python) no_bases: bool,
    /// Every class name the class's bases lead to, as far as its file shows
    /// (`file_class_ancestry.rs`, #21250). `None` when a base cannot be read, or when
    /// unknown: the class may then descend from any class.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::analysis::language::python) ancestors: Option<Arc<Vec<String>>>,
    /// For a method owner: the classes of its file that descend from its
    /// class, each with its own [`Self::ancestors`]. One whose bases cannot be
    /// read is left out. Read only for reach.
    #[serde(default)]
    pub(in crate::analysis::language::python) descendants:
        Arc<Vec<super::super::file_class_ancestry::Descendant>>,
    /// Method names the body calls as `super().name(...)` (#21252), sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(in crate::analysis::language::python) super_callees: Vec<String>,
    /// Trimmed text of the single-line expression statements written directly
    /// in this method's body (not nested under a guard). Set at extraction.
    pub(in crate::analysis::language::python) direct_statements: Vec<String>,
    /// For a function whose body is only an optional docstring and one return:
    /// the bare class name constructed by that return expression. `None` for
    /// every other return shape, which keeps factory discovery fail-closed.
    #[serde(default)]
    pub(in crate::analysis::language::python) direct_class_return: Option<String>,
    /// For a class-body function: it is a plain `@classmethod` whose every
    /// `return` is `cls(...)`, so calling it on the class hands back an
    /// instance of that class (#17883). Set at extraction; `false` when
    /// unknown.
    #[serde(default)]
    pub(in crate::analysis::language::python) constructs_own_class: bool,
    /// [`Self::constructs_own_class`] and the body's last statement is a
    /// `return`, so no path runs off the end and hands back `None`. Only the
    /// repair-placement receiver reader asks for it (#18811); the exposure
    /// credit of #17883 keeps the weaker fact. Set at extraction.
    #[serde(default)]
    pub(in crate::analysis::language::python) constructs_own_class_on_every_path: bool,
    /// For a plain module-level function: the one bare class name every
    /// `return` of its own scope constructs directly, with a final `return`
    /// statement (#18216). `None` for every other shape. Set at extraction.
    #[serde(default)]
    pub(in crate::analysis::language::python) returns_only_class: Option<String>,
    /// For a method of a top-level class: the undecorated module-level
    /// functions of the same file that are the file's only binding of their
    /// name and return only that class ([`Self::returns_only_class`]),
    /// shared by every method of the class (#18216). Empty when unknown.
    #[serde(default)]
    pub(in crate::analysis::language::python) module_factories: std::sync::Arc<Vec<String>>,
    /// The [`Self::constructs_own_class`] methods of the owner's class,
    /// shared by every method of the class. Empty when unknown.
    #[serde(default)]
    pub(in crate::analysis::language::python) instance_factories: std::sync::Arc<Vec<String>>,
    /// The [`Self::instance_factories`] whose every path returns `cls(...)`
    /// ([`Self::constructs_own_class_on_every_path`]), defined once. Read only
    /// by the repair-placement receiver reader (#18811). Empty when unknown.
    #[serde(default)]
    pub(in crate::analysis::language::python) total_instance_factories: std::sync::Arc<Vec<String>>,
    /// For a module-level function owner: the module-scope names bound once to
    /// a call result and never rebound, objects the function can mutate
    /// through an attribute write. Filled after extraction; empty when unknown.
    pub(in crate::analysis::language::python) module_objects: Arc<Vec<String>>,
    /// For a function owner: the module-scope names of its file that may not
    /// hold their single binding (`*` when the module's bindings cannot be
    /// enumerated), so an imported name it spells may be rebound at module
    /// level (`is_adult = lambda ...` after the import, #14150). Filled after
    /// extraction like [`Self::module_objects`]; empty when unknown.
    #[serde(default)]
    pub(in crate::analysis::language::python) module_rebound_names: Arc<Vec<String>>,
    /// When [`Self::module_rebound_names`] is `*`: the names the module still
    /// shows bound again (#21238). Read only for reach.
    #[serde(default)]
    pub(in crate::analysis::language::python) opaque_module_rebound_names: Arc<Vec<String>>,
    /// For a top-level function owner: a statement written directly in its
    /// module body, after the `def`, calls it by bare name, so importing the
    /// module runs it (#18964). `false` when unknown, which withholds the
    /// import-time caller relation.
    #[serde(default)]
    pub(in crate::analysis::language::python) import_time_called: bool,
    /// For a function or method of a top-level class: the methods of its own
    /// module's classes (`Flags.is_`) it calls through an attribute of a
    /// typed receiver (`out.flags.is_(...)`, #19633). Reach only; empty when
    /// unknown.
    #[serde(default)]
    pub(in crate::analysis::language::python) receiver_method_callees: Vec<String>,
    /// The unique module function passed to a literal attribute store.
    /// Only the value-reference limitation reads this, never a credit gate.
    #[serde(default)]
    pub(in crate::analysis::language::python) literal_setattr_callback: bool,
    /// For a module-level function: whether code in its file reads an
    /// attribute of its name (`Encoder().encode` beside `def encode`), so a
    /// call of the function may run a method of that name (#22526).
    #[serde(default)]
    pub(in crate::analysis::language::python) name_read_as_attribute: bool,
    /// For a function owner: the names its own body binds (parameters, locals,
    /// walrus targets). None when unknown, which keeps every consumer closed.
    pub(in crate::analysis::language::python) bound_names: Option<Vec<String>>,
    /// For a non-dunder method: the protocol dunder methods of the same class
    /// (constructor and finalizer dunders excluded; at most
    /// [`MAX_DUNDER_ENTRIES`]) from which a `self.` / `cls.` call path of at
    /// most [`MAX_DUNDER_CALL_DEPTH`] hops reaches it (`cache[key] = v` runs
    /// `__setitem__`, which calls `self.getsizeof(value)`; #13776). Empty when
    /// unknown, which keeps every consumer closed.
    #[serde(default)]
    pub(in crate::analysis::language::python) dunder_entries: Vec<String>,
    /// For a method: the other names its class body binds it to
    /// (`__iand__ = keep`, `second_name`, #23462).
    #[serde(default)]
    pub(in crate::analysis::language::python) second_names: Vec<String>,
    /// A workspace module in this owner's import closure replaces the
    /// method under a run-time name or through a class alias, so a test
    /// that constructs the class cannot observe the changed method
    /// (`bool_oracle::method`, #19982). Filled after extraction; `false`
    /// when unknown, which keeps the repair card.
    #[serde(default)]
    pub(in crate::analysis::language::python) repair_blocked_by_runtime_rewrite: bool,
    /// For a method of a changed file: the production line that calls a method
    /// of its name on a value of unknown class (`handed_object`, #23478).
    /// Filled per run.
    #[serde(skip)]
    pub(in crate::analysis::language::python) called_on_a_value: Option<String>,
    /// For a method owner in a changed file: its method, its class export or
    /// a dunder is replaced by an attribute write, or may be by a dynamic
    /// writer, in its own module or a package `__init__.py` above it
    /// (`bool_oracle::mark_replaced_method_owners`, #19942). Filled per run
    /// and never stored; `false` when unknown, and read only to withhold a
    /// repair target.
    #[serde(skip)]
    pub(in crate::analysis::language::python) replaced_at_import: bool,
    /// For a function of a changed file whose docstring has an example that
    /// calls it: the project file that starts doctests in a way rule 26 does
    /// not read (`doctest_tests::elsewhere`, #23468). Filled per run.
    #[serde(skip)]
    pub(in crate::analysis::language::python) doctests_started_by: Option<String>,
}

/// Most `self.` hops followed from a dunder method to a helper.
const MAX_DUNDER_CALL_DEPTH: usize = 5;
/// Most reaching dunders recorded per helper.
const MAX_DUNDER_ENTRIES: usize = 8;

/// Dunders that run on construction, class creation or finalization, never as
/// a protocol a test exercises on an instance. They start no search: a helper
/// called from `__init__` keeps its pre-#13776 reading, so constructing the
/// class alone never relates it (RIPR-SPEC-0201).
const NON_ENTRY_DUNDERS: [&str; 5] = [
    "__init__",
    "__new__",
    "__post_init__",
    "__init_subclass__",
    "__del__",
];

/// Dunder methods of a class that reach each non-dunder method through
/// same-class calls, keyed by (file, class) then method name. Forward search
/// from each dunder, so the cost is dunders x class edges, not methods x edges.
fn dunder_entries_by_method(
    owners: &[PythonOwner],
) -> HashMap<(std::path::PathBuf, String), HashMap<String, Vec<String>>> {
    type ClassKey<'o> = (&'o std::path::Path, &'o str);
    let mut edges: HashMap<ClassKey<'_>, HashMap<&str, Vec<&str>>> = HashMap::new();
    let mut dunders: HashMap<ClassKey<'_>, Vec<&str>> = HashMap::new();
    for owner in owners {
        if owner.class_path.is_empty()
            || !matches!(
                owner.owner_kind,
                Some(OwnerKind::Method | OwnerKind::ClassMethod)
            )
        {
            continue;
        }
        let key = (owner.file.as_path(), owner.class_path.as_str());
        let callees = edges
            .entry(key)
            .or_default()
            .entry(&owner.name)
            .or_default();
        callees.extend(owner.same_class_callees.iter().map(String::as_str));
        if super::is_dunder_name(&owner.name) && !NON_ENTRY_DUNDERS.contains(&owner.name.as_str()) {
            let names = dunders.entry(key).or_default();
            if !names.contains(&owner.name.as_str()) {
                names.push(&owner.name);
            }
        }
    }
    let mut reached: HashMap<(std::path::PathBuf, String), HashMap<String, Vec<String>>> =
        HashMap::new();
    for (key, names) in dunders {
        let Some(graph) = edges.get(&key) else {
            continue;
        };
        for dunder in names {
            let mut seen: std::collections::HashSet<&str> =
                std::collections::HashSet::from([dunder]);
            let mut frontier = vec![dunder];
            for _ in 0..MAX_DUNDER_CALL_DEPTH {
                let mut next = Vec::new();
                for caller in frontier {
                    for callee in graph.get(caller).into_iter().flatten() {
                        if !seen.insert(callee) {
                            continue;
                        }
                        next.push(*callee);
                        if super::is_dunder_name(callee) || !graph.contains_key(callee) {
                            continue;
                        }
                        let entries = reached
                            .entry((key.0.to_path_buf(), key.1.to_string()))
                            .or_default()
                            .entry((*callee).to_string())
                            .or_default();
                        if entries.len() < MAX_DUNDER_ENTRIES
                            && !entries.iter().any(|d| d == dunder)
                        {
                            entries.push(dunder.to_string());
                        }
                    }
                }
                if next.is_empty() {
                    break;
                }
                frontier = next;
            }
        }
    }
    reached
}

/// One class's method names, shared by its methods, whether `__enter__`
/// returns `self`, and its alternate constructors.
type SharedClassMethods = (
    std::sync::Arc<Vec<String>>,
    bool,
    std::sync::Arc<Vec<String>>,
    std::sync::Arc<Vec<String>>,
);

/// [`SharedClassMethods`] while a class's methods are still being collected.
type ClassMethodFacts = (Vec<String>, bool, Vec<String>, Vec<String>);

/// Fills [`PythonClassFacts`] on each method owner from the owners that share
/// its file and class.
pub(in crate::analysis::language::python) fn apply_class_facts(owners: &mut [PythonOwner]) {
    // Keyed by (file, class): a linear search per owner made this pass
    // methods x classes on large workspaces (#10735).
    let mut grouped: HashMap<(&std::path::Path, &str), ClassMethodFacts> = HashMap::new();
    for owner in owners.iter() {
        if owner.class_path.is_empty()
            || !matches!(
                owner.owner_kind,
                Some(OwnerKind::Method | OwnerKind::ClassMethod)
            )
        {
            continue;
        }
        let (methods, enter_returns_self, factories, totals) = grouped
            .entry((owner.file.as_path(), owner.class_path.as_str()))
            .or_default();
        // A name the class body defines twice keeps only its last
        // definition, which this pass cannot order: no factory then.
        if methods.contains(&owner.name) {
            factories.retain(|factory| factory != &owner.name);
            totals.retain(|factory| factory != &owner.name);
        } else {
            methods.push(owner.name.clone());
            if owner.class_facts.constructs_own_class {
                factories.push(owner.name.clone());
            }
            if owner.class_facts.constructs_own_class_on_every_path {
                totals.push(owner.name.clone());
            }
        }
        if owner.name == "__enter__"
            && owner.decorators.is_empty()
            && owner
                .parameters
                .first()
                .is_some_and(|first| owner.term_facts.returned_parameter() == Some(&first.name))
        {
            *enter_returns_self = true;
        }
    }
    let grouped: HashMap<(std::path::PathBuf, String), SharedClassMethods> = grouped
        .into_iter()
        .map(
            |((file, class), (methods, enter_returns_self, factories, totals))| {
                (
                    (file.to_path_buf(), class.to_string()),
                    (
                        std::sync::Arc::new(methods),
                        enter_returns_self,
                        std::sync::Arc::new(factories),
                        std::sync::Arc::new(totals),
                    ),
                )
            },
        )
        .collect();
    let reached = dunder_entries_by_method(owners);
    let module_factories = module_factories_by_class(owners);
    for owner in owners.iter_mut() {
        if let Some(factories) =
            module_factories.get(&(owner.file.clone(), owner.class_path.clone()))
        {
            owner.class_facts.module_factories = std::sync::Arc::clone(factories);
        }
        if let Some((methods, enter_returns_self, factories, totals)) =
            grouped.get(&(owner.file.clone(), owner.class_path.clone()))
        {
            owner.class_facts.methods = std::sync::Arc::clone(methods);
            owner.class_facts.enter_returns_self = *enter_returns_self;
            owner.class_facts.instance_factories = std::sync::Arc::clone(factories);
            owner.class_facts.total_instance_factories = std::sync::Arc::clone(totals);
        }
        if !owner.class_path.is_empty()
            && let Some(entries) = reached
                .get(&(owner.file.clone(), owner.class_path.clone()))
                .and_then(|methods| methods.get(&owner.name))
        {
            owner.class_facts.dunder_entries = entries.clone();
        }
    }
}

/// The module-level factory functions of each top-level plain class, keyed by
/// (file, class) (#18216): an undecorated function of the same file that is
/// the file's only top-level function of its name and not rebound at module
/// scope, whose every return constructs exactly that class
/// ([`PythonClassFacts::returns_only_class`]), where the class is the file's
/// only definition of its name and is not rebound either, lists
/// no base, defines no `__new__`, and has no method whose name the file assigns as an attribute.
/// A function of another file, a decorated one, a nested one or one in a
/// conditional block binds nothing here: the receiver then stays unidentified.
fn module_factories_by_class(
    owners: &[PythonOwner],
) -> HashMap<(std::path::PathBuf, String), std::sync::Arc<Vec<String>>> {
    if owners
        .iter()
        .all(|owner| owner.class_facts.returns_only_class.is_none())
    {
        return HashMap::new();
    }
    let mut by_file: HashMap<&std::path::Path, Vec<&PythonOwner>> = HashMap::new();
    let mut by_class: HashMap<(&std::path::Path, &str), Vec<&PythonOwner>> = HashMap::new();
    for owner in owners {
        if !owner.class_path.is_empty() {
            by_class
                .entry((owner.file.as_path(), owner.class_path.as_str()))
                .or_default()
                .push(owner);
        }
        if owner.class_path.is_empty()
            && owner.owner_kind == Some(OwnerKind::Function)
            && owner.qualified_name == owner.name
        {
            by_file.entry(owner.file.as_path()).or_default().push(owner);
        }
    }
    let mut out: HashMap<(std::path::PathBuf, String), Vec<String>> = HashMap::new();
    for owner in owners {
        let Some(class) = owner.class_facts.returns_only_class.as_deref() else {
            continue;
        };
        let rebound = |name: &str| {
            owner
                .class_facts
                .module_rebound_names
                .iter()
                .any(|bound| bound == "*" || bound == name)
        };
        let siblings = by_file.get(owner.file.as_path());
        let unique = siblings
            .is_some_and(|same| same.iter().filter(|other| other.name == owner.name).count() == 1);
        // A class with its own or an inherited `__new__` can hand back another
        // object, so a class with a base has no factory here either, and an
        // attribute write of a method's name (`Version.bump = ...`) can
        // replace the method the receiver runs.
        let class_is_plain = by_class
            .get(&(owner.file.as_path(), class))
            .is_some_and(|methods| {
                methods
                    .iter()
                    .any(|method| method.class_facts.plain && method.class_facts.no_bases)
                    && methods
                        .iter()
                        .all(|method| method.name != "__new__" && !rebound(&method.name))
            });
        if owner.class_path.is_empty()
            && owner.owner_kind == Some(OwnerKind::Function)
            && owner.qualified_name == owner.name
            && owner.decorators.is_empty()
            && unique
            && class_is_plain
            && !rebound(&owner.name)
            && !rebound(class)
        {
            let entry = out
                .entry((owner.file.clone(), class.to_string()))
                .or_default();
            if !entry.contains(&owner.name) {
                entry.push(owner.name.clone());
            }
        }
    }
    out.into_iter()
        .map(|(key, names)| (key, std::sync::Arc::new(names)))
        .collect()
}

/// The Python operators that run a binary dunder on their left operand, with
/// the dunders each can run. `!=` runs `__ne__`, which defaults to inverting
/// `__eq__`.
const OPERATOR_DUNDERS: [(&str, &[&str]); 12] = [
    ("+", &["__add__"]),
    ("-", &["__sub__"]),
    ("*", &["__mul__"]),
    ("/", &["__truediv__"]),
    ("//", &["__floordiv__"]),
    ("%", &["__mod__"]),
    ("==", &["__eq__"]),
    ("!=", &["__ne__", "__eq__"]),
    ("<", &["__lt__"]),
    ("<=", &["__le__"]),
    (">", &["__gt__"]),
    (">=", &["__ge__"]),
];

fn is_comparison(operator: &str) -> bool {
    matches!(operator, "==" | "!=" | "<" | "<=" | ">" | ">=")
}

/// Locals the test binds once, as a whole value, to a construction of the
/// owner's class: `a = Money(1)`.
fn bound_instances(test: &PythonTest, owner: &PythonOwner, class: &str) -> Vec<String> {
    bound_instances_for_callables(test, &owner_class_locals(test, owner, class), false)
}

/// Instances bound once to a call of one of `callables`. `callables` may be
/// the owner class itself or a same-package factory whose imports and direct
/// class return identify that class. Every other binding and scope guard is
/// shared with ordinary direct constructions, so factory names do not weaken
/// receiver identity.
/// `factory_conversion` distinguishes a fixture's input value from an object
/// produced by a validated factory (`dur1` string to `Duration` via
/// `parse_duration`). It never relaxes the class, import, construction, or
/// single-binding checks. Direct construction always passes `false`.
fn bound_instances_for_callables(
    test: &PythonTest,
    callables: &[String],
    factory_conversion: bool,
) -> Vec<String> {
    let body = test.body_text.as_str();
    // `with rec:` reads like an annotation (`rec: int`) to the target-list
    // scan; a context-manager header binds nothing.
    let scrubbed = scrub_with_headers(body);
    let mut locals = Vec::new();
    for local in callables {
        let construct = format!("{local}(");
        for (idx, _) in body.match_indices(&construct) {
            if !python_callee_start_has_boundary(body, idx)
                || python_text_hides_code(body, idx)
                || !construction_is_whole_value(body, idx, &construct)
            {
                continue;
            }
            if let Some(var) = binding_target_for_construction(body, idx)
                && assignment_count(body, &var) == 1
                && !keyword_or_operator_binds_text(body, &var, true)
                && !binds_in_target_list(&scrubbed, &var)
                && (factory_conversion || !test.fixtures.contains(&var))
                && !is_callable_parameter(body, &var)
                && !locals.contains(&var)
            {
                locals.push(var);
            }
        }
    }
    locals
}

/// Whether `name` is a parameter of a nested `def` or a `lambda` in `body`
/// (`def check(a):`, `lambda a: ...`), which rebinds it inside that scope. A
/// header whose parameter list cannot be read on its line fails closed.
fn is_callable_parameter(body: &str, name: &str) -> bool {
    let has_word = |text: &str| {
        text.match_indices(name).any(|(idx, _)| {
            !text[..idx]
                .chars()
                .next_back()
                .is_some_and(is_python_identifier_char)
                && !text[idx + name.len()..]
                    .chars()
                    .next()
                    .is_some_and(is_python_identifier_char)
        })
    };
    body.lines().any(|line| {
        let trimmed = line.trim_start();
        let header = trimmed.strip_prefix("async ").unwrap_or(trimmed);
        if header.starts_with("def ") {
            return match (header.find('('), header.rfind(')')) {
                (Some(open), Some(close)) if close > open => has_word(&header[open..close]),
                _ => true,
            };
        }
        line.match_indices("lambda").any(|(idx, _)| {
            let rest = &line[idx + "lambda".len()..];
            has_word(rest.split(':').next().unwrap_or(rest))
        })
    })
}

/// The body with each bare `with <name>:` header rewritten to `with _:`,
/// keeping every offset.
fn scrub_with_headers(body: &str) -> String {
    body.split_inclusive('\n')
        .map(|line| {
            let bare = line
                .trim()
                .strip_prefix("with ")
                .and_then(|rest| rest.strip_suffix(':'))
                .map(str::trim)
                .filter(|name| !name.is_empty() && name.chars().all(is_python_identifier_char));
            match bare {
                Some(name) => {
                    let at = line.find(name).unwrap_or(0);
                    let mut scrubbed = line.to_string();
                    scrubbed.replace_range(at..at + name.len(), &"_".repeat(name.len()));
                    scrubbed
                }
                None => line.to_string(),
            }
        })
        .collect()
}

/// The owner class's spellings in the test that are still the imported class,
/// and its instances bound once.
fn bound_receivers(
    test: &PythonTest,
    owner: &PythonOwner,
    class: &str,
) -> (Vec<String>, Vec<String>) {
    let class_locals: Vec<String> = owner_class_locals(test, owner, class)
        .into_iter()
        .filter(|local| {
            let head = local.split('.').next().unwrap_or(local);
            !super::super::sink_alignment::function_scope_stand_in(test, head, owner)
        })
        .collect();
    if class_locals.is_empty() {
        return (class_locals, Vec::new());
    }
    (class_locals, bound_instances(test, owner, class))
}

/// Whether the operator `operator` runs the owner dunder.
fn operator_runs_owner(operator: &str, owner: &PythonOwner) -> bool {
    OPERATOR_DUNDERS
        .iter()
        .find(|(token, _)| *token == operator)
        .is_some_and(|(_, dunders)| {
            dunders.iter().any(|dunder| {
                if *dunder != owner.name || !owner.class_facts.plain {
                    return false;
                }
                // `!=` reaches `__eq__` only through the inherited
                // `object.__ne__`; a class that defines its own `__ne__` runs
                // that instead. The owner's own class facts must be filled.
                operator != "!="
                    || owner.name == "__ne__"
                    || (owner.class_facts.no_bases
                        && owner
                            .class_facts
                            .methods
                            .iter()
                            .any(|name| name == "__eq__")
                        && !owner
                            .class_facts
                            .methods
                            .iter()
                            .any(|name| name == "__ne__"))
            })
        })
}

/// Operator dispatch for the weak module-helper relation. A non-plain class
/// (such as a class with a dunder alias) does not exclude a factory-bound
/// receiver here: the row never carries an oracle. The existing strict
/// `!=`/`__eq__` fallback remains intact, including an explicit `__ne__`.
fn operator_runs_module_helper(
    operator: &str,
    owner: &PythonOwner,
    factory_receiver: bool,
) -> bool {
    if !factory_receiver || operator == "!=" {
        return operator_runs_owner(operator, owner);
    }
    OPERATOR_DUNDERS
        .iter()
        .find(|(token, _)| *token == operator)
        .is_some_and(|(_, dunders)| dunders.contains(&owner.name.as_str()))
}

/// Unclosed bracket positions before `idx`, outermost first.
fn enclosing_brackets(text: &str, idx: usize) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut stack = Vec::new();
    let mut cursor = 0usize;
    while cursor < idx.min(bytes.len()) {
        match bytes[cursor] {
            b'#' => {
                cursor += bytes[cursor..]
                    .iter()
                    .position(|&byte| byte == b'\n')
                    .unwrap_or(bytes.len() - cursor);
            }
            quote @ (b'\'' | b'"') => {
                let triple = bytes[cursor..].starts_with(&[quote; 3]);
                let delimiter: &[u8] = if triple { &[quote; 3] } else { &[quote] };
                cursor += delimiter.len();
                while cursor < bytes.len() && !bytes[cursor..].starts_with(delimiter) {
                    cursor += if bytes[cursor] == b'\\' { 2 } else { 1 };
                }
                cursor += delimiter.len();
            }
            b'(' | b'[' | b'{' => {
                stack.push(cursor);
                cursor += 1;
            }
            b')' | b']' | b'}' => {
                stack.pop();
                cursor += 1;
            }
            _ => cursor += 1,
        }
    }
    stack
}

/// The index of the bracket that closes the opener at `open`.
fn closing_bracket(text: &str, open: usize) -> Option<usize> {
    super::super::no_behavior::matching_call_paren(text, open)
}

/// The word that ends `text`, when `text` ends in an identifier.
fn trailing_word(text: &str) -> &str {
    let start = text
        .char_indices()
        .rev()
        .find(|(_, ch)| !is_python_identifier_char(*ch))
        .map_or(0, |(at, ch)| at + ch.len_utf8());
    &text[start..]
}

/// The start of the atom that ends at `end`: a construction `Local(...)` of
/// the owner class or a bound instance local.
fn instance_atom_ending_at(
    text: &str,
    end: usize,
    class_locals: &[String],
    instances: &[String],
) -> Option<usize> {
    let head = text[..end].trim_end();
    if head.ends_with(')') {
        let close = head.len() - 1;
        let open = (0..close)
            .rev()
            .find(|&at| text.as_bytes()[at] == b'(' && closing_bracket(text, at) == Some(close))?;
        let callee_text = &text[..open];
        let callee_start = callee_text
            .char_indices()
            .rev()
            .find(|(_, ch)| !(is_python_identifier_char(*ch) || *ch == '.'))
            .map_or(0, |(at, ch)| at + ch.len_utf8());
        let callee = &callee_text[callee_start..];
        (class_locals.iter().any(|local| local == callee)
            && python_callee_start_has_boundary(text, callee_start))
        .then_some(callee_start)
    } else {
        let name = trailing_word(head);
        let start = head.len() - name.len();
        (!name.is_empty()
            && instances.iter().any(|instance| instance == name)
            && !text[..start].ends_with(['.', '"', '\'']))
        .then_some(start)
    }
}

/// Whether the text before an operand starts an operand position: the text
/// start, an opening bracket or comma, `not`/`assert`, a comparison or boolean
/// operator. Any other predecessor means the operand is part of a larger
/// expression (`x * Money(2) + ...`, `obj.Money(1)`).
fn operand_position_before(text: &str, start: usize) -> bool {
    let before = text[..start].trim_end();
    if before.is_empty() || before.ends_with(['(', ',', '[']) {
        return true;
    }
    if before.ends_with("==")
        || before.ends_with("!=")
        || before.ends_with("<=")
        || before.ends_with(">=")
    {
        return true;
    }
    if (before.ends_with('<') && !before.ends_with("<<"))
        || (before.ends_with('>') && !before.ends_with(">>") && !before.ends_with("->"))
    {
        return true;
    }
    matches!(trailing_word(before), "assert" | "not" | "and" | "or")
}

/// The end of the right operand atom starting at `start`: a number, a string
/// literal, `True`/`False`/`None`, an owner-class construction or a bound
/// instance. `None` when the operand is anything else.
fn right_atom_end(
    text: &str,
    start: usize,
    class_locals: &[String],
    instances: &[String],
) -> Option<usize> {
    let rest = &text[start..];
    let first = rest.chars().next()?;
    if first.is_ascii_digit() {
        let len = rest
            .find(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '.' || ch == '_'))
            .unwrap_or(rest.len());
        return Some(start + len);
    }
    if first == '\'' || first == '"' {
        if rest.starts_with(&first.to_string().repeat(3)) {
            return None;
        }
        let mut escaped = false;
        for (at, ch) in rest.char_indices().skip(1) {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == first {
                return Some(start + at + 1);
            }
        }
        return None;
    }
    let word_len = rest
        .find(|ch: char| !(is_python_identifier_char(ch) || ch == '.'))
        .unwrap_or(rest.len());
    let word = &rest[..word_len];
    if matches!(word, "True" | "False" | "None")
        || instances.iter().any(|instance| instance == word)
    {
        return Some(start + word_len);
    }
    if class_locals.iter().any(|local| local == word) && rest[word_len..].starts_with('(') {
        let close = closing_bracket(text, start + word_len)?;
        return Some(close + 1);
    }
    None
}

/// Whether the text after the right operand leaves it a whole operand: only
/// the end, a closing bracket, a comma or a comparison/boolean operator may
/// follow (an arithmetic operator, attribute, call or subscript would bind it
/// into a larger expression).
fn operand_ends_before(text: &str, end: usize, operator: &str) -> bool {
    let after = text[end..].trim_start();
    if after.is_empty() || after.starts_with([')', ',', ']']) {
        return true;
    }
    let comparison_follows = after.starts_with("==")
        || after.starts_with("!=")
        || after.starts_with("<=")
        || after.starts_with(">=")
        || (after.starts_with(['<', '>']) && !after.starts_with("<<") && !after.starts_with(">>"));
    if comparison_follows {
        return !is_comparison(operator);
    }
    ["and", "or"].iter().any(|word| {
        after.starts_with(word)
            && !after[word.len()..]
                .chars()
                .next()
                .is_some_and(is_python_identifier_char)
    })
}

/// Whether every bracket between the assertion's operand depth and `idx` is a
/// grouping parenthesis whose value is read as an operand
/// (`(a + b).cents == 12`), not a call argument that a wrapper may ignore.
fn grouping_chain_is_plain(text: &str, idx: usize, base: usize) -> bool {
    let chain = enclosing_brackets(text, idx);
    if chain.len() < base {
        return false;
    }
    chain[base..].iter().all(|&open| {
        if text.as_bytes()[open] != b'(' {
            return false;
        }
        let before = text[..open].trim_end();
        let grouping = before.is_empty()
            || before.ends_with(['(', ',', '=', '<', '>', '!'])
            || matches!(trailing_word(before), "assert" | "not" | "and" | "or");
        if !grouping {
            return false;
        }
        let Some(close) = closing_bracket(text, open) else {
            return false;
        };
        let after = text[close + 1..].trim_start();
        match after.strip_prefix('.') {
            Some(attribute) => {
                let len = attribute
                    .find(|ch: char| !is_python_identifier_char(ch))
                    .unwrap_or(attribute.len());
                len > 0 && !attribute[len..].trim_start().starts_with(['(', '['])
            }
            None => true,
        }
    })
}

/// The operator token that starts at `idx`, when it is a whole binary operator
/// (not part of `->`, `**`, `<<`, or an augmented assignment).
fn operator_at(text: &str, idx: usize) -> Option<&'static str> {
    let rest = &text[idx..];
    let previous = text[..idx].chars().next_back();
    let token = [
        "==", "!=", "<=", ">=", "//", "+", "-", "*", "/", "%", "<", ">",
    ]
    .into_iter()
    .find(|token| rest.starts_with(token))?;
    let after = rest[token.len()..].chars().next();
    if after == Some('=') && !matches!(token, "==" | "!=" | "<=" | ">=") {
        return None;
    }
    if after == Some('=') {
        // `===`-like or `<==`: not Python.
        return None;
    }
    if previous.is_some_and(|prev| matches!(prev, '=' | '!' | '<' | '>' | '*' | '/' | '-' | '+')) {
        return None;
    }
    if matches!(token, "*" | "<" | ">") && after == token.chars().next() {
        return None;
    }
    if token == "-" && after == Some('>') {
        return None;
    }
    Some(token)
}

/// Whether an assertion's text runs the owner dunder through an operator whose
/// receiver is a statically bound instance of the owner class and whose result
/// is an asserted operand. `None` is the strict path. `Some` is the weak
/// module-helper receiver proof, which also accepts the validated same-package
/// factories it names and the objects a parametrize table hands the test.
pub(in crate::analysis::language::python) fn operator_entry_in_text_with_factories(
    text: &str,
    test: &PythonTest,
    owner: &PythonOwner,
    factories: Option<&[String]>,
) -> bool {
    let Some(class) = dunder_method_class(owner) else {
        return false;
    };
    if !OPERATOR_DUNDERS
        .iter()
        .any(|(_, dunders)| dunders.contains(&owner.name.as_str()))
    {
        return false;
    }
    let Some(base) = oracle_operand_depth(text) else {
        return false;
    };
    if super::super::test_activation::activation_control(test).is_some() {
        return false;
    }
    let (mut class_locals, mut instances) = bound_receivers(test, owner, class);
    if let Some(factories) = factories
        && !factories.is_empty()
    {
        class_locals.extend_from_slice(factories);
        instances.extend(bound_instances_for_callables(test, factories, true));
    }
    // The weak module-helper relation also reads a parametrize table: some row
    // hands the test an object of the class under this argname.
    let table_receivers = instances.len();
    if factories.is_some() {
        instances.extend(
            test.parametrized_constructions
                .iter()
                .filter(|(_, callee)| class_locals.contains(callee))
                .map(|(name, _)| name.clone()),
        );
    }
    let weak_receivers =
        factories.is_some_and(|names| !names.is_empty()) || instances.len() > table_receivers;
    if class_locals.is_empty() {
        return false;
    }
    for (at, _) in text.char_indices() {
        let Some(operator) = operator_at(text, at) else {
            continue;
        };
        if python_text_hides_code(text, at)
            || bracket_depth_at(text, at) < base
            || !operator_runs_module_helper(operator, owner, weak_receivers)
            || !grouping_chain_is_plain(text, at, base)
        {
            continue;
        }
        let Some(left_start) = instance_atom_ending_at(text, at, &class_locals, &instances) else {
            continue;
        };
        if !operand_position_before(text, left_start) {
            continue;
        }
        let after_operator = at + operator.len();
        let right_start = after_operator + text[after_operator..].len()
            - text[after_operator..].trim_start().len();
        let Some(right_end) = right_atom_end(text, right_start, &class_locals, &instances) else {
            continue;
        };
        if operand_ends_before(text, right_end, operator) {
            return true;
        }
    }
    false
}

/// A `with` statement that enters a statically bound instance of the owner's
/// class and so runs its `__enter__` and `__exit__`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::language::python) struct WithEntry {
    /// The local that holds the manager object after the block: the bound
    /// instance, or the `as` target of a class whose `__enter__` returns
    /// `self`. Its state is what an assertion after the block reads.
    pub(in crate::analysis::language::python) manager: String,
    /// Offset in the test body of the first line after the `with` block.
    pub(in crate::analysis::language::python) after_block_offset: usize,
    /// Offset in the test body of the `with` statement.
    pub(in crate::analysis::language::python) statement_offset: usize,
}

/// The single `with` statement of the test that enters an instance of the
/// owner's class, for an `__enter__` / `__exit__` owner.
pub(in crate::analysis::language::python) fn with_entry(
    test: &PythonTest,
    owner: &PythonOwner,
) -> Option<WithEntry> {
    if !matches!(owner.name.as_str(), "__enter__" | "__exit__") || !owner.class_facts.plain {
        return None;
    }
    let class = dunder_method_class(owner)?;
    if super::super::test_activation::activation_control(test).is_some() {
        return None;
    }
    let body = test.body_text.as_str();
    let (class_locals, instances) = bound_receivers(test, owner, class);
    if class_locals.is_empty() {
        return None;
    }
    let mut found: Option<WithEntry> = None;
    let mut offset = 0usize;
    for line in body.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        let Some(header) = line
            .trim()
            .strip_prefix("with ")
            .and_then(|item| item.strip_suffix(':'))
        else {
            continue;
        };
        if python_text_hides_code(body, line_start + line.len() - line.trim_start().len()) {
            continue;
        }
        let (subject, target) = match header.split_once(" as ") {
            Some((subject, target)) => (subject.trim(), Some(target.trim())),
            None => (header.trim(), None),
        };
        // One item only: `with a, b` or a parenthesized group may enter other
        // objects first, and an item that is not exactly the manager hides it.
        if subject.contains(',') || subject.starts_with('(') {
            continue;
        }
        let is_inline = class_locals.iter().any(|local| {
            subject
                .strip_prefix(local.as_str())
                .is_some_and(|rest| rest.starts_with('('))
                && closing_bracket(subject, local.len()) == Some(subject.len() - 1)
        });
        let is_bound = instances.iter().any(|instance| instance == subject);
        if !is_inline && !is_bound {
            continue;
        }
        let manager = match (is_bound, target) {
            (true, None) => subject.to_string(),
            // `as` rebinds the name to whatever `__enter__` returns, which
            // this adapter does not read for a bound instance.
            (true, Some(_)) | (false, None) => continue,
            (false, Some(target)) => {
                if !owner.class_facts.enter_returns_self
                    || target.is_empty()
                    || !target.chars().all(is_python_identifier_char)
                {
                    continue;
                }
                // The manager local must be bound by this statement only.
                let stripped = body.replacen(&format!("as {target}"), "as _", 1);
                if text_binds_name(&stripped, target) || binds_in_target_list(&stripped, target) {
                    continue;
                }
                target.to_string()
            }
        };
        if found.is_some() {
            // Two entries: the effect cannot be attributed to one of them.
            return None;
        }
        let indent = line.len() - line.trim_start().len();
        let mut end = offset;
        // Triple-quoted text can hold lines at any indent; the block end
        // cannot be read through it.
        if body[offset..].contains("\"\"\"") || body[offset..].contains("'''") {
            return None;
        }
        for next in body[offset..].split_inclusive('\n') {
            let next_indent = next.len() - next.trim_start().len();
            let skipped = next.trim().is_empty() || next.trim_start().starts_with('#');
            if !skipped && next_indent <= indent {
                break;
            }
            end += next.len();
        }
        found = Some(WithEntry {
            manager,
            after_block_offset: end,
            statement_offset: line_start,
        });
    }
    found
}
