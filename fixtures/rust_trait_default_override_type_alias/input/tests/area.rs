use shapes::*;

#[test]
fn shape_area() {
    let s: Sq = Square(3);
    assert_eq!(s.area(), 7);
}
