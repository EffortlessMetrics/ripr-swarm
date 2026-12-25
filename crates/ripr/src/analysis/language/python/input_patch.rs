//! A patch of a process input is not a mocked module (#20583).
//!
//! `mock.patch("sys.argv", new=argv)` substitutes no code: it sets a data
//! attribute of the standard library, and the code under test runs as
//! written. `mocked_module` exists because a substituted callable may stand
//! in for the behavior the test pins, so a test whose every substitution is
//! such an input keeps its own reading, unless the owner itself reads the
//! input. A value the owner reads through the patch is not one the analyzer
//! follows, so that owner keeps the limit.
//!
//! The read is a closed list of targets ([`INPUTS`]) and shapes. Every
//! accepted call is blanked from the text and the caller's own substitution
//! test runs on the rest, so a form this read does not know keeps the limit.
//! `sys` and `os` are loaded before any workspace file can be imported, so a
//! workspace module of that name cannot be what the target names.

use super::fixture_substitution::text_substitutes;
use super::module_constants::visit_exprs_in_statements;
use super::range_activation::owner_source_slice;
use super::related_tests::is_python_identifier_char;
use super::source_facts::parse_module_result;
use super::static_limits::test_has_mocked_module;
use super::{PythonImport, PythonOwner, PythonTest, expr_full_name};
use rustpython_parser::ast::{Constant, Expr, ExprCall, Mod, Ranged};
use std::path::Path;

/// A patched input and the other names that read it.
struct Input {
    module: &'static str,
    attribute: &'static str,
    readers: &'static [&'static str],
}

/// Data attributes that no import or call goes through. `sys.modules`,
/// `sys.path` and the hooks decide which code runs, and `sys.stdout` and
/// `sys.stderr` receive what a test asserts on, so none of them is here.
const INPUTS: &[Input] = &[
    Input {
        module: "sys",
        attribute: "argv",
        readers: &[
            "parse_args",
            "parse_known_args",
            "parse_intermixed_args",
            "parse_known_intermixed_args",
        ],
    },
    Input {
        module: "sys",
        attribute: "platform",
        readers: &[],
    },
    Input {
        module: "os",
        attribute: "environ",
        readers: &[
            "environb",
            "getenv",
            "getenvb",
            "expandvars",
            "expanduser",
            "home",
        ],
    },
];

/// The `module.attribute` inputs the accepted calls in `text` patch, and
/// `text` with those calls blanked. `visit` hands over every expression of
/// the parsed text; `base` is the offset of `text` in what was parsed.
pub(super) fn without_input_patches(
    text: &str,
    base: usize,
    imports: &[PythonImport],
    visit: impl FnOnce(&mut dyn FnMut(&Expr)),
) -> (Vec<String>, String) {
    let mut inputs: Vec<String> = Vec::new();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    visit(&mut |expr| {
        if let Expr::Call(call) = expr
            && let Some(input) = patched_input(call, imports)
        {
            let start = usize::from(call.range().start());
            let end = usize::from(call.range().end());
            if let (Some(start), Some(end)) = (start.checked_sub(base), end.checked_sub(base)) {
                ranges.push((start, end));
                inputs.push(format!("{}.{}", input.module, input.attribute));
            }
        }
    });
    inputs.sort();
    inputs.dedup();
    let mut rest = String::with_capacity(text.len());
    for (index, ch) in text.char_indices() {
        let blank = ch != '\n'
            && ranges
                .iter()
                .any(|(start, end)| *start <= index && index < *end);
        rest.push(if blank { ' ' } else { ch });
    }
    (inputs, rest)
}

/// The input `call` replaces with a value it spells, or `None`.
fn patched_input(call: &ExprCall, imports: &[PythonImport]) -> Option<&'static Input> {
    let callee = expr_full_name(call.func.as_ref())?;
    let object_form = match callee.as_str() {
        "patch" | "mock.patch" | "unittest.mock.patch" | "mocker.patch" => false,
        "monkeypatch.setattr" | "patch.object" | "mock.patch.object" | "mocker.patch.object" => {
            true
        }
        _ => return None,
    };
    let (input, used) = match call.args.first()? {
        Expr::Constant(target) => {
            let Constant::Str(target) = &target.value else {
                return None;
            };
            if object_form && callee != "monkeypatch.setattr" {
                return None;
            }
            let (module, attribute) = target.split_once('.')?;
            (input_named(module, attribute)?, 1)
        }
        Expr::Name(module) if object_form => {
            let Expr::Constant(attribute) = call.args.get(1)? else {
                return None;
            };
            let Constant::Str(attribute) = &attribute.value else {
                return None;
            };
            let mut bound = imports
                .iter()
                .filter(|import| import.alias == module.id.as_str());
            let import = bound.next()?;
            if bound.next().is_some()
                || !import.source_module.is_empty()
                || import.imported != import.alias
            {
                return None;
            }
            (input_named(&import.imported, attribute)?, 2)
        }
        _ => return None,
    };
    let value = match (&call.args[used..], call.keywords.as_slice()) {
        ([value], []) => value,
        ([], [keyword])
            if callee != "monkeypatch.setattr"
                && keyword.arg.as_ref().is_some_and(|name| name == "new") =>
        {
            &keyword.value
        }
        _ => return None,
    };
    plain_value(value).then_some(input)
}

fn input_named(module: &str, attribute: &str) -> Option<&'static Input> {
    INPUTS
        .iter()
        .find(|input| input.module == module && input.attribute == attribute)
}

/// A value that runs no code where it is written: a literal, a name, or a
/// list, tuple or dict of those.
fn plain_value(value: &Expr) -> bool {
    match value {
        Expr::Constant(_) | Expr::Name(_) => true,
        Expr::Starred(starred) => plain_value(&starred.value),
        Expr::List(list) => list.elts.iter().all(plain_value),
        Expr::Tuple(tuple) => tuple.elts.iter().all(plain_value),
        Expr::Dict(dict) => {
            dict.keys.iter().flatten().all(plain_value) && dict.values.iter().all(plain_value)
        }
        _ => false,
    }
}

/// Whether everything the test, its fixtures and its setup substitute is an
/// input that `owner` does not read.
pub(super) fn patches_only_unread_inputs(
    test: &PythonTest,
    owner: &PythonOwner,
    owner_source: &str,
) -> bool {
    let rebinding = &test.constant_rebinding;
    if rebinding.fixture_substitution && rebinding.patched_inputs.is_empty() {
        return false;
    }
    let mut inputs = rebinding.patched_inputs.clone();
    if test_has_mocked_module(test) {
        let Some(patched) = body_inputs(test) else {
            return false;
        };
        inputs.extend(patched);
    }
    let text = if owner.is_module_owner() {
        Some(owner_source.to_string())
    } else {
        owner_source_slice(owner, owner_source)
    };
    let Some(text) = text else {
        return false;
    };
    !inputs.is_empty() && inputs.iter().all(|input| !reads_input(owner, &text, input))
}

/// The inputs the test's own body patches, when it substitutes nothing else.
fn body_inputs(test: &PythonTest) -> Option<Vec<String>> {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("t.py"), &test.body_text) else {
        return None;
    };
    let (inputs, rest) = without_input_patches(&test.body_text, 0, &test.imports, |visit| {
        visit_exprs_in_statements(&module.body, &mut |expr| visit(expr));
    });
    (!text_substitutes(&test.decorators, &rest, &test.imports)).then_some(inputs)
}

/// Whether `text`, the owner's source, may read `input`. A comment or string
/// that names it counts too.
fn reads_input(owner: &PythonOwner, text: &str, input: &str) -> bool {
    let Some(input) = input
        .split_once('.')
        .and_then(|(module, attribute)| input_named(module, attribute))
    else {
        return true;
    };
    let aliases: Vec<&str> = owner
        .imports
        .iter()
        .filter(|import| {
            import.imported == "*"
                || (import.source_module == input.module
                    && (import.imported == input.attribute
                        || input.readers.contains(&import.imported.as_str())))
        })
        .map(|import| match import.imported.as_str() {
            "*" => input.attribute,
            _ => import.alias.as_str(),
        })
        .collect();
    let mut previous = ' ';
    let mut rest = text;
    while let Some(start) = rest.find(is_python_identifier_char) {
        if let Some(before) = rest[..start].trim_end().chars().next_back() {
            previous = before;
        }
        let word = &rest[start..];
        let end = word
            .find(|ch: char| !is_python_identifier_char(ch))
            .unwrap_or(word.len());
        let (name, after) = word.split_at(end);
        if input.readers.contains(&name)
            || aliases.contains(&name)
            || (name == input.attribute && matches!(previous, '.' | '"' | '\''))
        {
            return true;
        }
        previous = ' ';
        rest = after;
    }
    false
}

#[cfg(test)]
mod tests;
