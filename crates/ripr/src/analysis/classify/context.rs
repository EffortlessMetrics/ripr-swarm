use super::super::rust_index::{FunctionSummary, RustIndex, TestSummary};
use super::activation::TestValueFacts;
use super::helper_transfer::HelperChain;
use super::reveal::FileUseStatements;
use crate::domain::{Probe, ProbeFamily, RelationReason};

pub(in crate::analysis) struct ProbeContext<'a> {
    pub propagation_origin: Option<&'a crate::analysis::diff::ChangedLine>,
    pub whole_function_arm: Option<crate::analysis::probes::WholeFunctionArm>,
    pub probe: &'a Probe,
    pub owner_fn: Option<&'a FunctionSummary>,
    /// Related tests paired with their relation reason so `reveal_evidence`
    /// can tag each emitted `RelatedTest` with `relation_reason` /
    /// `relation_confidence`.
    pub related_tests: Vec<(&'a TestSummary, RelationReason)>,
    /// RIPR-SPEC-0133: true when the changed owner is an assertion-shaped
    /// helper (an oracle), computed by `classify::owner_shape` at
    /// classification time where the full index is available. Guidance is
    /// reframed for oracle-shaped owners; the exposure class never changes.
    pub owner_assertion_shaped: bool,
    /// #3296: the bounded helper-transfer chain above the owner when the
    /// owner is reached through statically resolvable callers, computed
    /// once at classification time so the relation and activation stages
    /// consume the same authority.
    pub helper_chain: Option<HelperChain>,
    /// #3296: the workspace-complete index for helper-transfer
    /// resolution inside the evidence stages.
    pub index: &'a RustIndex,
    pub workspace_complete: bool,
    /// Run-scoped per-file `use` scan, attached by the classifier; `None`
    /// (unit-test contexts) scans on every query.
    pub file_use_statements: Option<&'a FileUseStatements>,
    /// Run-scoped per-(test, owner) value facts, attached by the
    /// classifier; `None` (unit-test contexts) computes them per probe.
    pub test_value_facts: Option<&'a TestValueFacts>,
    /// Run-scoped per-(test, owner) refusal and cfg-gate computations.
    pub refusal_memo: super::RefusalMemo,
    /// Workspace expansion facts shared across probes against this immutable index.
    pub implicit_expansion: Option<&'a super::ImplicitExpansionMemo>,
    /// Run-scoped private assertion context, shared across all probes.
    pub owner_pin_syntax: Option<&'a super::OwnerPinSyntax>,
    /// Run-scoped unseen-reach scan, shared across all probes.
    pub unseen_reach_names: Option<&'a super::UnseenReachNames>,
    /// Run-scoped #5830 caller-walk memo, shared across all probes;
    /// `None` (unit-test contexts) walks per probe.
    pub owner_caller_names: Option<&'a super::super::classifier::OwnerCallerNames>,
    /// The production declarations the diff changes (#20854). `None`
    /// (unit-test contexts) reads every expected side as unmoved.
    pub moved_expectations: Option<&'a super::MovedExpectations>,
    /// Tests the diff adds or changes (#8387); ranking only. `None`
    /// (unit-test contexts) ranks nothing first.
    pub diff_touched: Option<&'a super::DiffTouchedTests>,
    /// #18826: every changed file's line counts; `None` credits no Display
    /// rendering.
    pub changed_line_counts: Option<&'a super::ChangedLineCounts>,
    /// #9173: the probe sits in a root build script no package source mounts,
    /// so no package test can call it; only changes the `no_static_path`
    /// guidance text.
    pub unmounted_build_script: bool,
    /// #9871: the same-file functions that read the changed constant when the
    /// probe declares one and tests were related through them.
    pub const_readers: Vec<&'a FunctionSummary>,
    /// The related tests only a helper-built value connects (#5334).
    pub helper_value_only: Vec<&'a TestSummary>,
    /// RIPR-SPEC-0048: what evaluating the changed constant through those
    /// readers showed; `None` when any part was unreadable.
    pub const_flow: Option<super::ConstFlow>,
    /// RIPR-SPEC-0096: what evaluating a changed `let` returned unmodified
    /// showed; `None` when any part was unreadable.
    pub binding_return_flow: Option<super::BindingReturnFlow>,
    /// Workspace root for optional admitted SCIP reference authority (#8116).
    pub workspace_root: Option<&'a std::path::Path>,
    /// When present, semantic reference edges may resolve ambiguous cross-package
    /// bare calls to the changed owner (#8116).
    pub scip_bindings: Option<&'a crate::analysis::scip::ScipReferenceBindings>,
    /// #5334: a test pins the whole text the changed line of a `Display`
    /// `fmt` writes, on the error of a workspace function it calls.
    pub display_text_flow: Option<super::DisplayTextFlow>,
    /// #5334: the assertion that notices a changed `from_str` arm.
    pub from_str_flow: Option<super::FromStrFlow>,
    /// #14852: the owner's whole-body constant tail replaced a different
    /// whole-body constant tail on the base side; `None` when any part of
    /// that reading failed.
    pub constant_tail_change: Option<super::ConstantTailChange>,
    /// #14936: the removed-only probe is a deleted early-return guard whose
    /// constant equals the candidate owner's whole-body constant tail, so no
    /// pin on the owner's return discriminates it. Only withholds credit.
    pub deleted_guard_agreement: Option<super::DeletedGuardAgreement>,
    /// #21007: the probe's line changed nothing but the text of a panic, and
    /// no related test reads that text. Only withholds credit.
    pub unread_panic_text: bool,
    /// #15104: a test may run some other function in place of the owner (a
    /// `cfg` gate on it, its enclosing items, file or module chain, or a
    /// same-path `cfg` twin), read by the shared base-owner gate decision
    /// ([`crate::analysis::diff::owner_may_be_swapped`]). The legacy
    /// whole-body constant-tail edge then claims no direct return, and no
    /// sink (including the #13037 bare-name tail sink) credits propagation.
    pub owner_may_be_swapped: bool,
    /// #16041: the only reach-establishing relations are tests that run the
    /// owner through a generic entry's trait dispatch. No hop is shown to
    /// hand the owner's result to the asserted value, so propagation abstains.
    pub generic_dispatch_only_reach: bool,
    /// #5330: the related tests reach the owner only through the method that
    /// delegates to it under its own name. That edge is reach only.
    pub namesake_delegation_only_reach: bool,
    /// #12040: the changed line is, or declares a constant named by, a
    /// same-file compile-time assertion. Selects the `compile_time_invariant`
    /// stop reason and withholds a ruled-out reach (`no_static_path`) as
    /// `static_unknown`; never promotes.
    pub compile_time_guarded: bool,
    /// #15933: the changed line, with no owner function, is an added line
    /// inside a `compile_error!` invocation of the new file (its message
    /// line when split). Selects the `compile_time_invariant` stop reason
    /// only; no stage or class changes.
    pub in_compile_error: bool,
    /// #14815: the owner's whole one-line tail gained or lost one prefix
    /// `-`/`!` on a returned parameter, with the base-side owner the diff
    /// establishes. Gives the change a return-value sink and decides its
    /// infection; `None` keeps the ordinary reading.
    pub unary_tail: Option<super::UnaryTailChange>,
    /// #20541: the constant the changed comparison names, when the diff also
    /// moves its value.
    pub moved_constant: Option<super::MovedConstant>,
    /// #14816: one `if` condition replaced by a literal `true`/`false`,
    /// with the base-side owner the diff establishes. Decides the
    /// predicate's infection by folding both versions; `None` keeps the
    /// ordinary reading.
    pub literal_condition: Option<super::LiteralConditionChange>,
    /// #5305: the probe is an inserted text-test guard whose only statement
    /// is an inserted `return Err(..);` that reads `exposed` on its own.
    pub guarded_return_exposed: bool,
    /// The verified one-line baseline when all asserted inputs agree (#15272)
    /// or the two literal count ranges themselves are equal (#18534).
    pub owner_baseline: Option<super::OwnerBaseline>,
    #[cfg(feature = "lang-rust")]
    pub tier_flow: Option<super::TierFlow>,
    /// #21357: the test that notices a changed match arm's value.
    #[cfg(feature = "lang-rust")]
    pub arm_value_flow: Option<super::ArmValueFlow>,
    /// #14387: the diff's old text of the probe's line when that line is the
    /// owner's only changed line (one replaced line, nothing else added or
    /// removed inside the owner). `None` when the diff is not at hand or
    /// changes the owner elsewhere.
    pub owner_sole_change: Option<String>,
    /// #19067: the probe the activation stage reads a moved comparison
    /// threshold's boundary from, when [`Self::owner_sole_change`] differs
    /// from the new line in the threshold alone. `None` keeps
    /// [`Self::probe`].
    pub moved_threshold_probe: Option<Probe>,
    /// #20308: the threshold moved, and no input tells the versions apart.
    pub moved_threshold_agrees: bool,
    /// #17347: the new-side lines the diff adds or removes in the probe's
    /// file. `None` when the diff is not at hand.
    pub owner_file_changed_lines: Option<Vec<usize>>,
    /// Whether the diff adds the owner, so no old body gave a value (#22220).
    pub owner_is_added: bool,
    /// #20375: the diff of the owner's file. `None` when it is not at hand.
    pub owner_file_diff: Option<&'a crate::analysis::diff::ChangedFile>,
    /// #20375: the files the diff changes. `None` when they are not at hand.
    pub changed_files: Option<&'a super::ChangedRustFiles>,
    /// #19190: the owner's text before the diff up to the probe's line, rebuilt
    /// by putting each added line there back to the removed line it replaces;
    /// later lines keep their new text. `None` when the diff is not at hand,
    /// the probe's line is the owner's only change, or that prefix has an
    /// added line with no positional replacement or a removed line that
    /// replaces nothing, so its old text is not shown.
    pub owner_old_body: Option<String>,
    /// #19793: the owner's whole text before the diff, rebuilt the same way
    /// through its last line, when the diff changes more than the probe's
    /// line. The inner `None` means the diff does not show all of it.
    pub owner_whole_old_body: Option<Option<String>>,
    /// #19572: no diff line after the probe's field line changed inside the
    /// owner, so the rebuilt old owner's suffix matches the new one.
    pub owner_suffix_unchanged: bool,
    /// #19562: the owner's whole text before the diff, when the diff shows
    /// all of it: every added line inside the owner replaces one removed line
    /// (the diff's positional pairing) and no removed line inside it replaces
    /// nothing. `None` when the diff is not at hand, the probe's line is the
    /// owner's only change, or the old owner has a different shape. Unlike
    /// `owner_old_body` it covers lines after the probe's line too, since the
    /// bare-call closed reader reads guards and the tail.
    pub owner_old_whole_body: Option<String>,
    pub byte_peek_change: Option<super::byte_peek::BytePeekChange>,
    /// #13037: the probe's return sink comes from the bare-name tail rule
    /// ([`super::returns_bare_name_tail`]), and the diff removes lines inside
    /// the owner without the tail line being the owner's only change
    /// ([`Self::owner_sole_change`]). That rule reads only the new-side
    /// owner, so an old owner that held more (a deleted early return) may
    /// have returned the pinned value too; no direct return completes. A new
    /// owner (nothing removed inside it) has no old return to agree with.
    pub bare_name_tail_unpaired: bool,
    /// #21971: the whole body of an owner this diff adds, when it only reads
    /// fields and the probe is that body.
    pub added_field_read_tail: Option<super::FieldReadTail>,
    /// #20644: the probe changes the owner's whole body, a tail alone
    /// ([`super::whole_body_tail_lost_its_old_return`]), it is not a bare-name tail, and
    /// the diff removes lines inside the owner without the tail line being
    /// its only change. The tail's value is read from the new owner alone,
    /// so a deleted early return or `let` may have made the old owner return
    /// the same value; no direct return completes.
    pub whole_body_tail_unpaired: bool,
    /// #15274 (#17301 review 7491260436): the diff removes lines inside the
    /// owner and the probe's line is not the owner's only change
    /// ([`Self::owner_sole_change`]). An error-variant pin reads only the
    /// new owner, so a removed arm or early return may have built the pinned
    /// error at the test's input too.
    pub owner_removes_unpaired: bool,
    /// #20124 review: the owner file's source and every line the diff
    /// removes from it hold only attributes that rewrite no function body
    /// ([`super::attributes_inert`]), so a float literal the owner returns
    /// is the value a call returns in both versions.
    pub owner_file_attributes_inert: bool,
    /// #21301: `exposed` would rest on a test that ripr linked to the owner by
    /// a name alone, so the evidence says that it cannot tell.
    pub credit_rests_on_a_name: bool,
}

impl<'a> ProbeContext<'a> {
    /// #19793: the owner's whole text before the diff, when the diff changes
    /// more than the probe's line and shows every old line: the rebuilt text
    /// up to that line ([`Self::owner_old_body`]) with nothing changed after
    /// it.
    ///
    /// `None` lets a reader swap the probe's old line into the new owner. For
    /// an owner with a `let` whose other lines changed too, that mix is no
    /// version of it, so an empty text stands for an old owner that is not
    /// shown: it folds to nothing and settles nothing.
    pub(in crate::analysis) fn whole_old_owner(&self) -> Option<&str> {
        self.owner_old_body
            .as_deref()
            .filter(|_| self.owner_suffix_unchanged)
            .or_else(|| {
                let mixed = self.owner_whole_old_body.is_some()
                    && self.owner_fn.is_some_and(|owner| {
                        super::contains_as_whole_word(owner.body.as_str(), "let")
                    });
                mixed.then_some("")
            })
    }

    /// #19793: the old owner a baseline fold may read.
    pub(in crate::analysis) fn baseline_owner(
        &self,
    ) -> crate::analysis::test_grip_evidence::BaselineOwner<'_> {
        use crate::analysis::test_grip_evidence::BaselineOwner;
        match &self.owner_whole_old_body {
            None => BaselineOwner::ProbeLineSwapped,
            Some(Some(old)) => BaselineOwner::Whole(old),
            Some(None) => BaselineOwner::NotShown,
        }
    }

    pub(in crate::analysis) fn new(
        probe: &'a Probe,
        owner_fn: Option<&'a FunctionSummary>,
        related_tests: Vec<(&'a TestSummary, RelationReason)>,
        owner_assertion_shaped: bool,
        index: &'a RustIndex,
        workspace_complete: bool,
    ) -> Self {
        Self {
            propagation_origin: None,
            whole_function_arm: None,
            probe,
            owner_fn,
            related_tests,
            owner_assertion_shaped,
            helper_chain: None,
            index,
            workspace_complete,
            file_use_statements: None,
            test_value_facts: None,
            refusal_memo: super::RefusalMemo::default(),
            owner_pin_syntax: None,
            changed_line_counts: None,
            implicit_expansion: None,
            unseen_reach_names: None,
            owner_caller_names: None,
            moved_expectations: None,
            diff_touched: None,
            unmounted_build_script: false,
            const_readers: Vec::new(),
            helper_value_only: Vec::new(),
            const_flow: None,
            binding_return_flow: None,
            workspace_root: None,
            scip_bindings: None,
            display_text_flow: None,
            from_str_flow: None,
            constant_tail_change: None,
            deleted_guard_agreement: None,
            unread_panic_text: false,
            owner_may_be_swapped: false,
            generic_dispatch_only_reach: false,
            namesake_delegation_only_reach: false,
            compile_time_guarded: false,
            in_compile_error: false,
            unary_tail: None,
            moved_constant: None,
            literal_condition: None,
            guarded_return_exposed: false,
            owner_baseline: None,
            #[cfg(feature = "lang-rust")]
            tier_flow: None,
            #[cfg(feature = "lang-rust")]
            arm_value_flow: None,
            owner_sole_change: None,
            moved_threshold_probe: None,
            moved_threshold_agrees: false,
            owner_file_changed_lines: None,
            owner_is_added: false,
            owner_file_diff: None,
            changed_files: None,
            owner_old_body: None,
            owner_whole_old_body: None,
            owner_suffix_unchanged: false,
            owner_old_whole_body: None,
            byte_peek_change: None,
            bare_name_tail_unpaired: false,
            added_field_read_tail: None,
            whole_body_tail_unpaired: false,
            owner_removes_unpaired: false,
            owner_file_attributes_inert: false,
            credit_rests_on_a_name: false,
        }
    }

    pub(in crate::analysis) fn with_scip_authority(
        mut self,
        workspace_root: &'a std::path::Path,
        scip_bindings: Option<&'a crate::analysis::scip::ScipReferenceBindings>,
    ) -> Self {
        self.workspace_root = Some(workspace_root);
        self.scip_bindings = scip_bindings;
        self
    }

    /// The probe the activation stage reads the changed boundary from:
    /// [`Self::moved_threshold_probe`] when the edit moved a threshold,
    /// otherwise [`Self::probe`].
    pub(in crate::analysis) fn boundary_probe(&self) -> &Probe {
        self.moved_threshold_probe.as_ref().unwrap_or(self.probe)
    }

    /// Old field-line text for a sole owner-line diff when [`Probe::before`]
    /// was not filled on the probe (#22063).
    pub(in crate::analysis) fn paired_field_line_before(&self) -> Option<&str> {
        let probe_before = self.probe.before.as_deref();
        let sole_before = self.owner_sole_change.as_deref();
        if matches!(self.probe.family, ProbeFamily::FieldConstruction)
            && let Some(sole) = sole_before
            && probe_before.is_some_and(|before| {
                !field_initializer_line_names_changed_field(before, &self.probe.expression)
            })
        {
            return Some(sole);
        }
        probe_before.or(sole_before)
    }

    /// Share one classification run's per-file `use` scan across probes.
    pub(in crate::analysis) fn with_file_use_statements(
        mut self,
        file_use_statements: &'a FileUseStatements,
    ) -> Self {
        self.file_use_statements = Some(file_use_statements);
        self
    }

    pub(in crate::analysis) fn with_implicit_expansion(
        mut self,
        memo: &'a super::ImplicitExpansionMemo,
    ) -> Self {
        self.implicit_expansion = Some(memo);
        self
    }

    pub(in crate::analysis) fn with_owner_pin_syntax(
        mut self,
        syntax: &'a super::OwnerPinSyntax,
    ) -> Self {
        self.owner_pin_syntax = Some(syntax);
        self
    }

    pub(in crate::analysis) fn with_unseen_reach_names(
        mut self,
        names: &'a super::UnseenReachNames,
    ) -> Self {
        self.unseen_reach_names = Some(names);
        self
    }

    pub(in crate::analysis) fn owner_may_be_reached_unseen(&self, owner: &FunctionSummary) -> bool {
        // An omitted file can name the owner itself or enter any caller
        // further up its chain. Only a complete index can rule both out.
        if !self.workspace_complete {
            return true;
        }
        match self.unseen_reach_names {
            Some(names) => names.may_be_entered_unseen(owner, self.index),
            None => super::owner_may_be_reached_unseen(owner, self.index),
        }
    }

    /// The callers that alone lead to `owner` when no test can run any of
    /// them, and the owner is not one no source names.
    pub(in crate::analysis) fn uncalled_callers(
        &self,
        owner: &FunctionSummary,
    ) -> Option<super::UncalledChain> {
        let names = self.unseen_reach_names?;
        names
            .may_reach_unseen(owner)
            .then(|| names.uncalled_chain(owner, self.index))?
    }

    pub(in crate::analysis) fn owner_runs_through_language_dispatch(
        &self,
        owner: &FunctionSummary,
    ) -> bool {
        match self.unseen_reach_names {
            Some(names) => names.runs_through_language_dispatch(owner),
            None => super::owner_runs_through_language_dispatch(owner, self.index),
        }
    }

    /// Share one classification run's per-test value facts across probes.
    pub(in crate::analysis) fn with_test_value_facts(
        mut self,
        test_value_facts: &'a TestValueFacts,
    ) -> Self {
        self.test_value_facts = Some(test_value_facts);
        self
    }

    /// Share the run's moved production declarations (#20854).
    pub(in crate::analysis) fn with_moved_expectations(
        mut self,
        moved: &'a super::MovedExpectations,
    ) -> Self {
        self.moved_expectations = Some(moved);
        self
    }

    /// Share the run's diff-touched test set so the finalized related-test
    /// list leads with tests the diff adds or changes (#8387).
    pub(in crate::analysis) fn with_diff_touched(
        mut self,
        diff_touched: &'a super::DiffTouchedTests,
    ) -> Self {
        self.diff_touched = Some(diff_touched);
        self
    }

    /// Share the diff's per-file changed line counts (#18826).
    pub(in crate::analysis) fn with_changed_line_counts(
        mut self,
        counts: Option<&'a super::ChangedLineCounts>,
    ) -> Self {
        self.changed_line_counts = counts;
        self
    }

    /// Share one classification run's caller-walk memo across probes.
    pub(in crate::analysis) fn with_owner_caller_names(
        mut self,
        owner_caller_names: &'a super::super::classifier::OwnerCallerNames,
    ) -> Self {
        self.owner_caller_names = Some(owner_caller_names);
        self
    }

    /// Attach the #3296 helper-transfer chain (computed once by the
    /// classifier, where the index is available).
    pub(in crate::analysis) fn with_helper_chain(
        mut self,
        helper_chain: Option<HelperChain>,
    ) -> Self {
        self.helper_chain = helper_chain;
        self
    }

    /// Whether the related test file `file` (indexed source `source`)
    /// imports `callee` from a foreign path; see
    /// `use_statements_import_foreign_callee_name`. Uses the run-scoped scan when
    /// the classifier attached one, else the index's own, so a context built
    /// per seam still scans each test file once (#8664).
    pub(in crate::analysis) fn test_file_imports_foreign_callee_name(
        &self,
        file: &std::path::Path,
        source: &str,
        callee: &str,
    ) -> bool {
        let names = self.own_crate_names(file, callee);
        let memo = self
            .file_use_statements
            .unwrap_or(&self.index.call_identity_memos.file_use_statements);
        // #7985: a macro in the test file that may define an item of the
        // name rebinds it just as a foreign import does.
        memo.imports_foreign_callee_name(file, source, callee, &names)
            || memo.macro_may_define_callee_name(
                file,
                source,
                callee,
                self.generated_owner_invocation(file, source, callee),
            )
    }

    /// The start of the owner-macro invocation in `file` that generates the
    /// owner named `callee` (RIPR-SPEC-0197, #9478), so the #7985 gate does
    /// not read the owner's own definition site as a rival definer. Only a
    /// one-line owner in the same file can be generated; anything else, or
    /// an invocation that is not the bounded owner-macro shape, reads `None`
    /// and every macro still counts.
    fn generated_owner_invocation(
        &self,
        file: &std::path::Path,
        source: &str,
        callee: &str,
    ) -> Option<u32> {
        let owner = self.owner_fn?;
        if owner.name != callee || owner.file != file || owner.start_line != owner.end_line {
            return None;
        }
        let memo = self
            .file_use_statements
            .unwrap_or(&self.index.call_identity_memos.file_use_statements);
        memo.generated_owner_invocation(file, source, callee, owner.start_line)
    }

    fn own_crate_names(
        &self,
        file: &std::path::Path,
        callee: &str,
    ) -> std::borrow::Cow<'_, std::collections::BTreeSet<String>> {
        owner_import_crate_names(self.index, self.owner_fn, file, callee)
    }

    /// Borrow just the `TestSummary` references for callers that don't need
    /// the relation reason (reach, infection, activation).
    pub(in crate::analysis) fn related_test_summaries(&self) -> Vec<&TestSummary> {
        self.related_tests.iter().map(|(t, _)| *t).collect()
    }
}

/// Crate names whose imports bind the owner for a test in `file`: the
/// root manifest's `package_names`, plus the names under which the
/// test's crate imports the owner's workspace-member library, read from
/// the manifests (`MemberCrates`; RIPR-SPEC-0197 rule 5), and those of a
/// second workspace library that re-exports the type `callee`.
pub(in crate::analysis) fn owner_import_crate_names<'i>(
    index: &'i RustIndex,
    owner_fn: Option<&FunctionSummary>,
    file: &std::path::Path,
    callee: &str,
) -> std::borrow::Cow<'i, std::collections::BTreeSet<String>> {
    // The owner's crate root from module composition, so a `src/` module
    // of a binary target is never taken for the library.
    let owner_root = owner_fn
        .and_then(|owner| super::owner_pin::target_root(&owner.file, index, &Default::default()));
    let Some(owner_root) = owner_root else {
        return if owner_fn.is_some() {
            std::borrow::Cow::Owned(Default::default())
        } else {
            std::borrow::Cow::Borrowed(&index.package_names)
        };
    };
    let mut member = index.member_crates.import_names(file, &owner_root);
    member.extend(super::call_identity::libraries_handing_on_type(
        index,
        &owner_root,
        file,
        callee,
    ));
    // A `pub use` of a foreign item under the callee's name means the
    // import may bind that item instead of the owner, unless the crate root
    // names its own.
    if member.iter().all(|name| index.package_names.contains(name))
        || index
            .member_crates
            .may_export_foreign(&owner_root, callee, || {
                super::owner_pin::library_may_export_other(index, &owner_root, callee)
            })
            && !root_item::root_names_its_own(index, &owner_root, callee, file)
    {
        return std::borrow::Cow::Borrowed(&index.package_names);
    }
    let mut names = index.package_names.clone();
    names.extend(member);
    std::borrow::Cow::Owned(names)
}

/// Whether `before` is a whole field initializer line for the field named in
/// `expression` (for example `retries: n,`), not a span cut from the diff
/// (#22063).
fn field_initializer_line_names_changed_field(before: &str, expression: &str) -> bool {
    let Some(field) = expression.split(':').next() else {
        return false;
    };
    let field = field.trim();
    if field.is_empty() {
        return false;
    }
    let before = before.trim();
    before.starts_with(field)
        && before
            .strip_prefix(field)
            .is_some_and(|rest| rest.starts_with(':') || rest.starts_with(" :"))
}

mod root_item;

#[cfg(test)]
mod tests;
