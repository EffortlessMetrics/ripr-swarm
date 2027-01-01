//! A `for` over a non-empty range of integer literals (#17829).
//!
//! `for base in 1..36 { .. }` runs its body at least once on every run, like
//! a `for` over a non-empty array (RIPR-SPEC-0197 rule 8): `a..b` and
//! `a..=b` on integer literals always build the core range types, whose
//! iteration no item in scope can change. Execution alone credits nothing
//! that depends on the loop: its names stay opaque to the expected-value
//! check (`opaque_row_names`), and an owner call that reads one is credited
//! only at a value of the range where the two versions differ
//! ([`literal_range_inputs_at`]).

use ra_ap_syntax::ast::{self, HasArgList, HasAttrs, HasLoopBody, HasName, RangeItem};
use ra_ap_syntax::{AstNode, SyntaxNode};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::rc::Rc;

/// Whether `table` iterates a range written as two integer literals that
/// holds at least one value: `a..b` with `a < b`, or `a..=b` with `a <= b`.
/// A bound may carry a leading `-`, a type suffix and one pair of
/// parentheses around the whole range. A missing bound, a name, a call, a
/// float or `char` bound, an attribute on the loop or the range, an empty
/// (`0..0`) or reversed (`5..3`) range and a range adapter
/// (`(0..n).rev()`) all answer false.
pub(super) fn iterates_non_empty_literal_range(table: &ast::ForExpr) -> bool {
    literal_range_values(table).is_some()
}

/// The values of a [`iterates_non_empty_literal_range`] loop, in order.
fn literal_range_values(table: &ast::ForExpr) -> Option<RangeInclusive<i128>> {
    if table.attrs().next().is_some() {
        return None;
    }
    let mut iterable = table.iterable()?;
    if let ast::Expr::ParenExpr(inner) = &iterable {
        if inner.attrs().next().is_some() {
            return None;
        }
        iterable = inner.expr()?;
    }
    let ast::Expr::RangeExpr(range) = iterable else {
        return None;
    };
    if range.attrs().next().is_some() {
        return None;
    }
    let start = integer_literal(&range.start()?)?;
    let end = integer_literal(&range.end()?)?;
    let last = match range.op_kind()? {
        ast::RangeOp::Exclusive => end.checked_sub(1)?,
        ast::RangeOp::Inclusive => end,
    };
    (start <= last).then_some(start..=last)
}

/// The value of an integer literal bound, optionally negated once.
fn integer_literal(bound: &ast::Expr) -> Option<i128> {
    let (negative, literal) = match bound {
        ast::Expr::Literal(literal) => (false, literal.clone()),
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Neg) => {
            match prefix.expr()? {
                ast::Expr::Literal(literal) => (true, literal),
                _ => return None,
            }
        }
        _ => return None,
    };
    if literal.attrs().next().is_some() {
        return None;
    }
    let ast::LiteralKind::IntNumber(number) = literal.kind() else {
        return None;
    };
    let value = i128::try_from(number.value().ok()?).ok()?;
    Some(if negative { -value } else { value })
}

/// Every name bound by a `for` over a non-empty literal range in the test
/// text `body`, or by a pattern inside such a loop's body. ripr admits that
/// the loop runs but does not enumerate its values, so these names hold
/// values it has not read: a changed expression that spells one of them
/// (`ages` in `ages.iter()..`) is not observed through the test's own
/// `let ages = vec![40; n]` (#17829, RIPR-SPEC-0197). An unparsed body
/// binds nothing here.
pub(crate) fn names_bound_in_literal_range_loops(body: &str) -> Vec<String> {
    if !body.contains("for ") || !body.contains("..") {
        return Vec::new();
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file_memoized(body) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for table in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::ForExpr::cast)
        .filter(iterates_non_empty_literal_range)
    {
        let bound = table
            .pat()
            .into_iter()
            .map(|pattern| pattern.syntax().clone())
            .chain(table.loop_body().map(|block| block.syntax().clone()))
            .flat_map(|node| node.descendants())
            .filter_map(ast::IdentPat::cast)
            .filter_map(|pattern| pattern.name());
        for name in bound {
            let name = name.text().to_string();
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

/// What the literal-range loops around one assertion supply to it (#17829).
#[derive(Debug)]
pub(crate) struct LiteralRangeInputs {
    /// Each loop variable the test binds once, with its loop's values, when
    /// every iteration reaches the end of the loop body.
    pub(crate) variables: Vec<(String, RangeInclusive<i128>)>,
    /// Every name whose value may differ between iterations: the loop
    /// variables, what the loop bodies bind from them, and a `mut` local that
    /// outlives an iteration or is written beside one of those names.
    pub(crate) varying: Vec<String>,
}

impl LiteralRangeInputs {
    /// Whether `text` reads a name whose value may differ between
    /// iterations, as code or as an inline format argument (`"{n}"`).
    pub(crate) fn varies(&self, text: &str) -> bool {
        self.varying.iter().any(|name| names_in(text, name))
    }
}

/// Whether `text` spells `name` as a whole word. A string's words count too:
/// `format!("{n}")` reads `n`.
fn names_in(text: &str, name: &str) -> bool {
    let word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
    text.match_indices(name).any(|(start, _)| {
        !text[..start].chars().next_back().is_some_and(word)
            && !text[start + name.len()..].chars().next().is_some_and(word)
    })
}

/// The [`LiteralRangeInputs`] of the loops over a non-empty literal range
/// whose lines hold `line` (0-based) of the test text `body`. `None` when no
/// such loop does.
pub(crate) fn literal_range_inputs_at(body: &str, line: usize) -> Option<Rc<LiteralRangeInputs>> {
    if !body.contains("for ") || !body.contains("..") {
        return None;
    }
    // Each assertion of a test asks this about the same text.
    LAST_TEXT.with(|last| {
        let mut last = last.borrow_mut();
        if last.as_ref().is_none_or(|(text, _)| text != body) {
            *last = Some((body.to_string(), TextLoops::read(body)));
        }
        let loops = last.as_ref()?.1.as_ref()?;
        loops.loops.inputs(|at| loops.lines[at].contains(&line))
    })
}

thread_local! {
    /// The last test text asked about, with its loops when it parses.
    static LAST_TEXT: RefCell<Option<(String, Option<TextLoops>)>> = const { RefCell::new(None) };
    /// The loops of the last test asked about by its syntax.
    static LAST_TEST: RefCell<Option<LiteralLoops>> = const { RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// How often the names a set of loops varies were read.
    pub(super) static INPUT_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct TextLoops {
    loops: LiteralLoops,
    /// The 0-based lines each loop spans.
    lines: Vec<RangeInclusive<usize>>,
}

impl TextLoops {
    fn read(body: &str) -> Option<Self> {
        let parse = crate::analysis::syntax::parse_clean_source_file_memoized(body)?;
        let line_of = |offset: ra_ap_syntax::TextSize| {
            body.get(..usize::from(offset))
                .map_or(0, |before| before.matches('\n').count())
        };
        let loops = LiteralLoops::read(parse.tree().syntax());
        let lines = loops
            .loops
            .iter()
            .map(|(table, _)| {
                let range = table.syntax().text_range();
                line_of(range.start())..=line_of(range.end())
            })
            .collect();
        Some(Self { loops, lines })
    }
}

/// The loops over a non-empty literal range under `root`, with what the sets
/// of them asked about so far supply.
struct LiteralLoops {
    root: SyntaxNode,
    loops: Vec<(ast::ForExpr, RangeInclusive<i128>)>,
    known: RefCell<BTreeMap<Vec<usize>, Rc<LiteralRangeInputs>>>,
}

impl LiteralLoops {
    fn read(root: &SyntaxNode) -> Self {
        Self {
            root: root.clone(),
            loops: root
                .descendants()
                .filter_map(ast::ForExpr::cast)
                .filter_map(|table| literal_range_values(&table).map(|values| (table, values)))
                .collect(),
            known: RefCell::default(),
        }
    }

    /// What the loops whose index `holds` picks supply. `None` when it picks
    /// none.
    fn inputs(&self, holds: impl Fn(usize) -> bool) -> Option<Rc<LiteralRangeInputs>> {
        let picked: Vec<usize> = (0..self.loops.len()).filter(|at| holds(*at)).collect();
        if picked.is_empty() {
            return None;
        }
        if let Some(known) = self.known.borrow().get(&picked) {
            return Some(Rc::clone(known));
        }
        let loops = picked.iter().map(|at| self.loops[*at].clone()).collect();
        let inputs = Rc::new(inputs_of_loops(&self.root, loops));
        self.known.borrow_mut().insert(picked, Rc::clone(&inputs));
        Some(inputs)
    }
}

/// Whether `call` sits in a loop over a non-empty literal range of `test`
/// and passes something that varies between iterations: `check(x)` in
/// `for x in 0..2` lends its helper no input ripr has read.
pub(super) fn call_passes_varying_argument(call: &ast::CallExpr, test: &ast::Fn) -> bool {
    // Reading a loop's inputs walks the whole test, and a long test makes a
    // call on every line: only a call inside a loop asks.
    if !call
        .syntax()
        .ancestors()
        .any(|node| ast::ForExpr::can_cast(node.kind()))
    {
        return false;
    }
    let at = call.syntax().text_range();
    LAST_TEST
        .with(|last| {
            let mut last = last.borrow_mut();
            if last
                .as_ref()
                .is_none_or(|loops| loops.root != *test.syntax())
            {
                *last = Some(LiteralLoops::read(test.syntax()));
            }
            let loops = last.as_ref()?;
            loops.inputs(|index| {
                let table = loops.loops[index].0.syntax().text_range();
                table.contains_range(at)
            })
        })
        .zip(call.arg_list())
        .is_some_and(|(inputs, arguments)| inputs.varies(&arguments.syntax().text().to_string()))
}

/// What `loops`, the picked loops over a non-empty literal range in `root`,
/// supply.
fn inputs_of_loops(
    root: &SyntaxNode,
    loops: Vec<(ast::ForExpr, RangeInclusive<i128>)>,
) -> LiteralRangeInputs {
    #[cfg(test)]
    INPUT_READS.with(|count| count.set(count.get() + 1));
    let bindings: Vec<ast::IdentPat> = root.descendants().filter_map(ast::IdentPat::cast).collect();
    let mut varying: Vec<String> = Vec::new();
    for pattern in &bindings {
        let Some(name) = pattern.name().map(|name| name.text().to_string()) else {
            continue;
        };
        let in_loop = loops.iter().any(|(table, _)| {
            table
                .syntax()
                .text_range()
                .contains_range(pattern.syntax().text_range())
        });
        // Bindings come in source order, so an initializer's own names are
        // already read. A closure, match or nested loop pattern varies.
        let fixed = !in_loop
            || pattern
                .syntax()
                .ancestors()
                .find(|node| {
                    !ast::Pat::can_cast(node.kind()) && !ast::RecordPatField::can_cast(node.kind())
                })
                .and_then(ast::LetStmt::cast)
                .and_then(|binding| binding.initializer())
                .is_some_and(|value| {
                    let value = value.syntax().text().to_string();
                    !varying.iter().any(|name| names_in(&value, name))
                });
        // A `mut` local of the loop body starts again on every iteration; one
        // declared outside carries what the last iteration left.
        if (!fixed || pattern.mut_token().is_some() && !in_loop) && !varying.contains(&name) {
            varying.push(name);
        }
    }
    // A `mut` local also varies once a statement names it beside a varying
    // name (`cut(x, &mut out);`). Repeat until no statement adds one.
    let restarted: Vec<String> = bindings
        .iter()
        .filter(|pattern| pattern.mut_token().is_some())
        .filter_map(|pattern| pattern.name().map(|name| name.text().to_string()))
        .collect();
    let statements: Vec<String> = loops
        .iter()
        .filter_map(|(table, _)| table.loop_body())
        .flat_map(|block| block.syntax().descendants())
        .filter(|node| {
            ast::ExprStmt::can_cast(node.kind())
                || ast::LetStmt::can_cast(node.kind())
                || node.parent().is_some_and(|parent| {
                    ast::StmtList::can_cast(parent.kind()) && ast::Expr::can_cast(node.kind())
                })
        })
        .map(|node| node.text().to_string())
        .collect();
    loop {
        let added = restarted.iter().find(|name| {
            !varying.contains(name)
                && statements.iter().any(|text| {
                    names_in(text, name) && varying.iter().any(|other| names_in(text, other))
                })
        });
        let Some(added) = added.cloned() else {
            break;
        };
        varying.push(added);
    }
    // `break`, `continue`, `return` and `?` can leave later values unread.
    let every_value_runs = loops.iter().all(|(table, _)| {
        table.loop_body().is_some_and(|block| {
            !block
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .any(|token| matches!(token.text(), "break" | "continue" | "return" | "?"))
        })
    });
    let variables = loops
        .into_iter()
        .filter(|_| every_value_runs)
        .filter_map(|(table, values)| {
            let Some(ast::Pat::IdentPat(pattern)) = table.pat() else {
                return None;
            };
            let name = pattern.name()?.text().to_string();
            let bound_once = bindings
                .iter()
                .filter(|other| other.name().is_some_and(|other| other.text() == name))
                .count()
                == 1;
            (bound_once && pattern.mut_token().is_none()).then_some((name, values))
        })
        .collect();
    LiteralRangeInputs { variables, varying }
}

#[cfg(test)]
mod tests;
