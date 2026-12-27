use verreq::String;
#[test]
fn from_factory() {
    let req = String::create();
    assert!(req.contains("match"));
}
