#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::{bare_callees, bare_callees_in};
use std::cell::{Cell, RefCell};

#[test]
fn bound_is_checked_once_per_distinct_name_for_accepted_and_rejected_calls() {
    let body = "\
def test_a():
    helper(1)
    helper(2)
    shadowed(3)
    shadowed(4)
    other(5)
";
    let checks = Cell::new(0usize);
    let checked = RefCell::new(Vec::<String>::new());
    let mut bound = |name: &str| {
        checks.set(checks.get() + 1);
        checked.borrow_mut().push(name.to_owned());
        name == "shadowed"
    };
    let seen = bare_callees_in(body, &[], &mut bound);
    assert_eq!(
        checked.into_inner(),
        ["helper", "shadowed", "other"],
        "bound(name) once per distinct bare-call identifier"
    );
    assert_eq!(seen, ["helper", "other"]);
    assert_eq!(checks.get(), 3, "one check per distinct callee name");
}

#[test]
fn thousands_of_repeated_assertions_stay_fast_and_unchanged() {
    let n = 8_000usize;
    let mut body = String::from("def test_a():\n");
    for index in 0..n {
        body.push_str(&format!("    assert f0({index}) == {index}\n"));
    }
    let started = std::time::Instant::now();
    assert_eq!(bare_callees(&body, &[]), ["f0"]);
    let elapsed = started.elapsed();
    assert!(
        elapsed.as_millis() < 500,
        "bare_callees on {n} assertions took {elapsed:?}"
    );
}
