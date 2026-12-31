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
            StaticLimitKind::RustReceiverStateUnresolved => 23,
            StaticLimitKind::RustPanicOutcomeUnresolved => 24,
            StaticLimitKind::RustDebugAssertionProfileUnresolved => 25,
            StaticLimitKind::RustCallFactBudget => 26,
            StaticLimitKind::RustFrameworkOracleUnresolved => 27,
            StaticLimitKind::RustPinnedShapeUnresolved => 28,
            StaticLimitKind::RustImplicitCallUnresolved => 29,
            StaticLimitKind::RustIndirectOwnerCallUnresolved => 30,
            StaticLimitKind::RustCallerLoopSelectorUnresolved => 31,
            StaticLimitKind::ProofHarnessNotEvaluated => 32,
            StaticLimitKind::RustInherentReceiverUnestablished => 33,
            StaticLimitKind::TypescriptWorkspaceDiscoveryTruncated => 34,
            StaticLimitKind::TypescriptWorkspaceReadLimited => 35,
            StaticLimitKind::RustFutureNeverPolled => 36,
            StaticLimitKind::ActivationBoundaryInputUnresolved => 37,
            StaticLimitKind::RustGatedDoctestUnread => 38,
            StaticLimitKind::RustUnownedLiteralReaderUnresolved => 39,
            StaticLimitKind::TestActivationUnresolved => 40,
            StaticLimitKind::RustComputedArmInput => 41,
            StaticLimitKind::GoBuildContextUnresolved => 42,
            StaticLimitKind::GoModuleGraphUnresolved => 43,
            StaticLimitKind::GoInterfaceDispatch => 44,
            StaticLimitKind::GoFunctionValue => 45,
            StaticLimitKind::GoCgoBoundary => 46,
            StaticLimitKind::GoAssemblyOrLinkname => 47,
            StaticLimitKind::GoConcurrencyObserver => 48,
            StaticLimitKind::GoDynamicTableOrSubtest => 49,
            StaticLimitKind::GoTestmainGate => 50,
            StaticLimitKind::GoExcludedByContext => 51,
            StaticLimitKind::GoTransitiveHelperUnresolved => 52,
            StaticLimitKind::GoCustomCmpOptions => 53,
            StaticLimitKind::GoTestVariantAmbiguous => 54,
            StaticLimitKind::GoTestRunnerUnavailable => 55,
        }
    }
    const COUNT: usize = 56;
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
        let ts = kind.next_step_for_language(Some(LanguageId::TypeScript));
        for step in [kind.next_step(), ts] {
            assert!(is_actionable(step), "{}: {step}", kind.as_str());
            assert!(!step.contains("  "), "{}: {step}", kind.as_str());
            assert_ne!(step, kind.describe(), "{}", kind.as_str());
        }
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
        .flat_map(|kind| {
            [
                kind.next_step(),
                kind.next_step_for_language(Some(LanguageId::TypeScript)),
            ]
        })
        .chain(stops.iter().map(StopReason::next_step));
    for step in steps {
        for word in banned {
            assert!(!step.contains(word), "{step}");
        }
    }
}

/// The four kinds the TypeScript adapter raises from production code never
/// tell the reader to add or change a test as the way to clear them (#17693);
/// the pinned text covers one kind exactly, the loop covers the rest.
#[test]
fn typescript_production_side_limits_say_a_test_cannot_clear_them() {
    assert_eq!(
        StaticLimitKind::DynamicDispatch.next_step_for_language(Some(LanguageId::TypeScript)),
        "Check by hand that a test pins the dispatched result for the key this change selects, \
         or confirm it with real mutation testing; a test cannot clear this limit, because it \
         comes from the changed line's computed call."
    );
    for kind in StaticLimitKind::ALL {
        for language in [LanguageId::TypeScript, LanguageId::JavaScript] {
            let step = kind.next_step_for_language(Some(language));
            if kind.is_production_side_in_typescript() {
                assert!(step.contains("a test cannot clear this limit"), "{step}");
                assert!(is_actionable(step), "{step}");
                assert!(!step.contains("Add a test"), "{step}");
                assert!(!step.contains("macro"), "{step}");
                assert!(!step.contains("Import the owner in the test"), "{step}");
            } else {
                assert_eq!(step, kind.next_step(), "{}", kind.as_str());
            }
        }
        // Other languages and an unknown language keep the shared wording.
        for language in [None, Some(LanguageId::Python), Some(LanguageId::Perl)] {
            assert_eq!(kind.next_step_for_language(language), kind.next_step());
        }
    }
}
