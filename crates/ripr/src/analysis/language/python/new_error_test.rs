//! A changed `raise` that no test checks is repaired by a new test, not by
//! editing one of the tests that check what the function returns (#22006).
//!
//! The finding already names the check (`raises TypeError matching "..."`) and
//! a related test that calls the function. That test takes a path that does
//! not raise, so the repair it can carry is a second test beside it. This pass
//! runs after classification and only rewrites the repair placement: the
//! action, the verify command (the whole file, so it runs the new test) and
//! the next step. It never changes a class, a stage or a related row.
//!
//! The gap ledger offers a guided repair for a finding this pass marks, so
//! every condition is there to keep two promises:
//!
//! - *The named check would close the finding.* The message is plain text that
//!   a `match=` pattern finds as written, the class shows that message to a
//!   caller, and the check fails on the code before the edit
//!   ([`fails_before_the_edit`]).
//! - *No test ripr can read checks the raise yet.* Every use of the function,
//!   and of whatever calls it, is a plain call that nothing catches, in code
//!   that names no exception check ([`readers`]), and no test file holds the
//!   message.
//!
//! Every shape that cannot be read keeps the earlier placement.

pub(super) mod readers;
#[cfg(test)]
mod tests;

use super::exception_variant::{
    CONSTRUCTOR_CHECKED_EXCEPTIONS, builtin_chain, deferred_body, inert_raise_argument,
    raised_type_name,
};
use super::module_constants::{mentions_identifier, visit_statements};
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, is_test_file, line_for_range_end, line_for_range_start};
use super::{PythonFramework, PythonOwner, PythonTest, normalized_path};
use crate::analysis::diff::ChangedFile;
use crate::analysis::language::python::rustpython_substrate::{Mode, Tok, lexer::lex};
use crate::domain::{ExposureClass, Finding, PYTHON_NEW_TEST_BESIDE, ProbeFamily};
pub(super) use readers::UnnamedUses;
use readers::{Target, exception_check_may_exist, is_test_source};
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::path::{Path, PathBuf};

const ACTION: &str = "suggested_repair_action: ";
const TEST_FILE: &str = "suggested_test_file: ";
const TEST_NAME: &str = "suggested_test_name: ";
const TEST_LINE: &str = "suggested_test_line: ";
const TEST_NODE: &str = "suggested_test_node_id: ";
const QUALIFIED_NAME: &str = "suggested_test_qualified_name: ";
const VERIFY: &str = "suggested_verify_command: ";
const REASON: &str = "suggested_test_location_reason: ";

/// Shorter text could sit in many messages.
const SHORTEST_MESSAGE: usize = 4;

/// What the changed line and the workspace say, as the diff run holds them.
pub(super) struct ChangedRaise<'a> {
    pub(super) line: usize,
    pub(super) text: &'a str,
    pub(super) old_text: Option<&'a str>,
    pub(super) changed: &'a [ChangedFile],
    pub(super) owner: &'a PythonOwner,
    pub(super) tests: &'a [PythonTest],
    pub(super) sources: &'a HashMap<PathBuf, String>,
    pub(super) root: &'a Path,
    /// Read once for every finding of the run.
    pub(super) unnamed_uses: &'a UnnamedUses,
    /// A walk or read limit left workspace files unread.
    pub(super) workspace_incomplete: bool,
}

/// Turn the placement of a finding on a changed `raise` into a new test beside
/// the suggested one, when the module's conditions hold.
pub(super) fn place_beside_related_test(finding: &mut Finding, raise: &ChangedRaise<'_>) {
    let Some(placement) = placement(finding, raise) else {
        return;
    };
    finding
        .evidence
        .retain(|line| !line.starts_with(TEST_NODE) && !line.starts_with(QUALIFIED_NAME));
    for line in &mut finding.evidence {
        if line.starts_with(ACTION) {
            *line = format!("{ACTION}add_new_test");
        } else if line.starts_with(VERIFY) {
            *line = format!("{VERIFY}{}", placement.verify);
        } else if line.starts_with(REASON) {
            *line = format!("{REASON}add a new test: no related test checks an exception");
        }
    }
    for line in &mut finding.missing {
        *line = line.replace(
            "add or strengthen a focused assertion",
            "add a test with a focused assertion",
        );
    }
    finding
        .evidence
        .push(format!("{PYTHON_NEW_TEST_BESIDE}{}", placement.beside));
    finding.recommended_next_step = Some(format!(
        "Python preview: no test ripr found checks an exception from `{}`; add a new test beside `{}` that calls it so that it raises, with an exception assertion for the missing check `{}`.",
        raise.owner.name, placement.beside, placement.missing
    ));
}

struct Placement {
    beside: String,
    verify: String,
    missing: String,
}

fn placement(finding: &Finding, raise: &ChangedRaise<'_>) -> Option<Placement> {
    if finding.class != ExposureClass::WeaklyExposed
        || finding.probe.family != ProbeFamily::ErrorPath
        || finding.static_limit_kind.is_some()
        || raise.workspace_incomplete
    {
        return None;
    }
    let fact = |prefix: &str| {
        let mut values = finding
            .evidence
            .iter()
            .filter_map(|line| line.strip_prefix(prefix));
        let value = values.next()?;
        (values.next().is_none() && !value.is_empty()).then_some(value)
    };
    // Two tests of one name in the file: `beside` would not say which.
    if fact(ACTION)? != "strengthen_existing_test" || fact(TEST_LINE).is_some() {
        return None;
    }
    let file = fact(TEST_FILE)?;
    let name = fact(TEST_NAME)?;
    let verify = fact(VERIFY)?.strip_suffix(
        fact(TEST_NODE)?
            .strip_prefix(file)
            .filter(|node| node.starts_with("::"))?,
    )?;
    // A path the shell form had to quote ends in a quote mark instead.
    if !verify.ends_with(file) {
        return None;
    }
    let mut beside = raise
        .tests
        .iter()
        .filter(|test| test.name == name && normalized_path(&test.file) == file);
    let test = beside.next()?;
    // A direct call shows how the function is imported and built there.
    if beside.next().is_some()
        || !matches!(test.framework, PythonFramework::Pytest)
        || test.doctest_example
        || test.collected_from.is_some()
        || !mentions_identifier(&test.body_text, &raise.owner.name)
    {
        return None;
    }
    let [missing, ..] = finding.activation.missing_discriminators.as_slice() else {
        return None;
    };
    let (class, message) = named_check(&missing.value)?;
    if raised_type_name(raise.text)? != class {
        return None;
    }
    let source = raise.sources.get(&raise.owner.file)?;
    if !raise_leaves_the_function(raise, source)
        || !shows_its_message(class, raise.sources)
        || !names_the_same_class(class, raise.owner, source)
        || !fails_before_the_edit(raise, source, class, message)
        || raise.sources.iter().any(|(file, source)| {
            (is_test_file(file) || file.ends_with("conftest.py"))
                && occurrences(source, message) > 0
        })
        || exception_check_may_exist(
            &Target {
                file: &raise.owner.file,
                name: &raise.owner.name,
                line: raise.owner.start_line,
            },
            raise.root,
            raise.sources,
            raise.unnamed_uses,
        )
    {
        return None;
    }
    Some(Placement {
        beside: name.to_string(),
        verify: verify.to_string(),
        missing: missing.value.clone(),
    })
}

/// The class and message of `raises E matching "text"`, when `text` is one
/// plain string literal that a regular expression matches as written.
fn named_check(missing: &str) -> Option<(&str, &str)> {
    let (class, literal) = missing.strip_prefix("raises ")?.split_once(" matching ")?;
    let quote = literal
        .chars()
        .next()
        .filter(|ch| matches!(ch, '"' | '\''))?;
    let message = literal.strip_prefix(quote)?.strip_suffix(quote)?;
    let plain = !message.contains([
        '"', '\'', '\\', '^', '$', '*', '+', '?', '{', '}', '[', ']', '|', '(', ')',
    ]) && message.chars().all(|ch| ch.escape_debug().count() == 1);
    // Two leading dots match before almost every text, also the message's own.
    let plain = plain && !message.starts_with("..");
    (plain && message.trim() == message && message.chars().count() >= SHORTEST_MESSAGE)
        .then_some((class, message))
}

/// Whether the changed line is a `raise` that ends a call of the function: a
/// function of the module (a library may call a method without a name in the
/// workspace, as `print(..., file=)` calls `write`), defined once, no wrapper
/// that could change what leaves it, and no `try` body, `with` or
/// `finally` around the raise that could stop it.
fn raise_leaves_the_function(raise: &ChangedRaise<'_>, source: &str) -> bool {
    let owner = raise.owner;
    if owner.name.starts_with("__")
        || owner.qualified_name != owner.name
        || !owner.decorators.is_empty()
    {
        return false;
    }
    let Ok(Mod::Module(module)) = parse_module_result(&owner.file, source) else {
        return false;
    };
    let text = SourceText::new(source);
    let mut named = module.body.iter().filter_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == owner.name => Some(function),
        _ => None,
    });
    let (Some(function), None) = (named.next(), named.next()) else {
        return false;
    };
    line_for_range_start(&text, function.range) == owner.start_line
        && !bound_again(&module.body, &owner.name)
        && !deferred_body(&function.body)
        && !ends_in_a_call(&function.body, &text, raise)
        && raise_is_open(&function.body, &text, raise.line, &mut Vec::new()) == Some(true)
}

/// The line of the text that gives the changed `raise` its `message`. The
/// check names the first quoted text on the line, which may also stand in a
/// comment, in a `%` format or in a lookup of the text. The raise holds the
/// text itself, or names a local that the statement just before it sets.
fn message_line(file: &Path, source: &str, raise_line: usize, message: &str) -> Option<usize> {
    let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
        return None;
    };
    let text = SourceText::new(source);
    let mut line = None;
    let mut before: Option<ast::StmtAssign> = None;
    visit_statements(&module.body, &mut |stmt| {
        if let Stmt::Raise(node) = stmt
            && line_for_range_start(&text, node.range) == raise_line
            && let Some(Expr::Call(call)) = node.exc.as_deref()
        {
            let set = before
                .as_ref()
                .filter(|assign| runs_just_before(source, bytes(*assign), bytes(node)));
            let shown = call.args.iter().find_map(|argument| match argument {
                Expr::Name(name) => set
                    .filter(|assign| local_set(assign) == Some(name.id.as_str()))
                    .map(|assign| assign.value.as_ref())
                    .filter(|value| gives_text(value, message)),
                _ => Some(argument).filter(|argument| gives_text(argument, message)),
            });
            line = shown.map(|shown| line_for_range_start(&text, shown.range()));
        }
        before = match stmt {
            Stmt::Assign(assign) if is_text(&assign.value) => Some(assign.clone()),
            _ => None,
        };
    });
    line
}

/// The one name an assignment sets.
fn local_set(assign: &ast::StmtAssign) -> Option<&str> {
    match assign.targets.as_slice() {
        [Expr::Name(name)] => Some(name.id.as_str()),
        _ => None,
    }
}

/// A text that is there without running code: `f"{h.name}"` may fail first.
fn is_text(expr: &Expr) -> bool {
    match expr {
        Expr::JoinedStr(_) => inert_raise_argument(expr),
        _ => is_text_with(expr, ""),
    }
}

fn bytes(node: &impl Ranged) -> Range<usize> {
    let range = node.range();
    range.start().to_usize()..range.end().to_usize()
}

/// Whether the statement at `first` and the one at `then` start lines of the
/// same block with no other code in between, so they run one after the other.
fn runs_just_before(source: &str, first: Range<usize>, then: Range<usize>) -> bool {
    let mut rest = source.get(first.end..).unwrap_or_default().trim_start();
    while rest.starts_with('#') {
        rest = rest
            .split_once('\n')
            .map_or("", |(_, next)| next)
            .trim_start();
    }
    source.len() - rest.len() == then.start
        && indentation(source, first.start)
            .is_some_and(|indent| indentation(source, then.start) == Some(indent))
}

/// The white space before the statement at `start`, when it starts its line.
fn indentation(source: &str, start: usize) -> Option<&str> {
    let line = source.get(..start)?.rsplit('\n').next()?;
    line.trim_start().is_empty().then_some(line)
}

fn gives_text(expr: &Expr, message: &str) -> bool {
    match expr {
        Expr::JoinedStr(joined) => joined.values.iter().any(|part| is_text_with(part, message)),
        _ => is_text_with(expr, message),
    }
}

fn is_text_with(expr: &Expr, message: &str) -> bool {
    matches!(expr, Expr::Constant(constant)
        if matches!(&constant.value, Constant::Str(text) if text.contains(message)))
}

/// Whether the module binds `name` in another way than one `def`: an import
/// (a compiled twin), an assignment or a `del`.
pub(super) fn bound_again(module: &[Stmt], name: &str) -> bool {
    let mut definitions = 0;
    let mut again = false;
    visit_statements(module, &mut |stmt| match stmt {
        Stmt::FunctionDef(function) => definitions += usize::from(function.name.as_str() == name),
        Stmt::ClassDef(class) => again |= class.name.as_str() == name,
        Stmt::Import(import) => again |= imports_name(&import.names, name),
        Stmt::ImportFrom(import) => again |= imports_name(&import.names, name),
        Stmt::Delete(delete) => again |= delete.targets.iter().any(|target| is_name(target, name)),
        Stmt::Assign(assign) => {
            again |= assign.targets.iter().any(|target| is_name(target, name));
        }
        Stmt::AnnAssign(assign) => again |= is_name(&assign.target, name),
        _ => {}
    });
    again || definitions != 1
}

fn imports_name(names: &[ast::Alias], name: &str) -> bool {
    names.iter().any(|alias| {
        alias.name.as_str() == "*" || alias.asname.as_ref().unwrap_or(&alias.name).as_str() == name
    })
}

fn is_name(expr: &Expr, name: &str) -> bool {
    matches!(expr, Expr::Name(found) if found.id.as_str() == name)
}

/// Whether a statement before the raise calls something that may never return
/// (`sys.exit(2)`, `parser.error(..)`, a workspace function typed `NoReturn`).
fn ends_in_a_call(body: &[Stmt], source: &SourceText<'_>, raise: &ChangedRaise<'_>) -> bool {
    let mut ends = false;
    visit_statements(body, &mut |stmt| {
        let Stmt::Expr(statement) = stmt else {
            return;
        };
        let Expr::Call(call) = statement.value.as_ref() else {
            return;
        };
        let called = match call.func.as_ref() {
            Expr::Name(name) => name.id.as_str(),
            Expr::Attribute(attribute) => attribute.attr.as_str(),
            _ => return,
        };
        if line_for_range_start(source, stmt.range()) < raise.line {
            ends |= matches!(
                called,
                "exit" | "_exit" | "quit" | "abort" | "fail" | "error"
            ) || raise.sources.values().any(|text| {
                text.contains(&format!("def {called}("))
                    && (text.contains("NoReturn") || text.contains("Never"))
            });
        }
    });
    ends
}

/// `Some(true)` when the statement of `body` holding `line` is a `raise` that
/// only branches, loops and `except` clauses enclose, and nothing before it
/// always leaves. `left` holds the tests whose branch already left.
fn raise_is_open(
    body: &[Stmt],
    source: &SourceText<'_>,
    line: usize,
    left: &mut Vec<String>,
) -> Option<bool> {
    let holds = |stmt: &Stmt| {
        (line_for_range_start(source, stmt.range())..=line_for_range_end(source, stmt.range()))
            .contains(&line)
    };
    let shape = |test: &Expr| {
        source_text(source, test)
            .split_whitespace()
            .collect::<String>()
    };
    let index = body.iter().position(holds)?;
    if body[..index]
        .iter()
        .any(|stmt| always_leaves(stmt) || matches!(stmt, Stmt::Assert(_)))
    {
        return Some(false);
    }
    for stmt in &body[..index] {
        if let Stmt::If(node) = stmt
            && leaves(&node.body)
        {
            left.push(shape(&node.test));
        }
    }
    let blocks: Vec<&[Stmt]> = match &body[index] {
        Stmt::Raise(_) => return Some(true),
        Stmt::If(node) => {
            // `if False:`, or a test that already left when it held.
            let test = shape(&node.test);
            let in_body = node.body.iter().any(holds);
            // A raise only another Python or platform reaches.
            if ["sys.", "platform", "os.name"]
                .iter()
                .any(|word| test.contains(word))
            {
                return Some(false);
            }
            if in_body
                && (left.contains(&test)
                    || matches!(node.test.as_ref(), Expr::Constant(_))
                    || test.ends_with("TYPE_CHECKING"))
            {
                return Some(false);
            }
            if !in_body {
                left.push(test);
            }
            vec![&node.body, &node.orelse]
        }
        Stmt::For(node) => vec![&node.body, &node.orelse],
        Stmt::While(node) => vec![&node.body, &node.orelse],
        Stmt::Match(node) => node.cases.iter().map(|case| case.body.as_slice()).collect(),
        Stmt::Try(node) if node.finalbody.is_empty() => node
            .handlers
            .iter()
            .map(|ast::ExceptHandler::ExceptHandler(handler)| handler.body.as_slice())
            .chain([node.orelse.as_slice()])
            .collect(),
        _ => return Some(false),
    };
    blocks
        .into_iter()
        .find_map(|block| raise_is_open(block, source, line, left))
        .or(Some(false))
}

fn source_text(source: &SourceText<'_>, expr: &Expr) -> String {
    source.slice(expr.range())
}

fn leaves(body: &[Stmt]) -> bool {
    body.iter().any(always_leaves)
}

/// Whether nothing after `stmt` in its block can run. A `try`, a `match` or an
/// endless loop that may leave counts as one that does.
pub(super) fn always_leaves(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Return(_) | Stmt::Raise(_) | Stmt::Continue(_) | Stmt::Break(_) => true,
        Stmt::If(node) => leaves(&node.body) && leaves(&node.orelse),
        Stmt::With(node) => leaves(&node.body),
        Stmt::Match(node) => node.cases.iter().all(|case| leaves(&case.body)),
        Stmt::Try(node) => leaves(&node.body) || leaves(&node.orelse) || leaves(&node.finalbody),
        Stmt::While(node) => matches!(node.test.as_ref(), Expr::Constant(_)),
        _ => false,
    }
}

/// Whether `str()` of a `class` instance is the text it was built with: an
/// untouched builtin, or a workspace class that adds no method to one.
fn shows_its_message(class: &str, sources: &HashMap<PathBuf, String>) -> bool {
    let mut name = class.to_string();
    for _ in 0..5 {
        let mut definitions = Vec::new();
        for (file, source) in sources {
            if !mentions_identifier(source, &name) {
                continue;
            }
            if binds_name(source, &name) || source.contains(&format!("{name}.__")) {
                return false;
            }
            if !source.contains(&format!("class {name}")) {
                continue;
            }
            let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
                return false;
            };
            definitions.extend(module.body.into_iter().filter_map(|stmt| match stmt {
                Stmt::ClassDef(class) if class.name.as_str() == name => Some(class),
                _ => None,
            }));
        }
        let Some(definition) = definitions.pop() else {
            return builtin_chain(&name).is_some_and(|chain| {
                !chain
                    .iter()
                    .any(|ancestor| CONSTRUCTOR_CHECKED_EXCEPTIONS.contains(ancestor))
            });
        };
        let plain = definition.decorator_list.is_empty()
            && definition.keywords.is_empty()
            && definition.body.iter().all(|stmt| {
                matches!(stmt, Stmt::Pass(_))
                    || matches!(stmt, Stmt::Expr(text) if matches!(text.value.as_ref(), Expr::Constant(_)))
            });
        let [Expr::Name(base)] = definition.bases.as_slice() else {
            return false;
        };
        if !plain || !definitions.is_empty() {
            return false;
        }
        name = base.id.to_string();
    }
    false
}

/// Whether a line of `source` can give `name` another meaning by assignment
/// or by an import under another name.
fn binds_name(source: &str, name: &str) -> bool {
    source.lines().any(|line| {
        let line = line.trim();
        line.strip_prefix(name).is_some_and(|rest| {
            let rest = rest.trim_start();
            (rest.starts_with('=') && !rest.starts_with("==")) || rest.starts_with(':')
        }) || line.contains(&format!(" as {name}"))
            || line.contains(&format!("{name} as "))
                && (line.starts_with("from ") || line.starts_with("import "))
    })
}

/// Whether `class` in the function is the class the workspace scan read: no
/// parameter shadows it, and a builtin's name is not imported from elsewhere.
fn names_the_same_class(class: &str, owner: &PythonOwner, source: &str) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(&owner.file, source) else {
        return false;
    };
    let builtin = builtin_chain(class).is_some();
    let mut same = true;
    visit_statements(&module.body, &mut |stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == owner.name => {
            let args = &function.args;
            same &= !args
                .posonlyargs
                .iter()
                .chain(&args.args)
                .chain(&args.kwonlyargs)
                .map(|arg| &arg.def)
                .chain(args.vararg.as_deref())
                .chain(args.kwarg.as_deref())
                .any(|arg| arg.arg.as_str() == class);
        }
        Stmt::Import(import) => same &= !builtin || !imports_name(&import.names, class),
        Stmt::ImportFrom(import) => {
            same &= !builtin
                || import
                    .names
                    .iter()
                    .all(|alias| alias.asname.as_ref().unwrap_or(&alias.name).as_str() != class);
        }
        _ => {}
    });
    same
}

/// Whether a test that expects `class` with `message` fails on the code before
/// the edit, for an input that now reaches the raise. The edit left the way to
/// the raise alone, so the same input reached the old one. The message may
/// stand only in this raise, so no other input shows it.
fn fails_before_the_edit(
    raise: &ChangedRaise<'_>,
    source: &str,
    class: &str,
    message: &str,
) -> bool {
    let removed_text: String = raise
        .changed
        .iter()
        .flat_map(|file| &file.removed_lines)
        .map(|line| format!("{}\n", line.text))
        .collect();
    let removed = occurrences(&removed_text, message);
    let everywhere: usize = raise
        .sources
        .values()
        .map(|source| occurrences(source, message))
        .sum();
    let Some(line) = message_line(&raise.owner.file, source, raise.line, message) else {
        return false;
    };
    let here = (raise.owner.file.as_path(), line);
    if occurrences(&owner_text(raise.owner, source), message) != 1
        || everywhere != 1
        || raise
            .unnamed_uses
            .another_text(raise.sources, here, message, |text| {
                occurrences(text, message) > 0
            })
    {
        return false;
    }
    let Some(old_text) = raise.old_text else {
        return false;
    };
    if !only_the_raise_changed(raise, source, old_text) {
        return false;
    }
    let Some(old_class) = raised_type_name(old_text) else {
        return false;
    };
    // The old exception is a builtin that shows only what the line holds.
    if builtin_chain(&old_class).is_none()
        || !shows_its_message(&old_class, raise.sources)
        || !names_the_same_class(&old_class, raise.owner, source)
        || removed != occurrences(old_text, message)
    {
        return false;
    }
    let covered = builtin_chain(&old_class).is_some_and(|chain| chain.contains(&class));
    !covered
        || removed == 0
            && literal_arguments(old_text)
                .is_some_and(|shown| shown.iter().all(|text| occurrences(text, message) == 0))
}

/// Whether the edit to production Python is this function's raises alone, and
/// an import they need: with those raises left out, the old file and the new
/// one are the same. So an input that reaches the raise now reached the old
/// one. Any other change may send inputs to it that met something else before:
/// Python's own error, or a helper's, with the same message.
fn only_the_raise_changed(raise: &ChangedRaise<'_>, source: &str, old_text: &str) -> bool {
    let file = &raise.owner.file;
    let another_file = raise.changed.iter().any(|changed| {
        changed.path != *file
            && changed.path.extension().is_some_and(|kind| kind == "py")
            && !is_test_source(&changed.path)
            && !raise
                .sources
                .get(&changed.path)
                .is_some_and(|source| same_code(changed, source))
    });
    let mut own = raise.changed.iter().filter(|changed| changed.path == *file);
    let (false, Some(own), None) = (another_file, own.next(), own.next()) else {
        return false;
    };
    let added: BTreeSet<usize> = own.added_lines.iter().map(|line| line.line).collect();
    let source: String = source.lines().flat_map(|line| [line, "\n"]).collect();
    let before = source_before(own, &added, &source);
    let (Some(new), Some(old)) = (
        Outline::read(file, &source, &raise.owner.name, &added),
        Outline::read(file, &before, &raise.owner.name, &BTreeSet::new()),
    ) else {
        return false;
    };
    let old_raise = new
        .raises
        .iter()
        .position(|line| *line == raise.line)
        .and_then(|index| old.raises.get(index))
        .and_then(|line| before.lines().nth(line.saturating_sub(1)));
    new.code == old.code
        && new.locals == old.locals
        && old_raise.is_some_and(|line| line.trim() == old_text.trim())
}

/// Whether the edit changed only comments, blank lines and line ends.
fn same_code(changed: &ChangedFile, source: &str) -> bool {
    let added = changed.added_lines.iter().map(|line| line.line).collect();
    let before = source_before(changed, &added, source);
    let source: String = source.lines().flat_map(|line| [line, "\n"]).collect();
    let code = |source: &str| -> Option<Vec<Tok>> {
        lex(source, Mode::Module)
            .map(|token| token.ok().map(|(token, _)| token))
            .collect()
    };
    code(&source).is_some_and(|now| code(&before) == Some(now))
}

/// The file before the edit: each removed line at its old place, and the lines
/// that were not added around them.
fn source_before(changed: &ChangedFile, added: &BTreeSet<usize>, source: &str) -> String {
    let removed: HashMap<usize, &str> = changed
        .removed_lines
        .iter()
        .map(|line| (line.line, line.text.trim_end_matches('\r')))
        .collect();
    let mut kept = source
        .lines()
        .enumerate()
        .filter(|(index, _)| !added.contains(&(index + 1)))
        .map(|(_, line)| line);
    let mut before = String::new();
    for number in 1.. {
        let Some(line) = removed.get(&number).copied().or_else(|| kept.next()) else {
            break;
        };
        before.push_str(line);
        before.push('\n');
    }
    before
}

/// The code of a file, token by token, with one mark for each `raise` that
/// leaves the function. The text that the statement just before the raise puts
/// in a local belongs to the raise: nothing reads the local after that.
struct Outline {
    /// `None` is a mark. Comments and blank lines are no tokens.
    code: Vec<Option<Tok>>,
    /// The line of each marked raise.
    raises: Vec<usize>,
    /// The names set in the marks. A name that is set only there in one
    /// version may mean a name of the module in the other.
    locals: BTreeSet<String>,
}

impl Outline {
    /// Module imports that stand on `added` lines alone are left out.
    fn read(file: &Path, source: &str, function: &str, added: &BTreeSet<usize>) -> Option<Self> {
        let Ok(Mod::Module(module)) = parse_module_result(file, source) else {
            return None;
        };
        let body = module.body.iter().find_map(|stmt| match stmt {
            Stmt::FunctionDef(node) if node.name.as_str() == function => Some(&node.body),
            _ => None,
        })?;
        let text = SourceText::new(source);
        let mut outer = BTreeSet::new();
        let mut texts: Vec<(Range<usize>, String)> = Vec::new();
        let mut marks: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        visit_statements(body, &mut |stmt| match stmt {
            Stmt::Global(node) => outer.extend(node.names.iter().map(ToString::to_string)),
            Stmt::Nonlocal(node) => outer.extend(node.names.iter().map(ToString::to_string)),
            Stmt::Assign(assign) if is_text(&assign.value) => {
                texts.extend(local_set(assign).map(|name| (bytes(assign), name.to_string())));
            }
            Stmt::Raise(node) => {
                let line = line_for_range_start(&text, node.range);
                let raised = bytes(node);
                if indentation(source, raised.start).is_some()
                    && raise_is_open(body, &text, line, &mut Vec::new()) == Some(true)
                {
                    marks.insert(raised.start, (raised.end, line));
                }
            }
            _ => {}
        });
        let mut locals = BTreeSet::new();
        for (set, name) in texts {
            let Some((&start, &(end, line))) = marks.range(set.end..).next() else {
                continue;
            };
            if !outer.contains(&name) && runs_just_before(source, set.clone(), start..end) {
                marks.remove(&start);
                marks.insert(set.start, (end, line));
                locals.insert(name);
            }
        }
        let mut imports: BTreeMap<usize, usize> = BTreeMap::new();
        for stmt in &module.body {
            let range = stmt.range();
            if matches!(stmt, Stmt::Import(_) | Stmt::ImportFrom(_))
                && (line_for_range_start(&text, range)..=line_for_range_end(&text, range))
                    .all(|line| added.contains(&line))
            {
                let range = bytes(stmt);
                imports.insert(range.start, range.end);
            }
        }
        let mut code = Vec::new();
        let mut left_out = 0;
        let mut import_ended = false;
        for token in lex(source, Mode::Module) {
            let (token, range) = token.ok()?;
            let start = range.start().to_usize();
            // The end of the line goes with the import.
            if std::mem::take(&mut import_ended) && matches!(token, Tok::Newline) {
                continue;
            }
            if start < left_out {
                import_ended = imports.values().any(|end| *end == range.end().to_usize());
                continue;
            }
            // An indent or a line end starts nothing itself.
            let layout = matches!(token, Tok::Indent | Tok::Dedent | Tok::Newline);
            if let Some(end) = imports.get(&start)
                && !layout
            {
                left_out = *end;
            } else if let Some((end, _)) = marks.get(&start)
                && !layout
            {
                left_out = *end;
                code.push(None);
            } else {
                code.push(Some(token));
            }
        }
        Some(Self {
            code,
            raises: marks.values().map(|(_, line)| *line).collect(),
            locals,
        })
    }
}

/// The text a one-line raise gives its exception, when every argument is a
/// literal. An escape in the source is read as the character it stands for.
fn literal_arguments(line: &str) -> Option<Vec<String>> {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<raise>"), line.trim()) else {
        return None;
    };
    let [Stmt::Raise(raise)] = module.body.as_slice() else {
        return None;
    };
    match raise.exc.as_deref()? {
        Expr::Name(_) => Some(Vec::new()),
        Expr::Call(call) => call
            .args
            .iter()
            .map(|argument| match argument {
                Expr::Constant(constant) => match &constant.value {
                    Constant::Str(text) => Some(text.clone()),
                    Constant::Int(number) => Some(number.to_string()),
                    _ => None,
                },
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

fn owner_text(owner: &PythonOwner, source: &str) -> String {
    source
        .lines()
        .skip(owner.start_line.saturating_sub(1))
        .take(owner.end_line.saturating_sub(owner.start_line) + 1)
        .map(|line| format!("{line}\n"))
        .collect()
}

/// How often `text` can show `message`. Quotes and white space are dropped
/// from both, so a message split over adjacent plain literals counts. A `.` in the
/// message stands for any character, as in a pattern, also for a dropped one.
fn occurrences(text: &str, message: &str) -> usize {
    let dropped = |ch: char| ch.is_whitespace() || matches!(ch, '"' | '\'' | '\\');
    let message: Vec<char> = message.chars().filter(|ch| !dropped(*ch)).collect();
    let Some(first) = message.first() else {
        return usize::MAX;
    };
    // Each kept character, and whether one was dropped before it.
    let mut kept: Vec<(char, bool)> = Vec::new();
    let mut gap = false;
    for ch in text.chars() {
        if dropped(ch) {
            gap = true;
        } else {
            kept.push((ch, gap));
            gap = false;
        }
    }
    let gap_before = |at: usize| kept.get(at).map_or(gap, |(_, gap)| *gap);
    let shows_at = |start: usize| {
        let mut ends = BTreeSet::from([start]);
        for wanted in &message {
            let mut next = BTreeSet::new();
            for at in ends {
                let found = kept.get(at).map(|(ch, _)| *ch);
                if found.is_some_and(|ch| *wanted == '.' || ch == *wanted) {
                    next.insert(at + 1);
                }
                if *wanted == '.' && gap_before(at) {
                    next.insert(at);
                }
            }
            ends = next;
        }
        !ends.is_empty()
    };
    kept.iter()
        .enumerate()
        .filter(|(at, (ch, _))| (*first == '.' || ch == first) && shows_at(*at))
        .count()
}
