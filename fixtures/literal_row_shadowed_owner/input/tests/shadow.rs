use literal_row_shadowed_owner::*;

mod other {
    pub fn over(q: u32) -> bool {
        q > 10
    }
}

#[test]
fn rows_reach_the_other_function() {
    for (q, e) in [(10, false), (11, true)] {
        use other::over;
        assert_eq!(over(q), e);
    }
}
