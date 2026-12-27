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
//! - *No test checks the raise yet.* Nothing that names the function, or
//!   anything that leads to it by name, also names an exception check
//!   ([`exception_check_may_exist`]), and no test file holds the message.
//!
//! Every shape that cannot be read keeps the earlier placement.

use super::exception_variant::{
    CONSTRUCTOR_CHECKED_EXCEPTIONS, builtin_chain, deferred_body, raised_type_name,
};
use super::module_constants::mentions_identifier;
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, is_test_file, line_for_range_end, line_for_range_start};
use super::{PythonFramework, PythonOwner, PythonTest, normalized_path};
use crate::analysis::diff::ChangedFile;
use crate::domain::{ExposureClass, Finding, PYTHON_NEW_TEST_BESIDE, ProbeFamily};
use rustpython_parser::ast::{self, Constant, Expr, Mod, Ranged, Stmt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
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

/// How many names that lead to the function are followed before the search for
/// an existing check gives up.
const MAX_LEADING_NAMES: usize = 200;

/// What the changed line and the workspace say, as the diff run holds them.
pub(super) struct ChangedRaise<'a> {
    pub(super) line: usize,
    pub(super) text: &'a str,
    pub(super) old_text: Option<&'a str>,
    pub(super) changed: &'a ChangedFile,
    pub(super) owner: &'a PythonOwner,
    pub(super) tests: &'a [PythonTest],
    pub(super) sources: &'a HashMap<PathBuf, String>,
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
        || !fails_before_the_edit(raise, source, class, message)
        || exception_check_may_exist(raise.owner, message, raise.sources)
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
    ]) && !message.chars().any(char::is_control);
    (plain && message.trim() == message && message.chars().count() >= SHORTEST_MESSAGE)
        .then_some((class, message))
}

/// Whether the changed line is a `raise` that ends a call of the function: a
/// plain function or a method of a top-level class, no wrapper that could
/// change what leaves it, and no `try` body, `with` or `finally` around the
/// raise that could stop it.
fn raise_leaves_the_function(raise: &ChangedRaise<'_>, source: &str) -> bool {
    let owner = raise.owner;
    if owner.name.starts_with("__")
        || !owner
            .decorators
            .iter()
            .all(|name| matches!(name.as_str(), "staticmethod" | "classmethod"))
    {
        return false;
    }
    let Ok(Mod::Module(module)) = parse_module_result(&owner.file, source) else {
        return false;
    };
    let text = SourceText::new(source);
    let function_in = |body: &[Stmt]| {
        body.iter().find_map(|stmt| match stmt {
            Stmt::FunctionDef(function)
                if function.name.as_str() == owner.name
                    && line_for_range_start(&text, function.range) == owner.start_line =>
            {
                Some(function.body.clone())
            }
            _ => None,
        })
    };
    let body = function_in(&module.body).or_else(|| {
        module.body.iter().find_map(|stmt| match stmt {
            Stmt::ClassDef(class) => function_in(&class.body),
            _ => None,
        })
    });
    body.is_some_and(|body| {
        !deferred_body(&body) && raise_is_open(&body, &text, raise.line) == Some(true)
    })
}

/// `Some(true)` when the statement of `body` holding `line` is a reachable
/// `raise` that only branches, loops and `except` clauses enclose.
fn raise_is_open(body: &[Stmt], source: &SourceText<'_>, line: usize) -> Option<bool> {
    let holds = |stmt: &Stmt| {
        (line_for_range_start(source, stmt.range())..=line_for_range_end(source, stmt.range()))
            .contains(&line)
    };
    let index = body.iter().position(holds)?;
    if body[..index].iter().any(|stmt| {
        matches!(
            stmt,
            Stmt::Return(_) | Stmt::Raise(_) | Stmt::Continue(_) | Stmt::Break(_)
        )
    }) {
        return Some(false);
    }
    let blocks: Vec<&[Stmt]> = match &body[index] {
        Stmt::Raise(_) => return Some(true),
        Stmt::If(node) => vec![&node.body, &node.orelse],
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
        .find_map(|block| raise_is_open(block, source, line))
        .or(Some(false))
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
            if binds_name(source, &name) {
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

/// Whether a test that expects `class` with `message` fails on the code before
/// the edit, for an input that now reaches the raise.
fn fails_before_the_edit(
    raise: &ChangedRaise<'_>,
    source: &str,
    class: &str,
    message: &str,
) -> bool {
    let owner_text = owner_text(raise.owner, source);
    if occurrences(&owner_text, message) != 1 {
        return false;
    }
    let removed: String = raise
        .changed
        .removed_lines
        .iter()
        .map(|line| format!("{}\n", line.text))
        .collect();
    let Some(old_text) = raise.old_text else {
        // An added raise. A message that existed anywhere before may be a
        // check that moved here.
        return occurrences(&removed, message) == 0
            && raise
                .sources
                .values()
                .map(|source| occurrences(source, message))
                .sum::<usize>()
                == 1;
    };
    let Some(old_class) = raised_type_name(old_text) else {
        return false;
    };
    // The old class is a builtin that the new one does not cover.
    let other_class = old_class != class
        && builtin_chain(&old_class).is_some_and(|chain| !chain.contains(&class))
        && !raise.sources.values().any(|source| {
            mentions_identifier(source, &old_class)
                && (binds_name(source, &old_class)
                    || source.contains(&format!("class {old_class}")))
        });
    other_class || (occurrences(&removed, message) == 0 && raises_literal_text(old_text))
}

/// Whether the one-line raise builds its exception from literals alone, so
/// the message it showed is on the line.
fn raises_literal_text(line: &str) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<raise>"), line.trim()) else {
        return false;
    };
    let [Stmt::Raise(raise)] = module.body.as_slice() else {
        return false;
    };
    match raise.exc.as_deref() {
        Some(Expr::Name(_)) => true,
        Some(Expr::Call(call)) => call.args.iter().all(|argument| {
            matches!(
                argument,
                Expr::Constant(constant) if matches!(constant.value, Constant::Str(_) | Constant::Int(_))
            )
        }),
        _ => false,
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
/// from both, so a message split over adjacent literals counts, and a `.` in
/// the message stands for any character, as in a pattern.
fn occurrences(text: &str, message: &str) -> usize {
    let squeeze = |text: &str| -> Vec<char> {
        text.chars()
            .filter(|ch| !ch.is_whitespace() && !matches!(ch, '"' | '\'' | '\\'))
            .collect()
    };
    let (text, message) = (squeeze(text), squeeze(message));
    if message.is_empty() {
        return usize::MAX;
    }
    text.windows(message.len())
        .filter(|window| {
            window
                .iter()
                .zip(&message)
                .all(|(found, wanted)| *wanted == '.' || found == wanted)
        })
        .count()
}

/// Whether some test may already check that a call of `owner` raises.
///
/// Read by name only, so it errs towards a check: starting from the function,
/// every definition that names a name on the list joins it. A check may exist
/// when such a definition, in a test file, names an exception check or, in
/// production code, handles exceptions. Text outside every definition is not
/// tied to one name: in a test file (a parameter table, a decorator) the whole
/// file counts, and in production code (a dispatch table) a check may exist.
fn exception_check_may_exist(
    owner: &PythonOwner,
    message: &str,
    sources: &HashMap<PathBuf, String>,
) -> bool {
    let test_files = || {
        sources
            .iter()
            .filter(|(file, _)| is_test_file(file) || file.ends_with("conftest.py"))
    };
    if test_files().any(|(_, source)| occurrences(source, message) > 0)
        || sources
            .get(&owner.file)
            .is_none_or(|source| owner_text(owner, source).contains("Traceback"))
    {
        return true;
    }
    let mut leading: BTreeSet<String> = BTreeSet::from([owner.name.clone()]);
    let mut frontier = vec![owner.name.clone()];
    let mut definitions: BTreeMap<&Path, Vec<Definition>> = BTreeMap::new();
    while let Some(name) = frontier.pop() {
        for (file, source) in sources {
            if !mentions_identifier(source, &name) {
                continue;
            }
            let test_file = is_test_file(file) || file.ends_with("conftest.py");
            for definition in definitions
                .entry(file.as_path())
                .or_insert_with(|| split_definitions(source))
                .iter()
            {
                if !definition.names(&name) {
                    continue;
                }
                let checked = match (&definition.name, test_file) {
                    (None, true) => names_exception_check(source),
                    (Some(_), true) => names_exception_check(&definition.text),
                    (Some(_), false) => handles_exceptions(&definition.text),
                    // A dispatch table or a wrapped copy: a test can reach the
                    // function without a name on the list.
                    (None, false) => true,
                };
                if checked {
                    return true;
                }
                if let Some(leads) = &definition.name
                    && leading.insert(leads.clone())
                {
                    frontier.push(leads.clone());
                }
            }
        }
        if leading.len() > MAX_LEADING_NAMES {
            return true;
        }
    }
    false
}

fn names_exception_check(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "raise",
        "except",
        "xfail",
        "exit_code",
        "returncode",
        "error",
        "stderr",
        "fail",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

fn handles_exceptions(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("except") || line.starts_with("finally")
    }) || mentions_identifier(text, "suppress")
}

struct Definition {
    /// `None` for the text outside every definition.
    name: Option<String>,
    /// The definition without its own `def` or `class` keyword and name.
    text: String,
}

impl Definition {
    fn names(&self, name: &str) -> bool {
        mentions_identifier(&self.text, name)
    }
}

/// The outermost functions of `source`, the methods of its top-level classes,
/// each class's remaining text under the class name, and everything else.
/// Imports and the strings of a list such as `__all__` are left out: they name
/// a function without using it. An import under another name is a definition of
/// that name.
fn split_definitions(source: &str) -> Vec<Definition> {
    let mut found = Vec::new();
    let mut outside = String::new();
    let mut class: Option<(String, String)> = None;
    let mut function: Option<(usize, String, String)> = None;
    let close = |entry: Option<(String, String)>, found: &mut Vec<Definition>| {
        if let Some((name, text)) = entry {
            found.push(Definition {
                name: Some(name),
                text,
            });
        }
    };
    let mut in_import = false;
    for line in source.lines() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let starts_import = trimmed.starts_with("from ") || trimmed.starts_with("import ");
        if in_import || (starts_import && function.is_none()) {
            for part in trimmed.split([',', '(', ')']) {
                if let Some((name, alias)) = part.split_once(" as ") {
                    found.push(Definition {
                        name: Some(alias.trim().to_string()),
                        text: name.to_string(),
                    });
                }
            }
            in_import = match in_import {
                true => !trimmed.contains(')'),
                false => trimmed.contains('(') && !trimmed.contains(')'),
            } || trimmed.ends_with('\\');
            continue;
        }
        // A closing bracket at the margin ends a wrapped signature.
        let continues = trimmed.starts_with([')', ']', '}']);
        if let Some((at, _, _)) = &function
            && indent <= *at
            && !continues
        {
            let ended = function.take().map(|(_, name, text)| (name, text));
            close(ended, &mut found);
        }
        if let Some((_, _, text)) = &mut function {
            text.push_str(line);
            text.push('\n');
            continue;
        }
        if indent == 0 && !continues && class.is_some() {
            close(class.take(), &mut found);
        }
        let head = trimmed.strip_prefix("async ").unwrap_or(trimmed);
        let defined = |keyword: &str| {
            let rest = head.strip_prefix(keyword)?;
            let end = rest
                .find(|ch: char| !(ch == '_' || ch.is_alphanumeric()))
                .unwrap_or(rest.len());
            Some((rest[..end].to_string(), format!("{}\n", &rest[end..])))
        };
        if let Some((name, rest)) = defined("def ") {
            function = Some((indent, name, rest));
        } else if let Some((name, rest)) = defined("class ").filter(|_| indent == 0) {
            class = Some((name, rest));
        } else if let Some((_, text)) = &mut class {
            text.push_str(line);
            text.push('\n');
        } else if !lists_names(trimmed) {
            outside.push_str(line);
            outside.push('\n');
        }
    }
    close(function.map(|(_, name, text)| (name, text)), &mut found);
    close(class, &mut found);
    found.push(Definition {
        name: None,
        text: outside,
    });
    found
}

/// `"name",` on its own line, or a one-line `__all__`.
fn lists_names(line: &str) -> bool {
    let item = line.trim_end().trim_end_matches(',');
    let quoted = |quote: char| {
        item.strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
            .is_some_and(|name| !name.contains(quote))
    };
    line.starts_with("__all__") || quoted('"') || quoted('\'')
}
