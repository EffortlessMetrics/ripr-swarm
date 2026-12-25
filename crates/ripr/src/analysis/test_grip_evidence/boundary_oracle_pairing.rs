//! Reuse diff's same-test boundary/oracle gate for repository tests.
use super::{CompactGripContext, FunctionSummary, RepoSeam, TestSummary};
use crate::analysis::classify::{
    OwnerPinSyntax, OwnerReturnPin, ProbeContext, WrapperEntryPairing,
    activation_and_boundary_input, has_same_test_boundary_oracle_pairing,
    has_wrapper_boundary_oracle_pairing, returned_boundary_probe, targeted_free_call_reaches_owner,
};
use crate::domain::{DeltaKind, Probe, ProbeFamily, ProbeId, SourceLocation};

pub(super) fn missing(
    seam: &RepoSeam,
    owner: Option<&FunctionSummary>,
    tests: &[&TestSummary],
    context: &CompactGripContext<'_>,
    syntax: &OwnerPinSyntax,
) -> bool {
    let index = context.index;
    let Some(owner) = owner
        .filter(|owner| owner.file == seam.file() && owner.id.0.replace('\\', "/") == seam.owner())
    else {
        return seam.kind() == crate::analysis::seams::SeamKind::PredicateBoundary;
    };
    let mut probe = Probe {
        before_condition: None,
        id: ProbeId(format!("repo-boundary-pairing:{}", seam.id().as_str())),
        location: SourceLocation::new(seam.file().to_path_buf(), seam.display_line(), 1),
        owner: Some(owner.id.clone()),
        family: ProbeFamily::Predicate,
        delta: DeltaKind::Unknown,
        before: None,
        after: Some(seam.expression().to_string()),
        expression: seam.expression().to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    };
    // A whole returned bool comparison has the same pairing obligation as
    // its predicate. Other return values gain no boundary requirement.
    if seam.kind() == crate::analysis::seams::SeamKind::ReturnValue {
        probe.family = ProbeFamily::ReturnValue;
        let projects_boundary = OwnerReturnPin::establish(&probe, owner, index)
            .is_some_and(|pin| pin.can_project_returned_boundary());
        if !projects_boundary {
            return false;
        }
        let Some(predicate) = returned_boundary_probe(&probe, owner, index, true) else {
            return false;
        };
        probe = predicate;
    }
    let chain = context.boundary_chain(owner);
    let activation = activation_and_boundary_input(
        &probe,
        Some(owner),
        tests,
        &[],
        chain.as_ref(),
        index,
        false,
        None,
    );
    // An unresolved aggregate may contain a different call's failure.
    // Direct pairing remains withheld; a separately established wrapper can only
    // pair through its own resolved activation below.
    let unresolved = activation.unresolved_boundary.is_some();
    let direct_activation = if unresolved {
        Default::default()
    } else {
        activation.activation
    };
    let probe_context = ProbeContext::new(&probe, Some(owner), Vec::new(), false, index, false);
    let entry_pin = std::cell::OnceCell::new();
    let entry_admitted =
        |test: &TestSummary, assertion: &crate::analysis::rust_index::OracleFact| {
            entry_pin
                .get_or_init(|| {
                    chain
                        .as_ref()
                        .and_then(|chain| chain.hops.last())
                        .and_then(|hop| {
                            OwnerReturnPin::establish_forwarding_entry(&probe, &hop.caller, index)
                        })
                })
                .as_ref()
                .is_some_and(|pin| {
                    pin.admits(
                        test,
                        assertion,
                        index,
                        &|file, name| {
                            index.files().get(file).is_none_or(|facts| {
                                probe_context.test_file_imports_foreign_callee_name(
                                    file,
                                    &facts.source,
                                    name,
                                )
                            })
                        },
                        syntax,
                    )
                })
        };
    let boolean_pin = super::BooleanBoundaryPin::establish(seam, Some(owner), index);
    let one_test_activation = |test: &TestSummary| {
        let entry = chain.as_ref().and_then(|chain| chain.hops.last());
        if !entry.is_some_and(|hop| {
            targeted_free_call_reaches_owner(test, &hop.caller, None, index, syntax)
        }) {
            return Default::default();
        }
        // A direct call elsewhere in this test must not suppress the
        // independently established wrapper row. Keep the original test for
        // assertion admission and identity; only the activation input's
        // call facts are narrowed to the wrapper entry.
        let mut entry_only = (*test).clone();
        entry_only.calls.retain(|call| call.name != owner.name);
        let result = activation_and_boundary_input(
            &probe,
            Some(owner),
            &[&entry_only],
            &[],
            chain.as_ref(),
            index,
            false,
            None,
        );
        if result.unresolved_boundary.is_some() {
            Default::default()
        } else {
            result.activation
        }
    };
    let loan = |test: &TestSummary, assertion: &crate::analysis::rust_index::OracleFact| {
        let facts = index.files().get(&test.file)?;
        if probe_context.test_file_imports_foreign_callee_name(
            &test.file,
            &facts.source,
            &owner.name,
        ) {
            return None;
        }
        if let (Some(test_package), Some(owner_package)) = (
            super::related_tests::package_prefix(&test.file),
            super::related_tests::package_prefix(&owner.file),
        ) && test_package != owner_package
            && index.functions().iter().any(|function| {
                function.name == owner.name
                    && super::related_tests::package_prefix(&function.file).as_deref()
                        == Some(test_package.as_str())
            })
        {
            return None;
        }
        syntax.helper_loan(test, assertion, index)
    };

    if unresolved {
        // An unresolved aggregate withholds the direct reading. It does not
        // erase a pairing the seam path's own authority established from the
        // activation rows it did resolve, so that reading decides first.
        if super::boundary_oracle_paired(seam, owner, tests, index, syntax, boolean_pin.as_ref()) {
            return false;
        }
        return !chain.as_ref().is_some_and(|chain| {
            has_wrapper_boundary_oracle_pairing(
                owner,
                tests,
                WrapperEntryPairing {
                    chain,
                    test_activation: &one_test_activation,
                    entry_admitted: &entry_admitted,
                    entry_carried: &|_, _| false,
                    entry_loan: &loan,
                },
                &|test, assertion| {
                    syntax.admits_equality_assertion(&probe, Some(owner), test, assertion, index)
                },
                index,
            )
        });
    }

    // The discriminate stage's admission predicate: the oracle must
    // distinguish the changed behavior. A weaker equality-assertion
    // admission admits an assertion whose value never reached the owner --
    // a clone-trait interception reads the owner's result as paired when it
    // cannot be.
    let admitted = |test: &TestSummary, assertion: &crate::analysis::rust_index::OracleFact| {
        super::oracle_discriminates_seam_in_test(
            seam,
            assertion,
            test,
            Some(owner),
            index,
            syntax,
            None,
        )
    };
    let direct = has_same_test_boundary_oracle_pairing(
        &probe,
        Some(owner),
        tests,
        &direct_activation,
        &admitted,
        &|test, assertion| {
            boolean_pin
                .as_ref()
                .is_some_and(|pin| pin.admits(test, assertion, index, syntax))
        },
        &loan,
        chain.as_ref().map(|chain| WrapperEntryPairing {
            chain,
            test_activation: &one_test_activation,
            entry_admitted: &entry_admitted,
            entry_carried: &|_, _| false,
            entry_loan: &loan,
        }),
        index,
    );
    // The discriminate stage already applied the seam path's own pairing
    // authority before calling this path. A second, narrower reading of the
    // same fact must not downgrade a pairing that authority established;
    // this path only adds the wrapper and returned-value readings.
    let seam_paired =
        super::boundary_oracle_paired(seam, owner, tests, index, syntax, boolean_pin.as_ref());
    if direct || seam_paired {
        return false;
    }
    // #15664: a test-local asserting helper can receive the owner's result
    // as a value, and the helper's own comparison observes the value it was
    // handed. The same authority the discriminate stage uses must decide
    // here, or one path reads a pairing as established while this one reads
    // it as missing.
    if direct_activation.missing_discriminators.is_empty()
        && tests.iter().any(|test| {
            super::helper_argument_boundary_pairing(
                &probe,
                owner,
                test,
                &direct_activation,
                index,
                // The seam path's admission predicate: the oracle must
                // distinguish the changed behavior. A weaker equality
                // assertion admits a helper assertion whose value never
                // reached the owner -- a clone-trait interception reads the
                // owner's result as paired when it cannot be.
                &|test, oracle| {
                    super::oracle_discriminates_seam_in_test(
                        seam,
                        oracle,
                        test,
                        Some(owner),
                        index,
                        syntax,
                        None,
                    )
                },
            )
        })
    {
        return false;
    }
    true
}
