use cfg_twin::cfg_limit;

#[test]
fn cfg_limit_default() {
    assert_eq!(cfg_limit(), 200);
}
