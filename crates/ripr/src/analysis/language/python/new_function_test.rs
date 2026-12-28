//! A function the change adds and no test calls is repaired by a new test
//! (#21206).
//!
//! Such a finding has no related test to edit or to imitate. The repair is one
//! new test beside a test of another function of the same module, which shows
//! how the module is imported there. This pass runs after classification and
//! only adds the placement: the finding stays `no_static_path` and names no
//! related test.
//!
//! The gap ledger offers a guided repair for a finding this pass marks, so
//! every condition is there to keep two promises:
//!
//! - *The named check would close the finding.* The changed line is the
//!   `return` that ends the function, and an exact check of a call that gets
//!   there is what ripr credits for it. The function is one the change adds
//!   as a whole, so the new test cannot pass on the old code.
//! - *No test calls the function yet.* Nothing in the workspace names it but
//!   its own definition and plain re-exports, and no code looks functions up in
//!   a way ripr knows ([`readers::nothing_uses`]).
//!
//! Every shape that cannot be read keeps the finding without a repair.

use super::exception_variant::deferred_body;
use super::module_constants::mentions_identifier;
use super::new_error_test::readers::{Target, UnnamedUses, holds_code, nothing_uses};
use super::new_error_test::{always_leaves, bound_again};
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, is_test_file, line_for_range_start};
use super::{PythonFramework, PythonOwner, PythonTest, normalized_path, owner_for_changed_line};
use crate::analysis::diff::ChangedFile;
use crate::domain::{
    DiscriminatorShape, ExposureClass, Finding, FlowSinkFact, FlowSinkKind,
    MissingDiscriminatorFact, OwnerKind, PYTHON_NEW_FUNCTION, PYTHON_NEW_TEST_BESIDE, ProbeFamily,
    UNREFERENCED_IN_WORKSPACE,
};
use rustpython_parser::ast::{Constant, Expr, MatchCase, Mod, Pattern, Stmt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// What the diff run knows of the workspace.
pub(super) struct Run<'a> {
    pub(super) changed: &'a [ChangedFile],
    pub(super) owners: &'a [PythonOwner],
    pub(super) tests: &'a [PythonTest],
    pub(super) sources: &'a HashMap<PathBuf, String>,
    pub(super) root: &'a Path,
    /// Read once for every finding of the run.
    pub(super) unnamed_uses: &'a UnnamedUses,
    /// A walk or read limit left workspace files unread.
    pub(super) workspace_incomplete: bool,
}

/// The changed line of one finding.
struct AddedLine<'a> {
    line: usize,
    changed_file: &'a ChangedFile,
    owner: &'a PythonOwner,
    run: &'a Run<'a>,
}

/// Name a new test for each finding for which the module's conditions hold.
///
/// None is named when two findings of the run share a gap id: the after phase
/// of a repair refuses such a report, so no start could be finished.
pub(super) fn place_each(findings: &mut [Finding], run: &Run<'_>) {
    let mut gaps = BTreeSet::new();
    let repeated = findings
        .iter()
        .filter_map(|finding| finding.canonical_gap.as_ref())
        .any(|gap| !gaps.insert(gap.id.as_str()));
    if run.workspace_incomplete || repeated {
        return;
    }
    for finding in findings {
        let location = &finding.probe.location;
        let line = location.line;
        if finding.source_currentness.is_base_side() {
            continue;
        }
        if let Some(changed_file) = run
            .changed
            .iter()
            .find(|changed| normalized_path(&changed.path) == normalized_path(&location.file))
            && let Some(owner) = owner_for_changed_line(&changed_file.path, line, run.owners)
        {
            place(
                finding,
                &AddedLine {
                    line,
                    changed_file,
                    owner,
                    run,
                },
            );
        }
    }
}

fn place(finding: &mut Finding, added: &AddedLine<'_>) {
    let Some((file, beside)) = placement(finding, added) else {
        return;
    };
    let name = &added.owner.name;
    let line = added.line;
    let check = format!("{name}(...) result at line {line}");
    finding.evidence.extend([
        format!("missing_discriminator: {check}"),
        "suggested_repair_action: add_new_test".to_string(),
        format!("suggested_test_file: {file}"),
        format!("suggested_test_name: {beside}"),
        format!("suggested_verify_command: python -m pytest {file}"),
        "suggested_verify_command_confidence: high".to_string(),
        format!("suggested_test_location_reason: add a new test: no test calls the new `{name}`"),
        format!("{PYTHON_NEW_TEST_BESIDE}{beside}"),
        format!("{PYTHON_NEW_FUNCTION}{name}"),
    ]);
    // The marker every surface reads as a gap in the tests, not as a limit of
    // the analysis (RIPR-SPEC-0219).
    let reach = &mut finding.ripr.reach;
    reach.summary = format!("{} {UNREFERENCED_IN_WORKSPACE}", reach.summary);
    finding.missing = vec![format!(
        "The change adds `{name}` and nothing in the workspace calls it. Add a test that calls it with arguments that reach the `return` on line {line} and asserts the exact result (`==`, or `is` for True and False)."
    )];
    finding.ripr.reveal.discriminate.summary =
        format!("Python preview adapter found no strong discriminator; missing proof: `{check}`.");
    finding
        .activation
        .missing_discriminators
        .push(MissingDiscriminatorFact {
            value: check,
            reason: format!("no test calls `{name}`"),
            flow_sink: Some(FlowSinkFact {
                kind: FlowSinkKind::ReturnValue,
                text: finding.probe.expression.trim().to_string(),
                line,
                owner: finding.probe.owner.clone(),
            }),
            drafted_boundary: None,
            shape: DiscriminatorShape::Other,
        });
    finding.recommended_next_step = Some(format!(
        "Python preview: no test calls the new `{name}`; add a new test beside `{beside}` that calls it with arguments that reach the `return` on line {line} and asserts the exact result."
    ));
}

fn placement(finding: &Finding, added: &AddedLine<'_>) -> Option<(String, String)> {
    let owner = added.owner;
    if finding.class != ExposureClass::NoStaticPath
        || finding.probe.family != ProbeFamily::ReturnValue
        || finding.static_limit_kind.is_some()
        || !finding.related_tests.is_empty()
        || !finding.activation.missing_discriminators.is_empty()
        || owner.owner_kind != Some(OwnerKind::Function)
        || owner.qualified_name != owner.name
        || owner.name.starts_with("__")
        || !owner.decorators.is_empty()
        || is_test_file(&owner.file)
        || !is_added_whole(added)
    {
        return None;
    }
    let source = added.run.sources.get(&owner.file)?;
    if !line_ends_the_function(owner, source, added.line) {
        return None;
    }
    let placed = neighbour_test(added)?;
    nothing_uses(
        &Target {
            file: &owner.file,
            name: &owner.name,
            line: owner.start_line,
        },
        owner.end_line,
        added.run.root,
        added.run.sources,
        added.run.unnamed_uses,
    )
    .then_some(placed)
}

/// Whether the change adds every line of the function, and takes away no line
/// that names it: a moved function may keep tests under its old path.
fn is_added_whole(added: &AddedLine<'_>) -> bool {
    let owner = added.owner;
    let lines = &added.changed_file.added_lines;
    let first = lines.partition_point(|line| line.line < owner.start_line);
    owner.end_line >= owner.start_line
        && (owner.start_line..=owner.end_line).eq(lines[first..]
            .iter()
            .map(|line| line.line)
            .take_while(|line| *line <= owner.end_line))
        && !added.run.changed.iter().any(|file| {
            file.removed_lines
                .iter()
                .any(|line| mentions_identifier(&line.text, &owner.name))
        })
}

/// Whether `line` starts the `return` of a value that is the last statement of
/// the function and that a call can get to.
fn line_ends_the_function(owner: &PythonOwner, source: &str, line: usize) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(&owner.file, source) else {
        return false;
    };
    let text = SourceText::new(source);
    let Some(function) = module.body.iter().find_map(|stmt| match stmt {
        Stmt::FunctionDef(function) if function.name.as_str() == owner.name => Some(function),
        _ => None,
    }) else {
        return false;
    };
    let Some((Stmt::Return(last), before)) = function.body.split_last() else {
        return false;
    };
    let returns_a_value = last.value.as_deref().is_some_and(|value| {
        !matches!(value, Expr::Constant(constant) if matches!(constant.value, Constant::None))
    });
    let examples = source
        .lines()
        .skip(owner.start_line.saturating_sub(1))
        .take((owner.end_line + 1).saturating_sub(owner.start_line))
        .any(holds_code);
    returns_a_value
        && !examples
        && line_for_range_start(&text, last.range) == line
        && !before.iter().any(|stmt| match match_can_be_passed(stmt) {
            Some(passed) => !passed,
            None => always_leaves(stmt) || plainly_ends(stmt),
        })
        && !deferred_body(&function.body)
        && !bound_again(&module.body, &owner.name)
}

/// Whether ripr can tell a call that gets past the `match` from one that does
/// not: it compares a name with plain values. `None` for any other statement
/// and for a `match` that no call leaves.
fn match_can_be_passed(stmt: &Stmt) -> Option<bool> {
    let Stmt::Match(node) = stmt else {
        return None;
    };
    let ends = |case: &MatchCase| case.body.iter().any(always_leaves);
    node.cases.iter().any(ends).then(|| {
        matches!(node.subject.as_ref(), Expr::Name(_))
            && node
                .cases
                .iter()
                .all(|case| case.guard.is_none() && is_plain_value(&case.pattern))
    })
}

/// A number, a text or `None`, or several of them (`1 | 2`).
fn is_plain_value(pattern: &Pattern) -> bool {
    match pattern {
        Pattern::MatchValue(node) => match node.value.as_ref() {
            Expr::Constant(_) => true,
            Expr::UnaryOp(node) => matches!(node.operand.as_ref(), Expr::Constant(_)),
            _ => false,
        },
        Pattern::MatchSingleton(node) => matches!(node.value, Constant::None),
        Pattern::MatchOr(node) => node.patterns.iter().all(is_plain_value),
        _ => false,
    }
}

/// Whether nothing runs after the statement: `sys.exit(..)`, `assert False` or
/// `if True:` with a `return`.
fn plainly_ends(stmt: &Stmt) -> bool {
    let constant = |expr: &Expr| matches!(expr, Expr::Constant(_));
    match stmt {
        Stmt::Assert(node) => constant(&node.test),
        Stmt::If(node) => constant(&node.test),
        Stmt::Expr(node) => match node.value.as_ref() {
            Expr::Call(call) => {
                let called = match call.func.as_ref() {
                    Expr::Name(name) => name.id.as_str(),
                    Expr::Attribute(attribute) => attribute.attr.as_str(),
                    _ => return false,
                };
                matches!(
                    called,
                    "exit" | "_exit" | "quit" | "abort" | "fail" | "error"
                )
            }
            _ => false,
        },
        _ => false,
    }
}

/// The test file with the most tests of the module's other functions, and the
/// last such test in it.
fn neighbour_test(added: &AddedLine<'_>) -> Option<(String, String)> {
    let siblings: Vec<&str> = added
        .run
        .owners
        .iter()
        .filter(|other| {
            other.file == added.owner.file
                && other.owner_kind == Some(OwnerKind::Function)
                && other.qualified_name == other.name
                && other.name != added.owner.name
        })
        .map(|other| other.name.as_str())
        .filter(|name| {
            added
                .run
                .owners
                .iter()
                .filter(|other| other.name == *name && !is_test_file(&other.file))
                .count()
                == 1
        })
        .collect();
    let mut files: BTreeMap<String, Vec<&PythonTest>> = BTreeMap::new();
    for test in added.run.tests {
        let calls_a_sibling = || {
            siblings.iter().any(|name| {
                test.body_text.contains(&format!("{name}("))
                    && mentions_identifier(&test.body_text, name)
            })
        };
        if matches!(test.framework, PythonFramework::Pytest)
            && !test.doctest_example
            && test.collected_from.is_none()
            && test.name == test.qualified_name
            && calls_a_sibling()
            && added
                .run
                .sources
                .get(&test.file)
                .is_some_and(|source| imports_the_module(source, &test.file, &added.owner.file))
        {
            files
                .entry(normalized_path(&test.file))
                .or_default()
                .push(test);
        }
    }
    // The first path wins a tie, so the choice does not depend on the walk.
    let (file, tests) = files
        .into_iter()
        .rev()
        .max_by_key(|(_, tests)| tests.len())?;
    let beside = tests.iter().max_by_key(|test| test.line)?;
    let same_name = added
        .run
        .tests
        .iter()
        .filter(|test| test.name == beside.name && test.file == beside.file)
        .count();
    let plain = file
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '/' | '-'));
    (same_name == 1 && plain).then(|| (file, beside.name.clone()))
}

/// Whether the test file imports from the module or a package around it. For an
/// absolute import the first name decides: `vendor.core` is not `shop/core.py`.
fn imports_the_module(test_source: &str, test: &Path, module: &Path) -> bool {
    let module = module.with_extension("");
    let around = |name: &str| {
        name != "src"
            && module
                .components()
                .any(|part| part.as_os_str().to_str() == Some(name))
    };
    let first = |path: &str| path.split(['.', ' ']).next().is_some_and(&around);
    test_source.lines().any(|line| {
        let line = line.split('#').next().unwrap_or_default().trim();
        if let Some(paths) = line.strip_prefix("import ") {
            return paths.split(',').map(str::trim).any(&first);
        }
        let Some((path, _)) = line
            .strip_prefix("from ")
            .and_then(|rest| rest.split_once(" import"))
        else {
            return false;
        };
        let path = path.trim();
        let relative = path.trim_start_matches('.');
        let dots = path.len() - relative.len();
        if dots == 0 {
            return first(path);
        }
        test.ancestors()
            .nth(dots)
            .is_some_and(|package| module.starts_with(package.join(relative.replace('.', "/"))))
    })
}
