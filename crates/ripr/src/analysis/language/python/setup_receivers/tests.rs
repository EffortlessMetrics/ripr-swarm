#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::*;

#[test]
fn assignment_forms_rebind_and_comparisons_do_not() {
    let path = "self.stock";
    for line in [
        "self.stock = Stock(1)",
        "self.stock += 1",
        "self.stock: Stock = Stock(1)",
        "self.stock, other = pair",
        "for self.stock in items:",
        "(self.stock := make())",
    ] {
        assert!(line_assigns_path(line, path), "{line}");
    }
    for line in [
        "assert self.stock == 3",
        "assert self.stock >= 3",
        "self.assertEqual(self.stock.take(2), 3)",
        "self.stock_other = 4",
        "make(self.stock, n=1)",
        "# self.stock = 1",
    ] {
        assert!(!line_assigns_path(line, path), "{line}");
    }
}
