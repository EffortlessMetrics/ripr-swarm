#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::stale_raised_type_pin"))]
use super::StaleRaisedTypePin;

#[test]
fn evidence_line_round_trips_and_rejects_other_shapes() -> Result<(), String> {
    let pin = StaleRaisedTypePin {
        assertion: "pytest.raises(ValueError, match=\"neg (qty)\")".to_string(),
        old_type: "ValueError".to_string(),
        new_type: "TypeError".to_string(),
        test: "test_neg".to_string(),
    };
    let line = pin.evidence_line();
    if line
        != "stale_raised_type_pin: `pytest.raises(ValueError, match=\"neg (qty)\")` pins the old raised type `ValueError`; the changed raise now raises `TypeError` (test_neg)"
    {
        return Err(format!("unexpected evidence line: {line}"));
    }
    if StaleRaisedTypePin::parse(&line).as_ref() != Some(&pin) {
        return Err(format!("evidence line did not round-trip: {line}"));
    }
    for other in [
        "exception_variant_read: `pytest.raises(TypeError)` rejects `ValueError` and accepts `TypeError` at the changed raise (test_neg)",
        "stale_raised_type_pin: `x` pins the old raised type `A`; the changed raise now raises `A` (t)",
        "stale_raised_type_pin: `x` pins the old raised type `A.B`; the changed raise now raises `C` (t)",
        "stale_raised_type_pin: `` pins the old raised type `A`; the changed raise now raises `C` (t)",
        "stale_raised_type_pin: `x` pins the old raised type `A`; the changed raise now raises `C`",
    ] {
        if StaleRaisedTypePin::parse(other).is_some() {
            return Err(format!("parsed a line it must refuse: {other}"));
        }
    }
    Ok(())
}
