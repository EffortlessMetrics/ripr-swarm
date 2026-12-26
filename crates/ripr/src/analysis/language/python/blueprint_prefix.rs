//! Flask blueprint URL prefixes on static routes (#17647).
//!
//! A route on `bp = Blueprint("auth", __name__, url_prefix="/auth")` is
//! served at `/auth/register`, not at the `/register` its decorator spells,
//! so a test that requests the prefixed path must match it. Only a module
//! binding the reader can name exactly is applied: one `NAME = Blueprint(...)`
//! (or `flask.Blueprint(...)`) assignment whose `url_prefix` keyword is a
//! plain string, with `NAME` bound nowhere else in the module (no other
//! assignment, import, `def`, or dynamic namespace writer). Any other
//! receiver keeps the decorator's path. `register_blueprint(bp,
//! url_prefix=...)` can still move the routes at registration; the client
//! relation that matches them stays reach-only because the application is a
//! factory the reader does not identify.

use super::PythonOwner;
use rustpython_parser::ast::{Constant, Expr, Stmt};

/// Prefixes each owner route whose decorator hangs off a blueprint bound in
/// `statements` with that blueprint's literal `url_prefix`.
pub(super) fn apply_blueprint_prefixes(
    statements: &[Stmt],
    module_rebound_names: &[String],
    owners: &mut [PythonOwner],
) {
    if module_rebound_names.iter().any(|name| name == "*") {
        return;
    }
    let prefixes = blueprint_prefixes(statements, module_rebound_names);
    if prefixes.is_empty() {
        return;
    }
    for owner in owners.iter_mut() {
        for (index, path) in owner.route_paths.iter_mut().enumerate() {
            let Some(receiver) = owner.route_receivers.get(index) else {
                continue;
            };
            if let Some((_, prefix)) = prefixes.iter().find(|(name, _)| name == receiver) {
                *path = joined(prefix, path);
            }
        }
    }
}

/// `(name, url_prefix)` for each single `NAME = Blueprint(..., url_prefix="...")`.
fn blueprint_prefixes(
    statements: &[Stmt],
    module_rebound_names: &[String],
) -> Vec<(String, String)> {
    statements
        .iter()
        .filter_map(|statement| {
            let Stmt::Assign(assign) = statement else {
                return None;
            };
            let [Expr::Name(target)] = assign.targets.as_slice() else {
                return None;
            };
            let Expr::Call(call) = assign.value.as_ref() else {
                return None;
            };
            // The callee's name must hold its flask import when the call
            // runs: a second binding (`from mylib import Blueprint`, or
            // `flask = ...`) may win at runtime.
            let unrebound = |name: &str| !module_rebound_names.iter().any(|rebound| rebound == name);
            let is_blueprint = match call.func.as_ref() {
                Expr::Name(name) => {
                    name.id.as_str() == "Blueprint"
                        && unrebound("Blueprint")
                        && imports_flask(statements, true)
                }
                Expr::Attribute(attribute) => {
                    attribute.attr.as_str() == "Blueprint"
                        && matches!(attribute.value.as_ref(), Expr::Name(module) if module.id.as_str() == "flask")
                        && unrebound("flask")
                        && imports_flask(statements, false)
                }
                _ => false,
            };
            if !is_blueprint || call.keywords.iter().any(|keyword| keyword.arg.is_none()) {
                return None;
            }
            let keyword = call
                .keywords
                .iter()
                .find(|keyword| keyword.arg.as_ref().is_some_and(|arg| arg.as_str() == "url_prefix"))?;
            let Expr::Constant(constant) = &keyword.value else {
                return None;
            };
            let Constant::Str(prefix) = &constant.value else {
                return None;
            };
            let name = target.id.to_string();
            (!module_rebound_names.contains(&name)).then(|| (name, prefix.clone()))
        })
        .collect()
}

/// Flask's join: `"/".join((url_prefix.rstrip("/"), rule.lstrip("/")))`,
/// or the prefix alone for an empty rule.
fn joined(prefix: &str, path: &str) -> String {
    if path.is_empty() {
        return prefix.to_string();
    }
    format!(
        "{}/{}",
        prefix.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

/// Whether the module binds `Blueprint` from `flask` (`from flask import
/// Blueprint`, unaliased) or imports `flask` itself, as the call spells it.
/// Only an absolute import names the Flask package: `from .flask import
/// Blueprint` stores the same module name with a nonzero level and reads a
/// project-local module.
fn imports_flask(statements: &[Stmt], bare: bool) -> bool {
    statements.iter().any(|statement| match statement {
        Stmt::ImportFrom(import) if bare => {
            import.level.is_none_or(|level| level.to_u32() == 0)
                && import
                    .module
                    .as_ref()
                    .is_some_and(|module| module.as_str() == "flask")
                && import.names.iter().any(|alias| {
                    alias.name.as_str() == "Blueprint"
                        && alias
                            .asname
                            .as_ref()
                            .is_none_or(|asname| asname.as_str() == "Blueprint")
                })
        }
        Stmt::Import(import) if !bare => import
            .names
            .iter()
            .any(|alias| alias.name.as_str() == "flask" && alias.asname.is_none()),
        _ => false,
    })
}

#[cfg(test)]
mod tests;
