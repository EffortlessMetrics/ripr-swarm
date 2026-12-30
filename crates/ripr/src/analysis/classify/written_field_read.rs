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
//!   ([`Store`]), `write!` into a text included;
//! - a call of the owner on a local that borrows from it mutably: `o` of
//!   `let o = v.last_mut().unwrap();`.
//!
//! Such a local may hold the value itself, one that contains it or a part of
//! it. So only the read of a field that the owner's struct declares beside the
//! written one is known to miss the write: `x.size`, but not `app.opts`.
//!
//! It no longer does after a plain statement of the same block binds the name
//! again, or writes the local or the field anew. Nothing is taken away in a
//! branch, a loop or a closure.
//!
//! A function that leads to the owner counts as the owner. A test that shares
//! values (`Rc`, `RefCell`, a lock, a static) or uses a macro of its own keeps
//! today's reading, and so does an assertion that is not one macro call on its
//! line. So does one that names the owner in a way the reading does not follow:
//! `<Opts>::named(..)`, or `Opts::named` as a value.

use super::builder_override::{OwnerCall, assertion_macro_at_line, cached_test_body_syntax};
use super::discarded_owner_value::{
    OwnerName, Store, is_ident, is_loop, pattern_names, root_local, spells_owner_call,
};
use super::owner_value_sink::{macro_arguments, parse_expression};
use super::reach::invokes_opaque_macro;
use crate::analysis::extract::{assertion_oracle_text, mask_comments_and_strings};
use crate::analysis::facts::OracleFact;
use crate::analysis::rust_index::{FunctionSummary, RustIndex, TestSummary};
use ra_ap_syntax::ast::HasName;
use ra_ap_syntax::{AstNode, Edition, SourceFile, SyntaxNode, TextRange, ast};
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

/// Methods of the standard library that put an argument into the receiver and
/// nowhere else.
const PUTS: [&str; 8] = [
    "append",
    "extend",
    "insert",
    "push",
    "push_back",
    "push_front",
    "push_str",
    "clone_from",
];

/// What the owner writes, as a test of it is read.
pub(in crate::analysis) struct WrittenField {
    /// `inner.name` for a write to `self.inner.name`.
    path: String,
    /// The owner itself: the type of an associated one, and the name.
    owner: (Option<String>, String),
    leading: LeadingCalls,
    /// Fields the owner's struct declares beside the written one.
    beside: BTreeSet<String>,
    /// Functions of the crate that hand out a mutable borrow.
    lending: BTreeSet<String>,
    /// Every function of the crate, by name.
    functions: BTreeSet<String>,
    /// Those that return nothing or a `Result`: they are called for what they
    /// do.
    acting: BTreeSet<String>,
}

impl WrittenField {
    pub(in crate::analysis) fn of(owner: &FunctionSummary, path: &str, index: &RustIndex) -> Self {
        let owner_name = named(owner);
        let mut beside = BTreeSet::new();
        if let Some(self_type) = owner_name.0.as_deref() {
            let own_file = index.files().get(&owner.file);
            let own = own_file.map(|facts| fields_of(self_type, &facts.data().source));
            beside = own.filter(|fields| !fields.is_empty()).unwrap_or_else(|| {
                let files = index.files().values();
                files
                    .flat_map(|facts| fields_of(self_type, &facts.data().source))
                    .collect()
            });
        }
        beside.retain(|field| path.split('.').all(|part| part != field));
        let mut lending = BTreeSet::new();
        let mut functions = BTreeSet::new();
        let mut acting = BTreeSet::new();
        for function in index.functions().iter() {
            let head = function.body.split('{').next().unwrap_or_default();
            let returned = head.split_once("->").map(|(_, returned)| returned);
            // `-> Editor<'_>` holds a borrow.
            let borrows = ["mut ", "Mut", "<'"];
            if returned.is_some_and(|returned| borrows.iter().any(|part| returned.contains(part))) {
                lending.insert(function.name.clone());
            }
            if returned.is_none_or(|returned| returned.contains("Result")) {
                acting.insert(function.name.clone());
            }
            functions.insert(function.name.clone());
        }
        Self {
            path: path.to_string(),
            owner: owner_name,
            leading: LeadingCalls::of(owner, index),
            beside,
            lending,
            functions,
            acting,
        }
    }

    /// Whether masked `text` names the owner in a way [`Holders`] does not
    /// follow: as a value, or through anything but its type.
    fn named_otherwise_in(&self, text: &str) -> bool {
        let (impl_type, name) = &self.owner;
        text.match_indices(name.as_str()).any(|(at, _)| {
            let before = text[..at].trim_end();
            let after = &text[at + name.len()..];
            if after.starts_with(is_ident) || !before.ends_with("::") {
                return false;
            }
            let qualifier = before.trim_end_matches(':').trim_end();
            let of_the_type = impl_type.as_deref().is_some_and(|impl_type| {
                qualifier
                    .strip_suffix(impl_type)
                    .is_some_and(|rest| !rest.ends_with(is_ident))
            });
            !of_the_type || !after.trim_start().starts_with(['(', ':'])
        })
    }
}

/// The named fields `struct {name}` of `source` declares, apart from those
/// that may hold another such struct.
fn fields_of(name: &str, source: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    if !source.contains(name) {
        return found;
    }
    let tree = SourceFile::parse(source, Edition::CURRENT).tree();
    for declared in tree.syntax().descendants().filter_map(ast::Struct::cast) {
        if declared
            .name()
            .is_none_or(|declared| declared.text() != name)
        {
            continue;
        }
        let Some(ast::FieldList::RecordFieldList(list)) = declared.field_list() else {
            continue;
        };
        for field in list.fields() {
            let kind = field.ty().map(|ty| ty.syntax().text().to_string());
            let mut words = kind.iter().flat_map(|kind| kind.split(|c| !is_ident(c)));
            if words.any(|word| word == name || word == "Self") {
                continue;
            }
            found.extend(
                field
                    .name()
                    .map(|name| name.text().trim_start_matches("r#").to_string()),
            );
        }
    }
    found
}

/// The functions a test may call to run the owner, itself included: the type
/// of an associated one, and the name.
struct LeadingCalls(BTreeSet<(Option<String>, String)>);

impl LeadingCalls {
    fn of(owner: &FunctionSummary, index: &RustIndex) -> Self {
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
/// may hold the field the owner wrote.
pub(in crate::analysis) fn assertion_misses_written_field(
    test: &TestSummary,
    assertion: &OracleFact,
    written: &WrittenField,
) -> bool {
    misses(test, assertion, written) == Some(true)
}

/// `None` where the reading is not certain.
fn misses(test: &TestSummary, assertion: &OracleFact, written: &WrittenField) -> Option<bool> {
    let leading = &written.leading;
    let body = mask_comments_and_strings(test.body.as_str());
    let mut words = body.split(|character| !is_ident(character));
    if words.any(|word| SHARED.contains(&word))
        || invokes_opaque_macro(&test.body)
        || written.named_otherwise_in(&body)
    {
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
        escaped: false,
        written,
    };
    holders.follow(&list, asserted.syntax().text_range())?;
    let reads: Vec<bool> = operands
        .iter()
        .map(|operand| holders.may_be_read_in(operand))
        .collect();
    if !reads.contains(&true) {
        return (!holders.escaped).then_some(true);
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
    /// Whether a call took one of them to where it is not followed: a file, a
    /// channel, another thread.
    escaped: bool,
    written: &'a WrittenField,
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
            self.lent.extend(self.lends(node));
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
        let mut stores: Vec<Store> = nodes
            .iter()
            .filter_map(|node| Store::of(node.clone()).or_else(|| written_text(node)))
            .collect();
        stores.extend(nodes.iter().filter_map(|node| self.filled_arguments(node)));
        loop {
            let before = self.names.len();
            for store in &stores {
                if store.sources.iter().any(|source| self.feeds(source)) {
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
                self.escaped |= nodes.iter().any(|node| self.lets_escape(node));
                return any;
            }
        }
    }

    /// Whether a value taken from `source` may hold the field.
    fn feeds(&self, source: &str) -> bool {
        self.written.leading.called_in(source)
            || self.spelled_in_a_text_of(source)
            || self.mentions(source).next().is_some()
    }

    /// `out` of `x.save(&mut out)`, filled by the receiver and the other
    /// arguments.
    fn filled_arguments(&self, node: &SyntaxNode) -> Option<Store> {
        let (receiver, arguments) = call_parts(node)?;
        let targets: Vec<String> = arguments
            .iter()
            .filter(|argument| match argument {
                ast::Expr::RefExpr(lent) => lent.mut_token().is_some(),
                ast::Expr::PathExpr(_) => root_local(argument)
                    .is_some_and(|name| self.lent.iter().any(|(borrower, _)| *borrower == name)),
                _ => false,
            })
            .filter_map(root_local)
            .collect();
        let sources = receiver.iter().chain(&arguments);
        Some(Store {
            sources: sources
                .map(|source| source.syntax().text().to_string())
                .collect(),
            targets,
        })
    }

    /// Whether `node` is a call that may take the field somewhere the locals
    /// do not show: `x.save(&path)`, `sender.send(x)`.
    fn lets_escape(&self, node: &SyntaxNode) -> bool {
        if let Some(invoked) = ast::MacroCall::cast(node.clone()) {
            let arguments = macro_arguments(&invoked).unwrap_or_default();
            return arguments.iter().any(|argument| {
                self.feeds(argument)
                    && parse_expression(argument).is_some_and(|argument| {
                        let mut nodes = argument.syntax().descendants();
                        nodes.any(|node| self.lets_escape(&node))
                    })
            });
        }
        let Some((receiver, arguments)) = call_parts(node) else {
            return false;
        };
        let holds = |part: &ast::Expr| self.feeds(&part.syntax().text().to_string());
        let called = if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
            call.name_ref().map(|name| name.text().to_string())
        } else {
            let callee = ast::CallExpr::cast(node.clone()).and_then(|call| call.expr());
            callee.and_then(|callee| {
                let callee = callee.syntax().text().to_string();
                callee
                    .rsplit("::")
                    .next()
                    .map(|name| name.trim().to_string())
            })
        };
        let called = called.unwrap_or_default();
        let owners = if receiver.is_some() {
            format!(".{called}()")
        } else {
            format!("{called}()")
        };
        // `Some(x)` and `Wrapper(x)` hold it, and their value is followed.
        let builds = receiver.is_none() && called.starts_with(char::is_uppercase);
        let puts = receiver.is_some() && PUTS.contains(&called.as_str());
        if builds || puts || self.written.leading.called_in(&owners) {
            return false;
        }
        if arguments.iter().any(holds) {
            return true;
        }
        if !receiver.as_ref().is_some_and(holds) {
            return false;
        }
        let plain = |argument: &ast::Expr| matches!(argument, ast::Expr::Literal(_));
        if !self.written.functions.contains(&called) {
            return !arguments.iter().all(plain);
        }
        // `x.save();` may store the value, or write a field beside this one.
        !arguments.is_empty() || self.written.acting.contains(&called) || is_dropped(node)
    }

    /// The locals that `node` binds to a mutable borrow, each with a local it
    /// may borrow from: `o` and `v` of `for o in &mut v`.
    fn lends(&self, node: &SyntaxNode) -> Vec<(String, String)> {
        let (patterns, source) = if let Some(bound) = ast::LetStmt::cast(node.clone()) {
            (bound.pat().into_iter().collect(), bound.initializer())
        } else if let Some(bound) = ast::LetExpr::cast(node.clone()) {
            (bound.pat().into_iter().collect(), bound.expr())
        } else if let Some(each) = ast::ForExpr::cast(node.clone()) {
            (each.pat().into_iter().collect(), each.iterable())
        } else if let Some(matched) = ast::MatchExpr::cast(node.clone()) {
            let arms = matched.match_arm_list().into_iter();
            let patterns: Vec<ast::Pat> = arms
                .flat_map(|arms| arms.arms())
                .filter_map(|arm| arm.pat())
                .collect();
            (patterns, matched.expr())
        } else {
            return Vec::new();
        };
        let Some(source) = source else {
            return Vec::new();
        };
        let mut lenders = self.borrowed_in(&source);
        // `it.next()` of `let mut it = v.iter_mut();`.
        lenders.extend(root_local(&source).filter(|root| {
            let mut borrowers = self.lent.iter().map(|(borrower, _)| borrower);
            borrowers.any(|borrower| borrower == root)
        }));
        let by_pattern = patterns.iter().any(|pattern| {
            let mut bindings = pattern
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast);
            bindings.any(|bound| bound.ref_token().is_some() && bound.mut_token().is_some())
        });
        if by_pattern {
            lenders.extend(root_local(&source));
        }
        patterns
            .iter()
            .flat_map(|pattern| pattern_names(pattern.syntax()))
            .flat_map(|name| lenders.iter().map(move |from| (name.clone(), from.clone())))
            .collect()
    }

    /// The locals that a value of `source` may borrow from mutably: `x` of
    /// `Editor::new(&mut x)`, `v` of `v.last_mut()`.
    fn borrowed_in(&self, source: &ast::Expr) -> Vec<String> {
        let parts = source.syntax().descendants().filter_map(ast::Expr::cast);
        parts
            .filter(|part| match part {
                ast::Expr::RefExpr(lent) => lent.mut_token().is_some(),
                ast::Expr::MethodCallExpr(call) => call.name_ref().is_some_and(|name| {
                    let name = name.text();
                    // `m.entry(1).or_default()` borrows from the map.
                    name.ends_with("_mut") || name == "entry" || self.written.lending.contains(name)
                }),
                _ => false,
            })
            .filter_map(|part| root_local(&part))
            .collect()
    }

    /// The locals that `node`, a call that leads to the owner or one of a
    /// closure that does, may have written.
    fn called_on(&self, node: &SyntaxNode) -> Vec<String> {
        let mut found = Vec::new();
        if let Some(invoked) = ast::MacroCall::cast(node.clone()) {
            // `assert!(x.set(1).is_ok())`: any name in there may be written.
            let text = invoked.syntax().text().to_string();
            if self.written.leading.called_in(&text) {
                let words = text.split(|character| !is_ident(character));
                found.extend(words.filter(|word| !word.is_empty()).map(str::to_string));
            }
        } else if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
            let name = call.name_ref().map(|name| format!(".{}()", name.text()));
            if name.is_some_and(|name| self.written.leading.called_in(&name)) {
                if let Some(receiver) = call.receiver() {
                    found.extend(root_local(&receiver));
                    found.extend(self.borrowed_in(&receiver));
                }
                found.extend(self.lent_arguments(ast::HasArgList::arg_list(&call)));
            }
        } else if let Some(call) = ast::CallExpr::cast(node.clone())
            && let Some(callee) = call.expr()
        {
            let callee = format!("{}()", callee.syntax().text());
            let held = callee.trim_end_matches("()").trim();
            if self.written.leading.called_in(&callee) || self.names.contains(held) {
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
            let field = format!("{name}.{}", self.written.path);
            *name == place || field == place || field.starts_with(&format!("{place}."))
        });
        for name in names {
            // Written through a borrow, it is still in the lender's hands.
            if !self.lent.iter().any(|(a, b)| *a == name || *b == name) {
                self.names.remove(&name);
            }
        }
    }

    /// Whether `operand` reads one of the locals, other than for a field that
    /// the owner's struct declares beside the written one.
    fn may_be_read_in(&self, operand: &str) -> bool {
        self.spelled_in_a_text_of(operand)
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
                // `size` of another struct may hold the value: `w.size.name`.
                let mut parts = self.written.path.split('.');
                let leads_to_it = parts.any(|part| {
                    rest.match_indices(part).any(|(at, _)| {
                        rest[..at].ends_with('.') && !rest[at + part.len()..].starts_with(is_ident)
                    })
                });
                called || leads_to_it || !self.written.beside.contains(name)
            })
    }

    /// `format!("{x:?}")` reads `x` in a text.
    fn spelled_in_a_text_of(&self, source: &str) -> bool {
        source.match_indices('{').any(|(at, _)| {
            let after = source[at + 1..].trim_start();
            self.names.iter().any(|name| {
                after
                    .strip_prefix(name.as_str())
                    .is_some_and(|rest| !rest.starts_with(is_ident))
            })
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

/// Whether nothing takes the value of the call `node`: `x.save();`,
/// `x.save().unwrap();` or `let _ = x.save();`.
fn is_dropped(node: &SyntaxNode) -> bool {
    let mut around = node.ancestors().skip(1).skip_while(|around| {
        ast::MethodCallExpr::can_cast(around.kind())
            || ast::TryExpr::can_cast(around.kind())
            || ast::AwaitExpr::can_cast(around.kind())
            || ast::ParenExpr::can_cast(around.kind())
    });
    around.next().is_some_and(|around| {
        ast::ExprStmt::can_cast(around.kind())
            || ast::StmtList::can_cast(around.kind())
            || ast::LetStmt::cast(around)
                .and_then(|bound| bound.pat())
                .is_some_and(|pattern| matches!(pattern, ast::Pat::WildcardPat(_)))
    })
}

/// The receiver and the arguments of a call.
fn call_parts(node: &SyntaxNode) -> Option<(Option<ast::Expr>, Vec<ast::Expr>)> {
    if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
        let arguments = ast::HasArgList::arg_list(&call)?.args().collect();
        return Some((call.receiver(), arguments));
    }
    let call = ast::CallExpr::cast(node.clone())?;
    Some((None, ast::HasArgList::arg_list(&call)?.args().collect()))
}

/// `s` of `write!(s, ..)`, filled by the other arguments.
fn written_text(node: &SyntaxNode) -> Option<Store> {
    let invoked = ast::MacroCall::cast(node.clone())?;
    let name = invoked.path()?.segment()?.name_ref()?;
    if !matches!(name.text(), "write" | "writeln") {
        return None;
    }
    let mut arguments = macro_arguments(&invoked)?.into_iter();
    let target = root_local(&parse_expression(&arguments.next()?)?)?;
    Some(Store {
        sources: arguments.collect(),
        targets: vec![target],
    })
}
