#![cfg(not(ripr_lib_test_skip = "cli"))]

use super::{Reading, closed_seam, reading_line};
use crate::domain::ExposureClass;

fn receipt(status: &str, movement: &str, after: &str) -> String {
    serde_json::json!({
        "status": status,
        "provenance": {"movement": movement, "after_class": after},
        "seam": {"seam_id": "abc"},
    })
    .to_string()
}

#[test]
fn only_a_seam_this_attempt_closed_is_asked_about() {
    assert_eq!(
        closed_seam(&receipt("advisory", "improved", "strongly_gripped")).as_deref(),
        Some("abc")
    );
    for (status, movement, after) in [
        ("invalid", "improved", "strongly_gripped"),
        ("advisory", "unchanged", "strongly_gripped"),
        ("advisory", "improved", "weakly_gripped"),
    ] {
        assert_eq!(closed_seam(&receipt(status, movement, after)), None);
    }
    assert_eq!(closed_seam("not json"), None);
}

#[test]
fn the_line_says_what_check_reads_and_what_to_change() {
    let open = |class: ExposureClass| {
        reading_line(&Reading::Open {
            class,
            reason: String::new(),
        })
        .unwrap_or_default()
    };
    assert_eq!(reading_line(&Reading::Stands), None);
    let weak = open(ExposureClass::WeaklyExposed);
    assert!(weak.starts_with("not closed yet: "), "{weak}");
    assert!(weak.contains("as weak (weakly_exposed)"), "{weak}");
    assert!(
        weak.contains("the old and the new code give different results"),
        "{weak}"
    );
    // A reading check cannot make is not called a gap.
    let unknown = open(ExposureClass::PropagationUnknown);
    assert!(unknown.starts_with("not settled yet: "), "{unknown}");
    assert!(unknown.contains("cannot tell"), "{unknown}");
    let failed = reading_line(&Reading::Unavailable).unwrap_or_default();
    assert!(failed.starts_with("not confirmed: "), "{failed}");
}
