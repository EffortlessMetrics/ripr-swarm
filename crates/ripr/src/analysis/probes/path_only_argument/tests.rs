#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::probes"))]
use super::only_atomic_ordering_differs as differs;

#[test]
fn given_ordering_variant_swap_then_it_is_path_only() {
    assert!(differs(
        "self.inner.compare_exchange(0, v, Ordering::AcqRel, Ordering::Acquire)",
        "self.inner.compare_exchange(0, v, Ordering::Release, Ordering::Acquire)",
    ));
    assert!(differs(
        "Ordering::AcqRel,",
        "std::sync::atomic::Ordering::Release,"
    ));
}

#[test]
fn given_value_argument_change_then_it_is_not_path_only() {
    assert!(!differs(
        "x.compare_exchange(0, v, Ordering::AcqRel, Ordering::Acquire)",
        "x.compare_exchange(1, v, Ordering::AcqRel, Ordering::Acquire)",
    ));
    // A value change next to an ordering change is still observable.
    assert!(!differs(
        "x.compare_exchange(0, v, Ordering::AcqRel, Ordering::Acquire)",
        "x.compare_exchange(1, v, Ordering::Release, Ordering::Acquire)",
    ));
}

#[test]
fn given_other_enums_or_bare_names_then_it_is_not_claimed() {
    assert!(!differs("sort(Ordering::Less)", "sort(Ordering::Greater)"));
    assert!(!differs("f(Release)", "f(Acquire)"));
    assert!(!differs("f(Mode::Release)", "f(Mode::Acquire)"));
    assert!(!differs("f(a)", "f(a)"));
    assert!(!differs(
        "s(cmp::Ordering::Less)",
        "s(cmp::Ordering::Release)"
    ));
    assert!(!differs(
        "f(my::Ordering::Release)",
        "f(my::Ordering::Acquire)"
    ));
    assert!(!differs("x.store(1, Release)", "x.store(2, Release)"));
    assert!(!differs(
        "x.store(1, Ordering::Release)",
        "x.store(2, Ordering::Release)"
    ));
}

#[test]
fn given_literals_or_comments_then_it_fails_closed() {
    assert!(!differs(
        "log(\"Ordering::AcqRel\")",
        "log(\"Ordering::Release\")"
    ));
    assert!(!differs(
        "x.swap(1, Ordering::AcqRel); // a",
        "x.swap(1, Ordering::Release); // b"
    ));
    assert!(!differs(
        "f(Ordering::AcqRel, 'a')",
        "f(Ordering::Release, 'a')"
    ));
    assert!(!differs("f(Ordering::Release)", "f(Ordering::Release, 1)"));
}
