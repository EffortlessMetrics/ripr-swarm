#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::syntax"))]
use super::*;

#[test]
fn only_a_cfg_test_definition_gate_is_read_as_in_scope() {
    let source = |gate: &str| {
        format!(
            "{gate}\nmacro_rules! check {{\n    ($v:expr) => {{ assert_eq!($v, 1) }};\n}}\n#[test]\nfn t() {{\n    check!(f());\n}}\n"
        )
    };
    assert_eq!(local_macro_calls(&source("#[cfg(test)]")).len(), 1);
    assert_eq!(local_macro_calls(&source("#[cfg( test )]")).len(), 1);
    for gate in [
        "#[cfg(not(test))]",
        "#[cfg(feature = \"x\")]",
        "#[cfg(all(test, unix))]",
        "#[cfg(any())]",
    ] {
        assert!(local_macro_calls(&source(gate)).is_empty(), "{gate}");
    }
}

#[test]
fn statement_call_of_a_unique_macro_is_reported_with_its_arms() -> Result<(), String> {
    let calls = local_macro_calls(
        r#"
macro_rules! check {
    ($v:expr) => {{ assert_eq!($v, 1); }};
}

#[test]
fn a() {
    check!(compute());
}
"#,
    );
    let [call] = calls.as_slice() else {
        return Err(format!("expected one call, got {calls:?}"));
    };
    assert_eq!(call.macro_name, "check");
    assert_eq!(call.function, "a");
    assert_eq!(call.start_line, 8);
    assert_eq!(call.arms.len(), 1);
    assert!(call.arms[0].transcriber.contains("assert_eq!"));
    assert_eq!(call.arms[0].matcher, "($v:expr)");
    Ok(())
}

#[test]
fn refuses_calls_that_may_not_run_or_resolve_elsewhere() {
    for body in [
        "let f = || check!(1); f();",
        "if flag { check!(1); }",
        "for _ in 0..1 { check!(1); }",
        "async { check!(1); };",
        "{ check!(1); }",
        "#[cfg(unix)] check!(1);",
        "fn inner() { check!(1); }",
        "macro_rules! check { ($v:expr) => {}; }",
    ] {
        let source = format!(
            "macro_rules! check {{ ($v:expr) => {{ assert_eq!($v, 1); }}; }}\n#[test]\nfn a() {{ {body} }}\n"
        );
        let calls = local_macro_calls(&source);
        assert!(
            calls.iter().all(|call| call.function != "a"),
            "{body} must not attribute a call: {calls:?}"
        );
    }
}

#[test]
fn refuses_duplicate_imported_gated_and_unscoped_definitions() {
    for source in [
        // Duplicate name.
        "macro_rules! check { ($v:expr) => { assert_eq!($v, 1); }; }\nmod m { macro_rules! check { ($v:expr) => {}; } }\n#[test]\nfn a() { check!(1); }\n",
        // Imported name.
        "use other::check;\nmacro_rules! check { ($v:expr) => { assert_eq!($v, 1); }; }\n#[test]\nfn a() { check!(1); }\n",
        // Behind a cfg.
        "#[cfg(unix)]\nmacro_rules! check { ($v:expr) => { assert_eq!($v, 1); }; }\n#[test]\nfn a() { check!(1); }\n",
        // Defined after the call.
        "#[test]\nfn a() { check!(1); }\nmacro_rules! check { ($v:expr) => { assert_eq!($v, 1); }; }\n",
        // Defined in a module that does not enclose the call.
        "mod m { macro_rules! check { ($v:expr) => { assert_eq!($v, 1); }; } }\n#[test]\nfn a() { check!(1); }\n",
    ] {
        assert!(
            local_macro_calls(source).is_empty(),
            "must refuse: {source}"
        );
    }
}
