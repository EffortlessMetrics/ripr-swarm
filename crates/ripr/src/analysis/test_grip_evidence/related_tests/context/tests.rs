#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::test_grip_evidence"))]
use super::*;
use crate::analysis::facts::{FileFacts, FunctionFact, FunctionSourceRole, RustIndex};
use crate::domain::SymbolId;

#[test]
fn crate_qualified_candidate_filter_matches_predecessor_boundaries() {
    let modules = BTreeMap::from([
        ("alpha".to_string(), BTreeSet::from(["target".to_string()])),
        ("beta".to_string(), BTreeSet::from(["other".to_string()])),
    ]);
    for (text, name, expected) in [
        ("crate::alpha::target()", "target", true),
        ("wrap(crate::alpha::target())", "target", true),
        ("crate::beta::other()", "other", true),
        ("crate::alpha::target()", "other", false),
        ("crate::wrong::target()", "target", false),
        ("notcrate::alpha::target()", "target", false),
        ("::crate::alpha::target()", "target", false),
        ("self::crate::alpha::target()", "target", false),
        ("crate::alpha::target_extra()", "target", false),
        ("crate::alpha::target ()", "target", false),
        ("target()", "target", false),
        ("receiver.target()", "target", false),
        ("alias::target()", "target", false),
        ("super::alpha::target()", "target", false),
        ("target(\"crate::alpha::target()\")", "target", false),
        ("target() // crate::alpha::target()", "target", false),
        ("'x'; crate::alpha::target()", "target", true),
        // Cleaning precedes filtering: preserve the existing lexical join.
        ("cr\"ignored\"ate::alpha::target()", "target", true),
    ] {
        let cleaned = strip_comments_and_strings(text);
        let previous = modules.iter().any(|(module, names)| {
            names.contains(name)
                && code_contains_crate_qualified_helper_call(&cleaned, module, name)
        });
        let actual = call_text_contains_crate_qualified_owner_call(text, name, &modules);
        assert_eq!(actual, previous, "predecessor parity: {text}");
        assert_eq!(actual, expected, "nonempty boundary oracle: {text}");
    }
}

#[test]
fn cfg_all_test_role_blocks_same_file_shadow_credit() {
    let file = PathBuf::from("crate/src/lib.rs");
    let production = function_fact(&file, "wrapper", 1, FunctionSourceRole::Production);
    let evidence_shadow = function_fact(&file, "wrapper", 6, FunctionSourceRole::CfgTestModule);
    let source = r#"fn wrapper() {}

#[cfg(all(feature = "slow", test))]
mod tests {
    fn wrapper() {}
}
"#;
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            file.clone(),
            FileFacts {
                path: file.clone(),
                functions: vec![production.clone(), evidence_shadow.clone()],
                source: source.into(),
                ..FileFacts::default()
            },
        )]),
        functions: vec![production, evidence_shadow],
        ..Default::default()
    });

    let scoped = test_scoped_function_names_by_file(&index);
    let scoped_names = scoped.get(&file);
    assert!(scoped_names.is_some_and(|names| names.contains("wrapper")));

    let production_names = BTreeSet::from(["wrapper".to_string()]);
    let call = CallFact {
        line: 8,
        name: "wrapper".to_string(),
        text: "wrapper()".to_string().into(),
    };
    assert!(!same_file_unit_production_helper_call_is_allowed(
        &call,
        scoped_names,
        Some(&production_names),
    ));
}

#[test]
fn qualified_helper_skips_cleaning_for_names_without_candidates() {
    let modules = BTreeMap::from([(
        "pkg::helpers".to_string(),
        BTreeMap::from([("target".to_string(), BTreeSet::from(["owner".to_string()]))]),
    )]);
    let inverted = QualifiedHelperModules::new(&modules);
    let calls = [
        ("absent", "pkg::helpers::absent()"),
        ("absent", r#"absent("pkg::helpers::target()")"#),
        ("target", "pkg::helpers::target()"),
        ("target", r#"target("pkg::helpers::target()")"#),
    ]
    .map(|(name, text)| CallFact {
        line: 2,
        name: name.to_string(),
        text: text.to_string().into(),
    });
    QUALIFIED_HELPER_CLEAN_COUNT.with(|count| count.set(0));
    let actual = helper_owner_call_names_from_qualified_calls(&calls, &inverted, None);
    let cleaned = QUALIFIED_HELPER_CLEAN_COUNT.with(|count| count.get());
    assert_eq!(actual, BTreeSet::from(["owner".to_string()]));
    assert_eq!(cleaned, 2, "only candidate names need lexical cleaning");
}

#[test]
fn unqualified_helper_calls_have_no_module_candidates() {
    let modules: HelperOwnerCallsByModulePath = (0..2048)
        .map(|index| {
            (
                format!("scope_{index}"),
                BTreeMap::from([("target".to_string(), BTreeSet::from(["owner".to_string()]))]),
            )
        })
        .collect();
    let inverted = QualifiedHelperModules::new(&modules);
    for text in [
        "target()",
        "receiver.target()",
        "target(\"scope_0::target()\")",
        "target() // scope_0::target()",
    ] {
        let cleaned = strip_comments_and_strings(text);
        assert_eq!(inverted.candidates(&cleaned, "target").len(), 0, "{text}");
        let call = CallFact {
            line: 2,
            name: "target".to_string(),
            text: text.to_string().into(),
        };
        assert!(helper_owner_call_names_from_qualified_calls(&[call], &inverted, None).is_empty());
    }
    assert_eq!(
        inverted.candidates("scope_0::target()", "target").len(),
        2048
    );
    assert!(
        inverted
            .candidates("scope_0::target()", "absent_name")
            .is_empty()
    );
}

// Frozen per-prefix search the single-tail search replaced.
fn per_prefix_qualified_helper_call(code: &str, module_path: &str, helper_name: &str) -> bool {
    ["", "crate::", "self::", "super::"]
        .into_iter()
        .any(|prefix| {
            let pattern = format!("{prefix}{module_path}::{helper_name}(");
            code.match_indices(&pattern).any(|(start, _)| {
                code[..start]
                    .chars()
                    .next_back()
                    .is_none_or(|before| !is_rust_path_identifier_char(before))
            })
        })
}

#[test]
fn single_tail_qualified_call_search_matches_per_prefix_search() {
    let cases: [(&str, bool); 16] = [
        ("pkg::helpers::target()", true),
        ("crate::pkg::helpers::target()", true),
        ("self::pkg::helpers::target()", true),
        ("super::pkg::helpers::target()", true),
        ("let x = pkg::helpers::target();", true),
        ("(crate::pkg::helpers::target())", true),
        ("xpkg::helpers::target()", false),
        ("xcrate::pkg::helpers::target()", false),
        ("_self::pkg::helpers::target()", false),
        ("::pkg::helpers::target()", false),
        ("a::super::pkg::helpers::target()", false),
        ("other::crate::pkg::helpers::target()", false),
        ("pkg::helpers::target", false),
        ("pkg::helpers::target_x()", false),
        (
            "crate::pkg::helpers::target( crate::pkg::helpers::target()",
            true,
        ),
        (
            "1crate::pkg::helpers::target() pkg::helpers::target()",
            true,
        ),
    ];
    for (code, expected) in cases {
        assert_eq!(
            per_prefix_qualified_helper_call(code, "pkg::helpers", "target"),
            expected,
            "frozen oracle disagrees with the fixture for {code}"
        );
        assert_eq!(
            code_contains_qualified_helper_call(code, "pkg::helpers", "target"),
            expected,
            "{code}"
        );
    }
    assert!(code_contains_qualified_helper_call("::f()", "", "f"));
    assert_eq!(
        code_contains_qualified_helper_call("a::f()", "", "f"),
        per_prefix_qualified_helper_call("a::f()", "", "f")
    );
}

#[test]
fn crate_qualified_owner_call_needs_a_crate_path() {
    let owners = OwnerNamesByModulePath::from([(
        "pkg::helpers".to_string(),
        BTreeSet::from(["target".to_string()]),
    )]);
    for (text, expected) in [
        ("crate::pkg::helpers::target()", true),
        ("pkg::helpers::target()", false),
        ("target()", false),
        ("crate::pkg::helpers::absent()", false),
        ("target(\"crate::pkg::helpers::target()\")", false),
    ] {
        assert_eq!(
            call_text_contains_crate_qualified_owner_call(text, "target", &owners),
            expected,
            "{text}"
        );
    }
}

#[test]
fn qualified_helper_filter_matches_unbounded_relations() {
    let modules = BTreeMap::from([
        (
            "pkg::helpers".to_string(),
            BTreeMap::from([(
                "target".to_string(),
                BTreeSet::from(["owner_a".to_string()]),
            )]),
        ),
        (
            "other".to_string(),
            BTreeMap::from([(
                "target".to_string(),
                BTreeSet::from(["owner_b".to_string()]),
            )]),
        ),
    ]);
    let aliases = module_import_aliases(
        "use crate::pkg::helpers as alias;\nfn invoke() { alias::target(); }\n",
    );
    assert!(
        aliases.contains_key("alias"),
        "fixture must contain an admitted alias"
    );
    let cases = [
        ("pkg::helpers::target()", Some("owner_a")),
        ("crate::pkg::helpers::target()", Some("owner_a")),
        ("self::pkg::helpers::target()", Some("owner_a")),
        ("super::pkg::helpers::target()", Some("owner_a")),
        ("alias::target()", Some("owner_a")),
        ("other::target()", Some("owner_b")),
        ("target()", None),
        ("receiver.target()", None),
        ("notpkg::helpers::target()", None),
        ("target(\"pkg::helpers::target()\")", None),
        ("target() // pkg::helpers::target()", None),
    ];
    for (text, expected) in cases {
        let call = CallFact {
            line: 2,
            name: "target".to_string(),
            text: text.to_string().into(),
        };
        let old =
            unbounded_qualified_helper_names(std::slice::from_ref(&call), &modules, Some(&aliases));
        let current = helper_owner_call_names_from_qualified_calls(
            std::slice::from_ref(&call),
            &QualifiedHelperModules::new(&modules),
            Some(&aliases),
        );
        assert_eq!(current, old, "exact relation parity for {text}");
        assert_eq!(
            current,
            expected.into_iter().map(str::to_string).collect(),
            "nonempty positive/negative oracle for {text}"
        );
    }
}

// Frozen pre-filter traversal: preserves the complete old admission predicates.
fn unbounded_qualified_helper_names(
    calls: &[CallFact],
    modules: &HelperOwnerCallsByModulePath,
    aliases: Option<&BTreeMap<String, ScopedModuleImportAlias>>,
) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for call in calls {
        let cleaned = strip_comments_and_strings(&call.text);
        for (module, helpers) in modules {
            let Some(owners) = helpers.get(&call.name) else {
                continue;
            };
            if code_contains_qualified_helper_call(&cleaned, module, &call.name)
                || code_contains_aliased_module_helper_call(
                    &cleaned, module, &call.name, aliases, call.line,
                )
            {
                names.extend(owners.iter().cloned());
            }
        }
    }
    names
}

fn function_fact(
    file: &Path,
    name: &str,
    start_line: usize,
    source_role: FunctionSourceRole,
) -> FunctionFact {
    FunctionFact {
        id: SymbolId(format!("symbol:{name}:{start_line}")),
        name: name.to_string(),
        file: file.to_path_buf(),
        start_line,
        end_line: start_line,
        body: String::new().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}
