//! A changed `print(...)` whose text the owner's result cannot carry, where
//! the owner loops, branches and calls (#17962).
//!
//! `result_cannot_read_effect` proves a print unread in an owner that makes no
//! call at all. A command-line function rarely looks like that: it prints
//! under a loop and an `if`, and its body calls `filename.endswith(...)`,
//! `parser.parse_args(...)` or `open(...)`. The printed text still reaches the
//! result only if something replaced the stream and hands its text back, so
//! this module reads the whole owner module for anything able to do that:
//!
//! - the file never spells a stream, a capture, or a second `print`;
//! - the line runs in the owner's own scope, under no `with` block but
//!   `open(...)`;
//! - the owner has no decorator, and neither it nor any function or class of
//!   the module it names calls into code outside the module, except builtins
//!   and the standard modules listed here, none of which captures output.
//!
//! The edit itself may change only text: every value the call evaluates is the
//! same on both versions, so neither version runs other code or raises alone.
//! Whether a test reads the stream is asked separately, for every test that may
//! run the line (`print_readers`). Every unknown reads `false`,
//! which keeps the existing credit.

use super::PythonOwner;
use super::module_constants::{visit_exprs_in_statements, visit_statements, walk_expr};
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Standard modules none of whose functions hands back what was printed.
pub(super) const QUIET_MODULES: [&str; 40] = [
    "__future__",
    "abc",
    "argparse",
    "ast",
    "base64",
    "bisect",
    "collections",
    "configparser",
    "copy",
    "csv",
    "dataclasses",
    "datetime",
    "decimal",
    "enum",
    "errno",
    "fnmatch",
    "fractions",
    "functools",
    "glob",
    "hashlib",
    "heapq",
    "itertools",
    "json",
    "math",
    "operator",
    "os",
    "pathlib",
    "platform",
    "random",
    "re",
    "shlex",
    "shutil",
    "stat",
    "string",
    "sys",
    "tempfile",
    "textwrap",
    "time",
    "tomllib",
    "typing",
];

/// Builtins that neither capture output nor run code found by name.
pub(super) const QUIET_BUILTINS: [&str; 47] = [
    "abs",
    "all",
    "any",
    "ascii",
    "bin",
    "bool",
    "bytearray",
    "bytes",
    "chr",
    "dict",
    "divmod",
    "enumerate",
    "filter",
    "float",
    "format",
    "frozenset",
    "getattr",
    "hasattr",
    "hash",
    "hex",
    "id",
    "int",
    "isinstance",
    "issubclass",
    "iter",
    "len",
    "list",
    "map",
    "max",
    "min",
    "next",
    "object",
    "oct",
    "open",
    "ord",
    "pow",
    "print",
    "range",
    "repr",
    "reversed",
    "round",
    "set",
    "sorted",
    "str",
    "sum",
    "tuple",
    "zip",
];

/// Methods of strings, bytes, containers, paths and files. A call of any
/// other method on a value the module does not build may run code of a class
/// that captures output.
const QUIET_METHODS: [&str; 54] = [
    "add",
    "append",
    "casefold",
    "close",
    "count",
    "decode",
    "difference",
    "encode",
    "endswith",
    "exists",
    "expanduser",
    "extend",
    "find",
    "format",
    "get",
    "group",
    "groups",
    "index",
    "insert",
    "intersection",
    "is_dir",
    "is_file",
    "isalnum",
    "isalpha",
    "isdigit",
    "isspace",
    "items",
    "join",
    "keys",
    "ljust",
    "lower",
    "lstrip",
    "partition",
    "pop",
    "read",
    "read_bytes",
    "read_text",
    "readline",
    "readlines",
    "remove",
    "replace",
    "rfind",
    "rpartition",
    "rsplit",
    "rstrip",
    "seek",
    "setdefault",
    "sort",
    "split",
    "splitlines",
    "startswith",
    "strip",
    "title",
    "upper",
];

/// Whether the printed text of the changed `line` (1-based) cannot reach
/// `owner`'s result. Both texts are `print(...)` calls on one stream, which
/// the caller has checked.
pub(super) fn result_cannot_read_print(
    source: &str,
    owner: &PythonOwner,
    line: usize,
    line_text: &str,
    old_line_text: &str,
) -> bool {
    changes_only_text(old_line_text, line_text)
        && owner
            .decorators
            .iter()
            .all(|name| matches!(name.as_str(), "async_def" | "staticmethod" | "classmethod"))
        && prints_unread(source, owner, |range_start, range_end| {
            range_start == line && range_end == line
        })
}

/// Whether nothing the module runs can hand back what the owner prints in the
/// one-line statement `is_changed` picks by its first and last line.
pub(super) fn prints_unread(
    source: &str,
    owner: &PythonOwner,
    is_changed: impl Fn(usize, usize) -> bool,
) -> bool {
    // A replaced stream has to be spelled somewhere in the module.
    let mentions = super::term_activation::code_mention_count;
    let stream_words = ["stdout", "stderr"]
        .iter()
        .map(|word| mentions(source, word))
        .sum::<usize>();
    if [
        "StringIO",
        "BytesIO",
        "redirect_",
        "getvalue",
        "builtins",
        "dup2",
        "settrace",
    ]
    .iter()
    .any(|word| source.contains(word))
    {
        return false;
    }
    let Ok(module) = super::module_parse::parse_module_shared(Path::new("<module>"), source) else {
        return false;
    };
    let Mod::Module(module) = module.as_ref() else {
        return false;
    };
    if stream_words > 0 && stream_words > prints_naming_a_stream(&module.body) {
        return false;
    }
    let line_of = |offset: usize| source[..offset.min(source.len())].matches('\n').count() + 1;
    let lines = |statement: &Stmt| {
        (
            line_of(usize::from(statement.range().start())),
            line_of(usize::from(statement.range().end())),
        )
    };
    let Some(names) = ModuleNames::of(&module.body) else {
        return false;
    };
    let mut functions = Vec::new();
    collect_functions(&module.body, &mut functions);
    // The function whose own scope runs the line.
    functions.iter().any(|function| {
        if function.name != owner.name {
            return false;
        }
        let (first, last) = lines(function.statement);
        let mut reached = Vec::new();
        first <= owner.end_line
            && last == owner.end_line
            && runs_in_scope(function.body, &|statement| {
                let (from, to) = lines(statement);
                matches!(statement, Stmt::Expr(_)) && is_changed(from, to)
            })
            && names.body_is_quiet(function.body, &mut reached)
            && {
                reached.retain(|name| *name != owner.name);
                reached.is_empty() || {
                    let quiet = names.quiet_definitions(&functions);
                    reached.iter().all(|name| quiet.contains(name))
                }
            }
    })
}

/// How many `print(...)` calls name `sys.stdout` or `sys.stderr` as their
/// `file`.
fn prints_naming_a_stream(statements: &[Stmt]) -> usize {
    let mut count = 0;
    visit_exprs_in_statements(statements, &mut |expr| {
        if let Expr::Call(call) = expr
            && matches!(call.func.as_ref(), Expr::Name(callee) if callee.id.as_str() == "print")
        {
            count += call
                .keywords
                .iter()
                .filter(|keyword| {
                    keyword.arg.as_deref() == Some("file")
                        && matches!(&keyword.value, Expr::Attribute(stream)
                            if matches!(stream.attr.as_str(), "stdout" | "stderr")
                                && matches!(stream.value.as_ref(), Expr::Name(module)
                                    if module.id.as_str() == "sys"))
                })
                .count();
        }
    });
    count
}

/// The functions, methods and classes `source` defines, and those of them
/// that cannot hand back what another call printed.
#[derive(Default)]
pub(super) struct Definitions {
    pub(super) defined: HashSet<String>,
    pub(super) quiet: HashSet<String>,
}

impl Definitions {
    pub(super) fn of(source: &str) -> Self {
        let Ok(module) = super::module_parse::parse_module_shared(Path::new("<module>"), source)
        else {
            return Self::default();
        };
        let Mod::Module(module) = module.as_ref() else {
            return Self::default();
        };
        let mut functions = Vec::new();
        collect_functions(&module.body, &mut functions);
        Self {
            defined: functions
                .iter()
                .map(|function| function.name.to_string())
                .collect(),
            quiet: ModuleNames::of(&module.body)
                .map(|names| names.quiet_definitions(&functions))
                .unwrap_or_default(),
        }
    }
}

/// A function, method or class body of the module.
struct ModuleFunction<'a> {
    name: &'a str,
    statement: &'a Stmt,
    body: &'a [Stmt],
    /// Under a decorator that may wrap the call.
    decorated: bool,
}

fn collect_functions<'a>(statements: &'a [Stmt], out: &mut Vec<ModuleFunction<'a>>) {
    for statement in statements {
        let (name, body, decorators) = match statement {
            Stmt::FunctionDef(function) => {
                (&function.name, &function.body, &function.decorator_list)
            }
            Stmt::AsyncFunctionDef(function) => {
                (&function.name, &function.body, &function.decorator_list)
            }
            Stmt::ClassDef(class) => {
                collect_functions(&class.body, out);
                // Building an instance runs `__init__`, read with the class.
                (&class.name, &class.body, &class.decorator_list)
            }
            Stmt::If(branch) => {
                collect_functions(&branch.body, out);
                collect_functions(&branch.orelse, out);
                continue;
            }
            _ => continue,
        };
        out.push(ModuleFunction {
            name: name.as_str(),
            statement,
            body,
            decorated: !decorators.iter().all(|decorator| {
                matches!(decorator, Expr::Name(name)
                    if matches!(name.id.as_str(), "staticmethod" | "classmethod" | "property"))
            }),
        });
    }
}

/// Whether a statement `picked` accepts runs in this scope: not inside a
/// nested function or class, nor under a `with` block that could capture
/// output.
fn runs_in_scope(body: &[Stmt], picked: &impl Fn(&Stmt) -> bool) -> bool {
    body.iter().any(|statement| {
        let inside = |body: &[Stmt]| runs_in_scope(body, picked);
        picked(statement)
            || match statement {
                Stmt::If(stmt) => inside(&stmt.body) || inside(&stmt.orelse),
                Stmt::For(stmt) => inside(&stmt.body) || inside(&stmt.orelse),
                Stmt::AsyncFor(stmt) => inside(&stmt.body) || inside(&stmt.orelse),
                Stmt::While(stmt) => inside(&stmt.body) || inside(&stmt.orelse),
                Stmt::Try(stmt) => {
                    inside(&stmt.body)
                        || inside(&stmt.orelse)
                        || inside(&stmt.finalbody)
                        || stmt.handlers.iter().any(|handler| {
                            let ast::ExceptHandler::ExceptHandler(handler) = handler;
                            inside(&handler.body)
                        })
                }
                Stmt::With(stmt) => {
                    stmt.items.iter().all(|item| {
                        matches!(&item.context_expr, Expr::Call(call)
                            if matches!(call.func.as_ref(), Expr::Name(name)
                                if name.id.as_str() == "open"))
                    }) && inside(&stmt.body)
                }
                _ => false,
            }
    })
}

/// What the module's names stand for.
struct ModuleNames {
    /// Names bound by an import of a [`QUIET_MODULES`] module.
    quiet: Vec<String>,
    /// Names bound by any other import.
    foreign: Vec<String>,
    /// Functions, methods and classes the module defines.
    defined: HashSet<String>,
}

impl ModuleNames {
    /// `None` for a module that rebinds `print`, `open` or another builtin
    /// this reading trusts, or that star-imports.
    fn of(body: &[Stmt]) -> Option<Self> {
        let mut names = Self {
            quiet: Vec::new(),
            foreign: Vec::new(),
            defined: HashSet::new(),
        };
        let quiet_module =
            |module: &str| QUIET_MODULES.contains(&module.split('.').next().unwrap_or_default());
        let mut rebinds = false;
        visit_statements(body, &mut |statement| match statement {
            Stmt::Import(import) => {
                for alias in &import.names {
                    let bound = alias.asname.as_ref().map_or_else(
                        || alias.name.split('.').next().unwrap_or_default().to_string(),
                        ToString::to_string,
                    );
                    if quiet_module(alias.name.as_str()) {
                        names.quiet.push(bound);
                    } else {
                        names.foreign.push(bound);
                    }
                }
            }
            Stmt::ImportFrom(import) => {
                let quiet = import
                    .level
                    .as_ref()
                    .is_none_or(|level| level.to_u32() == 0)
                    && import
                        .module
                        .as_ref()
                        .is_some_and(|module| quiet_module(module.as_str()));
                for alias in &import.names {
                    rebinds |= alias.name.as_str() == "*";
                    let bound = alias.asname.as_ref().unwrap_or(&alias.name).to_string();
                    if quiet {
                        names.quiet.push(bound);
                    } else {
                        names.foreign.push(bound);
                    }
                }
            }
            Stmt::FunctionDef(function) => {
                rebinds |= binds_builtin(&function.args);
                names.defined.insert(function.name.to_string());
            }
            Stmt::AsyncFunctionDef(function) => {
                rebinds |= binds_builtin(&function.args);
                names.defined.insert(function.name.to_string());
            }
            Stmt::ClassDef(class) => {
                names.defined.insert(class.name.to_string());
            }
            _ => {}
        });
        visit_exprs_in_statements(body, &mut |expr| {
            if let Expr::Name(name) = expr {
                rebinds |= name.ctx.is_store() && matches!(name.id.as_str(), "print" | "open");
            }
        });
        // A method named like a builtin (`def format(self)`) counts too: this
        // reading does not tell it from a rebinding.
        rebinds |= names
            .quiet
            .iter()
            .chain(&names.foreign)
            .chain(&names.defined)
            .any(|name| QUIET_BUILTINS.contains(&name.as_str()));
        (!rebinds).then_some(names)
    }

    /// The definitions that make only quiet calls, themselves and through one
    /// another. A name defined twice is quiet when both definitions are.
    fn quiet_definitions(&self, functions: &[ModuleFunction<'_>]) -> HashSet<String> {
        let mut quiet: HashSet<&str> = functions.iter().map(|function| function.name).collect();
        // Definitions known to be not quiet, whose users are still to be told.
        let mut loud: Vec<String> = Vec::new();
        let mut users: HashMap<String, Vec<&str>> = HashMap::new();
        for function in functions {
            let mut reached = Vec::new();
            // A base class of another module brings methods not read here.
            let known_bases = match function.statement {
                Stmt::ClassDef(class) => {
                    class.keywords.is_empty()
                        && class.bases.iter().all(|base| {
                            root_name(base).is_some_and(|root| {
                                if self.defined.contains(root) {
                                    reached.push(root.to_string());
                                    return true;
                                }
                                self.quiet.iter().any(|name| name == root)
                                    || is_builtin_class(root)
                                        && !self.foreign.iter().any(|name| name == root)
                            })
                        })
                }
                _ => true,
            };
            if function.decorated
                || !known_bases
                || !self.body_is_quiet(function.body, &mut reached)
            {
                if quiet.remove(function.name) {
                    loud.push(function.name.to_string());
                }
                continue;
            }
            for name in reached {
                users.entry(name).or_default().push(function.name);
            }
        }
        // A name with no definition read here, such as a nested function.
        loud.extend(
            users
                .keys()
                .filter(|name| !quiet.contains(name.as_str()))
                .cloned()
                .collect::<Vec<_>>(),
        );
        // Each name is told once, so a long chain of calls takes one pass.
        while let Some(name) = loud.pop() {
            for user in users.remove(&name).unwrap_or_default() {
                if quiet.remove(user) {
                    loud.push(user.to_string());
                }
            }
        }
        quiet.into_iter().map(ToString::to_string).collect()
    }

    /// Whether every call `body` makes is quiet. `reached` collects the
    /// module's own functions, methods and classes it names, whose bodies
    /// must be quiet as well.
    fn body_is_quiet(&self, body: &[Stmt], reached: &mut Vec<String>) -> bool {
        let holds = |names: &[String], name: &str| names.iter().any(|other| other == name);
        // Locals that hold what a quiet call returned (`parser =
        // argparse.ArgumentParser()`), and nothing else.
        let mut built: Vec<String> = Vec::new();
        let mut other: Vec<String> = Vec::new();
        visit_statements(body, &mut |statement| {
            if let Stmt::Assign(assign) = statement
                && let [Expr::Name(target)] = &assign.targets[..]
                && let Expr::Call(call) = assign.value.as_ref()
                && root_name(&call.func)
                    .is_some_and(|root| holds(&self.quiet, root) || holds(&built, root))
            {
                built.push(target.id.to_string());
            }
        });
        visit_exprs_in_statements(body, &mut |expr| {
            if let Expr::Name(name) = expr
                && name.ctx.is_store()
            {
                other.push(name.id.to_string());
            }
        });
        let only_built = |name: &str| {
            let count = |names: &[String]| names.iter().filter(|other| *other == name).count();
            count(&built) > 0 && count(&built) == count(&other)
        };
        let mut quiet = true;
        visit_exprs_in_statements(body, &mut |expr| match expr {
            Expr::Name(name) => {
                let name = name.id.as_str();
                quiet &= !holds(&self.foreign, name)
                    && !matches!(name, "eval" | "exec" | "globals" | "locals" | "__import__");
                if self.defined.contains(name) {
                    reached.push(name.to_string());
                }
            }
            Expr::Attribute(attribute) if self.defined.contains(attribute.attr.as_str()) => {
                reached.push(attribute.attr.to_string());
            }
            Expr::Call(call) => {
                quiet &= match call.func.as_ref() {
                    Expr::Name(name) => {
                        let name = name.id.as_str();
                        !holds(&other, name)
                            && (QUIET_BUILTINS.contains(&name)
                                || holds(&self.quiet, name)
                                || self.defined.contains(name))
                    }
                    Expr::Attribute(attribute) => {
                        let method = attribute.attr.as_str();
                        QUIET_METHODS.contains(&method)
                            || root_name(&attribute.value).is_some_and(|root| {
                                holds(&self.quiet, root) && !holds(&other, root)
                                    || only_built(root)
                                    || matches!(root, "self" | "cls")
                                        && matches!(attribute.value.as_ref(), Expr::Name(_))
                                        && self.defined.contains(method)
                            })
                    }
                    _ => false,
                };
            }
            Expr::Await(_) | Expr::Lambda(_) => quiet = false,
            _ => {}
        });
        quiet
    }
}

/// Whether a parameter takes the name of `print` or `open`.
fn binds_builtin(arguments: &ast::Arguments) -> bool {
    arguments
        .posonlyargs
        .iter()
        .chain(&arguments.args)
        .chain(&arguments.kwonlyargs)
        .any(|argument| matches!(argument.def.arg.as_str(), "print" | "open"))
}

/// `object`, or a builtin exception.
pub(super) fn is_builtin_class(name: &str) -> bool {
    matches!(
        name,
        "object" | "SystemExit" | "KeyboardInterrupt" | "StopIteration"
    ) || name.ends_with("Error")
        || name.ends_with("Exception")
}

/// `os` of `os.path.join`.
pub(super) fn root_name(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Name(name) => Some(name.id.as_str()),
        Expr::Attribute(attribute) => root_name(&attribute.value),
        _ => None,
    }
}

/// Whether two one-line calls evaluate the same values and differ only in
/// literal text.
fn changes_only_text(old: &str, new: &str) -> bool {
    let (Some(old), Some(new)) = (call_statement(old), call_statement(new)) else {
        return false;
    };
    let same = |old: &Expr, new: &Expr| {
        let mut left = Vec::new();
        let mut right = Vec::new();
        printed_values(old, &mut left).is_some()
            && printed_values(new, &mut right).is_some()
            && left == right
    };
    evaluated(&old.func).is_some_and(|callee| evaluated(&new.func) == Some(callee))
        && old.args.len() == new.args.len()
        && old
            .args
            .iter()
            .zip(&new.args)
            .all(|(old, new)| same(old, new))
        && old.keywords.len() == new.keywords.len()
        && old.keywords.iter().zip(&new.keywords).all(|(old, new)| {
            old.arg == new.arg
                && if old
                    .arg
                    .as_deref()
                    .is_some_and(|name| matches!(name, "end" | "sep"))
                {
                    same(&old.value, &new.value)
                } else {
                    evaluated(&old.value).is_some_and(|value| evaluated(&new.value) == Some(value))
                }
        })
}

fn call_statement(line: &str) -> Option<ast::ExprCall> {
    let Ok(Mod::Module(module)) =
        super::source_facts::parse_module_result(Path::new("<print>"), line.trim())
    else {
        return None;
    };
    let mut statements = module.body.into_iter();
    match (statements.next(), statements.next()) {
        (Some(Stmt::Expr(statement)), None) => match *statement.value {
            Expr::Call(call) => Some(call),
            _ => None,
        },
        _ => None,
    }
}

/// The values a printed expression evaluates, in order, its literal text left
/// out. `None` when the reader cannot follow it.
fn printed_values(expr: &Expr, values: &mut Vec<String>) -> Option<()> {
    match expr {
        Expr::Constant(constant) if matches!(constant.value, Constant::Str(_)) => Some(()),
        Expr::JoinedStr(joined) => joined
            .values
            .iter()
            .try_for_each(|part| printed_values(part, values)),
        Expr::FormattedValue(field) => {
            let format = match &field.format_spec {
                Some(format) => evaluated(format)?,
                None => String::new(),
            };
            values.push(format!(
                "{}!{:?}:{format}",
                evaluated(&field.value)?,
                field.conversion
            ));
            Some(())
        }
        _ => {
            values.push(evaluated(expr)?);
            Some(())
        }
    }
}

/// An expression rendered with its literals, calls included.
fn evaluated(expr: &Expr) -> Option<String> {
    let mut opaque = false;
    walk_expr(expr, &mut |inner| {
        opaque |= matches!(
            inner,
            Expr::NamedExpr(_) | Expr::Await(_) | Expr::Yield(_) | Expr::YieldFrom(_)
        );
    });
    if opaque {
        return None;
    }
    match expr {
        Expr::Call(call) => {
            let mut parts = vec![evaluated(&call.func)?];
            for argument in &call.args {
                parts.push(evaluated(argument)?);
            }
            for keyword in &call.keywords {
                parts.push(format!(
                    "{}={}",
                    keyword.arg.as_deref().unwrap_or("**"),
                    evaluated(&keyword.value)?
                ));
            }
            Some(format!("call({})", parts.join(",")))
        }
        Expr::Attribute(attribute) => Some(format!(
            "{}.{}",
            evaluated(&attribute.value)?,
            attribute.attr
        )),
        _ => super::result_unread_store::shape(expr, true),
    }
}

#[cfg(test)]
mod tests;
