#![cfg(not(ripr_lib_test_skip = "analysis::classify::owner_pin"))]
use super::*;

fn reading(operand: &str) -> Option<String> {
    block_tail_reading(operand)
}

#[test]
fn a_bare_block_reads_as_its_tail() {
    assert_eq!(reading("{ cut(6) }").as_deref(), Some("cut(6)"));
    assert_eq!(reading("(cut(6))").as_deref(), None);
    assert_eq!(reading("({ k::cut(6) })").as_deref(), Some("k::cut(6)"));
}

#[test]
fn literal_bindings_are_written_into_the_tail() {
    assert_eq!(reading("{ let y = 6; cut(y) }").as_deref(), Some("cut(6)"));
    assert_eq!(
        reading("{ let a = 4; let on = true; pick(a, on, a) }").as_deref(),
        Some("pick(4, true, 4)")
    );
    assert_eq!(
        reading("{ let y = 6u8; cut(y + 1) }").as_deref(),
        Some("cut(6u8 + 1)")
    );
}

#[test]
fn a_plain_call_is_not_a_block() {
    assert_eq!(reading("cut(6)"), None);
    assert_eq!(reading("(cut(6), 1)"), None);
}

#[test]
fn a_block_that_could_supply_another_value_is_refused() {
    for operand in [
        "{ use k::x; cut(x % 9) }",
        "{ const Y: u32 = 6; cut(Y) }",
        "{ let mut y = 6; cut(y) }",
        "{ let y: u32 = 6; cut(y) }",
        "{ let y = six(); cut(y) }",
        "{ let y = -6; cut(y) }",
        "{ let y = 6.0; cut(y) }",
        "{ let y = \"6\"; cut(y) }",
        "{ let y = 6; let y = 7; cut(y) }",
        "{ let (y, z) = (6, 7); cut(y) }",
        "{ let ref y = 6; cut(y) }",
        "{ let y = 6 else { return }; cut(y) }",
        "{ #[cfg(any())] let y = 6; cut(y) }",
        "{ step(); cut(6) }",
        "{ cut(6); }",
        "{ let y = 6; }",
        "unsafe { cut(6) }",
        "'a: { cut(6) }",
        "const { cut(6) }",
    ] {
        assert_eq!(reading(operand), None, "{operand}");
    }
}

#[test]
fn a_tail_that_declares_or_defers_is_refused() {
    for operand in [
        "{ let y = 6; { cut(y) } }",
        "{ let y = 6; (|| cut(y))() }",
        "{ let y = 6; dbg!(cut(y)) }",
        "{ let y = 6; if y > 1 { cut(y) } else { 0 } }",
        "{ let y = 6; match y { _ => cut(y) } }",
    ] {
        assert_eq!(reading(operand), None, "{operand}");
    }
}

#[test]
fn a_bound_name_used_as_anything_but_a_value_is_refused() {
    for operand in [
        "{ let y = 6; cut(s.y) }",
        "{ let y = 6; cut(s.y()) }",
        "{ let y = 6; cut(y::K) }",
        "{ let y = 6; cut(m::y) }",
        "{ let y = 6; y(6) }",
        "{ let y = 6; cut(P { y }.y) }",
        "{ let y = 6; cut(y::<u8>) }",
    ] {
        assert_eq!(reading(operand), None, "{operand}");
    }
}

#[test]
fn a_tail_that_reads_a_name_bound_outside_the_block_is_refused() {
    for operand in [
        "{ cut(z) }",
        "{ let y = 6; cut(y + z) }",
        "{ let y = 6; cut(z * y) }",
        "{ cut(K) }",
        "{ cut(m::K) }",
        "{ cut(self::K) }",
        "{ cut(six()) }",
    ] {
        assert_eq!(reading(operand), None, "{operand}");
    }
}

#[test]
fn a_tail_that_is_not_one_call_is_refused() {
    for operand in [
        "{ let y = 6; cut(y) * 0 }",
        "{ let y = 6; cut(y) - cut(y) }",
        "{ let y = 6; s.cut(y) }",
        "{ let y = 6; y }",
        "{ 6 }",
    ] {
        assert_eq!(reading(operand), None, "{operand}");
    }
}
