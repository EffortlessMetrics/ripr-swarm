#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;
use std::collections::BTreeSet;
use std::path::Path;

#[test]
fn docstring_before_main_entry_is_admitted() {
    let source = "\"\"\"Defines the main() entry point.\"\"\"\n\n\
        def main():\n    print(\"entry reached\")\n\n\n\
        if __name__ == \"__main__\":\n    main()\n";
    let lines = entry_lines(Path::new("probe/entry.py"), source);
    assert_eq!(lines, Some([7, 8]), "{lines:?}");
}

#[test]
fn resolve_literal_module_skips_package_init() {
    let unshadowed = BTreeSet::from([
        PathBuf::from("probe/__init__.py"),
        PathBuf::from("probe/entry.py"),
        PathBuf::from("src/probe/__init__.py"),
    ]);
    assert_eq!(resolve_literal_module("probe", &unshadowed), None);
    assert_eq!(
        resolve_literal_module("probe.entry", &unshadowed),
        Some(PathBuf::from("probe/entry.py"))
    );
}
