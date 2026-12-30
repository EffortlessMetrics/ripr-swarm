//! Calls a check of the raised error reads (#22123).
//!
//! ```python
//! with pytest.raises(ValueError):
//!     pick(9)
//! assert pick(None) == 0
//! ```
//!
//! The first call notices that `if n < 5: raise ValueError(...)` became
//! `if n >= 5:` when only one side of the condition raises. When the other side
//! may raise too (`raise ValueError("big")` in the arm, `raise ValueError("small")`
//! below it), the check can pass on both versions, so it reads nothing here.

use super::super::admission::mentions_word;
use super::super::module_constants::{
    PythonModuleConstant, visit_statement_exprs, visit_statements, walk_expr,
};
use super::super::owner_method_result::with_owner_body;
use super::super::owner_reentry::code_only;
use super::super::raising_calls::ExpectedRaises;
use super::super::related_tests::PythonRelatedCandidate;
use super::super::sink_alignment::{argument_names, pattern_binds_name};
use super::super::{PythonOwner, PythonTest, expr_full_name};
use super::discarded_call::weak_read::is_inert;
use super::{CallRow, canonical_decimal, is_python_identifier_char};
use crate::domain::OracleKind;
use rustpython_parser::ast::{
    Constant, ExceptHandler, Expr, ExprContext, ExprSubscript, MatchCase, Operator, Ranged, Stmt,
    StmtRaise, UnaryOp,
};
use rustpython_parser::text_size::TextRange;
use std::collections::BTreeSet;

/// What names, sums and orderings may still raise on the other side.
const UNLIKE_VALUES: [&str; 3] = ["TypeError", "NameError", "UnboundLocalError"];

/// Builtins whose errors hold no text of their own beyond a fixed message.
const QUIET_BUILTINS: [&str; 12] = [
    "abs", "bool", "float", "int", "len", "list", "repr", "round", "sorted", "str", "sum", "tuple",
];

/// Whether the call is the whole body of a check for the error that exactly one
/// side of the changed condition raises.
pub(super) fn is_checked(
    row: &CallRow,
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    owner_source: Option<&str>,
    line_text: &str,
    related_candidates: &[PythonRelatedCandidate<'_>],
) -> bool {
    let Some(source) = owner_source else {
        return false;
    };
    ExpectedRaises::read(owner, related_candidates).is_some_and(|raises| raises.contains(row))
        && related_candidates
            .iter()
            .map(|candidate| candidate.test)
            .find(|test| {
                test.file == row.file
                    && (test.line..test.line + test.body_text.lines().count()).contains(&row.line)
            })
            .is_some_and(|test| {
                let reads_message = checks_the_message(test, row.line);
                // `match="KeyError"` expects no `KeyError`.
                let code = code_only(&test.body_text);
                let names = |class: &str| mentions_word(&code, class);
                let catch_all = names("Exception") || names("BaseException");
                raised_on_one_side(
                    row,
                    owner,
                    constants,
                    source,
                    line_text,
                    reads_message,
                    catch_all || names("KeyError") || names("LookupError"),
                )
                .is_some_and(|raised| {
                    if reads_message {
                        catch_all || names(&raised)
                    } else {
                        names(&raised)
                            && !catch_all
                            && !UNLIKE_VALUES.iter().any(|class| names(class))
                    }
                })
            })
}

/// Whether the error check around the line reads the message too. When several
/// checks share a line, each must.
fn checks_the_message(test: &PythonTest, line: usize) -> bool {
    let checks = || {
        test.assertions.iter().filter(|assertion| {
            assertion.line <= line
                && matches!(
                    assertion.oracle_kind,
                    OracleKind::ExactErrorVariant | OracleKind::BroadError
                )
        })
    };
    let last = checks().map(|assertion| assertion.line).max();
    last.is_some()
        && checks()
            .filter(|assertion| Some(assertion.line) == last)
            .all(|assertion| assertion.oracle_kind == OracleKind::ExactErrorVariant)
}

/// The class one side of the changed `if` always raises while the other side
/// holds no `raise`. A check that does not read the message also needs the other
/// side to hold nothing else that can raise.
fn raised_on_one_side(
    row: &CallRow,
    owner: &PythonOwner,
    constants: &[PythonModuleConstant],
    source: &str,
    line_text: &str,
    reads_message: bool,
    expects_a_lookup_error: bool,
) -> Option<String> {
    with_owner_body(source, owner, |body| {
        let mut changed = body.iter().enumerate().filter_map(|(at, stmt)| {
            let Stmt::If(branch) = stmt else {
                return None;
            };
            let header = source.get(usize::from(branch.range().start())..)?;
            (header.lines().next()?.trim() == line_text.trim()).then_some((at, branch))
        });
        let (Some((at, branch)), None) = (changed.next(), changed.next()) else {
            return None;
        };
        let below = &body[at + 1..];
        let quiet = |raising: &[Stmt], parts: &[&[Stmt]]| {
            let numbers = reads_message.then(|| Numbers {
                expects_a_lookup_error,
                ..Numbers::read(row, owner, constants, body, raising)
            });
            parts.iter().all(|part| match &numbers {
                Some(numbers) => holds_no_raise(part, numbers),
                None => part.iter().all(cannot_raise),
            })
        };
        if let Some(raised) = always_raises(&branch.body) {
            return quiet(&branch.body, &[&branch.orelse, below]).then_some(raised);
        }
        if !branch.orelse.is_empty() {
            let raised = always_raises(&branch.orelse)?;
            return quiet(&branch.orelse, &[&branch.body, below]).then_some(raised);
        }
        let raised = always_raises(below)?;
        (matches!(branch.body.last(), Some(Stmt::Return(_))) && quiet(below, &[&branch.body]))
            .then_some(raised)
    })
    .flatten()
}

/// The class of the `raise` that ends the block, when nothing returns first.
fn always_raises(block: &[Stmt]) -> Option<String> {
    let Some(Stmt::Raise(StmtRaise {
        exc: Some(raised), ..
    })) = block.last()
    else {
        return None;
    };
    let mut returns = false;
    visit_statements(block, &mut |stmt| {
        returns |= matches!(stmt, Stmt::Return(_));
    });
    let class = match raised.as_ref() {
        Expr::Call(call) => call.func.as_ref(),
        other => other,
    };
    let name = expr_full_name(class)?;
    let last = name.rsplit('.').next().unwrap_or(&name).to_string();
    (!returns).then_some(last)
}

/// The names that hold a number wherever the side with no `raise` reads them,
/// and whether the test expects an error a lookup raises.
#[derive(Default)]
struct Numbers {
    held: BTreeSet<String>,
    /// Parameters given a list of numbers that the side only loops over.
    lists: BTreeSet<String>,
    /// Some text can reach that side: without any, `int(price)` has none to
    /// quote, whatever `price` is.
    meets_text: bool,
    expects_a_lookup_error: bool,
}

impl Numbers {
    /// A parameter the call gives a number, a module constant that is one, or a
    /// local, each bound outside `raising` only to other numbers. Any binding
    /// not read here (a loop over other items, `as`, an unpacking, a `match`
    /// capture) takes the name out.
    fn read(
        row: &CallRow,
        owner: &PythonOwner,
        constants: &[PythonModuleConstant],
        body: &[Stmt],
        raising: &[Stmt],
    ) -> Self {
        let mut held: BTreeSet<String> = constants
            .iter()
            .filter(|constant| spells_a_number(&constant.value))
            .map(|constant| constant.name.clone())
            .collect();
        for parameter in &owner.parameters {
            held.remove(&parameter.name);
        }
        let given = row.bindings.iter();
        held.extend(
            given
                .filter(|(_, binding)| spells_a_number(&binding.value))
                .map(|(name, _)| name.clone()),
        );
        let apart = |stmt: &Stmt| {
            let at = stmt.range().start();
            !raising.iter().any(|raised| raised.range().contains(at))
        };
        let locals = Locals::read(body);
        let lists: BTreeSet<String> = row
            .elements
            .iter()
            .filter(|(name, items)| {
                items.iter().all(|item| spells_a_number(item)) && only_looped(body, name, &apart)
            })
            .map(|(name, _)| name.clone())
            .collect();
        let given_text: BTreeSet<&str> = owner
            .parameters
            .iter()
            .map(|parameter| parameter.name.as_str())
            .filter(|name| !held.contains(*name))
            .collect();
        visit_statements(body, &mut |stmt| {
            if !apart(stmt) {
                return;
            }
            let mut bound = loop_names(stmt, &|_| true);
            bound.extend(plain_binding(stmt).map(|(name, _)| name.to_string()));
            held.extend(bound.into_iter().filter(|name| {
                !given_text.contains(name.as_str()) && locals.bind_every_read_of(name)
            }));
        });
        let mut numbers = Self {
            held,
            lists,
            ..Self::default()
        };
        // Taking one name out can take out another that is computed from it.
        loop {
            let mut other: BTreeSet<String> = BTreeSet::new();
            visit_statements(body, &mut |stmt| {
                if apart(stmt) {
                    let mut bound = BTreeSet::new();
                    numbers.other_bindings(stmt, &mut bound);
                    other.extend(bound.into_iter().filter(|name| locals.reach(stmt, name)));
                    other.extend(
                        definition_arguments(stmt)
                            .into_iter()
                            .filter(|name| locals.reads(name, stmt.range())),
                    );
                }
            });
            let known = |numbers: &Self| numbers.held.len() + numbers.lists.len();
            let before = known(&numbers);
            numbers.held.retain(|name| !other.contains(name));
            numbers.lists.retain(|name| !other.contains(name));
            if known(&numbers) == before {
                numbers.meets_text = numbers.text_arrives(row, owner, body, &locals, &apart);
                return numbers;
            }
        }
    }

    /// Whether the function, outside the raising side, writes a text, takes one
    /// from the call or a default, or reads a name or an attribute whose value
    /// is not known here.
    fn text_arrives(
        &self,
        row: &CallRow,
        owner: &PythonOwner,
        body: &[Stmt],
        locals: &Locals,
        apart: &impl Fn(&Stmt) -> bool,
    ) -> bool {
        let mut arrives = false;
        visit_statements(body, &mut |stmt| {
            // A docstring is no value. A handler holds the text of its error.
            let docstring = matches!(stmt, Stmt::Expr(alone)
                if matches!(alone.value.as_ref(), Expr::Constant(_)));
            if docstring || !apart(stmt) {
                return;
            }
            arrives |= matches!(stmt, Stmt::Try(_) | Stmt::TryStar(_));
            visit_values(stmt, &mut |expr| {
                arrives |= match expr {
                    Expr::JoinedStr(_) | Expr::Attribute(_) => true,
                    Expr::Constant(constant) => {
                        matches!(constant.value, Constant::Str(_) | Constant::Bytes(_))
                    }
                    Expr::Name(name) if matches!(name.ctx, ExprContext::Load) => {
                        let name = name.id.as_str();
                        let mut parameters = owner.parameters.iter();
                        match parameters.find(|parameter| parameter.name == name) {
                            Some(parameter) => {
                                !given_no_text(row, owner, name, parameter.default.as_deref())
                            }
                            None => {
                                !self.held.contains(name)
                                    && !locals.bind(name, expr.range())
                                    && !QUIET_BUILTINS.contains(&name)
                                    && !["max", "min", "range"].contains(&name)
                            }
                        }
                    }
                    _ => false,
                };
            });
        });
        arrives
    }

    /// Whether `int`, `float` or a lookup given the value can quote a text.
    fn may_quote(&self, value: &Expr) -> bool {
        self.meets_text && !self.is_number(value)
    }

    /// The names the statement itself binds to what may be no number.
    fn other_bindings(&self, stmt: &Stmt, other: &mut BTreeSet<String>) {
        let plain = plain_binding(stmt);
        if let Some((name, value)) = plain
            && !self.is_number_bound(value)
        {
            other.insert(name.to_string());
        }
        // `total: int` binds nothing.
        if matches!(stmt, Stmt::AnnAssign(assign) if assign.value.is_none()) {
            return;
        }
        let mut stores: Vec<String> = Vec::new();
        visit_own_exprs(stmt, &mut |expr| match expr {
            Expr::Name(name) if !matches!(name.ctx, ExprContext::Load) => {
                stores.push(name.id.to_string());
            }
            Expr::Lambda(lambda) => stores.extend(argument_names(&lambda.args)),
            _ => {}
        });
        if let Some(at) = plain.and_then(|(name, _)| stores.iter().position(|bound| bound == name))
        {
            stores.remove(at);
        }
        let numbers = |items: &Expr| self.is_number_bound(Bound::ItemsOf(items));
        for name in loop_names(stmt, &numbers) {
            if let Some(at) = stores.iter().position(|bound| *bound == name) {
                stores.remove(at);
            }
        }
        other.extend(stores);
        let mut named = |name: &str| {
            other.insert(name.to_string());
        };
        match stmt {
            Stmt::FunctionDef(function) => named(function.name.as_str()),
            Stmt::AsyncFunctionDef(function) => named(function.name.as_str()),
            Stmt::ClassDef(class) => named(class.name.as_str()),
            Stmt::Global(declared) => declared.names.iter().for_each(|name| named(name.as_str())),
            Stmt::Nonlocal(declared) => declared.names.iter().for_each(|name| named(name.as_str())),
            Stmt::Import(import) => import.names.iter().for_each(|alias| {
                let name = alias.asname.as_ref().unwrap_or(&alias.name).as_str();
                named(name.split('.').next().unwrap_or(name));
            }),
            Stmt::ImportFrom(import) => import
                .names
                .iter()
                .for_each(|alias| named(alias.asname.as_ref().unwrap_or(&alias.name).as_str())),
            Stmt::Try(tried) => handler_names(&tried.handlers).for_each(named),
            Stmt::TryStar(tried) => handler_names(&tried.handlers).for_each(named),
            Stmt::Match(matched) => {
                for name in self.held.iter().chain(&self.lists) {
                    let captures = |case: &MatchCase| pattern_binds_name(&case.pattern, name);
                    if matched.cases.iter().any(captures) {
                        named(name);
                    }
                }
            }
            _ => {}
        }
    }

    fn is_number_bound(&self, value: Bound<'_>) -> bool {
        match value {
            Bound::To(value) => self.is_number(value),
            Bound::ItemsOf(Expr::Call(call)) => {
                matches!(call.func.as_ref(), Expr::Name(name) if name.id.as_str() == "range")
            }
            Bound::ItemsOf(Expr::Name(name)) => self.lists.contains(name.id.as_str()),
            Bound::ItemsOf(_) => false,
        }
    }

    /// Whether the value is a number, whose spelling in an error is no text a
    /// test would look for.
    fn is_number(&self, value: &Expr) -> bool {
        match value {
            Expr::Constant(constant) => matches!(
                constant.value,
                Constant::Int(_) | Constant::Float(_) | Constant::Bool(_)
            ),
            Expr::Name(name) => self.held.contains(name.id.as_str()),
            Expr::Compare(_) => true,
            Expr::UnaryOp(operation) => {
                matches!(operation.op, UnaryOp::Not) || self.is_number(&operation.operand)
            }
            Expr::BinOp(operation) => {
                self.is_number(&operation.left) && self.is_number(&operation.right)
            }
            Expr::BoolOp(joined) => joined.values.iter().all(|value| self.is_number(value)),
            Expr::IfExp(chosen) => self.is_number(&chosen.body) && self.is_number(&chosen.orelse),
            Expr::Call(call) => matches!(call.func.as_ref(), Expr::Name(name)
                if matches!(
                    name.id.as_str(),
                    "abs" | "bool" | "float" | "int" | "len" | "round" | "sum"
                ) || matches!(name.id.as_str(), "max" | "min")
                    && call.args.iter().all(|value| self.is_number(value))),
            _ => false,
        }
    }

    /// Whether the lookup can quote its key in the error the test expects.
    fn quotes_the_key(&self, lookup: &ExprSubscript) -> bool {
        self.expects_a_lookup_error
            && !matches!(lookup.slice.as_ref(), Expr::Slice(_))
            && self.may_quote(&lookup.slice)
    }
}

/// The names a function binds, each with the nested scope it is bound in: a
/// comprehension, a `lambda`, a `def` or a `class`. Outside that scope the name
/// is another one.
struct Locals {
    bound: Vec<(String, Option<TextRange>)>,
    read: Vec<(String, TextRange)>,
    /// Each nested `def` and `class`.
    definitions: Vec<TextRange>,
}

impl Locals {
    fn read(body: &[Stmt]) -> Self {
        let mut scopes: Vec<TextRange> = Vec::new();
        let mut stores: Vec<(String, TextRange)> = Vec::new();
        let mut read: Vec<(String, TextRange)> = Vec::new();
        let mut definitions: Vec<TextRange> = Vec::new();
        visit_statements(body, &mut |stmt| {
            if matches!(
                stmt,
                Stmt::FunctionDef(_) | Stmt::AsyncFunctionDef(_) | Stmt::ClassDef(_)
            ) {
                scopes.push(stmt.range());
                definitions.push(stmt.range());
            }
            visit_own_exprs(stmt, &mut |expr| match expr {
                Expr::Name(name) if matches!(name.ctx, ExprContext::Store) => {
                    stores.push((name.id.to_string(), name.range()));
                }
                Expr::Name(name) => read.push((name.id.to_string(), name.range())),
                Expr::ListComp(_)
                | Expr::SetComp(_)
                | Expr::DictComp(_)
                | Expr::GeneratorExp(_)
                | Expr::Lambda(_) => scopes.push(expr.range()),
                _ => {}
            });
        });
        let innermost = |at: TextRange| {
            let around = scopes.iter().filter(|scope| scope.contains_range(at));
            around.min_by_key(|scope| scope.len()).copied()
        };
        Self {
            bound: stores
                .into_iter()
                .map(|(name, at)| (name, innermost(at)))
                .collect(),
            read,
            definitions,
        }
    }

    fn bind_every_read_of(&self, name: &str) -> bool {
        let mut read = self.read.iter().filter(|(read, _)| read == name);
        read.all(|(_, at)| self.bind(name, *at))
    }

    /// Whether the code in the range reads or deletes the name.
    fn reads(&self, name: &str, within: TextRange) -> bool {
        let mut read = self.read.iter();
        read.any(|(read, at)| read == name && within.contains_range(*at))
    }

    /// Whether what the statement binds to the name can reach a read of it. A
    /// nested `def` binds a name of its own, which matters only when it is
    /// read there.
    fn reach(&self, stmt: &Stmt, name: &str) -> bool {
        let around = self.definitions.iter().filter(|definition| {
            definition.contains_range(stmt.range()) && **definition != stmt.range()
        });
        matches!(stmt, Stmt::Global(_) | Stmt::Nonlocal(_))
            || around
                .min_by_key(|definition| definition.len())
                .is_none_or(|definition| self.reads(name, *definition))
    }

    fn bind(&self, name: &str, at: TextRange) -> bool {
        self.bound.iter().any(|(bound, scope)| {
            bound == name && scope.is_none_or(|scope| scope.contains_range(at))
        })
    }
}

/// What a statement binds one name to.
#[derive(Clone, Copy)]
enum Bound<'a> {
    To(&'a Expr),
    ItemsOf(&'a Expr),
}

/// `name = value`, `name: int = value`, `name += value` or `for name in items`.
fn plain_binding(stmt: &Stmt) -> Option<(&str, Bound<'_>)> {
    let (target, value) = match stmt {
        Stmt::Assign(assign) => match assign.targets.as_slice() {
            [target] => (target, Bound::To(&assign.value)),
            _ => return None,
        },
        Stmt::AnnAssign(assign) => (assign.target.as_ref(), Bound::To(assign.value.as_deref()?)),
        Stmt::AugAssign(assign) => (assign.target.as_ref(), Bound::To(&assign.value)),
        Stmt::For(looped) => (looped.target.as_ref(), Bound::ItemsOf(&looped.iter)),
        _ => return None,
    };
    let Expr::Name(name) = target else {
        return None;
    };
    Some((name.id.as_str(), value))
}

/// The single names the comprehensions of the statement bind to the items of a
/// value `over` accepts, once for each `for`.
fn loop_names(stmt: &Stmt, over: &impl Fn(&Expr) -> bool) -> Vec<String> {
    let mut names = Vec::new();
    visit_own_exprs(stmt, &mut |expr| {
        let loops = match expr {
            Expr::ListComp(comprehension) => &comprehension.generators,
            Expr::SetComp(comprehension) => &comprehension.generators,
            Expr::DictComp(comprehension) => &comprehension.generators,
            Expr::GeneratorExp(comprehension) => &comprehension.generators,
            _ => return,
        };
        for looped in loops {
            if let Expr::Name(name) = &looped.target
                && over(&looped.iter)
            {
                names.push(name.id.to_string());
            }
        }
    });
    names
}

/// Whether the statements `apart` accepts only loop over the name or measure
/// it, so that its items stay what the call gave.
fn only_looped(body: &[Stmt], name: &str, apart: &impl Fn(&Stmt) -> bool) -> bool {
    let is_it = |expr: &Expr| matches!(expr, Expr::Name(read) if read.id.as_str() == name);
    let (mut mentions, mut loops) = (0usize, 0usize);
    visit_statements(body, &mut |stmt| {
        if !apart(stmt) {
            return;
        }
        if let Stmt::For(looped) = stmt {
            loops += usize::from(is_it(&looped.iter));
        }
        loops += loop_names(stmt, &is_it).len();
        visit_own_exprs(stmt, &mut |expr| {
            mentions += usize::from(is_it(expr));
            if let Expr::Call(call) = expr
                && let Expr::Name(function) = call.func.as_ref()
                && ["len", "max", "min", "sum"].contains(&function.id.as_str())
            {
                loops += call.args.iter().filter(|given| is_it(given)).count();
            }
        });
    });
    mentions == loops
}

/// The names of the arguments a nested `def` takes.
fn definition_arguments(stmt: &Stmt) -> BTreeSet<String> {
    match stmt {
        Stmt::FunctionDef(function) => argument_names(&function.args).into_iter().collect(),
        Stmt::AsyncFunctionDef(function) => argument_names(&function.args).into_iter().collect(),
        _ => BTreeSet::new(),
    }
}

/// The expressions of the statement itself, `case` guards included.
fn visit_own_exprs(stmt: &Stmt, visit: &mut impl FnMut(&Expr)) {
    visit_statement_exprs(stmt, visit);
    if let Stmt::Match(matched) = stmt {
        for guard in matched.cases.iter().filter_map(|case| case.guard.as_ref()) {
            walk_expr(guard, visit);
        }
    }
}

/// [`visit_own_exprs`] without the annotation of a local name, which Python
/// does not evaluate.
fn visit_values(stmt: &Stmt, visit: &mut impl FnMut(&Expr)) {
    match stmt {
        Stmt::AnnAssign(assign) if matches!(assign.target.as_ref(), Expr::Name(_)) => {
            if let Some(value) = assign.value.as_deref() {
                walk_expr(value, visit);
            }
        }
        _ => visit_own_exprs(stmt, visit),
    }
}

/// Whether the call passes the parameter no text, or leaves it to a default
/// that is none.
fn given_no_text(row: &CallRow, owner: &PythonOwner, name: &str, default: Option<&str>) -> bool {
    if let Some(binding) = row.bindings.get(name) {
        return spells_no_text(&binding.value);
    }
    if let Some(items) = row.elements.get(name) {
        return items.iter().all(|item| spells_no_text(item));
    }
    // The row shows one line of the call, cut when it is long.
    let function = owner.name.rsplit('.').next().unwrap_or(&owner.name);
    let opening = format!("{function}(");
    let mut calls = row.text.split(&opening).skip(1).peekable();
    calls.peek().is_some()
        && calls.all(|call| arguments_of(call).is_some_and(spells_no_text))
        && default.is_none_or(spells_no_text)
}

/// The text up to the parenthesis that closes the argument list, if it is there.
fn arguments_of(call: &str) -> Option<&str> {
    let mut depth = 0usize;
    for (at, ch) in call.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' if depth == 0 => return call.get(..at),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Whether the Python text is a number, or `True` or `False`.
fn spells_a_number(text: &str) -> bool {
    ["True", "False"].contains(&text) || canonical_decimal(text).is_some()
}

/// Whether the Python text holds no quote and no name, keywords of a call
/// (`limit=5`) and `None`, `True` and `False` aside.
fn spells_no_text(text: &str) -> bool {
    let mut rest = text;
    while let Some(start) = rest.find(is_python_identifier_char) {
        let word = &rest[start..];
        let end = word
            .find(|ch: char| !is_python_identifier_char(ch))
            .unwrap_or(word.len());
        let (word, after) = word.split_at(end);
        let after_word = after.trim_start();
        let keyword = after_word.starts_with('=') && !after_word.starts_with("==");
        if !keyword
            && !word.starts_with(|ch: char| ch.is_ascii_digit())
            && !["None", "True", "False"].contains(&word)
        {
            return false;
        }
        rest = after;
    }
    !text.contains(['"', '\''])
}

fn handler_names(handlers: &[ExceptHandler]) -> impl Iterator<Item = &str> {
    handlers.iter().filter_map(|handler| {
        let ExceptHandler::ExceptHandler(handler) = handler;
        handler.name.as_ref().map(|name| name.as_str())
    })
}

/// Whether the block's own text raises nothing with a message: it holds no
/// `raise` or `assert`, and calls only builtins, by position and on no written
/// text. `int`, `float` and a lookup quote the text they are given
/// (`int(message)`, `table[key]`), so they may take only numbers.
fn holds_no_raise(block: &[Stmt], numbers: &Numbers) -> bool {
    let mut raises = false;
    visit_statements(block, &mut |stmt| {
        raises |= matches!(stmt, Stmt::Raise(_) | Stmt::Assert(_));
        // `table[key] += 1` reads the key first.
        if let Stmt::AugAssign(assign) = stmt {
            raises |= matches!(assign.target.as_ref(), Expr::Subscript(lookup)
                    if numbers.quotes_the_key(lookup));
        }
    });
    let mut read = |expr: &Expr| {
        if let Expr::Subscript(lookup) = expr {
            raises |= !matches!(lookup.ctx, ExprContext::Store) && numbers.quotes_the_key(lookup);
        }
        if let Expr::Call(call) = expr {
            let builtin = matches!(call.func.as_ref(), Expr::Name(name)
                if QUIET_BUILTINS.contains(&name.id.as_str())
                    // Of one empty argument these raise a message of their own.
                    || matches!(name.id.as_str(), "max" | "min")
                        && call.args.len() > 1
                        && !call.args.iter().any(|item| matches!(item, Expr::Starred(_))));
            let converts = matches!(call.func.as_ref(), Expr::Name(name)
                if matches!(name.id.as_str(), "float" | "int"));
            let mut quotes = !call.keywords.is_empty()
                || converts && call.args.iter().any(|value| numbers.may_quote(value));
            for argument in &call.args {
                walk_expr(argument, &mut |part| {
                    quotes |= matches!(part, Expr::JoinedStr(_))
                        || matches!(part, Expr::Constant(constant)
                            if matches!(constant.value, Constant::Str(_) | Constant::Bytes(_)));
                });
            }
            raises |= !builtin || quotes;
        }
    };
    visit_statements(block, &mut |stmt| visit_values(stmt, &mut read));
    !raises
}

/// A `return`, a plain assignment to a name, `pass`, or an `if` of these, whose
/// values are names, literals and sums, differences and products of them.
fn cannot_raise(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Pass(_) => true,
        Stmt::Return(returned) => returned.value.as_deref().is_none_or(is_plain),
        Stmt::Assign(assign) => {
            let to_name = |target: &Expr| matches!(target, Expr::Name(_));
            assign.targets.iter().all(to_name) && is_plain(&assign.value)
        }
        Stmt::AugAssign(assign) => {
            matches!(assign.target.as_ref(), Expr::Name(_))
                && is_arithmetic(assign.op)
                && is_plain(&assign.value)
        }
        Stmt::If(branch) => {
            is_plain(&branch.test) && branch.body.iter().chain(&branch.orelse).all(cannot_raise)
        }
        _ => false,
    }
}

fn is_plain(value: &Expr) -> bool {
    match value {
        Expr::BinOp(operation) => {
            is_arithmetic(operation.op) && is_plain(&operation.left) && is_plain(&operation.right)
        }
        value => is_inert(value),
    }
}

fn is_arithmetic(operator: Operator) -> bool {
    matches!(operator, Operator::Add | Operator::Sub | Operator::Mult)
}
