#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::*;

#[test]
fn factor_swap_numeric_reader_preserves_primitive_boundaries() -> Result<(), String> {
    for source in ["True", "'3'", "float('nan')", "1e999", "int(3)", "custom"] {
        let expr = parse_expr(source).ok_or_else(|| format!("parse {source}"))?;
        assert!(numeric_factor_literal(&expr).is_none(), "{source}");
    }
    let minimum = parse_expr("-170141183460469231731687303715884105728").ok_or("signed minimum")?;
    assert!(matches!(
        numeric_factor_literal(&minimum),
        Some(NumericFactor::Integer(i128::MIN))
    ));
    assert!(!primitive_product_is_finite(
        NumericFactor::Float(1e308),
        NumericFactor::Float(1e308)
    ));
    assert!(!primitive_product_is_finite(
        NumericFactor::Integer(i128::from(i32::MAX) + 1),
        NumericFactor::Float(1.0)
    ));
    for (old, new) in [
        ("a * -0.0", "0.0 * a"),
        ("a * 3", "3.0 * a"),
        ("(a * b) * c", "a * (b * c)"),
    ] {
        let old = parse_expr(old).ok_or("old expression")?;
        let new = parse_expr(new).ok_or("new expression")?;
        assert!(!swaps_factors(&old, &new));
    }
    Ok(())
}

fn cases(source: &str) -> Option<Vec<BTreeMap<String, String>>> {
    loop_table_cases(source).map(|table| table.cases)
}

#[test]
fn subtest_table_records_unvaried_default_column() -> Result<(), String> {
    let source = "def test_default(self):\n    for iterable, default in [\n        ([], None),\n        (iter([]), None),\n    ]:\n        with self.subTest(iterable=iterable, default=default):\n            self.assertEqual(last(iterable, default=default), default)\n";
    let table = cases(source).ok_or_else(|| "subTest table should parse".to_string())?;
    if table.len() != 2 {
        return Err(format!("expected 2 rows, got {}", table.len()));
    }
    let first = table
        .first()
        .ok_or_else(|| "first row".to_string())?
        .get("default")
        .map(String::as_str);
    let second = table
        .get(1)
        .ok_or_else(|| "second row".to_string())?
        .get("default")
        .map(String::as_str);
    if first != Some("None") || second != Some("None") {
        return Err(format!("default column: {first:?}, {second:?}"));
    }
    if unvaried_column_value(&table, "default").as_deref() != Some("None") {
        return Err("default column should be unvaried None".to_string());
    }
    if unvaried_column_value(&table, "iterable").is_some() {
        return Err("iterable column is not a scalar literal".to_string());
    }
    Ok(())
}

#[test]
fn a_row_that_varies_default_is_not_unvaried() -> Result<(), String> {
    let source = "def test_default(self):\n    for iterable, default in [([], None), (iter([]), 0)]:\n        with self.subTest(iterable=iterable):\n            self.assertEqual(last(iterable, default=default), default)\n";
    let table = cases(source).ok_or_else(|| "varied table should parse".to_string())?;
    if unvaried_column_value(&table, "default").is_some() {
        return Err("varied default column must not look unvaried".to_string());
    }
    Ok(())
}

#[test]
fn a_loop_over_a_variable_records_nothing() {
    let source = "def test_default(self):\n    for iterable, default in rows:\n        self.assertEqual(last(iterable, default), default)\n";
    assert!(cases(source).is_none());
}

#[test]
fn twentyxx_years_agree_on_percent_100_vs_1000() -> Result<(), String> {
    let env_2015 = BTreeMap::from([("year".to_string(), 2015_i128)]);
    let env_1999 = BTreeMap::from([("year".to_string(), 1999_i128)]);
    let old = parse_expr("year % 100").ok_or_else(|| "old arith".to_string())?;
    let new = parse_expr("year % 1000").ok_or_else(|| "new arith".to_string())?;
    if eval_simple_arithmetic(&old, &env_2015) != eval_simple_arithmetic(&new, &env_2015) {
        return Err("2015 % 100 and % 1000 should agree".to_string());
    }
    if eval_simple_arithmetic(&old, &env_1999) == eval_simple_arithmetic(&new, &env_1999) {
        return Err("1999 % 100 and % 1000 should differ".to_string());
    }
    Ok(())
}

#[test]
fn datetime_cell_extracts_the_year_literal() {
    assert_eq!(integer_from_cell("datetime(2015, 1, 1)"), Some(2015));
    assert_eq!(
        integer_from_cell("datetime.datetime(1999, 12, 31)"),
        Some(1999)
    );
    assert_eq!(integer_from_cell("years"), None);
}

#[test]
fn python_mod_follows_sign_of_divisor() {
    assert_eq!(python_mod(7, 3), Some(1));
    assert_eq!(python_mod(-7, 3), Some(2));
    assert_eq!(python_mod(7, -3), Some(-2));
    assert_eq!(python_mod(2015, 100), Some(15));
    assert_eq!(python_mod(2015, 1000), Some(15));
    assert_eq!(python_mod(1999, 100), Some(99));
    assert_eq!(python_mod(1999, 1000), Some(999));
    assert_eq!(python_mod(1, 0), None);
}
