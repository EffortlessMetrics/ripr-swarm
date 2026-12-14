#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

/// The owner extractor yields no nested function owner today, so this
/// reads the guard directly: an owner below the module's top level may
/// see its own `mailer`, not the exported one the test spies on.
#[test]
fn module_object_call_needs_an_owner_at_the_module_top_level() {
    let owner = "function announceMail(id: number): void {\n    mailer.send(\"order \" + id);\n  }";
    let line = "    mailer.send(\"order \" + id);";
    let id = ["id".to_string()];
    let top = format!("export const mailer = {{ send(m: string) {{ return m; }} }};\n{owner}\n");
    let nested = format!(
        "export const mailer = {{ send(m: string) {{ return m; }} }};\nexport function wrap(mailer: Mailer) {{\n  {owner}\n}}\n"
    );
    assert_eq!(
        module_object_calls(
            line,
            owner,
            "announceMail",
            &id,
            2,
            (&top, SourceType::ts())
        ),
        vec![ModuleObjectCall {
            object: "mailer".to_string(),
            method: "send".to_string(),
        }]
    );
    assert!(
        module_object_calls(
            line,
            owner,
            "announceMail",
            &id,
            3,
            (&nested, SourceType::ts())
        )
        .is_empty()
    );
    assert!(
        module_object_calls(
            line,
            owner,
            "announceMail",
            &id,
            0,
            (&top, SourceType::ts())
        )
        .is_empty()
    );
}

#[test]
fn review_9936_module_spy_guard_uses_the_native_source_kind() {
    let owner = "function announceMail(id: number): void {\n    mailer.send(\"order \" + id);\n  }";
    let line = "    mailer.send(\"order \" + id);";
    let module = format!(
        "export const mailer = {{ send(m: string) {{ return m; }} }};\n{owner}\nconst a = 8, g = 2, x: any = 0; type div = any; const node = <div>x</div>; require('x'); const q = a /g;"
    );
    for (source_type, allowed) in [(SourceType::ts(), true), (SourceType::tsx(), false)] {
        assert_eq!(
            !module_object_calls(
                line,
                owner,
                "announceMail",
                &["id".to_string()],
                2,
                (&module, source_type)
            )
            .is_empty(),
            allowed
        );
    }
}

#[test]
fn review_9936_spy_test_guard_uses_the_native_source_kind() {
    let source = "import { test } from 'vitest'; test('one', () => { const obj: any = { m() {} }; const spy = jest.spyOn(obj, 'm'); const a = 8, g = 2, x: any = 0; type div = any; const node = <div>x</div>; require('x'); const q = a /g; });";
    assert!(spy_safe_test_file(
        source,
        SourceType::ts(),
        &SiblingNames::default()
    ));
    assert!(!spy_safe_test_file(
        source,
        SourceType::tsx(),
        &SiblingNames::default()
    ));
}
