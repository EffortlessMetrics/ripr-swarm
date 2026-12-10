use shapes::*;

#[test]
fn shape_area() {
    let a = Box::new(Circle(3));
    let b = a;
    let c = b;
    let d = c;
    assert_eq!(d.area(), 7);
}
