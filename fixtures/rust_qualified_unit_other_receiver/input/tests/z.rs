use h::T;
#[test]
fn z_owner() {
    let t = T::new();
    let _ = t.read(1);
    assert_eq!(h::FLAG.read(1), 4);
}
