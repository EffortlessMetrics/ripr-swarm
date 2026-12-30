#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_parser::Parser;

use super::super::super::source_type_for;
use super::spy_may_replace_unnamed_member;

fn may_replace(source: &str) -> bool {
    let allocator = Allocator::default();
    let file = Path::new("cart.test.ts");
    let ret = Parser::new(&allocator, source, source_type_for(file)).parse();
    assert!(
        ret.errors.is_empty(),
        "fixture must parse: {0:?}",
        ret.errors
    );
    spy_may_replace_unnamed_member(&ret.program, source)
}

#[test]
fn a_loop_spy_with_a_variable_member_and_mock_value_may_replace_any_member() {
    let source = "import { vi } from 'vitest';\nclass Cart { apply() { return 1; } }\nconst c = new Cart();\nfor (const name of ['apply'] as const) {\n  vi.spyOn(c, name).mockReturnValue(90);\n}\n";
    assert!(may_replace(source), "{source}");
}

#[test]
fn a_loop_spy_with_a_variable_member_on_console_does_not_replace_class_members() {
    let source = "import { vi } from 'vitest';\nfor (const name of ['log', 'warn'] as const) {\n  vi.spyOn(console, name).mockImplementation(() => {});\n}\n";
    assert!(!may_replace(source), "{source}");
}

#[test]
fn a_call_through_loop_spy_with_a_variable_member_does_not_replace_every_member() {
    let source = "import { vi } from 'vitest';\nclass Cart { apply() { return 1; } }\nconst c = new Cart();\nfor (const name of ['apply'] as const) {\n  vi.spyOn(c, name);\n}\n";
    assert!(!may_replace(source), "{source}");
}

#[test]
fn a_literal_name_spy_alone_does_not_replace_unnamed_members() {
    let source = "import { vi } from 'vitest';\nclass Cart { apply() { return 1; } }\nconst c = new Cart();\nvi.spyOn(c, 'apply');\n";
    assert!(!may_replace(source), "{source}");
}

#[test]
fn a_get_own_property_descriptor_mention_in_a_comment_does_not_disable_spy_analysis() {
    let source = "import { vi } from 'vitest';\nclass Cart { apply() { return 1; } }\nconst c = new Cart();\n// getOwnPropertyDescriptor\nfor (const name of ['apply'] as const) {\n  vi.spyOn(c, name).mockReturnValue(90);\n}\n";
    assert!(may_replace(source), "{source}");
}

#[test]
fn a_vitest_vi_import_alias_is_a_spy_on_runner() {
    let source = "import { vi as v } from 'vitest';\nclass Cart { apply() { return 1; } }\nconst c = new Cart();\nfor (const name of ['apply'] as const) {\n  v.spyOn(c, name).mockReturnValue(90);\n}\n";
    assert!(may_replace(source), "{source}");
}

#[test]
fn a_comment_between_dot_and_spy_on_still_enables_analysis() {
    let source = "import { vi } from 'vitest';\nclass Cart { apply() { return 1; } }\nconst c = new Cart();\nfor (const name of ['apply'] as const) {\n  vi./* gap */ spyOn(c, name).mockReturnValue(90);\n}\n";
    assert!(may_replace(source), "{source}");
}

#[test]
fn a_vitest_namespace_with_vi_member_spy_on_keeps_console_harmless() {
    let source = "import * as vt from 'vitest';\nfor (const name of ['log'] as const) {\n  vt.vi.spyOn(console, name).mockImplementation(() => {});\n}\n";
    assert!(!may_replace(source), "{source}");
}

#[test]
fn a_vitest_named_export_alias_keeps_console_harmless() {
    let source = "import { vitest as v } from 'vitest';\nfor (const name of ['log'] as const) {\n  v.spyOn(console, name).mockImplementation(() => {});\n}\n";
    assert!(!may_replace(source), "{source}");
}

#[test]
fn whitespace_before_spy_on_parentheses_still_enables_analysis() {
    let source = "import { vi } from 'vitest';\nclass Cart { apply() { return 1; } }\nconst c = new Cart();\nfor (const name of ['apply'] as const) {\n  vi.spyOn (c, name).mockReturnValue(90);\n}\n";
    assert!(may_replace(source), "{source}");
}

#[test]
fn whitespace_before_spy_on_parentheses_call_through_does_not_replace_every_member() {
    let source = "import { vi } from 'vitest';\nclass Cart { apply() { return 1; } }\nconst c = new Cart();\nfor (const name of ['apply'] as const) {\n  vi.spyOn (c, name);\n}\n";
    assert!(!may_replace(source), "{source}");
}

#[test]
fn a_jest_globals_namespace_jest_member_spy_on_keeps_console_harmless() {
    let source = "import * as jg from '@jest/globals';\nfor (const name of ['log'] as const) {\n  jg.jest.spyOn(console, name).mockImplementation(() => {});\n}\n";
    assert!(!may_replace(source), "{source}");
}

#[test]
fn a_top_level_const_vi_alias_declared_after_tests_is_seen_before_callbacks() {
    let source = "import { vi, it } from 'vitest';\nit('x', () => {\n  for (const name of ['log'] as const) {\n    v.spyOn(console, name).mockImplementation(() => {});\n  }\n});\nconst v = vi;\n";
    assert!(!may_replace(source), "{source}");
}

#[test]
fn reset_all_mocks_with_only_console_spies_does_not_replace_unnamed_class_members() {
    let source = "import { vi } from 'vitest';\nfor (const name of ['log'] as const) {\n  vi.spyOn(console, name).mockImplementation(() => {});\n}\nvi.resetAllMocks();\n";
    assert!(!may_replace(source), "{source}");
}

#[test]
fn reset_all_mocks_after_call_through_variable_spy_on_class_may_replace_unnamed_members() {
    let source = "import { vi } from 'vitest';\nclass Cart { apply() { return 1; } }\nconst c = new Cart();\nfor (const name of ['apply'] as const) {\n  vi.spyOn(c, name);\n}\nvi.resetAllMocks();\n";
    assert!(may_replace(source), "{source}");
}

#[test]
fn a_computed_get_own_property_descriptor_call_disables_spy_analysis() {
    let source = "import { vi } from 'vitest';\nclass Cart { apply() { return 1; } }\nconst c = new Cart();\nvi.spyOn(c, 'apply');\nObject['getOwnPropertyDescriptor'](c, 'apply');\n";
    assert!(!may_replace(source), "{source}");
}

#[test]
fn an_exported_top_level_vi_alias_after_tests_is_seen_before_callbacks() {
    let source = "import { vi, it } from 'vitest';\nit('x', () => {\n  for (const name of ['log'] as const) {\n    v.spyOn(console, name).mockImplementation(() => {});\n  }\n});\nexport const v = vi;\n";
    assert!(!may_replace(source), "{source}");
}

#[test]
fn a_late_vi_import_alias_is_seen_before_calls() {
    let source = "class Cart { apply() { return 1; } }\nconst c = new Cart();\nfor (const name of ['apply'] as const) {\n  v.spyOn(c, name).mockReturnValue(90);\n}\nimport { vi as v } from 'vitest';\n";
    assert!(may_replace(source), "{source}");
}
