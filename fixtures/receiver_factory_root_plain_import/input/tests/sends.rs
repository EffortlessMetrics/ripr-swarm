use chan::sender;

#[test]
fn sends() {
    let s = sender::<u32>();
    assert_eq!(s.send(100), Err(101));
}
