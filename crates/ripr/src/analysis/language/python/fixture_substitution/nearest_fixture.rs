//! Which definition of a fixture name a test runs (#17964).
//!
//! pytest runs the definition nearest to the test: the test's class, then its
//! module, then each `conftest.py` upwards. A skipping conftest fixture that a
//! nearer one replaces never runs, so it controls nothing. A replaced
//! definition runs only when its replacement requests its own name, directly
//! (`def gate(gate):`) or through another fixture.
//!
//! A definition replaces the outer ones only when the read is certain it is
//! the one pytest collects. A name the class or module may also bind in a way
//! the read does not follow (an import, an `if`, an assignment, a base class)
//! replaces nothing, and every definition further out is still considered.

use super::super::module_constants::collect_global_declarations;
use super::super::owners_tests::decorator_names;
use super::super::source_utils::text_for_range;
use super::super::{PythonImport, PythonTest};
use super::{ANY_FIXTURE, MarkTarget, SubstitutionFixture, SubstitutionScope};
use rustpython_parser::ast::{Expr, Ranged, Stmt, StmtClassDef};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// For each statement of a suite, whether what it defines is still bound to
/// its name when the suite ends. `rebound` holds names bound from elsewhere.
pub(super) fn definitions_that_stand(
    source: &str,
    suite: &[Stmt],
    mut rebound: BTreeSet<String>,
) -> Vec<bool> {
    let mut stands = vec![false; suite.len()];
    for (index, stmt) in suite.iter().enumerate().rev() {
        if let Some(name) = defined_name(stmt) {
            stands[index] = !rebound.contains(name) && !rebound.contains(ANY_FIXTURE);
        }
        names_bound_by(source, stmt, &mut rebound);
    }
    stands
}

/// For each statement of a suite, whether a later `def` of the suite takes the
/// name it defines. One pass from the end: a test file holds thousands of
/// `def`s, and looking ahead from each one costs their square.
pub(super) fn redefined_later(suite: &[Stmt]) -> Vec<bool> {
    let mut redefined = vec![false; suite.len()];
    let mut later_defs = HashSet::new();
    for (index, stmt) in suite.iter().enumerate().rev() {
        let Some(name) = defined_name(stmt) else {
            continue;
        };
        redefined[index] = later_defs.contains(name);
        if matches!(stmt, Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_)) {
            later_defs.insert(name);
        }
    }
    redefined
}

/// Names a module's functions rebind through a `global` declaration.
pub(super) fn global_names(statements: &[Stmt]) -> BTreeSet<String> {
    let mut names = Vec::new();
    collect_global_declarations(statements, &mut names);
    names.into_iter().collect()
}

/// Names a suite may bind to a fixture this read does not collect;
/// [`ANY_FIXTURE`] after a star import.
pub(super) fn unread_names(
    source: &str,
    suite: &[Stmt],
    is_fixture: impl Fn(&[Expr]) -> bool,
) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for stmt in suite {
        let (name, decorators) = match stmt {
            Stmt::FunctionDef(function) => (function.name.as_str(), &function.decorator_list),
            Stmt::AsyncFunctionDef(function) => (function.name.as_str(), &function.decorator_list),
            // A module object and a class are not fixtures.
            Stmt::Import(_) | Stmt::ClassDef(_) => continue,
            _ => {
                names_bound_by(source, stmt, &mut names);
                continue;
            }
        };
        // A decorator the read does not know may build a fixture.
        if !decorators.is_empty() && !is_fixture(decorators) && !only_marks(decorators) {
            names.insert(name.to_string());
        }
    }
    names
}

/// Whether every fixture a class's tests can take from the class is written
/// in its own body: no base but the empty ones, no metaclass, no decorator
/// other than a mark.
pub(super) fn class_has_only_its_own_members(
    class: &StmtClassDef,
    imports: &[PythonImport],
) -> bool {
    class.keywords.is_empty()
        && only_marks(&class.decorator_list)
        && decorator_names(&class.bases).len() == class.bases.len()
        && decorator_names(&class.bases).iter().all(|base| {
            matches!(
                base.as_str(),
                "object" | "unittest.TestCase" | "unittest.IsolatedAsyncioTestCase"
            ) || imports.iter().any(|import| {
                import.source_module == "unittest"
                    && import.alias == *base
                    && matches!(
                        import.imported.as_str(),
                        "TestCase" | "IsolatedAsyncioTestCase"
                    )
            })
        })
}

fn only_marks(decorators: &[Expr]) -> bool {
    let names = decorator_names(decorators);
    names.len() == decorators.len()
        && names
            .iter()
            .all(|name| name.starts_with("pytest.mark.") || name.starts_with("mark."))
}

fn defined_name(stmt: &Stmt) -> Option<&str> {
    match stmt {
        Stmt::FunctionDef(function) => Some(function.name.as_str()),
        Stmt::AsyncFunctionDef(function) => Some(function.name.as_str()),
        Stmt::ClassDef(class) => Some(class.name.as_str()),
        _ => None,
    }
}

/// Names `stmt` may bind or unbind in its suite. A statement whose targets
/// are not plain names counts every identifier it spells.
fn names_bound_by(source: &str, stmt: &Stmt, out: &mut BTreeSet<String>) {
    match stmt {
        Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {
            out.extend(defined_name(stmt).map(str::to_string));
        }
        Stmt::Import(import) => out.extend(import.names.iter().map(|alias| match &alias.asname {
            Some(name) => name.to_string(),
            None => alias.name.split('.').next().unwrap_or_default().to_string(),
        })),
        // A star import's name is `*`, which is `ANY_FIXTURE`.
        Stmt::ImportFrom(import) => out.extend(
            import
                .names
                .iter()
                .map(|alias| alias.asname.as_ref().unwrap_or(&alias.name).to_string()),
        ),
        _ => {
            let text = text_for_range(source, stmt.range());
            // A bare annotation (`db: int`) binds nothing.
            if let Stmt::AnnAssign(assign) = stmt
                && assign.value.is_none()
                && matches!(assign.target.as_ref(), Expr::Name(_))
                && !text.contains(":=")
            {
                return;
            }
            if let Stmt::Assign(assign) = stmt
                && !text.contains(":=")
                && assign
                    .targets
                    .iter()
                    .all(|target| matches!(target, Expr::Name(_)))
            {
                out.extend(assign.targets.iter().filter_map(|target| match target {
                    Expr::Name(name) => Some(name.id.to_string()),
                    _ => None,
                }));
                return;
            }
            if let Stmt::Expr(expr) = stmt
                && matches!(expr.value.as_ref(), Expr::Constant(_))
            {
                return;
            }
            out.extend(
                text.split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                    .filter(|word| word.starts_with(|ch: char| ch.is_alphabetic() || ch == '_'))
                    .map(str::to_string),
            );
        }
    }
}

/// The definitions one scope offers a test, nearest scope first.
struct Layer<'a> {
    fixtures: Vec<&'a SubstitutionFixture>,
    /// Whether these are the scope the test really runs in: false for a class
    /// that is defined twice, or rebound after its body.
    certain: bool,
    /// Names the scope may bind to a fixture the read does not collect.
    unread: Unread<'a>,
}

enum Unread<'a> {
    Nothing,
    Anything,
    Names(&'a BTreeSet<String>),
}

impl Layer<'_> {
    fn may_hide(&self, name: &str) -> bool {
        match self.unread {
            Unread::Nothing => false,
            Unread::Anything => true,
            Unread::Names(names) => names.contains(name) || names.contains(ANY_FIXTURE),
        }
    }
}

/// Whether a fixture that `test` runs under skips before the test body.
/// `chain` is the test's own module, when `own_first`, then each `conftest.py`
/// upwards.
pub(super) fn runs_a_skipping_fixture(
    test: &PythonTest,
    chain: &[&SubstitutionScope],
    own_first: bool,
) -> bool {
    let own = chain.first().filter(|_| own_first);
    let class = test.qualified_name.rsplit_once('.').map(|(class, _)| class);
    let layers = layers(test, chain, own.copied(), class);
    if !layers
        .iter()
        .any(|layer| layer.fixtures.iter().any(|fixture| fixture.skips))
    {
        return false;
    }
    let mut wanted: Vec<String> = test
        .fixtures
        .iter()
        .filter(|name| !test.direct_parametrized.contains(name))
        .cloned()
        .collect();
    wanted.extend(
        layers
            .iter()
            .flat_map(|layer| &layer.fixtures)
            .filter(|fixture| fixture.autouse)
            .map(|fixture| fixture.public_name().to_string()),
    );
    // pytest applies a `pytestmark` only in the module that declares it.
    for mark in own.iter().flat_map(|own| &own.marks) {
        let applies = match &mark.target {
            MarkTarget::Module => true,
            MarkTarget::Class(name) => class == Some(name.as_str()),
            MarkTarget::Test(name) => *name == test.qualified_name,
        };
        if applies {
            wanted.extend(mark.names.iter().cloned());
        }
    }
    // A parametrize value replaces the fixture of its name.
    let replaced = |name: &str| test.takes_parametrize_value(name);
    wanted.retain(|name| !replaced(name));
    if wanted.is_empty() {
        return false;
    }
    walk(&layers, wanted, replaced)
}

/// Follow each wanted name to the definition pytest runs, and on through the
/// fixtures that one requests.
fn walk(layers: &[Layer<'_>], wanted: Vec<String>, replaced: impl Fn(&str) -> bool) -> bool {
    // A fixture under a public name the read cannot settle may be any of the
    // wanted ones.
    let unnamed: Vec<&SubstitutionFixture> = layers
        .iter()
        .flat_map(|layer| layer.fixtures.iter().copied())
        .filter(|fixture| fixture.public_name() == ANY_FIXTURE)
        .collect();
    // A name with how many nearer definitions of it asked for it in turn.
    let mut pending: Vec<(String, usize)> = wanted.into_iter().map(|name| (name, 0)).collect();
    let mut running = unnamed;
    let mut seen: BTreeSet<(String, usize)> = BTreeSet::new();
    loop {
        while let Some(fixture) = running.pop() {
            if fixture.skips {
                return true;
            }
            pending.extend(fixture.requests.iter().map(|name| (name.clone(), 0)));
        }
        let Some((name, depth)) = pending.pop() else {
            return false;
        };
        if replaced(&name) || depth > layers.len() || !seen.insert((name.clone(), depth)) {
            continue;
        }
        if name == ANY_FIXTURE {
            let every = layers.iter().flat_map(|layer| &layer.fixtures);
            pending.extend(
                every
                    .filter(|fixture| fixture.public_name() != ANY_FIXTURE)
                    .map(|fixture| (fixture.public_name().to_string(), 0)),
            );
            continue;
        }
        let definitions = definitions_run(layers, &name, depth);
        if definitions
            .iter()
            .any(|fixture| requests_in_turn(layers, fixture, &name))
        {
            pending.push((name, depth + 1));
        }
        running.extend(definitions);
    }
}

/// The definitions of `name` pytest may run once `depth` nearer ones have
/// each asked for it.
fn definitions_run<'a>(
    layers: &[Layer<'a>],
    name: &str,
    depth: usize,
) -> Vec<&'a SubstitutionFixture> {
    let mut found = Vec::new();
    let mut passed = 0;
    let mut settled = true;
    for layer in layers {
        let here = || {
            layer
                .fixtures
                .iter()
                .copied()
                .filter(|fixture| fixture.public_name() == name)
        };
        if settled && layer.certain && here().any(|fixture| fixture.stands) {
            if passed == depth {
                found.extend(here());
                break;
            }
            // It ran at a lesser depth.
            passed += 1;
            continue;
        }
        found.extend(here());
        settled &= !layer.may_hide(name);
    }
    found
}

/// Whether running `fixture` asks for `name` again, at any remove, through
/// the definitions pytest runs for the names in between.
fn requests_in_turn(layers: &[Layer<'_>], fixture: &SubstitutionFixture, name: &str) -> bool {
    if !may_request(layers, fixture, name) {
        return false;
    }
    let mut pending: Vec<(&str, usize)> = requests_of(fixture).map(|name| (name, 0)).collect();
    let mut seen: BTreeSet<(&str, usize)> = BTreeSet::new();
    while let Some((request, depth)) = pending.pop() {
        if request == name || request == ANY_FIXTURE {
            return true;
        }
        if depth > layers.len() || !seen.insert((request, depth)) {
            continue;
        }
        let unnamed = layers
            .iter()
            .flat_map(|layer| layer.fixtures.iter().copied())
            .filter(|fixture| fixture.public_name() == ANY_FIXTURE);
        for definition in definitions_run(layers, request, depth)
            .into_iter()
            .chain(unnamed)
        {
            pending.extend(requests_of(definition).map(|name| (name, 0)));
            if may_request(layers, definition, request) {
                pending.push((request, depth + 1));
            }
        }
    }
    false
}

fn requests_of(fixture: &SubstitutionFixture) -> impl Iterator<Item = &str> {
    fixture.requests.iter().map(String::as_str)
}

/// Whether `fixture` could ask for `name` if every definition of the names in
/// between ran, replaced ones included: never false when it does ask.
fn may_request(layers: &[Layer<'_>], fixture: &SubstitutionFixture, name: &str) -> bool {
    let mut pending: Vec<&str> = requests_of(fixture).collect();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    while let Some(request) = pending.pop() {
        if request == name || request == ANY_FIXTURE {
            return true;
        }
        if seen.insert(request) {
            pending.extend(
                layers
                    .iter()
                    .flat_map(|layer| &layer.fixtures)
                    .filter(|fixture| [request, ANY_FIXTURE].contains(&fixture.public_name()))
                    .flat_map(|fixture| requests_of(fixture)),
            );
        }
    }
    false
}

fn layers<'a>(
    test: &PythonTest,
    chain: &[&'a SubstitutionScope],
    own: Option<&'a SubstitutionScope>,
    class: Option<&str>,
) -> Vec<Layer<'a>> {
    let mut layers = Vec::new();
    if let (Some(class), Some(own)) = (class, own) {
        // An inherited test runs in a class the read does not have.
        let read = if test.collected_from.is_none() {
            own.classes.get(class)
        } else {
            None
        };
        layers.push(Layer {
            fixtures: in_force(own, Some(class), read.is_some()),
            certain: read.is_some(),
            unread: match read {
                Some(ClassRead::Whole(names)) => Unread::Names(names),
                Some(ClassRead::Extended) | None => Unread::Anything,
            },
        });
    } else if class.is_some() {
        layers.push(Layer {
            fixtures: Vec::new(),
            certain: false,
            unread: Unread::Anything,
        });
    }
    layers.extend(chain.iter().map(|scope| Layer {
        fixtures: in_force(scope, None, true),
        certain: true,
        unread: if scope.unread.is_empty() {
            Unread::Nothing
        } else {
            Unread::Names(&scope.unread)
        },
    }));
    layers
}

/// The fixtures a scope defines, without those a later definition of the same
/// name replaces when `certain`.
fn in_force<'a>(
    scope: &'a SubstitutionScope,
    class: Option<&str>,
    certain: bool,
) -> Vec<&'a SubstitutionFixture> {
    let fixtures = scope
        .fixtures
        .iter()
        .filter(|fixture| fixture.class.as_deref() == class);
    select_in_force(fixtures, certain)
}

fn select_in_force<'a>(
    fixtures: impl Iterator<Item = &'a SubstitutionFixture> + Clone,
    certain: bool,
) -> Vec<&'a SubstitutionFixture> {
    if !certain || fixtures.clone().all(|fixture| fixture.stands) {
        return fixtures.collect();
    }
    // Only a standing binding in this layer displaces another definition.
    // The first name is the bound name, even under @pytest.fixture(name=...).
    // Use the set only for membership so all surviving definitions stay in order.
    let standing: std::collections::HashSet<_> = fixtures
        .clone()
        .filter(|fixture| fixture.stands)
        .filter_map(|fixture| fixture.names.first())
        .collect();
    fixtures
        .filter(|fixture| {
            fixture.stands
                || fixture
                    .names
                    .first()
                    .is_none_or(|name| !standing.contains(name))
        })
        .collect()
}

#[cfg(test)]
mod in_force_tests;

/// How much of what a class offers its tests the read has.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum ClassRead {
    /// Everything but the names its body may bind in a way the read does not
    /// follow.
    Whole(BTreeSet<String>),
    /// A base, a metaclass or a decorator may add fixtures behind its own.
    Extended,
}

/// The classes of a module that are bound once and still bound at its end.
pub(super) type ClassReads = BTreeMap<String, ClassRead>;

#[cfg(test)]
mod tests;
