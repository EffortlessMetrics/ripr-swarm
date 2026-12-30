//! Which Django view a test client request leads to (#22527).
//!
//! Django keeps its routes in a table apart from the views:
//! `ROOT_URLCONF = "proj.urls"` names a module, and its `urlpatterns` lists
//! `path("price/<int:n>/", views.price, name="price")` and
//! `path("shop/", include("shop.urls"))`. This pass reads that table and the
//! requests of each test (`self.client.get("/price/3/")`,
//! `client.get(reverse("price", args=[3]))`), and records on the test the views
//! the requests lead to.
//!
//! The reading is closed. The workspace names one `ROOT_URLCONF`. Routes are
//! tried in the order Django tries them, and the first that can answer must be
//! one this pass read in full: an entry it cannot read (`re_path`, an
//! `include` of a package outside the workspace, a list built under an `if`)
//! that could answer first leaves the request unlinked. A name leads somewhere
//! only when every route of that name has the same view. Two assumptions are
//! left: a formatted part of a URL holds no slash, and a package outside the
//! workspace does not reuse a route name of the project.
//!
//! A request also spells the method of a class view: `self.client.get(...)` is
//! no call of every `get` (#22567). `spell_only_requests` says when each such
//! call of a test is a request whose outcome is known and runs no other code of
//! the class. A view class that production code uses outside a route, as in
//! `Order.as_view()(request)` in a middleware, keeps the name match.
//!
//! The record is reach evidence only. The relation it gives never uses an
//! oracle, so it can list a test but never make a finding `exposed`.

use super::owners_tests::collect_imports_from_statements;
use super::source_facts::parse_module_result;
use super::test_activation::binding_count;
use super::{PythonImport, PythonOwner, PythonTest, expr_full_name};
use crate::domain::OwnerKind;
use rustpython_parser::ast::{self, Constant, Expr, Mod, Operator, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// How many `include`s and list names deep the table is read.
const MAX_DEPTH: usize = 12;

/// How many entries the table may hold.
const MAX_ENTRIES: usize = 20_000;

/// Client methods that send a request to their first argument.
const VERBS: [&str; 7] = ["delete", "get", "head", "options", "patch", "post", "put"];

/// Wrappers of `django` that call the view they are given.
const VIEW_WRAPPERS: [&str; 7] = [
    "csrf_exempt",
    "csrf_protect",
    "ensure_csrf_cookie",
    "login_required",
    "never_cache",
    "staff_member_required",
    "xframe_options_exempt",
];

/// Constructors of a client that sends its requests through the URL table.
const CLIENTS: [&str; 4] = [
    "django.test.Client",
    "django.test.client.Client",
    "rest_framework.test.APIClient",
    "rest_framework.test.RequestsClient",
];

/// A view: its file, and the function's name or, for `Price.as_view()`, the
/// class name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct View {
    file: PathBuf,
    name: String,
    class: bool,
}

#[derive(Clone, Debug)]
struct Entry {
    /// The route from the site root, without the leading slash; `None` when a
    /// part of it was not read.
    route: Option<String>,
    /// The name with its namespaces (`shop:price`).
    name: Option<String>,
    /// `None` for an entry whose view was not read.
    view: Option<View>,
    /// It answers every path that starts with `route`.
    subtree: bool,
}

struct Module {
    statements: Vec<Stmt>,
    imports: Vec<PythonImport>,
}

struct Reader<'a> {
    sources: &'a HashMap<PathBuf, String>,
    modules: BTreeMap<PathBuf, Option<Rc<Module>>>,
    entries: Vec<Entry>,
    /// The table was longer or deeper than this pass reads.
    cut: bool,
}

/// Where the client requests of one test lead.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct DjangoRequests {
    /// The views, as file and qualified name (`Price.get` for a class).
    pub(super) views: Vec<(PathBuf, String)>,
    /// The verbs every call of which in the test is a request with a known
    /// outcome, each with the workspace classes whose code those requests may
    /// run: the views' classes and their bases, and the changed classes that
    /// other code uses.
    verbs: BTreeMap<String, BTreeSet<(PathBuf, String)>>,
}

impl DjangoRequests {
    /// Whether a request leads to the owner.
    pub(super) fn lead_to(&self, owner: &PythonOwner) -> bool {
        self.views
            .iter()
            .any(|(file, view)| *file == owner.file && *view == owner.qualified_name)
    }

    /// Whether every call the test makes of the method owner's name is a
    /// request that leads to the owner itself, or to nothing that may run it. A
    /// request that may run it by way of a subclass keeps the name match.
    pub(super) fn spell_only_requests(&self, owner: &PythonOwner) -> bool {
        let is_method = matches!(
            owner.owner_kind,
            Some(OwnerKind::Method | OwnerKind::ClassMethod)
        );
        is_method
            && self.verbs.get(&owner.name).is_some_and(|classes| {
                self.lead_to(owner)
                    || !classes
                        .iter()
                        .any(|(file, class)| *file == owner.file && *class == owner.class_path)
            })
    }
}

/// Where a list of routes stands: its prefix and its namespaces.
#[derive(Clone)]
struct Place {
    prefix: Option<String>,
    namespace: String,
    depth: usize,
}

/// Fill `django_requests` of the tests whose requests lead to a view in one of
/// the `changed` files.
pub(super) fn attach_django_requests(
    tests: &mut [PythonTest],
    changed: &BTreeSet<&Path>,
    sources: &HashMap<PathBuf, String>,
) {
    let Some((settings, urlconf)) = root_urlconf(sources) else {
        return;
    };
    let mut reader = Reader {
        sources,
        modules: BTreeMap::new(),
        entries: Vec::new(),
        cut: false,
    };
    let Some(root) = reader.module_file(&urlconf, &settings) else {
        return;
    };
    let place = Place {
        prefix: Some(String::new()),
        namespace: String::new(),
        depth: 0,
    };
    reader.list(&root, "urlpatterns", &place);
    let leads_to_a_change = reader.entries.iter().any(|entry| {
        entry
            .view
            .as_ref()
            .is_some_and(|view| changed.contains(view.file.as_path()))
    });
    if reader.cut || !leads_to_a_change {
        return;
    }
    let used = reader.classes_used_outside_routes(changed);
    let mut by_file: BTreeMap<PathBuf, Vec<&mut PythonTest>> = BTreeMap::new();
    for test in tests {
        if !test.doctest_example {
            by_file.entry(test.file.clone()).or_default().push(test);
        }
    }
    for (file, tests) in by_file {
        // `@override_settings(ROOT_URLCONF=...)` gives the test another table.
        if sources.get(&file).is_none_or(|source| {
            !source.contains("client") && !source.contains("Client")
                || source.contains("ROOT_URLCONF")
                || source.contains("urlconf")
        }) {
            continue;
        }
        let Some(module) = reader.module(&file) else {
            continue;
        };
        for test in tests {
            test.django_requests = requests_of_test(&module, test, &mut reader);
            for classes in test.django_requests.verbs.values_mut() {
                classes.extend(used.iter().cloned());
            }
        }
    }
}

/// The settings file and the module its `ROOT_URLCONF` names, when the
/// workspace names exactly one.
fn root_urlconf(sources: &HashMap<PathBuf, String>) -> Option<(PathBuf, String)> {
    let mut found: BTreeMap<String, PathBuf> = BTreeMap::new();
    for (file, source) in sources {
        if !source.contains("ROOT_URLCONF") || super::is_test_file(file) {
            continue;
        }
        for line in source.lines() {
            let Some(value) = line.trim_start().strip_prefix("ROOT_URLCONF") else {
                continue;
            };
            // Only `ROOT_URLCONF = "literal"` is read; another write of the
            // name may win.
            let Some(value) = value.trim_start().strip_prefix('=') else {
                continue;
            };
            let value = value.split('#').next().unwrap_or_default().trim();
            let inner = ['"', '\'']
                .iter()
                .find_map(|quote| value.strip_prefix(*quote)?.strip_suffix(*quote))?;
            let entry = found
                .entry(inner.to_string())
                .or_insert_with(|| file.clone());
            if file < entry {
                entry.clone_from(file);
            }
        }
    }
    let (module, file) = found.pop_first()?;
    found.is_empty().then_some((file, module))
}

impl Reader<'_> {
    /// The one workspace file a dotted path names, read from the importing
    /// file's directory and every directory above it.
    fn module_file(&self, dotted: &str, from: &Path) -> Option<PathBuf> {
        let relative: PathBuf = dotted.split('.').collect();
        let mut found = from.ancestors().skip(1).flat_map(|dir| {
            let stem = dir.join(&relative);
            [stem.with_extension("py"), stem.join("__init__.py")]
                .into_iter()
                .filter(|file| self.sources.contains_key(file))
        });
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }

    fn module(&mut self, file: &Path) -> Option<Rc<Module>> {
        if let Some(module) = self.modules.get(file) {
            return module.clone();
        }
        let module = self.sources.get(file).and_then(|source| {
            let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
                return None;
            };
            Some(Rc::new(Module {
                imports: collect_imports_from_statements(file, &module.body),
                statements: module.body,
            }))
        });
        self.modules.insert(file.to_path_buf(), module.clone());
        module
    }

    fn unread(&mut self, prefix: Option<String>, subtree: bool) {
        self.push(Entry {
            route: prefix,
            name: None,
            view: None,
            subtree,
        });
    }

    fn push(&mut self, entry: Entry) {
        if self.entries.len() >= MAX_ENTRIES {
            self.cut = true;
            return;
        }
        self.entries.push(entry);
    }

    /// Read the list `name` of `file` as its module's statements build it.
    fn list(&mut self, file: &Path, name: &str, place: &Place) {
        if place.depth > MAX_DEPTH {
            self.cut = true;
            return;
        }
        let Some(module) = self.module(file) else {
            self.unread(place.prefix.clone(), true);
            return;
        };
        let start = self.entries.len();
        let mut bound = false;
        for statement in &module.statements {
            match statement {
                Stmt::Assign(assign) if assign.targets.iter().any(|to| is_name(to, name)) => {
                    // `urlpatterns = [...] + urlpatterns` keeps the entries
                    // read so far behind the new ones.
                    let before = self.entries.split_off(start);
                    self.value(file, &module, &assign.value, name, &before, place);
                    bound = true;
                }
                Stmt::AnnAssign(assign) if is_name(&assign.target, name) => {
                    if let Some(value) = &assign.value {
                        let before = self.entries.split_off(start);
                        self.value(file, &module, value, name, &before, place);
                        bound = true;
                    }
                }
                Stmt::AugAssign(assign) if is_name(&assign.target, name) => {
                    self.value(file, &module, &assign.value, name, &[], place);
                }
                Stmt::ImportFrom(import)
                    if import.names.iter().any(|alias| {
                        alias.asname.as_ref().unwrap_or(&alias.name).as_str() == name
                    }) =>
                {
                    self.unread(place.prefix.clone(), true);
                    bound = true;
                }
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => {}
                // `urlpatterns = [path("shop/", include(shop_urls))]` reads
                // the list.
                Stmt::Assign(assign)
                    if assign.targets.iter().all(|to| matches!(to, Expr::Name(_))) => {}
                other if mentions_name(other, name) => {
                    if only_appends(std::slice::from_ref(other), name) {
                        self.unread(place.prefix.clone(), true);
                    } else {
                        // It may replace the list or put an entry in front.
                        let rest = self.entries.split_off(start);
                        self.unread(place.prefix.clone(), true);
                        self.entries.extend(rest);
                    }
                }
                _ => {}
            }
        }
        if !bound {
            self.unread(place.prefix.clone(), true);
        }
    }

    /// Read an expression that evaluates to a list of routes.
    fn value(
        &mut self,
        file: &Path,
        module: &Module,
        value: &Expr,
        own: &str,
        before: &[Entry],
        place: &Place,
    ) {
        match value {
            Expr::List(ast::ExprList { elts, .. }) | Expr::Tuple(ast::ExprTuple { elts, .. }) => {
                for element in elts {
                    match element {
                        Expr::Starred(starred) => {
                            self.value(file, module, &starred.value, own, before, place);
                        }
                        element => self.entry(file, module, element, place),
                    }
                }
            }
            Expr::BinOp(sum) if matches!(sum.op, Operator::Add) => {
                self.value(file, module, &sum.left, own, before, place);
                self.value(file, module, &sum.right, own, before, place);
            }
            Expr::Name(name) if name.id.as_str() == own => {
                self.entries.extend(before.iter().cloned());
            }
            Expr::Name(name) => self.named_list(file, name.id.as_str(), place),
            // The prefix is the request's language.
            Expr::Call(call) if callee(call).as_deref() == Some("i18n_patterns") => {
                let place = Place {
                    prefix: None,
                    ..place.clone()
                };
                for argument in &call.args {
                    match argument {
                        Expr::Starred(starred) => {
                            self.value(file, module, &starred.value, own, before, &place);
                        }
                        argument => self.entry(file, module, argument, &place),
                    }
                }
            }
            _ => self.unread(place.prefix.clone(), true),
        }
    }

    fn named_list(&mut self, file: &Path, name: &str, place: &Place) {
        let place = Place {
            depth: place.depth + 1,
            ..place.clone()
        };
        self.list(file, name, &place);
    }

    /// Read `path(...)`, `re_path(...)` or anything else in a list of routes.
    fn entry(&mut self, file: &Path, module: &Module, entry: &Expr, place: &Place) {
        let Expr::Call(call) = entry else {
            self.unread(place.prefix.clone(), true);
            return;
        };
        let route = argument(call, 0, "route");
        let (Some(route), Some(view)) = (route, argument(call, 1, "view")) else {
            self.unread(place.prefix.clone(), true);
            return;
        };
        let callee = callee(call).unwrap_or_default();
        let read = match callee.as_str() {
            "path" => route_text(route, &module.statements),
            _ => None,
        };
        let prefix = place
            .prefix
            .as_ref()
            .zip(read.as_ref())
            .map(|(prefix, route)| format!("{prefix}{route}"));
        let name = argument(call, 3, "name").and_then(text_of);
        let include =
            matches!(view, Expr::Call(call) if self::callee(call).as_deref() == Some("include"));
        if !matches!(callee.as_str(), "path" | "re_path" | "url") {
            self.unread(place.prefix.clone(), true);
            return;
        }
        if include {
            let place = Place {
                prefix,
                ..place.clone()
            };
            // A route that was not read may start anywhere under the list.
            if let Expr::Call(include) = view {
                self.include(file, module, include, &place);
            }
            return;
        }
        let read_view = self.view(file, module, view, 0);
        // `admin.site.urls` answers a whole subtree; a view that was not read
        // answers its own route.
        let subtree = matches!(view, Expr::Attribute(urls) if urls.attr.as_str() == "urls");
        self.push(Entry {
            subtree: subtree && read_view.is_none(),
            route: prefix,
            name: name.map(|name| format!("{}{name}", place.namespace)),
            view: read_view,
        });
    }

    /// Read `include("shop.urls")`, `include(("shop.urls", "shop"))` or
    /// `include(shop_urls)`.
    fn include(&mut self, file: &Path, module: &Module, call: &ast::ExprCall, place: &Place) {
        let Some(mut target) = argument(call, 0, "arg") else {
            self.unread(place.prefix.clone(), true);
            return;
        };
        let mut namespace = argument(call, 1, "namespace").and_then(text_of);
        if let Expr::Tuple(pair) = target
            && let [list, app] = pair.elts.as_slice()
        {
            target = list;
            namespace = namespace.or_else(|| text_of(app));
        }
        let mut place = Place {
            depth: place.depth + 1,
            ..place.clone()
        };
        let included = match target {
            Expr::Constant(_) => text_of(target).map(|dotted| self.module_file(&dotted, file)),
            // `from shop import urls` and `include(urls)`.
            Expr::Name(_) | Expr::Attribute(_) => expr_full_name(target)
                .and_then(|name| imported_path(&name, &module.statements, &module.imports))
                .map(|dotted| self.module_file(&dotted, file)),
            _ => None,
        };
        match included {
            Some(Some(included)) => {
                let Some(read) = self.module(&included) else {
                    self.unread(place.prefix, true);
                    return;
                };
                let app = read
                    .statements
                    .iter()
                    .find_map(|statement| match statement {
                        Stmt::Assign(assign)
                            if assign.targets.iter().any(|to| is_name(to, "app_name")) =>
                        {
                            text_of(&assign.value)
                        }
                        _ => None,
                    });
                if let Some(namespace) = namespace.or(app) {
                    place.namespace = format!("{}{namespace}:", place.namespace);
                }
                self.list(&included, "urlpatterns", &place);
            }
            Some(None) => self.unread(place.prefix, true),
            None => {
                if let Some(namespace) = namespace {
                    place.namespace = format!("{}{namespace}:", place.namespace);
                }
                match target {
                    Expr::Name(name) => self.list(file, name.id.as_str(), &place),
                    Expr::List(_) => self.value(file, module, target, "", &[], &place),
                    _ => self.unread(place.prefix, true),
                }
            }
        }
    }

    /// The view an entry names: a function, or a class through `as_view`.
    fn view(&mut self, file: &Path, module: &Module, view: &Expr, depth: usize) -> Option<View> {
        if depth > MAX_DEPTH {
            return None;
        }
        if let Expr::Call(call) = view {
            if let Expr::Attribute(attribute) = call.func.as_ref()
                && attribute.attr.as_str() == "as_view"
            {
                let class = expr_full_name(&attribute.value)?;
                return self.definition(file, module, &class, true, depth);
            }
            let [wrapped] = call.args.as_slice() else {
                return None;
            };
            let wraps = match call.func.as_ref() {
                // `cache_page(60)(view)`.
                Expr::Call(outer) => callee(outer).as_deref() == Some("cache_page"),
                _ => VIEW_WRAPPERS.contains(&callee(call)?.as_str()),
            };
            return wraps.then(|| self.view(file, module, wrapped, depth + 1))?;
        }
        self.definition(file, module, &expr_full_name(view)?, false, depth)
    }

    fn definition(
        &mut self,
        file: &Path,
        module: &Module,
        name: &str,
        class: bool,
        depth: usize,
    ) -> Option<View> {
        if depth > MAX_DEPTH {
            return None;
        }
        let defined = binding_count(&module.statements, name) == 1
            && module.statements.iter().any(|statement| match statement {
                Stmt::FunctionDef(function) => !class && function.name.as_str() == name,
                Stmt::AsyncFunctionDef(function) => !class && function.name.as_str() == name,
                Stmt::ClassDef(definition) => class && definition.name.as_str() == name,
                _ => false,
            });
        if defined {
            return Some(View {
                file: file.to_path_buf(),
                name: name.to_string(),
                class,
            });
        }
        let dotted = imported_path(name, &module.statements, &module.imports)?;
        let (source, name) = dotted.rsplit_once('.')?;
        let source = self.module_file(source, file)?;
        let module = self.module(&source)?;
        self.definition(&source, &module, name, class, depth + 1)
    }

    /// The workspace classes whose code a request of `view` may run: the class
    /// and its bases. `None` when a base is not known, or when the code of the
    /// view builds another view (`Order.as_view()(request)`) or calls a method
    /// named like a verb, which may be another view's.
    fn classes_run(&mut self, view: &View, depth: usize) -> Option<BTreeSet<(PathBuf, String)>> {
        if depth > MAX_DEPTH {
            return None;
        }
        let module = self.module(&view.file)?;
        let mut classes = BTreeSet::new();
        for statement in &module.statements {
            let bases = match statement {
                Stmt::ClassDef(class) if view.class && class.name.as_str() == view.name => {
                    classes.insert((view.file.clone(), view.name.clone()));
                    class.bases.as_slice()
                }
                _ if !view.class
                    && function_of(statement).is_some_and(|(name, ..)| name == view.name) =>
                {
                    &[]
                }
                _ => continue,
            };
            if hands_to_a_view(statement) {
                return None;
            }
            for base in bases {
                let name = expr_full_name(base)?;
                if let Some(base) = self.definition(&view.file, &module, &name, true, depth) {
                    classes.extend(self.classes_run(&base, depth + 1)?);
                    continue;
                }
                // A class of a package outside the workspace runs none of its
                // classes by name.
                let dotted = imported_path(&name, &module.statements, &module.imports)?;
                let package = dotted.split('.').next()?;
                if !matches!(package, "django" | "rest_framework") {
                    return None;
                }
            }
        }
        Some(classes)
    }

    /// The classes of the `changed` files with a method named like a verb that
    /// production code may run other than by a route.
    fn classes_used_outside_routes(
        &mut self,
        changed: &BTreeSet<&Path>,
    ) -> BTreeSet<(PathBuf, String)> {
        let mut used = BTreeSet::new();
        for file in changed {
            let Some(module) = self.module(file) else {
                continue;
            };
            for statement in &module.statements {
                let Stmt::ClassDef(class) = statement else {
                    continue;
                };
                let answers = class.body.iter().any(|member| {
                    function_of(member).is_some_and(|(name, ..)| VERBS.contains(&name))
                });
                if answers && self.used_outside_routes(class.name.as_str(), &mut BTreeSet::new()) {
                    used.insert((file.to_path_buf(), class.name.to_string()));
                }
            }
        }
        used
    }

    /// Whether production code names the class `name`, or a subclass, outside
    /// `path(...)`, `super(...)` and its imports. The name decides: another
    /// class of the same name counts too.
    fn used_outside_routes(&mut self, name: &str, seen: &mut BTreeSet<String>) -> bool {
        if !seen.insert(name.to_string()) {
            return false;
        }
        let mut files: Vec<PathBuf> = self
            .sources
            .iter()
            .filter(|(file, source)| {
                !super::is_test_file(file) && super::admission::mentions_word(source, name)
            })
            .map(|(file, _)| file.clone())
            .collect();
        files.sort();
        let mut subclasses = BTreeSet::new();
        for file in files {
            let Some(module) = self.module(&file) else {
                return true;
            };
            if module
                .imports
                .iter()
                .any(|import| import.imported == name && import.alias != name)
                || names_class_outside_routes(&module.statements, name, &mut subclasses)
            {
                return true;
            }
        }
        subclasses
            .iter()
            .any(|subclass| self.used_outside_routes(subclass, seen))
    }
}

/// Whether `statements` name the class `name` outside `path(...)` and
/// `super(...)`. A class that has it as a base is added to `subclasses`.
fn names_class_outside_routes(
    statements: &[Stmt],
    name: &str,
    subclasses: &mut BTreeSet<String>,
) -> bool {
    let mut allowed = Vec::new();
    let mut named = Vec::new();
    super::module_constants::visit_statements(statements, &mut |statement| {
        if let Stmt::ClassDef(class) = statement {
            for base in &class.bases {
                if expr_full_name(base).is_some_and(|base| base.rsplit('.').next() == Some(name)) {
                    subclasses.insert(class.name.to_string());
                    allowed.push(base.range());
                }
            }
        }
        super::module_constants::visit_statement_exprs(statement, &mut |expr| match expr {
            Expr::Name(found) if found.id.as_str() == name => named.push(expr.range()),
            Expr::Attribute(found) if found.attr.as_str() == name => named.push(expr.range()),
            Expr::Constant(text)
                if matches!(&text.value, Constant::Str(text)
                    if text.rsplit('.').next() == Some(name)) =>
            {
                named.push(expr.range());
            }
            Expr::Call(call)
                if callee(call).is_some_and(|callee| {
                    matches!(callee.as_str(), "path" | "re_path" | "url" | "super")
                }) =>
            {
                allowed.push(expr.range());
            }
            _ => {}
        });
    });
    named
        .iter()
        .any(|range| !allowed.iter().any(|call| call.contains_range(*range)))
}

/// Whether the code of a view may call another view.
fn hands_to_a_view(view: &Stmt) -> bool {
    let mut found = false;
    super::module_constants::visit_exprs_in_statements(std::slice::from_ref(view), &mut |expr| {
        if let Expr::Attribute(attribute) = expr {
            found |= attribute.attr.as_str() == "as_view"
                || VERBS.contains(&attribute.attr.as_str()) && !reads_request_data(attribute);
        }
    });
    found
}

/// `request.GET.get`, `request.session.get`, `super().get`.
fn reads_request_data(attribute: &ast::ExprAttribute) -> bool {
    match attribute.value.as_ref() {
        Expr::Attribute(data) => is_name(&data.value, "request"),
        Expr::Call(call) => is_name(&call.func, "super"),
        _ => false,
    }
}

/// The dotted path `name` stands for through the module's one import of its
/// first part.
fn imported_path(name: &str, statements: &[Stmt], imports: &[PythonImport]) -> Option<String> {
    let first = name.split('.').next()?;
    if binding_count(statements, first) != 1 {
        return None;
    }
    imports.iter().find_map(|import| {
        let rest = name.strip_prefix(import.alias.as_str())?;
        if !rest.is_empty() && !rest.starts_with('.') || import.imported == "*" {
            return None;
        }
        Some(if import.source_module.is_empty() {
            format!("{}{rest}", import.imported)
        } else {
            format!("{}.{}{rest}", import.source_module, import.imported)
        })
    })
}

fn is_name(expr: &Expr, name: &str) -> bool {
    matches!(expr, Expr::Name(found) if found.id.as_str() == name)
}

fn text_of(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Constant(constant) => match &constant.value {
            Constant::Str(text) => Some(text.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// The last part of the name a call spells (`urls.path` is `path`).
fn callee(call: &ast::ExprCall) -> Option<String> {
    let name = expr_full_name(&call.func)?;
    name.rsplit('.').next().map(str::to_string)
}

fn argument<'e>(call: &'e ast::ExprCall, index: usize, name: &str) -> Option<&'e Expr> {
    let positional = call.args.get(index);
    if positional.is_some_and(|argument| matches!(argument, Expr::Starred(_))) {
        return None;
    }
    positional.or_else(|| {
        call.keywords
            .iter()
            .find(|keyword| keyword.arg.as_ref().is_some_and(|arg| arg.as_str() == name))
            .map(|keyword| &keyword.value)
    })
}

/// A literal route, where a name stands for the string its module gives it
/// first: `prefix = ""`, which a deployment setting may replace under an `if`.
fn route_text(route: &Expr, statements: &[Stmt]) -> Option<String> {
    match route {
        Expr::Constant(_) => text_of(route),
        Expr::JoinedStr(joined) => joined
            .values
            .iter()
            .map(|value| match value {
                Expr::FormattedValue(field) if field.format_spec.is_none() => {
                    route_text(&field.value, statements)
                }
                value => text_of(value),
            })
            .collect(),
        Expr::BinOp(sum) if matches!(sum.op, Operator::Add) => Some(format!(
            "{}{}",
            route_text(&sum.left, statements)?,
            route_text(&sum.right, statements)?
        )),
        Expr::Name(name) => {
            let mut values = statements.iter().filter_map(|statement| match statement {
                Stmt::Assign(assign)
                    if assign
                        .targets
                        .iter()
                        .any(|to| is_name(to, name.id.as_str())) =>
                {
                    Some(text_of(&assign.value))
                }
                _ => None,
            });
            let first = values.next()?;
            values.next().is_none().then_some(first)?
        }
        _ => None,
    }
}

fn mentions_name(statement: &Stmt, name: &str) -> bool {
    let mut found = false;
    super::module_constants::visit_exprs_in_statements(
        std::slice::from_ref(statement),
        &mut |expr| found |= is_name(expr, name),
    );
    found
}

/// Whether the statements touch the list `name` only by adding to its end.
fn only_appends(statements: &[Stmt], name: &str) -> bool {
    statements.iter().all(|statement| match statement {
        Stmt::AugAssign(assign) => {
            is_name(&assign.target, name) && matches!(assign.op, Operator::Add)
                || !mentions_name(statement, name)
        }
        Stmt::Expr(expr) => match expr.value.as_ref() {
            Expr::Call(call) => match call.func.as_ref() {
                Expr::Attribute(attribute)
                    if matches!(attribute.attr.as_str(), "append" | "extend") =>
                {
                    is_name(&attribute.value, name)
                }
                _ => !mentions_name(statement, name),
            },
            _ => !mentions_name(statement, name),
        },
        Stmt::If(branch) => only_appends(&branch.body, name) && only_appends(&branch.orelse, name),
        Stmt::Try(tried) => {
            only_appends(&tried.body, name)
                && only_appends(&tried.orelse, name)
                && only_appends(&tried.finalbody, name)
        }
        statement => !mentions_name(statement, name),
    })
}

/// One piece of a requested path.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Piece {
    Text(String),
    /// A formatted value. `loose` when a plain variable holds it, which a loop
    /// or a parameter may set to a word of a route.
    Value {
        loose: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Path(Vec<Piece>),
    Name(String),
}

/// Whether a route answers a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Yes,
    No,
    Maybe,
}

/// What a request leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    View(View),
    /// No route answers.
    Nothing,
    /// An entry or a view that was not read may answer.
    Unknown,
}

fn view_of(entry: &Entry) -> Outcome {
    entry.view.clone().map_or(Outcome::Unknown, Outcome::View)
}

fn resolve(target: &Target, entries: &[Entry]) -> Outcome {
    match target {
        Target::Path(pieces) => {
            let Some(segments) = segments_of(pieces) else {
                return Outcome::Unknown;
            };
            for entry in entries {
                match answers(entry, &segments) {
                    Answer::No => {}
                    Answer::Yes => return view_of(entry),
                    Answer::Maybe => return Outcome::Unknown,
                }
            }
            Outcome::Nothing
        }
        Target::Name(name) => {
            let mut named = entries
                .iter()
                .filter(|entry| entry.name.as_ref() == Some(name));
            // A name no read entry has may stand in a table that was not read.
            let Some(first) = named.next() else {
                return Outcome::Unknown;
            };
            if named.all(|entry| entry.view == first.view) {
                view_of(first)
            } else {
                Outcome::Unknown
            }
        }
    }
}

/// The requested path's segments, without its leading slash and its query.
fn segments_of(pieces: &[Piece]) -> Option<Vec<Vec<Piece>>> {
    let mut segments = vec![Vec::new()];
    for piece in pieces {
        match piece {
            Piece::Value { .. } => segments.last_mut()?.push(piece.clone()),
            Piece::Text(text) => {
                let end = text.find(['?', '#']);
                let path = &text[..end.unwrap_or(text.len())];
                for (index, part) in path.split('/').enumerate() {
                    if index > 0 {
                        segments.push(Vec::new());
                    }
                    if !part.is_empty() {
                        segments.last_mut()?.push(Piece::Text(part.to_string()));
                    }
                }
                if end.is_some() {
                    break;
                }
            }
        }
    }
    // The path starts at the site root.
    (segments.len() > 1 && segments[0].is_empty()).then(|| segments.split_off(1))
}

fn answers(entry: &Entry, segments: &[Vec<Piece>]) -> Answer {
    let Some(route) = &entry.route else {
        return Answer::Maybe;
    };
    let parts: Vec<&str> = route.split('/').collect();
    let mut answer = Answer::Yes;
    for (index, part) in parts.iter().enumerate() {
        let last = index + 1 == parts.len();
        if last && entry.subtree {
            // `admin/` or `admin/lo`: the rest is not known.
            return match segments.get(index) {
                Some(segment) => match segment.first() {
                    Some(Piece::Text(text)) if !text.starts_with(part) => Answer::No,
                    None if !part.is_empty() => Answer::No,
                    _ => Answer::Maybe,
                },
                None => Answer::No,
            };
        }
        if part.contains("<path:") {
            return if last && part.starts_with("<path:") && part.ends_with('>') {
                match segments.get(index) {
                    Some(rest) if !rest.is_empty() || segments.len() > index + 1 => answer,
                    _ => Answer::No,
                }
            } else {
                Answer::Maybe
            };
        }
        let Some(segment) = segments.get(index) else {
            return Answer::No;
        };
        match answers_segment(part, segment) {
            Answer::No => return Answer::No,
            Answer::Maybe => answer = Answer::Maybe,
            Answer::Yes => {}
        }
    }
    if parts.len() == segments.len() {
        answer
    } else {
        Answer::No
    }
}

/// Stands for a formatted value inside a segment's text; no URL holds it.
const VALUE: char = '\u{0}';

fn answers_segment(part: &str, segment: &[Piece]) -> Answer {
    let text: String = segment
        .iter()
        .map(|piece| match piece {
            Piece::Text(text) => text.clone(),
            Piece::Value { .. } => VALUE.to_string(),
        })
        .collect();
    let formatted = text.contains(VALUE);
    let loose = segment
        .iter()
        .any(|piece| matches!(piece, Piece::Value { loose: true }));
    let Some((before, rest)) = part.split_once('<') else {
        return match (formatted, loose) {
            (false, _) if text == part => Answer::Yes,
            (false, _) | (true, false) => Answer::No,
            (true, true) => Answer::Maybe,
        };
    };
    let Some((converter, after)) = rest.split_once('>') else {
        return Answer::Maybe;
    };
    if after.contains('<') {
        return Answer::Maybe;
    }
    let Some(value) = text
        .strip_prefix(before)
        .and_then(|value| value.strip_suffix(after))
    else {
        // A formatted value may hold the fixed part.
        return if formatted { Answer::Maybe } else { Answer::No };
    };
    if value.is_empty() {
        return Answer::No;
    }
    let kind = converter.split_once(':').map_or("str", |(kind, _)| kind);
    let whole_value = value.chars().eq([VALUE]);
    let fits = match kind {
        "str" => true,
        "int" => value.chars().all(|ch| ch.is_ascii_digit()),
        "slug" => value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | VALUE)),
        "uuid" => {
            value.len() == 36
                && value.char_indices().all(|(at, ch)| match at {
                    8 | 13 | 18 | 23 => ch == '-',
                    _ => ch.is_ascii_digit() || ('a'..='f').contains(&ch),
                })
        }
        // A converter of the project's own.
        _ => return Answer::Maybe,
    };
    match (whole_value || fits, formatted) {
        (true, _) => Answer::Yes,
        (false, true) => Answer::Maybe,
        (false, false) => Answer::No,
    }
}

/// The test's own function and the class around it.
struct TestScope<'m> {
    module: &'m Module,
    class: Option<&'m ast::StmtClassDef>,
    body: &'m [Stmt],
    parameters: Vec<&'m str>,
}

fn function_of(statement: &Stmt) -> Option<(&str, &[Stmt], &ast::Arguments)> {
    match statement {
        Stmt::FunctionDef(function) => {
            Some((function.name.as_str(), &function.body, &function.args))
        }
        Stmt::AsyncFunctionDef(function) => {
            Some((function.name.as_str(), &function.body, &function.args))
        }
        _ => None,
    }
}

fn only_function<'s>(
    statements: &'s [Stmt],
    name: &str,
) -> Option<(&'s [Stmt], &'s ast::Arguments)> {
    let mut found = statements
        .iter()
        .filter_map(function_of)
        .filter(|(found, ..)| *found == name);
    let (_, body, args) = found.next()?;
    found.next().is_none().then_some((body, args))
}

fn requests_of_test(module: &Module, test: &PythonTest, reader: &mut Reader<'_>) -> DjangoRequests {
    let scope = match test.qualified_name.split_once('.') {
        None => only_function(&module.statements, &test.name).map(|found| (None, found)),
        Some((class, method)) => module
            .statements
            .iter()
            .find_map(|statement| match statement {
                Stmt::ClassDef(found) if found.name.as_str() == class => {
                    Some((Some(found), only_function(&found.body, method)?))
                }
                _ => None,
            }),
    };
    let Some((class, (body, args))) = scope else {
        return DjangoRequests::default();
    };
    let scope = TestScope {
        module,
        class,
        body,
        parameters: args
            .posonlyargs
            .iter()
            .chain(&args.args)
            .chain(&args.kwonlyargs)
            .map(|argument| argument.def.arg.as_str())
            .collect(),
    };
    let mut calls: Vec<(&str, Outcome)> = Vec::new();
    super::module_constants::visit_exprs_in_statements(body, &mut |expr| {
        let Expr::Call(call) = expr else { return };
        let Expr::Attribute(attribute) = call.func.as_ref() else {
            return;
        };
        let Some(verb) = VERBS.iter().find(|verb| **verb == attribute.attr.as_str()) else {
            return;
        };
        let outcome = if scope.is_client(&attribute.value, test) {
            argument(call, 0, "path")
                .and_then(|target| scope.target(target, 0))
                .map_or(Outcome::Unknown, |target| resolve(&target, &reader.entries))
        } else {
            Outcome::Unknown
        };
        calls.push((verb, outcome));
        // `follow=True` sends more requests, to URLs the view chooses.
        if call.keywords.iter().any(|keyword| {
            keyword
                .arg
                .as_ref()
                .is_none_or(|name| name.as_str() == "follow")
        }) {
            calls.push((verb, Outcome::Unknown));
        }
    });
    let mut requests = DjangoRequests::default();
    let mut views = BTreeSet::new();
    let mut unknown = BTreeSet::new();
    for (verb, outcome) in calls {
        let run = match outcome {
            Outcome::Unknown => None,
            Outcome::Nothing => Some(BTreeSet::new()),
            Outcome::View(view) => {
                let run = reader.classes_run(&view, 0);
                let name = if view.class {
                    format!("{}.{verb}", view.name)
                } else {
                    view.name
                };
                views.insert((view.file, name));
                run
            }
        };
        match run {
            Some(run) => requests
                .verbs
                .entry(verb.to_string())
                .or_default()
                .extend(run),
            None => {
                unknown.insert(verb);
            }
        }
    }
    requests
        .verbs
        .retain(|verb, _| !unknown.contains(verb.as_str()));
    requests.views = views.into_iter().collect();
    requests
}

impl TestScope<'_> {
    /// Whether requests of `receiver` go through the project's URL table.
    fn is_client(&self, receiver: &Expr, test: &PythonTest) -> bool {
        match receiver {
            Expr::Name(name) => {
                let name = name.id.as_str();
                if self.parameters.contains(&name) {
                    // pytest-django's fixtures, when the project has none of
                    // the name.
                    return matches!(name, "client" | "admin_client")
                        && assigned(self.body, |to| is_name(to, name)).next().is_none()
                        && !test.fixture_defs.iter().any(|fixture| fixture.name == name);
                }
                self.only_value(assigned(self.body, |to| is_name(to, name)))
                    .is_some_and(|value| self.builds_client(value))
            }
            Expr::Attribute(_) => {
                let Some(name) = self_attribute(receiver) else {
                    return false;
                };
                let mut values = self.class_values(name).peekable();
                if values.peek().is_none() {
                    return name == "client" && self.class.is_some();
                }
                self.only_value(values)
                    .is_some_and(|value| self.builds_client(value))
            }
            _ => false,
        }
    }

    fn builds_client(&self, value: &Expr) -> bool {
        let Expr::Call(call) = value else {
            return false;
        };
        expr_full_name(&call.func)
            .and_then(|name| imported_path(&name, &self.module.statements, &self.module.imports))
            .is_some_and(|path| CLIENTS.contains(&path.as_str()))
    }

    fn only_value<'e>(&self, mut values: impl Iterator<Item = &'e Expr>) -> Option<&'e Expr> {
        let value = values.next()?;
        values.next().is_none().then_some(value)
    }

    /// Every value the class gives `self.<name>`, in any method or as a class
    /// attribute.
    fn class_values<'s>(&'s self, name: &'s str) -> impl Iterator<Item = &'s Expr> + 's {
        self.class.into_iter().flat_map(move |class| {
            let own = class
                .body
                .iter()
                .filter_map(move |statement| match statement {
                    Stmt::Assign(assign) if assign.targets.iter().any(|to| is_name(to, name)) => {
                        Some(assign.value.as_ref())
                    }
                    _ => None,
                });
            let in_methods =
                class
                    .body
                    .iter()
                    .filter_map(function_of)
                    .flat_map(move |(_, body, _)| {
                        assigned(body, move |to| self_attribute(to) == Some(name))
                    });
            own.chain(in_methods)
        })
    }

    /// The path or route name a request's first argument holds.
    fn target(&self, expr: &Expr, depth: usize) -> Option<Target> {
        if depth > MAX_DEPTH {
            return None;
        }
        match expr {
            Expr::Name(name) if !self.parameters.contains(&name.id.as_str()) => {
                let name = name.id.as_str();
                if binds_otherwise(self.body, name) {
                    return None;
                }
                let value = self.only_value(assigned(self.body, |to| is_name(to, name)))?;
                self.target(value, depth + 1)
            }
            Expr::Attribute(_) => {
                let value = self.only_value(self.class_values(self_attribute(expr)?))?;
                // A value set in `setUp` reads that method's own names.
                match self.target(value, depth + 1)? {
                    Target::Path(pieces) => Some(Target::Path(pieces)),
                    name => Some(name),
                }
            }
            Expr::Call(call)
                if matches!(callee(call).as_deref(), Some("reverse" | "reverse_lazy")) =>
            {
                let path = expr_full_name(&call.func).and_then(|name| {
                    imported_path(&name, &self.module.statements, &self.module.imports)
                })?;
                let from_django = [
                    "django.urls.reverse",
                    "django.urls.reverse_lazy",
                    "django.shortcuts.reverse",
                    "rest_framework.reverse.reverse",
                ]
                .contains(&path.as_str());
                from_django
                    .then(|| argument(call, 0, "viewname").and_then(text_of))?
                    .map(Target::Name)
            }
            Expr::BinOp(sum) if matches!(sum.op, Operator::Add) => {
                match self.target(&sum.left, depth + 1)? {
                    Target::Path(mut pieces) => {
                        pieces.extend(self.pieces(&sum.right, depth + 1)?);
                        Some(Target::Path(pieces))
                    }
                    // `reverse("price") + "?page=2"`.
                    name => text_of(&sum.right)
                        .is_some_and(|text| text.starts_with('?'))
                        .then_some(name),
                }
            }
            expr => self.pieces(expr, depth).map(Target::Path),
        }
    }

    /// The pieces of a literal or formatted string.
    fn pieces(&self, expr: &Expr, depth: usize) -> Option<Vec<Piece>> {
        match expr {
            Expr::Constant(_) => text_of(expr).map(|text| vec![Piece::Text(text)]),
            Expr::JoinedStr(joined) => {
                let fields: Vec<Option<Target>> = joined
                    .values
                    .iter()
                    .map(|value| match value {
                        Expr::FormattedValue(field) => self.target(&field.value, depth + 1),
                        _ => None,
                    })
                    .collect();
                // `f"{self.url}?page=2"`.
                let mut pieces = Vec::new();
                for (value, field) in joined.values.iter().zip(fields) {
                    match (value, field) {
                        (Expr::FormattedValue(_), Some(Target::Path(known))) => {
                            pieces.extend(known)
                        }
                        (Expr::FormattedValue(_), Some(Target::Name(_))) => return None,
                        (Expr::FormattedValue(field), None) => pieces.push(Piece::Value {
                            loose: is_loose(&field.value),
                        }),
                        (value, _) => pieces.push(Piece::Text(text_of(value)?)),
                    }
                }
                Some(pieces)
            }
            // `"/checks/%s/" % self.check.code`.
            Expr::BinOp(format) if matches!(format.op, Operator::Mod) => {
                let text = text_of(&format.left)?;
                let loose = match format.right.as_ref() {
                    Expr::Tuple(values) => values.elts.iter().any(is_loose),
                    value => is_loose(value),
                };
                let mut pieces = Vec::new();
                for (index, part) in text.split('%').enumerate() {
                    let part = if index == 0 {
                        part
                    } else {
                        pieces.push(Piece::Value { loose });
                        part.strip_prefix(['s', 'd'])?
                    };
                    pieces.push(Piece::Text(part.to_string()));
                }
                Some(pieces)
            }
            _ => None,
        }
    }
}

/// Whether a formatted value is a plain variable.
fn is_loose(value: &Expr) -> bool {
    matches!(value, Expr::Name(_))
}

fn self_attribute(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Attribute(attribute)
            if is_name(&attribute.value, "self") || is_name(&attribute.value, "cls") =>
        {
            Some(attribute.attr.as_str())
        }
        _ => None,
    }
}

/// The assignments of a body, at any depth of its blocks.
fn assignments<'s>(body: &'s [Stmt], out: &mut Vec<&'s ast::StmtAssign>) {
    for statement in body {
        match statement {
            Stmt::Assign(assign) => out.push(assign),
            Stmt::If(branch) => {
                assignments(&branch.body, out);
                assignments(&branch.orelse, out);
            }
            Stmt::For(each) => {
                assignments(&each.body, out);
                assignments(&each.orelse, out);
            }
            Stmt::While(each) => {
                assignments(&each.body, out);
                assignments(&each.orelse, out);
            }
            Stmt::With(with) => assignments(&with.body, out),
            Stmt::AsyncWith(with) => assignments(&with.body, out),
            Stmt::Try(tried) => {
                assignments(&tried.body, out);
                for ast::ExceptHandler::ExceptHandler(handler) in &tried.handlers {
                    assignments(&handler.body, out);
                }
                assignments(&tried.orelse, out);
                assignments(&tried.finalbody, out);
            }
            _ => {}
        }
    }
}

/// The values the body assigns to a target.
fn assigned<'s>(
    body: &'s [Stmt],
    is_target: impl Fn(&Expr) -> bool + 's,
) -> impl Iterator<Item = &'s Expr> + 's {
    let mut all = Vec::new();
    assignments(body, &mut all);
    all.into_iter()
        .filter(move |assign| assign.targets.iter().any(&is_target))
        .map(|assign| assign.value.as_ref())
}

/// Whether a loop, a `with` or an unpacking binds the name.
fn binds_otherwise(body: &[Stmt], name: &str) -> bool {
    let mut stores = 0;
    super::module_constants::visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Name(found) = expr
            && found.id.as_str() == name
            && !matches!(found.ctx, ast::ExprContext::Load)
        {
            stores += 1;
        }
    });
    stores != assigned(body, |to| is_name(to, name)).count()
}
