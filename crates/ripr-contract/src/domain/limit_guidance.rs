//! Classification-keyed next steps for named static limitations and stop
//! reasons.
//!
//! `describe()` on [`StaticLimitKind`] and [`StopReason`] says what ripr could
//! not resolve. `next_step()` says what the reader can do about it, so no
//! limitation is left as a bare diagnosis. Every variant is matched
//! exhaustively: a new limitation or stop reason does not compile until it has
//! guidance, and the tests below reject empty, duplicate and non-imperative
//! text.
//!
//! These are static-evidence suggestions. None claims that the suggested test
//! exists, would pass, or would change the classification.

use super::{StaticLimitKind, StopReason};

impl StaticLimitKind {
    /// Every kind, so tests and closed consumers (for example the renderer
    /// category set in #14965, which must not shadow a typed token) can walk
    /// the vocabulary. The ordinal test keeps this list in step with the enum.
    pub const ALL: [StaticLimitKind; 39] = [
        StaticLimitKind::DynamicDispatch,
        StaticLimitKind::Metaprogramming,
        StaticLimitKind::MissingImportGraph,
        StaticLimitKind::DecoratorIndirection,
        StaticLimitKind::MockedModule,
        StaticLimitKind::OpaqueCustomAssertionHelper,
        StaticLimitKind::PropertyBasedTest,
        StaticLimitKind::UnresolvedPytestFixture,
        StaticLimitKind::UnsupportedSyntax,
        StaticLimitKind::CrossLanguageOracleVisibilityUnresolved,
        StaticLimitKind::RustTransitiveReachUnresolved,
        StaticLimitKind::RustIntegrationPublicApiPathUnresolved,
        StaticLimitKind::RustTraitDispatchUnresolved,
        StaticLimitKind::RustMacroReachUnresolved,
        StaticLimitKind::RustMacroWrappedTestCallUnresolved,
        StaticLimitKind::RustMacroWrappedAssertionUnresolved,
        StaticLimitKind::RustValuePropagationUnresolved,
        StaticLimitKind::RustFieldMatchSelectorUnresolved,
        StaticLimitKind::RustSubprocessBinaryReachUnresolved,
        StaticLimitKind::WrapperErrorBindingUnresolved,
        StaticLimitKind::PythonTransitiveReachUnresolved,
        StaticLimitKind::RustAssertionContextUnresolved,
        StaticLimitKind::RustLogCaptureUnresolved,
        StaticLimitKind::RustPanicOutcomeUnresolved,
        StaticLimitKind::RustDebugAssertionProfileUnresolved,
        StaticLimitKind::RustCallFactBudget,
        StaticLimitKind::RustFrameworkOracleUnresolved,
        StaticLimitKind::RustPinnedShapeUnresolved,
        StaticLimitKind::RustImplicitCallUnresolved,
        StaticLimitKind::RustIndirectOwnerCallUnresolved,
        StaticLimitKind::RustCallerLoopSelectorUnresolved,
        StaticLimitKind::ProofHarnessNotEvaluated,
        StaticLimitKind::RustInherentReceiverUnestablished,
        StaticLimitKind::TypescriptWorkspaceDiscoveryTruncated,
        StaticLimitKind::TypescriptWorkspaceReadLimited,
        StaticLimitKind::RustFutureNeverPolled,
        StaticLimitKind::ActivationBoundaryInputUnresolved,
        StaticLimitKind::RustGatedDoctestUnread,
        StaticLimitKind::RustUnownedLiteralReaderUnresolved,
    ];

    /// What to do so ripr can settle this limitation. One imperative
    /// sentence naming the concrete test shape or setting.
    pub fn next_step(&self) -> &'static str {
        match self {
            StaticLimitKind::DynamicDispatch => {
                "Add a test that calls the changed owner directly by its own name, not through a \
                 call whose target is chosen at runtime, and assert on its result."
            }
            StaticLimitKind::Metaprogramming => {
                "Call the changed owner directly from a test instead of through the macro or \
                 generated code, and assert on its result."
            }
            StaticLimitKind::MissingImportGraph => {
                "Import the owner in the test by a static, absolute path (not a dynamic, \
                 computed or unresolved relative import) so ripr can connect the test to it."
            }
            StaticLimitKind::DecoratorIndirection => {
                "Test the undecorated function directly, and assert on the decorated result with \
                 an exact value so a wrong result fails."
            }
            StaticLimitKind::MockedModule => {
                "Add a test that runs the real implementation, with no mock replacing the \
                 changed module, and assert on its result."
            }
            StaticLimitKind::OpaqueCustomAssertionHelper => {
                "Assert inline on the changed value with the framework's own assertion \
                 (`assert_eq!`, `assert`, `expect`), or make the helper call one ripr can see."
            }
            StaticLimitKind::PropertyBasedTest => {
                "Add one example-based test with a concrete input at the changed boundary and an \
                 exact assertion; ripr cannot see the inputs a property test generates."
            }
            StaticLimitKind::UnresolvedPytestFixture => {
                "Pass the input value inline in the test body. A fixture is read only when its \
                 whole body is one of the supported shapes (for example \
                 `return OwnerClass(<literals>)`); a fixture of another shape stays unread, \
                 including one defined in a `conftest.py`."
            }
            StaticLimitKind::UnsupportedSyntax => {
                "Move the changed logic into a plain function and test that function, or report \
                 the syntax in an issue so ripr can model it."
            }
            StaticLimitKind::CrossLanguageOracleVisibilityUnresolved => {
                "Check that the external-language test (the binding or TypeScript test) asserts \
                 the changed behavior; adding a same-language test does not settle this."
            }
            StaticLimitKind::RustTransitiveReachUnresolved => {
                "Call the changed owner directly from a test if tests can name it; if it is a \
                 private helper, ripr cannot finish the call chain, so this limitation can \
                 remain even when an assertion through the public API is exact."
            }
            StaticLimitKind::RustIntegrationPublicApiPathUnresolved => {
                "Call the changed owner directly from a test if tests can name it; if it is a \
                 private helper reached only through the public API, ripr cannot trace that \
                 edge, so it stays unresolved even when the public-API assertion is exact."
            }
            StaticLimitKind::RustTraitDispatchUnresolved => {
                "Call the changed owner directly from a test if tests can name it; if it is a \
                 trait method tests run only through formatting or comparison syntax, ripr cannot \
                 trace that dispatch, so the limitation can remain even when the assertion is exact."
            }
            StaticLimitKind::RustMacroReachUnresolved => {
                "Call the changed owner directly from a plain `#[test]` body if tests can name \
                 it; if it sits behind a macro ripr does not expand, the edge can stay \
                 unresolved even with an exact assertion."
            }
            StaticLimitKind::RustMacroWrappedTestCallUnresolved => {
                "Call the changed owner from the `#[test]` body itself, outside the macro, and \
                 assert on its result."
            }
            StaticLimitKind::RustMacroWrappedAssertionUnresolved => {
                "Replace the assertion-like macro with `assert_eq!` or `assert!` on the changed \
                 value, or add one beside it."
            }
            StaticLimitKind::RustValuePropagationUnresolved => {
                "Assert the changed value itself with `assert_eq!`, rather than only a string or \
                 character operation derived from it."
            }
            StaticLimitKind::RustFieldMatchSelectorUnresolved => {
                "Call the owner with a literal value for the selecting field and `assert_eq!` on \
                 its return value."
            }
            StaticLimitKind::RustSubprocessBinaryReachUnresolved => {
                "Add a unit or library-level test that calls the changed owner directly; ripr \
                 cannot map the spawned binary back to it."
            }
            StaticLimitKind::WrapperErrorBindingUnresolved => {
                "Assert the specific error variant the callee returns (`matches!` or a `match` \
                 arm), not only that an error occurred."
            }
            StaticLimitKind::PythonTransitiveReachUnresolved => {
                "Call the changed method directly on an instance of its class in a test and \
                 assert on the result."
            }
            StaticLimitKind::RustAssertionContextUnresolved => {
                "Add an ungated test that uses the standard assertion macro on the changed value, \
                 and remove any glob import that rebinds that macro."
            }
            StaticLimitKind::RustLogCaptureUnresolved => {
                "Assert on the return value or a returned error in addition to the captured log \
                 records."
            }
            StaticLimitKind::RustPanicOutcomeUnresolved => {
                "Pin the panic with `#[should_panic(expected = \"...\")]` naming the message, or \
                 assert on a returned value, so a panic from an earlier call cannot pass it."
            }
            StaticLimitKind::RustDebugAssertionProfileUnresolved => {
                "Use `assert_eq!` instead of `debug_assert_eq!` in the test, so the check also \
                 runs under `cargo test --release`."
            }
            StaticLimitKind::RustCallFactBudget => {
                "Split the test line with many calls into separate statements so each call and \
                 assertion is visible to ripr."
            }
            StaticLimitKind::RustFrameworkOracleUnresolved => {
                "Add a direct `assert_eq!` on the changed value beside the environment, mock, \
                 expect-test or snapshot check."
            }
            StaticLimitKind::RustPinnedShapeUnresolved => {
                "Move the changed code out of the closure, returned-value statement or \
                 `let ... else` exit into a directly returned form, so the test's exact \
                 `assert_eq!` pins it."
            }
            StaticLimitKind::RustImplicitCallUnresolved => {
                "Call the changed method explicitly by its fully qualified path in the test, \
                 instead of relying on an operator, `Drop`, `Deref` or other implicit trait \
                 call, and assert on its result."
            }
            StaticLimitKind::RustIndirectOwnerCallUnresolved => {
                "Call the changed owner directly by name in the test, not as a function value, \
                 through a generating macro or as the argument of an executor helper, and \
                 assert on its result."
            }
            StaticLimitKind::RustCallerLoopSelectorUnresolved => {
                "Add a test that drives the iterator with one concrete input and asserts the \
                 changed arm's item directly, rather than only comparing the collected sequence."
            }
            StaticLimitKind::ProofHarnessNotEvaluated => {
                "Run the verifier for the harness that calls the changed owner, or add a test \
                 that calls it and asserts on its result; ripr does not evaluate the proof."
            }
            StaticLimitKind::RustInherentReceiverUnestablished => {
                "Assert on the changed method's result with the standard `assert_eq!`, in a \
                 test whose Cargo target ripr can place, so the assertion macro binding can be \
                 verified."
            }
            StaticLimitKind::TypescriptWorkspaceDiscoveryTruncated => {
                "Run ripr from a narrower root, or raise RIPR_TS_MAX_WORKSPACE_FILES (and \
                 RIPR_TS_MAX_WORKSPACE_READ_BYTES if the run then reports a read budget), then \
                 check again."
            }
            StaticLimitKind::TypescriptWorkspaceReadLimited => {
                "Run ripr from a narrower root, or raise RIPR_TS_MAX_FILE_READ_BYTES and/or \
                 RIPR_TS_MAX_WORKSPACE_READ_BYTES to read the refused sources, then check again."
            }
            StaticLimitKind::RustFutureNeverPolled => {
                "Await the changed `async fn` in an async test (for example `#[tokio::test]`), or \
                 drive its future with an executor, and assert on its result; ripr does not \
                 choose a runtime for you."
            }
            StaticLimitKind::ActivationBoundaryInputUnresolved => {
                "Add a test that calls the changed owner with inputs on each side of the \
                 boundary and asserts on its exact result; ripr cannot map the computed operand \
                 to test inputs, so it does not name those inputs for you."
            }
            StaticLimitKind::RustGatedDoctestUnread => {
                "Check the doc examples and tests that run under the owner's cfg (for example a \
                 nightly-only example) for an assertion on the changed behavior; ripr does not \
                 read examples behind that gate. Add a test only if none asserts on it."
            }
            StaticLimitKind::RustUnownedLiteralReaderUnresolved => {
                "Check whether a test compares the changed text, for example a golden file or \
                 rendered help output; ripr does not follow a string literal outside every \
                 function to the code that reads it. Add a test only if none compares it."
            }
        }
    }
}

impl StopReason {
    /// Every reason, for the same walk as [`StaticLimitKind::ALL`].
    #[cfg(test)]
    pub fn all() -> [StopReason; 17] {
        [
            StopReason::MaxDepthReached,
            StopReason::ExternalCrateBoundary,
            StopReason::DynamicDispatchUnresolved,
            StopReason::ProcMacroOpaque,
            StopReason::FixtureOpaque,
            StopReason::FeatureUnknown,
            StopReason::AsyncBoundaryOpaque,
            StopReason::NoChangedRustLine,
            StopReason::InfectionEvidenceUnknown,
            StopReason::PropagationEvidenceUnknown,
            StopReason::StaticProbeUnknown,
            StopReason::TransitiveReachUnresolved,
            StopReason::MacroReachUnresolved,
            StopReason::GapEvidenceUnresolved,
            StopReason::HelperIdentityUnresolved,
            StopReason::CompileTimeInvariant,
            StopReason::UnsafeObligation,
        ]
    }

    /// What to do about this stop. One imperative sentence.
    pub fn next_step(&self) -> &'static str {
        match self {
            StopReason::MaxDepthReached => {
                "Call the changed owner directly from a test if tests can name it; a deep call \
                 chain to a private helper stays beyond ripr's depth limit even with an exact \
                 assertion."
            }
            StopReason::ExternalCrateBoundary => {
                "Test the changed behavior at a function inside this workspace, and assert on \
                 its result there."
            }
            StopReason::DynamicDispatchUnresolved => {
                "Call the changed owner directly by its own name in a test, not through a \
                 dynamically dispatched call, and assert on its result."
            }
            StopReason::ProcMacroOpaque => {
                "Call the changed owner directly from a test, outside the macro, and assert on \
                 its result."
            }
            StopReason::FixtureOpaque => {
                "Pass a literal input in the test, or assert on a value derived from the fixture \
                 with an exact `assert_eq!`."
            }
            StopReason::FeatureUnknown => {
                "Add a test that builds without the gating feature and asserts on the changed \
                 owner's result."
            }
            StopReason::AsyncBoundaryOpaque => {
                "Await the changed function in the test and assert on its output, rather than \
                 only spawning it."
            }
            StopReason::NoChangedRustLine => {
                "Check the tests that use the macro, attribute or item holding the change, since \
                 ripr cannot trace a change outside a function; if the line is inside an \
                 ordinary function, report the shape in an issue."
            }
            StopReason::InfectionEvidenceUnknown => {
                "Add a test input that reaches the changed value, such as a boundary value, \
                 then assert on the result."
            }
            StopReason::PropagationEvidenceUnknown => {
                "Assert on the value the change flows into (the return value or an observable \
                 field), not only on success."
            }
            StopReason::StaticProbeUnknown => {
                "Add a test that calls the changed code and asserts an exact result."
            }
            StopReason::TransitiveReachUnresolved => {
                "Call the changed owner directly from a test if tests can name it; if it is \
                 private or reached only through private helpers, ripr cannot finish the call \
                 chain, so the edge can stay unresolved even with an exact assertion."
            }
            StopReason::MacroReachUnresolved => {
                "Call the changed owner directly from a plain `#[test]` body if tests can name \
                 it; if it sits behind a macro ripr does not expand, the edge stays \
                 unresolved even with an exact assertion."
            }
            StopReason::GapEvidenceUnresolved => {
                "Make the related test's assertion a plain `assert_eq!` on the changed value in \
                 a test that always runs, so ripr can tie it to this change."
            }
            StopReason::HelperIdentityUnresolved => {
                "Call the changed function by its full path in the test so the call binds to one \
                 function; rename a same-named function only if the path is not enough."
            }
            StopReason::CompileTimeInvariant => {
                "Check the compile-time assertion by building with the target, features and \
                 cfg that include it (a gated assertion is not compiled otherwise); no test \
                 run observes it, so do not add a test for it."
            }
            StopReason::UnsafeObligation => {
                "Check the safety contract and every caller or assumption site by hand; a \
                 safe-code test cannot discharge an unsafe obligation, so do not add one for it."
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A next step starts with an imperative verb the reader can act on.
    fn is_actionable(step: &str) -> bool {
        const VERBS: [&str; 17] = [
            "Add", "Call", "Import", "Test", "Assert", "Define", "Move", "Check", "Replace", "Use",
            "Pin", "Split", "Make", "Run", "Await", "Rename", "Pass",
        ];
        step.ends_with('.')
            && step.len() <= 300
            && VERBS.iter().any(|verb| {
                step.strip_prefix(verb)
                    .is_some_and(|rest| rest.starts_with(' '))
            })
    }

    #[test]
    fn static_limit_kinds_all_is_a_gap_free_ordinal_sequence() {
        // The exhaustive match forces an arm for a new variant; `ALL` must
        // list each variant once, in order.
        fn ordinal(kind: StaticLimitKind) -> usize {
            match kind {
                StaticLimitKind::DynamicDispatch => 0,
                StaticLimitKind::Metaprogramming => 1,
                StaticLimitKind::MissingImportGraph => 2,
                StaticLimitKind::DecoratorIndirection => 3,
                StaticLimitKind::MockedModule => 4,
                StaticLimitKind::OpaqueCustomAssertionHelper => 5,
                StaticLimitKind::PropertyBasedTest => 6,
                StaticLimitKind::UnresolvedPytestFixture => 7,
                StaticLimitKind::UnsupportedSyntax => 8,
                StaticLimitKind::CrossLanguageOracleVisibilityUnresolved => 9,
                StaticLimitKind::RustTransitiveReachUnresolved => 10,
                StaticLimitKind::RustIntegrationPublicApiPathUnresolved => 11,
                StaticLimitKind::RustTraitDispatchUnresolved => 12,
                StaticLimitKind::RustMacroReachUnresolved => 13,
                StaticLimitKind::RustMacroWrappedTestCallUnresolved => 14,
                StaticLimitKind::RustMacroWrappedAssertionUnresolved => 15,
                StaticLimitKind::RustValuePropagationUnresolved => 16,
                StaticLimitKind::RustFieldMatchSelectorUnresolved => 17,
                StaticLimitKind::RustSubprocessBinaryReachUnresolved => 18,
                StaticLimitKind::WrapperErrorBindingUnresolved => 19,
                StaticLimitKind::PythonTransitiveReachUnresolved => 20,
                StaticLimitKind::RustAssertionContextUnresolved => 21,
                StaticLimitKind::RustLogCaptureUnresolved => 22,
                StaticLimitKind::RustPanicOutcomeUnresolved => 23,
                StaticLimitKind::RustDebugAssertionProfileUnresolved => 24,
                StaticLimitKind::RustCallFactBudget => 25,
                StaticLimitKind::RustFrameworkOracleUnresolved => 26,
                StaticLimitKind::RustPinnedShapeUnresolved => 27,
                StaticLimitKind::RustImplicitCallUnresolved => 28,
                StaticLimitKind::RustIndirectOwnerCallUnresolved => 29,
                StaticLimitKind::RustCallerLoopSelectorUnresolved => 30,
                StaticLimitKind::ProofHarnessNotEvaluated => 31,
                StaticLimitKind::RustInherentReceiverUnestablished => 32,
                StaticLimitKind::TypescriptWorkspaceDiscoveryTruncated => 33,
                StaticLimitKind::TypescriptWorkspaceReadLimited => 34,
                StaticLimitKind::RustFutureNeverPolled => 35,
                StaticLimitKind::ActivationBoundaryInputUnresolved => 36,
                StaticLimitKind::RustGatedDoctestUnread => 37,
                StaticLimitKind::RustUnownedLiteralReaderUnresolved => 38,
            }
        }
        const COUNT: usize = 39;
        assert_eq!(StaticLimitKind::ALL.len(), COUNT);
        let ordinals: Vec<usize> = StaticLimitKind::ALL.iter().copied().map(ordinal).collect();
        assert_eq!(
            ordinals,
            (0..StaticLimitKind::ALL.len()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn stop_reasons_all_is_a_gap_free_ordinal_sequence() {
        fn ordinal(reason: &StopReason) -> usize {
            match reason {
                StopReason::MaxDepthReached => 0,
                StopReason::ExternalCrateBoundary => 1,
                StopReason::DynamicDispatchUnresolved => 2,
                StopReason::ProcMacroOpaque => 3,
                StopReason::FixtureOpaque => 4,
                StopReason::FeatureUnknown => 5,
                StopReason::AsyncBoundaryOpaque => 6,
                StopReason::NoChangedRustLine => 7,
                StopReason::InfectionEvidenceUnknown => 8,
                StopReason::PropagationEvidenceUnknown => 9,
                StopReason::StaticProbeUnknown => 10,
                StopReason::TransitiveReachUnresolved => 11,
                StopReason::MacroReachUnresolved => 12,
                StopReason::GapEvidenceUnresolved => 13,
                StopReason::HelperIdentityUnresolved => 14,
                StopReason::CompileTimeInvariant => 15,
                StopReason::UnsafeObligation => 16,
            }
        }
        const COUNT: usize = 17;
        let all = StopReason::all();
        assert_eq!(all.len(), COUNT);
        let ordinals: Vec<usize> = all.iter().map(ordinal).collect();
        assert_eq!(ordinals, (0..all.len()).collect::<Vec<_>>());
    }

    #[test]
    fn every_static_limit_names_an_actionable_next_step() {
        for kind in StaticLimitKind::ALL {
            let step = kind.next_step();
            assert!(is_actionable(step), "{}: {step}", kind.as_str());
            assert!(!step.contains("  "), "{}: {step}", kind.as_str());
            assert_ne!(step, kind.describe(), "{}", kind.as_str());
        }
    }

    /// `dynamic_dispatch` is produced by the Python, TypeScript and Perl
    /// adapters and by no Rust producer, so its reader-facing text must not
    /// describe the limit in Rust-only terms (#15617).
    #[test]
    fn dynamic_dispatch_text_uses_no_rust_only_vocabulary() {
        const RUST_ONLY: [&str; 6] = ["trait", "traits", "dyn", "impl", "crate", "crates"];
        let texts = [
            StaticLimitKind::DynamicDispatch.describe(),
            StaticLimitKind::DynamicDispatch.next_step(),
            StopReason::DynamicDispatchUnresolved.describe(),
            StopReason::DynamicDispatchUnresolved.next_step(),
        ];
        for text in texts {
            let lower = text.to_lowercase();
            for word in lower.split(|ch: char| !ch.is_ascii_alphanumeric()) {
                assert!(!RUST_ONLY.contains(&word), "`{word}` in: {text}");
            }
        }
        // The description still says what makes the dispatch unresolvable.
        assert!(
            StaticLimitKind::DynamicDispatch
                .describe()
                .contains("chosen at runtime")
        );
    }

    #[test]
    fn every_stop_reason_names_an_actionable_next_step() {
        for reason in StopReason::all() {
            let step = reason.next_step();
            assert!(is_actionable(step), "{}: {step}", reason.as_str());
            assert!(!step.contains("  "), "{}: {step}", reason.as_str());
        }
    }

    #[test]
    fn no_changed_rust_line_step_does_not_ask_the_user_to_move_the_line() {
        let step = StopReason::NoChangedRustLine.next_step();
        assert!(!step.contains("Make sure"), "{step}");
        assert!(!step.contains("sits inside"), "{step}");
        assert!(
            step.contains("cannot trace")
                && step.contains("Check the tests")
                && step.contains("report the shape in an issue"),
            "{step}"
        );
    }

    #[test]
    fn unresolved_pytest_fixture_advice_does_not_prescribe_defining_the_fixture() {
        let step = StaticLimitKind::UnresolvedPytestFixture.next_step();
        assert!(!step.contains("Define the fixture"), "{step}");
        assert!(
            step.contains("inline")
                && step.contains("whole body")
                && step.contains("another shape stays unread"),
            "{step}"
        );
    }

    #[test]
    fn next_steps_are_distinct_per_kind() {
        let mut seen = std::collections::BTreeSet::new();
        for kind in StaticLimitKind::ALL {
            assert!(
                seen.insert(kind.next_step()),
                "{} repeats another kind's next step",
                kind.as_str()
            );
        }
    }

    #[test]
    fn next_steps_are_distinct_per_stop_reason() {
        let mut seen = std::collections::BTreeSet::new();
        for reason in StopReason::all() {
            assert!(
                seen.insert(reason.next_step()),
                "{} repeats another stop reason's next step",
                reason.as_str()
            );
        }
    }

    /// An unresolved reach edge may sit behind a private helper no test can
    /// name, so these steps must say when a test shape cannot close the edge
    /// instead of promising that one will.
    #[test]
    fn unresolved_edge_next_steps_are_conditional_and_name_the_limit() {
        let kinds = [
            StaticLimitKind::RustTransitiveReachUnresolved,
            StaticLimitKind::RustIntegrationPublicApiPathUnresolved,
            StaticLimitKind::RustMacroReachUnresolved,
        ];
        let stops = [
            StopReason::MaxDepthReached,
            StopReason::TransitiveReachUnresolved,
            StopReason::MacroReachUnresolved,
        ];
        let steps = kinds
            .iter()
            .map(StaticLimitKind::next_step)
            .chain(stops.iter().map(StopReason::next_step));
        for step in steps {
            assert!(step.contains("if tests can name it"), "{step}");
            assert!(
                step.contains("even with an exact") || step.contains("even when"),
                "{step}"
            );
            assert!(!step.contains("so the path is visible"), "{step}");
        }
    }

    #[test]
    fn helper_identity_next_step_binds_by_full_path() {
        let step = StopReason::HelperIdentityUnresolved.next_step();
        assert!(step.contains("full path"), "{step}");
    }

    #[test]
    fn next_steps_make_no_runtime_or_coverage_claim() {
        let banned = ["will pass", "is covered", "guarantee"];
        let stops = StopReason::all();
        let steps = StaticLimitKind::ALL
            .iter()
            .map(StaticLimitKind::next_step)
            .chain(stops.iter().map(StopReason::next_step));
        for step in steps {
            for word in banned {
                assert!(!step.contains(word), "{step}");
            }
        }
    }
}
