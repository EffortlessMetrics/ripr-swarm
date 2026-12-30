use super::{condition_of_tail_if, smoke_text_calls_owner};

#[test]
fn only_a_tail_if_condition_selects_the_returned_value() {
    let tail = "pub fn d(a: u32, t: u32) -> Option<u32> {\n    if a >= t { Some(a / 10) } else { None }\n}\n";
    assert!(condition_of_tail_if(tail, 10, 11));
    assert!(!condition_of_tail_if(tail, 10, 10));
    let chained = "pub fn d(a: u32) -> u32 {\n    if a > 9 {\n        2\n    } else if a > 4 {\n        1\n    } else {\n        0\n    }\n}\n";
    assert!(condition_of_tail_if(chained, 1, 2));
    assert!(condition_of_tail_if(chained, 1, 4));
    assert!(!condition_of_tail_if(chained, 1, 3));
    let statement = "pub fn d(a: u32, t: u32) -> Option<u32> {\n    let mut f = false;\n    if a >= t { f = true; }\n    let _ = f;\n    Some(a / 10)\n}\n";
    assert!(!condition_of_tail_if(statement, 1, 3));
    assert!(!condition_of_tail_if("pub fn d( {", 1, 1));
}

#[test]
fn a_probe_method_on_one_owner_call_reads_the_result() {
    for text in [
        "assert!(discount(500, 100).is_some());",
        "assert!(pricing::discount(500, 100).is_some());",
        "assert!(discount(f(1), 2).is_none())",
        "assert!( discount(500, 100) .is_ok() );",
        "assert!(discount(500, 100).is_err());",
        "assert!(discount(\")\", 100).is_ok());",
        "assert!(discount(\"(\", 100).is_ok());",
        "assert!(discount(')', 100).is_ok());",
    ] {
        assert!(smoke_text_calls_owner(text, "discount"), "{text}");
    }
}

#[test]
fn other_smoke_shapes_do_not_read_the_owner_result() {
    for text in [
        "assert!(other(500).is_some());",
        "assert!(my_discount(500, 100).is_some());",
        "assert!(x.discount(500, 100).is_some());",
        "assert!(discount(1, 2).is_some() || discount(3, 4).is_none());",
        "assert!(discount(500, 100).unwrap().is_some());",
        "assert!(!discount(500, 100).is_some());",
        "assert!(discount(500, 100).is_some_and(|v| v > 1));",
        "assert!(discount(500, 100) == Some(50));",
        "debug_assert!(discount(500, 100).is_some());",
        "assert!(discount(500, 100).is_some(), \"msg\");",
        "assert!(discount(\")\", 1).is_some() || discount(1, 2).is_none());",
        "assert!(discount(discount(1, 2), 3).is_some());",
        "assert!(discount(1, 2).is_some()); assert!(true);",
        "assert![discount(500, 100).is_some()];",
    ] {
        assert!(!smoke_text_calls_owner(text, "discount"), "{text}");
    }
}
