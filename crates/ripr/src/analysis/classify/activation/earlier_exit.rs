//! #17955: a related test's call that leaves the owner before the changed
//! comparison is no boundary row for it.
//!
//! `discount(10, 0)` passes the boundary value of `if qty > 10`, but an
//! earlier `if price == 0 { return 0; }` returns first, so the call never
//! evaluates the comparison. The equality rule (#10856) refuses a row on any
//! earlier decision; that is too blunt for `>`, `>=`, `<` and `<=`, since
//! most relational boundaries sit after some earlier `if`. This reading
//! withdraws a row only when the call's own literal arguments show that it
//! leaves first:
//!
//! - an earlier statement in a block that encloses the comparison is an
//!   `if` (or a `while`) whose condition the arguments decide and whose
//!   taken branch always ends in a `return`;
//! - the comparison sits in a branch of an enclosing `if` whose condition
//!   the arguments decide the other way;
//! - the comparison sits in an arm of an enclosing `match` on a parameter,
//!   and the argument selects an earlier or later arm by literal patterns.
//!
//! #21481: a condition the build fixes, `cfg!(..)` or a same-file
//! `const NAME: bool`, is read by [`build_flag`]. One it leaves open (a
//! platform, a feature) withdraws the row when either value makes the call
//! leave first.
//!
//! Any other condition is decided only by the shared evaluator
//! ([`crate::analysis::test_stub::condition_value_with_text_methods`]) over
//! parameters that are declared `bool`, a primitive integer or `&str`, bound
//! once, never `mut`, and fed a plain decimal or bool literal that fits the
//! declared type, or a string literal with no escape. On a `&str` parameter
//! the evaluator also decides `starts_with`, `ends_with` and `contains` with
//! a plain char or string literal, and `is_empty()` (#20277). A `?`, any
//! other method call, a receiver field, a computed argument or any other
//! shape is not read, and the row keeps today's reading.
//!
//! #20277: the same reading tells whether an assertion's owner call leaves
//! before any code on a changed return line runs
//! ([`call_leaves_before_line`]), so its pin cannot confirm that line.
//!
//! #19487: an owner whose body names itself (as a call, a path or a token
//! inside a macro) can call itself again with other arguments, so leaving the
//! outer call's branch does not by itself keep that call away from the
//! comparison. For such an owner a row is withdrawn only when the same
//! reading also shows the call skipping every expression that could run code
//! the reading cannot see. Only a closed subset counts as running nothing:
//! literals, locals and parameters, operators over integer and bool literals
//! and parameters, `&&`/`||`, references, casts, tuples, arrays, ranges,
//! plain blocks and control flow, and path calls to same-file functions whose
//! own bodies stay in that subset and never reach the owner. #20277 adds two
//! members: a `starts_with`, `ends_with`, `contains` or `is_empty` call on a
//! `&str` parameter with only char or string literal arguments, and an `Ok`,
//! `Err`, `Some` or same-file tuple-variant constructor whose value a `return`
//! moves out at once. Anything else (a
//! mention of the owner, a method call, a macro, a field access, an index, a
//! `?`, a struct literal, any other path or operator) keeps the row when the
//! call can reach it. A local is a name a pattern binds that no item or
//! `use` in the file also names. A method, or a parameter other than a
//! `bool`, a primitive integer, or a reference to one of those, to `str` or
//! to a slice of them, keeps every row, since dropping or coercing it may run
//! a `Drop` or `Deref` impl. So `fee(18, 0)` leaves by `if depth == 0 { return 0; }`
//! and is withdrawn even though the comparison's own `else` recurses, while a
//! guard, an exit, a statement before the exit or a fall-through path that
//! leaves the subset keeps the row. Recorded limits, both keeping the row: a
//! site in a guard that short-circuit skips still counts, and a call back
//! that a helper never takes for these inputs still counts. An owner whose
//! body never names itself reads as before for boundary rows, even when it
//! re-enters only through another function. The tail reading (#20277) reads
//! such an owner as re-entrant when another function in its file names it,
//! since a call to that helper may run the changed line (`if n < 0 { return
//! h(); }` with `fn h() { few(10) }`); a call back through another file is
//! a recorded limit there.

mod build_flag;

use self::build_flag::{Build, Truth};
use super::ParameterValue;
use crate::analysis::classify::PLAIN_MACROS;
use crate::analysis::facts::{FunctionSummary, member_crates::MemberCrates};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::{self, HasAttrs, HasGenericArgs, HasLoopBody, HasModuleItem, HasName};
use ra_ap_syntax::{AstNode, SourceFile, SyntaxKind, SyntaxNode, SyntaxToken, TextRange, TextSize};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The inclusive range of each primitive integer type. `usize` and `isize`
/// take their 32-bit ranges and `u128` stops at `i128::MAX`, so a literal
/// that fits here fits on every target.
const INTEGER_RANGES: &[(&str, i128, i128)] = &[
    ("u8", 0, u8::MAX as i128),
    ("u16", 0, u16::MAX as i128),
    ("u32", 0, u32::MAX as i128),
    ("u64", 0, u64::MAX as i128),
    ("u128", 0, i128::MAX),
    ("usize", 0, u32::MAX as i128),
    ("i8", i8::MIN as i128, i8::MAX as i128),
    ("i16", i16::MIN as i128, i16::MAX as i128),
    ("i32", i32::MIN as i128, i32::MAX as i128),
    ("i64", i64::MIN as i128, i64::MAX as i128),
    ("i128", i128::MIN, i128::MAX),
    ("isize", i32::MIN as i128, i32::MAX as i128),
];

fn integer_range(ty: &str) -> Option<(i128, i128)> {
    INTEGER_RANGES
        .iter()
        .find(|(name, _, _)| *name == ty)
        .map(|(_, low, high)| (*low, *high))
}

/// A plain decimal integer (`10`, `1_000`, `-3`): no suffix, no radix prefix.
fn decimal(text: &str) -> Option<i128> {
    let text = text.trim();
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, text),
    };
    if !digits.starts_with(|ch: char| ch.is_ascii_digit())
        || !digits.chars().all(|ch| ch.is_ascii_digit() || ch == '_')
    {
        return None;
    }
    let digits: String = digits.chars().filter(|ch| *ch != '_').collect();
    let value = digits.parse::<i128>().ok()?;
    Some(if negative { -value } else { value })
}

/// Whether `value` is a plain decimal that fits the integer type `ty`, a
/// `true`/`false` for a `bool`, or for a `&str` a string literal with no
/// escape, raw delimiter or control character.
fn cell_fits(ty: &str, value: &str) -> bool {
    if is_str_reference(ty) {
        return value.len() >= 2
            && value.starts_with('"')
            && value.ends_with('"')
            && !value[1..value.len() - 1].contains(['"', '\\'])
            && !value.chars().any(char::is_control);
    }
    match integer_range(ty) {
        Some((low, high)) => decimal(value).is_some_and(|value| low <= value && value <= high),
        None => matches!(value, "true" | "false"),
    }
}

/// #20277: `&str` or `&'a str`, so a `starts_with` call on it is `str`'s.
fn is_str_reference(ty: &str) -> bool {
    let compact: String = ty.chars().filter(|ch| !ch.is_whitespace()).collect();
    let Some(rest) = compact.strip_prefix('&') else {
        return false;
    };
    let rest = match rest.strip_prefix('\'') {
        Some(lifetime) => {
            let end = lifetime
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
                .unwrap_or(lifetime.len());
            if end == 0 {
                return false;
            }
            &lifetime[end..]
        }
        None => rest,
    };
    rest == "str"
}

/// The owner's control flow around one changed line, read once per probe.
pub(super) struct EarlierExit<'a> {
    file: SourceFile,
    body: ast::BlockExpr,
    /// The owner's name.
    name: String,
    owner_file: PathBuf,
    /// The owner's whole file, to read same-file calls; `None` reads only the
    /// owner, and every call then counts as unresolved.
    file_source: Option<&'a str>,
    /// `file_source`, parsed only once a condition names a constant.
    whole_file: OnceCell<Option<SourceFile>>,
    /// Every place in the body that could re-enter a re-entrant owner, read
    /// only once a row could be withdrawn. Empty for any other owner.
    reentry: OnceCell<Vec<SyntaxNode>>,
    /// Whether a same-file function that names the owner makes it re-entrant
    /// even when its own body does not (the tail reading, #20277 review).
    helpers_reenter: bool,
    /// `(parameter, declared type)` for each parameter a row may decide a
    /// condition with.
    typed: Vec<(String, String)>,
    /// Every comparison that starts on the changed line, or with
    /// [`Targets::Line`] every node that starts there.
    comparisons: Vec<SyntaxNode>,
    /// What the manifests say about the owner's package.
    crates: &'a MemberCrates,
    /// The parameter each argument position binds, `None` for a pattern.
    /// Empty for a method, whose receiver shifts the positions.
    positional: Vec<Option<String>>,
}

/// What on the changed line a row must leave before.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Targets {
    /// The comparisons that start on the line.
    Comparisons,
    /// #20277: every node that starts on the line, so a row is withdrawn
    /// only when it leaves before all of the line's code runs.
    Line,
    /// #23587: every node that starts on the line, read for a call that has
    /// to be shown to run them ([`call_surely_reaches_line`]).
    Reached,
}

/// One test call, as far as a condition in the owner can read it.
struct Call<'a> {
    /// The cells of the readable parameters.
    inputs: Vec<(String, String)>,
    build: Build<'a>,
    /// Whether only a condition with a known value counts.
    surely: bool,
}

/// Whether `test`, a test's file, runs the owner compiled with `cfg(test)`:
/// a test beside the owner does, one under `tests/` does not.
fn owner_built_for_test(owner: &Path, test: &Path) -> Option<bool> {
    if owner == test {
        return Some(true);
    }
    let within = |name: &str| test.components().any(|part| part.as_os_str() == name);
    (within("tests") && !within("src")).then_some(false)
}

impl<'a> EarlierExit<'a> {
    /// `None` when the owner does not parse as one function, the changed
    /// line holds no comparison, or nothing around it could show a row
    /// leaving first.
    pub(super) fn read(
        owner: &FunctionSummary,
        file_source: Option<&'a str>,
        line: usize,
        crates: &'a MemberCrates,
    ) -> Option<Self> {
        Self::read_targets(owner, file_source, line, Targets::Comparisons, crates)
    }

    fn read_targets(
        owner: &FunctionSummary,
        file_source: Option<&'a str>,
        line: usize,
        targets: Targets,
        crates: &'a MemberCrates,
    ) -> Option<Self> {
        let offset = line.checked_sub(owner.start_line)?;
        let text = owner.body.as_str();
        let mut start = 0usize;
        for _ in 0..offset {
            start += text.get(start..)?.find('\n')? + 1;
        }
        let end = text
            .get(start..)?
            .find('\n')
            .map_or(text.len(), |at| start + at);
        let line_range = TextRange::new(
            TextSize::try_from(start).ok()?,
            TextSize::try_from(end).ok()?,
        );
        // Nothing before the line or around it can take a row away without
        // one of these words.
        // A `Reached` read asks what runs, so a loop, `?` or closure counts
        // too and the shortcut does not apply.
        let head = text.get(..start)?;
        if targets != Targets::Reached
            && !["return", "if", "match"]
                .iter()
                .any(|word| head.contains(word))
        {
            return None;
        }
        let file = parse_clean_source_file_memoized(text)?.tree();
        let function = file.syntax().descendants().find_map(ast::Fn::cast)?;
        if function.async_token().is_some() {
            return None;
        }
        let body = function.body()?;
        let name = function.name()?.text().to_string();
        let comparisons: Vec<SyntaxNode> = match targets {
            Targets::Comparisons => body
                .syntax()
                .descendants()
                .filter_map(ast::BinExpr::cast)
                .filter(|bin| matches!(bin.op_kind(), Some(ast::BinaryOp::CmpOp(_))))
                .map(|bin| bin.syntax().clone())
                .filter(|node| line_range.contains(node.text_range().start()))
                .collect(),
            Targets::Line | Targets::Reached => body
                .syntax()
                .descendants()
                .filter(|node| line_range.contains(node.text_range().start()))
                .collect(),
        };
        if comparisons.is_empty() {
            return None;
        }
        let typed = readable_parameters(&function, &body)?;
        let param_list = function.param_list()?;
        let positional = if param_list.self_param().is_some() {
            Vec::new()
        } else {
            param_list
                .params()
                .map(|param| match param.pat() {
                    Some(ast::Pat::IdentPat(ident)) => {
                        ident.name().map(|name| name.text().to_string())
                    }
                    _ => None,
                })
                .collect()
        };
        Some(Self {
            file,
            body,
            name,
            owner_file: owner.file.clone(),
            file_source,
            whole_file: OnceCell::new(),
            reentry: OnceCell::new(),
            helpers_reenter: matches!(targets, Targets::Line),
            typed,
            comparisons,
            positional,
            crates,
        })
    }

    /// Whether the call that produced `row` leaves the owner before it
    /// evaluates any comparison on the changed line, or may do so by a
    /// condition the build fixes.
    pub(super) fn takes(&self, row: &[ParameterValue]) -> bool {
        self.leaves(row, false)
    }

    /// [`Self::takes`], decided by values this reading knows alone.
    fn surely_takes(&self, row: &[ParameterValue]) -> bool {
        self.leaves(row, true)
    }

    fn leaves(&self, row: &[ParameterValue], surely: bool) -> bool {
        let test = row
            .iter()
            .find_map(|cell| cell.file.as_deref())
            .and_then(|file| owner_built_for_test(&self.owner_file, file));
        self.leaves_with(self.inputs(row), test, surely)
    }

    /// [`Self::takes`] for a call written with these argument texts in
    /// `test_file`, read by position. A method, or a call with another
    /// argument count, is not read.
    fn takes_arguments(&self, arguments: &[String], test_file: &Path) -> bool {
        if self.positional.is_empty() || self.positional.len() != arguments.len() {
            return false;
        }
        let inputs: Vec<(String, String)> = self
            .typed
            .iter()
            .filter_map(|(name, ty)| {
                let at = self
                    .positional
                    .iter()
                    .position(|bound| bound.as_deref() == Some(name.as_str()))?;
                let value = arguments.get(at)?.trim();
                cell_fits(ty, value).then(|| (name.clone(), value.to_string()))
            })
            .collect();
        self.leaves_with(
            inputs,
            owner_built_for_test(&self.owner_file, test_file),
            false,
        )
    }

    fn leaves_with(&self, inputs: Vec<(String, String)>, test: Option<bool>, surely: bool) -> bool {
        let call = Call {
            inputs,
            build: Build {
                test,
                owner_file: &self.owner_file,
                crates: self.crates,
            },
            surely,
        };
        self.comparisons
            .iter()
            .all(|comparison| self.leaves_before(comparison, &call))
            && self
                .reentry_sites()
                .iter()
                .all(|site| self.leaves_before(site, &call))
    }

    /// Whether these inputs run every node that starts on the changed line:
    /// each enclosing `if`, `match`, `&&` or `||` is decided towards it, and no earlier
    /// statement can leave the owner. Anything not read is `false`, so this
    /// is the positive counterpart of [`Self::leaves`], not its negation.
    fn surely_reaches(&self, call: &Call<'_>) -> bool {
        self.comparisons
            .iter()
            .all(|target| self.node_surely_runs(target, call))
    }

    fn node_surely_runs(&self, target: &SyntaxNode, call: &Call<'_>) -> bool {
        let range = target.text_range();
        let within = |node: &SyntaxNode| node.text_range().contains_range(range);
        for node in target.ancestors().skip(1) {
            if self.may_leave_within(&node, range) {
                return false;
            }
            if let Some(list) = ast::StmtList::cast(node.clone()) {
                if !list
                    .statements()
                    .take_while(|statement| statement.syntax().text_range().end() <= range.start())
                    .all(|statement| self.statement_passes(&statement, call))
                {
                    return false;
                }
            } else if let Some(branch) = ast::IfExpr::cast(node.clone()) {
                if branch.condition().is_some_and(|it| within(it.syntax())) {
                    continue;
                }
                let in_then = branch.then_branch().is_some_and(|it| within(it.syntax()));
                let decided = branch.condition().and_then(|it| self.decide(&it, call));
                if decided != Some(Truth::Known(in_then)) {
                    return false;
                }
            } else if let Some(matched) = ast::MatchExpr::cast(node.clone()) {
                if !matched.expr().is_some_and(|it| within(it.syntax()))
                    && !self.arm_selected(&matched, range, call)
                {
                    return false;
                }
            } else if let Some(bin) = ast::BinExpr::cast(node.clone())
                && let Some(ast::BinaryOp::LogicOp(op)) = bin.op_kind()
                && bin.rhs().is_some_and(|it| within(it.syntax()))
            {
                // The right side of `&&` or `||` runs only past its left.
                let runs = matches!(op, ast::LogicOp::And);
                if bin.lhs().and_then(|it| self.decide(&it, call)) != Some(Truth::Known(runs)) {
                    return false;
                }
            } else {
                let opaque = match node.kind() {
                    SyntaxKind::MACRO_CALL if falls_through(&node) => false,
                    SyntaxKind::CLOSURE_EXPR
                    | SyntaxKind::FN
                    | SyntaxKind::IMPL
                    | SyntaxKind::TRAIT
                    | SyntaxKind::MODULE
                    | SyntaxKind::CONST
                    | SyntaxKind::STATIC
                    | SyntaxKind::MACRO_CALL
                    | SyntaxKind::WHILE_EXPR
                    | SyntaxKind::FOR_EXPR
                    | SyntaxKind::LOOP_EXPR
                    | SyntaxKind::LET_ELSE => true,
                    SyntaxKind::BLOCK_EXPR => {
                        ast::BlockExpr::cast(node.clone()).is_none_or(|block| !plain_block(&block))
                    }
                    _ => false,
                };
                if opaque {
                    return false;
                }
            }
            if node == *self.body.syntax() {
                return true;
            }
        }
        false
    }

    /// Whether something `node` evaluates before the code at `range`, inside
    /// the same expression, may leave: an earlier operand, receiver or
    /// argument, the condition of an `if` or the scrutinee of a `match`.
    /// Statements are read by [`Self::statement_passes`]; an earlier branch or
    /// arm does not run.
    fn may_leave_within(&self, node: &SyntaxNode, range: TextRange) -> bool {
        let before = |it: &SyntaxNode| it.text_range().end() <= range.start() && may_leave(it);
        if ast::StmtList::can_cast(node.kind()) || ast::MatchArmList::can_cast(node.kind()) {
            false
        } else if let Some(branch) = ast::IfExpr::cast(node.clone()) {
            branch.condition().is_some_and(|it| before(it.syntax()))
        } else {
            node.children().any(|child| before(&child))
        }
    }

    /// Whether control goes on past `statement` for these inputs.
    fn statement_passes(&self, statement: &ast::Stmt, call: &Call<'_>) -> bool {
        match statement {
            ast::Stmt::ExprStmt(statement) => match statement.expr() {
                Some(ast::Expr::IfExpr(branch)) => self.if_passes(&branch, call),
                _ => !may_leave(statement.syntax()),
            },
            _ => !may_leave(statement.syntax()),
        }
    }

    fn if_passes(&self, branch: &ast::IfExpr, call: &Call<'_>) -> bool {
        let Some(condition) = branch.condition() else {
            return false;
        };
        let Some(Truth::Known(value)) = self.decide(&condition, call) else {
            return !may_leave(branch.syntax());
        };
        if branch.attrs().next().is_some() || may_leave(condition.syntax()) {
            return false;
        }
        if value {
            return branch
                .then_branch()
                .is_some_and(|block| !may_leave(block.syntax()));
        }
        match branch.else_branch() {
            Some(ast::ElseBranch::Block(block)) => !may_leave(block.syntax()),
            Some(ast::ElseBranch::IfExpr(next)) => self.if_passes(&next, call),
            None => true,
        }
    }

    /// Whether these inputs select the arm of `matched` that holds `range`.
    /// Read like [`Self::arm_untaken`]; anything not read is `false`.
    fn arm_selected(&self, matched: &ast::MatchExpr, range: TextRange, call: &Call<'_>) -> bool {
        let Some(scrutinee) = matched
            .expr()
            .and_then(|expr| self.input(&expr, &call.inputs))
        else {
            return false;
        };
        let Some(arms) = matched.match_arm_list() else {
            return false;
        };
        if matched.attrs().next().is_some() {
            return false;
        }
        for arm in arms.arms() {
            if arm.guard().is_some() || arm.attrs().next().is_some() {
                return false;
            }
            match arm.pat().and_then(|pat| pattern_matches(&pat, &scrutinee)) {
                Some(true) => return arm.syntax().text_range().contains_range(range),
                Some(false) => {}
                None => return false,
            }
        }
        false
    }

    /// The places a re-entrant owner could call itself again from; empty
    /// for an owner that is not re-entrant, which reads as before.
    fn reentry_sites(&self) -> &[SyntaxNode] {
        self.reentry.get_or_init(|| {
            let mentions = mentions(&self.name, &self.body);
            let file = self
                .file_source
                .and_then(parse_clean_source_file_memoized)
                .map(|parsed| parsed.tree());
            // For the tail reading, an owner that never names itself can
            // still be called again through a same-file helper that names it
            // (`if n < 0 { return h(); }` with `fn h() { few(10) }`), so it is
            // re-entrant too. The boundary-row reading keeps #19487's choice.
            if mentions.is_empty()
                && !(self.helpers_reenter
                    && file
                        .as_ref()
                        .is_some_and(|file| named_by_another_function(&self.name, file)))
            {
                return Vec::new();
            }
            // Without the whole file nothing else in it can be read, so the
            // whole body stands as one site and no row is withdrawn.
            let Some(file) = file else {
                return vec![self.body.syntax().clone()];
            };
            let Some(function) = self.body.syntax().parent().and_then(ast::Fn::cast) else {
                return vec![self.body.syntax().clone()];
            };
            reentry_sites(
                &self.name,
                &function,
                &self.body,
                mentions,
                &FileCalls::read(&file),
            )
        })
    }

    /// The row's cells for the readable parameters: one cell per parameter,
    /// a `true`/`false` for a `bool`, a decimal that fits for an integer.
    fn inputs(&self, row: &[ParameterValue]) -> Vec<(String, String)> {
        self.typed
            .iter()
            .filter_map(|(name, ty)| {
                let mut cells = row.iter().filter(|cell| cell.parameter == *name);
                let (Some(cell), None) = (cells.next(), cells.next()) else {
                    return None;
                };
                let value = cell.value.trim();
                cell_fits(ty, value).then(|| (name.clone(), value.to_string()))
            })
            .collect()
    }

    fn leaves_before(&self, target: &SyntaxNode, call: &Call<'_>) -> bool {
        let range = target.text_range();
        let mut chain: Vec<SyntaxNode> = Vec::new();
        for ancestor in target.ancestors().skip(1) {
            if ancestor == *self.body.syntax() {
                chain.push(ancestor);
                break;
            }
            // A closure, nested item or deferred block may run at another
            // time than its place in the body says.
            let opaque = match ancestor.kind() {
                SyntaxKind::CLOSURE_EXPR
                | SyntaxKind::FN
                | SyntaxKind::IMPL
                | SyntaxKind::TRAIT
                | SyntaxKind::MODULE
                | SyntaxKind::CONST
                | SyntaxKind::STATIC
                | SyntaxKind::MACRO_CALL => true,
                SyntaxKind::BLOCK_EXPR => {
                    ast::BlockExpr::cast(ancestor.clone()).is_none_or(|block| !plain_block(&block))
                }
                _ => false,
            };
            if opaque {
                return false;
            }
            chain.push(ancestor);
        }
        if chain.last() != Some(self.body.syntax()) {
            return false;
        }
        chain.iter().any(|node| {
            if let Some(list) = ast::StmtList::cast(node.clone()) {
                return list
                    .statements()
                    .take_while(|statement| statement.syntax().text_range().end() <= range.start())
                    .any(|statement| self.statement_returns(&statement, call));
            }
            if let Some(branch) = ast::IfExpr::cast(node.clone()) {
                return self.branch_untaken(&branch, range, call);
            }
            if let Some(matched) = ast::MatchExpr::cast(node.clone()) {
                return self.arm_untaken(&matched, range, call);
            }
            false
        })
    }

    /// An earlier statement that returns for these inputs: an `if` chain
    /// whose taken branch always returns, or a `while` entered at once
    /// whose body always returns.
    fn statement_returns(&self, statement: &ast::Stmt, call: &Call<'_>) -> bool {
        let ast::Stmt::ExprStmt(statement) = statement else {
            return false;
        };
        match statement.expr() {
            Some(ast::Expr::IfExpr(branch)) => self.if_returns(&branch, call),
            Some(ast::Expr::WhileExpr(looped)) => {
                looped.attrs().next().is_none()
                    && looped.condition().is_some_and(|condition| {
                        self.decide(&condition, call)
                            .is_some_and(|decided| decided.may_be(true))
                    })
                    && looped.loop_body().is_some_and(|body| always_returns(&body))
            }
            _ => false,
        }
    }

    fn if_returns(&self, branch: &ast::IfExpr, call: &Call<'_>) -> bool {
        if branch.attrs().next().is_some() {
            return false;
        }
        let Some(decided) = branch
            .condition()
            .and_then(|condition| self.decide(&condition, call))
        else {
            return false;
        };
        let taken = |value: bool| {
            if value {
                return branch
                    .then_branch()
                    .is_some_and(|block| always_returns(&block));
            }
            match branch.else_branch() {
                Some(ast::ElseBranch::Block(block)) => always_returns(&block),
                Some(ast::ElseBranch::IfExpr(next)) => self.if_returns(&next, call),
                None => false,
            }
        };
        [true, false]
            .into_iter()
            .any(|value| decided.may_be(value) && taken(value))
    }

    /// The comparison sits in the branch of `branch` these inputs do not
    /// take.
    fn branch_untaken(&self, branch: &ast::IfExpr, range: TextRange, call: &Call<'_>) -> bool {
        if branch.attrs().next().is_some() {
            return false;
        }
        let within = |node: &SyntaxNode| node.text_range().contains_range(range);
        let in_then = branch
            .then_branch()
            .is_some_and(|block| within(block.syntax()));
        let in_else = match branch.else_branch() {
            Some(ast::ElseBranch::Block(block)) => within(block.syntax()),
            Some(ast::ElseBranch::IfExpr(next)) => within(next.syntax()),
            None => false,
        };
        if in_then == in_else {
            return false;
        }
        branch
            .condition()
            .and_then(|condition| self.decide(&condition, call))
            .is_some_and(|decided| decided.may_be(in_else))
    }

    /// The comparison sits in an arm of `matched` other than the one these
    /// inputs select. Arms are read in order up to the selected one; a
    /// guard, attribute or pattern that is not a literal, `_` or an
    /// alternation of them before that point leaves the match unread.
    fn arm_untaken(&self, matched: &ast::MatchExpr, range: TextRange, call: &Call<'_>) -> bool {
        let Some(scrutinee) = matched
            .expr()
            .and_then(|expr| self.input(&expr, &call.inputs))
        else {
            return false;
        };
        let Some(arms) = matched.match_arm_list() else {
            return false;
        };
        if matched.attrs().next().is_some() {
            return false;
        }
        for arm in arms.arms() {
            let holds_comparison = arm.syntax().text_range().contains_range(range);
            if arm.guard().is_some() || arm.attrs().next().is_some() {
                return false;
            }
            match arm.pat().and_then(|pat| pattern_matches(&pat, &scrutinee)) {
                Some(true) => return !holds_comparison,
                Some(false) => {}
                None => return false,
            }
        }
        false
    }

    /// The literal a bare parameter path holds in this row.
    fn input(&self, expr: &ast::Expr, inputs: &[(String, String)]) -> Option<Scalar> {
        let ast::Expr::PathExpr(path) = expr else {
            return None;
        };
        let path = path.path()?;
        if path.qualifier().is_some() {
            return None;
        }
        let name = path.segment()?.name_ref()?.text().to_string();
        let (_, value) = inputs.iter().find(|(input, _)| *input == name)?;
        Scalar::read(value)
    }

    /// The condition's value for this call: from its inputs, from what the
    /// build fixes ([`build_flag`]), or from both joined by `&&`, `||`, `!`.
    fn decide(&self, condition: &ast::Expr, call: &Call<'_>) -> Option<Truth> {
        let decided = self.decide_parts(condition, call)?;
        (!call.surely || decided != Truth::Open).then_some(decided)
    }

    fn decide_parts(&self, condition: &ast::Expr, call: &Call<'_>) -> Option<Truth> {
        if let Some(value) = self.decide_inputs(condition, &call.inputs) {
            return Some(Truth::Known(value));
        }
        match condition {
            ast::Expr::ParenExpr(paren) => self.decide_parts(&paren.expr()?, call),
            ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Not) => {
                self.decide_parts(&prefix.expr()?, call).map(Truth::negated)
            }
            ast::Expr::BinExpr(bin) => {
                let ast::BinaryOp::LogicOp(op) = bin.op_kind()? else {
                    return None;
                };
                let left = self.decide_parts(&bin.lhs()?, call)?;
                let right = self.decide_parts(&bin.rhs()?, call)?;
                Some(left.joined(right, matches!(op, ast::LogicOp::Or)))
            }
            ast::Expr::MacroExpr(expr) => build_flag::cfg_macro(expr, &call.build),
            ast::Expr::PathExpr(path) => {
                let path = path.path()?;
                if path.qualifier().is_some() {
                    return None;
                }
                let name = path.segment()?.name_ref()?.text().to_string();
                let bound = self
                    .file
                    .syntax()
                    .descendants()
                    .filter_map(ast::IdentPat::cast)
                    .any(|ident| ident.name().is_some_and(|bound| bound.text() == name));
                if bound {
                    return None;
                }
                let source = self.file_source?;
                if !source.contains(&format!("const {name}")) {
                    return None;
                }
                let file = self.whole_file.get_or_init(|| {
                    parse_clean_source_file_memoized(source).map(|parsed| parsed.tree())
                });
                build_flag::constant(file.as_ref()?, (&name, &self.name), &call.build)
            }
            _ => None,
        }
    }

    /// The condition's value for these inputs. Every name it reads must be
    /// an input, and every integer literal must be a plain decimal that
    /// fits each integer type in play (and `i32`, the type of a literal no
    /// operand types), so the untyped evaluator cannot disagree with a
    /// wrapped literal.
    fn decide_inputs(&self, condition: &ast::Expr, inputs: &[(String, String)]) -> Option<bool> {
        let mut ranges = vec![(i32::MIN as i128, i32::MAX as i128)];
        for token in condition
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
        {
            match token.kind() {
                // #20277: the name of a `str` method the evaluator decides
                // only on a `&str` parameter it reads.
                SyntaxKind::IDENT
                    if crate::analysis::test_stub::TEXT_METHODS.contains(&token.text())
                        && token
                            .parent()
                            .and_then(|name| name.parent())
                            .is_some_and(|call| call.kind() == SyntaxKind::METHOD_CALL_EXPR) => {}
                SyntaxKind::IDENT => {
                    let (name, _) = inputs.iter().find(|(name, _)| name == token.text())?;
                    let (_, ty) = self.typed.iter().find(|(typed, _)| typed == name)?;
                    if let Some(range) = integer_range(ty) {
                        ranges.push(range);
                    }
                }
                SyntaxKind::INT_NUMBER => {
                    decimal(token.text())?;
                }
                _ => {}
            }
        }
        let literals_fit = condition
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.kind() == SyntaxKind::INT_NUMBER)
            .filter_map(|token| decimal(token.text()))
            .all(|value| ranges.iter().all(|(_, high)| value <= *high));
        if !literals_fit {
            return None;
        }
        crate::analysis::test_stub::condition_value_with_text_methods(&self.file, condition, inputs)
    }
}

/// A `bool` or integer literal value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scalar {
    Int(i128),
    Bool(bool),
}

impl Scalar {
    fn read(text: &str) -> Option<Self> {
        match text.trim() {
            "true" => Some(Self::Bool(true)),
            "false" => Some(Self::Bool(false)),
            other => decimal(other).map(Self::Int),
        }
    }
}

/// Whether `pat` matches `value`; `None` when the pattern is not a literal,
/// `_` or an alternation of them.
fn pattern_matches(pat: &ast::Pat, value: &Scalar) -> Option<bool> {
    match pat {
        ast::Pat::WildcardPat(_) => Some(true),
        ast::Pat::LiteralPat(literal) => {
            let theirs = Scalar::read(&literal.syntax().text().to_string())?;
            match (theirs, value) {
                (Scalar::Int(_), Scalar::Int(_)) | (Scalar::Bool(_), Scalar::Bool(_)) => {
                    Some(theirs == *value)
                }
                _ => None,
            }
        }
        ast::Pat::OrPat(or) => {
            let mut any = false;
            for alternative in or.pats() {
                any |= pattern_matches(&alternative, value)?;
            }
            Some(any)
        }
        ast::Pat::ParenPat(paren) => pattern_matches(&paren.pat()?, value),
        _ => None,
    }
}

/// A block with no `async`, `const`, `try` or generator modifier.
fn plain_block(block: &ast::BlockExpr) -> bool {
    matches!(
        block.modifier(),
        None | Some(ast::BlockModifier::Unsafe(_)) | Some(ast::BlockModifier::Label(_))
    )
}

/// Whether entering `block` always ends in its own final `return`: the last
/// statement or the tail is a `return`, nothing in the block can `break` or
/// `continue` past it, and no macro runs before it.
fn always_returns(block: &ast::BlockExpr) -> bool {
    if block.modifier().is_some() {
        return false;
    }
    let Some(list) = block.stmt_list() else {
        return false;
    };
    if list.attrs().next().is_some()
        || block.syntax().descendants().any(|node| {
            matches!(
                node.kind(),
                SyntaxKind::BREAK_EXPR | SyntaxKind::CONTINUE_EXPR
            )
        })
    {
        return false;
    }
    let statements: Vec<ast::Stmt> = list.statements().collect();
    let (before, last) = match list.tail_expr() {
        Some(tail) => (statements.as_slice(), Some(tail)),
        None => match statements.split_last() {
            Some((ast::Stmt::ExprStmt(last), before)) => (before, last.expr()),
            _ => return false,
        },
    };
    matches!(last, Some(ast::Expr::ReturnExpr(_)))
        && before.iter().all(|statement| {
            !statement
                .syntax()
                .descendants()
                .any(|node| node.kind() == SyntaxKind::MACRO_CALL)
        })
}

/// The functions one file declares, read only as far as the re-entry
/// reading needs: which ones may run code it cannot see, and which
/// same-file functions each one calls. Same-named functions share one entry,
/// so each name stands for all of them.
struct FileCalls {
    /// For each name: whether any body may run code beyond the closed
    /// subset [`FileCalls::purity`] reads, and the same-file names it calls.
    calls: BTreeMap<String, (bool, BTreeSet<String>)>,
    /// `(type, function)` for each function an `impl` block in this file
    /// declares, so `Type::function` resolves only to one declared here.
    impl_fns: BTreeSet<(String, String)>,
    /// Names a `use` item brings in, which may shadow a same-file name.
    imported: BTreeSet<String>,
    /// Some name may come from outside what the file declares: a glob `use`
    /// (any but `self::*`, and `super::*` except inside an inline `mod`) or a
    /// macro call in item position.
    glob: bool,
    /// Every name an item or enum variant in this file declares.
    items: BTreeSet<String>,
    /// The names of those that are not functions: a call to one builds a
    /// value (whose `Drop` may run) instead of calling a function.
    types: BTreeSet<String>,
    /// #20277: `(enum, variant)` for each tuple variant an enum in this file
    /// declares, so `Enum::Variant(..)` builds that variant.
    variants: BTreeSet<(String, String)>,
}

/// What evaluating one expression node can run.
enum Purity {
    /// Nothing beyond built-in operations on values the closed subset makes.
    Pure,
    /// A call to the same-file function of this name.
    Calls(String),
    /// Possibly any code: a method call, a macro, a field access (a `Deref`
    /// may run), an index, a `?`, a struct literal (a `Drop` may run), an
    /// operator not over integer and bool values, a path to anything but a
    /// local or parameter, or any shape the subset does not list.
    Open,
}

/// A function's names as the closed subset reads them.
struct Scope {
    /// Parameters declared `bool` or a primitive integer and bound nowhere
    /// else in the function: an operator over them runs no user code.
    primitives: BTreeSet<String>,
    /// #20277: parameters declared `&str` (no item or `use` stands for
    /// `str`) and bound nowhere else: a [`crate::analysis::test_stub::TEXT_METHODS`]
    /// call on one with literal arguments runs only `str`'s own code.
    strs: BTreeSet<String>,
    /// Every name a parameter or a pattern in the body binds, unless an
    /// item in the file or a `use` could also stand for it: `let G = G;`
    /// may name a unit struct, a const or a variant, not a fresh local.
    bound: BTreeSet<String>,
}

impl Scope {
    fn read(function: &ast::Fn, calls: &FileCalls) -> Self {
        let mut primitives = BTreeSet::new();
        let mut strs = BTreeSet::new();
        let mut bound = BTreeSet::new();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for ident in function
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
        {
            if let Some(name) = ident.name() {
                let name = name.text().to_string();
                *counts.entry(name.clone()).or_default() += 1;
                if !calls.glob && !calls.items.contains(&name) && !calls.imported.contains(&name) {
                    bound.insert(name);
                }
            }
        }
        for param in function
            .param_list()
            .into_iter()
            .flat_map(|list| list.params())
        {
            let (Some(ast::Pat::IdentPat(ident)), Some(ty)) = (param.pat(), param.ty()) else {
                continue;
            };
            if let Some(name) = ident.name().map(|name| name.text().to_string())
                && calls.scalar(&ty)
                && counts.get(&name) == Some(&1)
            {
                primitives.insert(name);
            } else if let Some(name) = ident.name().map(|name| name.text().to_string())
                && let ast::Type::RefType(reference) = &ty
                && reference
                    .ty()
                    .is_some_and(|inner| calls.std_name(&inner, "str"))
                && counts.get(&name) == Some(&1)
            {
                strs.insert(name);
            }
        }
        Self {
            primitives,
            strs,
            bound,
        }
    }
}

/// Whether every parameter of `function` is inert: a `bool`, a primitive
/// integer, or a reference to one of those, to `str` or to a slice of them.
/// Dropping such a value runs nothing, and neither does coercing it, so no
/// `Drop` or `Deref` impl can run on a parameter. A method's `self` is never
/// inert.
fn inert_parameters(function: &ast::Fn, calls: &FileCalls) -> bool {
    let inert = |ty: &ast::Type| -> bool {
        let mut ty = ty.clone();
        let mut referenced = false;
        while let ast::Type::RefType(reference) = &ty {
            let Some(inner) = reference.ty() else {
                return false;
            };
            ty = inner;
            referenced = true;
        }
        match &ty {
            ast::Type::SliceType(slice) => {
                referenced && slice.ty().is_some_and(|item| calls.scalar(&item))
            }
            _ => calls.scalar(&ty) || (referenced && calls.std_name(&ty, "str")),
        }
    };
    let Some(list) = function.param_list() else {
        return false;
    };
    list.self_param().is_none()
        && list
            .params()
            .all(|param| param.ty().is_some_and(|ty| inert(&ty)))
}

/// #20277: `s.starts_with('-')` and the other
/// [`crate::analysis::test_stub::TEXT_METHODS`] on a `&str` parameter, with
/// no turbofish and only char or string literal arguments.
fn str_method_on_parameter(call: &ast::MethodCallExpr, scope: &Scope) -> bool {
    use ast::HasArgList;
    let named = call.name_ref().is_some_and(|name| {
        crate::analysis::test_stub::TEXT_METHODS.contains(&name.text().to_string().as_str())
    });
    let receiver = match call.receiver() {
        Some(ast::Expr::PathExpr(path)) => path
            .path()
            .filter(|path| path.qualifier().is_none())
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|name| scope.strs.contains(name.text().to_string().as_str())),
        _ => false,
    };
    let literal_arguments = call.arg_list().is_some_and(|list| {
        list.args().all(|argument| match argument {
            ast::Expr::Literal(literal) => matches!(
                literal.kind(),
                ast::LiteralKind::Char(_) | ast::LiteralKind::String(_)
            ),
            _ => false,
        })
    });
    named && receiver && literal_arguments && call.generic_arg_list().is_none()
}

impl FileCalls {
    /// Whether `ty` spells `bool` or a primitive integer and nothing in the
    /// file declares or imports a type of that name.
    fn scalar(&self, ty: &ast::Type) -> bool {
        let text = ty.syntax().text().to_string();
        (text == "bool" || integer_range(&text).is_some()) && self.std_name(ty, &text)
    }

    /// Whether `ty` spells `name` and no item or `use` in the file can stand
    /// for it.
    fn std_name(&self, ty: &ast::Type, name: &str) -> bool {
        ty.syntax().text() == name && !self.types.contains(name) && !self.imported.contains(name)
    }

    fn read(file: &SourceFile) -> Self {
        let mut imported = BTreeSet::new();
        let mut impl_fns = BTreeSet::new();
        let mut glob = false;
        let mut items = BTreeSet::new();
        let mut types = BTreeSet::new();
        let mut variants = BTreeSet::new();
        let mut functions: Vec<(String, ast::Fn, ast::BlockExpr)> = Vec::new();
        for node in file.syntax().descendants() {
            if let Some(item) = ast::Enum::cast(node.clone())
                && let (Some(name), Some(list)) = (item.name(), item.variant_list())
            {
                for variant in list.variants() {
                    if let (Some(variant_name), Some(ast::FieldList::TupleFieldList(_))) =
                        (variant.name(), variant.field_list())
                    {
                        variants.insert((name.text().to_string(), variant_name.text().to_string()));
                    }
                }
            }
            if let Some(name) = item_name(&node) {
                if node.kind() != SyntaxKind::FN {
                    types.insert(name.clone());
                }
                items.insert(name);
            }
            // A macro in item position may declare any name.
            glob |= node.kind() == SyntaxKind::MACRO_CALL
                && node.parent().is_some_and(|parent| {
                    matches!(
                        parent.kind(),
                        SyntaxKind::SOURCE_FILE | SyntaxKind::ITEM_LIST | SyntaxKind::MACRO_ITEMS
                    )
                });
            // #19630: a generic parameter named like a primitive (`fn
            // fee<bool>`) is a declared type, not the primitive.
            if let Some(param) = ast::TypeParam::cast(node.clone())
                && let Some(name) = param.name()
            {
                types.insert(name.text().to_string());
            }
            if let Some(function) = ast::Fn::cast(node.clone()) {
                if let (Some(name), Some(body)) = (function.name(), function.body()) {
                    functions.push((name.text().to_string(), function, body));
                }
            } else if let Some(item) = ast::Use::cast(node.clone()) {
                // At a file's root, `super::*` brings in another file's names.
                let root = item
                    .syntax()
                    .parent()
                    .is_some_and(|parent| parent.kind() == SyntaxKind::SOURCE_FILE);
                for tree in item.syntax().descendants().filter_map(ast::UseTree::cast) {
                    if tree.star_token().is_some() {
                        let base = tree
                            .path()
                            .map(|path| path.syntax().text().to_string())
                            .unwrap_or_default();
                        glob |= base != "self" && (root || base != "super");
                    }
                }
                imported.extend(
                    item.syntax()
                        .descendants_with_tokens()
                        .filter_map(|element| element.into_token())
                        .filter(|token| token.kind() == SyntaxKind::IDENT)
                        .map(|token| token.text().to_string()),
                );
            } else if let Some(item) = ast::Impl::cast(node.clone())
                && let (Some(self_ty), Some(assoc_list)) = (
                    item.self_ty().and_then(|ty| last_segment(&ty)),
                    item.assoc_item_list(),
                )
            {
                for name in assoc_list.assoc_items().filter_map(|assoc| match assoc {
                    ast::AssocItem::Fn(function) => function.name(),
                    _ => None,
                }) {
                    impl_fns.insert((self_ty.clone(), name.text().to_string()));
                }
            }
        }
        let mut file_calls = Self {
            calls: functions
                .iter()
                .map(|(name, _, _)| (name.clone(), (false, BTreeSet::new())))
                .collect(),
            impl_fns,
            imported,
            glob,
            items,
            types,
            variants,
        };
        let mut calls = file_calls.calls.clone();
        for (name, function, body) in &functions {
            let scope = Scope::read(function, &file_calls);
            let mut open = !inert_parameters(function, &file_calls);
            let mut names = BTreeSet::new();
            for node in body.syntax().descendants() {
                match file_calls.purity(&node, &scope) {
                    Purity::Pure => {}
                    Purity::Calls(callee) => {
                        names.insert(callee);
                    }
                    Purity::Open => open = true,
                }
            }
            if let Some(entry) = calls.get_mut(name) {
                entry.0 |= open;
                entry.1.extend(names);
            }
        }
        file_calls.calls = calls;
        file_calls
    }

    /// What evaluating `node` itself can run, apart from its children, which
    /// are read on their own. A node that is not an expression is pure.
    fn purity(&self, node: &SyntaxNode, scope: &Scope) -> Purity {
        let Some(expr) = ast::Expr::cast(node.clone()) else {
            return Purity::Pure;
        };
        match &expr {
            ast::Expr::Literal(_)
            | ast::Expr::ParenExpr(_)
            | ast::Expr::TupleExpr(_)
            | ast::Expr::ArrayExpr(_)
            | ast::Expr::RefExpr(_)
            | ast::Expr::CastExpr(_)
            | ast::Expr::RangeExpr(_)
            | ast::Expr::IfExpr(_)
            | ast::Expr::MatchExpr(_)
            | ast::Expr::LetExpr(_)
            | ast::Expr::ReturnExpr(_)
            | ast::Expr::BreakExpr(_)
            | ast::Expr::ContinueExpr(_)
            | ast::Expr::LoopExpr(_)
            | ast::Expr::WhileExpr(_)
            | ast::Expr::UnderscoreExpr(_) => Purity::Pure,
            ast::Expr::BlockExpr(block) if plain_block(block) => Purity::Pure,
            ast::Expr::BinExpr(bin) => match bin.op_kind() {
                Some(ast::BinaryOp::LogicOp(_)) => Purity::Pure,
                _ if primitive(&expr, &scope.primitives) => Purity::Pure,
                _ => Purity::Open,
            },
            ast::Expr::PrefixExpr(_) if primitive(&expr, &scope.primitives) => Purity::Pure,
            ast::Expr::PathExpr(path) => {
                // A call's callee is read with the call.
                let callee = node
                    .parent()
                    .and_then(ast::CallExpr::cast)
                    .and_then(|call| call.expr())
                    .is_some_and(|callee| callee.syntax() == node);
                let local = path
                    .path()
                    .filter(|path| path.qualifier().is_none())
                    .and_then(|path| path.segment())
                    .and_then(|segment| segment.name_ref())
                    .is_some_and(|name| scope.bound.contains(name.text()));
                if callee || local {
                    Purity::Pure
                } else {
                    Purity::Open
                }
            }
            ast::Expr::CallExpr(call) if self.returned_constructor(call, scope) => Purity::Pure,
            ast::Expr::CallExpr(call) => self.callee(call, scope),
            ast::Expr::MethodCallExpr(call) if str_method_on_parameter(call, scope) => Purity::Pure,
            _ => Purity::Open,
        }
    }

    /// #20277: `Ok(..)`, `Err(..)`, `Some(..)` or a same-file enum's tuple
    /// variant `Enum::Variant(..)`, where no item, `use`, glob or binding can
    /// stand for the name, whose value the owner returns at once (it is the
    /// operand of a `return`, possibly inside other such constructors).
    /// Building it runs no code, and a value moved out is not dropped here.
    fn returned_constructor(&self, call: &ast::CallExpr, scope: &Scope) -> bool {
        let Some(ast::Expr::PathExpr(path)) = call.expr() else {
            return false;
        };
        let Some(path) = path.path() else {
            return false;
        };
        let Some(name) = path
            .segment()
            .filter(|segment| segment.generic_arg_list().is_none())
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().to_string())
        else {
            return false;
        };
        let constructor = match path.qualifier() {
            None => {
                matches!(name.as_str(), "Ok" | "Err" | "Some")
                    && !self.glob
                    && !self.imported.contains(&name)
                    && !self.items.contains(&name)
                    && !scope.bound.contains(&name)
            }
            Some(qualifier) => {
                qualifier.qualifier().is_none()
                    && qualifier
                        .segment()
                        .filter(|segment| segment.generic_arg_list().is_none())
                        .and_then(|segment| segment.name_ref())
                        .is_some_and(|ty| {
                            let ty = ty.text().to_string();
                            !self.imported.contains(&ty)
                                && self.variants.contains(&(ty, name.clone()))
                        })
            }
        };
        if !constructor {
            return false;
        }
        match call.syntax().parent() {
            Some(parent) if parent.kind() == SyntaxKind::RETURN_EXPR => true,
            Some(parent) if parent.kind() == SyntaxKind::ARG_LIST => parent
                .parent()
                .and_then(ast::CallExpr::cast)
                .is_some_and(|outer| self.returned_constructor(&outer, scope)),
            _ => false,
        }
    }

    /// A path call to a same-file function: `helper`, `Self::helper`, or
    /// `Pricing::helper` where an `impl Pricing` in this file declares
    /// `helper`, and no binding, `use` or glob import can stand for the name.
    fn callee(&self, call: &ast::CallExpr, scope: &Scope) -> Purity {
        let Some(ast::Expr::PathExpr(path)) = call.expr() else {
            return Purity::Open;
        };
        let Some(path) = path.path() else {
            return Purity::Open;
        };
        let Some(name) = path
            .segment()
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().to_string())
        else {
            return Purity::Open;
        };
        let here = match path.qualifier() {
            None => {
                !self.glob
                    && !self.imported.contains(&name)
                    && !self.types.contains(&name)
                    && !scope.bound.contains(&name)
            }
            Some(qualifier) => {
                qualifier.qualifier().is_none()
                    && qualifier.segment().is_some_and(|segment| {
                        let text = segment.syntax().text().to_string();
                        text == "Self" || self.impl_fns.contains(&(text, name.clone()))
                    })
            }
        };
        if here && self.calls.contains_key(&name) {
            Purity::Calls(name)
        } else {
            Purity::Open
        }
    }

    /// `owner` plus every same-file function that may reach it: one that
    /// calls a function in the set or may run code the subset cannot read.
    /// One pass over the reversed call graph.
    fn may_reach(&self, owner: &str) -> BTreeSet<String> {
        let mut callers: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut set = BTreeSet::from([owner.to_string()]);
        let mut work: Vec<String> = vec![owner.to_string()];
        for (name, (open, names)) in &self.calls {
            for callee in names {
                callers
                    .entry(callee.as_str())
                    .or_default()
                    .push(name.as_str());
            }
            if *open && set.insert(name.clone()) {
                work.push(name.clone());
            }
        }
        while let Some(name) = work.pop() {
            for caller in callers.get(name.as_str()).into_iter().flatten() {
                if set.insert((*caller).to_string()) {
                    work.push((*caller).to_string());
                }
            }
        }
        set
    }
}

/// The name `node` declares, if it is an item or an enum variant.
fn item_name(node: &SyntaxNode) -> Option<String> {
    let name = match node.kind() {
        SyntaxKind::FN
        | SyntaxKind::STRUCT
        | SyntaxKind::ENUM
        | SyntaxKind::UNION
        | SyntaxKind::CONST
        | SyntaxKind::STATIC
        | SyntaxKind::VARIANT
        | SyntaxKind::TRAIT
        | SyntaxKind::TYPE_ALIAS
        | SyntaxKind::MODULE
        | SyntaxKind::MACRO_RULES => node.children().find_map(ast::Name::cast)?,
        _ => return None,
    };
    Some(name.text().to_string())
}

/// The last path segment a type names, if it is a plain path.
fn last_segment(ty: &ast::Type) -> Option<String> {
    let ast::Type::PathType(path) = ty else {
        return None;
    };
    path.path()
        .and_then(|path| path.segment())
        .and_then(|segment| segment.name_ref())
        .map(|name| name.text().to_string())
}

/// An expression built only from integer and bool literals and `primitives`
/// parameters, with operators other than a deref or an assignment: it runs
/// no user code.
fn primitive(expr: &ast::Expr, primitives: &BTreeSet<String>) -> bool {
    match expr {
        ast::Expr::Literal(literal) => matches!(
            literal.kind(),
            ast::LiteralKind::IntNumber(_) | ast::LiteralKind::Bool(_)
        ),
        ast::Expr::PathExpr(path) => path
            .path()
            .filter(|path| path.qualifier().is_none())
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|name| primitives.contains(&name.text().to_string())),
        ast::Expr::ParenExpr(inner) => inner
            .expr()
            .is_some_and(|inner| primitive(&inner, primitives)),
        ast::Expr::PrefixExpr(prefix) => {
            !matches!(prefix.op_kind(), Some(ast::UnaryOp::Deref))
                && prefix
                    .expr()
                    .is_some_and(|inner| primitive(&inner, primitives))
        }
        ast::Expr::BinExpr(bin) => {
            !matches!(bin.op_kind(), Some(ast::BinaryOp::Assignment { .. }))
                && bin.lhs().is_some_and(|lhs| primitive(&lhs, primitives))
                && bin.rhs().is_some_and(|rhs| primitive(&rhs, primitives))
        }
        _ => false,
    }
}

/// Whether a function in `file` other than one named `name` spells `name` in
/// its body other than as a binding it declares (`let fee = ..`), so that
/// calling it may call the owner again.
fn named_by_another_function(name: &str, file: &SourceFile) -> bool {
    let in_a_function = file
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| function.name().is_none_or(|own| own.text() != name))
        // A test function calls the owner; the owner never calls it back.
        .filter(|function| !is_test_code(function))
        .filter_map(|function| function.body())
        .any(|body| {
            mentions(name, &body)
                .iter()
                .any(|node| node.kind() != SyntaxKind::NAME)
        });
    // A `macro_rules!` body is not a function, but a guard that expands it
    // (`return h!();`) runs whatever the owner's name means there.
    in_a_function
        || file
            .syntax()
            .descendants()
            .filter_map(ast::MacroRules::cast)
            .filter_map(|rules| rules.token_tree())
            .any(|tree| {
                tree.syntax()
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .any(|token| token.kind() == SyntaxKind::IDENT && token.text() == name)
            })
}

/// A `#[test]`-style function (`#[test]`, `#[tokio::test]`, `#[rstest]`), or
/// any function inside a module the cfg owner reads as test-only: code the
/// owner cannot call.
fn is_test_code(function: &ast::Fn) -> bool {
    let test_attribute = |attr: ast::Attr| {
        attr.path().is_some_and(|path| {
            let text = path.syntax().text().to_string();
            let leaf = text.rsplit("::").next().unwrap_or(&text);
            leaf == "test" || leaf == "rstest"
        })
    };
    // The shared cfg owner decides the test gate (`#[cfg(test)]`, and any
    // `cfg` that requires `test`), not a spelling compared here.
    let cfg_test = |attr: ast::Attr| {
        crate::analysis::facts::cfg_predicates::attribute_requires_test(
            &attr.syntax().text().to_string(),
        )
    };
    function.attrs().any(test_attribute)
        || function
            .syntax()
            .ancestors()
            .filter_map(ast::Module::cast)
            .any(|module| module.attrs().any(cfg_test))
}

/// Every token in `body` that spells the owner's name, as the node holding
/// it: a call, a path, a value or a token inside a macro.
fn mentions(name: &str, body: &ast::BlockExpr) -> Vec<SyntaxNode> {
    body.syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == name)
        .filter_map(|token| token.parent())
        .collect()
}

/// Every place in a self-naming owner's `body` that could make it call
/// itself again: each mention of the owner, a call to a same-file function
/// that may reach it, and every expression outside the closed subset
/// [`FileCalls::purity`] reads. When a parameter could run code on being
/// dropped, the whole body is one site, so no row is withdrawn.
fn reentry_sites(
    name: &str,
    function: &ast::Fn,
    body: &ast::BlockExpr,
    mentions: Vec<SyntaxNode>,
    calls: &FileCalls,
) -> Vec<SyntaxNode> {
    if !inert_parameters(function, calls) {
        return vec![body.syntax().clone()];
    }
    let scope = Scope::read(function, calls);
    let may_reach = calls.may_reach(name);
    let mut sites = mentions;
    sites.extend(
        body.syntax()
            .descendants()
            .filter(|node| match calls.purity(node, &scope) {
                Purity::Pure => false,
                Purity::Calls(callee) => may_reach.contains(&callee),
                Purity::Open => true,
            }),
    );
    sites
}

/// The parameters a row may decide a condition with: a plain, non-`mut`,
/// by-value binding declared `bool` or a primitive integer, whose name the
/// body binds nowhere else and passes to no macro. `None` when a parameter
/// has no readable pattern at all.
fn readable_parameters(function: &ast::Fn, body: &ast::BlockExpr) -> Option<Vec<(String, String)>> {
    let bound_in_body = |name: &str| {
        body.syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .any(|ident| ident.name().is_some_and(|bound| bound.text() == name))
    };
    let named_in_macro = |name: &str| {
        body.syntax()
            .descendants()
            .filter(|node| node.kind() == SyntaxKind::MACRO_CALL)
            .any(|call| {
                call.descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .any(|token| token.kind() == SyntaxKind::IDENT && token.text() == name)
            })
    };
    let mut typed = Vec::new();
    for param in function.param_list()?.params() {
        let Some(ast::Pat::IdentPat(ident)) = param.pat() else {
            continue;
        };
        if ident.mut_token().is_some() || ident.ref_token().is_some() || ident.pat().is_some() {
            continue;
        }
        let Some(name) = ident.name().map(|name| name.text().to_string()) else {
            continue;
        };
        let Some(ty) = param.ty().map(|ty| ty.syntax().text().to_string()) else {
            continue;
        };
        let ty = ty.trim().to_string();
        if (ty != "bool" && integer_range(&ty).is_none() && !is_str_reference(&ty))
            || bound_in_body(&name)
            || named_in_macro(&name)
        {
            continue;
        }
        typed.push((name, ty));
    }
    Some(typed)
}

/// `rows` without the calls shown to leave `owner` before the comparison on
/// `line`. Every row stays when nothing can be read.
pub(super) fn reaching_rows(
    owner: &FunctionSummary,
    file_source: Option<&str>,
    line: usize,
    rows: Vec<Vec<ParameterValue>>,
    index: &crate::analysis::rust_index::RustIndex,
) -> Vec<Vec<ParameterValue>> {
    if rows.is_empty() {
        return rows;
    }
    match EarlierExit::read(owner, file_source, line, &index.member_crates) {
        Some(exits) => rows.into_iter().filter(|row| !exits.takes(row)).collect(),
        None => rows,
    }
}

/// #20277: whether a call of `owner` written with these argument texts is
/// shown to leave the owner before any code on `line` runs, by the same
/// reading as [`reaching_rows`]: an earlier `if` whose condition the literal
/// arguments decide and whose taken branch always returns, a branch of an
/// enclosing `if` the arguments decide the other way, or a `match` arm they
/// do not select. `false` whenever anything is not read.
pub(super) fn call_leaves_before_line(
    owner: &FunctionSummary,
    file_source: Option<&str>,
    line: usize,
    (arguments, test_file): (&[String], &Path),
    crates: &MemberCrates,
) -> bool {
    EarlierExit::read_targets(owner, file_source, line, Targets::Line, crates)
        .is_some_and(|exits| exits.takes_arguments(arguments, test_file))
}

/// #23587: whether a call of `owner` with these arguments is shown to run
/// the code that starts on `line`. An argument the caller does not know is
/// `None`; a condition that needs it is then not decided. `false` whenever
/// anything is not read.
pub(super) fn call_surely_reaches_line(
    owner: &FunctionSummary,
    file_source: Option<&str>,
    line: usize,
    (arguments, test_file): (&[Option<String>], &Path),
    crates: &MemberCrates,
) -> bool {
    let Some(mut read) =
        EarlierExit::read_targets(owner, file_source, line, Targets::Reached, crates)
    else {
        return false;
    };
    // A method's receiver shifts the positions, so its inputs stay unread.
    let mut inputs: Vec<(String, String)> = read
        .typed
        .iter()
        .filter_map(|(name, ty)| {
            let at = read
                .positional
                .iter()
                .position(|bound| bound.as_deref() == Some(name.as_str()))?;
            let value = arguments.get(at)?.as_deref()?.trim();
            cell_fits(ty, value).then(|| (name.clone(), value.to_string()))
        })
        .collect();
    for (name, ty, value) in literal_names(&read, owner, file_source) {
        if cell_fits(&ty, &value) {
            read.typed.push((name.clone(), ty));
            inputs.push((name, value));
        }
    }
    read.surely_reaches(&Call {
        inputs,
        build: Build {
            test: owner_built_for_test(&read.owner_file, test_file),
            owner_file: &read.owner_file,
            crates: read.crates,
        },
        surely: true,
    })
}

/// #23587: `(name, type, literal)` for each name an owner condition may read
/// as that literal:
///
/// - an immutable `let NAME = <integer>;` statement of the body, the only
///   pattern or `const` generic parameter of the owner that binds the name;
/// - a `const NAME: T = <integer>;` statement of the body, the only `const`
///   or `static` of that name in it;
/// - a `const NAME: T = <integer>;` that is an item of the same module node as
///   the owner `fn`, the only item of that module with that name, where the
///   module has no glob import, no import of the name and no item macro call.
///
/// No `const` is read under a name that a pattern or a `const` generic
/// parameter of the owner binds. A `const` may carry lint-level attributes only. Nothing is read when the
/// body holds a `use` item or a statement macro call that is not known to
/// fall through, either of which may bring another `NAME` into scope.
fn literal_names(
    read: &EarlierExit<'_>,
    owner: &FunctionSummary,
    file_source: Option<&str>,
) -> Vec<(String, String, String)> {
    let literal = |expr: Option<ast::Expr>| {
        integer_literal(&expr?.syntax().text().to_string()).map(|value| value.to_string())
    };
    let plain_name = |pat: Option<ast::Pat>| match pat? {
        ast::Pat::IdentPat(ident) if ident.mut_token().is_none() && ident.pat().is_none() => {
            ident.name()
        }
        _ => None,
    };
    // A pattern or a `const` generic parameter of the owner binds the name.
    let bound = |name: &str| {
        read.file
            .syntax()
            .descendants()
            .filter(|node| match node.kind() {
                SyntaxKind::IDENT_PAT => true,
                // A nested `fn`'s generics bind nothing in the owner.
                SyntaxKind::CONST_PARAM => {
                    node.ancestors()
                        .filter(|outer| outer.kind() == SyntaxKind::FN)
                        .count()
                        == 1
                }
                _ => false,
            })
            .filter_map(|node| node.children().find_map(ast::Name::cast))
            .filter(|it| unraw(it.text()) == unraw(name))
            .count()
    };
    let inside = read.body.syntax();
    let brings_names = inside.descendants().any(|node| match node.kind() {
        SyntaxKind::USE => true,
        SyntaxKind::MACRO_CALL => {
            let statement = node.parent().is_some_and(|parent| match parent.kind() {
                SyntaxKind::MACRO_EXPR => parent.parent().is_some_and(|outer| {
                    matches!(outer.kind(), SyntaxKind::EXPR_STMT | SyntaxKind::STMT_LIST)
                }),
                SyntaxKind::STMT_LIST | SyntaxKind::MACRO_STMTS => true,
                _ => false,
            });
            statement && !falls_through(&node)
        }
        _ => false,
    });
    if brings_names {
        return Vec::new();
    }
    let declared_inside = |name: &str| {
        inside
            .descendants()
            .filter(|node| matches!(node.kind(), SyntaxKind::CONST | SyntaxKind::STATIC))
            .filter_map(|node| node.children().find_map(ast::Name::cast))
            .filter(|it| unraw(it.text()) == unraw(name))
            .count()
    };
    // The name, type and value of a `const` that only lint levels annotate.
    let plain_const = |constant: &ast::Const| {
        let inert = constant.attrs().all(|attr| is_inert(&attr));
        let value = literal(constant.body())?;
        let name = constant.name()?.text().to_string();
        let ty = constant.ty()?.syntax().text().to_string();
        inert.then_some((name, ty, value))
    };
    let mut found = Vec::new();
    for statement in read
        .body
        .stmt_list()
        .into_iter()
        .flat_map(|it| it.statements())
    {
        match statement {
            ast::Stmt::LetStmt(binding) => {
                if binding.attrs().next().is_some() || binding.let_else().is_some() {
                    continue;
                }
                let (Some(name), Some(value)) =
                    (plain_name(binding.pat()), literal(binding.initializer()))
                else {
                    continue;
                };
                let name = name.text().to_string();
                let ty = match binding.ty() {
                    Some(ty) => Some(ty.syntax().text().to_string()),
                    None => inferred_type(read, &name, &value),
                };
                if let Some(ty) = ty
                    && bound(&name) == 1
                    && declared_inside(&name) == 0
                {
                    found.push((name, ty, value));
                }
            }
            ast::Stmt::Item(ast::Item::Const(constant)) => {
                if let Some((name, ty, value)) = plain_const(&constant)
                    && bound(&name) == 0
                    && declared_inside(&name) == 1
                {
                    found.push((name, ty, value));
                }
            }
            _ => {}
        }
    }
    let Some(items) = file_source.and_then(|source| module_items_beside(source, owner)) else {
        return found;
    };
    let uses: Vec<ast::UseTree> = items
        .iter()
        .filter(|item| matches!(item, ast::Item::Use(_)))
        .flat_map(|item| item.syntax().descendants().filter_map(ast::UseTree::cast))
        .collect();
    if uses.iter().any(|tree| tree.star_token().is_some())
        || items
            .iter()
            .any(|item| matches!(item, ast::Item::MacroCall(_)))
    {
        return found;
    }
    for item in &items {
        let ast::Item::Const(constant) = item else {
            continue;
        };
        let Some((name, ty, value)) = plain_const(constant) else {
            continue;
        };
        let declared = items
            .iter()
            .filter_map(|item| item.syntax().children().find_map(ast::Name::cast))
            .filter(|it| unraw(it.text()) == unraw(&name))
            .count();
        let imported = uses
            .iter()
            .any(|tree| use_binds(tree).is_some_and(|it| it == unraw(&name)));
        if declared == 1 && !imported && bound(&name) == 0 && declared_inside(&name) == 0 {
            found.push((name, ty, value));
        }
    }
    found
}

/// An integer literal with no suffix, in any radix.
fn integer_literal(text: &str) -> Option<i128> {
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if let Some(digits) = text.strip_prefix(prefix) {
            return i128::from_str_radix(&digits.replace('_', ""), radix).ok();
        }
    }
    decimal(text)
}

/// A name without its raw-identifier marker: `r#debug` and `debug` are one.
fn unraw(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

/// The type an untyped `let NAME = value;` takes, when every comparison of
/// the body that names `NAME` sets it against a parameter of a plain integer
/// type that holds `value`, or against an integer literal that type holds.
/// Elsewhere the literal may wrap (`0xFF` as `i8`).
fn inferred_type(read: &EarlierExit<'_>, name: &str, value: &str) -> Option<String> {
    let names = |expr: &Option<ast::Expr>, wanted: &str| {
        expr.as_ref().is_some_and(|it| it.syntax().text() == wanted)
    };
    let mut found = None;
    let mut literals = Vec::new();
    for comparison in read
        .body
        .syntax()
        .descendants()
        .filter_map(ast::BinExpr::cast)
        .filter(|bin| matches!(bin.op_kind(), Some(ast::BinaryOp::CmpOp(_))))
    {
        let (left, right) = (comparison.lhs(), comparison.rhs());
        let other = match (names(&left, name), names(&right, name)) {
            (true, _) => right,
            (_, true) => left,
            _ => continue,
        };
        if let Some(literal) = other
            .as_ref()
            .and_then(|it| integer_literal(&it.syntax().text().to_string()))
        {
            literals.push(literal.to_string());
            continue;
        }
        let (_, ty) = read
            .typed
            .iter()
            .find(|(parameter, _)| names(&other, parameter))?;
        if integer_range(ty).is_none() || !cell_fits(ty, value) {
            return None;
        }
        found = Some(ty.clone());
    }
    // Compared with no parameter: `i8` holds it in any type the name may take.
    let ty = found.or_else(|| cell_fits("i8", value).then(|| "i8".to_string()))?;
    literals
        .iter()
        .all(|literal| cell_fits(&ty, literal))
        .then_some(ty)
}

/// The `fn` of `owner` in its file's syntax tree. `None` when not found once.
fn owner_function(source: &str, file: &SourceFile, owner: &FunctionSummary) -> Option<ast::Fn> {
    let line_of = |at: TextSize| {
        source
            .get(..usize::from(at))
            .map(|head| head.matches('\n').count() + 1)
    };
    let mut functions = file
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| {
            function.name().is_some_and(|name| {
                unraw(name.text()) == unraw(&owner.name)
                    && line_of(name.syntax().text_range().start())
                        .is_some_and(|line| (owner.start_line..=owner.end_line).contains(&line))
            })
        });
    let function = functions.next()?;
    functions.next().is_none().then_some(function)
}

/// The items of `node` when it is a file or the body of an inline `mod`.
fn module_items(node: &SyntaxNode) -> Option<Vec<ast::Item>> {
    if let Some(file) = SourceFile::cast(node.clone()) {
        return Some(file.items().collect());
    }
    ast::ItemList::cast(node.clone())
        .filter(|list| {
            list.syntax()
                .parent()
                .is_some_and(|outer| outer.kind() == SyntaxKind::MODULE)
        })
        .map(|list| list.items().collect())
}

/// The items of the module node that holds the `fn` of `owner` as one of its
/// items: the file's, or an inline `mod`'s. `None` for a method, a nested
/// `fn` or a file not read.
fn module_items_beside(source: &str, owner: &FunctionSummary) -> Option<Vec<ast::Item>> {
    let file = parse_clean_source_file_memoized(source)?.tree();
    module_items(&owner_function(source, &file, owner)?.syntax().parent()?)
}

/// How the module `owner` sits in, or its body, may bind a crate name.
pub(in crate::analysis) struct ScopeBinding {
    /// A `mod`, `extern crate .. as` or `use` there binds the name.
    pub(in crate::analysis) direct: bool,
    /// A glob import there may bring it.
    pub(in crate::analysis) glob: bool,
    /// The names bound by the `use` items the owner surely sees: those of its
    /// module and of the top of its body, with no attribute that may drop one.
    pub(in crate::analysis) used: Vec<String>,
}

/// [`ScopeBinding`] of `name` for `owner`. `None` when the file is not read.
pub(super) fn owner_scope_binding(
    source: &str,
    owner: &FunctionSummary,
    name: &str,
) -> Option<ScopeBinding> {
    let file = parse_clean_source_file_memoized(source)?.tree();
    let function = owner_function(source, &file, owner)?;
    let items = function
        .syntax()
        .ancestors()
        .find_map(|node| module_items(&node))?;
    let imports = items
        .iter()
        .filter(|item| matches!(item, ast::Item::Use(_)))
        .flat_map(|item| item.syntax().descendants())
        .chain(function.syntax().descendants());
    let mut found = ScopeBinding {
        direct: items
            .iter()
            .filter(|item| matches!(item, ast::Item::Module(_) | ast::Item::ExternCrate(_)))
            .any(|item| binds_name(item.syntax(), name)),
        glob: false,
        used: items
            .iter()
            .filter_map(|item| match item {
                ast::Item::Use(item) => Some(item.clone()),
                _ => None,
            })
            .chain(
                function
                    .body()
                    .and_then(|body| body.stmt_list())
                    .into_iter()
                    .flat_map(|list| list.syntax().children().filter_map(ast::Use::cast)),
            )
            .filter(|item| item.attrs().all(|attr| is_inert(&attr)))
            .flat_map(|item| item.syntax().descendants().filter_map(ast::UseTree::cast))
            .filter_map(|tree| use_binds(&tree))
            .collect(),
    };
    for node in imports {
        found.direct |= binds_name(&node, name);
        found.glob |= ast::UseTree::cast(node).is_some_and(|tree| tree.star_token().is_some());
    }
    Some(found)
}

/// The name a leaf of a `use` tree binds.
fn use_binds(tree: &ast::UseTree) -> Option<String> {
    if tree.use_tree_list().is_some() || tree.star_token().is_some() {
        return None;
    }
    if let Some(rename) = tree.rename() {
        return rename.name().map(|name| unraw(name.text()).to_string());
    }
    let last = tree.path()?.segment()?.syntax().text().to_string();
    if last != "self" {
        return Some(unraw(&last).to_string());
    }
    // `a::b::{self}` binds `b`.
    let outer = tree
        .syntax()
        .parent()?
        .parent()
        .and_then(ast::UseTree::cast)?;
    let outer = outer.path()?.segment()?.syntax().text().to_string();
    Some(unraw(&outer).to_string())
}

/// Whether `node` itself can hand control out of the code around it.
fn is_exit(node: &SyntaxNode) -> bool {
    match node.kind() {
        SyntaxKind::RETURN_EXPR
        | SyntaxKind::TRY_EXPR
        | SyntaxKind::BREAK_EXPR
        | SyntaxKind::CONTINUE_EXPR
        | SyntaxKind::LET_ELSE => true,
        SyntaxKind::MACRO_CALL => !falls_through(node),
        _ => false,
    }
}

/// Whether what `node` holds stays inside it: a closure, nested `fn` or
/// `async` block.
fn is_confining(node: &SyntaxNode) -> bool {
    match node.kind() {
        SyntaxKind::CLOSURE_EXPR | SyntaxKind::FN => true,
        SyntaxKind::BLOCK_EXPR => ast::BlockExpr::cast(node.clone())
            .is_some_and(|block| matches!(block.modifier(), Some(ast::BlockModifier::Async(_)))),
        _ => false,
    }
}

/// #23808: whether a `return` of `owner` itself spans `line`, as opposed to a
/// `return` of a closure, nested `fn` or `async` block inside it.
pub(super) fn line_is_in_return(owner: &FunctionSummary, line: usize) -> bool {
    let read = || -> Option<bool> {
        let offset = line.checked_sub(owner.start_line)?;
        let text = owner.body.as_str();
        let start: usize = text.split_inclusive('\n').take(offset).map(str::len).sum();
        let end = start + text.split_inclusive('\n').nth(offset)?.trim_end().len();
        let (start, end) = (
            TextSize::try_from(start).ok()?,
            TextSize::try_from(end).ok()?,
        );
        let file = parse_clean_source_file_memoized(text)?.tree();
        let function = file.syntax().descendants().find_map(ast::Fn::cast)?;
        let body = function.body()?;
        Some(body.syntax().descendants().any(|node| {
            node.kind() == SyntaxKind::RETURN_EXPR
                && node.text_range().start() < end
                && node.text_range().end() > start
                && !node
                    .ancestors()
                    .take_while(|outer| outer != body.syntax())
                    .any(|outer| is_confining(&outer))
        }))
    };
    read() == Some(true)
}

/// #23808: whether every call of `owner` that returns has run the code that
/// starts on `line`: it sits under no condition ([`LineGate::Clear`]), no
/// exit ends before it, and no `?` leaves on the line itself.
pub(super) fn line_is_unconditional(owner: &FunctionSummary, line: usize) -> bool {
    let read = || -> Option<bool> {
        let offset = line.checked_sub(owner.start_line)?;
        let text = owner.body.as_str();
        let start: usize = text.split_inclusive('\n').take(offset).map(str::len).sum();
        let end = start + text.split_inclusive('\n').nth(offset)?.trim_end().len();
        let (start, end) = (
            TextSize::try_from(start).ok()?,
            TextSize::try_from(end).ok()?,
        );
        let file = parse_clean_source_file_memoized(text)?.tree();
        let function = file.syntax().descendants().find_map(ast::Fn::cast)?;
        let body = function.body()?;
        Some(!body.syntax().descendants().any(|node| {
            let until = if node.kind() == SyntaxKind::TRY_EXPR {
                end
            } else {
                start
            };
            node.text_range().end() <= until
                && is_exit(&node)
                && !node
                    .ancestors()
                    .take_while(|outer| outer != body.syntax())
                    .any(|outer| is_confining(&outer))
        }))
    };
    line_gate(owner, line) == LineGate::Clear && read() == Some(true)
}

/// Whether `node` holds anything that can hand control out of the code
/// around it: `return`, `?`, `break`, `continue`, a `let ... else`, or a
/// macro not known to fall through.
fn may_leave(node: &SyntaxNode) -> bool {
    node.descendants().any(|inner| {
        is_exit(&inner)
            && !inner
                .ancestors()
                .take_while(|outer| outer != node)
                .any(|outer| is_confining(&outer))
    })
}

/// Macros beyond [`PLAIN_MACROS`] that hand control back: the standard
/// library's expression macros, and the `log` and `tracing` levels.
pub(super) const FALLS_THROUGH_MACROS: [&str; 21] = [
    "cfg",
    "column",
    "concat",
    "dbg",
    "debug",
    "env",
    "eprint",
    "error",
    "file",
    "format_args",
    "include_bytes",
    "include_str",
    "info",
    "line",
    "module_path",
    "option_env",
    "print",
    "stringify",
    "trace",
    "warn",
    "writeln",
];

fn is_plain_macro(name: &str) -> bool {
    PLAIN_MACROS.contains(&name) || FALLS_THROUGH_MACROS.contains(&name)
}

/// Whether the macro call `node` is one known not to leave the code around it:
/// a known macro whose arguments hold nothing that can.
fn falls_through(node: &SyntaxNode) -> bool {
    let Some(call) = ast::MacroCall::cast(node.clone()) else {
        return false;
    };
    let Some(path) = call.path() else {
        return false;
    };
    let path = path.syntax().text().to_string();
    let name = path
        .strip_prefix("log::")
        .or_else(|| path.strip_prefix("tracing::"))
        .unwrap_or(&path);
    is_plain_macro(name)
        && !call
            .token_tree()
            .is_some_and(|tree| arguments_may_leave(tree.syntax()))
}

/// The tokens of `node` that are not whitespace or comments.
fn code_tokens(node: &SyntaxNode) -> Vec<SyntaxToken> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !matches!(token.kind(), SyntaxKind::WHITESPACE | SyntaxKind::COMMENT))
        .collect()
}

/// Whether `tokens[at]` is the `!` of a macro invocation named just before it.
fn invokes_macro(tokens: &[SyntaxToken], at: usize) -> bool {
    tokens[at].kind() == SyntaxKind::BANG
        && at
            .checked_sub(1)
            .is_some_and(|name| tokens[name].kind() == SyntaxKind::IDENT)
        && tokens
            .get(at + 1)
            .is_some_and(|next| matches!(next.text(), "(" | "[" | "{"))
}

/// Whether macro arguments, which are only tokens, hold anything that can
/// hand control out: `return`, `break`, `continue`, `yield`, `.await`, a `?`
/// after a value, or another macro not known to fall through.
fn arguments_may_leave(tree: &SyntaxNode) -> bool {
    let tokens = code_tokens(tree);
    tokens
        .iter()
        .enumerate()
        .any(|(at, token)| match token.kind() {
            SyntaxKind::RETURN_KW
            | SyntaxKind::BREAK_KW
            | SyntaxKind::CONTINUE_KW
            | SyntaxKind::YIELD_KW
            | SyntaxKind::AWAIT_KW => true,
            // `?value` in a `tracing` field follows a separator; the operator
            // follows a value.
            SyntaxKind::QUESTION => at.checked_sub(1).is_some_and(|before| {
                !matches!(tokens[before].text(), "(" | "[" | "{" | "," | "=" | ";")
            }),
            SyntaxKind::BANG => {
                invokes_macro(&tokens, at) && !is_plain_macro(tokens[at - 1].text())
            }
            _ => false,
        })
}

/// A macro invoked in a body: the path written before its name, the name, and
/// whether space separates the name from `!`.
pub(in crate::analysis) struct InvokedMacro {
    pub(in crate::analysis) qualifier: String,
    pub(in crate::analysis) name: String,
    pub(in crate::analysis) spaced: bool,
}

/// Every macro invocation in the function `text`, also inside macro
/// arguments. `None` when the text is not read.
pub(super) fn invoked_macros(text: &str) -> Option<Vec<InvokedMacro>> {
    let file = parse_clean_source_file_memoized(text)?.tree();
    let tokens = code_tokens(file.syntax());
    let found = (0..tokens.len())
        .filter(|at| invokes_macro(&tokens, *at))
        .map(|at| {
            let name = &tokens[at - 1];
            let mut from = at - 1;
            while from > 0 && matches!(tokens[from - 1].text(), ":" | "::") {
                while from > 0 && matches!(tokens[from - 1].text(), ":" | "::") {
                    from -= 1;
                }
                if from > 0
                    && matches!(
                        tokens[from - 1].kind(),
                        SyntaxKind::IDENT
                            | SyntaxKind::CRATE_KW
                            | SyntaxKind::SELF_KW
                            | SyntaxKind::SUPER_KW
                    )
                {
                    from -= 1;
                }
            }
            InvokedMacro {
                qualifier: tokens[from..at - 1].iter().map(SyntaxToken::text).collect(),
                name: name.text().trim_start_matches("r#").to_string(),
                spaced: name.text_range().end() != tokens[at].text_range().start(),
            }
        })
        .collect();
    Some(found)
}

/// Whether `node` is a `mod`, an `extern crate .. as`, or a `use` leaf that
/// binds `name` to something other than the crate of that name.
fn binds_name(node: &SyntaxNode, name: &str) -> bool {
    if let Some(module) = ast::Module::cast(node.clone()) {
        module.name().is_some_and(|it| unraw(it.text()) == name)
    } else if let Some(external) = ast::ExternCrate::cast(node.clone()) {
        external
            .rename()
            .and_then(|rename| rename.name())
            .is_some_and(|it| unraw(it.text()) == name)
    } else if let Some(tree) = ast::UseTree::cast(node.clone()) {
        // `use name;` and `use name::{self, ..};` bind the name itself.
        let is_statement = |tree: &ast::UseTree| {
            tree.syntax()
                .parent()
                .is_some_and(|parent| parent.kind() == SyntaxKind::USE)
        };
        let path_is = |tree: &ast::UseTree, wanted: &str| {
            tree.path()
                .is_some_and(|path| unraw(&path.syntax().text().to_string()) == wanted)
        };
        let whole = (path_is(&tree, name) && is_statement(&tree))
            || (path_is(&tree, "self")
                && tree
                    .syntax()
                    .parent()
                    .and_then(|list| list.parent())
                    .and_then(ast::UseTree::cast)
                    .is_some_and(|outer| path_is(&outer, name) && is_statement(&outer)));
        (tree.rename().is_some() || !whole) && use_binds(&tree).is_some_and(|it| it == name)
    } else {
        false
    }
}

/// Whether the file `source` binds `name` to something of its own anywhere.
pub(super) fn rebinds_crate_name(source: &str, name: &str) -> bool {
    parse_clean_source_file_memoized(source).is_none_or(|parsed| {
        parsed
            .tree()
            .syntax()
            .descendants()
            .any(|node| binds_name(&node, name))
    })
}

/// Whether `source` renames an `extern crate` to `name`, which changes what
/// the name means in every module of the crate.
pub(super) fn renames_extern_crate(source: &str, name: &str) -> bool {
    parse_clean_source_file_memoized(source).is_none_or(|parsed| {
        parsed
            .tree()
            .syntax()
            .descendants()
            .filter(|node| node.kind() == SyntaxKind::EXTERN_CRATE)
            .any(|node| binds_name(&node, name))
    })
}

/// #23587: what about the code on `line` no reading of values settles.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::analysis) enum LineGate {
    /// Nothing of the kinds below.
    Clear,
    /// The line sits in code that a call may skip: a branch, an arm, a loop,
    /// a closure, a labeled or `async` block, a nested `fn`, or the right
    /// side of `&&` or `||`.
    Conditional,
    /// An attribute on the line or around it may drop or rewrite it, or the
    /// line is not read.
    Attributed,
}

/// Attributes that change no code.
const INERT_ATTRIBUTES: [&str; 5] = ["allow", "deny", "expect", "forbid", "warn"];

fn is_inert(attr: &ast::Attr) -> bool {
    attr.path()
        .is_some_and(|path| INERT_ATTRIBUTES.contains(&path.syntax().text().to_string().as_str()))
}

/// Whether a call that runs `node` may skip the code at `range` inside it.
fn may_skip(node: &SyntaxNode, range: TextRange) -> bool {
    let within = |it: &SyntaxNode| it.text_range().contains_range(range);
    match node.kind() {
        SyntaxKind::WHILE_EXPR
        | SyntaxKind::FOR_EXPR
        | SyntaxKind::LOOP_EXPR
        | SyntaxKind::CLOSURE_EXPR
        | SyntaxKind::FN
        | SyntaxKind::LET_ELSE => true,
        SyntaxKind::IF_EXPR => !ast::IfExpr::cast(node.clone())
            .and_then(|branch| branch.condition())
            .is_some_and(|it| within(it.syntax())),
        SyntaxKind::MATCH_EXPR => !ast::MatchExpr::cast(node.clone())
            .and_then(|matched| matched.expr())
            .is_some_and(|it| within(it.syntax())),
        SyntaxKind::BLOCK_EXPR => ast::BlockExpr::cast(node.clone()).is_some_and(|block| {
            matches!(
                block.modifier(),
                Some(ast::BlockModifier::Label(_) | ast::BlockModifier::Async(_))
            )
        }),
        SyntaxKind::BIN_EXPR => ast::BinExpr::cast(node.clone()).is_some_and(|bin| {
            matches!(bin.op_kind(), Some(ast::BinaryOp::LogicOp(_)))
                && bin.rhs().is_some_and(|it| within(it.syntax()))
        }),
        _ => false,
    }
}

/// Reads [`LineGate`] for the code that starts on `line` of `owner`, from the
/// syntax tree.
pub(super) fn line_gate(owner: &FunctionSummary, line: usize) -> LineGate {
    let read = || -> Option<LineGate> {
        let offset = line.checked_sub(owner.start_line)?;
        let text = owner.body.as_str();
        let start: usize = text.split_inclusive('\n').take(offset).map(str::len).sum();
        let changed = text.split_inclusive('\n').nth(offset)?;
        let line_range = TextRange::new(
            TextSize::try_from(start).ok()?,
            TextSize::try_from(start + changed.trim_end().len()).ok()?,
        );
        let file = parse_clean_source_file_memoized(text)?.tree();
        let body = file
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?
            .body()?;
        let targets: Vec<SyntaxNode> = body
            .syntax()
            .descendants()
            .filter(|node| line_range.contains(node.text_range().start()))
            .collect();
        if targets.is_empty() {
            return None;
        }
        let mut gate = LineGate::Clear;
        for target in targets {
            let range = target.text_range();
            for node in target.ancestors() {
                if node
                    .children()
                    .filter_map(ast::Attr::cast)
                    .any(|attr| !is_inert(&attr))
                {
                    return Some(LineGate::Attributed);
                }
                if node == *body.syntax() {
                    break;
                }
                if node != target && may_skip(&node, range) {
                    gate = LineGate::Conditional;
                }
            }
        }
        Some(gate)
    };
    read().unwrap_or(LineGate::Attributed)
}

/// #23587: whether a result of `expected`, an integer or `bool` literal, can
/// only have left `owner` through the returned value that holds `line`:
/// every other returned value is a literal of another value. So a pin of
/// `expected` shows the line ran, whatever its guard reads. `false` for any
/// shape not read.
pub(super) fn result_comes_from_line(owner: &FunctionSummary, line: usize, expected: &str) -> bool {
    let read = || -> Option<bool> {
        let expected = Scalar::read(expected)?;
        let text = owner.body.as_str();
        if text.contains("#[") {
            return None;
        }
        let offset = line.checked_sub(owner.start_line)?;
        let start: usize = text.split_inclusive('\n').take(offset).map(str::len).sum();
        let changed = text.split_inclusive('\n').nth(offset)?;
        let first = start + (changed.len() - changed.trim_start().len());
        let line_range = TextRange::new(
            TextSize::try_from(first).ok()?,
            TextSize::try_from(start + changed.trim_end().len()).ok()?,
        );
        let file = parse_clean_source_file_memoized(text)?.tree();
        let function = file.syntax().descendants().find_map(ast::Fn::cast)?;
        let body = function.body()?;
        let mut exits = Vec::new();
        for node in body.syntax().descendants() {
            match node.kind() {
                SyntaxKind::TRY_EXPR | SyntaxKind::CLOSURE_EXPR | SyntaxKind::FN => return None,
                // A labeled `break` hands a value out of a block, past the
                // exits read here.
                SyntaxKind::BREAK_EXPR
                    if ast::BreakExpr::cast(node.clone())?.lifetime().is_some() =>
                {
                    return None;
                }
                SyntaxKind::MACRO_CALL if !falls_through(&node) => return None,
                SyntaxKind::RETURN_EXPR => exits.push(ast::ReturnExpr::cast(node)?.expr()?),
                _ => {}
            }
        }
        tail_values(&ast::Expr::BlockExpr(body), &mut exits)?;
        let (on_line, others): (Vec<_>, Vec<_>) = exits.into_iter().partition(|exit| {
            exit.syntax()
                .text_range()
                .intersect(line_range)
                .is_some_and(|shared| !shared.is_empty())
        });
        // The returned value has to run the whole line: a `&&`, `||`, `if`
        // or `match` inside it may skip part.
        let [value] = on_line.as_slice() else {
            return None;
        };
        let may_skip = value.syntax().descendants().any(|node| {
            matches!(node.kind(), SyntaxKind::IF_EXPR | SyntaxKind::MATCH_EXPR)
                || ast::BinExpr::cast(node)
                    .is_some_and(|bin| matches!(bin.op_kind(), Some(ast::BinaryOp::LogicOp(_))))
        });
        Some(
            !may_skip
                && !others.is_empty()
                && others.iter().all(|exit| {
                    Scalar::read(&exit.syntax().text().to_string())
                        .is_some_and(|value| value != expected)
                }),
        )
    };
    read() == Some(true)
}

/// The values `expr`, in tail position, can give, `return`s aside. `None`
/// when a branch has no value to read.
fn tail_values(expr: &ast::Expr, values: &mut Vec<ast::Expr>) -> Option<()> {
    match expr {
        ast::Expr::BlockExpr(block) => {
            if !plain_block(block) {
                return None;
            }
            match block.tail_expr() {
                Some(tail) => tail_values(&tail, values),
                // A block that ends in `return ..;` gives no value here.
                None => matches!(
                    block.statements().last(),
                    Some(ast::Stmt::ExprStmt(last))
                        if matches!(last.expr(), Some(ast::Expr::ReturnExpr(_)))
                )
                .then_some(()),
            }
        }
        ast::Expr::IfExpr(branch) => {
            tail_values(&ast::Expr::BlockExpr(branch.then_branch()?), values)?;
            match branch.else_branch()? {
                ast::ElseBranch::Block(block) => tail_values(&ast::Expr::BlockExpr(block), values),
                ast::ElseBranch::IfExpr(next) => tail_values(&ast::Expr::IfExpr(next), values),
            }
        }
        ast::Expr::MatchExpr(matched) => matched
            .match_arm_list()?
            .arms()
            .try_for_each(|arm| tail_values(&arm.expr()?, values)),
        ast::Expr::ReturnExpr(_) => Some(()),
        ast::Expr::LoopExpr(_) | ast::Expr::WhileExpr(_) | ast::Expr::ForExpr(_) => None,
        other => {
            values.push(other.clone());
            Some(())
        }
    }
}

/// The unresolved-boundary reason when a related call passes the boundary
/// value of the changed comparison but is shown to leave the owner first,
/// and no call that reaches the comparison sits on the boundary. The owner
/// comes with its file's source, which the caller has already looked up.
pub(super) fn boundary_rows_leave_first(
    probe: &crate::domain::Probe,
    (owner, file_source): (&FunctionSummary, Option<&str>),
    (left, right): (&str, &str),
    related_tests: &[&super::TestSummary],
    helper_chain: Option<&crate::analysis::classify::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
) -> Option<String> {
    let exits = EarlierExit::read(
        owner,
        file_source,
        probe.location.line,
        &index.member_crates,
    )?;
    let parameters = super::function_parameters(owner);
    let rows = super::call_values_for_owner(
        owner,
        &parameters,
        related_tests,
        helper_chain,
        index,
        false,
    );
    let on_boundary = |row: &Vec<ParameterValue>| {
        [(left, right), (right, left)]
            .into_iter()
            .any(|(parameter, boundary)| {
                let constant = super::boundary_constant(owner, boundary, index);
                super::parameter_value(row, parameter)
                    .zip(super::visible_operand(boundary, constant.as_ref()))
                    .is_some_and(|(cell, operand)| {
                        super::comparable_value(&cell.value)
                            == super::comparable_value(&operand.value)
                    })
            })
    };
    let early = rows
        .iter()
        .find(|row| on_boundary(row) && exits.surely_takes(row))
        .or_else(|| rows.iter().find(|row| on_boundary(row) && exits.takes(row)))?;
    let reached = super::observed_discriminator_values(
        probe,
        Some(owner),
        related_tests,
        helper_chain,
        index,
        workspace_complete,
    )
    .iter()
    .any(|fact| fact.value.contains(" == "));
    if reached {
        return None;
    }
    let call = early
        .first()
        .map(|cell| cell.text.trim())
        .filter(|text| !text.is_empty())
        .map(|text| format!(" (`{text}`)"))
        .unwrap_or_default();
    if !exits.surely_takes(early) {
        return Some(format!(
            "a related test passes the boundary value{call}, but an earlier branch or early return in the owner depends on how the crate is built (`cfg!`), so ripr cannot tell whether that call reaches the changed comparison"
        ));
    }
    Some(format!(
        "a related test passes the boundary value{call}, but an earlier branch or early return in the owner takes that call before the changed comparison runs, so no observed input reaches the boundary"
    ))
}
