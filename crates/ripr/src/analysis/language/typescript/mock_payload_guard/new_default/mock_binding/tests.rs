#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::is_file_mock_binding;
use std::path::Path;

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
fn mention_inside_mock_factory_is_not_a_binding() {
    let source = "const { setPositionMock } = vi.hoisted(() => ({ setPositionMock: vi.fn() }));\nvi.mock('m', () => ({ fn() { this.setPosition = setPositionMock; } }));";
    assert!(is_file_mock_binding(
        Path::new("mock.test.ts"),
        source,
        "setPositionMock"
    ));
}
