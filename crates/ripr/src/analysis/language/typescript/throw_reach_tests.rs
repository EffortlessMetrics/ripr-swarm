#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Which calls certainly run the changed `throw` (#22006).

use super::ChangedThrow;
use crate::analysis::diff::ChangedLine;
use crate::analysis::language::typescript::{
    OwnerKind, TypeScriptAssertionAdmission, TypeScriptImport, TypeScriptMethodKind,
    TypeScriptOwner, TypeScriptScopeBinding, TypeScriptTest,
};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// Whether `call` runs the one line of `source` that holds `TypeError`.
fn runs(source: &str, call: &str) -> bool {
    runs_from(
        source,
        call,
        "import { area } from './area';\n",
        &[TypeScriptImport {
            source: "./area".to_string(),
            imported: Some("area".to_string()),
            local: "area".to_string(),
            namespace: false,
        }],
    )
}

fn area_owner() -> TypeScriptOwner {
    TypeScriptOwner {
        name: "area".into(),
        file: PathBuf::from("src/area.ts"),
        start_line: 1,
        end_line: 20,
        owner_kind: OwnerKind::Function,
        class_name: None,
        decorated: false,
        exported_as_default: false,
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
        imports: Default::default(),
        method_kind: TypeScriptMethodKind::Ordinary,
    }
}

fn minimal_test(imports: &[TypeScriptImport]) -> TypeScriptTest {
    TypeScriptTest {
        name: String::new(),
        local_name: String::new(),
        file: PathBuf::from("test/area.test.ts"),
        line: 1,
        body_text: String::new(),
        assertion_admission: TypeScriptAssertionAdmission::Unresolved,
        assertions: Vec::new(),
        describe_names: Vec::new(),
        reach_body_text: None,
        type_only_import_locals: Default::default(),
        mocks_in_file: Default::default(),
        unstable_member_roots_in_file: Default::default(),
        stable_static_class_imports: Default::default(),
        scope_bindings: Default::default(),
        identity_helpers_in_file: Default::default(),
        default_member_only_locals_in_file: Default::default(),
        barrel_namespace_members_in_file: Default::default(),
        barrel_reached_modules_in_file: Default::default(),
        written_locals_in_file: Default::default(),
        screen_query_unsafe_in_file: false,
        member_replacements_in_file: Default::default(),
        function_replacements_in_file: Default::default(),
        require_rebound_in_file: false,
        testing_module_receivers: Vec::new(),
        dynamic_load_specifiers_in_file: Default::default(),
        mock_factories_in_file: Default::default(),
        mock_spread_sources_in_file: Default::default(),
        harmless_spies_in_file: Default::default(),
        conditional_registration: None,
        factory_call_line: None,
        setup_hook_bodies: Vec::new(),
        imports_in_file: imports.to_vec().into(),
    }
}

fn runs_from(source: &str, call: &str, test_source: &str, imports: &[TypeScriptImport]) -> bool {
    let line = source
        .lines()
        .position(|line| line.contains("TypeError"))
        .map_or(0, |at| at + 1);
    let test = minimal_test(imports);
    let owner = area_owner();
    ChangedThrow {
        owner: &owner,
        source,
        line,
        class: "TypeError",
        old_class: "RangeError",
    }
    .runs_in(call, &test, test_source, None, None)
}

/// `area(w, h)` that throws under `condition`.
fn guarded(condition: &str) -> String {
    format!(
        "export function area(w: any, h = 1): number {{\n  if ({condition}) {{\n    throw new TypeError(`bad ${{typeof w}}`);\n  }}\n  return check(w) * h;\n}}\n"
    )
}

#[test]
fn a_literal_argument_decides_the_guard() {
    for (condition, holds, fails) in [
        ("w < 0", "-1", "0"),
        ("w <= 0 || h > 9", "1, 10", "1, 9"),
        ("w >= 0 && h === 1", "0", "0, 2"),
        ("!w", "\"\"", "\"a\""),
        ("w == null", "undefined", "0"),
        ("w === null", "null as any", "undefined"),
        ("typeof w !== \"string\"", "[]", "\"a\""),
        ("w.length === 0", "[]", "[1]"),
        ("w.length > 2", "\"abc\"", "\"ab\""),
        ("!Number.isInteger(w)", "1.5", "2"),
        ("Number.isNaN(w)", "NaN", "1"),
        ("!Number.isFinite(w)", "Infinity", "1"),
        ("!Array.isArray(w)", "{ a: 1 }", "[]"),
        ("h !== 1", "0, null", "0, undefined"),
    ] {
        let source = guarded(condition);
        assert!(
            runs(&source, &format!("() => area({holds})")),
            "{condition} with {holds}"
        );
        assert!(
            !runs(&source, &format!("() => area({fails})")),
            "{condition} with {fails}"
        );
    }
}

#[test]
fn an_unread_guard_or_argument_refuses() {
    for (condition, call) in [
        ("w < limit", "() => area(-1)"),
        ("w < 0", "() => area(width)"),
        ("w < 0", "() => area(-1, read())"),
        ("w < 0", "() => area(-1, { get a() { return read(); } })"),
        ("w < 0", "() => area(-1, [read()])"),
        ("w < 0", "() => area(-1, `${size}`)"),
        ("w < 0", "() => area(...sizes)"),
        ("w < 0", "() => shape.area(-1)"),
        ("w < 0", "() => other(-1)"),
        ("w < 0", "() => { setup(); area(-1); }"),
        ("w < \"5\"", "() => area(1)"),
        ("w == 0", "() => area(\"\")"),
        ("bad(w)", "() => area(-1)"),
        ("w.length === 0", "() => area({ length: 0 })"),
    ] {
        assert!(!runs(&guarded(condition), call), "{condition} with {call}");
    }
    // A name that the guard does not read says nothing about the call.
    assert!(runs(&guarded("w < 0"), "() => area(-1, height)"));
    assert!(runs(&guarded("w < 0"), "() => { area(-1); }"));
    assert!(runs(&guarded("w < 0"), "area(-1)"));
}

#[test]
fn only_guards_may_come_before_the_throw() {
    let with =
        |before: &str| guarded("w < 0").replacen("  if (w", &format!("  {before}\n  if (w"), 1);
    assert!(runs(&with("if (w === 0) return 0;"), "() => area(-1)"));
    assert!(!runs(&with("if (w === -1) return 0;"), "() => area(-1)"));
    assert!(runs(&with("if (h > 5) { return 0; }"), "() => area(-1)"));
    for before in [
        "check(w);",
        "const n = check(w);",
        "try {} finally { return 0; }",
        "w = 5;",
        "if (check(w)) return 0;",
        "if (h > 5) { return 0; } else if (h < 0) { return 1; }",
    ] {
        assert!(!runs(&with(before), "() => area(-1)"), "{before}");
    }
}

#[test]
fn the_function_must_be_the_module_s_own() {
    let arrow = "export const area = async (w: number) => {\n  if (w < 0) throw new TypeError('bad');\n};\n";
    assert!(runs(arrow, "area(-1)"));
    assert!(runs(&arrow.replace("export ", ""), "area(-1)"));
    assert!(runs(
        "export default function area(w) {\n  if (w < 0) throw TypeError('bad ' + typeof w);\n}\n",
        "() => area(-1)"
    ));
    for source in [
        arrow.replace("= async", "= wrap(async").replace("};", "});"),
        "export function* area(w) {\n  if (w < 0) throw new TypeError('bad');\n}\n".into(),
        "export function area({ w }) {\n  if (true) throw new TypeError('bad');\n}\n".into(),
        "export function area(w, h = read()) {\n  if (w < 0) throw new TypeError('bad');\n}\n"
            .into(),
        "export function area(w) {\n  if (w < 0) throw new TypeError(text(w));\n}\n".into(),
        "export function area(w) {\n  return run(() => {\n    if (w < 0) throw new TypeError('bad');\n  });\n}\n"
            .into(),
        "export class A {\n  area(w) {\n    if (w < 0) throw new TypeError('bad');\n  }\n}\n".into(),
    ] {
        assert!(!runs(&source, "() => area(-1)"), "{source}");
    }
}

#[test]
fn the_class_must_be_the_built_in_one_in_both_files() {
    let source = guarded("w < 0");
    let import = "import { TypeError } from './errors';\n";
    assert!(!runs_from(
        &source,
        "() => area(-1)",
        import,
        &[TypeScriptImport {
            source: "./area".to_string(),
            imported: Some("area".to_string()),
            local: "area".to_string(),
            namespace: false,
        }],
    ));
    let line = source.lines().position(|line| line.contains("TypeError"));
    assert_eq!(line, Some(2));
    let owner = format!("{source}{import}");
    assert!(!runs(&owner, "() => area(-1)"));
}

#[test]
fn the_message_must_be_plain_on_the_values_of_the_call() {
    let with = |message: &str| {
        let source = guarded("!h").replacen("`bad ${typeof w}`", message, 1);
        format!(
            "{source}const MESSAGE = 'bad';\nconst options = {{ cause: 1 }};\nlet label = 'bad';\n"
        )
    };
    for (message, call) in [
        ("`bad ${w}`", "() => area([1, null], 0)"),
        ("`bad ${typeof w}`", "() => area({}, 0)"),
        ("'bad ' + w", "() => area('a', 0)"),
        ("MESSAGE", "() => area('a', 0)"),
        ("'bad'", "() => area({}, 0)"),
    ] {
        assert!(runs(&with(message), call), "{message} with {call}");
    }
    for (message, call) in [
        (
            "`bad ${w}`",
            "() => area({ toString() { throw read(); } }, 0)",
        ),
        ("`bad ${w}`", "() => area({ __proto__: null }, 0)"),
        ("`bad ${w}`", "() => area([{ __proto__: null }], 0)"),
        ("`bad ${w}`", "() => area(shape, 0)"),
        ("formatError(w)", "() => area('a', 0)"),
        ("new RangeError('bad')", "() => area('a', 0)"),
        ("w.name", "() => area('a', 0)"),
        ("MESSAGE, options", "() => area('a', 0)"),
        ("label", "() => area('a', 0)"),
        ("UNDECLARED", "() => area('a', 0)"),
    ] {
        assert!(!runs(&with(message), call), "{message} with {call}");
    }
    let late = with("text").replacen("  return", "  const text = 'bad';\n  return", 1);
    assert!(!runs(&late, "() => area('a', 0)"));
}

#[test]
fn another_throw_of_the_function_is_not_the_changed_one() {
    let source = guarded("w > 9").replacen(
        "  if (w",
        "  if (w < 0) throw new RangeError('bad');\n  if (w",
        1,
    );
    assert!(!runs(&source, "() => area(-1)"));
    assert!(runs(&source, "() => area(10)"));
}

#[test]
fn an_import_alias_of_the_owner_is_the_callable_name() {
    let alias = [TypeScriptImport {
        source: "./area".to_string(),
        imported: Some("area".to_string()),
        local: "compute".to_string(),
        namespace: false,
    }];
    let source = guarded("w < 0");
    assert!(runs_from(
        &source,
        "() => compute(-1)",
        "import { area as compute } from './area';\n",
        &alias,
    ));
    let mut shadowed = minimal_test(&alias);
    shadowed.scope_bindings = vec![TypeScriptScopeBinding {
        name: "compute".to_string(),
        constructed_by: None,
        namespace_member_of: Vec::new(),
        file_level: false,
        parameter_end: None,
    }]
    .into();
    let owner = area_owner();
    assert!(
        !ChangedThrow {
            owner: &owner,
            source: &source,
            line: source
                .lines()
                .position(|line| line.contains("TypeError"))
                .map_or(0, |at| at + 1),
            class: "TypeError",
            old_class: "RangeError",
        }
        .runs_in(
            "() => compute(-1)",
            &shadowed,
            "import { area as compute } from './area';\n",
            None,
            None,
        )
    );
}

#[test]
fn a_jsdoc_throws_tag_in_a_removed_line_does_not_block_the_swap() {
    let removed = [ChangedLine {
        line: 2,
        new_side_line: 2,
        text: " * @throws {RangeError}".to_string(),
    }];
    let mut removed_without_code = BTreeSet::new();
    removed_without_code.insert(2);
    assert!(super::removed_lines_keep_names(
        "area",
        &removed,
        &removed_without_code,
    ));
}

#[test]
fn a_block_wrapped_callback_still_makes_the_call() {
    let source = guarded("w < 0");
    for call in ["() => { area(-1); }", "() => { return area(-1); }"] {
        assert!(runs(&source, call), "{call}");
    }
    for call in [
        "() => { area(-1); area(0); }",
        "() => { const x = 1; area(-1); }",
    ] {
        assert!(!runs(&source, call), "{call}");
    }
}

#[test]
fn a_one_line_guarded_throw_still_runs_from_the_literal_call() {
    let source = "export function area(w: number, h: number): number {\n  if (w < 0) throw new TypeError(\"width is below zero\");\n  return w * h;\n}\n";
    assert!(runs_from(
        source,
        "() => area(-1, 2)",
        "import { area } from './area';\n",
        &[TypeScriptImport {
            source: "./area".to_string(),
            imported: Some("area".to_string()),
            local: "area".to_string(),
            namespace: false,
        }],
    ));
}
