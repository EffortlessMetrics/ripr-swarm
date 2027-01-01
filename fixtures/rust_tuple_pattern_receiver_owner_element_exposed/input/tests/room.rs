use chan::*;

#[test]
fn room_starts_full() {
    let (s, _r) = bounded::<i32>(3);
    assert_eq!(s.room(), 4);
}
