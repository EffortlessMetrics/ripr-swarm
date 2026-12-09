#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::*;

fn hit(body: &str, dunder: &str) -> bool {
    body_exercises_dunder_protocol(body, &[dunder.to_string()])
}

#[test]
fn construction_and_protocol_free_dunders_never_match() {
    let body = "table = Table()\nassert table is not None\n";
    for dunder in [
        "__init__",
        "__new__",
        "__repr__",
        "__rich_console__",
        "__call__",
    ] {
        assert!(!hit(body, dunder), "{dunder}");
    }
    assert!(!hit(body, "__getitem__"));
    assert!(!hit(body, "__len__"));
}

#[test]
fn subscript_kinds_map_to_item_dunders() {
    assert!(hit("cache[1] = 1\n", "__setitem__"));
    assert!(!hit("cache[1] = 1\n", "__getitem__"));
    assert!(hit("x = cache[1]\n", "__getitem__"));
    assert!(!hit("x = cache[1]\n", "__setitem__"));
    assert!(hit("del cache[1]\n", "__delitem__"));
    assert!(hit("cache[1] += 1\n", "__getitem__"));
    assert!(hit("cache[1] += 1\n", "__setitem__"));
    // A list literal and a comparison are not subscripts.
    assert!(!hit("items = [1, 2]\nassert x == [1]\n", "__getitem__"));
    assert!(!hit("# cache[1]\n", "__getitem__"));
}

#[test]
fn builtin_and_statement_protocols() {
    assert!(hit("assert len(cache) == 1\n", "__len__"));
    assert!(!hit("assert self.len(cache)\n", "__len__"));
    assert!(hit("for k in cache:\n    pass\n", "__iter__"));
    assert!(!hit("for k in cache:\n    pass\n", "__contains__"));
    assert!(hit("assert 1 in cache\n", "__contains__"));
    assert!(!hit("assert 1 in cache\n", "__iter__"));
    assert!(hit("iter(cache)\n", "__iter__"));
    assert!(hit("next(it)\n", "__next__"));
    assert!(hit("with cache:\n    pass\n", "__enter__"));
    assert!(hit("assert a == b\n", "__eq__"));
    assert!(hit("assert a != b\n", "__ne__"));
    assert!(!hit("a = b\n", "__eq__"));
    assert!(hit("hash(cache)\n", "__hash__"));
    assert!(hit("str(cache)\n", "__str__"));
}
