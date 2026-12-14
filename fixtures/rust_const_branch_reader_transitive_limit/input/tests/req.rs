use reqs::Req;

#[test]
fn rejects_too_many_items() {
    assert!(Req::parse("a,b,c,d").is_err());
}
