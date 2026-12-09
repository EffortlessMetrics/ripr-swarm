#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::extract"))]
use super::RowTables;

/// #11895: the per-row tables answer exactly what re-walking the body
/// from its top answered, without the quadratic walk.
#[test]
fn row_tables_match_the_previous_non_empty_line_and_window_reading() -> Result<(), String> {
    let body = "let e =\n    f().unwrap_err();\n\n// note\nlet x = 1;\nfoo()\n{\n}\nbar();\n";
    let tables = RowTables::new(body);
    let rows: Vec<&str> = body.lines().collect();
    for offset in 0..rows.len() {
        let expected = rows[..offset]
            .iter()
            .map(|row| row.trim())
            .rfind(|row| !row.is_empty())
            .is_none_or(|previous| previous.ends_with([';', '{', '}']));
        if tables.starts_statement(offset) != expected {
            return Err(format!("row {offset} starts_statement != {expected}"));
        }
        let window = rows
            .iter()
            .skip(offset)
            .take(super::UNWRAP_ERR_JOIN_LIMIT)
            .any(|row| row.contains("unwrap_err") || row.contains("expect_err"));
        if tables.window_mentions_err_unwrap(offset) != window {
            return Err(format!("row {offset} window mention != {window}"));
        }
    }
    // `after let e =` the next row is the value, not a statement start.
    if tables.starts_statement(1) {
        return Err("the row after `let e =` must not start a statement".to_string());
    }
    // The window is bounded: a mention beyond the join limit is not seen.
    let far = format!(
        "{}x.unwrap_err();\n",
        "a;\n".repeat(super::UNWRAP_ERR_JOIN_LIMIT)
    );
    if RowTables::new(&far).window_mentions_err_unwrap(0) {
        return Err("a mention past the join limit must not open the window".to_string());
    }
    // The last row inside the window is seen, and an offset past the end
    // sees nothing.
    let edge = format!(
        "{}x.unwrap_err();\n",
        "a;\n".repeat(super::UNWRAP_ERR_JOIN_LIMIT - 1)
    );
    let edge_tables = RowTables::new(&edge);
    if !edge_tables.window_mentions_err_unwrap(0) {
        return Err("a mention on the last windowed row must open the window".to_string());
    }
    if edge_tables.window_mentions_err_unwrap(1_000) {
        return Err("an offset past the end must not open the window".to_string());
    }
    Ok(())
}
