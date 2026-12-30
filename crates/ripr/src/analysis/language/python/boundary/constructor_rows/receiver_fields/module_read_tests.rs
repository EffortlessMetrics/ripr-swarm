#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::{CONSTRUCTOR_READS, constructor_of};
use std::path::Path;

#[test]
fn one_module_read_serves_every_changed_line() -> Result<(), String> {
    let source = "class First:\n    def __init__(self, x):\n        self.x = x\n\n\nclass Second:\n    def __init__(self, y):\n        self.y = y\n\n\nclass Third:\n    pass\n";
    let file = Path::new("src/bank.py");
    let reads = || CONSTRUCTOR_READS.with(std::cell::Cell::get);
    let line = |source: &str, class: &str| {
        constructor_of(file, source, class).map(|constructor| constructor.start_line)
    };
    let start = reads();
    for _ in 0..8 {
        assert_eq!(line(source, "First"), Some(2));
        assert_eq!(line(source, "Second"), Some(7));
        assert_eq!(line(source, "Third"), None);
    }
    assert_eq!(reads() - start, 1);
    // Another text of the same file is read again.
    assert_eq!(line(&format!("\n{source}"), "First"), Some(3));
    assert_eq!(reads() - start, 2);
    Ok(())
}
