//! Reach through the readers of a module-level data table (#16975).
//!
//! `RULES = [("quiz", "quizzes"), ...]` has no callable owner: an edit to a
//! row sits at module scope, so the `<module>` owner related only tests that
//! import the module by name proximity, or none, and a changed row read
//! through `plural()` read `no_static_path` with the false reason that no test
//! reaches it. Python evaluates the table when the module is imported, and a
//! function that loads the table by name reads the edited row when it runs.
//!
//! This pass relates a test to the table through a reader, as reach only:
//!
//! - the changed line lies inside the one module-scope `NAME = <list, tuple,
//!   set or dict literal>` (or annotated) statement, and `NAME` is bound once
//!   with no `global`, walrus, attribute write, star import or dynamic
//!   namespace writer that could rebind it;
//! - a reader is a unique top-level function of the same file whose own scope
//!   loads the bare name `NAME`: it neither binds the name (parameter, local,
//!   loop, `with`, `except`, comprehension target, `global`) nor nests a
//!   `def`, `class` or `lambda`, which may shadow it;
//! - a test is related when it calls a reader by the direct-call rules, or
//!   calls a same-module caller of a reader through the existing bounded
//!   helper-caller walk. The relation is the weak `helper_owner_call`: reach
//!   evidence only, never an oracle. Which row a test selects is not read, so
//!   an edit to a row no test input selects is reached but not credited.
//!
//! Anything else (a table nobody reads, a reader no test reaches, a shadowing
//! reader, a table built by a call or comprehension, a method reader) leaves
//! the existing result untouched.

use super::module_constants::{
    ModuleBindingFacts, function_bound_names, mentions_identifier, visit_exprs_in_statements,
};
use super::module_value::REFLECTIVE_SPELLINGS;
use super::related_tests::{
    HelperOwnerCallCandidate, PythonRelatedCandidate, PythonRelationKind,
    helper_owner_is_unique_top_level_function,
};
use super::source_facts::parse_module_result;
use super::source_utils::{SourceText, line_for_range_end, line_for_range_start, text_for_range};
use super::table_reads::unsafe_table_uses_iterated;
use super::{PythonOwner, PythonTest};
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};

/// The module-scope table whose literal contains `line`, when it is a stable
/// binding: the table name and the same-file functions that read it.
pub(super) fn table_readers<'o>(
    owner: &PythonOwner,
    line: usize,
    source: &str,
    owners: &'o [PythonOwner],
    all_tests: &[PythonTest],
) -> Vec<&'o PythonOwner> {
    if !owner.is_module_owner() {
        return Vec::new();
    }
    let Ok(Mod::Module(module)) = parse_module_result(&owner.file, source) else {
        return Vec::new();
    };
    let text = SourceText::new(source);
    let Some((table, first_line)) = module
        .body
        .iter()
        .find_map(|stmt| table_name_at(&text, stmt, line))
    else {
        return Vec::new();
    };
    if !ModuleBindingFacts::of(source, &module.body).bound_once(&table) {
        return Vec::new();
    }
    // A file or test that rebinds, writes or names the table can change what
    // any reader sees. A reflective file elsewhere that never names it does
    // not: reach is still real, and the finding stays weak.
    if owner.foreign_writes.may_rewrite_named(&table, &owner.file)
        || REFLECTIVE_SPELLINGS
            .iter()
            .any(|spelling| mentions_identifier(source, spelling))
        || !unsafe_table_uses_iterated(source, &|word| word == table, Some(first_line)).is_empty()
        || owner.foreign_writes.may_replace_reader_code()
        || all_tests
            .iter()
            .any(|test| test.constant_rebinding.attributes.contains(&table))
    {
        return Vec::new();
    }
    let mut readers = Vec::new();
    for stmt in &module.body {
        let (name, args, body) = match stmt {
            Stmt::FunctionDef(function) => (&function.name, &function.args, &function.body),
            Stmt::AsyncFunctionDef(function) => (&function.name, &function.args, &function.body),
            _ => continue,
        };
        if !reads_table(args, body, &table, &text_for_range(source, stmt.range())) {
            continue;
        }
        if let Some(reader) = owners.iter().find(|candidate| {
            candidate.file == owner.file
                && candidate.name == name.as_str()
                && helper_owner_is_unique_top_level_function(candidate, owners)
        }) {
            readers.push(reader);
        }
    }
    readers
}

/// The name a literal table statement binds when `line` falls inside it.
fn table_name_at(text: &SourceText<'_>, stmt: &Stmt, line: usize) -> Option<(String, usize)> {
    let (target, value) = match stmt {
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [target] => (target, assign.value.as_ref()),
            _ => return None,
        },
        Stmt::AnnAssign(assign) if assign.simple => {
            (assign.target.as_ref(), assign.value.as_deref()?)
        }
        _ => return None,
    };
    let Expr::Name(name) = target else {
        return None;
    };
    if !matches!(
        value,
        Expr::List(_) | Expr::Tuple(_) | Expr::Set(_) | Expr::Dict(_)
    ) {
        return None;
    }
    let first = line_for_range_start(text, stmt.range());
    let last = line_for_range_end(text, stmt.range());
    (first <= line && line <= last).then(|| (name.id.to_string(), first))
}

/// Whether a function's own scope loads the bare name `table` without binding
/// it anywhere in that scope, and nests no scope that may shadow it.
fn reads_table(args: &ast::Arguments, body: &[Stmt], table: &str, function_text: &str) -> bool {
    let Some(bound) = function_bound_names(args, body, function_text) else {
        return false;
    };
    if bound.iter().any(|name| name == table) {
        return false;
    }
    let mut loads = false;
    let mut stores = false;
    visit_exprs_in_statements(body, &mut |expr| {
        if let Expr::Name(name) = expr
            && name.id.as_str() == table
        {
            match name.ctx {
                ast::ExprContext::Load => loads = true,
                _ => stores = true,
            }
        }
    });
    loads && !stores
}

type ReaderScan<'a> = (
    Vec<PythonRelatedCandidate<'a>>,
    Vec<HelperOwnerCallCandidate<'a>>,
);

/// Reach-only candidates for the tests that call a reader or a same-module
/// caller of one. `scan` supplies the per-reader direct and caller scans, so
/// the run's memo is shared with the ordinary relation path.
pub(super) fn table_reader_candidates<'a>(
    readers: &[&PythonOwner],
    scan: &mut dyn FnMut(&PythonOwner) -> ReaderScan<'a>,
) -> Vec<PythonRelatedCandidate<'a>> {
    let mut found: Vec<PythonRelatedCandidate<'a>> = Vec::new();
    let mut push = |test: &'a PythonTest, reader: &PythonOwner| {
        if !calls_with_string_or_named_arguments(&test.body_text, &reader.name) {
            return;
        }
        if !found
            .iter()
            .any(|candidate| std::ptr::eq(candidate.test, test))
        {
            found.push(PythonRelatedCandidate {
                test,
                relation: PythonRelationKind::HelperOwnerCall,
            });
        }
    };
    for reader in readers {
        let (direct, callers) = scan(reader);
        for candidate in direct {
            if candidate.relation.uses_oracle() {
                push(candidate.test, reader);
            }
        }
        for helper in callers {
            if !helper.cross_module {
                push(helper.candidate.test, reader);
            }
        }
    }
    found
}

/// Whether every direct call of `reader` in `body` passes arguments that may be
/// table keys: a string literal, a name or no argument. A number, bool, `None`
/// or container literal is a key type the table's rows are not matched
/// against (`price(True)` selects the integer entry 1, `price(5)` raises), so
/// the reach to the edited row is not established and the reader is not
/// followed (#16975). A caller of a reader is checked by the same text rule on
/// the reader's name only, which is the conservative direction: a test that
/// never spells the reader is not refused.
fn calls_with_string_or_named_arguments(body: &str, reader: &str) -> bool {
    let needle = format!("{reader}(");
    body.match_indices(&needle).all(|(at, _)| {
        let preceded_by_name = body[..at]
            .chars()
            .next_back()
            .is_some_and(|ch| ch.is_alphanumeric() || ch == '_');
        if preceded_by_name {
            return true;
        }
        let rest = body[at + needle.len()..].trim_start();
        let Some(first) = rest.chars().next() else {
            return false;
        };
        if first == ')' || first == '"' || first == '\'' {
            return true;
        }
        if !(first.is_alphabetic() || first == '_') {
            return false;
        }
        let word: String = rest
            .chars()
            .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
            .collect();
        !matches!(word.as_str(), "True" | "False" | "None")
    })
}
