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

use super::{LanguageId, StaticLimitKind, StopReason};

impl StaticLimitKind {
    /// Every kind, so tests and closed consumers (for example the renderer
    /// category set in #14965, which must not shadow a typed token) can walk
    /// the vocabulary. The ordinal test keeps this list in step with the enum.
    pub const ALL: [StaticLimitKind; 56] = [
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
        StaticLimitKind::RustReceiverStateUnresolved,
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
        StaticLimitKind::TestActivationUnresolved,
        StaticLimitKind::RustComputedArmInput,
        StaticLimitKind::GoBuildContextUnresolved,
        StaticLimitKind::GoModuleGraphUnresolved,
        StaticLimitKind::GoInterfaceDispatch,
        StaticLimitKind::GoFunctionValue,
        StaticLimitKind::GoCgoBoundary,
        StaticLimitKind::GoAssemblyOrLinkname,
        StaticLimitKind::GoConcurrencyObserver,
        StaticLimitKind::GoDynamicTableOrSubtest,
        StaticLimitKind::GoTestmainGate,
        StaticLimitKind::GoExcludedByContext,
        StaticLimitKind::GoTransitiveHelperUnresolved,
        StaticLimitKind::GoCustomCmpOptions,
        StaticLimitKind::GoTestVariantAmbiguous,
        StaticLimitKind::GoTestRunnerUnavailable,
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
                "Assert the exact result that the mocked data should give, or, if the mock \
                 replaces the changed code itself, add a test that runs the real code."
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
                "Check whether a test that runs the program checks the changed behavior. ripr \
                 cannot map the spawned binary back to the changed owner; it can read a test \
                 that calls the owner directly."
            }
            StaticLimitKind::WrapperErrorBindingUnresolved => {
                "Assert the specific error variant the callee returns (`matches!` or a `match` \
                 arm), not only that an error occurred."
            }
            StaticLimitKind::PythonTransitiveReachUnresolved => {
                "Call the changed function, or the changed method on an instance of its class, \
                 directly in a test and assert on the result."
            }
            StaticLimitKind::RustAssertionContextUnresolved => {
                "Add an ungated test that uses the standard assertion macro on the changed value, \
                 and remove any glob import that rebinds that macro."
            }
            StaticLimitKind::RustLogCaptureUnresolved => {
                "Assert on the return value or a returned error in addition to the captured log \
                 records."
            }
            StaticLimitKind::RustReceiverStateUnresolved => {
                "Run the named test with the changed line undone. Add an assertion on what the \
                 changed line does to the object only if that test still passes."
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
            StaticLimitKind::TestActivationUnresolved => {
                "Add an independent test with no skip mark or collection control that asserts \
                 on the changed behavior, or check the activation condition so the related \
                 test runs where verification runs."
            }
            StaticLimitKind::RustComputedArmInput => {
                "Make sure one exact assertion calls the owner with inputs that take the changed \
                 arm (add one if none does) and check that it fails on the base revision; more \
                 tests will not change this static result."
            }
            StaticLimitKind::GoBuildContextUnresolved => {
                "Check the file's build tags and filename against the intended build context."
            }
            StaticLimitKind::GoModuleGraphUnresolved => {
                "Check the applicable `go.mod`, `go.work` and local replacement paths."
            }
            StaticLimitKind::GoInterfaceDispatch => {
                "Check which concrete receiver is assigned to the interface at this call."
            }
            StaticLimitKind::GoFunctionValue => {
                "Check the assignment of the function or bound method at the call site."
            }
            StaticLimitKind::GoCgoBoundary => {
                "Check the C declaration and implementation used by the Go caller."
            }
            StaticLimitKind::GoAssemblyOrLinkname => {
                "Check the assembly symbol or the target named by the linkname directive."
            }
            StaticLimitKind::GoConcurrencyObserver => {
                "Check the goroutine and channel operations between the changed value and its \
                 observer."
            }
            StaticLimitKind::GoDynamicTableOrSubtest => {
                "Check the row inputs and the name passed to `t.Run` for the case in question."
            }
            StaticLimitKind::GoTestmainGate => {
                "Check whether the package's `TestMain` skips, filters or repeats `m.Run`."
            }
            StaticLimitKind::GoExcludedByContext => {
                "Check which GOOS, GOARCH and build tags select the changed file."
            }
            StaticLimitKind::GoTransitiveHelperUnresolved => {
                "Check the calls after the last established edge for a further helper, a cycle or \
                 a dynamic call."
            }
            StaticLimitKind::GoCustomCmpOptions => {
                "Check the comparison options, the compared types and any `Equal` method they \
                 reach."
            }
            StaticLimitKind::GoTestVariantAmbiguous => {
                "Rename the internal or external test so each has a distinct runtime name."
            }
            StaticLimitKind::GoTestRunnerUnavailable => {
                "Check which runner or execution wrapper can run tests for the selected target."
            }
        }
    }
}

impl StaticLimitKind {
    /// True when the TypeScript/JavaScript adapter raises this kind from the
    /// changed production line or the owner's own decorator, so no change to a
    /// test can clear it (#17693).
    pub fn is_production_side_in_typescript(&self) -> bool {
        matches!(
            self,
            StaticLimitKind::DynamicDispatch
                | StaticLimitKind::Metaprogramming
                | StaticLimitKind::MissingImportGraph
                | StaticLimitKind::DecoratorIndirection
        )
    }

    /// [`Self::next_step`] for the finding's language. A TypeScript or
    /// JavaScript finding whose limit comes from production code gets a step
    /// that says a test cannot close it; every other pairing keeps the shared
    /// wording.
    pub fn next_step_for_language(&self, language: Option<LanguageId>) -> &'static str {
        if !matches!(
            language,
            Some(LanguageId::TypeScript | LanguageId::JavaScript)
        ) {
            return self.next_step();
        }
        match self {
            StaticLimitKind::DynamicDispatch => {
                "Check by hand that a test pins the dispatched result for the key this change \
                 selects, or confirm it with real mutation testing; a test cannot clear this \
                 limit, because it comes from the changed line's computed call."
            }
            StaticLimitKind::Metaprogramming => {
                "Check by hand that a test asserts on the behavior this line creates, or \
                 confirm it with real mutation testing; a test cannot clear this limit, \
                 because it comes from the changed line's Proxy, Reflect or property-definition \
                 code."
            }
            StaticLimitKind::MissingImportGraph => {
                "Check by hand that a test asserts on the effect of that call, or confirm it \
                 with real mutation testing; a test cannot clear this limit, because it comes \
                 from an import the changed production line calls."
            }
            StaticLimitKind::DecoratorIndirection => {
                "Check by hand that a test asserts on the decorated result, or confirm it \
                 with real mutation testing; a test cannot clear this limit, because it comes \
                 from a decorator on the changed owner."
            }
            _ => self.next_step(),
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
mod tests;
