use chan::alt::make_rx as sender;

#[test]
fn sends() {
    let s = sender::<u32>();
    assert_eq!(s.send(100), Ok(()));
}
