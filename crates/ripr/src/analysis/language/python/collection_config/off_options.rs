//! Command-line options of a project's own that a default pytest run leaves
//! off (#23303).
//!
//! ```python
//! def pytest_addoption(parser):
//!     parser.addoption("--integration", action="store_true", default=False)
//! ```
//!
//! A hook that acts on `config.getoption("--integration")` does nothing in a
//! run without the option, so it takes no test out of that run. The option is
//! read as off only while the conftest declares it as a plain switch, nothing
//! in a conftest of the chain can set it, and `addopts` does not pass it.

use super::super::module_constants::{visit_exprs_in_statements, visit_statements};
use super::super::source_facts::parse_module_result;
use rustpython_parser::ast::{self, Constant, Expr, ExprContext, Mod, Stmt};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Spellings, compared with whitespace removed, by which a conftest may set
/// an option or change the command line.
const SETTERS: [&str; 8] = [
    "pytest_plugins",
    ".option",
    "setattr(",
    "set_defaults",
    "__dict__",
    "vars(",
    "pytest_cmdline",
    "pytest_load_initial_conftests",
];

/// What a conftest may use of pytest's `config` without setting an option.
const CONFIG_READS: [&str; 11] = [
    "addinivalue_line",
    "cache",
    "getini",
    "getoption",
    "getvalue",
    "hook",
    "inipath",
    "invocation_params",
    "rootdir",
    "rootpath",
    "stash",
];

/// Whether the conftest may set an option at run time: itself, through a
/// plugin or a hook it takes from another module, or by handing `config` on.
pub(super) fn may_set_options(source: &str) -> bool {
    let compact: String = source.chars().filter(|ch| !ch.is_whitespace()).collect();
    if SETTERS.iter().any(|setter| compact.contains(setter)) {
        return true;
    }
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("conftest.py"), source) else {
        return true;
    };
    let mut takes_hooks = false;
    visit_statements(&module.body, &mut |stmt| {
        if let Stmt::ImportFrom(node) = stmt {
            takes_hooks |= node.names.iter().any(|alias| {
                let bound = alias.asname.as_ref().unwrap_or(&alias.name);
                bound.as_str() == "*" || bound.starts_with("pytest_")
            });
        }
    });
    let (mut mentions, mut reads) = (0usize, 0usize);
    visit_exprs_in_statements(&module.body, &mut |expr| {
        mentions += usize::from(names_config(expr));
        match expr {
            Expr::Attribute(node) => {
                reads += usize::from(
                    names_config(&node.value) && CONFIG_READS.contains(&node.attr.as_str()),
                );
            }
            // `hasattr(config, "workerinput")`
            Expr::Call(call) => {
                let looks_up = matches!(call.func.as_ref(), Expr::Name(name)
                    if matches!(name.id.as_str(), "hasattr" | "getattr"));
                let other_name = call
                    .args
                    .get(1)
                    .and_then(string)
                    .is_some_and(|name| name != "option");
                if looks_up && other_name {
                    reads += call.args.iter().filter(|arg| names_config(arg)).count();
                }
            }
            // `pytest_configure = helpers.configure`
            Expr::Name(node) => {
                takes_hooks |=
                    node.ctx == ExprContext::Store && node.id.as_str().starts_with("pytest_");
            }
            _ => {}
        }
    });
    takes_hooks || mentions != reads
}

/// `config`, `session.config`.
fn names_config(expr: &Expr) -> bool {
    match expr {
        Expr::Name(node) => node.id.as_str() == "config",
        Expr::Attribute(node) => node.attr.as_str() == "config",
        _ => false,
    }
}

/// The options one `addopts` value gives.
#[derive(Default)]
pub(super) struct GivenOptions {
    /// A plugin or a file of arguments may give options this pass does not see.
    unseen: bool,
    /// The `--name` words.
    long: Vec<String>,
}

impl GivenOptions {
    pub(super) fn read(&mut self, words: &[String]) {
        self.unseen |= words.iter().enumerate().any(|(at, word)| {
            // `-p plug`, `-pplug`; `@opts.txt` holds arguments.
            let plugin = word.strip_prefix("-p").map(|name| match name {
                "" => words.get(at + 1).map_or("", String::as_str),
                name => name,
            });
            word.starts_with('@') || plugin.is_some_and(|name| !name.starts_with("no:"))
        });
        self.long.extend(
            words
                .iter()
                .filter(|word| word.starts_with("--"))
                .map(|word| word.split('=').next().unwrap_or(word).to_owned()),
        );
    }

    /// The long options given, or `None` when others may be.
    pub(super) fn names(&self) -> Option<impl Iterator<Item = &str>> {
        (!self.unseen).then(|| self.long.iter().map(String::as_str))
    }
}

/// The switches one conftest declares, and the names of a hook bound to them.
#[derive(Default)]
pub(super) struct OffOptions {
    /// `--integration`.
    options: BTreeSet<String>,
    /// `integration_mode = bool(config.getoption("--integration"))`.
    names: BTreeMap<String, bool>,
}

impl OffOptions {
    /// The options `module` declares with `action="store_true"` and no other
    /// default than `False`, under one long name.
    pub(super) fn declared(module: &[Stmt]) -> Self {
        let mut options = BTreeSet::new();
        let mut other = BTreeSet::new();
        visit_exprs_in_statements(module, &mut |expr| {
            let Expr::Call(call) = expr else {
                return;
            };
            if !matches!(call.func.as_ref(), Expr::Attribute(node)
                if matches!(node.attr.as_str(), "addoption" | "_addoption"))
            {
                return;
            }
            let names = call.args.iter().filter_map(string);
            match call.args.as_slice() {
                [only] if is_switch(call) => options.extend(string(only).map(str::to_owned)),
                _ => other.extend(names.map(str::to_owned)),
            }
        });
        options.retain(|option| {
            option
                .strip_prefix("--")
                .is_some_and(|name| !name.is_empty())
                && !other.contains(option)
        });
        Self {
            options,
            names: BTreeMap::new(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.options.is_empty()
    }

    pub(super) fn into_names(self) -> Vec<String> {
        self.options.into_iter().collect()
    }

    /// Read the names `hook` binds once, at its top level, to the state of a
    /// switch. `false` when the hook gives the name `config` to something else.
    pub(super) fn bind(&mut self, hook: &[Stmt]) -> bool {
        let mut bound = BTreeMap::new();
        count_bound(hook, &mut bound, 0);
        if bound.contains_key("config") {
            return false;
        }
        for stmt in hook {
            if let Stmt::Assign(node) = stmt
                && let [Expr::Name(name)] = node.targets.as_slice()
                && bound.get(name.id.as_str()) == Some(&1)
                && let Some(value) = self.value(&node.value, 0)
            {
                self.names.insert(name.id.to_string(), value);
            }
        }
        true
    }

    /// The truth value of a condition in a run without the switches, or
    /// `None` when it depends on anything else.
    pub(super) fn value(&self, expr: &Expr, depth: usize) -> Option<bool> {
        if depth > super::selection::MAX_HOOK_DEPTH {
            return None;
        }
        let next = depth + 1;
        match expr {
            Expr::Name(node) => self.names.get(node.id.as_str()).copied(),
            Expr::UnaryOp(node) if matches!(node.op, ast::UnaryOp::Not) => {
                self.value(&node.operand, next).map(|value| !value)
            }
            Expr::BoolOp(node) => {
                let decides = matches!(node.op, ast::BoolOp::Or);
                let values = node.values.iter().map(|value| self.value(value, next));
                let mut all_known = true;
                for value in values {
                    if value == Some(decides) {
                        return value;
                    }
                    all_known &= value.is_some();
                }
                all_known.then_some(!decides)
            }
            Expr::Call(call) if call.keywords.is_empty() => {
                match (call.func.as_ref(), call.args.as_slice()) {
                    (Expr::Name(name), [value]) if name.id.as_str() == "bool" => {
                        self.value(value, next)
                    }
                    (Expr::Attribute(node), [option])
                        if node.attr.as_str() == "getoption" && is_config(&node.value) =>
                    {
                        self.is_off(string(option)?).then_some(false)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// `--run-slow`, or `run_slow` as pytest stores it.
    fn is_off(&self, name: &str) -> bool {
        self.options.contains(name)
            || self
                .options
                .iter()
                .any(|option| option.trim_start_matches('-').replace('-', "_") == name)
    }
}

fn is_config(expr: &Expr) -> bool {
    matches!(expr, Expr::Name(node) if node.id.as_str() == "config")
}

/// `action="store_true"`, with no default or `default=False`.
fn is_switch(call: &ast::ExprCall) -> bool {
    let mut stores_true = false;
    let others_plain = call
        .keywords
        .iter()
        .all(|keyword| match keyword.arg.as_deref() {
            Some("action") => {
                stores_true = string(&keyword.value) == Some("store_true");
                stores_true
            }
            Some("default") => matches!(&keyword.value, Expr::Constant(node)
                if matches!(node.value, Constant::Bool(false))),
            Some("help") => true,
            _ => false,
        });
    stores_true && others_plain
}

/// How often each name is bound by the statements a hook reader enters. The
/// reader refuses every other statement that binds a name.
fn count_bound<'a>(body: &'a [Stmt], bound: &mut BTreeMap<&'a str, usize>, depth: usize) {
    if depth > super::selection::MAX_HOOK_DEPTH {
        return;
    }
    for stmt in body {
        match stmt {
            Stmt::Assign(node) => {
                node.targets
                    .iter()
                    .for_each(|target| count_target(target, bound));
            }
            Stmt::For(node) => {
                count_target(&node.target, bound);
                count_bound(&node.body, bound, depth + 1);
                count_bound(&node.orelse, bound, depth + 1);
            }
            Stmt::If(node) => {
                count_bound(&node.body, bound, depth + 1);
                count_bound(&node.orelse, bound, depth + 1);
            }
            _ => {}
        }
    }
}

fn count_target<'a>(target: &'a Expr, bound: &mut BTreeMap<&'a str, usize>) {
    match target {
        Expr::Name(node) => *bound.entry(node.id.as_str()).or_default() += 1,
        Expr::Tuple(node) => node
            .elts
            .iter()
            .for_each(|inner| count_target(inner, bound)),
        Expr::List(node) => node
            .elts
            .iter()
            .for_each(|inner| count_target(inner, bound)),
        Expr::Starred(node) => count_target(&node.value, bound),
        _ => {}
    }
}

fn string(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Constant(node) => node.value.as_str().map(String::as_str),
        _ => None,
    }
}
