//! Bounded execution context for owner-return pins, not a Rust resolver.
//!
//! Oracle extraction intentionally retains deferred assertions. This query
//! admits only uniquely identified assertions on ordinary statement paths,
//! optionally through one syntactically bound, directly invoked closure.
//! A test may also borrow the `assert_eq!` or `assert!` of one test-local check
//! helper it calls eagerly (#6482, #7788); see [`local_helper_assertions`].

mod always_failing;
mod fallible_check;
mod imported_test;
mod literal_json;
mod literal_range;
mod panic_guard;
pub(crate) use literal_range::{
    LiteralRangeInputs, literal_range_inputs_at, names_bound_in_literal_range_loops,
};
mod local_runner;
mod never_runs;
mod scan_memo;
use literal_json::{
    crate_namespace_rebound, json_namespace_rebound, literal_json_import_visible_among,
    literal_json_tokens, literal_json_tree, literal_json_uses,
};
mod macro_exit;
mod ready_task;
mod slice_table;
mod table_rows;
pub(crate) use fallible_check::{decimal_u8, literal_check_syntax, literal_owner_syntax};
pub(crate) use panic_guard::PanicGuard;
pub(crate) use slice_table::{
    EmptyVec, constant_table_call_column, direct_literal_call_column, empty_vec_reference,
    may_rebind_empty_vec, owner_reference_count, owner_reference_count_with_vec_argument,
};
use table_rows::row_array;
mod process_readings;
pub(crate) use process_readings::enable_process_assertion_readings;
mod row_path;
pub(crate) use row_path::is_row_access;
use row_path::{early_stop, field_text, row_part, split_access};

use super::parse_clean_source_file;
use super::ra::{
    LineIndex, assertion_root_binding_is_unrebound, drop_in_assertion_leaf, expect_test_receiver,
    is_expect_test_comparison, slice_macro_call_text, slice_text,
    std_macro_explicit_root_unrebound, std_macro_root_is_unrebound, use_tree_binds_name,
};
pub(crate) use super::tolerance_macro::ToleranceCall;
use super::tolerance_macro::tolerance_calls_in;
use crate::analysis::facts::cfg_predicates::{
    attribute_carries_unestablished_cfg_gate, attribute_introduces_only_test,
    attribute_test_build_availability,
};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode, SyntaxToken, TextSize,
    ast::{
        self, HasArgList, HasAttrs, HasGenericArgs, HasGenericParams, HasLoopBody, HasName,
        HasTypeBounds, HasVisibility,
    },
};
use std::collections::{BTreeMap, BTreeSet};

type AssertionKey = (usize, String);
type FunctionKey = (usize, usize, String);

#[derive(Clone, Debug, Default)]
pub(crate) struct OwnerPinAssertions {
    parsed: bool,
    functions: BTreeMap<FunctionKey, FunctionAssertions>,
    module_declarations: BTreeMap<(usize, String), ModuleDeclarationAdmission>,
    /// Whether any item in the file may rebind `test` (#6749), judged
    /// without regard to scope. A macro-generated test is not in the file's
    /// text, so its expansion cannot see these items; the file answers for it.
    file_binds_test: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct ModuleDeclarationAdmission {
    context: bool,
    source_preserved: bool,
}

#[derive(Clone, Debug, Default)]
struct FunctionAssertions {
    /// The parsed function text, kept as a fingerprint: a copy of every test
    /// body stayed live for the whole run just to answer `StaleSource`.
    body: BodyFingerprint,
    /// Why every assertion in this test is refused, when the refusal is a
    /// property of the whole test rather than of one invocation.
    refusal: Option<AssertionContextRefusal>,
    /// Set when `refusal` is `MacroOperandExit` and the function is clean once
    /// the [`COMPARISON_NESTED_MACROS`] count as plain expansions: `assertions`
    /// then holds the per-assertion verdicts (#10389). The strict `refusal`
    /// still answers every other query.
    comparison_clean: bool,
    assertions: BTreeMap<AssertionKey, Result<(), AssertionContextRefusal>>,
    macros: BTreeSet<String>,
    /// #20216: the test's `if <call> { panic!(..) }` guards. Each one's
    /// verdict is in `assertions` under its key.
    panic_guards: Vec<PanicGuard>,
    /// Assertions of test-local check helpers this test calls on an eager
    /// path (#6482).
    helper_assertions: BTreeMap<AssertionKey, BorrowedAssertion>,
    /// The assertions such a helper keeps on a path ripr does not follow: the
    /// helper's name and the construct (#20463).
    helper_refusals: HelperRefusals,
    /// #14558: the function as the fact pass writes it when every renaming
    /// import it calls settles. `None` when the function calls no alias.
    aliased: Option<AliasedForm>,
    /// The line of the first root statement that unconditionally ends the
    /// test run (#19595).
    unconditional_exit_line: Option<usize>,
    /// #21834: the assertions of this test that never run, or whose failure
    /// the test throws away ([`never_runs::unheard_part`]).
    silent: BTreeSet<AssertionKey>,
    /// #21834: the lines of the parts those assertions sit in. A line that a
    /// call the test does run starts on is not one.
    silent_lines: BTreeSet<usize>,
    /// RIPR-SPEC-0197 (#19534): the verified same-file tolerance macro calls
    /// of this test, judged apart from every other assertion.
    tolerance: Option<ToleranceFacts>,
    /// #20164: the branch-held bare `assert!` calls of this test that no
    /// exit can skip. `None` when there are none.
    branch_held: Option<BranchHeld>,
}

/// The assertions [`branch_held_before_any_exit`] accepted, with the text and
/// macro names that reading answers for.
#[derive(Clone, Debug)]
struct BranchHeld {
    body: BodyFingerprint,
    macros: BTreeSet<String>,
    keys: BTreeSet<AssertionKey>,
}

/// The verified tolerance macro calls of one test function and the gates that
/// decide whether each runs. The calls are keyed apart from `assertions`: the
/// macro is no escape only for these calls, and the function-level scan that
/// refuses its opaque macro keeps answering every other assertion.
#[derive(Clone, Debug, Default)]
struct ToleranceFacts {
    /// The function-level refusal with the verified macro names read as plain.
    refusal: Option<AssertionContextRefusal>,
    assertions: BTreeMap<AssertionKey, Result<(), AssertionContextRefusal>>,
    calls: Vec<ToleranceCall>,
    /// The macros the function invokes; they must be unambiguous too.
    macros: BTreeSet<String>,
}

/// The second text a test's facts may carry (#14558): each call through a
/// renaming import written as the path it stands for. The fact pass decides
/// per test, with the index, whether to write it; this reader has only the
/// source, so it answers for both texts.
#[derive(Clone, Debug)]
struct AliasedForm {
    body: BodyFingerprint,
    /// Each assertion key whose text the rewrite changes, to the key as the
    /// source spells it.
    keys: BTreeMap<AssertionKey, AssertionKey>,
}

/// Length plus two 64-bit SipHash values (distinct prefix byte) of a function's text.
/// Equal text always matches; differing text matching would need a collision
/// in both hashes, and the compared texts are two reads of the same source
/// span, not attacker-chosen pairs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct BodyFingerprint {
    len: usize,
    hashes: [u64; 2],
}

impl BodyFingerprint {
    fn of(text: &str) -> Self {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let hash = |key: u8| {
            let mut hasher = DefaultHasher::new();
            key.hash(&mut hasher);
            text.hash(&mut hasher);
            hasher.finish()
        };
        Self {
            len: text.len(),
            hashes: [hash(0), hash(1)],
        }
    }
}

/// One assertion a test borrows from a check helper it calls.
#[derive(Clone, Debug, Default)]
struct BorrowedAssertion {
    /// The macros the helper invokes; they must be unambiguous too.
    macros: BTreeSet<String>,
    loan: HelperLoan,
}

/// The check helper a test borrows an `assert_eq!` from (#6482), and the
/// test's calls that lend it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HelperLoan {
    /// The helper's name.
    pub(crate) name: String,
    /// The helper's text from `fn` to its closing brace.
    pub(crate) helper: String,
    /// The helper's parameter names, in order, when every parameter is a
    /// plain identifier pattern (`score: u32`) that the helper's body never
    /// rebinds; empty otherwise, so no argument can be mapped through it.
    pub(crate) parameters: Vec<String>,
    /// Lines of the test's calls to the helper that sit on its eager
    /// statement path, each the only call expression on its line.
    pub(crate) call_lines: Vec<usize>,
    /// Lines of the test's calls to the helper on its eager statement path
    /// whatever else the line holds (`check("1 big", Size::kib(1), true)`).
    /// A superset of `call_lines`: a consumer must itself say which call an
    /// activation fact on such a line describes (#9329).
    pub(crate) eager_call_lines: Vec<usize>,
}

/// Why one `assert_eq!` invocation is not on an established execution path.
/// Each variant is the first gate that failed; a later gate may also fail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AssertionContextRefusal {
    /// The file holding the test is not parser-clean.
    UnparsedFile,
    /// No unique test function with this name and line span was found.
    UnidentifiedTest,
    /// `async fn` tests run under an executor ripr does not model.
    AsyncTest,
    /// An attribute other than `#[test]` (for example `#[should_panic]`,
    /// `#[ignore]` or a `#[cfg(..)]`) may change whether or how it runs.
    TestAttribute(String),
    /// A bare `#[test]` whose name an import in this file rebinds
    /// (`use .. as test`), so it may be another attribute macro.
    TestRebound,
    /// The test is nested in an executable body (a function or block).
    NestedItem,
    /// An enclosing module carries an attribute (usually a `cfg`) ripr cannot
    /// evaluate for test builds.
    GatedItem(String),
    /// The body invokes a macro whose expansion ripr cannot see, so a hidden
    /// `return` or `?` could skip the assertion.
    OpaqueMacro(String),
    /// Like [`Self::OpaqueMacro`], but neither the call's operands nor a
    /// definition in this file spells an exit, so the refusal is a limit of
    /// ripr's reading (#20465).
    UnreadMacro(String),
    /// An argument of this trusted macro holds a `return`, `?` or nested
    /// macro, which may leave the test before the comparison runs.
    MacroOperandExit(String),
    /// A closure in the body can exit early (`return`, `?`) or the body
    /// yields.
    ClosureExit,
    /// The same assertion text appears twice on one line.
    DuplicateSpelling,
    /// The same assertion text appears twice on one line, and at least one
    /// invocation provably runs. Refused like [`Self::DuplicateSpelling`]
    /// (the oracle cannot say which one it names), but an effect probe may
    /// still credit the text: the running copy is the same check (#8927).
    DuplicateSpellingOneRuns,
    /// The invocation sits where it may not run: names the construct.
    ConditionalPath(&'static str),
    /// The invocation sits in the closure a model-checking runner
    /// (`loom::model`, `shuttle::check_*`) takes. Whether and how often the
    /// runner calls it is the runner's contract, which ripr does not read, so
    /// this is a limit of ripr's reading, not a shape that can keep the
    /// assertion from running (#11543).
    ModelCheckClosure,
    /// The invocation sits in a same-file check helper the test runs, inside
    /// the named construct there. ripr does not follow the helper's own path,
    /// so this is a limit of its reading (#20463).
    HelperPath {
        helper: String,
        construct: &'static str,
    },
    /// The test body's only `return` is the whole body of a root
    /// `if <condition> { return; }` before the invocation: whether the
    /// invocation runs depends on the condition, held here as written.
    GuardedReturn(String),
    /// The test uses a macro name some workspace file may rebind.
    MacroBinding(String),
    /// A top-level statement of the test body fails whatever the owner
    /// returns (`assert_eq!(1, 2)`, `panic!()`, `None.unwrap()`): the test
    /// fails on the old source and the changed one, so a pin beside it
    /// discriminates nothing (#19186). Names that statement.
    AlwaysFailingStatement(String),
    /// The indexed body no longer matches the parsed source.
    StaleSource,
}

/// Whether one attribute keeps a default `cargo test` from running the test:
/// `#[ignore]`, `#[ignore = ".."]`, or a `cfg_attr` that applies `ignore`
/// under a predicate known true in a test build (#21248). An attribute that
/// merely spells the word (`#[doc = "ignore"]`) is not one.
pub(crate) fn attribute_ignores_test(attr_text: &str) -> bool {
    let compact: String = attr_text.chars().filter(|c| !c.is_whitespace()).collect();
    compact == "#[ignore]"
        || compact.starts_with("#[ignore=")
        || crate::analysis::facts::cfg_predicates::attribute_introduces_bare(attr_text, "ignore")
}

/// An attribute that decides the test's outcome whatever its assertions do:
/// `#[ignore]` or a `cfg`/`cfg_attr` disabled in every test build keeps it
/// from running by default, and `#[should_panic]` absorbs a failing
/// assertion. Either is evidence of a gap, not an analyzer limit
/// (RIPR-SPEC-0240).
pub(crate) fn attribute_settles_test_outcome(attr_text: &str) -> bool {
    let compact: String = attr_text.chars().filter(|c| !c.is_whitespace()).collect();
    attribute_ignores_test(attr_text)
        || compact == "#[should_panic]"
        || compact.starts_with("#[should_panic(")
        || attribute_test_build_availability(attr_text) == Some(false)
}

impl OwnerPinAssertions {
    pub(crate) fn admits_module_declaration(&self, line: usize, declaration: &str) -> bool {
        self.module_declarations
            .get(&(line, declaration.to_string()))
            .is_some_and(|admission| admission.context)
    }

    pub(crate) fn admits_targeted_module_declaration(
        &self,
        line: usize,
        declaration: &str,
    ) -> bool {
        self.module_declarations
            .get(&(line, declaration.to_string()))
            .is_some_and(|admission| admission.context && admission.source_preserved)
    }

    /// The refusal the reading holds for `function` as a whole, before any
    /// per-assertion gate; `None` when it holds none or does not know it.
    pub(crate) fn function_refusal(
        &self,
        function: (usize, usize, &str),
    ) -> Option<&AssertionContextRefusal> {
        self.functions
            .get(&(function.0, function.1, function.2.to_string()))?
            .refusal
            .as_ref()
    }

    /// #21834: whether the test holds an assertion that never runs or whose
    /// failure it throws away.
    pub(crate) fn holds_silent_assertion(&self, function: (usize, usize, &str)) -> bool {
        self.functions
            .get(&(function.0, function.1, function.2.to_string()))
            .is_some_and(|facts| !facts.silent.is_empty())
    }

    /// #21834: whether every spelling of `assertion` on its line never runs
    /// or fails unheard, when the scan read the same function text.
    pub(crate) fn assertion_is_silent(
        &self,
        function: (usize, usize, &str),
        body: &str,
        assertion: (usize, &str),
    ) -> bool {
        let Some(facts) = self
            .functions
            .get(&(function.0, function.1, function.2.to_string()))
        else {
            return false;
        };
        let fingerprint = BodyFingerprint::of(body);
        let written = (assertion.0, assertion.1.to_string());
        if facts.body == fingerprint {
            return facts.silent.contains(&written);
        }
        facts
            .aliased
            .as_ref()
            .filter(|form| form.body == fingerprint)
            .is_some_and(|form| {
                facts
                    .silent
                    .contains(form.keys.get(&written).unwrap_or(&written))
            })
    }

    /// #21834: the lines of this test no assertion failure can be heard from,
    /// when the scan read the same function text.
    pub(crate) fn silent_lines(
        &self,
        function: (usize, usize, &str),
        body: &str,
    ) -> Option<&BTreeSet<usize>> {
        let facts = self
            .functions
            .get(&(function.0, function.1, function.2.to_string()))?;
        let fingerprint = BodyFingerprint::of(body);
        (facts.body == fingerprint
            || facts
                .aliased
                .as_ref()
                .is_some_and(|form| form.body == fingerprint))
        .then_some(&facts.silent_lines)
    }

    /// #19595: the line of the first root statement of this test that
    /// unconditionally ends the run, when the scan read the same function text.
    pub(crate) fn unconditional_exit_line(
        &self,
        function: (usize, usize, &str),
        body: &str,
    ) -> Option<usize> {
        let facts = self
            .functions
            .get(&(function.0, function.1, function.2.to_string()))?;
        // The alias-written text (#14558) keeps the source's lines.
        let fingerprint = BodyFingerprint::of(body);
        (facts.body == fingerprint
            || facts
                .aliased
                .as_ref()
                .is_some_and(|form| form.body == fingerprint))
        .then_some(facts.unconditional_exit_line)
        .flatten()
    }

    /// The first gate that refuses this assertion, or `None` when it is
    /// admitted on an established execution path.
    pub(crate) fn refusal(
        &self,
        function: (usize, usize, &str),
        body: &str,
        assertion: (usize, &str),
        ambiguous_macros: &BTreeSet<String>,
    ) -> Option<AssertionContextRefusal> {
        self.refusal_trusting(function, body, assertion, ambiguous_macros, false)
    }

    /// [`Self::refusal`] with the [`COMPARISON_NESTED_MACROS`] read as plain
    /// expansions: the first gate that refuses this assertion for a reason
    /// other than the opaque nested comparison macro itself (#10389). The
    /// function-level macro scan reports `MacroOperandExit` before any
    /// per-assertion gate, which would hide a dead context.
    pub(crate) fn refusal_trusting_comparison_macros(
        &self,
        function: (usize, usize, &str),
        body: &str,
        assertion: (usize, &str),
        ambiguous_macros: &BTreeSet<String>,
    ) -> Option<AssertionContextRefusal> {
        self.refusal_trusting(function, body, assertion, ambiguous_macros, true)
    }

    fn refusal_trusting(
        &self,
        function: (usize, usize, &str),
        body: &str,
        assertion: (usize, &str),
        ambiguous_macros: &BTreeSet<String>,
        trust_comparison_macros: bool,
    ) -> Option<AssertionContextRefusal> {
        let Some(facts) = self
            .functions
            .get(&(function.0, function.1, function.2.to_string()))
        else {
            return Some(if self.parsed {
                AssertionContextRefusal::UnidentifiedTest
            } else {
                AssertionContextRefusal::UnparsedFile
            });
        };
        // RIPR-SPEC-0197 (#19534): a verified tolerance macro call keeps its own
        // function-level reading; every other gate below still applies to it.
        let tolerance_key = (assertion.0, assertion.1.to_string());
        if let Some(tolerance) = &facts.tolerance
            && let Some(verdict) = tolerance.assertions.get(&tolerance_key)
        {
            if let Some(refusal) = &tolerance.refusal {
                return Some(unsettled_binding(
                    refusal,
                    &tolerance.macros,
                    ambiguous_macros,
                ));
            }
            if facts.body != BodyFingerprint::of(body) {
                return Some(AssertionContextRefusal::StaleSource);
            }
            if let Some(name) = tolerance.macros.intersection(ambiguous_macros).next() {
                return Some(AssertionContextRefusal::MacroBinding(name.clone()));
            }
            return verdict.clone().err();
        }
        if let Some(refusal) = &facts.refusal
            && !(trust_comparison_macros
                && facts.comparison_clean
                && matches!(refusal, AssertionContextRefusal::MacroOperandExit(_)))
        {
            return Some(unsettled_binding(refusal, &facts.macros, ambiguous_macros));
        }
        let fingerprint = BodyFingerprint::of(body);
        let aliased = facts
            .aliased
            .as_ref()
            .filter(|form| form.body == fingerprint);
        if facts.body != fingerprint && aliased.is_none() {
            return Some(AssertionContextRefusal::StaleSource);
        }
        if let Some(name) = facts.macros.intersection(ambiguous_macros).next() {
            return Some(AssertionContextRefusal::MacroBinding(name.clone()));
        }
        let key = (assertion.0, assertion.1.to_string());
        let key = match aliased {
            Some(form) => match form.keys.get(&key) {
                Some(spelled) => spelled.clone(),
                // The alias-written text never keeps an assertion the
                // rewrite changes under its source spelling.
                None if form.keys.values().any(|spelled| *spelled == key) => {
                    return Some(AssertionContextRefusal::UnidentifiedTest);
                }
                None => key,
            },
            None => key,
        };
        match facts.assertions.get(&key) {
            Some(Ok(())) => None,
            Some(Err(refusal)) => Some(refusal.clone()),
            None => match facts.helper_assertions.get(&key) {
                Some(borrowed) => borrowed
                    .macros
                    .intersection(ambiguous_macros)
                    .next()
                    .map(|name| AssertionContextRefusal::MacroBinding(name.clone())),
                None => Some(facts.helper_refusals.get(&key).cloned().map_or(
                    AssertionContextRefusal::UnidentifiedTest,
                    |(helper, construct)| AssertionContextRefusal::HelperPath { helper, construct },
                )),
            },
        }
    }

    /// #20164: whether `assertion` sits in an `if` branch or `match` arm that
    /// no exit can skip ([`branch_held_before_any_exit`]), in a test with no
    /// function-level refusal other than a closure's own `return` or `?`.
    pub(crate) fn branch_runs_before_any_exit(
        &self,
        function: (usize, usize, &str),
        body: &str,
        assertion: (usize, &str),
        ambiguous_macros: &BTreeSet<String>,
    ) -> bool {
        self.functions
            .get(&(function.0, function.1, function.2.to_string()))
            .and_then(|facts| facts.branch_held.as_ref())
            .is_some_and(|held| {
                held.body == BodyFingerprint::of(body)
                    && held.macros.is_disjoint(ambiguous_macros)
                    && held.keys.contains(&(assertion.0, assertion.1.to_string()))
            })
    }

    /// RIPR-SPEC-0197 (#19534): the verified tolerance macro calls of
    /// `function`, when the scan read the same function text. Whether a call
    /// runs is [`Self::refusal`]'s answer for its key.
    pub(crate) fn tolerance_calls(
        &self,
        function: (usize, usize, &str),
        body: &str,
    ) -> &[ToleranceCall] {
        self.functions
            .get(&(function.0, function.1, function.2.to_string()))
            .filter(|facts| facts.body == BodyFingerprint::of(body))
            .and_then(|facts| facts.tolerance.as_ref())
            .map_or(&[], |tolerance| tolerance.calls.as_slice())
    }

    /// #20216: the `if <call> { panic!(..) }` guards of `function` as its
    /// source spells them, when the scan read the same function text or its
    /// alias-written form. Whether a guard runs is [`Self::refusal`]'s answer
    /// for its key.
    pub(crate) fn panic_guards(&self, function: (usize, usize, &str), body: &str) -> &[PanicGuard] {
        self.functions
            .get(&(function.0, function.1, function.2.to_string()))
            .filter(|facts| {
                let fingerprint = BodyFingerprint::of(body);
                facts.body == fingerprint
                    || facts
                        .aliased
                        .as_ref()
                        .is_some_and(|form| form.body == fingerprint)
            })
            .map_or(&[], |facts| facts.panic_guards.as_slice())
    }

    /// Whether some `use` or `extern crate` of the file binds `test`,
    /// whatever module holds it. For tests whose own module is not in the
    /// file's text.
    pub(crate) fn file_binds_test(&self) -> bool {
        self.file_binds_test
    }

    /// The check helper `function` borrows `assertion` from (#6482), or
    /// `None` when the assertion is the test's own or unknown. Callers ask
    /// only after [`Self::refusal`] admitted the assertion.
    pub(crate) fn helper_loan(
        &self,
        function: (usize, usize, &str),
        assertion: (usize, &str),
    ) -> Option<&HelperLoan> {
        let facts = self
            .functions
            .get(&(function.0, function.1, function.2.to_string()))?;
        let key = (assertion.0, assertion.1.to_string());
        if facts.assertions.contains_key(&key) {
            return None;
        }
        facts
            .helper_assertions
            .get(&key)
            .map(|borrowed| &borrowed.loan)
    }
}

/// Visible bindings that may shadow trusted macros. Namespace is
/// intentionally not resolved; each test consults only names it uses.
/// Unknown macro imports affect all trusted names, including cross-file scope.
///
/// `module_resolved(line, "mod name;")` says whether this file's out-of-line
/// module declaration on `line` resolves to an indexed file. `#[macro_use]`
/// on such a module, or on an inline one, only widens the textual scope of
/// `macro_rules!` items whose definitions every scanned file already
/// reports, so it adds no unseen binding. `#[macro_use]` on a
/// manifest-verified `extern crate std`, `core` or `alloc` imports only the
/// standard macros, so it adds none either (#17106, #20652). Any other `#[macro_use]` (an
/// `extern crate`, an unresolved module) stays ambiguous for every name.
///
/// Every binding site the scan finds, in source order, including
/// definitions and private imports confined to one inline module, function
/// or block ([`MacroBindingSite::scope`]); callers apply those only to tests
/// inside it.
///
/// `drop_in_verified` says whether a drop-in crate name (`pretty_assertions`)
/// resolves to the registry package for this file's crate.
pub(crate) fn trusted_macro_binding_sites(
    source: &str,
    packages: &BTreeSet<String>,
    trusted: &[&str],
    module_resolved: &dyn Fn(usize, &str) -> bool,
    drop_in_verified: &dyn Fn(&str) -> bool,
) -> Vec<(String, MacroBindingSite)> {
    macro_binding_ambiguities(
        source,
        packages,
        trusted,
        &BTreeSet::new(),
        module_resolved,
        drop_in_verified,
    )
}

/// Apply the same binding/import/opaque-expansion authority to candidate empty
/// macros. Only the declaring file may exempt its exact local declaration.
pub(crate) fn empty_macro_binding_ambiguities(
    source: &str,
    packages: &BTreeSet<String>,
    names: &BTreeSet<String>,
    declaring_file: bool,
    module_resolved: &dyn Fn(usize, &str) -> bool,
) -> BTreeSet<String> {
    let trusted: Vec<_> = names.iter().map(String::as_str).collect();
    let allowed = if declaring_file {
        names.clone()
    } else {
        BTreeSet::new()
    };
    // Empty-macro names are local declarations, never a drop-in import.
    macro_binding_ambiguities(
        source,
        packages,
        &trusted,
        &allowed,
        module_resolved,
        &|_| false,
    )
    .into_iter()
    .map(|(name, _)| name)
    .collect()
}

/// Where a file may rebind a trusted macro name, and how. Serialized only by
/// the persisted per-file macro-site scan (`repo-macro-site-scans`), whose
/// schema version must move with any change to this shape.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct MacroBindingSite {
    /// 1-based line of the binding item; 0 when the file did not parse.
    pub(crate) line: usize,
    pub(crate) kind: MacroBindingKind,
    /// For a `macro_rules!` definition whose textual scope cannot leave an
    /// inline module or function body: that item's first and last line.
    /// `None` means the binding may reach any file in the workspace.
    pub(crate) scope: Option<(usize, usize)>,
    /// Byte span of the item that bounds [`Self::scope`], when set. Same-line
    /// siblings disambiguate through this span rather than line overlap alone
    /// (#5695).
    pub(crate) scope_bytes: Option<(u32, u32)>,
    /// The binding cannot leave the crate whose module tree holds this file:
    /// a private import, `#[macro_use] extern crate`, `#![no_implicit_prelude]`,
    /// a non-exported definition or an unparsed file. Exported definitions,
    /// `pub` imports and opaque macro arguments may reach other crates.
    pub(crate) crate_local: bool,
    /// An unscoped private `use` glob: visible only in this file's module and
    /// the modules declared beneath it, even though `scope` is `None`. A
    /// consumer that can establish the file's module ancestry may confine the
    /// site to those descendants; one that cannot treats it as workspace-wide.
    pub(crate) module_local: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum MacroBindingKind {
    /// The file is not parser-clean, so any binding may hide in it.
    Unparsed,
    /// An item-position `include!` splices in a file the scan does not read
    /// as part of this module (often a build-script output), which may
    /// define any macro by `macro_rules!` textual scope (#16060).
    Included,
    /// `#![no_implicit_prelude]` removes the standard macros.
    NoImplicitPrelude,
    /// `#[macro_use]` on an `extern crate` or a module ripr did not resolve
    /// to an indexed file; the text is the item it is attached to.
    MacroUse(String),
    /// A plain crate-root `#[macro_use] extern crate` that selects this
    /// macro name. `krate` is the source crate identifier, not its local alias.
    /// This records syntax only; it does not establish any exported macro.
    ExternMacroUse { item: String, krate: String },
    /// The classifier bound an `ExternMacroUse` to a selected local library
    /// with a plain unconditional exported definition of this macro name.
    /// Negative-only evidence: the macro's behavior is still unexpanded.
    MacroUseExport {
        item: String,
        exporter: std::path::PathBuf,
        line: usize,
    },
    /// A glob import from outside the workspace and the manifest-verified
    /// standard crates (`std`, `core`; `alloc` stays foreign, #8388); the
    /// text is its path.
    ForeignGlob(String),
    /// A `macro_rules!` or `macro` definition with the trusted name.
    Definition,
    /// A `use` that brings the trusted name into scope.
    Import,
    /// A drop-in import (`use pretty_assertions::assert_eq`) whose crate no
    /// read manifest pins to the registry package; the text is the crate.
    UnverifiedDropIn(String),
    /// Another macro's arguments mention the name, so its expansion may
    /// define it.
    MacroArgument(String),
    /// A `macro_rules!` or `macro` definition that takes an audited
    /// pass-through wrapper's bare name (`proptest`) and pastes its caller's
    /// tokens. Through textual scope it may replace the audited wrapper a
    /// call below it names, so that call's arguments are not confined (#14116).
    WrapperRedefinition(String),
    /// Another macro's arguments carry `macro_use` or `no_implicit_prelude`,
    /// which its expansion may apply to an item.
    ArgumentAttribute { wrapper: String, attribute: String },
    /// A macro definition's body defines or imports the name, so each
    /// expansion may bind it; the text is the macro defined (#5991).
    MacroBody(String),
    /// A macro definition's body carries `macro_use` or `no_implicit_prelude`,
    /// which each expansion may apply (#5991).
    BodyBindsAny { macro_name: String, binding: String },
    /// A macro definition's body holds a glob import from outside this crate.
    /// It binds what [`Self::ForeignGlob`] binds, wherever it expands: rustc
    /// refuses a bare core prelude macro beside such a glob too (E0659, #23179).
    BodyGlob { macro_name: String, binding: String },
}

impl MacroBindingKind {
    /// Whether this site may shadow any macro name, not only the one it
    /// was recorded for.
    pub(crate) fn binds_any_name(&self) -> bool {
        matches!(
            self,
            Self::Unparsed
                | Self::Included
                | Self::NoImplicitPrelude
                | Self::MacroUse(_)
                | Self::ExternMacroUse { .. }
                | Self::MacroUseExport { .. }
                | Self::ForeignGlob(_)
                | Self::ArgumentAttribute { .. }
                | Self::BodyBindsAny { .. }
                | Self::BodyGlob { .. }
                | Self::WrapperRedefinition(_)
        )
    }

    /// Whether this site binds every trusted name. A foreign glob may shadow
    /// any name but the core prelude macros, which a glob cannot rebind at a
    /// bare call (#16060), so it is the one may-shadow-any site that does not.
    pub(crate) fn binds_every_trusted_name(&self) -> bool {
        self.binds_any_name() && !matches!(self, Self::ForeignGlob(_) | Self::BodyGlob { .. })
    }
}

/// One file's file-wide macro-binding sites (its scoped sites cannot
/// reach a test in another file). The diff scope (#5320) reads it for files
/// it withholds; no module declaration counts as resolved there, so a
/// `#[macro_use]` stays broad.
pub(crate) fn macro_binding_scan(
    source: &str,
    packages: &BTreeSet<String>,
    trusted: &[&str],
    drop_in_verified: &dyn Fn(&str) -> bool,
) -> Vec<(String, MacroBindingSite)> {
    macro_binding_ambiguities(
        source,
        packages,
        trusted,
        &BTreeSet::new(),
        &|_, _| false,
        drop_in_verified,
    )
    .into_iter()
    .filter(|(_, site)| site.scope.is_none())
    .collect()
}

/// Drop-in value macros outside [`TRUSTED_MACRO_NAMES`] whose binding sites
/// the scan also records: `serde_json`'s `json!` and `anyhow`'s `anyhow!`
/// build a value and cannot return. Each is trusted only through a
/// manifest-verified import from its own crate whose root the file does not
/// rebind (#10357).
pub(crate) const DROP_IN_VALUE_MACROS: &[&str] = &["json", "anyhow"];

/// Keep the trusted-name scan and the claims import, direction and assertion
/// readers on the same declarations without allocating on either path.
macro_rules! trusted_macro_inventory {
    ($($name:literal $(=> ($kind:ident, $variant:expr))?),* $(,)?) => {
        /// Macros the owner-pin scans check for workspace rebinding.
        pub(crate) const TRUSTED_MACRO_NAMES: &[&str] = &[$($name),*];

        const CLAIMS_MACROS: &[ClaimsMacro] = &[
            $(
                $(ClaimsMacro {
                    name: $name,
                    kind: ClaimsMacroKind::$kind,
                    payload_variant: $variant,
                },)?
            )*
        ];
    };
}

trusted_macro_inventory! {
    "assert",
    "assert_eq",
    // claims' `assert_ok!`, `assert_err!`, `assert_some!` and `assert_none!`
    // evaluate their operand and panic on the wrong variant; none can
    // return. Only a manifest-verified `use claims::{assert_ok, ..}` import
    // keeps one trusted.
    "assert_err" => (Variant, None),
    "assert_ne",
    "assert_none" => (Variant, None),
    "assert_ok" => (Payload, Some("Ok")),
    // `assert_ok_eq!` and `assert_some_eq!` (RIPR-SPEC-0197 claims payload
    // equality pins) evaluate their first operand once and compare its
    // payload, like `assert_eq!`; trusted only on the same verified import.
    "assert_ok_eq" => (PayloadEq, Some("Ok")),
    "assert_some" => (Payload, Some("Some")),
    "assert_some_eq" => (PayloadEq, Some("Some")),
    "cfg",
    "column",
    "concat",
    "dbg",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    // `env!` and `option_env!` expand to a literal read from the build
    // environment (#14116); neither evaluates its operands as code, so
    // neither can return or skip a later assertion. `use std::env;` binds
    // the standard macro too, so only a non-standard import is a rebinding.
    "env",
    "eprint",
    "eprintln",
    // expect-test's `expect!` and `expect_file!` build a value and cannot
    // return; only a manifest-verified `use expect_test::{expect,
    // expect_file}` import keeps either trusted.
    "expect",
    "expect_file",
    "file",
    "format",
    "format_args",
    // `include_bytes!` and `include_str!` expand to a literal read from a
    // file at build time (#14116), like `env!`: their arguments are a path
    // expression, never code, so neither can return, skip a later assertion
    // or define a name its arguments mention.
    "include_bytes",
    "include_str",
    "line",
    "matches",
    "module_path",
    "option_env",
    "panic",
    "print",
    "println",
    "stringify",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
    "writeln",
}

/// The trusted macro names a file's binding sites may report, whatever the
/// workspace context: any trusted subset, package set, module resolution or
/// drop-in verdict. [`MacroBindingCandidates::may_bind`] false for a name
/// means [`trusted_macro_binding_sites`] reports no site for it in this
/// file, so the scans skip parsing it. Built from the producer's clean
/// parse and stored in the file facts (#5363).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum MacroBindingCandidates {
    /// A site may bind every name: an attribute, macro argument or macro
    /// body naming `macro_use` or `no_implicit_prelude`, a glob import not
    /// rooted at `crate`, `self` or `super`, or a `use` without a tree.
    Any,
    /// Only these trusted names have a definition, an import, a mention
    /// in some macro call's arguments, or a binding in a macro body.
    Names(BTreeSet<String>),
}

impl MacroBindingCandidates {
    /// Whether the scan may report a site for `name`. A name outside
    /// [`TRUSTED_MACRO_NAMES`] was never recorded, so it is always possible.
    pub(crate) fn may_bind(&self, name: &str) -> bool {
        match self {
            Self::Any => true,
            Self::Names(names) => names.contains(name) || !TRUSTED_MACRO_NAMES.contains(&name),
        }
    }

    /// Whether the scan may report a site for any trusted name or `json`.
    /// `Names` only ever holds trusted names and the drop-in value macros.
    pub(crate) fn may_bind_any_trusted(&self) -> bool {
        match self {
            Self::Any => true,
            // `anyhow` is a forwarding-only candidate: no assertion or
            // reference-count consumer reads it (#10357).
            Self::Names(names) => names.iter().any(|name| name != "anyhow"),
        }
    }

    /// [`Self::may_bind_any_trusted`] with `vec` set aside, for a caller
    /// that separately refuses every `vec` macro definition (#6501).
    pub(crate) fn may_bind_any_trusted_but_vec(&self) -> bool {
        match self {
            Self::Any => true,
            Self::Names(names) => names.iter().any(|name| name != "anyhow" && name != "vec"),
        }
    }
}

/// In [`macro_binding_candidates`]'s widened scan only, a trusted name in the
/// `.name(` method-call shape is not itself a macro binding (#7901). Opaque
/// captures such as `define!(load.expect("ok"))` keep an identifier before
/// `.` and stay ambiguous; a fragment capture such as `define!(x.expect)` has
/// no `(` after the name and stays ambiguous too.
///
/// [`macro_binding_ambiguities`] uses a narrower filter: only receiver-shaped
/// `.name(` sites such as `allowed.matches(path)` are skipped; a `)` immediately
/// before `.name(` does not prove a method call inside an unknown macro's
/// arguments, so cases such as `define!(load().expect("ok"))` must stay
/// uncertain unless the wrapper is known (#7901).
fn macro_binding_candidate_token_may_bind_name(token: &SyntaxToken) -> bool {
    !looks_like_dot_paren_method_token(token)
}

/// In [`macro_binding_ambiguities`]'s argument scan only: skip trusted names in
/// `.name(` method-call shape except `expect` macro captures (`load.expect` or
/// `load().expect` in an opaque wrapper). `allowed.matches(` and method `.expect(`
/// in a binding-free pass-through share the candidates-scan filter (#7901).
fn macro_binding_ambiguity_token_may_bind_name(
    token: &SyntaxToken,
    call: Option<&ast::MacroCall>,
) -> bool {
    if !looks_like_dot_paren_method_token(token) {
        return true;
    }
    let name = token.text().trim_start_matches("r#");
    if name != "expect" {
        return false;
    }
    let Some(dot) = prev_non_trivia_token(token) else {
        return true;
    };
    let Some(before_dot) = prev_non_trivia_token(&dot) else {
        return true;
    };
    match before_dot.kind() {
        ra_ap_syntax::SyntaxKind::IDENT => true,
        ra_ap_syntax::SyntaxKind::R_PAREN => call
            .and_then(bare_macro_name)
            .is_some_and(|wrapper| wrapper != "lazy_static"),
        _ => false,
    }
}

fn macro_argument_separable_token(token: &SyntaxToken) -> bool {
    token.kind().is_trivia() || token.kind() == ra_ap_syntax::SyntaxKind::COMMENT
}

fn macro_argument_content_token(token: &SyntaxToken) -> bool {
    !macro_argument_separable_token(token)
}

fn prev_non_trivia_token(token: &SyntaxToken) -> Option<SyntaxToken> {
    std::iter::successors(token.prev_token(), |previous| previous.prev_token())
        .find(|previous| !macro_argument_separable_token(previous))
}

fn next_non_trivia_token(token: &SyntaxToken) -> Option<SyntaxToken> {
    std::iter::successors(token.next_token(), |next| next.next_token())
        .find(|next| !macro_argument_separable_token(next))
}

fn looks_like_dot_paren_method_token(token: &SyntaxToken) -> bool {
    if !next_non_trivia_token(token)
        .is_some_and(|next| next.kind() == ra_ap_syntax::SyntaxKind::L_PAREN)
    {
        return false;
    }
    let Some(previous) = prev_non_trivia_token(token) else {
        return false;
    };
    if previous.kind() == ra_ap_syntax::SyntaxKind::DOT {
        return true;
    }
    // `load().expect(` with trivia between `)` and `.` still reads as one chain.
    previous.kind() == ra_ap_syntax::SyntaxKind::R_PAREN
        && prev_non_trivia_token(&previous)
            .is_some_and(|before_paren| before_paren.kind() == ra_ap_syntax::SyntaxKind::DOT)
}

/// [`MacroBindingCandidates`] of a parser-clean file. It mirrors every site
/// [`macro_binding_ambiguities`] can record and widens each context check:
/// every macro call's arguments count (a trusted call is skipped only when
/// its name is in the requested subset), every `macro_use` counts as
/// unresolved (so a crate root with `#[macro_use] mod m;` is never skipped)
/// and every foreign-looking glob as foreign.
pub(crate) fn macro_binding_candidates(source: &ast::SourceFile) -> MacroBindingCandidates {
    let trusted = |text: &str| {
        let name = text.trim_start_matches("r#");
        (TRUSTED_MACRO_NAMES.contains(&name) || DROP_IN_VALUE_MACROS.contains(&name))
            .then(|| name.to_string())
    };
    let binds_any = |text: &str| {
        matches!(
            text.trim_start_matches("r#"),
            "macro_use" | "no_implicit_prelude"
        )
    };
    let mut names = BTreeSet::new();
    for node in source.syntax().descendants() {
        if json_root_may_be_rebound(&node) {
            names.insert("json".to_string());
        }
        if crate_namespace_rebound(&node, "anyhow") {
            names.insert("anyhow".to_string());
        }
        if renames_standard_crate(&node) {
            return MacroBindingCandidates::Any;
        }
        if let Some(name) = ast::MacroRules::cast(node.clone())
            .and_then(|item| item.name())
            .or_else(|| ast::MacroDef::cast(node.clone()).and_then(|item| item.name()))
        {
            names.extend(trusted(name.text()));
        }
        if redefines_pass_through_wrapper(&node) {
            return MacroBindingCandidates::Any;
        }
        if let Some(body) =
            macro_body_bindings(&node, &|name| trusted(name).is_some(), &|_, _, _| false)
        {
            let trusted_name = ast::MacroRules::cast(node.clone())
                .and_then(|item| item.name())
                .or_else(|| ast::MacroDef::cast(node.clone()).and_then(|item| item.name()))
                .is_some_and(|name| trusted(name.text()).is_some());
            if body.any.is_some()
                || body.glob.is_some()
                || body.binds_fragment.is_some() && trusted_name
            {
                return MacroBindingCandidates::Any;
            }
            names.extend(body.names);
        }
        let tokens = || {
            node.descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| !token.kind().is_trivia())
        };
        if ast::Attr::can_cast(node.kind()) && tokens().any(|token| binds_any(token.text())) {
            return MacroBindingCandidates::Any;
        }
        if ast::MacroCall::cast(node.clone()).is_some_and(|call| item_position_include(&call)) {
            return MacroBindingCandidates::Any;
        }
        if let Some(tree) = ast::MacroCall::cast(node.clone()).and_then(|call| call.token_tree()) {
            for token in tree
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
            {
                if binds_any(token.text()) {
                    return MacroBindingCandidates::Any;
                }
                if macro_binding_candidate_token_may_bind_name(&token) {
                    names.extend(trusted(token.text()));
                }
            }
        }
        if let Some(import) = ast::Use::cast(node) {
            let Some(tree) = import.use_tree() else {
                return MacroBindingCandidates::Any;
            };
            let root = tree
                .path()
                .map(|path| path.syntax().text().to_string())
                .unwrap_or_default();
            let root = root
                .trim_start_matches("::")
                .split("::")
                .next()
                .unwrap_or("")
                .trim();
            for item in tree.syntax().descendants().filter_map(ast::UseTree::cast) {
                if item.star_token().is_some()
                    && !matches!(root, "crate" | "self" | "super")
                    && !glob_is_root_sibling_module(&import, &item, root)
                {
                    return MacroBindingCandidates::Any;
                }
                // As the scan reads it: `as _` binds no name.
                if let Some(rename) = item.rename() {
                    if let Some(name) = rename.name() {
                        names.extend(trusted(name.text()));
                    }
                } else if item.use_tree_list().is_none()
                    && let Some(name) = item
                        .path()
                        .and_then(|path| path.segment())
                        .and_then(|segment| segment.name_ref())
                {
                    names.extend(trusted(name.text()));
                }
            }
        }
    }
    MacroBindingCandidates::Names(names)
}

/// Whether `call` is an `include!` at item position (a file's top level or
/// an inline module) whose path is not one string literal, so the spliced
/// file (often a build-script output under `OUT_DIR`) is never read and may
/// define any macro for the code after it. The glob rule (#16060) no longer
/// hides this: a glob cannot rebind a core prelude macro, but an included
/// `macro_rules! assert_eq` can. A literal path names a workspace file,
/// which the index reads and the include resolver composes. Every spelling
/// counts, `std::include!` and a raw `r#include!` too; an
/// expression-position `include!` stays a block the caller reads.
fn item_position_include(call: &ast::MacroCall) -> bool {
    let item_position = call.syntax().parent().is_some_and(|parent| {
        matches!(
            parent.kind(),
            ra_ap_syntax::SyntaxKind::SOURCE_FILE | ra_ap_syntax::SyntaxKind::ITEM_LIST
        )
    });
    item_position
        && call
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|name| name.text().trim_start_matches("r#") == "include")
        && !call.token_tree().is_some_and(|tree| {
            let tokens: Vec<_> = tree
                .syntax()
                .children_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| !token.kind().is_trivia())
                .collect();
            // `(`, the literal, `)`; a trailing comma is accepted too.
            matches!(
                tokens.as_slice(),
                [_, literal, _] | [_, literal, _, _]
                    if literal.kind() == ra_ap_syntax::SyntaxKind::STRING
            )
        })
}

/// Whether `item` is the whole `root::*` glob of a top-level `use` whose
/// `root` is an out-of-line module the same file declares at its top level
/// (`mod global_rng; pub use global_rng::*;`). The glob then reads that
/// module's own items, as `crate::global_rng::*` does. A macro it re-exports
/// is defined or imported inside that module, and the workspace scan reports
/// it at that site, so the glob is not a foreign one. Only the top level of
/// a file qualifies, read with 2018 path semantics; the scan has no edition, so
/// a 2015-edition non-root file, where the same spelling names a crate-root
/// item, is an accepted residual (#14031). Longer paths (`vstd::prelude::*`) and grouped globs keep
/// their dedicated rules.
///
/// A module the file declares under a standard crate's name qualifies like
/// any other (`mod core; use core::*;`, #14116): an item declared in the
/// module shadows the extern prelude, so the glob reads the local module and
/// never the standard crate. The standard-root rule already declines such a
/// file because the module takes the root's name, which left this glob
/// foreign under both rules. Every other standard-root spelling (a longer
/// path, a group, a leading `::`, a file that declares no such module) keeps
/// the standard-root rule, and so does a declaration under `cfg` or
/// `cfg_attr`: with the module compiled out the glob reads the standard
/// crate's name, which a renamed dependency can hold.
fn glob_is_root_sibling_module(import: &ast::Use, item: &ast::UseTree, root: &str) -> bool {
    let whole_glob = import
        .use_tree()
        .is_some_and(|tree| tree.syntax() == item.syntax())
        && item.use_tree_list().is_none()
        && item.path().is_some_and(|path| {
            let text: String = path.syntax().text().to_string();
            text.trim() == root
        });
    if !whole_glob {
        return false;
    }
    let root = root.trim_start_matches("r#");
    if root.is_empty() {
        return false;
    }
    // A standard name always has a fallback: with the declaration compiled
    // out, `core::*` reads the extern prelude's `core`, which Cargo can bind
    // to a renamed dependency. Any other name fails to resolve there unless a
    // dependency carries it. So a standard name needs a declaration no
    // attribute can remove.
    let standard = matches!(root, "std" | "core" | "alloc");
    let Some(parent) = import
        .syntax()
        .parent()
        .filter(|parent| ast::SourceFile::can_cast(parent.kind()))
    else {
        return false;
    };
    let named_root = |name: Option<ast::Name>| {
        name.is_some_and(|name| name.text().trim_start_matches("r#") == root)
    };
    let mut declared = 0usize;
    for child in parent.children() {
        if let Some(module) = ast::Module::cast(child.clone()) {
            if !named_root(module.name()) {
                continue;
            }
            declared += 1;
            // `#[path]` can mount a file the scan never reads. An inline
            // module is refused outright: its own imports are scoped to the
            // module, so a `pub use dep::assert_eq;` inside it would reach the
            // root through this glob without a site that covers the root's
            // tests. An out-of-line module's public imports are reported
            // workspace-wide at their own file.
            if module.item_list().is_some()
                || module.attrs().any(|attr| {
                    let text = attr.syntax().text().to_string();
                    text.contains("path") || standard && text.contains("cfg")
                })
            {
                return false;
            }
        } else if let Some(krate) = ast::ExternCrate::cast(child.clone()) {
            // An `extern crate` or alias of the same spelling is another item.
            if krate
                .name_ref()
                .is_some_and(|name| name.text().trim_start_matches("r#") == root)
                || named_root(krate.rename().and_then(|rename| rename.name()))
            {
                return false;
            }
        } else if child == *import.syntax() {
            // The glob under test names the root by design.
        } else if let Some(other) = ast::Use::cast(child.clone()) {
            // Another import taking the root's name (`use dep as global;`),
            // possibly under a `cfg` the scan does not evaluate.
            // A path prefix reads a name; only the import leaf binds one.
            // Keep the old spelling check for opaque leaves: an absolute
            // grouped `self` may bind its parent's name when that path is unread.
            let bindings = super::name_scope::use_item_bindings(&other);
            let opaque = bindings
                .imports
                .iter()
                .any(|import| matches!(import.binding, super::name_scope::UseBinding::Opaque));
            let binds_root = bindings
                .imports
                .iter()
                .any(|import| import.bound.trim_start_matches("r#") == root)
                || (opaque
                    && other.syntax().descendants().any(|node| {
                        ast::NameRef::cast(node.clone())
                            .map(|name| name.text().to_string())
                            .or_else(|| ast::Name::cast(node).map(|name| name.text().to_string()))
                            .is_some_and(|text| text.trim_start_matches("r#") == root)
                    }));
            if binds_root {
                return false;
            }
        } else if let Some(call) = ast::MacroCall::cast(child.clone()) {
            // An item-position macro may emit any binding of that name, except
            // std's `thread_local!` and `compile_error!`, which emit no module
            // (#14116): only while the call never spells the root and nothing
            // in the file rebinds the macro's name.
            if !std_item_macro_leaves_root_unbound(&call, parent.clone(), root) {
                return false;
            }
        } else if ast::AnyHasName::cast(child.clone()).is_some_and(|item| named_root(item.name())) {
            return false;
        }
    }
    // Two declarations (`cfg`-exclusive alternatives) are not one module.
    declared == 1
}

/// Whether an item-position `call` beside a sibling-module glob is std's
/// `thread_local!` or `compile_error!` (bare, or `std::`), the macros
/// the module-tree scan already reads as emitting no module. Refused when the
/// call's tokens spell `root`, or when a top-level item of `file` may bind the
/// macro's name (or, for a `std::` call, the crate name `std`) to something
/// else: a same-named `macro_rules!`/`macro` (at any depth), `mod` or `extern crate` alias, an
/// import of that name, a `#[macro_use]` item or another glob import. As in the
/// module-tree scan, a shadowing macro from outside the file is not modeled.
fn std_item_macro_leaves_root_unbound(call: &ast::MacroCall, file: SyntaxNode, root: &str) -> bool {
    let Some(path) = call.path() else {
        return false;
    };
    let spelled: String = path
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    // `core::thread_local!` does not exist and `core::compile_error!` is
    // refused conservatively, as is a leading `::`; a `std::` call also needs
    // `std` itself unbound.
    let qualified = spelled.strip_prefix("std::");
    let callee = qualified.unwrap_or(&spelled);
    if !super::module_tree::ITEM_MACROS_WITHOUT_MODULES.contains(&callee) {
        return false;
    }
    let spells_root = call.token_tree().is_some_and(|tree| {
        tree.syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .any(|token| {
                token.kind() == SyntaxKind::IDENT && token.text().trim_start_matches("r#") == root
            })
    });
    if spells_root {
        return false;
    }
    // Either the macro's own name or, for a `std::` call, the crate name `std`.
    let rebindable = |text: &str| {
        let text = text.trim_start_matches("r#");
        text == callee || (qualified.is_some() && text == "std")
    };
    let names_callee = |name: Option<ast::Name>| name.is_some_and(|name| rebindable(name.text()));
    // A same-named macro definition anywhere in the file is refused: a nested
    // `#[macro_export]` one lands in the crate root's path scope.
    let defines_callee = file.descendants().any(|node| {
        ast::MacroRules::cast(node.clone())
            .map(|rules| rules.name())
            .or_else(|| ast::MacroDef::cast(node).map(|definition| definition.name()))
            .is_some_and(names_callee)
    });
    if defines_callee {
        return false;
    }
    // Otherwise only top-level items bind names in the root's scope; a nested
    // module's imports stay inside it unless `#[macro_use]` exports them.
    let mut globs = 0usize;
    for node in file.children() {
        if let Some(import) = ast::Use::cast(node.clone()) {
            let bindings = super::name_scope::use_item_bindings(&import);
            let opaque = bindings
                .imports
                .iter()
                .any(|import| matches!(import.binding, super::name_scope::UseBinding::Opaque));
            let binds_callee = bindings
                .imports
                .iter()
                .any(|import| rebindable(&import.bound))
                || (opaque
                    && import.syntax().descendants_with_tokens().any(|element| {
                        element.into_token().is_some_and(|token| {
                            token.kind() == SyntaxKind::IDENT && rebindable(token.text())
                        })
                    }));
            if binds_callee {
                return false;
            }
            globs += import
                .syntax()
                .descendants()
                .filter_map(ast::UseTree::cast)
                .filter(|tree| tree.star_token().is_some())
                .count();
        } else if let Some(module) = ast::Module::cast(node.clone())
            && names_callee(module.name())
        {
            return false;
        } else if let Some(krate) = ast::ExternCrate::cast(node.clone())
            && names_callee(krate.rename().and_then(|rename| rename.name()))
        {
            return false;
        } else if let Some(item) = ast::Item::cast(node)
            && item
                .attrs()
                .any(|attr| attr.syntax().text().to_string().contains("macro_use"))
        {
            return false;
        }
    }
    // The sibling glob itself is the one allowed glob.
    globs <= 1
}

/// An `extern crate other as std;` (or `core`, `alloc`) alias.
fn renames_standard_crate(node: &SyntaxNode) -> bool {
    ast::ExternCrate::cast(node.clone())
        .and_then(|item| item.rename())
        .and_then(|rename| rename.name())
        .is_some_and(|name| {
            matches!(
                name.text().trim_start_matches("r#"),
                "std" | "core" | "alloc"
            )
        })
}

// [`macro_binding_candidates`] is a stored over-approximation of this scan:
// a new site kind, or a wider existing one, must widen it too and bump
// `FILE_FACT_CACHE_SCHEMA_VERSION`, or cached candidates hide the new sites.
pub(crate) fn macro_binding_scan_needed(source: &str, trusted: &[&str]) -> bool {
    trusted.contains(&"json") && source.contains("serde_json")
        || trusted.contains(&"anyhow") && source.contains("anyhow")
        || trusted
            .iter()
            .any(|name| LEVELED_LOGGING_MACROS.contains(name))
            && (source.contains("tracing") || source.contains("log"))
        || source.contains("macro")
        || source.contains("use")
        || source.contains("extern")
        || source.contains("no_implicit_prelude")
        || source.contains('!')
}

type NamedMacroSites = Vec<(String, MacroBindingSite)>;

fn macro_binding_ambiguities(
    source: &str,
    packages: &BTreeSet<String>,
    trusted: &[&str],
    allowed_empty: &BTreeSet<String>,
    module_resolved: &dyn Fn(usize, &str) -> bool,
    drop_in_verified: &dyn Fn(&str) -> bool,
) -> Vec<(String, MacroBindingSite)> {
    macro_binding_ambiguity_sets(
        source,
        &|root| names_workspace_package(packages, root),
        trusted,
        allowed_empty,
        module_resolved,
        drop_in_verified,
        None,
    )
    .0
}

/// The binding sites of `trusted` in `source`, reading a call of any
/// `context` name as that standard macro unless this file binds it (#16462).
/// [`trusted_macro_binding_sites`] reads only `trusted` calls that way, so a
/// verified `anyhow!(format!(..))` elsewhere looks opaque to a query that
/// does not ask about `anyhow`, and its `format` token reads as a binding.
/// The `context` names' own sites decide which of their calls stay opaque;
/// they are not reported.
pub(crate) fn trusted_macro_binding_sites_in_context(
    source: &str,
    packages: &BTreeSet<String>,
    trusted: &[&str],
    context: &[&str],
    module_resolved: &dyn Fn(usize, &str) -> bool,
    drop_in_verified: &dyn Fn(&str) -> bool,
) -> Vec<(String, MacroBindingSite)> {
    let extra: Vec<&str> = context
        .iter()
        .copied()
        .filter(|name| !trusted.contains(name))
        .collect();
    if extra.is_empty() || !macro_binding_scan_needed(source, trusted) {
        return trusted_macro_binding_sites(
            source,
            packages,
            trusted,
            module_resolved,
            drop_in_verified,
        );
    }
    let Some(parse) = parse_clean_source_file(source) else {
        return trusted_macro_binding_sites(
            source,
            packages,
            trusted,
            module_resolved,
            drop_in_verified,
        );
    };
    let binding_free = BindingFreeFileIndex::collect(parse.tree().syntax());
    let names_interact = std::cell::Cell::new(false);
    let scan = |names: &[&str], known: &[&str], known_bound: &BoundNames| {
        macro_binding_sites_in_tree(
            source,
            &|root| names_workspace_package(packages, root),
            &ScanNames {
                trusted: names,
                known,
                known_bound,
                names_interact: &names_interact,
            },
            &BTreeSet::new(),
            module_resolved,
            drop_in_verified,
            &binding_free,
        )
    };
    let mut extra_bound = BoundNames::default();
    if macro_binding_scan_needed(source, &extra) {
        for (name, site) in scan(&extra, &extra, &BoundNames::default()) {
            if !confined_pass_through_site(&site) {
                extra_bound.insert(&name, site.scope_bytes);
            }
        }
    }
    let known: Vec<&str> = trusted.iter().copied().chain(extra).collect();
    scan(trusted, &known, &extra_bound)
}

/// Returns the admission union and per-name disclosure queries. Their trust
/// contexts differ; only the parse and binding-free wrapper index are shared.
pub(crate) fn trusted_macro_binding_site_sets(
    source: &str,
    packages: &BTreeSet<String>,
    trusted: &[&str],
    singleton_names: &[&str],
    module_resolved: &dyn Fn(usize, &str) -> bool,
    drop_in_verified: &dyn Fn(&str) -> bool,
) -> (NamedMacroSites, NamedMacroSites) {
    trusted_macro_binding_site_sets_asking(
        source,
        &|root| names_workspace_package(packages, root),
        trusted,
        singleton_names,
        module_resolved,
        drop_in_verified,
    )
}

/// [`trusted_macro_binding_site_sets`] with the workspace's packages behind a
/// question, so a stored scan can record which roots it asked about instead
/// of depending on the whole package list (#13738). `names_package` answers
/// as [`names_workspace_package`] does, the only way the scan reads them.
pub(crate) fn trusted_macro_binding_site_sets_asking(
    source: &str,
    names_package: &dyn Fn(&str) -> bool,
    trusted: &[&str],
    singleton_names: &[&str],
    module_resolved: &dyn Fn(usize, &str) -> bool,
    drop_in_verified: &dyn Fn(&str) -> bool,
) -> (NamedMacroSites, NamedMacroSites) {
    macro_binding_ambiguity_sets(
        source,
        names_package,
        trusted,
        &BTreeSet::new(),
        module_resolved,
        drop_in_verified,
        Some(singleton_names),
    )
}

fn macro_binding_ambiguity_sets(
    source: &str,
    names_package: &dyn Fn(&str) -> bool,
    trusted: &[&str],
    allowed_empty: &BTreeSet<String>,
    module_resolved: &dyn Fn(usize, &str) -> bool,
    drop_in_verified: &dyn Fn(&str) -> bool,
    singleton_names: Option<&[&str]>,
) -> (NamedMacroSites, NamedMacroSites) {
    if !macro_binding_scan_needed(source, trusted) {
        return (Vec::new(), Vec::new());
    }
    let Some(parse) = parse_clean_source_file(source) else {
        let site = MacroBindingSite {
            line: 0,
            kind: MacroBindingKind::Unparsed,
            scope: None,
            scope_bytes: None,
            // Another crate takes a macro this file may export only through an
            // import or a `#[macro_use] extern crate` of its own, which
            // reports its own site, or a glob, which cannot rebind a core
            // prelude macro (#23182).
            crate_local: true,
            module_local: false,
        };
        let union: NamedMacroSites = trusted
            .iter()
            .map(|name| ((*name).to_string(), site.clone()))
            .collect();
        let singletons = singleton_names
            .into_iter()
            .flatten()
            .filter(|name| macro_binding_scan_needed(source, &[name]))
            .map(|name| ((*name).to_string(), site.clone()))
            .collect();
        return (union, singletons);
    };
    let tree = parse.tree();
    let binding_free = BindingFreeFileIndex::collect(tree.syntax());
    let names_interact = std::cell::Cell::new(false);
    let scan = |names: &[&str], known: &[&str], known_bound: &BoundNames| {
        macro_binding_sites_in_tree(
            source,
            names_package,
            &ScanNames {
                trusted: names,
                known,
                known_bound,
                names_interact: &names_interact,
            },
            allowed_empty,
            module_resolved,
            drop_in_verified,
            &binding_free,
        )
    };
    let union = scan(trusted, trusted, &BoundNames::default());
    // #14115: a per-name query reads the other trusted macros as the union
    // scan does. A call to one is opaque only when that macro has a binding
    // site of its own in this file; otherwise `assert!(.. assert_eq!(..) ..)`
    // would be named as a wrapper that may define `assert_eq`, a site the
    // admission scan never reports.
    // A site with a scope binds the name only inside that scope, and a
    // mention confined to an audited pass-through call (#14116) rebinds
    // nothing at all, so neither makes the name's calls elsewhere in this
    // file opaque (#16053).
    let mut union_bound = BoundNames::default();
    for (name, site) in &union {
        if !confined_pass_through_site(site) {
            union_bound.insert(name, site.scope_bytes);
        }
    }
    // #11613: unless the names interacted in the union scan, a per-name query
    // of a trusted name would report its union sites again, so they are
    // picked out instead of reading the tree once more for each name.
    let union_answers_each_name = !names_interact.get();
    #[cfg(test)]
    let union_answers_each_name =
        union_answers_each_name && !SCAN_EACH_NAME.with(std::cell::Cell::get);
    let singletons = singleton_names
        .into_iter()
        .flatten()
        .filter(|name| macro_binding_scan_needed(source, &[name]))
        .flat_map(|name| {
            if union_answers_each_name && trusted.contains(name) {
                union
                    .iter()
                    .filter(|(bound, _)| bound == name)
                    .cloned()
                    .collect()
            } else if trusted.contains(name) {
                scan(&[name], trusted, &union_bound)
            } else {
                scan(&[name], &[name], &BoundNames::default())
            }
        })
        .collect();
    (union, singletons)
}

/// Whether `site` is a mention inside an audited pass-through call's
/// arguments: the only `MacroArgument` site the scan reports with a scope.
fn confined_pass_through_site(site: &MacroBindingSite) -> bool {
    matches!(site.kind, MacroBindingKind::MacroArgument(_)) && site.scope.is_some()
}

/// The names one binding-site scan reads. `trusted` are the names whose
/// sites are reported. `known` are the names whose calls are standard macros
/// unless bound: `trusted` itself for the admission union, the whole union
/// list for a per-name query, with `known_bound` the names the union found a
/// binding site for in this file.
struct ScanNames<'a> {
    trusted: &'a [&'a str],
    known: &'a [&'a str],
    known_bound: &'a BoundNames,
    /// Set when the scan reported a site for a name because of what another
    /// of the `trusted` names is: a macro named by one of them imports what
    /// it is given, or the fixpoint read a bound name's call as opaque.
    /// Otherwise a query of one of the names, with the same `known`, reports
    /// exactly this scan's sites of that name, in the same order.
    names_interact: &'a std::cell::Cell<bool>,
}

/// Trusted names with a binding site in one file, and where each binds: a
/// site without a scope binds the name for the whole file, a scoped site
/// (a definition or import inside a function body or block) only for calls
/// inside its byte span (#16053).
#[derive(Clone, Debug, Default)]
struct BoundNames {
    everywhere: BTreeSet<String>,
    within: BTreeSet<(String, u32, u32)>,
}

impl BoundNames {
    fn insert(&mut self, name: &str, scope_bytes: Option<(u32, u32)>) {
        match scope_bytes {
            Some((start, end)) => {
                self.within.insert((name.to_string(), start, end));
            }
            None => {
                self.everywhere.insert(name.to_string());
            }
        }
    }

    /// Whether a call of `name` starting at byte `at` reads a bound name.
    fn binds_at(&self, name: &str, at: u32) -> bool {
        self.everywhere.contains(name)
            || self
                .within
                .iter()
                .any(|(bound, start, end)| bound == name && (*start..*end).contains(&at))
    }

    /// Every bound name, wherever it binds: the conservative reading for a
    /// question that has no call position.
    fn names(&self) -> BTreeSet<String> {
        self.everywhere
            .iter()
            .cloned()
            .chain(self.within.iter().map(|(name, _, _)| name.clone()))
            .collect()
    }

    fn len(&self) -> usize {
        self.everywhere.len() + self.within.len()
    }
}

/// Whether `node` may take over the `tracing` or `log` root (#16420).
fn logging_root_rebound(node: &SyntaxNode) -> bool {
    #[cfg(test)]
    LOGGING_ROOT_CHECKS.with(|count| count.set(count.get() + 1));
    LOGGING_CRATES
        .iter()
        .any(|krate| crate_namespace_rebound(node, krate))
        || item_macro_names_root(node, LOGGING_CRATES)
}

#[cfg(test)]
thread_local! {
    static LOGGING_ROOT_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Test witness (#18222): how many nodes [`logging_root_rebound`] read.
#[cfg(test)]
pub(crate) fn take_logging_root_checks() -> usize {
    LOGGING_ROOT_CHECKS.with(|count| count.replace(0))
}

/// Whether `root` is the crate name of a package in `packages` (its `-`
/// read as `_`). Every `use` item of every per-name scan asks it (#18222),
/// so it reads only the packages whose names start with the root's text
/// before its first `_`: a matching package name must carry exactly those
/// bytes, since only a root's `_` can stand for a package's `-`. Normalizing every package name
/// per ask cost one allocation per package per `use` item per scan.
pub(crate) fn names_workspace_package(packages: &BTreeSet<String>, root: &str) -> bool {
    // A normalized package name holds no `-`, so a root spelling one never
    // matches.
    if root.contains('-') {
        return false;
    }
    let prefix = root.split('_').next().unwrap_or(root);
    packages
        .range::<str, _>((
            std::ops::Bound::Included(prefix),
            std::ops::Bound::Unbounded,
        ))
        .take_while(|package| package.starts_with(prefix))
        .any(|package| {
            package.len() == root.len()
                && package
                    .bytes()
                    .zip(root.bytes())
                    .all(|(have, want)| have == want || have == b'-' && want == b'_')
        })
}

// Whole-tree scans `macro_binding_sites_in_tree` did on this thread.
#[cfg(test)]
thread_local! {
    static BINDING_SITE_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Read the tree for each name even where the union scan answers it.
    static SCAN_EACH_NAME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn macro_binding_sites_in_tree(
    source: &str,
    names_package: &dyn Fn(&str) -> bool,
    names: &ScanNames<'_>,
    allowed_empty: &BTreeSet<String>,
    module_resolved: &dyn Fn(usize, &str) -> bool,
    drop_in_verified: &dyn Fn(&str) -> bool,
    binding_free: &BindingFreeFileIndex,
) -> NamedMacroSites {
    #[cfg(test)]
    BINDING_SITE_SCANS.with(|scans| scans.set(scans.get() + 1));
    let (trusted, known, known_bound) = (names.trusted, names.known, names.known_bound);
    let mut ambiguous = Vec::new();
    // #14116: argument mentions an audited pass-through call confines. They
    // join `ambiguous` after the fixpoint, which reads only real rebindings.
    let mut confined_sites = Vec::new();
    let all = |line: usize, kind: MacroBindingKind, crate_local: bool| {
        trusted
            .iter()
            .map(|name| {
                (
                    (*name).to_string(),
                    MacroBindingSite {
                        line,
                        kind: kind.clone(),
                        scope: None,
                        scope_bytes: None,
                        crate_local,
                        module_local: false,
                    },
                )
            })
            .collect::<Vec<_>>()
    };
    // Built only when a binding site is found, which most files lack.
    let lines = std::cell::OnceCell::new();
    let line_of = |node: &SyntaxNode| {
        lines
            .get_or_init(|| LineIndex::new(source))
            .line(node.text_range().start())
    };
    let scope_of = |item: Option<SyntaxNode>| {
        item.map(|item| {
            let range = item.text_range();
            let lines = lines.get_or_init(|| LineIndex::new(source));
            (
                (
                    lines.line(range.start()),
                    lines.line_for_range_end(range.end()),
                ),
                (u32::from(range.start()), u32::from(range.end())),
            )
        })
    };
    // A workspace package, a module of this file, or an alias (`use x as ..`,
    // `extern crate x as ..`) that takes a drop-in crate's name can export a
    // different `assert_eq!` under that path. A leading `::` names an extern
    // crate, which no module can shadow; an `extern crate` alias still can.
    let drop_in_shadowed = |root: &str, external: bool| {
        let named = |name: ast::Name| name.text().trim_start_matches("r#") == root;
        names_package(root)
            || binding_free.site_nodes.iter().cloned().any(|node| {
                ast::Rename::cast(node.clone())
                    .and_then(|rename| rename.name())
                    .is_some_and(named)
                    || !external
                        && ast::Module::cast(node)
                            .and_then(|module| module.name())
                            .is_some_and(named)
            })
    };
    // The names a plain import (no glob, or a list naming `self`) binds
    // anywhere in the file. Every `use std::..` item asks whether its root is
    // among them, so the one tree walk is shared instead of repeated per item.
    let plain_imports = std::cell::OnceCell::new();
    let plain_import_names = || -> &BTreeSet<String> {
        plain_imports.get_or_init(|| {
            binding_free
                .uses
                .iter()
                .filter(|item| {
                    item.star_token().is_none()
                        && item.use_tree_list().is_none_or(|list| {
                            // `use other::std::{self}` binds `std` too.
                            list.use_trees()
                                .any(|leaf| leaf.syntax().text().to_string().trim() == "self")
                        })
                })
                .filter_map(|item| {
                    item.path()
                        .and_then(|path| path.segment())
                        .and_then(|segment| segment.name_ref())
                        .map(|name| name.text().trim_start_matches("r#").to_string())
                })
                .collect()
        })
    };
    // RIPR-SPEC-0369: an exact verification-prelude glob exports no
    // assertion macro, so it cannot rebind a trusted name. A plain import
    // that binds the root name (`use other::vstd;`) takes the path over for
    // the module, as for the standard roots; an absolute `::vstd` path still
    // names the extern crate. The glob scan and the bare `proptest!` it
    // confines (#14116) read the same admission.
    let prelude_glob_admitted = |import: &ast::Use, item: &ast::UseTree| {
        let Some(root) = import
            .use_tree()
            .and_then(|tree| tree.path())
            .map(|path| path.syntax().text().to_string())
        else {
            return false;
        };
        let external = root.trim_start().starts_with("::");
        let root = root
            .trim_start_matches("::")
            .split("::")
            .next()
            .unwrap_or("")
            .trim();
        item.star_token().is_some()
            && is_assertion_free_prelude_glob(item)
            && !drop_in_shadowed(root, external)
            && (external || !plain_import_names().contains(root))
            && drop_in_verified(root)
    };
    // #18222: whether every out-of-line `mod` of this file resolves to an
    // indexed file. Each private file-level foreign glob asks it, so it is
    // answered once per scan from the collected modules instead of a walk of
    // the whole tree per glob.
    let out_of_line_modules_resolved = std::cell::OnceCell::new();
    // Whether every out-of-line module of this file resolves to an indexed
    // file. `modules` holds every module of this file's tree in the same
    // preorder.
    let modules_resolved = || {
        *out_of_line_modules_resolved.get_or_init(|| {
            binding_free
                .modules
                .iter()
                .cloned()
                .filter_map(ast::Module::cast)
                .filter(|module| module.item_list().is_none())
                .all(|module| {
                    module
                        .mod_token()
                        .zip(module.name())
                        .is_some_and(|(token, name)| {
                            let line = lines
                                .get_or_init(|| LineIndex::new(source))
                                .line(token.text_range().start());
                            module_resolved(line, &format!("mod {};", name.text()))
                        })
                })
        })
    };
    let queries_logging = trusted
        .iter()
        .any(|name| LEVELED_LOGGING_MACROS.contains(name));
    for node in &binding_free.site_nodes {
        // `extern crate other as std;` at a crate root rebinds the name for
        // every file, so a standard-root glob elsewhere cannot be trusted.
        // `extern crate self as std;` names this crate, whose exported macros
        // the workspace scan already reports, so it imports nothing foreign.
        // `extern crate core as std;` (the common `no_std` shim) aliases one
        // standard crate to another, so every standard macro it can bring is
        // still the standard one, unless the manifest renames that crate.
        if let Some(krate) = ast::ExternCrate::cast(node.clone())
            && krate.name_ref().is_some_and(|name| {
                let name = name.text();
                let name = name.trim_start_matches("r#");
                name != "self"
                    && !(matches!(name, "std" | "core" | "alloc") && drop_in_verified(name))
            })
            && let Some(rename) = krate.rename()
            && rename.name().is_some_and(|name| {
                matches!(
                    name.text().trim_start_matches("r#"),
                    "std" | "core" | "alloc"
                )
            })
        {
            ambiguous.extend(all(line_of(node), MacroBindingKind::Import, false));
        }
        // An extern-crate alias or module in another file can defeat this
        // import's root even when that file never mentions `json` itself.
        if trusted.contains(&"json") && json_root_may_be_rebound(node) {
            ambiguous.push((
                "json".to_string(),
                MacroBindingSite {
                    line: line_of(node),
                    kind: MacroBindingKind::Import,
                    scope: None,
                    scope_bytes: None,
                    crate_local: false,
                    module_local: false,
                },
            ));
        }
        // #16420: a module, rename or foreign import named `tracing` or
        // `log` may take over the root a bare logging import names, and so
        // may an item-position macro call whose tokens name either root
        // (`cfg_if! { if #[cfg(unix)] { use compat as tracing; } }`), since
        // its expansion is not read. Only a query naming a logging macro can
        // report this site, so the others skip the per-node check (#18222).
        if queries_logging && logging_root_rebound(node) {
            for name in trusted
                .iter()
                .copied()
                .filter(|name| LEVELED_LOGGING_MACROS.contains(name))
            {
                ambiguous.push((
                    name.to_string(),
                    MacroBindingSite {
                        line: line_of(node),
                        kind: MacroBindingKind::Import,
                        scope: None,
                        scope_bytes: None,
                        crate_local: false,
                        module_local: false,
                    },
                ));
            }
        }
        if trusted.contains(&"anyhow") && crate_namespace_rebound(node, "anyhow") {
            ambiguous.push((
                "anyhow".to_string(),
                MacroBindingSite {
                    line: line_of(node),
                    kind: MacroBindingKind::Import,
                    scope: None,
                    scope_bytes: None,
                    crate_local: false,
                    module_local: false,
                },
            ));
        }
        // #14116: a local `proptest!` that pastes its caller's tokens may
        // replace the audited one for every call in its textual scope,
        // including calls in modules declared below it in other files, so
        // the call-range confinement below would not hold there. Textual
        // scope never leaves the crate; an exported definition can reach
        // another crate only through an import the calling file shows, which
        // the audit of that call reads (#23182).
        if redefines_pass_through_wrapper(node) {
            let wrapper = ast::MacroRules::cast(node.clone())
                .and_then(|item| item.name())
                .or_else(|| ast::MacroDef::cast(node.clone()).and_then(|item| item.name()))
                .map(|name| name.text().trim_start_matches("r#").to_string())
                .unwrap_or_default();
            ambiguous.extend(all(
                line_of(node),
                MacroBindingKind::WrapperRedefinition(wrapper),
                true,
            ));
        }
        let definition = ast::MacroRules::cast(node.clone())
            .and_then(|item| item.name())
            .or_else(|| ast::MacroDef::cast(node.clone()).and_then(|item| item.name()));
        if let Some(name) = definition {
            let name = name.text().to_string();
            let name = name.trim_start_matches("r#");
            let admitted_declaration = allowed_empty.contains(name)
                && ast::MacroRules::cast(node.clone()).is_some_and(|item| empty_catch_all(&item));
            if trusted.contains(&name) && !admitted_declaration {
                let line = line_of(node);
                let scoped = scope_of(textual_scope(node));
                ambiguous.push((
                    name.to_string(),
                    MacroBindingSite {
                        line,
                        kind: MacroBindingKind::Definition,
                        scope: scoped.map(|(lines, _)| lines),
                        scope_bytes: scoped.map(|(_, bytes)| bytes),
                        crate_local: !is_exported_macro(node),
                        module_local: false,
                    },
                ));
            }
        }
        if let Some(body) = macro_body_bindings(
            node,
            &|name| trusted.contains(&name),
            // The same rule as a `use` item outside a macro: a verified,
            // unshadowed drop-in import keeps the assertion's meaning (#8149).
            &|root, name, external| {
                drop_in_crates(name).contains(&root)
                    && !drop_in_shadowed(root, external)
                    && drop_in_verified(root)
            },
        ) {
            let macro_name = ast::MacroRules::cast(node.clone())
                .and_then(|item| item.name())
                .or_else(|| ast::MacroDef::cast(node.clone()).and_then(|item| item.name()))
                .map(|name| name.text().to_string())
                .unwrap_or_default();
            let fragment = body
                .binds_fragment
                .filter(|_| trusted.contains(&macro_name.trim_start_matches("r#")));
            if body.any.is_none() && fragment.is_some() {
                names.names_interact.set(true);
            }
            if let Some(binding) = body.any.or(fragment) {
                // The expansion lands wherever the macro is in scope, so a
                // private macro's glob, `#[macro_use]` or
                // `no_implicit_prelude` body stays in its own target root,
                // like a direct site there; an exported macro, or one whose
                // body exports another, reaches other crates.
                let crate_local = !body.exports && !is_exported_macro(node);
                return all(
                    line_of(node),
                    MacroBindingKind::BodyBindsAny {
                        macro_name,
                        binding,
                    },
                    crate_local,
                );
            }
            // The expansion lands wherever the macro is invoked, so no
            // textual scope bounds it, and an exported macro or a
            // `#[macro_export]` in the body reaches other crates.
            let crate_local = !body.exports && !is_exported_macro(node);
            let mut names_in_body = body.names;
            if let Some(binding) = body.glob {
                let kind = MacroBindingKind::BodyGlob {
                    macro_name: macro_name.clone(),
                    binding,
                };
                ambiguous.extend(
                    all(line_of(node), kind, crate_local)
                        .into_iter()
                        .filter(|(name, _)| !is_core_prelude_macro(name)),
                );
                names_in_body.retain(|name| is_core_prelude_macro(name));
            }
            for name in names_in_body {
                ambiguous.push((
                    name,
                    MacroBindingSite {
                        line: line_of(node),
                        kind: MacroBindingKind::MacroBody(macro_name.clone()),
                        scope: None,
                        scope_bytes: None,
                        crate_local,
                        module_local: false,
                    },
                ));
            }
        }
        if let Some(attr) = ast::Attr::cast(node.clone()) {
            let words: Vec<_> = attr
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .collect();
            if words
                .iter()
                .any(|token| token.text().trim_start_matches("r#") == "no_implicit_prelude")
            {
                // It holds for the module that carries it and the modules
                // below, all of them this file's own or its descendants
                // (#23308).
                let confined = modules_resolved();
                ambiguous.extend(
                    all(line_of(node), MacroBindingKind::NoImplicitPrelude, true)
                        .into_iter()
                        .map(|(name, mut site)| {
                            site.module_local = confined;
                            (name, site)
                        }),
                );
                continue;
            }
            if words
                .iter()
                .any(|token| token.text().trim_start_matches("r#") == "macro_use")
            {
                let module = attr.syntax().parent().and_then(ast::Module::cast);
                let resolved = module.as_ref().is_some_and(|module| {
                    module.item_list().is_some()
                        || module
                            .mod_token()
                            .zip(module.name())
                            .is_some_and(|(token, name)| {
                                let line = lines
                                    .get_or_init(|| LineIndex::new(source))
                                    .line(token.text_range().start());
                                module_resolved(line, &format!("mod {};", name.text()))
                            })
                });
                // `#[macro_use] extern crate std;` (the `no_std` crate's
                // `std` feature gate), `core` or `alloc`: the crate's exported
                // macros are the standard ones (`alloc` exports `vec!` and
                // `format!`), so it cannot rebind a trusted name. Like the
                // standard alias (#14390), this holds only while the manifest
                // proves the root is the standard crate. `alloc` takes the
                // proof a plain `use alloc::vec;` takes (#15263, #20652).
                let standard_extern_crate = attr
                    .syntax()
                    .parent()
                    .and_then(ast::ExternCrate::cast)
                    .and_then(|krate| krate.name_ref())
                    .is_some_and(|name| {
                        let name = name.text();
                        let name = name.trim_start_matches("r#");
                        match name {
                            "std" | "core" => drop_in_verified(name),
                            "alloc" => drop_in_verified(
                                crate::analysis::facts::drop_in::ALLOC_MACRO_IMPORT_ROOT,
                            ),
                            _ => false,
                        }
                    });
                // #21534: a registry crate whose exported macros were audited
                // (`#[macro_use] extern crate anyhow;`) exports no trusted name,
                // so it cannot rebind one. The manifest and lock must prove the
                // package and an audited version; a renamed or attributed
                // import keeps the refusal.
                let audited_extern_crate = attr
                    .syntax()
                    .parent()
                    .and_then(ast::ExternCrate::cast)
                    .filter(|krate| krate.rename().is_none() && krate.attrs().count() == 1)
                    .and_then(|krate| krate.name_ref())
                    .and_then(|name| {
                        crate::analysis::facts::drop_in::macro_use_exports_key(
                            name.text().trim_start_matches("r#"),
                        )
                    })
                    .is_some_and(|key| drop_in_verified(&key));
                if standard_extern_crate || audited_extern_crate {
                    continue;
                }
                if !resolved {
                    let item = attr
                        .syntax()
                        .parent()
                        .map(|parent| item_head(&parent))
                        .unwrap_or_default();
                    let line = attr
                        .syntax()
                        .parent()
                        .map_or_else(|| line_of(node), |parent| item_line(&parent, source));
                    // `#[macro_use] extern crate` only imports into this crate. A
                    // macro that an unresolved `#[macro_use] mod` exports reaches
                    // another crate as one of an unparsed file does (#23182).
                    let mut sites = all(line, MacroBindingKind::MacroUse(item.clone()), true);
                    for (name, site) in &mut sites {
                        if let Some(krate) = literal_macro_use_crate(&attr, name) {
                            site.kind = MacroBindingKind::ExternMacroUse {
                                item: item.clone(),
                                krate,
                            };
                        }
                    }
                    ambiguous.extend(sites);
                    continue;
                }
            }
        }
        if let Some(call) = ast::MacroCall::cast(node.clone())
            && item_position_include(&call)
        {
            // A `macro_rules!` the included file defines stays in this crate;
            // a `#[macro_export]` one reaches another crate only through an
            // import there (its own site) or a glob, which cannot rebind a
            // core prelude macro, so the site is crate-local. The scan goes on:
            // a consumer may clear this site alone (#16197), so a binding the
            // file spells beside it must still be seen (#23157).
            ambiguous.extend(all(line_of(node), MacroBindingKind::Included, true));
            continue;
        }
        if let Some(call) = ast::MacroCall::cast(node.clone())
            && let Some(path) = call.path()
            && !is_trusted_macro(&path.syntax().text().to_string(), known)
            && let Some(tree) = call.token_tree()
        {
            let tokens: Vec<_> = tree
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(macro_argument_content_token)
                .collect();
            // An attribute in the arguments is only tokens to the parser,
            // but the expansion may apply it to an item (`wrap! {
            // #[no_implicit_prelude] mod tests; }`).
            if let Some(attribute) = binding_attribute(&tokens) {
                // The one exception (#5993): a verified registry
                // `cfg_if::cfg_if!` emits its branch items as written, so a
                // `#[macro_use] mod NAME;` there is that item written
                // directly, admitted like it when the module file resolves.
                // Everything else the macro's arguments mention is still
                // judged below.
                let wrapper = path.syntax().text().to_string();
                let wrapper: String = wrapper.chars().filter(|c| !c.is_whitespace()).collect();
                let external = wrapper.starts_with("::");
                // The module file is looked up beside the declaring file, so
                // the call must sit at the file's top level: inside an inline
                // module (`mod inner { cfg_if! { .. } }`, `#[path]` included)
                // the file is `inner/NAME.rs`, which that lookup does not
                // model. An import or glob that could bind `cfg_if` to
                // something else, or an `include!` that could add such a
                // binding unseen, keeps the attribute ambiguous.
                let top_level = node
                    .parent()
                    .is_some_and(|parent| parent.kind() == ra_ap_syntax::SyntaxKind::SOURCE_FILE);
                // Only a top-level `use` scopes with the call; one inside a
                // module or body binds in that scope alone.
                let cfg_if_rebindable = binding_free
                    .uses
                    .iter()
                    .filter(|item| {
                        item.syntax()
                            .ancestors()
                            .find_map(ast::Use::cast)
                            .is_some_and(|item| {
                                item.syntax().parent().is_some_and(|parent| {
                                    parent.kind() == ra_ap_syntax::SyntaxKind::SOURCE_FILE
                                })
                            })
                    })
                    .any(|item| {
                        item.star_token().is_some()
                            || item
                                .syntax()
                                .descendants_with_tokens()
                                .filter_map(|element| element.into_token())
                                .any(|token| token.text().trim_start_matches("r#") == "cfg_if")
                    })
                    || binding_free.calls.iter().any(|call| {
                        call.path()
                            .and_then(|path| path.segment())
                            .and_then(|segment| segment.name_ref())
                            .is_some_and(|name| name.text() == "include")
                    })
                    // A user macro invoked at item position (top level or in
                    // a module) can expand to `use ..::cfg_if;` or `mod
                    // cfg_if`, which exist only as token trees here. Any
                    // such invocation other than a `cfg_if::cfg_if!` block
                    // that never names `cfg_if` itself keeps the attribute
                    // ambiguous.
                    || binding_free.calls.iter().any(|other| {
                        let item_position = other.syntax().parent().is_some_and(|parent| {
                            matches!(
                                parent.kind(),
                                ra_ap_syntax::SyntaxKind::SOURCE_FILE
                                    | ra_ap_syntax::SyntaxKind::ITEM_LIST
                            )
                        });
                        if !item_position {
                            return false;
                        }
                        let path: String = other
                            .path()
                            .map(|path| path.syntax().text().to_string())
                            .unwrap_or_default()
                            .chars()
                            .filter(|c| !c.is_whitespace())
                            .collect();
                        let is_cfg_if_call =
                            matches!(path.trim_start_matches("::"), "cfg_if::cfg_if");
                        !is_cfg_if_call
                            || other.token_tree().is_some_and(|tree| {
                                tree.syntax()
                                    .descendants_with_tokens()
                                    .filter_map(|element| element.into_token())
                                    .any(|token| token.text().trim_start_matches("r#") == "cfg_if")
                            })
                    });
                let cfg_if_admitted = matches!(wrapper.trim_start_matches("::"), "cfg_if::cfg_if")
                    && top_level
                    && !cfg_if_rebindable
                    && !drop_in_shadowed("cfg_if", external)
                    && drop_in_verified("cfg_if")
                    && cfg_if_macro_use_modules(&tree).is_some_and(|modules| {
                        modules.iter().all(|(offset, name)| {
                            let line = lines.get_or_init(|| LineIndex::new(source)).line(*offset);
                            module_resolved(line, &cfg_if_module_declaration(name))
                        })
                    });
                if !cfg_if_admitted && macro_use_only_on_extern_crates(&tokens) {
                    // `extern crate` puts the macros in this crate's own
                    // prelude, which nothing exports, so tests in other
                    // packages keep the standard macros (as for the same item
                    // outside a macro). The rest of the arguments are still
                    // judged below.
                    ambiguous.extend(all(
                        line_of(node),
                        MacroBindingKind::ArgumentAttribute {
                            wrapper: path.syntax().text().to_string(),
                            attribute: attribute.to_string(),
                        },
                        true,
                    ));
                } else if !cfg_if_admitted {
                    ambiguous.extend(all(
                        line_of(node),
                        MacroBindingKind::ArgumentAttribute {
                            wrapper: path.syntax().text().to_string(),
                            attribute: attribute.to_string(),
                        },
                        // The expansion may export what it defines.
                        false,
                    ));
                }
            }
            // Every mention counts, a plain `assert_eq!(..)` included: to the
            // macro it is only tokens, and `define!(assert_eq!(mod tests;))`
            // can emit `macro_rules! assert_eq` together with the module whose
            // tests then use it. The one exception is a wrapper whose only
            // definition this file shows and whose expansion cannot bind a
            // name at all (#6648).
            if binding_free_local_wrapper(binding_free, &call, &tokens, known) {
                continue;
            }
            // An accepted identity invocation over literal `fn` items binds
            // nothing; its tests are scanned from their own expansion
            // (#8999).
            if binding_free
                .passthrough
                .contains(&call.syntax().text_range().start())
            {
                continue;
            }
            // #14116: an audited pass-through wrapper pastes its arguments
            // only into function bodies and expressions, so what they can
            // bind stays inside the call's own text.
            let names_the_prelude = || {
                bare_proptest_names_the_prelude(&call, binding_free, &|name| {
                    plain_import_names().contains(name)
                }) && proptest_prelude_glob_reaches(&call, &prelude_glob_admitted)
            };
            let confined = audited_pass_through_call(&call, &tree, &tokens, known)
                .filter(|(wrapper, nested)| {
                    // A nested `proptest::prop_*` call needs the `proptest`
                    // root proved for its own spelling, as an outer one does.
                    let verified_root = |krate: &str, external: bool| {
                        !drop_in_shadowed(krate, external)
                            && (external || !plain_import_names().contains(krate))
                            && drop_in_verified(krate)
                    };
                    !pass_through_names_imported(binding_free)
                        && (!nested.qualified_relative || verified_root("proptest", false))
                        && (!nested.qualified_external || verified_root("proptest", true))
                        && (!nested.json_relative || verified_root("serde_json", false))
                        && (!nested.json_external || verified_root("serde_json", true))
                        && match wrapper {
                            PassThroughCall::Qualified { krate, external } => {
                                !drop_in_shadowed(krate, *external)
                                    && (*external || !plain_import_names().contains(*krate))
                                    && drop_in_verified(krate)
                                    // A nested bare `prop_*` call trusted by
                                    // name must name the audited prelude's
                                    // macro.
                                    && (!nested.bare_wrapper || names_the_prelude())
                            }
                            PassThroughCall::BareProptest => names_the_prelude(),
                            PassThroughCall::StandardPin { root } => {
                                // A bare `pin!` takes its root from the one
                                // import that names it.
                                root.or_else(|| bare_pin_import(&call, binding_free))
                                    .is_some_and(|(root, external)| {
                                        !drop_in_shadowed(root, external)
                                            && (external || !plain_import_names().contains(root))
                                            // No manifest binds `std` or
                                            // `core` to another package.
                                            && drop_in_verified(root)
                                    })
                                    && (!nested.bare_wrapper || names_the_prelude())
                            }
                        }
                })
                .and_then(|_| scope_of(Some(call.syntax().clone())));
            for token in &tokens {
                let name = token.text().trim_start_matches("r#");
                if trusted.contains(&name)
                    && macro_binding_ambiguity_token_may_bind_name(token, Some(&call))
                {
                    let line = line_of(node);
                    // A confined mention rebinds nothing outside the call, so
                    // it stays out of the fixpoint's bound names below.
                    let sites = if confined.is_some() {
                        &mut confined_sites
                    } else {
                        &mut ambiguous
                    };
                    sites.push((
                        name.to_string(),
                        MacroBindingSite {
                            line,
                            kind: MacroBindingKind::MacroArgument(path.syntax().text().to_string()),
                            scope: confined.map(|(lines, _)| lines),
                            scope_bytes: confined.map(|(_, bytes)| bytes),
                            crate_local: confined.is_some(),
                            module_local: false,
                        },
                    ));
                }
            }
        }
        if let Some(import) = ast::Use::cast(node.clone()) {
            let Some(tree) = import.use_tree() else {
                return all(line_of(node), MacroBindingKind::Unparsed, true);
            };
            let private = import.visibility().is_none();
            let root = tree
                .path()
                .map(|path| path.syntax().text().to_string())
                .unwrap_or_default();
            let external = root.trim_start().starts_with("::");
            let root = root
                .trim_start_matches("::")
                .split("::")
                .next()
                .unwrap_or("")
                .trim();
            let own = matches!(root, "crate" | "self" | "super") || names_package(root);
            // #8388: a glob rooted at the standard crates (`use
            // core::simd::prelude::*`) names only items the standard library
            // defines, and its one `assert_eq!` is the standard macro, so it
            // cannot rebind a trusted name. A workspace package, module or
            // alias taking the root's name can, which `drop_in_shadowed`
            // already answers for the drop-in crates; that case, and every
            // glob from any other root, stays a foreign glob.
            // A plain import that binds the root name (`use crate::other::std;`)
            // also takes it over for the module; `use x as std` is a rename
            // and is caught by `drop_in_shadowed`.
            let root_imported = || plain_import_names().contains(root);
            let standard_root = matches!(root, "std" | "core" | "alloc") && !root_imported();
            // #9676: a path in module M resolves its first segment only against
            // M's own items and the extern prelude, never an enclosing module's
            // (`mod core { pub use core::*; }` globs the real `core` although a
            // module named `core` exists in the file). Admit a glob that is a
            // direct item of an inline module when that module's own items
            // cannot bind the root name; any macro-emitted or ambiguous item
            // keeps the whole-file refusal.
            let module_local_standard_root = || {
                let Some(list) = import
                    .syntax()
                    .parent()
                    .and_then(ast::ItemList::cast)
                    .filter(|list| {
                        list.syntax()
                            .parent()
                            .is_some_and(|p| ast::Module::can_cast(p.kind()))
                    })
                else {
                    return false;
                };
                let named = |name: Option<ast::Name>| {
                    name.is_some_and(|name| name.text().trim_start_matches("r#") == root)
                };
                matches!(root, "std" | "core" | "alloc")
                    && !names_package(root)
                    && !list.syntax().children().any(|child| {
                        if child == *import.syntax() {
                            return false;
                        }
                        if let Some(module) = ast::Module::cast(child.clone()) {
                            return named(module.name());
                        }
                        if let Some(krate) = ast::ExternCrate::cast(child.clone()) {
                            return krate.name_ref().is_some_and(|n| n.text() == root)
                                || named(krate.rename().and_then(|r| r.name()));
                        }
                        if let Some(other) = ast::Use::cast(child.clone()) {
                            return other
                                .syntax()
                                .descendants()
                                .filter_map(ast::UseTree::cast)
                                .any(|leaf| {
                                    if leaf.star_token().is_some() {
                                        return false;
                                    }
                                    if let Some(rename) = leaf.rename() {
                                        return named(rename.name());
                                    }
                                    let last = leaf
                                        .path()
                                        .and_then(|path| path.segment())
                                        .and_then(|segment| segment.name_ref());
                                    match leaf.use_tree_list() {
                                        None => last.is_some_and(|n| n.text() == root),
                                        Some(inner) => {
                                            last.is_some_and(|n| n.text() == root)
                                                && inner.use_trees().any(|t| {
                                                    t.syntax().text().to_string().trim() == "self"
                                                })
                                        }
                                    }
                                });
                        }
                        // Item-position macro calls may emit any binding.
                        ast::MacroCall::can_cast(child.kind())
                            || ast::AnyHasName::cast(child.clone())
                                .is_some_and(|item| named(item.name()))
                    })
            };
            for item in tree.syntax().descendants().filter_map(ast::UseTree::cast) {
                if item.star_token().is_some()
                    && matches!(root, "std" | "core" | "alloc")
                    && (standard_root && !drop_in_shadowed(root, external)
                        || module_local_standard_root())
                    && drop_in_verified(root)
                {
                    continue;
                }
                if prelude_glob_admitted(&import, &item) {
                    continue;
                }
                if item.star_token().is_some()
                    && !own
                    && !glob_is_root_sibling_module(&import, &item, root)
                {
                    let path = import.syntax().text().to_string();
                    let line = line_of(node);
                    let Some((scope, scope_bytes)) = scope_of(import_scope(&import)) else {
                        // A private file-level glob is visible only in this
                        // module and its descendants (`module_local`). Its
                        // descendants are the modules this file declares, so
                        // every out-of-line declaration must resolve to an
                        // indexed file; one that does not may lead to a test
                        // the module edges cannot place beneath this file.
                        let confined = private && modules_resolved();
                        ambiguous.extend(
                            all(line, MacroBindingKind::ForeignGlob(path), private)
                                .into_iter()
                                .filter(|(name, _)| !is_core_prelude_macro(name))
                                .map(|(name, mut site)| {
                                    site.module_local = confined;
                                    (name, site)
                                }),
                        );
                        continue;
                    };
                    ambiguous.extend(
                        trusted
                            .iter()
                            .filter(|name| !is_core_prelude_macro(name))
                            .map(|name| {
                                (
                                    (*name).to_string(),
                                    MacroBindingSite {
                                        line,
                                        kind: MacroBindingKind::ForeignGlob(path.clone()),
                                        scope: Some(scope),
                                        scope_bytes: Some(scope_bytes),
                                        crate_local: private,
                                        module_local: false,
                                    },
                                )
                            }),
                    );
                    continue;
                }
                let name = if let Some(rename) = item.rename() {
                    rename.name().map(|name| name.text().to_string())
                } else if item.use_tree_list().is_none() {
                    item.path()
                        .and_then(|path| path.segment())
                        .and_then(|segment| segment.name_ref())
                        .map(|name| name.text().to_string())
                } else {
                    None
                };
                if let Some(name) = name {
                    let name = name.trim_start_matches("r#");
                    // #16388: a rootless group (`use {anyhow::anyhow, ..};`)
                    // has no outer path, so each leaf is verified against its
                    // own first segment, as if it were imported alone.
                    let leaf_root;
                    let (root, external) = if root.is_empty() {
                        leaf_root = use_tree_segments(&item)
                            .into_iter()
                            .next()
                            .unwrap_or_default();
                        // The root and its `::` qualifier both come from the
                        // outermost path-bearing tree (`{::krate::{name}}`).
                        let leaf_external = item
                            .syntax()
                            .ancestors()
                            .filter_map(ast::UseTree::cast)
                            .filter_map(|tree| tree.path())
                            .last()
                            .and_then(|path| {
                                path.syntax()
                                    .descendants_with_tokens()
                                    .filter_map(|element| element.into_token())
                                    .find(|token| !token.kind().is_trivia())
                            })
                            .is_some_and(|token| token.kind() == ra_ap_syntax::T![::]);
                        (leaf_root.as_str(), leaf_external)
                    } else {
                        (root, external)
                    };
                    let kind = if !trusted.contains(&name) {
                        None
                    } else if item.rename().is_none()
                        && standard_root
                        && is_standard_macro_import(&item, name)
                        && !drop_in_shadowed(root, external)
                        && drop_in_verified(if root == "alloc" {
                            crate::analysis::facts::drop_in::ALLOC_MACRO_IMPORT_ROOT
                        } else {
                            root
                        })
                    {
                        // #15263: `use std::vec;` / `use alloc::vec;` names
                        // the standard macro itself, like a standard-root glob.
                        None
                    } else if item.rename().is_none() && imports_bare_drop_in_crate(&item, name) {
                        // `use anyhow;` names the extern crate, which lives in
                        // the type namespace only and binds no macro (#10357).
                        None
                    } else if !is_drop_in_assertion(&item, name)
                        || drop_in_shadowed(root, external)
                        // A plain import that binds a standard root's name
                        // (`use foreign::std;`) takes the root over for this
                        // file, as it does for a standard-root glob.
                        || !external
                            && matches!(root, "std" | "core")
                            && plain_import_names().contains(root)
                    {
                        Some(MacroBindingKind::Import)
                    } else if !drop_in_verified(root) {
                        // Cargo can bind the crate name to another package.
                        Some(MacroBindingKind::UnverifiedDropIn(root.to_string()))
                    } else {
                        None
                    };
                    if let Some(kind) = kind {
                        let line = line_of(node);
                        let scoped = scope_of(import_scope(&import));
                        ambiguous.push((
                            name.to_string(),
                            MacroBindingSite {
                                line,
                                kind,
                                scope: scoped.map(|(lines, _)| lines),
                                scope_bytes: scoped.map(|(_, bytes)| bytes),
                                crate_local: private,
                                module_local: false,
                            },
                        ));
                    }
                }
            }
        }
    }
    // A trusted name with a binding site is no longer a known macro, so its
    // arguments are only tokens too (#5941): `vec!(assert_eq!(mod tests;))`
    // beside `macro_rules! vec` can emit `macro_rules! assert_eq` and the
    // module whose tests then use it. The first pass skips trusted calls, so
    // run to a fixpoint: a name bound through one call's arguments makes its
    // own calls opaque in turn.
    let mut bound = known_bound.clone();
    for (name, site) in &ambiguous {
        bound.insert(name, site.scope_bytes);
    }
    let mut reported = BTreeSet::new();
    // Calls spelled as tokens inside another call's tree (`dbg!(vec!(..))`)
    // are no `MacroCall` nodes: the parser keeps `vec ! (..)` flat beside a
    // nested tree. They count as calls of their bare name too (#8446).
    let mut sites = Vec::new();
    for node in &binding_free.call_nodes {
        if let Some(call) = ast::MacroCall::cast(node.clone()) {
            if let (Some(path), Some(tree)) = (call.path(), call.token_tree()) {
                sites.push((
                    path.syntax().text().to_string(),
                    tree,
                    node.clone(),
                    Some(call),
                ));
            }
        } else if let Some(tree) = ast::TokenTree::cast(node.clone())
            && let Some(name) = nested_call_name(&tree)
        {
            sites.push((name, tree, node.clone(), None));
        }
    }
    loop {
        let before = bound.len();
        let all_names = bound.names();
        for (path, tree, node, call) in &sites {
            let tokens = || -> Vec<_> {
                tree.syntax()
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .filter(macro_argument_content_token)
                    .collect()
            };
            // A wrapper exempted because its body calls only trusted names
            // loses the exemption once one of those names is bound: its body
            // call receives the arguments through fragments (`vec!($n)`), so
            // the scan of that call never sees the name it may define.
            let body_bound = call.as_ref().is_some_and(|call| {
                wrapper_body_calls_bound(binding_free, call, &all_names)
                    && binding_free_local_wrapper(binding_free, call, &tokens(), known)
            });
            // A call inside a `macro_rules!` transcriber runs at each
            // invocation, wherever that is, so its own position says nothing
            // about which scoped binding reaches it: any binding of the name
            // counts there.
            let name = path.trim_start_matches("r#");
            let in_transcriber = node.ancestors().any(|ancestor| {
                ast::MacroRules::can_cast(ancestor.kind())
                    || ast::MacroDef::can_cast(ancestor.kind())
            });
            let name_bound = if in_transcriber {
                all_names.contains(name)
            } else {
                bound.binds_at(name, node.text_range().start().into())
            };
            if !body_bound && (!name_bound || !is_trusted_macro(path, known)) {
                continue;
            }
            let tokens = tokens();
            // As for an untrusted wrapper: an attribute in the arguments may
            // be applied by the expansion to an item.
            if !body_bound && let Some(attribute) = binding_attribute(&tokens) {
                names.names_interact.set(true);
                ambiguous.extend(all(
                    line_of(node),
                    MacroBindingKind::ArgumentAttribute {
                        wrapper: path.clone(),
                        attribute: attribute.to_string(),
                    },
                    false,
                ));
            }
            // As for an untrusted wrapper: a macro whose only definition
            // shows an expansion that cannot bind a name stays transparent.
            // A nested call has no node to locate that definition from, so
            // it never takes the exemption.
            if !body_bound
                && call.as_ref().is_some_and(|call| {
                    binding_free_local_wrapper(binding_free, call, &tokens, known)
                })
            {
                continue;
            }
            for token in &tokens {
                let name = token.text().trim_start_matches("r#");
                if trusted.contains(&name)
                    && macro_binding_ambiguity_token_may_bind_name(token, call.as_ref())
                {
                    names.names_interact.set(true);
                    bound.insert(name, None);
                    let line = line_of(node);
                    if !reported.insert((name.to_string(), line, path.clone())) {
                        continue;
                    }
                    ambiguous.push((
                        name.to_string(),
                        MacroBindingSite {
                            line,
                            kind: MacroBindingKind::MacroArgument(path.clone()),
                            scope: None,
                            scope_bytes: None,
                            crate_local: false,
                            module_local: false,
                        },
                    ));
                }
            }
        }
        if bound.len() == before {
            break;
        }
    }
    ambiguous.extend(confined_sites);
    ambiguous
}

/// The attribute in a macro's arguments that may bring in another trusted
/// macro. `no_implicit_prelude` goes first: it reaches every test, while
/// `macro_use` in an expansion cannot shadow a standard macro (#23181).
fn binding_attribute(tokens: &[SyntaxToken]) -> Option<&'static str> {
    ["no_implicit_prelude", "macro_use"]
        .into_iter()
        .find(|attribute| {
            tokens
                .iter()
                .any(|token| token.text().trim_start_matches("r#") == *attribute)
        })
}

/// Whether every `macro_use` in a macro call's arguments is the whole of a
/// `#[macro_use]` attribute on an `extern crate` item, other attributes
/// allowed between them. `tokens` hold no trivia. `no_implicit_prelude`, a
/// `macro_use` on a module, and any other spelling answer no.
fn macro_use_only_on_extern_crates(tokens: &[SyntaxToken]) -> bool {
    let word = |index: usize| {
        tokens
            .get(index)
            .map_or("", |token| token.text().trim_start_matches("r#"))
    };
    let on_extern_crate = |index: usize| {
        if index < 2 || word(index - 2) != "#" || word(index - 1) != "[" || word(index + 1) != "]" {
            return false;
        }
        let mut next = index + 2;
        while word(next) == "#" && word(next + 1) == "[" {
            let mut depth = 0usize;
            next += 1;
            loop {
                match word(next) {
                    "" => return false,
                    "[" => depth += 1,
                    "]" => depth -= 1,
                    _ => {}
                }
                next += 1;
                if depth == 0 {
                    break;
                }
            }
        }
        word(next) == "extern" && word(next + 1) == "crate"
    };
    (0..tokens.len()).all(|index| match word(index) {
        "no_implicit_prelude" => false,
        "macro_use" => on_extern_crate(index),
        _ => true,
    })
}

/// The bare name of a macro call written as `name ! (..)` tokens directly
/// before a nested token tree, if any. A top-level call is a `MacroCall`
/// node whose `!` follows a path node, so it never matches.
fn nested_call_name(tree: &ast::TokenTree) -> Option<String> {
    let mut previous = std::iter::successors(tree.syntax().prev_sibling_or_token(), |element| {
        element.prev_sibling_or_token()
    })
    .filter(|element| !matches!(element, ra_ap_syntax::NodeOrToken::Token(token) if token.kind().is_trivia()));
    let bang = previous.next()?.into_token()?;
    if bang.text() != "!" {
        return None;
    }
    let name = previous.next()?.into_token()?;
    (name.kind() == ra_ap_syntax::SyntaxKind::IDENT)
        .then(|| name.text().trim_start_matches("r#").to_string())
}

/// `pretty_assertions` exports `assert_eq!`/`assert_ne!` as drop-in
/// replacements that panic exactly when the standard macros do (they only
/// format the diff differently), so importing one under its own name keeps
/// the assertion's meaning. Renaming one onto another trusted name does not.
const DROP_IN_ASSERTION_CRATES: &[&str] = &["pretty_assertions"];

/// The standard crates whose root exports `env!` and `option_env!`; a
/// `use std::env;` import is the standard macro when the root is unbound.
const STANDARD_ROOTS: &[&str] = &["std", "core"];

/// #6578: `expect_test` exports `expect!` and `expect_file!`, which only
/// build an `Expect` / `ExpectFile` value; importing one under its own name
/// is the one binding that makes the bare macro expect-test's.
const EXPECT_TEST_CRATES: &[&str] = &["expect_test"];

/// `claims` exports `assert_ok!`/`assert_err!`/`assert_some!`/`assert_none!`:
/// each evaluates its operand once, panics unless it has the named variant,
/// and (for `assert_ok!`/`assert_some!`) yields the payload.
const CLAIMS_CRATES: &[&str] = &["claims"];

/// #16420: the leveled logging macros tracing and log both export, whose
/// bare spelling is trusted for helper forwarding only through a verified
/// import from one of [`LOGGING_CRATES`].
pub(crate) const LEVELED_LOGGING_MACROS: &[&str] = &["trace", "debug", "info", "warn", "error"];

/// The crates whose leveled logging macros were audited (#10357, #16420).
const LOGGING_CRATES: &[&str] = &["tracing", "log"];

/// Whether `node` is an item-position macro call whose tokens name one of
/// `roots`. Its expansion may bind that root (`cfg_if! { .. use compat as
/// tracing; }`), which no use-tree scan of the file sees (#16420, #16388).
fn item_macro_names_root(node: &SyntaxNode, roots: &[&str]) -> bool {
    ast::MacroCall::cast(node.clone())
        .filter(|_| {
            node.parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    SyntaxKind::SOURCE_FILE | SyntaxKind::ITEM_LIST
                )
            })
        })
        .and_then(|call| call.token_tree())
        .is_some_and(|tree| {
            tree.syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .any(|token| roots.contains(&token.text().trim_start_matches("r#")))
        })
}

/// [`json_namespace_rebound`], or an item macro whose tokens name
/// `serde_json` and whose expansion is not read (#16388).
fn json_root_may_be_rebound(node: &SyntaxNode) -> bool {
    json_namespace_rebound(node) || item_macro_names_root(node, &["serde_json"])
}

/// #20115: an always-failing statement is read from the macro names as
/// spelled, so it stands only while every assertion macro the function uses
/// is bound as written. When one of them may be rebound, the binding is the
/// refusal: the statement may not fail at all under the other macro.
fn unsettled_binding(
    refusal: &AssertionContextRefusal,
    used: &BTreeSet<String>,
    ambiguous: &BTreeSet<String>,
) -> AssertionContextRefusal {
    match refusal {
        AssertionContextRefusal::AlwaysFailingStatement(_) => {
            used.intersection(ambiguous).next().map_or_else(
                || refusal.clone(),
                |name| AssertionContextRefusal::MacroBinding(name.clone()),
            )
        }
        _ => refusal.clone(),
    }
}

/// The crates whose export under `name` is a drop-in for the trusted macro.
fn drop_in_crates(name: &str) -> &'static [&'static str] {
    match name {
        _ if is_claims_macro(name) => CLAIMS_CRATES,
        "assert_eq" | "assert_ne" => DROP_IN_ASSERTION_CRATES,
        "expect" | "expect_file" => EXPECT_TEST_CRATES,
        "json" => &["serde_json"],
        "anyhow" => &["anyhow"],
        // #16420: tracing and log export the leveled logging macros under
        // the same names; a verified import from either is the audited one.
        _ if LEVELED_LOGGING_MACROS.contains(&name) => LOGGING_CRATES,
        // `use std::env;` names the module and, in the macro namespace, the
        // standard `env!` itself; `use std::include_str;` is the standard
        // macro as well.
        "env" | "option_env" | "include_bytes" | "include_str" => STANDARD_ROOTS,
        _ => &[],
    }
}

/// The full path segments a use tree names, outermost first: ancestors' paths
/// joined, so `{prelude::*}` inside `use krate::{..}` reads `["krate", "prelude"]`.
fn use_tree_segments(item: &ast::UseTree) -> Vec<String> {
    // Ancestor trees run inner to outer; reverse each path, then the whole.
    let mut segments: Vec<String> = item
        .syntax()
        .ancestors()
        .filter_map(ast::UseTree::cast)
        .filter_map(|tree| tree.path())
        .flat_map(|path| {
            let mut names: Vec<_> = path
                .syntax()
                .descendants()
                .filter_map(ast::NameRef::cast)
                .map(|name| name.text().to_string())
                .collect();
            names.reverse();
            names
        })
        .collect();
    segments.reverse();
    segments
}

/// RIPR-SPEC-0369: glob imports of verification-framework and other common
/// preludes whose published export lists (checked against creusot-std
/// 0.14.0, vstd 0.0.0-2026-10-25-0158, prusti-contracts 0.3.3, proptest
/// 1.12.0 and rayon 1.12.0) contain no macro named like a trusted assertion,
/// so the glob cannot rebind `assert_eq!` and its kin. Each entry is the
/// exact glob path; the crate must also resolve to the registry package
/// (`drop_in_verified`) and not be shadowed.
const ASSERTION_FREE_PRELUDE_GLOBS: &[&[&str]] = &[
    &["creusot_std", "prelude"],
    &["vstd", "prelude"],
    &["prusti_contracts"],
    &["proptest", "prelude"],
    &["rayon", "prelude"],
];

/// #14116: the macro names whose audited registry definitions paste a
/// caller's tokens only into function bodies and expressions. `proptest!`
/// (proptest 1.12.0 `src/sugar.rs`) wraps each item in a generated `fn` or
/// closure; the `prop_*` assertion macros it is written with expand to
/// expressions; `serde_json::json!` (serde_json `src/macros.rs`) builds an
/// expression. Which version is audited is the drop-in authority's
/// (`drop_in_verified`) answer for the crate.
const PASS_THROUGH_WRAPPERS: &[&str] = &[
    "proptest",
    "prop_assert",
    "prop_assert_eq",
    "prop_assert_ne",
    "prop_assume",
    "prop_oneof",
];

/// Argument tokens that let a pasted body bind a name outside the call:
/// an exported or textual macro definition, a module (whose `#[macro_use]`
/// or exports leave the body), an `extern crate`, or pasted file text.
/// A `use` among the arguments is read by [`argument_uses_bind_no_trusted_name`].
const PASS_THROUGH_BLOCKED_TOKENS: &[&str] = &["macro_rules", "macro", "mod", "extern", "include"];

/// Attributes a pass-through wrapper's arguments may carry: built-in
/// attributes (and proptest's own `proptest_config` header) that run no
/// expander. Any other attribute, a `derive` or a path such as
/// `dep::define` included, may invoke a procedural macro that emits an
/// exported definition beside the item it decorates. A file that imports
/// one of these names leaves it unresolved, so the call stays opaque.
const INERT_PASS_THROUGH_ATTRIBUTES: &[&str] = &[
    "test",
    "ignore",
    "should_panic",
    "allow",
    "expect",
    "warn",
    "deny",
    "forbid",
    "doc",
    "inline",
    "cfg",
    "must_use",
    "track_caller",
    "proptest_config",
];

#[derive(Clone, Copy, Debug)]
enum PassThroughCall {
    /// `proptest::proptest!`, `serde_json::json!` or `tokio::select!`, with
    /// or without `::`.
    Qualified { krate: &'static str, external: bool },
    /// A bare `proptest!`, which must name the audited prelude's macro.
    BareProptest,
    /// The standard `pin!`: `std::pin::pin!` or `core::pin::pin!` with its
    /// root (and whether it is `::`-rooted), or a bare `pin!` (`None`) whose
    /// one import must name it. Its expansion places its argument in an
    /// expression and needs no lock audit: it ships with the toolchain.
    StandardPin { root: Option<(&'static str, bool)> },
}

/// What a confined pass-through call's nested macro calls rely on, beyond
/// the outer spelling, for the caller to establish.
#[derive(Clone, Copy, Debug, Default)]
struct PassThroughNested {
    /// A bare `prop_*` call was trusted by name: those names must reach the
    /// audited prelude.
    bare_wrapper: bool,
    /// A `proptest::prop_*` call was trusted through a path relative to the
    /// module: the `proptest` root must be the verified registry crate and
    /// no plain import may take it over.
    qualified_relative: bool,
    /// The same through an absolute `::proptest::prop_*` path.
    qualified_external: bool,
    /// A nested `serde_json::json!` call: the `serde_json` root needs the
    /// same proof as a qualified outer call (#14116).
    json_relative: bool,
    /// The same through an absolute `::serde_json::json!` path.
    json_external: bool,
}

/// Whether `call` is spelled as an audited pass-through wrapper whose
/// arguments cannot bind a name outside the call's text: no blocked token,
/// only [`INERT_PASS_THROUGH_ATTRIBUTES`], only `use` items that bind no
/// trusted name, and every nested macro call either a single-segment known
/// (trusted) name, an audited `prop_*` macro spelled bare or under the
/// `proptest` root, or one whose own arguments mention no known name. The
/// [`PassThroughNested`] value says what the caller must also establish for
/// the nested calls it trusted by name. The caller still checks that the
/// outer spelling resolves to the audited crate.
fn audited_pass_through_call(
    call: &ast::MacroCall,
    tree: &ast::TokenTree,
    tokens: &[SyntaxToken],
    known: &[&str],
) -> Option<(PassThroughCall, PassThroughNested)> {
    let path: String = call
        .path()?
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let external = path.starts_with("::");
    // Each `proptest` wrapper is an audited pass-through on its own too:
    // `prop_oneof!` building a strategy in a helper outside `proptest!`
    // pastes its arguments into the same kind of expression (#14116).
    let proptest_wrapper = |name: &str| PASS_THROUGH_WRAPPERS.contains(&name);
    let unrooted = path.trim_start_matches("::");
    let wrapper = match unrooted.split_once("::") {
        Some(("proptest", name)) if proptest_wrapper(name) => PassThroughCall::Qualified {
            krate: "proptest",
            external,
        },
        // tokio's `select!` places branch patterns, futures, preconditions
        // and handlers in pattern, expression and block fragments; its
        // locked version must be the audited one.
        Some(("tokio", "select")) => PassThroughCall::Qualified {
            krate: "tokio",
            external,
        },
        Some(("serde_json", "json")) => PassThroughCall::Qualified {
            krate: "serde_json",
            external,
        },
        None if !external && proptest_wrapper(unrooted) => PassThroughCall::BareProptest,
        // #14116: `pin!(async { .. })` places its argument in an expression
        // (`Pin { __pointer: &mut { $value } }`), so a `format!` in the
        // future it pins binds nothing outside the call.
        _ if unrooted == "std::pin::pin" => PassThroughCall::StandardPin {
            root: Some(("std", external)),
        },
        _ if unrooted == "core::pin::pin" => PassThroughCall::StandardPin {
            root: Some(("core", external)),
        },
        None if !external && unrooted == "pin" => PassThroughCall::StandardPin { root: None },
        _ => return None,
    };
    if tokens
        .iter()
        .any(|token| PASS_THROUGH_BLOCKED_TOKENS.contains(&token.text().trim_start_matches("r#")))
    {
        return None;
    }
    if !arguments_carry_only_inert_attributes(tokens)
        || !argument_uses_bind_no_trusted_name(tokens, known)
    {
        return None;
    }
    let mut nested = PassThroughNested::default();
    let nested_calls_confined = tree
        .syntax()
        .descendants()
        .filter_map(ast::TokenTree::cast)
        .filter(|group| group.syntax() != tree.syntax())
        .all(|group| {
            let mut before = std::iter::successors(
                group.syntax().prev_sibling_or_token(),
                ra_ap_syntax::SyntaxElement::prev_sibling_or_token,
            )
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia());
            let bang = before.next();
            let name = before.next();
            let Some(name) = bang
                .filter(|bang| bang.text() == "!")
                .and(name)
                .filter(|name| name.kind() == ra_ap_syntax::SyntaxKind::IDENT)
            else {
                // A plain group: its tokens are the wrapper's own.
                return true;
            };
            // `dep::prop_assert!` names whatever `dep` exports, not the
            // trusted macro its last segment spells. Only the `proptest` root
            // itself (`proptest::prop_oneof!`) is the audited crate's path.
            // A group whose tokens name no trusted macro is accepted whatever
            // its call names, so it adds no root that needs proof.
            let mentions_known = group
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .any(|token| known.contains(&token.text().trim_start_matches("r#")));
            if !mentions_known {
                return true;
            }
            let qualifier = pass_through_call_qualifier(before);
            let name = name.text().trim_start_matches("r#");
            let audited = PASS_THROUGH_WRAPPERS.contains(&name);
            let wrapper = match qualifier.as_str() {
                "" => {
                    nested.bare_wrapper |= audited;
                    audited
                }
                "proptest" if audited => {
                    nested.qualified_relative = true;
                    true
                }
                "::proptest" if audited => {
                    nested.qualified_external = true;
                    true
                }
                // `serde_json::json!` nested in an audited call is the same
                // expression-only wrapper as an outer one.
                "serde_json" if name == "json" => {
                    nested.json_relative = true;
                    true
                }
                "::serde_json" if name == "json" => {
                    nested.json_external = true;
                    true
                }
                _ => false,
            };
            qualifier.is_empty() && known.contains(&name) || wrapper
        });
    nested_calls_confined.then_some((wrapper, nested))
}

/// The path written before a nested call's name, read backwards from the
/// token before the name: `""` for a bare name, `"proptest"` or
/// `"::proptest"` for a one-segment qualifier, and the joined text (with `?`
/// for a `crate`/`self`/`super`/`$crate` segment) for any other path.
fn pass_through_call_qualifier(before: impl Iterator<Item = ra_ap_syntax::SyntaxToken>) -> String {
    use ra_ap_syntax::SyntaxKind;
    let tokens: Vec<_> = before.take(64).collect();
    // The index after a `::` separator at `at`. Token trees may keep `::` as
    // one `COLON2` or as two touching `:` tokens; a lone `:` (a field or
    // type ascription colon, `result: proptest::prop_assert!(..)`) is no
    // separator and ends the path.
    let separator = |at: usize| -> Option<usize> {
        let token = tokens.get(at)?;
        match token.kind() {
            SyntaxKind::COLON2 => Some(at + 1),
            SyntaxKind::COLON => tokens
                .get(at + 1)
                .filter(|first| {
                    first.kind() == SyntaxKind::COLON
                        && first.text_range().end() == token.text_range().start()
                })
                .map(|_| at + 2),
            _ => None,
        }
    };
    let mut segments = Vec::new();
    let mut absolute = false;
    let mut at = 0;
    while let Some(next) = separator(at) {
        match tokens.get(next) {
            Some(segment) if segment.kind() == SyntaxKind::IDENT => {
                segments.push(segment.text().trim_start_matches("r#").to_string());
                at = next + 1;
            }
            // `crate::`, `self::`, `super::`, `Self::` or `$crate::`: a
            // module-relative path, never the audited root.
            Some(segment)
                if matches!(
                    segment.kind(),
                    SyntaxKind::CRATE_KW
                        | SyntaxKind::SELF_KW
                        | SyntaxKind::SUPER_KW
                        | SyntaxKind::SELF_TYPE_KW
                        | SyntaxKind::DOLLAR
                ) || segment.text().starts_with('$') =>
            {
                segments.push("?".to_string());
                break;
            }
            // A leading `::`: nothing that continues the path precedes it.
            _ => {
                absolute = true;
                break;
            }
        }
    }
    segments.reverse();
    let joined = segments.join("::");
    if absolute {
        format!("::{joined}")
    } else {
        joined
    }
}

/// Whether every `use` item among the arguments is a plain, non-renaming,
/// non-glob import whose path names no known (trusted) macro, audited
/// wrapper or inert attribute. Such an item, pasted into a generated function
/// body, binds a trait or item for that body only (`use
/// std::os::unix::ffi::OsStrExt;`) and cannot redirect a nested call or
/// attribute the confinement trusts by name. A rename (`use helper as
/// prop_assert;`) or a glob can, so either keeps the call opaque.
fn argument_uses_bind_no_trusted_name(tokens: &[SyntaxToken], known: &[&str]) -> bool {
    use ra_ap_syntax::SyntaxKind;
    tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| token.text() == "use")
        .all(|(at, _)| {
            let Some(length) = tokens[at + 1..]
                .iter()
                .position(|token| token.kind() == SyntaxKind::SEMICOLON)
            else {
                return false;
            };
            tokens[at + 1..at + 1 + length].iter().all(|token| {
                let text = token.text().trim_start_matches("r#");
                token.kind() != SyntaxKind::STAR
                    && text != "as"
                    && !known.contains(&text)
                    && !PASS_THROUGH_WRAPPERS.contains(&text)
                    // An argument import of `serde_json` would take over a
                    // nested `serde_json::json!` that the call trusts.
                    && text != "serde_json"
                    && !INERT_PASS_THROUGH_ATTRIBUTES.contains(&text)
            })
        })
}

/// Whether every attribute among `tokens` (`#[..]` or `#![..]`) is a
/// single-segment [`INERT_PASS_THROUGH_ATTRIBUTES`] name.
fn arguments_carry_only_inert_attributes(tokens: &[SyntaxToken]) -> bool {
    use ra_ap_syntax::SyntaxKind;
    tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| token.kind() == SyntaxKind::POUND)
        .all(|(at, _)| {
            let mut rest = tokens[at + 1..].iter();
            let mut next = rest.next();
            if next.is_some_and(|token| token.kind() == SyntaxKind::BANG) {
                next = rest.next();
            }
            if next.is_none_or(|token| token.kind() != SyntaxKind::L_BRACK) {
                // A `#` that opens no attribute (a raw string's is part of
                // its literal token) applies nothing.
                return true;
            }
            let name = rest.next();
            let after = rest.next();
            name.is_some_and(|name| {
                name.kind() == SyntaxKind::IDENT
                    && INERT_PASS_THROUGH_ATTRIBUTES.contains(&name.text())
            }) && after.is_some_and(|token| {
                matches!(
                    token.kind(),
                    SyntaxKind::R_BRACK | SyntaxKind::L_PAREN | SyntaxKind::EQ
                )
            })
        })
}

/// Whether a parsed import anywhere in the file binds a name the audited
/// confinement trusts by spelling: a nested `prop_*` wrapper, an inert
/// attribute, or (through a rename) `proptest` itself. `use helper as
/// prop_assert;` makes `prop_assert!(assert_eq)` a call of `helper`.
fn pass_through_names_imported(binding_free: &BindingFreeFileIndex) -> bool {
    PASS_THROUGH_WRAPPERS
        .iter()
        .chain(INERT_PASS_THROUGH_ATTRIBUTES)
        .filter(|name| **name != "proptest")
        .any(|name| binding_free.use_names.contains(*name))
        || binding_free.uses.iter().any(|item| {
            item.rename()
                .and_then(|rename| rename.name())
                .is_some_and(|name| {
                    PASS_THROUGH_WRAPPERS.contains(&name.text().trim_start_matches("r#"))
                })
        })
}

/// Whether nothing in the file can make a bare `proptest!` (or an audited
/// `prop_*` macro written inside it) name anything but the audited prelude's
/// macro: no plain import and no `macro_rules!` of those names anywhere in the
/// file, no glob in a block or inline module between the call and its module
/// (an inner glob shadows the module's), and no other item-position macro
/// call there that might expand to such an import. A local definition in an
/// ancestor file reports its own [`MacroBindingKind::WrapperRedefinition`]
/// site.
fn bare_proptest_names_the_prelude(
    call: &ast::MacroCall,
    binding_free: &BindingFreeFileIndex,
    plain_imported: &dyn Fn(&str) -> bool,
) -> bool {
    let wrapper = |name: &str| PASS_THROUGH_WRAPPERS.contains(&name.trim_start_matches("r#"));
    if PASS_THROUGH_WRAPPERS
        .iter()
        .any(|name| plain_imported(name))
        || binding_free
            .rules
            .iter()
            .any(|rule| rule.name().is_some_and(|name| wrapper(name.text())))
        || binding_free.site_nodes.iter().any(|node| {
            ast::MacroDef::cast(node.clone())
                .and_then(|item| item.name())
                .is_some_and(|name| wrapper(name.text()))
        })
    {
        return false;
    }
    let Some(container) = call_module_items(call) else {
        return false;
    };
    reach_adds_no_binding(call, &container, binding_free, &|path| {
        matches!(
            path,
            "proptest" | "proptest::proptest" | "::proptest::proptest"
        )
    })
}

/// Whether nothing between `call` and the module whose items name its bare
/// path (`container`) can bind that name ahead of the module's own items: no
/// glob in a block or inline module on the way (an inner glob shadows the
/// module's), and no item-position macro call there, other than one whose
/// path `exempt` accepts, that might expand to an import or a definition.
fn reach_adds_no_binding(
    call: &ast::MacroCall,
    container: &SyntaxNode,
    binding_free: &BindingFreeFileIndex,
    exempt: &dyn Fn(&str) -> bool,
) -> bool {
    let in_reach = |node: &SyntaxNode| {
        node.parent().is_some_and(|scope| {
            call.syntax()
                .ancestors()
                .take_while(|ancestor| ancestor != container)
                .chain(std::iter::once(container.clone()))
                .any(|ancestor| ancestor == scope)
        })
    };
    let inner_glob = binding_free.uses.iter().any(|item| {
        item.star_token().is_some()
            && item
                .syntax()
                .ancestors()
                .find_map(ast::Use::cast)
                .is_some_and(|import| {
                    in_reach(import.syntax())
                        && import.syntax().parent().as_ref() != Some(container)
                })
    });
    let other_item_call = binding_free.calls.iter().any(|other| {
        other.syntax() != call.syntax()
            && in_reach(other.syntax())
            && other.syntax().parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    ra_ap_syntax::SyntaxKind::SOURCE_FILE
                        | ra_ap_syntax::SyntaxKind::ITEM_LIST
                        | ra_ap_syntax::SyntaxKind::STMT_LIST
                )
            })
            && !other.path().is_some_and(|path| {
                let path: String = path
                    .syntax()
                    .text()
                    .to_string()
                    .chars()
                    .filter(|ch| !ch.is_whitespace())
                    .collect();
                exempt(&path)
            })
    });
    !inner_glob && !other_item_call
}

/// #14116: the root of the one import that names a bare `pin!` call, a
/// plain `use std::pin::pin;` or `use core::pin::pin;` among the items of
/// the call's module, and whether it is `::`-rooted. `None` when anything
/// else in the file can bind the bare name: another import or rename to
/// `pin`, a `pin` definition (textual scope outranks an import), or a glob
/// or item-position macro call between the call and its module. A
/// definition in an ancestor file reports its own
/// [`MacroBindingKind::WrapperRedefinition`] site.
fn bare_pin_import(
    call: &ast::MacroCall,
    binding_free: &BindingFreeFileIndex,
) -> Option<(&'static str, bool)> {
    let is_pin = |name: &str| name.trim_start_matches("r#") == "pin";
    let bound = |item: &ast::UseTree| -> Option<String> {
        if let Some(rename) = item.rename() {
            return rename.name().map(|name| name.text().to_string());
        }
        if item.star_token().is_some() || item.use_tree_list().is_some() {
            return None;
        }
        let segments = use_tree_segments(item);
        segments
            .iter()
            .rev()
            .find(|segment| segment.as_str() != "self")
            .cloned()
    };
    let mut imports = binding_free
        .uses
        .iter()
        .filter(|item| bound(item).is_some_and(|name| is_pin(&name)));
    let only = imports.next()?;
    if imports.next().is_some() || only.rename().is_some() {
        return None;
    }
    if binding_free
        .rules
        .iter()
        .any(|rule| rule.name().is_some_and(|name| is_pin(name.text())))
        || binding_free.site_nodes.iter().any(|node| {
            ast::MacroDef::cast(node.clone())
                .and_then(|item| item.name())
                .is_some_and(|name| is_pin(name.text()))
        })
    {
        return None;
    }
    let root = match use_tree_segments(only)
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["std", "pin", "pin"] => "std",
        ["core", "pin", "pin"] => "core",
        _ => return None,
    };
    let import = only.syntax().ancestors().find_map(ast::Use::cast)?;
    let container = call_module_items(call)?;
    if import.syntax().parent().as_ref() != Some(&container)
        || !reach_adds_no_binding(call, &container, binding_free, &|_| false)
    {
        return None;
    }
    let external = import
        .use_tree()?
        .syntax()
        .text()
        .to_string()
        .trim_start()
        .starts_with("::");
    Some((root, external))
}

/// The item list (or source file) of the module whose items name `call`'s
/// bare path: the nearest enclosing inline module's item list, or the file.
fn call_module_items(call: &ast::MacroCall) -> Option<SyntaxNode> {
    call.syntax().ancestors().skip(1).find(|node| {
        node.kind() == ra_ap_syntax::SyntaxKind::SOURCE_FILE
            || node.kind() == ra_ap_syntax::SyntaxKind::ITEM_LIST
                && node
                    .parent()
                    .is_some_and(|parent| ast::Module::can_cast(parent.kind()))
    })
}

/// Whether an admitted exact `proptest::prelude::*` glob is an item of the
/// module whose items name `call`'s bare path.
fn proptest_prelude_glob_reaches(
    call: &ast::MacroCall,
    admitted: &dyn Fn(&ast::Use, &ast::UseTree) -> bool,
) -> bool {
    let Some(container) = call_module_items(call) else {
        return false;
    };
    container
        .children()
        .filter_map(ast::Use::cast)
        .any(|import| {
            import.use_tree().is_some_and(|tree| {
                tree.syntax()
                    .descendants()
                    .filter_map(ast::UseTree::cast)
                    .any(|item| {
                        use_tree_segments(&item)
                            .iter()
                            .map(String::as_str)
                            .eq(["proptest", "prelude"])
                            && admitted(&import, &item)
                    })
            })
        })
}

/// Whether `node` is a `macro_rules!` or `macro` definition that takes a
/// [`PASS_THROUGH_WRAPPERS`] name (or the standard `pin`) and whose
/// expansion may paste its caller's tokens: a transcriber holding any `$`,
/// or a body this reading cannot split into rules. A definition that pastes
/// nothing adds nothing a call's arguments can bind.
fn redefines_pass_through_wrapper(node: &SyntaxNode) -> bool {
    let (name, body) = if let Some(rules) = ast::MacroRules::cast(node.clone()) {
        (
            rules.name(),
            rules.token_tree().map(|tree| tree.syntax().clone()),
        )
    } else if let Some(definition) = ast::MacroDef::cast(node.clone()) {
        // A `macro` item's body is read whole: any `$` counts.
        (definition.name(), Some(definition.syntax().clone()))
    } else {
        return false;
    };
    if !name.is_some_and(|name| {
        let name = name.text();
        let name = name.trim_start_matches("r#");
        PASS_THROUGH_WRAPPERS.contains(&name) || name == "pin"
    }) {
        return false;
    }
    let Some(body) = body else {
        return true;
    };
    if ast::MacroDef::can_cast(node.kind()) {
        return code_tokens(&body).iter().any(|token| token.text() == "$");
    }
    // `macro_rules! name { (matcher) => { transcriber }; .. }`: the group
    // after each `=>` is a transcriber, and the group before it its matcher.
    let mut previous = String::new();
    let mut matcher = None;
    let mut transcribers = 0;
    for element in body.children_with_tokens() {
        match element {
            ra_ap_syntax::NodeOrToken::Token(token) if !token.kind().is_trivia() => {
                previous.push_str(token.text());
                // Keep the last two characters, not bytes: a non-ASCII token
                // (`=> 値` in an unfinished arm) must not split a character.
                if let Some((keep, _)) = previous.char_indices().rev().nth(1) {
                    previous.drain(..keep);
                }
            }
            ra_ap_syntax::NodeOrToken::Node(group) => {
                if previous.ends_with("=>") {
                    transcribers += 1;
                    if pastes_a_binding_fragment(matcher.take().as_ref(), &group) {
                        return true;
                    }
                } else {
                    matcher = Some(group);
                }
                previous.clear();
            }
            ra_ap_syntax::NodeOrToken::Token(_) => {}
        }
    }
    transcribers == 0
}

/// Fragments that rustc pastes as one opaque expression, type, pattern,
/// literal, lifetime or block node. A `macro_rules!` or `use` inside such a
/// node is scoped to it, so pasting one binds no name outside the node.
const NODE_FRAGMENTS: &[&str] = &[
    "block",
    "expr",
    "expr_2021",
    "lifetime",
    "literal",
    "pat",
    "pat_param",
    "ty",
];

fn code_tokens(tree: &SyntaxNode) -> Vec<ra_ap_syntax::SyntaxToken> {
    tree.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect()
}

/// Whether `transcriber` pastes a metavariable that may carry items or
/// statements: one `matcher` does not declare with a [`NODE_FRAGMENTS`]
/// kind (`tt`, `item`, `stmt`, `ident`, ..), or any `$` the scan cannot
/// read. `$crate` and a repetition's `$(` paste nothing themselves.
fn pastes_a_binding_fragment(matcher: Option<&SyntaxNode>, transcriber: &SyntaxNode) -> bool {
    let mut node_variables = BTreeSet::new();
    if let Some(matcher) = matcher {
        let tokens = code_tokens(matcher);
        for window in tokens.windows(4) {
            if window[0].text() == "$"
                && window[2].text() == ":"
                && NODE_FRAGMENTS.contains(&window[3].text())
            {
                node_variables.insert(window[1].text().to_string());
            }
        }
    }
    let tokens = code_tokens(transcriber);
    tokens.iter().enumerate().any(|(index, token)| {
        token.text() == "$"
            && tokens.get(index + 1).is_none_or(|next| {
                let next = next.text();
                next != "(" && next != "crate" && !node_variables.contains(next)
            })
    })
}

fn is_assertion_free_prelude_glob(item: &ast::UseTree) -> bool {
    let segments = use_tree_segments(item);
    ASSERTION_FREE_PRELUDE_GLOBS
        .iter()
        .any(|glob| segments.iter().map(String::as_str).eq(glob.iter().copied()))
}

/// The trusted macro names of `core`'s macro prelude, which every crate
/// that compiles with an implicit prelude has, `#![no_std]` included.
///
/// A glob import cannot rebind a bare call of such a name (#16060): rustc
/// rejects a call whose name both a glob import and the macro prelude
/// supply (E0659, every edition since 2018, std and `#![no_std]`; each name
/// was checked with rustc). `#[no_implicit_prelude]` lifts that rule, and it
/// reports its own site. A glob can still bind every other trusted name:
/// `vec`, `format`, `print`, `println`, `eprint`, `eprintln` and `dbg`,
/// which a `#![no_std]` prelude lacks, and the claims, expect-test and
/// `json` macros, which no prelude has.
pub(crate) const CORE_PRELUDE_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "cfg",
    "column",
    "concat",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "env",
    "file",
    "format_args",
    "include_bytes",
    "include_str",
    "line",
    "matches",
    "module_path",
    "option_env",
    "panic",
    "stringify",
    "todo",
    "unimplemented",
    "unreachable",
    "write",
    "writeln",
];

/// Whether `name` is in [`CORE_PRELUDE_MACROS`].
fn is_core_prelude_macro(name: &str) -> bool {
    CORE_PRELUDE_MACROS.contains(&name)
}

/// Whether a plain `use` names a standard-library macro at its own path
/// (`use std::vec;`, `use alloc::vec;`, `use core::assert_eq;`), so the name
/// it binds is the standard macro (#15263). Only the crates that export the
/// macro at their root count.
fn is_standard_macro_import(item: &ast::UseTree, name: &str) -> bool {
    let exporters: &[&str] = match name {
        "vec" | "format" => &["std", "alloc"],
        // The assertion family only (#15263). The rest of the core prelude
        // keeps its explicit-import site: in a `#![no_std]` target a glob
        // may supply a module named `std`, which the manifest check does
        // not see (#16182 review).
        "assert" | "assert_eq" | "assert_ne" | "debug_assert" | "debug_assert_eq"
        | "debug_assert_ne" | "matches" | "panic" | "unreachable" => &["std", "core"],
        _ => &[],
    };
    let segments = use_tree_segments(item);
    let segments: Vec<&str> = segments
        .iter()
        .map(|segment| segment.trim_start_matches("r#"))
        .collect();
    matches!(
        segments.as_slice(),
        [root, imported] if exporters.contains(root) && *imported == name
    )
}

/// Whether `item` is a top-level `use krate;` or `use ::krate;` of a drop-in
/// crate whose own name is the trusted macro name (`anyhow`).
fn imports_bare_drop_in_crate(item: &ast::UseTree, name: &str) -> bool {
    // Only pathless groups may enclose it (`use {anyhow, ..};`, #16388).
    let top_level = item
        .syntax()
        .ancestors()
        .skip(1)
        .filter_map(ast::UseTree::cast)
        .all(|tree| tree.path().is_none());
    let path: String = item
        .path()
        .map(|path| {
            path.syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .filter(|token| !token.kind().is_trivia())
                .map(|token| token.text().trim_start_matches("r#").to_string())
                .collect()
        })
        .unwrap_or_default();
    top_level
        && drop_in_crates(name).contains(&name)
        && path.strip_prefix("::").unwrap_or(&path) == name
}

fn is_drop_in_assertion(item: &ast::UseTree, name: &str) -> bool {
    let crates = drop_in_crates(name);
    let segments = use_tree_segments(item);
    let segments: Vec<&str> = segments.iter().map(String::as_str).collect();
    matches!(
        segments.as_slice(),
        [root, imported] if crates.contains(root) && *imported == name
    )
}

/// The claims macros a `use claims::name;` import makes reach the test on
/// `test_lines` (1-based, inclusive), under their own names. A source that
/// does not parse cleanly imports nothing provable. The import's manifest
/// verdict and shadowing are the binding scan's, which already treats an
/// unverified or foreign import of a trusted name as a binding site.
///
/// The import must resolve where the test asserts (#12462). A `use` names its
/// macro only in its own module and the test's own body; a child module does
/// not inherit it, so an import in an ancestor module counts only when every
/// module between it and the test re-imports it with `use super::*;` (or
/// `use super::name;`). An import in another function, a sibling module or a
/// nested block never counts, and neither does one under any `cfg` or
/// `cfg_attr` other than the plain test gate: it may be compiled out, and a
/// predicate that might be true is not one that is. A doc example is its own
/// synthetic source whose test function opens on the fence line, so it is
/// read like any test; a span that places no function credits nothing.
pub(crate) fn source_imported_claims_macros(
    source: &str,
    test_lines: (usize, usize),
) -> Vec<&'static str> {
    // An import spells the macro's name, and most files spell none.
    if !CLAIMS_MACROS
        .iter()
        .any(|entry| source.contains(entry.name))
    {
        return Vec::new();
    }
    let Some(parse) = parse_clean_source_file(source) else {
        return Vec::new();
    };
    let root = parse.tree().syntax().clone();
    // The test is the function that starts on its first line. Only the start
    // is used: a trailing comment or a neighbour on the last line does not
    // change which function the test is.
    let Some(test_fn) =
        first_code_offset(source, test_lines.0).and_then(|offset| fn_at_offset(&root, offset))
    else {
        return Vec::new();
    };
    let uses: Vec<ast::UseTree> = root
        .descendants()
        .filter_map(ast::UseTree::cast)
        .filter(|item| item.use_tree_list().is_none() && item.rename().is_none())
        .collect();
    CLAIMS_MACROS
        .iter()
        .map(|entry| entry.name)
        .filter(|name| {
            uses.iter().any(|item| {
                is_drop_in_assertion(item, name) && import_reaches_test(item, name, &test_fn)
            })
        })
        .collect()
}

/// How a claims macro reads its operand (RIPR-SPEC-0197).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClaimsMacroKind {
    /// `assert_err!` / `assert_none!`: panics unless the operand has the
    /// named variant; yields nothing a pin can read.
    Variant,
    /// `assert_ok!` / `assert_some!`: also yields the `Ok`/`Some` payload,
    /// which the payload route reads.
    Payload,
    /// `assert_ok_eq!` / `assert_some_eq!`: compares the payload with an
    /// expected operand (the payload-equality owner pin).
    PayloadEq,
}

struct ClaimsMacro {
    name: &'static str,
    kind: ClaimsMacroKind,
    payload_variant: Option<&'static str>,
}

fn claims_macro(name: &str) -> Option<&'static ClaimsMacro> {
    CLAIMS_MACROS.iter().find(|entry| entry.name == name)
}

/// The claims macros of `kind`, in table order.
pub(crate) fn claims_macro_names(kind: ClaimsMacroKind) -> impl Iterator<Item = &'static str> {
    CLAIMS_MACROS
        .iter()
        .filter(move |entry| entry.kind == kind)
        .map(|entry| entry.name)
}

/// The variant a claims `Payload` / `PayloadEq` macro requires and unwraps
/// (`assert_ok!` / `assert_ok_eq!` read `Ok`, the `Some` pair read `Some`);
/// `None` for the variant-only macros and for any other name. The opposite
/// exit panics the macro before any comparison, so a pin reads only on this one.
pub(crate) fn claims_payload_variant(name: &str) -> Option<&'static str> {
    claims_macro(name)?.payload_variant
}

/// Whether `name` is a claims macro of any kind.
fn is_claims_macro(name: &str) -> bool {
    claims_macro(name).is_some()
}

/// Trusted names whose trust is the test-side binding scan's alone (#6578): the
/// claims macros and expect-test's `expect!` / `expect_file!`. Outside a test
/// that verifies the matching import, a bare one is a crate's own and may hide
/// a `return`.
pub(crate) fn is_test_scoped_trusted_macro(name: &str) -> bool {
    is_claims_macro(name) || matches!(name, "expect" | "expect_file")
}

/// The offset of the first non-blank character on source line `line`
/// (1-based), or `None` when there is no such line.
fn first_code_offset(source: &str, line: usize) -> Option<TextSize> {
    let mut offset = 0usize;
    for (index, text) in source.split_inclusive('\n').enumerate() {
        if index + 1 == line {
            let blank = text.len() - text.trim_start().len();
            let at = offset + blank;
            return (at < offset + text.trim_end().len())
                .then(|| TextSize::try_from(at).ok())
                .flatten();
        }
        offset += text.len();
    }
    None
}

/// The innermost `fn` item that holds `offset`; attributes belong to it.
fn fn_at_offset(root: &SyntaxNode, offset: TextSize) -> Option<SyntaxNode> {
    root.token_at_offset(offset)
        .right_biased()?
        .parent_ancestors()
        .find(|node| ast::Fn::can_cast(node.kind()))
}

/// Whether `item` carries a `cfg` or `cfg_attr` other than the plain test
/// gate: such an item may be compiled out.
fn use_may_be_compiled_out(item: &ast::Use) -> bool {
    item.attrs().any(|attr| {
        matches!(
            attr.meta(),
            Some(ast::Meta::CfgMeta(_) | ast::Meta::CfgAttrMeta(_))
        ) && !crate::analysis::facts::cfg_predicates::attribute_is_plain_test_gate(
            &attr.syntax().text().to_string(),
        )
    })
}

/// Whether the `use` holding `tree` makes macro `name` resolve in the body of
/// `test_fn`.
fn import_reaches_test(tree: &ast::UseTree, name: &str, test_fn: &SyntaxNode) -> bool {
    let Some(item) = tree.syntax().ancestors().find_map(ast::Use::cast) else {
        return false;
    };
    if use_may_be_compiled_out(&item) {
        return false;
    }
    let Some(container) = item.syntax().parent() else {
        return false;
    };
    use ra_ap_syntax::SyntaxKind as K;
    // The modules enclosing the test, innermost first.
    let enclosing = |test_fn: &SyntaxNode| -> Vec<SyntaxNode> {
        test_fn
            .ancestors()
            .skip(1)
            .filter(|node| ast::Module::can_cast(node.kind()))
            .collect()
    };
    match container.kind() {
        K::SOURCE_FILE => enclosing(test_fn)
            .iter()
            .all(|module| module_reimports_parent(module, name)),
        K::ITEM_LIST => {
            let Some(owner) = container.parent() else {
                return false;
            };
            let mut between = Vec::new();
            for module in enclosing(test_fn) {
                if module == owner {
                    return between
                        .iter()
                        .all(|module| module_reimports_parent(module, name));
                }
                between.push(module);
            }
            false
        }
        K::STMT_LIST => {
            // Only the test fn's own body block; a nested block or another
            // function's body does not reach the assertion.
            container
                .parent()
                .and_then(|block| block.parent())
                .is_some_and(|owner| &owner == test_fn)
        }
        _ => false,
    }
}

/// Whether `module` brings its parent's names in with `use super::*;` or
/// `use super::name;`, so an import the parent holds resolves inside it.
fn module_reimports_parent(module: &SyntaxNode, name: &str) -> bool {
    let Some(list) = module
        .children()
        .find(|node| node.kind() == ra_ap_syntax::SyntaxKind::ITEM_LIST)
    else {
        return false;
    };
    list.children().filter_map(ast::Use::cast).any(|item| {
        if use_may_be_compiled_out(&item) {
            return false;
        }
        item.syntax()
            .descendants()
            .filter_map(ast::UseTree::cast)
            .filter(|tree| tree.use_tree_list().is_none() && tree.rename().is_none())
            .any(|tree| {
                let path: String = tree
                    .path()
                    .map(|path| path.syntax().text().to_string())
                    .unwrap_or_default()
                    .split_whitespace()
                    .collect();
                if tree.star_token().is_some() {
                    path == "super"
                } else {
                    path.strip_prefix("super::") == Some(name)
                }
            })
    })
}

/// Words that let tokens bind or import a name, or pull in unseen items,
/// once a macro expansion parses them as items.
const BINDING_WORDS: &[&str] = &[
    "macro_rules",
    "macro",
    "use",
    "extern",
    "mod",
    "include",
    "macro_use",
    "macro_export",
    "no_implicit_prelude",
];

/// Attributes a binding-free wrapper may carry through its tokens: built-in
/// test, lint, `cfg` and `doc` attributes, none of which can emit an item.
const INERT_ATTRIBUTES: &[&str] = &[
    "test",
    "ignore",
    "should_panic",
    "allow",
    "warn",
    "deny",
    "expect",
    "cfg",
    "doc",
];

/// File-scoped nodes [`binding_free_local_wrapper`] filters per call.
/// Collected once per parse; walking them per untrusted macro is quadratic.
struct BindingFreeFileIndex {
    uses: Vec<ast::UseTree>,
    /// The names `uses` can bring into scope: each tree's rename and its
    /// path's last segment, `r#` stripped. A wrapper check asks this once per
    /// macro call, so it is collected once per file instead of walking every
    /// use tree for every call.
    use_names: BTreeSet<String>,
    rules: Vec<ast::MacroRules>,
    modules: Vec<SyntaxNode>,
    /// Every macro call, in source order (a preorder walk), which
    /// [`binding_free_local_wrapper`] relies on to bound its scan by offset.
    calls: Vec<ast::MacroCall>,
    /// Every node a binding-site scan can react to, in source order. The scan
    /// runs once per queried name set over the same tree, so it walks this
    /// short list instead of every node of the file.
    site_nodes: Vec<SyntaxNode>,
    /// Macro calls and token trees, in source order, for the call fixpoint.
    call_nodes: Vec<SyntaxNode>,
    /// Calls accepted as the identity over literal `fn` items (#8999).
    passthrough: BTreeSet<ra_ap_syntax::TextSize>,
    /// The call-independent half of [`binding_free_local_wrapper`] for each
    /// `macro_rules!` definition, keyed by its start offset. Every call of a
    /// wrapper (and every queried name set) asks the same questions of the
    /// one definition, and its textual scope walks the whole enclosing
    /// module, so answering per call is quadratic in calls x module size.
    wrapper_definitions: std::cell::RefCell<BTreeMap<ra_ap_syntax::TextSize, WrapperDefinition>>,
    /// For each wrapper name and trusted-name list, the indices into `calls`
    /// (in source order) of the calls that are not an inert call of that
    /// same wrapper: the only calls that can shadow it between its
    /// definition and a call. Asking every call of a wrapper to re-read the
    /// tokens of every call before it was quadratic in a file of many
    /// wrapper calls (#11738).
    wrapper_shadow_candidates: std::cell::RefCell<WrapperShadowCandidates>,
}

/// [`BindingFreeFileIndex::wrapper_shadow_candidates`], keyed by the
/// wrapper name and the trusted names in the order the caller gave them.
type WrapperShadowCandidates = BTreeMap<(String, Vec<String>), std::sync::Arc<Vec<usize>>>;

/// What [`binding_free_local_wrapper`] needs from a `macro_rules!`
/// definition, independent of the call and the trusted names.
#[derive(Clone)]
struct WrapperDefinition {
    /// The byte range the definition reaches by textual scope: the rest of
    /// the file for a file-level definition, the bounding inline module
    /// otherwise. `None` when the scope cannot be bounded or the definition
    /// sits in a function or block, which fail closed.
    reach: Option<ra_ap_syntax::TextRange>,
    /// The body exists, holds only inert tokens and captures no `tt`
    /// fragment.
    inert_body: bool,
    /// The plain names the body invokes with `!` (`assert_eq!`, a recursive
    /// `case!`). A call admits the wrapper only when each is this wrapper's
    /// own name or a trusted name, which it checks against its own names.
    body_bangs: Vec<String>,
}

#[cfg(test)]
thread_local! {
    static WRAPPER_DEFINITION_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn take_wrapper_definition_count() -> usize {
    WRAPPER_DEFINITION_COUNT.with(|count| count.replace(0))
}

impl WrapperDefinition {
    fn of(definition: &ast::MacroRules) -> Self {
        #[cfg(test)]
        WRAPPER_DEFINITION_COUNT.with(|count| count.set(count.get() + 1));
        // A file-level definition reaches the rest of the file. One in an
        // inline module reaches the call only when `textual_scope` can bound
        // it and the call sits inside; `None` there means the scope cannot be
        // bounded, not that it covers everything. Function and block bodies
        // fail closed.
        let reach = match definition.syntax().parent().map(|parent| parent.kind()) {
            Some(ra_ap_syntax::SyntaxKind::SOURCE_FILE) => {
                definition.syntax().parent().map(|file| file.text_range())
            }
            Some(ra_ap_syntax::SyntaxKind::ITEM_LIST) => {
                textual_scope(definition.syntax()).map(|scope| scope.text_range())
            }
            _ => None,
        };
        let mut body_bangs = Vec::new();
        let inert_body = definition.token_tree().is_some_and(|body| {
            use ra_ap_syntax::SyntaxKind::{BANG, COLON, DOLLAR, IDENT};
            let body_tokens = non_trivia_tokens(body.syntax());
            // A `!` in the body passes only right after a plain literal name
            // (`assert_eq!`, a recursive `case!`): never after a fragment
            // (`$m!` could be anything); `inert_tokens` refuses a path.
            // Which names are allowed depends on the call, so they are
            // kept, not judged, here.
            let plain_bangs = body_tokens.iter().enumerate().all(|(index, token)| {
                if token.kind() != BANG {
                    return true;
                }
                let previous = index
                    .checked_sub(1)
                    .and_then(|before| body_tokens.get(before))
                    .filter(|previous| previous.kind() == IDENT);
                let fragment = index
                    .checked_sub(2)
                    .and_then(|before| body_tokens.get(before))
                    .is_some_and(|before| before.kind() == DOLLAR);
                match previous {
                    Some(previous) if !fragment => {
                        body_bangs.push(previous.text().trim_start_matches("r#").to_string());
                        true
                    }
                    _ => false,
                }
            });
            let names: Vec<&str> = body_bangs.iter().map(String::as_str).collect();
            // Only a `tt` fragment can capture a lone `!` (or `#`) from the
            // arguments and splice it after another name: `$m $bang ($n)`
            // turns `case!(define assert_eq!(x))` into `define!(assert_eq)`.
            // Every other fragment keeps a macro call or attribute whole.
            plain_bangs
                && inert_tokens(&body_tokens, &names)
                && !body_tokens.windows(2).any(|pair| {
                    pair[0].kind() == COLON && pair[1].text().trim_start_matches("r#") == "tt"
                })
        });
        Self {
            reach,
            inert_body,
            body_bangs,
        }
    }
}

#[cfg(test)]
thread_local! {
    static BINDING_FREE_INDEX_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn take_binding_free_index_count() -> usize {
    BINDING_FREE_INDEX_COUNT.with(|count| count.replace(0))
}

impl BindingFreeFileIndex {
    fn collect(root: &SyntaxNode) -> Self {
        #[cfg(test)]
        BINDING_FREE_INDEX_COUNT.with(|count| count.set(count.get() + 1));
        let mut uses = Vec::new();
        let mut rules = Vec::new();
        let mut modules = Vec::new();
        let mut calls = Vec::new();
        let mut site_nodes = Vec::new();
        let mut call_nodes = Vec::new();
        for node in root.descendants() {
            use ra_ap_syntax::SyntaxKind as K;
            match node.kind() {
                K::EXTERN_CRATE
                | K::RENAME
                | K::MODULE
                | K::USE_TREE
                | K::MACRO_RULES
                | K::MACRO_DEF
                | K::ATTR
                | K::USE => site_nodes.push(node.clone()),
                K::MACRO_CALL => {
                    site_nodes.push(node.clone());
                    call_nodes.push(node.clone());
                }
                K::TOKEN_TREE => call_nodes.push(node.clone()),
                _ => {}
            }
            if let Some(tree) = ast::UseTree::cast(node.clone()) {
                uses.push(tree);
                continue;
            }
            if let Some(item) = ast::MacroRules::cast(node.clone()) {
                rules.push(item);
                continue;
            }
            if ast::Module::can_cast(node.kind()) {
                modules.push(node);
                continue;
            }
            if let Some(call) = ast::MacroCall::cast(node) {
                calls.push(call);
            }
        }
        let use_names = uses
            .iter()
            .flat_map(|tree| {
                let renamed = tree
                    .rename()
                    .and_then(|rename| rename.name())
                    .map(|name| name.text().trim_start_matches("r#").to_string());
                let segment = tree
                    .path()
                    .and_then(|path| path.segment())
                    .and_then(|segment| segment.name_ref())
                    .map(|segment| segment.text().trim_start_matches("r#").to_string());
                renamed.into_iter().chain(segment)
            })
            .collect();
        Self {
            uses,
            use_names,
            rules,
            modules,
            calls,
            site_nodes,
            call_nodes,
            passthrough: super::passthrough_item_macros::passthrough_invocation_starts(root),
            wrapper_definitions: std::cell::RefCell::default(),
            wrapper_shadow_candidates: std::cell::RefCell::default(),
        }
    }
}

/// Whether `call` invokes a `macro_rules!` this file defines once, in
/// textual scope before the call, whose expansion cannot bind a macro name
/// (#6648). The definition and the call arguments hold no binding word
/// ([`BINDING_WORDS`]) and no attribute outside [`INERT_ATTRIBUTES`]; the
/// definition captures no `tt` fragment and, like the arguments, invokes
/// only trusted names by their bare name (the definition may also invoke
/// itself). Nothing between the definition and this call may shadow it: no
/// module item, and no macro call outside a block other than another inert
/// call of the same wrapper. A wrapper
/// reached by path (`a::wrap!`), named by a `use` in this file, defined
/// twice, under an attribute other than a doc comment, inside a function or
/// block, or used before or outside its definition's scope fails closed: it
/// may be a macro ripr cannot see. Attribute proc macros stay invisible here
/// as everywhere else.
fn binding_free_local_wrapper(
    facts: &BindingFreeFileIndex,
    call: &ast::MacroCall,
    argument_tokens: &[SyntaxToken],
    trusted: &[&str],
) -> bool {
    let Some(name) = bare_macro_name(call) else {
        return false;
    };
    if !inert_tokens(argument_tokens, trusted) {
        return false;
    }
    let named = |candidate: Option<ast::Name>| {
        candidate.is_some_and(|candidate| candidate.text().trim_start_matches("r#") == name)
    };
    if facts.use_names.contains(&name) {
        return false;
    }
    let mut definitions = facts.rules.iter().filter(|rules| named(rules.name()));
    let (Some(definition), None) = (definitions.next(), definitions.next()) else {
        return false;
    };
    if definition.attrs().next().is_some() {
        return false;
    }
    let definition_end = definition.syntax().text_range().end();
    let call_start = call.syntax().text_range().start();
    if definition_end > call_start {
        return false;
    }
    let facts_of_definition = facts
        .wrapper_definitions
        .borrow_mut()
        .entry(definition.syntax().text_range().start())
        .or_insert_with(|| WrapperDefinition::of(definition))
        .clone();
    // The file-level reach is the whole file, which holds every call.
    if !facts_of_definition
        .reach
        .is_some_and(|reach| reach.contains(call_start))
        || !facts_of_definition.inert_body
    {
        return false;
    }
    // A body call of a trusted name resolves exactly as the same call
    // passed in the arguments would, and a recursive call re-enters this
    // same inert definition: neither can bind a name. Any other name may
    // be a macro that emits a binding.
    if !facts_of_definition
        .body_bangs
        .iter()
        .all(|bang| *bang == name || trusted.contains(&bang.as_str()))
    {
        return false;
    }
    // A module between the definition and the call (`#[macro_use] mod
    // shadow;`) may carry a second `macro_rules!` of the same name in a
    // file this scan never shows.
    let between = |node: &SyntaxNode| {
        let start = node.text_range().start();
        start >= definition_end && start < call_start
    };
    if facts.modules.iter().any(&between) {
        return false;
    }
    // A macro expanded between the definition and the call could emit a
    // second `macro_rules!` of the same name, which this file never shows
    // but which shadows the first at the call. Even a trusted name may be
    // a local or imported macro there (`macro_rules! vec`), so only inert
    // calls of this same wrapper may sit between them. A call inside a
    // block (a function body) that does not also hold this call is the
    // exception: what it defines is scoped to that block, and a
    // `#[macro_export]` copy only reaches path scope, which the textual
    // definition takes precedence over.
    let in_block = |other: &ast::MacroCall| {
        other.syntax().ancestors().skip(1).any(|node| {
            ast::BlockExpr::can_cast(node.kind()) && !node.text_range().contains(call_start)
        })
    };
    let candidates = wrapper_shadow_candidates(facts, &name, trusted);
    let first = candidates.partition_point(|&index| {
        facts
            .calls
            .get(index)
            .is_some_and(|other| other.syntax().text_range().start() < definition_end)
    });
    candidates
        .get(first..)
        .unwrap_or_default()
        .iter()
        .filter_map(|&index| facts.calls.get(index))
        .take_while(|other| other.syntax().text_range().start() < call_start)
        .all(|other| !between(other.syntax()) || in_block(other))
}

/// The indices into `facts.calls` of the calls that are not an inert call
/// of the wrapper `name` under `trusted`, in source order, read once per
/// file and query.
fn wrapper_shadow_candidates(
    facts: &BindingFreeFileIndex,
    name: &str,
    trusted: &[&str],
) -> std::sync::Arc<Vec<usize>> {
    #[cfg(test)]
    WRAPPER_SHADOW_QUERIES.with(|count| count.set(count.get() + 1));
    let key = (
        name.to_string(),
        trusted.iter().map(|name| (*name).to_string()).collect(),
    );
    if let Some(candidates) = facts.wrapper_shadow_candidates.borrow().get(&key) {
        return std::sync::Arc::clone(candidates);
    }
    #[cfg(test)]
    WRAPPER_SHADOW_SCANS.with(|count| count.set(count.get() + 1));
    let candidates: std::sync::Arc<Vec<usize>> = std::sync::Arc::new(
        facts
            .calls
            .iter()
            .enumerate()
            .filter(|(_, other)| !inert_call_of(other, name, trusted))
            .map(|(index, _)| index)
            .collect(),
    );
    facts
        .wrapper_shadow_candidates
        .borrow_mut()
        .insert(key, std::sync::Arc::clone(&candidates));
    candidates
}

/// Whether `other` is a bare call of the wrapper `name` whose tokens are
/// inert under `trusted`.
fn inert_call_of(other: &ast::MacroCall, name: &str, trusted: &[&str]) -> bool {
    bare_macro_name(other).is_some_and(|other_name| other_name == name)
        && other
            .token_tree()
            .is_some_and(|tree| inert_tokens(&non_trivia_tokens(tree.syntax()), trusted))
}

#[cfg(test)]
thread_local! {
    /// Test-only counts of [`wrapper_shadow_candidates`] asks and of the
    /// token scans behind them, so a test can pin one scan per file and
    /// query however many calls ask.
    static WRAPPER_SHADOW_QUERIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static WRAPPER_SHADOW_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether the one local definition `call` names invokes, in its body, a
/// name other than its own that `bound` now holds. Reads the cached
/// definition facts; a call with no single definition answers `false`, as
/// [`binding_free_local_wrapper`] never exempts it.
fn wrapper_body_calls_bound(
    facts: &BindingFreeFileIndex,
    call: &ast::MacroCall,
    bound: &BTreeSet<String>,
) -> bool {
    let Some(name) = bare_macro_name(call) else {
        return false;
    };
    let mut definitions = facts.rules.iter().filter(|rules| {
        rules
            .name()
            .is_some_and(|candidate| candidate.text().trim_start_matches("r#") == name)
    });
    let (Some(definition), None) = (definitions.next(), definitions.next()) else {
        return false;
    };
    facts
        .wrapper_definitions
        .borrow_mut()
        .entry(definition.syntax().text_range().start())
        .or_insert_with(|| WrapperDefinition::of(definition))
        .body_bangs
        .iter()
        .any(|bang| *bang != name && bound.contains(bang))
}

/// The name of a macro call reached by a bare, unqualified path.
fn bare_macro_name(call: &ast::MacroCall) -> Option<String> {
    let path = call.path()?;
    if path.qualifier().is_some() {
        return None;
    }
    path.segment()
        .and_then(|segment| segment.name_ref())
        .map(|name| name.text().trim_start_matches("r#").to_string())
}

fn non_trivia_tokens(node: &SyntaxNode) -> Vec<ra_ap_syntax::SyntaxToken> {
    node.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect()
}

/// Whether macro tokens can bind nothing once expanded: no binding word, no
/// attribute outside [`INERT_ATTRIBUTES`], and no `!` other than a bare
/// trusted `name!`. A unary `!` fails closed too: a `$b:tt` or a
/// repetition can splice it after a name.
fn inert_tokens(tokens: &[SyntaxToken], trusted: &[&str]) -> bool {
    use ra_ap_syntax::SyntaxKind::{BANG, COLON, COLON2, IDENT, L_BRACK, POUND};
    let word =
        |token: &ra_ap_syntax::SyntaxToken| token.text().trim_start_matches("r#").to_string();
    tokens.iter().enumerate().all(|(index, token)| {
        if BINDING_WORDS.contains(&word(token).as_str()) {
            return false;
        }
        match token.kind() {
            BANG => {
                // Even a `!` that reads as unary here may follow a name once
                // a `$b:tt` or a repetition splices it, so only the bare
                // trusted `name!` shape passes.
                let previous = index.checked_sub(1).and_then(|before| tokens.get(before));
                let Some(previous) = previous.filter(|previous| previous.kind() == IDENT) else {
                    return false;
                };
                let qualified = index
                    .checked_sub(2)
                    .and_then(|before| tokens.get(before))
                    .is_some_and(|before| matches!(before.kind(), COLON | COLON2));
                !qualified && trusted.contains(&word(previous).as_str())
            }
            POUND => {
                tokens
                    .get(index + 1)
                    .is_some_and(|open| open.kind() == L_BRACK)
                    && tokens.get(index + 2).is_some_and(|attribute| {
                        attribute.kind() == IDENT
                            && INERT_ATTRIBUTES.contains(&word(attribute).as_str())
                    })
                    && tokens
                        .get(index + 3)
                        .is_some_and(|next| !matches!(next.kind(), COLON | COLON2))
            }
            _ => true,
        }
    })
}

/// The inline module or function body that bounds a `macro_rules!`
/// definition's textual scope, when nothing can carry it further: no
/// `#[macro_use]` on that module or any enclosing one in the file, and no
/// out-of-line `mod name;` inside it (whose file would inherit the scope).
/// `None` for a file-level definition or a `macro` 2.0 item.
fn textual_scope(definition: &SyntaxNode) -> Option<SyntaxNode> {
    ast::MacroRules::cast(definition.clone())?;
    // `#[macro_export]` (also under `cfg_attr`) puts the macro at crate-root
    // path scope, so a bare `assert_eq!` anywhere in the crate root resolves
    // to it whatever item encloses the definition.
    if is_exported_macro(definition) {
        return None;
    }
    let scope = definition.ancestors().skip(1).find(|node| {
        ast::Fn::can_cast(node.kind())
            || ast::Module::cast(node.clone()).is_some_and(|module| module.item_list().is_some())
    })?;
    let carries_out = |module: &ast::Module| {
        module.attrs().any(|attr| {
            attr.syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .any(|token| token.text().trim_start_matches("r#") == "macro_use")
        })
    };
    if definition
        .ancestors()
        .filter_map(ast::Module::cast)
        .any(|module| carries_out(&module))
    {
        return None;
    }
    if scope
        .descendants()
        .filter_map(ast::Module::cast)
        .any(|module| module.item_list().is_none())
    {
        return None;
    }
    Some(scope)
}

/// The inline module or block that bounds a private `use`: the import is
/// visible there and in its descendants only. `None` (workspace-wide) for a
/// file-level or `pub`-visible import, and when the scope holds an
/// out-of-line `mod name;` whose file could reach it through `super`.
fn import_scope(import: &ast::Use) -> Option<SyntaxNode> {
    if import.visibility().is_some() {
        return None;
    }
    let scope = import.syntax().ancestors().skip(1).find(|node| {
        ast::BlockExpr::can_cast(node.kind())
            || ast::Module::cast(node.clone()).is_some_and(|module| module.item_list().is_some())
    })?;
    if scope
        .descendants()
        .filter_map(ast::Module::cast)
        .any(|module| module.item_list().is_none())
    {
        return None;
    }
    Some(scope)
}

/// Whether a macro definition can be named from another crate:
/// `#[macro_export]` (raw or under `cfg_attr`) on `macro_rules!`, or a
/// visibility on a `macro` 2.0 item.
fn is_exported_macro(definition: &SyntaxNode) -> bool {
    if let Some(rules) = ast::MacroRules::cast(definition.clone()) {
        return rules.attrs().any(|attr| {
            attr.syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .any(|token| token.text().trim_start_matches("r#") == "macro_export")
        });
    }
    ast::MacroDef::cast(definition.clone()).is_none_or(|item| item.visibility().is_some())
}

/// A plain, unconditional crate-root import selecting `name`. Conditional
/// attributes, nested imports and unknown selector syntax supply no witness.
/// The broad `MacroUse` ambiguity remains, so absence here proves no safety.
fn literal_macro_use_crate(attr: &ast::Attr, name: &str) -> Option<String> {
    let item = attr.syntax().parent().and_then(ast::ExternCrate::cast)?;
    let file = item.syntax().parent().and_then(ast::SourceFile::cast)?;
    if item
        .attrs()
        .filter(|attribute| {
            attribute
                .simple_name()
                .is_some_and(|name| unraw(&name) == "macro_use")
        })
        .count()
        != 1
        || file
            .attrs()
            .any(|attribute| !macro_declaration_inert_attribute(&attribute))
        || item.attrs().any(|attribute| {
            !macro_declaration_inert_attribute(&attribute)
                && attribute
                    .simple_name()
                    .is_none_or(|name| unraw(&name) != "macro_use")
        })
    {
        return None;
    }
    let selects = if let Some(atom) = attr.as_simple_atom() {
        unraw(&atom) == "macro_use"
    } else if let Some((called, tree)) = attr.as_simple_call() {
        if unraw(&called) != "macro_use" {
            return None;
        }
        let tokens = tree
            .syntax()
            .children_with_tokens()
            .filter(|element| !element.kind().is_trivia())
            .map(|element| element.into_token())
            .collect::<Option<Vec<_>>>()?;
        if tokens.first()?.kind() != ra_ap_syntax::SyntaxKind::L_PAREN
            || tokens.last()?.kind() != ra_ap_syntax::SyntaxKind::R_PAREN
        {
            return None;
        }
        let mut identifier = true;
        let mut found = false;
        for token in &tokens[1..tokens.len() - 1] {
            if identifier {
                if token.kind() != ra_ap_syntax::SyntaxKind::IDENT {
                    return None;
                }
                found |= unraw(token.text()) == name;
            } else if token.kind() != ra_ap_syntax::SyntaxKind::COMMA {
                return None;
            }
            identifier = !identifier;
        }
        found
    } else {
        false
    };
    let source = item.name_ref()?;
    let krate = unraw(source.text()).to_string();
    (selects && krate != "self").then_some(krate)
}

/// Built-in metadata that preserves the surrounding declaration. Unknown
/// attributes (including `cfg`/`cfg_attr`) stay outside the plain-export slice.
fn macro_declaration_inert_attribute(attr: &ast::Attr) -> bool {
    attr.simple_name().is_some_and(|name| {
        matches!(
            unraw(&name),
            "allow"
                | "warn"
                | "deny"
                | "forbid"
                | "doc"
                | "no_std"
                | "no_core"
                | "no_implicit_prelude"
        )
    })
}

/// Literal unconditional `#[macro_export] macro_rules!` declarations directly
/// in a library root. This is an existence witness, never an export inventory:
/// modules, reexports, conditional/generated declarations and macro bodies are
/// intentionally not followed. A missing name cannot establish its absence.
pub(crate) fn literal_root_macro_exports(source: &str) -> BTreeMap<String, usize> {
    let Some(parse) = parse_clean_source_file(source) else {
        return BTreeMap::new();
    };
    let file = parse.tree();
    if file
        .attrs()
        .any(|attr| !macro_declaration_inert_attribute(&attr))
    {
        return BTreeMap::new();
    }
    let lines = LineIndex::new(source);
    file.syntax()
        .children()
        .filter_map(ast::MacroRules::cast)
        .filter(|rules| {
            let mut exported = false;
            let plain = rules.attrs().all(|attr| {
                if attr
                    .as_simple_atom()
                    .is_some_and(|name| unraw(&name) == "macro_export")
                {
                    exported = true;
                    true
                } else {
                    macro_declaration_inert_attribute(&attr)
                }
            });
            plain && exported
        })
        .filter_map(|rules| {
            let name = rules.name()?;
            Some((
                unraw(name.text()).to_string(),
                lines.line(name.syntax().text_range().start()),
            ))
        })
        .collect()
}

/// What a macro definition's body may bind wherever it expands (#5991).
#[derive(Default)]
struct MacroBodyBindings {
    /// A word the expansion may apply to any name: `macro_use` or
    /// `no_implicit_prelude`.
    any: Option<String>,
    /// The first glob `use` whose root is not this crate.
    glob: Option<String>,
    /// Trusted names the body defines (`macro_rules! assert_eq`, `macro
    /// assert_eq`) or imports (`use x::assert_eq;`, `use x::y as assert_eq;`).
    names: Vec<String>,
    /// The body carries `macro_export`, so what it defines leaves the crate.
    exports: bool,
    /// The body defines or imports a name its caller passes in (`macro_rules!
    /// $name`, `macro $name`, `use x::$n`, `use $n;`). A call of an untrusted
    /// macro records the names in its arguments, but a call whose own name is
    /// trusted is never read, so a local `vec!` like this may bind any name.
    /// The text is the binding.
    binds_fragment: Option<String>,
}

/// The tokens a definition's rules may emit. A `matcher => transcriber`
/// rule, or a `macro` 2.0 `name(args) { body }` argument list, matches the
/// invocation's tokens and emits nothing, so a literal
/// `use other::assert_eq;` in it binds nothing (#5991 review): each such
/// group is skipped with its arrow, and only the transcriber is read.
/// Rule-level punctuation and the outermost delimiters are dropped; every
/// token inside a transcriber, nested delimiters included, is kept so a
/// `use` tree's bounds stay readable. A rule-level group without a
/// following `=>` or group is kept, so an unrecognized shape cannot hide a
/// binding. A nested definition's own rules sit inside a transcriber and
/// are read in full, which can only over-approximate.
fn transcriber_tokens(tokens: &[SyntaxToken]) -> Vec<&ra_ap_syntax::SyntaxToken> {
    use ra_ap_syntax::SyntaxKind::{
        EQ, L_BRACK, L_CURLY, L_PAREN, R_ANGLE, R_BRACK, R_CURLY, R_PAREN,
    };
    let opens = |kind: ra_ap_syntax::SyntaxKind| matches!(kind, L_PAREN | L_CURLY | L_BRACK);
    let closes = |kind: ra_ap_syntax::SyntaxKind| matches!(kind, R_PAREN | R_CURLY | R_BRACK);
    // One past the group's closing delimiter, or `None` when unbalanced.
    let group_end = |start: usize| {
        let mut depth = 1usize;
        let mut at = start + 1;
        while at < tokens.len() {
            if opens(tokens[at].kind()) {
                depth += 1;
            } else if closes(tokens[at].kind()) {
                depth -= 1;
                if depth == 0 {
                    return Some(at + 1);
                }
            }
            at += 1;
        }
        None
    };
    let mut emitted = Vec::new();
    let mut depth = 0usize;
    let mut at = 0usize;
    while at < tokens.len() {
        let kind = tokens[at].kind();
        // At rule level, a group is the matcher when `=` `>` follows its
        // close, or a `macro` 2.0 argument list when another group follows;
        // token trees keep `=` and `>` as separate tokens.
        if depth == 1
            && opens(kind)
            && let Some(end) = group_end(at)
        {
            let followed_by_arrow = tokens.get(end).is_some_and(|token| token.kind() == EQ)
                && tokens
                    .get(end + 1)
                    .is_some_and(|token| token.kind() == R_ANGLE);
            let followed_by_body = tokens.get(end).is_some_and(|token| opens(token.kind()));
            if followed_by_arrow {
                at = end + 2;
                continue;
            }
            if followed_by_body {
                at = end;
                continue;
            }
        }
        if opens(kind) {
            depth += 1;
            if depth > 2 {
                emitted.push(&tokens[at]);
            }
        } else if closes(kind) {
            if depth > 2 {
                emitted.push(&tokens[at]);
            }
            depth = depth.saturating_sub(1);
        } else if depth >= 1 {
            emitted.push(&tokens[at]);
        }
        at += 1;
    }
    emitted
}

/// The binding items in a `macro_rules!` or `macro` body. A body is a token
/// tree, so the items it emits never parse into the `MacroRules`, `Use` or
/// `Attr` nodes the scan reads; this reads them from the tokens its rules
/// emit instead. Only binding positions count, so a test-generating macro
/// whose body calls `assert_eq!` and holds `use super::*;` binds nothing.
/// `None` when the node is not a macro definition.
fn macro_body_bindings(
    definition: &SyntaxNode,
    trusted: &dyn Fn(&str) -> bool,
    drop_in_ok: &dyn Fn(&str, &str, bool) -> bool,
) -> Option<MacroBodyBindings> {
    use ra_ap_syntax::SyntaxKind::{BANG, COLON, COLON2, COMMA, DOLLAR, R_CURLY, SEMICOLON, STAR};
    if !ast::MacroRules::can_cast(definition.kind()) && !ast::MacroDef::can_cast(definition.kind())
    {
        return None;
    }
    let tokens: Vec<_> = definition
        .children()
        .filter(|child| child.kind() == ra_ap_syntax::SyntaxKind::TOKEN_TREE)
        .flat_map(|tree| non_trivia_tokens(&tree))
        .collect();
    let tokens = transcriber_tokens(&tokens);
    let word = |index: usize| {
        tokens
            .get(index)
            .map(|token| token.text().trim_start_matches("r#"))
    };
    let kind = |index: usize| tokens.get(index).map(|token| token.kind());
    let mut names: Vec<String> = Vec::new();
    let mut exports = false;
    let mut binds_fragment = None;
    let mut glob = None;
    let mut add = |name: &str| {
        if trusted(name) && !names.iter().any(|known| known == name) {
            names.push(name.to_string());
        }
    };
    for (index, token) in tokens.iter().enumerate() {
        match token.text().trim_start_matches("r#") {
            "macro_use" | "no_implicit_prelude" => {
                return Some(MacroBodyBindings {
                    any: Some(token.text().to_string()),
                    ..MacroBodyBindings::default()
                });
            }
            "macro_export" => exports = true,
            "macro_rules" if kind(index + 1) == Some(BANG) => {
                if kind(index + 2) == Some(DOLLAR) {
                    binds_fragment =
                        Some(format!("macro_rules! ${}", word(index + 3).unwrap_or("")));
                }
                if let Some(name) = word(index + 2) {
                    add(name);
                }
            }
            "macro" => {
                if kind(index + 1) == Some(DOLLAR) {
                    binds_fragment = Some(format!("macro ${}", word(index + 2).unwrap_or("")));
                }
                if let Some(name) = word(index + 1) {
                    add(name);
                }
            }
            "use" => {
                let end = (index + 1..tokens.len())
                    .find(|&at| kind(at) == Some(SEMICOLON))
                    .unwrap_or(tokens.len());
                let mut start = index + 1;
                while matches!(kind(start), Some(COLON | COLON2)) {
                    start += 1;
                }
                // `use root::name;` of a verified drop-in binds the standard
                // assertion's meaning, as it does outside a macro (#8149).
                // A token tree keeps `::` as two `:` tokens, so accept both.
                let separator = if kind(start + 1) == Some(COLON2) {
                    1
                } else if kind(start + 1) == Some(COLON) && kind(start + 2) == Some(COLON) {
                    2
                } else {
                    0
                };
                if separator > 0
                    && end == start + 2 + separator
                    && let (Some(root), Some(name)) = (word(start), word(start + 1 + separator))
                    && drop_in_ok(root, name, start > index + 1)
                {
                    continue;
                }
                // `$crate` is this crate; any other fragment is unknown.
                let root = if kind(start) == Some(DOLLAR) {
                    word(start + 1).filter(|word| *word == "crate")
                } else {
                    word(start).filter(|word| matches!(*word, "crate" | "self" | "super"))
                };
                for at in start..end {
                    if kind(at) == Some(STAR) && root.is_none() && glob.is_none() {
                        let path: String = tokens
                            .get(index + 1..end)
                            .unwrap_or_default()
                            .iter()
                            .map(|token| token.text())
                            .collect();
                        glob = Some(format!("use {path}"));
                    }
                    // A fragment that is the effective imported leaf names
                    // what the expansion imports: past the root
                    // (`use x::$n;`) or as the whole tree (`use $n;`). A
                    // renamed one (`use $n as x`) binds the rename, and one
                    // before `::` only qualifies the path; `$crate` is this
                    // crate.
                    if kind(at) == Some(DOLLAR)
                        && word(at + 1) != Some("crate")
                        && (at + 2 >= end || matches!(kind(at + 2), Some(COMMA | R_CURLY)))
                    {
                        binds_fragment = Some(format!("use ${}", word(at + 1).unwrap_or("")));
                    }
                    let Some(name) = word(at) else { continue };
                    // What a `use` binds ends its tree: a last segment or a
                    // rename target (`as name`), so a renamed-away segment
                    // (`assert_eq as check`) binds nothing.
                    let last = at + 1 >= end || matches!(kind(at + 1), Some(COMMA | R_CURLY));
                    if last {
                        add(name);
                    }
                }
            }
            _ => {}
        }
    }
    Some(MacroBodyBindings {
        any: None,
        glob,
        names,
        exports,
        binds_fragment,
    })
}

/// The item's text without attributes, doc comments or body: `mod name;` or
/// `extern crate name;` for the `#[macro_use]` sites this names.
fn item_head(item: &SyntaxNode) -> String {
    let text: String = item
        .children_with_tokens()
        .filter(|element| {
            !matches!(
                element.kind(),
                ra_ap_syntax::SyntaxKind::ATTR | ra_ap_syntax::SyntaxKind::COMMENT
            )
        })
        .map(|element| element.to_string())
        .collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    text.split('{').next().unwrap_or(&text).trim().to_string()
}

/// Line of the item's first non-attribute token (the `mod`/`extern`
/// keyword), so a multi-attribute item points at the declaration.
fn item_line(item: &SyntaxNode, source: &str) -> usize {
    let offset = item
        .children_with_tokens()
        .find(|element| {
            !matches!(
                element.kind(),
                ra_ap_syntax::SyntaxKind::ATTR | ra_ap_syntax::SyntaxKind::COMMENT
            ) && !element.kind().is_trivia()
        })
        .map_or_else(
            || item.text_range().start(),
            |element| element.text_range().start(),
        );
    LineIndex::new(source).line(offset)
}

/// This recognizes one bounded syntax form, not a macro evaluator: a sole
/// `($($name:tt)*) => {}` rule consumes any invocation and emits no tokens.
/// Other matchers, arms, attributes and nonempty transcribers stay opaque.
fn empty_catch_all(item: &ast::MacroRules) -> bool {
    if item.attrs().next().is_some() {
        return false;
    }
    let Some(tree) = item.token_tree() else {
        return false;
    };
    let tokens: Vec<_> = tree
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    let mut text: Vec<_> = tokens.iter().map(|token| token.text()).collect();
    if text.len() == 17 && text.get(15) == Some(&";") {
        text.remove(15);
    }
    // Token-tree parsing retains `=` and `>` as separate punctuation tokens;
    // unlike expression grammar it does not combine them into FAT_ARROW.
    text.len() == 16
        && tokens
            .get(5)
            .is_some_and(|token| token.kind() == ra_ap_syntax::SyntaxKind::IDENT)
        && text[..5] == ["{", "(", "$", "(", "$"]
        && text[6..] == [":", "tt", ")", "*", ")", "=", ">", "{", "}", "}"]
}

fn local_empty_macros(root: &SyntaxNode) -> BTreeMap<String, ast::MacroRules> {
    empty_macros_defined_in(root, false)
}

/// The empty catch-all `macro_rules!` defined once in `root`: at file or
/// item-list level, and with `in_blocks` also as a statement in a block
/// (a test-local `macro_rules! discard { ($($t:tt)*) => {}; }`, #15539),
/// whose textual scope [`resolves_empty_local`] still checks.
fn empty_macros_defined_in(
    root: &SyntaxNode,
    in_blocks: bool,
) -> BTreeMap<String, ast::MacroRules> {
    let mut counts = BTreeMap::<String, usize>::new();
    let mut candidates = BTreeMap::new();
    for node in root.descendants() {
        let rule = ast::MacroRules::cast(node.clone());
        let name = rule
            .as_ref()
            .and_then(|item| item.name())
            .or_else(|| ast::MacroDef::cast(node.clone()).and_then(|item| item.name()));
        let Some(name) = name else {
            continue;
        };
        let name = name.text().to_string();
        *counts.entry(name.clone()).or_default() += 1;
        if !name.starts_with("r#")
            && let Some(rule) = rule
            && empty_catch_all(&rule)
            && rule.syntax().parent().is_some_and(|parent| {
                ast::SourceFile::can_cast(parent.kind())
                    || ast::ItemList::can_cast(parent.kind())
                    || (in_blocks && ast::StmtList::can_cast(parent.kind()))
            })
        {
            candidates.insert(name, rule);
        }
    }
    candidates.retain(|name, _| counts.get(name) == Some(&1));
    candidates
}

/// Whether every `return` in `item` (one function's text) leaves that
/// function: the text parses cleanly and no `return` sits inside a closure,
/// an `async` or `const` block, or a nested `fn` item, where it would end
/// only that inner body.
///
/// A pure function of `item`, so it is read once per run scope (#11738): one
/// long owner with many changed lines asked it, with a fresh parse of the
/// whole owner, once per changed line.
pub(crate) fn returns_leave_the_function(item: &str) -> bool {
    super::run_memo::memoize(
        super::run_memo::Product::ReturnsLeaveTheFunction,
        0,
        item,
        || returns_leave_the_function_uncached(item),
    )
}

#[cfg(test)]
thread_local! {
    /// How many owner texts this thread has parsed for
    /// [`returns_leave_the_function`].
    static RETURNS_LEAVE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many owner texts this thread has parsed for
/// [`returns_leave_the_function`] (#11738 read-count proof).
#[cfg(test)]
pub(crate) fn returns_leave_reads() -> usize {
    RETURNS_LEAVE_READS.with(std::cell::Cell::get)
}

/// [`returns_leave_the_function`] without the run memo.
pub(crate) fn returns_leave_the_function_uncached(item: &str) -> bool {
    #[cfg(test)]
    RETURNS_LEAVE_READS.with(|reads| reads.set(reads.get() + 1));
    parse_clean_source_file(item).is_some_and(|parse| {
        parse
            .tree()
            .syntax()
            .descendants()
            .filter(|node| ast::ReturnExpr::can_cast(node.kind()))
            .all(|node| {
                node.ancestors()
                    .filter(|parent| ast::Fn::can_cast(parent.kind()))
                    .count()
                    <= 1
                    && !node.ancestors().any(|parent| {
                        ast::ClosureExpr::can_cast(parent.kind())
                            || ast::BlockExpr::cast(parent).is_some_and(|block| {
                                block.async_token().is_some() || block.const_token().is_some()
                            })
                    })
            })
    })
}

/// The empty catch-all `macro_rules!` names a file defines once at file or
/// item-list level. Only a `macro_rules!` item is a candidate, so a source
/// that never spells the keyword has none and is not parsed (#18913).
pub(crate) fn local_empty_macro_names(source: &str) -> BTreeSet<String> {
    if !source.contains("macro_rules") {
        return BTreeSet::new();
    }
    // #13754: pure in the text; a long-lived server keeps the answer.
    static KEPT: std::sync::LazyLock<
        crate::analysis::process_text_memo::ProcessTextMemo<(), BTreeSet<String>>,
    > = std::sync::LazyLock::new(Default::default);
    crate::analysis::process_text_memo::kept_by_text(
        &KEPT,
        source,
        |names| 1 + names.iter().map(|name| name.len() + 32).sum::<usize>(),
        || local_empty_macro_names_uncached(source),
    )
}

fn local_empty_macro_names_uncached(source: &str) -> BTreeSet<String> {
    parse_clean_source_file(source)
        .map(|parse| {
            local_empty_macros(parse.tree().syntax())
                .into_keys()
                .collect()
        })
        .unwrap_or_default()
}

fn resolves_empty_local(call: &ast::MacroCall, empty: &BTreeMap<String, ast::MacroRules>) -> bool {
    let Some(path) = call.path() else {
        return false;
    };
    let Some(definition) = empty.get(&path.syntax().text().to_string()) else {
        return false;
    };
    let Some(scope) = definition.syntax().parent() else {
        return false;
    };
    definition.syntax().text_range().end() <= call.syntax().text_range().start()
        && call.syntax().ancestors().any(|ancestor| ancestor == scope)
}

/// Discarded call-argument spans from the same bounded local resolver used by
/// execution admission, widened to empty macros a block defines (#15539).
/// This only removes evidence; workspace macro ambiguity still independently
/// refuses positive assertion admission.
pub(crate) fn empty_local_macro_invocation_ranges(
    root: &SyntaxNode,
) -> Vec<std::ops::Range<usize>> {
    let empty = empty_macros_defined_in(root, true);
    if empty.is_empty() {
        return Vec::new();
    }
    root.descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| resolves_empty_local(call, &empty))
        .map(|call| {
            let range = call.syntax().text_range();
            u32::from(range.start()) as usize..u32::from(range.end()) as usize
        })
        .collect()
}

/// #8051: every bare `debug_assert_eq!` call in `source`, as (line, text) in
/// the same spelling [`owner_pin_assertions`] keys its context by. Empty when
/// the file does not parse cleanly. The caller keeps the per-file result and
/// filters it to a test's lines.
/// Every `debug_assert_eq!` call in `source`, bare or under a `std`/`core`
/// root (#8637). A rooted call is only nominated here: the owner pin's
/// root proof (#7857) decides whether that root is the standard library.
pub(crate) fn debug_assert_eq_calls(source: &str) -> Vec<(usize, String)> {
    let Some(parse) = parse_clean_source_file(source) else {
        return Vec::new();
    };
    let lines = LineIndex::new(source);
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| {
            call.path().is_some_and(|path| {
                path.syntax()
                    .text()
                    .to_string()
                    .split_whitespace()
                    .collect::<String>()
                    .strip_suffix("debug_assert_eq")
                    .is_some_and(|root| {
                        matches!(root, "" | "std::" | "core::" | "::std::" | "::core::")
                    })
            })
        })
        .map(|call| {
            let range = call.syntax().text_range();
            (
                lines.line(range.start()),
                slice_macro_call_text(source, range.start(), range.end()),
            )
        })
        .collect()
}

pub(crate) fn owner_pin_assertions(source: &str, trusted: &[&str]) -> OwnerPinAssertions {
    owner_pin_assertions_with_matches(source, trusted, false, None, &[], false)
}

/// [`owner_pin_assertions`] for a test file whose package enables
/// `default_features` in a plain `cargo test` (#8780): a plain `#[cfg(..)]`
/// on the test or an enclosing module that is provably true under exactly
/// those features no longer refuses the test's assertions. `None` resolves
/// no feature gate, as [`owner_pin_assertions`] does.
///
/// `matches_context` selects the same execution authority for return/error
/// `assert!(matches!(..))`. A sole assertion can discriminate through an
/// expected panic's inverted success condition. This establishes execution
/// only, never a value pin.
///
/// `settled_crates` are the test crates whose name means the crate in every
/// module of the workspace (#23036); see [`extern_crate_path_holds`].
pub(crate) fn owner_pin_assertions_with_default_features(
    source: &str,
    trusted: &[&str],
    matches_context: bool,
    default_features: Option<&BTreeSet<String>>,
    settled_crates: &[&'static str],
) -> OwnerPinAssertions {
    let read = || {
        owner_pin_assertions_with_matches(
            source,
            trusted,
            matches_context,
            default_features,
            settled_crates,
            true,
        )
    };
    // #13754: a long-lived server reads each unchanged file once.
    process_readings::reading_through(
        process_readings::process_readings(),
        source,
        trusted,
        matches_context,
        default_features,
        settled_crates,
        read,
    )
}

/// An attribute that changes nothing in a test build: a `cfg_attr` whose
/// condition no test build meets, so its attributes are not there, or a `cfg`
/// that every test build meets, such as `#[cfg(not(miri))]` (#17332).
fn is_inert_cfg_in_a_test_build(attr: &ast::Attr) -> bool {
    is_inactive_cfg_attr(attr) || is_met_cfg(attr)
}

/// A `cfg` whose condition every test build meets, so the item stays.
fn is_met_cfg(attr: &ast::Attr) -> bool {
    matches!(attr.meta(), Some(ast::Meta::CfgMeta(_)))
        && attribute_test_build_availability(&attr.syntax().text().to_string()) == Some(true)
}

/// A `cfg_attr` whose condition no test build meets, so its attributes are not
/// there.
fn is_inactive_cfg_attr(attr: &ast::Attr) -> bool {
    matches!(attr.meta(), Some(ast::Meta::CfgAttrMeta(meta))
    if meta.metas().next().is_some()
        && meta.cfg_predicate().is_some_and(|condition| {
            attribute_test_build_availability(&format!("#[cfg({})]", condition.syntax().text()))
                == Some(false)
        }))
}

fn matches_preserves_assertion_execution(attr: &ast::Attr, function: &ast::Fn) -> bool {
    if is_inert_cfg_in_a_test_build(attr) {
        return true;
    }
    if attr.simple_name().as_deref() != Some("should_panic") {
        return false;
    }
    let Some(list) = function.body().and_then(|body| body.stmt_list()) else {
        return false;
    };
    if list.tail_expr().is_some() {
        return false;
    }
    let mut statements = list.statements();
    let (Some(ast::Stmt::ExprStmt(statement)), None) = (statements.next(), statements.next())
    else {
        return false;
    };
    let Some(ast::Expr::MacroExpr(expression)) = statement.expr() else {
        return false;
    };
    let Some(call) = expression.macro_call() else {
        return false;
    };
    call.path()
        .and_then(|path| path.segment())
        .and_then(|segment| segment.name_ref())
        .is_some_and(|name| name.text() == "assert")
        && invoked_macro_names(call.syntax())
            .iter()
            .map(|path| path.rsplit("::").next().unwrap_or(path))
            .collect::<BTreeSet<_>>()
            == BTreeSet::from(["assert", "matches"])
}

/// `whole_file` says `source` is a test file's text, with the tests its own
/// macros write expanded in place: the only reading whose consumer proves a
/// crate-qualified drop-in assertion against the file's bindings and the
/// crate's manifests (#19683). A lone macro expansion, a property block or a
/// doc example shows none of the file's imports, so a qualified drop-in stays
/// refused there.
fn owner_pin_assertions_with_matches(
    source: &str,
    trusted: &[&str],
    matches_context: bool,
    default_features: Option<&BTreeSet<String>>,
    settled_crates: &[&'static str],
    whole_file: bool,
) -> OwnerPinAssertions {
    let mut result = OwnerPinAssertions::default();
    let Some(parse) = parse_clean_source_file(source) else {
        return result;
    };
    result.parsed = true;
    // A macro body is tokens, not calls: a drop-in path it writes is in no
    // call list the consumer proves, and its expansion may land in a test
    // body, so a file whose macro definitions name a drop-in crate admits
    // no qualified drop-in at all.
    let drop_ins = whole_file
        && !parse.tree().syntax().descendants().any(|node| {
            matches!(node.kind(), SyntaxKind::MACRO_RULES | SyntaxKind::MACRO_DEF)
                && node.descendants_with_tokens().any(|token| {
                    token.kind() == SyntaxKind::IDENT
                        && token.as_token().is_some_and(|token| {
                            let name = token.text();
                            DROP_IN_ASSERTION_CRATES
                                .contains(&name.strip_prefix("r#").unwrap_or(name))
                        })
                })
        });
    let _extern_crate_scan = ExternCrateScan::enter(settled_crates);
    let _module_scan = scan_memo::ModuleScan::enter(
        super::native_host_items::is_native_host_test_build(default_features),
    );
    result.file_binds_test = file_binds_test_name(parse.tree().syntax());
    let lines = LineIndex::new(source);
    let empty_macros = local_empty_macros(parse.tree().syntax());
    // Read once for the file, and only if a test calls an unread macro.
    let exiting_macros = std::cell::OnceCell::new();
    let defines_exit = |name: &str| {
        exiting_macros
            .get_or_init(|| macro_exit::macros_defined_with_an_exit(parse.tree().syntax()))
            .contains(name)
    };
    let json_uses = literal_json_uses(&parse.tree());
    // A guard twin's discrimination assumes its `return Err(..)` is the
    // prelude variant: only then does a changed owner fail the test. A file
    // that binds the value name `Err` anywhere may route that return to an
    // `Ok`, so its guards are never twin candidates (#7130 review).
    let err_bound = file_binds_value_name(parse.tree().syntax(), "Err");
    let process_names = StdProcessNames::of_file(parse.tree().syntax());
    let file_renames_imports = super::renamed_import::spells_a_renaming_import(source);
    // One scope index per file, shared by every test function's alias read.
    let scope_index =
        file_renames_imports.then(|| super::name_scope::TreeScopeIndex::new(&parse.tree(), &lines));
    for module in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
    {
        if module.item_list().is_some() {
            continue;
        }
        let (Some(token), Some(name)) = (module.mod_token(), module.name()) else {
            continue;
        };
        let key = (
            lines.line(token.text_range().start()),
            format!("mod {};", name.text()),
        );
        // #14116: a plain `#[cfg(..)]` on the declaration that the package's
        // default features settle on mounts the module in a plain
        // `cargo test`, the rule #8780 applies to a test's own gate.
        let context = item_context_refusal(module.syntax(), default_features).is_none();
        let admitted = ModuleDeclarationAdmission {
            context,
            source_preserved: context
                && item_attributes_preserve_source_items(module.syntax(), default_features),
        };
        result
            .module_declarations
            .entry(key)
            .and_modify(|previous| *previous = ModuleDeclarationAdmission::default())
            .or_insert(admitted);
    }
    // A file that spells a renaming import writes calls as other text than the
    // source shows (#14558); no tolerance call is read there.
    let tolerance_calls = if file_renames_imports {
        Vec::new()
    } else {
        tolerance_calls_in(parse.tree().syntax(), source, &lines)
    };
    let mut identities = BTreeMap::<FunctionKey, usize>::new();
    let mut fn_names = BTreeMap::<String, Vec<ast::Fn>>::new();
    for function in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
    {
        if let Some(name) = function.name() {
            fn_names
                .entry(name.text().to_string())
                .or_default()
                .push(function);
        }
    }
    for function in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
    {
        let (Some(name), Some(token), Some(body)) =
            (function.name(), function.fn_token(), function.body())
        else {
            continue;
        };
        let key = (
            lines.line(token.text_range().start()),
            lines.line_for_range_end(function.syntax().text_range().end()),
            name.text().to_string(),
        );
        *identities.entry(key.clone()).or_default() += 1;
        let operand_try = if is_test_function(&function) {
            OperandTry::FailsTest
        } else {
            OperandTry::MayLeave
        };
        // An outcome-settling attribute is named first wherever it sits: it
        // is evidence of a gap, which RIPR-SPEC-0240 must not withhold.
        let ladder_reading = |trusted: &[&str],
                              skip_closure_exits: bool|
         -> Option<AssertionContextRefusal> {
            if let Some(attr) = function.attrs().find(|attr| {
                attribute_settles_test_outcome(&attr.syntax().text().to_string())
                    && !(matches_context && matches_preserves_assertion_execution(attr, &function))
            }) {
                Some(AssertionContextRefusal::TestAttribute(
                    attr.syntax().text().to_string(),
                ))
            } else if function.async_token().is_some()
                && !function.attrs().any(|attr| {
                    let test = function.syntax();
                    tokio_test_runs_body(&attr, test)
                        || argument_free_async_test_runs_body(&attr, test)
                        || test_log_test_runs_body(&attr, test)
                })
            {
                Some(AssertionContextRefusal::AsyncTest)
            } else if let Some(refusal) = has_escape_among(
                body.syntax(),
                trusted,
                &empty_macros,
                &json_uses,
                LITERAL_NESTED_EXPANSIONS,
                EscapeAllowances {
                    matches: matches_context,
                    drop_ins,
                    skip_closure_exits,
                },
                operand_try,
                Some(&defines_exit),
            ) {
                if let AssertionContextRefusal::OpaqueMacro(ref path)
                | AssertionContextRefusal::UnreadMacro(ref path) = refusal
                {
                    if super::bolero::bolero_macro_escape_allowed(&function, source, path) {
                        None
                    } else {
                        Some(refusal)
                    }
                } else {
                    Some(refusal)
                }
            } else if let Some(attr) = function.attrs().find(|attr| {
                !(runs_body_unchanged(attr, function.syntax())
                    || default_enabled_gate(attr, default_features)
                    || matches_context && matches_preserves_assertion_execution(attr, &function))
            }) {
                // #14028: name the rebinding import, not the attribute itself.
                if attr.simple_name().as_deref() == Some("test") {
                    Some(AssertionContextRefusal::TestRebound)
                } else {
                    Some(AssertionContextRefusal::TestAttribute(
                        attr.syntax().text().to_string(),
                    ))
                }
            } else {
                item_context_refusal(function.syntax(), default_features)
            }
        };
        let ladder = |trusted: &[&str]| ladder_reading(trusted, false);
        let refusal = ladder(trusted);
        // #19186: every other refusal names a limit of the reading or a shape
        // that can keep the assertion from running; this one is read last so
        // it never replaces them. An outcome-settling attribute above already
        // names `#[should_panic]`, so an expected-panic test never reaches it.
        let refusal = refusal.or_else(|| {
            if !is_test_function(&function) {
                return None;
            }
            always_failing::always_failing_statement(&body, &[])
                .map(AssertionContextRefusal::AlwaysFailingStatement)
        });
        let tolerance = (is_test_function(&function) && !is_test_case_function(&function))
            .then(|| {
                tolerance_function_facts(
                    &function,
                    &body,
                    &tolerance_calls,
                    &ladder,
                    trusted,
                    &process_names,
                )
            })
            .flatten();
        // #10389: a function refused only for a nested comparison macro keeps
        // its per-assertion verdicts, so a caller that trusts those macros
        // still sees a dead context the function-level scan reported first.
        let comparison_clean = matches!(refusal, Some(AssertionContextRefusal::MacroOperandExit(_)))
                && has_escape_among(
                    body.syntax(),
                    trusted,
                    &empty_macros,
                    &json_uses,
                    &[COMPARISON_NESTED_MACROS, LITERAL_NESTED_EXPANSIONS].concat(),
                    EscapeAllowances {
                        matches: false,
                        drop_ins,
                        skip_closure_exits: false,
                    },
                    operand_try,
                    None,
                )
                .is_none()
                && function.attrs().all(|attr| {
                    runs_body_unchanged(&attr, function.syntax())
                        || default_enabled_gate(&attr, default_features)
                })
                && item_context_refusal(function.syntax(), default_features).is_none()
                // #19186: the nested-macro refusal above kept the
                // always-failing reading from running. A caller that trusts
                // the comparison macros must not credit a test that fails on
                // every run, so such a test keeps the strict refusal.
                && !(is_test_function(&function)
                    && always_failing::always_failing_statement(&body, COMPARISON_NESTED_MACROS)
                        .is_some());
        // #20164, #23518: a `return` or `?` inside a closure that does not
        // hold the assertion cannot skip it, so that one refusal is read past
        // here, with every later gate applied again. [`eager_path`] refuses
        // the assertions such a closure holds. A process exit in the closure
        // leaves the test too, so a test that calls one keeps the refusal.
        let refusal = refusal.filter(|refusal| {
            !(matches!(refusal, AssertionContextRefusal::ClosureExit)
                && is_test_function(&function)
                && !is_test_case_function(&function)
                && ladder_reading(trusted, true).is_none()
                && always_failing::always_failing_statement(&body, &[]).is_none()
                && !process_names.calls_an_exit(
                    &function,
                    &exiting_helpers_of(process_names.exiting_functions(), function.syntax()),
                ))
        });
        let branch_held =
            (is_test_function(&function) && !is_test_case_function(&function) && refusal.is_none())
                .then(|| branch_held_facts(&function, &process_names, source, &lines))
                .flatten();
        if let (Some(refusal), false) = (&refusal, comparison_clean) {
            // Only test functions are queried (`#[test]`, `#[tokio::test]`);
            // a refused helper still counts toward duplicate detection. A
            // refused `#[test_case]` function stays unidentified: the
            // `=> expected` form generates an assertion no scan reads, so
            // it must keep reading as unknown rather than as a gap.
            if is_test_function(&function) && !is_test_case_function(&function) {
                insert_function(
                    &mut result.functions,
                    key,
                    FunctionAssertions {
                        // The tolerance reading answers for this text only.
                        body: tolerance
                            .as_ref()
                            .map_or_else(BodyFingerprint::default, |_| {
                                BodyFingerprint::of(&slice_text(
                                    source,
                                    token.text_range().start(),
                                    function.syntax().text_range().end(),
                                ))
                            }),
                        refusal: Some(refusal.clone()),
                        // #20115: the always-failing reading yields to a
                        // macro that may be rebound, so it keeps the names.
                        macros: if matches!(
                            refusal,
                            AssertionContextRefusal::AlwaysFailingStatement(_)
                        ) {
                            invoked_macro_names(function.syntax())
                        } else {
                            BTreeSet::new()
                        },
                        tolerance,
                        branch_held,
                        ..FunctionAssertions::default()
                    },
                );
            }
            continue;
        }
        // #14558: the fact pass may write a renaming import's calls as the
        // path they stand for; the aliased form below answers for that text.
        let aliases = scope_index.as_ref().map_or_else(Vec::new, |index| {
            super::renamed_import::aliases_of_fn(&function, &lines, index)
        });
        let body_source = slice_text(
            source,
            token.text_range().start(),
            function.syntax().text_range().end(),
        );
        let mut candidates = MacroCandidates::new();
        for call in function
            .syntax()
            .descendants()
            .filter_map(ast::MacroCall::cast)
        {
            // `assert!` is collected for the bool-owner pin and
            // `debug_assert_eq!` for its profile limit (#8051); the classify
            // side decides which spelling a pin may use.
            if call
                .path()
                .is_none_or(|path| !names_candidate_assertion(&path.syntax().text().to_string()))
            {
                continue;
            }
            let range = call.syntax().text_range();
            let assertion = (
                lines.line(range.start()),
                slice_macro_call_text(source, range.start(), range.end()),
            );
            candidates
                .entry(assertion)
                .or_default()
                .push(call.syntax().clone());
        }
        // #6578: an inline expect-test comparison
        // (`expect![["alice: 42"]].assert_eq(&render_row("alice", 41))`) or
        // golden-file one (`expect_file!["out.txt"].assert_eq(..)`) is a
        // method call on the bare macro's value; the classify side decides
        // which spelling pins.
        for call in function
            .syntax()
            .descendants()
            .filter_map(ast::MethodCallExpr::cast)
        {
            if !is_expect_test_comparison(&call)
                || !matches!(
                    expect_test_receiver(&call).as_deref(),
                    Some("expect" | "expect_file")
                )
                || call
                    .name_ref()
                    .is_none_or(|name| name.text() != "assert_eq")
            {
                continue;
            }
            let range = call.syntax().text_range();
            let assertion = (
                lines.line(range.start()),
                slice_macro_call_text(source, range.start(), range.end()),
            );
            candidates
                .entry(assertion)
                .or_default()
                .push(call.syntax().clone());
        }
        // #22844: `check("abc").unwrap();` as a whole statement is the check
        // that the call succeeded. Extraction spells it without its `;`.
        for call in function
            .syntax()
            .descendants()
            .filter_map(ast::MethodCallExpr::cast)
            .filter(is_unwrap_statement)
        {
            let range = call.syntax().text_range();
            let assertion = (
                lines.line(range.start()),
                slice_text(source, range.start(), range.end())
                    .trim()
                    .to_string(),
            );
            candidates
                .entry(assertion)
                .or_default()
                .push(call.syntax().clone());
        }
        // RIPR-SPEC-0197: a terminal Err-return guard is the assertion twin
        // of its negated condition (RIPR-SPEC-0154), keyed by its `if` line
        // and condition as [`err_return_guard_key`] spells it.
        if !err_bound {
            for guard in function
                .syntax()
                .descendants()
                .filter_map(ast::IfExpr::cast)
            {
                let Some(condition) = terminal_err_return_guard_condition(&guard) else {
                    continue;
                };
                let Some(if_token) = guard.if_token() else {
                    continue;
                };
                let key = (
                    lines.line(if_token.text_range().start()),
                    err_return_guard_key(&condition.syntax().text().to_string()),
                );
                candidates
                    .entry(key)
                    .or_default()
                    .push(guard.syntax().clone());
            }
        }
        // #20216: the same check written as `if !gate(100) { panic!(..) }`,
        // under a key no assertion text can spell. Only a test's own body
        // lends one.
        let mut panic_guards = Vec::new();
        if is_test_function(&function) {
            for guard in function
                .syntax()
                .descendants()
                .filter_map(ast::IfExpr::cast)
            {
                let line = lines.line(guard.syntax().text_range().start());
                let Some(fact) = panic_guard::panic_guard(&guard, line) else {
                    continue;
                };
                candidates
                    .entry((fact.line, fact.key.clone()))
                    .or_default()
                    .push(guard.syntax().clone());
                panic_guards.push(fact);
            }
        }
        let macros = invoked_macro_names(function.syntax());
        let first_return = first_execution_exit(&body, &function, &process_names);
        let exit_start = unconditional_exit_start(&function, &process_names);
        let mut silent = BTreeSet::new();
        let mut silent_lines = BTreeSet::new();
        for (key, calls) in &candidates {
            let parts: Vec<_> = calls
                .iter()
                .map(|call| never_runs::unheard_part(call, &function, exit_start))
                .collect();
            if parts.iter().all(Option::is_some) {
                silent.insert(key.clone());
            }
            for part in parts.into_iter().flatten() {
                let first = lines.line(part.start());
                let line_start = source
                    .get(..usize::from(part.start()))
                    .and_then(|before| before.rfind('\n'))
                    .and_then(|at| TextSize::try_from(at + 1).ok())
                    .unwrap_or_default();
                let shared = never_runs::shares_its_first_line(part, &function, line_start);
                silent_lines.extend(first + usize::from(shared)..=lines.line(part.end()));
            }
        }
        let mut assertions = admitted_assertions(candidates, &function, first_return);
        // RIPR-SPEC-0231 harness-compared return: a clean `#[test_case(..
        // => literal)]` function has no assertion macro, so the oracle the
        // harness runs is admitted here, on the same synthesis the fact
        // producer uses. A refused function never reaches this point.
        if is_test_case_function(&function) {
            let attrs = function
                .attrs()
                .map(|attr| attr.syntax().text().to_string())
                .collect::<Vec<_>>();
            for oracle in crate::analysis::extract::arrow_row_oracles_for_fn(
                &attrs,
                &function,
                lines.line(token.text_range().start()),
            ) {
                assertions
                    .entry((oracle.line, oracle.text))
                    .or_insert(Ok(()));
            }
        }
        let (helper_assertions, helper_refusals) = if is_test_function(&function) {
            local_helper_assertions(
                &function,
                first_return,
                &fn_names,
                (source, &lines),
                trusted,
                &empty_macros,
                &json_uses,
            )
        } else {
            Default::default()
        };
        let aliased_body = super::renamed_import::rewrite_alias_calls(&body_source, &aliases);
        let aliased = (aliased_body != body_source)
            .then(|| {
                let mut keys = BTreeMap::new();
                for (line, text) in assertions.keys() {
                    let written = super::renamed_import::rewrite_alias_calls(text, &aliases);
                    if written == *text {
                        continue;
                    }
                    let written = (*line, written);
                    // A written key that is also another assertion's own
                    // spelling, or that two assertions share, would answer
                    // for the wrong one: no aliased form, so the written
                    // text is stale.
                    if assertions.contains_key(&written)
                        || keys.insert(written, (*line, text.clone())).is_some()
                    {
                        return None;
                    }
                }
                Some(AliasedForm {
                    body: BodyFingerprint::of(&aliased_body),
                    keys,
                })
            })
            .flatten();
        insert_function(
            &mut result.functions,
            key,
            FunctionAssertions {
                body: BodyFingerprint::of(&body_source),
                refusal,
                comparison_clean,
                assertions,
                macros,
                panic_guards,
                helper_assertions,
                helper_refusals,
                aliased,
                unconditional_exit_line: exit_start.map(|start| lines.line(start)),
                silent,
                silent_lines,
                tolerance,
                branch_held,
            },
        );
    }
    result
        .functions
        .retain(|key, _| identities.get(key) == Some(&1));
    result
}

/// The verified tolerance macro calls of `function` (RIPR-SPEC-0197, #19534)
/// and the verdicts for each. The macro's name is read as a plain, non-exiting
/// macro only here, and only when every call of that name in the function is
/// a verified one: a call before the definition, or in a shape the reader
/// refuses, may be another macro that returns, so the name stays opaque.
fn tolerance_function_facts(
    function: &ast::Fn,
    body: &ast::BlockExpr,
    calls: &[(ToleranceCall, SyntaxNode)],
    ladder: &dyn Fn(&[&str]) -> Option<AssertionContextRefusal>,
    trusted: &[&str],
    process_names: &StdProcessNames,
) -> Option<ToleranceFacts> {
    let own: Vec<&(ToleranceCall, SyntaxNode)> = calls
        .iter()
        .filter(|(_, node)| node.ancestors().find_map(ast::Fn::cast).as_ref() == Some(function))
        .collect();
    if own.is_empty() {
        return None;
    }
    let names: BTreeSet<&str> = own
        .iter()
        .map(|(call, _)| call.macro_name.as_str())
        .collect();
    let every_call_verified = function
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| {
            call.path()
                .is_some_and(|path| names.contains(path.syntax().text().to_string().as_str()))
        })
        .all(|call| own.iter().any(|(_, node)| node == call.syntax()));
    if !every_call_verified {
        return None;
    }
    let plain: Vec<&str> = trusted.iter().copied().chain(names).collect();
    let refusal = ladder(&plain).or_else(|| {
        always_failing::always_failing_statement(body, &[])
            .map(AssertionContextRefusal::AlwaysFailingStatement)
    });
    let first_return = first_execution_exit(body, function, process_names);
    let mut candidates = MacroCandidates::new();
    for (call, node) in &own {
        candidates
            .entry((call.line, call.text.clone()))
            .or_default()
            .push(node.clone());
    }
    Some(ToleranceFacts {
        refusal,
        assertions: admitted_assertions(candidates, function, first_return),
        calls: own.iter().map(|(call, _)| call.clone()).collect(),
        macros: invoked_macro_names(function.syntax()),
    })
}

/// The bare `assert!` / `debug_assert!` calls of `function` that sit in a
/// branch no exit can skip, keyed like `assertions`. Identical spellings on
/// one line must all qualify.
fn branch_held_facts(
    function: &ast::Fn,
    process_names: &StdProcessNames,
    source: &str,
    lines: &LineIndex,
) -> Option<BranchHeld> {
    let mut verdicts = BTreeMap::<AssertionKey, bool>::new();
    for call in function
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .filter(|call| {
            call.path().is_some_and(|path| {
                matches!(
                    path.syntax().text().to_string().as_str(),
                    "assert" | "debug_assert"
                )
            })
        })
    {
        let range = call.syntax().text_range();
        let key = (
            lines.line(range.start()),
            slice_macro_call_text(source, range.start(), range.end()),
        );
        let held = branch_held_before_any_exit(call.syntax(), function, process_names);
        *verdicts.entry(key).or_insert(true) &= held;
    }
    let keys: BTreeSet<AssertionKey> = verdicts
        .into_iter()
        .filter_map(|(key, held)| held.then_some(key))
        .collect();
    (!keys.is_empty()).then(|| BranchHeld {
        body: BodyFingerprint::of(&slice_text(
            source,
            function
                .fn_token()
                .map_or_else(Default::default, |token| token.text_range().start()),
            function.syntax().text_range().end(),
        )),
        macros: invoked_macro_names(function.syntax()),
        keys,
    })
}

/// #20164: whether `call` sits in an `if` branch or `match` arm of the test
/// body that nothing written before it can skip. Only branches and plain
/// blocks may hold it, so a loop, closure or `async` block around it refuses
/// (a later `break` or `return` of a loop can skip the next iteration). Before
/// it there is no `return`, `?`, `break`, `continue` or `yield` of the test
/// itself (one inside another closure, `async` block or `fn` cannot leave the
/// test), no process exit and no diverging root statement. An exit written
/// after it cannot keep it from running.
fn branch_held_before_any_exit(
    call: &SyntaxNode,
    function: &ast::Fn,
    process_names: &StdProcessNames,
) -> bool {
    let Some(body) = function.body() else {
        return false;
    };
    let mut node = call.clone();
    let mut in_branch = false;
    while node != *body.syntax() {
        if node
            .children()
            .any(|child| ast::Attr::can_cast(child.kind()))
        {
            return false;
        }
        let Some(parent) = node.parent() else {
            return false;
        };
        if let Some(branch) = ast::IfExpr::cast(parent.clone()) {
            in_branch |= branch
                .condition()
                .is_none_or(|condition| *condition.syntax() != node);
        } else if ast::MatchArm::can_cast(parent.kind()) {
            in_branch = true;
        } else if let Some(block) = ast::BlockExpr::cast(parent.clone()) {
            if block.async_token().is_some()
                || block.const_token().is_some()
                || block.gen_token().is_some()
                || block.try_block_modifier().is_some()
                || block.label().is_some()
                || block.syntax() != body.syntax()
                    && nested_items_may_rebind(&block, function, call)
            {
                return false;
            }
        } else if !(ast::MacroExpr::can_cast(parent.kind())
            || ast::ExprStmt::can_cast(parent.kind())
            || ast::StmtList::can_cast(parent.kind())
            || ast::ParenExpr::can_cast(parent.kind())
            || ast::MatchArmList::can_cast(parent.kind())
            || ast::MatchExpr::can_cast(parent.kind()))
        {
            return false;
        }
        node = parent;
    }
    let start = call.text_range().start();
    if !in_branch || root_divergence_start(function, process_names).is_some_and(|at| at < start) {
        return false;
    }
    let tokens: Vec<_> = body
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia() && token.text_range().start() < start)
        .collect();
    let leaves_the_test = tokens.iter().any(|token| {
        matches!(
            token.kind(),
            SyntaxKind::RETURN_KW
                | SyntaxKind::BREAK_KW
                | SyntaxKind::CONTINUE_KW
                | SyntaxKind::YIELD_KW
                | SyntaxKind::QUESTION
        ) && !token
            .parent_ancestors()
            .take_while(|up| up != function.syntax())
            .any(|up| {
                ast::ClosureExpr::can_cast(up.kind())
                    || ast::Fn::can_cast(up.kind())
                    || ast::BlockExpr::cast(up).is_some_and(|block| block.async_token().is_some())
            })
    });
    if leaves_the_test {
        return false;
    }
    let exiting = exiting_helpers_of(process_names.exiting_functions(), function.syntax());
    !calls_exiting_helper(&tokens, &exiting)
        && !body
            .syntax()
            .descendants()
            .filter(|earlier| earlier.text_range().start() < start)
            .any(|earlier| {
                if let Some(path) = ast::PathExpr::cast(earlier.clone()) {
                    let path: String = path
                        .syntax()
                        .text()
                        .to_string()
                        .split_whitespace()
                        .collect();
                    return process_names.diverges(path.strip_prefix("::").unwrap_or(&path));
                }
                ast::CallExpr::cast(earlier.clone())
                    .is_some_and(|call| hands_exit_through_pointer(&call, function, &exiting))
                    || ast::MethodCallExpr::cast(earlier)
                        .is_some_and(|call| process_names.hands_exit_to_option(&call, &exiting))
            })
}

/// The earliest return from this function (not from a closure in it) or root
/// statement that diverges.
fn first_execution_exit(
    body: &ast::BlockExpr,
    function: &ast::Fn,
    process_names: &StdProcessNames,
) -> Option<TextSize> {
    body.syntax()
        .descendants()
        .filter_map(ast::ReturnExpr::cast)
        .filter(|expression| {
            expression
                .syntax()
                .ancestors()
                .find(|node| {
                    ast::Fn::can_cast(node.kind())
                        || ast::ClosureExpr::can_cast(node.kind())
                        || ast::BlockExpr::cast(node.clone())
                            .is_some_and(|block| block.async_token().is_some())
                })
                .is_some_and(|owner| owner == *function.syntax())
        })
        .map(|expression| expression.syntax().text_range().start())
        .chain(root_divergence_start(function, process_names))
        .min()
}

/// Top-level macro initializers in a registered doc example whose invocation
/// and operand can run, using the same control-flow boundary as assertions.
pub(crate) fn eager_doctest_let_macros(source: &str) -> Vec<ast::MacroCall> {
    let Some(parse) = parse_clean_source_file(source) else {
        return Vec::new();
    };
    let tree = parse.tree();
    let Some(function) = tree.syntax().children().find_map(ast::Fn::cast) else {
        return Vec::new();
    };
    let Some(body) = function.body() else {
        return Vec::new();
    };
    if node_has_macro_escape(body.syntax()) {
        return Vec::new();
    }
    let Some(stmts) = body.stmt_list() else {
        return Vec::new();
    };
    let first_exit =
        first_execution_exit(&body, &function, &StdProcessNames::of_file(tree.syntax()));
    stmts
        .statements()
        .filter_map(|stmt| {
            let ast::Stmt::LetStmt(binding) = stmt else {
                return None;
            };
            let ast::Expr::MacroExpr(expr) = binding.initializer()? else {
                return None;
            };
            let call = expr.macro_call()?;
            if eager_path(call.syntax().clone(), &function, false, first_exit).is_err() {
                return None;
            }
            Some(call)
        })
        .collect()
}

/// #19988: iterator adaptors that build a new iterator without running
/// their closure or fn item; the closure runs only once a consumer
/// drives the iterator.
const LAZY_ADAPTORS: &[&str] = &[
    "cloned",
    "copied",
    "enumerate",
    "filter",
    "filter_map",
    "flat_map",
    "fuse",
    "inspect",
    "map",
    "map_while",
    "peekable",
    "rev",
    "scan",
    "skip",
    "skip_while",
    "step_by",
    "take",
    "take_while",
];

/// #19988: whether the iterator the lazy `adaptor` builds is provably
/// never driven before the test ends: the chain is discarded as a
/// statement, bound to `_`, or bound to a name that is never driven (a
/// later `drop(name)` drops it without iterating). Any other shape (a
/// consuming terminal in the chain, a `for` iterable, a returned or
/// passed-along iterator, a name mentioned again) keeps the exit live.
fn adaptor_result_never_runs(adaptor: &ast::MethodCallExpr) -> bool {
    let mut head: SyntaxNode = adaptor.syntax().clone();
    loop {
        let Some(parent) = head.parent() else {
            return false;
        };
        if let Some(outer) = ast::MethodCallExpr::cast(parent.clone())
            && outer
                .receiver()
                .is_some_and(|receiver| *receiver.syntax() == head)
        {
            let Some(name) = outer.name_ref() else {
                return false;
            };
            if !LAZY_ADAPTORS.contains(&name.text()) {
                return false;
            }
            head = parent;
            continue;
        }
        if ast::ParenExpr::can_cast(parent.kind()) {
            head = parent;
            continue;
        }
        break;
    }
    let Some(parent) = head.parent() else {
        return false;
    };
    if ast::ForExpr::can_cast(parent.kind()) {
        return false;
    }
    if let Some(binding) = ast::LetStmt::cast(parent.clone()) {
        if binding
            .initializer()
            .is_none_or(|initializer| *initializer.syntax() != head)
        {
            return false;
        }
        return match binding.pat() {
            Some(ast::Pat::WildcardPat(_)) => true,
            Some(ast::Pat::IdentPat(pattern)) => pattern
                .name()
                .is_some_and(|name| binding_name_never_driven(unraw(name.text()), &binding)),
            _ => false,
        };
    }
    ast::ExprStmt::can_cast(parent.kind())
}

/// Whether `name`, bound by `binding`, is never driven after it: no
/// later identifier in the function spells it, except as the argument
/// of a `drop` call, which drops the iterator without iterating it.
fn binding_name_never_driven(name: &str, binding: &ast::LetStmt) -> bool {
    let Some(function) = binding.syntax().ancestors().find_map(ast::Fn::cast) else {
        return false;
    };
    let after = binding.syntax().text_range().end();
    function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.text_range().start() >= after)
        .filter(|token| token.kind() == SyntaxKind::IDENT && unraw(token.text()) == name)
        .all(|token| {
            token.parent_ancestors().any(|node| {
                ast::CallExpr::cast(node).is_some_and(|call| {
                    let drops = call.expr().is_some_and(|callee| {
                        let path: String = callee
                            .syntax()
                            .text()
                            .to_string()
                            .split_whitespace()
                            .collect();
                        (path == "drop" && !file_declares_method(call.syntax(), "drop"))
                            || matches!(
                                path.trim_start_matches("::"),
                                "mem::drop" | "std::mem::drop" | "core::mem::drop"
                            )
                    });
                    let sole_name = call.arg_list().is_some_and(|list| {
                        let mut args = list.args();
                        matches!(args.next(), Some(ast::Expr::PathExpr(argument))
                                if argument.path().is_some_and(|path| {
                                    path.segment().and_then(|segment| segment.name_ref())
                                        .is_some_and(|leaf| unraw(leaf.text()) == name)
                                }) && args.next().is_none())
                    });
                    drops && sole_name
                })
            })
        })
}

/// #19988: whether the exiting call `call` sits in a closure that
/// provably never runs: the closure is the argument of a lazy iterator
/// adaptor whose iterator is never driven, or of a `map` / `and_then`
/// on a `None` / `Err` receiver. Every other closure context (a plain
/// binding, an eager `Some` / `Ok` combinator, a consuming call) keeps
/// the exit live, as does a call in no closure at all.
fn closure_held_exit_never_runs(call: &SyntaxNode) -> bool {
    let Some(closure) = call.ancestors().find_map(ast::ClosureExpr::cast) else {
        return false;
    };
    let Some(arguments) = closure.syntax().parent() else {
        return false;
    };
    if !matches!(arguments.kind(), SyntaxKind::ARG_LIST) {
        return false;
    }
    let Some(owner) = arguments.parent() else {
        return false;
    };
    let Some(method) = ast::MethodCallExpr::cast(owner) else {
        return false;
    };
    let Some(name) = method.name_ref() else {
        return false;
    };
    adaptor_handed_exit_never_runs(&method, name.text())
}

/// The `Some` / `Ok` / `None` / `Err` constructor `receiver` is built
/// from, when it is spelled as one: a bare `None` path or a `Some(..)` /
/// `Ok(..)` / `Err(..)` call. Any other receiver names no constructor.
fn receiver_constructor(receiver: &ast::Expr) -> Option<String> {
    let path = match receiver {
        ast::Expr::PathExpr(path) => path.path(),
        ast::Expr::CallExpr(call) => match call.expr() {
            Some(ast::Expr::PathExpr(path)) => path.path(),
            _ => None,
        },
        _ => None,
    };
    path.and_then(|path| path.segment())
        .and_then(|segment| segment.name_ref())
        .map(|leaf| leaf.text().to_string())
        .filter(|name| matches!(name.as_str(), "Some" | "Ok" | "None" | "Err"))
}

/// `Option` / `Result` combinators that never call their argument on a
/// `None` / `Err` receiver. `or_else`, `unwrap_or_else`, `map_err` and their
/// kin do call it there, so any other name keeps the exit live.
const SKIPPED_ON_EMPTY: &[&str] = &["and_then", "filter", "inspect", "map"];

/// Zero-argument calls that give an iterator over an array or a `vec!`.
const SEQUENCE_STARTS: &[&str] = &["into_iter", "iter", "iter_mut"];

/// Zero-argument calls that give an iterator over a string.
const STRING_STARTS: &[&str] = &["bytes", "chars", "lines"];

/// #19988: whether a closure or fn item handed to `method` provably
/// never runs: an eager `Option` / `Result` combinator on a `None` /
/// `Err` receiver never calls it (a `Some` / `Ok` receiver calls it at
/// once), and a lazy iterator adaptor calls it only once the iterator
/// it builds is driven. `map`, `filter` and `inspect` are also eager
/// methods of `Option`, `Result`, arrays and user types, so the lazy
/// reading needs a receiver that visibly is an iterator.
fn adaptor_handed_exit_never_runs(method: &ast::MethodCallExpr, name: &str) -> bool {
    let Some(receiver) = method.receiver() else {
        return false;
    };
    if let Some(constructor) = receiver_constructor(&receiver) {
        return SKIPPED_ON_EMPTY.contains(&name) && matches!(constructor.as_str(), "None" | "Err");
    }
    LAZY_ADAPTORS.contains(&name) && starts_iterator(&receiver) && adaptor_result_never_runs(method)
}

/// Whether `receiver` is a chain of lazy adaptors over a range, or over a
/// [`SEQUENCE_STARTS`] / [`STRING_STARTS`] call on a value that is visibly
/// the standard type that call belongs to. Any other type, in this file or
/// another, may give those names a method that returns an `Option` or an
/// array. On an iterator an adaptor name is the iterator's own method,
/// whatever else the file declares.
fn starts_iterator(receiver: &ast::Expr) -> bool {
    match receiver {
        ast::Expr::RangeExpr(_) => true,
        ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(|inner| starts_iterator(&inner)),
        ast::Expr::MethodCallExpr(call) => {
            let (Some(name), Some(source)) = (call.name_ref(), call.receiver()) else {
                return false;
            };
            let name = name.text();
            let starts = |names: &[&str], kind: StandardValue| {
                names.contains(&name)
                    && standard_value(&source) == Some(kind)
                    && !file_declares_method(call.syntax(), name)
                    && call
                        .arg_list()
                        .is_some_and(|arguments| arguments.args().next().is_none())
            };
            starts(SEQUENCE_STARTS, StandardValue::Sequence)
                || starts(STRING_STARTS, StandardValue::Text)
                || (LAZY_ADAPTORS.contains(&name) && starts_iterator(&source))
        }
        _ => false,
    }
}

/// A value whose spelling settles that its type is a standard one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StandardValue {
    /// An array or a `vec!`.
    Sequence,
    /// A string literal.
    Text,
}

/// The standard type `value` visibly has: an array, a `vec![..]`, a string
/// literal, a reference to one, or a name bound once in the function, by a
/// `let` to one of those.
fn standard_value(value: &ast::Expr) -> Option<StandardValue> {
    match value {
        ast::Expr::PathExpr(path) => {
            let path = path.path()?;
            if path.qualifier().is_some() {
                return None;
            }
            let name = path.segment()?.name_ref()?;
            let function = value.syntax().ancestors().find_map(ast::Fn::cast)?;
            let mut bindings = function
                .syntax()
                .descendants()
                .filter_map(ast::IdentPat::cast)
                .filter(|pattern| {
                    pattern
                        .name()
                        .is_some_and(|bound| unraw(bound.text()) == unraw(name.text()))
                });
            let (Some(binding), None) = (bindings.next(), bindings.next()) else {
                return None;
            };
            let binding = ast::LetStmt::cast(binding.syntax().parent()?)?;
            standard_literal(&binding.initializer()?)
        }
        _ => standard_literal(value),
    }
}

/// [`standard_value`] of a value spelled in place.
fn standard_literal(value: &ast::Expr) -> Option<StandardValue> {
    match value {
        ast::Expr::ParenExpr(inner) => standard_literal(&inner.expr()?),
        ast::Expr::RefExpr(inner) => standard_literal(&inner.expr()?),
        ast::Expr::ArrayExpr(_) => Some(StandardValue::Sequence),
        ast::Expr::MacroExpr(call) => {
            (call.macro_call()?.path()?.syntax().text() == "vec").then_some(StandardValue::Sequence)
        }
        ast::Expr::Literal(literal) => {
            matches!(literal.kind(), ast::LiteralKind::String(_)).then_some(StandardValue::Text)
        }
        _ => None,
    }
}

/// Whether the file holding `node` declares a function named `name`.
fn file_declares_method(node: &SyntaxNode, name: &str) -> bool {
    node.ancestors().last().is_some_and(|file| {
        file.descendants()
            .filter_map(ast::Fn::cast)
            .filter_map(|function| function.name())
            .any(|declared| unraw(declared.text()) == name)
    })
}

/// #19988: whether `statement` holds an exiting-helper site that ends
/// the run: a direct call, a call in a closure that may run, an exiting
/// fn item handed to a driven iterator, or an eager `Option` hand-off.
/// A statement whose every exiting site sits in a provably undriven
/// lazy adaptor does not end the run. Helper calls spelled inside a
/// macro token tree have no call node, so a statement with no readable
/// site keeps the whole-statement token reading.
fn statement_ends_run_via_helper(
    statement: &SyntaxNode,
    boundary: &SyntaxNode,
    exiting: &BTreeSet<String>,
    process: &StdProcessNames,
) -> bool {
    let mut found_site = false;
    for call in statement.descendants().filter_map(ast::CallExpr::cast) {
        let tokens: Vec<_> = call
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
            .collect();
        if !calls_exiting_helper(&tokens, exiting) {
            continue;
        }
        found_site = true;
        if runs_whenever_entered(call.syntax(), boundary)
            || !closure_held_exit_never_runs(call.syntax())
        {
            return true;
        }
    }
    for method in statement
        .descendants()
        .filter_map(ast::MethodCallExpr::cast)
    {
        if process.hands_exit_to_option(&method, exiting) {
            return true;
        }
        let unit_method = method.receiver().and_then(|receiver| match receiver {
            ast::Expr::PathExpr(path) => path
                .path()
                .filter(|path| path.qualifier().is_none())
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .map(|leaf| leaf.text().to_string()),
            _ => None,
        });
        if let (Some(receiver), Some(name)) = (unit_method, method.name_ref())
            && receiver.starts_with(|first: char| first.is_ascii_uppercase())
            && exiting.contains(&format!("{receiver}::{}", name.text()))
        {
            found_site = true;
            if runs_whenever_entered(method.syntax(), boundary)
                || !closure_held_exit_never_runs(method.syntax())
            {
                return true;
            }
            continue;
        }
        let mut arguments = method
            .arg_list()
            .map(|list| list.args().collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter();
        let (Some(ast::Expr::PathExpr(item)), None) = (arguments.next(), arguments.next()) else {
            continue;
        };
        let path: String = item
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect();
        let path = path.strip_prefix("::").unwrap_or(&path);
        let names_exit = exiting.contains(path) || process.diverges(path);
        if !names_exit {
            continue;
        }
        found_site = true;
        let never_runs = method
            .name_ref()
            .is_some_and(|name| adaptor_handed_exit_never_runs(&method, name.text()));
        if !never_runs {
            return true;
        }
    }
    if found_site {
        // A helper call spelled in a macro's token tree has no call node. It
        // is live unless the macro itself sits in the undriven closure.
        return statement
            .descendants()
            .filter_map(ast::MacroCall::cast)
            .any(|mac| {
                let tokens: Vec<_> = mac
                    .syntax()
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .filter(|token| !token.kind().is_trivia())
                    .collect();
                calls_exiting_helper(&tokens, exiting)
                    && !closure_held_exit_never_runs(mac.syntax())
            });
    }
    let tokens: Vec<_> = statement
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    calls_exiting_helper(&tokens, exiting)
}

/// Where a root statement of `function` never completes: a `loop` (or
/// `while true`) that no `break` leaves, or a standard-library
/// `process::exit` / `abort` call, spelled in full, through an imported
/// `std::process` module (renamed or not) or as an imported leaf. Like an
/// earlier `return`, it keeps every later invocation from running (#8927).
/// Nested statements do not count: only the body's own list. A `break` that
/// belongs to an inner loop, closure or async block does not leave the outer
/// loop (#8983); a labeled `break` leaves it when the label is its own or an
/// enclosing one.
fn root_divergence_start(function: &ast::Fn, process: &StdProcessNames) -> Option<TextSize> {
    let statements = function.body()?.stmt_list()?;
    let diverging = root_diverging_statement(function, process);
    // #19523: a root statement that calls a same-file function whose body
    // exits the process at its top level may end the test with a success
    // status before any later invocation runs. Only a call position counts
    // (`finish(..)`, `(finish)(..)`, `m::finish::<T>(..)`): a local variable
    // or a value named like the helper does not call it.
    let exiting = exiting_helpers_of(process.exiting_functions(), function.syntax());
    let bound_method_statement = (!exiting.is_empty())
        .then(|| {
            statements
                .syntax()
                .children()
                .filter(|statement| {
                    statement
                        .descendants()
                        .filter_map(ast::MethodCallExpr::cast)
                        .any(|call| {
                            method_call_on_exiting_type(&call, function, &exiting)
                                && runs_whenever_entered(call.syntax(), statements.syntax())
                        })
                })
                .map(|statement| statement.text_range().start())
                .min()
        })
        .flatten();
    let exiting_statement = (!exiting.is_empty())
        .then(|| {
            statements
                .syntax()
                .children()
                .filter(|statement| {
                    statement_ends_run_via_helper(statement, statements.syntax(), &exiting, process)
                        || statement
                            .descendants()
                            .filter_map(ast::CallExpr::cast)
                            .any(|call| {
                                hands_exit_through_pointer(&call, function, &exiting)
                                    && runs_whenever_entered(call.syntax(), statements.syntax())
                            })
                })
                .map(|statement| statement.text_range().start())
                .min()
        })
        .flatten();
    [diverging, exiting_statement, bound_method_statement]
        .into_iter()
        .flatten()
        .min()
}

/// The start of the first root statement of `function` that never completes
/// on its own: a `loop` or `while true` no `break` leaves, a process exit, a
/// `panic!`-family macro, or a `?` on an always-failing value.
fn root_diverging_statement(function: &ast::Fn, process: &StdProcessNames) -> Option<TextSize> {
    let statements = function.body()?.stmt_list()?;
    statements_diverge_at(&statements, function, process)
}

/// The start of the first statement of `statements` that never completes on
/// its own, reading a `let` initializer and a plain or `unsafe` block's own
/// statements the same way as a root expression statement (#19595).
fn statements_diverge_at(
    statements: &ast::StmtList,
    function: &ast::Fn,
    process: &StdProcessNames,
) -> Option<TextSize> {
    statements
        .statements()
        .find_map(|statement| match statement {
            ast::Stmt::ExprStmt(statement) => statement
                .expr()
                .and_then(|expression| divergence_point(&expression, function, process)),
            // A `let` bound to a `todo!()`/`unimplemented!()` placeholder that
            // a later statement reads is left to the unfilled-placeholder
            // reading (RIPR-SPEC-0231), whose repair advice is more specific
            // than a generic early exit. An unread placeholder still diverges.
            ast::Stmt::LetStmt(statement) => statement
                .initializer()
                .filter(|expression| {
                    !(is_placeholder_macro(expression) && binding_read_later(&statement))
                })
                .and_then(|expression| {
                    let point = divergence_point(&expression, function, process)?;
                    Some(match expression {
                        ast::Expr::BlockExpr(_) => point,
                        _ => statement.syntax().text_range().start(),
                    })
                }),
            _ => None,
        })
        .or_else(|| {
            statements
                .tail_expr()
                .and_then(|expression| divergence_point(&expression, function, process))
        })
}

/// Where `expression` stops the run, if it always does: inside a plain block,
/// the diverging statement itself, so a pin earlier in that block still counts
/// as run (#19595). Each nested block is read once: asking first whether it
/// diverges and then where would double the work at every level.
fn divergence_point(
    expression: &ast::Expr,
    function: &ast::Fn,
    process: &StdProcessNames,
) -> Option<TextSize> {
    let start = expression.syntax().text_range().start();
    let ast::Expr::BlockExpr(block) = expression else {
        return (expression_diverges_itself(expression, function, process)
            || operand_always_diverges(expression, process))
        .then_some(start);
    };
    let inside = || {
        block
            .stmt_list()
            .and_then(|statements| statements_diverge_at(&statements, function, process))
    };
    if runs_in_order(block) {
        inside().or_else(|| operand_always_diverges(expression, process).then_some(start))
    } else {
        operand_always_diverges(expression, process).then(|| inside().unwrap_or(start))
    }
}

/// #19595: a plain or `unsafe` block runs its statements in order, so one that
/// diverges on its own ends the run. A labeled, `async`, `const` or `gen`
/// block is its own control context.
fn runs_in_order(block: &ast::BlockExpr) -> bool {
    block.label().is_none()
        && block.async_token().is_none()
        && block.const_token().is_none()
        && block.gen_token().is_none()
}

/// Whether a name `statement` binds is mentioned after it in its block.
fn binding_read_later(statement: &ast::LetStmt) -> bool {
    let Some(pattern) = statement.pat() else {
        return false;
    };
    let names: Vec<String> = pattern
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter_map(|binding| binding.name())
        .map(|name| name.text().to_string())
        .collect();
    let Some(block) = statement.syntax().parent() else {
        return false;
    };
    let end = statement.syntax().text_range().end();
    block
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.text_range().start() >= end)
        .any(|token| {
            names.iter().any(|name| match token.kind() {
                SyntaxKind::IDENT => name == token.text(),
                // An inline format argument (`"{expected}"`) reads it too.
                SyntaxKind::STRING => {
                    token.text().contains(&format!("{{{name}}}"))
                        || token.text().contains(&format!("{{{name}:"))
                }
                _ => false,
            })
        })
}

/// `todo!(..)` or `unimplemented!(..)`, the stub placeholders.
fn is_placeholder_macro(expression: &ast::Expr) -> bool {
    let ast::Expr::MacroExpr(call) = expression else {
        return false;
    };
    call.macro_call()
        .and_then(|call| call.path())
        .and_then(|path| path.segment())
        .and_then(|segment| segment.name_ref())
        .is_some_and(|name| name.text() == "todo" || name.text() == "unimplemented")
}

/// #19988: whether `expression` holds a process exit or a `panic!`-family
/// macro in an operand that runs whenever the expression does: an element
/// of a tuple or array, a call or method argument or receiver, a struct
/// field, a cast, unary or reference operand, or a non-short-circuit binary
/// operand (`(1, std::process::exit(0))`, `g(exit(0))`, `exit(0) as u8`,
/// `S { a: panic!() }`). [`runs_whenever_entered`] decides which positions
/// always run, so a closure, a short-circuit right side, a branch or an
/// `[x; n]` repeat keeps its operand optional. Whatever runs before the exit
/// (an earlier operand that panics or returns) also ends the run, so a later
/// statement never runs either way.
fn operand_always_diverges(expression: &ast::Expr, process: &StdProcessNames) -> bool {
    let Some(boundary) = expression.syntax().parent() else {
        return false;
    };
    expression
        .syntax()
        .descendants()
        .skip(1)
        .filter(|node| {
            ast::Expr::cast(node.clone()).is_some_and(|nested| match nested {
                ast::Expr::CallExpr(call) => call.expr().is_some_and(|callee| {
                    let path: String = callee
                        .syntax()
                        .text()
                        .to_string()
                        .split_whitespace()
                        .collect();
                    process.diverges(path.strip_prefix("::").unwrap_or(&path))
                }),
                ast::Expr::MacroExpr(call) => call.macro_call().is_some_and(|call| {
                    call.path()
                        .and_then(|path| path.segment())
                        .and_then(|segment| segment.name_ref())
                        .is_some_and(|name| DIVERGING_MACROS.contains(&name.text()))
                }),
                _ => false,
            })
        })
        .any(|node| runs_whenever_entered(&node, &boundary))
}

fn expression_diverges_itself(
    expression: &ast::Expr,
    function: &ast::Fn,
    process: &StdProcessNames,
) -> bool {
    match expression {
        ast::Expr::LoopExpr(body) => !loop_is_left_by_break(body.syntax()),
        ast::Expr::WhileExpr(body) => {
            body.condition()
                .is_some_and(|condition| is_literal_true(&condition))
                && !loop_is_left_by_break(body.syntax())
        }
        ast::Expr::CallExpr(call) => call.expr().is_some_and(|callee| {
            let path: String = callee
                .syntax()
                .text()
                .to_string()
                .split_whitespace()
                .collect();
            process.diverges(path.strip_prefix("::").unwrap_or(&path))
        }),
        // #19523: a root `panic!`-family macro or an `Err(..)?` always
        // leaves the test, so no later invocation runs on a passing test.
        ast::Expr::MacroExpr(call) => call.macro_call().is_some_and(|call| {
            call.path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .is_some_and(|name| {
                    DIVERGING_MACROS
                        .iter()
                        .any(|macro_name| *macro_name == name.text())
                })
                || eager_macro_argument_diverges(&call, process)
        }),
        ast::Expr::TryExpr(attempt) => attempt.expr().is_some_and(|operand| {
            always_fails(&operand) || bound_always_fails(&operand, function)
        }),
        _ => false,
    }
}

/// #19595: where a root statement of `function` unconditionally ends the
/// test run: a diverging statement, a root `return`, or a root statement that
/// calls an exiting same-file helper on a path no branch, loop or closure
/// guards. A pin after it never runs, whatever the test's inputs.
fn unconditional_exit_start(function: &ast::Fn, process: &StdProcessNames) -> Option<TextSize> {
    let statements = function.body()?.stmt_list()?;
    let diverging = root_diverging_statement(function, process);
    let returned = statements
        .statements()
        .filter_map(|statement| match statement {
            ast::Stmt::ExprStmt(statement) => statement.expr(),
            _ => None,
        })
        .find(|expression| matches!(expression, ast::Expr::ReturnExpr(_)))
        .map(|expression| expression.syntax().text_range().start());
    let exiting = exiting_helpers_of(process.exiting_functions(), function.syntax());
    let helper = (!exiting.is_empty())
        .then(|| {
            statements
                .syntax()
                .children()
                .filter(|statement| {
                    statement
                        .descendants()
                        .filter_map(ast::CallExpr::cast)
                        .filter(|call| {
                            call.syntax()
                                .descendants()
                                .all(|node| !ast::ClosureExpr::can_cast(node.kind()))
                        })
                        .any(|call| {
                            let tokens: Vec<_> = call
                                .syntax()
                                .descendants_with_tokens()
                                .filter_map(|element| element.into_token())
                                .filter(|token| !token.kind().is_trivia())
                                .collect();
                            (calls_exiting_helper(&tokens, &exiting)
                                || hands_exit_through_pointer(&call, function, &exiting))
                                && runs_whenever_entered(call.syntax(), statements.syntax())
                        })
                        || statement
                            .descendants()
                            .filter_map(ast::MethodCallExpr::cast)
                            .any(|call| {
                                process.hands_exit_to_option(&call, &exiting)
                                    && runs_whenever_entered(call.syntax(), statements.syntax())
                            })
                })
                .map(|statement| statement.text_range().start())
                .min()
        })
        .flatten();
    [diverging, returned, helper].into_iter().flatten().min()
}

/// Whether running `root` can leave the function or an enclosing loop
/// before the code after it runs: a `return` or `?` of the function, or a
/// `break` / `continue` aimed at a loop or labeled block outside `root`. With
/// `upto`, only what runs before that call (nodes ending before it ends,
/// other than ones enclosing it). A closure, nested function or async block
/// is its own control context. A `?` or `return` spelled in a macro argument
/// leaves too (#19595), unless the outermost macro argument holds a closure
/// or `async` block anywhere in it, whose own control context the token tree
/// does not show.
fn may_leave(root: &SyntaxNode, upto: Option<&SyntaxNode>) -> bool {
    macro_argument_may_leave(root, upto) || expression_may_leave(root, upto)
}

/// Whether a macro argument inside `root` spells a `?` or `return` that runs
/// before `upto` (see [`may_leave`]).
fn macro_argument_may_leave(root: &SyntaxNode, upto: Option<&SyntaxNode>) -> bool {
    // The outermost macro argument read last, and whether it is closure-like:
    // an assertion can hold thousands of groups (#23486).
    let mut read: Option<(SyntaxNode, bool)> = None;
    root.descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            matches!(token.text(), "?" | "return")
                && upto.is_none_or(|call| token.text_range().start() < call.text_range().end())
        })
        // The innermost group decides whether the call stands in the same one.
        .filter_map(|token| token.parent().and_then(ast::TokenTree::cast))
        .filter(|tree| {
            upto.is_none_or(|call| !tree.syntax().text_range().contains_range(call.text_range()))
        })
        .any(|tree| {
            // A closure body's `{ .. }` is a nested token tree with no `||`
            // of its own, so look at the outermost enclosing macro argument:
            // a closure-like token anywhere in it makes every nested tree
            // unreadable (conservative: do not treat it as leaving).
            let mut outermost = tree.syntax().clone();
            for node in tree.syntax().ancestors() {
                match node.kind() {
                    SyntaxKind::MACRO_RULES | SyntaxKind::MACRO_DEF => return false,
                    SyntaxKind::TOKEN_TREE => outermost = node,
                    _ => {}
                }
            }
            if let Some((known, closure_like)) = &read
                && *known == outermost
            {
                return !closure_like;
            }
            #[cfg(test)]
            MACRO_ARGUMENT_SCANS.with(|count| count.set(count.get() + 1));
            let closure_like = outermost
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .any(|token| {
                    matches!(
                        token.text(),
                        "|" | "||" | "async" | "fn" | "move" | "static"
                    )
                });
            read = Some((outermost, closure_like));
            !closure_like
        })
}

fn expression_may_leave(root: &SyntaxNode, upto: Option<&SyntaxNode>) -> bool {
    let label_of = |node: &SyntaxNode| {
        node.children()
            .find_map(ast::Label::cast)
            .and_then(|label| label.lifetime())
            .map(|lifetime| lifetime.text().to_string())
    };
    root.descendants()
        .filter(|node| {
            matches!(
                node.kind(),
                SyntaxKind::RETURN_EXPR
                    | SyntaxKind::TRY_EXPR
                    | SyntaxKind::BREAK_EXPR
                    | SyntaxKind::CONTINUE_EXPR
            )
        })
        .filter(|node| {
            upto.is_none_or(|call| {
                !node.text_range().contains_range(call.text_range())
                    && node.text_range().start() < call.text_range().end()
            })
        })
        .any(|node| {
            // The statement is itself the jump: nothing inside it can aim it.
            if node == *root {
                return true;
            }
            let wanted = ast::BreakExpr::cast(node.clone())
                .and_then(|expression| expression.lifetime())
                .or_else(|| {
                    ast::ContinueExpr::cast(node.clone())
                        .and_then(|expression| expression.lifetime())
                })
                .map(|lifetime| lifetime.text().to_string());
            let is_jump = matches!(
                node.kind(),
                SyntaxKind::BREAK_EXPR | SyntaxKind::CONTINUE_EXPR
            );
            for ancestor in node.ancestors().skip(1) {
                if ast::ClosureExpr::can_cast(ancestor.kind())
                    || ast::Fn::can_cast(ancestor.kind())
                    || ast::BlockExpr::cast(ancestor.clone())
                        .is_some_and(|block| block.async_token().is_some())
                {
                    return false;
                }
                if is_jump {
                    match &wanted {
                        None => {
                            if ast::LoopExpr::can_cast(ancestor.kind())
                                || ast::WhileExpr::can_cast(ancestor.kind())
                                || ast::ForExpr::can_cast(ancestor.kind())
                            {
                                return false;
                            }
                        }
                        Some(wanted) => {
                            if label_of(&ancestor).as_ref() == Some(wanted) {
                                return false;
                            }
                        }
                    }
                }
                if ancestor == *root {
                    break;
                }
            }
            true
        })
}

/// Whether `node` runs on every execution of the function body `body`
/// that reaches it: every construct between them evaluates its parts
/// unconditionally (a statement list, `let` initializer, call, `?`, plain or
/// `unsafe` block), and none is an `if`, `match`, loop, `&&` / `||`, closure,
/// `async` block or nested function, unless `node` sits in the part such a
/// construct evaluates first (its condition, scrutinee, iterable or left
/// operand).
fn runs_whenever_entered(node: &SyntaxNode, body: &SyntaxNode) -> bool {
    let mut child = node.clone();
    node.ancestors()
        .skip(1)
        .take_while(|up| up != body)
        .all(|up| {
            let from = std::mem::replace(&mut child, up.clone());
            // #19988: the operand a construct evaluates first runs whenever
            // the construct does: the left side of `&&` / `||`, an `if` or
            // `while` condition, a `match` scrutinee, a `for` iterable and
            // the value of a `let` condition.
            let is = |operand: Option<ast::Expr>| {
                operand.is_some_and(|operand| *operand.syntax() == from)
            };
            if let Some(branch) = ast::IfExpr::cast(up.clone()) {
                return is(branch.condition());
            }
            if let Some(repeat) = ast::WhileExpr::cast(up.clone()) {
                return is(repeat.condition());
            }
            if let Some(arms) = ast::MatchExpr::cast(up.clone()) {
                return is(arms.expr());
            }
            if let Some(each) = ast::ForExpr::cast(up.clone()) {
                return is(each.iterable());
            }
            if let Some(condition) = ast::LetExpr::cast(up.clone()) {
                return is(condition.expr());
            }
            if let Some(binding) = ast::LetStmt::cast(up.clone()) {
                return binding.let_else().is_none();
            }
            if let Some(block) = ast::BlockExpr::cast(up.clone()) {
                return block.async_token().is_none()
                    && block.const_token().is_none()
                    && block.gen_token().is_none()
                    && block.try_block_modifier().is_none()
                    && block.label().is_none();
            }
            // #19595: a tuple, array, struct literal, cast, unary or
            // reference operand and a non-short-circuit binary operand are
            // all evaluated whenever the construct is. An `[x; n]` repeat
            // evaluates `x` no times when `n` is zero, and `&&` / `||` skip
            // their right operand.
            if let Some(binary) = ast::BinExpr::cast(up.clone()) {
                return !matches!(binary.op_kind(), Some(ast::BinaryOp::LogicOp(_)))
                    || is(binary.lhs());
            }
            if let Some(array) = ast::ArrayExpr::cast(up.clone()) {
                return array.semicolon_token().is_none();
            }
            matches!(
                up.kind(),
                SyntaxKind::STMT_LIST
                    | SyntaxKind::EXPR_STMT
                    | SyntaxKind::PAREN_EXPR
                    | SyntaxKind::ARG_LIST
                    | SyntaxKind::CALL_EXPR
                    | SyntaxKind::METHOD_CALL_EXPR
                    | SyntaxKind::RETURN_EXPR
                    | SyntaxKind::TRY_EXPR
                    | SyntaxKind::TUPLE_EXPR
                    | SyntaxKind::RECORD_EXPR
                    | SyntaxKind::RECORD_EXPR_FIELD_LIST
                    | SyntaxKind::RECORD_EXPR_FIELD
                    | SyntaxKind::CAST_EXPR
                    | SyntaxKind::PREFIX_EXPR
                    | SyntaxKind::REF_EXPR
                    | SyntaxKind::RANGE_EXPR
            )
        })
}

/// Macros that never return normally: a root statement invoking one ends
/// the test before any later statement runs (#19523).
const DIVERGING_MACROS: &[&str] = &["panic", "unreachable", "todo", "unimplemented"];

/// #19988: macros that evaluate each of their arguments once, in order,
/// whenever they run (formatting, `vec!` and `dbg!`). An assertion macro is
/// not one: its message arguments run only when it fails.
const EAGER_MACROS: &[&str] = &[
    "dbg",
    "eprint",
    "eprintln",
    "format",
    "format_args",
    "print",
    "println",
    "vec",
    "write",
    "writeln",
];

/// #19988: whether an argument of an eager macro calls a process exit that
/// runs whenever the macro does (`println!("{}", ::std::process::exit(0))`).
/// The arguments are parsed as the arguments of a call; an argument list that
/// does not parse that way (`vec![x; n]`) is not read, nor is one spelling a
/// `?`, `return`, `break`, closure or `async` block, whose control the
/// reading does not follow.
fn eager_macro_argument_diverges(call: &ast::MacroCall, process: &StdProcessNames) -> bool {
    let eager = call
        .path()
        .and_then(|path| path.segment())
        .and_then(|segment| segment.name_ref())
        .is_some_and(|name| EAGER_MACROS.iter().any(|eager| *eager == name.text()));
    if !eager {
        return false;
    }
    let Some(tree) = call.token_tree() else {
        return false;
    };
    let text = tree.syntax().text().to_string();
    let Some(inner) = text.len().checked_sub(1).and_then(|end| text.get(1..end)) else {
        return false;
    };
    let Some(parse) = parse_clean_source_file(&format!("fn arguments() {{ arguments({inner}); }}"))
    else {
        return false;
    };
    let Some(arguments) = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::CallExpr::cast)
        .and_then(|outer| outer.arg_list())
    else {
        return false;
    };
    let boundary = arguments.syntax().clone();
    let leaves = boundary.descendants().any(|node| {
        matches!(
            node.kind(),
            SyntaxKind::TRY_EXPR
                | SyntaxKind::RETURN_EXPR
                | SyntaxKind::BREAK_EXPR
                | SyntaxKind::CONTINUE_EXPR
                | SyntaxKind::CLOSURE_EXPR
                | SyntaxKind::MACRO_CALL
        ) || ast::BlockExpr::cast(node).is_some_and(|block| block.async_token().is_some())
    });
    !leaves
        && boundary
            .descendants()
            .filter_map(ast::CallExpr::cast)
            .any(|inner| {
                inner.expr().is_some_and(|callee| {
                    let path: String = callee
                        .syntax()
                        .text()
                        .to_string()
                        .split_whitespace()
                        .collect();
                    process.diverges(path.strip_prefix("::").unwrap_or(&path))
                }) && runs_whenever_entered(inner.syntax(), &boundary)
            })
}

/// #19988: whether `call` hands an exiting helper to a same-file wrapper
/// that calls that argument on every path: the argument sits in a
/// fn-pointer (`fn(..) -> ..`) or generic `Fn`/`FnMut`/`FnOnce` parameter
/// position, and the wrapper's body calls that parameter whenever the
/// wrapper runs (`fn run(p: fn() -> u32) -> u32 { p() }`, then
/// `run(halt_u)`). Every same-named definition in the file must agree on
/// that position, so an ambiguous name is not read.
fn hands_exit_through_pointer(
    call: &ast::CallExpr,
    test: &ast::Fn,
    exiting: &BTreeSet<String>,
) -> bool {
    let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
        return false;
    };
    let Some(path) = callee.path() else {
        return false;
    };
    // Only a bare call names the same-file wrapper: a qualified callee
    // (`std::mem::drop(..)`) names another item whatever its last segment.
    if path.qualifier().is_some() {
        return false;
    }
    let Some(name) = path
        .segment()
        .and_then(|segment| segment.name_ref())
        .map(|name| unraw(name.text()).to_string())
    else {
        return false;
    };
    let Some(arguments) = call.arg_list() else {
        return false;
    };
    // Cheap gate first: collect wrappers only for a call that actually
    // hands an exiting helper to some position.
    let hands_exiting = arguments.args().any(|argument| {
        pointer_argument_path(&argument).is_some_and(|spelled| exiting.contains(&spelled))
    });
    // The attribute reading walks every enclosing node's children, so only a
    // call that hands a helper over asks for it.
    if !hands_exiting || node_cfg_disabled(call.syntax(), test.syntax()) {
        return false;
    }
    let root = test
        .syntax()
        .ancestors()
        .last()
        .unwrap_or_else(|| test.syntax().clone());
    let wrappers: Vec<ast::Fn> = root
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|candidate| {
            candidate.syntax() != test.syntax()
                && candidate
                    .name()
                    .is_some_and(|candidate_name| unraw(candidate_name.text()) == name)
        })
        .collect();
    if wrappers.is_empty() {
        return false;
    }
    arguments.args().enumerate().any(|(index, argument)| {
        let Some(spelled) = pointer_argument_path(&argument) else {
            return false;
        };
        // A leading `::` names an external path, never a same-file helper,
        // and a bare name the test itself binds is that binding's value,
        // not the helper item.
        if spelled.starts_with("::") || (!spelled.contains("::") && test_binds_name(test, &spelled))
        {
            return false;
        }
        exiting.contains(&spelled)
            && wrappers
                .iter()
                .all(|wrapper| wrapper_calls_pointer_param(wrapper, index))
    })
}

/// The path an argument spells under parentheses and casts, if it is one.
fn pointer_argument_path(argument: &ast::Expr) -> Option<String> {
    let mut value = argument.clone();
    loop {
        match value {
            ast::Expr::ParenExpr(paren) => value = paren.expr()?,
            ast::Expr::CastExpr(cast) => value = cast.expr()?,
            _ => break,
        }
    }
    let ast::Expr::PathExpr(target) = value else {
        return None;
    };
    target.path()?;
    Some(
        target
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect(),
    )
}

/// Whether `test` binds `name` with a `let` pattern anywhere in its body.
fn test_binds_name(test: &ast::Fn, name: &str) -> bool {
    test.syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .any(|pat| pat.name().is_some_and(|bound| unraw(bound.text()) == name))
}

/// Whether `node` sits under an attribute provably disabling it in test
/// builds (`#[cfg(any())]`), up to `boundary`.
fn node_cfg_disabled(node: &SyntaxNode, boundary: &SyntaxNode) -> bool {
    node.ancestors()
        .take_while(|ancestor| ancestor != boundary)
        .any(|ancestor| {
            ancestor.children().filter_map(ast::Attr::cast).any(|attr| {
                attribute_test_build_availability(&attr.syntax().text().to_string()) == Some(false)
            })
        })
}

/// Whether `wrapper`'s parameter at `index` is callable (`fn(..)` or a
/// generic/`impl` `Fn`-family parameter) and its body calls that parameter
/// whenever the wrapper runs, with no `return`, `?` or loop exit before it.
fn wrapper_calls_pointer_param(wrapper: &ast::Fn, index: usize) -> bool {
    let Some(params) = wrapper.param_list() else {
        return false;
    };
    let Some(param) = params.params().nth(index) else {
        return false;
    };
    let Some(ast::Pat::IdentPat(pat)) = param.pat() else {
        return false;
    };
    let Some(param_name) = pat.name().map(|name| unraw(name.text()).to_string()) else {
        return false;
    };
    let Some(ty) = param.ty() else { return false };
    let callable = match &ty {
        ast::Type::FnPtrType(_) => true,
        ast::Type::ImplTraitType(trait_ty) => trait_ty
            .type_bound_list()
            .is_some_and(|bounds| bounds.bounds().any(|bound| bound_is_fn(&bound))),
        ast::Type::PathType(path_ty) => path_ty.path().is_some_and(|path| {
            path.qualifier().is_none()
                && path
                    .segment()
                    .and_then(|segment| segment.name_ref())
                    .is_some_and(|generic| generic_param_is_fn(wrapper, generic.text()))
        }),
        _ => false,
    };
    if !callable || wrapper.async_token().is_some() {
        return false;
    }
    let Some(body) = wrapper.body() else {
        return false;
    };
    // The parameter must still be the parameter at the call: a `let` of
    // the same name or an assignment to it in the body rebinds it.
    let rebound = body.syntax().descendants().any(|node| {
        ast::IdentPat::cast(node.clone()).is_some_and(|pat| {
            pat.syntax() != param.syntax()
                && pat
                    .name()
                    .is_some_and(|bound| unraw(bound.text()) == param_name)
        }) || ast::BinExpr::cast(node).is_some_and(|binary| {
            binary.op_kind() == Some(ast::BinaryOp::Assignment { op: None })
                && binary.lhs().is_some_and(|lhs| {
                    matches!(lhs, ast::Expr::PathExpr(target)
                    if target.path().is_some_and(|path| {
                        path.qualifier().is_none()
                            && path.segment()
                                .and_then(|segment| segment.name_ref())
                                .is_some_and(|name| unraw(name.text()) == param_name)
                    }))
                })
        })
    });
    if rebound {
        return false;
    }
    let Some(statements) = body.stmt_list() else {
        return false;
    };
    body.syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .filter(|inner| {
            matches!(inner.expr(), Some(ast::Expr::PathExpr(target))
            if target.path().is_some_and(|path| {
                path.qualifier().is_none()
                    && path.segment()
                        .and_then(|segment| segment.name_ref())
                        .is_some_and(|name| unraw(name.text()) == param_name)
            }))
        })
        .any(|inner| {
            !node_cfg_disabled(inner.syntax(), body.syntax())
                && runs_whenever_entered(inner.syntax(), statements.syntax())
                && !may_leave(body.syntax(), Some(inner.syntax()))
        })
}

fn bound_is_fn(bound: &ast::TypeBound) -> bool {
    bound
        .ty()
        .and_then(|ty| match ty {
            ast::Type::PathType(path_ty) => path_ty.path(),
            _ => None,
        })
        .and_then(|path| path.segment())
        .and_then(|segment| segment.name_ref())
        .is_some_and(|name| matches!(name.text(), "Fn" | "FnMut" | "FnOnce"))
}

fn generic_param_is_fn(wrapper: &ast::Fn, generic: &str) -> bool {
    let in_bounds = wrapper
        .generic_param_list()
        .into_iter()
        .flat_map(|list| list.generic_params())
        .any(|param| {
            let ast::GenericParam::TypeParam(type_param) = param else {
                return false;
            };
            type_param.name().is_some_and(|name| name.text() == generic)
                && type_param
                    .type_bound_list()
                    .is_some_and(|bounds| bounds.bounds().any(|bound| bound_is_fn(&bound)))
        });
    in_bounds
        || wrapper
            .where_clause()
            .into_iter()
            .flat_map(|clause| clause.predicates())
            .any(|predicate| {
                predicate.ty().is_some_and(|ty| {
                    matches!(&ty, ast::Type::PathType(path_ty)
                    if path_ty.path().is_some_and(|path| {
                        path.qualifier().is_none()
                            && path.segment()
                                .and_then(|segment| segment.name_ref())
                                .is_some_and(|name| name.text() == generic)
                    }))
                }) && predicate
                    .type_bound_list()
                    .is_some_and(|bounds| bounds.bounds().any(|bound| bound_is_fn(&bound)))
            })
}

/// Whether `operand` is an `Err(..)` / `None` literal, so a `?` applied to
/// it always returns early.
fn always_fails(operand: &ast::Expr) -> bool {
    match operand {
        ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(|inner| always_fails(&inner)),
        ast::Expr::CallExpr(call) => call.expr().is_some_and(|callee| {
            matches!(&callee, ast::Expr::PathExpr(path) if path
                .path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .is_some_and(|name| name.text() == "Err"))
        }),
        ast::Expr::PathExpr(path) => path
            .path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|name| name.text() == "None"),
        _ => false,
    }
}

/// #19595: whether `operand` is a name the test binds once, immutably, to an
/// always-failing value (`let r: Result<(), &str> = Err("x"); r?;`).
/// #19988: the binding may be an alias of another such name
/// (`let s = r; s?;`), through any number of single immutable bindings.
fn bound_always_fails(operand: &ast::Expr, function: &ast::Fn) -> bool {
    let ast::Expr::PathExpr(path) = operand else {
        return false;
    };
    let Some(name) = path
        .path()
        .filter(|path| path.qualifier().is_none())
        .and_then(|path| path.segment()?.name_ref())
        .map(|name| name.text().to_string())
    else {
        return false;
    };
    let mut seen = std::collections::BTreeSet::new();
    name_bound_always_fails(&name, function, &mut seen)
}

/// Whether `name` is bound once, immutably, to an always-failing value or to
/// another name that is (see [`bound_always_fails`]). A name bound twice, a
/// mutable or `ref` binding, a `let else` or an alias cycle is not read. Nor
/// is a name reached through an alias when a `const` / `static` item shares it:
/// the pattern count does not see items, so an inner one could be the binding
/// the alias actually reads.
fn name_bound_always_fails(
    name: &str,
    function: &ast::Fn,
    seen: &mut std::collections::BTreeSet<String>,
) -> bool {
    let through_alias = !seen.is_empty();
    if !seen.insert(name.to_string()) {
        return false;
    }
    let item_competes = through_alias
        && function.syntax().descendants().any(|node| {
            ast::Const::cast(node.clone())
                .is_some_and(|item| item.name().is_some_and(|bound| bound.text() == name))
                || ast::Static::cast(node)
                    .is_some_and(|item| item.name().is_some_and(|bound| bound.text() == name))
        });
    if item_competes {
        return false;
    }
    let patterns = function
        .syntax()
        .descendants()
        .filter_map(ast::IdentPat::cast)
        .filter(|pat| pat.name().is_some_and(|bound| bound.text() == name))
        .count();
    patterns == 1
        && function
            .syntax()
            .descendants()
            .filter_map(ast::LetStmt::cast)
            .any(|binding| {
                binding.let_else().is_none()
                    && matches!(binding.pat(), Some(ast::Pat::IdentPat(pat))
                        if pat.mut_token().is_none()
                            && pat.ref_token().is_none()
                            && pat.name().is_some_and(|bound| bound.text() == name))
                    && binding.initializer().is_some_and(|initializer| {
                        initializer_always_fails(&initializer, function, seen)
                    })
            })
}

/// Whether a `let` initializer is an always-failing value or an alias of a
/// name bound to one (see [`name_bound_always_fails`]).
fn initializer_always_fails(
    initializer: &ast::Expr,
    function: &ast::Fn,
    seen: &mut std::collections::BTreeSet<String>,
) -> bool {
    if always_fails(initializer) {
        return true;
    }
    match initializer {
        ast::Expr::ParenExpr(inner) => inner
            .expr()
            .is_some_and(|inner| initializer_always_fails(&inner, function, seen)),
        ast::Expr::PathExpr(path) => path
            .path()
            .filter(|path| path.qualifier().is_none())
            .and_then(|path| path.segment()?.name_ref())
            .map(|name| name.text().to_string())
            .is_some_and(|name| name_bound_always_fails(&name, function, seen)),
        _ => false,
    }
}

/// `true`, however many parentheses wrap it (`while (true) {}`).
fn is_literal_true(condition: &ast::Expr) -> bool {
    match condition {
        ast::Expr::ParenExpr(paren) => paren.expr().is_some_and(|inner| is_literal_true(&inner)),
        other => other.syntax().text().to_string().trim() == "true",
    }
}

/// Whether some `break` inside `loop_node` leaves exactly that loop.
fn loop_is_left_by_break(loop_node: &SyntaxNode) -> bool {
    let label_of = |node: &SyntaxNode| {
        node.children()
            .find_map(ast::Label::cast)
            .and_then(|label| label.lifetime())
            .map(|lifetime| lifetime.text().to_string())
    };
    loop_node
        .descendants()
        .filter_map(ast::BreakExpr::cast)
        .any(|expression| {
            let wanted = expression
                .lifetime()
                .map(|lifetime| lifetime.text().to_string());
            for ancestor in expression.syntax().ancestors().skip(1) {
                if ancestor == *loop_node {
                    // Reached with no inner owner: the `break` is this loop's
                    // own, or names its label or an enclosing one.
                    return true;
                }
                // A closure, function or async block is its own control
                // context: a `break` inside it never leaves an outer loop.
                if ast::ClosureExpr::can_cast(ancestor.kind())
                    || ast::Fn::can_cast(ancestor.kind())
                    || ast::BlockExpr::cast(ancestor.clone())
                        .is_some_and(|block| block.async_token().is_some())
                {
                    return false;
                }
                match &wanted {
                    // An unlabeled `break` belongs to the nearest loop.
                    None => {
                        if ast::LoopExpr::can_cast(ancestor.kind())
                            || ast::WhileExpr::can_cast(ancestor.kind())
                            || ast::ForExpr::can_cast(ancestor.kind())
                        {
                            return false;
                        }
                    }
                    // A labeled one belongs to the loop or block carrying
                    // that label.
                    Some(wanted) => {
                        if label_of(&ancestor).as_ref() == Some(wanted) {
                            return false;
                        }
                    }
                }
            }
            // Not under `loop_node` after all: keep the older answer.
            true
        })
}

/// The ways `function` can spell a standard-library process exit: the
/// `std::process` module under whatever name an import gives it, and the
/// `exit` / `abort` leaves under theirs. A glob import of `std::process`
/// makes the bare names divergent too. Over-matching only withholds credit.
struct StdProcessNames {
    modules: Vec<String>,
    leaves: Vec<String>,
    /// #19523: names of same-file functions whose body can reach a process
    /// exit, directly or through another function of the same scope.
    exiting: ExitingFunctions,
}

/// The functions that can reach a process exit, by the item scope (file or
/// module item list, block) that declares them. A production function the
/// test merely exercises (the owner, whose own error path may exit) is not a
/// helper the test calls to stop, so only the scope of the test function
/// itself, and the scopes inside it, are read from it (#19523).
type ExitingFunctions = std::rc::Rc<ExitingScopes>;

/// The scopes of one parse tree behind [`ExitingFunctions`].
#[derive(Default)]
struct ExitingScopes {
    declared: std::collections::HashMap<SyntaxNode, BTreeSet<String>>,
    /// What [`helpers_seen_from`] found per module. The answer depends on the
    /// module and `declared` alone, yet every assertion of every test in the
    /// module asks for it, and finding it reads all the module's imports.
    seen_from:
        std::cell::RefCell<std::collections::HashMap<SyntaxNode, std::rc::Rc<BTreeSet<String>>>>,
}

/// The names `test` can call that reach a process exit: the helpers declared
/// beside it in its own module or file, those declared inside its body, and
/// those of an enclosing module of this file that the test's module imports
/// by `use super::*` or `use super::<name>`.
fn exiting_helpers_of(exiting: &ExitingFunctions, test: &SyntaxNode) -> BTreeSet<String> {
    let beside = test.parent();
    let mut names: BTreeSet<String> = exiting
        .declared
        .iter()
        .filter(|(scope, _)| scope.ancestors().any(|node| node == *test))
        .flat_map(|(_, names)| names.iter().cloned())
        .collect();
    if let Some(module) = beside {
        names.extend(helpers_seen_from(exiting, &module).iter().cloned());
    }
    with_pointer_aliases(&mut names, test);
    names
}

#[cfg(test)]
thread_local! {
    // Test witness: modules whose imports this thread read for exiting helpers.
    static EXITING_IMPORT_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The exiting helpers a function directly in `module` can name: those the
/// module declares and those it imports. Read once per module.
fn helpers_seen_from(
    exiting: &ExitingFunctions,
    module: &SyntaxNode,
) -> std::rc::Rc<BTreeSet<String>> {
    if let Some(known) = exiting.seen_from.borrow().get(module) {
        return known.clone();
    }
    #[cfg(test)]
    EXITING_IMPORT_READS.with(|count| count.set(count.get() + 1));
    let mut names = scope_names(exiting, module);
    names.extend(imported_exiting_helpers(exiting, module, 0));
    let names = std::rc::Rc::new(names);
    exiting
        .seen_from
        .borrow_mut()
        .insert(module.clone(), names.clone());
    names
}

/// #19595: the exiting functions `scope` declares, by bare name, and those
/// one of its modules or inherent `impl` blocks declares, by the path a call
/// spells from `scope` (`m::f`, `H::f`, `m::n::f`).
fn scope_names(exiting: &ExitingFunctions, scope: &SyntaxNode) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = exiting.declared.get(scope).cloned().unwrap_or_default();
    for (inner, declared) in &exiting.declared {
        if let Some(path) = path_below(inner, scope) {
            names.extend(declared.iter().map(|name| format!("{path}::{name}")));
        }
    }
    names
}

/// The `m::n` / `H` path from the item list `root` down to `scope`, through
/// inline modules and inherent `impl` blocks of a plain type name.
fn path_below(scope: &SyntaxNode, root: &SyntaxNode) -> Option<String> {
    let mut segments = Vec::new();
    let mut current = scope.clone();
    // A path of this many segments is not read.
    for _ in 0..8 {
        let owner = current.parent()?;
        if let Some(module) = ast::Module::cast(owner.clone()) {
            segments.push(module.name()?.text().to_string());
        } else {
            let implementation = ast::Impl::cast(owner.clone())?;
            if implementation.trait_().is_some() {
                return None;
            }
            let Some(ast::Type::PathType(ty)) = implementation.self_ty() else {
                return None;
            };
            let path = ty.path()?;
            if path.qualifier().is_some() {
                return None;
            }
            segments.push(path.segment()?.name_ref()?.text().to_string());
        }
        current = owner.parent()?;
        if current == *root {
            segments.reverse();
            return Some(segments.join("::"));
        }
    }
    None
}

/// #19595: a name the test binds once, immutably, to an exiting function
/// (`let p = finish;`, `let p: fn(u32) -> bool = finish;`) is a pointer to
/// it, so calling the name calls the helper.
fn with_pointer_aliases(names: &mut BTreeSet<String>, test: &SyntaxNode) {
    if names.is_empty() {
        return;
    }
    let lets: Vec<ast::LetStmt> = test.descendants().filter_map(ast::LetStmt::cast).collect();
    let patterns = |name: &str| {
        test.descendants()
            .filter_map(ast::IdentPat::cast)
            .filter(|pat| pat.name().is_some_and(|bound| bound.text() == name))
            .count()
    };
    // A chain of pointers longer than this is not followed.
    for _ in 0..8 {
        let mut grew = false;
        for binding in &lets {
            let Some(ast::Pat::IdentPat(pat)) = binding.pat() else {
                continue;
            };
            let Some(alias) = pat.name().map(|name| name.text().to_string()) else {
                continue;
            };
            if names.contains(&alias)
                || pat.mut_token().is_some()
                || pat.ref_token().is_some()
                || binding.let_else().is_some()
                || patterns(&alias) != 1
            {
                continue;
            }
            let mut value = binding.initializer();
            while let Some(ast::Expr::ParenExpr(paren)) = &value {
                value = paren.expr();
            }
            // `let p = finish as fn(u32) -> bool;`
            if let Some(ast::Expr::CastExpr(cast)) = &value {
                value = cast.expr();
            }
            let Some(ast::Expr::PathExpr(target)) = value else {
                continue;
            };
            let path: String = target
                .syntax()
                .text()
                .to_string()
                .split_whitespace()
                .collect();
            if names.contains(&path) {
                names.insert(alias);
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
}

/// #19988: whether a bare call of `name` inside `function` (declared in
/// `scope`) calls `function` itself: `scope` is not an `impl` or `trait`
/// item list, and no item or binding inside the body reuses the name.
fn recursion_names_itself(scope: &SyntaxNode, name: &str, function: &ast::Fn) -> bool {
    if scope.kind() == SyntaxKind::ASSOC_ITEM_LIST {
        return false;
    }
    let Some(body) = function.body() else {
        return false;
    };
    let shadowed = body.syntax().descendants().any(|node| {
        ast::Fn::cast(node.clone())
            .and_then(|inner| inner.name())
            .or_else(|| ast::IdentPat::cast(node.clone()).and_then(|binding| binding.name()))
            .is_some_and(|declared| unraw(declared.text()) == name)
    });
    let parameter_shadows = function.param_list().is_some_and(|parameters| {
        parameters
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .filter_map(|binding| binding.name())
            .any(|declared| unraw(declared.text()) == name)
    });
    !shadowed && !parameter_shadows
}

/// The exiting functions of the modules above `module` that it imports: all
/// of them through `use super::*` (a glob also reads the parent's own
/// imports, so the walk continues upward), one through `use super::name`.
fn imported_exiting_helpers(
    exiting: &ExitingFunctions,
    module: &SyntaxNode,
    depth: usize,
) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    // A chain of `use super::*` is as deep as the file's module nesting.
    if depth > 16 {
        return found;
    }
    for leaf in module_use_leaves(module) {
        let levels = leaf
            .path
            .iter()
            .take_while(|segment| *segment == "super")
            .count();
        // #19595: `use m::f` names a function of a module this module
        // declares inline; any other relative import is not read.
        if levels == 0 {
            if let (UseBinding::Name(bound), true) = (&leaf.binding, leaf.path.len() > 1) {
                let target = leaf.path.join("::");
                if scope_names(exiting, module).contains(&target) {
                    found.insert(unraw(bound).to_string());
                }
            }
            // #19988: `use m as mm;` (or `use m;`) renames an inline module
            // this module declares, so `mm::f` names its exiting `f`.
            if let (UseBinding::Name(bound), [target]) = (&leaf.binding, leaf.path.as_slice()) {
                let prefix = format!("{target}::");
                found.extend(scope_names(exiting, module).iter().filter_map(|declared| {
                    declared
                        .strip_prefix(&prefix)
                        .map(|rest| format!("{}::{rest}", unraw(bound)))
                }));
            }
            continue;
        }
        let mut scope = Some(module.clone());
        for _ in 0..levels {
            scope = scope.and_then(|items| enclosing_module_items(&items));
        }
        let Some(scope) = scope else {
            continue;
        };
        let declared = scope_names(exiting, &scope);
        match (&leaf.binding, leaf.path.len() == levels) {
            // `use super::*`
            (UseBinding::Glob, true) => {
                found.extend(declared);
                found.extend(imported_exiting_helpers(exiting, &scope, depth + 1));
            }
            // `use super::name`, `use super::m::name`, or either `as alias`
            (UseBinding::Name(bound), false) => {
                let target = leaf.path[levels..].join("::");
                let reaches = declared.contains(&target)
                    || imported_exiting_helpers(exiting, &scope, depth + 1).contains(&target);
                if reaches {
                    found.insert(unraw(bound).to_string());
                }
            }
            _ => {}
        }
    }
    found
}

/// Whether `tokens` hold a call of one of the `exiting` helpers: its name in
/// call position (`name(`, `name::<T>(`, `(name)(`), not a method or a
/// declaration of that name, and not a value or variable spelled the same.
fn calls_exiting_helper(tokens: &[SyntaxToken], exiting: &BTreeSet<String>) -> bool {
    calls_qualified_exiting_helper(tokens, exiting)
        || calls_exiting_unit_method(tokens, exiting)
        || tokens.iter().enumerate().any(|(at, token)| {
            if token.kind() != SyntaxKind::IDENT || !exiting.contains(unraw(token.text())) {
                return false;
            }
            let before = at.checked_sub(1).map(|prior| tokens[prior].text());
            if matches!(before, Some("." | "fn")) {
                return false;
            }
            // #19988: the last segment of a qualified path (`n::finish(`)
            // names that path's function, not a bare namesake of this
            // scope; the spelled path is read above. A leading `::`
            // (`::finish(`) still names the bare helper: no segment
            // precedes it.
            if path_continues_at(tokens, at) {
                return false;
            }
            let text_at = |index: usize| tokens.get(index).map(|token| token.text());
            match text_at(at + 1) {
                Some("(") => true,
                Some("::") => text_at(at + 2) == Some("<"),
                Some(":") => text_at(at + 2) == Some(":") && text_at(at + 3) == Some("<"),
                Some(")") if before == Some("(") => {
                    let mut after = at + 1;
                    while text_at(after) == Some(")") {
                        after += 1;
                    }
                    text_at(after) == Some("(")
                }
                _ => false,
            }
        })
}

/// Whether the identifier at `at` continues a path: a `::` before it (or
/// the split `:` `:` of a macro token tree) follows another segment. A
/// leading `::` at the start of a path does not continue one.
fn path_continues_at(tokens: &[SyntaxToken], at: usize) -> bool {
    let text_at = |index: usize| tokens.get(index).map(|token| token.text());
    let is_segment = |index: usize| {
        tokens
            .get(index)
            .is_some_and(|token| token.kind() == SyntaxKind::IDENT)
    };
    match at.checked_sub(1).and_then(text_at) {
        Some("::") => at.checked_sub(2).is_some_and(is_segment),
        Some(":") => {
            at.checked_sub(2)
                .is_some_and(|colon| text_at(colon) == Some(":"))
                && at.checked_sub(3).is_some_and(is_segment)
        }
        _ => false,
    }
}

/// #19595: whether `tokens` hold a call spelled as a path from where the
/// helper's module or type is declared (`m::f(..)`, `H::f::<T>(..)`), one of
/// the path names in `exiting`. The path starts at the first segment: a
/// longer path (`x::m::f`) or a method names another item.
fn calls_qualified_exiting_helper(tokens: &[SyntaxToken], exiting: &BTreeSet<String>) -> bool {
    if !exiting.iter().any(|name| name.contains("::")) {
        return false;
    }
    let text_at = |index: usize| tokens.get(index).map(|token| token.text());
    // A macro's token tree may split `::` into two `:` tokens (#19523).
    let path_separator = |index: usize| match text_at(index) {
        Some("::") => Some(1),
        Some(":") if text_at(index + 1) == Some(":") => Some(2),
        _ => None,
    };
    tokens.iter().enumerate().any(|(at, token)| {
        let prior = |back: usize| at.checked_sub(back).map(|index| tokens[index].text());
        if token.kind() != SyntaxKind::IDENT
            || matches!(prior(1), Some("." | "fn" | "::"))
            || (prior(1) == Some(":") && prior(2) == Some(":"))
        {
            return false;
        }
        let mut spelled = unraw(token.text()).to_string();
        let mut end = at;
        while let Some(width) = path_separator(end + 1)
            && tokens
                .get(end + 1 + width)
                .is_some_and(|next| next.kind() == SyntaxKind::IDENT)
        {
            spelled.push_str("::");
            spelled.push_str(unraw(tokens[end + 1 + width].text()));
            end += 1 + width;
            if exiting.contains(&spelled)
                && (text_at(end + 1) == Some("(")
                    || path_separator(end + 1)
                        .is_some_and(|width| text_at(end + 1 + width) == Some("<")))
            {
                return true;
            }
        }
        false
    })
}

/// #19988: whether `tokens` hold `S.finish(..)`, a method call on a unit
/// struct spelled by its type name, where `S::finish` is an exiting function
/// of an inherent `impl S`. The receiver must be a bare capitalized name, so
/// a variable or module (`s.finish()`, `m.f()`) and a longer receiver
/// (`x.S.finish()`, `m::S.finish()`) are not read.
fn calls_exiting_unit_method(tokens: &[SyntaxToken], exiting: &BTreeSet<String>) -> bool {
    let text_at = |index: usize| tokens.get(index).map(|token| token.text());
    let ident_at = |index: usize| {
        tokens
            .get(index)
            .filter(|token| token.kind() == SyntaxKind::IDENT)
            .map(|token| unraw(token.text()))
    };
    tokens.iter().enumerate().any(|(at, _)| {
        let Some(receiver) = ident_at(at) else {
            return false;
        };
        let prior = at.checked_sub(1).and_then(text_at);
        if matches!(prior, Some("." | ":" | "::" | "fn"))
            || !receiver.starts_with(|first: char| first.is_ascii_uppercase())
            || text_at(at + 1) != Some(".")
            || text_at(at + 3) != Some("(")
        {
            return false;
        }
        ident_at(at + 2).is_some_and(|method| exiting.contains(&format!("{receiver}::{method}")))
    })
}

/// #19988: whether `call` is a method call whose receiver's type is read
/// from the test itself: a unit struct spelled by name (`S.finish()`), or a
/// value the test binds before the call (`let s = S; s.finish();`,
/// `let s: S = S;`, `let t = s;`, `let s = &S;`), where the inherent method
/// of that type exits on every path. A binding the reader cannot resolve to
/// one type name, a later binding of another type, and a receiver that is
/// neither a type name nor a bound name are not read, so a quiet method of
/// another type keeps its credit.
fn method_call_on_exiting_type(
    call: &ast::MethodCallExpr,
    function: &ast::Fn,
    exiting: &BTreeSet<String>,
) -> bool {
    let Some(method) = call.name_ref().map(|name| name.text().to_string()) else {
        return false;
    };
    let Some(receiver_type) = receiver_type_name(call, function) else {
        return false;
    };
    exiting.contains(&format!("{receiver_type}::{method}"))
}

/// The one type name a method call's receiver is read as, when the test
/// spells or binds it plainly enough for the token-level reading to trust.
fn peeled(mut expression: ast::Expr) -> Option<ast::Expr> {
    loop {
        match expression {
            ast::Expr::ParenExpr(paren) => expression = paren.expr()?,
            ast::Expr::RefExpr(reference) => expression = reference.expr()?,
            other => return Some(other),
        }
    }
}

fn receiver_type_name(call: &ast::MethodCallExpr, function: &ast::Fn) -> Option<String> {
    let receiver = peeled(call.receiver()?)?;
    let ast::Expr::PathExpr(path) = &receiver else {
        return None;
    };
    let path = path.path()?;
    if path.qualifier().is_some() {
        return None;
    }
    let name = path.segment()?.name_ref()?.text().to_string();
    if name.starts_with(|first: char| first.is_ascii_uppercase()) {
        return Some(name);
    }
    bound_receiver_types(function, call).and_then(|types| types.get(&name).cloned().flatten())
}

/// The receiver types the root `let` statements that end before `call`
/// establish, in statement order so a later binding of the same name replaces
/// the earlier one. A binding resolves only from a type annotation spelled as one name,
/// a value spelled as a type name or a record of one, a borrow of one, or
/// another bound name; anything else binds the name to no read type.
fn bound_receiver_types(
    function: &ast::Fn,
    call: &ast::MethodCallExpr,
) -> Option<BTreeMap<String, Option<String>>> {
    let statements = function.body()?.stmt_list()?;
    let call_start = call.syntax().text_range().start();
    let mut types: BTreeMap<String, Option<String>> = BTreeMap::new();
    for statement in statements.statements() {
        // The statement that holds the call binds its name only after the call
        // runs (`let s = s.finish();`), so it does not bind the receiver.
        if statement.syntax().text_range().end() > call_start {
            break;
        }
        let ast::Stmt::LetStmt(binding) = statement else {
            continue;
        };
        let Some(ast::Pat::IdentPat(pat)) = binding.pat() else {
            // A destructuring or refutable pattern can still shadow an
            // earlier typed name, so every name it binds reads as untyped.
            for ident in binding
                .pat()
                .into_iter()
                .flat_map(|pattern| pattern.syntax().descendants())
                .filter_map(ast::IdentPat::cast)
            {
                if let Some(bound) = ident.name() {
                    types.insert(bound.text().to_string(), None);
                }
            }
            continue;
        };
        let Some(name) = pat.name().map(|bound| bound.text().to_string()) else {
            continue;
        };
        let annotated = binding.ty().and_then(|ty| match ty {
            ast::Type::PathType(path_type) => {
                let path = path_type.path()?;
                (path.qualifier().is_none()).then_some(()).and_then(|()| {
                    path.segment()?
                        .name_ref()
                        .map(|name| name.text().to_string())
                })
            }
            _ => None,
        });
        let resolved = annotated.or_else(|| {
            let value = peeled(binding.initializer()?)?;
            match &value {
                ast::Expr::PathExpr(path) => {
                    let path = path.path()?;
                    if path.qualifier().is_some() {
                        return None;
                    }
                    let target = path.segment()?.name_ref()?.text().to_string();
                    if target.starts_with(|first: char| first.is_ascii_uppercase()) {
                        Some(target)
                    } else {
                        types.get(&target).cloned().flatten()
                    }
                }
                ast::Expr::RecordExpr(record) => {
                    let path = record.path()?;
                    (path.qualifier().is_none()).then_some(()).and_then(|()| {
                        path.segment()?
                            .name_ref()
                            .map(|name| name.text().to_string())
                    })
                }
                _ => None,
            }
        });
        types.insert(name, resolved);
    }
    Some(types)
}

thread_local! {
    /// The exiting functions of the last parse tree scanned on this thread.
    static EXITING_MEMO: std::cell::RefCell<Option<(SyntaxNode, ExitingFunctions)>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// Test witness: whole-file import scans this thread has paid.
    static STD_PROCESS_NAME_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl StdProcessNames {
    /// Read once per file: every function of a file sees the same imports, and
    /// walking the whole tree per function made a file of many tests cost the
    /// product of its test count and its size.
    fn of_file(root: &SyntaxNode) -> Self {
        #[cfg(test)]
        STD_PROCESS_NAME_SCANS.with(|count| count.set(count.get() + 1));
        Self::scan(root)
    }

    /// The same-file functions that can reach a process exit, read once per
    /// parse tree: the macro-operand scan asks for every assertion call
    /// (#19523).
    fn exiting_in(root: &SyntaxNode) -> ExitingFunctions {
        if let Some(found) = EXITING_MEMO.with(|memo| {
            memo.borrow()
                .as_ref()
                .filter(|(cached, _)| cached == root)
                .map(|(_, names)| names.clone())
        }) {
            return found;
        }
        Self::scan(root).exiting
    }

    fn scan(root: &SyntaxNode) -> Self {
        let mut names = Self {
            modules: Vec::new(),
            leaves: Vec::new(),
            exiting: std::rc::Rc::default(),
        };
        let mut leaves = Vec::new();
        for import in root.descendants().filter_map(ast::Use::cast) {
            if let Some(tree) = import.use_tree() {
                flatten_use_tree(&tree, &[], &mut leaves);
            }
        }
        for leaf in leaves {
            let path: Vec<&str> = leaf.path.iter().map(String::as_str).collect();
            let path = match path.as_slice() {
                ["core", rest @ ..] | ["std", rest @ ..] => {
                    let mut with_std = vec!["std"];
                    with_std.extend(rest);
                    with_std
                }
                other => other.to_vec(),
            };
            match (&leaf.binding, path.as_slice()) {
                (UseBinding::Name(name), ["std", "process"])
                | (UseBinding::Name(name), ["std", "process", "self"]) => {
                    names.modules.push(name.clone());
                }
                (UseBinding::Name(name), ["std", "process", "exit" | "abort"]) => {
                    names.leaves.push(name.clone());
                }
                (UseBinding::Glob, ["std", "process"]) => {
                    names.leaves.push("exit".to_string());
                    names.leaves.push("abort".to_string());
                }
                _ => {}
            }
        }
        names.exiting = names.exiting_functions_of(root);
        EXITING_MEMO.with(|memo| *memo.borrow_mut() = Some((root.clone(), names.exiting.clone())));
        names
    }

    fn exiting_functions(&self) -> &ExitingFunctions {
        &self.exiting
    }

    /// The same-file functions that exit the process at their top level
    /// (#19523): a body that calls `std::process::exit` / `abort` (through
    /// any import this file gives them) or another such function of its
    /// scope, on a path no `if`, `match`, loop, closure or nested function
    /// guards. A helper whose only exit is on an error branch may return
    /// normally, so it is not one. A function the file does not define is
    /// not read.
    fn exiting_functions_of(&self, root: &SyntaxNode) -> ExitingFunctions {
        let functions: Vec<(SyntaxNode, String, ast::Fn)> = root
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter_map(|function| {
                let name = function.name()?.text().to_string();
                function.body()?;
                Some((function.syntax().parent()?, name, function))
            })
            .collect();
        let mut exiting: std::collections::HashMap<SyntaxNode, BTreeSet<String>> =
            std::collections::HashMap::new();
        // Grows until no function newly reaches an exit through one already
        // known in its own scope.
        loop {
            let mut grew = false;
            for (scope, name, function) in &functions {
                // #19988: a call that spells a path to an exiting function of
                // a module or inherent `impl` the scope declares (`k::inner()`)
                // reaches it as well.
                let mut known = exiting.get(scope).cloned().unwrap_or_default();
                for (inner, declared) in &exiting {
                    if let Some(path) = path_below(inner, scope) {
                        known.extend(declared.iter().map(|name| format!("{path}::{name}")));
                    }
                }
                if known.contains(name) {
                    continue;
                }
                // #19988: a free function whose every path exits or calls
                // itself again never returns normally, so its own name counts
                // as exiting while its body is read. A bare call inside an
                // `impl` or `trait` names a free function, not the method,
                // and a nested item of the same name shadows it, so neither
                // is read as recursion. The body must also call a real exit
                // somewhere: a function that only calls itself stays quiet.
                if recursion_names_itself(scope, name, function)
                    && self.calls_an_exit(function, &known)
                {
                    known.insert(name.clone());
                }
                if !self.exits_at_top_level(function, &known) {
                    continue;
                }
                exiting
                    .entry(scope.clone())
                    .or_default()
                    .insert(name.clone());
                grew = true;
            }
            if !grew {
                break;
            }
        }
        std::rc::Rc::new(ExitingScopes {
            declared: exiting,
            seen_from: std::cell::RefCell::default(),
        })
    }

    /// #19988: whether `function`'s body calls a process exit or one of
    /// `known` anywhere. A helper that only calls itself (`fn f() { f(); }`)
    /// is not read as exiting: the recursion reading needs a real exit on
    /// some path.
    fn calls_an_exit(&self, function: &ast::Fn, known: &BTreeSet<String>) -> bool {
        function.body().is_some_and(|body| {
            body.syntax()
                .descendants()
                .filter_map(ast::CallExpr::cast)
                .filter_map(|call| call.expr())
                .any(|callee| {
                    let path: String = callee
                        .syntax()
                        .text()
                        .to_string()
                        .split_whitespace()
                        .collect();
                    let path = path.strip_prefix("::").unwrap_or(&path);
                    self.diverges(path) || known.contains(path)
                })
        })
    }

    /// Whether `function` always ends in a process exit, or a call of one of
    /// `known`: a statement of its body reaches it on every path, and no
    /// statement before that one can leave the function (a `return`, a `?`)
    /// or its enclosing loop (`break`, `continue`).
    fn exits_at_top_level(&self, function: &ast::Fn, known: &BTreeSet<String>) -> bool {
        function
            .body()
            .is_some_and(|body| self.block_exits(&body, known))
    }

    /// Whether running `block` from its start always reaches an exit.
    fn block_exits(&self, block: &ast::BlockExpr, known: &BTreeSet<String>) -> bool {
        let Some(statements) = block.stmt_list() else {
            return false;
        };
        for statement in statements.syntax().children() {
            if self.statement_exits(&statement, known) {
                return true;
            }
            if may_leave(&statement, None) {
                return false;
            }
        }
        false
    }

    /// Whether `node` (a statement, a tail expression or a match arm) always
    /// exits: a call that runs whenever it is entered, with nothing before
    /// the call able to leave, or a branch construct every path of which
    /// exits.
    fn statement_exits(&self, node: &SyntaxNode, known: &BTreeSet<String>) -> bool {
        let boundary = node.parent();
        let calls_exit = node
            .descendants()
            .filter_map(ast::CallExpr::cast)
            .filter(|call| {
                let Some(callee) = call.expr() else {
                    return false;
                };
                let path: String = callee
                    .syntax()
                    .text()
                    .to_string()
                    .split_whitespace()
                    .collect();
                let path = path.strip_prefix("::").unwrap_or(&path);
                let mut inner = callee;
                while let ast::Expr::ParenExpr(parenthesized) = &inner {
                    let Some(next) = parenthesized.expr() else {
                        break;
                    };
                    inner = next;
                }
                // #19988: the last segment alone names a helper of this
                // scope only when the callee path has no qualifier
                // (`finish(..)`, `finish::<T>(..)`, `(finish)(..)`). A
                // qualified callee (`n::finish(..)`) names that path's
                // function, which only the full spelling read beside
                // this can name.
                let named = matches!(&inner, ast::Expr::PathExpr(callee) if callee
                    .path()
                    .is_some_and(|path| path.qualifier().is_none())
                    && callee
                        .path()
                        .and_then(|path| path.segment())
                        .and_then(|segment| segment.name_ref())
                        .is_some_and(|name| known.contains(unraw(name.text()))));
                self.diverges(path) || named || known.contains(path)
            })
            .any(|call| {
                boundary
                    .as_ref()
                    .is_none_or(|boundary| runs_whenever_entered(call.syntax(), boundary))
                    && !may_leave(node, Some(call.syntax()))
            });
        let value_exit = node
            .descendants()
            .filter_map(ast::MethodCallExpr::cast)
            .filter(|call| self.hands_exit_to_option(call, known))
            .any(|call| {
                boundary
                    .as_ref()
                    .is_none_or(|boundary| runs_whenever_entered(call.syntax(), boundary))
                    && !may_leave(node, Some(call.syntax()))
            });
        calls_exit || value_exit || self.branches_exit(node, known)
    }

    /// #19595: `Some(x).map(f)` / `Ok(x).and_then(f)` with `f` an exiting
    /// function (or the process exit itself) called by name: the adaptor
    /// calls `f` once, on the spot. A lazy iterator adaptor (`it.map(f)`) or
    /// an `Err(..)` / `None` receiver never calls it, so the receiver must be
    /// the `Some` / `Ok` constructor.
    fn hands_exit_to_option(&self, call: &ast::MethodCallExpr, known: &BTreeSet<String>) -> bool {
        if !call
            .name_ref()
            .is_some_and(|name| matches!(name.text(), "map" | "and_then"))
        {
            return false;
        }
        let constructor = matches!(call.receiver(), Some(ast::Expr::CallExpr(receiver))
            if matches!(receiver.expr(), Some(ast::Expr::PathExpr(callee)) if callee
                .path()
                .and_then(|path| path.segment())
                .and_then(|segment| segment.name_ref())
                .is_some_and(|name| matches!(name.text(), "Some" | "Ok"))
                && callee.path().is_some_and(|path| path.qualifier().is_none())));
        let mut arguments = call
            .arg_list()
            .map(|list| list.args().collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter();
        let (Some(ast::Expr::PathExpr(function)), None) = (arguments.next(), arguments.next())
        else {
            return false;
        };
        let path: String = function
            .syntax()
            .text()
            .to_string()
            .split_whitespace()
            .collect();
        constructor
            && (self.diverges(path.strip_prefix("::").unwrap_or(&path)) || known.contains(&path))
    }

    /// An `if` / `else`, a `match`, a plain `loop` or a plain block whose
    /// every path exits (#19523).
    fn branches_exit(&self, node: &SyntaxNode, known: &BTreeSet<String>) -> bool {
        let expression = ast::ExprStmt::cast(node.clone())
            .and_then(|statement| statement.expr())
            .or_else(|| ast::Expr::cast(node.clone()));
        match expression {
            Some(ast::Expr::BlockExpr(block)) => {
                block.async_token().is_none()
                    && block.const_token().is_none()
                    && block.gen_token().is_none()
                    && block.try_block_modifier().is_none()
                    && block.label().is_none()
                    && self.block_exits(&block, known)
            }
            Some(ast::Expr::IfExpr(branch)) => {
                branch
                    .condition()
                    .is_some_and(|condition| !may_leave(condition.syntax(), None))
                    && branch
                        .then_branch()
                        .is_some_and(|then| self.block_exits(&then, known))
                    && match branch.else_branch() {
                        Some(ast::ElseBranch::Block(block)) => self.block_exits(&block, known),
                        Some(ast::ElseBranch::IfExpr(other)) => {
                            self.branches_exit(other.syntax(), known)
                        }
                        None => false,
                    }
            }
            Some(ast::Expr::MatchExpr(selection)) => {
                let arms: Vec<_> = selection
                    .match_arm_list()
                    .map(|list| list.arms().collect())
                    .unwrap_or_default();
                selection
                    .expr()
                    .is_some_and(|scrutinee| !may_leave(scrutinee.syntax(), None))
                    && !arms.is_empty()
                    && arms.iter().all(|arm| {
                        arm.guard()
                            .is_none_or(|guard| !may_leave(guard.syntax(), None))
                            && arm
                                .expr()
                                .is_some_and(|body| self.statement_exits(body.syntax(), known))
                    })
            }
            // #19595: a label does not keep the body from exiting: a `break`
            // or `continue` that leaves the loop is a leave `block_exits`
            // reads before the exit, whichever loop it names.
            Some(ast::Expr::LoopExpr(repeat)) => repeat
                .loop_body()
                .is_some_and(|body| self.block_exits(&body, known)),
            // `while true` enters its body on every run, like `loop`.
            Some(ast::Expr::WhileExpr(repeat)) => {
                repeat
                    .condition()
                    .is_some_and(|condition| is_literal_true(&condition))
                    && repeat
                        .loop_body()
                        .is_some_and(|body| self.block_exits(&body, known))
            }
            _ => false,
        }
    }

    fn diverges(&self, path: &str) -> bool {
        if matches!(path, "std::process::exit" | "std::process::abort") {
            return true;
        }
        if self.leaves.iter().any(|leaf| leaf == path) {
            return true;
        }
        path.split_once("::").is_some_and(|(module, leaf)| {
            matches!(leaf, "exit" | "abort") && self.modules.iter().any(|name| name == module)
        })
    }
}

/// `#[test]`, `#[tokio::test]` and other attributes whose last segment is
/// `test`, plus the `#[rstest]` and `#[test_case]` parameterizers: the
/// functions the admission is queried for.
fn is_test_function(function: &ast::Fn) -> bool {
    function.attrs().any(|attr| {
        attr.path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|name| matches!(name.text(), "test" | "rstest" | "test_case"))
            || attribute_introduces_only_test(&attr.syntax().text().to_string())
    })
}

/// A function carrying a `#[test_case]` attribute, in either spelling.
fn is_test_case_function(function: &ast::Fn) -> bool {
    function.attrs().any(|attr| {
        attr.path()
            .and_then(|path| path.segment())
            .and_then(|segment| segment.name_ref())
            .is_some_and(|name| name.text() == "test_case")
    })
}

type MacroCandidates = BTreeMap<AssertionKey, Vec<SyntaxNode>>;

/// Each candidate's admission: unique at its coordinate and on an eager
/// statement path of `function`.
fn admitted_assertions(
    candidates: MacroCandidates,
    function: &ast::Fn,
    first_return: Option<TextSize>,
) -> BTreeMap<AssertionKey, Result<(), AssertionContextRefusal>> {
    candidates
        .into_iter()
        .map(|(key, calls)| {
            // OracleFact has line/text, not an offset. No identical spelling
            // on the same line may borrow another invocation's context; the
            // refusal records whether some invocation provably runs, which
            // only the effect admission may use (`A; return; A;`, #8927).
            let verdicts = calls
                .iter()
                .map(|call| {
                    eager_path(call.clone(), function, false, first_return).map_err(|construct| {
                        if construct == MODEL_CHECK_CLOSURE {
                            return AssertionContextRefusal::ModelCheckClosure;
                        }
                        if construct == EXITING_CLOSURE {
                            return AssertionContextRefusal::ClosureExit;
                        }
                        match (construct == EARLIER_RETURN)
                            .then(|| sole_return_guard(function))
                            .flatten()
                        {
                            Some(condition) => AssertionContextRefusal::GuardedReturn(condition),
                            None => AssertionContextRefusal::ConditionalPath(construct),
                        }
                    })
                })
                .collect::<Vec<_>>();
            let admitted = match verdicts.as_slice() {
                [only] => only.clone(),
                _ if verdicts.iter().any(|verdict| verdict.is_ok()) => {
                    Err(AssertionContextRefusal::DuplicateSpellingOneRuns)
                }
                _ => Err(AssertionContextRefusal::DuplicateSpelling),
            };
            (key, admitted)
        })
        .collect()
}

/// The refused assertions of each helper: the helper and the reason.
type HelperRefusals = BTreeMap<AssertionKey, (String, &'static str)>;

/// Assertions a test borrows from test-local check helpers (#6482):
///
/// ```text
/// fn check_tip(bill: u64, tip: u64, want: u64) { assert_eq!(with_tip(bill, tip), want); }
/// #[test]
/// fn tip_is_added() { check_tip(40, 6, 46); }
/// ```
///
/// The same execution argument as for the test's own assertions, applied
/// across exactly one call: the test calls the helper as a bare
/// single-segment function on its own eager statement path, the call can
/// only name that helper, and the `assert_eq!` sits on the helper's eager
/// path. Every condition fails closed:
///
/// - the name is defined by exactly one `fn` anywhere in the file, and that
///   `fn` is a direct item of the test's own module (a module item cannot
///   coexist with a same-named import and wins over a glob);
/// - the test binds or imports nothing of that name: no pattern, parameter,
///   nested item or `use` item anywhere in its body;
/// - the helper is a plain function: no attributes other than
///   `#[track_caller]`, no generics or `where` clause, not `const` or
///   `unsafe`, not `async` unless the test awaits every call of it and
///   names it nowhere else (#20539), no `self` parameter, and no `return` in its body, so
///   the assertion cannot be skipped by an early exit; a `?` is allowed
///   only when every eager call is `check(..)?`, so its error fails the
///   test (#14116);
/// - the helper passes the test's own escape gate (only trusted macros, no
///   closure exits or `yield`) and its supported item context.
///
/// A call inside a loop, branch, argument, deferred closure or macro
/// operand is not eager, so it lends nothing.
fn local_helper_assertions(
    test: &ast::Fn,
    first_return: Option<TextSize>,
    fn_names: &BTreeMap<String, Vec<ast::Fn>>,
    (source, lines): (&str, &LineIndex),
    trusted: &[&str],
    empty_macros: &BTreeMap<String, ast::MacroRules>,
    json_uses: &[ast::Use],
) -> (BTreeMap<AssertionKey, BorrowedAssertion>, HelperRefusals) {
    let mut borrowed = BTreeMap::new();
    let mut refused = BTreeMap::new();
    let Some(module) = test.syntax().parent() else {
        return (borrowed, refused);
    };
    // A `use` anywhere in the test may import a same-named function over
    // the module's helper.
    if test
        .syntax()
        .descendants()
        .any(|node| ast::Use::can_cast(node.kind()))
    {
        return (borrowed, refused);
    }
    let bound: BTreeSet<String> = test
        .syntax()
        .descendants()
        .filter_map(ast::Name::cast)
        .map(|name| name.text().to_string())
        .collect();
    let mut called = BTreeMap::<String, Vec<usize>>::new();
    let mut eager_called = BTreeMap::<String, Vec<usize>>::new();
    // Names with an eager call whose error the test does not propagate.
    let mut unpropagated = BTreeSet::<String>::new();
    let mut calls_per_line = BTreeMap::<usize, usize>::new();
    // Method calls and macro invocations count too: a macro's operand is
    // an unparsed token tree that may hold another call.
    for node in test.syntax().descendants().filter(|node| {
        ast::CallExpr::can_cast(node.kind())
            || ast::MethodCallExpr::can_cast(node.kind())
            || ast::MacroCall::can_cast(node.kind())
    }) {
        *calls_per_line
            .entry(lines.line(node.text_range().start()))
            .or_default() += 1;
    }
    for call in test.syntax().descendants().filter_map(ast::CallExpr::cast) {
        let Some(ast::Expr::PathExpr(callee)) = call.expr() else {
            continue;
        };
        let Some(path) = callee.path() else {
            continue;
        };
        let Some(segment) = path.segment() else {
            continue;
        };
        let Some(ast::PathSegmentKind::Name(name)) = segment.kind() else {
            continue;
        };
        if path.qualifier().is_some() || segment.generic_arg_list().is_some() {
            continue;
        }
        let name = name.text().to_string();
        // `check(..)?` evaluates its call before the `?` reads the result,
        // so the call is eager wherever its `?` is.
        let propagated = propagates_to_test(&call);
        // #20539: `check(..).await` runs the helper where the await sits.
        let awaited = call
            .syntax()
            .parent()
            .is_some_and(|parent| ast::AwaitExpr::can_cast(parent.kind()));
        let evaluated = if propagated || awaited {
            call.syntax().parent()
        } else {
            Some(call.syntax().clone())
        };
        if !bound.contains(&name)
            && evaluated.is_some_and(|node| eager_path(node, test, false, first_return).is_ok())
            && !literal_range::call_passes_varying_argument(&call, test)
        {
            if !propagated {
                unpropagated.insert(name.clone());
            }
            // An argument runs before the helper is entered, so a `return`,
            // `break`, `continue` or `yield` there can leave without calling
            // it. `eager_path` reads only exits that start before the call.
            if arguments_may_leave(&call) {
                continue;
            }
            let line = lines.line(call.syntax().text_range().start());
            if lines.line(call.syntax().text_range().end()) == line {
                eager_called.entry(name.clone()).or_default().push(line);
            }
            let lines_of_name = called.entry(name).or_default();
            // A line holding another call cannot say which call an
            // activation fact on it describes.
            if calls_per_line.get(&line) == Some(&1)
                && lines.line(call.syntax().text_range().end()) == line
            {
                lines_of_name.push(line);
            }
        }
    }
    for (name, call_lines) in called {
        let Some([helper]) = fn_names.get(&name).map(Vec::as_slice) else {
            continue;
        };
        if helper.syntax() == test.syntax()
            || helper.syntax().parent().as_ref() != Some(&module)
            || !plain_check_helper(
                helper,
                trusted,
                empty_macros,
                json_uses,
                !unpropagated.contains(&name),
                super::every_mention_awaited(test.syntax(), &name),
            )
        {
            continue;
        }
        let Some(token) = helper.fn_token() else {
            continue;
        };
        let macros = invoked_macro_names(helper.syntax());
        let text = slice_text(
            source,
            token.text_range().start(),
            helper.syntax().text_range().end(),
        );
        let mut candidates = MacroCandidates::new();
        for call in helper
            .syntax()
            .descendants()
            .filter_map(ast::MacroCall::cast)
        {
            // The same candidate spellings as the test's own assertions.
            // Their execution and bindings still pass the shared helper gate.
            if call
                .path()
                .is_none_or(|path| !names_candidate_assertion(&path.syntax().text().to_string()))
            {
                continue;
            }
            let range = call.syntax().text_range();
            candidates
                .entry((
                    lines.line(range.start()),
                    slice_macro_call_text(source, range.start(), range.end()),
                ))
                .or_default()
                .push(call.syntax().clone());
        }
        let loan = HelperLoan {
            name: name.clone(),
            helper: text,
            parameters: plain_parameter_names(helper),
            call_lines,
            eager_call_lines: eager_called.get(&name).cloned().unwrap_or_default(),
        };
        for (key, admitted) in admitted_assertions(candidates, helper, None) {
            match admitted {
                Ok(()) => {
                    borrowed.insert(
                        key,
                        BorrowedAssertion {
                            macros: macros.clone(),
                            loan: loan.clone(),
                        },
                    );
                }
                Err(AssertionContextRefusal::ConditionalPath(construct)) => {
                    refused.insert(key, (name.clone(), construct));
                }
                Err(_) => {}
            }
        }
    }
    (borrowed, refused)
}

/// `helper`'s parameter names in order, or none when any parameter is not
/// a plain identifier pattern (`(a, b): (u32, u32)`, `mut x`, `ref x`) or a
/// name repeats.
fn plain_parameter_names(helper: &ast::Fn) -> Vec<String> {
    let Some(params) = helper.param_list() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for param in params.params() {
        let Some(ast::Pat::IdentPat(pattern)) = param.pat() else {
            return Vec::new();
        };
        if pattern.mut_token().is_some() || pattern.ref_token().is_some() || pattern.pat().is_some()
        {
            return Vec::new();
        }
        let Some(name) = pattern.name() else {
            return Vec::new();
        };
        let name = name.text().to_string();
        if names.contains(&name) {
            return Vec::new();
        }
        names.push(name);
    }
    // A `let`, pattern, closure parameter or nested item of the same name
    // in the body may rebind a parameter before the assertion reads it.
    let rebound = helper.body().is_some_and(|body| {
        body.syntax()
            .descendants()
            .filter_map(ast::Name::cast)
            .any(|name| names.iter().any(|param| name.text() == param.as_str()))
    });
    if rebound { Vec::new() } else { names }
}

/// Whether an argument of `call` holds a `return`, `break`, `continue` or
/// `yield`, which may leave before the call is made. Fails closed: one in
/// a closure argument counts too.
fn arguments_may_leave(call: &ast::CallExpr) -> bool {
    call.arg_list().is_some_and(|arguments| {
        arguments.syntax().descendants().any(|node| {
            ast::ReturnExpr::can_cast(node.kind())
                || ast::BreakExpr::can_cast(node.kind())
                || ast::ContinueExpr::can_cast(node.kind())
                || ast::YieldExpr::can_cast(node.kind())
        })
    })
}

/// Whether `call`'s value is the operand of a `?` (`check(..)?`), so an
/// error it returns leaves the test and fails it. [`eager_path`] already
/// keeps the call out of closures and `async` blocks, so the `?` returns
/// from the test itself.
fn propagates_to_test(call: &ast::CallExpr) -> bool {
    call.syntax()
        .parent()
        .is_some_and(|parent| ast::TryExpr::can_cast(parent.kind()))
}

/// A helper with no early exit, synchronous or awaited wherever the test
/// names it (`awaited`): see [`local_helper_assertions`].
/// Its return type does not swallow a panic from the borrowed `assert_eq!`,
/// even if the caller discards a returned `Result`. Fallible macros remain
/// refused, and so does a `?` unless `errors_fail_test`: every eager call
/// of the helper is `check(..)?`, so an error that skips the assertion
/// fails the test instead of leaving it passing (#14116). A `return` still
/// refuses: `return Ok(())` skips the assertion without an error.
fn plain_check_helper(
    helper: &ast::Fn,
    trusted: &[&str],
    empty_macros: &BTreeMap<String, ast::MacroRules>,
    json_uses: &[ast::Use],
    errors_fail_test: bool,
    awaited: bool,
) -> bool {
    let Some(body) = helper.body() else {
        return false;
    };
    // #20539: an `async fn` helper runs only when polled. The test awaits
    // every call it makes of it and names it nowhere else, and the helper
    // defers none of its own code, so its assertion runs as a plain one's.
    if helper.async_token().is_some() && (!awaited || super::helper_defers_code(helper)) {
        return false;
    }
    helper
        .attrs()
        .all(|attr| attr.simple_name().as_deref() == Some("track_caller"))
        && helper.generic_param_list().is_none()
        && helper.where_clause().is_none()
        && helper.const_token().is_none()
        && helper.unsafe_token().is_none()
        && helper
            .param_list()
            .is_some_and(|params| params.self_param().is_none())
        && !body.syntax().descendants().any(|node| {
            ast::ReturnExpr::can_cast(node.kind())
                || (ast::TryExpr::can_cast(node.kind()) && !errors_fail_test)
        })
        && has_escape(body.syntax(), trusted, empty_macros, json_uses, false).is_none()
        && supported_item_context(helper.syntax())
}

/// The assertion key of a terminal Err-return guard: its condition with
/// whitespace removed, so the parsed guard and the scanned oracle text
/// (which may join continuation lines) name the same guard.
pub(crate) fn err_return_guard_key(condition: &str) -> String {
    let compact: String = condition.split_whitespace().collect();
    format!("if {compact}")
}

const EARLIER_RETURN: &str = "a block that an earlier `return` can skip";
const EXITING_CLOSURE: &str = "a closure that can return early";
const MODEL_CHECK_CLOSURE: &str = "a closure a model-checking runner calls";

/// The condition of `if <condition> { return; }` when that `return` is the
/// only one the test body holds outside closures and nested items, the
/// `if` has no `else`, its block holds nothing else, and it is a statement
/// of the body itself.
fn sole_return_guard(function: &ast::Fn) -> Option<String> {
    let body = function.body()?;
    let mut returns = body
        .syntax()
        .descendants()
        .filter_map(ast::ReturnExpr::cast)
        .filter(|expression| {
            !expression.syntax().ancestors().any(|node| {
                ast::ClosureExpr::can_cast(node.kind())
                    || (node != *function.syntax() && ast::Fn::can_cast(node.kind()))
            })
        });
    let returned = returns.next()?;
    if returns.next().is_some() || returned.expr().is_some() {
        return None;
    }
    let only = |list: &ast::StmtList, expression: &SyntaxNode| match (
        list.statements().collect::<Vec<_>>().as_slice(),
        list.tail_expr(),
    ) {
        ([ast::Stmt::ExprStmt(statement)], None) => statement
            .expr()
            .is_some_and(|inner| inner.syntax() == expression),
        ([], Some(tail)) => tail.syntax() == expression,
        _ => false,
    };
    let block = returned
        .syntax()
        .ancestors()
        .find_map(ast::BlockExpr::cast)?;
    let guard = ast::IfExpr::cast(block.syntax().parent()?)?;
    if guard.else_branch().is_some()
        || block.modifier().is_some()
        || block.label().is_some()
        || !only(&block.stmt_list()?, returned.syntax())
    {
        return None;
    }
    let statement = ast::ExprStmt::cast(guard.syntax().parent()?)?;
    (statement.syntax().parent()? == *body.stmt_list()?.syntax())
        .then(|| guard.condition())
        .flatten()
        .map(|condition| condition.syntax().text().to_string())
}

/// Whether `call` is `<operand>.unwrap()` or `<operand>.expect(..)` and all of
/// its statement. An operand that runs statements of its own, as in
/// `spawn(|| assert_eq!(..)).join().unwrap();`, is left to their own reading.
fn is_unwrap_statement(call: &ast::MethodCallExpr) -> bool {
    call.name_ref()
        .is_some_and(|name| matches!(name.text(), "unwrap" | "expect"))
        && call
            .syntax()
            .parent()
            .and_then(ast::ExprStmt::cast)
            .is_some_and(|statement| statement.semicolon_token().is_some())
        && !call.syntax().descendants().any(|node| {
            ast::ClosureExpr::can_cast(node.kind())
                || ast::BlockExpr::can_cast(node.kind())
                || ast::MacroCall::cast(node).is_some_and(|inner| {
                    !inner.path().is_some_and(|path| {
                        matches!(path.syntax().text().to_string().as_str(), "format" | "vec")
                    })
                })
        })
}

/// The condition of `if <condition> { return Err(..); .. }` with no `else`:
/// the first statement of the body returns an `Err(..)` call. Whether the
/// condition has an assertion twin is the oracle scan's decision.
fn terminal_err_return_guard_condition(guard: &ast::IfExpr) -> Option<ast::Expr> {
    if guard.else_branch().is_some() {
        return None;
    }
    let condition = guard.condition()?;
    let body = guard.then_branch()?.stmt_list()?;
    let first = match body.statements().next() {
        Some(ast::Stmt::ExprStmt(statement)) => statement.expr()?,
        Some(_) => return None,
        None => body.tail_expr()?,
    };
    let ast::Expr::ReturnExpr(returned) = first else {
        return None;
    };
    let ast::Expr::CallExpr(call) = returned.expr()? else {
        return None;
    };
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    (callee.syntax().text() == "Err").then_some(condition)
}

/// Whether the file binds the value name `name` anywhere, so an unqualified
/// call of that name could resolve to the binding instead of the prelude:
/// a `fn`, `const`, `static` or struct constructor of the name (an extern
/// block's declaration parses as a `fn`), a pattern binding or parameter
/// of the name, an explicit import of the name or into the name, or a glob
/// import the file cannot see through. Enum and type declarations live in
/// the type namespace and a `mod` in the module namespace, so none of them
/// can capture a call; a `macro_rules!` of the name needs `!` and never
/// intercepts one either.
///
/// A glob can only introduce the name behind this file's scan when it
/// reaches outside the file. One rooted at `super` inside an inline module
/// (the idiomatic `use super::*;` of a test module) re-imports exactly the
/// file-local definitions the whole-file scan already refuses, and one
/// rooted at `self` targets a module of this file; every other glob
/// (`crate::..::*`, an external crate, a `super::sub::*` that may be an
/// out-of-line module, a file-root `super::*` that reaches the parent
/// file) stays opaque and refuses. Since a glob is not re-exported without
/// `pub`, an in-file glob cannot relay an opaque glob's names inward.
///
/// Bindings of inline modules, functions and blocks do not leak outward,
/// but the answer is deliberately file-wide: it only refuses the Err-return
/// guard twin, so a coarser no never mis-credits, and the parser-backed
/// name equality keeps the whole-word rule (#7130 review: identity over
/// token coincidence).
fn file_binds_value_name(root: &SyntaxNode, name: &str) -> bool {
    file_binds_value_name_with(root, name, true)
}

/// [`file_binds_value_name`], with `opaque_globs` deciding whether a glob
/// the scan cannot see through counts as a binding.
fn file_binds_value_name_with(root: &SyntaxNode, name: &str, opaque_globs: bool) -> bool {
    let spells = |text: &str| text.trim_start_matches("r#") == name;
    // A bare `None =>` arm or `if let None = ..` parses as an identifier
    // pattern, but while the prelude variant is in scope it names that
    // variant (#7712 review). Only `#![no_implicit_prelude]` takes the
    // variant out of scope. `let` statements and parameters, where a
    // binding is the usual reading, still count.
    let prelude_variant = matches!(name, "None" | "Some" | "Ok" | "Err");
    // The attribute itself, never a comment or string that mentions it.
    if prelude_variant
        && root
            .descendants()
            .filter_map(ast::Attr::cast)
            .any(|attribute| {
                attribute
                    .path()
                    .is_some_and(|path| path.syntax().text() == "no_implicit_prelude")
            })
    {
        return true;
    }
    let names_the_variant = |pattern: &ast::IdentPat| {
        prelude_variant
            && pattern
                .syntax()
                .ancestors()
                .find(|node| {
                    ast::MatchArm::can_cast(node.kind())
                        || ast::LetExpr::can_cast(node.kind())
                        || ast::LetStmt::can_cast(node.kind())
                        || ast::Param::can_cast(node.kind())
                        || ast::ClosureExpr::can_cast(node.kind())
                })
                .is_some_and(|node| {
                    ast::MatchArm::can_cast(node.kind()) || ast::LetExpr::can_cast(node.kind())
                })
    };
    root.descendants().any(|node| {
        let named = |item_name: Option<ast::Name>| {
            item_name.is_some_and(|item_name| spells(item_name.text()))
        };
        ast::Fn::cast(node.clone()).is_some_and(|item| named(item.name()))
            || ast::Const::cast(node.clone()).is_some_and(|item| named(item.name()))
            || ast::Static::cast(node.clone()).is_some_and(|item| named(item.name()))
            || ast::Struct::cast(node.clone()).is_some_and(|item| named(item.name()))
            || ast::IdentPat::cast(node.clone())
                .is_some_and(|pattern| named(pattern.name()) && !names_the_variant(&pattern))
            || ast::UseTree::cast(node.clone()).is_some_and(|tree| {
                if let Some(rename) = tree.rename() {
                    return rename.name().is_some_and(|rename| spells(rename.text()));
                }
                if tree.star_token().is_some() {
                    return opaque_globs && !glob_stays_within_the_file(&tree);
                }
                if tree.use_tree_list().is_some() {
                    // The nested trees are their own `UseTree` nodes; a
                    // prefix path here names the imported module, not a
                    // binding of the name.
                    return false;
                }
                tree.path().is_some_and(|path| {
                    path.segments().last().is_some_and(|segment| {
                        segment
                            .name_ref()
                            .is_some_and(|name_ref| spells(name_ref.text()))
                    })
                })
            })
    })
}

/// [`file_binds_value_name`] over a whole source file. A file that does not
/// parse cleanly may bind anything, so it answers yes.
pub(crate) fn source_binds_value_name(source: &str, name: &str) -> bool {
    parse_clean_source_file(source)
        .is_none_or(|parse| file_binds_value_name(parse.tree().syntax(), name))
}

/// Whether a source file binds `name` as a value by a declaration, pattern
/// or named import of its own. Unlike [`source_binds_value_name`], a glob
/// whose names the scan cannot see does not count: a test module's
/// `use super::sub::*;` is routine, and refusing on it withdrew real
/// credits (#7712 review).
pub(crate) fn source_declares_value_name(source: &str, name: &str) -> bool {
    parse_clean_source_file(source)
        .is_none_or(|parse| file_binds_value_name_with(parse.tree().syntax(), name, false))
}

/// Whether a glob import can only carry names this file's own scan covers:
/// its path must be exactly `self` (a module of this file) or exactly
/// `super` while the import sits inside at least one inline module, so
/// `super` names an enclosing module of this file. A file-root `super::*`
/// reaches the parent file, and any longer path may leave the file at its
/// first non-`super` segment.
fn glob_stays_within_the_file(glob: &ast::UseTree) -> bool {
    let Some(path) = glob.path() else {
        return false;
    };
    let segments: Vec<String> = path
        .segments()
        .filter_map(|segment| segment.name_ref().map(|name| name.text().to_string()))
        .collect();
    match segments.as_slice() {
        [single] if single == "self" => true,
        [single] if single == "super" => glob
            .syntax()
            .ancestors()
            .skip(1)
            .take_while(|node| !ast::SourceFile::can_cast(node.kind()))
            .any(|node| ast::Module::cast(node).is_some_and(|module| module.item_list().is_some())),
        _ => false,
    }
}

/// Duplicate function identities are ambiguous: the second insert refuses
/// both, and the identity count later drops the key entirely.
fn insert_function(
    functions: &mut BTreeMap<FunctionKey, FunctionAssertions>,
    key: FunctionKey,
    facts: FunctionAssertions,
) {
    if let std::collections::btree_map::Entry::Vacant(entry) = functions.entry(key.clone()) {
        entry.insert(facts);
    } else {
        functions.insert(
            key,
            FunctionAssertions {
                refusal: Some(AssertionContextRefusal::UnidentifiedTest),
                ..FunctionAssertions::default()
            },
        );
    }
}

/// A libtest item cannot be nested in an executable body. Module/source
/// attributes include inner attributes on ItemList, not only outer attrs.
pub(super) fn supported_item_context(item: &SyntaxNode) -> bool {
    item_context_refusal(item, None).is_none()
}

/// Targeted call syntax also needs container attributes to preserve source
/// items. The selected function's own harness attributes are outside this
/// check; its parent and the resolved module declarations supply the context.
pub(crate) fn supported_targeted_item_context(item: &SyntaxNode) -> bool {
    supported_item_context(item) && item_attributes_preserve_source_items(item, None)
}

/// Whether every attribute on `item` and its enclosing items keeps the
/// source items it gates as written. A plain `#[cfg(..)]` that
/// `default_features` settle on is active in a plain `cargo test`, so it
/// keeps them too (#14116).
fn item_attributes_preserve_source_items(
    item: &SyntaxNode,
    default_features: Option<&BTreeSet<String>>,
) -> bool {
    item_attributes_preserve_with(
        item,
        default_features,
        crate::analysis::facts::cfg_predicates::attribute_preserves_source_items,
    )
}

fn item_attributes_preserve_with(
    item: &SyntaxNode,
    default_features: Option<&BTreeSet<String>>,
    preserves: fn(&str) -> bool,
) -> bool {
    item.ancestors().all(|node| {
        node.children().filter_map(ast::Attr::cast).all(|attr| {
            preserves(&attr.syntax().text().to_string())
                || default_enabled_gate(&attr, default_features)
        })
    })
}

/// [`supported_targeted_item_context`] for the inherent-entry identity guards
/// (#19134): the declaration's own and enclosing attributes may also be the
/// builtin derives and item-preserving builtins that cannot add, remove,
/// rename or replace items (`attribute_preserves_entry_items`).
pub(crate) fn supported_entry_item_context(item: &SyntaxNode) -> bool {
    supported_item_context(item)
        && item_attributes_preserve_with(
            item,
            None,
            crate::analysis::facts::cfg_predicates::attribute_preserves_entry_items,
        )
}

/// A plain outer `#[cfg(..)]` that is provably true in a plain `cargo test`
/// of the file's package (#8780): the item it gates is compiled there.
fn default_enabled_gate(attr: &ast::Attr, default_features: Option<&BTreeSet<String>>) -> bool {
    crate::analysis::facts::test_gate_is_default_enabled(
        &attr.syntax().text().to_string(),
        default_features,
    )
}

/// Why `item` is not a plain item reachable from the file root under test
/// builds: nested in an executable body, or under a gating attribute. A
/// gate provably true under `default_features` does not refuse.
fn item_context_refusal(
    item: &SyntaxNode,
    default_features: Option<&BTreeSet<String>>,
) -> Option<AssertionContextRefusal> {
    let mut source_file = false;
    for (depth, node) in item.ancestors().enumerate() {
        if depth > 0
            && !ast::ItemList::can_cast(node.kind())
            && !ast::Module::can_cast(node.kind())
            && !ast::SourceFile::can_cast(node.kind())
        {
            return Some(AssertionContextRefusal::NestedItem);
        }
        // #11738: within a scan the node's unsettled attributes are read once.
        if let Some(attr) = scan_memo::first_refusing_attribute(&node, |attr| {
            !default_enabled_gate(attr, default_features)
        }) {
            return Some(AssertionContextRefusal::GatedItem(
                attr.syntax().text().to_string(),
            ));
        }
        source_file |= ast::SourceFile::can_cast(node.kind());
    }
    (!source_file).then_some(AssertionContextRefusal::NestedItem)
}

/// The unevaluated `cfg` gates on the `fn name` whose `fn` keyword is on
/// `line`, and on every item that encloses it, with whitespace removed (#9643).
///
/// `None` unless the function is found uniquely and every gating attribute is
/// a plain `#[cfg(..)]` whose test-build availability is unestablished: a gate
/// that is provably off, or a `cfg_attr` or unreadable one, is not a gate this
/// can compare. A function with no gate returns an empty list.
pub(crate) fn unestablished_cfg_gates_of_fn(
    source: &str,
    name: &str,
    line: usize,
) -> Option<BTreeSet<String>> {
    // Classification asks this for every refused test of a file and for the
    // owner, so one parse answers for every function of the text: a file with
    // a thousand related tests is not parsed a thousand times (#19968).
    super::run_memo::memoize(super::run_memo::Product::CfgGatesOfFn, 0, source, || {
        std::rc::Rc::new(cfg_gates_by_fn(source))
    })
    .get(name)?
    .get(&line)?
    .clone()
}

/// [`unestablished_cfg_gates_of_fn`] of every function in `source`, by name
/// and `fn` line. Two functions of one name on one line read `None`: neither
/// is found uniquely. A text that does not parse cleanly holds no function.
fn cfg_gates_by_fn(source: &str) -> BTreeMap<String, BTreeMap<usize, Option<BTreeSet<String>>>> {
    #[cfg(test)]
    CFG_GATES_OF_FN_PARSES.with(|count| count.set(count.get() + 1));
    let mut by_fn: BTreeMap<String, BTreeMap<usize, Option<BTreeSet<String>>>> = BTreeMap::new();
    let Some(parse) = parse_clean_source_file(source) else {
        return by_fn;
    };
    let lines = LineIndex::new(source);
    for function in parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
    {
        let (Some(name), Some(token)) = (function.name(), function.fn_token()) else {
            continue;
        };
        by_fn
            .entry(name.text().to_string())
            .or_default()
            .entry(lines.line(token.text_range().start()))
            .and_modify(|gates| *gates = None)
            .or_insert_with(|| unestablished_cfg_gates_around(&function));
    }
    by_fn
}

fn unestablished_cfg_gates_around(function: &ast::Fn) -> Option<BTreeSet<String>> {
    let mut gates = BTreeSet::new();
    for node in function.syntax().ancestors() {
        for attr in node.children().filter_map(ast::Attr::cast) {
            let text = attr.syntax().text().to_string();
            match attribute_test_build_availability(&text) {
                Some(true) => {}
                None if text.starts_with("#[cfg(") => {
                    gates.insert(text.chars().filter(|ch| !ch.is_whitespace()).collect());
                }
                _ => return None,
            }
        }
    }
    Some(gates)
}

#[cfg(test)]
thread_local! {
    static CFG_GATES_OF_FN_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod cfg_gates_memo_tests;

/// How the out-of-line `mod name;` declared on `line` of `source` is gated
/// (#14463): `Some(false)` when every attribute is available in test builds
/// (none, or `cfg(test)`), `Some(true)` when at least one is a `cfg` ripr
/// cannot evaluate and the rest are available, and `None` for a provably-off
/// gate, any other attribute, or a declaration not found exactly once.
/// `declaration` is the edge's `mod name;` text: the module is matched by its
/// name as well as its line, so a sibling `mod` on the same line does not
/// make the gated one ambiguous.
pub(crate) fn module_declaration_unestablished_gate(
    source: &str,
    line: usize,
    declaration: &str,
) -> Option<bool> {
    // Classification asks this once per (probe, related test, assertion), and
    // the parent is usually the same large `mod.rs`/`lib.rs` each time, so
    // every call re-parsed it and walked all descendants (#15290). The answer
    // is a pure function of the text, the line and the declaration, so a run
    // scope computes each query once. Keyed per query (not a per-file index)
    // because callers ask about one or a few declarations per parent.
    super::run_memo::memoize_with(
        super::run_memo::Product::ModuleDeclarationGate,
        line,
        declaration,
        source,
        || module_declaration_unestablished_gate_uncached(source, line, declaration),
    )
}

fn module_declaration_unestablished_gate_uncached(
    source: &str,
    line: usize,
    declaration: &str,
) -> Option<bool> {
    #[cfg(test)]
    MODULE_GATE_PARSES.with(|count| count.set(count.get() + 1));
    let name = declaration
        .strip_prefix("mod ")
        .and_then(|rest| rest.strip_suffix(';'))?;
    let parse = parse_clean_source_file(source)?;
    let lines = LineIndex::new(source);
    let mut found = parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::Module::cast)
        .filter(|module| {
            module.item_list().is_none()
                && module
                    .name()
                    .is_some_and(|module_name| module_name.text() == name)
                && module
                    .mod_token()
                    .is_some_and(|token| lines.line(token.text_range().start()) == line)
        });
    let (Some(module), None) = (found.next(), found.next()) else {
        return None;
    };
    let mut gated = false;
    for attr in module.attrs() {
        let text = attr.syntax().text().to_string();
        match attribute_test_build_availability(&text) {
            Some(true) => {}
            Some(false) => return None,
            None if attribute_carries_unestablished_cfg_gate(&text) == Some(true) => gated = true,
            None => return None,
        }
    }
    Some(gated)
}

#[cfg(test)]
thread_local! {
    static MODULE_GATE_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod module_gate_memo_tests;

/// Attributes a pinned test may carry: `#[test]` itself, and the
/// `serial_test` locks, which run the unchanged body while holding a mutex or
/// file lock. Lock arguments are admitted only as bare key names
/// (`#[serial(env, db)]`): `inner_attrs = [..]` hands the body to other
/// attribute macros and `crate = ..` swaps the runtime that runs it, so any
/// other argument refuses. Every other attribute (`ignore`, `should_panic`,
/// an async runtime or a parameterizing macro) may skip, invert or rewrite
/// the body, so it keeps the test out of the pin; attributes that only annotate
/// the test (`is_inert_attribute_path`) are admitted.
fn runs_body_unchanged(attr: &ast::Attr, test: &SyntaxNode) -> bool {
    if attr.simple_name().as_deref() == Some("test") {
        let Some(module) = test.parent() else {
            return false;
        };
        return builtin_test_attribute_holds(&module)
            || imported_test::imported_test_path(&module).is_some()
                && (tokio_test_runs_body(attr, test)
                    || argument_free_async_test_runs_body(attr, test)
                    || test_log_test_runs_body(attr, test));
    }
    if attr.excl_token().is_some() {
        return false;
    }
    // `#[cfg_attr(all(), test)]` is the built-in `#[test]` in a test build.
    if attribute_introduces_only_test(&attr.syntax().text().to_string()) {
        return test
            .parent()
            .is_some_and(|module| builtin_test_attribute_holds(&module));
    }
    if is_inert_cfg_in_a_test_build(attr) {
        return true;
    }
    let Some(path) = attr.path() else {
        return false;
    };
    let path = path.syntax().text().to_string().replace(' ', "");
    let Some(module) = test.parent() else {
        return false;
    };
    if is_inert_attribute_path(&path) {
        return builtin_attribute_holds(&path, &module);
    }
    if is_tokio_test_path(&path) {
        return tokio_test_runs_body(attr, test);
    }
    if argument_free_async_test_crate(&path).is_some() {
        return argument_free_async_test_runs_body(attr, test);
    }
    if is_test_log_test_path(&path) {
        return test_log_test_runs_body(attr, test);
    }
    if is_traced_test_attribute(&path, &module) {
        return matches!(attr.meta(), Some(ast::Meta::PathMeta(_)))
            && extern_crate_path_holds(&module, "tracing_test");
    }
    if let Some(kind) = rstest_attribute(&path, &module) {
        return rstest_runs_body(attr, kind, test, &module);
    }
    if is_test_case_path(&path, &module) {
        return test_case_runs_body(attr, test, &module);
    }
    let admitted = if path.contains("::") {
        serial_test_lock_leaf(&path).is_some() && serial_test_path_is_the_crate(&module)
    } else {
        bare_lock_bound_in_module(&path, &module) && serial_test_path_is_the_crate(&module)
    };
    admitted && lock_arguments_are_bare_keys(attr)
}

/// Built-in and tool attributes that annotate a test without changing whether
/// or how its body runs: lint levels, documentation, formatter and linter
/// directives, and inlining or diagnostics hints. `#[test]
/// #[rustfmt::skip]` and `#[allow(clippy::eq_op)] #[test]` run the unchanged
/// body, so they do not keep a pinned assertion out of the owner pin.
/// `cfg`, `cfg_attr`, `ignore` and `should_panic` are not here: they are read
/// by the shared availability evaluator and the outcome-settling check.
fn is_inert_attribute_path(path: &str) -> bool {
    matches!(
        path,
        "allow"
            | "warn"
            | "deny"
            | "forbid"
            | "expect"
            | "doc"
            | "inline"
            | "cold"
            | "must_use"
            | "deprecated"
            | "track_caller"
    ) || path.starts_with("rustfmt::")
        || path.starts_with("clippy::")
}

/// Whether the built-in attribute `path` names, in `module`, is the language's
/// own. A tool attribute (`rustfmt::skip`, `clippy::..`) lives in the tool
/// prelude and cannot be rebound by an import; a bare built-in name can be, by
/// a `use` or `extern crate .. as`, exactly as `test` can.
fn builtin_attribute_holds(path: &str, module: &SyntaxNode) -> bool {
    path.contains("::") || builtin_name_holds(path, module)
}

/// Whether a bare `#[test]` in `module` is libtest's built-in attribute. An
/// import that binds the name `test` (`use skipper::serial as test`) makes it
/// another attribute macro that may replace the body, in this module or, by
/// `use super::*`, in an enclosing module of this file. A glob of another
/// crate is refused by the macro-binding authority, and one of the
/// workspace's own modules is not seen into.
fn builtin_test_attribute_holds(module: &SyntaxNode) -> bool {
    builtin_name_holds("test", module)
}

/// Whether no import in `module` (or an enclosing module of this file reached
/// by `use super::*`) rebinds the built-in attribute name `name`. Memoized
/// within an owner-pin scan (#11738).
fn builtin_name_holds(name: &str, module: &SyntaxNode) -> bool {
    scan_memo::builtin_name_holds(name, module)
}

/// [`builtin_name_holds`] computed directly.
fn builtin_name_holds_uncached(name: &str, module: &SyntaxNode) -> bool {
    !extern_crate_binds_name(module, name)
        && host_compiled_use_leaves(module)
            .iter()
            .all(|leaf| match &leaf.binding {
                UseBinding::Name(binding) => unraw(binding) != name,
                UseBinding::Glob => {
                    let Some(levels) = super_glob_levels(leaf) else {
                        return true;
                    };
                    let mut parent = Some(module.clone());
                    for _ in 0..levels {
                        parent = parent.and_then(|items| enclosing_module_items(&items));
                    }
                    parent.is_none_or(|parent| builtin_name_holds(name, &parent))
                }
            })
}

/// [`module_use_leaves`] without the imports a native host build does not
/// compile (#17829): in a scan of a test target that a plain `cargo test`
/// builds for the host, `#[cfg(target_family = "wasm")] use
/// wasm_bindgen_test::wasm_bindgen_test as test;` binds nothing. Outside
/// such a scan every import counts.
fn host_compiled_use_leaves(module: &SyntaxNode) -> Vec<UseLeaf> {
    if !scan_memo::native_host_build() {
        return module_use_leaves(module);
    }
    let mut leaves = Vec::new();
    for item in module.children().filter_map(ast::Use::cast) {
        if super::native_host_items::compiled_out_on_native_host(item.syntax()) {
            continue;
        }
        if let Some(tree) = item.use_tree() {
            flatten_use_tree(&tree, &[], &mut leaves);
        }
    }
    leaves
}

/// Whether a direct `extern crate .. as test;` of `module` rebinds `test`.
fn extern_crate_binds_name(module: &SyntaxNode, name: &str) -> bool {
    module
        .children()
        .filter_map(ast::ExternCrate::cast)
        .any(|item| {
            item.rename()
                .and_then(|rename| rename.name())
                .is_some_and(|renamed| unraw(renamed.text()) == name)
        })
}

/// How many modules up a `super::*` / `super::super::*` glob reaches.
fn super_glob_levels(leaf: &UseLeaf) -> Option<usize> {
    (!leaf.path.is_empty() && leaf.path.iter().all(|segment| segment == "super"))
        .then_some(leaf.path.len())
}

/// The item list or source file around the module whose items are `module`,
/// when this file holds it.
fn enclosing_module_items(module: &SyntaxNode) -> Option<SyntaxNode> {
    module
        .parent()
        .filter(|owner| ast::Module::can_cast(owner.kind()))
        .and_then(|owner| owner.parent())
}

/// Scope-blind: whether any `use` or `extern crate` of the file binds
/// `test`.
fn file_binds_test_name(file: &SyntaxNode) -> bool {
    file.descendants().any(|item| {
        if let Some(extern_crate) = ast::ExternCrate::cast(item.clone()) {
            return extern_crate
                .rename()
                .and_then(|rename| rename.name())
                .is_some_and(|name| unraw(name.text()) == "test");
        }
        let Some(tree) = ast::Use::cast(item).and_then(|import| import.use_tree()) else {
            return false;
        };
        let mut leaves = Vec::new();
        flatten_use_tree(&tree, &[], &mut leaves);
        leaves.iter().any(
            |leaf| matches!(&leaf.binding, UseBinding::Name(binding) if unraw(binding) == "test"),
        )
    })
}

/// `tokio::test`, rooted or not. Only the crate-qualified path: a bare
/// `#[test]` on an `async fn` binds whatever `test` the module imports.
fn is_tokio_test_path(path: &str) -> bool {
    path.strip_prefix("::").unwrap_or(path) == "tokio::test"
}

/// Whether `attr` is `#[tokio::test]` on `test` and runs the async body to
/// completion on a fresh runtime, failing the test when the body panics,
/// as libtest does for a plain `#[test]` body. `tokio` must be the crate in
/// the test's module (the serial_test check, for `tokio`). Arguments are
/// admitted only as `flavor`, `worker_threads` and `start_paused`, which
/// pick the runtime and its clock: `crate = ..` swaps the macro's runtime
/// path and `unhandled_panic = ..` changes what a panic does, so any other
/// argument refuses. A sync `fn` under it does not compile, so it refuses.
fn tokio_test_runs_body(attr: &ast::Attr, test: &SyntaxNode) -> bool {
    if attr.excl_token().is_some() {
        return false;
    }
    if ast::Fn::cast(test.clone()).is_none_or(|function| function.async_token().is_none()) {
        return false;
    }
    let Some(module) = test.parent() else {
        return false;
    };
    if !imported_test::attribute_path(attr, &module).is_some_and(|path| is_tokio_test_path(&path)) {
        return false;
    }
    extern_crate_path_holds(&module, "tokio") && tokio_test_arguments_pick_runtime(attr)
}

/// No argument list, or `key = literal` pairs whose keys only pick the
/// runtime flavor, its worker count or a paused clock.
fn tokio_test_arguments_pick_runtime(attr: &ast::Attr) -> bool {
    let tree = match attr.meta() {
        Some(ast::Meta::PathMeta(_)) => return true,
        Some(ast::Meta::TokenTreeMeta(meta)) => match meta.token_tree() {
            Some(tree) => tree,
            None => return false,
        },
        _ => return false,
    };
    let tokens: Vec<_> = tree
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    let Some((first, rest)) = tokens.split_first() else {
        return false;
    };
    let Some((last, inner)) = rest.split_last() else {
        return false;
    };
    if first.text() != "(" || last.text() != ")" {
        return false;
    }
    inner
        .split(|token| token.text() == ",")
        .all(|pair| match pair {
            [] => true,
            [key, eq, value] => {
                matches!(key.text(), "flavor" | "worker_threads" | "start_paused")
                    && eq.text() == "="
                    && (value.kind().is_literal() || matches!(value.text(), "true" | "false"))
            }
            _ => false,
        })
}

/// Async test attributes that take the body of an `async fn` and run it to
/// completion on their own runtime, failing the test when the body panics:
/// `(crate, path)`. `#[async_std::test]` blocks on the async_std runtime;
/// `#[actix_rt::test]` and `#[actix_web::test]` expand to a `#[test]` that
/// blocks on an Actix `System` (#14073). Each is admitted only without
/// arguments (see [`argument_free_async_test_runs_body`]).
const ARGUMENT_FREE_ASYNC_TESTS: &[(&str, &str)] = &[
    ("async_std", "async_std::test"),
    ("actix_rt", "actix_rt::test"),
    ("actix_web", "actix_web::test"),
];

/// The crate of an [`ARGUMENT_FREE_ASYNC_TESTS`] path, rooted or not. Only the
/// exact crate-qualified path: same shadowing rule as `tokio::test`, so
/// `actix_web::rt::test` and `actix_rt::test_helper` name nothing here.
fn argument_free_async_test_crate(path: &str) -> Option<&'static str> {
    let unrooted = path.strip_prefix("::").unwrap_or(path);
    ARGUMENT_FREE_ASYNC_TESTS
        .iter()
        .find(|(_, test_path)| *test_path == unrooted)
        .map(|(krate, _)| *krate)
}

/// Whether `attr` is an [`ARGUMENT_FREE_ASYNC_TESTS`] attribute on an
/// `async fn` and runs the body to completion on that crate's runtime. The
/// crate must be the crate in the test's module under the same rule as
/// `tokio`. Only a bare attribute or empty `()` is admitted; any other
/// argument refuses (`#[actix_rt::test(system = "..")]` swaps the runtime
/// that runs the body).
fn argument_free_async_test_runs_body(attr: &ast::Attr, test: &SyntaxNode) -> bool {
    if attr.excl_token().is_some() {
        return false;
    }
    if ast::Fn::cast(test.clone()).is_none_or(|function| function.async_token().is_none()) {
        return false;
    }
    let Some(module) = test.parent() else {
        return false;
    };
    let Some(krate) = imported_test::attribute_path(attr, &module)
        .and_then(|path| argument_free_async_test_crate(&path))
    else {
        return false;
    };
    extern_crate_path_holds(&module, krate) && async_test_has_no_arguments(attr)
}

fn async_test_has_no_arguments(attr: &ast::Attr) -> bool {
    match attr.meta() {
        Some(ast::Meta::PathMeta(_)) => true,
        Some(ast::Meta::TokenTreeMeta(meta)) => match meta.token_tree() {
            Some(tree) => {
                let tokens: Vec<_> = tree
                    .syntax()
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .filter(|token| !token.kind().is_trivia())
                    .collect();
                matches!(tokens.as_slice(), [open, close] if open.text() == "(" && close.text() == ")")
            }
            None => false,
        },
        _ => false,
    }
}

/// Whether `path` names `tracing_test::traced_test` in `module`: the
/// crate-qualified path (rooted or not), or the bare name `traced_test`
/// bound by exactly one explicit, unrenamed `use tracing_test::traced_test`
/// that is a direct item of the module. The macro keeps the test's other
/// attributes and signature, and runs the unchanged body after installing a
/// capturing subscriber and entering a span, so an assertion in the body
/// still fails the test. It takes no arguments; the caller refuses any, and
/// still checks that `tracing_test` is the crate.
fn is_traced_test_attribute(path: &str, module: &SyntaxNode) -> bool {
    if path.contains("::") {
        return path.strip_prefix("::").unwrap_or(path) == "tracing_test::traced_test";
    }
    if path != "traced_test" {
        return false;
    }
    let mut bound = false;
    for leaf in module_use_leaves(module) {
        let UseBinding::Name(binding) = &leaf.binding else {
            continue;
        };
        if unraw(binding) != "traced_test" {
            continue;
        }
        let is_macro =
            leaf.path.len() == 2 && leaf.path[0] == "tracing_test" && leaf.path[1] == "traced_test";
        if !is_macro || bound {
            return false;
        }
        bound = true;
    }
    bound
}

fn is_test_log_test_path(path: &str) -> bool {
    path.strip_prefix("::").unwrap_or(path) == "test_log::test"
}

/// Whether `attr` is `#[test_log::test]` on `test` and runs the body
/// unchanged. The macro re-emits the function under an inner test
/// attribute with a logging initializer placed before the unchanged body:
/// libtest's `#[test]` when it takes no argument, or the attribute it is
/// given. Admitted only as the bare attribute (or empty `()`) on a sync
/// `fn`, and as exactly `#[test_log::test(tokio::test)]` on an `async fn`
/// with `tokio` the crate in the test's module. Any other inner attribute,
/// and an inner attribute with arguments, refuses; so does a
/// `#[test_log(..)]` configuration attribute beside it, which this check
/// never admits. `test_log` must be the crate in the test's module under
/// the same rule as `tokio`.
fn test_log_test_runs_body(attr: &ast::Attr, test: &SyntaxNode) -> bool {
    if attr.excl_token().is_some() {
        return false;
    }
    let Some(function) = ast::Fn::cast(test.clone()) else {
        return false;
    };
    let Some(module) = test.parent() else {
        return false;
    };
    if !imported_test::attribute_path(attr, &module)
        .is_some_and(|path| is_test_log_test_path(&path))
    {
        return false;
    }
    if !extern_crate_path_holds(&module, "test_log") {
        return false;
    }
    let is_async = function.async_token().is_some();
    if async_test_has_no_arguments(attr) {
        return !is_async;
    }
    is_async && test_log_inner_is_bare_tokio_test(attr) && extern_crate_path_holds(&module, "tokio")
}

/// Whether the argument list of a `#[test_log::test(..)]` is exactly the
/// path `tokio::test` (rooted or not), with no arguments of its own.
fn test_log_inner_is_bare_tokio_test(attr: &ast::Attr) -> bool {
    let Some(ast::Meta::TokenTreeMeta(meta)) = attr.meta() else {
        return false;
    };
    let Some(tree) = meta.token_tree() else {
        return false;
    };
    let tokens: Vec<String> = tree
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .map(|token| token.text().to_string())
        .collect();
    let texts: Vec<&str> = tokens.iter().map(String::as_str).collect();
    // The lexer may hand `::` over as one token or as two `:` tokens.
    let joined = texts.concat();
    matches!(texts.first(), Some(&"("))
        && matches!(texts.last(), Some(&")"))
        && texts
            .iter()
            .all(|text| matches!(*text, "(" | ")" | "::" | ":" | "tokio" | "test"))
        && matches!(joined.as_str(), "(tokio::test)" | "(::tokio::test)")
}

/// An rstest attribute on a test function.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RstestAttribute {
    /// `#[rstest]`, which expands the function into one test per case row.
    Rstest,
    /// `#[case(..)]` or `#[case::name(..)]`: one case row, inert on its own
    /// and consumed by an `#[rstest]` above it.
    Case,
}

/// Which rstest attribute `path` names in `module`: `rstest::rstest`
/// (rooted or not), a bare `rstest` bound to it by an explicit unrenamed
/// `use`, or a case row. A rename (`use rstest::rstest as table`) is not
/// discovered as a test, so it is not admitted here either. The caller
/// still checks that `rstest` is the crate.
fn rstest_attribute(path: &str, module: &SyntaxNode) -> Option<RstestAttribute> {
    if path.strip_prefix("::").unwrap_or(path) == "rstest::rstest"
        || (path == "rstest" && rstest_leaf_bound(path, module) == Some("rstest"))
    {
        return Some(RstestAttribute::Rstest);
    }
    let row = match path.split_once("::") {
        None => path == "case",
        Some(("case", name)) => is_identifier(name),
        _ => false,
    };
    // A `use` binding `case` makes the name another attribute macro.
    let rebound = || {
        module_use_leaves(module).iter().any(
            |leaf| matches!(&leaf.binding, UseBinding::Name(binding) if unraw(binding) == "case"),
        )
    };
    (row && !rebound()).then_some(RstestAttribute::Case)
}

/// Whether `attr` is an rstest attribute that expands to items named after
/// the function it decorates and to nothing else: `#[rstest]`,
/// `#[fixture]`, or a case row on a function whose `#[rstest]` above it
/// consumes the row. A bare `#[case]` anywhere else is an unknown attribute
/// macro and may emit anything.
fn rstest_attribute_trusted(attr: &ast::Attr, module: &SyntaxNode) -> bool {
    let Some(path) = attr.path() else {
        return false;
    };
    let path = path.syntax().text().to_string().replace(' ', "");
    match rstest_attribute(&path, module) {
        Some(RstestAttribute::Rstest) => true,
        Some(RstestAttribute::Case) => {
            attr.syntax()
                .parent()
                .and_then(ast::Fn::cast)
                .is_some_and(|function| {
                    function.attrs().any(|other| {
                        other.syntax().text_range().start() < attr.syntax().text_range().start()
                            && other.path().is_some_and(|other_path| {
                                rstest_attribute(
                                    &other_path.syntax().text().to_string().replace(' ', ""),
                                    module,
                                ) == Some(RstestAttribute::Rstest)
                            })
                    })
                })
        }
        None => {
            path.strip_prefix("::").unwrap_or(&path) == "rstest::fixture"
                || (path == "fixture" && rstest_leaf_bound(&path, module) == Some("fixture"))
        }
    }
}

/// The rstest attribute macro (`rstest` or `fixture`) that a bare name is
/// bound to in `module` by exactly one explicit `use rstest::<macro>`
/// (renames included); globs and any second binding of the name refuse.
fn rstest_leaf_bound(name: &str, module: &SyntaxNode) -> Option<&'static str> {
    let name = unraw(name);
    let mut bound = None;
    for leaf in module_use_leaves(module) {
        let UseBinding::Name(binding) = &leaf.binding else {
            continue;
        };
        if unraw(binding) != name {
            continue;
        }
        let target = match leaf.path.as_slice() {
            [krate, target] if krate == "rstest" && target == "rstest" => "rstest",
            [krate, target] if krate == "rstest" && target == "fixture" => "fixture",
            _ => return None,
        };
        if bound.is_some() {
            return None;
        }
        bound = Some(target);
    }
    bound
}

/// Whether `path` names the `test_case` crate's attribute in `module`:
/// `test_case::test_case` (rooted or not), or a bare `test_case` bound to it
/// by exactly one explicit unrenamed `use test_case::test_case`. A rename is
/// not discovered as a test, so it is not admitted here either; the caller
/// still checks that `test_case` in that path is the crate.
fn is_test_case_path(path: &str, module: &SyntaxNode) -> bool {
    path.strip_prefix("::").unwrap_or(path) == "test_case::test_case"
        || (path == "test_case" && test_case_leaf_bound(module))
}

/// Whether the bare name `test_case` is bound in `module` by exactly one
/// explicit `use test_case::test_case`; globs and any second binding of the
/// name refuse (compare [`rstest_leaf_bound`]).
fn test_case_leaf_bound(module: &SyntaxNode) -> bool {
    let mut bound = false;
    for leaf in module_use_leaves(module) {
        let UseBinding::Name(binding) = &leaf.binding else {
            continue;
        };
        if unraw(binding) != "test_case" {
            continue;
        }
        if bound || leaf.path != ["test_case", "test_case"] {
            return false;
        }
        bound = true;
    }
    bound
}

/// Whether a `test_case` attribute on `test` leaves each generated test
/// running the body unchanged with literal row values. `test_case` turns
/// `#[test_case(3, 6)] fn t(n: u64, expected: u64)` into one `#[test]` per
/// row that calls the function with the row's values. Admitted only when
/// `test_case` is the crate in the test's module, every parameter is a plain
/// immutable binding, and every row holds exactly one scalar literal per
/// parameter. The `=> literal` form (RIPR-SPEC-0231 rule 9, a generated
/// comparison the fact producer reads as `assert_eq!`) is admitted when the
/// body is one returned expression. A trailing `; "name"` only names the
/// generated test and is admitted unless the name could mark it ignored;
/// `matches`/`with` forms, other `=>` shapes, string or computed values
/// (which could call the owner) all refuse.
fn test_case_runs_body(attr: &ast::Attr, test: &SyntaxNode, module: &SyntaxNode) -> bool {
    if attr.excl_token().is_some() {
        return false;
    }
    let Some(function) = ast::Fn::cast(test.clone()) else {
        return false;
    };
    // RIPR-SPEC-0231 harness-compared return: the one `=> literal` row whose
    // generated comparison the fact producer reads as `assert_eq!`.
    let arrow = crate::analysis::extract::arrow_row_is_read(
        &function
            .attrs()
            .map(|attr| attr.syntax().text().to_string())
            .collect::<Vec<_>>(),
        &attr.syntax().text().to_string(),
        &function,
    );
    extern_crate_path_holds(module, "test_case")
        && test_case_parameters(&function)
            .is_some_and(|parameters| case_row_literals(attr, arrow) == Some(parameters))
}

/// The number of parameters of a `#[test_case]` function when every one is a
/// plain immutable `ident: Type` binding without attributes; `None`
/// otherwise. Unlike rstest there are no fixtures: every parameter is filled
/// from the row, and a `mut` one could be reassigned in the body where no
/// binding scan sees it.
fn test_case_parameters(function: &ast::Fn) -> Option<usize> {
    if function.generic_param_list().is_some() || function.where_clause().is_some() {
        return None;
    }
    let list = function.param_list()?;
    if list.self_param().is_some() {
        return None;
    }
    let mut count = 0;
    for param in list.params() {
        let ast::Pat::IdentPat(pat) = param.pat()? else {
            return None;
        };
        if pat.ref_token().is_some()
            || pat.mut_token().is_some()
            || pat.pat().is_some()
            || matches!(param.ty(), Some(ast::Type::ImplTraitType(_)))
            || param.attrs().next().is_some()
        {
            return None;
        }
        count += 1;
    }
    Some(count)
}

/// Whether `attr` is the `test_case` crate's attribute, which emits a module
/// named after the function it decorates and nothing else.
fn test_case_attribute_trusted(attr: &ast::Attr, module: &SyntaxNode) -> bool {
    attr.path().is_some_and(|path| {
        is_test_case_path(&path.syntax().text().to_string().replace(' ', ""), module)
    })
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && chars.all(|ch| crate::analysis::is_name_letter(ch) || ch == '_')
}

/// Whether an rstest attribute on `test` leaves each generated test running
/// the body unchanged with literal case values. rstest turns
/// `#[rstest] #[case(2, 4)] fn t(#[case] input: u32, #[case] expected: u32)`
/// into one `#[test]` per row that binds the row's values to the parameters
/// and runs the body. Admitted only when `rstest` is the crate in the test's
/// module, `#[rstest]` takes no arguments and appears once, every parameter
/// is a plain binding marked `#[case]` or an unmarked fixture, and every row
/// follows `#[rstest]` and holds one scalar literal per `#[case]` parameter.
/// A string literal is also admitted for a `#[case]` parameter typed `&str`:
/// rstest's magic conversion hands it over unchanged there (its `ViaIdent`
/// impl), while for any other type it runs that type's `FromStr`.
/// `#[values]` matrices, `#[future]`, other parameter attributes, timeouts
/// and computed case values (which could call the owner) refuse.
fn rstest_runs_body(
    attr: &ast::Attr,
    kind: RstestAttribute,
    test: &SyntaxNode,
    module: &SyntaxNode,
) -> bool {
    if attr.excl_token().is_some() {
        return false;
    }
    let Some(function) = ast::Fn::cast(test.clone()) else {
        return false;
    };
    if !extern_crate_path_holds(module, "rstest") {
        return false;
    }
    let kinds: Vec<(TextSize, RstestAttribute)> = function
        .attrs()
        .filter_map(|attr| {
            let path = attr.path()?.syntax().text().to_string().replace(' ', "");
            Some((
                attr.syntax().text_range().start(),
                rstest_attribute(&path, module)?,
            ))
        })
        .collect();
    let rstest_at: Vec<TextSize> = kinds
        .iter()
        .filter(|(_, kind)| *kind == RstestAttribute::Rstest)
        .map(|(at, _)| *at)
        .collect();
    let [rstest_at] = rstest_at.as_slice() else {
        return false;
    };
    let Some(parameters) = case_parameters(&function) else {
        return false;
    };
    match kind {
        RstestAttribute::Rstest => {
            matches!(attr.meta(), Some(ast::Meta::PathMeta(_)))
                && (parameters.is_empty()
                    || kinds.iter().any(|(_, kind)| *kind == RstestAttribute::Case))
        }
        RstestAttribute::Case => {
            attr.syntax().text_range().start() > *rstest_at
                && case_row_values(attr, false).is_some_and(|values| {
                    values.len() == parameters.len()
                        && values
                            .iter()
                            .zip(&parameters)
                            .all(|(value, takes_str)| *value == CaseValue::Scalar || *takes_str)
                })
        }
    }
}

/// One entry per `#[case]` parameter, `true` when its type is `&str`, when
/// every parameter is a plain `ident: Type` binding that is either marked by exactly one `#[case]`
/// attribute or carries no attribute at all; `None` otherwise. #6578: an
/// unmarked parameter is a fixture, which rstest fills by calling the
/// same-named `#[fixture]` function once before the body runs (a missing
/// fixture does not compile). Any other parameter attribute (`#[values]`,
/// `#[from]`, `#[with]`, `#[future]`, `#[files]`, `#[by_ref]`) changes how
/// often or with what the body runs, so it refuses, as does a generic test.
fn case_parameters(function: &ast::Fn) -> Option<Vec<bool>> {
    // A generic test lets rstest infer a type parameter from a fixture, so
    // a parameter annotation may name a type parameter, not a type.
    if function.generic_param_list().is_some() || function.where_clause().is_some() {
        return None;
    }
    let list = function.param_list()?;
    if list.self_param().is_some() {
        return None;
    }
    let mut cases = Vec::new();
    for param in list.params() {
        let ast::Pat::IdentPat(pat) = param.pat()? else {
            return None;
        };
        if pat.ref_token().is_some() || pat.pat().is_some() {
            return None;
        }
        // An `impl Trait` parameter is an anonymous type parameter, which
        // rstest may infer from a fixture as it does a named one.
        if matches!(param.ty(), Some(ast::Type::ImplTraitType(_))) {
            return None;
        }
        let attrs: Vec<_> = param.attrs().collect();
        match attrs.as_slice() {
            [] => {}
            // A `mut` case value may be reassigned in the body
            // (`expected = want;`), which no binding scan sees, so a case
            // row's literal reaches the assertion only through an immutable
            // parameter (#6578 review).
            [case]
                if case.excl_token().is_none()
                    && pat.mut_token().is_none()
                    && matches!(case.meta(), Some(ast::Meta::PathMeta(_)))
                    && case.simple_name().as_deref() == Some("case") =>
            {
                cases.push(param.ty().as_ref().is_some_and(is_shared_str_ref));
            }
            _ => return None,
        }
    }
    Some(cases)
}

/// Whether `ty` is `&str` or `&'a str`: the one type rstest passes a string
/// case literal to without calling `FromStr`.
fn is_shared_str_ref(ty: &ast::Type) -> bool {
    let ast::Type::RefType(reference) = ty else {
        return false;
    };
    reference.mut_token().is_none()
        && matches!(reference.ty(), Some(ast::Type::PathType(path)) if path.syntax().text() == "str")
}

/// A literal value in a case row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaseValue {
    /// A non-string literal, `-literal`, `true` or `false`.
    Scalar,
    /// A plain (or raw) string literal.
    Str,
}

/// The number of values in a case row when each is a non-string literal,
/// `-literal`, `true` or `false`; `None` for anything else.
fn case_row_literals(attr: &ast::Attr, arrow: bool) -> Option<usize> {
    let values = case_row_values(attr, arrow)?;
    values
        .iter()
        .all(|value| *value == CaseValue::Scalar)
        .then_some(values.len())
}

/// The values of a case row when each is a non-string literal, `-literal`,
/// `true`, `false` or a plain string literal; `None` for anything else.
fn case_row_values(attr: &ast::Attr, arrow: bool) -> Option<Vec<CaseValue>> {
    let Some(ast::Meta::TokenTreeMeta(meta)) = attr.meta() else {
        return None;
    };
    let tokens: Vec<_> = meta
        .token_tree()?
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    let (first, rest) = tokens.split_first()?;
    let (last, inner) = rest.split_last()?;
    if first.text() != "(" || last.text() != ")" {
        return None;
    }
    // An admitted `=> literal` row (validated by `arrow_row_is_read`) is read
    // up to its arrow; any other arrow form stays unread.
    // The token tree may spell the arrow as one token or as `=` `>`.
    let arrow_at = inner.iter().enumerate().position(|(at, token)| {
        token.text() == "=>"
            || (token.text() == "=" && inner.get(at + 1).is_some_and(|next| next.text() == ">"))
    });
    let inner = match arrow_at {
        Some(at) if arrow => &inner[..at],
        Some(_) => return None,
        None => inner,
    };
    // A `; "name"` suffix only names the generated test. A name holding
    // `ignore` or `inconclusive` could mark it ignored, so it refuses, as
    // does any other suffix shape.
    let inner = match inner.iter().position(|token| token.text() == ";") {
        Some(at) => {
            let [name] = &inner[at + 1..] else {
                return None;
            };
            let text = name.text();
            if name.kind() != ra_ap_syntax::SyntaxKind::STRING
                || text.contains("ignore")
                || text.contains("inconclusive")
            {
                return None;
            }
            &inner[..at]
        }
        None => inner,
    };
    let mut values = Vec::new();
    for value in inner.split(|token| token.text() == ",") {
        // A string literal reaches a non-`&str` parameter through `FromStr`,
        // which runs user code that may call the owner, so the caller admits
        // a `Str` value only where the parameter takes it unchanged.
        let scalar = |token: &ra_ap_syntax::SyntaxToken| {
            token.kind().is_literal()
                && !matches!(
                    token.kind(),
                    ra_ap_syntax::SyntaxKind::STRING
                        | ra_ap_syntax::SyntaxKind::BYTE_STRING
                        | ra_ap_syntax::SyntaxKind::C_STRING
                )
        };
        let literal = match value {
            [token] if scalar(token) || matches!(token.text(), "true" | "false") => {
                CaseValue::Scalar
            }
            [token] if token.kind() == ra_ap_syntax::SyntaxKind::STRING => CaseValue::Str,
            [minus, token] if minus.text() == "-" && scalar(token) => CaseValue::Scalar,
            _ => return None,
        };
        values.push(literal);
    }
    Some(values)
}

const SERIAL_TEST_LOCKS: &[&str] = &["serial", "parallel", "file_serial", "file_parallel"];

/// The lock of a crate-qualified `serial_test::<lock>` attribute path,
/// rooted (`::serial_test::serial`) or not. A rooted path still names the
/// same crate, so it earns the same admission as the unrooted one.
fn serial_test_lock_leaf(path: &str) -> Option<&str> {
    let path = path.strip_prefix("::").unwrap_or(path);
    match path.split_once("::") {
        Some(("serial_test", leaf)) if SERIAL_TEST_LOCKS.contains(&leaf) => Some(leaf),
        _ => None,
    }
}

/// Whether a bare lock attribute `name` resolves to a serial_test lock in the
/// test's own module (`module` is its item list or source file). Only an
/// explicit `use serial_test::<lock>` (optionally renamed) that is a direct
/// item of that module counts: an explicit import shadows globs and the
/// `#[macro_use]` prelude, and a second explicit binding of the name there
/// would not compile, so another one refuses. Imports in function bodies,
/// sibling modules or macro token trees bind nothing for this attribute. The
/// caller still checks that `serial_test` in that path is the crate.
fn bare_lock_bound_in_module(name: &str, module: &SyntaxNode) -> bool {
    let name = unraw(name);
    let mut bound = false;
    for leaf in module_use_leaves(module) {
        let UseBinding::Name(binding) = &leaf.binding else {
            continue;
        };
        if unraw(binding) != name {
            continue;
        }
        let is_lock = leaf.path.len() == 2
            && leaf.path[0] == "serial_test"
            && SERIAL_TEST_LOCKS.contains(&leaf.path[1].as_str());
        if !is_lock || bound {
            return false;
        }
        bound = true;
    }
    bound
}

/// Whether `serial_test::..` in the test's module resolves to the extern
/// crate: the module binds no item named `serial_test` (`mod`, `use .. as`,
/// `extern crate .. as`), has no item-position macro call or other
/// attribute or derive macro on a direct item that could emit one, and
/// imports no glob except `super::*` into an enclosing module of this file
/// that satisfies the same rule. Any other glob may bring a `serial_test`
/// that shadows the extern prelude, so it refuses.
fn serial_test_path_is_the_crate(module: &SyntaxNode) -> bool {
    extern_crate_path_holds(module, "serial_test")
}

/// [`serial_test_path_is_the_crate`] for any extern crate name `krate`.
///
/// A `#[serial]` lock and `#[tokio::test]` in one module each name the other
/// crate's attribute, so the check runs jointly: every trusted crate whose
/// attribute appears there must hold under the same rule. Neither can then
/// be shadowed, and neither real crate's attribute emits an item.
fn extern_crate_path_holds(module: &SyntaxNode, krate: &str) -> bool {
    if let Some(known) = ExternCrateScan::known(module, krate) {
        return known;
    }
    let holds = extern_crate_path_holds_uncached(module, krate);
    ExternCrateScan::record(module, krate, holds);
    holds
}

/// One file scan's [`extern_crate_path_holds`] answers. The answer reads
/// only the module's own subtree and its enclosing modules, so within one
/// tree it is a function of (module node, crate name). Every `async` test
/// and every attribute of every test in a module asked it again, and each
/// ask walks all of the module's items, attributes and imports: 7.7% of a
/// `check` run's allocations on this repository (#13703).
///
/// The memo lives only while the outermost [`ExternCrateScan`] guard on this
/// thread does, so no tree outlives its scan. Each entry holds its module
/// node, which keeps that tree's allocation alive: a node of a later tree
/// can never compare equal to a stale entry through a reused address.
struct ExternCrateScan {
    outermost: bool,
}

#[derive(Default)]
struct ExternCrateAnswers {
    /// The crates the workspace settled before the scan (#23036).
    settled: Vec<&'static str>,
    known: Vec<(SyntaxNode, String, bool)>,
}

thread_local! {
    static EXTERN_CRATE_ANSWERS: std::cell::RefCell<Option<ExternCrateAnswers>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    static EXTERN_CRATE_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl ExternCrateScan {
    fn enter(settled: &[&'static str]) -> Self {
        EXTERN_CRATE_ANSWERS.with(|answers| {
            let mut answers = answers.borrow_mut();
            let outermost = answers.is_none();
            if outermost {
                *answers = Some(ExternCrateAnswers {
                    settled: settled.to_vec(),
                    known: Vec::new(),
                });
            }
            Self { outermost }
        })
    }

    fn known(module: &SyntaxNode, krate: &str) -> Option<bool> {
        EXTERN_CRATE_ANSWERS.with(|answers| {
            answers.borrow().as_ref().and_then(|answers| {
                if answers.settled.contains(&krate) {
                    return Some(true);
                }
                answers
                    .known
                    .iter()
                    .find(|(node, name, _)| node == module && name == krate)
                    .map(|(_, _, holds)| *holds)
            })
        })
    }

    fn record(module: &SyntaxNode, krate: &str, holds: bool) {
        EXTERN_CRATE_ANSWERS.with(|answers| {
            if let Some(answers) = answers.borrow_mut().as_mut() {
                answers
                    .known
                    .push((module.clone(), krate.to_string(), holds));
            }
        });
    }
}

impl Drop for ExternCrateScan {
    fn drop(&mut self) {
        if self.outermost {
            EXTERN_CRATE_ANSWERS.with(|answers| answers.borrow_mut().take());
        }
    }
}

fn extern_crate_path_holds_uncached(module: &SyntaxNode, krate: &str) -> bool {
    #[cfg(test)]
    EXTERN_CRATE_WALKS.with(|walks| walks.set(walks.get() + 1));
    let mut crates = vec![krate];
    for other in TRUSTED_ATTRIBUTE_CRATES {
        if *other != krate && crate_attribute_appears(module, other) {
            crates.push(other);
        }
    }
    crates
        .iter()
        .all(|checked| extern_crate_holds_trusting(module, checked, &crates))
}

/// Crates whose own attributes a module check may trust (see
/// [`extern_crate_path_holds`]).
pub(crate) const TRUSTED_ATTRIBUTE_CRATES: &[&str] = &[
    "serial_test",
    "tokio",
    "async_std",
    "actix_rt",
    "actix_web",
    "test_log",
    "tracing_test",
    "rstest",
    "test_case",
];

/// Whether a direct item of `module` carries an attribute of `krate`: a
/// `krate::..` path, or for `serial_test` a bare name bound to a lock.
fn crate_attribute_appears(module: &SyntaxNode, krate: &str) -> bool {
    module
        .children()
        .filter_map(ast::Item::cast)
        .flat_map(|item| item.attrs().collect::<Vec<_>>())
        .any(|attr| {
            let Some(path) = imported_test::attribute_path(&attr, module) else {
                return false;
            };
            let unrooted = path.strip_prefix("::").unwrap_or(&path);
            unrooted.starts_with(&format!("{krate}::"))
                || (krate == "serial_test"
                    && !path.contains("::")
                    && bare_lock_bound_in_module(&path, module))
                || (krate == "tracing_test" && is_traced_test_attribute(&path, module))
                || (krate == "rstest" && rstest_attribute_trusted(&attr, module))
                || (krate == "test_case" && test_case_attribute_trusted(&attr, module))
        })
}

fn extern_crate_holds_trusting(module: &SyntaxNode, krate: &str, trusted: &[&str]) -> bool {
    for item in module.children().filter_map(ast::Item::cast) {
        if item
            .attrs()
            .any(|attr| !attribute_emits_no_items(&attr, module, trusted))
        {
            return false;
        }
        // `#[rstest]`, `#[fixture]` and `#[test_case]` emit items named after
        // the function they decorate (a module of cases, a fixture struct).
        if let ast::Item::Fn(function) = &item
            && function
                .name()
                .is_some_and(|name| unraw(name.text()) == krate)
            && function.attrs().any(|attr| {
                rstest_attribute_trusted(&attr, module)
                    || test_case_attribute_trusted(&attr, module)
            })
        {
            return false;
        }
        match &item {
            ast::Item::MacroCall(_) => return false,
            ast::Item::Module(inner)
                if inner.name().is_some_and(|name| unraw(name.text()) == krate) =>
            {
                return false;
            }
            ast::Item::ExternCrate(extern_crate) => {
                let binding = match extern_crate.rename() {
                    Some(rename) => rename.name().map(|name| name.text().to_string()),
                    None => extern_crate.name_ref().map(|name| name.text().to_string()),
                };
                let Some(binding) = binding else {
                    return false;
                };
                let real = extern_crate
                    .name_ref()
                    .is_some_and(|name| unraw(name.text()) == krate);
                if (unraw(&binding) == krate && !real) || PRELUDE_MACROS.contains(&unraw(&binding))
                {
                    return false;
                }
            }
            _ => {}
        }
    }
    for leaf in module_use_leaves(module) {
        match &leaf.binding {
            UseBinding::Name(binding) => {
                // `use rstest::rstest` (or `use test_case::test_case`) binds the attribute macro, which
                // leaves the crate's path in the type namespace untouched.
                let real = (leaf.path.len() == 1 && leaf.path[0] == krate)
                    || (krate == "rstest" && leaf.path == ["rstest", "rstest"])
                    || (krate == "test_case" && leaf.path == ["test_case", "test_case"]);
                if unraw(binding) == krate && !real {
                    return false;
                }
                // `derive`, the std derives and `test` are prelude macros an
                // import can rebind, which voids the allowlist below. A
                // `test` ripr reads emits the function alone, like the
                // built-in one (#23339).
                let read_test =
                    unraw(binding) == "test" && imported_test::imported_test_path(module).is_some();
                if PRELUDE_MACROS.contains(&unraw(binding)) && !read_test {
                    return false;
                }
            }
            UseBinding::Glob => {
                let into_parent = leaf.path.len() == 1 && leaf.path[0] == "super";
                let parent = module
                    .parent()
                    .filter(|owner| ast::Module::can_cast(owner.kind()))
                    .and_then(|owner| owner.parent());
                match parent {
                    Some(parent) if into_parent => {
                        if !extern_crate_path_holds(&parent, krate) {
                            return false;
                        }
                    }
                    _ => return false,
                }
            }
        }
    }
    true
}

/// Built-in attributes and std derives expand to no new items, provided the
/// caller has refused any import rebinding a `PRELUDE_MACROS` name. A
/// `serial_test` lock is trusted here because it is the crate's only when the
/// surrounding check passes; a bare name must be bound to a lock (renames
/// included).
/// Anything else (`cfg_attr` included) may emit a `serial_test` module.
fn attribute_emits_no_items(attr: &ast::Attr, module: &SyntaxNode, trusted: &[&str]) -> bool {
    const BUILTIN: &[&str] = &[
        "test",
        "cfg",
        "allow",
        "warn",
        "deny",
        "forbid",
        "expect",
        "doc",
        "inline",
        "cold",
        "must_use",
        "non_exhaustive",
        "repr",
        "path",
        "ignore",
        "should_panic",
        "track_caller",
        "deprecated",
        "macro_use",
        "macro_export",
    ];
    let Some(path) = imported_test::attribute_path(attr, module) else {
        // `cfg(..)` parses as its own meta kind with no path.
        return attr.simple_name().as_deref() == Some("cfg");
    };
    let unrooted = path.strip_prefix("::").unwrap_or(&path);
    // A crate's own attribute is trusted only while that crate is under
    // check too; in any other module check it could emit the item.
    if unrooted.starts_with("serial_test::") {
        return trusted.contains(&"serial_test") && serial_test_lock_leaf(&path).is_some();
    }
    if unrooted.starts_with("tokio::") {
        return trusted.contains(&"tokio") && is_tokio_test_path(&path);
    }
    if let Some((krate, _)) = ARGUMENT_FREE_ASYNC_TESTS.iter().find(|(krate, _)| {
        unrooted
            .strip_prefix(krate)
            .is_some_and(|rest| rest.starts_with("::"))
    }) {
        return trusted.contains(krate) && argument_free_async_test_crate(&path) == Some(*krate);
    }
    if unrooted.starts_with("test_log::") {
        return trusted.contains(&"test_log") && is_test_log_test_path(&path);
    }
    if unrooted.starts_with("tracing_test::") || path == "traced_test" {
        return trusted.contains(&"tracing_test") && is_traced_test_attribute(&path, module);
    }
    if rstest_attribute_trusted(attr, module) {
        return trusted.contains(&"rstest");
    }
    if test_case_attribute_trusted(attr, module) {
        return trusted.contains(&"test_case");
    }
    if path == "derive" {
        return standard_derive_names(attr).is_some();
    }
    BUILTIN.contains(&path.as_str())
        || (trusted.contains(&"serial_test")
            && !path.contains("::")
            && bare_lock_bound_in_module(&path, module))
}

/// Names accepted by the existing standard-derive grammar. This recognizes
/// syntax only: callers must separately establish the macro bindings and
/// close any opaque item expansion before trusting these derives.
pub(crate) fn standard_derive_names(attr: &ast::Attr) -> Option<Vec<String>> {
    if attr.path()?.syntax().text().to_string().replace(' ', "") != "derive" {
        return None;
    }
    let ast::Meta::TokenTreeMeta(meta) = attr.meta()? else {
        return None;
    };
    let text = meta.token_tree()?.syntax().text().to_string();
    let names = text
        .trim_start_matches('(')
        .trim_end_matches(')')
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>();
    names
        .iter()
        .all(|name| STD_DERIVES.contains(name))
        .then(|| names.into_iter().map(str::to_string).collect())
}

const STD_DERIVES: &[&str] = &[
    "Debug",
    "Clone",
    "Copy",
    "PartialEq",
    "Eq",
    "PartialOrd",
    "Ord",
    "Hash",
    "Default",
];

/// Prelude macro names `attribute_emits_no_items` trusts that an import can
/// rebind. Built-in attributes (`cfg`, `inline`, ..) cannot be rebound: an
/// import of one is an ambiguity error. A `#[macro_use]` extern crate can
/// also rebind these names with no import; `macro_binding_scan` refuses any
/// `macro_use` in the scanned files, which this check relies on.
const PRELUDE_MACROS: &[&str] = &[
    "derive",
    "test",
    "Debug",
    "Clone",
    "Copy",
    "PartialEq",
    "Eq",
    "PartialOrd",
    "Ord",
    "Hash",
    "Default",
];

pub(crate) fn unraw(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

/// The use leaves of the module's own direct `use` items.
/// Whether any `use` item anywhere under `file` binds `name` to something
/// other than the crate `name` itself (`use name;`, `use ::name;`,
/// `use {name}` and `use name::{self}` bind the crate). Renames, `self`
/// leaves and nested trees resolve through `flatten_use_tree`, the same
/// reading the serial_test lock check uses.
pub(crate) fn use_rebinds_crate_name(file: &SyntaxNode, name: &str) -> bool {
    let mut leaves = Vec::new();
    for item in file.descendants().filter_map(ast::Use::cast) {
        if let Some(tree) = item.use_tree() {
            flatten_use_tree(&tree, &[], &mut leaves);
        }
    }
    leaves.iter().any(|leaf| {
        let UseBinding::Name(bound) = &leaf.binding else {
            return false;
        };
        let target = match leaf.path.split_last() {
            Some((last, parent)) if last == "self" => parent,
            _ => leaf.path.as_slice(),
        };
        unraw(bound) == name && target != [name]
    })
}

fn module_use_leaves(module: &SyntaxNode) -> Vec<UseLeaf> {
    let mut leaves = Vec::new();
    for item in module.children().filter_map(ast::Use::cast) {
        if let Some(tree) = item.use_tree() {
            flatten_use_tree(&tree, &[], &mut leaves);
        }
    }
    leaves
}

/// No argument list, or one holding only identifiers and commas.
fn lock_arguments_are_bare_keys(attr: &ast::Attr) -> bool {
    let tree = match attr.meta() {
        Some(ast::Meta::PathMeta(_)) => return true,
        Some(ast::Meta::TokenTreeMeta(meta)) => match meta.token_tree() {
            Some(tree) => tree,
            None => return false,
        },
        _ => return false,
    };
    let tokens: Vec<_> = tree
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    let Some((first, rest)) = tokens.split_first() else {
        return false;
    };
    let Some((last, inner)) = rest.split_last() else {
        return false;
    };
    first.text() == "("
        && last.text() == ")"
        && inner.iter().all(|token| {
            token.text() == ","
                || (token.kind() == ra_ap_syntax::SyntaxKind::IDENT
                    && !matches!(token.text(), "inner_attrs" | "crate" | "path"))
        })
}

struct UseLeaf {
    path: Vec<String>,
    binding: UseBinding,
}

enum UseBinding {
    Glob,
    Name(String),
}

/// Expand one use tree into its leaves with their full paths and the name
/// each binds (`as` rename, or the last segment). `as _` binds nothing.
fn flatten_use_tree(tree: &ast::UseTree, prefix: &[String], out: &mut Vec<UseLeaf>) {
    let mut path = prefix.to_vec();
    if let Some(own) = tree.path() {
        path.extend(
            own.syntax()
                .text()
                .to_string()
                .split("::")
                .map(|segment| unraw(segment.trim()).to_string())
                .filter(|segment| !segment.is_empty()),
        );
    }
    if let Some(list) = tree.use_tree_list() {
        for child in list.use_trees() {
            flatten_use_tree(&child, &path, out);
        }
        return;
    }
    if tree.star_token().is_some() {
        out.push(UseLeaf {
            path,
            binding: UseBinding::Glob,
        });
        return;
    }
    let name = match tree.rename() {
        Some(rename) => match rename.name() {
            Some(name) => name.text().to_string(),
            None => return,
        },
        None => match path.last() {
            Some(last) if last != "self" => last.clone(),
            Some(_) => match path.iter().rev().nth(1) {
                Some(parent) => parent.clone(),
                None => return,
            },
            None => return,
        },
    };
    out.push(UseLeaf {
        path,
        binding: UseBinding::Name(name),
    });
}

fn has_escape(
    body: &SyntaxNode,
    trusted: &[&str],
    empty: &BTreeMap<String, ast::MacroRules>,
    json_uses: &[ast::Use],
    qualified_matches: bool,
) -> Option<AssertionContextRefusal> {
    has_escape_among(
        body,
        trusted,
        empty,
        json_uses,
        &[],
        EscapeAllowances {
            matches: qualified_matches,
            drop_ins: false,
            skip_closure_exits: false,
        },
        OperandTry::MayLeave,
        None,
    )
}

/// What an escape scan reads as admitted beyond its trusted macros.
#[derive(Clone, Copy)]
struct EscapeAllowances {
    /// `std::matches!` / `core::matches!` inside a trusted macro's operands.
    matches: bool,
    /// A crate-qualified drop-in assertion (`pretty_assertions::assert_eq!`,
    /// #19683) whose root the file leaves unrebound. Only the assertion
    /// context scan sets this: its consumer proves every such call in the
    /// file against the crate's manifests before any credit, as it does for
    /// `std::assert_eq!`.
    drop_ins: bool,
    /// A closure's own `return` or `?` (#20164, see
    /// [`branch_held_before_any_exit`]).
    skip_closure_exits: bool,
}

/// How a `?` in a trusted macro's operands may leave the scanned body.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OperandTry {
    /// The body is a helper, or anything else whose caller may discard the
    /// error: the `?` may skip the comparison unnoticed.
    MayLeave,
    /// The body is a test function's own: an error it returns fails the
    /// test (RIPR-SPEC-0197 rule 3, "`?` in a root test"), so a `?` outside
    /// any closure cannot skip the comparison and leave the test passing.
    FailsTest,
}

/// `operand_try` for a macro call at `call` inside `body`: a call inside a
/// closure, an `async` block or a nested `fn` returns its error to code that
/// may discard it, so its `?` may leave without failing the test.
fn operand_try_at(call: &SyntaxNode, body: &SyntaxNode, operand_try: OperandTry) -> OperandTry {
    let nested_exit_scope = call
        .ancestors()
        .take_while(|node| node != body)
        .any(|node| {
            ast::ClosureExpr::can_cast(node.kind())
                || ast::Fn::can_cast(node.kind())
                || ast::BlockExpr::cast(node).is_some_and(|block| block.async_token().is_some())
        });
    if nested_exit_scope {
        OperandTry::MayLeave
    } else {
        operand_try
    }
}

/// [`has_escape`] with `plain_nested` names also read as plain nested
/// expansions in a macro operand. `defines_exit` says whether this file
/// defines a macro of that name with an exit in its text (#20465); with it, a
/// later such macro is named before an earlier unread one (#21552). A caller
/// that only asks whether there is an escape passes `None` and stops at the
/// first.
#[allow(
    clippy::too_many_arguments,
    reason = "eight independent scan inputs; the struct for the allowances already groups what belongs together"
)]
fn has_escape_among(
    body: &SyntaxNode,
    trusted: &[&str],
    empty: &BTreeMap<String, ast::MacroRules>,
    json_uses: &[ast::Use],
    plain_nested: &[&str],
    allowed: EscapeAllowances,
    operand_try: OperandTry,
    defines_exit: Option<&dyn Fn(&str) -> bool>,
) -> Option<AssertionContextRefusal> {
    let mut first_unread: Option<AssertionContextRefusal> = None;
    for node in body.descendants() {
        if let Some(call) = ast::MacroCall::cast(node.clone()) {
            // Discarded arguments are not executed. Cross-file/import/shadow
            // ambiguity is checked by the shared binding authority at admission.
            if resolves_empty_local(&call, empty) {
                continue;
            }
            let path = call
                .path()
                .map(|path| path.syntax().text().to_string())
                .unwrap_or_default();
            let json_visible = literal_json_import_visible_among(json_uses, call.syntax());
            if (!is_trusted_macro(&path, trusted)
                && !(allowed.drop_ins && is_async_value_macro(&path, call.syntax()))
                && !is_standard_qualified_macro(&path, &call, trusted)
                && !(allowed.drop_ins && is_qualified_drop_in_macro(&path, &call, trusted)))
                || path == "json"
                    && (!json_visible
                        || !call
                            .token_tree()
                            .is_some_and(|tree| literal_json_tree(&tree)))
            {
                if macro_exit::call_shows_an_exit(&call)
                    || defines_exit
                        .is_some_and(|defines_exit| defines_exit(macro_exit::last_segment(&path)))
                {
                    return Some(AssertionContextRefusal::OpaqueMacro(path));
                }
                if defines_exit.is_none() {
                    return Some(AssertionContextRefusal::UnreadMacro(path));
                }
                if first_unread.is_none() {
                    first_unread = Some(AssertionContextRefusal::UnreadMacro(path));
                }
                continue;
            }
            // Macro operands are opaque to AST descendant walks. Refuse
            // hidden exits and nested expansion, but not boolean negation.
            if call.token_tree().is_some_and(|tree| {
                opaque_macro_operand_with_json(
                    &tree,
                    trusted.contains(&"json") && json_visible,
                    plain_nested,
                    allowed,
                    operand_try_at(call.syntax(), body, operand_try),
                )
            }) {
                return Some(AssertionContextRefusal::MacroOperandExit(path));
            }
            continue;
        }

        // Root returns are checked against the actual invocation's statement
        // prefix below. A later return cannot undo an earlier assertion.
        // `break`/`continue` are checked the same way against each enclosing
        // `loop` in `eager_path`: outside a loop that holds the assertion they
        // only leave a loop or labeled block the assertion is not inside.
        // Closure returns retain the existing conservative refusal, including
        // returns in closures other than the selected one, except for the
        // #20164 branch reading, which places them itself.
        let in_closure = || {
            node.ancestors()
                .any(|parent| ast::ClosureExpr::can_cast(parent.kind()))
        };
        if !allowed.skip_closure_exits
            && (ast::ReturnExpr::can_cast(node.kind()) || ast::TryExpr::can_cast(node.kind()))
            && in_closure()
            || ast::YieldExpr::can_cast(node.kind())
        {
            return Some(AssertionContextRefusal::ClosureExit);
        }
    }
    first_unread
}

/// Whether `node` holds anything the shared owner-pin escape authority
/// ([`has_escape`]) refuses with the full [`TRUSTED_MACRO_NAMES`] set and no
/// recorded bindings: a macro outside that set, a trusted macro whose operand
/// tokens hide an exit (`return`, `break`, `continue`, `yield`, `?`) or a
/// nested expansion, and any `return`/`?`/`yield` owned by a closure inside
/// `node`. The closure part is stricter than a plain early-exit scan: a
/// closure's own exit also refuses. The same-file callback-helper producer
/// (#9981) gates its credit on this before copying any facts, so diff output
/// and the repo-exposure consumer agree on what may have exited.
pub(crate) fn node_has_macro_escape(node: &SyntaxNode) -> bool {
    has_escape(node, TRUSTED_MACRO_NAMES, &BTreeMap::new(), &[], false).is_some()
}

fn opaque_macro_operand(tree: &ast::TokenTree) -> bool {
    opaque_macro_operand_with_json(
        tree,
        false,
        &[],
        EscapeAllowances {
            matches: false,
            drop_ins: false,
            skip_closure_exits: false,
        },
        OperandTry::MayLeave,
    )
}

fn opaque_macro_operand_with_json(
    tree: &ast::TokenTree,
    literal_json: bool,
    plain_nested: &[&str],
    allowed: EscapeAllowances,
    operand_try: OperandTry,
) -> bool {
    let tokens = operand_tokens(tree);
    // A `?` may also sit in a closure or `async` block inside the operand,
    // whose error a caller can discard; ripr does not tell the two apart in
    // a token tree, so either keeps the `?` an exit.
    let try_fails_test = operand_try == OperandTry::FailsTest
        && !tokens
            .iter()
            .any(|token| matches!(token.text(), "|" | "||" | "async"));
    // #19523: a same-file function that reaches `process::exit` may end the
    // test with a success status from the operands (a message argument runs
    // only on failure, turning it into a pass).
    let exiting = tree
        .syntax()
        .ancestors()
        .find(|node| ast::Fn::can_cast(node.kind()))
        .zip(tree.syntax().ancestors().last())
        .map(|(test, root)| exiting_helpers_of(&StdProcessNames::exiting_in(&root), &test))
        .unwrap_or_default();
    tokens.iter().any(|token| {
        matches!(token.text(), "return" | "break" | "continue" | "yield")
            || token.text() == "?" && !try_fails_test
    }) || calls_exiting_helper(&tokens, &exiting)
        || nested_invocation_sites(&tokens).any(|(at, name, plain)| {
            !(plain
                && (NESTED_EXPANSIONS.contains(&name)
                    || plain_nested.contains(&name)
                    || name == "json" && literal_json)
                || allowed.drop_ins
                    && name == "assert_ready"
                    && is_async_value_macro(&nested_path(&tokens, at), tree.syntax())
                    && ready_task::compares_ready_task(tree)
                || allowed.matches
                    && name == "matches"
                    && qualified_matches_path(&tokens, at)
                        .is_some_and(|path| std_macro_root_is_unrebound(&path, tree.syntax())))
        })
        || tokens.windows(3).enumerate().any(|(at, window)| {
            window[0].text() == "json"
                && window[1].text() == "!"
                && !literal_json_tokens(&tokens[at + 2..])
        })
}

/// A bare `matches!`, `format!` or `vec!` in a macro operand expands to one
/// `match`, call or vector over its own operands (RIPR-SPEC-0197 literal
/// `matches!`, rendered scalar pins and single-element indexes), which the
/// token scan above already reads for exits; its binding is checked with the
/// invoking macros'.
const NESTED_EXPANSIONS: &[&str] = &["matches", "format", "vec"];

/// Compile-time built-ins that expand to a literal (#14116), so
/// `include_str!(concat!(env!("CARGO_MANIFEST_DIR"), ".."))` nests only
/// literals: rustc rejects any operand they cannot fold at compile time.
/// Only the assertion admission scan reads them as plain, because only its
/// caller checks every nested name against the workspace binding sites; the
/// binding-blind scans ([`node_has_macro_escape`]) keep refusing them.
const LITERAL_NESTED_EXPANSIONS: &[&str] = &[
    "cfg",
    "column",
    "concat",
    "env",
    "file",
    "include_bytes",
    "include_str",
    "line",
    "module_path",
    "option_env",
    "stringify",
];

/// Pure comparison macros of `float_cmp` and `approx` (#10389). They expand
/// to a boolean over their operands, but ripr does not expand third-party
/// macros, so the nested spelling is only read as plain by the return-value
/// boolean-assert carve-out, which also proves the import by name.
pub(crate) const COMPARISON_NESTED_MACROS: &[&str] =
    &["approx_eq", "relative_eq", "abs_diff_eq", "ulps_eq"];

fn operand_tokens(tree: &ast::TokenTree) -> Vec<ra_ap_syntax::SyntaxToken> {
    tree.syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect()
}

/// Each `name!(`, `name![` or `name!{` inside an operand, with whether the
/// name is unqualified (no `::` before it).
fn nested_invocations(tokens: &[SyntaxToken]) -> impl Iterator<Item = (&str, bool)> + '_ {
    nested_invocation_sites(tokens).map(|(_, name, plain)| (name, plain))
}

fn nested_invocation_sites(
    tokens: &[SyntaxToken],
) -> impl Iterator<Item = (usize, &str, bool)> + '_ {
    tokens
        .windows(3)
        .enumerate()
        .filter_map(move |(at, window)| {
            let [name, bang, open] = window else {
                return None;
            };
            if name.kind() != ra_ap_syntax::SyntaxKind::IDENT
                || bang.text() != "!"
                || !matches!(open.text(), "(" | "[" | "{")
            {
                return None;
            }
            // Inside a token tree `::` lexes as two `:` tokens; a single
            // `:` is a field or type annotation, not a path.
            let before = |back: usize| {
                at.checked_sub(back)
                    .and_then(|index| tokens.get(index))
                    .map(|token| token.text())
            };
            let qualified =
                before(1) == Some("::") || (before(1) == Some(":") && before(2) == Some(":"));
            Some((at, name.text(), !qualified))
        })
}

fn qualified_matches_path(tokens: &[SyntaxToken], at: usize) -> Option<String> {
    let path = nested_path(tokens, at);
    matches!(
        path.as_str(),
        "std::matches" | "core::matches" | "::std::matches" | "::core::matches"
    )
    .then_some(path)
}

/// The path of the nested macro whose name is the token at `at`.
fn nested_path(tokens: &[SyntaxToken], at: usize) -> String {
    let prefix: Vec<_> = tokens[..at]
        .iter()
        .rev()
        .take_while(|token| {
            token.kind() == ra_ap_syntax::SyntaxKind::IDENT || matches!(token.text(), ":" | "::")
        })
        .collect();
    prefix
        .into_iter()
        .rev()
        .chain(tokens.get(at))
        .map(|token| token.text())
        .collect()
}

/// Qualified nested matches! calls need the same workspace root proof as
/// the enclosing assertion, in addition to the file-local escape check.
pub(crate) fn qualified_matches_paths(root: &SyntaxNode) -> BTreeSet<String> {
    root.descendants()
        .filter_map(ast::MacroCall::cast)
        .filter_map(|call| call.token_tree())
        .flat_map(|tree| {
            let tokens = operand_tokens(&tree);
            nested_invocation_sites(&tokens)
                .filter(|(_, name, plain)| *name == "matches" && !plain)
                .filter_map(|(at, _, _)| qualified_matches_path(&tokens, at))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The macros `node` invokes: every macro call's path, plus every name
/// invoked inside a macro operand, so the binding check covers it too.
fn invoked_macro_names(node: &SyntaxNode) -> BTreeSet<String> {
    node.descendants()
        .filter_map(ast::MacroCall::cast)
        .flat_map(|call| {
            let nested: Vec<String> = call
                .token_tree()
                .map(|tree| {
                    nested_invocations(&operand_tokens(&tree))
                        .map(|(name, _)| name.to_string())
                        .collect()
                })
                .unwrap_or_default();
            call.path()
                .map(|path| path.syntax().text().to_string())
                .into_iter()
                .chain(nested)
        })
        .collect()
}

fn is_trusted_macro(path: &str, trusted: &[&str]) -> bool {
    // Qualified roots can themselves be rebound. Without name resolution,
    // only bare names with the workspace binding check are established.
    trusted.contains(&path)
}

/// The `module_resolved` key for a `mod NAME;` the parser sees only as
/// tokens in a verified `cfg_if::cfg_if!` (#5993). It never matches a parsed
/// module edge; the resolver answers it by looking for the module file beside
/// the declaring crate-root or `mod.rs` file.
pub(crate) fn cfg_if_module_declaration(name: &str) -> String {
    format!("{CFG_IF_MODULE_PREFIX}mod {name};")
}

/// The module name inside a [`cfg_if_module_declaration`] key.
pub(crate) fn cfg_if_module_name(declaration: &str) -> Option<&str> {
    declaration
        .strip_prefix(CFG_IF_MODULE_PREFIX)?
        .strip_prefix("mod ")?
        .strip_suffix(';')
}

const CFG_IF_MODULE_PREFIX: &str = "cfg_if ";

/// The `#[macro_use] mod NAME;` items (offset of the `mod` keyword and name)
/// a `cfg_if!` argument tree carries, when its arguments are exactly the
/// `if #[cfg(..)] { .. } else if #[cfg(..)] { .. } else { .. }` shape and
/// every `macro_use` in them is such an item written directly in a branch.
/// `None` when any `macro_use` or `no_implicit_prelude` is anywhere else (an
/// `extern crate`, an inline module body, a nested macro's arguments, after
/// another attribute such as `#[path]`) or the shape is not recognized.
fn cfg_if_macro_use_modules(tree: &ast::TokenTree) -> Option<Vec<(TextSize, String)>> {
    use ra_ap_syntax::{NodeOrToken, SyntaxElement};
    let text = |element: &SyntaxElement| match element {
        NodeOrToken::Token(token) => token.text().trim_start_matches("r#").to_string(),
        NodeOrToken::Node(node) => node.text().to_string(),
    };
    let is_tree = |element: &SyntaxElement, open: char| {
        element
            .as_node()
            .and_then(|node| ast::TokenTree::cast(node.clone()))
            .and_then(|tree| tree.syntax().first_token())
            .is_some_and(|token| token.text().starts_with(open))
    };
    let significant = |tree: &SyntaxNode| -> Vec<SyntaxElement> {
        let mut elements: Vec<_> = tree
            .children_with_tokens()
            .filter(|element| {
                !element
                    .as_token()
                    .is_some_and(|token| token.kind().is_trivia())
            })
            .collect();
        // The outer delimiters are not part of the contents.
        elements.pop();
        if !elements.is_empty() {
            elements.remove(0);
        }
        elements
    };
    let top = significant(tree.syntax());
    let mut bodies = Vec::new();
    let mut at = 0;
    loop {
        if text(top.get(at)?) != "if"
            || text(top.get(at + 1)?) != "#"
            || !is_tree(top.get(at + 2)?, '[')
            || !is_tree(top.get(at + 3)?, '{')
        {
            return None;
        }
        bodies.push(top[at + 3].as_node()?.clone());
        at += 4;
        match top.get(at) {
            None => break,
            Some(element) if text(element) == "else" => {
                at += 1;
                if top.get(at).is_some_and(|next| text(next) == "if") {
                    continue;
                }
                if !is_tree(top.get(at)?, '{') || top.len() != at + 1 {
                    return None;
                }
                bodies.push(top[at].as_node()?.clone());
                break;
            }
            Some(_) => return None,
        }
    }
    let words = |word: &str| {
        tree.syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.text().trim_start_matches("r#") == word)
            .count()
    };
    if words("no_implicit_prelude") != 0 {
        return None;
    }
    let mut modules = Vec::new();
    for body in &bodies {
        let items = significant(body);
        for (index, element) in items.iter().enumerate() {
            let is_attribute = text(element) == "#"
                && items.get(index + 1).is_some_and(|next| {
                    is_tree(next, '[')
                        && significant(next.as_node().unwrap_or(body))
                            .iter()
                            .map(&text)
                            .collect::<Vec<_>>()
                            == ["macro_use"]
                });
            if !is_attribute {
                continue;
            }
            // Directly after another item, never after an attribute that
            // could redirect the module (`#[path = ".."]`).
            let boundary = index == 0
                || items
                    .get(index - 1)
                    .is_some_and(|previous| text(previous) == ";" || is_tree(previous, '{'));
            let (Some(keyword), Some(name), Some(semicolon)) = (
                items.get(index + 2),
                items.get(index + 3),
                items.get(index + 4),
            ) else {
                return None;
            };
            let name_token = name.as_token()?;
            if !boundary
                || text(keyword) != "mod"
                || text(semicolon) != ";"
                || !name_token
                    .text()
                    .trim_start_matches("r#")
                    .chars()
                    .all(|c| crate::analysis::is_name_letter(c) || c == '_')
            {
                return None;
            }
            modules.push((
                keyword.text_range().start(),
                name_token.text().trim_start_matches("r#").to_string(),
            ));
        }
    }
    (words("macro_use") == modules.len()).then_some(modules)
}

/// Standard assertions the owner-pin collectors read in tests and their check helpers (#8983).
const STANDARD_ASSERTIONS: [&str; 6] = [
    "assert_eq",
    "assert",
    "debug_assert_eq",
    "assert_ne",
    "debug_assert_ne",
    "debug_assert",
];

/// Bare standard assertions and claims payload-equality macros can be
/// candidates. Only the standard assertions have a qualified path here.
fn names_candidate_assertion(path: &str) -> bool {
    let path: String = path.split_whitespace().collect();
    let unrooted = path.strip_prefix("::").unwrap_or(&path);
    match unrooted.split_once("::") {
        Some(("std" | "core", leaf)) => STANDARD_ASSERTIONS.contains(&leaf),
        // #19683: the drop-in crate's own `assert_eq!`/`assert_ne!`; the
        // classify side checks its manifest for every such call in the file.
        Some((root, leaf)) if DROP_IN_ASSERTION_CRATES.contains(&root) => {
            matches!(leaf, "assert_eq" | "assert_ne")
        }
        Some(_) => false,
        None => {
            STANDARD_ASSERTIONS.contains(&unrooted)
                || claims_macro(unrooted)
                    .is_some_and(|entry| entry.kind == ClaimsMacroKind::PayloadEq)
        }
    }
}

/// `std::assert_eq!` or `::core::assert_eq!` under a root nothing in the
/// file can rebind runs as the standard macro, so it is no escape (#7857).
/// The six admitted assertion macros qualify (#8983), for which the classify
/// side adds the workspace root proof of the credited one, and so do the other
/// macros of the standard prelude (`std::panic!`, `std::println!`, #23513).
fn is_standard_qualified_macro(path: &str, call: &ast::MacroCall, trusted: &[&str]) -> bool {
    // The parser keeps the spacing of `std :: assert_eq`.
    let path: String = path.split_whitespace().collect();
    let Some(leaf) = path.rsplit("::").next() else {
        return false;
    };
    if !trusted.contains(&leaf) {
        return false;
    }
    let unrooted = path.strip_prefix("::").unwrap_or(path.as_str());
    let exported = is_core_prelude_macro(leaf)
        || unrooted.starts_with("std::")
            && matches!(
                leaf,
                "vec" | "format" | "print" | "println" | "eprint" | "eprintln" | "dbg"
            );
    // Another reader still takes `std::println!()` for a call it cannot pair,
    // so without arguments such a macro stays the unknown it was.
    let empty = call
        .token_tree()
        .is_none_or(|tree| tree.syntax().children_with_tokens().count() <= 2);
    exported
        && (STANDARD_ASSERTIONS.contains(&leaf) || !empty)
        && matches!(unrooted.split_once("::"), Some(("std" | "core", inner)) if !inner.contains("::"))
        && std_macro_explicit_root_unrebound(&path, call.syntax())
}

/// Macros of the async test crates that yield a value and cannot leave the
/// test (#20595): `(crate, macro)`. `tokio::join!` and `try_join!` poll their
/// operands and yield the outputs; an `Err` ends `try_join!` early and not the
/// test. `tokio_test::assert_ready!` yields the value of a `Poll::Ready` and
/// panics on `Pending`. Their operands are scanned for exits like an
/// assertion's.
const ASYNC_VALUE_MACROS: &[(&str, &str)] = &[
    ("tokio", "join"),
    ("tokio", "try_join"),
    ("tokio_test", "assert_ready"),
];

/// Whether `path` at `site` names one of [`ASYNC_VALUE_MACROS`]: spelled from
/// its crate, or, for `assert_ready!`, by a name the file imports from there.
fn is_async_value_macro(path: &str, site: &SyntaxNode) -> bool {
    let path: String = path.split_whitespace().collect();
    let Some(file) = site.ancestors().last() else {
        return false;
    };
    if path == "assert_ready" {
        return imports_only_from(&file, "tokio_test", &path);
    }
    let path = path.strip_prefix("::").unwrap_or(&path);
    path.split_once("::").is_some_and(|(root, name)| {
        ASYNC_VALUE_MACROS.contains(&(root, name)) && file_keeps_crate_path(&file, root, None)
    })
}

/// Whether every mention of `name` that `file` declares or imports is the
/// plain import `use root::name;` (or `use root::{name, ..};`), and no glob can
/// supply another `name` or `root`.
fn imports_only_from(file: &SyntaxNode, root: &str, name: &str) -> bool {
    if !file_keeps_crate_path(file, root, None) {
        return false;
    }
    let declared = file
        .descendants()
        .filter_map(ast::Name::cast)
        // A local shadows neither a module nor a macro.
        .filter(|declared| {
            !declared
                .syntax()
                .parent()
                .is_some_and(|parent| ast::IdentPat::can_cast(parent.kind()))
        })
        .any(|declared| unraw(declared.text()) == name);
    let mut imports = file
        .descendants()
        .filter_map(ast::NameRef::cast)
        .filter(|name_ref| unraw(name_ref.text()) == name)
        .filter_map(|name_ref| name_ref.syntax().ancestors().find_map(ast::UseTree::cast))
        .peekable();
    !declared
        && imports.peek().is_some()
        && imports.all(|tree| {
            let leaf = tree.rename().is_none()
                && tree.path().is_some_and(|path| {
                    let path: String = path.syntax().text().to_string();
                    path == name || path == format!("{root}::{name}")
                });
            let outer = tree
                .syntax()
                .ancestors()
                .skip(1)
                .filter_map(ast::UseTree::cast)
                .last();
            leaf && match (outer, tree.path().and_then(|path| path.qualifier())) {
                (None, Some(_)) => true,
                (Some(outer), None) => outer
                    .path()
                    .is_some_and(|path| path.syntax().text() == root),
                _ => false,
            }
        })
}

/// `pretty_assertions::assert_eq!` (or `assert_ne!`) under a root nothing in
/// the file can rebind and with no glob import in the file (#19683). Only
/// the file is read here: the assertion-context consumer checks that the
/// crate name resolves to the registry package for every such call in the
/// file, the same manifest authority a `use pretty_assertions::assert_eq;`
/// import passes.
fn is_qualified_drop_in_macro(path: &str, call: &ast::MacroCall, trusted: &[&str]) -> bool {
    let path: String = path.split_whitespace().collect();
    qualified_drop_in_root(&path).is_some()
        && drop_in_assertion_leaf(&path).is_some_and(|leaf| trusted.contains(&leaf))
        && assertion_root_binding_is_unrebound(&path, call.syntax())
}

/// The root of a path-qualified assertion whose crate exports a drop-in for
/// the standard macro and needs a manifest check ([`DROP_IN_ASSERTION_CRATES`]:
/// `pretty_assertions`). `std`/`core` roots have their own proof.
pub(crate) fn qualified_drop_in_root(path: &str) -> Option<&str> {
    let (root, _) = path.strip_prefix("::").unwrap_or(path).split_once("::")?;
    DROP_IN_ASSERTION_CRATES.contains(&root).then_some(root)
}

/// Whether `node` holds a `return` or `?`, its own or a nested closure's.
fn holds_an_exit(node: &SyntaxNode) -> bool {
    node.descendants().any(|inner| {
        ast::ReturnExpr::can_cast(inner.kind()) || ast::TryExpr::can_cast(inner.kind())
    })
}

/// `Ok` when the invocation runs on every execution of the test body;
/// otherwise the construct that may skip it, phrased for a reader.
fn eager_path(
    mut node: SyntaxNode,
    function: &ast::Fn,
    through_closure: bool,
    first_return: Option<TextSize>,
) -> Result<(), &'static str> {
    // When this query follows a bound closure, recursion below resets this
    // coordinate to the real invocation, not the earlier closure definition.
    let execution_start = node.text_range().start();
    let start = node.clone();
    loop {
        if node
            .children()
            .any(|child| ast::Attr::can_cast(child.kind()))
        {
            return Err("an attribute on an enclosing statement or expression");
        }
        let Some(parent) = node.parent() else {
            return Err("a context outside the test body");
        };
        if parent == *function.syntax() {
            if function.body().is_none_or(|body| body.syntax() != &node) {
                return Err("a context outside the test body");
            }
            if first_return.is_some_and(|position| position < execution_start) {
                return Err(EARLIER_RETURN);
            }
            return Ok(());
        }
        if let Some(closure) = ast::ClosureExpr::cast(parent.clone()) {
            // #23518: an exit of the closure may skip what the closure holds.
            if holds_an_exit(closure.syntax()) {
                return Err(EXITING_CLOSURE);
            }
            // `thread::scope` calls its closure once on this thread and
            // re-raises its panic, so it adds no closure of its own to count.
            // So does a function of this file that only runs its closure (#9080).
            if let Some(call) = scope_invocation(&closure, function)
                .or_else(|| local_runner::local_runner_invocation(&closure, function))
            {
                return eager_path(
                    call.syntax().clone(),
                    function,
                    through_closure,
                    first_return,
                );
            }
            if through_closure {
                return Err("a nested closure");
            }
            if let Some(statement) = super::bolero::bolero_for_each_consumer(&closure, function) {
                return eager_path(statement, function, false, first_return);
            }
            // `[rows].iter().for_each(|row| ..)` over a non-empty literal
            // array runs the closure once per row, like a `for` table
            // (RIPR-SPEC-0197 rule 8, #14215). Only constant rows are admitted:
            // [`opaque_row_names`] reads `for` patterns only, so a row computed
            // by a call could otherwise compare the owner with itself.
            if let Some(table) = for_each_table(&closure, constant_rows) {
                return eager_path(table.call.syntax().clone(), function, false, first_return);
            }
            if let Some(call) = closure_invocation(&closure, function, first_return) {
                return eager_path(call.syntax().clone(), function, true, first_return);
            }
            // `let check = |q, e| ..; check(10, true); check(9, false);` runs
            // the closure once per literal call row (#14215).
            if let Some(calls) = closure_call_rows(&closure, function, first_return) {
                return eager_path(calls.call.syntax().clone(), function, true, first_return);
            }
            let Some(spawn) = spawned_thread_reaching_test(&closure, function) else {
                if model_check_closure(&closure) {
                    return Err(MODEL_CHECK_CLOSURE);
                }
                return Err("a closure ripr cannot see invoked exactly once");
            };
            return eager_path(spawn, function, true, first_return);
        }
        if let Some(block) = ast::BlockExpr::cast(parent.clone()) {
            if block.async_token().is_some() {
                // `tokio::spawn(async { .. }).await.unwrap()` re-raises the
                // task's panic on the test task, like a joined thread.
                // `futures::executor::block_on(async { .. })` polls the block
                // to completion on the test thread, so its panic is the
                // test's own (#14106).
                let Some(driven) = spawned_task_reaching_test(&block, function).or_else(|| {
                    function
                        .syntax()
                        .ancestors()
                        .last()
                        .and_then(|file| blocked_on_async_block(&block, function, &file))
                }) else {
                    return Err("an `async` block");
                };
                return eager_path(driven, function, true, first_return);
            }
            if block.const_token().is_some()
                || block.gen_token().is_some()
                || block.try_block_modifier().is_some()
                || block.label().is_some()
            {
                return Err("a labeled, `const`, `gen` or `try` block");
            }
            // #19523: an item in a nested block scopes the whole block, so one
            // that can rebind the invoked callee (a glob import, an item or
            // import binding its name, an alias of it) may send the call to
            // another function. An unrelated `const`, `use` or `fn` cannot,
            // and the test body's own items are read by the identity gate.
            if block.syntax().parent().as_ref() != Some(function.syntax())
                && nested_items_may_rebind(&block, function, &start)
            {
                return Err("a nested block that declares items, which may rebind the owner");
            }
        } else if let Some(body) = ast::LoopExpr::cast(parent.clone()) {
            // `loop` runs its body at least once, so the first iteration
            // reaches the invocation unless an earlier `break` or `continue`
            // in the body can skip it. Nested loops count conservatively.
            // `for` and `while` may run zero times and stay refused.
            if body.syntax().descendants().any(|node| {
                (ast::BreakExpr::can_cast(node.kind()) || ast::ContinueExpr::can_cast(node.kind()))
                    && node.text_range().start() < execution_start
            }) {
                return Err("a `loop` after a `break` or `continue` that can skip it");
            }
        } else if let Some(table) = ast::ForExpr::cast(parent.clone()) {
            // A `for` over a non-empty array runs its body at least once,
            // like `loop` above (RIPR-SPEC-0197 rule 8), unless a row exits
            // the process first ([`rows_reach_the_loop`]). So does a `for`
            // over a non-empty range of integer literals (#17829). Any other
            // iterable may be empty and stays refused. This admits execution
            // only: an expected value read from rows that are not constant,
            // or from a range, is refused through [`opaque_row_names`]
            // (#14116).
            if table.loop_body().is_none_or(|body| body.syntax() != &node)
                || table.label().is_some()
                || (row_array(&table, function, rows_reach_the_loop).is_none()
                    && !literal_range::iterates_non_empty_literal_range(&table))
            {
                return Err(conditional_construct(&parent, &node));
            }
            if table.syntax().descendants().any(|node| {
                (ast::BreakExpr::can_cast(node.kind()) || ast::ContinueExpr::can_cast(node.kind()))
                    && node.text_range().start() < execution_start
            }) {
                return Err("a `for` loop after a `break` or `continue` that can skip it");
            }
        } else if let Some(binding) = ast::LetStmt::cast(parent.clone()) {
            if binding.let_else().is_some()
                || binding
                    .initializer()
                    .is_none_or(|expr| expr.syntax() != &node)
            {
                return Err("a `let ... else` or pattern binding");
            }
        } else if let Some(arm) = ast::MatchArm::cast(parent.clone()) {
            // #18800: an arm body runs only when its arm is taken, so it is
            // eager only where no other arm lets the test finish.
            let Some(whole) = sole_completing_arm(&arm, &node) else {
                return Err(conditional_construct(&parent, &node));
            };
            node = whole;
            continue;
        } else if !(ast::MacroExpr::can_cast(parent.kind())
            || ast::ExprStmt::can_cast(parent.kind())
            || ast::StmtList::can_cast(parent.kind())
            || ast::ParenExpr::can_cast(parent.kind()))
        {
            return Err(conditional_construct(&parent, &node));
        }
        node = parent;
    }
}

/// The enclosing `match` when `body` is the body of the one arm through which
/// the test can finish (#18800). A `match` is exhaustive, so some arm runs;
/// when every other arm's whole body is `panic!`, `todo!`, `unimplemented!`
/// or `unreachable!`, a test that passes took this arm, like a `loop` body
/// reaches its first iteration. Fail closed: the arm has no guard, no
/// attribute and a pattern that binds no name (a `Some(amount)` head is a
/// new binding that shadows the owner result, so its body observes something
/// else), and no other arm may finish, however its pattern reads.
fn sole_completing_arm(arm: &ast::MatchArm, body: &SyntaxNode) -> Option<SyntaxNode> {
    if arm.expr().is_none_or(|expr| expr.syntax() != body)
        || arm.guard().is_some()
        || arm.attrs().next().is_some()
        || arm.pat().is_none_or(|pat| !pattern_binds_no_name(&pat))
    {
        return None;
    }
    let list = arm.syntax().parent().and_then(ast::MatchArmList::cast)?;
    let whole = list.syntax().parent().and_then(ast::MatchExpr::cast)?;
    list.arms()
        .filter(|other| other.syntax() != arm.syntax())
        .all(|other| other.expr().is_some_and(|expr| diverges_by_macro(&expr)))
        .then(|| whole.syntax().clone())
}

/// Whether `pattern` introduces no binding: wildcards, literals, paths and
/// the constructors, tuples, slices, references and alternatives built from
/// them. A lowercase identifier (`amount`, `ref x`, `x @ ..`, a record
/// shorthand) binds; an uppercase-initial one with no sub-pattern reads as a
/// unit variant or constant, as the owner-result binding scan reads it. A
/// macro or inline-`const` pattern is not read.
fn pattern_binds_no_name(pattern: &ast::Pat) -> bool {
    pattern.syntax().descendants().all(|node| {
        if let Some(ident) = ast::IdentPat::cast(node.clone()) {
            return ident.ref_token().is_none()
                && ident.mut_token().is_none()
                && ident.at_token().is_none()
                && ident
                    .name()
                    .is_some_and(|name| name.text().starts_with(|c: char| c.is_ascii_uppercase()));
        }
        !(ast::MacroPat::can_cast(node.kind()) || ast::ConstBlockPat::can_cast(node.kind()))
    })
}

/// Whether `expression` is a bare `panic!`/`todo!`/`unimplemented!`/
/// `unreachable!` (alone in a plain block at most) whose arguments hold no
/// exit that could leave first.
fn diverges_by_macro(expression: &ast::Expr) -> bool {
    use ra_ap_syntax::SyntaxKind;
    match expression {
        ast::Expr::BlockExpr(block) => {
            if block.async_token().is_some()
                || block.const_token().is_some()
                || block.gen_token().is_some()
                || block.try_block_modifier().is_some()
                || block.unsafe_token().is_some()
                || block.label().is_some()
            {
                return false;
            }
            let Some(list) = block.stmt_list() else {
                return false;
            };
            let mut statements = list.statements();
            match (statements.next(), statements.next(), list.tail_expr()) {
                (Some(ast::Stmt::ExprStmt(only)), None, None) => {
                    only.expr().is_some_and(|inner| diverges_by_macro(&inner))
                }
                (None, _, Some(tail)) => diverges_by_macro(&tail),
                _ => false,
            }
        }
        ast::Expr::MacroExpr(call) => {
            let Some(call) = call.macro_call() else {
                return false;
            };
            let Some(path) = call.path() else {
                return false;
            };
            path.qualifier().is_none()
                && path
                    .segment()
                    .and_then(|segment| segment.name_ref())
                    .is_some_and(|name| {
                        matches!(
                            name.text(),
                            "panic" | "todo" | "unimplemented" | "unreachable"
                        )
                    })
                && call.token_tree().is_none_or(|arguments| {
                    !arguments
                        .syntax()
                        .descendants_with_tokens()
                        .filter_map(|element| element.into_token())
                        .any(|token| {
                            matches!(
                                token.kind(),
                                SyntaxKind::RETURN_KW
                                    | SyntaxKind::BREAK_KW
                                    | SyntaxKind::CONTINUE_KW
                                    | SyntaxKind::QUESTION
                            )
                        })
                })
        }
        _ => false,
    }
}

/// Whether an item declared in `block` may rebind a name the invocation at
/// `start` calls (#19523).
fn nested_items_may_rebind(block: &ast::BlockExpr, function: &ast::Fn, start: &SyntaxNode) -> bool {
    let Some(list) = block.stmt_list() else {
        return false;
    };
    let items: Vec<ast::Item> = list
        .statements()
        .filter_map(|statement| match statement {
            ast::Stmt::Item(item) => Some(item),
            _ => None,
        })
        .collect();
    if items.is_empty() {
        return false;
    }
    let names = invoked_names(start, function);
    items
        .iter()
        .any(|item| item_may_rebind(item, &names, function))
}

/// The identifiers the invocation at `start` calls or paths through (an
/// identifier followed by `(`, `::` or `!`), plus every identifier a local
/// `let` that binds one of them is initialized from, so a function pointer
/// or closure bound beside the call is read through.
fn invoked_names(start: &SyntaxNode, function: &ast::Fn) -> BTreeSet<String> {
    let tokens_of = |node: &SyntaxNode| -> Vec<ra_ap_syntax::SyntaxToken> {
        node.descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
            .collect()
    };
    let mut tokens: Vec<(SyntaxKind, String)> = Vec::new();
    for token in tokens_of(start) {
        // A macro's token tree may split `::` in two.
        if token.text() == ":" && tokens.last().is_some_and(|(_, text)| text == ":") {
            tokens.pop();
            tokens.push((SyntaxKind::COLON2, "::".to_string()));
        } else {
            tokens.push((token.kind(), token.text().to_string()));
        }
    }
    let mut names = BTreeSet::new();
    for (at, pair) in tokens.windows(2).enumerate() {
        // Only a path's first segment can be rebound (`super::name(..)`).
        let qualified = at
            .checked_sub(1)
            .and_then(|before| tokens.get(before))
            .is_some_and(|(_, text)| text == "::");
        if pair[0].0 == SyntaxKind::IDENT
            && !qualified
            && matches!(pair[1].1.as_str(), "(" | "::" | "!")
        {
            names.insert(unraw(&pair[0].1).to_string());
        }
    }
    if let Some(body) = function.body() {
        for binding in body.syntax().descendants().filter_map(ast::LetStmt::cast) {
            let bound = binding.pat().and_then(|pat| match pat {
                ast::Pat::IdentPat(ident) => ident.name(),
                _ => None,
            });
            let (Some(bound), Some(initializer)) = (bound, binding.initializer()) else {
                continue;
            };
            if names.contains(unraw(bound.text())) {
                names.extend(
                    tokens_of(initializer.syntax())
                        .iter()
                        .filter(|token| token.kind() == SyntaxKind::IDENT)
                        .map(|token| unraw(token.text()).to_string()),
                );
            }
        }
    }
    names
}

/// Whether `item` may bind one of `names` in its block: any glob import, an
/// import or item binding the name, or an alias of it. A re-import of the
/// owner by its parent-module path is the one binding that cannot move the call.
fn item_may_rebind(item: &ast::Item, names: &BTreeSet<String>, function: &ast::Fn) -> bool {
    let binds = |text: &str| names.contains(unraw(text));
    match item {
        ast::Item::Use(import) => {
            let Some(tree) = import.use_tree() else {
                return true;
            };
            let mut leaves = Vec::new();
            flatten_use_tree(&tree, &[], &mut leaves);
            leaves.iter().any(|leaf| match &leaf.binding {
                UseBinding::Glob => true,
                UseBinding::Name(bound) => {
                    binds(bound) && !reimports_parent_function(leaf, bound, function)
                }
            })
        }
        ast::Item::ExternCrate(_) | ast::Item::ExternBlock(_) => item
            .syntax()
            .descendants()
            .filter(|node| ast::Name::can_cast(node.kind()) || ast::NameRef::can_cast(node.kind()))
            .any(|node| binds(&node.text().to_string())),
        // A macro-expanded item may declare anything.
        ast::Item::MacroCall(_) => true,
        other => other
            .syntax()
            .children()
            .filter_map(ast::Name::cast)
            .any(|name| binds(name.text())),
    }
}

/// `use super::name;` inside the tests module of this file, where the
/// enclosing module declares `fn name` and the tests module binds `name`
/// no other way: the import resolves to the very function the unqualified
/// name already reaches through `use super::*`.
fn reimports_parent_function(leaf: &UseLeaf, name: &str, function: &ast::Fn) -> bool {
    if leaf.path != ["super", name] {
        return false;
    }
    let Some(tests) = function.syntax().parent() else {
        return false;
    };
    let Some(parent) = enclosing_module_items(&tests) else {
        return false;
    };
    let declares = |scope: &SyntaxNode| {
        scope.children().any(|item| {
            ast::Fn::cast(item)
                .and_then(|f| f.name())
                .is_some_and(|f| unraw(f.text()) == name)
        })
    };
    let tests_bind = tests.children().any(|item| {
        item.children()
            .filter_map(ast::Name::cast)
            .any(|bound| unraw(bound.text()) == name)
    }) || module_use_leaves(&tests)
        .iter()
        .any(|other| match &other.binding {
            UseBinding::Name(bound) => unraw(bound) == name && other.path != ["super", name],
            UseBinding::Glob => false,
        });
    declares(&parent) && !tests_bind
}

/// Reader-facing name for a construct that may skip the code inside it.
/// `child` is the node the walk came up from, so a position the construct
/// always evaluates (an `if` or `while` condition, a `match` scrutinee, a
/// `for` iterable) is named as that position, never as a branch, arm or
/// loop body that may be skipped (#15337 review). The refusal is unchanged.
fn conditional_construct(node: &SyntaxNode, child: &SyntaxNode) -> &'static str {
    let is = |part: Option<SyntaxNode>| part.is_some_and(|part| &part == child);
    if let Some(table) = ast::ForExpr::cast(node.clone()) {
        if is(table.iterable().map(|expr| expr.syntax().clone())) {
            "the iterable of a `for` loop"
        } else {
            "a `for` loop, which may run zero times"
        }
    } else if let Some(body) = ast::WhileExpr::cast(node.clone()) {
        if is(body.condition().map(|expr| expr.syntax().clone())) {
            "the condition of a `while` loop"
        } else {
            "a `while` loop, which may run zero times"
        }
    } else if let Some(branch) = ast::IfExpr::cast(node.clone()) {
        if is(branch.condition().map(|expr| expr.syntax().clone())) {
            "the condition of an `if`"
        } else {
            "an `if` branch"
        }
    } else if ast::MatchExpr::can_cast(node.kind()) {
        // An arm's body stops at its `MatchArm`, so the walk reaches the
        // `match` itself only from the scrutinee.
        "the scrutinee of a `match`"
    } else if ast::MatchArm::can_cast(node.kind()) || ast::MatchArmList::can_cast(node.kind()) {
        "a `match` arm"
    } else if ast::BinExpr::can_cast(node.kind()) {
        "an operand of `&&` or `||`"
    } else if ast::CallExpr::can_cast(node.kind())
        || ast::MethodCallExpr::can_cast(node.kind())
        || ast::ArgList::can_cast(node.kind())
    {
        "an argument of a call"
    } else {
        "an expression ripr cannot see evaluated on every run"
    }
}

/// `argument` without one leading `*` when the rest is a plain identifier:
/// `.iter()` hands a `for_each` closure references, so its cells reach the
/// owner as `*q` (#14215). A literal cell is the same value through the
/// reference; any other `*` expression is returned unchanged.
pub(crate) fn dereferenced_identifier(argument: &str) -> &str {
    let text = argument.trim();
    match text.strip_prefix('*').map(str::trim_start) {
        Some(rest)
            if !rest.is_empty()
                && !rest.starts_with(|ch: char| ch.is_ascii_digit())
                && rest
                    .chars()
                    .all(|ch| crate::analysis::is_name_letter(ch) || ch == '_') =>
        {
            rest
        }
        _ => text,
    }
}

/// A `[rows].iter().for_each(|row| ..)` or `[rows].into_iter().for_each(..)`
/// statement over an inline array, the closure form of a `for` table
/// (#14215). Only the two direct spellings qualify: any other
/// adaptor between the array and `for_each` (`filter`, `take`, `skip`) may
/// leave rows unrun, so it is not a table.
struct ForEachTable {
    call: ast::MethodCallExpr,
    rows: ast::ArrayExpr,
}

/// Whether a closure `body` runs to its end on every call: no `return`,
/// `?`, `break`, `continue`, `yield`, inner closure or process exit that
/// could end the test (or the closure) after the first call or row. Macro
/// arguments are token trees, so the exits are also matched as tokens.
///
/// Every assertion under a closure asks this about the same body, so the last
/// answer is kept.
fn body_runs_to_completion(body: &ast::Expr) -> bool {
    thread_local! {
        static LAST_BODY: std::cell::RefCell<Option<(SyntaxNode, bool)>> =
            const { std::cell::RefCell::new(None) };
    }
    let known = LAST_BODY.with(|last| {
        last.borrow()
            .as_ref()
            .filter(|(read, _)| read == body.syntax())
            .map(|(_, runs)| *runs)
    });
    known.unwrap_or_else(|| {
        let runs = reads_no_early_end(body);
        LAST_BODY.with(|last| last.replace(Some((body.syntax().clone(), runs))));
        runs
    })
}

fn reads_no_early_end(body: &ast::Expr) -> bool {
    #[cfg(test)]
    BODY_END_SCANS.with(|count| count.set(count.get() + 1));
    if body.syntax().descendants().any(|node| {
        matches!(
            node.kind(),
            ra_ap_syntax::SyntaxKind::RETURN_EXPR
                | ra_ap_syntax::SyntaxKind::TRY_EXPR
                | ra_ap_syntax::SyntaxKind::BREAK_EXPR
                | ra_ap_syntax::SyntaxKind::CONTINUE_EXPR
                | ra_ap_syntax::SyntaxKind::YIELD_EXPR
                | ra_ap_syntax::SyntaxKind::CLOSURE_EXPR
        )
    }) {
        return false;
    }
    // Macro arguments are token trees, not parsed expressions, so an early
    // exit inside `assert_eq!(..)` is only visible as a token. A process
    // exit (`exit`, `abort`, any `process` path) after the first row's
    // assertion would end the test before the other rows run.
    if body.syntax().descendants_with_tokens().any(|element| {
        matches!(
            element.kind(),
            ra_ap_syntax::SyntaxKind::RETURN_KW
                | ra_ap_syntax::SyntaxKind::QUESTION
                | ra_ap_syntax::SyntaxKind::BREAK_KW
                | ra_ap_syntax::SyntaxKind::CONTINUE_KW
                | ra_ap_syntax::SyntaxKind::YIELD_KW
                | ra_ap_syntax::SyntaxKind::PIPE
                | ra_ap_syntax::SyntaxKind::PIPE2
        ) || element.as_token().is_some_and(|token| {
            token.kind() == ra_ap_syntax::SyntaxKind::IDENT
                && matches!(token.text(), "exit" | "abort" | "process")
        })
    }) {
        return false;
    }
    true
}

/// The table `closure` is the sole argument of, when `rows_hold` accepts
/// its rows and the closure is a plain one-parameter, non-nested closure
/// whose body cannot leave early: a `return`, `?`, `break`, `continue`,
/// `yield` or inner closure in the body refuses.
fn for_each_table(
    closure: &ast::ClosureExpr,
    rows_hold: impl Fn(&ast::ArrayExpr) -> bool,
) -> Option<ForEachTable> {
    if closure_parameters(closure) != Some(1) || closure.ret_type().is_some() {
        return None;
    }
    if !body_runs_to_completion(&closure.body()?) {
        return None;
    }
    let arguments = ast::ArgList::cast(closure.syntax().parent()?)?;
    if arguments.args().count() != 1 {
        return None;
    }
    let call = ast::MethodCallExpr::cast(arguments.syntax().parent()?)?;
    if call.name_ref()?.text() != "for_each" || call.generic_arg_list().is_some() {
        return None;
    }
    let ast::Expr::MethodCallExpr(adaptor) = call.receiver()? else {
        return None;
    };
    let adaptor_name = adaptor.name_ref()?;
    if !matches!(adaptor_name.text(), "iter" | "into_iter")
        || adaptor.generic_arg_list().is_some()
        || adaptor.arg_list()?.args().next().is_some()
    {
        return None;
    }
    let ast::Expr::ArrayExpr(rows) = adaptor.receiver()? else {
        return None;
    };
    rows_hold(&rows).then_some(ForEachTable { call, rows })
}

/// The literal call rows of a closure bound once with `let name = |a, b| ..;`
/// and then called only as direct top-level statements, `name(10, true);`
/// `name(9, false);`, each argument a scalar literal (#14215). The closure
/// runs once per call, like a `for` table over the same rows or a helper `fn`
/// called that way.
struct ClosureCallRows {
    /// The first call; every call is also required to run.
    call: ast::CallExpr,
    calls: Vec<ast::CallExpr>,
}

/// A scalar literal argument: a number or `bool` literal, or a negated
/// number. A `char`, byte or string cell is not one: the value readers do
/// not place those against a boundary, so a row of them could be credited
/// without reaching it.
fn scalar_literal(expression: &ast::Expr) -> bool {
    let numeric_or_bool = |literal: &ast::Literal| {
        matches!(
            literal.token().kind(),
            ra_ap_syntax::SyntaxKind::INT_NUMBER
                | ra_ap_syntax::SyntaxKind::FLOAT_NUMBER
                | ra_ap_syntax::SyntaxKind::TRUE_KW
                | ra_ap_syntax::SyntaxKind::FALSE_KW
        )
    };
    match expression {
        ast::Expr::Literal(literal) => numeric_or_bool(literal),
        ast::Expr::PrefixExpr(prefix) => {
            prefix.op_kind() == Some(ast::UnaryOp::Neg)
                && matches!(prefix.expr(), Some(ast::Expr::Literal(literal))
                if matches!(
                    literal.token().kind(),
                    ra_ap_syntax::SyntaxKind::INT_NUMBER | ra_ap_syntax::SyntaxKind::FLOAT_NUMBER
                ))
        }
        _ => false,
    }
}

/// The rows `closure` is called with, when it is established that it is a
/// non-capturing closure bound once, never passed away or rebound, whose
/// body cannot leave early, and whose every use is a top-level call
/// statement with one scalar literal per parameter. Anything else (no call,
/// a conditional call, a non-literal argument, an arity mismatch, a `mut`
/// binding, a capture, a nested closure) is not a table.
fn closure_call_rows(
    closure: &ast::ClosureExpr,
    function: &ast::Fn,
    first_return: Option<TextSize>,
) -> Option<ClosureCallRows> {
    let params = closure_parameters(closure)?;
    if params == 0 || closure.ret_type().is_some() {
        return None;
    }
    if !body_runs_to_completion(&closure.body()?) {
        return None;
    }
    let binding = ast::LetStmt::cast(closure.syntax().parent()?)?;
    if binding
        .initializer()
        .is_none_or(|expr| expr.syntax() != closure.syntax())
        || binding.let_else().is_some()
        || binding.ty().is_some()
        || binding
            .syntax()
            .children()
            .any(|node| ast::Attr::can_cast(node.kind()))
    {
        return None;
    }
    let scope = binding.syntax().parent()?;
    if !ast::StmtList::can_cast(scope.kind())
        || scope.parent().and_then(|block| block.parent()).as_ref() != Some(function.syntax())
    {
        return None;
    }
    let ast::Pat::IdentPat(pattern) = binding.pat()? else {
        return None;
    };
    if pattern.mut_token().is_some()
        || pattern.ref_token().is_some()
        || pattern.at_token().is_some()
    {
        return None;
    }
    let name = pattern.name()?.text().to_string();
    if name.starts_with("r#") {
        return None;
    }
    // Plain, distinct, non-raw parameter identifiers: a pattern parameter
    // could destructure a cell the column reader does not read.
    let mut parameter_names: Vec<String> = Vec::new();
    // `#[cfg]` on a parameter or an argument can drop one from each list and
    // shift which cell reaches which parameter, so any attribute refuses.
    if closure
        .param_list()?
        .syntax()
        .descendants()
        .any(|node| ast::Attr::can_cast(node.kind()))
    {
        return None;
    }
    for param in closure.param_list()?.params() {
        let ast::Pat::IdentPat(ident) = param.pat()? else {
            return None;
        };
        if ident.mut_token().is_some() || ident.ref_token().is_some() || ident.at_token().is_some()
        {
            return None;
        }
        let parameter = ident.name()?.text().to_string();
        if parameter.starts_with("r#") || parameter_names.contains(&parameter) {
            return None;
        }
        parameter_names.push(parameter);
    }
    // A local the body names that is not a parameter may be captured; any
    // identifier token the test binds elsewhere refuses (macro arguments
    // included), so the closure's meaning is its parameters alone.
    let locals: Vec<String> = function
        .syntax()
        .descendants()
        .filter(|node| node != function.syntax())
        .filter_map(|node| ast::AnyHasName::cast(node).and_then(|named| named.name()))
        .map(|bound| bound.text().trim_start_matches("r#").to_string())
        .collect();
    let body = closure.body()?;
    // A binding inside the body may shadow a parameter, `{ let q = 3;
    // assert_eq!(over(q), e) }`, so the cells passed for `q` would never
    // reach the owner, or shadow the owner itself, `{ use other::over; .. }`.
    // The parser does not see bindings inside macro arguments, so a binding
    // keyword or pattern token there refuses too.
    if body
        .syntax()
        .descendants()
        .any(|node| ast::AnyHasName::can_cast(node.kind()))
        || body
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .any(|token| {
                matches!(
                    token.text(),
                    "let"
                        | "for"
                        | "fn"
                        | "=>"
                        | "|"
                        | "match"
                        | "static"
                        | "const"
                        | "use"
                        | "extern"
                        | "mod"
                        | "impl"
                        | "macro_rules"
                        // A cast hides the value the owner receives:
                        // `over(q as u32)` with `q = -1`.
                        | "as"
                        // With `break` refused, a `loop` never ends, and a
                        // `while` may not either, so the later rows never run.
                        | "loop"
                        | "while"
                )
            })
    {
        return None;
    }
    if body
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.kind() == ra_ap_syntax::SyntaxKind::IDENT)
        .any(|token| {
            let text = token.text().trim_start_matches("r#");
            text == name
                || (locals.iter().any(|local| local == text)
                    && !parameter_names.iter().any(|parameter| parameter == text))
        })
    {
        return None;
    }
    // Each parameter is a whole argument, `over(q)` or `assert_eq!(.., e)`:
    // an operator or wrapper around it, `over(-q)`, `over(!q)` or
    // `over(*&q)`, hides the value the owner receives, so the cells would
    // not be the owner's inputs.
    let tokens: Vec<ra_ap_syntax::SyntaxToken> = body
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| !token.kind().is_trivia())
        .collect();
    for (index, token) in tokens.iter().enumerate() {
        let text = token.text().trim_start_matches("r#");
        if token.kind() != ra_ap_syntax::SyntaxKind::IDENT
            || !parameter_names.iter().any(|parameter| parameter == text)
        {
            continue;
        }
        let before = index
            .checked_sub(1)
            .and_then(|at| tokens.get(at))
            .map(|token| token.text());
        let after = tokens.get(index + 1).map(|token| token.text());
        if !matches!(before, Some("(" | ",")) || !matches!(after, Some(")" | ",")) {
            return None;
        }
    }
    // Any callee may end the process successfully (`finish(0)` with
    // `use std::process::exit as finish;`, or a helper that exits), so the
    // later rows would never run. The body holds one function call, the
    // owner's, and macros only from the standard assertion family.
    let mut function_calls = 0usize;
    for (index, token) in tokens.iter().enumerate() {
        let next = tokens.get(index + 1).map(|token| token.text());
        if token.kind() == ra_ap_syntax::SyntaxKind::IDENT && next == Some("!") {
            if !matches!(
                token.text(),
                "assert" | "assert_eq" | "assert_ne" | "matches"
            ) {
                return None;
            }
            continue;
        }
        if token.text() == "("
            && index
                .checked_sub(1)
                .and_then(|at| tokens.get(at))
                .is_some_and(|before| {
                    // `f(..)`, `f::<T>(..)`, and a callee written as an
                    // expression: `(finish)(0)`, `FNS[0](0)`, `{ f }(0)`.
                    before.kind() == ra_ap_syntax::SyntaxKind::IDENT
                        || matches!(before.text(), ">" | ")" | "]" | "}")
                })
        {
            function_calls += 1;
        }
    }
    if function_calls > 1 {
        return None;
    }
    if eager_path(binding.syntax().clone(), function, true, first_return).is_err() {
        return None;
    }
    // Every token naming the closure is its binding or a call statement
    // below: aliases, shadowing, macro arguments, passing it away, mutation
    // and capture are all unestablished.
    // The test's own name is not a use of the closure.
    let test_name = function.name().map(|own| own.syntax().text_range());
    let mentions = function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| test_name.is_none_or(|range| !range.contains_range(token.text_range())))
        .filter(|token| token.text().trim_start_matches("r#") == name)
        .count();
    let calls: Vec<ast::CallExpr> = scope
        .children()
        .filter_map(ast::ExprStmt::cast)
        .filter(|statement| {
            statement.syntax().text_range().start() >= binding.syntax().text_range().end()
        })
        .filter_map(|statement| match statement.expr()? {
            ast::Expr::CallExpr(call) => Some(call),
            _ => None,
        })
        .filter(|call| {
            matches!(call.expr(), Some(ast::Expr::PathExpr(path))
                if path.syntax().text().to_string() == name)
        })
        .collect();
    if calls.is_empty() || mentions != 1 + calls.len() {
        return None;
    }
    for call in &calls {
        let arguments: Vec<ast::Expr> = call.arg_list()?.args().collect();
        if arguments.len() != params
            || !arguments.iter().all(scalar_literal)
            || call
                .syntax()
                .children()
                .any(|node| ast::Attr::can_cast(node.kind()))
            || call
                .arg_list()?
                .syntax()
                .descendants()
                .any(|node| ast::Attr::can_cast(node.kind()))
            || eager_path(call.syntax().clone(), function, true, first_return).is_err()
        {
            return None;
        }
    }
    let call = calls.first()?.clone();
    Some(ClosureCallRows { call, calls })
}

/// The values a constant-row table gives `name` (RIPR-SPEC-0186, #5328):
/// one cell per row when `name`'s only binding in the test function
/// `fn_text` is a plain identifier in the pattern of an unlabeled `for`
/// over a constant-row table, either the whole pattern (`for x in [..]`) or
/// one field of a flat tuple pattern (`for (x, want) in [..]`). Each row
/// must be a tuple of the pattern's arity. `None` when any part is not
/// established.
pub(crate) fn constant_table_column(fn_text: &str, name: &str) -> Option<Vec<String>> {
    table_column(fn_text, name, None, constant_rows)?
        .cells
        .into_iter()
        .collect()
}

/// [`constant_table_column`] for a loop that opens with one skip guard,
/// `if SKIPPED.contains(&row_key) { continue; }`, over a `const SKIPPED:
/// &[&str]` of plain string literals declared once in `module_source`
/// (RIPR-SPEC-0229 decision 7): the cells of the rows the guard lets
/// through, so a listed row never counts as run. `None` when any part is
/// not established, including when the loop holds no such guard.
pub(crate) fn skipping_table_column(
    fn_text: &str,
    name: &str,
    module_source: &str,
) -> Option<Vec<String>> {
    let column = table_column(fn_text, name, Some(module_source), constant_rows)?;
    column.guarded.then_some(())?;
    column.cells.into_iter().collect()
}

/// [`constant_table_column`], but only when the table's loop body holds
/// byte offset `at` of `fn_text` (#7969): a call outside the loop that
/// names the column reads some other `name`, such as a module `const`.
pub(crate) fn constant_table_column_around(
    fn_text: &str,
    name: &str,
    at: usize,
) -> Option<Vec<String>> {
    let column = table_column(fn_text, name, None, constant_rows)?;
    column.body.contains(&at).then_some(())?;
    column.cells.into_iter().collect()
}

/// [`constant_table_column`] for a reading that only asks which values each
/// row gives the call, not how often it runs (#20229): the loop body may
/// also hold `for _ in [<literals>] { .. }` loops around the call. Such a
/// loop binds nothing and runs its body once or more for every row, so the
/// call still sees every row's cell and no other value.
pub(crate) fn repeated_table_column(fn_text: &str, name: &str) -> Option<Vec<String>> {
    table_column_with(fn_text, name, None, constant_rows, true)?
        .cells
        .into_iter()
        .collect()
}

/// The header of each unlabeled `for _ in [<literals>]` loop inside `body`,
/// from its `for` to the end of the array: a loop that binds no name and
/// whose non-empty array of plain literals runs the body at least once.
/// What the loop's own body holds is not covered.
fn repeat_loop_headers(body: &ast::Expr) -> Vec<ra_ap_syntax::TextRange> {
    body.syntax()
        .descendants()
        .filter_map(ast::ForExpr::cast)
        .filter_map(|repeat| {
            if repeat.label().is_some() || !matches!(repeat.pat()?, ast::Pat::WildcardPat(_)) {
                return None;
            }
            let ast::Expr::ArrayExpr(array) = repeat.iterable()? else {
                return None;
            };
            let mut cells = array.exprs().peekable();
            cells.peek()?;
            // `[#[cfg(any())] 0]` is empty once compiled.
            let attributed = array
                .syntax()
                .descendants()
                .any(|node| ast::Attr::can_cast(node.kind()));
            if attributed
                || array.semicolon_token().is_some()
                || !cells.all(|cell| matches!(cell, ast::Expr::Literal(_)))
            {
                return None;
            }
            Some(ra_ap_syntax::TextRange::new(
                repeat.for_token()?.text_range().start(),
                array.syntax().text_range().end(),
            ))
        })
        .collect()
}

/// Cells supplied to an input, including opaque rows alongside readable
/// ones. An opaque tuple supplies no readable cell at the requested position.
pub(crate) fn table_input_column_around<'a>(
    fn_text: &str,
    name: &str,
    at: usize,
    source: impl Fn() -> Option<&'a str>,
) -> Option<Vec<Option<String>>> {
    let column = table_column(fn_text, name, None, |rows| {
        if !non_empty_rows(rows) {
            return false;
        }
        // No iteration runs until the entire array has been constructed.
        // A call in any cell can exit the process, even after a literal row.
        let scope = std::cell::OnceCell::new();
        let local_test = || {
            scope
                .get_or_init(|| {
                    let file = source()?;
                    let mut matches = file.match_indices(fn_text.trim());
                    let (offset, _) = matches.next()?;
                    if matches.next().is_some() {
                        return None;
                    }
                    let parse = super::parse_clean_source_file_memoized(file)?;
                    let token = parse
                        .tree()
                        .syntax()
                        .token_at_offset(TextSize::try_from(offset).ok()?)
                        .right_biased()?;
                    token.parent_ancestors().find_map(ast::Fn::cast)
                })
                .as_ref()
        };
        rows.exprs()
            .all(|row| input_row_completes(&row, &local_test, true))
    })?;
    column.body.contains(&at).then_some(column.cells)
}

/// Whether a table's row pattern binds `name` around byte offset `at`,
/// whatever its rows hold. Such an input comes from the rows even when
/// they are not readable, so no other binding of the name supplies it.
pub(crate) fn table_binds_input_around(fn_text: &str, name: &str, at: usize) -> bool {
    table_column(fn_text, name, None, |_| true).is_some_and(|column| column.body.contains(&at))
}

/// A bare nullary helper may supply an unread input, but its call cannot
/// hide a diverging array initializer when the sole sibling definition has
/// only a literal tail. A plain local holding a tuple can supply a row too.
fn input_row_completes<'a>(
    row: &ast::Expr,
    local_test: &impl Fn() -> Option<&'a ast::Fn>,
    allow_local: bool,
) -> bool {
    match row {
        ast::Expr::Literal(_) => true,
        ast::Expr::ParenExpr(paren) => paren
            .expr()
            .is_some_and(|inner| input_row_completes(&inner, local_test, allow_local)),
        ast::Expr::TupleExpr(tuple) => tuple
            .fields()
            .all(|expr| input_row_completes(&expr, local_test, allow_local)),
        ast::Expr::PrefixExpr(prefix) => {
            prefix.op_kind() == Some(ast::UnaryOp::Neg)
                && matches!(prefix.expr(), Some(ast::Expr::Literal(_)))
        }
        ast::Expr::CallExpr(call) => {
            if !call
                .arg_list()
                .is_some_and(|list| list.args().next().is_none())
            {
                return false;
            }
            let Some((test, name)) =
                local_test().zip(call.expr().and_then(|callee| single_name(&callee)))
            else {
                return false;
            };
            if test.syntax().descendants().any(|node| {
                ast::Use::can_cast(node.kind())
                    || ast::MacroCall::cast(node.clone()).is_some_and(|call| {
                        macro_takes_binding(&call, name.trim_start_matches("r#"))
                    })
                    || ast::AnyHasName::cast(node)
                        .and_then(|named| named.name())
                        .is_some_and(|bound| {
                            bound.text().trim_start_matches("r#") == name.trim_start_matches("r#")
                        })
            }) {
                return false;
            }
            let Some(scope) = test.syntax().parent() else {
                return false;
            };
            let mut helpers = scope
                .children()
                .filter_map(ast::Fn::cast)
                .filter(|function| {
                    function.name().is_some_and(|bound| {
                        bound.text().trim_start_matches("r#") == name.trim_start_matches("r#")
                    })
                });
            let Some(helper) = helpers.next() else {
                return false;
            };
            if helpers.next().is_some() || helper.attrs().next().is_some() {
                return false;
            }
            helper
                .body()
                .and_then(|body| body.stmt_list())
                .is_some_and(|list| {
                    list.statements().next().is_none()
                        && list.tail_expr().is_some_and(|tail| {
                            constant_value(&tail)
                                && !tail.syntax().descendants().any(|node| {
                                    ast::CallExpr::can_cast(node.kind())
                                        || ast::MacroCall::can_cast(node.kind())
                                        || ast::PathExpr::can_cast(node.kind())
                                })
                        })
                })
        }
        ast::Expr::PathExpr(_) if allow_local => {
            let Some((test, name)) = local_test().zip(single_name(row)) else {
                return false;
            };
            if test
                .syntax()
                .descendants()
                .filter_map(ast::MacroCall::cast)
                .any(|call| macro_takes_binding(&call, name.trim_start_matches("r#")))
            {
                return false;
            }
            if test
                .syntax()
                .descendants()
                .filter_map(|node| ast::AnyHasName::cast(node)?.name())
                .filter(|bound| {
                    bound.text().trim_start_matches("r#") == name.trim_start_matches("r#")
                })
                .count()
                != 1
            {
                return false;
            }
            let mut bindings = test
                .syntax()
                .descendants()
                .filter_map(ast::LetStmt::cast)
                .filter(|binding| {
                    matches!(binding.pat(), Some(ast::Pat::IdentPat(p)) if p.mut_token().is_none()
                    && p.name().is_some_and(|bound| bound.text().trim_start_matches("r#") == name.trim_start_matches("r#")))
                });
            let Some(binding) = bindings.next() else {
                return false;
            };
            bindings.next().is_none()
                && binding
                    .initializer()
                    .is_some_and(|init| input_row_completes(&init, local_test, false))
        }
        _ => false,
    }
}

/// A preceding statement macro may introduce a binding named by an argument.
pub(crate) fn earlier_macro_takes_binding(body: &str, name: &str, at: usize) -> bool {
    let Some(parse) = super::parse_clean_source_file_memoized(body) else {
        return true;
    };
    parse
        .tree()
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .any(|call| {
            usize::from(call.syntax().text_range().end()) <= at && macro_takes_binding(&call, name)
        })
}

fn macro_takes_binding(call: &ast::MacroCall, name: &str) -> bool {
    let path = call
        .path()
        .map(|path| path.syntax().text().to_string().replace(' ', ""));
    if path.as_deref().is_some_and(|path| {
        let path = path.strip_prefix("::").unwrap_or(path);
        let leaf = path
            .strip_prefix("std::")
            .or_else(|| path.strip_prefix("core::"))
            .unwrap_or(path);
        matches!(
            leaf,
            "assert"
                | "assert_eq"
                | "assert_ne"
                | "debug_assert"
                | "debug_assert_eq"
                | "debug_assert_ne"
        )
    }) {
        return false;
    }
    call.token_tree().is_some_and(|args| {
        args.syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .any(|token| token.text().trim_start_matches("r#") == name)
    })
}

struct TableColumn {
    cells: Vec<Option<String>>,
    body: std::ops::Range<usize>,
    guarded: bool,
}

/// The column, the byte range of its loop body, and whether a skip guard
/// filtered the rows. `module_source` admits the one guard shape
/// [`skipping_table_column`] reads; without it any `if` or `continue` in the
/// body refuses the table.
fn table_column(
    fn_text: &str,
    name: &str,
    module_source: Option<&str>,
    rows_hold: impl Fn(&ast::ArrayExpr) -> bool,
) -> Option<TableColumn> {
    table_column_with(fn_text, name, module_source, rows_hold, false)
}

/// [`table_column`], with `repeats` admitting inner loops that run their
/// body at least once for every row ([`repeat_loop_headers`]).
fn table_column_with(
    fn_text: &str,
    name: &str,
    module_source: Option<&str>,
    rows_hold: impl Fn(&ast::ArrayExpr) -> bool,
    repeats: bool,
) -> Option<TableColumn> {
    // Most tests hold no `for` at all; skip the parse for them.
    // A closure bound with `let` and called with literal rows holds a `|`.
    let (bound_name, _) = split_access(name)?;
    if !(fn_text.contains("for") || fn_text.contains('|')) || !fn_text.contains(bound_name) {
        return None;
    }
    // Asked for every argument name of a test: settle an unbound or rebound
    // name from the shared reading before walking the test again. A second
    // binding may repeat the column (`let a = *a;`).
    if !matches!(
        super::fn_name_binding_count(fn_text, bound_name),
        Some(1 | 2)
    ) {
        return None;
    }
    let parse = parse_clean_source_file(fn_text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let part = row_part(&function, name)?;
    let table = &part.table;
    if !table.binds(&part.pattern) || table.labeled() {
        return None;
    }
    // A called closure's parameters are columns only as plain identifiers.
    if matches!(table, RowTable::Called(_)) && !part.is_whole() {
        return None;
    }
    let row_keys = table.row_keys();
    // Every row reaches the call only when nothing in the body leaves an
    // iteration early or runs code for some rows alone:
    // `{ assert_eq!(gate(cents), 99); break; }` runs the first row alone,
    // and `if let Some(want) = want { assert_eq!(gate(cents), want) }` skips
    // the `None` rows. Tokens, so control flow inside a macro counts too; a
    // `|` may open a closure that never runs, and `&&` or `||` may skip the
    // call on its right.
    let body = table.body()?;
    let guard = match (&body, module_source) {
        (ast::Expr::BlockExpr(block), Some(source)) => skip_guard(block, &row_keys, source),
        _ => None,
    };
    let guard_range = guard.as_ref().map(|found| found.range);
    // A last statement that leaves the loop ends the rows there.
    let stop = early_stop(&function, table);
    let stop_range = stop.as_ref().map(|found| found.range);
    let repeat_headers = if repeats {
        repeat_loop_headers(&body)
    } else {
        Vec::new()
    };
    if body
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            ![guard_range, stop_range]
                .iter()
                .flatten()
                .any(|range| range.contains_range(token.text_range()))
        })
        .filter(|token| {
            !repeat_headers
                .iter()
                .any(|range| range.contains_range(token.text_range()))
        })
        .any(|token| {
            matches!(
                token.text(),
                "break"
                    | "continue"
                    | "return"
                    | "if"
                    | "match"
                    | "while"
                    | "loop"
                    | "for"
                    | "|"
                    | "||"
                    | "&&"
                    // `?` leaves the test on an error, so later rows may not run.
                    | "?"
            )
        })
    {
        return None;
    }
    // The parser does not see bindings inside macro arguments, so a macro
    // that names the column next to a closure, `let`, `for`, `fn` or match
    // arm may rebind it there (`[50].map(|cents| gate(cents))`).
    if function
        .syntax()
        .descendants()
        .filter_map(ast::TokenTree::cast)
        .any(|tree| {
            let tokens: Vec<String> = tree
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
                .map(|token| token.text().to_string())
                .collect();
            tokens.iter().any(|token| {
                part.names
                    .iter()
                    .any(|name| token.trim_start_matches("r#") == name)
            }) && tokens
                .iter()
                .any(|token| matches!(token.as_str(), "|" | "let" | "for" | "fn" | "=>"))
        })
    {
        return None;
    }
    let range = body.syntax().text_range();
    if reads_only_block_imports(&function, bound_name, &part.pattern, range) {
        return None;
    }
    let body_range = usize::from(range.start())..usize::from(range.end());
    if let RowTable::Called(closure) = table {
        let column = column_of_call_rows(closure, &function, &part.pattern)?;
        return Some(TableColumn {
            cells: column.into_iter().map(Some).collect(),
            body: body_range,
            guarded: false,
        });
    }
    let rows = table.rows(&function, rows_hold)?;
    let rows: Vec<ast::Expr> = rows.exprs().collect();
    let run = match &stop {
        Some(stop) => stop.rows_run(&rows)?,
        None => rows.len(),
    };
    let mut column = Vec::new();
    for row in rows.iter().take(run) {
        let skipped = match &guard {
            Some(found) => found.skips(&field_text(row, found.position)?)?,
            None => false,
        };
        if !skipped {
            column.push(part.cell(row));
        }
    }
    Some(TableColumn {
        cells: column,
        body: body_range,
        guarded: guard.is_some(),
    })
}

/// #20274: whether the test reads `name` only as something a block imports:
/// every use of it besides the row `pattern` lies outside the row body
/// `body`, inside a block holding an explicit `use` that binds it
/// (`{ use k::x; assert_eq!(cut(x), 3); } for x in [0, 1] {}`). The rows
/// then supply none of those reads. A glob, a conditional import, a macro
/// handed the name (it may bind it) or any other read answers no.
fn reads_only_block_imports(
    function: &ast::Fn,
    name: &str,
    pattern: &SyntaxNode,
    body: ra_ap_syntax::TextRange,
) -> bool {
    let name = name.trim_start_matches("r#");
    if function
        .syntax()
        .descendants()
        .filter_map(ast::MacroCall::cast)
        .any(|call| macro_takes_binding(&call, name))
    {
        return false;
    }
    let imported = |token: &SyntaxToken| {
        token.parent_ancestors().any(|node| {
            ast::StmtList::can_cast(node.kind())
                && node.children().filter_map(ast::Use::cast).any(|item| {
                    !use_may_be_compiled_out(&item)
                        && item
                            .use_tree()
                            .is_some_and(|tree| use_tree_binds_name(&tree, name))
                })
        })
    };
    let mut reads = function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.text().trim_start_matches("r#") == name)
        .filter(|token| !pattern.text_range().contains_range(token.text_range()))
        .filter(|token| {
            !token
                .parent_ancestors()
                .any(|node| ast::Use::can_cast(node.kind()))
        })
        .peekable();
    reads.peek().is_some()
        && reads.all(|token| !body.contains_range(token.text_range()) && imported(&token))
}

/// The literal cells the call statements of a [`closure_call_rows`] closure
/// pass for the parameter `pattern` binds.
///
/// Reads the column without the first-return check: crediting still goes
/// through `eager_path`, which refuses a call after an early return, the same
/// dependency the `for` table column has.
fn column_of_call_rows(
    closure: &ast::ClosureExpr,
    function: &ast::Fn,
    pattern: &SyntaxNode,
) -> Option<Vec<String>> {
    let index = closure
        .param_list()?
        .params()
        .position(|param| param.pat().is_some_and(|pat| pat.syntax() == pattern))?;
    let rows = closure_call_rows(closure, function, None)?;
    rows.calls
        .iter()
        .map(|call| {
            call.arg_list()?
                .args()
                .nth(index)
                .map(|cell| cell.syntax().text().to_string())
        })
        .collect()
}

/// What runs a body once per row of a literal array: a `for` loop or the
/// closure of a [`for_each_table`] (#14215).
enum RowTable {
    For(ast::ForExpr),
    ForEach(ast::ClosureExpr),
    /// A closure bound with `let` and called with literal rows
    /// ([`closure_call_rows`]).
    Called(ast::ClosureExpr),
}

impl RowTable {
    /// The table whose row pattern is held by `node`: the `for` itself, or
    /// the closure parameter of a `for_each` table.
    fn of(node: &SyntaxNode) -> Option<Self> {
        let holder = match ast::RefPat::cast(node.clone()) {
            Some(row) if row.mut_token().is_none() => node.parent()?,
            _ => node.clone(),
        };
        if let Some(table) = ast::ForExpr::cast(holder) {
            return Some(Self::For(table));
        }
        let param = ast::Param::cast(node.clone())?;
        let closure = ast::ClosureExpr::cast(param.syntax().parent()?.parent()?)?;
        if ast::LetStmt::can_cast(closure.syntax().parent()?.kind()) {
            return Some(Self::Called(closure));
        }
        Some(Self::ForEach(closure))
    }

    /// The row pattern, without the `&` of a table read by reference
    /// (`for &(input, want) in &rows`).
    fn pat(&self) -> Option<ast::Pat> {
        match self {
            Self::For(table) => match table.pat()? {
                ast::Pat::RefPat(row) if row.mut_token().is_none() => row.pat(),
                row => Some(row),
            },
            Self::ForEach(closure) => closure.param_list()?.params().next()?.pat(),
            // Each parameter is its own column; see `column_of_call_rows`.
            Self::Called(_) => None,
        }
    }

    /// Whether `pattern` is bound by this table's row pattern.
    fn binds(&self, pattern: &SyntaxNode) -> bool {
        match self {
            Self::Called(closure) => closure.param_list().is_some_and(|list| {
                list.syntax()
                    .text_range()
                    .contains_range(pattern.text_range())
            }),
            _ => self.pat().is_some_and(|pat| {
                pat.syntax()
                    .text_range()
                    .contains_range(pattern.text_range())
            }),
        }
    }

    fn labeled(&self) -> bool {
        matches!(self, Self::For(table) if table.label().is_some())
    }

    /// The expression run once per row.
    fn body(&self) -> Option<ast::Expr> {
        match self {
            Self::For(table) => table.loop_body().map(ast::Expr::BlockExpr),
            Self::ForEach(closure) | Self::Called(closure) => closure.body(),
        }
    }

    fn rows(
        &self,
        function: &ast::Fn,
        rows_hold: impl Fn(&ast::ArrayExpr) -> bool,
    ) -> Option<ast::ArrayExpr> {
        match self {
            Self::For(table) => row_array(table, function, rows_hold),
            Self::ForEach(closure) => for_each_table(closure, rows_hold).map(|table| table.rows),
            Self::Called(_) => None,
        }
    }

    /// The names of a flat row pattern and the field each one binds, `None`
    /// for a name of the whole row.
    fn row_keys(&self) -> Vec<(String, Option<usize>)> {
        let key = |field: &ast::Pat, at| match field {
            ast::Pat::IdentPat(bound) => bound.name().map(|name| (name.text().to_string(), at)),
            _ => None,
        };
        match self.pat() {
            Some(ast::Pat::TuplePat(tuple)) => tuple
                .fields()
                .enumerate()
                .filter_map(|(at, field)| key(&field, Some(at)))
                .collect(),
            Some(whole) => key(&whole, None).into_iter().collect(),
            None => Vec::new(),
        }
    }
}

/// A loop body's opening `if SKIPPED.contains(&key) { continue; }`.
struct SkipGuard {
    /// The guard statement's range, left out of the early-exit scan.
    range: ra_ap_syntax::TextRange,
    /// The tuple position of `key`, `None` when the pattern is `key` alone.
    position: Option<usize>,
    /// The skipped cells, plain string literals.
    skipped: Vec<String>,
}

impl SkipGuard {
    /// Whether the row whose key cell is `cell` is skipped; `None` when the
    /// cell is not a plain string literal and so cannot be compared.
    fn skips(&self, cell: &str) -> Option<bool> {
        plain_string_literal(cell)?;
        Some(self.skipped.iter().any(|listed| listed == cell))
    }
}

/// A `"..."` literal with no escape, so equal text is equal value.
fn plain_string_literal(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('"')?.strip_suffix('"')?;
    (!inner.contains(['"', '\\'])).then_some(inner)
}

/// The guard `if SKIPPED.contains(&key) { continue; }` as the first
/// statement of `body`, `key` bound by the loop pattern and `SKIPPED` a
/// `const &[&str]` of plain string literals declared once in `source` and
/// named by no `use`.
fn skip_guard(
    body: &ast::BlockExpr,
    row_keys: &[(String, Option<usize>)],
    source: &str,
) -> Option<SkipGuard> {
    let statements = body.stmt_list()?;
    let first = statements.statements().next()?;
    let ast::Stmt::ExprStmt(statement) = first else {
        return None;
    };
    let ast::Expr::IfExpr(branch) = statement.expr()? else {
        return None;
    };
    if branch.else_branch().is_some() {
        return None;
    }
    let ast::Expr::MethodCallExpr(call) = branch.condition()? else {
        return None;
    };
    if call.name_ref()?.text() != "contains" || call.generic_arg_list().is_some() {
        return None;
    }
    let mut arguments = call.arg_list()?.args();
    let ast::Expr::RefExpr(reference) = arguments.next()? else {
        return None;
    };
    if arguments.next().is_some() || reference.mut_token().is_some() {
        return None;
    }
    let key = single_name(&reference.expr()?)?;
    let list = single_name(&call.receiver()?)?;
    let position = row_keys
        .iter()
        .find(|(bound, _)| *bound == key)
        .map(|(_, position)| *position)?;
    let then = branch.then_branch()?;
    let only = then.stmt_list()?;
    if only.tail_expr().is_some() {
        return None;
    }
    let mut inside = only.statements();
    let ast::Stmt::ExprStmt(exit) = inside.next()? else {
        return None;
    };
    if inside.next().is_some()
        || !matches!(exit.expr()?, ast::Expr::ContinueExpr(ref jump) if jump.lifetime().is_none())
    {
        return None;
    }
    Some(SkipGuard {
        range: statement.syntax().text_range(),
        position,
        skipped: skip_list(source, &list)?,
    })
}

/// `name` when `expr` is a bare, unqualified identifier path.
fn single_name(expr: &ast::Expr) -> Option<String> {
    let ast::Expr::PathExpr(path) = expr else {
        return None;
    };
    let path = path.path()?;
    (path.qualifier().is_none() && path.segment()?.generic_arg_list().is_none())
        .then(|| {
            path.segment()?
                .name_ref()
                .map(|name| name.text().to_string())
        })
        .flatten()
}

/// The string literals of `const NAME: &[&str] = &[..];` when `source`
/// declares `NAME` exactly once, with no attribute, and no `use` names it.
fn skip_list(source: &str, name: &str) -> Option<Vec<String>> {
    let parse = parse_clean_source_file(source)?;
    let tree = parse.tree();
    let mut declarations = tree
        .syntax()
        .descendants()
        .filter_map(ast::AnyHasName::cast)
        .filter(|named| named.name().is_some_and(|bound| bound.text() == name));
    let declaration = ast::Const::cast(declarations.next()?.syntax().clone())?;
    // A glob import may bring in another module's `name`, and this reads the
    // file's only declaration, so any glob but `super::*` inside an inline
    // `mod` (which re-exports this file's own names) leaves the binding open.
    let globbed = tree
        .syntax()
        .descendants()
        .filter_map(ast::Use::cast)
        .any(|item| {
            let inline_super = item.syntax().ancestors().skip(1).any(|node| {
                ast::Module::cast(node).is_some_and(|module| module.item_list().is_some())
            }) && item.use_tree().is_some_and(|tree| {
                tree.syntax()
                    .text()
                    .to_string()
                    .split_whitespace()
                    .collect::<String>()
                    == "super::*"
            });
            !inline_super
                && item.syntax().descendants().any(|node| {
                    ast::UseTree::cast(node).is_some_and(|inner| inner.star_token().is_some())
                })
        });
    if globbed
        || declarations.next().is_some()
        || declaration
            .syntax()
            .children()
            .any(|node| ast::Attr::can_cast(node.kind()))
        || tree
            .syntax()
            .descendants()
            .filter_map(ast::Use::cast)
            .any(|item| {
                item.syntax()
                    .descendants()
                    .filter_map(ast::NameRef::cast)
                    .any(|used| used.text() == name)
            })
    {
        return None;
    }
    let ast::Expr::RefExpr(reference) = declaration.body()? else {
        return None;
    };
    let ast::Expr::ArrayExpr(items) = reference.expr()? else {
        return None;
    };
    if items.semicolon_token().is_some() {
        return None;
    }
    items
        .exprs()
        .map(|item| {
            let text = item.syntax().text().to_string();
            plain_string_literal(&text)?;
            Some(text)
        })
        .collect()
}

/// Every leaf is a literal, a variant or tuple-struct constructor, or a
/// literal `vec!`, so no expected value comes from calling the owner.
fn constant_rows(rows: &ast::ArrayExpr) -> bool {
    non_empty_rows(rows) && rows.exprs().all(|row| constant_value(&row))
}

/// Whether `rows` is a non-empty list array whose rows reach the loop: no
/// row holds a loop or a call that names a process exit (`exit`, `abort`
/// or any path through `process`, as `std::process::exit(0)` ends the test
/// before the loop starts). Other calls are admitted as they are in a
/// statement before the assertion: a call that panics fails the test, and
/// the expected-value check keeps a row holding the owner's own output from
/// counting as a discriminator ([`opaque_row_names`]). An alias of a
/// process exit in a row is not recognised, as in a `let` initializer.
fn rows_reach_the_loop(rows: &ast::ArrayExpr) -> bool {
    non_empty_rows(rows)
        && !rows.syntax().descendants().any(|node| {
            ast::LoopExpr::can_cast(node.kind())
                || ast::WhileExpr::can_cast(node.kind())
                || ast::ForExpr::can_cast(node.kind())
                || ast::CallExpr::cast(node)
                    .and_then(|call| call.expr())
                    .is_some_and(|callee| {
                        let path: String = callee
                            .syntax()
                            .text()
                            .to_string()
                            .split_whitespace()
                            .collect();
                        let leaf = path.rsplit("::").next().unwrap_or(&path);
                        matches!(leaf, "exit" | "abort")
                            || path.split("::").any(|segment| segment == "process")
                    })
        })
}

/// The names a test binds from loop rows that are not constant: every name
/// in the pattern of a `for` whose body [`eager_path`] admits over rows
/// that are not constant, and every name a `let` inside such
/// a loop's body binds. A row may hold the owner's own output (`const
/// EXPECTED: u32 = weight(4);` in `for want in [EXPECTED]`), so the
/// owner-return pin refuses an expected operand naming one of them; a
/// constant-row table's names stay readable (#14116).
pub(crate) fn opaque_row_names(fn_text: &str) -> Vec<String> {
    if !fn_text.contains("for") {
        return Vec::new();
    }
    let Some(parse) = parse_clean_source_file(fn_text) else {
        return Vec::new();
    };
    let Some(function) = parse.tree().syntax().descendants().find_map(ast::Fn::cast) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for table in function
        .syntax()
        .descendants()
        .filter_map(ast::ForExpr::cast)
    {
        if (row_array(&table, &function, rows_reach_the_loop).is_none()
            && !literal_range::iterates_non_empty_literal_range(&table))
            || row_array(&table, &function, constant_rows).is_some()
        {
            continue;
        }
        let pattern = table.pat().map(|pat| pat.syntax().clone());
        let lets = table
            .loop_body()
            .into_iter()
            .flat_map(|body| body.syntax().descendants().filter_map(ast::LetStmt::cast))
            .filter_map(|binding| binding.pat().map(|pat| pat.syntax().clone()));
        for scope in pattern.into_iter().chain(lets) {
            names.extend(
                scope
                    .descendants()
                    .filter_map(ast::IdentPat::cast)
                    .filter_map(|ident| ident.name())
                    .map(|name| name.text().trim_start_matches("r#").to_string()),
            );
        }
    }
    names
}

/// Whether `rows` is a list array with at least one element that no
/// attribute can remove: `[#[cfg(any())] (4, 0)]` is an empty array, so an
/// attribute anywhere in the rows refuses, as does a repeat array
/// (`[r; n]`, whose count may be zero).
fn non_empty_rows(rows: &ast::ArrayExpr) -> bool {
    !rows
        .syntax()
        .descendants()
        .any(|node| ast::Attr::can_cast(node.kind()))
        && rows.semicolon_token().is_none()
        && rows.exprs().next().is_some()
}

fn constant_value(value: &ast::Expr) -> bool {
    match value {
        ast::Expr::Literal(_) => true,
        ast::Expr::PrefixExpr(prefix) => {
            prefix.op_kind() == Some(ast::UnaryOp::Neg)
                && matches!(prefix.expr(), Some(ast::Expr::Literal(_)))
        }
        ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(|expr| constant_value(&expr)),
        ast::Expr::RefExpr(reference) => {
            reference.mut_token().is_none()
                && reference.raw_token().is_none()
                && reference.expr().is_some_and(|expr| constant_value(&expr))
        }
        ast::Expr::TupleExpr(tuple) => tuple.fields().all(|field| constant_value(&field)),
        ast::Expr::ArrayExpr(items) => {
            items.semicolon_token().is_none() && items.exprs().all(|item| constant_value(&item))
        }
        ast::Expr::PathExpr(path) => path.path().is_some_and(|path| variant_path(&path)),
        ast::Expr::CallExpr(call) => {
            matches!(call.expr(), Some(ast::Expr::PathExpr(callee))
                if callee.path().is_some_and(|path| variant_path(&path)))
                && call
                    .arg_list()
                    .is_some_and(|args| args.args().all(|arg| constant_value(&arg)))
        }
        // `vec!` is matched by name; a workspace rebinding of it is refused
        // by the trusted-macro binding check every admitted test passes.
        ast::Expr::MacroExpr(expression) => expression.macro_call().is_some_and(|call| {
            call.path()
                .is_some_and(|path| path.syntax().text() == "vec")
                && call.token_tree().is_some_and(|tree| {
                    tree.syntax()
                        .descendants_with_tokens()
                        .filter_map(|element| element.into_token())
                        .filter(|token| !token.kind().is_trivia())
                        .all(|token| {
                            token.kind().is_literal()
                                || matches!(token.text(), "[" | "]" | "(" | ")" | "," | "-" | "&")
                        })
                })
        }),
        _ => false,
    }
}

/// `None`, `Some`, `Ok`, `Err`, or a qualified `Type::Variant` whose
/// segments are all CamelCase: a variant or constructor by convention. A
/// bare CamelCase name may be a `fn` or `const` that calls the owner, and a
/// SCREAMING_CASE `const` may be computed by the owner, so both are refused.
fn variant_path(path: &ast::Path) -> bool {
    let segments: Vec<_> = path.segments().collect();
    let names: Option<Vec<String>> = segments
        .iter()
        .map(|segment| {
            (segment.generic_arg_list().is_none())
                .then(|| segment.name_ref().map(|name| name.text().to_string()))
                .flatten()
        })
        .collect();
    let Some(names) = names else {
        return false;
    };
    let camel = |text: &str| {
        text.starts_with(|c: char| c.is_ascii_uppercase())
            && text.chars().any(|c| c.is_ascii_lowercase())
            && text != "Self"
    };
    match names.as_slice() {
        [single] => matches!(single.as_str(), "None" | "Some" | "Ok" | "Err"),
        [] => false,
        qualified => qualified.iter().all(|name| camel(name)),
    }
}

/// A closure that takes no arguments and is not `async`, `const`, `gen` or
/// attributed, so calling it runs its body once.
fn plain_closure(closure: &ast::ClosureExpr) -> bool {
    closure_parameters(closure) == Some(0)
}

/// The parameter count of a closure that is not `async`, `const`, `gen` or
/// attributed; `None` for any of those.
fn closure_parameters(closure: &ast::ClosureExpr) -> Option<usize> {
    (closure.async_token().is_none()
        && closure.const_token().is_none()
        && closure.gen_token().is_none()
        && !closure
            .syntax()
            .children()
            .any(|node| ast::Attr::can_cast(node.kind())))
    .then(|| closure.param_list().map(|params| params.params().count()))
    .flatten()
}

/// The closure expression with any wrapping parentheses.
fn unparenthesized(closure: &ast::ClosureExpr) -> SyntaxNode {
    let mut expression = closure.syntax().clone();
    while let Some(parent) = expression
        .parent()
        .filter(|node| ast::ParenExpr::can_cast(node.kind()))
    {
        expression = parent;
    }
    expression
}

/// The item a `std::thread::<item>` path names, when nothing in this file
/// can make the path mean something else. Names are not resolved here, so
/// the file refuses when it holds any of:
/// - an item, alias or binding named `std` or `thread`;
/// - a `use` whose last segment is `std` or `thread`, other than exactly
///   `use std::thread;`;
/// - a glob `use` other than `use super::*;` (a glob-imported `std` module
///   beats the extern prelude);
/// - `use`, `mod` or `extern` inside a macro's tokens, `include!`, or an
///   item- or statement-position macro other than a std statement macro,
///   any of which may expand to the above;
/// - a `use` list holding `self` under a `std` or `thread` prefix.
///
/// A `::thread::` path names an extern crate and never matches.
/// `thread::<item>` also needs `use std::thread;` directly in the test
/// function's own module. A `std` or `thread` module that `use super::*;`
/// brings in from another file is not seen (RIPR-SPEC-0197).
fn std_thread_item(path: &ast::PathExpr, function: &ast::Fn) -> Option<String> {
    let text: String = path
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    // `::thread::` names an extern crate `thread`, never the imported std
    // module, so only `::std::thread::` keeps its leading `::`.
    // A bare `scope(..)` / `spawn(..)` (#8999) names std's function only
    // through exactly one `use std::thread::<item>;` in the function's own
    // module, and only when nothing else in the file is named `<item>`.
    let (item, needs_import, bare) = if let Some(item) = text
        .strip_prefix("::std::thread::")
        .or_else(|| text.strip_prefix("std::thread::"))
    {
        (item, false, false)
    } else if let Some(item) = text.strip_prefix("thread::") {
        (item, true, false)
    } else if matches!(text.as_str(), "scope" | "spawn") {
        (text.as_str(), true, true)
    } else {
        return None;
    };
    if !item
        .chars()
        .all(|character| crate::analysis::is_name_letter(character) || character == '_')
    {
        return None;
    }
    let file = function.syntax().ancestors().last()?;
    let module = function.syntax().parent()?;
    let mut imported = false;
    for element in file.descendants_with_tokens() {
        let node = match element {
            ra_ap_syntax::NodeOrToken::Token(token) => {
                if matches!(
                    token.kind(),
                    ra_ap_syntax::SyntaxKind::USE_KW
                        | ra_ap_syntax::SyntaxKind::MOD_KW
                        | ra_ap_syntax::SyntaxKind::EXTERN_KW
                ) && token
                    .parent_ancestors()
                    .any(|node| ast::TokenTree::can_cast(node.kind()))
                {
                    return None;
                }
                continue;
            }
            ra_ap_syntax::NodeOrToken::Node(node) => node,
        };
        if let Some(name) = ast::Name::cast(node.clone()) {
            let name = name.text().trim_start_matches("r#");
            if matches!(name, "std" | "thread") || bare && name == item {
                return None;
            }
            continue;
        }
        // `extern crate thread;` names a dependency through a `NameRef`, not
        // a `Name`, and a block-level one shadows the module's
        // `use std::thread;` (#6966 review).
        if let Some(krate) = ast::ExternCrate::cast(node.clone()) {
            if krate.rename().is_none()
                && krate
                    .name_ref()
                    .is_some_and(|name| name.text().trim_start_matches("r#") == "thread")
            {
                return None;
            }
            continue;
        }
        if let Some(call) = ast::MacroCall::cast(node.clone()) {
            // A macro defined elsewhere, or `include!`, can expand to a `use`
            // whose tokens this file never shows. Expression macros cannot
            // bring an item into scope.
            let name = call
                .path()
                .map(|path| path.syntax().text().to_string())
                .unwrap_or_default();
            let statement = macro_call_is_statement(&call);
            if name == "include" || statement && !STATEMENT_MACROS.contains(&name.as_str()) {
                return None;
            }
            continue;
        }
        let Some(tree) = ast::UseTree::cast(node) else {
            continue;
        };
        let path_text = tree.path().map(|path| {
            path.syntax()
                .text()
                .to_string()
                .chars()
                .filter(|character| !character.is_whitespace())
                .collect::<String>()
        });
        if tree.star_token().is_some() {
            // `use super::*;` is read only inside an inline module, where
            // the parent's items sit in this file and the scan sees them. At
            // the top of an out-of-line module file it globs a parent in
            // another file, which may declare its own `std` (#7022 review).
            let inline = tree
                .syntax()
                .ancestors()
                .any(|ancestor| ast::Module::can_cast(ancestor.kind()));
            if path_text.as_deref() != Some("super") || !inline {
                return None;
            }
            continue;
        }
        if tree.use_tree_list().is_some() {
            continue;
        }
        let path_text = path_text?;
        let path_text = path_text.trim_start_matches("::");
        let last = path_text.rsplit("::").next().unwrap_or(path_text);
        let last = last.trim_start_matches("r#");
        // Only a whole `use std::thread;` imports std's module: the same
        // text nested in a list (`use crate::fake::{std::thread};`) names
        // another path and falls through to the refusal below.
        let direct_use = tree
            .syntax()
            .parent()
            .filter(|parent| ast::Use::can_cast(parent.kind()));
        let std_item_import = bare
            && path_text == format!("std::thread::{item}")
            && tree.rename().is_none()
            && direct_use.is_some();
        if std_item_import {
            // Only the whole `use std::thread::<item>;` imports the std
            // function; any other leaf ending in `<item>` may be another.
            imported |= direct_use
                .and_then(|parent| parent.parent())
                .is_some_and(|container| container == module);
        } else if bare && last == item {
            return None;
        } else if path_text == "std::thread" && tree.rename().is_none() && direct_use.is_some() {
            imported |= direct_use
                .and_then(|parent| parent.parent())
                .is_some_and(|container| container == module);
        } else if matches!(last, "std" | "thread")
            || last == "self"
                && tree
                    .syntax()
                    .parent()
                    .and_then(|list| list.parent())
                    .and_then(ast::UseTree::cast)
                    .and_then(|parent| parent.path())
                    .and_then(|path| path.segment())
                    .is_none_or(|segment| {
                        segment.syntax().text().to_string().trim_start_matches("r#") == "std"
                            || segment.syntax().text().to_string().trim_start_matches("r#")
                                == "thread"
                    })
        {
            return None;
        }
    }
    (imported || !needs_import).then(|| item.to_string())
}

/// Item/statement macro expansions may introduce caller-visible bindings.
/// Expression expansions remain confined to their expression's scope.
pub(crate) fn macro_call_is_statement(call: &ast::MacroCall) -> bool {
    call.syntax().parent().is_none_or(|parent| {
        !ast::MacroExpr::can_cast(parent.kind())
            || parent.parent().is_none_or(|grandparent| {
                ast::ExprStmt::can_cast(grandparent.kind())
                    || ast::StmtList::can_cast(grandparent.kind())
            })
    })
}

/// Standard macros that may stand as a statement without bringing an item
/// into scope.
const STATEMENT_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "dbg",
    "eprint",
    "eprintln",
    "panic",
    "print",
    "println",
    "todo",
    "unimplemented",
    "unreachable",
    "write",
    "writeln",
];

/// Whether `closure` is the first argument of a spelled-out model-checking
/// runner call: `loom::model(..)` or `shuttle::check*(.., ..)`. The match is
/// on the written path only, so a local `mod loom` is misread as the runner;
/// that only turns a refusal into a disclosed limit and credits nothing.
fn model_check_closure(closure: &ast::ClosureExpr) -> bool {
    let expression = unparenthesized(closure);
    let Some(args) = expression.parent().and_then(ast::ArgList::cast) else {
        return false;
    };
    if args
        .args()
        .next()
        .map(|first| first.syntax().clone())
        .as_ref()
        != Some(&expression)
    {
        return false;
    }
    let Some(call) = args.syntax().parent().and_then(ast::CallExpr::cast) else {
        return false;
    };
    let Some(ast::Expr::PathExpr(path)) = call.expr() else {
        return false;
    };
    let text: String = path
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let text = text.trim_start_matches("::");
    text == "loom::model"
        || text
            .strip_prefix("shuttle::")
            .is_some_and(|rest| rest == "check" || rest.starts_with("check_"))
}

/// The `std::thread::scope(..)` call that runs `closure`, its only argument.
fn scope_invocation(closure: &ast::ClosureExpr, function: &ast::Fn) -> Option<ast::CallExpr> {
    if closure_parameters(closure) != Some(1) {
        return None;
    }
    let expression = unparenthesized(closure);
    let args = expression.parent().and_then(ast::ArgList::cast)?;
    let call = args.syntax().parent().and_then(ast::CallExpr::cast)?;
    let ast::Expr::PathExpr(path) = call.expr()? else {
        return None;
    };
    (args.args().count() == 1 && std_thread_item(&path, function).as_deref() == Some("scope"))
        .then_some(call)
}

/// Where a spawned thread's panic reaches the test thread, for a plain
/// closure that is the only argument of a spawn:
/// - `std::thread::spawn(..).join().unwrap()` (or `.expect(..)`), also when
///   one `let` binds the handle first ([`bound_handle_use`]);
/// - `s.spawn(..)` as a statement directly in the closure of a
///   `std::thread::scope(|s| ..)`, which re-raises an unjoined thread's
///   panic, or with the same `.join().unwrap()` chain.
///
/// Returns the expression from which the test thread continues. A detached
/// thread, a handle nothing joins, and `.join()` whose result is dropped or
/// matched lose the panic and stay refused.
fn spawned_thread_reaching_test(
    closure: &ast::ClosureExpr,
    function: &ast::Fn,
) -> Option<SyntaxNode> {
    if !plain_closure(closure) {
        return None;
    }
    let expression = unparenthesized(closure);
    let args = expression.parent().and_then(ast::ArgList::cast)?;
    if args.args().count() != 1 {
        return None;
    }
    let owner = args.syntax().parent()?;
    if let Some(call) = ast::CallExpr::cast(owner.clone()) {
        let ast::Expr::PathExpr(path) = call.expr()? else {
            return None;
        };
        if std_thread_item(&path, function).as_deref() != Some("spawn") {
            return None;
        }
        return joined_and_unwrapped(call.syntax())
            .or_else(|| joined_and_unwrapped(&bound_handle_use(call.syntax(), function)?));
    }
    let spawn = ast::MethodCallExpr::cast(owner)?;
    if spawn.name_ref()?.text() != "spawn" || spawn.generic_arg_list().is_some() {
        return None;
    }
    let ast::Expr::PathExpr(receiver) = spawn.receiver()? else {
        return None;
    };
    let receiver = receiver.path()?;
    if receiver.qualifier().is_some() || receiver.segment()?.generic_arg_list().is_some() {
        return None;
    }
    let name = receiver.segment()?.name_ref()?.text().to_string();
    // The receiver must be the parameter of the nearest enclosing closure,
    // and that closure the one `thread::scope` runs. No other binding in it
    // may reuse the name.
    let scope = spawn
        .syntax()
        .ancestors()
        .skip(1)
        .find_map(ast::ClosureExpr::cast)?;
    scope_invocation(&scope, function)?;
    let ast::Pat::IdentPat(parameter) = scope.param_list()?.params().next()?.pat()? else {
        return None;
    };
    if parameter.ref_token().is_some()
        || parameter.mut_token().is_some()
        || parameter.at_token().is_some()
        || parameter.name()?.text() != name
        || name.starts_with("r#")
        || scope
            .body()?
            .syntax()
            .descendants()
            .filter_map(ast::Name::cast)
            .any(|binding| binding.text().trim_start_matches("r#") == name)
    {
        return None;
    }
    if spawn
        .syntax()
        .parent()
        .is_some_and(|parent| ast::ExprStmt::can_cast(parent.kind()))
    {
        return Some(spawn.syntax().clone());
    }
    joined_and_unwrapped(spawn.syntax())
}

/// Where a spawned task's panic reaches the test task, for an `async` block
/// that is the only argument of `tokio::spawn(..)` chained directly into
/// `.await.unwrap()` or `.await.expect(..)`, or whose handle one `let` binds
/// and a later statement joins that way (RIPR-SPEC-0197): the awaited
/// `JoinHandle` yields the task's panic as a `JoinError`, which `unwrap`
/// re-raises. The test must be a `#[tokio::test]` that
/// [`tokio_test_runs_body`] admits, and nothing in the file may be named
/// `tokio` or `spawn`, so the path names the real crate's function.
///
/// Returns the expression from which the test task continues. A detached
/// task, a handle nothing awaits, and an `.await` whose result is dropped,
/// matched or converted lose the panic and stay refused.
fn spawned_task_reaching_test(block: &ast::BlockExpr, function: &ast::Fn) -> Option<SyntaxNode> {
    if block.const_token().is_some()
        || block.gen_token().is_some()
        || block.try_block_modifier().is_some()
        || block.label().is_some()
    {
        return None;
    }
    if async_block_owns_exit(block) {
        return None;
    }
    let args = block.syntax().parent().and_then(ast::ArgList::cast)?;
    if args.args().count() != 1 {
        return None;
    }
    let call = args.syntax().parent().and_then(ast::CallExpr::cast)?;
    let ast::Expr::PathExpr(path) = call.expr()? else {
        return None;
    };
    let text: String = path
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    if text.strip_prefix("::").unwrap_or(&text) != "tokio::spawn"
        || path
            .path()?
            .segments()
            .any(|segment| segment.generic_arg_list().is_some())
    {
        return None;
    }
    if !function
        .attrs()
        .any(|attr| tokio_test_runs_body(&attr, function.syntax()))
    {
        return None;
    }
    let file = function.syntax().ancestors().last()?;
    if !file_keeps_crate_path(&file, "tokio", Some("spawn")) {
        return None;
    }
    awaited_and_unwrapped(call.syntax())
        .or_else(|| awaited_and_unwrapped(&bound_handle_use(call.syntax(), function)?))
}

/// `<handle>.await.unwrap()` or `<handle>.await.expect("..")`: the outer call,
/// which panics on the test task when the spawned task panicked.
fn awaited_and_unwrapped(handle: &SyntaxNode) -> Option<SyntaxNode> {
    let awaited = handle.parent().and_then(ast::AwaitExpr::cast)?;
    if awaited.expr()?.syntax() != handle {
        return None;
    }
    let parent = awaited.syntax().parent()?;
    let outer = ast::MethodCallExpr::cast(parent)?;
    let arguments = outer.arg_list()?.args().count();
    let name = outer.name_ref()?;
    // The `expect` message runs before `expect` does, so only a literal keeps
    // an exit out of the call.
    let message_is_literal = arguments == 0
        || outer
            .arg_list()?
            .args()
            .all(|argument| matches!(argument, ast::Expr::Literal(_)));
    (message_is_literal
        && (outer.receiver()?.syntax() == awaited.syntax())
        && outer.generic_arg_list().is_none()
        && ((name.text() == "unwrap" && arguments == 0)
            || (name.text() == "expect" && arguments == 1)))
        .then(|| outer.syntax().clone())
}

/// The one use of the handle that `let NAME = <spawned>;` binds, when nothing
/// else in the test names it: `h` in a later `h.join().unwrap();`. The caller
/// asks what that use does and whether it always runs. A second mention
/// (`h.abort()`, a shadowing `let`, a macro argument) may lose the panic.
fn bound_handle_use(spawned: &SyntaxNode, function: &ast::Fn) -> Option<SyntaxNode> {
    let binding = ast::LetStmt::cast(spawned.parent()?)?;
    let ast::Pat::IdentPat(pattern) = binding.pat()? else {
        return None;
    };
    if binding.attrs().next().is_some()
        || binding.let_else().is_some()
        || pattern.ref_token().is_some()
        || pattern.mut_token().is_some()
        || pattern.pat().is_some()
    {
        return None;
    }
    let bound = pattern.name()?;
    let name = unraw(bound.text()).to_string();
    // `task` in `tokio::task::yield_now()` names a module, never the local.
    let in_longer_path = |token: &ra_ap_syntax::SyntaxToken| {
        token
            .parent_ancestors()
            .skip_while(|node| !ast::Path::can_cast(node.kind()))
            .map_while(ast::Path::cast)
            .any(|path| path.qualifier().is_some())
    };
    let mut uses = function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            token.kind() == SyntaxKind::IDENT
                && unraw(token.text()) == name
                && token.parent().as_ref() != Some(bound.syntax())
                && !in_longer_path(token)
        });
    let (Some(token), None) = (uses.next(), uses.next()) else {
        return None;
    };
    let handle = token.parent_ancestors().find_map(ast::PathExpr::cast)?;
    (unraw(&handle.syntax().text().to_string()) == name
        && handle.syntax().text_range().start() >= binding.syntax().text_range().end())
    .then(|| handle.syntax().clone())
}

/// Whether `block` itself owns a `return` or `?`, including inside macro
/// tokens. `first_return` skips a `return` owned by an `async` block and the
/// escape gate only reads closures, so an exit inside the block would skip an
/// assertion unseen.
fn async_block_owns_exit(block: &ast::BlockExpr) -> bool {
    block
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            matches!(
                token.kind(),
                ra_ap_syntax::SyntaxKind::RETURN_KW | ra_ap_syntax::SyntaxKind::QUESTION
            )
        })
        .any(|token| {
            token
                .parent_ancestors()
                .find(|node| {
                    ast::ClosureExpr::can_cast(node.kind())
                        || ast::Fn::can_cast(node.kind())
                        || ast::BlockExpr::cast(node.clone())
                            .is_some_and(|inner| inner.async_token().is_some())
                })
                .is_some_and(|owner| owner == *block.syntax())
        })
}

/// Whether a path rooted at `root` in `file` names the extern crate `root`:
/// nothing in the file declares the name `root` (or `item`, when the path's
/// last segment could be rebound on its own), and no `use` can supply either.
///
/// A `use` can supply a name without declaring a `Name`: a glob import may
/// pull in another module's `root`, and a path segment such as
/// `crate::fake::root` is a `NameRef`. Only the crate's own `use root::..`
/// keeps the spelling honest.
fn file_keeps_crate_path(file: &SyntaxNode, root: &str, item: Option<&str>) -> bool {
    let rebindable = |name: &str| name == root || item.is_some_and(|item| name == item);
    if file
        .descendants()
        .filter_map(ast::Name::cast)
        .any(|name| rebindable(unraw(name.text())))
    {
        return false;
    }
    !file
        .descendants()
        .filter_map(ast::Use::cast)
        .any(|use_item| {
            let Some(tree) = use_item.use_tree() else {
                return true;
            };
            let own_root = tree
                .path()
                .and_then(|path| path.first_segment())
                .and_then(|segment| segment.name_ref());
            // `use super::*;` inside an inline `mod` only re-exports names this
            // file declares, which the scan above already covers.
            let parent_glob = use_item.syntax().ancestors().skip(1).any(|node| {
                ast::Module::cast(node).is_some_and(|module| module.item_list().is_some())
            }) && tree
                .syntax()
                .text()
                .to_string()
                .split_whitespace()
                .collect::<String>()
                == "super::*";
            tree.syntax().descendants().any(|node| {
                ast::UseTree::cast(node.clone())
                    .is_some_and(|inner| inner.star_token().is_some() && !parent_glob)
                    || ast::NameRef::cast(node.clone()).is_some_and(|name| {
                        rebindable(unraw(name.text()))
                            && !(unraw(name.text()) == root
                                && own_root.as_ref().is_some_and(|own| own == &name))
                    })
            })
        })
}

/// Free functions that poll the future they are handed to completion on the
/// calling thread and return its output, so a panic in the future is a panic
/// in the caller: `(crate, path)`.
const BLOCK_ON_PATHS: &[(&str, &str)] = &[
    ("futures", "futures::executor::block_on"),
    ("futures_executor", "futures_executor::block_on"),
    ("tokio_test", "tokio_test::block_on"),
    ("pollster", "pollster::block_on"),
    ("smol", "smol::block_on"),
    ("async_std", "async_std::task::block_on"),
    // #17398: smol's own executor crates, the standard doctest shape in the
    // smol ecosystem (`futures_lite::future::block_on(async { .. })`).
    ("futures_lite", "futures_lite::future::block_on"),
    ("async_io", "async_io::block_on"),
];

/// Where an `async` block's panic reaches the test thread, for a block that
/// is the only argument of a crate-qualified `block_on(..)` in
/// [`BLOCK_ON_PATHS`] inside a synchronous test (#14106): the executor polls
/// the block to completion before the call returns, as a called closure runs
/// before its call returns.
///
/// Nothing in the file may be named like the path's crate, so the path names
/// the real crate's function. A bare or partially qualified `block_on` (which
/// a test-local helper or another crate may define), a method `block_on` on a
/// runtime value, a block that owns a `return` or `?`, and a call inside an
/// `async fn` test (where a nested executor may refuse to start) stay
/// refused. Returns the call, from which the test thread continues.
fn blocked_on_async_block(
    block: &ast::BlockExpr,
    function: &ast::Fn,
    file: &SyntaxNode,
) -> Option<SyntaxNode> {
    if block.const_token().is_some()
        || block.gen_token().is_some()
        || block.try_block_modifier().is_some()
        || block.label().is_some()
        || function.async_token().is_some()
        || async_block_owns_exit(block)
    {
        return None;
    }
    let args = block.syntax().parent().and_then(ast::ArgList::cast)?;
    if args.args().count() != 1 {
        return None;
    }
    let call = args.syntax().parent().and_then(ast::CallExpr::cast)?;
    let ast::Expr::PathExpr(path) = call.expr()? else {
        return None;
    };
    if path
        .path()?
        .segments()
        .any(|segment| segment.generic_arg_list().is_some())
    {
        return None;
    }
    let text: String = path
        .syntax()
        .text()
        .to_string()
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let unrooted = text.strip_prefix("::").unwrap_or(&text);
    let (krate, _) = BLOCK_ON_PATHS
        .iter()
        .find(|(_, block_on)| *block_on == unrooted)?;
    file_keeps_crate_path(file, krate, None).then(|| call.syntax().clone())
}

/// Whether syntax inside an `async` block may be treated as executed by the
/// enclosing synchronous test: only the one block admitted by
/// [`blocked_on_async_block`] against `file` (the whole test module when
/// reach parses a body fragment); every other `async` block stays unexecuted
/// (#17398).
pub(crate) fn block_expr_scope_executes(
    block: &ast::BlockExpr,
    function: &ast::Fn,
    file: &SyntaxNode,
) -> bool {
    block.async_token().is_none() || blocked_on_async_block(block, function, file).is_some()
}

/// `<spawned>.join().unwrap()` or `<spawned>.join().expect(..)`: the outer
/// call, which panics on the test thread when the spawned thread panicked.
fn joined_and_unwrapped(spawned: &SyntaxNode) -> Option<SyntaxNode> {
    let method = |node: &SyntaxNode, receiver: &SyntaxNode, names: &[&str], arguments: usize| {
        ast::MethodCallExpr::cast(node.clone()).filter(|call| {
            call.receiver()
                .is_some_and(|expr| expr.syntax() == receiver)
                && call.generic_arg_list().is_none()
                && call
                    .name_ref()
                    .is_some_and(|name| names.iter().any(|wanted| name.text() == *wanted))
                && call
                    .arg_list()
                    .is_some_and(|args| args.args().count() == arguments)
        })
    };
    let join = method(&spawned.parent()?, spawned, &["join"], 0)?;
    let parent = join.syntax().parent()?;
    method(&parent, join.syntax(), &["unwrap"], 0)
        .or_else(|| method(&parent, join.syntax(), &["expect"], 1))
        .map(|call| call.syntax().clone())
}

fn closure_invocation(
    closure: &ast::ClosureExpr,
    function: &ast::Fn,
    first_return: Option<TextSize>,
) -> Option<ast::CallExpr> {
    let params = closure_parameters(closure)?;
    if params > 1 {
        return None;
    }
    let expression = unparenthesized(closure);
    if let Some(call) = expression.parent().and_then(ast::CallExpr::cast) {
        return (call.expr().is_some_and(|expr| expr.syntax() == &expression)
            && call_argument_count(&call) == Some(params)
            && arguments_complete_normally(&call))
        .then_some(call);
    }
    let binding = expression.parent().and_then(ast::LetStmt::cast)?;
    if binding
        .initializer()
        .is_none_or(|expr| expr.syntax() != &expression)
        || binding.let_else().is_some()
        || binding
            .syntax()
            .children()
            .any(|node| ast::Attr::can_cast(node.kind()))
    {
        return None;
    }
    if eager_path(binding.syntax().clone(), function, true, first_return).is_err() {
        return None;
    }
    let scope = binding.syntax().parent()?;
    if !ast::StmtList::can_cast(scope.kind()) {
        return None;
    }
    let ast::Pat::IdentPat(pattern) = binding.pat()? else {
        return None;
    };
    if pattern.mut_token().is_some()
        || pattern.ref_token().is_some()
        || pattern.at_token().is_some()
    {
        return None;
    }
    let name = pattern.name()?.text().to_string();
    if name.starts_with("r#") {
        return None;
    }
    // Count tokens, including token trees, not only call expressions: aliases,
    // shadowing, macro arguments, mutation and capture are all unestablished.
    if function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.text().trim_start_matches("r#") == name)
        .count()
        != 2
    {
        return None;
    }
    function
        .syntax()
        .descendants()
        .filter_map(ast::CallExpr::cast)
        .find(|call| {
            call.syntax().text_range().start() >= binding.syntax().text_range().end()
                && call
                    .syntax()
                    .ancestors()
                    .skip(1)
                    .find(|node| ast::StmtList::can_cast(node.kind()))
                    .as_ref()
                    == Some(&scope)
                && call_argument_count(call) == Some(params)
                && arguments_complete_normally(call)
                && call.expr().is_some_and(|expr| {
                    matches!(expr, ast::Expr::PathExpr(_))
                        && expr.syntax().text().to_string() == name
                })
        })
}

fn call_argument_count(call: &ast::CallExpr) -> Option<usize> {
    call.arg_list().map(|args| args.args().count())
}

/// Arguments are evaluated before the closure runs, so an argument that may
/// leave the test first (`check(return)`, `check(value?)`, `check(panic!())`)
/// means the closure body is not established to run. Tokens are matched by
/// kind or whole identifier, never by substring, and any such token anywhere
/// in the arguments refuses: a diverging argument earns no credit.
fn arguments_complete_normally(call: &ast::CallExpr) -> bool {
    call.arg_list().is_some_and(|args| {
        !args
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .any(|token| {
                matches!(
                    token.kind(),
                    SyntaxKind::RETURN_KW
                        | SyntaxKind::BREAK_KW
                        | SyntaxKind::CONTINUE_KW
                        | SyntaxKind::LOOP_KW
                        | SyntaxKind::BECOME_KW
                        | SyntaxKind::YIELD_KW
                        | SyntaxKind::QUESTION
                ) || (token.kind() == SyntaxKind::IDENT
                    && matches!(
                        token.text().trim_start_matches("r#"),
                        "panic" | "todo" | "unimplemented" | "unreachable" | "exit" | "abort"
                    ))
            })
    })
}

#[cfg(test)]
mod binding_free_index_tests;

#[cfg(test)]
mod closure_invocation_tests;

#[cfg(test)]
mod closure_call_rows_tests;

#[cfg(test)]
thread_local! {
    static BODY_END_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static MACRO_ARGUMENT_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod long_test_tests;

#[cfg(test)]
mod macro_groups_tests;

#[cfg(test)]
mod for_each_table_tests;

#[cfg(test)]
mod skipping_table_tests;

#[cfg(test)]
mod nested_exit_tests;
#[cfg(test)]
mod process_names_scan_tests;

#[cfg(test)]
mod exiting_import_reads_tests;

#[cfg(test)]
mod default_feature_gate_tests;

#[cfg(test)]
mod prelude_glob_audit_tests;

#[cfg(test)]
mod literal_macro_export_tests;

#[cfg(test)]
mod extern_crate_scan_tests;

#[cfg(test)]
mod literal_nested_expansion_tests;

#[cfg(test)]
mod scan_per_name_work_tests;

#[cfg(test)]
mod empty_macro_names_tests;

#[cfg(test)]
mod has_escape_among_tests;
