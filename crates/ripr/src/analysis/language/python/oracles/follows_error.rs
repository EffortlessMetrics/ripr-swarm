//! Whether an expected value may change together with the raised error
//! (#20586): it reads another caught error (`str(other.value)`), or calls
//! something that may run the code under test again.
//!
//! A class, a method such as `.format(...)`, a pure builtin, a name from the
//! standard library (`dedent`) and a helper of the test file that calls only
//! these build the expected text and nothing more.

use super::super::module_constants::walk_expr;
use super::super::module_value::names_stdlib_module;
use super::super::source_facts::parse_module_result;
use super::super::source_utils::SourceText;
use rustpython_parser::ast::{Expr, Mod, Stmt};
use std::collections::BTreeSet;
use std::path::Path;

/// Builtins that compute a value from their arguments alone, and gettext's
/// usual name.
const PURE_BUILTINS: &[&str] = &[
    "_",
    "abs",
    "all",
    "any",
    "ascii",
    "bin",
    "bool",
    "bytes",
    "chr",
    "dict",
    "divmod",
    "enumerate",
    "float",
    "format",
    "frozenset",
    "hash",
    "hex",
    "int",
    "isinstance",
    "len",
    "list",
    "max",
    "min",
    "oct",
    "ord",
    "pow",
    "range",
    "repr",
    "reversed",
    "round",
    "set",
    "sorted",
    "str",
    "sum",
    "tuple",
    "type",
    "zip",
];

/// What the test file says about the names an expected value may use.
#[derive(Default)]
pub(in crate::analysis::language::python) struct ExpectedValueNames {
    /// Names bound by an `as` in a `raises` header.
    caught: BTreeSet<String>,
    /// Imported functions, and classes and helpers of the test file, that
    /// cannot run the owner.
    builders: BTreeSet<String>,
}

pub(super) fn may_follow_the_error(expr: &Expr, field: &str, source: &SourceText<'_>) -> bool {
    let names = || source.expected_value_names(ExpectedValueNames::of);
    let mut follows = false;
    walk_expr(expr, &mut |expr| {
        follows |= match expr {
            Expr::Call(call) => matches!(call.func.as_ref(), Expr::Name(callee)
                if !builds_a_value(callee.id.as_str())
                    && !names().builders.contains(callee.id.as_str())),
            Expr::Attribute(attribute) => {
                attribute.attr.as_str() == field
                    && matches!(attribute.value.as_ref(), Expr::Name(name)
                        if names().caught.contains(name.id.as_str()))
            }
            _ => false,
        };
    });
    follows
}

/// A class, or a pure builtin.
fn builds_a_value(callee: &str) -> bool {
    callee.starts_with(|ch: char| ch.is_ascii_uppercase()) || PURE_BUILTINS.contains(&callee)
}

impl ExpectedValueNames {
    fn of(source: &str) -> Self {
        let mut names = Self {
            caught: caught_names(source),
            builders: stdlib_names(source)
                .into_iter()
                .chain(top_level_names(source, "class "))
                .collect(),
        };
        // Definition order: a helper may call one above it.
        for helper in top_level_functions(source) {
            if let Some(name) = builder_name(&helper, &names.builders) {
                names.builders.insert(name);
            }
        }
        names
    }
}

/// `X` of `with pytest.raises(..) as X`, on one line or closed on its own.
fn caught_names(source: &str) -> BTreeSet<String> {
    source
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with(')') || line.contains("aises"))
        .flat_map(|line| line.split(" as ").skip(1))
        .map(leading_word)
        .filter(|name| !name.is_empty())
        .collect()
}

fn leading_word(text: &str) -> String {
    text.trim_start()
        .chars()
        .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
        .collect()
}

/// The names of each one-line `from <standard library> import ..`.
fn stdlib_names(source: &str) -> BTreeSet<String> {
    source
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("from "))
        .filter_map(|rest| rest.split_once(" import "))
        .filter(|(module, _)| names_stdlib_module(module.trim()))
        .flat_map(|(_, names)| names.split(','))
        .map(|name| name.rsplit(" as ").next().unwrap_or(name))
        .map(|name| leading_word(name.trim_start_matches([' ', '('])))
        .filter(|name| !name.is_empty())
        .collect()
}

/// The names a top-level `class ` or `def ` line binds.
pub(super) fn top_level_names<'s>(
    source: &'s str,
    keyword: &'s str,
) -> impl Iterator<Item = String> + 's {
    source
        .lines()
        .filter_map(move |line| line.strip_prefix(keyword))
        .map(leading_word)
}

/// The text of each undecorated `def` at the top level of the file.
fn top_level_functions(source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut functions = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        if !line.starts_with("def ")
            || line.starts_with("def test")
            || at > 0 && lines[at - 1].starts_with(['@', ')'])
        {
            continue;
        }
        let body = lines[at + 1..]
            .iter()
            .take_while(|text| text.is_empty() || text.starts_with([' ', '\t', ')']));
        let text: Vec<&str> = std::iter::once(line).chain(body).copied().collect();
        functions.push(text.join("\n"));
    }
    functions
}

/// The name of a helper whose body only assigns and returns values it builds
/// from its parameters.
fn builder_name(helper: &str, builders: &BTreeSet<String>) -> Option<String> {
    let Mod::Module(module) = parse_module_result(Path::new("<helper>"), helper).ok()? else {
        return None;
    };
    let [Stmt::FunctionDef(function)] = module.body.as_slice() else {
        return None;
    };
    let parameters: Vec<&str> = function
        .args
        .posonlyargs
        .iter()
        .chain(&function.args.args)
        .chain(&function.args.kwonlyargs)
        .map(|parameter| parameter.def.arg.as_str())
        .collect();
    let pure = |expr: &Expr| {
        let mut pure = true;
        walk_expr(expr, &mut |expr| {
            pure &= match expr {
                Expr::Call(call) => match call.func.as_ref() {
                    Expr::Name(callee) => {
                        let callee = callee.id.as_str();
                        !parameters.contains(&callee)
                            && (PURE_BUILTINS.contains(&callee) || builders.contains(callee))
                    }
                    Expr::Attribute(method) => match method.value.as_ref() {
                        Expr::Constant(_) | Expr::JoinedStr(_) => true,
                        Expr::Name(receiver) => parameters.contains(&receiver.id.as_str()),
                        _ => false,
                    },
                    _ => false,
                },
                Expr::Await(_) | Expr::Yield(_) | Expr::YieldFrom(_) | Expr::Lambda(_) => false,
                _ => true,
            };
        });
        pure
    };
    function
        .body
        .iter()
        .all(|stmt| match stmt {
            Stmt::Return(ret) => ret.value.as_deref().is_none_or(pure),
            Stmt::Assign(assign) => pure(&assign.value),
            Stmt::Expr(expr) => matches!(expr.value.as_ref(), Expr::Constant(_)),
            _ => false,
        })
        .then(|| function.name.to_string())
}
