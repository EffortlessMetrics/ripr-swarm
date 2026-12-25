use assertion_inert_names_position::weight;

fn four() -> u32 {
    std::env::args().count() as u32 + 3
}

#[test]
fn in_scrutinee() {
    match {
        assert_eq!(weight(four()), 12);
        true
    } {
        _ => {}
    }
}

#[test]
fn in_condition() {
    if {
        assert_eq!(weight(four()), 12);
        true
    } {}
}
