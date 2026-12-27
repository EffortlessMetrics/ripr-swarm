use error_type_argument_not_a_variant_fixture::{Error, level};

#[test]
fn a_long_input_is_measured() {
    assert_eq!(level("abc"), Ok::<u64, Error>(3));
}

#[test]
fn a_long_input_length_is_measured() {
    assert_eq!(level("abc").unwrap(), (3, Error::Empty).0);
}
