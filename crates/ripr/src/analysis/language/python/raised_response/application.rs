//! Whether the application behind a changed route answers a raised
//! `HTTPException` as the framework does, and whether the test's client sends
//! the request to that application (#20407).
//!
//! A status or a detail can be hidden after the raise: by a middleware or an
//! exception handler from a package, by a second application bound to the same
//! name, by a package that receives the application. The application is read
//! as plain only when every use of its name is a form listed here. For a
//! pinned 404 the client is read the same way, because the framework answers
//! 404 itself when a request never gets to the route.

use super::super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::super::source_facts::parse_module_result;
use super::super::source_utils::is_test_file;
use super::super::{PythonOwner, expr_full_name};
use super::REQUEST_METHODS;
use rustpython_parser::ast::{self, Constant, Expr, ExprContext, Mod, Ranged, Stmt};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

const FRAMEWORK: [&str; 2] = ["fastapi", "starlette"];

/// Constructor arguments that change no answer to a raised exception.
const PLAIN_ARGUMENTS: [&str; 24] = [
    "contact",
    "debug",
    "default_response_class",
    "dependencies",
    "deprecated",
    "description",
    "docs_url",
    "generate_unique_id_function",
    "include_in_schema",
    "license_info",
    "lifespan",
    "on_shutdown",
    "on_startup",
    "openapi_tags",
    "openapi_url",
    "prefix",
    "redoc_url",
    "responses",
    "servers",
    "summary",
    "swagger_ui_parameters",
    "tags",
    "title",
    "version",
];

/// Attributes of an application that take no part in answering a request.
const PASSIVE_ATTRIBUTES: [&str; 8] = [
    "add_event_handler",
    "description",
    "openapi",
    "openapi_schema",
    "state",
    "title",
    "url_path_for",
    "version",
];

/// Framework middleware that passes a raised status and its body through, or
/// answers only 307 or 400 itself.
const PASSING_MIDDLEWARE: [&str; 5] = [
    "CORSMiddleware",
    "GZipMiddleware",
    "HTTPSRedirectMiddleware",
    "SessionMiddleware",
    "TrustedHostMiddleware",
];

/// Parts of a request that a middleware may use. None leads back to the
/// request's `scope`, which holds the path that selects the route.
const REQUEST_READS: [&str; 7] = [
    "client",
    "cookies",
    "headers",
    "method",
    "query_params",
    "state",
    "url",
];

/// Builtins that reach a module's names without spelling them.
const REFLECTION: [&str; 7] = [
    "__import__",
    "eval",
    "exec",
    "globals",
    "import_module",
    "locals",
    "vars",
];

const CLIENTS: [&str; 3] = ["TestClient", "AsyncClient", "ASGITransport"];

struct Module<'a> {
    file: &'a Path,
    body: Vec<Stmt>,
    bindings: Vec<(String, Binding)>,
}

#[derive(Clone, PartialEq, Eq)]
enum Binding {
    /// `from module import name`, or `import module` without a name.
    Import(String, Option<String>),
    Definition,
    Parameter,
    Store,
}

impl<'a> Module<'a> {
    fn read(file: &'a Path, source: &str) -> Option<Self> {
        let Mod::Module(module) = parse_module_result(file, source).ok()? else {
            return None;
        };
        let bindings = bindings(&module.body);
        Some(Self {
            file,
            body: module.body,
            bindings,
        })
    }

    fn bound<'b>(&'b self, name: &'b str) -> impl Iterator<Item = &'b Binding> + 'b {
        self.bindings
            .iter()
            .filter(move |(bound, _)| bound == name)
            .map(|(_, binding)| binding)
    }

    /// The import that alone binds `name`; a repeated import is one binding.
    fn import_of<'b>(&'b self, name: &str) -> Option<(&'b str, Option<&'b str>)> {
        let mut bound = self
            .bindings
            .iter()
            .filter(|(bound, _)| bound == name)
            .map(|(_, binding)| binding);
        let first = bound.next()?;
        let Binding::Import(module, imported) = first else {
            return None;
        };
        bound
            .all(|other| other == first)
            .then_some((module.as_str(), imported.as_deref()))
    }

    /// Whether `callee` is `name` of one of `packages`, imported by that name
    /// or reached through an imported module.
    fn is_from(&self, callee: &Expr, name: &str, packages: &[&str]) -> bool {
        let inside = |module: &str| {
            packages
                .iter()
                .any(|package| module.split('.').next() == Some(package))
        };
        match callee {
            Expr::Name(node) => {
                node.id.as_str() == name
                    && self
                        .import_of(name)
                        .is_some_and(|(module, imported)| imported == Some(name) && inside(module))
            }
            Expr::Attribute(node) => {
                node.attr.as_str() == name
                    && expr_full_name(&node.value).is_some_and(|path| {
                        self.import_of(path.split('.').next().unwrap_or_default())
                            .is_some_and(|(module, _)| inside(module))
                    })
            }
            _ => false,
        }
    }
}

fn bindings(body: &[Stmt]) -> Vec<(String, Binding)> {
    let mut found = Vec::new();
    let parameters = |arguments: &ast::Arguments, found: &mut Vec<(String, Binding)>| {
        let plain = arguments
            .posonlyargs
            .iter()
            .chain(&arguments.args)
            .chain(&arguments.kwonlyargs)
            .map(|argument| &argument.def);
        let spread = arguments.vararg.iter().chain(&arguments.kwarg);
        for argument in plain.chain(spread.map(|argument| argument.as_ref())) {
            found.push((argument.arg.to_string(), Binding::Parameter));
        }
    };
    visit_statements(body, &mut |stmt| match stmt {
        Stmt::Import(import) => {
            for alias in &import.names {
                let module = alias.name.to_string();
                let root = module.split('.').next().unwrap_or_default().to_string();
                let (name, module) = match &alias.asname {
                    Some(name) => (name.to_string(), module),
                    None => (root.clone(), root),
                };
                found.push((name, Binding::Import(module, None)));
            }
        }
        Stmt::ImportFrom(import) => {
            let module = import
                .module
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default();
            // A relative import never names a package from outside.
            let module = match import.level {
                Some(level) if level.to_u32() > 0 => format!(".{module}"),
                _ => module,
            };
            for alias in &import.names {
                let name = alias.asname.as_ref().unwrap_or(&alias.name).to_string();
                found.push((
                    name,
                    Binding::Import(module.clone(), Some(alias.name.to_string())),
                ));
            }
        }
        Stmt::FunctionDef(function) => {
            found.push((function.name.to_string(), Binding::Definition));
            parameters(&function.args, &mut found);
        }
        Stmt::AsyncFunctionDef(function) => {
            found.push((function.name.to_string(), Binding::Definition));
            parameters(&function.args, &mut found);
        }
        Stmt::ClassDef(class) => found.push((class.name.to_string(), Binding::Definition)),
        _ => {}
    });
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Name(name) = expr
            && name.ctx != ExprContext::Load
        {
            found.push((name.id.to_string(), Binding::Store));
        }
    });
    found
}

/// The workspace's applications and routers: the names that a constructor of
/// the framework is assigned to, per file.
struct Applications<'a> {
    modules: Vec<Module<'a>>,
    names: BTreeSet<String>,
    /// Names of the workspace's own modules and packages.
    stems: BTreeSet<String>,
}

impl<'a> Applications<'a> {
    fn read(sources: &'a HashMap<PathBuf, String>) -> Option<Self> {
        let modules = sources
            .iter()
            .map(|(file, source)| Module::read(file, source))
            .collect::<Option<Vec<_>>>()?;
        let names = modules.iter().flat_map(constructed).collect();
        let stems = sources
            .keys()
            .flat_map(|file| {
                let package = file.parent().and_then(Path::file_name);
                [file.file_stem(), package]
            })
            .flatten()
            .map(|part| part.to_string_lossy().into_owned())
            .collect();
        Some(Self {
            modules,
            names,
            stems,
        })
    }

    fn is_workspace_module(&self, dotted: &str) -> bool {
        !FRAMEWORK.contains(&dotted.split('.').next().unwrap_or_default())
            && self
                .stems
                .contains(dotted.rsplit('.').next().unwrap_or_default())
    }

    /// Whether `expr` in `module` names one of the applications.
    fn is_application(&self, module: &Module<'_>, expr: &Expr) -> bool {
        match expr {
            Expr::Name(name) => {
                let name = name.id.as_str();
                self.names.contains(name) && constructed(module).iter().any(|own| own == name)
                    || module.bound(name).any(|binding| {
                        matches!(binding, Binding::Import(from, Some(imported))
                            if self.names.contains(imported)
                                && (from == "." || self.is_workspace_module(from))
                                // `from app import main`: a module of that name.
                                && !(self.stems.contains(imported)
                                    && !self.exports(from, imported)))
                    })
            }
            Expr::Attribute(node) => {
                self.names.contains(node.attr.as_str())
                    && match node.value.as_ref() {
                        Expr::Name(base) => match module.import_of(base.id.as_str()) {
                            Some((from, None)) => self.is_workspace_module(from),
                            Some((_, Some(imported))) => self.stems.contains(imported),
                            None => false,
                        },
                        Expr::Attribute(base) => self.stems.contains(base.attr.as_str()),
                        _ => false,
                    }
            }
            _ => false,
        }
    }

    /// Whether a workspace module `from` binds `name` itself.
    fn exports(&self, from: &str, name: &str) -> bool {
        let last = from.rsplit('.').next().unwrap_or_default();
        self.modules.iter().any(|module| {
            let stem = module.file.file_stem().is_some_and(|stem| stem == last);
            let package = module.file.ends_with("__init__.py")
                && module
                    .file
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|package| package == last);
            (stem || package) && module.bound(name).next().is_some()
        })
    }
}

/// Names that `module` assigns a plain `FastAPI(...)` or `APIRouter(...)`.
fn constructed(module: &Module<'_>) -> Vec<String> {
    let mut names = Vec::new();
    visit_statements(&module.body, &mut |stmt| {
        let (target, value) = match stmt {
            Stmt::Assign(assign) => match assign.targets.as_slice() {
                [target] => (target, assign.value.as_ref()),
                _ => return,
            },
            Stmt::AnnAssign(assign) => match assign.value.as_deref() {
                Some(value) => (assign.target.as_ref(), value),
                None => return,
            },
            _ => return,
        };
        if let (Expr::Name(name), Expr::Call(call)) = (target, value)
            && ["FastAPI", "APIRouter"]
                .iter()
                .any(|class| module.is_from(&call.func, class, &FRAMEWORK))
        {
            names.push(name.id.to_string());
        }
    });
    names
}

/// Whether nothing the workspace's code does to the application of `handler`
/// can change or replace the answer to a raised `HTTPException`.
pub(super) fn application_answers_plainly(
    handler: &PythonOwner,
    sources: &HashMap<PathBuf, String>,
) -> bool {
    let Some(applications) = Applications::read(sources) else {
        return false;
    };
    let own = applications
        .modules
        .iter()
        .find(|module| module.file == handler.file)
        .map(constructed)
        .unwrap_or_default();
    handler
        .route_receivers
        .iter()
        .all(|receiver| own.contains(receiver))
        && applications
            .modules
            .iter()
            .all(|module| module_keeps_answers(&applications, module))
}

fn module_keeps_answers(applications: &Applications<'_>, module: &Module<'_>) -> bool {
    let own = constructed(module);
    // One name, one application. A parameter in a test module is a fixture.
    let test = is_test_file(module.file);
    if applications.names.iter().any(|name| {
        let bound: Vec<&Binding> = module
            .bound(name)
            .filter(|binding| test || **binding != Binding::Parameter)
            .collect();
        let refers = own.contains(name)
            || bound.iter().any(|binding| {
                matches!(binding, Binding::Import(from, Some(imported))
                    if imported == name && (from == "." || applications.is_workspace_module(from)))
            });
        refers && bound.iter().any(|binding| *binding != bound[0])
            || own
                .iter()
                .filter(|constructed| *constructed == name)
                .count()
                > 1
            || own.contains(name) && bound.len() > 1
    }) {
        return false;
    }
    let mut allowed: Vec<usize> = Vec::new();
    let mut plain = true;
    // The `app` that a middleware's `__init__` receives is the next
    // application, which `keeps_next_application` reads.
    let mut received: Vec<(usize, usize)> = Vec::new();
    visit_statements(&module.body, &mut |stmt| {
        if let Stmt::FunctionDef(function) = stmt
            && function.name.as_str() == "__init__"
            && function
                .args
                .args
                .iter()
                .any(|argument| argument.def.arg.as_str() == "app")
        {
            let range = function.range();
            received.push((usize::from(range.start()), usize::from(range.end())));
        }
    });
    visit_statements(&module.body, &mut |stmt| {
        let (decorators, arguments, function) = match stmt {
            Stmt::FunctionDef(function) => {
                (&function.decorator_list, &function.args, &function.body)
            }
            Stmt::AsyncFunctionDef(function) => {
                (&function.decorator_list, &function.args, &function.body)
            }
            _ => return,
        };
        for decorator in decorators {
            let Expr::Call(call) = decorator else {
                continue;
            };
            let Expr::Attribute(method) = call.func.as_ref() else {
                continue;
            };
            let name = method.attr.as_str();
            if matches!(name, "middleware" | "exception_handler") {
                plain &= answers_itself(module, function);
            }
            if name == "middleware" {
                plain &= passes_request_on(arguments, function);
            }
            if REQUEST_METHODS.contains(&name)
                || matches!(
                    name,
                    "api_route" | "exception_handler" | "middleware" | "on_event" | "websocket"
                )
            {
                allowed.push(offset(&method.value));
            }
        }
    });
    visit_exprs_in_statements(&module.body, &mut |expr| match expr {
        Expr::Attribute(node) if PASSIVE_ATTRIBUTES.contains(&node.attr.as_str()) => {
            allowed.push(offset(&node.value));
        }
        Expr::Attribute(node) if node.ctx != ExprContext::Load => {
            plain &= !replaces_answers(module, node);
        }
        Expr::Call(call) => {
            plain &= call_keeps_answers(applications, module, call, &mut allowed);
        }
        _ => {}
    });
    let mut refers = false;
    let mut reflects = false;
    visit_exprs_in_statements(&module.body, &mut |expr| {
        let load = match expr {
            Expr::Name(name) => name.ctx == ExprContext::Load,
            // `main.app = other` replaces the application.
            Expr::Attribute(_) => true,
            _ => false,
        };
        let at = offset(expr);
        if load && applications.is_application(module, expr) {
            refers = true;
            let next = matches!(expr, Expr::Name(name) if name.id.as_str() == "app")
                && received
                    .iter()
                    .any(|(start, end)| *start <= at && at < *end);
            plain &= next || allowed.contains(&at);
        }
        // `globals()["app"]` reaches the application without its name.
        reflects |= matches!(expr, Expr::Name(name) if REFLECTION.contains(&name.id.as_str()));
    });
    plain && !(refers && reflects)
}

/// Whether a store to this attribute can change how answers are made:
/// `Log.dispatch = ...`, or any attribute of a framework class.
fn replaces_answers(module: &Module<'_>, node: &ast::ExprAttribute) -> bool {
    let name = node.attr.as_str();
    name.starts_with("__")
        || matches!(
            name,
            "build_middleware_stack" | "dispatch" | "dispatch_func"
        )
        || expr_full_name(&node.value).is_some_and(|path| {
            module
                .import_of(path.split('.').next().unwrap_or_default())
                .is_some_and(|(from, _)| {
                    FRAMEWORK.contains(&from.split('.').next().unwrap_or_default())
                })
        })
}

fn offset(expr: &Expr) -> usize {
    usize::from(expr.range().start())
}

/// Whether `call` leaves the answers alone. Uses of an application that it may
/// have are added to `allowed`.
fn call_keeps_answers(
    applications: &Applications<'_>,
    module: &Module<'_>,
    call: &ast::ExprCall,
    allowed: &mut Vec<usize>,
) -> bool {
    let last = match call.func.as_ref() {
        Expr::Attribute(node) => node.attr.as_str(),
        Expr::Name(name) => name.id.as_str(),
        _ => return true,
    };
    let receiver = match call.func.as_ref() {
        Expr::Attribute(node) => Some(offset(&node.value)),
        _ => None,
    };
    let first = call.args.first().or_else(|| {
        call.keywords
            .iter()
            .find(|keyword| {
                keyword.arg.as_ref().is_some_and(|arg| {
                    matches!(
                        arg.as_str(),
                        "app" | "router" | "middleware_class" | "handler"
                    )
                })
            })
            .map(|keyword| &keyword.value)
    });
    match last {
        "FastAPI" | "APIRouter" => {
            call.args.is_empty()
                && call.keywords.iter().all(|keyword| {
                    keyword
                        .arg
                        .as_ref()
                        .is_some_and(|arg| PLAIN_ARGUMENTS.contains(&arg.as_str()))
                })
        }
        // Another application answers for that host.
        "host" | "Host" => false,
        "include_router" => {
            allowed.extend(receiver);
            allowed.extend(first.map(offset));
            first.is_some_and(|router| applications.is_application(module, router))
        }
        "add_middleware" | "Middleware" => {
            allowed.extend(receiver);
            !call
                .keywords
                .iter()
                .any(|keyword| keyword.arg.as_ref().is_none_or(|arg| arg == "dispatch"))
                && first.is_some_and(|class| middleware_passes(applications, module, class))
        }
        "add_exception_handler" => {
            allowed.extend(receiver);
            call.args
                .get(1)
                .or_else(|| {
                    call.keywords
                        .iter()
                        .find(|keyword| keyword.arg.as_ref().is_some_and(|arg| arg == "handler"))
                        .map(|keyword| &keyword.value)
                })
                .and_then(|function| definition(applications, module, function))
                .is_some_and(|(home, stmt)| match stmt {
                    Stmt::FunctionDef(function) => {
                        function.decorator_list.is_empty() && answers_itself(home, &function.body)
                    }
                    Stmt::AsyncFunctionDef(function) => {
                        function.decorator_list.is_empty() && answers_itself(home, &function.body)
                    }
                    _ => false,
                })
        }
        "TestClient" | "AsyncClient" | "ASGITransport" => {
            if is_client(module, &call.func) {
                allowed.extend(first.map(offset));
            }
            true
        }
        "run" if expr_full_name(&call.func).as_deref() == Some("uvicorn.run") => {
            allowed.extend(first.map(offset));
            true
        }
        _ => true,
    }
}

/// The only definition in the workspace of the function or class `expr` names.
fn definition<'m>(
    applications: &'m Applications<'_>,
    module: &Module<'_>,
    expr: &Expr,
) -> Option<(&'m Module<'m>, &'m Stmt)> {
    let Expr::Name(name) = expr else {
        return None;
    };
    let mut bound = module.bound(name.id.as_str());
    let (Some(binding), None) = (bound.next(), bound.next()) else {
        return None;
    };
    let name = match binding {
        Binding::Definition => name.id.as_str(),
        Binding::Import(from, Some(imported)) if applications.is_workspace_module(from) => imported,
        _ => return None,
    };
    let mut found = applications.modules.iter().flat_map(|home| {
        home.body
            .iter()
            .filter(|stmt| match stmt {
                Stmt::FunctionDef(function) => function.name.as_str() == name,
                Stmt::AsyncFunctionDef(function) => function.name.as_str() == name,
                Stmt::ClassDef(class) => class.name.as_str() == name,
                _ => false,
            })
            .map(move |stmt| (home, stmt))
    });
    let (Some(only), None) = (found.next(), found.next()) else {
        return None;
    };
    Some(only)
}

/// A framework middleware known to pass a raised status through, or a
/// `BaseHTTPMiddleware` of the workspace whose `dispatch` can be read.
fn middleware_passes(applications: &Applications<'_>, module: &Module<'_>, class: &Expr) -> bool {
    if PASSING_MIDDLEWARE
        .iter()
        .any(|name| module.is_from(class, name, &FRAMEWORK))
    {
        return true;
    }
    let Some((home, Stmt::ClassDef(class))) = definition(applications, module, class) else {
        return false;
    };
    let [base] = class.bases.as_slice() else {
        return false;
    };
    home.is_from(base, "BaseHTTPMiddleware", &FRAMEWORK)
        && class.keywords.is_empty()
        && class.decorator_list.is_empty()
        && class.body.iter().all(|stmt| match stmt {
            Stmt::AsyncFunctionDef(function) => {
                function.name.as_str() == "dispatch"
                    && function.decorator_list.is_empty()
                    && answers_itself(home, &function.body)
                    && passes_request_on(&function.args, &function.body)
                    && keeps_own_application(&function.body)
            }
            Stmt::FunctionDef(function) => match function.name.as_str() {
                "__init__" => keeps_next_application(&function.body),
                // `__call__` would take the place of the base class's own.
                name => {
                    name != "dispatch"
                        && !name.starts_with("__")
                        && keeps_own_application(&function.body)
                }
            },
            Stmt::Expr(_) | Stmt::Pass(_) | Stmt::AnnAssign(_) => true,
            _ => false,
        })
}

/// Whether a middleware's `__init__` hands on the application it received and
/// leaves `dispatch` in place: `super().__init__(app)`.
fn keeps_next_application(body: &[Stmt]) -> bool {
    let mut handed: Vec<usize> = Vec::new();
    let mut plain = true;
    visit_exprs_in_statements(body, &mut |expr| match expr {
        Expr::Call(call) => {
            let base = matches!(call.func.as_ref(), Expr::Attribute(func)
                if func.attr.as_str() == "__init__"
                    && matches!(func.value.as_ref(), Expr::Call(target)
                        if target.args.is_empty()
                            && expr_full_name(&target.func).as_deref() == Some("super")));
            if base {
                plain &= call.args.len() == 1 && call.keywords.is_empty();
                handed.extend(call.args.first().map(offset));
            }
        }
        Expr::Attribute(node) if node.ctx != ExprContext::Load => {
            plain &= !matches!(node.attr.as_str(), "app" | "dispatch" | "dispatch_func");
        }
        _ => {}
    });
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Name(name) = expr
            && name.id.as_str() == "app"
        {
            plain &= handed.contains(&offset(expr));
        }
    });
    plain && handed.len() == 1
}

/// Whether a method of a middleware leaves the application behind it alone:
/// `self.app = other` answers the request elsewhere, and so may a function
/// that receives the middleware.
fn keeps_own_application(body: &[Stmt]) -> bool {
    let mut read: Vec<usize> = Vec::new();
    let mut plain = true;
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Attribute(node) = expr {
            let name = node.attr.as_str();
            plain &= !matches!(name, "app" | "dispatch" | "dispatch_func")
                && !(name.starts_with("__") && name.ends_with("__"));
            read.push(offset(&node.value));
        }
    });
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Name(name) = expr
            && name.id.as_str() == "self"
        {
            plain &= read.contains(&offset(expr));
        }
    });
    plain
}

/// Whether a middleware hands on the request it received, with the path it
/// had. A changed `request.scope["path"]` sends the request to another route,
/// or to none, and the framework answers that itself. The request is only
/// given to `call_next` or asked for a part listed in [`REQUEST_READS`].
fn passes_request_on(arguments: &ast::Arguments, body: &[Stmt]) -> bool {
    // `(request, call_next)`, after `self` in a method.
    let plain = arguments.posonlyargs.is_empty()
        && arguments.kwonlyargs.is_empty()
        && arguments.vararg.is_none()
        && arguments.kwarg.is_none();
    let request = match arguments.args.as_slice() {
        [request, next] if next.def.arg.as_str() == "call_next" => request.def.arg.as_str(),
        [own, request, next]
            if own.def.arg.as_str() == "self" && next.def.arg.as_str() == "call_next" =>
        {
            request.def.arg.as_str()
        }
        _ => return false,
    };
    let is_request = |expr: &Expr| matches!(expr, Expr::Name(name) if name.id.as_str() == request);
    let mut plain = plain;
    let mut allowed: Vec<usize> = Vec::new();
    visit_exprs_in_statements(body, &mut |expr| match expr {
        Expr::Attribute(node)
            if node.ctx == ExprContext::Load && REQUEST_READS.contains(&node.attr.as_str()) =>
        {
            allowed.push(offset(&node.value));
        }
        Expr::Call(call) if matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "call_next") => {
            match call.args.as_slice() {
                [only] if call.keywords.is_empty() && is_request(only) => {
                    allowed.push(offset(only));
                }
                _ => plain = false,
            }
        }
        _ => {}
    });
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Name(name) = expr {
            plain &= match name.id.as_str() {
                own if own == request => {
                    name.ctx == ExprContext::Load && allowed.contains(&offset(expr))
                }
                "call_next" => name.ctx == ExprContext::Load,
                _ => true,
            };
        }
    });
    plain
}

/// Whether each `return` of a middleware or an exception handler gives the
/// response of the next application unchanged or a response the function
/// constructs. Another call may answer anything.
fn answers_itself(module: &Module<'_>, body: &[Stmt]) -> bool {
    let is_answer = |expr: &Expr| match expr {
        Expr::Await(node) => matches!(node.value.as_ref(), Expr::Call(call)
            if matches!(call.func.as_ref(), Expr::Name(name)
                if name.id.as_str() == "call_next")
                || module.is_from(&call.func, "http_exception_handler", &FRAMEWORK)),
        Expr::Call(call) => match call.func.as_ref() {
            Expr::Name(name) => {
                name.id.ends_with("Response")
                    && module.is_from(&call.func, name.id.as_str(), &FRAMEWORK)
            }
            _ => false,
        },
        _ => false,
    };
    let mut answers: Vec<String> = Vec::new();
    let mut others: Vec<String> = Vec::new();
    let mut returned: Vec<usize> = Vec::new();
    let mut plain = true;
    visit_statements(body, &mut |stmt| match stmt {
        Stmt::Assign(assign) => {
            for target in &assign.targets {
                if let Expr::Name(name) = target {
                    if is_answer(&assign.value) {
                        answers.push(name.id.to_string());
                    } else {
                        others.push(name.id.to_string());
                    }
                }
            }
        }
        Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_) => plain = false,
        _ => {}
    });
    let kept = |expr: &Expr| {
        matches!(expr, Expr::Name(name)
        if answers.iter().any(|answer| answer == name.id.as_str())
            && !others.iter().any(|other| other == name.id.as_str()))
    };
    visit_statements(body, &mut |stmt| {
        if let Stmt::Return(node) = stmt {
            let value = node.value.as_deref();
            plain &= value.is_some_and(|value| is_answer(value) || kept(value));
            returned.extend(value.map(offset));
        }
    });
    // The response is only decorated, and `call_next` is only called.
    let mut stores = 0;
    let mut allowed = returned;
    visit_exprs_in_statements(body, &mut |expr| match expr {
        Expr::Attribute(node)
            if matches!(
                node.attr.as_str(),
                "headers" | "set_cookie" | "delete_cookie" | "status_code"
            ) =>
        {
            allowed.push(offset(&node.value));
        }
        Expr::Call(call)
            if matches!(call.func.as_ref(), Expr::Name(name)
            if name.id.as_str() == "call_next") =>
        {
            allowed.push(offset(&call.func));
        }
        Expr::Name(name)
            if name.ctx != ExprContext::Load
                && answers.iter().any(|answer| answer == name.id.as_str()) =>
        {
            stores += 1;
        }
        _ => {}
    });
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Name(name) = expr
            && name.ctx == ExprContext::Load
            && (name.id.as_str() == "call_next"
                || answers.iter().any(|answer| answer == name.id.as_str()))
        {
            plain &= allowed.contains(&offset(expr));
        }
    });
    plain && stores == answers.len()
}

/// The framework's test client, or the client and the transport of `httpx`.
fn is_client(module: &Module<'_>, callee: &Expr) -> bool {
    module.is_from(callee, "TestClient", &FRAMEWORK)
        || module.is_from(callee, "AsyncClient", &["httpx"])
        || module.is_from(callee, "ASGITransport", &["httpx"])
}

/// The test files whose clients, with those of the `conftest.py` files, send a
/// request to the application at the path the test spells. The framework
/// answers a pinned 404 itself when they do not.
pub(super) fn files_reaching_application(sources: &HashMap<PathBuf, String>) -> BTreeSet<PathBuf> {
    let Some(applications) = Applications::read(sources) else {
        return BTreeSet::new();
    };
    let (shared, tests): (Vec<&Module<'_>>, Vec<&Module<'_>>) = applications
        .modules
        .iter()
        .filter(|module| is_test_file(module.file) || is_conftest(module.file))
        .partition(|module| is_conftest(module.file));
    // A fixture of a `conftest.py` is a parameter in the tests.
    let fixtures: BTreeSet<String> = shared
        .iter()
        .flat_map(|module| client_functions(module))
        .collect();
    let Some(shared) = shared
        .into_iter()
        .map(|module| plain_clients(&applications, module, &fixtures))
        .sum::<Option<usize>>()
    else {
        return BTreeSet::new();
    };
    tests
        .into_iter()
        .filter(|module| {
            plain_clients(&applications, module, &fixtures)
                .is_some_and(|clients| shared + clients > 0)
        })
        .map(|module| module.file.to_path_buf())
        .collect()
}

fn is_conftest(file: &Path) -> bool {
    file.file_name().is_some_and(|name| name == "conftest.py")
}

/// The functions of `module` that construct a client.
fn client_functions(module: &Module<'_>) -> Vec<String> {
    let constructs = |body: &[Stmt]| {
        let mut found = false;
        visit_exprs_in_statements(body, &mut |expr| {
            found |= matches!(expr, Expr::Call(call) if is_client(module, &call.func));
        });
        found
    };
    let mut functions = Vec::new();
    visit_statements(&module.body, &mut |stmt| match stmt {
        Stmt::FunctionDef(function) if constructs(&function.body) => {
            functions.push(function.name.to_string());
        }
        Stmt::AsyncFunctionDef(function) if constructs(&function.body) => {
            functions.push(function.name.to_string());
        }
        _ => {}
    });
    functions
}

/// The start and the end of an expression, which tells `client` from
/// `client.get`.
fn span(expr: &Expr) -> (usize, usize) {
    let range = expr.range();
    (usize::from(range.start()), usize::from(range.end()))
}

/// How many clients `module` constructs, or `None` when one of them, or a use
/// of one, is not read.
///
/// A client is only asked for a request or for its headers and cookies,
/// returned, yielded or entered. Any other use may give it another address.
fn plain_clients(
    applications: &Applications<'_>,
    module: &Module<'_>,
    fixtures: &BTreeSet<String>,
) -> Option<usize> {
    let mut plain = true;
    let mut clients = 0;
    let mut annotations: Vec<(usize, usize)> = Vec::new();
    // Names that hold a client: a variable, a `with` target, a fixture.
    let mut holders = fixtures.clone();
    holders.extend(client_functions(module));
    let functions = holders.clone();
    let mut transports: BTreeSet<String> = BTreeSet::new();
    let mut client_stores: Vec<usize> = Vec::new();
    let is_client_call = |expr: &Expr| {
        matches!(expr, Expr::Call(call) if is_client(module, &call.func)
            || matches!(call.func.as_ref(), Expr::Name(name)
                if functions.contains(name.id.as_str())))
    };
    let mut allowed: Vec<(usize, usize)> = Vec::new();
    visit_statements(&module.body, &mut |stmt| {
        let mut annotate = |expr: Option<&Expr>| {
            annotations.extend(expr.map(|expr| {
                let range = expr.range();
                (usize::from(range.start()), usize::from(range.end()))
            }));
        };
        let mut define = |arguments: &ast::Arguments, returns: Option<&Expr>| {
            for argument in arguments
                .posonlyargs
                .iter()
                .chain(&arguments.args)
                .chain(&arguments.kwonlyargs)
            {
                annotate(argument.def.annotation.as_deref());
            }
            annotate(returns);
        };
        match stmt {
            Stmt::FunctionDef(function) => {
                define(&function.args, function.returns.as_deref());
            }
            Stmt::AsyncFunctionDef(function) => {
                define(&function.args, function.returns.as_deref());
            }
            Stmt::AnnAssign(assign) => {
                annotate(Some(&assign.annotation));
                if let (Expr::Name(name), Some(value)) =
                    (assign.target.as_ref(), assign.value.as_deref())
                    && is_client_call(value)
                {
                    holders.insert(name.id.to_string());
                }
            }
            Stmt::Assign(assign) if is_client_call(&assign.value) => {
                for target in &assign.targets {
                    match target {
                        Expr::Name(name) => {
                            holders.insert(name.id.to_string());
                            if matches!(assign.value.as_ref(), Expr::Call(call)
                                if module.is_from(&call.func, "ASGITransport", &["httpx"]))
                                && module.bound(name.id.as_str()).count() == 1
                            {
                                transports.insert(name.id.to_string());
                            }
                        }
                        // `self.client = TestClient(app)`.
                        Expr::Attribute(node) => {
                            holders.insert(node.attr.to_string());
                            client_stores.push(offset(target));
                        }
                        _ => plain = false,
                    }
                }
            }
            Stmt::With(ast::StmtWith { items, .. })
            | Stmt::AsyncWith(ast::StmtAsyncWith { items, .. }) => {
                for item in items {
                    allowed.push(span(&item.context_expr));
                    if is_client_call(&item.context_expr)
                        && let Some(Expr::Name(name)) = item.optional_vars.as_deref()
                    {
                        holders.insert(name.id.to_string());
                    }
                }
            }
            Stmt::Return(node) => allowed.extend(node.value.as_deref().map(span)),
            _ => {}
        }
    });
    let mut callees: Vec<usize> = Vec::new();
    visit_exprs_in_statements(&module.body, &mut |expr| match expr {
        Expr::Call(call) if is_client(module, &call.func) => {
            callees.push(offset(&call.func));
            clients += usize::from(!module.is_from(&call.func, "ASGITransport", &["httpx"]));
            plain &= client_call_is_plain(applications, module, call, &transports);
            allowed.extend(
                call.keywords
                    .iter()
                    .filter(|keyword| keyword.arg.as_ref().is_some_and(|arg| arg == "transport"))
                    .map(|keyword| span(&keyword.value)),
            );
        }
        Expr::Call(call) if is_client_call(expr) => allowed.push(span(&call.func)),
        Expr::Attribute(node)
            if REQUEST_METHODS.contains(&node.attr.as_str())
                || matches!(node.attr.as_str(), "headers" | "cookies") =>
        {
            allowed.push(span(&node.value));
        }
        Expr::Yield(node) => allowed.extend(node.value.as_deref().map(span)),
        _ => {}
    });
    visit_exprs_in_statements(&module.body, &mut |expr| {
        let holder = match expr {
            Expr::Name(name) if name.ctx == ExprContext::Load => name.id.as_str(),
            Expr::Attribute(node) if node.ctx == ExprContext::Load => node.attr.as_str(),
            _ => return,
        };
        plain &= !holders.contains(holder) || allowed.contains(&span(expr));
    });
    visit_exprs_in_statements(&module.body, &mut |expr| {
        let at = offset(expr);
        let class = match expr {
            Expr::Name(name) if name.ctx == ExprContext::Load => {
                let imported = module.bound(name.id.as_str()).any(|binding| match binding {
                    Binding::Import(from, Some(imported)) => {
                        from.split('.').next() == Some("httpx")
                            || CLIENTS.contains(&imported.as_str())
                    }
                    _ => false,
                });
                imported || CLIENTS.contains(&name.id.as_str())
            }
            Expr::Attribute(node) => {
                // A store may move the client: `client.base_url = ...`.
                if node.ctx != ExprContext::Load
                    && !client_stores.contains(&at)
                    && !matches!(node.attr.as_str(), "headers" | "cookies")
                    && !matches!(node.value.as_ref(), Expr::Attribute(base)
                        if base.attr.as_str() == "state")
                {
                    plain = false;
                }
                CLIENTS.contains(&node.attr.as_str())
                    || matches!(node.value.as_ref(), Expr::Name(root)
                        if module.import_of(root.id.as_str())
                            .is_some_and(|(from, _)| from == "httpx"))
            }
            // `patch("starlette.testclient.TestClient.get", ...)`.
            Expr::Constant(constant) => matches!(&constant.value, Constant::Str(text)
                if ["fastapi.", "starlette.", "httpx."]
                    .iter()
                    .any(|package| text.starts_with(package))),
            _ => false,
        };
        plain &= !class
            || callees.contains(&at)
            || annotations
                .iter()
                .any(|(start, end)| *start <= at && at < *end);
    });
    plain.then_some(clients)
}

/// `TestClient(app)`, `AsyncClient(app=app, base_url="http://test")` or
/// `ASGITransport(app=app)`, with no argument that moves its requests.
fn client_call_is_plain(
    applications: &Applications<'_>,
    module: &Module<'_>,
    call: &ast::ExprCall,
    transports: &BTreeSet<String>,
) -> bool {
    let mut served = 0;
    let mut plain = true;
    match call.args.as_slice() {
        [] => {}
        [application] => {
            served += 1;
            plain &= applications.is_application(module, application);
        }
        _ => return false,
    }
    for keyword in &call.keywords {
        let Some(name) = &keyword.arg else {
            return false;
        };
        match name.as_str() {
            "app" => {
                served += 1;
                plain &= applications.is_application(module, &keyword.value);
            }
            "transport" => {
                served += 1;
                plain &= match &keyword.value {
                    Expr::Call(call) => module.is_from(&call.func, "ASGITransport", &["httpx"]),
                    Expr::Name(name) => transports.contains(name.id.as_str()),
                    _ => false,
                };
            }
            "base_url" => {
                plain &= matches!(&keyword.value, Expr::Constant(constant)
                    if matches!(&constant.value, Constant::Str(url) if has_no_path(url)));
            }
            "backend"
            | "backend_options"
            | "client"
            | "cookies"
            | "follow_redirects"
            | "headers"
            | "raise_app_exceptions"
            | "raise_server_exceptions"
            | "timeout" => {}
            _ => return false,
        }
    }
    plain && served == 1
}

/// `http://test` or `http://test/`.
fn has_no_path(url: &str) -> bool {
    url.split_once("://").is_some_and(|(_, rest)| {
        let host = rest.strip_suffix('/').unwrap_or(rest);
        !host.is_empty() && !host.contains(['/', '?', '#'])
    })
}
