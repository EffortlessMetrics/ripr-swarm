#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::perl"))]
use super::*;

#[test]
fn perl_static_limit_maps_boundary_facts_without_message_parsing() {
    let cases = [
        (
            BoundaryKind::DynamicDispatch,
            Some(StaticLimitKind::DynamicDispatch),
        ),
        (
            BoundaryKind::ModuleResolutionUnknown,
            Some(StaticLimitKind::MissingImportGraph),
        ),
        (
            BoundaryKind::GeneratedSymbol,
            Some(StaticLimitKind::Metaprogramming),
        ),
        (
            BoundaryKind::RoleComposition,
            Some(StaticLimitKind::Metaprogramming),
        ),
        (
            BoundaryKind::MonkeypatchOrSymbolPatch,
            Some(StaticLimitKind::Metaprogramming),
        ),
        (
            BoundaryKind::EvalOrStringCode,
            Some(StaticLimitKind::Metaprogramming),
        ),
        (
            BoundaryKind::SymbolTableMutation,
            Some(StaticLimitKind::Metaprogramming),
        ),
        (
            BoundaryKind::FrameworkIndirection,
            Some(StaticLimitKind::DecoratorIndirection),
        ),
        (
            BoundaryKind::UnknownHelper,
            Some(StaticLimitKind::OpaqueCustomAssertionHelper),
        ),
        (
            BoundaryKind::UnsupportedSyntax,
            Some(StaticLimitKind::UnsupportedSyntax),
        ),
        (BoundaryKind::MissingTestRunner, None),
        (BoundaryKind::MissingDiffOwner, None),
        (BoundaryKind::PacketIncomplete, None),
        (BoundaryKind::PartialEmitter, None),
        (BoundaryKind::Unknown, None),
    ];

    for (boundary, expected) in cases {
        assert_eq!(boundary_kind(boundary), expected, "{boundary:?}");
    }
}

#[test]
fn perl_static_limit_maps_stable_limitation_codes() {
    let cases = [
        ("dynamic_dispatch", StaticLimitKind::DynamicDispatch),
        (
            "module_resolution_unknown",
            StaticLimitKind::MissingImportGraph,
        ),
        ("generated_symbol", StaticLimitKind::Metaprogramming),
        (
            "decorator_indirection",
            StaticLimitKind::DecoratorIndirection,
        ),
        ("mocked_module", StaticLimitKind::MockedModule),
        (
            "framework_indirection",
            StaticLimitKind::OpaqueCustomAssertionHelper,
        ),
        ("parse_failure", StaticLimitKind::UnsupportedSyntax),
    ];

    for (code, expected) in cases {
        assert_eq!(limitation_kind(code), Some(expected), "{code}");
    }
    assert_eq!(limitation_kind("narrowed_representation"), None);
    assert_eq!(limitation_kind("packet_incomplete"), None);
}

#[test]
fn perl_static_limit_keeps_operational_limitations_blocking_without_a_label() {
    for code in [
        "missing_test_runner",
        "missing_diff_owner",
        "narrowed_representation",
        "packet_incomplete",
        "partial_emitter",
        "unknown",
    ] {
        assert!(super::super::limitation_kind_blocks_strict_actionability(
            code
        ));
        assert_eq!(limitation_kind(code), None, "{code} must remain untyped");
    }
}

#[test]
fn perl_static_limit_prefers_the_most_specific_earned_category() {
    let mut selected = Some(StaticLimitKind::DynamicDispatch);
    select_more_specific(&mut selected, StaticLimitKind::Metaprogramming);
    select_more_specific(&mut selected, StaticLimitKind::OpaqueCustomAssertionHelper);
    select_more_specific(&mut selected, StaticLimitKind::UnsupportedSyntax);

    assert_eq!(selected, Some(StaticLimitKind::UnsupportedSyntax));
}
