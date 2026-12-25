//! Whether a test call gets to the changed line at all (#20271).
//!
//! The boundary reader matched a call's literal argument against the changed
//! bound without asking whether that call ever evaluates the changed
//! condition. A call that an earlier arm or an earlier `return` takes, or one
//! that raises first, gives the same result on both versions whatever its
//! argument equals, so it is no boundary witness.
//!
//! The reading is syntax-backed and excludes a call only on proof:
//! - the owner is a function or method the call runs once (no decorator other
//!   than `staticmethod` / `classmethod`, no run beyond the test calls);
//! - the conditions on the way are the enclosing `if` / `elif` tests, the
//!   earlier arms of their chains and earlier `if`s whose taken arm ends in
//!   `return` / `raise`; each is evaluated by the guard reader, and one it
//!   cannot evaluate excludes nothing. Loops, `try`, `match` and `with`
//!   blocks are not followed;
//! - a call the test expects to raise (`pytest.raises`, `assertRaises`,
//!   `suppress`, a `try` with handlers) is excluded when it does not fit the
//!   signature, or when a step before the changed line may raise and no
//!   `raise` at or after that line names the expected exception.

use super::CallRow;
use super::setup_side::setup_side_owner_channel;
use crate::analysis::language::python::assertion_selection::PythonAssertionFocus;
use crate::analysis::language::python::guard_activation::GuardedArmGap;
use crate::analysis::language::python::guard_atoms::guard_condition_holds;
use crate::analysis::language::python::module_constants::{
    PythonModuleConstant, visit_exprs_in_statements, visit_statements,
};
use crate::analysis::language::python::module_parse::parse_module_shared;
use crate::analysis::language::python::owner_result_field::dedent;
use crate::analysis::language::python::range_activation::receiver_skip;
use crate::analysis::language::python::related_tests::PythonRelatedCandidate;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::{SourceText, line_for_range_start};
use crate::analysis::language::python::{PythonOwner, expr_full_name};
use crate::domain::ValueContext;
use crate::value_origins::LocatedValueFact as ValueFact;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// One condition on the way to the changed line and the result that keeps a
/// call from getting there.
#[derive(Clone, Debug)]
struct Atom {
    text: String,
    /// 0-based line of the condition's header.
    line: usize,
    blocks_when: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    EarlierArm,
    EarlierExit,
    Guard,
}

/// A call is kept off the line when every atom has its blocking result.
#[derive(Clone, Debug)]
struct Blocker {
    kind: Kind,
    atoms: Vec<Atom>,
}

/// Why a call does not get to the changed line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::language::python) enum Unreached {
    EarlierArm(String),
    EarlierExit(String),
    Guard(String),
    Signature,
    MayRaiseFirst,
}

impl Unreached {
    pub(in crate::analysis::language::python) fn describe(&self, owner: &str) -> String {
        match self {
            Self::EarlierArm(condition) => format!("an earlier arm (`{condition}`) takes it"),
            Self::EarlierExit(condition) => format!(
                "it leaves `{owner}` at the earlier `if {condition}` before the changed line"
            ),
            Self::Guard(condition) => {
                format!("the condition `{condition}` around the changed line keeps it out")
            }
            Self::Signature => format!(
                "it does not fit the signature of `{owner}` and the test expects it to raise"
            ),
            Self::MayRaiseFirst => format!(
                "the test expects it to raise and a step before the changed line in `{owner}` may raise first"
            ),
        }
    }
}

pub(in crate::analysis::language::python) struct ConditionReach<'a> {
    owner: &'a PythonOwner,
    source: &'a str,
    constants: &'a [PythonModuleConstant],
    function: ast::StmtFunctionDef,
    line: usize,
    blockers: Vec<Blocker>,
    /// Calls the tests expect to raise.
    raising: Vec<RaisingCall>,
}

/// A region of a related test in which the test expects an exception.
struct RaisingCall {
    file: std::path::PathBuf,
    lines: std::ops::RangeInclusive<usize>,
    expected: Vec<String>,
    /// Owner calls of the region that do not fit the signature, by line.
    misfits: Vec<usize>,
}

impl<'a> ConditionReach<'a> {
    /// None when the owner or the way to `line` cannot be read, which excludes
    /// no call.
    pub(in crate::analysis::language::python) fn read(
        owner: &'a PythonOwner,
        source: &'a str,
        line: usize,
        constants: &'a [PythonModuleConstant],
        candidates: &[PythonRelatedCandidate<'_>],
    ) -> Option<Self> {
        if owner
            .decorators
            .iter()
            .any(|name| !matches!(name.as_str(), "staticmethod" | "classmethod" | "async_def"))
            || owner.term_facts.runs_beyond_test_calls()
            || line < owner.start_line
            || line > owner.end_line
        {
            return None;
        }
        let function = owner_function(owner, source)?;
        let text = SourceText::new(source);
        let mut blockers = Vec::new();
        collect_blockers(&function.body, line, source, &text, &mut blockers);
        let raising = raising_calls(owner, &function, candidates);
        Some(Self {
            owner,
            source,
            constants,
            function,
            line,
            blockers,
            raising,
        })
    }

    fn holds(&self, atom: &Atom, row: &CallRow) -> Option<bool> {
        guard_condition_holds(
            self.owner,
            &atom.text,
            atom.line,
            row,
            self.constants,
            self.source,
        )
    }

    fn path_blocker(&self, row: &CallRow) -> Option<&Blocker> {
        self.blockers.iter().find(|blocker| {
            blocker
                .atoms
                .iter()
                .all(|atom| self.holds(atom, row) == Some(atom.blocks_when))
        })
    }

    /// Why `row`'s call is kept off the changed line, when the reading establishes it.
    pub(in crate::analysis::language::python) fn unreached(
        &self,
        row: &CallRow,
    ) -> Option<Unreached> {
        if let Some(blocker) = self.path_blocker(row) {
            let atom = blocker.atoms.last()?;
            let condition = atom.text.clone();
            return Some(match blocker.kind {
                Kind::EarlierArm => Unreached::EarlierArm(condition),
                Kind::EarlierExit => Unreached::EarlierExit(condition),
                Kind::Guard => Unreached::Guard(condition),
            });
        }
        let raising = self
            .raising
            .iter()
            .find(|call| call.file == row.file && call.lines.contains(&row.line))?;
        if raising.misfits.contains(&row.line) {
            return Some(Unreached::Signature);
        }
        (!self.plain_up_to_line(&self.function.body, row)
            && !self.raises_from_line(&raising.expected))
        .then_some(Unreached::MayRaiseFirst)
    }

    /// Whether a call binding only `name` to `value` is already kept off the
    /// line: then no added test can place that value there.
    pub(in crate::analysis::language::python) fn excludes_value(
        &self,
        name: &str,
        value: &str,
    ) -> bool {
        let row = CallRow {
            expansion: None,
            file: std::path::PathBuf::new(),
            line: 0,
            text: String::new(),
            bindings: [(
                name.to_string(),
                super::Binding {
                    value: value.to_string(),
                    from_default: false,
                },
            )]
            .into_iter()
            .collect(),
            elements: Default::default(),
            dict_keys: Default::default(),
        };
        self.path_blocker(&row).is_some()
    }

    /// True when the changed line sits in or under an `elif` arm, where an
    /// earlier arm can take a call first.
    pub(in crate::analysis::language::python) fn follows_an_earlier_arm(&self) -> bool {
        self.blockers
            .iter()
            .any(|blocker| blocker.kind == Kind::EarlierArm)
    }

    /// Whether no step the call runs before the changed line can raise.
    fn plain_up_to_line(&self, body: &[Stmt], row: &CallRow) -> bool {
        let text = SourceText::new(self.source);
        for stmt in body {
            let (start, end) = line_span(stmt, &text);
            if start > self.line {
                break;
            }
            if end < self.line {
                if !self.plain_step(stmt, row) {
                    return false;
                }
                continue;
            }
            let Stmt::If(found) = stmt else {
                return matches!(
                    stmt,
                    Stmt::Return(_) | Stmt::Assign(_) | Stmt::Expr(_) | Stmt::Raise(_)
                );
            };
            if self.line <= text.line_for_offset(usize::from(found.test.range().end())) {
                return true;
            }
            return match self.test_result(&found.test, row, &text) {
                Some(true) => self.plain_up_to_line(&found.body, row),
                Some(false) => self.plain_up_to_line(&found.orelse, row),
                None => false,
            };
        }
        true
    }

    fn plain_step(&self, stmt: &Stmt, row: &CallRow) -> bool {
        match stmt {
            Stmt::Pass(_) => true,
            Stmt::Expr(expr) => matches!(expr.value.as_ref(), Expr::Constant(_)),
            Stmt::Assign(assign) => {
                assign
                    .targets
                    .iter()
                    .all(|target| matches!(target, Expr::Name(_)))
                    && match assign.value.as_ref() {
                        Expr::Constant(_) => true,
                        Expr::Name(name) => self
                            .owner
                            .parameters
                            .iter()
                            .any(|parameter| parameter.name == name.id.as_str()),
                        _ => false,
                    }
            }
            Stmt::If(found) => {
                let text = SourceText::new(self.source);
                match self.test_result(&found.test, row, &text) {
                    Some(true) => found.body.iter().all(|inner| self.plain_step(inner, row)),
                    Some(false) => found.orelse.iter().all(|inner| self.plain_step(inner, row)),
                    None => false,
                }
            }
            _ => false,
        }
    }

    fn test_result(&self, test: &Expr, row: &CallRow, text: &SourceText<'_>) -> Option<bool> {
        let range = test.range();
        let atom = Atom {
            text: self
                .source
                .get(usize::from(range.start())..usize::from(range.end()))?
                .to_string(),
            line: line_for_range_start(text, range).checked_sub(1)?,
            blocks_when: true,
        };
        self.holds(&atom, row)
    }

    /// Whether a `raise` at or after the changed line names one of `expected`.
    fn raises_from_line(&self, expected: &[String]) -> bool {
        let text = SourceText::new(self.source);
        let mut found = false;
        visit_statements(&self.function.body, &mut |stmt| {
            if let Stmt::Raise(raise) = stmt
                && line_span(stmt, &text).0 >= self.line
                && let Some(exc) = raise.exc.as_deref()
            {
                let class = match exc {
                    Expr::Call(call) => call.func.as_ref(),
                    other => other,
                };
                found |= last_name(class)
                    .is_some_and(|name| expected.iter().any(|expected| expected == &name));
            }
        });
        found
    }
}

/// A changed line in or under an `elif` arm that every strong call is kept
/// off, at least one of them by an earlier arm. The guard reader reads an
/// `elif` condition alone, so a call an earlier arm takes looked like one that
/// enters (#20271).
pub(in crate::analysis::language::python) fn earlier_arm_gap(
    owner: &PythonOwner,
    source: &str,
    line: usize,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
) -> Option<GuardedArmGap> {
    // Only an `elif` chain has an earlier arm; most owners hold none.
    if !source
        .lines()
        .take(owner.end_line)
        .skip(owner.start_line.saturating_sub(1))
        .any(|line| line.trim_start().starts_with("elif"))
    {
        return None;
    }
    let constants = super::unrebound_constants(owner, candidates);
    let reach = ConditionReach::read(owner, source, line, &constants, candidates)?;
    if !reach.follows_an_earlier_arm() || setup_side_owner_channel(owner, candidates).is_some() {
        return None;
    }
    let (rows, gaps) =
        super::strong_owner_call_rows_expanding_loops(owner, &constants, candidates, focus);
    if rows.is_empty() || gaps {
        return None;
    }
    let mut taken = Vec::new();
    let mut conditions = Vec::new();
    for row in &rows {
        let blocker = reach.path_blocker(row)?;
        let condition = blocker.atoms.last()?.text.clone();
        if blocker.kind == Kind::EarlierArm {
            taken.push(condition.clone());
        }
        conditions.push(format!("not ({condition})"));
    }
    taken.sort();
    taken.dedup();
    conditions.sort();
    conditions.dedup();
    if taken.is_empty() {
        return None;
    }
    let mut observed_values: Vec<ValueFact> = rows
        .iter()
        .flat_map(|row| {
            row.bindings
                .iter()
                .filter(|(_, binding)| !binding.from_default)
                .map(|(parameter, binding)| ValueFact {
                    file: Some(row.file.clone()),
                    line: row.line,
                    text: row.text.clone(),
                    value: format!("{parameter} = {}", binding.value),
                    context: ValueContext::FunctionArgument,
                })
        })
        .collect();
    crate::analysis::classify::sort_value_facts(&mut observed_values);
    Some(GuardedArmGap {
        discriminator: conditions.join(" and "),
        observed_values,
        reason: format!(
            "every strong related test input is kept off the changed line, some by an earlier arm (`{}`); the changed line never executes under an observed input",
            taken.join("`, `")
        ),
        chained_receiver: false,
        no_input_runs: false,
    })
}

fn line_span(stmt: &Stmt, text: &SourceText<'_>) -> (usize, usize) {
    let range = stmt.range();
    (
        line_for_range_start(text, range),
        text.line_for_offset(usize::from(range.end()).saturating_sub(1)),
    )
}

fn owner_function(owner: &PythonOwner, source: &str) -> Option<ast::StmtFunctionDef> {
    // Shared, so a read per changed line does not copy the whole module.
    let parsed = parse_module_shared(Path::new(&owner.file), source).ok()?;
    let Mod::Module(module) = &*parsed else {
        return None;
    };
    let text = SourceText::new(source);
    let mut found = None;
    visit_statements(&module.body, &mut |stmt| {
        let function = match stmt {
            Stmt::FunctionDef(function) => function.clone(),
            Stmt::AsyncFunctionDef(function) => ast::StmtFunctionDef {
                range: function.range,
                name: function.name.clone(),
                args: function.args.clone(),
                body: function.body.clone(),
                decorator_list: function.decorator_list.clone(),
                returns: function.returns.clone(),
                type_comment: function.type_comment.clone(),
                type_params: function.type_params.clone(),
            },
            _ => return,
        };
        let (start, end) = line_span(stmt, &text);
        if function.name.as_str() == owner.name
            // A decorator may sit on either side of the owner's first line.
            && start <= owner.end_line
            && end >= owner.start_line
            && end <= owner.end_line
        {
            found = Some(function);
        }
    });
    found
}

/// Whether a block that ends like this never runs the statement after it.
fn always_exits(body: &[Stmt]) -> bool {
    match body.last() {
        Some(Stmt::Return(_) | Stmt::Raise(_)) => true,
        Some(Stmt::If(found)) => always_exits(&found.body) && always_exits(&found.orelse),
        _ => false,
    }
}

fn atom_for(test: &Expr, source: &str, text: &SourceText<'_>, blocks_when: bool) -> Option<Atom> {
    let range = test.range();
    Some(Atom {
        text: source
            .get(usize::from(range.start())..usize::from(range.end()))?
            .to_string(),
        line: line_for_range_start(text, range).checked_sub(1)?,
        blocks_when,
    })
}

/// The conditions that can keep a call off `line`, read along the `if`
/// statements that lead to it.
fn collect_blockers(
    body: &[Stmt],
    line: usize,
    source: &str,
    text: &SourceText<'_>,
    blockers: &mut Vec<Blocker>,
) {
    for stmt in body {
        let (start, end) = line_span(stmt, text);
        if start > line {
            return;
        }
        let Stmt::If(found) = stmt else {
            continue;
        };
        if end < line {
            exit_blockers(found, source, text, &mut Vec::new(), blockers);
            continue;
        }
        // The changed line is in this condition, on any line of it.
        if line <= text.line_for_offset(usize::from(found.test.range().end())) {
            return;
        }
        let in_body = found
            .body
            .first()
            .zip(found.body.last())
            .is_some_and(|(first, last)| {
                line_span(first, text).0 <= line && line <= line_span(last, text).1
            });
        if in_body {
            if let Some(atom) = atom_for(&found.test, source, text, false) {
                blockers.push(Blocker {
                    kind: Kind::Guard,
                    atoms: vec![atom],
                });
            }
            collect_blockers(&found.body, line, source, text, blockers);
        } else {
            // An `elif` header starts its own nested `if`; a plain `else:`
            // holds ordinary statements.
            let elif = matches!(found.orelse.as_slice(), [Stmt::If(next)]
            if source
                .get(usize::from(next.range.start())..)
                .is_some_and(|rest| rest.starts_with("elif")));
            if let Some(atom) = atom_for(&found.test, source, text, true) {
                blockers.push(Blocker {
                    kind: if elif { Kind::EarlierArm } else { Kind::Guard },
                    atoms: vec![atom],
                });
            }
            collect_blockers(&found.orelse, line, source, text, blockers);
        }
        return;
    }
}

/// Each arm of an earlier `if` chain that always leaves the owner blocks the
/// calls that take it.
fn exit_blockers(
    found: &ast::StmtIf,
    source: &str,
    text: &SourceText<'_>,
    before: &mut Vec<Atom>,
    blockers: &mut Vec<Blocker>,
) {
    let Some(taken) = atom_for(&found.test, source, text, true) else {
        return;
    };
    let skipped = Atom {
        blocks_when: false,
        ..taken.clone()
    };
    if always_exits(&found.body) {
        let mut atoms = before.clone();
        atoms.push(taken);
        blockers.push(Blocker {
            kind: Kind::EarlierExit,
            atoms,
        });
    }
    before.push(skipped);
    match found.orelse.as_slice() {
        [Stmt::If(next)] => exit_blockers(next, source, text, before, blockers),
        other if always_exits(other) => blockers.push(Blocker {
            kind: Kind::EarlierExit,
            atoms: before.clone(),
        }),
        _ => {}
    }
}

fn last_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => Some(attribute.attr.to_string()),
        _ => None,
    }
}

fn expected_names(expr: &Expr) -> Vec<String> {
    match expr {
        Expr::Tuple(tuple) => tuple.elts.iter().filter_map(last_name).collect(),
        other => last_name(other).into_iter().collect(),
    }
}

/// The expected exceptions of a call that says an exception is expected. The
/// callable form (`raises(E, f, x)`) needs no read: its result is discarded.
fn raises_call(expr: &Expr) -> Option<Vec<String>> {
    let Expr::Call(call) = expr else {
        return None;
    };
    let name = last_name(&call.func)?;
    if !matches!(
        name.as_str(),
        "raises" | "assertRaises" | "assertRaisesRegex" | "assertRaisesRegexp" | "suppress"
    ) {
        return None;
    }
    let expected = if name == "suppress" {
        call.args.iter().flat_map(expected_names).collect()
    } else {
        call.args.first().map(expected_names).unwrap_or_default()
    };
    Some(expected)
}

fn raising_calls(
    owner: &PythonOwner,
    function: &ast::StmtFunctionDef,
    candidates: &[PythonRelatedCandidate<'_>],
) -> Vec<RaisingCall> {
    let mut found = Vec::new();
    for candidate in candidates {
        let test = candidate.test;
        if !["raises", "Raises", "suppress", "except"]
            .iter()
            .any(|word| test.body_text.contains(word))
        {
            continue;
        }
        let body_text = dedent(&test.body_text);
        let Ok(Mod::Module(module)) = parse_module_result(&test.file, &body_text) else {
            continue;
        };
        let text = SourceText::new(&body_text);
        let file_line = |line: usize| test.line + line - 1;
        let mut regions: Vec<(&[Stmt], Vec<String>)> = Vec::new();
        let mut statements = Vec::new();
        visit_statements(&module.body, &mut |stmt| statements.push(stmt.clone()));
        for stmt in &statements {
            match stmt {
                Stmt::With(with) => {
                    if let Some(expected) = with
                        .items
                        .iter()
                        .find_map(|item| raises_call(&item.context_expr))
                    {
                        regions.push((&with.body, expected));
                    }
                }
                Stmt::Try(found_try) if !found_try.handlers.is_empty() => {
                    let expected = found_try
                        .handlers
                        .iter()
                        .flat_map(|handler| {
                            let ast::ExceptHandler::ExceptHandler(handler) = handler;
                            handler
                                .type_
                                .as_deref()
                                .map(expected_names)
                                .unwrap_or_default()
                        })
                        .collect();
                    regions.push((&found_try.body, expected));
                }
                _ => {}
            }
        }
        for (body, expected) in regions {
            let (Some(first), Some(last)) = (body.first(), body.last()) else {
                continue;
            };
            let lines = file_line(line_span(first, &text).0)..=file_line(line_span(last, &text).1);
            let mut misfits = Vec::new();
            visit_exprs_in_statements(body, &mut |expr| {
                if let Expr::Call(call) = expr
                    && calls_owner(owner, &call.func)
                    && !fits_signature(owner, function, &call.args, &call.keywords)
                {
                    misfits.push(file_line(line_for_range_start(&text, call.range)));
                }
            });
            found.push(RaisingCall {
                file: test.file.clone(),
                lines,
                expected,
                misfits,
            });
        }
    }
    found
}

/// Whether `func` spells the owner by name. A call through the class name
/// passes the receiver itself, so its argument count is not read.
fn calls_owner(owner: &PythonOwner, func: &Expr) -> bool {
    if last_name(func).as_deref() != Some(owner.name.as_str()) {
        return false;
    }
    let class = owner.class_path.rsplit('.').next().unwrap_or_default();
    !matches!(func, Expr::Attribute(attribute)
        if !class.is_empty()
            && expr_full_name(&attribute.value)
                .is_some_and(|name| name.rsplit('.').next() == Some(class)))
}

/// False only for an argument list Python rejects before the body runs.
fn fits_signature(
    owner: &PythonOwner,
    function: &ast::StmtFunctionDef,
    args: &[Expr],
    keywords: &[ast::Keyword],
) -> bool {
    let Some(skip) = receiver_skip(owner) else {
        return true;
    };
    if args.iter().any(|arg| matches!(arg, Expr::Starred(_)))
        || keywords.iter().any(|keyword| keyword.arg.is_none())
    {
        return true;
    }
    let signature = &function.args;
    let positional: Vec<_> = signature
        .posonlyargs
        .iter()
        .chain(&signature.args)
        .skip(skip)
        .collect();
    if args.len() > positional.len() && signature.vararg.is_none() {
        return false;
    }
    let by_position = args.len().min(positional.len());
    let by_keyword: Vec<&str> = keywords
        .iter()
        .filter_map(|keyword| keyword.arg.as_ref().map(|name| name.as_str()))
        .collect();
    let positional_only = signature.posonlyargs.len().saturating_sub(skip);
    for name in &by_keyword {
        let slot = positional
            .iter()
            .position(|parameter| parameter.def.arg.as_str() == *name)
            .filter(|index| *index >= positional_only);
        let known = slot.is_some()
            || signature
                .kwonlyargs
                .iter()
                .any(|parameter| parameter.def.arg.as_str() == *name);
        if slot.is_some_and(|index| index < by_position) || (!known && signature.kwarg.is_none()) {
            return false;
        }
    }
    positional
        .iter()
        .enumerate()
        .skip(by_position)
        .all(|(index, parameter)| {
            parameter.default.is_some()
                || (index >= positional_only && by_keyword.contains(&parameter.def.arg.as_str()))
        })
        && signature.kwonlyargs.iter().all(|parameter| {
            parameter.default.is_some() || by_keyword.contains(&parameter.def.arg.as_str())
        })
}
