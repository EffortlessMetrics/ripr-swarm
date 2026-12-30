//! RIPR-SPEC-0048: decide a changed `const`/`static` by evaluating it.
//!
//! `const_readers` relates the tests that call a same-file reader of the
//! constant; that only corrects reach. This module takes the next step for the
//! one shape it can decide exactly: a reader that is one expression over its
//! parameters and the constant, called by tests whose assertions compare the
//! call to literals. It evaluates each assertion with the constant's old
//! initializer and again with the new one. A test whose assertions hold with
//! exactly one of the two values notices the change, whether it was written
//! for the old value or for the new one (#21255); when every related assertion
//! holds both ways, no related test can.
//!
//! Nothing here approximates. A control-flow reader, a lookup, a binding,
//! a non-literal expected value, an unreadable assertion or a test that holds
//! with neither value (it is stale, or misread) ends in `None`, and the caller
//! keeps `static_unknown`.

mod admission;
mod assoc;
pub(super) mod expr;
mod old_build;

pub(in crate::analysis) use self::admission::{
    const_items_are_plain, readers_are_unedited, test_calls_the_readers, test_declares_its_own,
};
pub(in crate::analysis) use self::assoc::associated_const_binding;
use std::collections::BTreeMap;

use self::expr::{
    Assertion, Expr, Machine, Reader, Value, parse_assertion, parse_const_decl, parse_reader,
    parse_trait_reader,
};
use super::related_tests::normalize_path;
use crate::analysis::diff::ChangedFile;
use crate::analysis::facts::{FunctionContainer, FunctionSummary, TestSummary};
use crate::analysis_outcome::ChangedLineIndex;

/// Related tests evaluated per constant. Past it the flow is unread rather
/// than sampled.
const TEST_LIMIT: usize = 8;

/// The old and new declaration lines of one changed constant, by file and
/// new-side line.
#[derive(Clone, Debug, Default)]
pub(in crate::analysis) struct ChangedConsts {
    by_line: BTreeMap<(String, usize), ConstChange>,
    before: old_build::OldBuild,
}

#[derive(Clone, Debug)]
pub(in crate::analysis) struct ConstChange {
    old_declaration: String,
    new_declaration: String,
}

impl ChangedConsts {
    /// Pair each added single-line constant declaration with the removed
    /// declaration of the same name in the same file. A name that is removed
    /// or added more than once in a file is ambiguous and pairs with nothing.
    pub(in crate::analysis) fn from_changed_files<'a>(
        files: impl IntoIterator<Item = &'a ChangedFile>,
    ) -> Self {
        let mut by_line = BTreeMap::new();
        for file in files {
            let declared = |lines: &[crate::analysis::diff::ChangedLine]| {
                let mut seen: BTreeMap<String, Vec<usize>> = BTreeMap::new();
                for (at, line) in lines.iter().enumerate() {
                    if let Some(decl) = parse_const_decl(&line.text) {
                        seen.entry(decl.name).or_default().push(at);
                    }
                }
                seen
            };
            let removed = declared(&file.removed_lines);
            let added = declared(&file.added_lines);
            for (name, added_at) in &added {
                let (&[added_at], Some(&[removed_at])) =
                    (added_at.as_slice(), removed.get(name).map(Vec::as_slice))
                else {
                    continue;
                };
                let (Some(new), Some(old)) = (
                    file.added_lines.get(added_at),
                    file.removed_lines.get(removed_at),
                ) else {
                    continue;
                };
                by_line.insert(
                    (normalize_path(&file.path), new.line),
                    ConstChange {
                        old_declaration: old.text.clone(),
                        new_declaration: new.text.clone(),
                    },
                );
            }
        }
        Self {
            by_line,
            before: old_build::OldBuild::default(),
        }
    }

    /// Keep the diff of the project at `root`, for the question where a test's
    /// names led before it. Only a changed constant asks it. `files` gives
    /// every file of the diff, not only those the run analyzes, or `None` when
    /// they are not all known; then no test's names are taken to lead as before.
    pub(in crate::analysis) fn with_old_build(
        mut self,
        root: &std::path::Path,
        files: impl FnOnce() -> Option<Vec<ChangedFile>>,
    ) -> Self {
        if !self.by_line.is_empty() {
            self.before = old_build::OldBuild::new(root, files());
        }
        self
    }

    /// Read the project as it was before the diff. Call it before any probe is
    /// queued: `led_to_readers` answers no without it.
    pub(in crate::analysis) fn prime_old_build(&self, index: &crate::analysis::facts::RustIndex) {
        let constants: Vec<String> = self
            .by_line
            .values()
            .filter(|change| const_value_changes(change))
            .filter_map(|change| Some(parse_const_decl(change.new_declaration.trim())?.name))
            .collect();
        if !constants.is_empty() {
            self.before.prime(&constants, index);
        }
    }

    /// Whether the names `test` calls `readers` by led to them before the
    /// diff too.
    pub(in crate::analysis) fn led_to_readers(
        &self,
        test: &TestSummary,
        readers: &[&FunctionSummary],
        index: &crate::analysis::facts::RustIndex,
    ) -> bool {
        self.before.leads_to(test, readers, index)
    }

    pub(in crate::analysis) fn lookup(
        &self,
        file: &std::path::Path,
        line: usize,
    ) -> Option<&ConstChange> {
        self.by_line.get(&(normalize_path(file), line))
    }

    /// The old and new integer value of the one constant `name` whose
    /// declaration in `file` the diff changes, when both are read and differ
    /// (#20541).
    pub(in crate::analysis) fn moved_integer(
        &self,
        file: &std::path::Path,
        name: &str,
    ) -> Option<(i128, i128)> {
        let file = normalize_path(file);
        let mut values = self
            .by_line
            .range((file.clone(), 0)..=(file, usize::MAX))
            .filter_map(|(_, change)| {
                let old = parse_const_decl(change.old_declaration.trim())?;
                let new = parse_const_decl(change.new_declaration.trim())?;
                (new.name == name).then_some((old, new))
            });
        let (Some((old, new)), None) = (values.next(), values.next()) else {
            return None;
        };
        let (Value::Int(before), Value::Int(after)) = (
            expr::evaluate_initializer(&old.init, old.ty)?,
            expr::evaluate_initializer(&new.init, new.ty)?,
        ) else {
            return None;
        };
        (before != after).then_some((i128::from(before), i128::from(after)))
    }
}

/// The evaluated integer of one `const`/`static` declaration line (#22282).
pub(crate) fn evaluated_const_declaration_line(text: &str) -> Option<i128> {
    let decl = parse_const_decl(text.trim())?;
    let Value::Int(v) = expr::evaluate_initializer(&decl.init, decl.ty)? else {
        return None;
    };
    Some(i128::from(v))
}

/// The evaluated integer of `name` when exactly one `const`/`static` line in
/// `source` has a readable initializer (#22282).
pub(crate) fn named_const_integer_from_source(source: &str, name: &str) -> Option<i128> {
    let mut value = None;
    for line in source.lines() {
        let Some(decl) = parse_const_decl(line.trim()) else {
            continue;
        };
        if decl.name != name {
            continue;
        }
        let Value::Int(v) = expr::evaluate_initializer(&decl.init, decl.ty)? else {
            continue;
        };
        let v = i128::from(v);
        if value.replace(v).is_some() {
            return None;
        }
    }
    value
}

/// The old integer value of `name` from removed const-declaration lines in
/// `changed`, when exactly one removed line declares it (#22282).
pub(crate) fn old_named_const_integer_from_removed_lines(
    changed: &ChangedLineIndex,
    file: &str,
    name: &str,
) -> Option<i128> {
    let mut value = None;
    for (_, text) in changed.removed_lines_of(file) {
        let Some(decl) = parse_const_decl(text.trim()) else {
            continue;
        };
        if decl.name != name {
            continue;
        }
        let Value::Int(v) = expr::evaluate_initializer(&decl.init, decl.ty)? else {
            continue;
        };
        let v = i128::from(v);
        if value.replace(v).is_some() {
            return None;
        }
    }
    value
}

/// #11400: whether the paired declarations name one constant of one type
/// whose evaluated value differs. A visibility, spelling or type-only edit
/// (`10` to `5 + 5`, `const` to `pub const`) or a value the evaluator cannot
/// read is not a changed value.
pub(in crate::analysis) fn const_value_changes(change: &ConstChange) -> bool {
    let (Some(old), Some(new)) = (
        parse_const_decl(change.old_declaration.trim()),
        parse_const_decl(change.new_declaration.trim()),
    ) else {
        return false;
    };
    if old.name != new.name || old.ty != new.ty {
        return false;
    }
    match (
        expr::evaluate_initializer(&old.init, old.ty),
        expr::evaluate_initializer(&new.init, new.ty),
    ) {
        (Some(before), Some(after)) => before != after,
        _ => false,
    }
}

/// Whether the declaration at `declaration_line` and every function starting
/// at one of `function_lines` sit directly in the same module of `source`
/// (no enclosing block but `mod name { .. }`, the same chain of modules).
/// Spelling cannot tell an imported or sibling-module constant from the
/// edited one, so a reader in another module, or a declaration inside a
/// block, is not evaluated.
pub(in crate::analysis) fn shares_module_scope(
    source: &str,
    declaration_line: usize,
    function_lines: &[usize],
) -> bool {
    module_scopes(source).shares(declaration_line, function_lines)
}

/// The module-nesting stack in force at the start of every line of a source
/// (#13577). A pure function of the source text, so a run builds it once per
/// distinct text and every probe's [`shares_module_scope`] question reads it:
/// a diff that touches a large file used to re-mask and re-scan that whole
/// file once per candidate helper per probe.
#[derive(Clone)]
pub(in crate::analysis) struct ModuleScopes(std::rc::Rc<BTreeMap<usize, Vec<Option<String>>>>);

#[cfg(test)]
thread_local! {
    /// Test witness: module-scope tables built (not served from the run memo)
    /// on this thread.
    pub(in crate::analysis) static MODULE_SCOPE_BUILDS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// The scopes of `source`, built once per run scope (see
/// [`crate::analysis::syntax::run_memo`]) and rebuilt on every call outside
/// one.
pub(in crate::analysis) fn module_scopes(source: &str) -> ModuleScopes {
    crate::analysis::syntax::run_memo::memoize(
        crate::analysis::syntax::run_memo::Product::ModuleScopes,
        0,
        source,
        || build_module_scopes(source),
    )
}

fn build_module_scopes(source: &str) -> ModuleScopes {
    #[cfg(test)]
    MODULE_SCOPE_BUILDS.with(|builds| builds.set(builds.get() + 1));
    let masked = crate::analysis::extract::mask_comments_and_strings(source);
    let mut stack: Vec<Option<String>> = Vec::new();
    let mut scopes: BTreeMap<usize, Vec<Option<String>>> = BTreeMap::new();
    for (at, line) in masked.lines().enumerate() {
        let number = at + 1;
        scopes.insert(number, stack.clone());
        let mut words = line.split_whitespace().peekable();
        let mut module: Option<String> = None;
        while let Some(word) = words.next() {
            if word == "mod"
                && let Some(name) = words.peek()
            {
                module = Some(name.trim_end_matches('{').to_string());
            }
        }
        for ch in line.chars() {
            match ch {
                '{' => stack.push(module.take()),
                '}' => {
                    stack.pop();
                }
                _ => {}
            }
        }
    }
    ModuleScopes(std::rc::Rc::new(scopes))
}

impl ModuleScopes {
    /// The named modules that enclose a line, outermost first. `None` when
    /// the line is unknown or sits inside any brace that is not a module's.
    pub(in crate::analysis) fn modules_at(&self, line: usize) -> Option<Vec<&str>> {
        self.0.get(&line)?.iter().map(Option::as_deref).collect()
    }

    /// [`shares_module_scope`] over the stored scopes.
    pub(in crate::analysis) fn shares(
        &self,
        declaration_line: usize,
        function_lines: &[usize],
    ) -> bool {
        let Some(declared) = self.0.get(&declaration_line) else {
            return false;
        };
        if declared.iter().any(Option::is_none) {
            return false;
        }
        function_lines
            .iter()
            .all(|line| self.0.get(line) == Some(declared))
    }

    /// The chain of inline `mod` names in force at `line`, outermost first,
    /// ignoring non-module blocks. `None` when the line is outside the
    /// scanned source (#14508 review).
    pub(in crate::analysis) fn module_chain_at(&self, line: usize) -> Option<Vec<&str>> {
        let chain = self.0.get(&line)?;
        Some(chain.iter().filter_map(|name| name.as_deref()).collect())
    }

    /// Whether the chain of `mod` items in force at `declaration_line` is at
    /// least as deep as `use_module_depth` and is a prefix of the chain at
    /// `call_line`. That is a declaration in the import's module or a nested
    /// module, and in the call's module or an enclosing one. A declaration in
    /// an enclosing module than the import is shadowed by the import, so it
    /// does not withhold the call (#14508 review).
    pub(in crate::analysis) fn declaration_shadows_import(
        &self,
        declaration_line: usize,
        use_module_depth: usize,
        call_line: usize,
    ) -> bool {
        let (Some(declared), Some(used)) = (self.0.get(&declaration_line), self.0.get(&call_line))
        else {
            return false;
        };
        // A non-module block (`impl`, `fn`, or a bare block) around the
        // declaration is not a module scope. Dropping that marker would make
        // an associated or block-local function look like a root declaration
        // and falsely shadow a genuine import (#14508 review).
        if declared.iter().any(Option::is_none) {
            return false;
        }
        let declared = declared
            .iter()
            .filter_map(|name| name.as_deref())
            .collect::<Vec<_>>();
        let used = used
            .iter()
            .filter_map(|name| name.as_deref())
            .collect::<Vec<_>>();
        declared.len() >= use_module_depth
            && declared.len() <= used.len()
            && declared
                .iter()
                .zip(used.iter())
                .all(|(declared, used)| declared == used)
    }
}

/// What evaluating the related tests under the old and new value showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) enum ConstFlow {
    /// A related assertion holds on exactly one of the two values.
    Discriminated(ConstFlowDetail),
    /// Every related assertion holds on both values.
    Indistinguishable(ConstFlowDetail),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::analysis) struct ConstFlowDetail {
    pub constant: String,
    pub old_value: String,
    pub new_value: String,
    pub reader: String,
    /// The test and assertion the summary cites: the first to hold on only one
    /// value, else the first evaluated.
    pub test: String,
    pub assertion: String,
    pub old_result: String,
    /// The reader's return under `new_result_at`.
    pub new_result: String,
    /// The constant value that produced `new_result`.
    pub new_result_at: String,
    pub tests_evaluated: usize,
    /// The cited assertion holds on the new value and fails on the old one.
    pub holds_on_new: bool,
    /// The edit kept the value; `new_value` lists the neighbours tried.
    pub rewrite: bool,
    /// For a rewrite: each neighbour with the assertion that first broke on
    /// it. The credit needs one per neighbour, so all are cited.
    pub neighbour_breaks: Vec<String>,
}

/// What [`evaluate_const_flow`] asks its caller about a test.
pub(in crate::analysis) struct TestRules<'a> {
    /// Whether each assertion of a test that calls a reader surely runs
    /// whenever the test does. A test it refuses notices neither value;
    /// another test may still decide.
    pub decides: &'a dyn Fn(&TestSummary) -> bool,
    /// Whether those calls surely reach the readers, in every build. It is
    /// asked only of a test written for the new value: that test is the one
    /// that would still pass had it called something else.
    pub reaches: &'a dyn Fn(&TestSummary) -> bool,
    /// Whether the constant's name in the test is an item of the test file.
    pub has_its_own: &'a dyn Fn(&TestSummary) -> bool,
}

/// Evaluate the flow, or `None` when any part of it is unreadable.
///
/// `functions_named` counts the functions of the constant's file with a
/// name: a reader whose name another function of the file shares, or that
/// sits in an `impl`, may not be the function the test's call reaches.
///
/// `assoc_type` is the self type of the `impl Trait for Type` that declares an
/// associated constant (see `associated_const_binding`): its readers are trait
/// default methods, and every call a test makes to one must name that type.
///
/// `rules` answers what the text of one test cannot.
pub(in crate::analysis) fn evaluate_const_flow(
    change: &ConstChange,
    readers: &[&FunctionSummary],
    tests: &[&TestSummary],
    functions_named: &dyn Fn(&str) -> usize,
    assoc_type: Option<&str>,
    rules: &TestRules<'_>,
) -> Option<ConstFlow> {
    let old = parse_const_decl(&change.old_declaration)?;
    let new = parse_const_decl(&change.new_declaration)?;
    if old.name != new.name || old.ty != new.ty {
        return None;
    }
    let old_value = expr::evaluate_initializer(&old.init, old.ty)?;
    let new_value = expr::evaluate_initializer(&new.init, new.ty)?;
    if readers.is_empty() || tests.is_empty() || tests.len() > TEST_LIMIT {
        return None;
    }
    // A changed value is compared with the old one. An edit that keeps the
    // value (`10` to `5 + 5`) has no old/new pair, so it is asked the
    // mutation question instead: would a test notice the value being one
    // off, either way?
    let rewrite = old_value == new_value;
    let alternatives = if rewrite {
        neighbours(&old_value, old.ty)?
    } else {
        vec![new_value.clone()]
    };
    let mut parsed: Vec<Reader> = Vec::new();
    for reader in readers {
        if functions_named(&reader.name) != 1 {
            return None;
        }
        if assoc_type.is_some() {
            if !matches!(reader.item.container, FunctionContainer::Trait { .. })
                || !reader.item.has_body
                || reader.item.has_self_param
            {
                return None;
            }
            parsed.push(parse_trait_reader(&reader.body)?);
        } else {
            if !matches!(
                reader.impl_context,
                crate::analysis::facts::FunctionImplContext::Free
            ) {
                return None;
            }
            parsed.push(parse_reader(&reader.body)?);
        }
    }
    let machine = |constant_value| Machine {
        readers: &parsed,
        constant: &old.name,
        constant_ty: old.ty,
        constant_value,
    };
    let before = machine(&old_value);
    let afters: Vec<Machine<'_>> = alternatives.iter().map(machine).collect();
    let first_after = afters.first()?;
    let explain = Explain {
        constant: &old.name,
        old_value: &old_value,
        new_value: alternatives
            .iter()
            .map(Value::render)
            .collect::<Vec<_>>()
            .join(" and "),
        before: &before,
    };
    let reader_names: Vec<&str> = parsed.iter().map(|reader| reader.name.as_str()).collect();

    let mut first_seen: Option<ConstFlowDetail> = None;
    let mut failing: Option<ConstFlowDetail> = None;
    let mut broke: Vec<Option<ConstFlowDetail>> = vec![None; afters.len()];
    // Whether some test was left out, so that no answer holds for "every test".
    let mut unread = false;
    'tests: for test in tests {
        if !(rules.decides)(test) {
            unread = true;
            continue;
        }
        // Whether every assertion read so far holds with the old value, and
        // with the new one.
        let (mut holds_on_old, mut holds_on_new) = (true, true);
        let mut separating: Option<ConstFlowDetail> = None;
        let mut evaluated = 0usize;
        let mut calls_evaluated = 0usize;
        let mut constant_reads = 0usize;
        // A test that is left out half-way takes its breaks with it.
        let mut test_broke: Vec<Option<ConstFlowDetail>> = vec![None; afters.len()];
        for oracle in &test.assertions {
            if !reader_names
                .iter()
                .any(|name| mentions_call(&oracle.text, name))
            {
                // `assert_eq!(LIMIT, 10)` calls no reader but fails the test
                // with the other value all the same.
                let spelled = admission::spellings(&oracle.text, &old.name);
                if spelled > 0 && (rules.has_its_own)(test) {
                    // `assert_eq!(LIMIT, 10)` of another `LIMIT`.
                    constant_reads += spelled;
                } else if let Some(assertion) = parse_assertion(&oracle.text)
                    // `LIMIT - 11` may overflow in the constant's type. The name
                    // is then not accounted for, which refuses a new-value test.
                    && !assertion.computes()
                {
                    let mut settled = true;
                    let mut with = |value: &Value| {
                        let literal = Expr::Literal(value.clone());
                        let named = BTreeMap::from([(old.name.as_str(), &literal)]);
                        let held = before.holds(&assertion.substitute(&named));
                        settled &= held.is_some();
                        held != Some(false)
                    };
                    holds_on_old &= with(&old_value);
                    holds_on_new &= with(&new_value);
                    if settled {
                        constant_reads += spelled;
                    }
                }
                continue;
            }
            let assertion = parse_assertion(&oracle.text)?;
            if let Some(self_type) = assoc_type
                && !reader_names
                    .iter()
                    .all(|name| calls_name_the_type(&oracle.text, name, self_type))
            {
                return None;
            }
            // `scale(2) - 7` may overflow in the result's type, which is not
            // known here: this test is left out, another may still decide.
            if assertion.computes_on_a_call() {
                unread = true;
                continue 'tests;
            }
            let names = assertion.call_names();
            if !assertion.has_literal_expectation()
                || names.is_empty()
                || !names
                    .iter()
                    .all(|name| reader_names.contains(&name.as_str()))
            {
                return None;
            }
            let held = before.holds(&assertion)?;
            // A rewrite has one value, and the test must pass with it.
            if rewrite && !held {
                return None;
            }
            evaluated += 1;
            calls_evaluated += names.len();
            if first_seen.is_none() {
                first_seen = Some(explain.detail(
                    test,
                    &oracle.text,
                    &assertion,
                    (first_after, &alternatives[0]),
                ));
            }
            for ((after, value), first_break) in
                afters.iter().zip(&alternatives).zip(test_broke.iter_mut())
            {
                let holds = after.holds(&assertion)?;
                if !rewrite {
                    holds_on_old &= held;
                    holds_on_new &= holds;
                }
                if holds != held {
                    // The cited result is the one that broke the assertion,
                    // not the first value tried.
                    let detail = ConstFlowDetail {
                        holds_on_new: holds,
                        ..explain.detail(test, &oracle.text, &assertion, (after, value))
                    };
                    if separating.is_none() {
                        separating = Some(detail.clone());
                    }
                    if first_break.is_none() {
                        *first_break = Some(detail);
                    }
                }
            }
        }
        // Every call of a reader in the test body must sit in an evaluated
        // assertion; a call feeding a `let` or a helper is not read.
        let body_calls = test
            .body_calls()
            .filter(|call| reader_names.contains(&call.name.as_str()))
            .count();
        if evaluated == 0 || body_calls != calls_evaluated {
            return None;
        }
        // One assertion for each value: the test fails with both.
        if !holds_on_old && !holds_on_new {
            return None;
        }
        // `if LIMIT != 10 { panic!() }` or `assert_eq!(fx::LIMIT, 10)` ties
        // the test's result to the constant in a way not evaluated here.
        let reads_elsewhere = admission::spellings_past_imports(&test.body, &old.name)
            != constant_reads
            || admission::formats_inline(&test.body, &old.name)
                > test
                    .assertions
                    .iter()
                    .filter(|oracle| admission::formats_only_its_message(&oracle.text))
                    .map(|oracle| admission::formats_inline(&oracle.text, &old.name))
                    .sum::<usize>();
        if rewrite {
            for (first, own) in broke.iter_mut().zip(test_broke) {
                *first = first.take().or(own);
            }
            continue;
        }
        if holds_on_old == holds_on_new {
            unread |= reads_elsewhere;
            continue;
        }
        // The test tells the values apart. One written for the new value
        // decides only when nothing but its reader calls depends on the
        // constant or on a reader.
        let settled = !holds_on_new
            || (assoc_type.is_none()
                && !reads_elsewhere
                && reader_names
                    .iter()
                    .map(|name| admission::spellings_past_imports(&test.body, name))
                    .sum::<usize>()
                    == calls_evaluated
                && (rules.reaches)(test));
        match separating.filter(|_| settled) {
            Some(detail) => failing = failing.or(Some(detail)),
            None => unread = true,
        }
    }
    let detail = |detail: ConstFlowDetail| ConstFlowDetail {
        tests_evaluated: tests.len(),
        rewrite,
        ..detail
    };
    if rewrite {
        // Credit only when every neighbour breaks some related assertion,
        // from any of the tests; one unnoticed neighbour leaves the edit
        // undecided. Each neighbour's breaking assertion is cited.
        let breaks = broke.into_iter().collect::<Option<Vec<_>>>()?;
        let neighbour_breaks = breaks
            .iter()
            .map(|b| {
                format!(
                    "{} breaks `{}` in `{}` (`{}` returns {})",
                    b.new_result_at, b.assertion, b.test, b.reader, b.new_result
                )
            })
            .collect();
        let first = breaks.into_iter().next()?;
        return Some(ConstFlow::Discriminated(ConstFlowDetail {
            neighbour_breaks,
            ..detail(first)
        }));
    }
    match (failing, first_seen) {
        (Some(failing), _) => Some(ConstFlow::Discriminated(detail(failing))),
        (None, Some(first)) if !unread => Some(ConstFlow::Indistinguishable(detail(first))),
        (None, _) => None,
    }
}

/// The values one below and one above `value` that its type admits. `None`
/// when `value` is not an integer or neither neighbour exists.
fn neighbours(value: &Value, ty: expr::Ty) -> Option<Vec<Value>> {
    let (Value::Int(v), expr::Ty::Int { min, max }) = (value, ty) else {
        return None;
    };
    let found: Vec<Value> = [v.checked_sub(1), v.checked_add(1)]
        .into_iter()
        .flatten()
        .filter(|n| (min..=max).contains(n))
        .map(Value::Int)
        .collect();
    (!found.is_empty()).then_some(found)
}

/// What one evaluation explains: the constant's two values and the machines
/// that hold them.
struct Explain<'a> {
    constant: &'a str,
    old_value: &'a Value,
    new_value: String,
    before: &'a Machine<'a>,
}

impl Explain<'_> {
    fn detail(
        &self,
        test: &TestSummary,
        text: &str,
        assertion: &Assertion,
        (after, at): (&Machine<'_>, &Value),
    ) -> ConstFlowDetail {
        let render = |machine: &Machine<'_>| {
            machine
                .call_result(assertion)
                .map(|value| value.render())
                .unwrap_or_default()
        };
        ConstFlowDetail {
            constant: self.constant.to_string(),
            old_value: self.old_value.render(),
            new_value: self.new_value.clone(),
            reader: assertion
                .call_names()
                .into_iter()
                .next()
                .unwrap_or_default(),
            test: test.name.clone(),
            assertion: text.split_whitespace().collect::<Vec<_>>().join(" "),
            old_result: render(self.before),
            new_result: render(after),
            new_result_at: at.render(),
            tests_evaluated: 0,
            holds_on_new: false,
            rewrite: false,
            neighbour_breaks: Vec::new(),
        }
    }
}

/// Whether every call of `name(` in `text` is spelled `self_type::name(`.
/// A trait default method reached through another type, a generic parameter
/// or an unqualified path is not the one the edited `impl` binds.
fn calls_name_the_type(text: &str, name: &str, self_type: &str) -> bool {
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let qualifier = format!("{self_type}::");
    text.match_indices(name)
        .filter(|(at, _)| {
            text[..*at].chars().next_back().is_none_or(|ch| !word(ch))
                && text[at + name.len()..].trim_start().starts_with('(')
        })
        .all(|(at, _)| {
            let before = &text[..at];
            before.ends_with(&qualifier)
                && before[..before.len() - qualifier.len()]
                    .chars()
                    .next_back()
                    .is_none_or(|ch| !word(ch) && ch != ':')
        })
}

/// Whether `text` calls `name(`: a whole-word occurrence followed by `(`.
pub(in crate::analysis) fn mentions_call(text: &str, name: &str) -> bool {
    let word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    text.match_indices(name).any(|(at, _)| {
        text[..at].chars().next_back().is_none_or(|ch| !word(ch))
            && text[at + name.len()..].trim_start().starts_with('(')
    })
}

#[cfg(test)]
mod tests;
