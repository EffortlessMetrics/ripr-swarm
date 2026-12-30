//! Decorators of Django and Celery that leave a direct call of the function
//! as written (#18099).
//!
//! - `@receiver(signal, ...)` (`django.dispatch`) connects the function and
//!   returns it.
//! - `@task_prerun.connect` (a signal of `celery.signals`) and
//!   `@app.on_after_finalize.connect` do the same, unless `retry` is given,
//!   which returns a wrapper.
//! - `@app.task` and `@shared_task` (`celery`) return a task whose
//!   `__call__` runs the function with the same arguments and returns its
//!   result.
//!
//! Every name is proved. `receiver`, `shared_task` and the signal must come
//! from the library by a `from` import, and `app` must be bound once to
//! `Celery(...)`, in the owner's file or in the one workspace module it is
//! imported from. A task option counts only when it is in
//! [`TASK_OPTIONS`]: `bind=True` puts the task in front of the caller's
//! arguments, `base=` can replace `__call__`, and `filter=`, `pydantic=` and
//! `autoretry_for=` wrap the function. An application with a task class of its
//! own is refused for the same reason as `base=`.
//!
//! What another file writes to `app` is not read. A decorator runs when the
//! owner's module is imported, so a test that replaces `app` later does not
//! change the task, and `self.app = ...` or a `setattr` next to the common word
//! `app` stands in most web projects.

use super::PythonOwner;
use super::module_constants::ModuleBindingFacts;
use super::returned_function::defining_module;
use super::source_facts::parse_module_result;
use rustpython_parser::ast::{self, Expr, Mod, Stmt};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Task options that do not change what a direct call runs or returns.
const TASK_OPTIONS: [&str; 19] = [
    "acks_late",
    "compression",
    "default_retry_delay",
    "exchange",
    "expires",
    "ignore_result",
    "max_retries",
    "name",
    "priority",
    "queue",
    "rate_limit",
    "reject_on_worker_lost",
    "routing_key",
    "serializer",
    "soft_time_limit",
    "store_errors_even_if_ignored",
    "throws",
    "time_limit",
    "track_started",
];

/// Signals every Celery application has.
const APP_SIGNALS: [&str; 3] = ["on_after_configure", "on_after_finalize", "on_after_fork"];

/// The owner's file, parsed.
pub(super) struct OwnerModule<'a> {
    pub(super) file: &'a Path,
    pub(super) body: &'a [Stmt],
    pub(super) facts: &'a ModuleBindingFacts,
    pub(super) sources: &'a HashMap<PathBuf, String>,
}

/// Whether the owner's decorator that reads `decorator` (call arguments
/// already dropped) leaves a direct call of the owner as written.
pub(super) fn leaves_calls_unchanged(
    decorator: &str,
    owner: &PythonOwner,
    module: &OwnerModule<'_>,
) -> bool {
    if !owner.class_path.is_empty() {
        return false;
    }
    let decorators = module.body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == owner.name => {
            Some(&function.decorator_list)
        }
        _ => None,
    });
    let mut same_name = decorators
        .into_iter()
        .flatten()
        .filter(|expr| super::expr_full_name(called(expr).0).is_some_and(|name| name == decorator));
    let (Some(expr), None) = (same_name.next(), same_name.next()) else {
        return false;
    };
    let (target, call) = called(expr);
    match target {
        Expr::Name(name) => match name.id.as_str() {
            "receiver" => {
                call.is_some_and(|call| !call.args.is_empty())
                    && module.imports("receiver", &["django.dispatch"])
            }
            "shared_task" => module.imports("shared_task", &["celery"]) && plain_task(call),
            _ => false,
        },
        Expr::Attribute(attribute) => match (attribute.attr.as_str(), attribute.value.as_ref()) {
            ("task", Expr::Name(app)) => plain_task(call) && module.is_celery_app(&app.id, "task"),
            ("connect", signal) => {
                call.is_none_or(|call| {
                    call.args.is_empty()
                        && call.keywords.iter().all(|keyword| {
                            matches!(
                                keyword.arg.as_deref(),
                                Some("sender" | "weak" | "dispatch_uid")
                            )
                        })
                }) && match signal {
                    Expr::Name(signal) => module.imports(&signal.id, &["celery.signals"]),
                    Expr::Attribute(signal) => {
                        APP_SIGNALS.contains(&signal.attr.as_str())
                            && matches!(signal.value.as_ref(), Expr::Name(app)
                                if module.is_celery_app(&app.id, signal.attr.as_str()))
                    }
                    _ => false,
                }
            }
            _ => false,
        },
        _ => false,
    }
}

/// The decorator without its call, and the call.
fn called(decorator: &Expr) -> (&Expr, Option<&ast::ExprCall>) {
    match decorator {
        Expr::Call(call) => (call.func.as_ref(), Some(call)),
        other => (other, None),
    }
}

fn plain_task(call: Option<&ast::ExprCall>) -> bool {
    call.is_none_or(|call| {
        call.args.is_empty()
            && call.keywords.iter().all(|keyword| {
                keyword.arg.as_deref().is_some_and(|option| {
                    TASK_OPTIONS.contains(&option)
                        || option == "bind"
                            && matches!(&keyword.value, Expr::Constant(value)
                                if value.value == ast::Constant::Bool(false))
                })
            })
    })
}

impl OwnerModule<'_> {
    /// Whether `name` is bound once, by `from <one of modules> import <name>`.
    fn imports(&self, name: &str, modules: &[&str]) -> bool {
        self.facts.bound_once(name) && imported_from(self.body, name, modules)
    }

    /// Whether `name` holds a stock Celery application. `used` is the
    /// attribute the decorator reads on it.
    fn is_celery_app(&self, name: &str, used: &str) -> bool {
        if !self.facts.bound_once(name) || self.facts.may_assign_attribute(used) {
            return false;
        }
        if builds_celery_app(self.body, self.facts, name) {
            return true;
        }
        self.body.iter().any(|stmt| {
            let Stmt::ImportFrom(import) = stmt else {
                return false;
            };
            let Some(alias) = import
                .names
                .iter()
                .find(|alias| alias.asname.as_ref().unwrap_or(&alias.name).as_str() == name)
            else {
                return false;
            };
            let Some((home, source)) = defining_module(import, self.file, self.sources) else {
                return false;
            };
            let Ok(Mod::Module(module)) = parse_module_result(home, source) else {
                return false;
            };
            let facts = ModuleBindingFacts::of(source, &module.body);
            let defined = alias.name.as_str();
            facts.bound_once(defined)
                && !facts.may_assign_attribute(used)
                && builds_celery_app(&module.body, &facts, defined)
        })
    }
}

/// `name = Celery(...)` at the top level, with `Celery` from `celery`, no
/// task class of its own, and none set later (`app.Task = ContextTask`).
fn builds_celery_app(body: &[Stmt], facts: &ModuleBindingFacts, name: &str) -> bool {
    facts.bound_once("Celery")
        && imported_from(body, "Celery", &["celery"])
        && !facts.may_assign_attribute("Task")
        && !facts.may_assign_attribute("task_cls")
        && body.iter().any(|stmt| {
            let Stmt::Assign(assign) = stmt else {
                return false;
            };
            matches!(assign.targets.as_slice(), [Expr::Name(target)] if target.id.as_str() == name)
                && matches!(assign.value.as_ref(), Expr::Call(call)
                if matches!(call.func.as_ref(), Expr::Name(class) if class.id.as_str() == "Celery")
                    && call.args.len() <= 1
                    && call.keywords.iter().all(|keyword| {
                        keyword.arg.as_deref().is_some_and(|option| option != "task_cls")
                    }))
        })
}

/// Whether the module has a top-level `from <one of modules> import <name>`
/// with no alias.
fn imported_from(body: &[Stmt], name: &str, modules: &[&str]) -> bool {
    body.iter().any(|stmt| match stmt {
        Stmt::ImportFrom(import) => {
            import.level.is_none_or(|level| level.to_u32() == 0)
                && import
                    .module
                    .as_deref()
                    .is_some_and(|module| modules.contains(&module))
                && import
                    .names
                    .iter()
                    .any(|alias| alias.name.as_str() == name && alias.asname.is_none())
        }
        _ => false,
    })
}
