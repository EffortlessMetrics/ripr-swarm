use shapes::*;

#[test]
fn shape_area() {
    let s: Ci = Circle(3);
    assert_eq!(s.area(), 7);
}
