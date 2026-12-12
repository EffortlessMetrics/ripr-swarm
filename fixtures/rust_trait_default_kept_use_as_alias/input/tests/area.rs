use shapes::*;
use shapes::Circle as Renamed;

#[test]
fn shape_area() {
    let c = Renamed(3);
    assert_eq!(c.area(), 7);
}
