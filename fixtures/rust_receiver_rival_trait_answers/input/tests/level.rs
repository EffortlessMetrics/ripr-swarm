use external::Gauge;
use levels::Level;

#[test]
fn a_level_of_ten_is_over() {
    assert!(Level(10).over());
}
