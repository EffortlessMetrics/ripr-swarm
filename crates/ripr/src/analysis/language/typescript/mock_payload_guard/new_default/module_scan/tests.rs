#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::{ModuleScan, Use};
use std::path::Path;

fn file_mocks(source: &str) -> Vec<String> {
    ModuleScan::read(Path::new("mock.test.ts"), source, "method")
        .map(|scan| scan.file_mocks)
        .unwrap_or_default()
}

#[test]
fn hoisted_destructure_registers_mock() {
    let source = "const { m } = vi.hoisted(() => ({ m: vi.fn() }));";
    assert_eq!(file_mocks(source), ["m"]);
}

#[test]
fn hoisted_block_with_conditional_return_ignored() {
    let source = "const { m } = vi.hoisted(() => { if (true) return { m: vi.fn() }; return { m: vi.fn() }; });";
    assert!(file_mocks(source).is_empty());
}

#[test]
fn hoisted_object_spread_ignored() {
    let source = "const { m } = vi.hoisted(() => ({ ...o, m: vi.fn() }));";
    assert!(file_mocks(source).is_empty());
}

#[test]
fn hoisted_duplicate_destructure_key_ignored() {
    let source = "const { m, m: alias } = vi.hoisted(() => ({ m: vi.fn() }));";
    assert!(file_mocks(source).is_empty());
}

#[test]
fn hoisted_quoted_duplicate_pattern_ignored() {
    let source = "const { setPositionMock, 'setPositionMock': record } = vi.hoisted(() => ({ setPositionMock: vi.fn() }));";
    assert!(file_mocks(source).is_empty());
}

#[test]
fn hoisted_object_getter_ignored() {
    let source = "const { m, record } = vi.hoisted(() => ({ m: vi.fn(), get record() { return this.m; } }));";
    assert!(file_mocks(source).is_empty());
}

#[test]
fn let_mock_not_registered() {
    let source = "let m = vi.fn();";
    assert!(file_mocks(source).is_empty());
}

#[test]
fn hoisted_destructure_default_pattern_ignored() {
    let source = "const { m: alias = fallback, m } = vi.hoisted(() => ({ m: vi.fn() }));";
    assert!(file_mocks(source).is_empty());
}

#[test]
fn saved_mock_clear_return_marks_mock_used_as_other() {
    let source = "const record = setPositionMock.mockClear();\nrecord(x);";
    let scan = ModuleScan::read(Path::new("mock.test.ts"), source, "setPosition");
    assert!(scan.as_ref().is_some_and(|scan| {
        scan.uses_of("setPositionMock")
            .any(|how| *how == Use::Other)
    }));
}

#[test]
fn standalone_mock_clear_stays_checkable() {
    let source = "setPositionMock.mockClear();";
    let scan = ModuleScan::read(Path::new("mock.test.ts"), source, "setPosition");
    assert!(scan.as_ref().is_some_and(|scan| {
        !scan
            .uses_of("setPositionMock")
            .any(|how| *how == Use::Other)
    }));
}

#[test]
fn object_property_mock_clear_return_marks_mock_used_as_other() {
    let source = "const shared = { record: setPositionMock.mockClear() };\nshared.record(x);";
    let scan = ModuleScan::read(Path::new("mock.test.ts"), source, "setPosition");
    assert!(scan.as_ref().is_some_and(|scan| {
        scan.uses_of("setPositionMock")
            .any(|how| *how == Use::Other)
    }));
}

#[test]
fn inner_mock_clear_alias_does_not_mark_outer_mock() {
    let source = "const setPositionMock = vi.fn();\nconst otherMock = vi.fn();\n\
function drainOther() {\n  const record = otherMock.mockClear();\n  record('left');\n}\n\
drainOther();\nconst record = setPositionMock.mockClear();\nrecord('bottom');";
    let scan = ModuleScan::read(Path::new("mock.test.ts"), source, "setPosition");
    assert!(scan.as_ref().is_some_and(|scan| {
        scan.uses_of("setPositionMock")
            .any(|how| *how == Use::Other)
    }));
    assert!(
        scan.as_ref()
            .is_some_and(|scan| { scan.uses_of("otherMock").any(|how| *how == Use::Other) })
    );
}
