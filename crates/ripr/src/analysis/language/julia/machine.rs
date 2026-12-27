//! Bounded static reading of tests and the package methods they reach.
//!
//! The machine follows source the way Julia would run it, but only through
//! facts written in the source: literals, loops over literal collections,
//! known conversions and calls that select exactly one method. Anything else
//! becomes `Unknown`, and everything after an unknown branch is marked as
//! possibly not executed. Nothing is executed.

use super::index::{SourceFile, SourceIndex, operator_function, slice};
use super::oracle::Oracle;
use super::syntax::{Call, Def, Ex, Kind, Param, Span, dotted, line_of};
use super::types::{Selection, Ty};
use super::value::{self, Carry, Num, Val};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

const MAX_DEPTH: usize = 12;
const MAX_LOOP: usize = 128;
const STEPS_PER_CALL: usize = 4_000;
const STEPS_PER_FILE: usize = 150_000;
const STEPS_PER_RUN: usize = 1_000_000;
const MAX_CANDIDATES: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Place {
    Source(usize),
    Test(usize),
}

/// What the machine saw when it reached a changed expression.
#[derive(Clone, Debug)]
pub(super) struct Hit {
    pub(super) site: usize,
    pub(super) operands: Option<(Val, Val)>,
    /// No unknown branch lies between the test and this expression.
    pub(super) certain: bool,
    pub(super) root: usize,
}

/// One package call written in a test.
#[derive(Clone, Debug)]
pub(super) struct Root {
    pub(super) key: String,
    pub(super) args: Vec<Val>,
    pub(super) keywords: Vec<(String, Val)>,
    pub(super) text: String,
    pub(super) file: usize,
    pub(super) line: usize,
    pub(super) testset: Vec<String>,
    pub(super) selection: Selection,
    pub(super) entered: BTreeMap<usize, bool>,
    pub(super) oracles: Vec<(Oracle, String, usize)>,
    pub(super) qualified: String,
}

/// A place where the reader could not tell which method runs.
#[derive(Clone, Debug)]
pub(super) struct Open {
    pub(super) names: BTreeSet<String>,
    pub(super) methods: BTreeSet<usize>,
    pub(super) file: Option<usize>,
    pub(super) line: usize,
    pub(super) why: &'static str,
}

#[derive(Clone, Debug)]
enum Exit {
    Return(Val),
    Throw,
    Jump,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Alter {
    Negate,
    Swap,
}

type Env = HashMap<String, Val>;

/// Import facts shared by the suite's files.
#[derive(Default)]
pub(super) struct Imports {
    pub(super) modules: BTreeSet<String>,
    pub(super) names: BTreeMap<String, String>,
    pub(super) using_package: bool,
    pub(super) test_macros: bool,
    pub(super) shadowed_macros: BTreeSet<String>,
}

pub(super) struct Machine<'a> {
    pub(super) index: &'a SourceIndex,
    tests: &'a [SourceFile],
    imports: &'a Imports,
    sites: HashMap<(usize, usize, usize), usize>,
    pub(super) hits: Vec<Hit>,
    pub(super) roots: Vec<Root>,
    pub(super) open: Vec<Open>,
    pub(super) visited: BTreeSet<(usize, usize)>,
    pub(super) executed_files: BTreeSet<usize>,
    pub(super) dynamic_include: bool,
    pub(super) exhausted: bool,
    /// The current call takes longer than ripr reads.
    overrun: bool,
    /// Step count at which the current file is given up.
    file_limit: usize,
    /// Function names through which a changed method might be reached.
    relevant: BTreeSet<String>,
    alter: Option<(usize, Alter)>,
    locals: Vec<(Arc<Def>, usize)>,
    root: Option<usize>,
    maybe: usize,
    exit: Option<Exit>,
    depth: usize,
    steps: usize,
    total: usize,
    testset: Vec<String>,
    memo: Option<HashMap<(usize, usize), Val>>,
    ineligible: usize,
    expects_throw: bool,
}

pub(super) struct Replay {
    pub(super) value: Val,
    pub(super) threw: bool,
    pub(super) hits: Vec<Hit>,
}

impl<'a> Machine<'a> {
    pub(super) fn new(
        index: &'a SourceIndex,
        tests: &'a [SourceFile],
        imports: &'a Imports,
        sites: &[(usize, Span)],
        relevant: BTreeSet<String>,
    ) -> Self {
        Self {
            index,
            tests,
            imports,
            sites: sites
                .iter()
                .enumerate()
                .map(|(id, (file, span))| ((*file, span.start, span.end), id))
                .collect(),
            hits: Vec::new(),
            roots: Vec::new(),
            open: Vec::new(),
            visited: BTreeSet::new(),
            executed_files: BTreeSet::new(),
            dynamic_include: false,
            exhausted: false,
            overrun: false,
            file_limit: usize::MAX,
            relevant,
            alter: None,
            locals: Vec::new(),
            root: None,
            maybe: 0,
            exit: None,
            depth: 0,
            steps: 0,
            total: 0,
            testset: Vec::new(),
            memo: None,
            ineligible: 0,
            expects_throw: false,
        }
    }

    /// Reads the suite from its entry file, then every file the entry did not
    /// visibly include. Files that nothing includes are read as uncertain.
    pub(super) fn run_suite(&mut self, entry: Option<usize>) {
        let mut env = Env::new();
        if let Some(entry) = entry {
            self.file(entry, &mut env);
        }
        for id in 0..self.tests.len() {
            if self.executed_files.contains(&id) {
                continue;
            }
            let is_test_item = self
                .tests
                .get(id)
                .is_some_and(|f| f.text.contains("@testitem"));
            let uncertain = usize::from(!is_test_item && !self.dynamic_include);
            self.maybe += uncertain;
            self.file(id, &mut env.clone());
            self.maybe -= uncertain;
        }
    }

    fn file(&mut self, id: usize, env: &mut Env) {
        let tests = self.tests;
        let Some(file) = tests.get(id) else { return };
        if !self.executed_files.insert(id) {
            return;
        }
        // A file that names nothing on a route to the change adds only cost.
        let worth_reading = file.text.contains("include(")
            || self
                .relevant
                .iter()
                .any(|name| file.text.contains(name.as_str()));
        if !worth_reading {
            return;
        }
        let maybe = self.maybe;
        let outer = self.file_limit;
        self.file_limit = outer.min(self.total + STEPS_PER_FILE);
        self.run(&file.root, env, Place::Test(id));
        if self.total > self.file_limit {
            let names: Vec<String> = self
                .relevant
                .iter()
                .filter(|name| file.text.contains(name.as_str()))
                .cloned()
                .collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            self.unresolved(
                &names,
                Vec::new(),
                1,
                "this test file does more work than ripr reads",
                Place::Test(id),
            );
        }
        self.file_limit = if outer == usize::MAX {
            outer
        } else {
            outer.max(self.total + 1_000)
        };
        self.exit = None;
        self.maybe = maybe;
    }

    /// Reads one recorded call again with other arguments or an altered site.
    pub(super) fn replay(
        &self,
        key: &str,
        args: &[Val],
        keywords: &[(String, Val)],
        alter: Option<(usize, Alter)>,
    ) -> Replay {
        let mut machine = Machine {
            sites: self.sites.clone(),
            alter,
            ..Machine::new(
                self.index,
                self.tests,
                self.imports,
                &[],
                self.relevant.clone(),
            )
        };
        machine.root = Some(usize::MAX);
        let value = machine.package_call(key, args, keywords, 0, Place::Source(0));
        Replay {
            value,
            threw: matches!(machine.exit, Some(Exit::Throw)),
            hits: machine.hits,
        }
    }

    fn text(&self, place: Place) -> &'a str {
        match place {
            Place::Source(id) => self.index.files.get(id).map_or("", |f| f.text.as_str()),
            Place::Test(id) => self.tests.get(id).map_or("", |f| f.text.as_str()),
        }
    }

    fn line(&self, place: Place, ex: &Ex) -> usize {
        line_of(self.text(place), ex.span.start)
    }

    fn unresolved(
        &mut self,
        names: &[&str],
        methods: Vec<usize>,
        line: usize,
        why: &'static str,
        place: Place,
    ) {
        let concerns = names
            .iter()
            .any(|name| self.relevant.contains(name.trim_start_matches('~')));
        if !concerns {
            return;
        }
        let file = match place {
            Place::Test(id) => Some(id),
            Place::Source(_) => None,
        };
        self.open.push(Open {
            names: names
                .iter()
                .map(|n| n.trim_start_matches('~').to_string())
                .collect(),
            methods: methods.into_iter().collect(),
            file,
            line,
            why,
        });
    }

    fn run(&mut self, ex: &Ex, env: &mut Env, place: Place) -> Val {
        self.steps += 1;
        self.total += 1;
        if self.total > self.file_limit {
            return Val::Unknown;
        }
        if self.total > STEPS_PER_RUN {
            self.exhausted = true;
            return Val::Unknown;
        }
        if self.steps > STEPS_PER_CALL && self.root.is_some() {
            self.overrun = true;
            return Val::Unknown;
        }
        if self.exit.is_some() {
            return Val::Unknown;
        }
        let value = self.node(ex, env, place);
        if let Place::Source(file) = place
            && let Some(site) = self.sites.get(&(file, ex.span.start, ex.span.end)).copied()
            && !matches!(&*ex.kind, Kind::Binary(..))
        {
            self.hit(site, None);
        }
        if let Some(memo) = &mut self.memo {
            memo.insert((ex.span.start, ex.span.end), value.clone());
        }
        value
    }

    fn hit(&mut self, site: usize, operands: Option<(Val, Val)>) {
        if let Some(root) = self.root {
            self.hits.push(Hit {
                site,
                operands,
                certain: self.maybe == 0,
                root,
            });
        }
    }

    fn all(&mut self, list: &[Ex], env: &mut Env, place: Place) -> Vec<Val> {
        list.iter().map(|ex| self.run(ex, env, place)).collect()
    }

    fn node(&mut self, ex: &Ex, env: &mut Env, place: Place) -> Val {
        match &*ex.kind {
            Kind::Lit(kind, text) => value::literal(*kind, text),
            Kind::Symbol(name) => Val::Symbol(name.clone()),
            Kind::Name(name) => {
                self.visit(ex, place);
                self.lookup(name, env, place)
            }
            Kind::Field(base, name) => self.field(ex, base, name, env, place),
            Kind::Call(call) => self.call(ex, call, env, place),
            Kind::Binary(op, lhs, rhs) => self.binary(ex, op, lhs, rhs, env, place),
            Kind::Chain(operands, operators) => {
                let values = self.all(operands, env, place);
                let mut verdict = Some(true);
                for ((pair, spans), op) in values.windows(2).zip(operands.windows(2)).zip(operators)
                {
                    let ([a, b], [x, y]) = (pair, spans) else {
                        continue;
                    };
                    let mut one = value::compare(op, a, b);
                    if let Place::Source(file) = place
                        && let Some(site) =
                            self.sites.get(&(file, x.span.start, y.span.end)).copied()
                    {
                        self.hit(site, Some((a.clone(), b.clone())));
                        if self.alter.is_some_and(|(s, _)| s == site) {
                            one = one.map(|v| !v);
                        }
                    }
                    match one {
                        Some(true) => {}
                        Some(false) => {
                            verdict = Some(false);
                            break;
                        }
                        None => verdict = None,
                    }
                }
                verdict.map_or(Val::Unknown, Val::Bool)
            }
            Kind::Unary(op, inner) => {
                let inner_value = self.run(inner, env, place);
                match (op.as_str(), inner_value.num(), inner_value.truth()) {
                    ("...", ..) => match inner_value.trace() {
                        Some((id, _)) => Val::Unknown.traced(id, Carry::Part),
                        None => Val::Unknown,
                    },
                    ("!", _, Some(value)) => Val::Bool(!value),
                    ("-", Some(Num::Int(value)), _) => {
                        // The lowest fixed-width value has no negation, and an
                        // unsigned one wraps.
                        let ty = inner_value.ty().unwrap_or_else(|| Ty::of("?"));
                        match value.checked_neg().filter(|v| value::fits(&ty.name, *v)) {
                            Some(value) => self.negated(&inner_value, Num::Int(value)),
                            None => match inner_value.trace() {
                                Some((id, carry)) => Val::Typed(ty).traced(id, carry),
                                None => Val::Typed(ty),
                            },
                        }
                    }
                    ("-", Some(Num::Float(value)), _) => {
                        self.negated(&inner_value, Num::Float(-value))
                    }
                    ("+", ..) => inner_value,
                    ("-", None, _) => match (inner_value.ty(), inner_value.trace()) {
                        (Some(ty), Some((id, carry))) => Val::Typed(ty).traced(id, carry),
                        (Some(ty), None) => Val::Typed(ty),
                        (None, _) => Val::Unknown,
                    },
                    _ => Val::Unknown,
                }
            }
            Kind::If(cond, then, other) => {
                let cond = self.run(cond, env, place).truth();
                self.branch(cond, Some(then), other.as_ref(), env, place)
            }
            Kind::Block(list) => {
                let mut last = Val::Unknown;
                for item in list {
                    last = self.run(item, env, place);
                    if self.exit.is_some() {
                        break;
                    }
                }
                last
            }
            Kind::Tuple(list) => Val::Tuple(self.all(list, env, place)),
            Kind::Vect(list) => {
                let values = self.all(list, env, place);
                if list
                    .iter()
                    .any(|e| matches!(&*e.kind, Kind::Unary(op, _) if op == "..."))
                {
                    let ty = Val::Typed(Ty::array(None, 1));
                    return match values.iter().find_map(Val::trace) {
                        Some((id, _)) => ty.traced(id, Carry::Part),
                        None => ty,
                    };
                }
                // `[1, 2.0]` promotes; without one type the elements are not
                // what the source shows.
                let types: BTreeSet<_> = values.iter().map(|v| v.ty().map(|t| t.show())).collect();
                let mixed = types.len() > 1;
                if mixed && values.iter().all(|v| v.num().is_some()) {
                    let ty = values
                        .iter()
                        .filter_map(Val::ty)
                        .reduce(|a, b| value::promote(&a, &b).unwrap_or_else(|| Ty::of("?")));
                    match ty {
                        Some(ty) if ty.name != "?" => {
                            Val::Vector(values.iter().map(|v| value::convert(&ty, v)).collect())
                        }
                        _ => Val::Typed(Ty::array(None, 1)),
                    }
                } else if values.is_empty() {
                    Val::Typed(Ty::array(Some(Ty::of("Any")), 1))
                } else {
                    Val::Vector(values)
                }
            }
            Kind::Matrix(list) => {
                let values = self.all(list, env, place);
                let element = Val::Vector(values)
                    .ty()
                    .and_then(|t| t.params.into_iter().next());
                Val::Typed(Ty::array(element, 2))
            }
            Kind::Index(base, args) => self.element(base, args, env, place),
            Kind::Comprehension(body, bindings, filtered) => {
                self.comprehension(body, bindings, *filtered, env, place)
            }
            Kind::Range(list) => {
                self.all(list, env, place);
                Val::Unknown
            }
            Kind::Curly(base, params) => {
                self.visit(base, place);
                let bound: Vec<Val> = self.all(params, env, place);
                match value::type_of(ex) {
                    Some(mut ty) => {
                        for (param, bound) in ty.params.iter_mut().zip(&bound) {
                            if let Val::Type(actual) = bound.plain() {
                                *param = actual.clone();
                            }
                        }
                        Val::Type(ty)
                    }
                    None => Val::Unknown,
                }
            }
            Kind::Annot(base, ty) => {
                let ty = match self.run(ty, env, place) {
                    Val::Type(ty) => Some(ty),
                    _ => None,
                };
                match base {
                    Some(base) => match (self.run(base, env, place), ty) {
                        (Val::Unknown, Some(ty)) if ty.params.is_empty() => Val::Typed(ty),
                        (value, _) => value,
                    },
                    None => Val::Unknown,
                }
            }
            Kind::Assign(op, target, value) => self.assign(op, target, value, env, place),
            Kind::Return(value) => {
                let value = value
                    .as_ref()
                    .map_or(Val::Typed(Ty::of("Nothing")), |v| self.run(v, env, place));
                if self.exit.is_none() {
                    self.exit = Some(Exit::Return(value));
                }
                Val::Unknown
            }
            Kind::Jump => {
                self.exit = Some(Exit::Jump);
                Val::Unknown
            }
            Kind::For(bindings, body) => {
                self.for_loop(bindings, body, env, place);
                Val::Typed(Ty::of("Nothing"))
            }
            Kind::While(cond, body) => {
                forget_assigned(body, env);
                self.maybe += 1;
                self.run(cond, env, place);
                self.run(body, env, place);
                self.after_uncertain();
                self.maybe -= 1;
                forget_assigned(body, env);
                Val::Typed(Ty::of("Nothing"))
            }
            Kind::Def(def) => {
                if let (Some(name), Place::Test(file)) = (&def.name, place) {
                    if def.qualifier.is_none() && !self.is_package_name(name) {
                        let again = matches!(env.get(name), Some(Val::Local(_)));
                        self.locals.push((Arc::new((**def).clone()), file));
                        let value = if again {
                            Val::Unknown
                        } else {
                            Val::Local(self.locals.len() - 1)
                        };
                        env.insert(name.clone(), value);
                    }
                } else if let (Some(name), Place::Source(_)) = (&def.name, place) {
                    env.insert(name.clone(), Val::Unknown);
                }
                Val::Unknown
            }
            Kind::Macro(name, args) => self.macro_call(ex, name, args, env, place),
            Kind::Const(inner) => self.run(inner, env, place),
            Kind::Module(_, body) => {
                self.run(body, env, place);
                Val::Unknown
            }
            Kind::Struct(name, ..) if matches!(place, Place::Test(_)) => {
                env.insert(name.clone(), Val::Type(Ty::of(name)));
                Val::Unknown
            }
            Kind::Quote(_)
            | Kind::Import(..)
            | Kind::Export(_)
            | Kind::Struct(..)
            | Kind::Abstract(..) => Val::Unknown,
            Kind::Other(list) => {
                // Comprehensions, closures, `try`, indexing and the rest.
                self.maybe += 1;
                let values = self.all(list, env, place);
                self.after_uncertain();
                self.maybe -= 1;
                match values.iter().find_map(Val::trace) {
                    Some((id, _)) => Val::Unknown.traced(id, Carry::Part),
                    None => Val::Unknown,
                }
            }
        }
    }

    fn element(&mut self, base: &Ex, args: &[Ex], env: &mut Env, place: Place) -> Val {
        let base = self.run(base, env, place);
        let args = self.all(args, env, place);
        if let Val::Type(ty) = base.plain() {
            return if args.is_empty() {
                Val::Typed(Ty::array(Some(ty.clone()), 1))
            } else {
                Val::Vector(args.iter().map(|arg| value::convert(ty, arg)).collect())
            };
        }
        let found = match (base.plain(), args.as_slice()) {
            (Val::Vector(items) | Val::Tuple(items), [index]) => match index.num() {
                Some(Num::Int(at)) => usize::try_from(at.saturating_sub(1))
                    .ok()
                    .and_then(|at| items.get(at).cloned())
                    .unwrap_or(Val::Unknown),
                _ => Val::Unknown,
            },
            _ => Val::Unknown,
        };
        match base.trace() {
            Some((id, _)) => found.traced(id, Carry::Part),
            None => found,
        }
    }

    fn comprehension(
        &mut self,
        body: &Ex,
        bindings: &[(Ex, Ex)],
        filtered: bool,
        env: &mut Env,
        place: Place,
    ) -> Val {
        let mut inner = env.clone();
        if let ([(var, iter)], false) = (bindings, filtered) {
            let values = self.run(iter, &mut inner, place);
            if let Some(items) = values.items(MAX_LOOP) {
                let mut out = Vec::new();
                for item in items {
                    bind(var, &item, &mut inner);
                    out.push(self.run(body, &mut inner, place));
                }
                return Val::Vector(out);
            }
        }
        self.maybe += 1;
        for (var, iter) in bindings {
            self.run(iter, &mut inner, place);
            bind(var, &Val::Unknown, &mut inner);
        }
        let value = self.run(body, &mut inner, place);
        self.exit = None;
        self.maybe -= 1;
        match value.trace() {
            Some((id, _)) => Val::Unknown.traced(id, Carry::Part),
            None => Val::Unknown,
        }
    }

    fn negated(&self, value: &Val, num: Num) -> Val {
        let out = match value.ty() {
            Some(ty) => Val::Num(ty, num),
            None => Val::Unknown,
        };
        match value.trace() {
            Some((id, carry)) => out.traced(id, carry),
            None => out,
        }
    }

    /// Leaving through an unknown branch means later code may not run.
    fn after_uncertain(&mut self) {
        if self.exit.take().is_some_and(|exit| self.may_skip(&exit)) {
            self.maybe += 1;
        }
    }

    /// A guard that throws did not fire if the call returned, and a passing
    /// test shows it did unless the test expects an exception.
    fn may_skip(&self, exit: &Exit) -> bool {
        self.expects_throw || !matches!(exit, Exit::Throw)
    }

    fn visit(&mut self, ex: &Ex, place: Place) {
        if let Place::Test(file) = place {
            self.visited.insert((file, ex.span.start));
        }
    }

    fn branch(
        &mut self,
        cond: Option<bool>,
        then: Option<&Ex>,
        other: Option<&Ex>,
        env: &mut Env,
        place: Place,
    ) -> Val {
        match cond {
            Some(true) => then.map_or(Val::Bool(true), |then| self.run(then, env, place)),
            Some(false) => match other {
                Some(other) => self.run(other, env, place),
                None => Val::Typed(Ty::of("Nothing")),
            },
            None => {
                let before = self.maybe;
                let mut left = env.clone();
                let mut right = env.clone();
                let mut exits = false;
                let mut values = Vec::new();
                for (body, env) in [(then, &mut left), (other, &mut right)] {
                    self.maybe = before + 1;
                    if let Some(body) = body {
                        values.push(self.run(body, env, place));
                    }
                    exits |= self.exit.take().is_some_and(|exit| self.may_skip(&exit))
                        || self.maybe > before + 1;
                }
                // Stays raised until the enclosing method returns.
                self.maybe = before + usize::from(exits);
                for (name, slot) in env.iter_mut() {
                    let same = match (left.get(name), right.get(name)) {
                        (Some(a), Some(b)) => a.equal(b) == Some(true) && a.ty() == b.ty(),
                        _ => false,
                    };
                    if !same {
                        let kept = match (left.get(name), right.get(name)) {
                            (Some(a), Some(b)) if a.ty().is_some() && a.ty() == b.ty() => a.ty(),
                            _ => None,
                        };
                        let untouched = left.get(name).is_some_and(|a| shares(a, slot))
                            && right.get(name).is_some_and(|b| shares(b, slot));
                        if !untouched {
                            *slot = kept.map_or(Val::Unknown, Val::Typed);
                        }
                    }
                }
                match values.as_slice() {
                    [a, b] if a.equal(b) == Some(true) => a.clone(),
                    [a, b] if a.ty().is_some() && a.ty() == b.ty() => {
                        a.ty().map_or(Val::Unknown, Val::Typed)
                    }
                    _ => Val::Unknown,
                }
            }
        }
    }

    fn binary(
        &mut self,
        ex: &Ex,
        op: &str,
        lhs: &Ex,
        rhs: &Ex,
        env: &mut Env,
        place: Place,
    ) -> Val {
        let site = match place {
            Place::Source(file) => self.sites.get(&(file, ex.span.start, ex.span.end)).copied(),
            Place::Test(_) => None,
        };
        let left = self.run(lhs, env, place);
        if matches!(op, "&&" | "||") {
            let known = left.truth();
            if let Some(site) = site {
                self.hit(site, Some((left.clone(), Val::Unknown)));
            }
            let run_right = known.map(|value| value == (op == "&&"));
            return match run_right {
                Some(false) => left,
                Some(true) => self.run(rhs, env, place),
                None => self.branch(None, Some(rhs), None, env, place),
            };
        }
        let right = self.run(rhs, env, place);
        if self.exit.is_some() {
            return Val::Unknown;
        }
        if let Some(site) = site {
            self.hit(site, Some((left.clone(), right.clone())));
        }
        let altered = site.is_some() && self.alter.map(|(s, _)| s) == site;
        self.visit(ex, place);
        if site.is_none()
            && let Some(value) = self.operator_call(ex, op, &left, &right, env, place)
        {
            return value;
        }
        if op == ":" {
            return match (left.num(), right.num()) {
                (Some(Num::Int(a)), Some(Num::Int(b))) => Val::Range(a, b),
                _ => Val::Typed(Ty::of("UnitRange")),
            };
        }
        if value::is_comparison(op) || matches!(op, "==" | "===" | "!=" | "!==" | "≠" | "≢") {
            return match value::compare(op, &left, &right) {
                Some(value) => Val::Bool(value != altered),
                None => Val::Typed(Ty::of("Bool")),
            };
        }
        let used = match (altered, op) {
            (true, "+") => "-",
            (true, "-") => "+",
            (true, "*") => "/",
            (true, "/") => "*",
            _ => op,
        };
        let out = value::arithmetic(used, &left, &right).unwrap_or(Val::Unknown);
        match (left.trace(), right.trace()) {
            (Some((id, carry)), None) | (None, Some((id, carry))) => {
                let carry = if matches!(op, "+" | "-") {
                    carry
                } else {
                    Carry::Part
                };
                out.traced(id, carry)
            }
            (Some((id, _)), Some(_)) => out.traced(id, Carry::Part),
            (None, None) => out,
        }
    }

    /// `a op b` where the package defines or extends the operator and the
    /// operands are not both plain numbers, which Base handles.
    fn operator_call(
        &mut self,
        ex: &Ex,
        op: &str,
        left: &Val,
        right: &Val,
        env: &mut Env,
        place: Place,
    ) -> Option<Val> {
        let (op, broadcast) = match op.strip_prefix('.') {
            Some(inner) if !inner.is_empty() && !inner.starts_with('.') => (inner, true),
            _ => (op, false),
        };
        let name = operator_function(op);
        let own = match place {
            Place::Source(_) => true,
            Place::Test(_) => {
                self.imports.names.contains_key(op)
                    || self.imports.using_package && self.index.exports.contains(op)
            }
        };
        let key = [name.to_string(), format!("~{name}")]
            .into_iter()
            .filter(|key| own || key.starts_with('~'))
            .find(|key| self.index.has_function(key))?;
        let numeric = |value: &Val| {
            value
                .ty()
                .is_some_and(|ty| value::is_type_name(&ty.name) && !ty.name.contains("Array"))
        };
        if key.starts_with('~') && numeric(left) && numeric(right) {
            return None;
        }
        if broadcast {
            let line = self.line(place, ex);
            self.unresolved(
                &[&key],
                Vec::new(),
                line,
                "broadcast operator on values ripr does not follow",
                place,
            );
            return None;
        }
        Some(self.apply(
            ex,
            &Val::Package(key),
            &[left.clone(), right.clone()],
            &[],
            env,
            place,
        ))
    }

    fn assign(&mut self, op: &str, target: &Ex, value: &Ex, env: &mut Env, place: Place) -> Val {
        let mut result = self.run(value, env, place);
        if self.exit.is_some() {
            return Val::Unknown;
        }
        if op != "=" {
            let current = self.run(target, env, place);
            let base = op.trim_end_matches('=');
            result = value::arithmetic(base, &current, &result).unwrap_or(Val::Unknown);
        }
        bind(target, &result, env);
        if !matches!(&*target.kind, Kind::Name(_) | Kind::Tuple(_)) {
            // An element or field changed: the container's contents are unread.
            let mut base = target;
            while let Kind::Field(inner, _) | Kind::Annot(Some(inner), _) = &*base.kind {
                base = inner;
            }
            if let Kind::Index(first, _) = &*base.kind {
                self.run(target, env, place);
                degrade(first, env);
            } else if let Kind::Annot(Some(name), _) = &*target.kind {
                bind(name, &result, env);
            }
        }
        result
    }

    fn for_loop(&mut self, bindings: &[(Ex, Ex)], body: &Ex, env: &mut Env, place: Place) {
        let Some(((var, iter), rest)) = bindings.split_first() else {
            self.run(body, env, place);
            return;
        };
        let values = self.run(iter, env, place);
        match values.items(MAX_LOOP) {
            Some(items) => {
                let mut left = false;
                for item in items {
                    if !matches!(place, Place::Test(_)) || rest.is_empty() {
                        self.steps += 1;
                    }
                    self.maybe += usize::from(left);
                    bind(var, &item, env);
                    self.for_loop(rest, body, env, place);
                    self.maybe -= usize::from(left);
                    match self.exit {
                        Some(Exit::Jump) => {
                            // `break` and `continue` are not told apart.
                            self.exit = None;
                            left = true;
                        }
                        Some(_) => return,
                        None => {}
                    }
                }
            }
            None => {
                forget_assigned(body, env);
                bind(var, &Val::Unknown, env);
                self.maybe += 1;
                self.for_loop(rest, body, env, place);
                self.after_uncertain();
                self.maybe -= 1;
                forget_assigned(body, env);
            }
        }
    }

    fn is_package_name(&self, name: &str) -> bool {
        self.imports.names.contains_key(name)
    }

    fn package_value(&self, name: &str) -> Option<Val> {
        let index = self.index;
        if index.structs.contains(name) || index.types.contains_key(name) {
            return Some(Val::Type(Ty::of(name)));
        }
        index.key_in_source(name).map(Val::Package)
    }

    fn lookup(&mut self, name: &str, env: &Env, place: Place) -> Val {
        if let Some(value) = env.get(name) {
            return value.clone();
        }
        let index = self.index;
        let found = match place {
            Place::Source(_) => self.package_value(name).or_else(|| {
                let (file, value) = index.constants.get(name)?;
                if self.depth >= MAX_DEPTH {
                    return None;
                }
                self.depth += 1;
                let memo = self.memo.take();
                let value = self.run(value, &mut Env::new(), Place::Source(*file));
                self.memo = memo;
                self.depth -= 1;
                Some(value)
            }),
            Place::Test(_) => {
                if let Some(original) = self.imports.names.get(name).cloned() {
                    self.package_value(&original)
                } else if self.imports.using_package && index.exports.contains(name) {
                    self.package_value(name)
                } else {
                    let extension = format!("~{name}");
                    index
                        .has_function(&extension)
                        .then_some(Val::Package(extension))
                }
            }
        };
        found.unwrap_or_else(|| {
            value::constant(name).unwrap_or_else(|| {
                if value::is_type_name(name) {
                    Val::Type(Ty::of(name))
                } else {
                    Val::Other(name.to_string())
                }
            })
        })
    }

    fn field(&mut self, ex: &Ex, base: &Ex, name: &str, env: &mut Env, place: Place) -> Val {
        let module = dotted(base);
        let bound = base
            .name()
            .is_some_and(|n| env.contains_key(n) && !self.imports.modules.contains(n));
        if let Some(module) = module.filter(|_| !bound) {
            let first = module.split('.').next().unwrap_or("");
            self.visit(ex, place);
            if self.imports.modules.contains(first) || first == self.index.package {
                if let Some(value) = self.package_value(name) {
                    return value;
                }
                return Val::Other(name.to_string());
            }
            if first.chars().next().is_some_and(char::is_uppercase) {
                let extension = format!("~{name}");
                if self.index.has_function(&extension) {
                    return Val::Package(extension);
                }
                return value::constant(name).unwrap_or_else(|| {
                    if value::is_type_name(name) {
                        Val::Type(Ty::of(name))
                    } else {
                        Val::Other(name.to_string())
                    }
                });
            }
        }
        self.visit(ex, place);
        match self.run(base, env, place).trace() {
            Some((id, _)) => Val::Unknown.traced(id, Carry::Part),
            None => Val::Unknown,
        }
    }

    fn call(&mut self, ex: &Ex, call: &Call, env: &mut Env, place: Place) -> Val {
        let callee = self.run(&call.callee, env, place);
        let mut args = Vec::new();
        let mut open_args = false;
        for arg in &call.args {
            if let Kind::Unary(op, inner) = &*arg.kind
                && op == "..."
            {
                match self.run(inner, env, place).items(MAX_LOOP) {
                    Some(items) => args.extend(items),
                    None => open_args = true,
                }
            } else {
                args.push(self.run(arg, env, place));
            }
        }
        let mut keywords = Vec::new();
        for (name, value) in &call.keywords {
            let value = self.run(value, env, place);
            keywords.push((name.clone().unwrap_or_default(), value));
        }
        if self.exit.is_some() {
            return Val::Unknown;
        }
        let line = self.line(place, ex);
        // A package function handed to code the reader does not follow.
        let followed = matches!(&callee, Val::Local(_) | Val::Package(_))
            || matches!(&callee, Val::Other(n) if matches!(n.as_str(), "map" | "foreach" | "all" | "any" | "isa" | "tuple" | "typeof" | "string"));
        if !followed {
            for value in args.iter().chain(keywords.iter().map(|(_, v)| v)) {
                if let Val::Package(key) = value.plain() {
                    let key = key.clone();
                    self.unresolved(
                        &[&key],
                        Vec::new(),
                        line,
                        "passed as a value to code ripr does not follow",
                        place,
                    );
                }
            }
        }
        if name_mutates(&call.callee) {
            call.args.iter().for_each(|arg| degrade(arg, env));
        }
        if open_args {
            let trace = args.iter().find_map(Val::trace);
            if let Val::Package(key) = callee.plain() {
                let key = key.clone();
                self.unresolved(
                    &[&key],
                    Vec::new(),
                    line,
                    "called with splatted arguments",
                    place,
                );
            }
            return trace.map_or(Val::Unknown, |(id, _)| Val::Unknown.traced(id, Carry::Part));
        }
        if call.broadcast {
            let width = args.iter().find_map(|a| match a.plain() {
                Val::Vector(items) | Val::Tuple(items) => Some(items.len()),
                range @ Val::Range(..) => range.items(MAX_LOOP).map(|items| items.len()),
                _ => None,
            });
            let opaque = args
                .iter()
                .any(|a| a.ty().is_none_or(|t| t.name.contains("Array")))
                && args.iter().any(|a| {
                    !matches!(a.plain(), Val::Vector(_) | Val::Range(..))
                        && a.num().is_none()
                        && a.ty().is_none_or(|t| t.name.contains("Array"))
                });
            match width {
                Some(width) if width <= MAX_LOOP && !opaque => {
                    let mut out = Vec::new();
                    for i in 0..width {
                        let row: Vec<Val> = args
                            .iter()
                            .map(|a| match a.plain() {
                                Val::Vector(items) | Val::Tuple(items) => items
                                    .get(i)
                                    .or(items.first())
                                    .cloned()
                                    .unwrap_or(Val::Unknown),
                                range @ Val::Range(..) => range
                                    .items(MAX_LOOP)
                                    .and_then(|items| items.get(i).cloned())
                                    .unwrap_or(Val::Unknown),
                                other => other.clone(),
                            })
                            .collect();
                        out.push(self.apply(ex, &callee, &row, &keywords, env, place));
                        self.exit = None;
                    }
                    return Val::Vector(out);
                }
                None if !opaque => {}
                _ => {
                    if let Val::Package(key) = callee.plain() {
                        let key = key.clone();
                        self.unresolved(
                            &[&key],
                            Vec::new(),
                            line,
                            "broadcast over values ripr could not read",
                            place,
                        );
                    }
                    return Val::Unknown;
                }
            }
        }
        if let Some((params, body)) = &call.do_body {
            return self.do_block(&callee, &args, params, body, env, place);
        }
        self.apply(ex, &callee, &args, &keywords, env, place)
    }

    fn do_block(
        &mut self,
        callee: &Val,
        args: &[Val],
        params: &[Param],
        body: &Ex,
        env: &mut Env,
        place: Place,
    ) -> Val {
        let name = match callee {
            Val::Other(name) | Val::Package(name) => name.as_str(),
            _ => "",
        };
        // These run their block exactly once.
        let once = matches!(
            name,
            "setprecision"
                | "setrounding"
                | "withenv"
                | "mktemp"
                | "mktempdir"
                | "open"
                | "cd"
                | "redirect_stdout"
                | "redirect_stderr"
                | "with_logger"
                | "lock"
                | "let"
        );
        let mut inner = env.clone();
        if matches!(name, "foreach" | "map")
            && let [only] = args
            && let Some(items) = only.items(MAX_LOOP)
        {
            for item in &items {
                if let [param] = params {
                    bind_param(param, item, &mut inner);
                }
                self.run(body, &mut inner, place);
                self.after_uncertain();
            }
            return Val::Unknown;
        }
        for param in params {
            bind_param(param, &Val::Unknown, &mut inner);
        }
        let before = self.maybe;
        self.maybe += usize::from(!once);
        self.run(body, &mut inner, place);
        self.exit = None;
        self.maybe = before;
        Val::Unknown
    }

    fn apply(
        &mut self,
        ex: &Ex,
        callee: &Val,
        args: &[Val],
        keywords: &[(String, Val)],
        env: &mut Env,
        place: Place,
    ) -> Val {
        match callee.plain().clone() {
            Val::Package(key) => self.recorded(ex, &key, args, keywords, place),
            Val::Type(ty) if self.index.structs.contains(&ty.name) => {
                self.recorded(ex, &ty.name.clone(), args, keywords, place);
                Val::Typed(Ty {
                    name: ty.name,
                    params: Vec::new(),
                })
            }
            // A type the tests define: only its name is known.
            Val::Type(ty) if self.index.test_types.contains(&ty.name) => {
                Val::Typed(Ty::of(&ty.name))
            }
            Val::Type(ty) => match args {
                [one] => {
                    let out = value::convert(&ty, one);
                    match one.trace() {
                        Some((id, carry)) => out.traced(id, carry),
                        None => out,
                    }
                }
                _ => Val::Typed(ty),
            },
            Val::Local(id) => self.local(id, args, keywords, env),
            Val::Other(name) => self.other(&name, args, env, place),
            _ => {
                if args.iter().any(|a| matches!(a.plain(), Val::Local(_))) {
                    self.maybe += 1;
                    self.after_uncertain();
                    self.maybe -= 1;
                }
                Val::Unknown
            }
        }
    }

    fn other(&mut self, name: &str, args: &[Val], env: &mut Env, place: Place) -> Val {
        match name {
            "throw" | "error" | "rethrow" => {
                self.exit = Some(Exit::Throw);
                Val::Unknown
            }
            "include" => {
                self.include(args, env, place);
                Val::Unknown
            }
            "ifelse" => match args {
                [cond, a, b] => match cond.truth() {
                    Some(true) => a.clone(),
                    Some(false) => b.clone(),
                    None => match (a.ty(), a.ty() == b.ty()) {
                        (Some(ty), true) => Val::Typed(ty),
                        _ => Val::Unknown,
                    },
                },
                _ => Val::Unknown,
            },
            "map" | "foreach" | "all" | "any" if args.len() == 2 => {
                let (Some(f), Some(items)) =
                    (args.first(), args.get(1).and_then(|a| a.items(MAX_LOOP)))
                else {
                    if let Some(Val::Package(key)) = args.first().map(Val::plain) {
                        let key = key.clone();
                        self.unresolved(
                            &[&key],
                            Vec::new(),
                            0,
                            "mapped over values ripr could not read",
                            place,
                        );
                    }
                    return traced_part(args);
                };
                let f = f.clone();
                if !matches!(f, Val::Package(_)) {
                    return traced_part(args);
                }
                let at = Ex {
                    span: 0..0,
                    kind: Arc::new(Kind::Jump),
                };
                let out = items
                    .iter()
                    .map(|item| self.apply(&at, &f, std::slice::from_ref(item), &[], env, place))
                    .collect();
                Val::Vector(out)
            }
            _ => {
                let plain = value::builtin(name, args);
                match args.iter().find_map(Val::trace) {
                    Some((id, carry)) => {
                        let whole = matches!(name, "collect" | "float" | "copy" | "identity");
                        plain.traced(id, if whole { carry } else { Carry::Part })
                    }
                    None => plain,
                }
            }
        }
    }

    fn include(&mut self, args: &[Val], env: &mut Env, place: Place) {
        let Place::Test(from) = place else { return };
        let [Val::Str(target)] = args else {
            self.dynamic_include = true;
            return;
        };
        if target.contains('$') {
            self.dynamic_include = true;
            return;
        }
        let base = self.tests.get(from).map_or("", |f| f.path.as_str());
        let path = join(base, target);
        match self.tests.iter().position(|f| f.path == path) {
            Some(id) => self.file(id, env),
            None => self.dynamic_include = true,
        }
    }

    fn local(&mut self, id: usize, args: &[Val], keywords: &[(String, Val)], env: &Env) -> Val {
        let Some((def, file)) = self.locals.get(id).cloned() else {
            return Val::Unknown;
        };
        if self.depth >= MAX_DEPTH {
            self.exhausted = true;
            return Val::Unknown;
        }
        let mut inner = env.clone();
        bind_params(&def, args, keywords, &mut inner);
        let Some(body) = &def.body else {
            return Val::Unknown;
        };
        self.depth += 1;
        let before = self.maybe;
        let memo = self.memo.take();
        let last = self.run(body, &mut inner, Place::Test(file));
        self.memo = memo;
        self.maybe = before;
        self.depth -= 1;
        match self.exit.take() {
            Some(Exit::Return(value)) => value,
            Some(other) => {
                self.exit = Some(other);
                Val::Unknown
            }
            None => last,
        }
    }

    /// A package call; one written in a test starts a recorded root.
    fn recorded(
        &mut self,
        ex: &Ex,
        key: &str,
        args: &[Val],
        keywords: &[(String, Val)],
        place: Place,
    ) -> Val {
        let line = self.line(place, ex);
        let Place::Test(file) = place else {
            return self.package_call(key, args, keywords, line, place);
        };
        let types: Vec<Option<Ty>> = args.iter().map(Val::ty).collect();
        let text = slice(self.text(place), &ex.span)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let qualified = match &*ex.kind {
            Kind::Call(call) => slice(self.text(place), &call.callee.span).to_string(),
            _ => key.trim_start_matches('~').to_string(),
        };
        let id = self.roots.len();
        self.roots.push(Root {
            key: key.to_string(),
            args: args.iter().map(|a| a.plain().clone()).collect(),
            keywords: keywords.to_vec(),
            text,
            file,
            line,
            testset: self.testset.clone(),
            selection: self.index.select(key, &types),
            entered: BTreeMap::new(),
            oracles: Vec::new(),
            qualified,
        });
        let outer = self.root.replace(id);
        let steps = std::mem::take(&mut self.steps);
        self.maybe += self.ineligible;
        let value = self.package_call(key, args, keywords, line, place);
        self.maybe -= self.ineligible;
        self.steps = steps;
        self.root = outer;
        if std::mem::take(&mut self.overrun) {
            self.unresolved(
                &[key],
                Vec::new(),
                line,
                "the call does more work than ripr reads",
                place,
            );
        }
        if matches!(self.exit, Some(Exit::Throw)) {
            self.exit = None;
        }
        value.traced(id, Carry::Whole)
    }

    fn package_call(
        &mut self,
        key: &str,
        args: &[Val],
        keywords: &[(String, Val)],
        line: usize,
        place: Place,
    ) -> Val {
        let types: Vec<Option<Ty>> = args.iter().map(Val::ty).collect();
        match self.index.select(key, &types) {
            Selection::None => {
                // Another module's method, or a call that raises MethodError.
                if key.starts_with('~') {
                    value::builtin(key.trim_start_matches('~'), args)
                } else {
                    Val::Unknown
                }
            }
            Selection::Selected(id) => self.enter(id, args, keywords, line, place),
            Selection::Unresolved(ids) => {
                self.unresolved(
                    &[key],
                    ids.clone(),
                    line,
                    "the selected method depends on types ripr could not read",
                    place,
                );
                if ids.len() <= MAX_CANDIDATES {
                    for id in ids {
                        let before = self.maybe;
                        self.maybe += 1;
                        self.enter(id, args, keywords, line, place);
                        self.exit = None;
                        self.maybe = before;
                    }
                }
                Val::Unknown
            }
        }
    }

    fn enter(
        &mut self,
        id: usize,
        args: &[Val],
        keywords: &[(String, Val)],
        line: usize,
        place: Place,
    ) -> Val {
        let index = self.index;
        let Some(method) = index.methods.get(id) else {
            return Val::Unknown;
        };
        if let Some(root) = self.root.and_then(|root| self.roots.get_mut(root)) {
            let certain = self.maybe == 0;
            let entry = root.entered.entry(id).or_insert(certain);
            *entry |= certain;
        }
        let Some(body) = &method.def.body else {
            return Val::Unknown;
        };
        // Reading an unrelated package function costs time and adds nothing,
        // except where a followed method needs its value.
        if self.depth == 0 && !self.relevant.contains(&method.name) {
            return Val::Unknown;
        }
        if method.generated == Some("`@generated`") {
            return Val::Unknown;
        }
        if self.depth >= MAX_DEPTH {
            self.unresolved(
                &[&method.key],
                vec![id],
                line,
                "the call chain is longer than ripr follows",
                place,
            );
            return Val::Unknown;
        }
        let mut env = Env::new();
        let here = Place::Source(method.file);
        self.depth += 1;
        let before = self.maybe;
        let memo = self.memo.take();
        for (position, param) in method.def.params.iter().enumerate() {
            if param.vararg {
                let rest = args.get(position..).unwrap_or(&[]).to_vec();
                bind_param(param, &Val::Tuple(rest), &mut env);
            } else if let Some(arg) = args.get(position) {
                let mut arg = arg.plain().clone();
                if matches!(arg, Val::Unknown | Val::Other(_))
                    && let Some(ty) = param.ty.as_ref().and_then(value::type_of)
                    && ty.params.is_empty()
                    && value::integer(&ty.name)
                {
                    arg = Val::Typed(ty);
                }
                bind_param(param, &arg, &mut env);
                bind_where(param, &arg, &method.def, &mut env);
            } else if let Some(default) = &param.default {
                let value = self.run(default, &mut env, here);
                bind_param(param, &value, &mut env);
            }
        }
        for param in &method.def.keywords {
            let Some(name) = &param.name else { continue };
            let value = match keywords.iter().find(|(given, _)| given == name) {
                Some((_, value)) => value.clone(),
                None => match &param.default {
                    Some(default) => self.run(default, &mut env, here),
                    None => Val::Unknown,
                },
            };
            env.insert(name.clone(), value);
        }
        let last = self.run(body, &mut env, here);
        self.memo = memo;
        let settled = self.maybe == before;
        self.maybe = before;
        self.depth -= 1;
        match self.exit.take() {
            Some(Exit::Return(value)) if settled => value,
            Some(Exit::Return(_)) => Val::Unknown,
            Some(other) => {
                self.exit = Some(other);
                Val::Unknown
            }
            None if settled => last,
            None => Val::Unknown,
        }
    }

    fn macro_call(&mut self, ex: &Ex, name: &str, args: &[Ex], env: &mut Env, place: Place) -> Val {
        let in_test = matches!(place, Place::Test(_));
        let test_macro =
            in_test && self.imports.test_macros && !self.imports.shadowed_macros.contains(name);
        match name {
            "testset" | "testitem" | "safetestset" | "testmodule" if in_test => {
                let mut label = None;
                let mut body = Vec::new();
                for arg in args {
                    match &*arg.kind {
                        Kind::Lit(_, text) => label = Some(text.clone()),
                        Kind::Assign(..) | Kind::Name(_) | Kind::Field(..) => {}
                        _ => body.push(arg),
                    }
                }
                self.testset
                    .push(label.unwrap_or_else(|| "testset".to_string()));
                let mut inner = env.clone();
                let before = self.maybe;
                for arg in body {
                    self.run(arg, &mut inner, place);
                }
                self.exit = None;
                self.maybe = before;
                self.testset.pop();
                Val::Unknown
            }
            "test" | "test_broken" | "test_skip" | "test_throws" | "test_nowarn" | "test_logs"
            | "test_warn" | "test_deprecated"
                if in_test =>
            {
                self.assertion(ex, name, args, env, place, test_macro);
                Val::Unknown
            }
            "inferred" => args
                .last()
                .map_or(Val::Unknown, |arg| self.run(arg, env, place)),
            "inbounds" | "inline" | "noinline" | "views" | "view" | "fastmath" | "simd"
            | "static" | "assert" | "time" | "suppress" | "show" | "info" | "debug" | "warn" => {
                let mut last = Val::Unknown;
                for arg in args {
                    last = self.run(arg, env, place);
                }
                last
            }
            "big_str" => match args.first().map(|a| self.run(a, env, place)) {
                Some(Val::Str(text)) => match text.replace('_', "").parse::<i128>() {
                    Ok(value) => Val::Num(Ty::of("BigInt"), Num::Int(value)),
                    Err(_) => value::convert(&Ty::of("BigFloat"), &Val::Str(text)),
                },
                _ => Val::Unknown,
            },
            _ => {
                // An unread macro may assign anything it mentions.
                args.iter().for_each(|arg| forget_assigned(arg, env));
                Val::Unknown
            }
        }
    }

    fn assertion(
        &mut self,
        ex: &Ex,
        name: &str,
        args: &[Ex],
        env: &mut Env,
        place: Place,
        trusted: bool,
    ) {
        let switched = |key: &str| {
            args.iter().any(|arg| {
                matches!(&*arg.kind, Kind::Assign(_, target, value)
                    if target.name() == Some(key)
                        && !matches!(&*value.kind, Kind::Lit(_, text) if text == "false"))
            })
        };
        let inactive = matches!(name, "test_broken" | "test_skip")
            || switched("broken")
            || switched("skip")
            || !trusted
            // Expecting no applicable method is not a test of any method.
            || name == "test_throws"
                && args.first().and_then(dotted).is_some_and(|t| t.ends_with("MethodError"));
        let plain: Vec<&Ex> = args
            .iter()
            .filter(|a| !matches!(&*a.kind, Kind::Assign(..)))
            .collect();
        let options: Vec<(String, Val)> = args
            .iter()
            .filter_map(|a| match &*a.kind {
                Kind::Assign(_, target, value) => {
                    let name = target.name()?.to_string();
                    Some((name, self.run(value, env, place)))
                }
                _ => None,
            })
            .collect();
        self.ineligible += usize::from(inactive);
        let outer_expectation = self.expects_throw;
        self.expects_throw |= name == "test_throws";
        let first_root = self.roots.len();
        let memo = self.memo.replace(HashMap::new());
        let mut subject = None;
        for (position, arg) in plain.iter().enumerate() {
            if position == 0 && name == "test_throws" && plain.len() > 1 {
                self.visit(arg, place);
                continue;
            }
            self.run(arg, env, place);
            self.exit = None;
            subject = Some(*arg);
        }
        let seen = std::mem::replace(&mut self.memo, memo).unwrap_or_default();
        self.ineligible -= usize::from(inactive);
        self.expects_throw = outer_expectation;
        let (Some(subject), false) = (subject, inactive) else {
            return;
        };
        let line = self.line(place, ex);
        let text = slice(self.text(place), &ex.span)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if name == "test_throws" {
            let expected = plain.first().map_or(String::new(), |t| {
                slice(self.text(place), &t.span).to_string()
            });
            for id in first_root..self.roots.len() {
                if let Some(root) = self.roots.get_mut(id) {
                    root.oracles
                        .push((Oracle::Throws(expected.clone()), text.clone(), line));
                }
            }
            return;
        }
        if name != "test" {
            return;
        }
        let mut found = Vec::new();
        super::oracle::observe(subject, &seen, &options, &mut found);
        for (id, oracle) in found {
            if let Some(root) = self.roots.get_mut(id) {
                let entry = (oracle, text.clone(), line);
                if !root.oracles.contains(&entry) {
                    root.oracles.push(entry);
                }
            }
        }
    }
}

fn traced_part(args: &[Val]) -> Val {
    match args.iter().find_map(Val::trace) {
        Some((id, _)) => Val::Unknown.traced(id, Carry::Part),
        None => Val::Unknown,
    }
}

fn shares(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Local(x), Val::Local(y)) => x == y,
        (Val::Package(x), Val::Package(y)) | (Val::Other(x), Val::Other(y)) => x == y,
        (Val::Type(x), Val::Type(y)) | (Val::Typed(x), Val::Typed(y)) => x == y,
        (Val::Traced(x, ..), Val::Traced(y, ..)) => x == y,
        (Val::Unknown, Val::Unknown) => true,
        _ => a.equal(b) == Some(true),
    }
}

fn bind(target: &Ex, value: &Val, env: &mut Env) {
    match &*target.kind {
        Kind::Name(name) => {
            env.insert(name.clone(), value.clone());
        }
        Kind::Tuple(targets) => {
            let items = match value.plain() {
                Val::Tuple(items) | Val::Vector(items) if items.len() >= targets.len() => {
                    Some(items.clone())
                }
                _ => None,
            };
            for (i, target) in targets.iter().enumerate() {
                let part = items
                    .as_ref()
                    .and_then(|items| items.get(i).cloned())
                    .unwrap_or(Val::Unknown);
                let part = match value.trace() {
                    Some((id, _)) => part.traced(id, Carry::Part),
                    None => part,
                };
                bind(target, &part, env);
            }
        }
        Kind::Annot(Some(inner), _) => bind(inner, value, env),
        _ => {}
    }
}

fn bind_param(param: &Param, value: &Val, env: &mut Env) {
    if let Some(name) = &param.name {
        env.insert(name.clone(), value.clone());
    }
}

fn bind_params(def: &Def, args: &[Val], keywords: &[(String, Val)], env: &mut Env) {
    for (position, param) in def.params.iter().enumerate() {
        let value = if param.vararg {
            Val::Tuple(args.get(position..).unwrap_or(&[]).to_vec())
        } else {
            args.get(position).cloned().unwrap_or(Val::Unknown)
        };
        bind_param(param, &value, env);
        bind_where(param, &value, def, env);
    }
    for param in &def.keywords {
        let given = param
            .name
            .as_ref()
            .and_then(|name| keywords.iter().find(|(given, _)| given == name));
        bind_param(param, &given.map_or(Val::Unknown, |(_, v)| v.clone()), env);
    }
}

/// `x::T` or `::Type{T}` with `where T` names the argument's type.
fn bind_where(param: &Param, value: &Val, def: &Def, env: &mut Env) {
    let Some(ty) = &param.ty else { return };
    let is_var = |name: &str| def.wheres.iter().any(|(var, _)| var == name);
    if let Some(name) = ty.name().filter(|name| is_var(name)) {
        env.insert(name.to_string(), value.ty().map_or(Val::Unknown, Val::Type));
    } else if let Kind::Curly(base, params) = &*ty.kind {
        let element = match (base.name(), value.ty()) {
            (Some("Type"), Some(ty)) if ty.name == "Type" => ty.params.into_iter().next(),
            (
                Some("AbstractVector" | "Vector" | "AbstractArray" | "Array" | "AbstractMatrix"),
                Some(ty),
            ) if ty.name == "Array" => ty.params.into_iter().next().filter(|t| t.name != "?"),
            _ => None,
        };
        for (i, param) in params.iter().enumerate() {
            if let Some(name) = param.name().filter(|name| is_var(name)) {
                let bound = element
                    .clone()
                    .filter(|_| i == 0)
                    .map_or(Val::Unknown, Val::Type);
                env.insert(name.to_string(), bound);
            }
        }
    }
    for (var, _) in &def.wheres {
        env.entry(var.clone()).or_insert(Val::Unknown);
    }
}

fn degrade(target: &Ex, env: &mut Env) {
    if let Some(slot) = target.name().and_then(|name| env.get_mut(name)) {
        *slot = match (slot.trace(), slot.ty()) {
            (Some((id, carry)), Some(ty)) => Val::Typed(ty).traced(id, carry),
            (Some((id, carry)), None) => Val::Unknown.traced(id, carry),
            (None, Some(ty)) if ty.name == "Function" => return,
            (None, Some(ty)) => Val::Typed(ty),
            (None, None) => Val::Unknown,
        };
    }
}

fn forget_assigned(body: &Ex, env: &mut Env) {
    body.walk(&mut |ex| {
        let targets: Vec<&Ex> = match &*ex.kind {
            Kind::Assign(_, target, _) => vec![target],
            Kind::For(bindings, _) => bindings.iter().map(|(var, _)| var).collect(),
            Kind::Call(call) if name_mutates(&call.callee) => {
                call.args.iter().for_each(|arg| degrade(arg, env));
                return;
            }
            _ => return,
        };
        for target in targets {
            match &*target.kind {
                Kind::Name(_) | Kind::Tuple(_) | Kind::Annot(..) => {
                    bind(target, &Val::Unknown, env)
                }
                Kind::Index(first, _) => degrade(first, env),
                _ => {}
            }
        }
    });
}

fn name_mutates(callee: &Ex) -> bool {
    matches!(&*callee.kind, Kind::Name(name) | Kind::Field(_, name) if name.ends_with('!'))
}

/// Joins an include target onto the including file's directory.
fn join(from: &str, target: &str) -> String {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in target.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}
