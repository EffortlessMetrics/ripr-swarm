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
//!   `return` / `raise`; one the reader cannot evaluate excludes nothing.
//!   Loops, `try`, `match` and `with` blocks are not followed;
//! - a raise before the changed line counts only when this call is shown to
//!   raise there: its arguments do not fit the signature, or a reached step
//!   does arithmetic no value of the argument's type supports (`k += 1` with
//!   `k` a string or `None`). What a test expects to raise is not read.
//!
//! This is a second earlier-exit reader beside the one #20995 adds in
//! `guard_activation/earlier_exits.rs`. Once that lands, the earlier-`if`
//! exits here (`Step::ExitChain`) should delegate to it.

use super::CallRow;
use super::setup_side::setup_side_owner_channel;
use crate::analysis::language::python::arm_activation::{ScalarKind, scalar_kind};
use crate::analysis::language::python::assertion_selection::PythonAssertionFocus;
use crate::analysis::language::python::guard_activation::{
    GuardedArmGap, KEPT_OFF_REASON, compare_literal_values,
};
use crate::analysis::language::python::guard_atoms::guard_condition_holds;
use crate::analysis::language::python::module_constants::{
    PythonModuleConstant, body_bound_names, visit_exprs_in_statements, visit_statements,
};
use crate::analysis::language::python::module_parse::parse_module_shared;
use crate::analysis::language::python::owner_result_field::dedent;
use crate::analysis::language::python::range_activation::receiver_skip;
use crate::analysis::language::python::related_tests::PythonRelatedCandidate;
use crate::analysis::language::python::source_facts::parse_module_result;
use crate::analysis::language::python::source_utils::{SourceText, line_for_range_start};
use crate::analysis::language::python::{PythonOwner, PythonTest, expr_full_name};
use crate::domain::ValueContext;
use crate::value_origins::LocatedValueFact as ValueFact;
use rustpython_parser::ast::{self, Expr, Mod, Ranged, Stmt};
use std::path::Path;

/// Conditions the guard reader is asked about per call. Each such read scans
/// the owner, so a longer path is left unread (and excludes nothing).
const GUARD_READS_PER_CALL: usize = 64;

/// One side of a comparison this module evaluates itself.
#[derive(Clone, Debug)]
enum Side {
    /// A parameter no statement of the owner binds again.
    Parameter(String),
    Literal(String),
}

/// One condition on the way to the changed line.
#[derive(Clone, Debug)]
struct Atom {
    text: String,
    /// 0-based line of the condition's header.
    line: usize,
    /// Set for `side <op> side`, which needs no scan of the owner.
    plain: Option<(Side, &'static str, Side)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    EarlierArm,
    EarlierExit,
    Guard,
}

/// What a call must get past, in source order.
#[derive(Debug)]
enum Step {
    /// The call is kept off when `atom` is `blocks_when`.
    Require {
        kind: Kind,
        atom: Atom,
        blocks_when: bool,
    },
    /// An earlier `if` chain: the call leaves when the arm it takes ends in
    /// `return` / `raise`. Each arm is (condition, whether it leaves).
    ExitChain {
        arms: Vec<(Atom, bool)>,
        else_leaves: bool,
    },
}

/// Why a call does not get to the changed line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis::language::python) enum Unreached {
    EarlierArm(String),
    EarlierExit(String),
    Guard(String),
    Signature,
    RaisesFirst(String),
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
                "it does not fit the signature of `{owner}`, so it raises before the body runs"
            ),
            Self::RaisesFirst(step) => format!(
                "`{step}` raises a `TypeError` for its argument before the changed line in `{owner}`"
            ),
        }
    }
}

pub(in crate::analysis::language::python) struct ConditionReach<'a> {
    owner: &'a PythonOwner,
    source: &'a str,
    text: SourceText<'a>,
    constants: &'a [PythonModuleConstant],
    function: ast::StmtFunctionDef,
    line: usize,
    /// Parameters no statement of the owner binds again.
    stable: Vec<&'a str>,
    steps: Vec<Step>,
    /// Test lines whose every owner call Python rejects before the body.
    misfits: Vec<(std::path::PathBuf, usize)>,
}

/// How a walk of the statements before the changed line ended.
enum Walk {
    Raises(String),
    Stop,
    Past,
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
        let bound = body_bound_names(&function.body);
        let stable: Vec<&'a str> = owner
            .parameters
            .iter()
            .map(|parameter| parameter.name.as_str())
            .filter(|name| {
                bound
                    .as_ref()
                    .is_some_and(|bound| !bound.iter().any(|other| other == name))
            })
            .collect();
        let reader = Conditions {
            source,
            text: &text,
            stable: &stable,
        };
        let mut steps = Vec::new();
        reader.collect(&function.body, line, &mut steps);
        let misfits = misfit_calls(owner, &function, candidates);
        Some(Self {
            owner,
            source,
            text,
            constants,
            function,
            line,
            stable,
            steps,
            misfits,
        })
    }

    fn holds(&self, atom: &Atom, row: &CallRow, reads: &mut usize) -> Option<bool> {
        #[cfg(test)]
        ATOM_READS.with(|count| count.set(count.get() + 1));
        if let Some((left, op, right)) = &atom.plain {
            let value = |side: &Side| match side {
                Side::Parameter(name) => row
                    .bindings
                    .get(name.as_str())
                    .map(|binding| binding.value.clone()),
                Side::Literal(literal) => Some(literal.clone()),
            };
            return compare_literal_values(&value(left)?, op, &value(right)?);
        }
        *reads += 1;
        if *reads > GUARD_READS_PER_CALL {
            return None;
        }
        #[cfg(test)]
        GUARD_READS.with(|count| count.set(count.get() + 1));
        guard_condition_holds(
            self.owner,
            &atom.text,
            atom.line,
            row,
            self.constants,
            self.source,
        )
    }

    fn path_blocker(&self, row: &CallRow) -> Option<(Kind, &str)> {
        let mut reads = 0;
        for step in &self.steps {
            match step {
                Step::Require {
                    kind,
                    atom,
                    blocks_when,
                } => {
                    if self.holds(atom, row, &mut reads) == Some(*blocks_when) {
                        return Some((*kind, &atom.text));
                    }
                }
                Step::ExitChain { arms, else_leaves } => {
                    let mut all_false = true;
                    for (atom, leaves) in arms {
                        match self.holds(atom, row, &mut reads) {
                            Some(false) => continue,
                            Some(true) if *leaves => {
                                return Some((Kind::EarlierExit, &atom.text));
                            }
                            _ => {
                                all_false = false;
                                break;
                            }
                        }
                    }
                    if all_false
                        && *else_leaves
                        && let Some((atom, _)) = arms.last()
                    {
                        return Some((Kind::EarlierExit, &atom.text));
                    }
                }
            }
        }
        None
    }

    /// Why `row`'s call is kept off the changed line, when the reading establishes it.
    pub(in crate::analysis::language::python) fn unreached(
        &self,
        row: &CallRow,
    ) -> Option<Unreached> {
        if let Some((kind, condition)) = self.path_blocker(row) {
            let condition = condition.to_string();
            return Some(match kind {
                Kind::EarlierArm => Unreached::EarlierArm(condition),
                Kind::EarlierExit => Unreached::EarlierExit(condition),
                Kind::Guard => Unreached::Guard(condition),
            });
        }
        if self
            .misfits
            .iter()
            .any(|(file, line)| *line == row.line && *file == row.file)
        {
            return Some(Unreached::Signature);
        }
        match self.raises_first(&self.function.body, row, &mut Vec::new(), &mut 0) {
            Walk::Raises(step) => Some(Unreached::RaisesFirst(step)),
            Walk::Stop | Walk::Past => None,
        }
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
            call_start: None,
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
            lengths: Default::default(),
        };
        self.path_blocker(&row).is_some()
    }

    /// Whether no number gets past the conditions above the line.
    pub(in crate::analysis::language::python) fn no_number_runs(&self) -> bool {
        self.way_in().is_some_and(|(_, none)| none)
    }

    /// The conditions an input must meet to run the changed line, as one
    /// condition, and whether no number meets them. None when the way in is
    /// more than plain comparisons of unrebound parameters with literals: an
    /// earlier exit, a rebound name or a compound condition would make the
    /// text name inputs that do not run the line.
    fn way_in(&self) -> Option<(String, bool)> {
        let mut required: Vec<(&Atom, bool)> = Vec::new();
        for step in &self.steps {
            let Step::Require {
                atom, blocks_when, ..
            } = step
            else {
                return None;
            };
            atom.plain.as_ref()?;
            required.push((atom, !*blocks_when));
        }
        let text = required
            .iter()
            .map(|(atom, wanted)| {
                if *wanted {
                    atom.text.clone()
                } else {
                    format!("not ({})", atom.text)
                }
            })
            .collect::<Vec<_>>()
            .join(" and ");
        Some((text, no_number_meets(&required)))
    }

    /// True when the changed line sits in or under an `elif` arm, where an
    /// earlier arm can take a call first.
    pub(in crate::analysis::language::python) fn follows_an_earlier_arm(&self) -> bool {
        self.steps.iter().any(|step| {
            matches!(
                step,
                Step::Require {
                    kind: Kind::EarlierArm,
                    ..
                }
            )
        })
    }

    /// Follows the statements `row`'s call runs before the changed line until
    /// one is shown to raise. A statement that may leave or that hides what it
    /// binds ends the walk.
    fn raises_first(
        &self,
        body: &[Stmt],
        row: &CallRow,
        rebound: &mut Vec<String>,
        reads: &mut usize,
    ) -> Walk {
        for stmt in body {
            let (start, end) = line_span(stmt, &self.text);
            if start > self.line {
                return Walk::Stop;
            }
            if end >= self.line {
                let Stmt::If(found) = stmt else {
                    return Walk::Stop;
                };
                if self.line
                    <= self
                        .text
                        .line_for_offset(usize::from(found.test.range().end()))
                {
                    return Walk::Stop;
                }
                return match self.test_result(&found.test, row, reads) {
                    Some(true) => self.raises_first(&found.body, row, rebound, reads),
                    Some(false) => self.raises_first(&found.orelse, row, rebound, reads),
                    None => Walk::Stop,
                };
            }
            let step = match stmt {
                Stmt::Return(_) | Stmt::Raise(_) => return Walk::Stop,
                Stmt::AugAssign(assign) => match assign.target.as_ref() {
                    Expr::Name(name) => {
                        self.unsupported(name.id.as_str(), &assign.op, &assign.value, row, rebound)
                    }
                    _ => false,
                },
                Stmt::Assign(assign) => self.unsupported_value(&assign.value, row, rebound),
                Stmt::AnnAssign(assign) => assign
                    .value
                    .as_deref()
                    .is_some_and(|value| self.unsupported_value(value, row, rebound)),
                Stmt::Expr(expr) => self.unsupported_value(&expr.value, row, rebound),
                Stmt::If(found) => match self.test_result(&found.test, row, reads) {
                    Some(taken) => {
                        let arm = if taken { &found.body } else { &found.orelse };
                        match self.raises_first(arm, row, rebound, reads) {
                            Walk::Past => continue,
                            other => return other,
                        }
                    }
                    None if returns(std::slice::from_ref(stmt)) => return Walk::Stop,
                    None => false,
                },
                _ if returns(std::slice::from_ref(stmt)) => return Walk::Stop,
                _ => false,
            };
            if step {
                let range = stmt.range();
                return self
                    .source
                    .get(usize::from(range.start())..usize::from(range.end()))
                    .map_or(Walk::Stop, |text| Walk::Raises(text.to_string()));
            }
            let Some(names) = body_bound_names(std::slice::from_ref(stmt)) else {
                return Walk::Stop;
            };
            rebound.extend(names);
        }
        Walk::Past
    }

    fn unsupported_value(&self, value: &Expr, row: &CallRow, rebound: &[String]) -> bool {
        let Expr::BinOp(found) = value else {
            return false;
        };
        match (found.left.as_ref(), found.right.as_ref()) {
            (Expr::Name(name), other) => {
                self.unsupported(name.id.as_str(), &found.op, other, row, rebound)
            }
            // `1 % "a"` and `1 * "a"` read the same as the forms above; only
            // the operators that reject both orders are asked here.
            (other, Expr::Name(name)) if !matches!(found.op, ast::Operator::Mod) => {
                self.unsupported(name.id.as_str(), &found.op, other, row, rebound)
            }
            _ => false,
        }
    }

    /// Whether `name <op> number` raises for what the call binds to the
    /// parameter `name`: `None` supports no arithmetic, and a string only
    /// repetition and formatting.
    fn unsupported(
        &self,
        name: &str,
        op: &ast::Operator,
        number: &Expr,
        row: &CallRow,
        rebound: &[String],
    ) -> bool {
        use ast::Operator;
        let numeric = matches!(
            number,
            Expr::Constant(constant)
                if matches!(constant.value, ast::Constant::Int(_) | ast::Constant::Float(_))
        );
        if !numeric
            || rebound.iter().any(|other| other == name)
            || !self
                .owner
                .parameters
                .iter()
                .any(|parameter| parameter.name == name)
        {
            return false;
        }
        match row
            .bindings
            .get(name)
            .and_then(|binding| scalar_kind(&binding.value))
        {
            Some(ScalarKind::None) => true,
            Some(ScalarKind::Str) => !matches!(op, Operator::Mult | Operator::Mod),
            _ => false,
        }
    }

    fn test_result(&self, test: &Expr, row: &CallRow, reads: &mut usize) -> Option<bool> {
        let conditions = Conditions {
            source: self.source,
            text: &self.text,
            stable: &self.stable,
        };
        self.holds(&conditions.atom(test)?, row, reads)
    }
}

/// Whether no number meets every condition, each read as wanted. Only
/// comparisons of one parameter with whole numbers are decided, and one must
/// be wanted in a way a NaN never meets: an ordering or `==` true, or `!=`
/// false. Between two neighbouring whole
/// numbers such conditions do not change, so the bounds, their neighbours and
/// the halves between them stand for every number.
fn no_number_meets(required: &[(&Atom, bool)]) -> bool {
    let mut parameter = None;
    // Each condition as `parameter <op> bound`.
    let mut orderings = Vec::new();
    for (atom, wanted) in required {
        let (name, op, literal) = match &atom.plain {
            Some((Side::Parameter(name), op, Side::Literal(literal))) => (name, *op, literal),
            Some((Side::Literal(literal), op, Side::Parameter(name))) => (
                name,
                match *op {
                    "<" => ">",
                    "<=" => ">=",
                    ">" => "<",
                    ">=" => "<=",
                    other => other,
                },
                literal,
            ),
            _ => return false,
        };
        if !matches!(op, "<" | "<=" | ">" | ">=" | "==" | "!=") {
            return false;
        }
        let Ok(bound) = literal.parse::<i64>() else {
            return false;
        };
        if parameter.replace(name).is_some_and(|other| other != name) {
            return false;
        }
        orderings.push((op, i128::from(bound), *wanted));
    }
    if !orderings
        .iter()
        .any(|(op, _, wanted)| *wanted == (*op != "!="))
    {
        return false;
    }
    !orderings.iter().any(|(_, bound, _)| {
        (2 * bound - 2..=2 * bound + 2).any(|doubled| {
            let whole = doubled.div_euclid(2);
            let value = if doubled % 2 == 0 {
                whole.to_string()
            } else if whole >= 0 {
                format!("{whole}.5")
            } else {
                format!("-{}.5", -whole - 1)
            };
            orderings.iter().all(|(op, bound, wanted)| {
                compare_literal_values(&value, op, &bound.to_string()) == Some(*wanted)
            })
        })
    })
}

fn returns(body: &[Stmt]) -> bool {
    let mut found = false;
    visit_statements(body, &mut |stmt| found |= matches!(stmt, Stmt::Return(_)));
    found
}

struct Conditions<'a, 't> {
    source: &'a str,
    text: &'t SourceText<'a>,
    stable: &'t [&'t str],
}

impl Conditions<'_, '_> {
    fn atom(&self, test: &Expr) -> Option<Atom> {
        let range = test.range();
        let plain = match test {
            Expr::Compare(compare) => {
                match (compare.ops.as_slice(), compare.comparators.as_slice()) {
                    ([op], [right]) => operator(op)
                        .and_then(|op| Some((self.side(&compare.left)?, op, self.side(right)?))),
                    _ => None,
                }
            }
            _ => None,
        };
        Some(Atom {
            text: self
                .source
                .get(usize::from(range.start())..usize::from(range.end()))?
                .to_string(),
            line: line_for_range_start(self.text, range).checked_sub(1)?,
            plain,
        })
    }

    fn side(&self, expr: &Expr) -> Option<Side> {
        if let Expr::Name(name) = expr {
            return self
                .stable
                .contains(&name.id.as_str())
                .then(|| Side::Parameter(name.id.to_string()));
        }
        let range = expr.range();
        super::literal_value(
            self.source
                .get(usize::from(range.start())..usize::from(range.end()))?,
        )
        .map(Side::Literal)
    }

    /// The steps along the `if` statements that lead to `line`.
    fn collect(&self, body: &[Stmt], line: usize, steps: &mut Vec<Step>) {
        for stmt in body {
            let (start, end) = line_span(stmt, self.text);
            if start > line {
                return;
            }
            let Stmt::If(found) = stmt else {
                continue;
            };
            if end < line {
                steps.extend(self.exit_chain(found));
                continue;
            }
            // The changed line is in this condition, on any line of it.
            if line
                <= self
                    .text
                    .line_for_offset(usize::from(found.test.range().end()))
            {
                return;
            }
            let in_body = found
                .body
                .first()
                .zip(found.body.last())
                .is_some_and(|(first, last)| {
                    line_span(first, self.text).0 <= line && line <= line_span(last, self.text).1
                });
            // An `elif` header starts its own nested `if`; a plain `else:`
            // holds ordinary statements.
            let elif = matches!(found.orelse.as_slice(), [Stmt::If(next)]
                if self
                    .source
                    .get(usize::from(next.range.start())..)
                    .is_some_and(|rest| rest.starts_with("elif")));
            if let Some(atom) = self.atom(&found.test) {
                steps.push(Step::Require {
                    kind: if !in_body && elif {
                        Kind::EarlierArm
                    } else {
                        Kind::Guard
                    },
                    atom,
                    blocks_when: !in_body,
                });
            }
            let inner = if in_body { &found.body } else { &found.orelse };
            self.collect(inner, line, steps);
            return;
        }
    }

    fn exit_chain(&self, mut found: &ast::StmtIf) -> Option<Step> {
        let mut arms = Vec::new();
        let else_leaves = loop {
            let Some(atom) = self.atom(&found.test) else {
                break false;
            };
            arms.push((atom, always_exits(&found.body)));
            match found.orelse.as_slice() {
                [Stmt::If(next)] => found = next,
                other => break always_exits(other),
            }
        };
        (else_leaves || arms.iter().any(|(_, leaves)| *leaves))
            .then_some(Step::ExitChain { arms, else_leaves })
    }
}

fn operator(op: &ast::CmpOp) -> Option<&'static str> {
    match op {
        ast::CmpOp::Eq => Some("=="),
        ast::CmpOp::NotEq => Some("!="),
        ast::CmpOp::Lt => Some("<"),
        ast::CmpOp::LtE => Some("<="),
        ast::CmpOp::Gt => Some(">"),
        ast::CmpOp::GtE => Some(">="),
        _ => None,
    }
}

/// A changed line in or under an `elif` arm that every strong call is kept
/// off, at least one of them by an earlier arm. The guard reader reads an
/// `elif` condition alone, so a call an earlier arm takes looked like one that
/// enters (#20271). `tests` is every test read, so a use of the owner that no
/// row covers leaves the verdict alone.
pub(in crate::analysis::language::python) fn earlier_arm_gap(
    owner: &PythonOwner,
    source: &str,
    line: usize,
    candidates: &[PythonRelatedCandidate<'_>],
    focus: &PythonAssertionFocus,
    tests: &[PythonTest],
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
    for row in &rows {
        let (kind, condition) = reach.path_blocker(row)?;
        if kind == Kind::EarlierArm {
            taken.push(condition.to_string());
        }
    }
    taken.sort();
    taken.dedup();
    // The whole way in, or nothing: an input that gets past the earlier arm
    // must still meet the arm's own condition, so what kept each call out may
    // name an input that does not run the line.
    let (way_in, no_input_runs) = reach.way_in().unwrap_or_default();
    if taken.is_empty() || !every_use_is_a_row(owner, candidates, tests, &rows) {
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
        // An arm no number enters gives a test nothing to aim at.
        discriminator: if no_input_runs { String::new() } else { way_in },
        observed_values,
        reason: if no_input_runs {
            "the earlier arms of the chain take every number that meets the changed arm's own condition"
                .to_string()
        } else {
            format!(
                "{KEPT_OFF_REASON}, some by an earlier arm (`{}`); the changed line never executes under an observed input",
                taken.join("`, `")
            )
        },
        chained_receiver: false,
        no_input_runs,
        some_call_raises: false,
    })
}

/// Whether the tests can invoke the owner only through the calls `rows` read.
/// A related test without a row, a row-less call, and any other mention of the
/// owner (passed as a value, aliased, stored, `partial`, `getattr`) may run the
/// line with an input no row holds.
fn every_use_is_a_row(
    owner: &PythonOwner,
    candidates: &[PythonRelatedCandidate<'_>],
    tests: &[PythonTest],
    rows: &[CallRow],
) -> bool {
    if !candidates.iter().all(|candidate| {
        let test = candidate.test;
        let end = test.line + test.body_text.lines().count();
        rows.iter()
            .any(|row| row.file == test.file && (test.line..end).contains(&row.line))
    }) {
        return false;
    }
    tests.iter().all(|test| {
        let mut spellings = vec![owner.name.as_str()];
        spellings.extend(
            test.imports
                .iter()
                .filter(|import| import.imported == owner.name)
                .map(|import| import.alias.as_str()),
        );
        if !spellings.iter().any(|name| test.body_text.contains(name)) {
            return true;
        }
        let body_text = dedent(&test.body_text);
        let Ok(Mod::Module(module)) = parse_module_result(&test.file, &body_text) else {
            return false;
        };
        let text = SourceText::new(&body_text);
        let names = |expr: &Expr| match expr {
            Expr::Name(name) => spellings.contains(&name.id.as_str()),
            Expr::Attribute(attribute) => attribute.attr.as_str() == owner.name,
            _ => false,
        };
        let mut mentions = 0usize;
        let mut calls = Vec::new();
        let mut spelled_as_text = false;
        visit_exprs_in_statements(&module.body, &mut |expr| {
            mentions += usize::from(names(expr));
            spelled_as_text |= matches!(expr, Expr::Constant(constant)
                if matches!(&constant.value, ast::Constant::Str(value) if *value == owner.name));
            if let Expr::Call(call) = expr
                && names(&call.func)
            {
                calls.push(test.line + line_for_range_start(&text, call.range) - 1);
            }
        });
        // As many rows as calls on each line, so no second call hides
        // behind a read one.
        !spelled_as_text
            && mentions == calls.len()
            && calls.iter().all(|line| {
                calls.iter().filter(|other| *other == line).count()
                    <= rows
                        .iter()
                        .filter(|row| row.file == test.file && row.line == *line)
                        .count()
            })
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
    // The match that starts nearest the owner's first line: a function the
    // owner nests, or one that nests it, may share its name.
    let mut found: Option<(usize, ast::StmtFunctionDef)> = None;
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
            && found
                .as_ref()
                .is_none_or(|(distance, _)| start.abs_diff(owner.start_line) < *distance)
        {
            found = Some((start.abs_diff(owner.start_line), function));
        }
    });
    found.map(|(_, function)| function)
}

/// Whether a block that ends like this never runs the statement after it.
fn always_exits(body: &[Stmt]) -> bool {
    match body.last() {
        Some(Stmt::Return(_) | Stmt::Raise(_)) => true,
        Some(Stmt::If(found)) => always_exits(&found.body) && always_exits(&found.orelse),
        _ => false,
    }
}

fn last_name(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name(name) => Some(name.id.to_string()),
        Expr::Attribute(attribute) => Some(attribute.attr.to_string()),
        _ => None,
    }
}

/// Test lines on which every call of the owner is one Python rejects before
/// the body runs.
fn misfit_calls(
    owner: &PythonOwner,
    function: &ast::StmtFunctionDef,
    candidates: &[PythonRelatedCandidate<'_>],
) -> Vec<(std::path::PathBuf, usize)> {
    let mut found = Vec::new();
    for candidate in candidates {
        let test = candidate.test;
        if !test.body_text.contains(owner.name.as_str()) {
            continue;
        }
        let body_text = dedent(&test.body_text);
        let Ok(Mod::Module(module)) = parse_module_result(&test.file, &body_text) else {
            continue;
        };
        let text = SourceText::new(&body_text);
        let mut calls = std::collections::BTreeMap::new();
        visit_exprs_in_statements(&module.body, &mut |expr| {
            if let Expr::Call(call) = expr
                && calls_owner(owner, &call.func)
            {
                let line = test.line + line_for_range_start(&text, call.range) - 1;
                *calls.entry(line).or_insert(true) &=
                    !fits_signature(owner, function, &call.args, &call.keywords);
            }
        });
        found.extend(
            calls
                .into_iter()
                .filter(|(_, misfit)| *misfit)
                .map(|(line, _)| (test.file.clone(), line)),
        );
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

// Reads made on this thread, for the test that pins them as linear.
#[cfg(test)]
thread_local! {
    static ATOM_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static GUARD_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests;
