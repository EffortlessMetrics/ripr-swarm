//! What one piece of code outside the tests writes, calls and binds.

use super::super::super::module_constants::{
    visit_exprs_in_statements, visit_statement_exprs, visit_statements, walk_expr,
};
use super::super::{
    Replaced, callee_text, compound_suites, dotted_name, is_python_identifier_char,
};
use rustpython_parser::ast::{self, Constant, Expr, Stmt};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct CodeFacts {
    pub(super) replaced: Replaced,
    pub(super) calls: Vec<Call>,
    /// The names each name may be bound to: by an assignment, a loop or a
    /// parameter's default.
    pub(super) aliases: BTreeMap<String, BTreeSet<String>>,
    /// The dotted names each name may be bound to, with a dot before the name
    /// of an attribute (`self.target = src.prices` binds `.target`). Unlike
    /// `aliases`, a loop over `prices.catalog()` does not bind `prices`.
    bound: BTreeMap<String, BTreeSet<String>>,
    /// The names the code spells, its parameters and the words of its strings:
    /// each may name a fixture or a helper.
    pub(super) words: BTreeSet<String>,
    /// The attributes the code spells: `self.swap(module)` may run a method.
    pub(super) attributes: BTreeSet<String>,
    parameters: BTreeSet<String>,
    /// The names a `global` statement declares.
    globals: BTreeSet<String>,
}

#[derive(Clone)]
pub(super) struct Call {
    callee: String,
    /// The names it hands over: bare ones, last names of dotted ones and those
    /// in a literal container.
    pub(super) handed: Vec<String>,
    /// The same as dotted names, as far as they are.
    pub(super) objects: Vec<String>,
    /// In a call made only for its effect, the words of its strings: they can
    /// name a class, while `load("prices.json")` names no module.
    pub(super) spelled: Vec<String>,
}

/// A write a function makes on an object it receives.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct ParameterWrite {
    /// Where below the parameter: empty, or `.Stats` for `module.Stats`.
    pub(super) below: String,
    /// The attribute, or none when it can be any.
    pub(super) name: Option<String>,
}

/// The modules each imported name may come from, as dotted paths that end in
/// the imported name.
pub(super) type Modules = BTreeMap<String, BTreeSet<String>>;

impl Call {
    fn root(&self) -> &str {
        self.callee.split('.').next().unwrap_or(&self.callee)
    }

    /// The last name of what it calls, and what `code` binds that to.
    pub(super) fn may_name<'a>(&'a self, code: &[&'a CodeFacts]) -> BTreeSet<&'a str> {
        let name = self.callee.rsplit('.').next().unwrap_or(&self.callee);
        let mut seen = BTreeSet::from([name]);
        let mut pending = vec![name];
        while let Some(name) = pending.pop() {
            for value in code
                .iter()
                .filter_map(|facts| facts.aliases.get(name))
                .flatten()
            {
                if seen.insert(value) {
                    pending.push(value);
                }
            }
        }
        seen
    }

    /// Whether the call may run a function of this file: not one it imports,
    /// not a method no class of the file has (`session.query(Stats)`), and not
    /// a builtin that only reads. `defined` holds the names the file defines.
    pub(super) fn may_run_this_file(&self, modules: &Modules, defined: &BTreeSet<String>) -> bool {
        const READING_BUILTINS: [&str; 21] = [
            "bool",
            "callable",
            "dict",
            "dir",
            "enumerate",
            "getattr",
            "hasattr",
            "id",
            "isinstance",
            "issubclass",
            "iter",
            "len",
            "list",
            "print",
            "repr",
            "set",
            "str",
            "tuple",
            "type",
            "vars",
            "zip",
        ];
        !modules.contains_key(self.root())
            && !READING_BUILTINS.contains(&self.callee.as_str())
            && self
                .callee
                .rsplit_once('.')
                .is_none_or(|(_, method)| defined.contains(method))
    }
}

impl CodeFacts {
    /// Read `stmt` with all it holds. In a method, `receiver` is its first
    /// parameter: a write on it changes the test object.
    pub(super) fn read(&mut self, stmt: &Stmt, receiver: Option<&str>) {
        let suite = std::slice::from_ref(stmt);
        let receiver = receiver.filter(|receiver| !rebinds(stmt, receiver));
        self.replaced.read(suite, receiver);
        visit_statements(suite, &mut |stmt| self.read_bindings(stmt));
        visit_exprs_in_statements(suite, &mut |expr| self.read_expr(expr));
    }

    /// Read what a class or compound statement holds outside its suites.
    pub(super) fn read_header(&mut self, stmt: &Stmt) {
        self.read_bindings(stmt);
        visit_statement_exprs(stmt, &mut |expr| {
            self.replaced.read_expr(expr, None);
            self.read_expr(expr);
        });
    }

    pub(super) fn read_decorator(&mut self, decorator: &Expr) {
        self.read_effect(decorator);
        walk_expr(decorator, &mut |expr| self.read_expr(expr));
    }

    /// Read a function's parameters, with the names their defaults bind.
    pub(super) fn read_parameters(&mut self, args: &ast::Arguments) {
        for arg in args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
        {
            let name = arg.def.arg.to_string();
            if let Some(default) = &arg.default {
                for value in names_in(default) {
                    self.bind_name(&name, value);
                }
                self.bound
                    .entry(name.clone())
                    .or_default()
                    .extend(dotted_names_in(default).into_iter().chain(path_in(default)));
            }
            self.words.insert(name.clone());
            self.parameters.insert(name);
        }
        for arg in [&args.vararg, &args.kwarg].into_iter().flatten() {
            self.parameters.insert(arg.arg.to_string());
        }
    }

    /// Take over the dotted names `other` binds.
    pub(super) fn bind_as(&mut self, other: &Self) {
        for (name, values) in &other.bound {
            self.bound
                .entry(name.clone())
                .or_default()
                .extend(values.iter().cloned());
        }
    }

    pub(super) fn merge(&mut self, other: Self) {
        self.replaced.merge(&other.replaced);
        self.calls.extend(other.calls);
        for (alias, values) in other.aliases {
            self.aliases.entry(alias).or_default().extend(values);
        }
        for (name, values) in other.bound {
            self.bound.entry(name).or_default().extend(values);
        }
        self.words.extend(other.words);
        self.attributes.extend(other.attributes);
        self.parameters.extend(other.parameters);
    }

    /// Give the names `stmt`, a function, binds a spelling of their own (`module@7`
    /// for function 7), so that the `module` of another function is not taken
    /// for this one. Names it imports or declares `global` keep theirs. A name
    /// that only a scope inside it binds (a nested function, a lambda, a
    /// comprehension) may be the module's name too.
    pub(super) fn keep_names_apart(&mut self, stmt: &Stmt, function: usize, modules: &Modules) {
        let own: BTreeSet<String> = self
            .bound
            .keys()
            .filter(|name| !name.starts_with('.'))
            .chain(&self.parameters)
            .filter(|name| !modules.contains_key(*name) && !self.globals.contains(*name))
            .cloned()
            .collect();
        let apart = |object: &str| {
            let root = object.split('.').next().unwrap_or(object);
            if own.contains(root) {
                format!("{root}@{function}{}", &object[root.len()..])
            } else {
                object.to_string()
            }
        };
        self.bound = std::mem::take(&mut self.bound)
            .into_iter()
            .map(|(name, values)| {
                // `def swap(row=row):` reads the name outside.
                let outer = values
                    .iter()
                    .filter(|value| value.split('.').next() == Some(name.as_str()));
                let values = values
                    .iter()
                    .map(|value| apart(value))
                    .chain(outer.cloned())
                    .collect();
                (apart(&name), values)
            })
            .collect();
        let direct = names_bound_by(stmt);
        for name in own.difference(&direct) {
            self.bound
                .entry(apart(name))
                .or_default()
                .insert(name.clone());
        }
        for call in &mut self.calls {
            for object in &mut call.objects {
                *object = apart(object);
            }
        }
        self.replaced.on = std::mem::take(&mut self.replaced.on)
            .into_iter()
            .map(|mut write| {
                if !write.is_path {
                    write.object = write.object.as_deref().map(apart);
                }
                write
            })
            .collect();
    }

    pub(super) fn bind_name(&mut self, alias: &str, value: String) {
        self.aliases
            .entry(alias.to_string())
            .or_default()
            .insert(value);
    }

    /// Bind a loop's target to the names its iterable may hold as elements.
    fn bind_elements(&mut self, target: &Expr, iterable: &Expr) {
        const HOLDING_THE_SAME: [&str; 15] = [
            "chain",
            "cycle",
            "enumerate",
            "filter",
            "frozenset",
            "islice",
            "iter",
            "list",
            "product",
            "reversed",
            "set",
            "sorted",
            "tuple",
            "zip",
            "zip_longest",
        ];
        match iterable {
            // `zip(names, [prices])`, and `MODULES.values()`.
            Expr::Call(call) => {
                if let Expr::Attribute(method) = call.func.as_ref()
                    && matches!(method.attr.as_str(), "copy" | "items" | "values")
                {
                    self.bind_elements(target, &method.value);
                }
                // `build(prices)` makes other objects.
                if callee_text(&call.func).is_some_and(|callee| {
                    HOLDING_THE_SAME.contains(&callee.rsplit('.').next().unwrap_or(&callee))
                }) {
                    for argument in &call.args {
                        self.bind_elements(target, argument);
                    }
                }
            }
            Expr::Tuple(ast::ExprTuple { elts, .. })
            | Expr::List(ast::ExprList { elts, .. })
            | Expr::Set(ast::ExprSet { elts, .. }) => {
                for element in elts {
                    self.bind_elements(target, element);
                }
            }
            _ => self.bind_only(target, iterable),
        }
    }

    /// Bind the names of `target` in `bound` alone.
    fn bind_only(&mut self, target: &Expr, value: &Expr) {
        let key = match target {
            Expr::Name(name) => name.id.to_string(),
            Expr::Attribute(attribute) => format!(".{}", attribute.attr),
            Expr::Starred(starred) => return self.bind_only(&starred.value, value),
            Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
                for target in elts {
                    self.bind_only(target, value);
                }
                return;
            }
            _ => return,
        };
        self.bound
            .entry(key)
            .or_default()
            .extend(dotted_names_in(value).into_iter().chain(path_in(value)));
    }

    /// Whether a parameter, under any alias, is handed to a function that may
    /// write it. `shared` holds the aliases of the module.
    pub(super) fn hands_parameters_on(&self, modules: &Modules, shared: &Self) -> bool {
        let mut pending: Vec<&String> = self
            .calls
            .iter()
            .filter(|call| self.may_write(call, modules, shared))
            .flat_map(|call| call.handed.iter().chain(&call.spelled))
            .collect();
        let mut seen: BTreeSet<&String> = BTreeSet::new();
        while let Some(name) = pending.pop() {
            if self.parameters.contains(name) {
                return true;
            }
            if seen.insert(name) {
                pending.extend(self.aliases.get(name).into_iter().flatten());
            }
        }
        false
    }

    /// What [`Self::hands_parameters_on`] reads.
    pub(super) fn what_it_hands_on(&self) -> Self {
        Self {
            calls: self.calls.clone(),
            aliases: self.aliases.clone(),
            parameters: self.parameters.clone(),
            ..Self::default()
        }
    }

    /// The dotted names `object`, a dotted name, may stand for, itself
    /// included, by the bindings of the code and of `shared`, the module.
    fn stands_for(&self, object: &str, shared: &Self) -> BTreeSet<String> {
        const MOST: usize = 256;
        /// `node = node.next` names a longer object each time.
        const MOST_DOTS: usize = 8;
        let mut seen = BTreeSet::from([object.to_string()]);
        let mut pending = vec![object.to_string()];
        while let Some(object) = pending.pop() {
            let mut end = 0;
            for (at, segment) in object.split('.').enumerate() {
                end += segment.len() + usize::from(at > 0);
                // `self.target` can also be a name its class body binds.
                let attribute = (at > 0).then(|| format!(".{segment}"));
                for value in [&self.bound, &shared.bound]
                    .into_iter()
                    .flat_map(|bound| {
                        std::iter::once(segment)
                            .chain(attribute.as_deref())
                            .filter_map(|key| bound.get(key))
                    })
                    .flatten()
                {
                    let value = format!("{value}{}", &object[end..]);
                    if seen.len() < MOST
                        && value.matches('.').count() <= MOST_DOTS
                        && seen.insert(value.clone())
                    {
                        pending.push(value);
                    }
                }
            }
        }
        seen
    }

    /// The dotted import paths of what `object`, a dotted name, may be.
    pub(super) fn imported_as(
        &self,
        object: &str,
        modules: &Modules,
        shared: &Self,
    ) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        for object in self.stands_for(object, shared) {
            let root = object.split('.').next().unwrap_or(&object);
            for module in modules.get(root).into_iter().flatten() {
                // `import src.prices` binds `src`; `from src import src` and
                // `import src` bind what they name.
                let binds_package = module.split('.').next() == Some(root);
                if binds_package {
                    found.insert(object.clone());
                }
                if !binds_package || module.rsplit('.').next() == Some(root) {
                    found.insert(format!("{module}{}", &object[root.len()..]));
                }
            }
        }
        found
    }

    /// The import paths that strings `object` may be spell.
    pub(super) fn spelled_as(&self, object: &str, shared: &Self) -> BTreeSet<String> {
        self.stands_for(object, shared)
            .iter()
            .filter_map(|object| object.strip_prefix(PATH_MARK))
            .map(str::to_string)
            .collect()
    }

    /// The attributes the code writes on a parameter or on what it holds.
    pub(super) fn written_on_parameters(&self) -> BTreeSet<ParameterWrite> {
        let mut found = BTreeSet::new();
        for write in self.replaced.on.iter().filter(|write| !write.is_path) {
            for object in write
                .object
                .iter()
                .flat_map(|object| self.stands_for(object, self))
            {
                let root = object.split('.').next().unwrap_or(&object);
                if self.parameters.contains(root) {
                    found.insert(ParameterWrite {
                        below: object[root.len()..].to_string(),
                        name: write.name.clone(),
                    });
                }
            }
        }
        found
    }

    /// Mark the writes on an imported name (`prices.price = fake`), which the
    /// fixture rules read in this code.
    pub(super) fn leave_to_fixture_rules(&mut self, modules: &Modules) {
        self.replaced.on = std::mem::take(&mut self.replaced.on)
            .into_iter()
            .map(|mut write| {
                write.in_fixture_code = true;
                let imported = write
                    .object
                    .as_deref()
                    .filter(|_| !write.is_path)
                    .and_then(|object| object.split('.').next())
                    .and_then(|root| modules.get_key_value(root));
                write.in_fixture_rules = write.is_path || imported.is_some();
                write.second_name = imported
                    .filter(|(_, paths)| {
                        modules.values().filter(|other| other == paths).count() > 1
                    })
                    .map(|(root, _)| root.clone());
                write
            })
            .collect();
    }

    /// Drop the writes on named objects and the helpers it names: this code
    /// runs after the test, and puts back what other code replaced.
    pub(super) fn runs_after_the_test(&mut self) {
        self.replaced.on.clear();
        self.words.clear();
        for call in &mut self.calls {
            call.objects.clear();
        }
    }

    /// Whether `call` runs a function of another test file, which may replace
    /// what it is handed: one imported from a module that is named like test
    /// support, under any alias of the code or of `shared`, the module, or one
    /// the code receives as a parameter.
    pub(super) fn may_write(&self, call: &Call, modules: &Modules, shared: &Self) -> bool {
        if call.handed.is_empty() && call.spelled.is_empty() {
            return false;
        }
        let root = call.root();
        let is_bare = call.callee == root;
        std::iter::once(root)
            .chain(
                [&self.aliases, &shared.aliases]
                    .into_iter()
                    .filter_map(|aliases| aliases.get(root))
                    .flatten()
                    .map(String::as_str),
            )
            .any(|root| {
                modules.get(root).map_or_else(
                    || is_bare && self.parameters.contains(root),
                    |modules| modules.iter().any(|module| is_test_support(module)),
                )
            })
    }

    fn read_bindings(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Expr(statement) => self.read_effect(&statement.value),
            Stmt::Assign(assign) => {
                for target in &assign.targets {
                    self.bind(target, &assign.value);
                }
            }
            Stmt::AnnAssign(assign) => {
                if let Some(value) = &assign.value {
                    self.bind(&assign.target, value);
                }
            }
            Stmt::For(stmt) => self.bind_each(&stmt.target, &stmt.iter),
            Stmt::With(stmt) => {
                for item in &stmt.items {
                    self.read_effect(&item.context_expr);
                }
            }
            Stmt::AsyncWith(stmt) => {
                for item in &stmt.items {
                    self.read_effect(&item.context_expr);
                }
            }
            Stmt::Global(stmt) => {
                self.globals
                    .extend(stmt.names.iter().map(ToString::to_string));
            }
            Stmt::ClassDef(class) => {
                for decorator in &class.decorator_list {
                    self.read_effect(decorator);
                }
            }
            Stmt::FunctionDef(function) => {
                // Nested functions too can hand a parameter on.
                self.read_parameters(&function.args);
                for decorator in &function.decorator_list {
                    self.read_effect(decorator);
                }
            }
            Stmt::AsyncFunctionDef(function) => {
                self.read_parameters(&function.args);
                for decorator in &function.decorator_list {
                    self.read_effect(decorator);
                }
            }
            _ => {}
        }
    }

    fn read_expr(&mut self, expr: &Expr) {
        match expr {
            Expr::Name(name) => {
                self.words.insert(name.id.to_string());
            }
            Expr::Attribute(attribute) => {
                self.attributes.insert(attribute.attr.to_string());
            }
            // `CLIENT = Client(Stats)` builds an object from the class, and
            // `assert_registered(Stats)` checks it.
            Expr::Call(call)
                if !callee_text(&call.func).is_some_and(|callee| {
                    let last = callee.rsplit('.').next().unwrap_or(&callee);
                    names_a_class(last) || last.starts_with("assert")
                }) =>
            {
                self.push_call(call, false);
            }
            Expr::Lambda(lambda) => self.read_parameters(&lambda.args),
            Expr::NamedExpr(named) => self.bind(&named.target, &named.value),
            Expr::ListComp(comp) => self.bind_generators(&comp.generators),
            Expr::SetComp(comp) => self.bind_generators(&comp.generators),
            Expr::DictComp(comp) => self.bind_generators(&comp.generators),
            Expr::GeneratorExp(comp) => self.bind_generators(&comp.generators),
            Expr::Constant(constant) => {
                if let Constant::Str(text) = &constant.value {
                    self.words.extend(words(text));
                }
            }
            _ => {}
        }
    }

    /// A call that is a whole statement, `with` item or decorator runs for its
    /// effect, whatever its name: `with Swapped(Stats):`. A string it is
    /// handed can name what it replaces.
    fn read_effect(&mut self, value: &Expr) {
        match value {
            Expr::Call(call)
                if !callee_text(&call.func).is_some_and(|callee| {
                    callee
                        .rsplit('.')
                        .next()
                        .is_some_and(|last| last.starts_with("assert"))
                }) =>
            {
                self.push_call(call, true);
            }
            Expr::Await(awaited) => self.read_effect(&awaited.value),
            _ => {}
        }
    }

    fn bind(&mut self, target: &Expr, value: &Expr) {
        self.bind_aliases(target, value);
        self.bind_only(target, value);
    }

    fn bind_aliases(&mut self, target: &Expr, value: &Expr) {
        match target {
            Expr::Name(name) => {
                for value in names_in(value) {
                    self.bind_name(&name.id, value);
                }
            }
            Expr::Attribute(attribute) => {
                for value in names_in(value) {
                    self.bind_name(&attribute.attr, value);
                }
            }
            Expr::Starred(starred) => self.bind_aliases(&starred.value, value),
            // Element by element would be exact; any may hold the class.
            Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
                for target in elts {
                    self.bind_aliases(target, value);
                }
            }
            _ => {}
        }
    }

    /// Bind a loop's target to every name of its iterable
    /// (`enumerate([Stats])`).
    fn bind_each(&mut self, target: &Expr, iterable: &Expr) {
        walk_expr(iterable, &mut |expr| self.bind_aliases(target, expr));
        self.bind_elements(target, iterable);
    }

    fn bind_generators(&mut self, generators: &[ast::Comprehension]) {
        for generator in generators {
            self.bind_each(&generator.target, &generator.iter);
        }
    }

    fn push_call(&mut self, call: &ast::ExprCall, for_effect: bool) {
        let Some(callee) = callee_text(&call.func) else {
            return;
        };
        let mut handed = Vec::new();
        let mut objects = Vec::new();
        let mut spelled = Vec::new();
        for argument in call
            .args
            .iter()
            .chain(call.keywords.iter().map(|keyword| &keyword.value))
        {
            handed.extend(names_in(argument));
            objects.extend(dotted_names_in(argument));
            if for_effect
                && let Expr::Constant(constant) = argument
                && let Constant::Str(text) = &constant.value
            {
                spelled.extend(words(text));
            }
        }
        self.calls.push(Call {
            callee,
            handed,
            objects,
            spelled,
        });
    }
}

/// Whether `module`, a dotted path that ends in the imported name, is a file
/// of test support: imported relative to the test file, or named like one.
fn is_test_support(module: &str) -> bool {
    /// Libraries with `test`, `mock` or the like in a name.
    const LIBRARIES: [&str; 14] = [
        "django",
        "fastapi",
        "flask",
        "hypothesis",
        "mock",
        "model_bakery",
        "numpy",
        "pandas",
        "pytest",
        "rest_framework",
        "sqlalchemy",
        "starlette",
        "twisted",
        "unittest",
    ];
    const WORDS: [&str; 9] = [
        "test", "conftest", "helper", "fixture", "support", "stub", "fake", "mock", "double",
    ];
    let root = module.split('.').next().unwrap_or(module);
    if root.is_empty() {
        return true;
    }
    if LIBRARIES.contains(&root) || root.starts_with("pytest_") {
        return false;
    }
    // `app.utils` is the program's; `utils` stands beside the tests.
    root.starts_with("util")
        || module.split('.').any(|segment| {
            segment
                .to_ascii_lowercase()
                .split('_')
                .any(|part| WORDS.iter().any(|word| part.starts_with(word)))
        })
}

/// Whether `stmt`, a method, binds `name` again: `for cls in classes:`, or a
/// nested function with a parameter of that name.
fn rebinds(stmt: &Stmt, name: &str) -> bool {
    let mut times = 0_usize;
    let mut count = |args: &ast::Arguments| {
        times += args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
            .filter(|arg| arg.def.arg.as_str() == name)
            .count();
    };
    visit_statements(std::slice::from_ref(stmt), &mut |stmt| match stmt {
        Stmt::FunctionDef(function) => count(&function.args),
        Stmt::AsyncFunctionDef(function) => count(&function.args),
        _ => {}
    });
    let mut bound = false;
    visit_exprs_in_statements(std::slice::from_ref(stmt), &mut |expr| match expr {
        Expr::Name(found) => {
            bound |= found.id.as_str() == name && matches!(found.ctx, ast::ExprContext::Store);
        }
        Expr::Lambda(lambda) => count(&lambda.args),
        _ => {}
    });
    bound || times > 1
}

fn names_a_class(name: &str) -> bool {
    name.trim_start_matches('_')
        .starts_with(|ch: char| ch.is_uppercase())
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|ch: char| !is_python_identifier_char(ch))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
}

/// The names `expr` holds: itself, the last name of a dotted one, or those of
/// a literal container.
pub(super) fn names_in(expr: &Expr) -> Vec<String> {
    objects_in(expr)
        .into_iter()
        .filter_map(|object| match object {
            Expr::Name(name) => Some(name.id.to_string()),
            Expr::Attribute(attribute) => Some(attribute.attr.to_string()),
            _ => None,
        })
        .collect()
}

/// The same as dotted names, without those that hold a call or a subscript.
fn dotted_names_in(expr: &Expr) -> Vec<String> {
    objects_in(expr)
        .into_iter()
        .filter_map(dotted_name)
        .collect()
}

/// The parameters of `stmt`, a function, and the names its own statements
/// assign in the common ways: not those of a scope inside it. A name left out
/// is taken for the module's too.
fn names_bound_by(stmt: &Stmt) -> BTreeSet<String> {
    fn add(target: &Expr, names: &mut BTreeSet<String>) {
        match target {
            Expr::Name(name) => {
                names.insert(name.id.to_string());
            }
            Expr::Starred(starred) => add(&starred.value, names),
            Expr::Tuple(ast::ExprTuple { elts, .. }) | Expr::List(ast::ExprList { elts, .. }) => {
                elts.iter().for_each(|target| add(target, names));
            }
            _ => {}
        }
    }
    let (args, body) = match stmt {
        Stmt::FunctionDef(function) => (&function.args, &function.body),
        Stmt::AsyncFunctionDef(function) => (&function.args, &function.body),
        _ => return BTreeSet::new(),
    };
    let mut names: BTreeSet<String> = args
        .posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .map(|arg| arg.def.arg.to_string())
        .chain(
            [&args.vararg, &args.kwarg]
                .into_iter()
                .flatten()
                .map(|arg| arg.arg.to_string()),
        )
        .collect();
    let mut suites: Vec<&[Stmt]> = vec![body];
    while let Some(suite) = suites.pop() {
        for stmt in suite {
            match stmt {
                Stmt::Assign(assign) => {
                    for target in &assign.targets {
                        add(target, &mut names);
                    }
                }
                Stmt::AnnAssign(assign) => add(&assign.target, &mut names),
                Stmt::For(stmt) => add(&stmt.target, &mut names),
                Stmt::With(stmt) => {
                    for target in stmt
                        .items
                        .iter()
                        .filter_map(|item| item.optional_vars.as_ref())
                    {
                        add(target, &mut names);
                    }
                }
                _ => {}
            }
            suites.extend(compound_suites(stmt).into_iter().flatten());
        }
    }
    names
}

/// Before an import path that a string spells, where dotted names stand.
const PATH_MARK: char = '\'';

/// The import path `expr`, a string, spells: `TARGET = "src.prices.price"`.
fn path_in(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            Constant::Str(text)
                if text.contains('.')
                    && text.split('.').all(|part| {
                        !part.is_empty() && part.chars().all(is_python_identifier_char)
                    }) =>
            {
                Some(format!("{PATH_MARK}{text}"))
            }
            _ => None,
        },
        _ => None,
    }
}

fn objects_in(expr: &Expr) -> Vec<&Expr> {
    match expr {
        Expr::Name(_) | Expr::Attribute(_) => vec![expr],
        Expr::Starred(starred) => objects_in(&starred.value),
        Expr::IfExp(choice) => [objects_in(&choice.body), objects_in(&choice.orelse)].concat(),
        Expr::Tuple(ast::ExprTuple { elts, .. })
        | Expr::List(ast::ExprList { elts, .. })
        | Expr::Set(ast::ExprSet { elts, .. }) => elts.iter().flat_map(objects_in).collect(),
        Expr::Dict(dict) => dict.values.iter().flat_map(objects_in).collect(),
        _ => Vec::new(),
    }
}

pub(super) fn is_false(expr: &Expr) -> bool {
    matches!(expr, Expr::Constant(constant) if constant.value == Constant::Bool(false))
}
