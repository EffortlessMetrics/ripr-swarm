#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

fn owner(file: &str) -> TypeScriptOwner {
    TypeScriptOwner {
        name: "cart".into(),
        file: file.into(),
        start_line: 1,
        end_line: 2,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
        class_default_export: false,
        default_object_keys: Vec::new(),
        default_object_unsafe_siblings: Vec::new(),
        commonjs_default_export: false,
        commonjs_whole_function: false,
        rebound_export_slots: Vec::new(),
        constructor_callback: false,
        module_entries: Vec::new(),
        arity: None,
        params: Vec::new(),
        source_text: None,
    }
}

/// The static-limit cross-package reference gate must use the same
/// module identity as related-test credit. Before delegation, this gate
/// compared normalized_relative_import_module with normalized_module_path;
/// that was equivalent to the shared owner with both optional authorities
/// absent. These positive and negative rows retain its observable behavior.
#[test]
fn unresolved_ownership_reference_matches_routed_module_identity() {
    for (source, owner_file, expected) in [
        ("../src/cart.mjs", "src/cart.mts", true),
        ("../src/cart.cjs", "src/cart.cts", true),
        ("../src/cart.jsx", "src/cart.tsx", true),
        ("../src/cart.js", "src/cart.ts", true),
        ("../src/cart.v2", "src/cart.v2.ts", true),
        ("../src/./cart.mjs", "src/cart.mts", true),
        ("../src\\cart.cjs", "src/cart.cts", true),
        ("../src/basket.mjs", "src/cart.mts", false),
        ("../src/cart.mtsx", "src/cart.mts", false),
        ("@app/cart", "src/cart.ts", false),
    ] {
        let import = TypeScriptImport {
            source: source.into(),
            imported: Some("cart".into()),
            local: "cart".into(),
            namespace: false,
        };
        assert_eq!(
            import_source_matches_owner_text(
                &import,
                Path::new("tests/cart.test.ts"),
                &owner(owner_file),
            ),
            expected,
            "{source} must have the expected relationship to {owner_file}"
        );
    }
}
