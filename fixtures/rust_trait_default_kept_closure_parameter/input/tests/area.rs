use shapes::*;

#[test]
fn shape_area() {
    let f = |s: Box<Circle>| s.area();
    assert_eq!(f(Box::new(Circle(3))), 7);
}
