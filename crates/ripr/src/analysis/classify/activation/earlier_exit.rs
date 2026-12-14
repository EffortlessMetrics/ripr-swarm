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
//! A condition is decided only by the shared evaluator
//! ([`crate::analysis::test_stub::condition_value`]) over parameters that
//! are declared `bool` or a primitive integer, bound once, never `mut`, and
//! fed a plain decimal or bool literal that fits the declared type. A `?`, a
//! method call, a receiver field, a computed argument or any other shape is
//! not read, and the row keeps today's reading.
//!
//! #19487: a re-entrant owner can call itself again with other arguments, so
//! leaving the outer call's branch does not by itself keep that call away from
//! the comparison. An owner is re-entrant when its body names itself (as a
//! call, a path or a token inside a macro), or calls a same-file function that
//! calls it back through resolved same-file calls. For such an owner a row is
//! withdrawn only when the same reading also shows the row skipping every
//! place in the body that could re-enter: a mention of the owner, a call or
//! method call to a same-file function that may reach it, and any call this
//! file cannot resolve (another module, a macro, a method no same-file `impl`
//! declares). So `fee(18, 0)` leaves by `if depth == 0 { return 0; }` and is
//! withdrawn even though the comparison's own `else` recurses, while an exit,
//! a guard, a statement before the exit or a fall-through path that can
//! re-enter keeps the row. A non-re-entrant owner reads as before.

use super::ParameterValue;
use crate::analysis::facts::FunctionSummary;
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::ast::{self, HasAttrs, HasLoopBody, HasName};
use ra_ap_syntax::{AstNode, SourceFile, SyntaxKind, SyntaxNode, TextRange, TextSize};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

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

/// The owner's control flow around one changed line, read once per probe.
pub(super) struct EarlierExit<'a> {
    file: SourceFile,
    body: ast::BlockExpr,
    /// The owner's name.
    name: String,
    /// The owner's whole file, to read same-file calls; `None` reads only the
    /// owner, and every call then counts as unresolved.
    file_source: Option<&'a str>,
    /// Every place in the body that could re-enter a re-entrant owner, read
    /// only once a row could be withdrawn. Empty for any other owner.
    reentry: OnceCell<Vec<SyntaxNode>>,
    /// `(parameter, declared type)` for each parameter a row may decide a
    /// condition with.
    typed: Vec<(String, String)>,
    /// Every comparison that starts on the changed line.
    comparisons: Vec<SyntaxNode>,
}

impl<'a> EarlierExit<'a> {
    /// `None` when the owner does not parse as one function, the changed
    /// line holds no comparison, or nothing around it could show a row
    /// leaving first.
    pub(super) fn read(
        owner: &FunctionSummary,
        file_source: Option<&'a str>,
        line: usize,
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
        let head = text.get(..start)?;
        if !["return", "if", "match"]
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
        let comparisons: Vec<SyntaxNode> = body
            .syntax()
            .descendants()
            .filter_map(ast::BinExpr::cast)
            .filter(|bin| matches!(bin.op_kind(), Some(ast::BinaryOp::CmpOp(_))))
            .map(|bin| bin.syntax().clone())
            .filter(|node| line_range.contains(node.text_range().start()))
            .collect();
        if comparisons.is_empty() {
            return None;
        }
        let typed = readable_parameters(&function, &body)?;
        if typed.is_empty() {
            return None;
        }
        Some(Self {
            file,
            body,
            name,
            file_source,
            reentry: OnceCell::new(),
            typed,
            comparisons,
        })
    }

    /// Whether the call that produced `row` is shown to leave the owner
    /// before it evaluates any comparison on the changed line.
    pub(super) fn takes(&self, row: &[ParameterValue]) -> bool {
        let inputs = self.inputs(row);
        if inputs.is_empty() {
            return false;
        }
        self.comparisons
            .iter()
            .all(|comparison| self.leaves_before(comparison, &inputs))
            && self
                .reentry_sites()
                .iter()
                .all(|site| self.leaves_before(site, &inputs))
    }

    /// The places a re-entrant owner could call itself again from; empty
    /// when the owner is not re-entrant.
    fn reentry_sites(&self) -> &[SyntaxNode] {
        self.reentry.get_or_init(|| {
            // Without the file, the owner's own text stands in, so no other
            // function resolves and every call it makes counts as unresolved.
            let file = self
                .file_source
                .and_then(parse_clean_source_file_memoized)
                .map_or_else(|| self.file.clone(), |parsed| parsed.tree());
            reentry_sites(&self.name, &self.body, &FileCalls::read(&file))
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
                let fits = match integer_range(ty) {
                    Some((low, high)) => {
                        decimal(value).is_some_and(|value| low <= value && value <= high)
                    }
                    None => matches!(value, "true" | "false"),
                };
                fits.then(|| (name.clone(), value.to_string()))
            })
            .collect()
    }

    fn leaves_before(&self, target: &SyntaxNode, inputs: &[(String, String)]) -> bool {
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
                    .any(|statement| self.statement_returns(&statement, inputs));
            }
            if let Some(branch) = ast::IfExpr::cast(node.clone()) {
                return self.branch_untaken(&branch, range, inputs);
            }
            if let Some(matched) = ast::MatchExpr::cast(node.clone()) {
                return self.arm_untaken(&matched, range, inputs);
            }
            false
        })
    }

    /// An earlier statement that returns for these inputs: an `if` chain
    /// whose taken branch always returns, or a `while` entered at once
    /// whose body always returns.
    fn statement_returns(&self, statement: &ast::Stmt, inputs: &[(String, String)]) -> bool {
        let ast::Stmt::ExprStmt(statement) = statement else {
            return false;
        };
        match statement.expr() {
            Some(ast::Expr::IfExpr(branch)) => self.if_returns(&branch, inputs),
            Some(ast::Expr::WhileExpr(looped)) => {
                looped.attrs().next().is_none()
                    && looped
                        .condition()
                        .is_some_and(|condition| self.decide(&condition, inputs) == Some(true))
                    && looped.loop_body().is_some_and(|body| always_returns(&body))
            }
            _ => false,
        }
    }

    fn if_returns(&self, branch: &ast::IfExpr, inputs: &[(String, String)]) -> bool {
        if branch.attrs().next().is_some() {
            return false;
        }
        let Some(decided) = branch
            .condition()
            .and_then(|condition| self.decide(&condition, inputs))
        else {
            return false;
        };
        if decided {
            return branch
                .then_branch()
                .is_some_and(|block| always_returns(&block));
        }
        match branch.else_branch() {
            Some(ast::ElseBranch::Block(block)) => always_returns(&block),
            Some(ast::ElseBranch::IfExpr(next)) => self.if_returns(&next, inputs),
            None => false,
        }
    }

    /// The comparison sits in the branch of `branch` these inputs do not
    /// take.
    fn branch_untaken(
        &self,
        branch: &ast::IfExpr,
        range: TextRange,
        inputs: &[(String, String)],
    ) -> bool {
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
            .and_then(|condition| self.decide(&condition, inputs))
            .is_some_and(|decided| decided == in_else)
    }

    /// The comparison sits in an arm of `matched` other than the one these
    /// inputs select. Arms are read in order up to the selected one; a
    /// guard, attribute or pattern that is not a literal, `_` or an
    /// alternation of them before that point leaves the match unread.
    fn arm_untaken(
        &self,
        matched: &ast::MatchExpr,
        range: TextRange,
        inputs: &[(String, String)],
    ) -> bool {
        let Some(scrutinee) = matched.expr().and_then(|expr| self.input(&expr, inputs)) else {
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

    /// The condition's value for these inputs. Every name it reads must be
    /// an input, and every integer literal must be a plain decimal that
    /// fits each integer type in play (and `i32`, the type of a literal no
    /// operand types), so the untyped evaluator cannot disagree with a
    /// wrapped literal.
    fn decide(&self, condition: &ast::Expr, inputs: &[(String, String)]) -> Option<bool> {
        let mut ranges = vec![(i32::MIN as i128, i32::MAX as i128)];
        for token in condition
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
        {
            match token.kind() {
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
        crate::analysis::test_stub::condition_value(&self.file, condition, inputs)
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

/// The functions one file declares, by name, and its type names, to resolve
/// a call to a same-file function. Same-named functions (methods of different
/// types, say) share one entry, so each name stands for all of them.
struct FileCalls {
    bodies: BTreeMap<String, Vec<ast::BlockExpr>>,
    types: BTreeSet<String>,
}

/// Where a call goes, as far as one file can tell.
enum Callee {
    /// A function declared in this file.
    Local(String),
    /// Another module, a macro, a closure, a method no same-file `impl`
    /// declares, or any other callee this file does not resolve.
    Unresolved,
}

impl FileCalls {
    fn read(file: &SourceFile) -> Self {
        let mut bodies: BTreeMap<String, Vec<ast::BlockExpr>> = BTreeMap::new();
        let mut types = BTreeSet::new();
        for node in file.syntax().descendants() {
            if let Some(function) = ast::Fn::cast(node.clone()) {
                if let (Some(name), Some(body)) = (function.name(), function.body()) {
                    bodies
                        .entry(name.text().to_string())
                        .or_default()
                        .push(body);
                }
                continue;
            }
            let name = match_ast_name(&node);
            if let Some(name) = name {
                types.insert(name);
            }
        }
        Self { bodies, types }
    }

    /// Where `node` calls, or `None` when it is not a call.
    fn callee(&self, node: &SyntaxNode) -> Option<Callee> {
        if node.kind() == SyntaxKind::MACRO_CALL {
            return Some(Callee::Unresolved);
        }
        if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
            let name = call.name_ref().map(|name| name.text().to_string());
            return Some(self.local(name));
        }
        let call = ast::CallExpr::cast(node.clone())?;
        let Some(ast::Expr::PathExpr(path)) = call.expr() else {
            return Some(Callee::Unresolved);
        };
        let Some(path) = path.path() else {
            return Some(Callee::Unresolved);
        };
        // `helper`, `Self::helper`, `crate::helper`, `super::helper` or
        // `Pricing::helper` for a type this file declares.
        let qualified_here = path.qualifier().is_none_or(|qualifier| {
            qualifier.qualifier().is_none()
                && qualifier.segment().is_some_and(|segment| {
                    let text = segment.syntax().text().to_string();
                    matches!(text.as_str(), "Self" | "self" | "crate" | "super")
                        || self.types.contains(&text)
                })
        });
        if !qualified_here {
            return Some(Callee::Unresolved);
        }
        let name = path
            .segment()
            .and_then(|segment| segment.name_ref())
            .map(|name| name.text().to_string());
        Some(self.local(name))
    }

    fn local(&self, name: Option<String>) -> Callee {
        match name {
            Some(name) if self.bodies.contains_key(&name) => Callee::Local(name),
            _ => Callee::Unresolved,
        }
    }

    /// `owner` plus every same-file function that calls into the set through
    /// resolved same-file calls alone: the functions that surely can call
    /// the owner back.
    fn calling_back(&self, owner: &str) -> BTreeSet<String> {
        self.grow(owner, |body, set| {
            body.syntax().descendants().any(|node| {
                matches!(self.callee(&node), Some(Callee::Local(name)) if set.contains(&name))
            })
        })
    }

    /// `owner` plus every same-file function that may reach the set: one
    /// that calls into it, names it as a value, or makes any unresolved call.
    fn may_reach(&self, owner: &str) -> BTreeSet<String> {
        self.grow(owner, |body, set| {
            body.syntax().descendants().any(|node| {
                match self.callee(&node) {
                    Some(Callee::Unresolved) => return true,
                    Some(Callee::Local(name)) if set.contains(&name) => return true,
                    _ => {}
                }
                ast::NameRef::cast(node)
                    .is_some_and(|name| set.contains(name.text().to_string().as_str()))
            })
        })
    }

    /// The fixed point of adding each function whose body `joins` the set.
    /// Each round adds a function or stops, so it ends within one round per
    /// declared name.
    fn grow(
        &self,
        owner: &str,
        joins: impl Fn(&ast::BlockExpr, &BTreeSet<String>) -> bool,
    ) -> BTreeSet<String> {
        let mut set = BTreeSet::from([owner.to_string()]);
        loop {
            let grown: Vec<String> = self
                .bodies
                .iter()
                .filter(|(name, bodies)| {
                    !set.contains(*name) && bodies.iter().any(|body| joins(body, &set))
                })
                .map(|(name, _)| name.clone())
                .collect();
            if grown.is_empty() {
                return set;
            }
            set.extend(grown);
        }
    }
}

/// The name of a type item `node` declares, if it is one.
fn match_ast_name(node: &SyntaxNode) -> Option<String> {
    let name = if let Some(item) = ast::Struct::cast(node.clone()) {
        item.name()
    } else if let Some(item) = ast::Enum::cast(node.clone()) {
        item.name()
    } else if let Some(item) = ast::Union::cast(node.clone()) {
        item.name()
    } else if let Some(item) = ast::Trait::cast(node.clone()) {
        item.name()
    } else {
        None
    }?;
    Some(name.text().to_string())
}

/// Every place in `body` that could make a re-entrant owner call itself
/// again: a mention of the owner (also inside a macro), a call or a name of
/// a same-file function that may reach it, and every call `calls` cannot
/// resolve. Empty when the owner is not re-entrant: its body neither names
/// it nor calls a same-file function that calls it back.
fn reentry_sites(name: &str, body: &ast::BlockExpr, calls: &FileCalls) -> Vec<SyntaxNode> {
    let mentions: Vec<SyntaxNode> = body
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == name)
        .filter_map(|token| token.parent())
        .collect();
    let calling_back = calls.calling_back(name);
    let reentrant = !mentions.is_empty()
        || body.syntax().descendants().any(|node| {
            matches!(calls.callee(&node), Some(Callee::Local(callee)) if calling_back.contains(&callee))
        });
    if !reentrant {
        return Vec::new();
    }
    let may_reach = calls.may_reach(name);
    let mut sites = mentions;
    sites.extend(body.syntax().descendants().filter(|node| {
        match calls.callee(node) {
            Some(Callee::Unresolved) => return true,
            Some(Callee::Local(callee)) if may_reach.contains(&callee) => return true,
            _ => {}
        }
        ast::NameRef::cast(node.clone())
            .is_some_and(|name| may_reach.contains(name.text().to_string().as_str()))
    }));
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
        if (ty != "bool" && integer_range(&ty).is_none())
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
) -> Vec<Vec<ParameterValue>> {
    if rows.is_empty() {
        return rows;
    }
    match EarlierExit::read(owner, file_source, line) {
        Some(exits) => rows.into_iter().filter(|row| !exits.takes(row)).collect(),
        None => rows,
    }
}

/// The unresolved-boundary reason when a related call passes the boundary
/// value of the changed comparison but is shown to leave the owner first,
/// and no call that reaches the comparison sits on the boundary.
pub(super) fn boundary_rows_leave_first(
    probe: &crate::domain::Probe,
    owner: &FunctionSummary,
    (left, right): (&str, &str),
    related_tests: &[&super::TestSummary],
    helper_chain: Option<&crate::analysis::classify::helper_transfer::HelperChain>,
    index: &crate::analysis::rust_index::RustIndex,
    workspace_complete: bool,
) -> Option<String> {
    let file_source = index
        .files()
        .get(&owner.file)
        .map(|facts| &*facts.data().source);
    let exits = EarlierExit::read(owner, file_source, probe.location.line)?;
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
        .find(|row| on_boundary(row) && exits.takes(row))?;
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
    Some(format!(
        "a related test passes the boundary value{call}, but an earlier branch or early return in the owner takes that call before the changed comparison runs, so no observed input reaches the boundary"
    ))
}
