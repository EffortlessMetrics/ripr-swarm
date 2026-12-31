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
//! `autoretry_for=` wrap the function. A task class of an application's own can
//! replace `__call__` like `base=`, and `@shared_task` takes the class of
//! whichever application is current, so any sign of one in the workspace refuses
//! every task ([`LibraryUse`]). Celery keeps one task for each name, so a task
//! whose name another one has may be that other task. A task runs `self.run`, so a file that names the
//! function and stores a `run` attribute refuses it too.
//!
//! A file that stores `task` on an object spelled like the application
//! (`capp.app.task = ...`) refuses its tasks. A store under another name for the
//! application, and a whole `app` that another file replaces, are not read: a
//! decorator runs when the owner's module is imported, so a test that replaces
//! `app` later does not change the task, and `self.app = ...` stands in most web
//! projects.

use super::PythonOwner;
use super::admission::mentions_word;
use super::module_constants::{ModuleBindingFacts, assigned_attributes};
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

/// What the files of the workspace do to Django, Celery and its tasks.
pub(super) struct LibraryUse<'a> {
    /// A workspace module may stand in for the library of this name.
    django_shadowed: bool,
    celery_shadowed: bool,
    /// Some application may have a task class of its own, or the library's own
    /// is changed.
    own_task_class: bool,
    /// The files that may store a `run` attribute.
    run_writers: Vec<&'a str>,
    /// The files that may store a `task` attribute.
    task_writers: Vec<&'a str>,
    /// How often each literal stands as `name=` in a file with a task.
    names: HashMap<&'a str, usize>,
}

impl<'a> LibraryUse<'a> {
    pub(super) fn of(sources: &'a HashMap<PathBuf, String>) -> Self {
        let shadowed = |library: &str| {
            ["", "src"].into_iter().any(|root| {
                let module = Path::new(root).join(library);
                sources.contains_key(&module.with_extension("py"))
                    || sources.contains_key(&module.join("__init__.py"))
            })
        };
        let writers = |name: &str| {
            sources
                .values()
                .map(String::as_str)
                .filter(|source| may_store_attribute(source, name))
                .collect()
        };
        Self {
            django_shadowed: shadowed("django"),
            celery_shadowed: shadowed("celery"),
            own_task_class: sources.values().any(|source| {
                source.contains("task_cls")
                    || may_store_attribute(source, "Task")
                    || may_store_attribute(source, "__call__")
            }),
            run_writers: writers("run"),
            task_writers: writers("task"),
            names: sources
                .values()
                .filter(|source| source.contains("shared_task") || source.contains(".task"))
                .flat_map(|source| name_arguments(source))
                .fold(HashMap::new(), |mut names, name| {
                    *names.entry(name).or_default() += 1;
                    names
                }),
        }
    }

    /// Whether no other task may have the name of the task made of `function`.
    fn has_own_name(&self, call: Option<&ast::ExprCall>, function: &str) -> bool {
        let given = call.and_then(|call| {
            call.keywords
                .iter()
                .find(|keyword| keyword.arg.as_deref() == Some("name"))
        });
        match given.map(|keyword| &keyword.value) {
            // The name is `<module>.<function>`.
            None => !self.names.keys().any(|name| {
                name.strip_suffix(function)
                    .is_some_and(|module| module.ends_with('.'))
            }),
            Some(Expr::Constant(ast::ExprConstant {
                value: ast::Constant::Str(name),
                ..
            })) => self.names.get(name.as_str()) == Some(&1),
            Some(_) => false,
        }
    }

    /// Whether some file may replace `app.task` of the application `app`.
    fn replaces_task_of(&self, app: &str) -> bool {
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        self.task_writers.iter().any(|source| {
            source.match_indices(app).any(|(at, _)| {
                let (before, after) = (&source[..at], source[at + app.len()..].trim_start());
                !before.ends_with(is_word)
                    && (after.strip_prefix('.').is_some_and(|rest| {
                        rest.strip_prefix("task").is_some_and(|rest| {
                            let rest = rest.trim_start();
                            rest.starts_with([',', ':', ')', ']'])
                                || rest.starts_with('=') && !rest.starts_with("==")
                        })
                    }) || after.strip_prefix(',').is_some_and(|rest| {
                        let name = rest.trim_start();
                        name.starts_with("\"task\"") || name.starts_with("'task'")
                    }) || before.trim_end().ends_with("vars(")
                        || after.starts_with(".__dict__")
                        || after.starts_with(".__setattr__"))
            })
        })
    }

    /// Whether a task made of the function `name` runs it.
    fn task_runs(&self, name: &str) -> bool {
        !self.own_task_class
            && !self
                .run_writers
                .iter()
                .any(|source| mentions_word(source, name))
    }
}

/// The literals `source` passes as `name="..."`.
fn name_arguments(source: &str) -> impl Iterator<Item = &str> {
    source.match_indices("name").filter_map(move |(at, name)| {
        if source[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
            return None;
        }
        let value = source[at + name.len()..]
            .trim_start()
            .strip_prefix('=')?
            .trim_start();
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        value[1..].split(quote).next()
    })
}

/// Whether a file may store the attribute `name` on some object:
/// `price.run = ...` in any form of target, `setattr(price, "run", ...)`, or a
/// write to `vars(price)`. `monkeypatch.setattr` and `patch` undo what they
/// store, and the rules for each test read them.
fn may_store_attribute(source: &str, name: &str) -> bool {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut quoted = false;
    let mut mentioned = false;
    for (at, _) in source.match_indices(name) {
        let (before, after) = (&source[..at], &source[at + name.len()..]);
        if before.ends_with(is_word) || after.starts_with(is_word) {
            continue;
        }
        quoted |= before.ends_with(['"', '\'']) && after.starts_with(['"', '\'']);
        mentioned |=
            before.trim_end().ends_with('.') && !after.trim_start().starts_with(['(', '.']);
    }
    if quoted
        && (source.contains("__setattr__")
            || source.contains("__dict__")
            || mentions_word(source, "vars")
            || source
                .match_indices("setattr")
                .any(|(at, _)| !source[..at].ends_with(|c: char| is_word(c) || c == '.')))
    {
        return true;
    }
    mentioned
        && assigned_attributes(source)
            .is_none_or(|stored| stored.iter().any(|attribute| attribute == name))
}

/// The owner's file, parsed.
pub(super) struct OwnerModule<'a> {
    pub(super) file: &'a Path,
    pub(super) body: &'a [Stmt],
    pub(super) facts: &'a ModuleBindingFacts,
    pub(super) sources: &'a HashMap<PathBuf, String>,
    pub(super) library: &'a LibraryUse<'a>,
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
                    && !module.library.django_shadowed
                    && module.imports("receiver", &["django.dispatch"])
            }
            "shared_task" => {
                module.imports("shared_task", &["celery"])
                    && !module.library.celery_shadowed
                    && plain_task(call)
                    && module.library.task_runs(&owner.name)
                    && module.library.has_own_name(call, &owner.name)
            }
            _ => false,
        },
        Expr::Attribute(attribute) => match (attribute.attr.as_str(), attribute.value.as_ref()) {
            ("task", Expr::Name(app)) => {
                plain_task(call)
                    && module.is_celery_app(&app.id, "task")
                    && module.library.task_runs(&owner.name)
                    && module.library.has_own_name(call, &owner.name)
            }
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
                    Expr::Name(signal) => {
                        !module.library.celery_shadowed
                            && module.imports(&signal.id, &["celery.signals"])
                    }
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
        if self.library.celery_shadowed
            || !self.facts.bound_once(name)
            || self.facts.may_assign_attribute(used)
            || used == "task" && self.library.replaces_task_of(name)
        {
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
                && !(used == "task" && defined != name && self.library.replaces_task_of(defined))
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
