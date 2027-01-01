use shapes::*;

#[test]
fn shape_area() {
    struct H {
        s: Square,
    }
    let h = H { s: Square(3) };
    assert_eq!(h.s.area(), 7);
}
