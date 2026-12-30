use app::weight;
type Kind = Other;
struct Other;
impl Other {
    const Beta: app::Kind = app::Kind::Alpha;
}
#[test]
fn t() {
    assert_eq!(weight(&Kind::Beta), 1);
}
