use super::{compiled_out_on_native_host, is_native_host_test_build};
use ra_ap_syntax::{AstNode, Edition, SourceFile, ast};
use std::collections::BTreeSet;

/// Whether the first `use` item of `source` is compiled out on a native host.
fn use_compiled_out(source: &str) -> bool {
    let parse = SourceFile::parse(source, Edition::CURRENT);
    assert!(parse.errors().is_empty(), "{source}: {:?}", parse.errors());
    let import = parse.tree().syntax().descendants().find_map(ast::Use::cast);
    assert!(import.is_some(), "{source}: no `use`");
    import.is_some_and(|import| compiled_out_on_native_host(import.syntax()))
}

#[test]
fn a_positive_wasm_gate_compiles_the_item_out() {
    for gate in [
        "#[cfg(target_family = \"wasm\")]",
        "#[cfg(target_arch = \"wasm32\")]",
        "#[cfg(all(target_family = \"wasm\", not(target_os = \"wasi\")))]",
        "#[cfg(any(target_arch = \"wasm32\", target_arch = \"wasm64\"))]",
        "#[doc = \"browser runner\"]\n#[cfg(target_family = \"wasm\")]",
    ] {
        assert!(
            use_compiled_out(&format!("{gate}\nuse a::b as test;\n")),
            "{gate}"
        );
    }
    // A gate on an enclosing module compiles out everything in it.
    assert!(use_compiled_out(
        "#[cfg(target_family = \"wasm\")]\nmod browser {\n    use a::b as test;\n}\n"
    ));
}

#[test]
fn every_other_gate_keeps_the_item() {
    for gate in [
        "",
        "#[cfg(unix)]",
        "#[cfg(test)]",
        "#[cfg(feature = \"wasm\")]",
        "#[cfg(not(target_family = \"wasm\"))]",
        "#[cfg(target_os = \"wasi\")]",
        "#[cfg(any(target_family = \"wasm\", unix))]",
        "#[cfg(all(unix, not(target_family = \"wasm\")))]",
        "#[cfg_attr(target_family = \"wasm\", allow(unused))]",
        "#[cfg(target_family = \"wasmx\")]",
        "#[allow(unused_imports)]",
    ] {
        assert!(
            !use_compiled_out(&format!("{gate}\nuse a::b as test;\n")),
            "{gate}"
        );
    }
    // A gate on a sibling item says nothing about this one.
    assert!(!use_compiled_out(
        "#[cfg(target_family = \"wasm\")]\nconst BROWSER: bool = true;\nuse a::b as test;\n"
    ));
}

#[test]
fn only_the_marked_default_set_is_a_native_host_build() {
    assert!(!is_native_host_test_build(None));
    assert!(!is_native_host_test_build(Some(&BTreeSet::from([
        "std".to_string()
    ]))));
    assert!(is_native_host_test_build(Some(&BTreeSet::from([
        "std".to_string(),
        crate::analysis::facts::NATIVE_HOST_TEST_BUILD.to_string(),
    ]))));
}
