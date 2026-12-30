//! Outer-class entries of the methods of a class nested in a class (#20581).
//!
//! `Spec("1").parts` runs `Spec.__init__`, which calls
//! `self.Parser.parse(...)`, and `Parser` is a class written in the body of
//! `Spec`. No test names `Parser`, so its methods had no route from a test.
//! This pass records, on each method of a nested class, the methods of the
//! enclosing class that reach it, read from the file's syntax tree:
//!
//! - an outer method enters the nested class through its receiver or the
//!   outer class name: `self.Parser.parse(`, `cls.Parser.parse(`,
//!   `Spec.Parser.parse(`, the same on a construction (`self.Parser().parse(`,
//!   which also runs `__init__`), or on a local bound once to either;
//! - from there the nested class's own `self.` / `cls.` calls are followed,
//!   as are the outer class's from its other methods to the entering one;
//! - an outer method is looked up the way Python does through a chain of
//!   single bases of this file (`BaseSpec.__init__` calls
//!   `self._parse_to_clause`, which `SimpleSpec` defines), and a subclass
//!   that defines its own `Parser` enters that one instead.
//!
//! Fail-closed: both classes are bound once in their scopes, a method name
//! bound more than once is no hop, a name on the route the file also assigns
//! as an attribute (`Spec.Parser = Fast`) drops the route, and a class with
//! several bases contributes only the methods it defines itself. The facts
//! are reach only: like every same-class call they over-approximate (a call
//! under a dead branch counts), and they never carry an oracle.

use super::super::PythonOwner;
use super::super::module_callees::{own_scope_binds, own_scope_expressions, scope_binds_once};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Expr, Stmt};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Most calls followed inside either class, the bound of the same-class walk.
const MAX_HOPS: usize = 8;
/// Most entries recorded for one nested method.
const MAX_ENTRIES: usize = 32;
/// Most single bases followed from a class of the file.
const MAX_BASES: usize = 8;

/// A method of a top-level class that runs a nested class's method.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::analysis::language::python) struct NestedClassEntry {
    /// The top-level class whose instance (or class object) is the receiver.
    pub(in crate::analysis::language::python) class: String,
    /// The method called on it; it may be inherited from a base in the file.
    pub(in crate::analysis::language::python) method: String,
    /// The calls between the entry and the nested method, in call order.
    pub(in crate::analysis::language::python) via: Vec<String>,
}

impl NestedClassEntry {
    /// Every plain name on the route besides the entry method itself.
    pub(in crate::analysis::language::python) fn route_names(&self) -> impl Iterator<Item = &str> {
        self.via.iter().flat_map(|step| step.split('.'))
    }
}

/// Fills `class_facts.nested_class_entries` on every method owner of a class
/// nested directly in a top-level class of the module `body`.
/// `assigned_attributes` are the attribute names the file assigns.
pub(in crate::analysis::language::python) fn apply_nested_class_entries(
    body: &[Stmt],
    assigned_attributes: &[String],
    owners: &mut [PythonOwner],
) {
    let nested: BTreeSet<(String, String)> = owners
        .iter()
        .filter(|owner| is_method(owner))
        .filter_map(|owner| owner.class_path.split_once('.'))
        .filter(|(_, inner)| !inner.contains('.'))
        .map(|(outer, inner)| (outer.to_string(), inner.to_string()))
        .collect();
    if nested.is_empty() {
        return;
    }
    let classes: BTreeMap<&str, &ast::StmtClassDef> = body
        .iter()
        .filter_map(|stmt| match stmt {
            Stmt::ClassDef(class) => Some((class.name.as_str(), class)),
            _ => None,
        })
        .collect();
    let mut module = Module {
        body,
        classes,
        bound_once: BTreeMap::new(),
        owners,
        assigned_attributes,
    };
    let mut entries: BTreeMap<(String, String), Vec<NestedClassEntry>> = BTreeMap::new();
    for (outer, inner) in &nested {
        module.read_nested_class(outer, inner, &mut entries);
    }
    for owner in owners.iter_mut().filter(|owner| is_method(owner)) {
        if let Some(found) = entries.get(&(owner.class_path.clone(), owner.name.clone())) {
            owner.class_facts.nested_class_entries.clone_from(found);
        }
    }
}

struct Module<'a> {
    body: &'a [Stmt],
    classes: BTreeMap<&'a str, &'a ast::StmtClassDef>,
    bound_once: BTreeMap<String, bool>,
    owners: &'a [PythonOwner],
    assigned_attributes: &'a [String],
}

/// A method name and the calls that lead to it, in call order.
type Routes = BTreeMap<String, Vec<String>>;

impl<'a> Module<'a> {
    /// The top-level class `name`, when the module binds the name only to it.
    fn class(&mut self, name: &str) -> Option<&'a ast::StmtClassDef> {
        let class = *self.classes.get(name)?;
        let body = self.body;
        let once = *self
            .bound_once
            .entry(name.to_string())
            .or_insert_with(|| scope_binds_once(body, name));
        once.then_some(class)
    }

    /// `name` and the single bases of this file above it, nearest first.
    fn lineage(&mut self, name: &str) -> Vec<&'a ast::StmtClassDef> {
        let mut chain: Vec<&'a ast::StmtClassDef> = Vec::new();
        let mut next = Some(name.to_string());
        while let Some(class) = next.take().and_then(|name| self.class(&name)) {
            if chain.len() > MAX_BASES || chain.iter().any(|seen| seen.name == class.name) {
                break;
            }
            chain.push(class);
            if let [Expr::Name(base)] = class.bases.as_slice() {
                next = Some(base.id.to_string());
            }
        }
        chain
    }

    fn read_nested_class(
        &mut self,
        outer: &str,
        inner: &str,
        entries: &mut BTreeMap<(String, String), Vec<NestedClassEntry>>,
    ) {
        let Some(outer_class) = self.class(outer) else {
            return;
        };
        if self.assigned(inner) || !scope_binds_once(&outer_class.body, inner) {
            return;
        }
        let Some(inner_class) = outer_class.body.iter().find_map(|stmt| match stmt {
            Stmt::ClassDef(class) if class.name.as_str() == inner => Some(class),
            _ => None,
        }) else {
            return;
        };
        let class_path = format!("{outer}.{inner}");
        let inner_calls: BTreeMap<&str, &[String]> = self
            .owners
            .iter()
            .filter(|owner| is_method(owner) && owner.class_path == class_path)
            .filter(|owner| self.followable(&inner_class.body, &owner.name))
            .map(|owner| (owner.name.as_str(), owner.same_class_callees.as_slice()))
            .collect();
        let mut names: Vec<&str> = self.classes.keys().copied().collect();
        names.sort_by(|left, right| match (*left == outer, *right == outer) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => left.cmp(right),
        });
        for class in names {
            let lineage = self.lineage(class);
            // The first class of the chain that binds the nested name is the
            // one `self.<Nested>` reads.
            if !lineage
                .iter()
                .find(|above| own_scope_binds(&above.body, inner))
                .is_some_and(|above| above.name.as_str() == outer)
            {
                continue;
            }
            for (method, entry) in self.entries_through(class, &lineage, outer, inner, &inner_calls)
            {
                let found = entries.entry((class_path.clone(), method)).or_default();
                if found.len() < MAX_ENTRIES {
                    found.push(entry);
                }
            }
        }
    }

    /// The entries of `class`, as (nested method reached, entry) pairs.
    fn entries_through(
        &self,
        class: &str,
        lineage: &[&'a ast::StmtClassDef],
        outer: &str,
        inner: &str,
        inner_calls: &BTreeMap<&str, &[String]>,
    ) -> Vec<(String, NestedClassEntry)> {
        let methods = self.effective_methods(lineage);
        let outer_calls: BTreeMap<&str, &[String]> = methods
            .iter()
            .map(|(name, method)| (*name, method.calls))
            .collect();
        let mut reached: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for (entering, method) in &methods {
            let targets = nested_calls(method.definition, &[class, outer], inner);
            if targets.is_empty() {
                continue;
            }
            for (entry, above) in callers_of(entering, &outer_calls) {
                if is_dunder(&entry) && entry != "__init__" {
                    continue;
                }
                for target in &targets {
                    for (nested, below) in callees_of(target, inner_calls) {
                        let mut via: Vec<String> = above.clone();
                        via.extend(below.iter().map(|name| format!("{inner}.{name}")));
                        let slot = reached.entry((entry.clone(), nested));
                        slot.and_modify(|kept| {
                            if via.len() < kept.len() {
                                kept.clone_from(&via);
                            }
                        })
                        .or_insert(via);
                    }
                }
            }
        }
        reached
            .into_iter()
            .map(|((method, nested), via)| {
                (
                    nested,
                    NestedClassEntry {
                        class: class.to_string(),
                        method,
                        via,
                    },
                )
            })
            .collect()
    }

    /// The methods an instance of the lineage's first class runs, by name.
    fn effective_methods(
        &self,
        lineage: &[&'a ast::StmtClassDef],
    ) -> BTreeMap<&'a str, Method<'a>> {
        let mut methods: BTreeMap<&'a str, Method<'a>> = BTreeMap::new();
        let mut above: Vec<&'a ast::StmtClassDef> = Vec::new();
        for class in lineage.iter().copied() {
            for stmt in &class.body {
                let Some(definition) = Definition::of(stmt) else {
                    continue;
                };
                let name = definition.name;
                if !self.followable(&class.body, name)
                    || above.iter().any(|below| own_scope_binds(&below.body, name))
                {
                    continue;
                }
                let owner = self.owners.iter().find(|owner| {
                    is_method(owner)
                        && owner.class_path == class.name.as_str()
                        && owner.name == name
                });
                if let Some(owner) = owner {
                    methods.insert(
                        name,
                        Method {
                            definition,
                            calls: &owner.same_class_callees,
                        },
                    );
                }
            }
            above.push(class);
        }
        methods
    }

    /// Whether `name` is a method hop: bound once in the class body and
    /// assigned as an attribute nowhere in the file.
    fn followable(&self, class_body: &[Stmt], name: &str) -> bool {
        !self.assigned(name) && scope_binds_once(class_body, name)
    }

    fn assigned(&self, name: &str) -> bool {
        self.assigned_attributes
            .iter()
            .any(|assigned| assigned == name)
    }
}

#[derive(Clone, Copy)]
struct Definition<'a> {
    name: &'a str,
    args: &'a ast::Arguments,
    decorators: &'a [Expr],
    body: &'a [Stmt],
}

impl<'a> Definition<'a> {
    fn of(stmt: &'a Stmt) -> Option<Self> {
        match stmt {
            Stmt::FunctionDef(function) => Some(Self {
                name: function.name.as_str(),
                args: &function.args,
                decorators: &function.decorator_list,
                body: &function.body,
            }),
            Stmt::AsyncFunctionDef(function) => Some(Self {
                name: function.name.as_str(),
                args: &function.args,
                decorators: &function.decorator_list,
                body: &function.body,
            }),
            _ => None,
        }
    }

    /// The `self` / `cls` parameter; a static method has none.
    fn receiver(&self) -> Option<&'a str> {
        let is_static = self.decorators.iter().any(
            |decorator| matches!(decorator, Expr::Name(name) if name.id.as_str() == "staticmethod"),
        );
        if is_static {
            return None;
        }
        self.args
            .posonlyargs
            .first()
            .or_else(|| self.args.args.first())
            .map(|first| first.def.arg.as_str())
    }
}

struct Method<'a> {
    definition: Definition<'a>,
    calls: &'a [String],
}

/// The methods of the nested class `inner` that `definition` calls itself,
/// through its receiver or one of the outer `classes` names.
fn nested_calls(definition: Definition<'_>, classes: &[&str], inner: &str) -> BTreeSet<String> {
    let receiver = definition.receiver();
    let names_nested = |expr: &Expr| {
        matches!(expr, Expr::Attribute(attribute)
            if attribute.attr.as_str() == inner
                && matches!(&*attribute.value, Expr::Name(base)
                    if receiver == Some(base.id.as_str())
                        || classes.contains(&base.id.as_str())))
    };
    let holds_nested = |expr: &Expr| {
        names_nested(expr) || matches!(expr, Expr::Call(call) if names_nested(&call.func))
    };
    let mut locals: BTreeSet<&str> = BTreeSet::new();
    for stmt in definition.body {
        if let Stmt::Assign(assign) = stmt
            && let [Expr::Name(target)] = assign.targets.as_slice()
            && holds_nested(&assign.value)
            && scope_binds_once(definition.body, target.id.as_str())
        {
            locals.insert(target.id.as_str());
        }
    }
    let mut called = BTreeSet::new();
    own_scope_expressions(definition.body, &mut |expr| {
        let Expr::Call(call) = expr else {
            return;
        };
        if names_nested(&call.func) {
            called.insert("__init__".to_string());
        } else if let Expr::Attribute(attribute) = &*call.func
            && (holds_nested(&attribute.value)
                || matches!(&*attribute.value, Expr::Name(name) if locals.contains(name.id.as_str())))
        {
            called.insert(attribute.attr.to_string());
        }
    });
    called
}

/// Every method whose calls lead to `method`, itself included, with the calls
/// after it (`method` last; none for `method` itself).
fn callers_of(method: &str, calls: &BTreeMap<&str, &[String]>) -> Routes {
    let mut routes = Routes::from([(method.to_string(), Vec::new())]);
    let mut queue = VecDeque::from([(method.to_string(), 0usize)]);
    while let Some((current, hops)) = queue.pop_front() {
        if hops >= MAX_HOPS {
            continue;
        }
        let mut route = vec![current.clone()];
        route.extend(routes.get(&current).cloned().unwrap_or_default());
        for (caller, callees) in calls {
            if callees.contains(&current) && !routes.contains_key(*caller) {
                routes.insert((*caller).to_string(), route.clone());
                queue.push_back(((*caller).to_string(), hops + 1));
            }
        }
    }
    routes
}

/// Every method a call of `method` leads to, itself included, with the calls
/// before it (`method` first; none for `method` itself). Empty when `method`
/// is not a followable method of the class.
fn callees_of(method: &str, calls: &BTreeMap<&str, &[String]>) -> Routes {
    if !calls.contains_key(method) {
        return Routes::new();
    }
    let mut routes = Routes::from([(method.to_string(), Vec::new())]);
    let mut queue = VecDeque::from([(method.to_string(), 0usize)]);
    while let Some((current, hops)) = queue.pop_front() {
        if hops >= MAX_HOPS {
            continue;
        }
        let mut route = routes.get(&current).cloned().unwrap_or_default();
        route.push(current.clone());
        for callee in calls.get(current.as_str()).copied().unwrap_or_default() {
            if calls.contains_key(callee.as_str()) && !routes.contains_key(callee) {
                routes.insert(callee.clone(), route.clone());
                queue.push_back((callee.clone(), hops + 1));
            }
        }
    }
    routes
}

fn is_method(owner: &PythonOwner) -> bool {
    matches!(
        owner.owner_kind,
        Some(OwnerKind::Method | OwnerKind::ClassMethod)
    )
}

fn is_dunder(name: &str) -> bool {
    name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

#[cfg(test)]
#[path = "nested_class_tests.rs"]
mod tests;
