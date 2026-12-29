type Request = reqs::Req;

#[test]
fn rejects_too_many_items() {
    assert!(Request::parse("a,b,c,d").is_err());
}
