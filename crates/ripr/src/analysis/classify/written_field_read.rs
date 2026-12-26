//! #21911: the name of a parameter is not a read of the field it sets.
//!
//! `self.name = name.trim().to_string()` shares the word `name` with any
//! assertion that spells it: a read before the call, a read of another value,
//! a local of the test. In a test that calls the owner itself, the write can
//! be seen only through a value that may hold the field when the assertion
//! runs. An assertion that reads none keeps its strength but confirms nothing.
//!
//! The statements of the test are followed in order. A local may hold the
//! written field after
//! - a call of the owner on it, or with it as a `&mut` argument;
//! - a store that takes from such a call or from another such local
//!   ([`Store`]).
//!
//! It no longer does after a plain statement of the same block binds the name
//! again, or writes the local or the field anew. Nothing is taken away in a
//! branch, a loop or a closure.
//!
//! A function that leads to the owner counts as the owner. A test that shares
//! values (`Rc`, `RefCell`, a lock, a static) or uses a macro of its own keeps
//! today's reading, and so does an assertion that is not one macro call on its
//! line.

use super::builder_override::{OwnerCall, assertion_macro_at_line, cached_test_body_syntax};
use super::discarded_owner_value::{
    OwnerName, Store, is_ident, is_loop, pattern_names, root_local, spells_owner_call,
};
use super::owner_value_sink::{macro_arguments, parse_expression};
use super::reach::invokes_opaque_macro;
use crate::analysis::extract::{assertion_oracle_text, mask_comments_and_strings};
use crate::analysis::facts::OracleFact;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use ra_ap_syntax::{AstNode, SyntaxNode, TextRange, ast};
use std::collections::BTreeSet;

/// Words of a body in which another local, or none, may hold the field.
const SHARED: [&str; 16] = [
    "Arc",
    "AtomicPtr",
    "Cell",
    "LazyLock",
    "Mutex",
    "OnceCell",
    "OnceLock",
    "Rc",
    "RefCell",
    "RwLock",
    "UnsafeCell",
    "borrow_mut",
    "lock",
    "static",
    "thread_local",
    "unsafe",
];

/// The functions a test may call to run the owner, itself included: the type
/// of an associated one, and the name.
pub(in crate::analysis) struct LeadingCalls(BTreeSet<(Option<String>, String)>);

impl LeadingCalls {
    pub(in crate::analysis) fn of(owner: &FunctionSummary, index: &RustIndex) -> Self {
        let mut leading = Self(BTreeSet::from([named(owner)]));
        loop {
            let before = leading.0.len();
            for function in index.functions().iter() {
                let name = named(function);
                if leading.0.contains(&name) {
                    continue;
                }
                let body = function.body.as_str();
                let mut names = leading.0.iter();
                if names.any(|(_, name)| body.contains(name.as_str()))
                    && leading.called_in(&within_braces(body))
                {
                    leading.0.insert(name);
                }
            }
            if leading.0.len() == before {
                return leading;
            }
        }
    }

    fn called_in(&self, text: &str) -> bool {
        let masked = mask_comments_and_strings(text);
        self.0.iter().any(|(impl_type, name)| {
            spells_owner_call(
                &masked,
                OwnerName {
                    name,
                    impl_type: impl_type.as_deref(),
                },
            )
        })
    }
}

fn named(function: &FunctionSummary) -> (Option<String>, String) {
    let impl_type = OwnerCall::from_symbol(&function.id.0).and_then(|call| call.impl_type());
    (impl_type.map(str::to_string), function.name.clone())
}

/// The function without its signature, whose name reads like a call.
fn within_braces(body: &str) -> String {
    let masked = mask_comments_and_strings(body);
    let open = masked.find('{').unwrap_or(0);
    body.get(open..).unwrap_or_default().to_string()
}

/// Whether `assertion` of `test`, which calls the owner, reads no value that
/// may hold the field `path` the owner wrote.
pub(in crate::analysis) fn assertion_misses_written_field(
    test: &TestSummary,
    assertion: &OracleFact,
    path: &str,
    leading: &LeadingCalls,
) -> bool {
    misses(test, assertion, path, leading) == Some(true)
}

/// `None` where the reading is not certain.
fn misses(
    test: &TestSummary,
    assertion: &OracleFact,
    path: &str,
    leading: &LeadingCalls,
) -> Option<bool> {
    let body = mask_comments_and_strings(test.body.as_str());
    let mut words = body.split(|character| !is_ident(character));
    if words.any(|word| SHARED.contains(&word)) || invokes_opaque_macro(&test.body) {
        return None;
    }
    let syntax = cached_test_body_syntax(test)?;
    let asserted = assertion_macro_at_line(&syntax.tree, &syntax.lines, test, assertion)?;
    let function = (syntax.tree.syntax().descendants()).find_map(ast::Fn::cast)?;
    let list = function.body()?.stmt_list()?;
    // A function of the test may lead to the owner unseen.
    if (list.syntax().descendants()).any(|node| ast::Fn::can_cast(node.kind())) {
        return None;
    }
    if !leading.called_in(&list.syntax().text().to_string()) {
        return None;
    }
    let text = assertion_oracle_text(&asserted.syntax().text().to_string())?;
    let ast::Expr::MacroExpr(compared) = parse_expression(&text)? else {
        return None;
    };
    let operands = macro_arguments(&compared.macro_call()?)?;
    if operands.iter().any(|operand| leading.called_in(operand)) {
        return Some(false);
    }
    let mut holders = Holders {
        names: BTreeSet::new(),
        only_read: BTreeSet::new(),
        lent: Vec::new(),
        path,
        leading,
    };
    holders.follow(&list, asserted.syntax().text_range())?;
    let reads: Vec<bool> = operands
        .iter()
        .map(|operand| holders.may_be_read_in(operand))
        .collect();
    if !reads.contains(&true) {
        return Some(true);
    }
    // `assert_eq!(x.name, x.clone().name)` holds whatever was written.
    let [left, right] = operands.as_slice() else {
        return Some(false);
    };
    Some(reads == [true, true] && without_a_copy(left) == without_a_copy(right))
}

/// `operand` without what takes a copy of a value or a reference to one.
fn without_a_copy(operand: &str) -> String {
    let compact: String = operand.split_whitespace().collect();
    let compact = compact.trim_start_matches(['&', '*']);
    [".clone()", ".to_owned()", ".as_ref()", ".as_str()"]
        .iter()
        .fold(compact.to_string(), |text, copy| text.replace(copy, ""))
}

/// The locals that may hold the written field.
struct Holders<'a> {
    names: BTreeSet<String>,
    /// Locals bound to a literal or a shared reference: a call that takes one
    /// writes nothing through it.
    only_read: BTreeSet<String>,
    /// `y` and `x` of `let y = &mut x;`.
    lent: Vec<(String, String)>,
    path: &'a str,
    leading: &'a LeadingCalls,
}

impl Holders<'_> {
    /// Runs the statements of `list` up to the assertion at `asserted`.
    fn follow(&mut self, list: &ast::StmtList, asserted: TextRange) -> Option<()> {
        for statement in list.syntax().children() {
            if !statement.text_range().contains_range(asserted) {
                if statement.text_range().start() > asserted.start() {
                    break;
                }
                let taken = self.takes(&statement);
                if !taken {
                    self.forget(&statement);
                }
                continue;
            }
            let mut around = statement.descendants().filter(|node| {
                ast::StmtList::can_cast(node.kind()) && node.text_range().contains_range(asserted)
            });
            let Some(inner) = around.next() else {
                return Some(());
            };
            // A later round of the loop sees what an earlier one left.
            let repeats = inner
                .ancestors()
                .take_while(|node| *node != *list.syntax())
                .any(|node| is_loop(&node) || ast::ClosureExpr::can_cast(node.kind()));
            if repeats {
                self.takes(&statement);
                return Some(());
            }
            let heads: Vec<SyntaxNode> = statement
                .descendants()
                .filter(|node| {
                    node.text_range().start() < inner.text_range().start()
                        || node.text_range().contains_range(inner.text_range())
                })
                .collect();
            self.stores(&heads);
            return self.follow(&ast::StmtList::cast(inner)?, asserted);
        }
        Some(())
    }

    /// Adds what the statement stores; whether there was something.
    fn takes(&mut self, statement: &SyntaxNode) -> bool {
        let nodes: Vec<SyntaxNode> = statement.descendants().collect();
        self.stores(&nodes)
    }

    fn stores(&mut self, nodes: &[SyntaxNode]) -> bool {
        let mut any = false;
        for node in nodes {
            if let Some(pair) = lends(node) {
                self.lent.push(pair);
            }
            if let Some(bound) = ast::LetStmt::cast(node.clone()) {
                let shared = match bound.initializer() {
                    Some(ast::Expr::Literal(_)) => true,
                    Some(ast::Expr::RefExpr(lent)) => lent.mut_token().is_none(),
                    _ => false,
                };
                for name in bound.pat().iter().flat_map(|p| pattern_names(p.syntax())) {
                    if shared {
                        self.only_read.insert(name);
                    } else {
                        self.only_read.remove(&name);
                    }
                }
            }
            for called in self.called_on(node) {
                any = true;
                self.names.insert(called);
            }
        }
        let stores: Vec<Store> = nodes.iter().cloned().filter_map(Store::of).collect();
        loop {
            let before = self.names.len();
            for store in &stores {
                let feeds = |source: &String| {
                    self.leading.called_in(source) || self.mentions(source).next().is_some()
                };
                if store.sources.iter().any(feeds) {
                    any = true;
                    self.names.extend(store.targets.iter().cloned());
                }
            }
            for (borrower, lender) in &self.lent {
                if self.names.contains(borrower) {
                    self.names.insert(lender.clone());
                }
            }
            if self.names.len() == before {
                return any;
            }
        }
    }

    /// The locals that `node`, a call that leads to the owner or one of a
    /// closure that does, may have written.
    fn called_on(&self, node: &SyntaxNode) -> Vec<String> {
        let mut found = Vec::new();
        if let Some(invoked) = ast::MacroCall::cast(node.clone()) {
            // `assert!(x.set(1).is_ok())`: any name in there may be written.
            let text = invoked.syntax().text().to_string();
            if self.leading.called_in(&text) {
                let words = text.split(|character| !is_ident(character));
                found.extend(words.filter(|word| !word.is_empty()).map(str::to_string));
            }
        } else if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
            let name = call.name_ref().map(|name| format!(".{}()", name.text()));
            if name.is_some_and(|name| self.leading.called_in(&name)) {
                found.extend(call.receiver().and_then(|on| root_local(&on)));
                found.extend(self.lent_arguments(ast::HasArgList::arg_list(&call)));
            }
        } else if let Some(call) = ast::CallExpr::cast(node.clone())
            && let Some(callee) = call.expr()
        {
            let callee = format!("{}()", callee.syntax().text());
            let held = callee.trim_end_matches("()").trim();
            if self.leading.called_in(&callee) || self.names.contains(held) {
                found.extend(self.lent_arguments(ast::HasArgList::arg_list(&call)));
            }
        }
        found
    }

    /// The roots of the `&mut` arguments of a call.
    fn lent_arguments(&self, arguments: Option<ast::ArgList>) -> Vec<String> {
        let arguments = arguments.into_iter().flat_map(|list| list.args());
        let arguments = arguments.filter_map(|argument| match argument {
            ast::Expr::RefExpr(lent) if lent.mut_token().is_some() => {
                lent.expr().as_ref().and_then(root_local)
            }
            // A local that is a `&mut` itself.
            ast::Expr::PathExpr(_) => {
                root_local(&argument).filter(|name| !self.only_read.contains(name))
            }
            _ => None,
        });
        arguments.collect()
    }

    /// Drops the local that `statement` binds or writes anew.
    fn forget(&mut self, statement: &SyntaxNode) {
        if let Some(bound) = ast::LetStmt::cast(statement.clone()) {
            if let Some(pattern) = bound.pat() {
                for name in pattern_names(pattern.syntax()) {
                    self.names.remove(&name);
                }
            }
            return;
        }
        let Some(ast::Expr::BinExpr(written)) =
            ast::ExprStmt::cast(statement.clone()).and_then(|statement| statement.expr())
        else {
            return;
        };
        let plain = matches!(
            written.op_kind(),
            Some(ast::BinaryOp::Assignment { op: None })
        );
        let Some(place) = written.lhs().filter(|_| plain) else {
            return;
        };
        let place = place.syntax().text().to_string();
        let place: String = place.split_whitespace().collect();
        let mut names = self.names.iter().cloned().collect::<Vec<_>>();
        names.retain(|name| {
            let field = format!("{name}.{}", self.path);
            *name == place || field == place || field.starts_with(&format!("{place}."))
        });
        for name in names {
            // Written through a borrow, it is still in the lender's hands.
            if !self.lent.iter().any(|(a, b)| *a == name || *b == name) {
                self.names.remove(&name);
            }
        }
    }

    /// Whether `operand` reads the field, or a value that may hold it, of one
    /// of the locals.
    fn may_be_read_in(&self, operand: &str) -> bool {
        let first = self.path.split('.').next().unwrap_or(self.path);
        // `format!("{x:?}")` reads `x` in a text.
        let in_a_text = |name: &String| {
            operand.match_indices('{').any(|(at, _)| {
                let after = operand[at + 1..].trim_start();
                after
                    .strip_prefix(name.as_str())
                    .is_some_and(|rest| !rest.starts_with(is_ident))
            })
        };
        self.names.iter().any(in_a_text)
            || self.mentions(operand).any(|after| {
                let Some(member) = after.strip_prefix('.').filter(|rest| {
                    !rest.starts_with('.') // `x..` is a range
                }) else {
                    return true;
                };
                let member = member.trim_start();
                let end = member
                    .find(|character| !is_ident(character))
                    .unwrap_or(member.len());
                let (name, rest) = member.split_at(end);
                let rest = rest.trim_start();
                let called = rest.starts_with('(') || rest.starts_with("::");
                called || name == first
            })
    }

    /// What follows each read of one of the locals in `text`.
    fn mentions(&self, text: &str) -> std::vec::IntoIter<String> {
        let masked = mask_comments_and_strings(text);
        let mut found = Vec::new();
        for name in &self.names {
            for (at, _) in masked.match_indices(name.as_str()) {
                let before = masked[..at].trim_end();
                let after = &masked[at + name.len()..];
                let whole = !masked[..at].ends_with(is_ident) && !after.starts_with(is_ident);
                let of_another = before.ends_with('.') && !before.ends_with("..");
                let after = after.trim_start();
                if whole && !of_another && !before.ends_with("::") && !after.starts_with("::") {
                    found.push(after.to_string());
                }
            }
        }
        found.into_iter()
    }
}

/// The names of `let y = &mut x..;`.
fn lends(node: &SyntaxNode) -> Option<(String, String)> {
    let bound = ast::LetStmt::cast(node.clone())?;
    let ast::Expr::RefExpr(lent) = bound.initializer()? else {
        return None;
    };
    lent.mut_token()?;
    let name = pattern_names(bound.pat()?.syntax()).into_iter().next()?;
    Some((name, root_local(&lent.expr()?)?))
}
