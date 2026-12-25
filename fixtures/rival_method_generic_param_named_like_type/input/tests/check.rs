use rival_method_generic_param_named_like_type_fixture::{Maker, Q, top};

#[test]
fn top_is_three_times_n() {
    assert_eq!(top(Q::make(0), 2), 6);
}
