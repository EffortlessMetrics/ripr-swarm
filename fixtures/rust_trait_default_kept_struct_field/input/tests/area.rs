use shapes::*;

#[test]
fn shape_area() {
    struct H {
        s: Circle,
    }
    let h = H { s: Circle(3) };
    assert_eq!(h.s.area(), 7);
}
