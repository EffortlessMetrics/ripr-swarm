#![cfg(not(ripr_lib_test_skip = "analysis::probes"))]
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

/// #9080: the value-family rule. A returned atomic operation whose only edit is
/// an ordering argument is unobservable; an `Ordering` that is itself a value
/// is not.
#[test]
fn given_an_atomic_operation_argument_swap_then_a_value_family_reads_it_as_ordering_only() {
    use super::only_atomic_operation_ordering_differs as operation_differs;
    assert!(operation_differs(
        "self.v.compare_exchange(0, owner, Ordering::AcqRel, Ordering::Acquire).is_ok()",
        "self.v.compare_exchange(0, owner, Ordering::Release, Ordering::Acquire).is_ok()",
    ));
    assert!(operation_differs(
        "self.count.load(Ordering::SeqCst) > 0",
        "self.count.load(Ordering::Relaxed) > 0",
    ));
    assert!(operation_differs(
        "n.fetch_add(1, atomic::Ordering::SeqCst) + 1",
        "n.fetch_add(1, atomic::Ordering::Relaxed) + 1",
    ));
    assert!(operation_differs(
        "{ fence(Ordering::SeqCst); x }",
        "{ fence(Ordering::Acquire); x }",
    ));
    assert!(operation_differs(
        "x.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |v| Some(v + 1))",
        "x.fetch_update(Ordering::AcqRel, Ordering::SeqCst, |v| Some(v + 1))",
    ));
}

#[test]
fn given_an_ordering_that_is_itself_the_value_then_a_value_family_keeps_it() {
    use super::only_atomic_operation_ordering_differs as operation_differs;
    // Returned, stored in a field, or handed to a non-atomic function: an
    // exact assertion on the value sees the variant.
    assert!(!operation_differs("Ordering::Release", "Ordering::Acquire"));
    assert!(!operation_differs(
        "Config { order: Ordering::Relaxed }",
        "Config { order: Ordering::SeqCst }",
    ));
    assert!(!operation_differs(
        "Mode::new(Ordering::Relaxed)",
        "Mode::new(Ordering::SeqCst)",
    ));
    assert!(!operation_differs(
        "self.pick(Ordering::Relaxed)",
        "self.pick(Ordering::SeqCst)",
    ));
    assert!(!operation_differs(
        "x.load(if hot { Ordering::Relaxed } else { o })",
        "x.load(if hot { Ordering::SeqCst } else { o })",
    ));
    assert!(!operation_differs(
        "x.load(vec![Ordering::Relaxed][0])",
        "x.load(vec![Ordering::SeqCst][0])",
    ));
    assert!(!operation_differs(
        "my::fence(Ordering::SeqCst)",
        "my::fence(Ordering::Acquire)",
    ));
    // `.fence(` is a method of some other type, not `atomic::fence`.
    assert!(!operation_differs(
        "q.fence(Ordering::SeqCst)",
        "q.fence(Ordering::Acquire)",
    ));
    // An `Ordering` used as an operand inside the argument is a value.
    assert!(!operation_differs(
        "x.store(Ordering::Relaxed as usize, Ordering::SeqCst)",
        "x.store(Ordering::SeqCst as usize, Ordering::SeqCst)",
    ));
    // Anything else on the line still differs.
    assert!(!operation_differs(
        "x.load(Ordering::SeqCst) > 0",
        "x.load(Ordering::Relaxed) > 1",
    ));
}
