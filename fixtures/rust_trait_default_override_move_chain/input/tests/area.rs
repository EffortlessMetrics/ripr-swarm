use shapes::*;

#[test]
fn shape_area() {
    let a = Box::new(Square(3));
    let b = a;
    let c = b;
    let d = c;
    let e = d;
    let f = e;
    let g = f;
    assert_eq!(g.area(), 7);
}
