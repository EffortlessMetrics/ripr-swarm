#![cfg(not(ripr_lib_test_skip = "output"))]

use super::{
    bounded_report, changed_limitations, exact_changed_line, has_unplaced_limitation,
    offers_no_test, outside_changed_lines,
};
use crate::output::review_comments::SUMMARY_REASON_NO_SAFE_PLACEMENT;
use serde_json::json;

#[test]
fn exact_anchor_requires_positive_line_and_nonempty_path() {
    assert!(!exact_changed_line(&json!({
        "placement": { "mode": "exact_seam_line", "path": "a.rs", "line": 0 }
    })));
    assert!(!exact_changed_line(&json!({
        "placement": { "mode": "exact_seam_line", "path": "  ", "line": 3 }
    })));
    assert!(exact_changed_line(&json!({
        "placement": { "mode": "exact_seam_line", "path": "src/lib.rs", "line": 4 }
    })));
}

#[test]
fn outside_changed_lines_includes_unsafe_and_nearby_modes() {
    assert!(outside_changed_lines(&json!({
        "summary_reason": SUMMARY_REASON_NO_SAFE_PLACEMENT
    })));
    assert!(outside_changed_lines(&json!({
        "placement": { "mode": "same_file_changed_line" }
    })));
    assert!(!outside_changed_lines(&json!({
        "placement": { "mode": "exact_seam_line", "path": "a.rs", "line": 1 }
    })));
}

#[test]
fn limitation_on_changed_line_rejects_placed_without_anchor() {
    let report = json!({
        "suppressed": [{
            "reason": "static_limitation",
            "on_changed_line": true,
            "file": "",
            "line": 0
        }]
    });
    assert!(has_unplaced_limitation(&report));
    assert_eq!(changed_limitations(&report).count(), 0);
}

#[test]
fn bounded_report_respects_cap_may_include_changed_lines_flag() {
    let conservative = json!({ "analysis_scope": { "cap_omitted_seams": 2 } });
    assert!(bounded_report(&conservative));
    let explicit = json!({
        "analysis_scope": {
            "cap_omitted_seams": 2,
            "cap_omitted_seams_may_include_changed_lines": false
        }
    });
    assert!(!bounded_report(&explicit));
}

#[test]
fn only_a_present_non_actionable_gap_state_offers_no_test() {
    assert!(offers_no_test(&json!({ "gap_state": "static_limitation" })));
    assert!(offers_no_test(&json!({ "gap_state": "already_observed" })));
    assert!(!offers_no_test(&json!({ "gap_state": "actionable" })));
    // A card with no state keeps its reading as a gap, as the annotations do.
    assert!(!offers_no_test(&json!({ "kind": "predicate_boundary" })));
    assert!(!offers_no_test(&json!({ "gap_state": null })));
}
