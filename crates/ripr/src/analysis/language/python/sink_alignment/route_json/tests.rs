#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Whole-body route response reads (#14149): the expected dict literal must
//! pin each changed key at the value the old `return` gave it.

use super::{ResponseRead, pins_changed_keys, reads_response_json};

const OLD: &str = "    return {\"total\": 200 - 10, \"count\": 3}";

fn changed() -> Vec<String> {
    vec!["total".to_string()]
}

#[test]
fn a_dict_literal_pinning_the_old_value_of_each_changed_key_pins_it() {
    for expected in [
        "{\"total\": 190, \"count\": 3}",
        "{'total': 190}",
        "{\"count\": 3, \"total\": 190.0}",
    ] {
        assert!(
            pins_changed_keys(expected, &changed(), Some(OLD)),
            "{expected}"
        );
    }
}

#[test]
fn a_dict_literal_that_does_not_pin_the_old_value_refuses() {
    for expected in [
        "{\"count\": 3}",
        "{\"total\": 195, \"count\": 3}",
        "{\"total\": expected}",
        "{\"total\": 190, \"total\": 1}",
        "{**{\"total\": 190}, \"count\": 3}",
        "{key: 190}",
        "{\"detail\": {\"total\": 190}}",
        "dict(total=190)",
        "expected",
    ] {
        assert!(
            !pins_changed_keys(expected, &changed(), Some(OLD)),
            "{expected}"
        );
    }
    assert!(!pins_changed_keys("{\"total\": 190}", &changed(), None));
    assert!(!pins_changed_keys("{\"total\": 190}", &[], Some(OLD)));
}

#[test]
fn a_response_read_names_whether_it_read_one_key_or_the_whole_body() {
    let bound = |prefix: &str| prefix.trim() == "response";
    let read = |text: &str| reads_response_json(text, &bound, &changed(), Some(OLD));
    assert_eq!(
        read("assert response.json()[\"total\"] == 190"),
        Some(ResponseRead::ChangedKey)
    );
    assert_eq!(
        read("assert response.json() == {\"total\": 190, \"count\": 3}"),
        Some(ResponseRead::WholeBody)
    );
    assert_eq!(
        read("self.assertEqual({\"total\": 190}, response.json())"),
        Some(ResponseRead::WholeBody)
    );
    for refused in [
        "assert response.json()[\"count\"] == 3",
        "assert response.json() == {\"total\": 195}",
        "assert response.json() != {\"total\": 190}",
        "assert other.json() == {\"total\": 190}",
        "assert response.json() == response.json()",
    ] {
        assert_eq!(read(refused), None, "{refused}");
    }
}
