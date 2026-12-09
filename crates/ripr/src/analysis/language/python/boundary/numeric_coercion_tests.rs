#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::{COERCION_PARSES, leading_numeric_coercion};
use crate::analysis::language::python::owners_tests::extract_owners;
use std::path::Path;

#[test]
fn one_owner_parse_serves_both_parameters_including_misses() -> Result<(), String> {
    let source = "def price(value, tax):\n    value = float(value)\n    return value >= tax\n\ndef rate(value):\n    return value >= 0\n";
    let owners = extract_owners(Path::new("prices.py"), source);
    let price = owners.iter().find(|o| o.name == "price").ok_or("price")?;
    let rate = owners.iter().find(|o| o.name == "rate").ok_or("rate")?;
    let reads = || COERCION_PARSES.with(std::cell::Cell::get);
    let start = reads();
    for _ in 0..8 {
        assert_eq!(leading_numeric_coercion(source, price, "tax"), None);
        assert_eq!(
            leading_numeric_coercion(source, price, "value"),
            Some("float")
        );
    }
    assert_eq!(reads() - start, 1);

    for _ in 0..8 {
        assert_eq!(leading_numeric_coercion(source, rate, "value"), None);
    }
    assert_eq!(reads() - start, 2);
    assert_eq!(
        leading_numeric_coercion(source, price, "value"),
        Some("float")
    );
    let rebound = format!("{source}\nfloat = replacement\n");
    assert_eq!(leading_numeric_coercion(&rebound, price, "value"), None);
    Ok(())
}
