//! #17881 item 4: a guard inside the test body that can keep every assertion
//! from running is the body form of `skipif`.
//!
//! ```python
//! def test_r(self):
//!     if not os.environ.get("RUN_SLOW"):
//!         return
//!     self.assertTrue(is_adult(18))
//! ```
//!
//! With the variable unset the test returns before any assertion and passes on
//! every edit, yet reach plus the strong assertion read `exposed`. The same
//! holds for assertions that sit only under `if sys.platform == "plan9":`.
//!
//! The condition of such a guard is not evaluated, exactly like a `skipif`
//! condition (`test_activation.rs`). It counts only when it reads nothing the
//! test itself supplies: at least one name, and none of them a parameter of the
//! test (a fixture, a parametrize argument, `self`) or a name the body binds.
//! A branch on a test input (`if expected is None: ... return`) is how one
//! parametrized test covers two behaviours, so it never counts.
//!
//! The control applies to the whole test, and only when every assertion the
//! body shows is behind such a guard:
//!
//! - an assertion nested under a guarded `if`, unless the `if` ends in `else`
//!   and every branch holds an assertion (one of them always runs);
//! - everything after a top-level guarded `if` one of whose branches directly
//!   returns or skips.
//!
//! One unguarded assertion, `with pytest.raises(...)` block or call that may
//! assert inside a helper (a bare name or a `self.` method) keeps the test's
//! credit, so the reader fails toward the earlier verdict. An assertion under
//! `contextlib.suppress` is not such an assertion (#19466).
//!
//! What the test sets (`monkeypatch.setenv("K", ..)`, `sys.platform = ..`)
//! is its own only from the point the write runs on every path to the guard,
//! and an environment write sets only its literal key (#19466). It is computed from
//! the stored test body when a verdict asks, so no stored fact changes.

use super::source_facts::parse_module_result;
use super::{PythonTest, expr_full_name};
use rustpython_parser::ast::{self, Expr, Ranged, Stmt};

/// Control name for a guarded early `return` or skip before the assertions.
pub(super) const GUARDED_EXIT: &str = "an early exit under a condition the test does not set";
/// Control name for assertions that all sit under a guarded `if`.
pub(super) const GUARDED_ASSERTIONS: &str = "assertions under a condition the test does not set";

/// A guard that can keep every assertion of a test from running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BodyGuard {
    /// [`GUARDED_EXIT`] or [`GUARDED_ASSERTIONS`].
    pub(super) control: &'static str,
    /// Line of the guarding `if` in the test's file.
    pub(super) line: usize,
    /// The guard's condition as written, on one line.
    pub(super) condition: String,
}

/// The control name of [`body_guard`], for the activation reader.
pub(super) fn body_guard_control(test: &PythonTest) -> Option<&'static str> {
    body_guard(test).map(|guard| guard.control)
}

/// Most bodies a run asks about are asked about many times (one activation
/// query per rule per changed line), so the last answers are kept per thread.
const MEMO_LIMIT: usize = 4096;

type MemoKey = (std::path::PathBuf, usize, u64);

thread_local! {
    static MEMO: std::cell::RefCell<std::collections::HashMap<MemoKey, Option<BodyGuard>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// The first guard behind which every assertion of the test sits, or None.
pub(super) fn body_guard(test: &PythonTest) -> Option<BodyGuard> {
    // Nearly every test has no `if` at all; answer those without a lookup.
    if !mentions_if_keyword(&test.body_text) {
        return None;
    }
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    test.body_text.hash(&mut hasher);
    // The alias rule reads `test.imports`, so an import edit with the same
    // body must not reuse a stale answer (review on #18189).
    for import in &test.imports {
        (&import.imported, &import.alias, &import.source_module).hash(&mut hasher);
    }
    let key = (test.file.clone(), test.line, hasher.finish());
    if let Some(known) = MEMO.with_borrow(|memo| memo.get(&key).cloned()) {
        return known;
    }
    let guard = read_body_guard(test);
    MEMO.with_borrow_mut(|memo| {
        if memo.len() >= MEMO_LIMIT {
            memo.clear();
        }
        memo.insert(key, guard.clone());
    });
    guard
}

/// Whether `text` has `if` as a whole word: `if x`, `if(x)` and `if\tx` all
/// count (review on #18189). A cheap prefilter; the parse decides.
fn mentions_if_keyword(text: &str) -> bool {
    let word = |ch: char| ch.is_alphanumeric() || ch == '_';
    text.match_indices("if").any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(word)
            && !text[at + 2..].chars().next().is_some_and(word)
    })
}

fn read_body_guard(test: &PythonTest) -> Option<BodyGuard> {
    let text = test.body_text.as_str();
    // A walrus can bind a name the scan below would not see as the test's
    // own; `global`, `nonlocal` and `match` are refused in the AST
    // (`bound_names`).
    if !mentions_if_keyword(text) || text.contains(":=") {
        return None;
    }
    let module = parse_module_result(&test.file, text).ok()?;
    let ast::Mod::Module(module) = &module else {
        return None;
    };
    let [statement] = module.body.as_slice() else {
        return None;
    };
    let (arguments, body) = match statement {
        Stmt::FunctionDef(function) => (&function.args, &function.body),
        Stmt::AsyncFunctionDef(function) => (&function.args, &function.body),
        _ => return None,
    };
    let mut own = Vec::new();
    for arg in arguments
        .posonlyargs
        .iter()
        .chain(&arguments.args)
        .chain(&arguments.kwonlyargs)
    {
        own.push(arg.def.arg.to_string());
    }
    for arg in arguments.vararg.iter().chain(arguments.kwarg.iter()) {
        own.push(arg.arg.to_string());
    }
    if !bound_names(body, &mut own) {
        return None;
    }
    // What the test sets through a call (`monkeypatch.setenv`,
    // `os.environ.update`, `mock.patch.dict(os.environ, ..)`) or an
    // attribute or item write is the test's own too (review on #18189), but
    // only from the point the write runs: the scan below adds each write as
    // it passes it (#19466). A decorator runs before the body.
    let decorators = match statement {
        Stmt::FunctionDef(function) => function.decorator_list.as_slice(),
        Stmt::AsyncFunctionDef(function) => function.decorator_list.as_slice(),
        _ => &[],
    };
    let mut set = Vec::new();
    for decorator in decorators {
        if let Expr::Call(call) = decorator {
            call_set_names(call, &mut set);
        }
    }
    let mut scan = Scan {
        own: &own,
        imports: &test.imports,
        set,
        presence: false,
        swallowed: 0,
        guarded: 0,
        unguarded: 0,
        first: None,
    };
    scan.statements(body, false, true);
    let (control, at, condition) = scan.first?;
    if scan.guarded == 0 || scan.unguarded != 0 {
        return None;
    }
    let condition = text
        .get(usize::from(condition.start())..usize::from(condition.end()))?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    Some(BodyGuard {
        control,
        line: test.line + text.get(..at)?.matches('\n').count(),
        condition,
    })
}

/// Something a statement of the test writes before a later guard reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SetName {
    /// The leftmost name of what a call or a write changes: `sys` for
    /// `monkeypatch.setattr(sys, "platform", ..)` or `sys.platform = ..`.
    Root(String),
    /// One environment key (`monkeypatch.setenv("RUN_SLOW", ..)`,
    /// `os.environ["RUN_SLOW"] = ..`), or any key when it is not a literal
    /// (#19466).
    Env(Option<String>),
}

struct Scan<'a> {
    /// Parameters and the names the body binds: the test's own anywhere in
    /// the body, since Python makes an assigned name local to the function.
    own: &'a [String],
    imports: &'a [super::PythonImport],
    /// What the statements passed so far set, on every path to the current
    /// statement. A block's writes are dropped when the scan leaves it: a
    /// write in an `if` arm, a loop or a `try` may not have run, and a
    /// `with` item's patch is undone at the end of its block (#19466).
    set: Vec<SetName>,
    /// Count assertions only, without reading guards: `shows_assertion` asks
    /// whether a block holds one, and reading nested guards there rescanned
    /// every inner chain per level (exponential in the nesting depth; review
    /// on #18189).
    presence: bool,
    /// Depth of `with` blocks whose context manager swallows a failure
    /// (`contextlib.suppress(..)`): an assertion there is not an unguarded
    /// one (#19466).
    swallowed: usize,
    guarded: usize,
    unguarded: usize,
    /// Control, byte offset of the `if` and range of its condition.
    first: Option<(&'static str, usize, rustpython_parser::text_size::TextRange)>,
}

impl Scan<'_> {
    fn count(&mut self, guarded: bool) {
        if guarded {
            self.guarded += 1;
        } else if self.swallowed == 0 {
            self.unguarded += 1;
        }
    }

    /// Scan a nested block, then forget what it set.
    fn block(&mut self, statements: &[Stmt], guarded: bool) {
        let mark = self.set.len();
        self.statements(statements, guarded, false);
        self.set.truncate(mark);
    }

    fn statements(&mut self, statements: &[Stmt], mut guarded: bool, top: bool) {
        for statement in statements {
            match statement {
                Stmt::Assert(_) => self.count(guarded),
                Stmt::Expr(expr) => {
                    if let Expr::Call(call) = expr.value.as_ref() {
                        if may_assert(call) {
                            self.count(guarded);
                        }
                        call_set_names(call, &mut self.set);
                    }
                }
                Stmt::Assign(assign) => {
                    if let Expr::Call(call) = assign.value.as_ref() {
                        call_set_names(call, &mut self.set);
                    }
                    for target in &assign.targets {
                        written_names(target, self.imports, &mut self.set);
                    }
                }
                Stmt::AugAssign(assign) => {
                    written_names(&assign.target, self.imports, &mut self.set);
                }
                Stmt::AnnAssign(assign) => {
                    written_names(&assign.target, self.imports, &mut self.set);
                }
                Stmt::Delete(delete) => {
                    for target in &delete.targets {
                        written_names(target, self.imports, &mut self.set);
                    }
                }
                Stmt::If(branch) if self.presence => self.branches(branch, guarded),
                Stmt::If(branch) => {
                    let outside = self.outside(&branch.test);
                    if outside
                        && top
                        && let Some(exit) = self.exiting_branch(branch)
                    {
                        // The `elif` that exits is the witness, not the
                        // first `if` of its chain (review on #18189).
                        self.note(GUARDED_EXIT, exit);
                        self.branches(branch, true);
                        guarded = true;
                    } else if outside && !self.every_branch_asserts(branch) {
                        if !guarded
                            && (shows_assertion(&branch.body) || shows_assertion(&branch.orelse))
                        {
                            self.note(GUARDED_ASSERTIONS, branch);
                        }
                        self.branches(branch, true);
                    } else {
                        self.branches(branch, guarded);
                    }
                }
                Stmt::For(node) => {
                    let mark = self.set.len();
                    written_names(&node.target, self.imports, &mut self.set);
                    self.block(&node.body, guarded);
                    self.set.truncate(mark);
                    self.block(&node.orelse, guarded);
                }
                Stmt::AsyncFor(node) => {
                    let mark = self.set.len();
                    written_names(&node.target, self.imports, &mut self.set);
                    self.block(&node.body, guarded);
                    self.set.truncate(mark);
                    self.block(&node.orelse, guarded);
                }
                Stmt::While(node) => {
                    self.block(&node.body, guarded);
                    self.block(&node.orelse, guarded);
                }
                Stmt::With(node) => self.with_block(&node.items, &node.body, guarded),
                Stmt::AsyncWith(node) => self.with_block(&node.items, &node.body, guarded),
                Stmt::Try(node) => {
                    self.block(&node.body, guarded);
                    for handler in &node.handlers {
                        let ast::ExceptHandler::ExceptHandler(handler) = handler;
                        self.block(&handler.body, guarded);
                    }
                    self.block(&node.orelse, guarded);
                    self.block(&node.finalbody, guarded);
                }
                Stmt::TryStar(node) => {
                    self.block(&node.body, guarded);
                    for handler in &node.handlers {
                        let ast::ExceptHandler::ExceptHandler(handler) = handler;
                        self.block(&handler.body, guarded);
                    }
                    self.block(&node.orelse, guarded);
                    self.block(&node.finalbody, guarded);
                }
                _ => {}
            }
        }
    }

    /// A `with` block: its items' patches hold inside the body only, and a
    /// body under a swallowing context manager holds no unguarded assertion.
    fn with_block(&mut self, items: &[ast::WithItem], body: &[Stmt], guarded: bool) {
        if items.iter().any(|item| context_asserts(&item.context_expr)) {
            self.count(guarded);
        }
        let swallows = items
            .iter()
            .any(|item| swallows_failure(&item.context_expr));
        let mark = self.set.len();
        for item in items {
            if let Expr::Call(call) = &item.context_expr {
                call_set_names(call, &mut self.set);
            }
            if let Some(target) = item.optional_vars.as_deref() {
                written_names(target, self.imports, &mut self.set);
            }
        }
        if swallows {
            self.swallowed += 1;
        }
        self.block(body, guarded);
        if swallows {
            self.swallowed -= 1;
        }
        self.set.truncate(mark);
    }

    fn branches(&mut self, branch: &ast::StmtIf, guarded: bool) {
        self.block(&branch.body, guarded);
        self.block(&branch.orelse, guarded);
    }

    fn note(&mut self, control: &'static str, branch: &ast::StmtIf) {
        if self.first.is_none() {
            self.first = Some((
                control,
                usize::from(branch.range.start()),
                branch.test.range(),
            ));
        }
    }

    /// Whether the condition names at least one thing and nothing the test
    /// supplies or has set by this point. An expression form outside the
    /// plain ones `readable_names` reads is not read.
    fn outside(&self, condition: &Expr) -> bool {
        let mut names = Vec::new();
        if is_settled_version_floor(condition)
            || !readable_names(condition, &mut names)
            || names.is_empty()
        {
            return false;
        }
        if names
            .iter()
            .any(|name| self.own.contains(name) || self.root_is_set(name))
        {
            return false;
        }
        if !self.set.iter().any(|set| matches!(set, SetName::Env(_))) {
            return true;
        }
        // A key read the test has set is the test's own. A key it has not
        // set stays outside, and so does a key the reader cannot name unless
        // the test set one it cannot name either (#19466).
        let mut reads = Vec::new();
        environment_reads(condition, self.imports, &mut reads);
        !reads.iter().any(|read| {
            self.set.iter().any(|set| match (set, read) {
                (SetName::Env(None), _) => true,
                (SetName::Env(Some(set)), Some(read)) => set == read,
                _ => false,
            })
        })
    }

    /// A module the test sets is set under every local name that binds it:
    /// `import os as operating_system` makes `os.environ.update(..)` set
    /// `operating_system` too (review on #18189). Only plain `import M as A`
    /// aliases of the same module count; a `from M import name` binds
    /// something else.
    fn root_is_set(&self, name: &str) -> bool {
        let set = |root: &str| {
            self.set
                .iter()
                .any(|set| matches!(set, SetName::Root(set) if set == root))
        };
        set(name)
            || self.imports.iter().any(|import| {
                import.source_module.is_empty()
                    && import.alias == name
                    && import.alias != import.imported
                    && set(&import.imported)
            })
    }

    /// The `if` or `elif` of the chain whose branch directly exits (for a
    /// final `else`, the last `if`), when every condition on the way to that
    /// exit reads only outside names: an exit behind `elif expected is
    /// None:` depends on a test input, so it is not a guard (review on
    /// #18189).
    fn exiting_branch<'b>(&self, branch: &'b ast::StmtIf) -> Option<&'b ast::StmtIf> {
        if !self.outside(&branch.test) {
            return None;
        }
        if exits_without_asserting(&branch.body) {
            return Some(branch);
        }
        match branch.orelse.as_slice() {
            [Stmt::If(next)] => self.exiting_branch(next),
            other => exits_without_asserting(other).then_some(branch),
        }
    }

    /// Whether the chain ends in `else` and every branch reaches an
    /// assertion on every path through it, so one of them runs whatever the
    /// conditions are.
    fn every_branch_asserts(&self, branch: &ast::StmtIf) -> bool {
        // Reject a chain with no final `else` before scanning any body, so a
        // nested `if` without `else` costs no scan (review on #18189).
        match branch.orelse.as_slice() {
            [] => false,
            [Stmt::If(next)] => self.every_branch_asserts(next) && self.arm_asserts(&branch.body),
            other => self.arm_asserts(other) && self.arm_asserts(&branch.body),
        }
    }

    /// Whether an arm shows an assertion that runs whenever the arm does, as
    /// far as outside facts go: one nested under another outside condition
    /// counts only when that `if` asserts on every branch too, one under a
    /// swallowing `with` does not count, and nothing after a quiet exit
    /// counts (#19466). A branch on what the test supplies, a loop or a
    /// `try` is read for presence, as the counting scan reads it.
    fn arm_asserts(&self, statements: &[Stmt]) -> bool {
        statements
            .iter()
            .take_while(|statement| !exits_quietly(statement))
            .any(|statement| match statement {
                Stmt::Assert(_) => true,
                Stmt::Expr(expr) => {
                    matches!(expr.value.as_ref(), Expr::Call(call) if may_assert(call))
                }
                Stmt::If(node) if self.outside(&node.test) => self.every_branch_asserts(node),
                Stmt::If(node) => self.arm_asserts(&node.body) || self.arm_asserts(&node.orelse),
                Stmt::With(node) => self.with_asserts(&node.items, &node.body),
                Stmt::AsyncWith(node) => self.with_asserts(&node.items, &node.body),
                Stmt::For(node) => self.arm_asserts(&node.body) || self.arm_asserts(&node.orelse),
                Stmt::AsyncFor(node) => {
                    self.arm_asserts(&node.body) || self.arm_asserts(&node.orelse)
                }
                Stmt::While(node) => self.arm_asserts(&node.body) || self.arm_asserts(&node.orelse),
                Stmt::Try(node) => {
                    self.arm_asserts(&node.body)
                        || node.handlers.iter().any(|handler| {
                            let ast::ExceptHandler::ExceptHandler(handler) = handler;
                            self.arm_asserts(&handler.body)
                        })
                        || self.arm_asserts(&node.orelse)
                        || self.arm_asserts(&node.finalbody)
                }
                Stmt::TryStar(node) => {
                    self.arm_asserts(&node.body)
                        || node.handlers.iter().any(|handler| {
                            let ast::ExceptHandler::ExceptHandler(handler) = handler;
                            self.arm_asserts(&handler.body)
                        })
                        || self.arm_asserts(&node.orelse)
                        || self.arm_asserts(&node.finalbody)
                }
                _ => false,
            })
    }

    fn with_asserts(&self, items: &[ast::WithItem], body: &[Stmt]) -> bool {
        items.iter().any(|item| context_asserts(&item.context_expr))
            || (!items
                .iter()
                .any(|item| swallows_failure(&item.context_expr))
                && self.arm_asserts(body))
    }
}

/// A bare call that is an assertion or may hold one: `self.assertEqual(...)`,
/// `mock.assert_called_once()`, `np.testing.assert_allclose(...)`, a helper
/// called by bare name or on `self`.
fn may_assert(call: &ast::ExprCall) -> bool {
    if is_exit_call(call) {
        return false;
    }
    match call.func.as_ref() {
        Expr::Name(_) => true,
        Expr::Attribute(attribute) => {
            attribute.attr.as_str().starts_with("assert")
                || matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "self")
        }
        _ => false,
    }
}

/// `with pytest.raises(...)`, `self.assertRaises(...)`, `pytest.warns(...)`:
/// the block fails the test when the expected event is missing.
fn context_asserts(context: &Expr) -> bool {
    let Expr::Call(call) = context else {
        return false;
    };
    expr_full_name(call.func.as_ref()).is_some_and(|name| {
        let last = name.rsplit('.').next().unwrap_or_default();
        last.starts_with("assert") || matches!(last, "raises" | "warns" | "deprecated_call")
    })
}

/// `contextlib.suppress(..)` (or a bare `suppress(..)`): a context manager
/// whose whole purpose is to swallow an exception from its block (#19466).
fn swallows_failure(context: &Expr) -> bool {
    let Expr::Call(call) = context else {
        return false;
    };
    expr_full_name(call.func.as_ref())
        .is_some_and(|name| name.rsplit('.').next() == Some("suppress"))
}

/// A context manager known to let a failure in its block propagate: `open`,
/// the `mock.patch` family, `tempfile` handles, `warnings.catch_warnings`
/// and `self.subTest` (which records the failure and fails the test). Any
/// other one, `contextlib.suppress(AssertionError)` or a project's own, may
/// swallow it, so an assertion in its block is not certain to fail the test
/// (#19466).
fn cannot_swallow(context: &Expr) -> bool {
    let Expr::Call(call) = context else {
        return false;
    };
    expr_full_name(call.func.as_ref()).is_some_and(|name| {
        let first = name.split('.').next().unwrap_or_default();
        matches!(
            name.as_str(),
            "open"
                | "io.open"
                | "warnings.catch_warnings"
                | "self.subTest"
                | "tempfile.TemporaryDirectory"
                | "tempfile.NamedTemporaryFile"
                | "tempfile.TemporaryFile"
                | "tempfile.SpooledTemporaryFile"
        ) || first == "patch"
            || (matches!(first, "mock" | "unittest") && name.split('.').any(|part| part == "patch"))
    })
}

/// `pytest.skip(...)`, `pytest.xfail(...)`, `self.skipTest(...)` and their
/// bare-name imports: the call leaves the test without failing it.
fn is_exit_call(call: &ast::ExprCall) -> bool {
    expr_full_name(call.func.as_ref()).is_some_and(|name| {
        matches!(
            name.as_str(),
            "pytest.skip" | "pytest.xfail" | "skip" | "xfail" | "self.skipTest"
        )
    })
}

/// Whether a statement leaves the test without failing it: `return`, a skip
/// or xfail call, or `raise SkipTest(...)`.
fn exits_quietly(statement: &Stmt) -> bool {
    match statement {
        Stmt::Return(_) => true,
        Stmt::Expr(expr) => matches!(expr.value.as_ref(), Expr::Call(call) if is_exit_call(call)),
        Stmt::Raise(raise) => raise
            .exc
            .as_deref()
            .and_then(expr_full_name)
            .is_some_and(|name| name.rsplit('.').next() == Some("SkipTest")),
        _ => false,
    }
}

/// A branch that leaves the test is a guard over the code after it only when
/// it leaves without checking anything first. `if sys.platform == "plan9":
/// assert ...; return` asserts on one side and leaves the rest as its
/// implicit `else`, so an assertion runs either way (review on #18189).
fn exits_without_asserting(statements: &[Stmt]) -> bool {
    statements.iter().any(exits_quietly) && !asserts_directly(statements)
}

/// Whether the branch certainly checks something before it leaves: an
/// `assert`, a `self.assert*(...)` unittest call, a `*.testing.assert*(...)`
/// call (`np.testing`, `pd.testing`), an asserting `with` block, or one of
/// these inside a `with` body, a `finally`, or a `try` body with no handler.
/// Any other call does not count, even one spelled `assert_*`: the body scan
/// cannot see whether `assertion_note("skip")` or `notes.assertion_note(..)`
/// checks anything, so a branch that calls one and leaves stays a guard and
/// the reading fails closed (review on #18189).
fn asserts_directly(statements: &[Stmt]) -> bool {
    // Only what runs before the branch leaves counts: an `assert` after a
    // `return` is unreachable (review on #18189).
    statements
        .iter()
        .take_while(|statement| !exits_quietly(statement))
        .any(|statement| match statement {
            Stmt::Assert(_) => true,
            Stmt::Expr(expr) => {
                matches!(expr.value.as_ref(), Expr::Call(call) if is_known_assert_call(call))
            }
            Stmt::With(node) => {
                node.items
                    .iter()
                    .any(|item| context_asserts(&item.context_expr))
                    || (node
                        .items
                        .iter()
                        .all(|item| cannot_swallow(&item.context_expr))
                        && asserts_directly(&node.body))
            }
            Stmt::AsyncWith(node) => {
                node.items
                    .iter()
                    .any(|item| context_asserts(&item.context_expr))
                    || (node
                        .items
                        .iter()
                        .all(|item| cannot_swallow(&item.context_expr))
                        && asserts_directly(&node.body))
            }
            Stmt::Try(node) => {
                asserts_directly(&node.finalbody)
                    || (node.handlers.is_empty() && asserts_directly(&node.body))
            }
            Stmt::TryStar(node) => {
                asserts_directly(&node.finalbody)
                    || (node.handlers.is_empty() && asserts_directly(&node.body))
            }
            _ => false,
        })
}

/// `self.assertEqual(..)` or `np.testing.assert_allclose(..)`: a call whose
/// assertion identity is established by its receiver, not by the method
/// name's prefix alone.
fn is_known_assert_call(call: &ast::ExprCall) -> bool {
    let Expr::Attribute(attribute) = call.func.as_ref() else {
        return false;
    };
    if !attribute.attr.as_str().starts_with("assert") {
        return false;
    }
    expr_full_name(&attribute.value).is_some_and(|receiver| {
        receiver == "self" || receiver.rsplit('.').next() == Some("testing")
    })
}

/// Methods that mutate their receiver in place (`os.environ.update(..)`).
const MUTATING_METHODS: [&str; 12] = [
    "update",
    "setdefault",
    "pop",
    "popitem",
    "clear",
    "__setitem__",
    "__delitem__",
    "append",
    "extend",
    "insert",
    "remove",
    "add",
];

/// pytest `monkeypatch` methods; the receiver name is not checked, since
/// the fixture can be renamed, and each one sets what its arguments name.
const MONKEYPATCH_METHODS: [&str; 7] = [
    "setenv",
    "delenv",
    "setattr",
    "delattr",
    "setitem",
    "delitem",
    "syspath_prepend",
];

/// What one call sets: a mutating method's receiver (`os.environ.update(..)`
/// sets `os`), what a `monkeypatch` method or a `mock.patch` family call
/// names in its arguments (`setattr(sys, ..)` and `patch.dict("os.environ",
/// ..)` set `sys` and `os`), and for `setenv`/`delenv` the one environment
/// key it names (#19466). Reading calls such as `print(sys.platform)` set
/// nothing, so a real guard stays a guard.
fn call_set_names(call: &ast::ExprCall, out: &mut Vec<SetName>) {
    let Some(full) = expr_full_name(&call.func) else {
        return;
    };
    let method = full.rsplit('.').next().unwrap_or(full.as_str());
    if let Expr::Attribute(attribute) = call.func.as_ref()
        && MUTATING_METHODS.contains(&method)
    {
        root_name(&attribute.value, out);
    }
    let monkeypatch = full.contains('.') && MONKEYPATCH_METHODS.contains(&method);
    let patch = full.split('.').any(|part| part == "patch");
    if !monkeypatch && !patch {
        return;
    }
    if matches!(method, "setenv" | "delenv") {
        let key = call.args.first().or_else(|| {
            call.keywords
                .iter()
                .find(|keyword| keyword.arg.as_deref() == Some("name"))
                .map(|keyword| &keyword.value)
        });
        out.push(SetName::Env(key.and_then(literal_text)));
        return;
    }
    for arg in &call.args {
        match literal_text(arg) {
            Some(target) => {
                if let Some(root) = target.split('.').next()
                    && !root.is_empty()
                {
                    out.push(SetName::Root(root.to_string()));
                }
            }
            None => root_name(arg, out),
        }
    }
}

/// What an assignment, augmented assignment or `del` target changes outside
/// the test's own names: `os.environ["K"]` sets the key `K`, `sys.platform`
/// and `config["mode"]` set their leftmost name. A plain name is a local
/// binding (`bound_names`), not a write to anything outside.
fn written_names(target: &Expr, imports: &[super::PythonImport], out: &mut Vec<SetName>) {
    match target {
        Expr::Tuple(tuple) => tuple
            .elts
            .iter()
            .for_each(|elt| written_names(elt, imports, out)),
        Expr::List(list) => list
            .elts
            .iter()
            .for_each(|elt| written_names(elt, imports, out)),
        Expr::Starred(starred) => written_names(&starred.value, imports, out),
        Expr::Subscript(subscript) if is_os_environ(&subscript.value, imports) => {
            out.push(SetName::Env(literal_text(&subscript.slice)));
        }
        Expr::Attribute(_) | Expr::Subscript(_) => root_name(target, out),
        _ => {}
    }
}

/// The leftmost name of `a.b[c].d`, if it has one.
fn root_name(expr: &Expr, out: &mut Vec<SetName>) {
    match expr {
        Expr::Name(name) => out.push(SetName::Root(name.id.to_string())),
        Expr::Attribute(attribute) => root_name(&attribute.value, out),
        Expr::Subscript(subscript) => root_name(&subscript.value, out),
        _ => {}
    }
}

fn literal_text(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Str(text),
            ..
        }) => Some(text.to_string()),
        _ => None,
    }
}

/// Whether `expr` is `os.environ`, read through a name a plain `import os`
/// (or `import os as alias`) binds, and that no other import rebinds.
fn is_os_environ(expr: &Expr, imports: &[super::PythonImport]) -> bool {
    matches!(expr, Expr::Attribute(attribute)
        if attribute.attr.as_str() == "environ" && is_os_module(&attribute.value, imports))
}

fn is_os_module(expr: &Expr, imports: &[super::PythonImport]) -> bool {
    let Expr::Name(name) = expr else {
        return false;
    };
    let mut bindings = imports
        .iter()
        .filter(|import| import.alias == name.id.as_str());
    bindings.clone().count() > 0
        && bindings.all(|import| import.source_module.is_empty() && import.imported == "os")
}

/// The environment keys a condition reads: `os.environ.get("K")`,
/// `os.getenv("K")`, `os.environ["K"]` and `"K" in os.environ` give `K`; any
/// other read of `os.environ` gives None, a key the reader cannot name.
fn environment_reads(expr: &Expr, imports: &[super::PythonImport], out: &mut Vec<Option<String>>) {
    let first_key = |call: &ast::ExprCall| call.args.first().and_then(literal_text);
    match expr {
        _ if is_os_environ(expr, imports) => out.push(None),
        Expr::Call(call) => {
            match call.func.as_ref() {
                Expr::Attribute(attribute)
                    if (attribute.attr.as_str() == "get"
                        && is_os_environ(&attribute.value, imports))
                        || (attribute.attr.as_str() == "getenv"
                            && is_os_module(&attribute.value, imports)) =>
                {
                    out.push(first_key(call));
                }
                func => environment_reads(func, imports, out),
            }
            for arg in &call.args {
                environment_reads(arg, imports, out);
            }
            for keyword in &call.keywords {
                environment_reads(&keyword.value, imports, out);
            }
        }
        Expr::Subscript(subscript) if is_os_environ(&subscript.value, imports) => {
            out.push(literal_text(&subscript.slice));
            environment_reads(&subscript.slice, imports, out);
        }
        Expr::Compare(compare)
            if matches!(compare.ops.as_slice(), [ast::CmpOp::In | ast::CmpOp::NotIn])
                && matches!(compare.comparators.as_slice(), [environ] if is_os_environ(environ, imports)) =>
        {
            out.push(literal_text(&compare.left));
            environment_reads(&compare.left, imports, out);
        }
        Expr::Compare(compare) => {
            environment_reads(&compare.left, imports, out);
            for comparator in &compare.comparators {
                environment_reads(comparator, imports, out);
            }
        }
        Expr::Attribute(attribute) => environment_reads(&attribute.value, imports, out),
        Expr::Subscript(subscript) => {
            environment_reads(&subscript.value, imports, out);
            environment_reads(&subscript.slice, imports, out);
        }
        Expr::UnaryOp(unary) => environment_reads(&unary.operand, imports, out),
        Expr::BinOp(binary) => {
            environment_reads(&binary.left, imports, out);
            environment_reads(&binary.right, imports, out);
        }
        Expr::BoolOp(bool_op) => bool_op
            .values
            .iter()
            .for_each(|value| environment_reads(value, imports, out)),
        Expr::Tuple(tuple) => tuple
            .elts
            .iter()
            .for_each(|elt| environment_reads(elt, imports, out)),
        Expr::List(list) => list
            .elts
            .iter()
            .for_each(|elt| environment_reads(elt, imports, out)),
        _ => {}
    }
}

fn shows_assertion(statements: &[Stmt]) -> bool {
    let mut scan = Scan {
        own: &[],
        imports: &[],
        set: Vec::new(),
        presence: true,
        swallowed: 0,
        guarded: 0,
        unguarded: 0,
        first: None,
    };
    scan.statements(statements, false, false);
    scan.guarded + scan.unguarded > 0
}

/// `sys.version_info >= (3, N)` (or `>`) for a Python 3 release every
/// supported interpreter is past: the usual spelling of a branch that always
/// runs today, so it is not a guard.
fn is_settled_version_floor(condition: &Expr) -> bool {
    /// The newest minor version read as a floor every interpreter passes.
    const SETTLED_MINOR: u32 = 8;
    let Expr::Compare(compare) = condition else {
        return false;
    };
    let ([ast::CmpOp::GtE | ast::CmpOp::Gt], [Expr::Tuple(floor)]) =
        (compare.ops.as_slice(), compare.comparators.as_slice())
    else {
        return false;
    };
    let integer = |expr: &Expr| match expr {
        Expr::Constant(ast::ExprConstant {
            value: ast::Constant::Int(value),
            ..
        }) => value.to_string().parse::<u32>().ok(),
        _ => None,
    };
    expr_full_name(&compare.left).as_deref() == Some("sys.version_info")
        && match floor.elts.as_slice() {
            [major] => integer(major).is_some_and(|major| major < 3),
            [major, minor, ..] => {
                integer(major).is_some_and(|major| major < 3)
                    || (integer(major) == Some(3)
                        && integer(minor).is_some_and(|minor| {
                            minor < SETTLED_MINOR
                                || (minor == SETTLED_MINOR
                                    && matches!(compare.ops.as_slice(), [ast::CmpOp::GtE]))
                        }))
            }
            [] => false,
        }
}

fn readable_names(expr: &Expr, names: &mut Vec<String>) -> bool {
    match expr {
        Expr::Constant(_) => true,
        Expr::Name(name) => {
            names.push(name.id.to_string());
            true
        }
        Expr::Attribute(attribute) => readable_names(&attribute.value, names),
        Expr::UnaryOp(unary) => readable_names(&unary.operand, names),
        Expr::BinOp(binary) => {
            readable_names(&binary.left, names) && readable_names(&binary.right, names)
        }
        Expr::BoolOp(bool_op) => bool_op
            .values
            .iter()
            .all(|value| readable_names(value, names)),
        Expr::Compare(compare) => {
            readable_names(&compare.left, names)
                && compare
                    .comparators
                    .iter()
                    .all(|comparator| readable_names(comparator, names))
        }
        // A call of a bare name (`if Delta(1):`, `if is_adult(18):`) runs
        // code the test imports, likely the code under test, so its result
        // is not an outside fact (review on #18189). A module function
        // (`os.environ.get(..)`, `shutil.which(..)`) still reads.
        Expr::Call(call) if matches!(call.func.as_ref(), Expr::Name(_)) => false,
        Expr::Call(call) => {
            readable_names(&call.func, names)
                && call.args.iter().all(|arg| readable_names(arg, names))
                && call
                    .keywords
                    .iter()
                    .all(|keyword| keyword.arg.is_some() && readable_names(&keyword.value, names))
        }
        Expr::Subscript(subscript) => {
            readable_names(&subscript.value, names) && readable_names(&subscript.slice, names)
        }
        Expr::Tuple(tuple) => tuple.elts.iter().all(|elt| readable_names(elt, names)),
        Expr::List(list) => list.elts.iter().all(|elt| readable_names(elt, names)),
        _ => false,
    }
}

/// Collect every name the statements bind (assignment, loop, `with`, handler,
/// nested definition, deletion). An import is not counted: it names a module
/// or its member, which the test does not supply. False for a `match`, whose
/// capture patterns bind names this scan does not read.
fn bound_names(statements: &[Stmt], out: &mut Vec<String>) -> bool {
    for statement in statements {
        let nested: Vec<&[Stmt]> = match statement {
            Stmt::Assign(assign) => {
                assign
                    .targets
                    .iter()
                    .for_each(|target| target_names(target, out));
                Vec::new()
            }
            Stmt::AugAssign(assign) => {
                target_names(&assign.target, out);
                Vec::new()
            }
            Stmt::AnnAssign(assign) => {
                target_names(&assign.target, out);
                Vec::new()
            }
            Stmt::Delete(delete) => {
                delete
                    .targets
                    .iter()
                    .for_each(|target| target_names(target, out));
                Vec::new()
            }
            Stmt::FunctionDef(function) => {
                out.push(function.name.to_string());
                Vec::new()
            }
            Stmt::AsyncFunctionDef(function) => {
                out.push(function.name.to_string());
                Vec::new()
            }
            Stmt::ClassDef(class) => {
                out.push(class.name.to_string());
                Vec::new()
            }
            Stmt::For(node) => {
                target_names(&node.target, out);
                vec![&node.body, &node.orelse]
            }
            Stmt::AsyncFor(node) => {
                target_names(&node.target, out);
                vec![&node.body, &node.orelse]
            }
            Stmt::While(node) => vec![&node.body, &node.orelse],
            Stmt::If(node) => vec![&node.body, &node.orelse],
            Stmt::With(node) => {
                for item in &node.items {
                    if let Some(target) = item.optional_vars.as_deref() {
                        target_names(target, out);
                    }
                }
                vec![&node.body]
            }
            Stmt::AsyncWith(node) => {
                for item in &node.items {
                    if let Some(target) = item.optional_vars.as_deref() {
                        target_names(target, out);
                    }
                }
                vec![&node.body]
            }
            Stmt::Try(node) => {
                let mut bodies: Vec<&[Stmt]> = vec![&node.body, &node.orelse, &node.finalbody];
                for handler in &node.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    if let Some(name) = &handler.name {
                        out.push(name.to_string());
                    }
                    bodies.push(&handler.body);
                }
                bodies
            }
            Stmt::TryStar(node) => {
                let mut bodies: Vec<&[Stmt]> = vec![&node.body, &node.orelse, &node.finalbody];
                for handler in &node.handlers {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    if let Some(name) = &handler.name {
                        out.push(name.to_string());
                    }
                    bodies.push(&handler.body);
                }
                bodies
            }
            Stmt::Match(_) | Stmt::Global(_) | Stmt::Nonlocal(_) => return false,
            _ => Vec::new(),
        };
        for body in nested {
            if !bound_names(body, out) {
                return false;
            }
        }
    }
    true
}

fn target_names(target: &Expr, out: &mut Vec<String>) {
    match target {
        Expr::Name(name) => out.push(name.id.to_string()),
        Expr::Tuple(tuple) => tuple.elts.iter().for_each(|elt| target_names(elt, out)),
        Expr::List(list) => list.elts.iter().for_each(|elt| target_names(elt, out)),
        Expr::Starred(starred) => target_names(&starred.value, out),
        // `sys.platform = ..` or `os.environ["K"] = ..` writes to something
        // outside; the scan adds it from the point it runs (`written_names`,
        // #19466).
        _ => {}
    }
}
