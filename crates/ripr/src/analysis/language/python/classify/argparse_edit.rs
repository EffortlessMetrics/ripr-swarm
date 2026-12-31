//! Edits of an `argparse` command that a return-value assertion cannot see
//! (#20394).
//!
//! ```python
//! def main(argv=None):
//!     parser = argparse.ArgumentParser()
//!     parser.add_argument("--maxkb", type=int, default=500)
//!     args = parser.parse_args(argv)
//!     return int(size() > args.maxkb)
//! ```
//!
//! - `default=500` to `default=5000` only changes a run whose arguments leave
//!   `--maxkb` out. `assert main(["--maxkb", "9"]) == 1` holds on both sides.
//! - An edit of the text in `parser.error("...")` only changes standard error:
//!   the call prints it and exits with status 2 either way.
//!
//! Both readings only withhold credit, and both are closed. The parser is a
//! local bound once to `argparse.ArgumentParser(...)` and used for nothing but
//! the calls in [`PARSER_CALLS`]; the edit changes that one keyword value or
//! that one string; and every path a test takes to the function is a direct
//! call (`owner_paths_enumerated`). Anything else keeps its verdict.

use super::super::assertion_selection::PythonAssertionFocus;
use super::super::boundary::strong_owner_call_values;
use super::super::call_variant::PythonCallVariantEvidence;
use super::super::constant_arithmetic::owner_paths_enumerated;
use super::super::discriminators::python_string_literal_value;
use super::super::effect_alignment::{ChangedEffect, test_may_read_effect};
use super::super::message_pin::MessagePinGap;
use super::super::module_constants::{ModuleBindingFacts, walk_expr};
use super::super::related_tests::PythonRelatedCandidate;
use super::super::source_facts::parse_module_result;
use super::super::term_activation::code_mention_count;
use super::super::{PythonOwner, PythonTest, expr_full_name};
use rustpython_parser::ast::{self, Constant, Expr, Ranged, Stmt};

/// The parser methods that hand the parser to no other code.
const PARSER_CALLS: [&str; 5] = [
    "add_argument",
    "parse_args",
    "parse_known_args",
    "error",
    "exit",
];

/// The changed statement, and what the edit changes in it.
#[derive(Debug, PartialEq, Eq)]
enum ArgparseEdit {
    /// The default of an option that a run can override.
    Default {
        /// The function parameter the parser reads its arguments from.
        argv: String,
        flags: Vec<String>,
        old: String,
        new: String,
    },
    /// The text of a `parser.error("...")` call.
    ErrorText { call: String, new: String },
}

/// Where the edit is, and the run it belongs to.
#[derive(Clone, Copy)]
pub(super) struct ArgparseSite<'a> {
    pub(super) old_line_text: Option<&'a str>,
    pub(super) line: usize,
    pub(super) owner: &'a PythonOwner,
    pub(super) owner_source: Option<&'a str>,
    pub(super) related: &'a [PythonRelatedCandidate<'a>],
    pub(super) run: (&'a [PythonOwner], &'a [PythonTest]),
}

/// The changed default when every strong related call passes the option.
pub(super) fn overridden_option_default(
    site: ArgparseSite<'_>,
    focus: &PythonAssertionFocus,
) -> Option<PythonCallVariantEvidence> {
    let ArgparseEdit::Default {
        argv,
        flags,
        old,
        new,
    } = site.edit()?
    else {
        return None;
    };
    let rows = strong_owner_call_values(site.owner, site.related, focus)?;
    let every_run_passes_it = !rows.is_empty()
        && rows.iter().all(|row| {
            let literal = row.elements.get(&argv).map(|elements| {
                let list = elements
                    .iter()
                    .map(|element| Argument::of_literal(element))
                    .collect();
                vec![list]
            });
            literal
                .or_else(|| listed_arguments(&row.text, &site.owner.name))
                .is_some_and(|lists| lists.iter().all(|list| passes_option(list, &flags)))
        });
    (every_run_passes_it && site.every_path_is_a_test_call()).then(|| PythonCallVariantEvidence {
        old_call: format!("default={old}"),
        new_call: format!("default={new}"),
        discriminator: format!("an argument list without `{}`", flags.join("` or `")),
    })
}

/// The changed `parser.error` text when no related test reads standard error.
pub(super) fn unread_error_text(site: ArgparseSite<'_>) -> Option<MessagePinGap> {
    let ArgparseEdit::ErrorText { call, new } = site.edit()? else {
        return None;
    };
    let may_read = |test: &PythonTest| {
        test_may_read_effect(&ChangedEffect::Stderr, test, site.owner)
            || std::iter::once(&test.body_text)
                .chain(&test.replacing_helpers)
                .any(|text| {
                    ["std", "caps", "patch", "ArgumentParser"]
                        .iter()
                        .any(|word| text.contains(word))
                })
    };
    let unread = !site.related.is_empty()
        && !site
            .related
            .iter()
            .any(|candidate| may_read(candidate.test));
    (unread && site.every_path_is_a_test_call()).then(|| MessagePinGap {
        discriminator: format!("standard error containing {new:?}"),
        reason: format!(
            "the edit only changes the text `{call}` prints to standard error before it exits with status 2, and no related test reads standard error"
        ),
        action: "Assert on the text with `capsys.readouterr().err` in a test that reaches this call.",
        matches_neither_only: false,
    })
}

/// One element of a test's argument list.
enum Argument {
    Text(String),
    /// A value the reader does not have (`str(path)`); it is one argument.
    Unread,
}

impl Argument {
    /// From a literal's source text or its value.
    fn of_literal(text: &str) -> Self {
        python_string_literal_value(text).map_or(Self::Unread, Self::Text)
    }
}

/// The argument list of each call of `owner` that the test line `text` makes,
/// written as the call's only argument. `None` when the line does not parse on
/// its own, calls no `owner`, or calls it any other way.
fn listed_arguments(text: &str, owner: &str) -> Option<Vec<Vec<Argument>>> {
    let ast::Mod::Module(module) =
        parse_module_result(std::path::Path::new("<line>"), text).ok()?
    else {
        return None;
    };
    let line = match module.body.as_slice() {
        [Stmt::Assert(assertion)] => &assertion.test,
        [Stmt::Expr(statement)] => &statement.value,
        [Stmt::Assign(assign)] => &assign.value,
        _ => return None,
    };
    let mut lists = Vec::new();
    walk_expr(line, &mut |inner| {
        if let Expr::Call(call) = inner
            && expr_full_name(&call.func).is_some_and(|name| name.rsplit('.').next() == Some(owner))
        {
            lists.push(argument_list(call));
        }
    });
    let lists: Vec<_> = lists.into_iter().collect::<Option<_>>()?;
    (!lists.is_empty()).then_some(lists)
}

fn argument_list(call: &ast::ExprCall) -> Option<Vec<Argument>> {
    let list = match (call.args.as_slice(), call.keywords.as_slice()) {
        ([list], []) => list,
        ([], [keyword]) => &keyword.value,
        _ => return None,
    };
    let elements = match list {
        Expr::List(list) => &list.elts,
        Expr::Tuple(tuple) => &tuple.elts,
        _ => return None,
    };
    elements
        .iter()
        .map(|element| match element {
            Expr::Starred(_) => None,
            element => Some(string(element).map_or(Argument::Unread, Argument::Text)),
        })
        .collect()
}

/// Whether `arguments` set one of `flags` before a `--`, with no request for
/// the help text, which may print the default.
fn passes_option(arguments: &[Argument], flags: &[String]) -> bool {
    let texts = || {
        arguments.iter().filter_map(|argument| match argument {
            Argument::Text(text) => Some(text.as_str()),
            Argument::Unread => None,
        })
    };
    let asks_help = texts().any(|text| {
        text == "-h" || (text.len() > 2 && "--help".starts_with(text)) || text.starts_with("-h")
    });
    !asks_help
        && texts().take_while(|text| *text != "--").any(|text| {
            flags.iter().any(|flag| {
                text == flag
                    || (flag.starts_with("--")
                        && text
                            .strip_prefix(flag.as_str())
                            .is_some_and(|rest| rest.starts_with('=')))
            })
        })
}

fn string(expression: &Expr) -> Option<String> {
    match expression {
        Expr::Constant(ast::ExprConstant {
            value: Constant::Str(text),
            ..
        }) => Some(text.clone()),
        _ => None,
    }
}

impl ArgparseSite<'_> {
    /// Whether every path to the function is a direct call in a test. The
    /// script guard at the end of the file runs only when a test starts the
    /// file as a program.
    fn every_path_is_a_test_call(&self) -> bool {
        let starts_a_program = self.run.1.iter().any(|test| {
            ["runpy", "subprocess", "__main__"]
                .iter()
                .any(|word| test.body_text.contains(word))
        });
        let Some(source) = self.owner_source else {
            return false;
        };
        let guard = (!starts_a_program)
            .then(|| script_guard_start(&self.owner.file, source))
            .flatten();
        owner_paths_enumerated(
            self.owner,
            guard.map_or(Some(source), |start| source.get(..start)),
            self.related,
            self.run,
        )
    }

    fn edit(&self) -> Option<ArgparseEdit> {
        let source = self.owner_source?;
        // Most edited files parse no arguments; answer those without a parse.
        if !source.contains("ArgumentParser") {
            return None;
        }
        argparse_edit(self.owner, source, self.line, self.old_line_text?)
    }
}

/// Where a closing `if __name__ == "__main__":` block of `source` starts.
fn script_guard_start(file: &std::path::Path, source: &str) -> Option<usize> {
    let ast::Mod::Module(module) = parse_module_result(file, source).ok()? else {
        return None;
    };
    match module.body.last()? {
        Stmt::If(guard) if guard.orelse.is_empty() => {
            let test = guard.test.as_ref();
            let Expr::Compare(compare) = test else {
                return None;
            };
            let is_guard = matches!(compare.left.as_ref(), Expr::Name(name) if name.id.as_str() == "__name__")
                && matches!(compare.ops.as_slice(), [ast::CmpOp::Eq])
                && matches!(compare.comparators.as_slice(), [main] if string(main).as_deref() == Some("__main__"));
            is_guard.then(|| usize::from(guard.range().start()))
        }
        _ => None,
    }
}

fn argparse_edit(
    owner: &PythonOwner,
    source: &str,
    line: usize,
    old_line_text: &str,
) -> Option<ArgparseEdit> {
    let parsed = |source: &str| match parse_module_result(&owner.file, source) {
        Ok(ast::Mod::Module(module)) => Some(module),
        _ => None,
    };
    let module = parsed(source)?;
    let old_source = with_line(source, line, old_line_text)?;
    let old_module = parsed(&old_source)?;
    let function = function_at(&module.body, source, owner)?;
    let facts = ModuleBindingFacts::of(source, &module.body);
    let (parser, call) = parser_call_at(&function.body, source, line)?;
    let old_function = function_at(&old_module.body, &old_source, owner)?;
    let (old_parser, old_call) = parser_call_at(&old_function.body, &old_source, line)?;
    let method = method_name(call)?;
    let text =
        source.get(usize::from(function.range.start())..usize::from(function.range.end()))?;
    if parser != old_parser
        || method_name(old_call)? != method
        || !is_plain_parser(function, &facts, text, parser)
    {
        return None;
    }
    if method == "error" {
        let ([new], [old], [], []) = (
            call.args.as_slice(),
            old_call.args.as_slice(),
            call.keywords.as_slice(),
            old_call.keywords.as_slice(),
        ) else {
            return None;
        };
        let (new, old) = (string(new)?, string(old)?);
        return (new != old).then(|| ArgparseEdit::ErrorText {
            call: format!("{parser}.error(...)"),
            new,
        });
    }
    if method != "add_argument" {
        return None;
    }
    let (old, new) = changed_default(old_call, &old_source, call, source)?;
    let flags = overridable_flags(call)?;
    let argv = parsed_parameter(function, text, parser)?;
    // Another option may take every later argument as its own.
    if text.contains("REMAINDER") || text.contains("\"...\"") || text.contains("'...'") {
        return None;
    }
    Some(ArgparseEdit::Default {
        argv,
        flags,
        old,
        new,
    })
}

/// `source` with its one-based `line` replaced.
fn with_line(source: &str, line: usize, text: &str) -> Option<String> {
    let mut lines: Vec<&str> = source.split('\n').collect();
    *lines.get_mut(line.checked_sub(1)?)? = text.trim_end_matches(['\r', '\n']);
    Some(lines.join("\n"))
}

fn line_of(source: &str, offset: usize) -> usize {
    source
        .get(..offset)
        .map_or(0, |before| before.matches('\n').count() + 1)
}

/// The top-level function `owner` names, when the file defines it once.
fn function_at<'a>(
    body: &'a [Stmt],
    source: &str,
    owner: &PythonOwner,
) -> Option<&'a ast::StmtFunctionDef> {
    let mut found = body.iter().filter_map(|stmt| match stmt {
        Stmt::FunctionDef(function)
            if function.name.as_str() == owner.qualified_name
                && function.decorator_list.is_empty() =>
        {
            Some(function)
        }
        _ => None,
    });
    let function = found.next()?;
    let start = line_of(source, usize::from(function.range.start()));
    (found.next().is_none() && start == owner.start_line).then_some(function)
}

/// The `<name>.<method>(...)` statement that covers `line`, at any depth of
/// the `if` blocks of `body`.
fn parser_call_at<'a>(
    body: &'a [Stmt],
    source: &str,
    line: usize,
) -> Option<(&'a str, &'a ast::ExprCall)> {
    let stmt = body.iter().find(|stmt| {
        let range = stmt.range();
        (line_of(source, usize::from(range.start()))..=line_of(source, usize::from(range.end())))
            .contains(&line)
    })?;
    match stmt {
        Stmt::Expr(statement) => {
            let Expr::Call(call) = statement.value.as_ref() else {
                return None;
            };
            let Expr::Attribute(method) = call.func.as_ref() else {
                return None;
            };
            match method.value.as_ref() {
                Expr::Name(name) => Some((name.id.as_str(), call)),
                _ => None,
            }
        }
        Stmt::If(branch) => parser_call_at(&branch.body, source, line)
            .or_else(|| parser_call_at(&branch.orelse, source, line)),
        _ => None,
    }
}

fn method_name(call: &ast::ExprCall) -> Option<&str> {
    match call.func.as_ref() {
        Expr::Attribute(method) => Some(method.attr.as_str()),
        _ => None,
    }
}

/// Whether `parser` is a local bound once, by a statement of the function's
/// own body, to a standard `ArgumentParser` that nothing else holds.
fn is_plain_parser(
    function: &ast::StmtFunctionDef,
    facts: &ModuleBindingFacts,
    text: &str,
    parser: &str,
) -> bool {
    let built = function.body.iter().any(|stmt| {
        let Stmt::Assign(assign) = stmt else {
            return false;
        };
        let ([Expr::Name(target)], Expr::Call(call)) =
            (assign.targets.as_slice(), assign.value.as_ref())
        else {
            return false;
        };
        let class = expr_full_name(&call.func);
        let standard = match class.as_deref() {
            Some("argparse.ArgumentParser") => facts.bound_once("argparse"),
            Some("ArgumentParser") => facts.bound_once("ArgumentParser"),
            _ => false,
        };
        target.id.as_str() == parser
            && standard
            && call.args.len() <= 1
            && call.keywords.iter().all(|keyword| {
                keyword.arg.as_deref().is_some_and(|name| {
                    matches!(
                        name,
                        "prog" | "usage" | "description" | "epilog" | "formatter_class"
                    )
                })
            })
    });
    let calls: usize = PARSER_CALLS
        .iter()
        .map(|method| code_mention_count(text, &format!("{parser}.{method}(")))
        .sum();
    built
        && !facts.may_assign_attribute("ArgumentParser")
        && PARSER_CALLS
            .iter()
            .all(|method| !facts.may_assign_attribute(method))
        && code_mention_count(text, parser) == calls + 1
}

/// The two spellings of `default=` when nothing else in the call differs.
fn changed_default(
    old: &ast::ExprCall,
    old_source: &str,
    new: &ast::ExprCall,
    new_source: &str,
) -> Option<(String, String)> {
    fn parts<'a>(call: &ast::ExprCall, source: &'a str) -> Option<Vec<(Option<String>, &'a str)>> {
        let text = |expression: &Expr| {
            let range = expression.range();
            source.get(usize::from(range.start())..usize::from(range.end()))
        };
        call.args
            .iter()
            .map(|argument| Some((None, text(argument)?)))
            .chain(call.keywords.iter().map(|keyword| {
                Some((
                    Some(keyword.arg.as_ref()?.to_string()),
                    text(&keyword.value)?,
                ))
            }))
            .collect()
    }
    let (old, new) = (parts(old, old_source)?, parts(new, new_source)?);
    if old.len() != new.len() {
        return None;
    }
    let mut changed = old.iter().zip(&new).filter(|(old, new)| old != new);
    let ((old_name, old_value), (new_name, new_value)) = changed.next()?;
    (changed.next().is_none()
        && old_name.as_deref() == Some("default")
        && new_name.as_deref() == Some("default"))
    .then(|| (old_value.to_string(), new_value.to_string()))
}

/// The spellings of an option whose given value replaces its default. An
/// appending or counting action starts from the default instead.
fn overridable_flags(call: &ast::ExprCall) -> Option<Vec<String>> {
    let replaces = call
        .keywords
        .iter()
        .all(|keyword| match keyword.arg.as_deref() {
            Some("action") => string(&keyword.value).is_some_and(|action| {
                matches!(
                    action.as_str(),
                    "store" | "store_true" | "store_false" | "store_const"
                )
            }),
            Some(_) => true,
            None => false,
        });
    let flags: Vec<String> = call.args.iter().map(string).collect::<Option<_>>()?;
    (replaces && !flags.is_empty() && flags.iter().all(|flag| flag.starts_with('-')))
        .then_some(flags)
}

/// The parameter the one `parse_args` call reads, used for nothing else.
fn parsed_parameter(function: &ast::StmtFunctionDef, text: &str, parser: &str) -> Option<String> {
    let parses = code_mention_count(text, &format!("{parser}.parse_args("))
        + code_mention_count(text, &format!("{parser}.parse_known_args("));
    if parses != 1 {
        return None;
    }
    function
        .args
        .posonlyargs
        .iter()
        .chain(&function.args.args)
        .map(|argument| argument.def.arg.to_string())
        .find(|name| {
            code_mention_count(text, name) == 2
                && ["parse_args", "parse_known_args"].iter().any(|method| {
                    code_mention_count(text, &format!("{parser}.{method}({name})")) == 1
                })
        })
}

#[cfg(test)]
mod tests;
