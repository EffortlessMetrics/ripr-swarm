use shapes::*;

#[test]
fn shape_area() {
    let c = shapes::al::Circle::new(3);
    assert_eq!(c.area(), 7);
}
