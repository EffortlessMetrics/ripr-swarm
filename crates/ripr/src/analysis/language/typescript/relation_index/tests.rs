#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::super::admission::TypeScriptAssertionAdmission;
use super::super::types::{TypeScriptImport, TypeScriptMethodKind};
use super::*;
use std::path::PathBuf;

fn test_with_body(file: &str, body: &str, imports: Vec<TypeScriptImport>) -> TypeScriptTest {
    TypeScriptTest {
        name: file.to_string(),
        local_name: file.to_string(),
        describe_names: Vec::new(),
        file: PathBuf::from(file),
        line: 1,
        body_text: body.to_string(),
        reach_body_text: None,
        assertions: Vec::new(),
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        imports_in_file: imports.into(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        expression_helpers_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        screen_query_unsafe_in_file: false,
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        harmless_spies_in_file: Default::default(),
        require_rebound_in_file: false,
        testing_module_receivers: Vec::new(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        conditional_registration: None,
        file_body_text: None,
        factory_call_line: None,
        runner_setup_hook_bodies: Vec::new(),
        setup_hook_bodies: Vec::new(),
        masked_file_text: Default::default(),
    }
}

fn import(source: &str, imported: Option<&str>, local: &str) -> TypeScriptImport {
    TypeScriptImport {
        source: source.to_string(),
        imported: imported.map(str::to_string),
        local: local.to_string(),
        namespace: false,
    }
}

fn owner(name: &str) -> TypeScriptOwner {
    TypeScriptOwner {
        name: name.to_string(),
        file: PathBuf::from("src/lib.ts"),
        start_line: 1,
        end_line: 10,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
        imports: Default::default(),
        params: Vec::new(),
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
        source_text: None,
    }
}

#[test]
fn candidates_match_body_name_import_and_alias() {
    let tests = vec![
        test_with_body("a.test.ts", "f1(1);", vec![]),
        test_with_body(
            "b.test.ts",
            "other()",
            vec![import("./src/lib", Some("f1"), "renamed")],
        ),
        test_with_body("c.test.ts", "nothing here", vec![]),
    ];
    let index = RelationIndex::build(&tests, &ReExportIndex::default());
    let owner = owner("f1");
    let candidates = index.candidates(&owner, &tests);
    let files: Vec<_> = candidates
        .iter()
        .map(|t| t.file.to_string_lossy().into_owned())
        .collect();
    assert_eq!(files, vec!["a.test.ts", "b.test.ts"]);
}

#[test]
fn default_side_effect_and_namespace_imports_are_admitted() {
    let tests = vec![
        test_with_body("d.test.ts", "", vec![import("./m", Some("default"), "D")]),
        test_with_body("s.test.ts", "", vec![import("./m", None, "")]),
        test_with_body(
            "n.test.ts",
            "",
            vec![TypeScriptImport {
                source: "./m".to_string(),
                imported: None,
                local: "ns".to_string(),
                namespace: true,
            }],
        ),
        test_with_body("z.test.ts", "unrelated", vec![]),
    ];
    let index = RelationIndex::build(&tests, &ReExportIndex::default());

    let mut default_owner = owner("anything");
    default_owner.exported_as_default = true;
    let files: Vec<_> = index
        .candidates(&default_owner, &tests)
        .iter()
        .map(|t| t.file.to_string_lossy().into_owned())
        .collect();
    assert_eq!(files, vec!["d.test.ts", "n.test.ts"]);

    let mut module_owner = owner("init");
    module_owner.owner_kind = OwnerKind::ModuleFunction;
    let files: Vec<_> = index
        .candidates(&module_owner, &tests)
        .iter()
        .map(|t| t.file.to_string_lossy().into_owned())
        .collect();
    assert_eq!(files, vec!["s.test.ts", "n.test.ts"]);
}

#[test]
fn empty_index_scans_everything() {
    let tests = vec![test_with_body("a.test.ts", "x", vec![])];
    let index = RelationIndex::empty();
    assert_eq!(index.candidates(&owner("nobody"), &tests).len(), 1);
}

#[test]
fn default_owner_admits_fabricated_default_spy_and_barrel_alias() {
    // A fabricated `vi.spyOn(ns, "default")` and a barrel
    // `export { default as fp }` alias both reach a default-exported
    // owner without ever naming it; the pre-filter must admit both or
    // the indexed scan drops relations the full scan credits.
    let tests = vec![
        test_with_body(
            "spy.test.ts",
            "vi.spyOn(mod, \"default\").mockReturnValue(1);",
            vec![],
        ),
        test_with_body(
            "barrel.test.ts",
            "fp();",
            vec![import("./barrel", Some("fp"), "fp")],
        ),
        test_with_body("quiet.test.ts", "unrelated()", vec![]),
    ];
    let reexport = ReExportIndex::from_parts(
        vec![(
            ("barrel".to_string(), "fp".to_string()),
            ("default".to_string(), "src/lib".to_string()),
        )],
        vec![],
        vec![("src/lib".to_string(), "default".to_string())],
    );
    let index = RelationIndex::build(&tests, &reexport);
    let mut default_owner = owner("formatPrice");
    default_owner.exported_as_default = true;
    let files: Vec<_> = index
        .candidates(&default_owner, &tests)
        .iter()
        .map(|t| t.file.to_string_lossy().into_owned())
        .collect();
    assert_eq!(files, vec!["spy.test.ts", "barrel.test.ts"]);
}
