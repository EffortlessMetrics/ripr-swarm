//! Which application a route client is built over when the test names it
//! indirectly (#10237): a factory function that returns the route's
//! application (`TestClient(build_app())`, #14144), and an application that
//! includes the route's router (`app.include_router(router)`, #14145).
//!
//! Each file records what a plain read of its module level proves
//! ([`RouteAppFacts`]); a workspace pass then ties those facts to each route
//! owner whose decorator receiver they name ([`apply_route_app_aliases`]).
//! The relation reader (`related_tests.rs`) identifies a client over a
//! recorded factory or including application as the owner's own; anything
//! the read does not settle stays unidentified, which earns no oracle credit.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rustpython_parser::ast::{Constant, Expr, Stmt};

use super::source_utils::text_for_range;
use super::{PythonImport, PythonOwner};

/// What one module's own level proves about route applications.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct RouteAppFacts {
    /// `def NAME(): ... return APP` factories: plain, undecorated, synchronous
    /// module-level functions with no parameters, no `yield`, and every
    /// `return` of the same module-level name, which nothing in the function
    /// rebinds.
    factories: Vec<RouteAppFactory>,
    /// Module-level `APP.include_router(ROUTER[, prefix="/p"])` statements.
    inclusions: Vec<RouteInclusion>,
    /// The module spells `include_router` somewhere this read does not bind:
    /// inside a function or a conditional, over a computed or dotted router,
    /// with a computed prefix, or with `*`/`**` arguments. A router may then
    /// be served by an application the facts do not record, so no inclusion
    /// alias is trusted anywhere in the workspace.
    opaque_inclusion: bool,
    /// Route decorator receivers of this module bound once, at module level,
    /// to a call of FastAPI's `APIRouter` with no prefix (no `prefix` or
    /// `url_prefix` keyword, no positional or `*`/`**` argument): routers
    /// whose routes are served at the path their decorators spell when an
    /// application includes them. Any other constructor or factory may
    /// return a router that already carries a prefix.
    unprefixed_routers: Vec<String>,
}

/// A module-level name as the module binds it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum ModuleName {
    /// Assigned in the module itself.
    Local(String),
    /// `from MODULE import SYMBOL [as name]`.
    Imported { module: String, symbol: String },
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct RouteAppFactory {
    name: String,
    returns: ModuleName,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct RouteInclusion {
    /// The including application, a name the module binds once.
    app: String,
    router: ModuleName,
    /// The literal `prefix=` keyword, empty when absent.
    prefix: String,
}

/// Another way a client can name a route owner's application.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct RouteAppAlias {
    /// The owner's decorator receiver this alias stands for.
    pub(super) receiver: String,
    pub(super) kind: RouteAppAliasKind,
    /// The module file that defines the factory or the including application.
    pub(super) file: PathBuf,
    /// The factory's or the including application's module-level name.
    pub(super) name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum RouteAppAliasKind {
    /// A no-argument function returning the receiver's application.
    Factory,
    /// An application that includes the receiver's router, under `prefix`
    /// (empty for none): the route answers at `prefix + path`.
    IncludingApplication { prefix: String },
}

impl RouteAppAlias {
    /// Whether `import` binds this alias's factory or application: it names
    /// the alias's module (one of its dotted paths) and its symbol.
    pub(super) fn bound_by(&self, import: &PythonImport) -> bool {
        import.imported == self.name
            && !import.source_module.is_empty()
            && super::related_tests::owner_module_paths(&self.file).contains(&import.source_module)
    }
}

/// The route-application facts of one parsed module.
pub(super) fn route_app_facts(
    source: &str,
    statements: &[Stmt],
    imports: &[PythonImport],
    module_rebound_names: &[String],
    route_receivers: &[&str],
) -> RouteAppFacts {
    let mut facts = RouteAppFacts::default();
    let opaque_module = module_rebound_names.iter().any(|name| name == "*");
    let bound_once = |name: &str| !opaque_module && !module_rebound_names.iter().any(|n| n == name);
    let module_name = |name: &str| -> Option<ModuleName> {
        if !bound_once(name) {
            return None;
        }
        match imports.iter().find(|import| import_binds(import, name)) {
            Some(import) if import.source_module.is_empty() => None,
            Some(import) => Some(ModuleName::Imported {
                module: import.source_module.clone(),
                symbol: import.imported.clone(),
            }),
            None => assigns_at_module_level(statements, name)
                .then(|| ModuleName::Local(name.to_string())),
        }
    };
    for statement in statements {
        match statement {
            Stmt::FunctionDef(function)
                if function.decorator_list.is_empty()
                    && has_no_parameters(&function.args)
                    && bound_once(function.name.as_str()) =>
            {
                let text = text_for_range(source, statement_range(statement));
                if super::route_client::mentions_word(&text, "yield") {
                    continue;
                }
                let Some(returned) = super::route_client::fixture_returned_name(&text) else {
                    continue;
                };
                if super::route_client::rebinds_name(&text, &returned) {
                    continue;
                }
                if let Some(returns) = module_name(&returned) {
                    facts.factories.push(RouteAppFactory {
                        name: function.name.to_string(),
                        returns,
                    });
                }
            }
            Stmt::Assign(assign) => {
                if let ([Expr::Name(target)], Expr::Call(call)) =
                    (assign.targets.as_slice(), assign.value.as_ref())
                    && calls_fastapi_router(call.func.as_ref(), imports, &bound_once)
                    // `APIRouter` takes keywords only; a positional argument
                    // is not a call this reader knows.
                    && call.args.is_empty()
                    && call.keywords.iter().all(|keyword| {
                        keyword
                            .arg
                            .as_ref()
                            .is_some_and(|arg| !matches!(arg.as_str(), "prefix" | "url_prefix"))
                    })
                    && route_receivers.contains(&target.id.as_str())
                    && bound_once(target.id.as_str())
                {
                    facts.unprefixed_routers.push(target.id.to_string());
                }
            }
            _ => {}
        }
    }
    if !source.contains("include_router") {
        return facts;
    }
    let mut read = 0usize;
    for statement in statements {
        let Stmt::Expr(expression) = statement else {
            continue;
        };
        let Expr::Call(call) = expression.value.as_ref() else {
            continue;
        };
        let Expr::Attribute(attribute) = call.func.as_ref() else {
            continue;
        };
        if attribute.attr.as_str() != "include_router" {
            continue;
        }
        read += 1;
        match inclusion(call, attribute.value.as_ref(), &bound_once, &module_name) {
            Some(inclusion) => facts.inclusions.push(inclusion),
            None => facts.opaque_inclusion = true,
        }
    }
    // Every attribute spelling of the word must be one of the statements
    // read above, and a string spelling may reach it through `getattr`. A
    // `def include_router` (a framework stand-in) is neither.
    if super::route_client::attribute_word_count(source, "include_router") != read
        || source.contains("\"include_router\"")
        || source.contains("'include_router'")
    {
        facts.opaque_inclusion = true;
    }
    facts
}

fn inclusion(
    call: &rustpython_parser::ast::ExprCall,
    receiver: &Expr,
    bound_once: &dyn Fn(&str) -> bool,
    module_name: &dyn Fn(&str) -> Option<ModuleName>,
) -> Option<RouteInclusion> {
    let Expr::Name(app) = receiver else {
        return None;
    };
    let [Expr::Name(router)] = call.args.as_slice() else {
        return None;
    };
    if !bound_once(app.id.as_str()) {
        return None;
    }
    let mut prefix = String::new();
    for keyword in &call.keywords {
        let name = keyword.arg.as_ref()?;
        if name.as_str() != "prefix" {
            continue;
        }
        let Expr::Constant(constant) = &keyword.value else {
            return None;
        };
        let Constant::Str(value) = &constant.value else {
            return None;
        };
        // FastAPI requires a prefix to start with `/` and not end with one;
        // anything else is not a prefix this reader joins.
        if !value.is_empty() && (!value.starts_with('/') || value.ends_with('/')) {
            return None;
        }
        prefix = value.clone();
    }
    Some(RouteInclusion {
        app: app.id.to_string(),
        router: module_name(router.id.as_str())?,
        prefix,
    })
}

/// Whether `func` is FastAPI's `APIRouter` as the module binds it: the
/// unaliased `from fastapi import APIRouter` (or `fastapi.routing`), or
/// `fastapi.APIRouter` under a plain `import fastapi`. Any other callee,
/// a factory function included (`router = build_router()`), may return a
/// router that already carries a prefix, so it is not read as unprefixed.
fn calls_fastapi_router(
    func: &Expr,
    imports: &[PythonImport],
    bound_once: &dyn Fn(&str) -> bool,
) -> bool {
    const MODULES: [&str; 2] = ["fastapi", "fastapi.routing"];
    match func {
        Expr::Name(name) => {
            name.id.as_str() == "APIRouter"
                && bound_once("APIRouter")
                && imports.iter().any(|import| {
                    import.imported == "APIRouter"
                        && import_binds(import, "APIRouter")
                        && MODULES.contains(&import.source_module.as_str())
                })
        }
        Expr::Attribute(attribute) => {
            attribute.attr.as_str() == "APIRouter"
                && matches!(attribute.value.as_ref(), Expr::Name(module)
                if module.id.as_str() == "fastapi"
                    && bound_once("fastapi")
                    && imports.iter().any(|import| {
                        import.source_module.is_empty()
                            && import.imported == "fastapi"
                            && import_binds(import, "fastapi")
                    }))
        }
        _ => false,
    }
}

fn import_binds(import: &PythonImport, name: &str) -> bool {
    if import.alias.is_empty() {
        import.imported == name
    } else {
        import.alias == name
    }
}

fn assigns_at_module_level(statements: &[Stmt], name: &str) -> bool {
    statements.iter().any(|statement| match statement {
        Stmt::Assign(assign) => assign
            .targets
            .iter()
            .any(|target| matches!(target, Expr::Name(target) if target.id.as_str() == name)),
        Stmt::AnnAssign(assign) => {
            assign.value.is_some()
                && matches!(assign.target.as_ref(), Expr::Name(target) if target.id.as_str() == name)
        }
        _ => false,
    })
}

fn has_no_parameters(args: &rustpython_parser::ast::Arguments) -> bool {
    args.posonlyargs.is_empty()
        && args.args.is_empty()
        && args.vararg.is_none()
        && args.kwonlyargs.is_empty()
        && args.kwarg.is_none()
}

fn statement_range(statement: &Stmt) -> rustpython_parser::text_size::TextRange {
    use rustpython_parser::ast::Ranged;
    statement.range()
}

/// Ties each route owner's decorator receiver to the factories that return
/// its application and the applications that include its router, from every
/// read module's [`RouteAppFacts`]. An inclusion alias needs the router to be
/// defined in the owner's own module without a prefix, exactly one recorded
/// inclusion of it in the workspace, and no module with an inclusion the
/// facts could not read; otherwise the owner gets none.
pub(super) fn apply_route_app_aliases(
    owners: &mut [PythonOwner],
    facts_by_file: &BTreeMap<PathBuf, RouteAppFacts>,
) {
    let any_opaque_inclusion = facts_by_file.values().any(|facts| facts.opaque_inclusion);
    for owner in owners.iter_mut() {
        let mut aliases = Vec::new();
        let mut receivers: Vec<&String> = owner.route_receivers.iter().collect();
        receivers.sort();
        receivers.dedup();
        for receiver in receivers
            .into_iter()
            .filter(|receiver| !receiver.is_empty())
        {
            let origin = owner
                .imports
                .iter()
                .find(|import| import_binds(import, receiver));
            let names_receiver = |name: &ModuleName, file: &Path| match (name, origin) {
                (ModuleName::Local(local), None) => file == owner.file && local == receiver,
                (ModuleName::Local(local), Some(origin)) => {
                    !origin.source_module.is_empty()
                        && local == &origin.imported
                        && super::related_tests::owner_module_paths(file)
                            .contains(&origin.source_module)
                }
                (ModuleName::Imported { module, symbol }, None) => {
                    symbol == receiver
                        && super::related_tests::owner_module_paths(&owner.file).contains(module)
                }
                (ModuleName::Imported { module, symbol }, Some(origin)) => {
                    !origin.source_module.is_empty()
                        && module == &origin.source_module
                        && symbol == &origin.imported
                }
            };
            for (file, facts) in facts_by_file {
                for factory in &facts.factories {
                    if names_receiver(&factory.returns, file) {
                        aliases.push(RouteAppAlias {
                            receiver: receiver.clone(),
                            kind: RouteAppAliasKind::Factory,
                            file: file.clone(),
                            name: factory.name.clone(),
                        });
                    }
                }
            }
            let unprefixed_here = facts_by_file
                .get(&owner.file)
                .is_some_and(|facts| facts.unprefixed_routers.contains(receiver));
            if any_opaque_inclusion || origin.is_some() || !unprefixed_here {
                continue;
            }
            let inclusions: Vec<(&PathBuf, &RouteInclusion)> = facts_by_file
                .iter()
                .flat_map(|(file, facts)| facts.inclusions.iter().map(move |inc| (file, inc)))
                .filter(|(_, inclusion)| {
                    // A router imported under its own symbol from the owner's
                    // module, or the owner's module including its own router.
                    match &inclusion.router {
                        ModuleName::Local(local) => local == receiver,
                        ModuleName::Imported { symbol, .. } => symbol == receiver,
                    }
                })
                .collect();
            let [(file, inclusion)] = inclusions.as_slice() else {
                continue;
            };
            if names_receiver(&inclusion.router, file) {
                aliases.push(RouteAppAlias {
                    receiver: receiver.clone(),
                    kind: RouteAppAliasKind::IncludingApplication {
                        prefix: inclusion.prefix.clone(),
                    },
                    file: (*file).clone(),
                    name: inclusion.app.clone(),
                });
            }
        }
        owner.route_app_aliases = aliases;
    }
}

#[cfg(test)]
mod tests;
