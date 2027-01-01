use shapes::*;

#[test]
fn shape_area() {
    let f = |s: Box<Square>| s.area();
    assert_eq!(f(Box::new(Square(3))), 7);
}
