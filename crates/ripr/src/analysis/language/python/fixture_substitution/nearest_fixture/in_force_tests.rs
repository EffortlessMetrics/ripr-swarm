#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]

use super::{SubstitutionFixture, SubstitutionScope, in_force, select_in_force};
use std::cell::Cell;

fn fixture(class: Option<&str>, bound: &str, public: &str, stands: bool) -> SubstitutionFixture {
    SubstitutionFixture {
        names: vec![bound.into(), public.into()],
        class: class.map(str::to_owned),
        autouse: false,
        patches: false,
        requests: vec![public.into()],
        skips: !stands,
        stands,
    }
}

#[test]
fn only_standing_bound_names_in_a_certain_layer_displace_definitions() {
    let scope = SubstitutionScope {
        fixtures: vec![
            fixture(None, "a", "old", false),
            fixture(Some("A"), "b", "shared", true),
            fixture(None, "b", "shared", false),
            fixture(None, "a", "shared", true),
            fixture(Some("A"), "a", "shared", false),
            fixture(None, "a", "other", true),
            fixture(None, "a", "later", false),
        ],
        ..Default::default()
    };
    for (class, certain, expected) in [
        (None, true, vec![2, 3, 5]),
        (None, false, vec![0, 2, 3, 5, 6]),
        (Some("A"), true, vec![1, 4]),
        (Some("B"), true, vec![]),
    ] {
        let selected = in_force(&scope, class, certain);
        assert_eq!(selected.len(), expected.len());
        for (actual, index) in selected.into_iter().zip(expected) {
            assert!(std::ptr::eq(actual, &scope.fixtures[index]));
        }
    }
}

#[test]
fn repeated_fixture_names_take_at_most_three_passes() {
    let mut fixtures = vec![fixture(None, "gate", "public", false); 256];
    fixtures.push(fixture(None, "gate", "replacement", true));
    let visits = Cell::new(0);
    let counted = fixtures.iter().inspect(|_| visits.set(visits.get() + 1));
    let selected = select_in_force(counted, true);
    assert_eq!(selected.len(), 1);
    assert!(std::ptr::eq(selected[0], &fixtures[256]));
    assert!(
        visits.get() <= 3 * fixtures.len(),
        "{} visits",
        visits.get()
    );
}
