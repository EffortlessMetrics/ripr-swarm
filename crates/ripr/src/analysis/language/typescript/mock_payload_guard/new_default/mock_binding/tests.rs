#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::is_file_mock_binding;
use std::path::Path;

#[test]
fn typed_arrow_mock_factory_counts() {
    let source = "const setPositionMock = vi.fn<() => void>();";
    assert!(is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}

#[test]
fn nested_generic_mock_factory_counts() {
    let source = "const setPositionMock = vi.fn<Array<string>>();";
    assert!(is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}

#[test]
fn mock_without_semicolon_before_next_statement() {
    let source = "const setPositionMock = vi.fn()\nvi.mock('x');";
    assert!(is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}

#[test]
fn block_hoisted_with_inner_semicolon() {
    let source =
        "const { setPositionMock } = vi.hoisted(() => { return { setPositionMock: vi.fn() }; });";
    assert!(is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}

#[test]
fn direct_file_mock_still_counts() {
    let source = "const setPositionMock = vi.fn();\nexpect(setPositionMock);";
    assert!(is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}

#[test]
fn hoisted_object_trailing_comma_counts() {
    let source =
        "const { setPositionMock } = vi.hoisted(() => ({\n  setPositionMock: vi.fn(),\n}));";
    assert!(is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}

#[test]
fn multiline_const_initializer_counts() {
    let source = "const setPositionMock =\n  vi.fn();";
    assert!(is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}

#[test]
fn hoisted_destructured_mock_counts() {
    let source = "const { setPositionMock } = vi.hoisted(() => ({ setPositionMock: vi.fn() }));";
    assert!(is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}

#[test]
fn hoisted_direct_mock_counts() {
    let source = "const setPositionMock = vi.hoisted(() => vi.fn());";
    assert!(is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}

#[test]
fn aliased_hoisted_destructure_counts() {
    let source =
        "const { setPositionMock: placed } = vi.hoisted(() => ({ setPositionMock: vi.fn() }));";
    assert!(is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "placed"
    ));
}

#[test]
fn shared_hoisted_object_refused() {
    let source = "const shared = vi.hoisted(() => ({ setPositionMock: vi.fn() }));\nconst { setPositionMock } = shared;";
    assert!(!is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}

#[test]
fn second_mock_on_hoisted_object_refused() {
    let source = "const { setPositionMock } = vi.hoisted(() => ({ setPositionMock: vi.fn(), other: vi.fn() }));";
    assert!(!is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}

#[test]
fn hoisted_non_fn_refused() {
    let source = "const { setPositionMock } = vi.hoisted(() => ({ setPositionMock: () => {} }));";
    assert!(!is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}

#[test]
fn hoisted_conditional_return_refused() {
    let source = "const { m } = vi.hoisted(() => { if (true) return { m: vi.fn() }; return { m: vi.fn() }; });";
    assert!(!is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "m"
    ));
}

#[test]
fn mock_factory_prefix_with_and_refused() {
    let source = "const m = vi.fn() && existing;";
    assert!(!is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "m"
    ));
}

#[test]
fn hoisted_spread_refused() {
    let source = "const { m } = vi.hoisted(() => ({ ...o, m: vi.fn() }));";
    assert!(!is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "m"
    ));
}

#[test]
fn duplicate_destructure_alias_refused() {
    let source = "const { m, m: record } = vi.hoisted(() => ({ m: vi.fn() }));";
    assert!(!is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "m"
    ));
    assert!(!is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "record"
    ));
}

#[test]
fn computed_hoisted_key_refused() {
    let source = "const { m } = vi.hoisted(() => ({ [m]: vi.fn() }));";
    assert!(!is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "m"
    ));
}

#[test]
fn hoisted_quoted_duplicate_key_refused() {
    let source = "const { setPositionMock, 'setPositionMock': record } = vi.hoisted(() => ({ setPositionMock: vi.fn() }));";
    assert!(!is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}

#[test]
fn hoisted_getter_second_property_refused() {
    let source = "const { setPositionMock, record } = vi.hoisted(() => ({ setPositionMock: vi.fn(), get record() { return this.setPositionMock; } }));";
    assert!(!is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}

#[test]
fn mention_inside_mock_factory_is_not_a_binding() {
    let source = "const { setPositionMock } = vi.hoisted(() => ({ setPositionMock: vi.fn() }));\nvi.mock('m', () => ({ fn() { this.setPosition = setPositionMock; } }));";
    assert!(is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}
