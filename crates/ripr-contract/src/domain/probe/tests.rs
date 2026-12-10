use super::{Probe, ProbeFamily};
use crate::domain::{DeltaKind, ProbeId, SourceLocation};
use std::path::PathBuf;

fn probe_over(family: ProbeFamily, expression: &str) -> Probe {
    Probe {
        before_condition: None,
        id: ProbeId("probe:src_lib_rs:2:static_unknown".to_string()),
        location: SourceLocation {
            file: PathBuf::from("src/lib.rs"),
            line: 2,
            column: 1,
        },
        owner: None,
        family,
        delta: DeltaKind::Unknown,
        before: None,
        after: None,
        expression: expression.to_string(),
        expected_sinks: Vec::new(),
        required_oracles: Vec::new(),
    }
}

#[test]
fn changed_const_name_reads_only_const_and_static_items() {
    let name = |expression: &str| {
        probe_over(ProbeFamily::StaticUnknown, expression)
            .changed_const_name()
            .map(str::to_string)
    };
    for (expression, expected) in [
        ("const CAP: u64 = 5_000;", "CAP"),
        ("pub const CAP: u64 = 5;", "CAP"),
        ("pub(crate) const CAP_2: u64 = 5;", "CAP_2"),
        ("static LIMIT: u32 = 3;", "LIMIT"),
        ("pub static mut LIMIT: u32 = 3;", "LIMIT"),
    ] {
        assert_eq!(name(expression).as_deref(), Some(expected), "{expression}");
    }
    for expression in [
        "const fn cap() -> u64 { 5 }",
        "let const_limit = 3;",
        "const _: () = ();",
        "pub const",
        "x = 1;",
        "const N: usize,",
    ] {
        assert_eq!(name(expression), None, "{expression}");
    }
    assert_eq!(
        probe_over(ProbeFamily::Predicate, "const CAP: u64 = 5;").changed_const_name(),
        None,
        "only a static_unknown probe names a changed constant"
    );
}

#[test]
fn a_changed_constant_offers_a_stub_route_but_other_static_unknown_probes_do_not() {
    assert!(probe_over(ProbeFamily::StaticUnknown, "const CAP: u64 = 5;").offers_stub_route());
    assert!(!probe_over(ProbeFamily::StaticUnknown, "mystery!();").offers_stub_route());
    assert!(probe_over(ProbeFamily::Predicate, "a > b").offers_stub_route());
}

#[test]
fn compile_time_invariant_gloss_is_conditional() {
    let gloss = StopReason::CompileTimeInvariant.describe();
    assert!(
        gloss.contains("can prevent builds that evaluate it"),
        "{gloss}"
    );
}

/// #4323: every stop-reason gloss is one clean clause (no whitespace runs
/// from broken literal continuations) and differs from its token.
#[test]
fn stop_reason_glosses_are_clean_prose() {
    for reason in [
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
    ] {
        let gloss = reason.describe();
        assert!(!gloss.contains("  "), "{}: {gloss}", reason.as_str());
        assert!(!gloss.contains('_'), "{}: {gloss}", reason.as_str());
        assert!(!gloss.ends_with('.'), "{}: {gloss}", reason.as_str());
    }
}
use super::{FlowSinkKind, StopReason, ValueContext};
use crate::domain::ExposureClass;

#[test]
fn flow_sink_kind_labels_are_stable_contract_terms() {
    let cases = [
        (FlowSinkKind::ReturnValue, "return_value", "returned value"),
        (FlowSinkKind::ErrorVariant, "error_variant", "error variant"),
        (
            FlowSinkKind::StructField,
            "struct_field",
            "constructed field",
        ),
        (
            FlowSinkKind::EventCall,
            "event_call",
            "event or outbound call",
        ),
        (FlowSinkKind::StateWrite, "state_write", "state write"),
        (
            FlowSinkKind::Persistence,
            "persistence",
            "persistence write",
        ),
        (FlowSinkKind::LogMessage, "log_message", "log message"),
        (
            FlowSinkKind::ConfigChange,
            "config_change",
            "configuration change",
        ),
        (FlowSinkKind::CallEffect, "call_effect", "call effect"),
        (FlowSinkKind::MatchArm, "match_arm", "match arm result"),
        (FlowSinkKind::Unknown, "unknown", "unknown sink"),
    ];

    for (kind, value, label) in cases {
        assert_eq!(kind.as_str(), value);
        assert_eq!(kind.label(), label);
    }
}

#[test]
fn stop_reason_for_unknown_class_matches_contract() {
    assert_eq!(
        StopReason::for_unknown_class(&ExposureClass::PropagationUnknown)
            .map(|reason| reason.as_str()),
        Some("propagation_evidence_unknown")
    );
    assert_eq!(StopReason::for_unknown_class(&ExposureClass::Exposed), None);
}

#[test]
fn value_context_labels_are_stable_contract_terms() {
    let cases = [
        (ValueContext::FunctionArgument, "function_argument"),
        (ValueContext::AssertionArgument, "assertion_argument"),
        (ValueContext::BuilderMethod, "builder_method"),
        (ValueContext::TableRow, "table_row"),
        (ValueContext::EnumVariant, "enum_variant"),
        (ValueContext::Constant, "constant"),
        (ValueContext::ReturnValue, "return_value"),
        (ValueContext::Unknown, "unknown"),
    ];

    for (context, value) in cases {
        assert_eq!(context.as_str(), value);
    }
}
