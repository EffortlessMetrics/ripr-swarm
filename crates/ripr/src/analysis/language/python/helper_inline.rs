//! Test-local helpers, read as the statements they run (#9636, #21506).
//!
//! A test that calls a same-file `check_x(50, True)` whose body is only
//! `assert x(score) == want` runs exactly the assert the helper holds, with
//! the call's arguments in place of the parameters. The test-extraction
//! machinery reads assertions out of a test's own body, so such a test read as
//! "0 related tests" and abstained.
//!
//! Unlike `helper_assertions` (#9419, #9711), this is a same-file source
//! rewrite that runs first, so `helper_assertions` then sees no call to
//! resolve.
//!
//! This pass rewrites the file's source before extraction: a helper call that
//! is a whole statement of a test becomes the helper's statements, `;`-joined
//! where the call stood. Every other line keeps its number. The rewrite adds no
//! finding kind and no credit of its own: the test then reads exactly as if
//! the helper's code had been written inline, so a weak or unrecognised assert
//! is no stronger than there. It is made only where both spellings run the
//! same code; `helpers` says which helpers qualify and how each argument may
//! be placed. Any other call stays as written.
//!
//! A helper defined in another file is never inlined (#9419 owns that case),
//! nor is one that returns a value: `value_helpers` relates those (#15350).

mod helpers;

use super::module_constants::{visit_statement_exprs, visit_statements, walk_expr};
use super::source_facts::parse_module_result;
use helpers::{Helpers, Place, collect_helpers};
use rustpython_parser::ast::{self, Expr, ExprContext, Mod, Ranged, Stmt};
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::Path;

/// A helper that calls a helper is read one call further per pass.
const PASSES: usize = 3;

/// How long a line may grow. Helpers that each call another many times would
/// multiply into a line that takes minutes to read.
const LINE_LIMIT: usize = 4_000;

/// The source with each provable helper call of a test replaced by what the
/// helper runs, or `None` when nothing qualifies.
pub(super) fn inline_test_helpers(source: &str, body: &[Stmt]) -> Option<String> {
    inline_outside(source, body, &BTreeSet::new())
}

/// The same, with the `self.` helpers of the `mixins` classes left as calls: a
/// class of another file that inherits their tests may define the helper again.
pub(super) fn inline_outside(
    source: &str,
    body: &[Stmt],
    mixins: &BTreeSet<String>,
) -> Option<String> {
    // Tests that a helper is read into rest on inputs that its other calls may
    // widen, so a helper with a call that stays is read in its simplest call
    // alone, everywhere.
    const ROUNDS: usize = 4;
    let mut partial = BTreeSet::new();
    for round in 0..=ROUNDS {
        let inlined = inline_with(source, body, mixins, &partial)?;
        let Ok(Mod::Module(module)) = parse_module_result(Path::new("inlined.py"), &inlined) else {
            return Some(inlined);
        };
        let helpers = collect_helpers(source, body, &partial);
        let whole = helpers::no_longer_called(&helpers, &inlined, &module.body);
        let before = partial.len();
        let stays = |name: &&String| round == ROUNDS || !whole.contains(*name);
        partial.extend(helpers.called.iter().filter(stays).cloned());
        if partial.len() == before {
            return Some(finish(source, inlined));
        }
    }
    inline_with(source, body, mixins, &partial).map(|inlined| finish(source, inlined))
}

fn inline_with(
    source: &str,
    body: &[Stmt],
    mixins: &BTreeSet<String>,
    partial: &BTreeSet<String>,
) -> Option<String> {
    let mut pass = inline_once(source, body, mixins, partial)?;
    for _ in 1..PASSES {
        if !pass.calls_helpers {
            break;
        }
        let Ok(Mod::Module(module)) = parse_module_result(Path::new("inlined.py"), &pass.source)
        else {
            break;
        };
        let Some(next) = inline_once(&pass.source, &module.body, mixins, partial) else {
            break;
        };
        pass = next;
    }
    Some(pass.source)
}

/// The helpers of `written` that nothing in `inlined` calls any more: every call
/// was replaced by what the helper runs, so for this file the body holds no
/// input of its own (#22204). Another file may still call one.
pub(super) fn helpers_read_whole(
    (written, written_body): (&str, &[Stmt]),
    (inlined, inlined_body): (&str, &[Stmt]),
) -> BTreeSet<String> {
    helpers::no_longer_called(
        &collect_helpers(written, written_body, &BTreeSet::new()),
        inlined,
        inlined_body,
    )
}

/// The plain functions of a test file that nothing in it can run (#22204):
/// one `def` at module level without a decorator, whose name the file spells
/// nowhere else, not even in a comment or a string, and which neither pytest
/// nor unittest collects or calls by its name. Such a body passes no input to
/// the code under test from this file. Another file may still import and call
/// it; the caller asks for that (`reads_its_helpers_whole`).
///
/// A `python_functions` setting that may collect the name reads the body
/// again (`collection_config`), as does a caller outside the file
/// (`read_again_when_named_elsewhere`).
pub(super) fn functions_nothing_runs(source: &str, body: &[Stmt]) -> BTreeSet<String> {
    let mut dead = BTreeSet::new();
    // A file that finds its own names at run time may call any of them.
    const DYNAMIC: [&str; 17] = [
        "__globals__",
        "run_path",
        "run_module",
        "globals(",
        "locals(",
        "vars(",
        "dir(",
        "exec(",
        "eval(",
        "sys.modules",
        "inspect",
        "import *",
        "__import__",
        "import_module",
        "__dict__",
        "f_globals",
        ".module",
    ];
    if DYNAMIC.iter().any(|needle| spells_lookup(source, needle))
        || file_rebinds_dynamically(source, body)
    {
        return dead;
    }
    // Names pytest or unittest runs without a call in the file.
    let run_by_name = |name: &str| {
        let lower = name.to_ascii_lowercase();
        ["test", "pytest_", "setup", "teardown", "load_tests", "__"]
            .iter()
            .any(|prefix| lower.starts_with(prefix))
    };
    // Each candidate with the span of its body. Its decorators, defaults and
    // annotations run at import, so only the body counts as its own.
    let mut bodies: std::collections::BTreeMap<&str, Option<std::ops::Range<usize>>> =
        std::collections::BTreeMap::new();
    for stmt in body {
        let (name, decorators, range, statements) = match stmt {
            Stmt::FunctionDef(function) => (
                &function.name,
                &function.decorator_list,
                function.range,
                &function.body,
            ),
            Stmt::AsyncFunctionDef(function) => (
                &function.name,
                &function.decorator_list,
                function.range,
                &function.body,
            ),
            _ => continue,
        };
        if !decorators.is_empty() || run_by_name(name.as_str()) {
            continue;
        }
        let end = usize::from(range.end());
        let start = statements.first().map_or(end, |first| {
            usize::from(rustpython_parser::ast::Ranged::range(first).start())
        });
        // Two definitions of one name: neither is read as unrun.
        let _ = bodies
            .entry(name.as_str())
            .and_modify(|span| *span = None)
            .or_insert(Some(start..end));
    }
    if bodies.is_empty() {
        return dead;
    }
    // Where the file spells each candidate, its own `def` included.
    let mut spelled: std::collections::BTreeMap<&str, Vec<usize>> =
        bodies.keys().map(|name| (*name, Vec::new())).collect();
    let mut at = 0;
    for word in source.split(|ch: char| !word_char(ch)) {
        if let Some(places) = spelled.get_mut(word) {
            places.push(at);
        }
        at += word.len();
        at += source
            .get(at..)
            .and_then(|rest| rest.chars().next())
            .map_or(0, char::len_utf8);
    }
    // A candidate stays while every spelling but its `def` sits in the body of
    // a candidate that stays: functions that only call each other run no more
    // than one that nothing names. Dropping one may drop those it alone names.
    //
    // `spans` are the bodies in file order; top-level functions do not overlap,
    // so one search finds the body a place sits in.
    let mut spans: Vec<(std::ops::Range<usize>, &str)> = bodies
        .iter()
        .filter_map(|(name, span)| span.clone().map(|span| (span, *name)))
        .collect();
    spans.sort_by_key(|(span, _)| span.start);
    // Per line of the file: where it starts, and from where on it is a
    // doctest example. An example runs under `--doctest-modules`, whatever
    // function holds the docstring. The prompt may follow the opening quotes
    // (`""">>> helper()"""`), so everything after a `>>>` counts; Python has
    // no such operator. A `...` line continues an example, and so does the
    // line after a backslash that ends an example line.
    let mut lines: Vec<(usize, Option<usize>)> = Vec::new();
    let mut start = 0;
    let mut carried = false;
    for line in source.split_inclusive('\n') {
        let text = line.trim_end_matches(['\n', '\r']);
        let example = if carried || text.trim_start().starts_with("...") {
            Some(start)
        } else {
            text.find(">>>").map(|at| start + at)
        };
        carried = example.is_some() && text.ends_with('\\');
        lines.push((start, example));
        start += line.len();
    }
    let holder = |place: usize| {
        let line = lines.partition_point(|(start, _)| *start <= place);
        if line
            .checked_sub(1)
            .and_then(|at| lines.get(at))
            .and_then(|(_, example)| *example)
            .is_some_and(|example| example <= place)
        {
            return None;
        }
        let next = spans.partition_point(|(span, _)| span.start <= place);
        next.checked_sub(1)
            .and_then(|at| spans.get(at))
            .filter(|(span, _)| span.contains(&place))
            .map(|(_, name)| *name)
    };
    // Per candidate: its spellings in no candidate's body, and whose bodies
    // hold the others.
    let mut outside: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    let mut named_in: std::collections::BTreeMap<&str, Vec<&str>> =
        std::collections::BTreeMap::new();
    for (name, places) in &spelled {
        let mut count = 0;
        for place in places {
            match holder(*place) {
                Some(body) => named_in.entry(body).or_default().push(name),
                None => count += 1,
            }
        }
        let _ = outside.insert(name, count);
    }
    let mut staying: BTreeSet<&str> = spans.iter().map(|(_, name)| *name).collect();
    let mut leaving: Vec<&str> = staying
        .iter()
        .copied()
        .filter(|name| outside.get(name) != Some(&1))
        .collect();
    while let Some(name) = leaving.pop() {
        if !staying.remove(name) {
            continue;
        }
        // What only this body named is now named by code that may run.
        for named in named_in.get(name).map_or(&[][..], Vec::as_slice) {
            if let Some(count) = outside.get_mut(named) {
                *count += 1;
            }
            if staying.contains(named) {
                leaving.push(named);
            }
        }
    }
    dead.extend(staying.into_iter().map(str::to_string));
    dead
}

/// Whether `source` holds `needle` as a lookup. A needle that starts a name
/// (`dir(`) counts only where no letter or digit runs into it, so `os.mkdir(`
/// is not a call of `dir`. An underscore before a call still counts: `_vars`
/// is a common name for an imported `vars`. A call needle also counts without
/// its bracket where the bare name stands as a word of its own, since
/// `from builtins import vars as myvars` or `look = vars` gives it another
/// name to be called by; `tmp_dir` is not such a word.
fn spells_lookup(source: &str, needle: &str) -> bool {
    let starts_name = needle.chars().next().is_some_and(word_char);
    let Some(word) = needle.strip_suffix('(').filter(|_| starts_name) else {
        return source.match_indices(needle).any(|(at, _)| {
            !starts_name
                || !source
                    .get(..at)
                    .and_then(|before| before.chars().next_back())
                    .is_some_and(char::is_alphanumeric)
        });
    };
    source.match_indices(word).any(|(at, _)| {
        let before = source.get(..at).and_then(|text| text.chars().next_back());
        let after = source
            .get(at + word.len()..)
            .and_then(|text| text.chars().next());
        if after == Some('(') {
            !before.is_some_and(char::is_alphanumeric)
        } else {
            !before.is_some_and(word_char) && !after.is_some_and(word_char)
        }
    })
}

/// Reads the functions of a test file again when something outside it may run
/// one (#22204). One pass over the sources, and only when some file left a
/// function out. A function is read again when:
///
/// - another file of the run spells the test file's name: `from
///   tests.test_core import spare as test_again` runs `spare` from a file that
///   may hold no test of its own, which `reads_its_helpers_whole` does not see;
/// - the file's name is not one word (`test_core-v2.py`), which the word scan
///   cannot find in an `importlib` or `runpy` string;
/// - any file of the run reaches test modules without naming them
///   (`item.module`, `session.items`, `runpy`);
/// - `unread` holds: a file of the run was refused or could not be read, and
///   may be the caller.
///
/// Not seen: a caller in a file the run never lists (a doctest `.txt` file, a
/// directory the walk skips, an installed plugin).
pub(super) fn read_again_when_named_elsewhere<S: std::hash::BuildHasher>(
    tests: &mut [super::PythonTest],
    sources: &std::collections::HashMap<std::path::PathBuf, String, S>,
    unread: bool,
) {
    /// Which other files spell a stem: none, one, or more than one.
    enum Named<'a> {
        Nowhere,
        In(&'a Path),
        InSeveral,
    }
    const REACHES_MODULES: [&str; 5] = [
        ".module",
        "session.items",
        "run_path",
        "run_module",
        "__globals__",
    ];
    let mut stems: std::collections::BTreeMap<&str, Named<'_>> = std::collections::BTreeMap::new();
    for test in tests.iter() {
        if test.constant_rebinding.leaves_unrun_functions_out()
            && let Some(stem) = test.file.file_stem().and_then(|stem| stem.to_str())
        {
            let _ = stems.entry(stem).or_insert(Named::Nowhere);
        }
    }
    if stems.is_empty() {
        return;
    }
    let mut all = unread;
    if !all {
        'sources: for (file, source) in sources {
            if REACHES_MODULES.iter().any(|needle| source.contains(needle)) {
                all = true;
                break 'sources;
            }
            for word in source.split(|ch: char| !word_char(ch)) {
                if let Some(named) = stems.get_mut(word) {
                    match named {
                        Named::Nowhere => *named = Named::In(file.as_path()),
                        Named::In(first) if *first != file.as_path() => *named = Named::InSeveral,
                        Named::In(_) | Named::InSeveral => {}
                    }
                }
            }
        }
    }
    let named_elsewhere = |file: &Path| {
        let Some(stem) = file.file_stem().and_then(|stem| stem.to_str()) else {
            return true;
        };
        if !stem.chars().all(word_char) {
            return true;
        }
        match stems.get(stem) {
            Some(Named::InSeveral) => true,
            Some(Named::In(namer)) => *namer != file,
            Some(Named::Nowhere) | None => false,
        }
    };
    let mut again: Vec<usize> = Vec::new();
    for (index, test) in tests.iter().enumerate() {
        if test.constant_rebinding.leaves_unrun_functions_out()
            && (all || named_elsewhere(&test.file))
        {
            again.push(index);
        }
    }
    for index in again {
        if let Some(test) = tests.get_mut(index) {
            test.constant_rebinding.read_unrun_functions_again();
        }
    }
}

struct Pass {
    source: String,
    /// Whether the code written into a test may itself call a helper.
    calls_helpers: bool,
}

fn inline_once(
    source: &str,
    body: &[Stmt],
    mixins: &BTreeSet<String>,
    partial: &BTreeSet<String>,
) -> Option<Pass> {
    if file_rebinds_dynamically(source, body) {
        return None;
    }
    let helpers = collect_helpers(source, body, partial);
    if helpers.is_empty() {
        return None;
    }
    let mut edits: Vec<Edit> = Vec::new();
    for stmt in body {
        if let Stmt::ClassDef(class) = stmt {
            for member in &class.body {
                let name = Some(class.name.as_str()).filter(|name| !mixins.contains(*name));
                inline_test(source, &helpers, name, member, &mut edits);
            }
        } else {
            inline_test(source, &helpers, None, stmt, &mut edits);
        }
    }
    if edits.is_empty() {
        return None;
    }
    let calls_helpers = edits.iter().any(|edit| edit.calls_helpers);
    edits.sort_by_key(|edit| edit.start);
    let mut rewritten = String::with_capacity(source.len());
    let mut from = 0;
    for edit in &edits {
        rewritten.push_str(source.get(from..edit.start)?);
        rewritten.push_str(&edit.text);
        from = edit.end;
    }
    rewritten.push_str(source.get(from..)?);
    Some(Pass {
        source: rewritten,
        calls_helpers,
    })
}

/// Test-only seam: a source carrying the marker gets a rewrite that cannot
/// parse, to exercise the caller's fall-back to the original source.
#[cfg(test)]
fn finish(source: &str, rewritten: String) -> String {
    if source.contains("ripr-test-force-parse-failure") {
        format!("{rewritten}\n)(")
    } else {
        rewritten
    }
}

#[cfg(not(test))]
fn finish(_source: &str, rewritten: String) -> String {
    rewritten
}

/// Whether the file may bind a name that is not spelled at the binding. An
/// attribute writer that names its target in a string is read: a helper's own
/// name in such a string is a mention `helpers` refuses.
fn file_rebinds_dynamically(source: &str, body: &[Stmt]) -> bool {
    if ["globals(", "exec(", "eval(", "import *", "__getattr__"]
        .iter()
        .any(|needle| source.contains(needle))
    {
        return true;
    }
    if !source.contains("setattr") {
        return false;
    }
    let mut unread = false;
    visit_statements(body, &mut |stmt| {
        visit_statement_exprs(stmt, &mut |expr| {
            let Expr::Call(call) = expr else { return };
            let callee = match &*call.func {
                Expr::Name(name) => name.id.as_str(),
                Expr::Attribute(attribute) => attribute.attr.as_str(),
                _ => return,
            };
            unread |= callee.contains("setattr") && !call.args.iter().take(2).any(is_string);
        });
    });
    unread
}

fn is_string(expr: &Expr) -> bool {
    matches!(expr, Expr::Constant(constant) if matches!(constant.value, ast::Constant::Str(_)))
}

fn span(node: &impl Ranged) -> (usize, usize) {
    let range = node.range();
    (usize::from(range.start()), usize::from(range.end()))
}

/// One replacement of the source bytes `start..end`.
struct Edit {
    start: usize,
    end: usize,
    text: String,
    calls_helpers: bool,
}

fn inline_test(
    source: &str,
    helpers: &Helpers,
    class: Option<&str>,
    function: &Stmt,
    edits: &mut Vec<Edit>,
) {
    let (name, args, body, decorators) = match function {
        Stmt::FunctionDef(test) => (&test.name, &test.args, &test.body, &test.decorator_list),
        Stmt::AsyncFunctionDef(test) => (&test.name, &test.args, &test.body, &test.decorator_list),
        _ => return,
    };
    if !name.as_str().starts_with("test") {
        return;
    }
    let Some(assigned) = names_bound_by(body) else {
        return;
    };
    let simple = class.is_none()
        && matches!(function, Stmt::FunctionDef(_))
        && decorators.is_empty()
        && parameter_names(args).next().is_none()
        && body
            .iter()
            .all(|stmt| matches!(stmt, Stmt::Expr(_) | Stmt::Assert(_)));
    // `self` is the object of this class only as a method's first parameter.
    let class = class.filter(|_| {
        args.posonlyargs.is_empty()
            && args
                .args
                .first()
                .is_some_and(|receiver| receiver.def.arg.as_str() == "self")
            && !assigned.contains("self")
            && !decorators.iter().any(|decorator| {
                matches!(decorator, Expr::Name(name)
                    if matches!(name.id.as_str(), "staticmethod" | "classmethod"))
            })
    });
    // The names bound so far, each with the block that binds it, and every
    // block seen.
    let mut stores: Vec<(String, Block)> = Vec::new();
    let mut blocks: Vec<Block> = Vec::new();
    let lost = names_unbound_by(body);
    let parameters: Vec<String> = parameter_names(args).collect();
    let assigned_names = assigned.clone();
    let bound = assigned.into_iter().chain(parameter_names(args)).collect();
    let (start, end) = span(function);
    let spelled: BTreeSet<&str> = source
        .get(start..end)
        .unwrap_or_default()
        .split(|ch: char| !word_char(ch))
        .collect();
    let mut guarded: Vec<(usize, usize)> = Vec::new();
    // Blocks that expect an error: a helper may stop before its assert there.
    let mut raising: Vec<(usize, usize)> = Vec::new();
    // Helper locals already written into this test by this pass.
    let mut introduced: BTreeSet<&str> = BTreeSet::new();
    visit_own_statements(body, &mut |statement| {
        if matches!(
            statement,
            Stmt::With(_) | Stmt::AsyncWith(_) | Stmt::Try(_) | Stmt::TryStar(_)
        ) {
            guarded.push(span(statement));
        }
        if let Stmt::With(ast::StmtWith { body, .. })
        | Stmt::AsyncWith(ast::StmtAsyncWith { body, .. }) = statement
            && let Some(first) = body.first()
            && source[span(statement).0..span(first).0].contains("aises")
        {
            raising.push(span(statement));
        }
        let Stmt::Expr(expr) = statement else {
            let at = span(statement);
            blocks.extend(blocks_of(statement));
            // The target of a loop is bound where the loop runs.
            let within = match statement {
                Stmt::For(stmt) => block(&stmt.body),
                Stmt::AsyncFor(stmt) => block(&stmt.body),
                // An earlier item may handle what a later one raises, and the
                // code after the block then runs without its name.
                Stmt::With(stmt) if stmt.items.len() > 1 => block(&stmt.body),
                Stmt::AsyncWith(stmt) if stmt.items.len() > 1 => block(&stmt.body),
                _ => blocks.iter().rev().find(|block| holds(block, at)).copied(),
            };
            for target in targets_of(statement) {
                walk_expr(target, &mut |target| {
                    if let Expr::Name(name) = target
                        && matches!(name.ctx, ExprContext::Store)
                    {
                        stores.push((name.id.to_string(), within.unwrap_or((0, usize::MAX))));
                    }
                });
            }
            return;
        };
        let Expr::Call(call) = &*expr.value else {
            return;
        };
        let Some(helper) = helpers.named_by(call, class) else {
            return;
        };
        let (start, end) = span(statement);
        let lines = source[start..end].matches('\n').count();
        // The lines of a call that spans several follow it, so it must be
        // alone on them.
        if raising.iter().any(|block| holds(block, (start, end)))
            || (lines > 0 && !statement_owns_its_lines(source, start, end))
            || helper.introduces.iter().any(|local| {
                introduced.contains(local.as_str()) || spelled.contains(local.as_str())
            })
        {
            return;
        }
        let sure: BTreeSet<&str> = stores
            .iter()
            .filter(|(_, block)| holds(block, (start, end)))
            .map(|(name, _)| name)
            .chain(&parameters)
            .filter(|name| !lost.contains(*name))
            .map(String::as_str)
            .collect();
        let late = assigned_names
            .iter()
            .chain(&parameters)
            .filter(|name| !sure.contains(name.as_str()))
            .cloned()
            .collect();
        let place = Place {
            source,
            bound: &bound,
            late: &late,
            guarded: guarded
                .iter()
                .any(|(from, to)| *from <= start && end <= *to)
                || !decorators.iter().all(helpers::is_plain_mark),
            simple: simple && statement_owns_its_lines(source, start, end),
        };
        let Some(mut text) = helpers.statements(helper, call, &place) else {
            return;
        };
        let line_start = source[..start].rfind('\n').map_or(0, |at| at + 1);
        let line_len = source[line_start..]
            .find('\n')
            .unwrap_or(source.len() - line_start);
        // Several statements are told apart on a line of plain statements only,
        // not after `if ready:` or before the first line of a longer one.
        if helper.writes_several()
            && !is_plain_line(&source[line_start..(line_start + line_len).max(end)])
        {
            return;
        }
        let grown: usize = edits
            .iter()
            .rev()
            .take_while(|edit| edit.start >= line_start && edit.start < start)
            .map(|edit| edit.text.len())
            .sum();
        if line_len + grown + text.len() > LINE_LIMIT {
            return;
        }
        text.push_str(&"\n".repeat(lines));
        introduced.extend(helper.introduces.iter().map(String::as_str));
        edits.push(Edit {
            start,
            end,
            text,
            calls_helpers: helper.calls_helpers,
        });
    });
}

/// What a statement binds whenever it finishes.
fn targets_of(stmt: &Stmt) -> Vec<&Expr> {
    match stmt {
        Stmt::Assign(stmt) => stmt.targets.iter().collect(),
        Stmt::AnnAssign(stmt) if stmt.value.is_some() => vec![&stmt.target],
        Stmt::AugAssign(stmt) => vec![&stmt.target],
        Stmt::For(stmt) => vec![&stmt.target],
        Stmt::AsyncFor(stmt) => vec![&stmt.target],
        Stmt::With(stmt) => entered(&stmt.items),
        Stmt::AsyncWith(stmt) => entered(&stmt.items),
        _ => Vec::new(),
    }
}

fn entered(items: &[ast::WithItem]) -> Vec<&Expr> {
    items
        .iter()
        .filter_map(|item| item.optional_vars.as_deref())
        .collect()
}

/// Names some statement of the body takes away again: `del`, or the end of an
/// `except ... as name`.
fn names_unbound_by(body: &[Stmt]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    visit_statements(body, &mut |stmt| {
        let handlers: &[ast::ExceptHandler] = match stmt {
            Stmt::Try(stmt) => &stmt.handlers,
            Stmt::TryStar(stmt) => &stmt.handlers,
            _ => &[],
        };
        for ast::ExceptHandler::ExceptHandler(handler) in handlers {
            names.extend(handler.name.iter().map(ToString::to_string));
        }
        visit_statement_exprs(stmt, &mut |expr| {
            if let Expr::Name(name) = expr
                && matches!(name.ctx, ExprContext::Del)
            {
                names.insert(name.id.to_string());
            }
        });
    });
    names
}

/// Where the statements of one block start and end.
type Block = (usize, usize);

fn holds(block: &Block, (start, end): (usize, usize)) -> bool {
    block.0 <= start && end <= block.1
}

fn block(body: &[Stmt]) -> Option<Block> {
    Some((span(body.first()?).0, span(body.last()?).1))
}

/// The blocks directly inside a statement.
fn blocks_of(stmt: &Stmt) -> Vec<Block> {
    let bodies: Vec<&[Stmt]> = match stmt {
        Stmt::For(stmt) => vec![&stmt.body, &stmt.orelse],
        Stmt::AsyncFor(stmt) => vec![&stmt.body, &stmt.orelse],
        Stmt::While(stmt) => vec![&stmt.body, &stmt.orelse],
        Stmt::If(stmt) => vec![&stmt.body, &stmt.orelse],
        Stmt::With(stmt) => vec![&stmt.body],
        Stmt::AsyncWith(stmt) => vec![&stmt.body],
        Stmt::Try(stmt) => tried(&stmt.body, &stmt.handlers, &stmt.orelse, &stmt.finalbody),
        Stmt::TryStar(stmt) => tried(&stmt.body, &stmt.handlers, &stmt.orelse, &stmt.finalbody),
        _ => Vec::new(),
    };
    bodies.into_iter().filter_map(block).collect()
}

fn tried<'a>(
    body: &'a [Stmt],
    handlers: &'a [ast::ExceptHandler],
    orelse: &'a [Stmt],
    last: &'a [Stmt],
) -> Vec<&'a [Stmt]> {
    let handlers = handlers
        .iter()
        .map(|ast::ExceptHandler::ExceptHandler(handler)| handler.body.as_slice());
    [body, orelse, last].into_iter().chain(handlers).collect()
}

/// The statements of a function's own scope, nested blocks included and
/// nested functions and classes left out.
fn visit_own_statements(body: &[Stmt], visit: &mut impl FnMut(&Stmt)) {
    let mut nested: Vec<(usize, usize)> = Vec::new();
    visit_statements(body, &mut |stmt| {
        let (start, end) = span(stmt);
        if nested.iter().any(|(from, to)| *from <= start && end <= *to) {
            return;
        }
        if matches!(
            stmt,
            Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
        ) {
            nested.push((start, end));
            return;
        }
        visit(stmt);
    });
}

fn parameter_names(args: &ast::Arguments) -> impl Iterator<Item = String> + '_ {
    args.posonlyargs
        .iter()
        .chain(&args.args)
        .chain(&args.kwonlyargs)
        .map(|arg| arg.def.arg.to_string())
        .chain(args.vararg.iter().map(|arg| arg.arg.to_string()))
        .chain(args.kwarg.iter().map(|arg| arg.arg.to_string()))
}

/// Every name a function's body may bind, nested scopes counted as its own.
/// `None` when a `match` binds names this does not read.
fn names_bound_by(body: &[Stmt]) -> Option<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    // A comprehension binds its targets in a scope of its own.
    let mut own: Vec<(usize, usize)> = Vec::new();
    let mut readable = true;
    visit_statements(body, &mut |stmt| {
        match stmt {
            Stmt::FunctionDef(function) => {
                names.insert(function.name.to_string());
            }
            Stmt::AsyncFunctionDef(function) => {
                names.insert(function.name.to_string());
            }
            Stmt::ClassDef(class) => {
                names.insert(class.name.to_string());
            }
            Stmt::Import(import) => names.extend(import.names.iter().map(bound_by_import)),
            Stmt::ImportFrom(import) => names.extend(import.names.iter().map(bound_by_import)),
            Stmt::Global(global) => names.extend(global.names.iter().map(ToString::to_string)),
            Stmt::Nonlocal(outer) => names.extend(outer.names.iter().map(ToString::to_string)),
            Stmt::Try(attempt) => names.extend(handler_names(&attempt.handlers)),
            Stmt::TryStar(attempt) => names.extend(handler_names(&attempt.handlers)),
            Stmt::Match(_) => readable = false,
            _ => {}
        }
        visit_statement_exprs(stmt, &mut |expr| {
            let generators = match expr {
                Expr::ListComp(list) => list.generators.as_slice(),
                Expr::SetComp(set) => set.generators.as_slice(),
                Expr::DictComp(dict) => dict.generators.as_slice(),
                Expr::GeneratorExp(generator) => generator.generators.as_slice(),
                Expr::Name(name) if !matches!(name.ctx, ExprContext::Load) => {
                    let (start, end) = span(name);
                    if !own.iter().any(|(from, to)| *from <= start && end <= *to) {
                        names.insert(name.id.to_string());
                    }
                    return;
                }
                _ => return,
            };
            own.extend(generators.iter().map(|part| span(&part.target)));
        });
    });
    readable.then_some(names)
}

fn bound_by_import(alias: &ast::Alias) -> String {
    let name = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
    name.split('.').next().unwrap_or_default().to_string()
}

fn handler_names(handlers: &[ast::ExceptHandler]) -> impl Iterator<Item = String> + '_ {
    handlers.iter().filter_map(|handler| {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        handler.name.as_ref().map(ToString::to_string)
    })
}

/// Whether `line` parses alone, as statements without a block.
fn is_plain_line(line: &str) -> bool {
    let Ok(Mod::Module(module)) = parse_module_result(Path::new("<call-line>"), line.trim()) else {
        return false;
    };
    module.body.iter().all(|stmt| {
        matches!(
            stmt,
            Stmt::Expr(_)
                | Stmt::Assert(_)
                | Stmt::Assign(_)
                | Stmt::AnnAssign(_)
                | Stmt::AugAssign(_)
                | Stmt::Pass(_)
                | Stmt::Return(_)
        )
    })
}

fn statement_owns_its_lines(source: &str, start: usize, end: usize) -> bool {
    let line_start = source[..start].rfind('\n').map_or(0, |at| at + 1);
    let line_end = source[end..].find('\n').map_or(source.len(), |at| end + at);
    let rest = source[end..line_end].trim();
    source[line_start..start].trim().is_empty() && (rest.is_empty() || rest.starts_with('#'))
}

/// `text` on one line, or `None` when joining its lines could change it.
fn on_one_line(text: &str) -> Option<Cow<'_, str>> {
    if !text.contains('\n') {
        return Some(Cow::Borrowed(text));
    }
    if text.contains(['#', '\\']) || text.contains("\"\"\"") || text.contains("'''") {
        return None;
    }
    let lines: Vec<&str> = text.split('\n').map(str::trim).collect();
    Some(Cow::Owned(lines.join(" ")))
}

fn word_char(ch: char) -> bool {
    ch == '_' || crate::analysis::is_name_letter(ch)
}

/// Whether `expr`, itself included, holds an expression that `matches`.
fn any_expr(expr: &Expr, mut matches: impl FnMut(&Expr) -> bool) -> bool {
    let mut found = false;
    walk_expr(expr, &mut |inner| found |= matches(inner));
    found
}
