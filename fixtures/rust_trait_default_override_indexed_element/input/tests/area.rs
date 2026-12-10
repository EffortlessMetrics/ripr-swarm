use shapes::*;

#[test]
fn shape_area() {
    let v = vec![Square(3)];
    assert_eq!(v[0].area(), 7);
}
