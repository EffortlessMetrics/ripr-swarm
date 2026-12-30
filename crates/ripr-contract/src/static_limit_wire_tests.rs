//! Exercise the serialized contract from outside the domain layer.

use crate::domain::StaticLimitKind;

#[test]
fn static_limit_serde_preserves_the_wire_bytes() -> Result<(), serde_json::Error> {
    for kind in StaticLimitKind::ALL {
        let wire = format!(r#""{}""#, kind.as_str());
        assert_eq!(serde_json::to_string(&kind)?, wire);
        assert_eq!(serde_json::from_str::<StaticLimitKind>(&wire)?, kind);
    }
    Ok(())
}

#[test]
fn go_static_limits_round_trip_with_their_stop_condition() -> Result<(), serde_json::Error> {
    for (token, condition) in [
        ("go_build_context_unresolved", "no configured build context"),
        ("go_module_graph_unresolved", "module or workspace"),
        ("go_interface_dispatch", "interface method"),
        ("go_function_value", "function or method value"),
        ("go_cgo_boundary", "cgo"),
        ("go_assembly_or_linkname", "assembly or `go:linkname`"),
        ("go_concurrency_observer", "goroutine or channel"),
        ("go_dynamic_table_or_subtest", "table row or subtest"),
        ("go_testmain_gate", "skip, filter or repeat `m.Run`"),
        (
            "go_excluded_by_context",
            "configured build context excludes",
        ),
        ("go_transitive_helper_unresolved", "cycle or dynamic edge"),
        ("go_custom_cmp_options", "go-cmp options"),
        (
            "go_test_variant_ambiguous",
            "share the selected runtime name",
        ),
        (
            "go_test_runner_unavailable",
            "no established compatible test runner",
        ),
    ] {
        let wire = format!(r#""{token}""#);
        let kind: StaticLimitKind = serde_json::from_str(&wire)?;
        assert_eq!(kind.as_str(), token);
        assert_eq!(serde_json::to_string(&kind)?, wire);
        assert!(
            kind.describe().contains(condition),
            "{token}: {}",
            kind.describe()
        );
    }

    for alias in [
        "go_dynamic_dispatch",
        "go_missing_import_graph",
        "go_custom_assertion",
        "go_test_main_gate",
    ] {
        assert!(
            serde_json::from_value::<StaticLimitKind>(serde_json::json!(alias)).is_err(),
            "{alias}"
        );
    }
    Ok(())
}
