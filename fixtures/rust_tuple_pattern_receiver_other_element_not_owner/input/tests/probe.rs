use chan::*;

#[test]
fn room_starts_full() {
    let (_s, r) = bounded::<i32>(3);
    assert_eq!(r.room(), 3);
}
