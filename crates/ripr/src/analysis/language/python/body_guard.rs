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
    let word = |ch: char| crate::analysis::is_name_letter(ch) || ch == '_';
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
    // it passes it (#19466). The stored body has no decorators, so a
    // `@mock.patch.dict(os.environ, ..)` over the test is not read.
    let mut scan = Scan {
        own: &own,
        imports: &test.imports,
        set: Vec::new(),
        with_targets: Vec::new(),
        consts: std::collections::HashMap::new(),
        presence: false,
        swallowed: 0,
        swallowed_failed: 0,
        caught: false,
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
    /// One attribute of a root name when a whole-module write would be too
    /// broad (`sys.argv = ..` does not set `sys.platform`, #21368).
    Attr { root: String, attr: String },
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
    /// Names a surrounding `with` binds: a method on one writes only inside
    /// its block (#21368).
    with_targets: Vec<String>,
    /// String literals the body binds to a name (`name = "K"` or `"a" + "b"`).
    consts: std::collections::HashMap<String, String>,
    /// Depth of `with` blocks whose context manager swallows a failure
    /// (`contextlib.suppress(..)`): an assertion there is not an unguarded
    /// one (#19466). It is still an assertion a guard can keep from running,
    /// so `presence` counts it.
    swallowed: usize,
    /// Depth of the blocks that swallow the `Failed` of `pytest.fail` too: a
    /// bare `except:`, `except BaseException` or `suppress(BaseException)`.
    swallowed_failed: usize,
    /// Whether an unguarded assertion or call that may assert was swallowed:
    /// a failure the test then raises itself is its check
    /// (`try: limit(0)` / `except Exception: return` / `pytest.fail(..)`).
    caught: bool,
    guarded: usize,
    unguarded: usize,
    /// Control, byte offset of the `if` and range of its condition.
    first: Option<(&'static str, usize, rustpython_parser::text_size::TextRange)>,
}

impl Scan<'_> {
    fn count(&mut self, guarded: bool) {
        if guarded {
            self.guarded += 1;
        } else if self.presence || self.swallowed == 0 {
            self.unguarded += 1;
        } else {
            self.caught = true;
        }
    }

    /// Count a statement that fails the test by itself, when it follows a
    /// swallowed call: `pytest.raises` written by hand. `except Exception`
    /// does not catch the `Failed` that `pytest.fail` raises, but it does
    /// catch the `AssertionError` of `raise` and `self.fail`.
    fn count_failure(&mut self, statement: &Stmt, guarded: bool) {
        let stands = match statement {
            Stmt::Raise(raise) => {
                self.swallowed == 0
                    && raise
                        .exc
                        .as_deref()
                        .is_some_and(|raised| !raises_a_skip(raised))
            }
            Stmt::Expr(expr) => match expr.value.as_ref() {
                Expr::Call(call) if is_pytest_fail(call, self.imports) => {
                    self.swallowed_failed == 0
                }
                _ => false,
            },
            _ => false,
        };
        if self.caught && stands && !guarded {
            self.unguarded += 1;
        }
    }

    /// Scan an `if` arm: what it sets holds after the `if` only when the
    /// other arm sets it too.
    fn arm(&mut self, statements: &[Stmt], guarded: bool) -> Vec<SetName> {
        let mark = self.set.len();
        self.statements(statements, guarded, false);
        self.set.split_off(mark)
    }

    fn statements(&mut self, statements: &[Stmt], mut guarded: bool, top: bool) {
        let mut left = false;
        for statement in statements {
            // Nothing after a plain `return` or skip runs.
            if !left {
                self.count_failure(statement, guarded);
            }
            left |= exits_quietly(statement);
            match statement {
                Stmt::Assert(_) => self.count(guarded),
                Stmt::Expr(expr) => {
                    if let Expr::Call(call) = expr.value.as_ref()
                        && may_assert(call)
                    {
                        self.count(guarded);
                    }
                }
                Stmt::If(branch) if self.presence => self.branches(branch, guarded),
                Stmt::If(branch) => {
                    let outside = self.outside(&branch.test, &self.set);
                    if outside
                        && top
                        && let Some(exit) = self.exiting_branch(branch)
                    {
                        // The `elif` that exits is the witness, not the
                        // first `if` of its chain (review on #18189).
                        self.note(GUARDED_EXIT, exit);
                        self.branches(branch, true);
                        guarded = true;
                    } else if outside && !self.every_branch_asserts(branch, &self.set) {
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
                // A loop body, a `try` body and a `with` body are the test's
                // setup as much as its top level is: what they set holds
                // after them (review round 1 on #19466).
                Stmt::For(node) => {
                    written_names(&node.target, self.imports, &mut self.set);
                    self.statements(&node.body, guarded, false);
                    self.statements(&node.orelse, guarded, false);
                    if let Some(keys) = literal_dict_loop_env_keys(node) {
                        for key in keys {
                            self.set.push(SetName::Env(Some(key)));
                        }
                    }
                    self.absorb_outside_exit_from_block(&node.body, &mut guarded);
                }
                Stmt::AsyncFor(node) => {
                    written_names(&node.target, self.imports, &mut self.set);
                    self.statements(&node.body, guarded, false);
                    self.statements(&node.orelse, guarded, false);
                    self.absorb_outside_exit_from_block(&node.body, &mut guarded);
                }
                Stmt::While(node) => {
                    self.statements(&node.body, guarded, false);
                    self.statements(&node.orelse, guarded, false);
                    self.absorb_outside_exit_from_block(&node.body, &mut guarded);
                }
                Stmt::With(node) => {
                    self.with_block(&node.items, &node.body, guarded);
                    self.absorb_outside_exit_from_block(&node.body, &mut guarded);
                }
                Stmt::AsyncWith(node) => {
                    self.with_block(&node.items, &node.body, guarded);
                    self.absorb_outside_exit_from_block(&node.body, &mut guarded);
                }
                Stmt::Try(node) => {
                    self.try_block(
                        &node.body,
                        &node.handlers,
                        &node.orelse,
                        &node.finalbody,
                        guarded,
                    );
                    self.absorb_outside_exit_from_block(&node.body, &mut guarded);
                }
                Stmt::TryStar(node) => {
                    self.try_block(
                        &node.body,
                        &node.handlers,
                        &node.orelse,
                        &node.finalbody,
                        guarded,
                    );
                    self.absorb_outside_exit_from_block(&node.body, &mut guarded);
                }
                _ => {}
            }
            record_const_assign(statement, &mut self.consts);
            if is_monkeypatch_undo(statement) {
                self.set.clear();
            } else {
                statement_writes(
                    statement,
                    self.imports,
                    &mut self.set,
                    &self.with_targets,
                    &self.consts,
                );
            }
        }
    }

    /// A `try`: a handler that catches an `AssertionError` and does not
    /// raise swallows the body's assertions, and what a handler sets holds
    /// only inside it.
    fn try_block(
        &mut self,
        body: &[Stmt],
        handlers: &[ast::ExceptHandler],
        orelse: &[Stmt],
        finalbody: &[Stmt],
        guarded: bool,
    ) {
        let swallows = usize::from(handlers_swallow_assertion(handlers));
        let swallows_failed = usize::from(handlers_catch_failed(handlers));
        self.swallowed += swallows;
        self.swallowed_failed += swallows_failed;
        self.statements(body, guarded, false);
        self.swallowed -= swallows;
        self.swallowed_failed -= swallows_failed;
        for handler in handlers {
            let ast::ExceptHandler::ExceptHandler(handler) = handler;
            self.arm(&handler.body, guarded);
        }
        self.statements(orelse, guarded, false);
        self.statements(finalbody, guarded, false);
    }

    /// A `with` block: its items' patches hold inside the body only, and a
    /// body under a swallowing context manager holds no unguarded assertion.
    fn with_block(&mut self, items: &[ast::WithItem], body: &[Stmt], guarded: bool) {
        if items.iter().any(|item| context_asserts(&item.context_expr)) {
            self.count(guarded);
        }
        let swallows = usize::from(
            items
                .iter()
                .any(|item| swallows_failure(&item.context_expr, self.imports)),
        );
        let swallows_failed = usize::from(items.iter().any(|item| {
            suppressed(&item.context_expr, self.imports)
                .is_some_and(|args| args.iter().any(catches_everything))
        }));
        let mark = self.set.len();
        let mut targets = Vec::new();
        for item in items {
            if let Expr::Call(call) = &item.context_expr {
                call_set_names(call, self.imports, &mut self.set, &[], &self.consts);
            }
        }
        let patches = self.set.len() - mark;
        for item in items {
            if let Some(Expr::Name(name)) = item.optional_vars.as_deref() {
                targets.push(name.id.to_string());
            }
            if let Some(target) = item.optional_vars.as_deref() {
                written_names(target, self.imports, &mut self.set);
            }
        }
        let prev_targets = self.with_targets.len();
        self.with_targets.extend(targets);
        self.swallowed += swallows;
        self.swallowed_failed += swallows_failed;
        self.statements(body, guarded, false);
        self.with_targets.truncate(prev_targets);
        self.swallowed -= swallows;
        self.swallowed_failed -= swallows_failed;
        // The items' patches are undone when the block ends; what the body
        // sets (`monkeypatch.setenv`) holds.
        self.set.drain(mark..mark + patches);
    }

    /// What both arms set holds after the `if`. An arm that leaves the test
    /// (`return`, a skip, a `raise`) never reaches the code after it, so the
    /// other arm's writes hold alone (review round 2 on #19466). Two more
    /// writes hold: any write under a condition on what the test supplies,
    /// since one of its rows runs it, and the write that settles the key the
    /// condition asks about (`asked_key`): it fills in a missing key, removes
    /// a present one, or sets one that is not the value asked for.
    fn branches(&mut self, branch: &ast::StmtIf, guarded: bool) {
        let supplied = !self.outside(&branch.test, &self.set);
        let body = self.arm(&branch.body, guarded);
        let orelse = self.arm(&branch.orelse, guarded);
        match (arm_leaves(&branch.body), arm_leaves(&branch.orelse)) {
            (true, true) => {}
            (true, false) => self.set.extend(orelse),
            (false, true) => self.set.extend(body),
            (false, false) if supplied => {
                self.set.extend(body);
                self.set.extend(orelse);
            }
            (false, false) => {
                if let Some(asked) = asked_key(&branch.test, self.imports) {
                    let (unset_stmts, present_stmts) = if asked.unset_in_body {
                        (&branch.body, &branch.orelse)
                    } else {
                        (&branch.orelse, &branch.body)
                    };
                    let key = asked.key.as_str();
                    if arm_establishes_env_key(unset_stmts, key, self.imports)
                        || (asked.missing
                            && present_stmts
                                .iter()
                                .any(|statement| removes_key(statement, key, self.imports)))
                    {
                        self.set.push(SetName::Env(Some(asked.key.clone())));
                    }
                }
                for set in body {
                    if orelse.contains(&set) {
                        self.set.push(set);
                    }
                }
            }
        }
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

    fn note_outside_exit_in_block(&mut self, statements: &[Stmt]) {
        for statement in statements {
            let Stmt::If(branch) = statement else {
                continue;
            };
            if let Some(exit) = self.exiting_branch(branch) {
                self.note(GUARDED_EXIT, exit);
                return;
            }
        }
    }

    fn absorb_outside_exit_from_block(&mut self, statements: &[Stmt], guarded: &mut bool) {
        if block_has_outside_exit(statements, self) {
            *guarded = true;
            self.note_outside_exit_in_block(statements);
        }
    }

    /// Whether the condition names at least one thing and nothing the test
    /// supplies or has set (`set`) by this point. An expression form outside
    /// the plain ones `readable_names` reads is not read.
    fn outside(&self, condition: &Expr, set: &[SetName]) -> bool {
        let mut names = Vec::new();
        if is_settled_version_floor(condition)
            || !readable_names(condition, &mut names)
            || names.is_empty()
        {
            return false;
        }
        let mut reads = Vec::new();
        environment_reads(condition, self.imports, &mut reads);
        if !reads.is_empty() {
            // Environment reads settle first; a local that names a key does
            // not credit `get(KEY)` (#21368).
            return reads.iter().any(|read| !env_read_is_settled(read, set));
        }
        if names
            .iter()
            .any(|name| self.own.contains(name) || self.root_is_set(name, set))
        {
            return false;
        }
        true
    }

    /// A module the test sets is set under every local name that binds it:
    /// `import os as operating_system` makes `monkeypatch.setattr(os, ..)`
    /// set `operating_system` too (review on #18189). Only plain `import M as
    /// A` aliases of the same module count; a `from M import name` binds
    /// something else.
    fn root_is_set(&self, name: &str, set: &[SetName]) -> bool {
        let is_set = |root: &str| {
            set.iter()
                .any(|set| matches!(set, SetName::Root(set) if set == root))
        };
        is_set(name)
            || self.imports.iter().any(|import| {
                import.source_module.is_empty()
                    && import.alias == name
                    && import.alias != import.imported
                    && is_set(&import.imported)
            })
    }

    /// The `if` or `elif` of the chain whose branch directly exits (for a
    /// final `else`, the last `if`), when every condition on the way to that
    /// exit reads only outside names: an exit behind `elif expected is
    /// None:` depends on a test input, so it is not a guard (review on
    /// #18189).
    fn exiting_branch<'b>(&self, branch: &'b ast::StmtIf) -> Option<&'b ast::StmtIf> {
        if !self.outside(&branch.test, &self.set) {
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
    fn every_branch_asserts(&self, branch: &ast::StmtIf, set: &[SetName]) -> bool {
        // Reject a chain with no final `else` before scanning any body, so a
        // nested `if` without `else` costs no scan (review on #18189).
        match branch.orelse.as_slice() {
            [] => false,
            [Stmt::If(next)] => {
                self.every_branch_asserts(next, set) && self.arm_asserts(&branch.body, set)
            }
            other => self.arm_asserts(other, set) && self.arm_asserts(&branch.body, set),
        }
    }

    /// Whether an arm shows an assertion that runs whenever the arm does, as
    /// far as outside facts go (#19466): one nested under another outside
    /// condition counts only when that `if` asserts on every branch too, one
    /// under a swallowing `with` or `except` does not count, and nothing
    /// after a statement that may leave quietly counts. A branch on what the
    /// test supplies, a loop or a `try` is read for presence, as the counting
    /// scan reads it. What the arm sets before a nested `if` is the test's
    /// own there.
    fn arm_asserts(&self, statements: &[Stmt], set: &[SetName]) -> bool {
        let mut set = set.to_vec();
        for statement in statements {
            if may_exit_quietly(statement) {
                return false;
            }
            if self.statement_asserts(statement, &set) {
                return true;
            }
            self.passed_writes(statement, &mut set);
        }
        false
    }

    /// Add what `statement`, nested blocks included, sets for the code after
    /// it, as the counting scan carries it.
    fn passed_writes(&self, statement: &Stmt, set: &mut Vec<SetName>) {
        let mut scan = Scan {
            own: self.own,
            imports: self.imports,
            set: std::mem::take(set),
            with_targets: Vec::new(),
            consts: std::collections::HashMap::new(),
            presence: true,
            swallowed: 0,
            swallowed_failed: 0,
            caught: false,
            guarded: 0,
            unguarded: 0,
            first: None,
        };
        scan.statements(std::slice::from_ref(statement), false, false);
        *set = scan.set;
    }

    /// Whether a block that may not run (a branch on a test input, a loop
    /// body, a handler) asserts when it does. Its `pytest.fail(..)` or `raise
    /// AssertionError` alone checks nothing on the runs that skip it (`except
    /// ImportError: pytest.fail(..)`), so it needs an assertion to show.
    fn block_asserts(&self, statements: &[Stmt], set: &[SetName]) -> bool {
        shows_assertion(statements) && self.arm_asserts(statements, set)
    }

    fn statement_asserts(&self, statement: &Stmt, set: &[SetName]) -> bool {
        match statement {
            Stmt::Assert(_) => true,
            Stmt::Expr(expr) => {
                matches!(expr.value.as_ref(), Expr::Call(call) if may_assert(call) || fails_test(call))
            }
            Stmt::Raise(raise) => raise
                .exc
                .as_deref()
                .and_then(expr_full_name)
                .is_some_and(|name| name.rsplit('.').next() == Some("AssertionError")),
            Stmt::If(node) if self.outside(&node.test, set) => self.every_branch_asserts(node, set),
            Stmt::If(node) => {
                self.block_asserts(&node.body, set) || self.block_asserts(&node.orelse, set)
            }
            Stmt::With(node) => self.with_asserts(&node.items, &node.body, set),
            Stmt::AsyncWith(node) => self.with_asserts(&node.items, &node.body, set),
            Stmt::For(node) => {
                self.block_asserts(&node.body, set) || self.block_asserts(&node.orelse, set)
            }
            Stmt::AsyncFor(node) => {
                self.block_asserts(&node.body, set) || self.block_asserts(&node.orelse, set)
            }
            Stmt::While(node) => {
                self.block_asserts(&node.body, set) || self.block_asserts(&node.orelse, set)
            }
            Stmt::Try(node) => self.try_asserts(
                &node.body,
                &node.handlers,
                &node.orelse,
                &node.finalbody,
                set,
            ),
            Stmt::TryStar(node) => self.try_asserts(
                &node.body,
                &node.handlers,
                &node.orelse,
                &node.finalbody,
                set,
            ),
            _ => false,
        }
    }

    fn try_asserts(
        &self,
        body: &[Stmt],
        handlers: &[ast::ExceptHandler],
        orelse: &[Stmt],
        finalbody: &[Stmt],
        set: &[SetName],
    ) -> bool {
        // A body a handler watches may leave before its `pytest.fail(..)`.
        let body_asserts = if handlers.is_empty() {
            self.arm_asserts(body, set)
        } else {
            !handlers_swallow_assertion(handlers) && self.block_asserts(body, set)
        };
        body_asserts
            || hand_written_raises(body, handlers, orelse)
            || handlers.iter().any(|handler| {
                let ast::ExceptHandler::ExceptHandler(handler) = handler;
                self.block_asserts(&handler.body, set)
            })
            || self.block_asserts(orelse, set)
            || self.arm_asserts(finalbody, set)
    }

    fn with_asserts(&self, items: &[ast::WithItem], body: &[Stmt], set: &[SetName]) -> bool {
        items.iter().any(|item| context_asserts(&item.context_expr))
            || (!items
                .iter()
                .any(|item| swallows_failure(&item.context_expr, self.imports))
                && {
                    let mut set = set.to_vec();
                    for item in items {
                        if let Expr::Call(call) = &item.context_expr {
                            call_set_names(call, self.imports, &mut set, &[], &self.consts);
                        }
                    }
                    // A block that may swallow its failure needs an assertion
                    // to show, not a `pytest.fail(..)` alone.
                    if items.iter().all(|item| cannot_swallow(&item.context_expr)) {
                        self.arm_asserts(body, &set)
                    } else {
                        self.block_asserts(body, &set)
                    }
                })
    }
}

/// What a plain statement writes outside the test's own names: a call's
/// targets (`monkeypatch.setenv(..)`, `x = mock.patch.dict(..)`) and an
/// attribute or item target (`sys.platform = ..`, `del os.environ["K"]`).
/// A compound statement's own writes are added by the scan that enters it.
fn env_read_is_settled(read: &Option<String>, set: &[SetName]) -> bool {
    set.iter().any(|set| match (set, read) {
        (SetName::Env(None), _) => true,
        (SetName::Env(Some(set)), Some(read)) => set == read,
        (SetName::Env(Some(_)), None) => false,
        (SetName::Root(_), _) | (SetName::Attr { .. }, _) => false,
    })
}

/// Keys a `for key, _ in {"K": ..}.items(): monkeypatch.setenv(key, ..)` loop
/// establishes.
fn literal_dict_loop_env_keys(node: &ast::StmtFor) -> Option<Vec<String>> {
    let Expr::Call(call) = node.iter.as_ref() else {
        return None;
    };
    let Expr::Attribute(attribute) = call.func.as_ref() else {
        return None;
    };
    if attribute.attr.as_str() != "items" {
        return None;
    }
    let Expr::Dict(dict) = attribute.value.as_ref() else {
        return None;
    };
    let key_name = match node.target.as_ref() {
        Expr::Tuple(tuple) => match tuple.elts.first()? {
            Expr::Name(name) => name.id.as_str(),
            _ => return None,
        },
        Expr::Name(name) => name.id.as_str(),
        _ => return None,
    };
    let Stmt::Expr(expr) = node.body.first()? else {
        return None;
    };
    let Expr::Call(setenv) = expr.value.as_ref() else {
        return None;
    };
    let Expr::Attribute(method) = setenv.func.as_ref() else {
        return None;
    };
    if method.attr.as_str() != "setenv" {
        return None;
    }
    let Expr::Name(arg) = setenv.args.first()? else {
        return None;
    };
    if arg.id.as_str() != key_name {
        return None;
    }
    let mut keys = Vec::new();
    for key in &dict.keys {
        keys.push(key.as_ref().and_then(literal_text)?);
    }
    Some(keys)
}

fn record_const_assign(statement: &Stmt, consts: &mut std::collections::HashMap<String, String>) {
    let Stmt::Assign(assign) = statement else {
        return;
    };
    let [target] = assign.targets.as_slice() else {
        return;
    };
    let Expr::Name(name) = target else {
        return;
    };
    if let Some(text) = literal_text(&assign.value) {
        consts.insert(name.id.to_string(), text);
    } else {
        consts.remove(name.id.as_str());
    }
}

fn env_key_from_expr(
    expr: &Expr,
    consts: &std::collections::HashMap<String, String>,
) -> Option<String> {
    literal_text(expr).or_else(|| {
        let Expr::Name(name) = expr else {
            return None;
        };
        consts.get(name.id.as_str()).cloned()
    })
}

fn statement_writes(
    statement: &Stmt,
    imports: &[super::PythonImport],
    out: &mut Vec<SetName>,
    with_targets: &[String],
    consts: &std::collections::HashMap<String, String>,
) {
    match statement {
        Stmt::Expr(expr) => {
            if let Expr::Call(call) = expr.value.as_ref() {
                call_set_names(call, imports, out, with_targets, consts);
            }
        }
        Stmt::Assign(assign) => {
            if let Expr::Call(call) = assign.value.as_ref() {
                call_set_names(call, imports, out, with_targets, consts);
            }
            for target in &assign.targets {
                written_names(target, imports, out);
            }
        }
        Stmt::AugAssign(assign) => written_names(&assign.target, imports, out),
        Stmt::AnnAssign(assign) => written_names(&assign.target, imports, out),
        Stmt::Delete(delete) => {
            for target in &delete.targets {
                written_names(target, imports, out);
            }
        }
        _ => {}
    }
}

/// Whether an arm always leaves the test: a `return`, a skip, a `raise`, a
/// `pytest.fail`, or a lone nested `if` whose every arm leaves (review round
/// 3 on #19466).
fn arm_leaves(statements: &[Stmt]) -> bool {
    statements.iter().any(|statement| match statement {
        Stmt::Raise(_) => true,
        Stmt::Expr(expr) => {
            exits_quietly(statement)
                || matches!(expr.value.as_ref(), Expr::Call(call) if fails_test(call))
        }
        Stmt::If(node) => arm_leaves(&node.body) && arm_leaves(&node.orelse),
        _ => exits_quietly(statement),
    })
}

/// Whether a statement leaves the test quietly or holds one that may:
/// `return`, a skip, or an `if`, loop, `with` or `try` with one inside that
/// is not preceded by an assertion in its own block. An assertion after it
/// is not certain to run (review rounds 1 and 2 on #19466).
fn may_exit_quietly(statement: &Stmt) -> bool {
    let any = |statements: &[Stmt]| block_may_exit_quietly(statements);
    if exits_quietly(statement) {
        return true;
    }
    match statement {
        Stmt::If(node) => any(&node.body) || any(&node.orelse),
        Stmt::For(node) => any(&node.body) || any(&node.orelse),
        Stmt::AsyncFor(node) => any(&node.body) || any(&node.orelse),
        Stmt::While(node) => any(&node.body) || any(&node.orelse),
        Stmt::With(node) => any(&node.body),
        Stmt::AsyncWith(node) => any(&node.body),
        Stmt::Try(node) => {
            any(&node.body)
                || any(&node.orelse)
                || any(&node.finalbody)
                || node.handlers.iter().any(|handler| {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    any(&handler.body)
                })
        }
        Stmt::TryStar(node) => {
            any(&node.body)
                || any(&node.orelse)
                || any(&node.finalbody)
                || node.handlers.iter().any(|handler| {
                    let ast::ExceptHandler::ExceptHandler(handler) = handler;
                    any(&handler.body)
                })
        }
        _ => false,
    }
}

/// Whether a block may leave quietly before it asserts: an assertion first
/// (`assert ..; return`) has already checked something on that path.
fn block_may_exit_quietly(statements: &[Stmt]) -> bool {
    for statement in statements {
        if asserts_here(statement) {
            return false;
        }
        if may_exit_quietly(statement) {
            return true;
        }
    }
    false
}

/// A plain statement that certainly asserts or fails the test where it
/// stands. A helper call does not count here, as in `asserts_directly`: `if
/// mode: cleanup(); return` may leave without checking anything (review
/// round 3 on #19466).
fn asserts_here(statement: &Stmt) -> bool {
    match statement {
        Stmt::Assert(_) => true,
        Stmt::Expr(expr) => {
            matches!(expr.value.as_ref(), Expr::Call(call) if is_known_assert_call(call) || fails_test(call))
        }
        Stmt::Raise(raise) => raise
            .exc
            .as_deref()
            .and_then(expr_full_name)
            .is_some_and(|name| name.rsplit('.').next() == Some("AssertionError")),
        Stmt::With(node) => node
            .items
            .iter()
            .any(|item| context_asserts(&item.context_expr)),
        Stmt::AsyncWith(node) => node
            .items
            .iter()
            .any(|item| context_asserts(&item.context_expr)),
        _ => false,
    }
}

/// `pytest.fail(..)` or `self.fail(..)`: the call fails the test.
fn fails_test(call: &ast::ExprCall) -> bool {
    expr_full_name(call.func.as_ref())
        .is_some_and(|name| matches!(name.as_str(), "pytest.fail" | "self.fail"))
}

/// Whether the first `except` that catches an `AssertionError` (bare,
/// `AssertionError`, `Exception`, `BaseException`, or a tuple holding one; a
/// later one never sees it) does nothing but
/// pass, return, skip, print or warn: the assertions of its `try` body cannot fail
/// the test. A handler that does anything else (`raise`, `tools.fail(..)`,
/// `error = caught`, `continue`) may fail it now or later, so it keeps the
/// earlier reading (#19466).
fn handlers_swallow_assertion(handlers: &[ast::ExceptHandler]) -> bool {
    let catches = |expr: &Expr| {
        expr_full_name(expr).is_some_and(|name| {
            matches!(
                name.rsplit('.').next(),
                Some("AssertionError" | "Exception" | "BaseException")
            )
        })
    };
    handlers
        .iter()
        .map(|handler| {
            let ast::ExceptHandler::ExceptHandler(handler) = handler;
            handler
        })
        .find(|handler| match handler.type_.as_deref() {
            None => true,
            Some(Expr::Tuple(tuple)) => tuple.elts.iter().any(catches),
            Some(other) => catches(other),
        })
        .is_some_and(|handler| handler.body.iter().all(does_nothing))
}

/// `pytest.raises` written by hand in an `if` arm: `try: limit(0)` / `except Exception:
/// pass` / `else: pytest.fail(..)`, or the failure as the `try` body's last
/// step. The handlers do not watch the `else`, and `except Exception` does not
/// catch the `Failed` that `pytest.fail` raises, so the failure stands. The
/// body must call something that may be the code under test.
fn hand_written_raises(body: &[Stmt], handlers: &[ast::ExceptHandler], orelse: &[Stmt]) -> bool {
    (reaches_failure(orelse, false)
        || (!handlers_catch_failed(handlers) && reaches_failure(body, true)))
        && shows_assertion(body)
}

/// Whether a handler catches the `Failed` of `pytest.fail`.
fn handlers_catch_failed(handlers: &[ast::ExceptHandler]) -> bool {
    handlers.iter().any(|handler| {
        let ast::ExceptHandler::ExceptHandler(handler) = handler;
        match handler.type_.as_deref() {
            None => true,
            Some(Expr::Tuple(tuple)) => tuple.elts.iter().any(catches_everything),
            Some(other) => catches_everything(other),
        }
    })
}

/// `raise SkipTest(..)`, `Skip`, `raise pytest.skip.Exception(..)` or `raise
/// pytest.skip(..)`: the raise leaves the test without failing it (#21368).
fn raises_a_skip(raised: &Expr) -> bool {
    if let Expr::Name(name) = raised
        && name.id.as_str() == "Skip"
    {
        return true;
    }
    expr_full_name(raised).is_some_and(|name| {
        name.rsplit('.').next() == Some("SkipTest")
            || name.starts_with("pytest.skip")
            || name.starts_with("pytest.xfail")
    })
}

/// `pytest.fail(..)`, through `import pytest as pt` or `from pytest import
/// fail` too.
fn is_pytest_fail(call: &ast::ExprCall, imports: &[super::PythonImport]) -> bool {
    expr_full_name(call.func.as_ref()).is_some_and(|name| {
        name == "pytest.fail"
            || imports
                .iter()
                .any(|import| match import.source_module.as_str() {
                    "" => {
                        import.imported == "pytest"
                            && name.strip_suffix(".fail") == Some(import.alias.as_str())
                    }
                    "pytest" => import.imported == "fail" && import.alias == name,
                    _ => false,
                })
    })
}

fn catches_everything(expr: &Expr) -> bool {
    expr_full_name(expr).is_none_or(|name| name.rsplit('.').next() == Some("BaseException"))
}

/// Whether a plain statement of the block fails the test before one that may
/// leave; `pytest_only` counts `pytest.fail(..)` alone, since `self.fail(..)`
/// and `raise AssertionError` raise an `AssertionError`.
fn reaches_failure(statements: &[Stmt], pytest_only: bool) -> bool {
    statements
        .iter()
        .take_while(|statement| !may_exit_quietly(statement))
        .any(|statement| match statement {
            Stmt::Expr(expr) => matches!(expr.value.as_ref(), Expr::Call(call)
                if fails_test(call)
                    && (!pytest_only
                        || expr_full_name(call.func.as_ref()).as_deref() == Some("pytest.fail"))),
            Stmt::Raise(_) => !pytest_only && asserts_here(statement),
            _ => false,
        })
}

/// A statement after which the test still passes: `pass`, a bare constant,
/// a quiet exit, `print(..)` or `warnings.warn(..)`.
fn does_nothing(statement: &Stmt) -> bool {
    match statement {
        Stmt::Pass(_) => true,
        Stmt::Expr(expr) => match expr.value.as_ref() {
            Expr::Constant(_) => true,
            Expr::Call(call) => {
                is_exit_call(call)
                    || expr_full_name(call.func.as_ref())
                        .is_some_and(|name| matches!(name.as_str(), "print" | "warnings.warn"))
            }
            _ => false,
        },
        _ => exits_quietly(statement),
    }
}

/// A bare call that is an assertion or may hold one: `self.assertEqual(...)`,
/// `mock.assert_called_once()`, `np.testing.assert_allclose(...)`, a helper
/// called by bare name or on `self`. `print(..)` checks nothing.
fn may_assert(call: &ast::ExprCall) -> bool {
    if is_exit_call(call) {
        return false;
    }
    match call.func.as_ref() {
        Expr::Name(name) => name.id.as_str() != "print",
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

/// `contextlib.suppress(..)`, a bare `suppress(..)`, or a name a `from
/// contextlib import suppress as quiet` binds, given `AssertionError`,
/// `Exception`, `BaseException` or an argument that is not a plain name: a
/// context manager that swallows a failed assertion in its block (#19466).
/// `suppress(ValueError)` lets it through (review round 2), and a variable
/// that holds the exceptions (`suppress(ERRORS)`) is read the same way.
fn swallows_failure(context: &Expr, imports: &[super::PythonImport]) -> bool {
    let covers_assertion = |arg: &Expr| {
        expr_full_name(arg).is_none_or(|name| {
            matches!(
                name.rsplit('.').next(),
                Some("AssertionError" | "Exception" | "BaseException")
            )
        })
    };
    suppressed(context, imports).is_some_and(|args| args.iter().any(covers_assertion))
}

/// The arguments of a `contextlib.suppress(..)` call, None for any other.
fn suppressed<'a>(context: &'a Expr, imports: &[super::PythonImport]) -> Option<&'a [Expr]> {
    let Expr::Call(call) = context else {
        return None;
    };
    let is_suppress = expr_full_name(call.func.as_ref()).is_some_and(|name| {
        matches!(name.as_str(), "contextlib.suppress" | "suppress")
            || imports.iter().any(|import| {
                import.alias == name
                    && import.imported == "suppress"
                    && import.source_module == "contextlib"
            })
    });
    is_suppress.then_some(call.args.as_slice())
}

/// A context manager known to let a failure in its block propagate: `open`
/// and `.open(..)`, the `mock.patch` family, `tempfile` handles,
/// `warnings.catch_warnings`, pytest's `monkeypatch.context`,
/// `caplog.at_level` and `capsys.disabled`, `freeze_time` and `self.subTest` (which records the
/// failure and fails the test). Any other one, `contextlib.suppress(
/// AssertionError)` or a project's own, may swallow it, so an assertion in
/// its block is not certain to fail the test (#19466).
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
                | "monkeypatch.context"
                | "MonkeyPatch.context"
                | "pytest.MonkeyPatch.context"
                | "self.subTest"
                | "tempfile.TemporaryDirectory"
                | "tempfile.NamedTemporaryFile"
                | "tempfile.TemporaryFile"
                | "tempfile.SpooledTemporaryFile"
        ) || matches!(
            name.rsplit('.').next(),
            Some("open" | "at_level" | "disabled" | "subTest" | "freeze_time")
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
            "pytest.skip"
                | "pytest.xfail"
                | "skip"
                | "xfail"
                | "self.skipTest"
                | "pt.skip"
                | "pt.xfail"
        ) || name.starts_with("pytest.skip.")
            || name.starts_with("pt.skip.")
    })
}

/// Whether a statement leaves the test without failing it: `return`, a skip
/// or xfail call, or `raise SkipTest(...)`.
fn exits_quietly(statement: &Stmt) -> bool {
    match statement {
        Stmt::Return(_) => true,
        Stmt::Expr(expr) => matches!(expr.value.as_ref(), Expr::Call(call) if is_exit_call(call)),
        Stmt::Raise(raise) => raise.exc.as_deref().is_some_and(raises_a_skip),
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

/// What one call sets: a mutating method's receiver (`config.update(..)`
/// sets `config`), what a `monkeypatch` method or a `mock.patch` family call
/// names in its arguments (`setattr(sys, ..)` sets `sys`), and the
/// environment keys a call on `os.environ` names: `setenv`/`delenv`,
/// `os.environ.pop("K")`, `.update({"K": ..})`, `monkeypatch.setitem(
/// os.environ, "K", ..)` and `patch.dict(os.environ, {"K": ..})` set only `K`
/// (#19466). Reading calls such as `print(sys.platform)` set nothing, so a
/// real guard stays a guard.
fn record_setattr_write(call: &ast::ExprCall, out: &mut Vec<SetName>) {
    let attr = |index: usize| call.args.get(index).and_then(literal_text);
    if call.args.len() == 2 {
        if let Some(target) = call.args.first().and_then(literal_text)
            && let Some((root, name)) = target.split_once('.')
        {
            push_sys_or_root_attr(out, root, name);
            return;
        }
        if let Some(root) = call.args.first().and_then(literal_text) {
            out.push(SetName::Root(root.to_string()));
        }
        return;
    }
    let module = call.args.first();
    let Some(attribute) = attr(1) else {
        if let Some(first) = module {
            root_name(first, out);
        }
        return;
    };
    if let Some(Expr::Name(name)) = module {
        if name.id.as_str() == "sys" {
            push_sys_or_root_attr(out, "sys", &attribute);
        } else {
            out.push(SetName::Root(name.id.to_string()));
        }
        return;
    }
    if let Some(module) = module.and_then(literal_text) {
        push_sys_or_root_attr(out, &module, &attribute);
    } else if let Some(first) = module {
        root_name(first, out);
    }
}

fn push_sys_or_root_attr(out: &mut Vec<SetName>, root: &str, attr: &str) {
    if root == "sys" {
        if attr == "platform" {
            out.push(SetName::Root("sys".to_string()));
        } else {
            out.push(SetName::Attr {
                root: "sys".to_string(),
                attr: attr.to_string(),
            });
        }
    } else {
        out.push(SetName::Root(root.to_string()));
    }
}

fn call_on_with_target(call: &ast::ExprCall, with_targets: &[String]) -> bool {
    let Expr::Attribute(attribute) = call.func.as_ref() else {
        return false;
    };
    let Expr::Name(name) = attribute.value.as_ref() else {
        return false;
    };
    with_targets.iter().any(|target| target == name.id.as_str())
}

fn call_set_names(
    call: &ast::ExprCall,
    imports: &[super::PythonImport],
    out: &mut Vec<SetName>,
    with_targets: &[String],
    consts: &std::collections::HashMap<String, String>,
) {
    if call_on_with_target(call, with_targets) {
        return;
    }
    let Some(full) = expr_full_name(&call.func) else {
        return;
    };
    let method = full.rsplit('.').next().unwrap_or(full.as_str());
    if let Expr::Attribute(attribute) = call.func.as_ref()
        && MUTATING_METHODS.contains(&method)
    {
        if is_os_environ(&attribute.value, imports) {
            match method {
                "pop" | "setdefault" | "__setitem__" | "__delitem__" => {
                    out.push(SetName::Env(call.args.first().and_then(literal_text)))
                }
                "update" => mapping_keys(call.args.first(), &call.keywords, out),
                _ => out.push(SetName::Env(None)),
            }
        } else {
            root_name(&attribute.value, out);
        }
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
        if let Some(key) = key.and_then(|expr| env_key_from_expr(expr, consts)) {
            out.push(SetName::Env(Some(key)));
        }
        return;
    }
    let names_environ = |arg: &Expr| {
        is_os_environ(arg, imports) || literal_text(arg).as_deref() == Some("os.environ")
    };
    if let Some(first) = call.args.first()
        && names_environ(first)
    {
        match method {
            "setitem" | "delitem" => {
                if let Some(arg) = call.args.get(1)
                    && let Some(key) = env_key_from_expr(arg, consts)
                {
                    out.push(SetName::Env(Some(key)));
                }
            }
            // `patch.dict(os.environ, {..}, clear=True)` empties the rest.
            "dict"
                if !call.keywords.iter().any(|keyword| {
                    keyword.arg.as_deref() == Some("clear") && !is_false(&keyword.value)
                }) =>
            {
                // `values` is the mapping's own parameter name, not a key.
                let (values, keys): (Vec<_>, Vec<_>) = call
                    .keywords
                    .iter()
                    .filter(|keyword| keyword.arg.as_deref() != Some("clear"))
                    .cloned()
                    .partition(|keyword| keyword.arg.as_deref() == Some("values"));
                let mapping = call
                    .args
                    .get(1)
                    .or_else(|| values.first().map(|keyword| &keyword.value));
                mapping_keys(mapping, &keys, out);
                if mapping.is_none() && keys.is_empty() {
                    out.push(SetName::Env(None));
                }
            }
            _ => out.push(SetName::Env(None)),
        }
        return;
    }
    if monkeypatch && method == "setattr" {
        record_setattr_write(call, out);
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

fn arm_establishes_env_key(
    statements: &[Stmt],
    key: &str,
    imports: &[super::PythonImport],
) -> bool {
    for statement in statements {
        if let Stmt::Assign(assign) = statement {
            for target in &assign.targets {
                if matches!(target, Expr::Subscript(subscript)
                    if is_os_environ(&subscript.value, imports)
                        && literal_text(&subscript.slice).as_deref() == Some(key))
                {
                    return true;
                }
            }
        }
        let Stmt::Expr(expr) = statement else {
            continue;
        };
        let Expr::Call(call) = expr.value.as_ref() else {
            continue;
        };
        let Expr::Attribute(attribute) = call.func.as_ref() else {
            continue;
        };
        if matches!(attribute.attr.as_str(), "setenv") {
            let literal = call.args.first().or_else(|| {
                call.keywords
                    .iter()
                    .find(|keyword| keyword.arg.as_deref() == Some("name"))
                    .map(|keyword| &keyword.value)
            });
            if literal.and_then(literal_text).as_deref() == Some(key) {
                return true;
            }
        }
        if matches!(attribute.attr.as_str(), "setitem")
            && call
                .args
                .first()
                .is_some_and(|mapping| is_os_environ(mapping, imports))
            && call.args.get(1).and_then(literal_text).as_deref() == Some(key)
        {
            return true;
        }
    }
    false
}

/// The environment keys a mapping argument and keywords name: each literal
/// key of a `{..}` literal and each named keyword; anything else (a
/// variable, `**extra`, a computed key) may name any key.
fn mapping_keys(mapping: Option<&Expr>, keywords: &[ast::Keyword], out: &mut Vec<SetName>) {
    match mapping {
        None => {}
        Some(Expr::Dict(dict)) => {
            for key in &dict.keys {
                out.push(SetName::Env(key.as_ref().and_then(literal_text)));
            }
        }
        Some(_) => out.push(SetName::Env(None)),
    }
    for keyword in keywords {
        out.push(SetName::Env(
            keyword.arg.as_ref().map(|arg| arg.to_string()),
        ));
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
        Expr::Subscript(subscript)
            if is_os_environ(&subscript.value, imports)
                || is_environ_on_os_name(&subscript.value) =>
        {
            if let Some(key) = literal_text(&subscript.slice) {
                out.push(SetName::Env(Some(key)));
            }
        }
        Expr::Attribute(attribute)
            if matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "sys")
                && attribute.attr.as_str() == "argv" =>
        {
            out.push(SetName::Attr {
                root: "sys".to_string(),
                attr: "argv".to_string(),
            });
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
        Expr::BinOp(binary)
            if matches!(binary.op, ast::Operator::Add)
                && matches!(
                    binary.left.as_ref(),
                    Expr::Constant(ast::ExprConstant {
                        value: ast::Constant::Str(_),
                        ..
                    })
                )
                && matches!(
                    binary.right.as_ref(),
                    Expr::Constant(ast::ExprConstant {
                        value: ast::Constant::Str(_),
                        ..
                    })
                ) =>
        {
            let mut merged = literal_text(&binary.left)?;
            merged.push_str(&literal_text(&binary.right)?);
            Some(merged)
        }
        _ => None,
    }
}

fn is_false(expr: &Expr) -> bool {
    matches!(expr, Expr::Constant(constant) if matches!(constant.value, ast::Constant::Bool(false)))
}

/// Whether `expr` is `os.environ`, read through a name a plain `import os`
/// (or `import os as alias`) binds, or a name `from os import environ` binds,
/// and that no other import rebinds.
fn is_environ_on_os_name(expr: &Expr) -> bool {
    matches!(expr, Expr::Attribute(attribute)
        if attribute.attr.as_str() == "environ"
            && matches!(attribute.value.as_ref(), Expr::Name(name) if name.id.as_str() == "os"))
}

fn is_os_environ(expr: &Expr, imports: &[super::PythonImport]) -> bool {
    is_environ_on_os_name(expr)
        || matches!(expr, Expr::Attribute(attribute)
            if attribute.attr.as_str() == "environ" && is_os_module(&attribute.value, imports))
        || is_bound_only_by(expr, imports, |import| {
            import.source_module == "os" && import.imported == "environ"
        })
}

fn is_os_module(expr: &Expr, imports: &[super::PythonImport]) -> bool {
    is_bound_only_by(expr, imports, |import| {
        import.source_module.is_empty() && import.imported == "os"
    })
}

/// Whether `expr` is a name that imports bind, all of them as `accepts` asks.
fn is_bound_only_by(
    expr: &Expr,
    imports: &[super::PythonImport],
    accepts: fn(&super::PythonImport) -> bool,
) -> bool {
    let Expr::Name(name) = expr else {
        return false;
    };
    let mut bindings = imports
        .iter()
        .filter(|import| import.alias == name.id.as_str())
        .peekable();
    bindings.peek().is_some() && bindings.all(accepts)
}

/// Whether `name` may stand for `os` or its `environ`, bound in a way
/// `is_os_module` does not follow (`import os.path`, a second import).
fn may_be_os(name: &str, imports: &[super::PythonImport]) -> bool {
    name == "os"
        || imports.iter().any(|import| {
            import.alias == name
                && match import.source_module.as_str() {
                    "" => import.imported == "os",
                    "os" => import.imported == "environ",
                    _ => false,
                }
        })
}

/// The keys `path.expanduser("~")` (`HOME`, `USERPROFILE` on Windows) and
/// `expandvars` (any) read, through any name (`from os import path`, `import
/// os.path as osp`).
fn expanded_keys(call: &ast::ExprCall) -> Option<Vec<Option<String>>> {
    let Expr::Attribute(attribute) = call.func.as_ref() else {
        return None;
    };
    match attribute.attr.as_str() {
        "expanduser" => Some(vec![Some("HOME".to_string())]),
        "expandvars" => Some(vec![None]),
        _ => None,
    }
}

/// The key of `os.environ.get("K")`, `os.getenv("K")` or `os.environ["K"]`,
/// with None for one that is not a literal; None when `expr` is no such read.
fn keyed_read(expr: &Expr, imports: &[super::PythonImport]) -> Option<Option<String>> {
    match expr {
        Expr::Call(call) => {
            let Expr::Attribute(attribute) = call.func.as_ref() else {
                return None;
            };
            let reads = match attribute.attr.as_str() {
                "get" => is_os_environ(&attribute.value, imports),
                "getenv" => is_os_module(&attribute.value, imports),
                _ => false,
            };
            reads.then(|| call.args.first().and_then(literal_text))
        }
        Expr::Subscript(subscript) if is_os_environ(&subscript.value, imports) => {
            Some(literal_text(&subscript.slice))
        }
        _ => None,
    }
}

/// What a condition asks about one environment key.
struct AskedKey {
    key: String,
    /// Whether the `if` body, not the `else`, runs when the key is unset.
    unset_in_body: bool,
    /// Whether the other arm runs for every value of the key. `!= "1"` sends
    /// the other values to the unset arm too, so a removal there settles
    /// nothing.
    missing: bool,
}

/// The key a condition asks about: `"K" not in os.environ`, `not
/// os.environ.get("K")`, `os.getenv("K") is None`, `os.environ.get("K", "")
/// == ""` and `os.environ.get("K") != "1"` run the body when `K` is unset,
/// their opposites the `else`. The default of the read is what an unset key
/// compares as; in a truth test one that is not falsy (`os.environ.get("K",
/// "1")`) sends an unset key the other way, so it is not read, and neither is
/// a default that is not a literal.
fn asked_key(condition: &Expr, imports: &[super::PythonImport]) -> Option<AskedKey> {
    let asked = |key, unset_in_body, missing| {
        Some(AskedKey {
            key,
            unset_in_body,
            missing,
        })
    };
    match condition {
        Expr::UnaryOp(unary) if matches!(unary.op, ast::UnaryOp::Not) => {
            asked_key(&unary.operand, imports).map(|asked| AskedKey {
                unset_in_body: !asked.unset_in_body,
                ..asked
            })
        }
        Expr::Compare(compare) => {
            let ([op], [right]) = (compare.ops.as_slice(), compare.comparators.as_slice()) else {
                return None;
            };
            if matches!(op, ast::CmpOp::In | ast::CmpOp::NotIn) {
                return is_os_environ(right, imports)
                    .then(|| literal_text(&compare.left))
                    .flatten()
                    .and_then(|key| asked(key, matches!(op, ast::CmpOp::NotIn), true));
            }
            let equal = match op {
                ast::CmpOp::Eq | ast::CmpOp::Is => true,
                ast::CmpOp::NotEq | ast::CmpOp::IsNot => false,
                _ => return None,
            };
            let key = keyed_read(&compare.left, imports)??;
            let default = read_default(&compare.left);
            if matches!(right, Expr::Constant(constant) if constant.value.is_none()) {
                return match default {
                    UnsetReads::None => asked(key, equal, true),
                    _ => None,
                };
            }
            let value = literal_text(right)?;
            match default {
                // An unset key reads as the value asked for.
                UnsetReads::Text(text) if text == value => asked(key, equal, value.is_empty()),
                UnsetReads::Unknown => None,
                _ => asked(key, !equal, false),
            }
        }
        _ => match read_default(condition) {
            UnsetReads::Truthy | UnsetReads::Unknown => None,
            UnsetReads::Text(text) if !text.is_empty() => None,
            _ => asked(keyed_read(condition, imports)??, false, true),
        },
    }
}

/// What a keyed environment read gives for an unset key.
enum UnsetReads {
    /// `None`, or an error (`os.environ["K"]`).
    None,
    Text(String),
    /// `False` or `0`.
    Falsy,
    /// Another literal, no string.
    Truthy,
    /// A default that is not a literal.
    Unknown,
}

fn read_default(read: &Expr) -> UnsetReads {
    let Expr::Call(call) = read else {
        return UnsetReads::None;
    };
    let default = call
        .args
        .get(1)
        .or_else(|| call.keywords.first().map(|keyword| &keyword.value));
    match default {
        None => UnsetReads::None,
        Some(Expr::Constant(constant)) => match &constant.value {
            ast::Constant::None => UnsetReads::None,
            ast::Constant::Str(text) => UnsetReads::Text(text.to_string()),
            ast::Constant::Bool(false) => UnsetReads::Falsy,
            ast::Constant::Int(value) if value.to_string() == "0" => UnsetReads::Falsy,
            _ => UnsetReads::Truthy,
        },
        Some(_) => UnsetReads::Unknown,
    }
}

/// Whether a plain statement removes the environment key: `del
/// os.environ["K"]`, `saved = os.environ.pop("K")`, `monkeypatch.delenv("K")`
/// or `monkeypatch.delitem(os.environ, "K")`.
fn removes_key(statement: &Stmt, key: &str, imports: &[super::PythonImport]) -> bool {
    let value = match statement {
        Stmt::Delete(delete) => {
            return delete.targets.iter().any(|target| {
                matches!(target, Expr::Subscript(subscript)
                    if is_os_environ(&subscript.value, imports)
                        && literal_text(&subscript.slice).as_deref() == Some(key))
            });
        }
        Stmt::Expr(expr) => &expr.value,
        Stmt::Assign(assign) => &assign.value,
        _ => return false,
    };
    let Expr::Call(call) = value.as_ref() else {
        return false;
    };
    let Expr::Attribute(attribute) = call.func.as_ref() else {
        return false;
    };
    let first = call.args.first();
    let removed = match attribute.attr.as_str() {
        "pop" if is_os_environ(&attribute.value, imports) => first,
        "delenv" => first.or_else(|| {
            call.keywords
                .iter()
                .find(|keyword| keyword.arg.as_deref() == Some("name"))
                .map(|keyword| &keyword.value)
        }),
        "delitem" if first.is_some_and(|mapping| is_os_environ(mapping, imports)) => {
            call.args.get(1)
        }
        _ => None,
    };
    removed.and_then(literal_text).as_deref() == Some(key)
}

/// The environment keys a condition reads: `os.environ.get("K")`,
/// `os.getenv("K")`, `os.environ["K"]` and `"K" in os.environ` give `K`; any
/// other use of `os` but `os.name`, and `expandvars`, give None, a key the reader cannot name.
fn environment_reads(expr: &Expr, imports: &[super::PythonImport], out: &mut Vec<Option<String>>) {
    match expr {
        _ if is_os_environ(expr, imports) => out.push(None),
        Expr::Name(name) if may_be_os(name.id.as_str(), imports) => out.push(None),
        Expr::Attribute(attribute)
            if attribute.attr.as_str() == "name" && is_os_module(&attribute.value, imports) => {}
        Expr::Call(call) => {
            match keyed_read(expr, imports) {
                Some(key) => out.push(key),
                None => match expanded_keys(call) {
                    Some(keys) => out.extend(keys),
                    None => environment_reads(&call.func, imports, out),
                },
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
            if matches!(compare.ops.as_slice(), [ast::CmpOp::In | ast::CmpOp::NotIn]) =>
        {
            if let [environ] = compare.comparators.as_slice()
                && is_os_environ(environ, imports)
            {
                out.push(literal_text(&compare.left));
                environment_reads(&compare.left, imports, out);
            } else if let [Expr::Call(call)] = compare.comparators.as_slice()
                && is_environ_keys_call(call, imports)
            {
                out.push(literal_text(&compare.left));
            } else {
                environment_reads(&compare.left, imports, out);
                for comparator in &compare.comparators {
                    environment_reads(comparator, imports, out);
                }
            }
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

fn is_environ_keys_call(call: &ast::ExprCall, imports: &[super::PythonImport]) -> bool {
    let Expr::Attribute(attribute) = call.func.as_ref() else {
        return false;
    };
    attribute.attr.as_str() == "keys" && is_os_environ(&attribute.value, imports)
}

fn shows_assertion(statements: &[Stmt]) -> bool {
    let mut scan = Scan {
        own: &[],
        imports: &[],
        set: Vec::new(),
        with_targets: Vec::new(),
        consts: std::collections::HashMap::new(),
        presence: true,
        swallowed: 0,
        swallowed_failed: 0,
        caught: false,
        guarded: 0,
        unguarded: 0,
        first: None,
    };
    scan.statements(statements, false, false);
    scan.guarded + scan.unguarded > 0
}

fn branch_has_outside_exit(branch: &ast::StmtIf, scan: &Scan<'_>) -> bool {
    if !scan.outside(&branch.test, &scan.set) {
        return false;
    }
    if exits_without_asserting(&branch.body) {
        return true;
    }
    match branch.orelse.as_slice() {
        [Stmt::If(next)] => branch_has_outside_exit(next, scan),
        other => exits_without_asserting(other),
    }
}

fn block_has_outside_exit(statements: &[Stmt], scan: &Scan<'_>) -> bool {
    statements.iter().any(
        |statement| matches!(statement, Stmt::If(branch) if branch_has_outside_exit(branch, scan)),
    )
}

fn is_monkeypatch_undo(statement: &Stmt) -> bool {
    let Stmt::Expr(expr) = statement else {
        return false;
    };
    let Expr::Call(call) = expr.value.as_ref() else {
        return false;
    };
    expr_full_name(call.func.as_ref()).is_some_and(|name| {
        matches!(
            name.as_str(),
            "monkeypatch.undo" | "MonkeyPatch.undo" | "pytest.MonkeyPatch.undo"
        )
    })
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
