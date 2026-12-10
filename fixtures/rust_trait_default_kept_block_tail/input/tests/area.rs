use shapes::*;

#[test]
fn shape_area() {
    let s = Box::new(Circle(3));
    let t = { s };
    assert_eq!(t.area(), 7);
}
